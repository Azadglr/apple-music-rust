//! Rate-limited background work for unopened playlists. The foreground
//! always wins. Each response is checked against the listener, the current
//! sidebar generation and edits made since this particular request started.

use super::{fetch_complete, message, App, Message, Playlist, Rows, Task, Update};
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

#[derive(Default)]
pub(super) struct Warmer {
    fingerprint: Option<(u64, Instant)>,
    todo: VecDeque<(String, bool)>,
    current: Option<(String, oneshot::Sender<()>)>,
    failures: u8,
}

impl Warmer {
    pub(super) fn foreground(&mut self, id: &str) {
        if self
            .current
            .as_ref()
            .is_some_and(|(active, _)| active == id)
        {
            self.current = None;
        }
    }

    fn stale(&self) -> bool {
        self.fingerprint
            .is_none_or(|(_, time)| time.elapsed() >= Duration::from_secs(24 * 60 * 60))
    }

    fn changed(&mut self, lists: &[Playlist]) -> bool {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        for p in lists {
            p.id.hash(&mut hash);
            p.modified.hash(&mut hash);
            p.track_count.hash(&mut hash);
        }
        let hash = hash.finish();
        if !self.stale() && self.fingerprint.is_some_and(|(value, _)| value == hash) {
            return false;
        }
        self.fingerprint = Some((hash, Instant::now()));
        self.todo.clear();
        self.current = None;
        self.failures = 0;
        true
    }
}

#[derive(Debug, Clone)]
pub enum Work {
    Planned(Vec<String>),
    Finished {
        id: String,
        retry: bool,
        edits: u64,
        rows: Option<Result<Box<Rows>, ()>>,
    },
}

impl App {
    pub(super) fn plan_warmup(&mut self, changed: bool) -> Task<Message> {
        if self.library_link.blocked() {
            return Task::none();
        }
        let cache = &mut self.library_cache;
        let Some(store) = cache.store.clone() else {
            return Task::none();
        };
        if (!changed && !cache.warmer.stale()) || !cache.warmer.changed(&self.playlists) {
            return Task::none();
        }
        cache.plan = cache.plan.wrapping_add(1);
        let plan = cache.plan;
        let lists = self.playlists.clone();
        let (cancel, cancelled) = oneshot::channel();
        cache.warmer.current = Some((String::new(), cancel));
        Task::perform(
            async move {
                tokio::select! {
                    biased;
                    _=cancelled => Vec::new(),
                    _=tokio::time::sleep(Duration::from_secs(4)) => {
                        tokio::task::spawn_blocking(move || store.plan(lists).into_iter().map(|p|p.id.0).collect()).await.unwrap_or_default()
                    }
                }
            },
            move |ids| message(Update::Warm(plan, Work::Planned(ids))),
        )
    }

    pub(super) fn warmup(&mut self, plan: u64, work: Work) -> Task<Message> {
        let cache = &mut self.library_cache;
        if plan != cache.plan {
            return Task::none();
        }
        let Some(store) = cache.store.as_ref() else {
            return Task::none();
        };
        let warm = &mut cache.warmer;
        warm.current = None;
        if self.library_link.blocked() {
            *warm = Warmer::default();
            return Task::none();
        }
        if store.full() {
            warm.todo.clear();
            return Task::none();
        }
        match work {
            Work::Planned(ids) => {
                warm.todo = ids.into_iter().map(|id| (id, false)).collect();
            }
            Work::Finished {
                id,
                retry,
                edits,
                rows,
            } => {
                let active = self.detail_owner.as_deref() == Some(id.as_str());
                match rows {
                    Some(Ok(rows))
                        if !active
                            && edits == self.playlist_edit_generation
                            && self.playlist_edit_pending == 0
                            && rows.0.id.as_str() == id =>
                    {
                        warm.failures = 0;
                        let (p, tracks) = *rows;
                        store.save(super::Record::Playlist(p, tracks));
                    }
                    Some(result) if !active => {
                        if result.is_err() {
                            warm.failures = warm.failures.saturating_add(1);
                        }
                        if !retry {
                            warm.todo.push_back((id, true));
                        }
                    }
                    _ => {}
                }
            }
        }
        while let Some((id, retry)) = warm.todo.pop_front() {
            if self.detail_owner.as_deref() == Some(id.as_str()) {
                continue;
            }
            let edits = self.playlist_edit_generation;
            let (cancel, cancelled) = oneshot::channel();
            warm.current = Some((id.clone(), cancel));
            let catalog = self.services.catalog.clone_refs();
            let delay = if warm.failures >= 3 {
                warm.failures = 0;
                Duration::from_secs(90)
            } else if retry {
                Duration::from_secs(10)
            } else {
                Duration::from_millis(1200)
            };
            return Task::perform(
                async move {
                    let result = tokio::select! {
                        biased;
                        _=cancelled=>None,
                        answer=async {
                            tokio::time::sleep(delay).await;
                            fetch_complete(&catalog,&id,true).await
                        }=>Some(answer.map(Box::new).map_err(|_|())),
                    };
                    Work::Finished {
                        id,
                        retry,
                        edits,
                        rows: result,
                    }
                },
                move |done| message(Update::Warm(plan, done)),
            );
        }
        Task::none()
    }
}
