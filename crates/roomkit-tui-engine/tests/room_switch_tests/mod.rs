//! A view moves between rooms while work runs in them: it leaves a turn
//! running, finds it again, and sees a turn it did not start.

use super::*;
use roomkit_tui_engine::{CommandHandler, CommandResult, StopRun};
use std::sync::atomic::AtomicBool;
use tokio::sync::{Notify, watch};

/// `go <room>` moves the view there, even while busy.
struct Go {
    /// The host stops a run this view did not start: set once it did.
    stopped: Option<Arc<AtomicBool>>,
}

impl CommandHandler for Go {
    fn allow_while_busy(&self, name: &str) -> bool {
        name == "go"
    }

    fn stop_run(&self, _: &SessionConfig, _: &RunId) -> Option<StopRun> {
        let stopped = self.stopped.clone()?;
        Some(Box::pin(async move {
            stopped.store(true, Ordering::SeqCst);
            Ok(())
        }))
    }

    async fn handle(
        &self,
        request: Request,
        mut view: SessionConfig,
    ) -> Result<CommandResult, Rejection> {
        let Command::Invoke { arguments, .. } = request.command else {
            return Err("Unsupported".into());
        };
        view.room = RoomId::new(&arguments).unwrap();
        // "alone" is a conversation of its own; the others are one group.
        view.group = (arguments == "other").then(|| "room".to_owned());
        Ok(CommandResult::Switch(Box::new(view)))
    }
}

/// Holds the agent's answers as they are stored, telling `held` once one
/// waits for `gate`: its text is on screen, its row is not.
fn hold_answers(kit: &RoomKit, gate: watch::Receiver<bool>, held: Arc<Notify>) {
    kit.hook(
        roomkit::HookTrigger::BeforeBroadcast,
        move |event: roomkit::model::RoomEvent, _| {
            let (mut gate, held) = (gate.clone(), held.clone());
            let answer = event.source.channel_id == config().agent;
            async move {
                if answer {
                    held.notify_one();
                    let _ = gate.wait_for(|open| *open).await;
                }
                Ok(roomkit::model::HookResult::allow(Default::default()))
            }
        },
        hook_options("hold-answers"),
    )
    .unwrap();
}

async fn with_other_room(kit: &RoomKit, channel: &ConversationChannel) {
    with_room(kit, channel, "other").await;
}

async fn with_room(kit: &RoomKit, channel: &ConversationChannel, name: &str) {
    let room = RoomId::new(name).unwrap();
    kit.create_room(CreateRoomOptions {
        room_id: Some(room.clone()),
        ..Default::default()
    })
    .await
    .unwrap();
    for id in [channel.id(), &config().agent] {
        kit.attach_channel(&room, id, Default::default())
            .await
            .unwrap();
    }
}

fn commanded() -> SessionConfig {
    let mut view = config();
    view.commands.push(CommandSpec::new("go", "Move the view"));
    view
}

/// `commanded`, with the host's command that opens a conversation again.
fn resumable() -> SessionConfig {
    let mut view = commanded();
    view.commands
        .push(CommandSpec::new("resume", "Open a conversation").with_arguments("id"));
    view
}

fn go(from: &str, to: &str) -> Request {
    let command = Command::Invoke {
        name: "go".into(),
        arguments: to.into(),
    };
    Request::new(RequestId::new(7), format!("go-{to}"), from, command)
}

/// The events up to the snapshot of `room`, and the few that follow it at once.
async fn until_snapshot(client: &Client, room: &str) -> Vec<Event> {
    loop {
        let event = next(client).await;
        if matches!(&event, Event::Snapshot(s) if s.conversation.as_str() == room) {
            break;
        }
        assert!(
            !matches!(&event, Event::Reply { error: Some(_), .. }),
            "The switch was refused: {event:?}"
        );
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut after = Vec::new();
    while let Ok(event) = client.try_recv() {
        after.push(event);
    }
    after
}

async fn started_run(client: &Client) -> RunId {
    loop {
        if let Event::RunStarted { run, .. } = next(client).await {
            return run;
        }
    }
}

fn text_of(events: &[Event]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            Event::TextDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_view_leaves_a_running_turn_and_finds_it_again() {
    let kit = RoomKit::new(Default::default());
    let provider = ScriptedProvider::new([ScriptedRound::answering("Partial answer")]);
    let channel = prepare(&kit, provider, Arc::default(), false).await;
    with_other_room(&kit, &channel).await;
    let (open, gate) = watch::channel(false);
    let held = Arc::new(Notify::new());
    hold_answers(&kit, gate, held.clone());
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let view = LocalSession::new(kit.clone(), channel, commanded());
    let task = tokio::spawn(view.run_with_commands(host, Go { stopped: None }));
    next(&client).await;
    client.try_send(request("ask")).unwrap();
    let run = started_run(&client).await;
    held.notified().await;

    // Away, the turn goes on and the view is told nothing of it.
    client.try_send(go("room", "other")).unwrap();
    let away = until_snapshot(&client, "other").await;
    assert!(text_of(&away).is_empty(), "{away:?}");
    assert!(
        !away.iter().any(|e| matches!(e, Event::RunStarted { .. })),
        "{away:?}"
    );

    // Back, the run under way and what it said so far are shown, once.
    client.try_send(go("other", "room")).unwrap();
    let back = until_snapshot(&client, "room").await;
    assert!(
        back.iter()
            .any(|e| matches!(e, Event::RunStarted { run: r, .. } if *r == run)),
        "{back:?}"
    );
    assert_eq!(text_of(&back), "Partial answer", "{back:?}");

    // It is still this view's to stop.
    let stop = Command::Interrupt { run: run.clone() };
    client
        .try_send(Request::new(RequestId::new(9), "stop", "room", stop))
        .unwrap();
    let reply = loop {
        if let Event::Reply { request, error } = next(&client).await
            && request == RequestId::new(9)
        {
            break error;
        }
    };
    assert_eq!(reply, None);
    open.send_replace(true);
    loop {
        if matches!(next(&client).await, Event::RunFinished { run: r, .. } if r == run) {
            break;
        }
    }
    drop(client);
    task.await.unwrap().unwrap();
}

/// A turn of a room this view never showed: it finds the run under way and
/// its text, then follows it to its end.
#[tokio::test]
async fn a_view_arrives_in_a_turn_it_did_not_start() {
    let kit = RoomKit::new(Default::default());
    let provider = ScriptedProvider::new([ScriptedRound::answering("Elsewhere")]);
    let channel = prepare(&kit, provider, Arc::default(), false).await;
    with_other_room(&kit, &channel).await;
    let (open, gate) = watch::channel(false);
    let held = Arc::new(Notify::new());
    hold_answers(&kit, gate, held.clone());

    let (elsewhere, other_host) = connection(NonZeroUsize::new(256).unwrap());
    let mut other = commanded();
    other.room = RoomId::new("other").unwrap();
    let other_view = LocalSession::new(kit.clone(), channel.clone(), other);
    let other_task = tokio::spawn(other_view.run_with_commands(other_host, Go { stopped: None }));
    next(&elsewhere).await;
    let mut ask = request("ask");
    ask.conversation = "other".into();
    elsewhere.try_send(ask).unwrap();
    let run = started_run(&elsewhere).await;
    held.notified().await;

    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let view = LocalSession::new(kit.clone(), channel, commanded());
    let task = tokio::spawn(view.run_with_commands(host, Go { stopped: None }));
    next(&client).await;
    client.try_send(go("room", "other")).unwrap();
    let arrived = until_snapshot(&client, "other").await;
    assert!(
        arrived
            .iter()
            .any(|e| matches!(e, Event::RunStarted { run: r, .. } if *r == run)),
        "{arrived:?}"
    );
    assert_eq!(text_of(&arrived), "Elsewhere", "{arrived:?}");

    open.send_replace(true);
    loop {
        if matches!(next(&client).await, Event::RunFinished { run: r, .. } if r == run) {
            break;
        }
    }
    drop((client, elsewhere));
    task.await.unwrap().unwrap();
    other_task.await.unwrap().unwrap();
}

/// A decision waiting in a room the view left stays open, and is shown again
/// on its return.
#[tokio::test]
async fn a_decision_waits_for_the_view_to_come_back() {
    let kit = RoomKit::new(Default::default());
    let provider = ScriptedProvider::new([ScriptedRound::answering("Done")]);
    let channel = prepare(&kit, provider, Arc::default(), false).await;
    with_other_room(&kit, &channel).await;
    let (open, gate) = watch::channel(false);
    let held = Arc::new(Notify::new());
    hold_answers(&kit, gate, held.clone());
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let view = LocalSession::new(kit.clone(), channel.clone(), commanded());
    let task = tokio::spawn(view.run_with_commands(host, Go { stopped: None }));
    next(&client).await;
    client.try_send(request("ask")).unwrap();
    started_run(&client).await;
    held.notified().await;

    let (room, agent) = (config().room, config().agent);
    let asker = channel.clone();
    let asked = tokio::spawn(async move {
        let request = PermissionRequest::new("Allow it?", "detail", Duration::from_secs(30));
        asker.ask_permission(&room, &agent, request).await
    });
    loop {
        if matches!(next(&client).await, Event::PermissionRequested { .. }) {
            break;
        }
    }

    client.try_send(go("room", "other")).unwrap();
    until_snapshot(&client, "other").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !asked.is_finished(),
        "Leaving the room withdrew the decision"
    );

    client.try_send(go("other", "room")).unwrap();
    let back = until_snapshot(&client, "room").await;
    let permission = back
        .iter()
        .find_map(|event| match event {
            Event::PermissionRequested { permission, .. } => Some(permission.id.clone()),
            _ => None,
        })
        .expect("The decision is shown again");
    let decide = Command::Decide {
        permission,
        decision: Decision::Allow,
    };
    client
        .try_send(Request::new(RequestId::new(3), "decide", "room", decide))
        .unwrap();
    assert_eq!(asked.await.unwrap(), Decision::Allow);
    open.send_replace(true);
    drop(client);
    task.await.unwrap().unwrap();
}

/// A question waits while its view shows another room, is shown again on
/// its return, and leaves with the run that asked it.
#[tokio::test]
async fn a_question_waits_for_the_view_to_come_back() {
    let kit = RoomKit::new(Default::default());
    let provider = ScriptedProvider::new([ScriptedRound::answering("Done")]);
    let channel = prepare(&kit, provider, Arc::default(), false).await;
    with_other_room(&kit, &channel).await;
    let (open, gate) = watch::channel(false);
    let held = Arc::new(Notify::new());
    hold_answers(&kit, gate, held.clone());
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let view = LocalSession::new(kit.clone(), channel.clone(), commanded());
    let task = tokio::spawn(view.run_with_commands(host, Go { stopped: None }));
    next(&client).await;
    client.try_send(request("ask")).unwrap();
    started_run(&client).await;
    held.notified().await;

    let items = vec![QuestionItem::new(
        "Database",
        "Which database?",
        vec![
            QuestionOption::new("SQLite", ""),
            QuestionOption::new("Postgres", ""),
        ],
    )];
    let request = roomkit_tui_engine::QuestionRequest::new("q1", items);
    assert!(channel.ask_question(&config().room, &config().agent, request));
    loop {
        if matches!(next(&client).await, Event::QuestionAsked { .. }) {
            break;
        }
    }

    client.try_send(go("room", "other")).unwrap();
    until_snapshot(&client, "other").await;
    client.try_send(go("other", "room")).unwrap();
    let back = until_snapshot(&client, "room").await;
    assert!(
        back.iter().any(|event| matches!(event, Event::QuestionAsked { question, .. } if question.id.as_str() == "q1")),
        "The question is shown again: {back:?}"
    );

    // The run ends: its question leaves the view.
    open.send_replace(true);
    loop {
        if let Event::QuestionResolved { question, .. } = next(&client).await {
            assert_eq!(question.as_str(), "q1");
            break;
        }
    }
    drop(client);
    task.await.unwrap().unwrap();
}

/// A run this view did not start goes to the host to stop, when it can.
#[tokio::test]
async fn a_run_the_view_did_not_start_is_stopped_by_the_host() {
    let kit = RoomKit::new(Default::default());
    let channel = prepare(&kit, ScriptedProvider::new([]), Arc::default(), false).await;
    let (client, host) = connection(NonZeroUsize::new(64).unwrap());
    let stopped = Arc::new(AtomicBool::new(false));
    let handler = Go {
        stopped: Some(stopped.clone()),
    };
    let view = LocalSession::new(kit.clone(), channel, commanded());
    let task = tokio::spawn(view.run_with_commands(host, handler));
    next(&client).await;
    let stop = Command::Interrupt {
        run: "theirs".into(),
    };
    client
        .try_send(Request::new(RequestId::new(5), "stop", "room", stop))
        .unwrap();
    let reply = loop {
        if let Event::Reply { request, error } = next(&client).await
            && request == RequestId::new(5)
        {
            break error;
        }
    };
    assert_eq!(reply, None);
    assert!(stopped.load(Ordering::SeqCst));
    drop(client);
    task.await.unwrap().unwrap();
}

/// The person looks at a worker while the delegating agent's room is idle:
/// what that agent asks next, handing back a result, waits for them rather
/// than being refused. Past the group, nobody can answer it any more.
#[tokio::test]
async fn a_group_s_room_left_idle_keeps_its_approvals_open() {
    let kit = RoomKit::new(Default::default());
    let channel = prepare(&kit, ScriptedProvider::new([]), Arc::default(), false).await;
    with_other_room(&kit, &channel).await;
    with_room(&kit, &channel, "alone").await;
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let view = LocalSession::new(kit.clone(), channel.clone(), commanded());
    let task = tokio::spawn(view.run_with_commands(host, Go { stopped: None }));
    next(&client).await;
    let ask = |wait: u64| {
        let (room, agent, asker) = (config().room, config().agent, channel.clone());
        async move {
            let request = PermissionRequest::new("Allow it?", "d", Duration::from_millis(wait));
            let started = std::time::Instant::now();
            let decision = asker.ask_permission(&room, &agent, request).await;
            (decision, started.elapsed())
        }
    };

    client.try_send(go("room", "other")).unwrap();
    until_snapshot(&client, "other").await;
    let (_, waited) = ask(150).await;
    assert!(
        waited >= Duration::from_millis(120),
        "Refused at once: {waited:?}"
    );

    client.try_send(go("other", "alone")).unwrap();
    until_snapshot(&client, "alone").await;
    let (decision, waited) = ask(150).await;
    assert_eq!(decision, Decision::Deny);
    assert!(
        waited < Duration::from_millis(100),
        "Still kept: {waited:?}"
    );
    drop(client);
    task.await.unwrap().unwrap();
}

/// An approval asked in a room left comes to the room shown, says where it
/// was asked, and is answered from there.
#[tokio::test]
async fn an_approval_in_a_room_left_comes_to_the_room_shown() {
    let kit = RoomKit::new(Default::default());
    let provider = ScriptedProvider::new([ScriptedRound::answering("Done")]);
    let channel = prepare(&kit, provider, Arc::default(), false).await;
    with_other_room(&kit, &channel).await;
    let (open, gate) = watch::channel(false);
    let held = Arc::new(Notify::new());
    hold_answers(&kit, gate, held.clone());
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let view = LocalSession::new(kit.clone(), channel.clone(), commanded());
    let task = tokio::spawn(view.run_with_commands(host, Go { stopped: None }));
    next(&client).await;
    client.try_send(request("ask")).unwrap();
    started_run(&client).await;
    held.notified().await;
    client.try_send(go("room", "other")).unwrap();
    until_snapshot(&client, "other").await;

    let (room, agent) = (config().room, config().agent);
    let asker = channel.clone();
    let asked = tokio::spawn(async move {
        let request =
            PermissionRequest::new("Allow it?", "d", Duration::from_secs(30)).with_group("room");
        asker.ask_permission(&room, &agent, request).await
    });
    let permission = loop {
        if let Event::PermissionRequested {
            conversation,
            permission,
        } = next(&client).await
        {
            assert_eq!(conversation.as_str(), "other");
            break permission;
        }
    };
    assert_eq!(
        permission.origin.as_ref().map(ConversationId::as_str),
        Some("room")
    );
    let decide = Command::Decide {
        permission: permission.id,
        decision: Decision::Allow,
    };
    client
        .try_send(Request::new(RequestId::new(3), "decide", "other", decide))
        .unwrap();
    assert_eq!(asked.await.unwrap(), Decision::Allow);
    open.send_replace(true);
    drop(client);
    task.await.unwrap().unwrap();
}

/// A view of a group answers for a room it never showed: a worker it was
/// never moved into. Its run is what lets the request wait.
#[tokio::test]
async fn a_view_answers_for_a_room_of_its_group_it_never_showed() {
    let kit = RoomKit::new(Default::default());
    let provider = ScriptedProvider::new([ScriptedRound::answering("Elsewhere")]);
    let channel = prepare(&kit, provider, Arc::default(), false).await;
    with_other_room(&kit, &channel).await;
    let (open, gate) = watch::channel(false);
    let held = Arc::new(Notify::new());
    hold_answers(&kit, gate, held.clone());

    // The other room runs under a view that then leaves, as a worker does.
    let (elsewhere, other_host) = connection(NonZeroUsize::new(256).unwrap());
    let mut other = commanded();
    other.room = RoomId::new("other").unwrap();
    other.group = Some("room".to_owned());
    let other_view = LocalSession::new(kit.clone(), channel.clone(), other);
    let other_task = tokio::spawn(other_view.run_with_commands(other_host, Go { stopped: None }));
    next(&elsewhere).await;
    let mut ask = request("ask");
    ask.conversation = "other".into();
    elsewhere.try_send(ask).unwrap();
    started_run(&elsewhere).await;
    held.notified().await;

    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let view = LocalSession::new(kit.clone(), channel.clone(), commanded());
    let task = tokio::spawn(view.run_with_commands(host, Go { stopped: None }));
    next(&client).await;
    drop(elsewhere);
    other_task.await.unwrap().unwrap();
    let (room, agent) = (RoomId::new("other").unwrap(), config().agent);
    let asker = channel.clone();
    let asked = tokio::spawn(async move {
        let request =
            PermissionRequest::new("Allow it?", "d", Duration::from_secs(30)).with_group("room");
        asker.ask_permission(&room, &agent, request).await
    });
    let permission = loop {
        if let Event::PermissionRequested { permission, .. } = next(&client).await {
            break permission;
        }
    };
    let decide = Command::Decide {
        permission: permission.id,
        decision: Decision::Deny,
    };
    client
        .try_send(Request::new(RequestId::new(3), "decide", "room", decide))
        .unwrap();
    assert_eq!(asked.await.unwrap(), Decision::Deny);
    open.send_replace(true);
    drop(client);
    task.await.unwrap().unwrap();
}

/// A conversation left for one of another group is not reachable from it:
/// no card comes there, only a notice that it waits, naming the host's
/// `/resume` to get back.
#[tokio::test]
async fn an_approval_outside_the_group_only_leaves_a_notice() {
    let kit = RoomKit::new(Default::default());
    let provider = ScriptedProvider::new([ScriptedRound::answering("Done")]);
    let channel = prepare(&kit, provider, Arc::default(), false).await;
    with_room(&kit, &channel, "alone").await;
    let (open, gate) = watch::channel(false);
    let held = Arc::new(Notify::new());
    hold_answers(&kit, gate, held.clone());
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let view = LocalSession::new(kit.clone(), channel.clone(), resumable());
    let task = tokio::spawn(view.run_with_commands(host, Go { stopped: None }));
    next(&client).await;
    client.try_send(request("ask")).unwrap();
    started_run(&client).await;
    held.notified().await;
    client.try_send(go("room", "alone")).unwrap();
    until_snapshot(&client, "alone").await;

    let (room, agent) = (config().room, config().agent);
    let asker = channel.clone();
    let asked = tokio::spawn(async move {
        let request =
            PermissionRequest::new("Allow it?", "d", Duration::from_secs(30)).with_group("room");
        asker.ask_permission(&room, &agent, request).await
    });
    let notice = loop {
        match next(&client).await {
            Event::Notice { text, .. } => break text,
            Event::PermissionRequested { .. } => panic!("A card crossed the group"),
            _ => {}
        }
    };
    assert!(notice.contains("/resume"), "{notice}");
    asked.abort();
    open.send_replace(true);
    drop(client);
    task.await.unwrap().unwrap();
}

/// A request of no group, asked in the room a view left for another room of
/// its group, does not come to the room shown, where that view may not
/// answer it: a notice there says it waits, and it is shown on the view's
/// return, as any request asked for its own room alone.
#[tokio::test]
async fn a_request_of_no_group_in_a_room_left_waits_for_the_view_s_return() {
    let kit = RoomKit::new(Default::default());
    let provider = ScriptedProvider::new([ScriptedRound::answering("Done")]);
    let channel = prepare(&kit, provider, Arc::default(), false).await;
    with_other_room(&kit, &channel).await;
    let (open, gate) = watch::channel(false);
    let held = Arc::new(Notify::new());
    hold_answers(&kit, gate, held.clone());
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let view = LocalSession::new(kit.clone(), channel.clone(), commanded());
    let task = tokio::spawn(view.run_with_commands(host, Go { stopped: None }));
    next(&client).await;
    client.try_send(request("ask")).unwrap();
    started_run(&client).await;
    held.notified().await;
    client.try_send(go("room", "other")).unwrap();
    until_snapshot(&client, "other").await;

    let (room, agent) = (config().room, config().agent);
    let asker = channel.clone();
    let asked = tokio::spawn(async move {
        let request = PermissionRequest::new("Allow it?", "d", Duration::from_secs(30));
        asker.ask_permission(&room, &agent, request).await
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut notices = Vec::new();
    while let Ok(event) = client.try_recv() {
        assert!(
            !matches!(event, Event::PermissionRequested { .. }),
            "A request this view cannot answer is shown: {event:?}"
        );
        if let Event::Notice { text, .. } = event {
            notices.push(text);
        }
    }
    assert!(
        notices.iter().any(
            |text| text.contains("waiting for your approval") && text.contains("open it again")
        ),
        "The room shown hears that the room left waits: {notices:?}"
    );

    client.try_send(go("other", "room")).unwrap();
    let back = until_snapshot(&client, "room").await;
    let permission = back
        .iter()
        .find_map(|event| match event {
            Event::PermissionRequested { permission, .. } => Some(permission.id.clone()),
            _ => None,
        })
        .expect("The request is shown on the view's return");
    let decide = Command::Decide {
        permission,
        decision: Decision::Allow,
    };
    client
        .try_send(Request::new(RequestId::new(3), "decide", "room", decide))
        .unwrap();
    assert_eq!(asked.await.unwrap(), Decision::Allow);
    open.send_replace(true);
    drop(client);
    task.await.unwrap().unwrap();
}

/// The question `q1`, asked of the person in the view's first room for the
/// run of its agent there.
fn ask_in_first_room(channel: &ConversationChannel) {
    let items = vec![QuestionItem::new(
        "Database",
        "Which database?",
        vec![
            QuestionOption::new("SQLite", ""),
            QuestionOption::new("Postgres", ""),
        ],
    )];
    let request = roomkit_tui_engine::QuestionRequest::new("q1", items);
    assert!(channel.ask_question(&config().room, &config().agent, request));
}

/// A question asked in a conversation the view left, for a room of its
/// group or of another, reaches the room shown as a notice that it waits,
/// never as a card that view could not answer; the card shows on the view's
/// return.
#[tokio::test]
async fn a_question_in_a_room_left_leaves_a_notice_where_the_view_is() {
    for elsewhere in ["other", "alone"] {
        let kit = RoomKit::new(Default::default());
        let provider = ScriptedProvider::new([ScriptedRound::answering("Done")]);
        let channel = prepare(&kit, provider, Arc::default(), false).await;
        with_room(&kit, &channel, elsewhere).await;
        let (open, gate) = watch::channel(false);
        let held = Arc::new(Notify::new());
        hold_answers(&kit, gate, held.clone());
        let (client, host) = connection(NonZeroUsize::new(256).unwrap());
        let view = LocalSession::new(kit.clone(), channel.clone(), commanded());
        let task = tokio::spawn(view.run_with_commands(host, Go { stopped: None }));
        next(&client).await;
        client.try_send(request("ask")).unwrap();
        started_run(&client).await;
        held.notified().await;
        client.try_send(go("room", elsewhere)).unwrap();
        until_snapshot(&client, elsewhere).await;

        ask_in_first_room(&channel);
        let (shown, notice) = loop {
            match next(&client).await {
                Event::Notice {
                    error: false,
                    conversation,
                    text,
                } => break (conversation, text),
                Event::QuestionAsked { .. } => panic!("A card crossed rooms ({elsewhere})"),
                _ => {}
            }
        };
        assert_eq!(shown.as_str(), elsewhere);
        assert!(
            notice.contains("asks you a question") && notice.contains("open it again"),
            "{elsewhere}: {notice}"
        );

        client.try_send(go(elsewhere, "room")).unwrap();
        let back = until_snapshot(&client, "room").await;
        assert!(
            back.iter().any(|event| matches!(event, Event::QuestionAsked { question, .. } if question.id.as_str() == "q1")),
            "{elsewhere}: the question is shown on the view's return: {back:?}"
        );
        open.send_replace(true);
        drop(client);
        task.await.unwrap().unwrap();
    }
}

/// The view leaves a room of its group where its agent works for a room of
/// another group. A question and an approval of no group asked there each
/// give the room shown one notice, and both cards show on the view's return.
#[tokio::test]
async fn a_room_left_for_another_group_tells_each_ask_once() {
    let kit = RoomKit::new(Default::default());
    let provider = ScriptedProvider::new([ScriptedRound::answering("Done")]);
    let channel = prepare(&kit, provider, Arc::default(), false).await;
    with_other_room(&kit, &channel).await;
    with_room(&kit, &channel, "alone").await;
    let (open, gate) = watch::channel(false);
    let held = Arc::new(Notify::new());
    hold_answers(&kit, gate, held.clone());
    let (client, host) = connection(NonZeroUsize::new(256).unwrap());
    let view = LocalSession::new(kit.clone(), channel.clone(), commanded());
    let task = tokio::spawn(view.run_with_commands(host, Go { stopped: None }));
    next(&client).await;
    client.try_send(go("room", "other")).unwrap();
    until_snapshot(&client, "other").await;
    let mut ask = request("ask");
    ask.conversation = "other".into();
    client.try_send(ask).unwrap();
    started_run(&client).await;
    held.notified().await;
    client.try_send(go("other", "alone")).unwrap();
    until_snapshot(&client, "alone").await;

    let other = RoomId::new("other").unwrap();
    let items = vec![QuestionItem::new(
        "Database",
        "Which database?",
        vec![QuestionOption::new("SQLite", "")],
    )];
    let question = roomkit_tui_engine::QuestionRequest::new("q1", items);
    assert!(channel.ask_question(&other, &config().agent, question));
    let (room, agent, asker) = (other.clone(), config().agent, channel.clone());
    let asked = tokio::spawn(async move {
        let request = PermissionRequest::new("Allow it?", "d", Duration::from_secs(30));
        asker.ask_permission(&room, &agent, request).await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut notices = Vec::new();
    while let Ok(event) = client.try_recv() {
        match event {
            Event::Notice { text, .. } => notices.push(text),
            Event::QuestionAsked { .. } | Event::PermissionRequested { .. } => {
                panic!("A card crossed rooms: {event:?}")
            }
            _ => {}
        }
    }
    assert_eq!(notices.len(), 2, "One notice per ask: {notices:?}");
    assert!(
        notices
            .iter()
            .any(|text| text.contains("asks you a question"))
    );
    assert!(
        notices
            .iter()
            .any(|text| text.contains("waiting for your approval"))
    );

    client.try_send(go("alone", "other")).unwrap();
    let back = until_snapshot(&client, "other").await;
    assert!(
        back.iter()
            .any(|event| matches!(event, Event::QuestionAsked { .. })),
        "{back:?}"
    );
    assert!(
        back.iter()
            .any(|event| matches!(event, Event::PermissionRequested { .. })),
        "{back:?}"
    );
    asked.abort();
    open.send_replace(true);
    drop(client);
    task.await.unwrap().unwrap();
}
