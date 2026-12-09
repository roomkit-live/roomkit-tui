use super::*;

fn french(code: &str) -> Option<String> {
    (code != "provider_overloaded").then(|| format!("En français : {code}"))
}

/// A refused message, a cut answer, an empty one and a provider's failure
/// reach the view in the host's words, or in the built-in ones it keeps.
#[tokio::test]
async fn failures_are_told_in_the_host_s_words() {
    let kit = RoomKit::new(Default::default());
    let failing = |message: &str| ScriptedRound::answering("").failing(message);
    let provider = NamedProvider(ScriptedProvider::new([
        ScriptedRound::answering("Cut").with_finish_reason(FinishReason::Length),
        ScriptedRound::answering(""),
        failing("private words"),
        failing("overloaded_error"),
    ]));
    let agent = config().agent;
    let options = AiChannelOptions::default();
    kit.register_channel(AiChannel::new(agent.clone(), provider, options).unwrap())
        .unwrap();
    let channel =
        ConversationChannel::new(ChannelId::new("console").unwrap()).with_failure_wording(french);
    kit.register_channel(channel.clone()).unwrap();
    let room = config().room;
    let options = CreateRoomOptions {
        room_id: Some(room.clone()),
        ..Default::default()
    };
    kit.create_room(options).await.unwrap();
    for id in [channel.id(), &agent] {
        kit.attach_channel(&room, id, Default::default())
            .await
            .unwrap();
    }
    let (client, host) = connection(NonZeroUsize::new(128).unwrap());
    let task = tokio::spawn(LocalSession::new(kit.clone(), channel, config()).run(host));
    next(&client).await;
    let told = async |operation: &str| {
        client.try_send(request(operation)).unwrap();
        let events = collect_operation(&client).await;
        let notices = events.into_iter().filter_map(|event| match event {
            Event::Notice { text, .. } => Some(text),
            _ => None,
        });
        notices.collect::<Vec<_>>()
    };
    assert_eq!(told("cut").await, ["En français : token_limit"]);
    let empty = ["En français : provider_empty_response"];
    assert_eq!(told("empty").await, empty);
    let failed = ["En français : provider_failed"];
    assert_eq!(told("failed").await, failed);
    let kept = told("overloaded").await;
    assert!(
        kept.len() == 1 && kept[0].starts_with("The provider is overloaded"),
        "{kept:?}"
    );

    kit.hook(
        roomkit::HookTrigger::BeforeBroadcast,
        |_: roomkit::model::RoomEvent, _| async {
            Ok(roomkit::model::HookResult::block("No", Default::default()))
        },
        hook_options("refuse"),
    )
    .unwrap();
    assert_eq!(told("refused").await, ["En français : message_blocked"]);
    drop(client);
    task.await.unwrap().unwrap();
}
