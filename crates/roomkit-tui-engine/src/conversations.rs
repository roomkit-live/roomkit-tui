//! Conversation history and titles shared by native and terminal hosts.

mod drafts;
mod naming;
mod titles;

pub use drafts::{DraftTarget, draft_target, is_empty};
pub use naming::{TitleError, generate_title, parse_title, reorders_text};
pub use titles::{ConversationTitles, read_title};

use roomkit::model::{Access, ChannelId, Room, RoomContext, RoomId, RoomStatus, Timestamp};
use roomkit::store::FindRoomIdsByChannelOptions;
use roomkit::{
    ConversationStore, GetRoomOptions, GetTimelineOptions, ListBindingsOptions, RoomFilter,
    RoomKit, RoomKitError,
};

/// Active rooms attached to this channel. Hosts apply their organization and
/// product filters and check read access before displaying an entry.
pub async fn active_rooms<S: ConversationStore>(
    kit: &RoomKit<S>,
    channel: &ChannelId,
) -> Result<Vec<Room>, RoomKitError> {
    let store = kit.store();
    let options = FindRoomIdsByChannelOptions {
        room_filter: Some(RoomFilter {
            statuses: Some(vec![RoomStatus::Active]),
            ..Default::default()
        }),
        limit: usize::try_from(i64::MAX).unwrap_or(usize::MAX),
        group: None,
    };
    let mut rooms = Vec::new();
    for id in store.find_room_ids_by_channel(channel, options).await? {
        if let Some(room) = store.get_room(&id).await? {
            rooms.push(room);
        }
    }
    Ok(rooms)
}

/// Latest message or room update, for ordering a conversation catalogue.
pub fn last_activity(room: &Room) -> Timestamp {
    room.timers
        .last_activity_at
        .map_or(room.updated_at, |active| active.max(room.updated_at))
}

/// Look up an existing room in the host's scope. An inactive room returns
/// `None`; a missing room and a failed store read keep their distinct errors.
/// The host still authorizes the selected agent and channel before attachment.
pub async fn for_resume<S: ConversationStore>(
    kit: &RoomKit<S>,
    id: &RoomId,
    organization: Option<String>,
) -> Result<Option<Room>, RoomKitError> {
    let room = kit
        .get_room(
            id,
            GetRoomOptions {
                organization_id: organization.clone(),
            },
        )
        .await?;
    Ok((room.status == RoomStatus::Active && room.organization_id == organization).then_some(room))
}

/// Load the bindings and recent timeline for a readable catalogue entry.
/// Expose only events this channel may display.
async fn readable_context<S: ConversationStore>(
    kit: &RoomKit<S>,
    room: Room,
    channel: &ChannelId,
    organization: Option<String>,
    limit: u64,
) -> Result<Option<RoomContext>, RoomKitError> {
    if room.organization_id != organization {
        return Ok(None);
    }
    let bindings = kit
        .list_bindings(
            &room.id,
            ListBindingsOptions {
                organization_id: organization.clone(),
            },
        )
        .await?;
    if !bindings.iter().any(|binding| {
        &binding.channel_id == channel
            && matches!(binding.access, Access::ReadOnly | Access::ReadWrite)
    }) {
        return Ok(None);
    }
    let mut context = RoomContext::new(room);
    context.bindings = bindings;
    if limit > 0 {
        context.recent_events = kit
            .get_timeline(
                &context.room.id,
                GetTimelineOptions {
                    limit,
                    organization_id: organization,
                    ..Default::default()
                },
            )
            .await?;
        context.recent_events = roomkit::visible_events(&context, channel);
    }
    Ok(Some(context))
}

/// Selection and preview size for the history menu or the desktop sidebar.
#[derive(Clone, Copy, Debug)]
pub struct HistoryOptions<'a> {
    /// Keep the displayed room even if it is empty or outside the newest page.
    pub include_current: bool,
    /// Maximum number of ordinary entries.
    pub limit: usize,
    /// Number of recent events loaded for a preview.
    pub preview_events: u64,
    /// Optional durable mark that counts as activity in an audio-only room.
    pub activity_key: Option<&'a str>,
}

/// List readable conversations in the view's organization, newest first. The
/// host selects which room kinds belong to this catalogue and how to label
/// visible events. Each entry has passed the channel read check.
pub async fn history<S, T, E, F>(
    kit: &RoomKit<S>,
    channel: &ChannelId,
    view: &crate::SessionConfig,
    options: HistoryOptions<'_>,
    include: impl Fn(&Room) -> bool,
    mut entry: impl FnMut(RoomContext) -> F,
) -> Result<Vec<T>, E>
where
    S: ConversationStore,
    E: From<RoomKitError>,
    F: Future<Output = Result<T, E>>,
{
    let mut rooms = active_rooms(kit, channel).await?;
    rooms.retain(|room| {
        room.organization_id == view.organization
            && (options.include_current || room.id != view.room)
            && include(room)
    });
    rooms.sort_by(|a, b| {
        last_activity(b)
            .cmp(&last_activity(a))
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut entries = Vec::new();
    let mut need_current = options.include_current;
    for room in rooms {
        let current = room.id == view.room;
        if entries.len() >= options.limit {
            if !need_current {
                break;
            }
            if !current {
                continue;
            }
        }
        need_current &= !current;
        let readable = async {
            let Some(context) = readable_context(
                kit,
                room,
                channel,
                view.organization.clone(),
                options.preview_events,
            )
            .await?
            else {
                return Ok(None);
            };
            if !current && is_empty(kit, &context.room.id, options.activity_key).await? {
                return Ok(None);
            }
            Ok(Some(context))
        }
        .await;
        match readable {
            Ok(Some(context)) => entries.push(entry(context).await?),
            Ok(None) | Err(RoomKitError::RoomNotFound(_)) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(entries)
}
