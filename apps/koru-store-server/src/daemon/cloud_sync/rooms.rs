// SPDX-License-Identifier: MPL-2.0

//! Viewer rooms bypass inventory passes. Reuse the same scoped Loro carrier
//! and durable Store ports; never infer permission from a viewer subscription.
use super::*;
use koru_store_api::cloud_changes::{Dataset, Subscription};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Quiet period after a local edit before reconciling a live viewer room.
/// Collapses active typing bursts instead of launching back-to-back uploads.
const ROOM_DEBOUNCE: Duration = Duration::from_millis(600);
/// Upper bound on coalescing continuous edits so a live room still flushes
/// periodically while someone types without pausing.
const ROOM_MAX_WAIT: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug)]
struct DirtyWindow {
    first: Instant,
    last: Instant,
}

impl DirtyWindow {
    fn new(now: Instant) -> Self {
        Self {
            first: now,
            last: now,
        }
    }

    fn touch(&mut self, now: Instant) {
        self.last = now;
    }

    fn deadline(&self) -> Instant {
        (self.last + ROOM_DEBOUNCE).min(self.first + ROOM_MAX_WAIT)
    }

    fn is_due(&self, now: Instant) -> bool {
        now >= self.deadline()
    }
}

pub(super) struct Rooms<J> {
    workspace: WorkspaceId,
    known: HashSet<DocumentId>,
    watchers: HashMap<DocumentId, Subscription>,
    dirty: HashMap<DocumentId, DirtyWindow>,
    viewers: Arc<dyn Downloads>,
    worker: J,
}

impl<J: StoreJobs> Rooms<J> {
    pub fn new(workspace: WorkspaceId, viewers: Arc<dyn Downloads>, worker: J) -> Self {
        Self {
            workspace,
            known: HashSet::new(),
            watchers: HashMap::new(),
            dirty: HashMap::new(),
            viewers,
            worker,
        }
    }
    pub fn inventory(&mut self, documents: &[DocumentId]) {
        self.known = documents.iter().copied().collect();
    }
    fn unit(&self, document: DocumentId) -> Unit {
        Unit::Document {
            workspace_id: cloud(self.workspace.as_uuid()),
            document_id: cloud(document.as_uuid()),
        }
    }

    /// Drain viewer rooms, debouncing repeated edits to already-watched rooms.
    pub async fn drain<'a, R, W, F>(
        &mut self,
        sync: &mut Reconciler<'a, R, W>,
        deferrals: &DeferralLedger,
        versions: &Versions,
        progress: &mut F,
    ) -> Result<bool, Error>
    where
        R: AsyncRead + Unpin + Send + 'a,
        W: AsyncWrite + Unpin + Send + 'a,
        F: FnMut(Progress),
    {
        self.drain_with(false, sync, deferrals, versions, progress)
            .await
    }

    /// Drain viewer rooms, flushing any dirty rooms immediately (used during
    /// full workspace comparison passes that have already waited their debounce).
    pub async fn drain_flushing<'a, R, W, F>(
        &mut self,
        sync: &mut Reconciler<'a, R, W>,
        deferrals: &DeferralLedger,
        versions: &Versions,
        progress: &mut F,
    ) -> Result<bool, Error>
    where
        R: AsyncRead + Unpin + Send + 'a,
        W: AsyncWrite + Unpin + Send + 'a,
        F: FnMut(Progress),
    {
        self.drain_with(true, sync, deferrals, versions, progress)
            .await
    }

    async fn drain_with<'a, R, W, F>(
        &mut self,
        flush_dirty: bool,
        sync: &mut Reconciler<'a, R, W>,
        deferrals: &DeferralLedger,
        versions: &Versions,
        progress: &mut F,
    ) -> Result<bool, Error>
    where
        R: AsyncRead + Unpin + Send + 'a,
        W: AsyncWrite + Unpin + Send + 'a,
        F: FnMut(Progress),
    {
        let now = Instant::now();
        let mut desired = self.viewers.interests();
        desired.retain(|document| self.known.contains(document));
        desired.sort();
        desired.dedup();
        desired.truncate(koru_replication::cloud::transfer::metadata::MAX_LIVE_ROOMS);
        self.watchers.retain(|id, _| desired.contains(id));
        self.dirty.retain(|id, _| desired.contains(id));
        sync.rooms(desired.iter().map(|id| self.unit(*id)))?;
        let mut due_now: Vec<(DocumentId, u64)> = Vec::new();
        for document in &desired {
            let document = *document;
            if !self.watchers.contains_key(&document) {
                // Watch before reading the version: no lost local commit at join.
                // Newly joined rooms reconcile immediately without debounce.
                let watch = self
                    .worker
                    .watch_cloud(Dataset::Document(self.workspace, document))
                    .await
                    .map_err(|_| Error::Unavailable)?;
                self.watchers.insert(document, watch);
                self.dirty.remove(&document);
                due_now.push((document, 0));
            } else if self.watchers[&document].pending() {
                // Consume this notification now so further commits during the
                // quiet window re-arm `pending()` and slide `last` forward.
                self.watchers
                    .get_mut(&document)
                    .expect("watched room")
                    .begin_pass();
                self.dirty
                    .entry(document)
                    .and_modify(|window| window.touch(now))
                    .or_insert_with(|| DirtyWindow::new(now));
            }
        }
        for document in &desired {
            if let Some(window) = self.dirty.get(document).copied()
                && (flush_dirty || window.is_due(now))
            {
                self.dirty.remove(document);
                let coalesced_ms = now.saturating_duration_since(window.first).as_millis() as u64;
                due_now.push((*document, coalesced_ms));
            }
        }
        let mut hinted = false;
        for (document, coalesced_ms) in due_now {
            self.watchers
                .get_mut(&document)
                .expect("watched room")
                .begin_pass();
            let unit = self.unit(document);
            let started = Instant::now();
            let mut outcome = Outcome::default();
            let mut uploaded = false;
            let mut downloaded = false;
            // This is not a new workspace pass: do not reset its coverage or
            // report one document as the total inventory. Arrival already uses
            // the same view broadcast as peer sync, after durable commit.
            drive_unit(
                sync,
                unit,
                deferrals,
                versions,
                &mut outcome,
                &mut |event| {
                    match event {
                        Progress::Uploaded(_) => uploaded = true,
                        Progress::Downloaded(_) => downloaded = true,
                        _ => {}
                    }
                    if matches!(
                        event,
                        Progress::Uploaded(_)
                            | Progress::Downloaded(_)
                            | Progress::Deferred { .. }
                            | Progress::Refused { .. }
                            | Progress::Unavailable { .. }
                            | Progress::Confirmed { .. }
                    ) {
                        progress(event);
                    }
                },
            )
            .await?;
            // An unrelated remote hint (or a racing local edit) can arrive
            // during this exchange. Preserve it for the background owner.
            hinted |= outcome.remote_hint;
            tracing::info!(
                ?unit,
                elapsed_ms = started.elapsed().as_millis() as u64,
                coalesced_ms,
                uploaded,
                downloaded,
                "cloud room: local reconciliation finished"
            );
        }
        Ok(hinted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_window_debounces_bursts_and_caps_at_max_wait() {
        let start = Instant::now();
        let mut window = DirtyWindow::new(start);
        assert!(!window.is_due(start));
        assert!(!window.is_due(start + ROOM_DEBOUNCE - Duration::from_millis(1)));
        assert!(window.is_due(start + ROOM_DEBOUNCE));

        // Continuous edits slide the quiet deadline forward...
        let mid = start + Duration::from_millis(400);
        window.touch(mid);
        assert!(!window.is_due(start + ROOM_DEBOUNCE));
        assert!(window.is_due(mid + ROOM_DEBOUNCE));

        // ...but never past ROOM_MAX_WAIT from the first dirty edit.
        let near_cap = start + ROOM_MAX_WAIT - Duration::from_millis(100);
        window.touch(near_cap);
        assert_eq!(window.deadline(), start + ROOM_MAX_WAIT);
        assert!(!window.is_due(near_cap + Duration::from_millis(50)));
        assert!(window.is_due(start + ROOM_MAX_WAIT));
    }
}
