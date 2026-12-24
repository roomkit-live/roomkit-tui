#![allow(clippy::unwrap_used, reason = "Test fixtures fail on invalid state")]
use super::*;

#[test]
fn activity_details_toggle_with_f2_and_reject_stale_mouse_targets() {
    let (mut session, client, _host) = fixture(false);
    session.insert("Unsent draft");
    let tool = |id: &str, name: &str| Event::Item {
        conversation: "room".into(),
        item: Item::Tool {
            actor: "agent".into(),
            run: "run".into(),
            call: ToolCall::new(id, name, serde_json::json!({}), ToolState::Succeeded)
                .with_intent("Looking up a record")
                .with_text("result"),
        },
    };
    session.apply(tool("call", "lookup"));
    session.apply(Event::Item {
        conversation: "room".into(),
        item: Item::Message(roomkit_tui_protocol::Message::new(
            "middle",
            "agent",
            "A new sequence",
        )),
    });
    for index in 0..20 {
        session.apply(tool(&format!("later-{index}"), "another_action"));
    }
    for expected in [true, false] {
        handle_key(
            &mut session,
            &client,
            key(KeyCode::F(2)),
            Duration::ZERO,
            true,
        );
        assert_eq!(session.details_expanded(), expected);
    }
    session.apply(Event::RunStarted {
        conversation: "room".into(),
        run: "new-run".into(),
        answers: None,
    });
    session.apply(Event::TextDelta {
        conversation: "room".into(),
        message: "latest".into(),
        actor: "agent".into(),
        run: "new-run".into(),
        text: format!("{}RESPONSE_END", "A streamed line\n".repeat(40)),
    });
    let options = UiOptions {
        tool_activity: true,
        ..UiOptions::default()
    };
    let frame = render::screen_with_options(
        &session,
        90,
        20,
        &Renderers::default(),
        &options,
        Duration::ZERO,
    );
    assert!(
        frame.lines.join("\n").contains("RESPONSE_END"),
        "Closing details resumes following new messages: {:?}",
        frame.lines
    );
    let mut target = render::ToolTarget {
        conversation: "room".into(),
        row: 0,
        start: 0,
        end: 10,
        actor: "agent".into(),
        run: "run".into(),
        call: "call".into(),
    };
    session.toggle_activity_target(&target);
    assert!(session.details_expanded());
    let frame = render::screen_with_options(
        &session,
        90,
        20,
        &Renderers::default(),
        &options,
        Duration::ZERO,
    );
    assert!(
        frame.lines.join("\n").contains("lookup"),
        "The selected old call stays in view"
    );
    target.run = "another-run".into();
    session.toggle_activity_target(&target);
    assert!(session.details_expanded());
    target.run = "run".into();
    target.conversation = "another-room".into();
    session.toggle_activity_target(&target);
    assert!(session.details_expanded());
    assert_eq!(session.draft(), "Unsent draft");
}

#[test]
fn permission_choices_capture_keys_and_never_submit_the_preserved_draft() {
    let (mut session, client, host) = fixture(true);
    request_permission(&mut session, "p", Duration::ZERO);
    session.insert("Unsent draft");
    let armed = APPROVAL_ARMING_DELAY;
    for code in [
        KeyCode::Char('x'),
        KeyCode::Down,
        KeyCode::Enter,
        KeyCode::Enter,
    ] {
        press(&mut session, &client, key(code), armed);
    }
    assert!(matches!(
        host.try_recv().unwrap().command,
        Command::Decide {
            decision: Decision::Deny,
            ..
        }
    ));
    assert!(
        host.try_recv().is_err(),
        "No duplicate decision or submitted draft"
    );
    assert_eq!(session.draft(), "Unsent draft");
    press(&mut session, &client, escape(), armed);
    assert!(matches!(
        host.try_recv().unwrap().command,
        Command::Interrupt { .. }
    ));
}

use crate::session::APPROVAL_ARMING_DELAY;

#[test]
fn a_new_approval_card_ignores_decisions_until_it_could_be_read() {
    let (mut session, client, host) = fixture(true);
    session.insert("typing a message");
    let shown = Duration::from_secs(10);
    request_permission(&mut session, "p", shown);
    press(
        &mut session,
        &client,
        key(KeyCode::Enter),
        shown + Duration::from_millis(10),
    );
    let ctrl_y = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL);
    press(
        &mut session,
        &client,
        ctrl_y,
        shown + Duration::from_millis(100),
    );
    assert!(host.try_recv().is_err(), "A decision was accepted unseen");
    assert_eq!(session.draft(), "typing a message");
    press(&mut session, &client, ctrl_y, shown + APPROVAL_ARMING_DELAY);
    assert!(matches!(
        host.try_recv().unwrap().command,
        Command::Decide {
            decision: Decision::Allow,
            ..
        }
    ));
    // The next card in line is disarmed again when it replaces the first.
    request_permission(&mut session, "q", shown + Duration::from_secs(1));
    let next = shown + Duration::from_secs(2);
    session.apply_at(
        Event::PermissionResolved {
            conversation: "room".into(),
            permission: "p".into(),
        },
        next,
    );
    press(
        &mut session,
        &client,
        key(KeyCode::Enter),
        next + Duration::from_millis(50),
    );
    assert!(
        host.try_recv().is_err(),
        "The second card was answered unseen"
    );
}

#[test]
fn shift_tab_changes_the_mode_only_from_the_composer() {
    let (mut session, client, host) = fixture(true);
    session.snapshot.as_mut().unwrap().mode = Some(ModeState::new(
        "action",
        "ask",
        vec![Choice::new("ask", "Ask"), Choice::new("auto", "Auto")],
    ));
    let back_tab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT);
    request_permission(&mut session, "p", Duration::ZERO);
    press(&mut session, &client, back_tab, Duration::from_secs(5));
    assert!(
        host.try_recv().is_err(),
        "The mode changed during a decision"
    );
    assert_eq!(
        session.permission_choice, 1,
        "Shift+Tab moves between choices"
    );
    session.apply(Event::PermissionResolved {
        conversation: "room".into(),
        permission: "p".into(),
    });
    session
        .snapshot
        .as_mut()
        .unwrap()
        .commands
        .push(CommandSpec::new("another", "Another"));
    session.insert("/");
    assert!(session.menu().is_visible());
    let last = session.menu().entries().len() - 1;
    press(&mut session, &client, back_tab, Duration::from_secs(5));
    assert_eq!(
        session.menu().selected(),
        last,
        "Shift+Tab moves up the menu"
    );
    assert!(host.try_recv().is_err(), "The mode changed from the menu");
    session.dismiss_completions();
    press(&mut session, &client, back_tab, Duration::from_secs(5));
    assert!(matches!(
        host.try_recv().unwrap().command,
        Command::Invoke { name, arguments } if name == "action" && arguments == "auto"
    ));
}

/// With nothing being written, Alt+arrows ask the host for the next related
/// room, one request at a time; a host that offers none is asked nothing.
#[test]
fn alt_arrows_move_between_related_rooms_with_an_empty_composer() {
    let (mut session, client, host) = fixture(false);
    let alt = |code| KeyEvent::new(code, KeyModifiers::ALT);
    press(&mut session, &client, alt(KeyCode::Right), Duration::ZERO);
    assert!(
        host.try_recv().is_err(),
        "This host offers no related rooms"
    );

    session.snapshot.as_mut().unwrap().cycle_command = Some("tasks".into());
    press(&mut session, &client, alt(KeyCode::Right), Duration::ZERO);
    let sent = host.try_recv().unwrap();
    assert_eq!(
        sent.command,
        Command::Invoke {
            name: "tasks".into(),
            arguments: "next".into()
        }
    );
    press(&mut session, &client, alt(KeyCode::Right), Duration::ZERO);
    assert!(host.try_recv().is_err(), "One request at a time");
    session.apply(Event::Reply {
        request: sent.id,
        error: None,
    });
    press(&mut session, &client, alt(KeyCode::Left), Duration::ZERO);
    assert_eq!(
        host.try_recv().unwrap().command,
        Command::Invoke {
            name: "tasks".into(),
            arguments: "previous".into()
        }
    );

    // While writing, the arrows stay the editor's.
    session.insert("draft");
    press(&mut session, &client, alt(KeyCode::Right), Duration::ZERO);
    assert!(host.try_recv().is_err());
}

/// Where stopping the run stops more than the turn, Ctrl+S sends the message
/// as Enter does instead of cutting what runs.
#[test]
fn a_message_never_cuts_a_run_the_host_says_it_must_not() {
    let (mut session, client, host) = fixture(false);
    session.snapshot.as_mut().unwrap().can_cut_to_send = false;
    let conversation = session.snapshot.as_ref().unwrap().conversation.clone();
    session.apply(Event::RunStarted {
        conversation,
        run: "worker-run".into(),
        answers: None,
    });
    assert!(session.snapshot.as_ref().unwrap().active_run.is_some());
    session.insert("Look at the tests too");
    let send_now = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    press(&mut session, &client, send_now, Duration::ZERO);
    assert!(
        !host
            .try_recv()
            .is_ok_and(|sent| matches!(sent.command, Command::Interrupt { .. })),
        "Ctrl+S cut the run"
    );
}

/// An image waiting in the composer stays there: an empty text is not an
/// empty composer.
#[test]
fn alt_arrows_leave_an_image_waiting_in_the_composer() {
    let (mut session, client, host) = fixture(false);
    let snapshot = session.snapshot.as_mut().unwrap();
    snapshot.can_attach_images = true;
    snapshot.cycle_command = Some("tasks".into());
    let image = roomkit_tui_protocol::ImageUpload::png("clipboard.png", "AQIDBA==", 1, 1);
    session.add_image(image).unwrap();
    let alt_right = KeyEvent::new(KeyCode::Right, KeyModifiers::ALT);
    press(&mut session, &client, alt_right, Duration::ZERO);
    assert!(host.try_recv().is_err());
    assert_eq!(session.images().len(), 1);
}

/// A card asked in room `origin`, on screen since time zero.
fn card_from(session: &mut Session, origin: &str) {
    let snapshot = session.snapshot.as_mut().unwrap();
    snapshot.cycle_command = Some("tasks".into());
    let conversation = snapshot.conversation.clone();
    let permission = Permission::new("p1", "review", "worker-run", "Review asks", "write a file")
        .with_origin(origin);
    session.apply(Event::PermissionRequested {
        conversation,
        permission,
    });
    draw(session, Duration::ZERO);
}

/// A card asked in another room shows here though its run is not this view's;
/// Esc refuses that one action, and `o` asks for its room.
#[test]
fn a_card_from_another_room_is_refused_or_followed_from_here() {
    let (mut session, client, host) = fixture(false);
    card_from(&mut session, "room-b");
    assert_eq!(session.permissions().len(), 1);
    let armed = APPROVAL_ARMING_DELAY;

    press(&mut session, &client, key(KeyCode::Char('o')), armed);
    let opened = host.try_recv().unwrap();
    assert_eq!(
        opened.command,
        Command::Invoke {
            name: "tasks".into(),
            arguments: "open room-b".into()
        }
    );
    session.apply(Event::Reply {
        request: opened.id,
        error: None,
    });

    press(&mut session, &client, key(KeyCode::Esc), armed);
    let refused = host.try_recv().unwrap();
    assert!(
        matches!(
            refused.command,
            Command::Decide {
                decision: Decision::Deny,
                ..
            }
        ),
        "{refused:?}"
    );
}

/// Keys typed for the composer answer nothing before the card can be read.
#[test]
fn a_card_from_another_room_takes_no_key_before_it_can_be_read() {
    let (mut session, client, host) = fixture(false);
    card_from(&mut session, "room-b");
    for code in [KeyCode::Char('o'), KeyCode::Esc] {
        press(&mut session, &client, key(code), Duration::ZERO);
    }
    assert!(host.try_recv().is_err());
}

/// A card from elsewhere starts on Refuse: Enter, typed for the composer once
/// the card can be read, must not approve it.
#[test]
fn enter_on_a_card_from_another_room_refuses_it_by_default() {
    let (mut session, client, host) = fixture(false);
    card_from(&mut session, "room-b");
    press(
        &mut session,
        &client,
        key(KeyCode::Enter),
        APPROVAL_ARMING_DELAY,
    );
    assert!(matches!(
        host.try_recv().unwrap().command,
        Command::Decide {
            decision: Decision::Deny,
            ..
        }
    ));
}

/// Something being written would follow the person to the agent's room.
#[test]
fn a_draft_keeps_o_from_opening_the_card_s_room() {
    let (mut session, client, host) = fixture(false);
    card_from(&mut session, "room-b");
    session.insert("Hell");
    press(
        &mut session,
        &client,
        key(KeyCode::Char('o')),
        APPROVAL_ARMING_DELAY,
    );
    assert!(host.try_recv().is_err());
}

/// In the room of a running task, Esc on a card refuses it: stopping the run
/// would stop the whole task.
#[test]
fn esc_on_a_card_refuses_it_where_stopping_the_run_stops_more() {
    let (mut session, client, host) = fixture(false);
    let here = session.snapshot.as_ref().unwrap().conversation.clone();
    session.snapshot.as_mut().unwrap().can_cut_to_send = false;
    card_from(&mut session, here.as_str());
    press(
        &mut session,
        &client,
        key(KeyCode::Esc),
        APPROVAL_ARMING_DELAY,
    );
    assert!(matches!(
        host.try_recv().unwrap().command,
        Command::Decide {
            decision: Decision::Deny,
            ..
        }
    ));
}

/// A card with no origin still needs its run to be live here.
#[test]
fn a_card_of_a_run_that_is_not_live_is_ignored_without_an_origin() {
    let (mut session, _client, _host) = fixture(false);
    let conversation = session.snapshot.as_ref().unwrap().conversation.clone();
    let permission = Permission::new("p1", "review", "gone-run", "Allow?", "detail");
    session.apply(Event::PermissionRequested {
        conversation,
        permission,
    });
    assert!(session.permissions().is_empty());
}

#[test]
fn alt_v_reads_the_clipboard_only_on_windows() {
    let v = |c, modifiers| KeyEvent::new(KeyCode::Char(c), modifiers);
    let reads = super::super::keys::reads_clipboard;
    assert!(reads(v('v', KeyModifiers::CONTROL)));
    assert_eq!(reads(v('v', KeyModifiers::ALT)), cfg!(windows));
    // With Caps Lock.
    assert_eq!(reads(v('V', KeyModifiers::ALT)), cfg!(windows));
    assert!(!reads(v('v', KeyModifiers::NONE)));
    assert!(!reads(v('b', KeyModifiers::ALT)));
}

#[test]
fn image_removal_and_submission_keep_the_draft_until_host_acknowledgment() {
    let (mut session, client, host) = fixture(false);
    session.snapshot.as_mut().unwrap().can_attach_images = true;
    let image = roomkit_tui_protocol::ImageUpload::png("clipboard.png", "AQIDBA==", 1, 1);
    session.add_image(image.clone()).unwrap();
    press(
        &mut session,
        &client,
        KeyEvent::new(KeyCode::Backspace, KeyModifiers::ALT),
        Duration::ZERO,
    );
    assert!(session.images().is_empty());
    session.add_image(image.clone()).unwrap();
    session.insert("Describe");
    press(&mut session, &client, key(KeyCode::Enter), Duration::ZERO);
    let sent = host.try_recv().unwrap();
    assert!(matches!(sent.command, Command::SubmitImages { .. }));
    assert_eq!(session.draft(), "Describe");
    assert_eq!(session.images().len(), 1);
    press(
        &mut session,
        &client,
        key(KeyCode::Char('c')),
        Duration::ZERO,
    );
    assert_eq!(session.draft(), "Describe");
    session.apply(Event::Reply {
        request: sent.id,
        error: None,
    });
    assert!(session.images().is_empty());
    session.add_image(image).unwrap();
    press(&mut session, &client, ctrl_c(), Duration::ZERO);
    assert!(session.images().is_empty());
}

#[test]
fn sidebar_keyboard_navigation_never_submits_or_edits_the_composer() {
    use roomkit_tui_protocol::{
        SidebarAction, SidebarContent, SidebarEntry, SidebarSection, SidebarSpec, SidebarTone,
    };
    let (mut session, client, host) = fixture(false);
    session.insert("Keep this draft");
    let entries = (0..2)
        .map(|i| {
            SidebarEntry::new(i.to_string())
                .with_tone(SidebarTone::Accent)
                .with_action(SidebarAction::new("action", i.to_string()))
        })
        .collect();
    session.apply(Event::SidebarChanged {
        conversation: "room".into(),
        sidebar: Some(SidebarSpec::new(
            "Details",
            vec![SidebarSection::new(
                "Records",
                SidebarContent::Entries { entries },
            )],
        )),
    });
    session.sidebar.as_mut().unwrap().focused = true;
    for code in [KeyCode::Char('x'), KeyCode::Down, KeyCode::Enter] {
        press(&mut session, &client, key(code), Duration::ZERO);
    }
    let request = host.try_recv().unwrap();
    assert!(
        matches!(request.command, Command::Invoke { name, arguments } if name == "action" && arguments == "1")
    );
    assert_eq!(session.draft(), "Keep this draft");
    assert!(!session.sidebar().unwrap().is_focused());
    session.sidebar.as_mut().unwrap().focused = true;
    press(&mut session, &client, escape(), Duration::ZERO);
    assert!(!session.sidebar().unwrap().is_focused());
    assert!(host.try_recv().is_err());
}

#[test]
fn double_ctrl_c_clears_multiline_drafts_without_submitting_or_losing_history() {
    let (mut session, client, host) = fixture(false);
    session.insert("previous message");
    session.editor.submitted();
    session.insert("unfinished\nsecond line");
    session.editor.history_previous();
    assert!(!press(&mut session, &client, ctrl_c(), Duration::ZERO));
    assert!(session.draft().is_empty());
    session.editor.history_next();
    assert!(session.draft().is_empty(), "Discarded draft resurfaced");
    session.editor.history_previous();
    assert_eq!(session.draft(), "previous message");
    session.editor.history_next();
    assert!(host.try_recv().is_err());
    assert!(press(
        &mut session,
        &client,
        ctrl_c(),
        Duration::from_secs(1)
    ));
}

#[test]
fn quit_hint_expires_once_and_typing_disarms_exit() {
    let (mut session, client, _host) = fixture(false);
    assert!(!press(&mut session, &client, ctrl_c(), Duration::ZERO));
    assert!(session.expire_quit_hint(QUIT_TIMEOUT));
    assert!(!session.expire_quit_hint(QUIT_TIMEOUT));
    assert!(!press(&mut session, &client, ctrl_c(), QUIT_TIMEOUT));
    assert!(!press(
        &mut session,
        &client,
        key(KeyCode::Char('x')),
        QUIT_TIMEOUT
    ));
    assert!(!press(&mut session, &client, ctrl_c(), QUIT_TIMEOUT));
    let mut repeat = ctrl_c();
    repeat.kind = KeyEventKind::Repeat;
    assert!(!press(&mut session, &client, repeat, QUIT_TIMEOUT));
    assert!(press(&mut session, &client, ctrl_c(), QUIT_TIMEOUT));
}

#[test]
fn escape_closes_completion_before_interrupting_and_preserves_the_draft() {
    let (mut session, client, host) = fixture(true);
    session.insert("/act");
    assert!(session.menu().is_visible());
    assert!(!press(&mut session, &client, escape(), Duration::ZERO));
    assert!(!session.menu().is_visible());
    assert!(host.try_recv().is_err());
    assert!(!press(&mut session, &client, escape(), Duration::ZERO));
    assert_eq!(
        host.try_recv().unwrap().command,
        Command::Interrupt { run: "run".into() }
    );
    assert_eq!(session.draft(), "/act");
    assert!(session.interrupting());
    assert!(!press(&mut session, &client, escape(), Duration::ZERO));
    assert!(host.try_recv().is_err(), "Repeated interruption was sent");
    assert!(
        session.active_run().is_some(),
        "Input must not claim engine completion"
    );
    session.apply(Event::RunFinished {
        conversation: "room".into(),
        run: "run".into(),
        outcome: RunOutcome::Interrupted,
    });
    assert!(!session.interrupting());
    assert!(!press(&mut session, &client, escape(), Duration::ZERO));
    assert_eq!(session.draft(), "/act");
}

#[test]
fn ctrl_c_interrupts_once_and_second_press_can_leave_while_stopping() {
    let (mut session, client, host) = fixture(true);
    session.insert("draft");
    assert!(!press(&mut session, &client, ctrl_c(), Duration::ZERO));
    assert!(session.draft().is_empty());
    assert!(matches!(
        host.try_recv().unwrap().command,
        Command::Interrupt { .. }
    ));
    assert!(press(
        &mut session,
        &client,
        ctrl_c(),
        Duration::from_secs(1)
    ));
    assert!(host.try_recv().is_err());
}

#[test]
fn escape_and_ctrl_c_close_a_host_picker_without_cancelling_or_arming_exit() {
    let (mut session, client, host) = fixture(true);
    session.insert("draft");
    for event in [escape(), ctrl_c()] {
        session.picker = Some(crate::ChoicePicker::new(
            "action".into(),
            "Choices".into(),
            vec![],
        ));
        assert!(!press(&mut session, &client, event, Duration::ZERO));
        assert!(session.picker().is_none());
        assert!(session.quit_until.is_none());
        assert_eq!(session.draft(), "draft");
        assert!(host.try_recv().is_err());
    }
}

/// The arming delay counts from the first frame that shows the card, not
/// from the event's arrival: a card hidden behind a mouse selection or an
/// undersized screen is not answered as soon as it appears.
#[test]
fn a_card_is_armed_only_once_a_frame_has_shown_it() {
    let (mut session, client, host) = fixture(true);
    session.apply_at(
        Event::PermissionRequested {
            conversation: "room".into(),
            permission: permission("p"),
        },
        Duration::ZERO,
    );
    let later = Duration::from_secs(5);
    press(&mut session, &client, key(KeyCode::Enter), later);
    assert!(host.try_recv().is_err(), "A card never drawn was answered");
    draw(&mut session, later);
    press(
        &mut session,
        &client,
        key(KeyCode::Enter),
        later + Duration::from_millis(200),
    );
    assert!(host.try_recv().is_err(), "Answered before it could be read");
    press(
        &mut session,
        &client,
        key(KeyCode::Enter),
        later + APPROVAL_ARMING_DELAY,
    );
    assert!(matches!(
        host.try_recv().unwrap().command,
        Command::Decide { .. }
    ));
}

/// Requests of every live run are shown, and Esc on a card interrupts the
/// run that asked, not the earliest run (RMK-1135).
#[test]
fn escape_on_an_approval_card_interrupts_the_run_that_asked() {
    let (mut session, client, host) = fixture(true);
    session.apply(Event::RunStarted {
        conversation: "room".into(),
        run: "sms".into(),
        answers: None,
    });
    session.apply(Event::PermissionRequested {
        conversation: "room".into(),
        permission: Permission::new("send", "agent", "sms", "Send SMS?", "To Carol"),
    });
    draw(&mut session, Duration::ZERO);
    assert!(!press(&mut session, &client, escape(), Duration::ZERO));
    assert_eq!(
        host.try_recv().unwrap().command,
        Command::Interrupt { run: "sms".into() }
    );
}

fn ask(session: &mut Session, at: Duration) {
    use roomkit_tui_protocol::{Question, QuestionItem, QuestionOption};
    let item = QuestionItem::new(
        "Database",
        "Which database?",
        vec![
            QuestionOption::new("SQLite", ""),
            QuestionOption::new("Postgres", ""),
        ],
    );
    session.apply_at(
        Event::QuestionAsked {
            conversation: "room".into(),
            question: Question::new("q", "agent", "run", vec![item]),
        },
        at,
    );
}

fn rendered(session: &Session, cols: u16, rows: u16, at: Duration) -> render::Frame {
    let options = UiOptions::default();
    render::screen_with_options(session, cols, rows, &Renderers::default(), &options, at)
}

/// The terminal refused Enter, Tab and the arrows on a frame without an input
/// cursor or approval targets, taking it for an undersized screen: on a
/// question card, only digits answered, and the arrows did nothing.
#[test]
fn a_question_card_on_screen_takes_the_arrows_and_enter() {
    let (mut session, client, host) = fixture(true);
    ask(&mut session, Duration::ZERO);
    let frame = rendered(&session, 100, 30, Duration::ZERO);
    session.sync(&frame, Duration::ZERO);
    let armed = APPROVAL_ARMING_DELAY;
    for code in [KeyCode::Down, KeyCode::Enter] {
        assert!(!acts_unseen(&frame, &session, key(code)), "{code:?}");
        press(&mut session, &client, key(code), armed);
    }
    let command = host.try_recv().unwrap().command;
    assert!(
        matches!(&command, Command::AnswerQuestion { answers: Some(answers), .. }
            if answers[0].selected == ["Postgres"]),
        "Enter answers the question: {command:?}"
    );
    for code in [KeyCode::Up, KeyCode::Tab, KeyCode::Esc, KeyCode::Char('1')] {
        assert!(!acts_unseen(&frame, &session, key(code)), "{code:?}");
    }
}

/// Where stopping the run would stop more than the turn, Ctrl+C refuses a
/// decision card's request and declines a question card's questions alike.
#[test]
fn ctrl_c_on_a_question_card_declines_where_a_decision_would_be_refused() {
    let (mut session, client, host) = fixture(true);
    ask(&mut session, Duration::ZERO);
    let frame = rendered(&session, 100, 30, Duration::ZERO);
    session.sync(&frame, Duration::ZERO);
    press(&mut session, &client, ctrl_c(), Duration::ZERO);
    assert_eq!(
        host.try_recv().unwrap().command,
        Command::Interrupt { run: "run".into() }
    );

    let (mut session, client, host) = fixture(true);
    session.snapshot.as_mut().unwrap().can_cut_to_send = false;
    ask(&mut session, Duration::ZERO);
    let frame = rendered(&session, 100, 30, Duration::ZERO);
    session.sync(&frame, Duration::ZERO);
    press(&mut session, &client, ctrl_c(), Duration::ZERO);
    let early = host.try_recv().map(|sent| sent.command);
    assert!(early.is_err(), "sent before it could be read: {early:?}");
    press(&mut session, &client, ctrl_c(), APPROVAL_ARMING_DELAY);
    assert_eq!(
        host.try_recv().unwrap().command,
        Command::AnswerQuestion {
            question: "q".into(),
            answers: None,
        }
    );
    assert!(session.question().unwrap().sent);
}

/// A paste into a question's own words past their size limit tells the
/// person, as the composer does.
#[test]
fn a_paste_past_the_answer_limit_tells_the_person() {
    use roomkit_tui_protocol::limits::MAX_QUESTION_ANSWER_BYTES;
    let (mut session, _client, _host) = fixture(true);
    ask(&mut session, Duration::ZERO);
    session.question_mut().unwrap().typing = true;
    paste(&mut session, &"x".repeat(MAX_QUESTION_ANSWER_BYTES + 1));
    assert_eq!(session.question().unwrap().own_words(), "");
    assert_eq!(session.notice(), "Input exceeds the 4 KiB answer limit");
}

/// A card the screen cannot show whole takes no answer, digits and Esc
/// included; quitting still works.
#[test]
fn an_undersized_screen_answers_no_question() {
    let (mut session, _client, _host) = fixture(true);
    ask(&mut session, Duration::ZERO);
    let frame = rendered(&session, 40, 6, Duration::ZERO);
    assert!(frame.question.is_none(), "the card does not fit");
    for code in [
        KeyCode::Char('1'),
        KeyCode::Char(' '),
        KeyCode::Enter,
        KeyCode::Down,
        KeyCode::Esc,
    ] {
        assert!(acts_unseen(&frame, &session, key(code)), "{code:?}");
    }
    assert!(!acts_unseen(&frame, &session, ctrl_c()));
}

/// The composer, a form's field, a question's own words and a picker's
/// filter all edit through one set of keys: these keys write "xaz".
fn edit_a_line(session: &mut Session, client: &Client) {
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    for event in [
        key(KeyCode::Char('a')),
        key(KeyCode::Char('b')),
        key(KeyCode::Home),
        key(KeyCode::Char('x')),
        ctrl('e'),
        key(KeyCode::Char('y')),
        key(KeyCode::Left),
        key(KeyCode::Backspace),
        key(KeyCode::Delete),
        ctrl('a'),
        key(KeyCode::Right),
        key(KeyCode::End),
        key(KeyCode::Char('z')),
    ] {
        press(session, client, event, APPROVAL_ARMING_DELAY);
    }
}

#[test]
fn the_composer_takes_the_shared_editing_keys() {
    let (mut session, client, _host) = fixture(false);
    edit_a_line(&mut session, &client);
    assert_eq!(session.draft(), "xaz");
}

#[test]
fn a_form_field_takes_the_shared_editing_keys() {
    use roomkit_tui_protocol::{FieldKind, FormField, FormSpec};
    let (mut session, client, _host) = fixture(false);
    session.apply(Event::Form {
        conversation: "room".into(),
        form: FormSpec::new(
            "settings",
            "action",
            "Settings",
            vec![FormField::new("label", "Label", FieldKind::Text)],
        ),
    });
    edit_a_line(&mut session, &client);
    assert_eq!(session.form().unwrap().editors[0].text(), "xaz");
}

#[test]
fn a_question_s_own_words_take_the_shared_editing_keys() {
    let (mut session, client, _host) = fixture(true);
    ask(&mut session, Duration::ZERO);
    let frame = rendered(&session, 100, 30, Duration::ZERO);
    session.sync(&frame, Duration::ZERO);
    let own_words = key(KeyCode::Char('3'));
    press(&mut session, &client, own_words, APPROVAL_ARMING_DELAY);
    edit_a_line(&mut session, &client);
    assert_eq!(session.question().unwrap().own_words(), "xaz");
}

#[test]
fn a_picker_s_filter_takes_the_shared_editing_keys() {
    let (mut session, client, _host) = fixture(false);
    let picker = crate::ChoicePicker::new("action".into(), "Choices".into(), vec![]);
    session.picker = Some(picker);
    edit_a_line(&mut session, &client);
    assert_eq!(session.picker().unwrap().filter.text(), "xaz");
}

/// Ctrl+A and Ctrl+E move to the start and the end of the line, as in a shell.
#[test]
fn control_a_and_control_e_move_to_the_line_s_edges() {
    let (mut session, client, _host) = fixture(false);
    let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    for c in "hello".chars() {
        press(&mut session, &client, key(KeyCode::Char(c)), Duration::ZERO);
    }
    press(&mut session, &client, ctrl('a'), Duration::ZERO);
    press(
        &mut session,
        &client,
        key(KeyCode::Char('>')),
        Duration::ZERO,
    );
    press(&mut session, &client, ctrl('e'), Duration::ZERO);
    press(
        &mut session,
        &client,
        key(KeyCode::Char('!')),
        Duration::ZERO,
    );
    assert_eq!(session.draft(), ">hello!");
}

#[test]
fn ctrl_g_toggles_host_voice_without_submitting_a_draft_or_deciding_a_permission() {
    let (mut session, client, host) = fixture(true);
    let key = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL);
    press(&mut session, &client, key, Duration::ZERO);
    assert!(host.try_recv().is_err());

    let mut snapshot = session.snapshot().unwrap().clone();
    snapshot.commands.push(CommandSpec::new("voice", "Talk"));
    session.apply(Event::Snapshot(snapshot));
    session.insert("unfinished draft");
    for kind in [
        KeyEventKind::Press,
        KeyEventKind::Repeat,
        KeyEventKind::Release,
    ] {
        press(
            &mut session,
            &client,
            KeyEvent { kind, ..key },
            Duration::ZERO,
        );
    }
    let expected = Command::Invoke {
        name: "voice".into(),
        arguments: "toggle".into(),
    };
    assert_eq!(host.try_recv().unwrap().command, expected);
    assert!(host.try_recv().is_err());

    request_permission(&mut session, "p", Duration::ZERO);
    press(&mut session, &client, key, Duration::from_secs(1));
    assert_eq!(host.try_recv().unwrap().command, expected);
    assert!(host.try_recv().is_err());
    assert_eq!(session.permissions().len(), 1);
    assert_eq!(session.draft(), "unfinished draft");
}

#[test]
fn a_host_error_has_its_own_rows_and_can_be_paged_and_closed_during_a_run() {
    let (mut session, client, host) = fixture(true);
    session.insert("Unsent draft");
    let message = (1..=12)
        .map(|n| format!("Detail {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    session.apply(Event::Notice {
        conversation: "room".into(),
        text: message,
        error: true,
    });
    session.apply(Event::Notice {
        conversation: "room".into(),
        text: "Saved".into(),
        error: false,
    });
    let screen = |s: &Session| {
        render::screen(s, 66, 24, &Renderers::default())
            .lines
            .join("\n")
    };
    let first = screen(&session);
    assert!(first.contains("Esc close") && first.contains("F3 more") && first.contains("Detail 1"));
    press(&mut session, &client, key(KeyCode::F(3)), Duration::ZERO);
    assert!(screen(&session).contains("Detail 6"));
    press(&mut session, &client, escape(), Duration::ZERO);
    assert!(session.error().is_none());
    assert_eq!(session.notice(), "Saved");
    assert_eq!(session.draft(), "Unsent draft");
    assert!(host.try_recv().is_err());
    assert!(!screen(&session).contains("Esc close"));
}
