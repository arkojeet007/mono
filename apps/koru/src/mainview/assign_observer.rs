// SPDX-License-Identifier: MPL-2.0

//! One bounded background reader per window. Live versions tell us when to
//! look. Only a replica read with Store's durable sequence can report a link.

mod header;
#[cfg(test)]
mod tests;
mod transport;

use super::MainView;
use koru_ai_core::bots::references::ReferenceSummary;
use koru_api_client::Client;
use koru_core::{
    DocumentId, NodeId, WorkspaceDoc, WorkspaceId,
    schema::assignment::{AssignmentReplica, AssignmentWatch},
};
use koru_workspace::Workspace;
use loro::VersionVector;
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use transport::{Replica, StatusJob, Work, Worker};
use uuid::Uuid;

type Key = (WorkspaceId, DocumentId);
type Stamp = (u64, u64);
type Revision = (String, u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Failure {
    Denied,
    Unavailable,
    Removed,
    Offline,
}

struct PendingLocal {
    earliest_vv: VersionVector,
    latest_vv: VersionVector,
}

struct InFlight {
    launch_gen: u64,
    launch_all: bool,
    launch_origins: HashSet<Uuid>,
    discover: bool,
}

#[derive(Default)]
struct Document {
    watch: AssignmentWatch,
    live: Option<VersionVector>,
    reconnect: u64,
    local_unacked_origins: HashMap<Uuid, PendingLocal>,
    dirty_origins: HashSet<Uuid>,
    discover: bool,
    all_dirty: bool,
    doc_gen: u64,
    pending: bool,
    in_flight: bool,
    replica: Replica,
    tracked: bool,
    committed: bool,
    ready: bool,
    failure: Option<Failure>,
    retry: Option<Instant>,
    attempts: u8,
}

impl Document {
    fn wake(&mut self) {
        self.attempts = 0;
        self.doc_gen += 1;
        self.pending = true;
        self.retry = None;
    }

    fn discover(&mut self) {
        self.discover = true;
        self.all_dirty = true;
        self.wake();
    }

    fn observe(
        &mut self,
        doc: &WorkspaceDoc,
        reconnect: u64,
        acked: Option<&VersionVector>,
    ) -> bool {
        let rejoined = self.reconnect != reconnect;
        if rejoined {
            self.reconnect = reconnect;
            self.discover();
        }
        if self.tracked {
            let version = doc.version();
            if let Some(from) = self.live.replace(version.clone())
                && from != version
            {
                let touches = self.watch.changes(doc, &from, &version);
                for thread in touches.local {
                    self.local_unacked_origins
                        .entry(thread)
                        .and_modify(|p| p.latest_vv = version.clone())
                        .or_insert_with(|| PendingLocal {
                            earliest_vv: version.clone(),
                            latest_vv: version.clone(),
                        });
                }
                if touches.discover {
                    self.discover()
                }
                if !touches.external.is_empty() {
                    self.dirty_origins.extend(touches.external);
                    self.wake();
                }
            }
        }
        if let Some(acked) = acked {
            self.cover(acked)
        }
        rejoined
    }

    fn cover(&mut self, acked: &VersionVector) {
        if self.local_unacked_origins.is_empty() {
            return;
        }
        let mut covered = false;
        self.local_unacked_origins.retain(|thread, pending| {
            if !acked.includes_vv(&pending.earliest_vv) {
                return true;
            }
            covered = true;
            self.dirty_origins.insert(*thread);
            if acked.includes_vv(&pending.latest_vv) {
                return false;
            }
            pending.earliest_vv = pending.latest_vv.clone();
            true
        });
        if covered {
            self.wake()
        }
    }

    fn launch(&mut self, now: Instant) -> Option<(InFlight, Replica)> {
        if self.in_flight || !self.pending || self.retry.is_some_and(|t| now < t) {
            return None;
        }
        self.in_flight = true;
        self.pending = false;
        self.retry = None;
        Some((
            InFlight {
                launch_gen: self.doc_gen,
                launch_all: std::mem::take(&mut self.all_dirty),
                launch_origins: std::mem::take(&mut self.dirty_origins),
                discover: std::mem::take(&mut self.discover),
            },
            std::mem::take(&mut self.replica),
        ))
    }

    fn complete(
        &mut self,
        flight: InFlight,
        replica: Replica,
        result: Result<(), Failure>,
        doc: Option<&WorkspaceDoc>,
        now: Instant,
    ) {
        self.in_flight = false;
        self.replica = replica;
        self.ready = result.is_ok();
        self.failure = result.err();
        if self.failure == Some(Failure::Offline) && self.attempts < 2 {
            self.attempts += 1;
            self.all_dirty |= flight.launch_all;
            self.discover |= flight.discover;
            self.dirty_origins.extend(flight.launch_origins);
            if self.doc_gen == flight.launch_gen {
                self.retry = Some(now + Duration::from_secs(5))
            }
        } else {
            self.committed = self.pending && self.committed;
        }
        if self.ready && flight.discover {
            self.tracked = !self.replica.origins.is_empty();
            self.watch = AssignmentWatch::default();
            if let Some(doc) = doc {
                self.watch.track(
                    doc,
                    self.replica.origins.iter().map(|(id, node)| (*id, *node)),
                );
            }
        }
        // live and reported are separate timelines. Their disagreement
        // never schedules a read. New work always survives completion.
        self.pending |=
            self.doc_gen > flight.launch_gen || self.all_dirty || !self.dirty_origins.is_empty();
    }
}

#[derive(Default)]
pub(super) struct Observer {
    header_thread: Option<Uuid>,
    header: Option<ReferenceSummary>,
    writing: HashSet<Uuid>,
    write_failure: Option<koru_i18n::Key>,
    documents: HashMap<Key, Document>,
    active: Option<(u64, Option<Key>, bool)>,
    stamp: Stamp,
    visible_threads: Vec<Uuid>,
    page_active: bool,
    revision: Option<Revision>,
    clock: Option<crate::bots_hub::Listener>,
    observed: Option<Result<Revision, Failure>>,
    status_failure: Option<Failure>,
    poll: Option<Instant>,
    deadline: Option<Instant>,
    worker: Option<Worker>,
    busy: bool,
    paused: bool,
    offline_attempts: u8,
    task_sources: HashMap<Key, HashSet<Uuid>>,
}

impl Observer {
    pub fn committed(&mut self, w: WorkspaceId, d: DocumentId, thread: Uuid) {
        let doc = self.documents.entry((w, d)).or_default();
        doc.committed = true;
        if doc.replica.origins.contains_key(&thread) {
            doc.dirty_origins.insert(thread);
            doc.wake();
        } else {
            doc.discover();
        }
        self.refresh();
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    fn listen(&mut self, scope: Option<crate::bots_hub::Scope>) {
        use crate::bots_hub::{Interest, Listener, Problem};
        if self.clock.as_ref().map(|listener| listener.scope) != scope {
            self.refresh();
            self.observed = None;
            self.clock = scope.and_then(|scope| Listener::listen(scope, Interest::Clock));
        }
        if let Some(update) = self.clock.as_ref().and_then(Listener::take) {
            let revision = match update.problem {
                Some(Problem::Denied) => Err(Failure::Denied),
                Some(Problem::Offline) => Err(Failure::Offline),
                Some(Problem::Update) => Err(Failure::Unavailable),
                _ => update
                    .revision
                    .map(|s| (s.engine_boot.to_string(), s.assign_summary_rev))
                    .ok_or(Failure::Offline),
            };
            self.observe_revision(revision);
        }
    }

    fn observe_revision(&mut self, revision: Result<Revision, Failure>) {
        if self.observed.as_ref() != Some(&revision) {
            // Invalidate a pending summary, never an in-flight document read.
            self.stamp.0 += 1;
            self.observed = Some(revision);
            self.paused = false;
            self.poll = None;
        }
    }

    fn revision_due(&self, due: bool) -> Option<Revision> {
        let revision = self.observed.as_ref()?.as_ref().ok()?;
        (due && Some(revision) != self.revision.as_ref()).then(|| revision.clone())
    }

    fn refresh(&mut self) {
        self.paused = false;
        self.offline_attempts = 0;
        self.stamp.0 += 1;
        self.revision = None;
        self.status_failure = None;
        self.poll = None;
    }

    fn apply_status(
        &mut self,
        stamp: Stamp,
        revision: Result<Revision, Failure>,
        items: Option<Vec<ReferenceSummary>>,
        now: Instant,
    ) -> Option<Vec<ReferenceSummary>> {
        if stamp != self.stamp {
            return None;
        }
        let reconnect = match (&self.revision, &revision) {
            (Some((before, _)), Ok((after, _))) => before != after,
            (None, Ok(_)) => self.header.is_some(),
            _ => false,
        };
        self.status_failure = revision.as_ref().err().copied();
        self.revision = revision.ok();
        self.offline_attempts = if self.revision.is_none() {
            self.offline_attempts.saturating_add(1)
        } else {
            0
        };
        self.paused = self.status_failure == Some(Failure::Denied)
            || (self.revision.is_some() && items.as_ref().is_some_and(Vec::is_empty));
        // An engine restart need not reconnect the document's Store session.
        // Back off just the visible status probe. This never schedules a
        // reconciliation read or a content write.
        let seconds = match self.offline_attempts {
            0 => 1,
            1 => 5,
            2 => 10,
            3 => 20,
            _ => 30,
        };
        self.poll = (!self.paused).then_some(now + Duration::from_secs(seconds));
        if let Some(items) = &items {
            self.receive_header(items, reconnect);
        }
        items
    }

    fn maintain(
        &mut self,
        workspace: &Workspace,
        active: Option<(u64, Option<Key>, bool)>,
        threads: Vec<Uuid>,
        task_sources: HashMap<Key, HashSet<Uuid>>,
        now: Instant,
    ) -> Option<Vec<ReferenceSummary>> {
        let mut summaries = None;
        let key = active.and_then(|(_, k, _)| k);
        let activated = self.active != active;
        let switched = self.active.map(|v| v.0) != active.map(|v| v.0);
        let changed = self.visible_threads != threads;
        if activated || changed {
            self.refresh();
            self.active = active;
            self.visible_threads = threads;
            if self.visible_threads.is_empty() {
                summaries = Some(Vec::new())
            }
        }
        self.deadline = None;
        self.update_sources(task_sources, switched);
        if self.observe_documents(workspace, key.or_else(|| self.header_key()), changed) {
            self.refresh()
        }
        summaries = self.receive(workspace, now).or(summaries);
        if let Some(Err(failure)) = self.observed
            && self.status_failure != Some(failure)
        {
            // The shared probe already failed. Clear the previous pill data
            // immediately without opening another session to repeat it.
            summaries = self.apply_status(self.stamp, Err(failure), Some(Vec::new()), now);
        }
        if active.is_some() {
            self.schedule(workspace, key.or_else(|| self.header_key()), now)
        }
        summaries
    }

    fn update_sources(&mut self, task_sources: HashMap<Key, HashSet<Uuid>>, activated: bool) {
        // Tasks may project rows from parked or unopened documents. Treat
        // a changed projection as a hint, including the last pill disappearing.
        if self.task_sources != task_sources {
            for (&k, set) in &task_sources {
                if self.task_sources.get(&k) != Some(set) {
                    self.documents.entry(k).or_default().discover();
                }
            }
            if !activated {
                for k in self
                    .task_sources
                    .keys()
                    .filter(|k| !task_sources.contains_key(k))
                {
                    if let Some(state) = self.documents.get_mut(k) {
                        state.committed = true;
                        state.discover();
                    }
                }
            }
            self.task_sources = task_sources;
        }
    }

    fn observe_documents(
        &mut self,
        workspace: &Workspace,
        key: Option<Key>,
        changed: bool,
    ) -> bool {
        self.documents.retain(|&(w, d), state| {
            state.in_flight
                || state.committed
                || self.task_sources.contains_key(&(w, d))
                || Some((w, d)) == key
                || workspace.document_sync(d).is_some_and(|s| s.0 == w)
        });
        if let Some(k) = key
            && !self.documents.contains_key(&k)
        {
            self.documents.entry(k).or_default().discover();
        }
        let mut reconnect_seen = false;
        for (&k, state) in &mut self.documents {
            if Some(k) != key && !self.task_sources.contains_key(&k) {
                continue;
            }
            let Some(live) = workspace.document(k.1) else {
                continue;
            };
            let Some((w, reconnect, acked)) = workspace.document_sync(k.1) else {
                continue;
            };
            if w != k.0 {
                continue;
            }
            if state.live.is_none() {
                state.live = Some(live.version());
                state.reconnect = reconnect;
                if state.tracked {
                    state.watch.track(
                        live,
                        state.replica.origins.iter().map(|(id, node)| (*id, *node)),
                    );
                }
            }
            if Some(k) == key
                && changed
                && !state.in_flight
                && self
                    .visible_threads
                    .iter()
                    .any(|t| !state.replica.origins.contains_key(t))
            {
                state.discover();
            }
            if !state.tracked && !state.in_flight && state.discover {
                state.live = Some(live.version());
            }
            reconnect_seen |= state.observe(live, reconnect, acked);
        }
        reconnect_seen
    }

    fn receive(&mut self, workspace: &Workspace, now: Instant) -> Option<Vec<ReferenceSummary>> {
        if self.busy
            && let Some(worker) = &self.worker
        {
            match worker.rx.try_recv() {
                Ok(reply) => {
                    self.busy = false;
                    if let Some((k, flight, replica, success)) = reply.read
                        && let Some(doc) = self.documents.get_mut(&k)
                    {
                        let live = workspace.document(k.1);
                        doc.complete(flight, replica, success, live, now);
                        if let Some(live) = live
                            && let Some((w, reconnect, acked)) = workspace.document_sync(k.1)
                            && w == k.0
                        {
                            doc.observe(live, reconnect, acked);
                        }
                    }
                    if let Some((stamp, revision, items)) = reply.status {
                        return self.apply_status(stamp, revision, items, now);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.documents.clear();
                    self.worker = None;
                    self.busy = false;
                    self.refresh();
                }
            }
        }
        None
    }

    /// The status cadence belongs to the clock, independent of document
    /// edits. A visible pill needs the existing gateway probe even without
    /// any Bot tabs. Only a revision change needs a summary fetch.
    fn due(&mut self, key: Option<Key>, now: Instant) -> (bool, Option<Key>) {
        let status_due = !self.paused
            && !self.visible_threads.is_empty()
            && self.poll.is_none_or(|at| now >= at);
        let mut read_key = None;
        for (&k, state) in &self.documents {
            if !state.pending
                || !(state.committed || Some(k) == key || self.task_sources.contains_key(&k))
            {
                continue;
            }
            if let Some(due) = state.retry
                && due > now
            {
                self.deadline = Some(self.deadline.map_or(due, |t| t.min(due)));
            } else {
                read_key = Some(k);
                break;
            }
        }
        if !self.visible_threads.is_empty()
            && let Some(poll) = self.poll
        {
            self.deadline = Some(self.deadline.map_or(poll, |t| t.min(poll)));
        }
        (status_due, read_key)
    }

    fn status_job(&mut self) -> StatusJob {
        self.stamp.1 += 1;
        StatusJob {
            stamp: self.stamp,
            threads: self.visible_threads.clone(),
            previous: self.revision.clone(),
        }
    }

    fn schedule(&mut self, workspace: &Workspace, key: Option<Key>, now: Instant) {
        let wait = now + Duration::from_millis(40);
        if self.busy {
            self.deadline = Some(wait);
            return;
        }
        let (status_due, read_key) = self.due(key, now);
        let revision = self.revision_due(status_due);
        if self.clock.is_some() {
            // Check the local inbox only. There is one network clock for all windows.
            let next = now + Duration::from_secs(1);
            self.deadline = Some(
                self.deadline
                    .filter(|at| *at > now)
                    .map_or(next, |at| at.min(next)),
            );
        }
        if revision.is_none() && read_key.is_none() {
            return;
        }
        let Some(client) = workspace.store_client() else {
            return;
        };
        if self.worker.is_none() {
            self.worker = Worker::spawn()
        }
        if self.worker.is_none() {
            return;
        }
        let read = read_key.and_then(|k| {
            let (flight, replica) = self.documents.get_mut(&k)?.launch(now)?;
            Some((k, flight, replica))
        });
        let status = revision.map(|revision| (self.status_job(), revision));
        if self
            .worker
            .as_ref()
            .expect("worker started")
            .tx
            .try_send(Work {
                client,
                read,
                status,
            })
            .is_ok()
        {
            self.busy = true;
        } else {
            self.documents.clear();
            self.worker = None;
        }
        self.deadline = Some(wait);
    }
}

impl MainView {
    pub(super) fn poll_assignments(
        &mut self,
        workspace: &Workspace,
        now: Instant,
        visible: bool,
        focused: bool,
    ) -> bool {
        if !koru_features::bots() {
            return false;
        }
        let tab = self.tabs().active_tab();
        let tasks = tab.view.tasks();
        let document = tab.edits().or_else(|| tasks?.page_document());
        let key = document.and_then(|d| {
            let w = workspace.document_sync(d).map(|s| s.0).or_else(|| {
                tasks.and_then(|_| tab.home_workspace().or_else(|| self.current_workspace()))
            })?;
            Some((w, d))
        });
        let mut sources: HashMap<Key, HashSet<Uuid>> = HashMap::new();
        if visible && let Some(tasks) = tasks {
            for (w, d, id) in tasks.assignment_sources() {
                sources.entry((w, d)).or_default().insert(id);
            }
        }
        let active = visible.then_some((tab.id, key, focused));
        let header_thread = match &tab.view {
            super::TabView::Bot(view) if visible => view.assignment_thread_to_observe(),
            _ => None,
        };
        let mut threads = if visible {
            self.visible_assignment_threads()
        } else {
            Vec::new()
        };
        let scope = if threads.is_empty() && header_thread.is_none() {
            None
        } else {
            key.map(|(workspace, _)| workspace)
                .or_else(|| tab.home_workspace())
                .or_else(|| {
                    sources
                        .keys()
                        .map(|(workspace, _)| *workspace)
                        .min_by_key(|id| id.as_uuid())
                })
                .or_else(|| self.current_workspace())
                .and_then(|workspace| self.bots_scope(workspace))
        };
        let page_scope = scope.filter(|_| {
            matches!(
                &tab.view,
                super::TabView::Leaf(_) | super::TabView::Tasks(_)
            )
        });
        let observer = &mut self.assignment_observer;
        if observer.page_active != page_scope.is_some() {
            // Newly active pages must receive an authorized summary.
            observer.page_active = page_scope.is_some();
            if observer.page_active {
                observer.refresh();
            }
        }
        observer.listen(scope);
        if observer.header_thread != header_thread || observer.active != active {
            observer.header = None;
            observer.write_failure = None;
            observer.header_thread = header_thread;
        }
        threads.extend(header_thread);
        threads.sort_unstable();
        threads.dedup();
        let recheck = page_scope.is_some()
            && (observer.visible_threads != threads || observer.task_sources != sources);
        let items = observer.maintain(workspace, active, threads, sources, now);
        if !visible {
            // A direct Room can have no document scope even while visible.
            // End the actual visit explicitly when its host is hidden.
            return self.finish_page_chat(false, false) | self.sync_page_chat(None, None, None);
        }
        if matches!(self.tabs().active_tab().view, super::TabView::Bot(_)) {
            let changed = items
                .as_ref()
                .is_some_and(|items| self.refresh_assignment_chat(items));
            return changed
                | self.sync_page_chat(None, None, None)
                | self.update_assignment_header();
        }
        let summaries_changed = items
            .as_ref()
            .is_some_and(|items| self.set_assignment_summaries(items));
        let retired = recheck && items.is_none() && self.recheck_page_sources();
        self.sync_page_chat(page_scope, document, items.as_deref()) | summaries_changed | retired
    }
}
