//! Coordinate manual names and asynchronous model suggestions for an owned room.
use super::{TitleError, parse_title};
use roomkit::{ConversationStore, RoomKit, StoreError, model::RoomId};
use std::{
    collections::HashMap,
    fmt,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::sync::watch;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

type Suggestion = Pin<Box<dyn Future<Output = Result<Option<String>, TitleError>> + Send>>;

type OnError = Box<dyn FnOnce(&RoomId, TitleError) + Send>;

struct Proposal {
    suggestion: Suggestion,
    on_error: OnError,
}

/// Read a conversation's display title from the host's private-state key. An
/// invalid historical title has the same display fallback as an unnamed room.
pub async fn read_title<S: ConversationStore>(
    store: &S,
    room: &RoomId,
    key: &str,
) -> Result<Option<String>, StoreError> {
    let state = store.get_private_state(room, key).await?;
    Ok(state.and_then(|s| parse_title(s.get("name")?.as_str()?).ok()))
}

/// Shared naming state for one store and its process-owned rooms. Hosts with
/// multiple processes acquire ownership of a room before writing its title.
pub struct ConversationTitles<S: ConversationStore> {
    kit: RoomKit<S>,
    key: String,
    timeout: Duration,
    changes: watch::Sender<()>,
    known: Mutex<HashMap<RoomId, String>>,
    queued: Mutex<HashMap<RoomId, Option<Proposal>>>,
    write: tokio::sync::Mutex<()>,
    stop: CancellationToken,
    tasks: TaskTracker,
}

impl<S: ConversationStore> fmt::Debug for ConversationTitles<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConversationTitles")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl<S: ConversationStore> ConversationTitles<S> {
    /// Use the host's stable storage key, generation deadline and catalogue refresh signal.
    pub fn new(
        kit: RoomKit<S>,
        key: impl Into<String>,
        timeout: Duration,
        changes: watch::Sender<()>,
    ) -> Self {
        Self {
            kit,
            key: key.into(),
            timeout,
            changes,
            known: Mutex::default(),
            queued: Mutex::default(),
            write: Default::default(),
            stop: CancellationToken::new(),
            tasks: TaskTracker::new(),
        }
    }

    /// Most recent title this service read or committed.
    pub fn cached(&self, room: &RoomId) -> Option<String> {
        lock(&self.known).get(room).cloned()
    }

    /// Whether a title request is pending for this room.
    pub fn generating(&self, room: &RoomId) -> bool {
        lock(&self.queued).contains_key(room)
    }

    /// Drop the cached name after an idle room has been deleted.
    pub fn forget(&self, room: &RoomId) {
        lock(&self.known).remove(room);
    }

    /// Check whether the room already has a title before selecting a provider.
    pub async fn has_title(&self, room: &RoomId) -> Result<bool, TitleError> {
        if lock(&self.known).contains_key(room) {
            return Ok(true);
        }
        if let Some(value) = read_title(self.kit.store(), room, &self.key)
            .await
            .map_err(|_| TitleError::Read)?
        {
            lock(&self.known).entry(room.clone()).or_insert(value);
            return Ok(true);
        }
        Ok(false)
    }

    /// Persist a human-selected title and notify observers after the write succeeds.
    pub async fn rename(&self, room: &RoomId, title: &str) -> Result<(), TitleError> {
        let title = parse_title(title)?;
        let _guard = self.write.lock().await;
        self.persist(room, title).await
    }

    async fn persist(&self, room: &RoomId, title: String) -> Result<(), TitleError> {
        let state = [("name".into(), serde_json::Value::String(title.clone()))]
            .into_iter()
            .collect();
        self.kit
            .store()
            .set_private_state(room, &self.key, Some(state))
            .await
            .map_err(|_| TitleError::Write)?;
        lock(&self.known).insert(room.clone(), title);
        self.changes.send_replace(());
        Ok(())
    }

    /// Schedule a lazy suggestion. A room runs one model request at a time and keeps
    /// its latest waiting suggestion when an earlier prompt supplied too little context.
    pub fn suggest(
        self: &Arc<Self>,
        room: RoomId,
        suggestion: impl Future<Output = Result<Option<String>, TitleError>> + Send + 'static,
        on_error: impl FnOnce(&RoomId, TitleError) + Send + 'static,
    ) {
        use std::collections::hash_map::Entry;
        let mut queue = lock(&self.queued);
        if self.stop.is_cancelled() {
            return;
        }
        let mut next = Proposal {
            suggestion: Box::pin(suggestion),
            on_error: Box::new(on_error),
        };
        match queue.entry(room.clone()) {
            Entry::Occupied(mut pending) => {
                pending.insert(Some(next));
                return;
            }
            Entry::Vacant(entry) => {
                entry.insert(None);
            }
        }
        let this = Arc::clone(self);
        self.tasks.spawn(async move {
            loop {
                if let Err(error) = this.apply(&room, next.suggestion).await {
                    (next.on_error)(&room, error);
                }
                let mut queue = lock(&this.queued);
                match queue.get_mut(&room).and_then(Option::take) {
                    Some(more) if !this.stop.is_cancelled() => next = more,
                    _ => {
                        queue.remove(&room);
                        break;
                    }
                }
            }
        });
    }

    async fn apply(&self, room: &RoomId, suggestion: Suggestion) -> Result<(), TitleError> {
        if self.has_title(room).await? {
            return Ok(());
        }
        let proposed = tokio::select! {
            biased;
            () = self.stop.cancelled() => return Ok(()),
            result = tokio::time::timeout(self.timeout, suggestion) => result.map_err(|_| TitleError::Timeout)??,
        };
        if let Some(title) = proposed {
            let _guard = self.write.lock().await;
            if !self.has_title(room).await? {
                self.persist(room, parse_title(&title)?).await?;
            }
        }
        Ok(())
    }

    /// Cancel outstanding generation, finish committed writes and join the workers.
    pub async fn close(&self) {
        {
            let _queue = lock(&self.queued);
            self.stop.cancel();
            self.tasks.close();
        }
        self.tasks.wait().await;
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::panic,
        reason = "test synchronization and assertions"
    )]
    use super::*;
    use roomkit::CreateRoomOptions;
    use tokio::sync::oneshot;

    #[tokio::test]
    async fn a_late_model_suggestion_keeps_the_manual_title() {
        let kit = RoomKit::new(Default::default());
        let room = kit
            .create_room(CreateRoomOptions::default())
            .await
            .unwrap()
            .id;
        let titles = Arc::new(ConversationTitles::new(
            kit.clone(),
            "title",
            Duration::from_secs(30),
            watch::channel(()).0,
        ));
        let (started, waiting) = oneshot::channel();
        let (release, resume) = oneshot::channel();
        titles.suggest(
            room.clone(),
            async move {
                started.send(()).unwrap();
                resume.await.unwrap();
                Ok(Some("Automatic".into()))
            },
            |_, e| panic!("{e}"),
        );
        waiting.await.unwrap();
        titles.rename(&room, "My conversation").await.unwrap();
        release.send(()).unwrap();
        // Wait until the proposal was actually applied before asking to close.
        tokio::time::timeout(Duration::from_secs(5), async {
            while titles.generating(&room) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            read_title(kit.store(), &room, "title")
                .await
                .unwrap()
                .as_deref(),
            Some("My conversation")
        );
        titles.close().await;
        kit.close().await.unwrap();
    }
}
