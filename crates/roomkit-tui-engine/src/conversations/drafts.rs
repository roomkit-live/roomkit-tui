//! Persist the outcome of a repeated New conversation request.
use roomkit::model::{EventType, RoomId};
use roomkit::store::GetEventCountOptions;
use roomkit::{ConversationStore, EventFilter, RoomKit, RoomKitError};
use sha2::{Digest, Sha256};
use std::fmt::Write;

/// The current empty draft, or a stable destination to create and bind under
/// the host's ownership rules. Retrying the same operation reuses its identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DraftTarget {
    /// Keep the draft already displayed.
    Current,
    /// Create or complete this destination.
    Open(RoomId),
}

/// Whether only channel bindings exist. A host may supply a private activity
/// key to count an audio-only interaction as a conversation.
pub async fn is_empty<S: ConversationStore>(
    kit: &RoomKit<S>,
    room: &RoomId,
    activity_key: Option<&str>,
) -> Result<bool, RoomKitError> {
    let count = kit
        .store()
        .get_event_count(
            room,
            GetEventCountOptions {
                event_filter: Some(EventFilter {
                    exclude_types: Some(vec![
                        EventType::ChannelAttached,
                        EventType::ChannelDetached,
                    ]),
                    include_blocked: true,
                    ..Default::default()
                }),
            },
        )
        .await?;
    if count != 0 {
        return Ok(false);
    }
    match activity_key {
        Some(key) => Ok(kit.store().get_private_state(room, key).await?.is_none()),
        None => Ok(true),
    }
}

/// Resolve New while the caller owns the source room. `receipt_prefix` is the
/// host's durable private-state namespace. A replay that kept an empty draft
/// still keeps it after a message arrives or the host restarts.
pub async fn draft_target<S: ConversationStore>(
    kit: &RoomKit<S>,
    current: &RoomId,
    operation: &str,
    fresh: bool,
    receipt_prefix: &str,
    activity_key: Option<&str>,
) -> Result<DraftTarget, RoomKitError> {
    // The encoding and prefix length are durable across existing desktop and terminal clients.
    let identity = serde_json::json!([current.as_str(), operation]).to_string();
    let mut name = String::from("session-");
    for byte in Sha256::digest(identity.as_bytes()) {
        let _ = write!(name, "{byte:02x}");
    }
    let key = format!("{receipt_prefix}{name}");
    if kit
        .store()
        .get_private_state(current, &key)
        .await?
        .is_some_and(|state| state.get("kept").and_then(serde_json::Value::as_bool) == Some(true))
    {
        return Ok(DraftTarget::Current);
    }
    if !fresh && is_empty(kit, current, activity_key).await? {
        let state = [("kept".into(), serde_json::Value::Bool(true))]
            .into_iter()
            .collect();
        kit.store()
            .set_private_state(current, &key, Some(state))
            .await?;
        return Ok(DraftTarget::Current);
    }
    name.truncate(48);
    Ok(DraftTarget::Open(RoomId::new(name)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use roomkit::CreateRoomOptions;

    #[tokio::test]
    #[allow(clippy::unwrap_used, reason = "durable identity fixture")]
    async fn a_replayed_new_keeps_the_original_empty_draft_after_voice_activity() {
        let kit = RoomKit::new(Default::default());
        let id = RoomId::new("main").unwrap();
        kit.create_room(CreateRoomOptions {
            room_id: Some(id.clone()),
            ..Default::default()
        })
        .await
        .unwrap();
        let target = |operation| draft_target(&kit, &id, operation, false, "new:", Some("voice"));
        assert_eq!(target("first").await.unwrap(), DraftTarget::Current);
        kit.store()
            .set_private_state(&id, "voice", Some(Default::default()))
            .await
            .unwrap();
        assert_eq!(target("first").await.unwrap(), DraftTarget::Current);
        // Existing clients hash compact JSON ["main","second"] and retain 40 hex digits.
        assert_eq!(
            target("second").await.unwrap(),
            DraftTarget::Open(
                RoomId::new("session-8deaaf3f9102a43ac4116de8f989dbe904ec03d4").unwrap()
            )
        );
        kit.close().await.unwrap();
    }
}
