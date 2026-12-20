// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_ai_core::bots::assignment::OriginCursor;
use koru_core::{Parent, attributes::bot_assignment, node::Node};
use std::cell::{Cell, RefCell};
use transport::Transport;

#[test]
fn assignment_closed_source_restart_repair_removal_and_unavailable_are_distinct() {
    use koru_ai_core::{
        ChatId,
        bots::{
            BotId,
            references::{LinkState, ReferenceOrigin, ReferenceStatus, ReferenceTarget},
        },
    };
    use koru_i18n::Key as Words;
    let mut store = Store::new(1, false, 2);
    let (id, node) = store.origins[0];
    let (workspace, document) = store.key;
    let thread = ChatId::from_uuid(id);
    let view = crate::bots::BotView::labelled(BotId::mint(), thread, "CFO", None);
    let mut summary = ReferenceSummary {
        newest_reply: None,
        target: ReferenceTarget::Conversation { thread },
        origin: Some(ReferenceOrigin {
            workspace_id: workspace.as_uuid(),
            document_id: Some(document.as_uuid()),
            node_id: Some(node.as_uuid()),
            title_snapshot: "Research this".into(),
            entity_kind: "paragraph".into(),
        }),
        link_state: Some(LinkState::Pending),
        title: "Proposal".into(),
        status: ReferenceStatus::Working,
        participants: vec![],
        updated_at_ms: 0,
        duration_ms: None,
        reply: None,
        primary_artifact: None,
        artifact_count: 0,
    };
    let open = |summary: &ReferenceSummary| {
        let mut observer = Observer {
            header_thread: Some(id),
            ..Observer::default()
        };
        observer.apply_status(
            observer.stamp,
            Ok(("engine".into(), 1)),
            Some(vec![summary.clone()]),
            Instant::now(),
        );
        assert_eq!(observer.header_key(), Some((workspace, document)));
        observer
    };
    let check = |observer: &mut Observer, store: &Store| {
        let state = observer
            .documents
            .get_mut(&store.key)
            .expect("source registered without an editor");
        let now = Instant::now();
        let (flight, mut replica) = state.launch(now).unwrap();
        let result = replica.reconcile(store, store.key, &flight);
        state.complete(flight, replica, result, None, now);
        idle(state);
        observer.header_view(&view).expect("assignment header")
    };
    // Restart after the engine committed but the writer never saved.
    let before = store.doc.version();
    let mut observer = open(&summary);
    let header = check(&mut observer, &store);
    assert_eq!(header.notice, Some(Words::AssignmentOriginPending));
    assert!(header.repair);
    assert_eq!(header.source.unwrap().node, node);
    assert_eq!(store.doc.version(), before, "no silent reinsertion");
    observer.writing.insert(id);
    observer.written(
        workspace,
        document,
        id,
        Err(koru_store_core::Code::Forbidden),
    );
    assert_eq!(
        check(&mut observer, &store).notice,
        Some(Words::AssignmentOriginDenied)
    );
    assert_eq!(store.doc.version(), before);
    // A deliberate repair is followed by its durable writer acknowledgement.
    set(&mut store.doc, (id, node), true);
    store.seq = 12;
    observer.written(workspace, document, id, Ok(()));
    let linked = check(&mut observer, &store);
    assert_eq!(linked.notice, None);
    assert!(!linked.repair);
    assert_eq!(store.writes(id), [(false, 11), (true, 12)]);
    // Deletion reached Store while the app died before the engine report.
    drop(observer);
    summary.link_state = Some(LinkState::Linked);
    set(&mut store.doc, (id, node), false);
    store.seq = 13;
    let mut observer = open(&summary);
    let header = check(&mut observer, &store);
    assert_eq!(header.notice, Some(Words::AssignmentOriginUnlinked));
    assert!(header.repair);
    assert_eq!(store.writes(id).last(), Some(&(false, 13)));
    let snapshots = store.snapshots.get();
    // Engine reconnect checks the same closed source incrementally.
    store.doc.delete(node).unwrap();
    store.seq = 14;
    observer.apply_status(
        observer.stamp,
        Ok(("other-engine".into(), 0)),
        Some(vec![summary]),
        Instant::now(),
    );
    let removed = check(&mut observer, &store);
    assert_eq!(store.snapshots.get(), snapshots);
    assert_eq!(removed.notice, Some(Words::AssignmentOriginRemoved));
    assert!(removed.source.is_none() && !removed.repair);
    for (failure, words) in [
        (Failure::Unavailable, Words::AssignmentOriginUnavailable),
        (Failure::Removed, Words::AssignmentOriginRemoved),
        (Failure::Denied, Words::AssignmentOriginDenied),
        (Failure::Offline, Words::AssignmentOriginUnavailable),
    ] {
        let state = observer.documents.get_mut(&store.key).unwrap();
        state.failure = Some(failure);
        let header = observer.header_view(&view).unwrap();
        assert_eq!(header.notice, Some(words));
        assert!(header.source.is_none() && !header.repair);
    }
    assert_eq!(
        store.writes(id),
        [(false, 11), (true, 12), (false, 13), (false, 14)]
    );
}

struct Store {
    whole_document: Option<Uuid>,
    key: Key,
    doc: WorkspaceDoc,
    seq: u64,
    origins: Vec<(Uuid, NodeId)>,
    other: NodeId,
    pages: Cell<usize>,
    snapshots: Cell<usize>,
    updates: Cell<usize>,
    reports: RefCell<Vec<(Uuid, bool, u64)>>,
    gap: RefCell<Option<Vec<u8>>>,
}

impl Transport for Store {
    fn origins(
        &self,
        key: Key,
        after: Option<OriginCursor>,
    ) -> Result<(Vec<OriginCursor>, Option<OriginCursor>), Failure> {
        assert_eq!(key, self.key);
        self.pages.set(self.pages.get() + 1);
        let index = after
            .map(|c| {
                1 + self
                    .origins
                    .iter()
                    .position(|(t, _)| *t == c.thread)
                    .unwrap()
            })
            .unwrap_or(0);
        let Some(&(thread, node)) = self.origins.get(index) else {
            return Ok((vec![], None));
        };
        let item = OriginCursor {
            thread,
            node_id: (self.whole_document != Some(thread)).then_some(node.as_uuid()),
        };
        Ok((vec![item], (index + 1 < self.origins.len()).then_some(item)))
    }
    fn read(&self, key: Key, from: Option<VersionVector>) -> Result<(Vec<u8>, u64), Failure> {
        assert_eq!(key, self.key);
        let bytes = if let Some(from) = from {
            self.updates.set(self.updates.get() + 1);
            self.gap
                .borrow_mut()
                .take()
                .unwrap_or_else(|| self.doc.export_updates_since(&from).unwrap())
        } else {
            self.snapshots.set(self.snapshots.get() + 1);
            self.doc.export_snapshot().unwrap()
        };
        Ok((bytes, self.seq))
    }
    fn report(&self, thread: Uuid, present: bool, seq: u64) -> Result<(), Failure> {
        self.reports.borrow_mut().push((thread, present, seq));
        Ok(())
    }
}

fn set(doc: &mut WorkspaceDoc, (thread, node): (Uuid, NodeId), present: bool) {
    if present {
        doc.insert_pill(node, 0, &bot_assignment(thread, "Bot"))
            .unwrap();
    } else {
        doc.delete_text(node, 0..koru_core::text::ANCHOR_LEN)
            .unwrap();
    }
}
fn copy(doc: &WorkspaceDoc) -> WorkspaceDoc {
    WorkspaceDoc::from_snapshot(&doc.export_snapshot().unwrap()).unwrap()
}
fn sync(source: &WorkspaceDoc, dest: &mut WorkspaceDoc) {
    dest.import(&source.export_updates_since(&dest.version()).unwrap())
        .unwrap()
}

impl Store {
    fn new(n: usize, present: bool, rows: usize) -> Self {
        let key = (WorkspaceId::new(), DocumentId::new());
        let mut doc = WorkspaceDoc::create(key.0, "Observer").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Page").unwrap())
            .unwrap();
        let mut origins = vec![];
        let mut other = root;
        for i in 0..rows {
            other = doc
                .insert(Parent::Node(root), Node::paragraph("row").unwrap())
                .unwrap();
            if i < n {
                let origin = (Uuid::new_v4(), other);
                if present {
                    set(&mut doc, origin, true)
                }
                origins.push(origin);
            }
        }
        Self {
            whole_document: None,
            key,
            doc,
            seq: 11,
            origins,
            other,
            pages: Cell::default(),
            snapshots: Cell::default(),
            updates: Cell::default(),
            reports: RefCell::default(),
            gap: RefCell::default(),
        }
    }

    fn open(&self, live: &WorkspaceDoc) -> Document {
        let mut state = Document {
            live: Some(live.version()),
            ..Default::default()
        };
        state.discover();
        self.run(&mut state, live);
        state
    }

    fn run(&self, state: &mut Document, live: &WorkspaceDoc) {
        let flight = state.launch(Instant::now()).expect("expected work");
        self.finish(state, live, flight);
    }

    fn finish(
        &self,
        state: &mut Document,
        live: &WorkspaceDoc,
        (flight, mut replica): (InFlight, Replica),
    ) {
        let before = live.version();
        replica
            .reconcile(self, self.key, &flight)
            .expect("reconcile");
        state.complete(flight, replica, Ok(()), Some(live), Instant::now());
        assert_eq!(before, live.version(), "inspecting origins wrote content");
    }

    fn writes(&self, thread: Uuid) -> Vec<(bool, u64)> {
        self.reports
            .borrow()
            .iter()
            .filter(|(id, ..)| *id == thread)
            .map(|(_, p, r)| (*p, *r))
            .collect()
    }
    fn counts(&self) -> (usize, usize, usize, usize) {
        (
            self.pages.get(),
            self.snapshots.get(),
            self.updates.get(),
            self.reports.borrow().len(),
        )
    }
}

fn idle(doc: &mut Document) {
    assert!(doc.launch(Instant::now()).is_none());
    assert!(!doc.pending && !doc.in_flight && !doc.all_dirty && doc.dirty_origins.is_empty());
}

#[test]
fn discovered_after_crash_with_live_removal_while_cold_read_is_paused() {
    let mut store = Store::new(1, true, 2);
    let mut live = copy(&store.doc);
    let origin = store.origins[0];
    let mut state = Document {
        live: Some(live.version()),
        ..Default::default()
    };
    state.discover();
    let frozen = state.launch(Instant::now()).unwrap();
    let mut writer = copy(&store.doc);
    set(&mut writer, origin, false);
    sync(&writer, &mut live);
    state.observe(&live, 0, None);
    store.finish(&mut state, &live, frozen);
    state.observe(&live, 0, None);
    store.doc = writer;
    store.seq = 12;
    store.run(&mut state, &live);
    idle(&mut state);
    assert_eq!(store.writes(origin.0), [(true, 11), (false, 12)]);
}

#[test]
fn no_origin_means_no_replica_or_store_reads_and_offline_retries_are_bounded() {
    let store = Store::new(0, false, 2);
    let mut state = store.open(&store.doc);
    idle(&mut state);
    assert!(!state.tracked);
    assert_eq!(store.counts(), (1, 0, 0, 0));
    state.discover();
    let mut now = Instant::now();
    for _ in 0..3 {
        let (flight, replica) = state.launch(now).unwrap();
        state.complete(flight, replica, Err(Failure::Offline), None, now);
        now += Duration::from_secs(10);
    }
    assert!(state.launch(now).is_none());
    idle(&mut state);
}

#[test]
fn hidden_tab_stops_deadlines_and_task_sources_include_last_pill_removed() {
    let store = Store::new(1, true, 2);
    let workspace = Workspace::new(copy(&store.doc));
    let mut observer = Observer::default();
    let now = Instant::now();
    let id = store.origins[0].0;
    let mut sources = HashMap::new();
    sources.insert(store.key, HashSet::from([id]));
    let tasks = Some((4, None, true));
    observer.maintain(&workspace, tasks, vec![id], sources.clone(), now);
    assert!(observer.documents[&store.key].pending);
    observer.maintain(&workspace, tasks, vec![], HashMap::new(), now);
    assert!(observer.documents[&store.key].committed);
    observer.maintain(&workspace, tasks, vec![id], sources, now);
    let stamp = observer.stamp;
    observer.busy = true;
    observer.maintain(&workspace, None, vec![], HashMap::new(), now);
    assert_eq!(observer.deadline(), None);
    assert_ne!(observer.stamp, stamp);
    assert!(
        observer
            .apply_status(stamp, Ok(("old".into(), 42)), Some(vec![]), now)
            .is_none()
    );
    observer.maintain(&workspace, tasks, vec![id], HashMap::new(), now);
    assert!(observer.deadline().is_some());
}

fn working(id: &Uuid) -> ReferenceSummary {
    use koru_ai_core::{
        ChatId,
        bots::references::{ReferenceStatus, ReferenceTarget},
    };
    ReferenceSummary {
        newest_reply: None,
        target: ReferenceTarget::Conversation {
            thread: ChatId::from_uuid(*id),
        },
        status: ReferenceStatus::Working,
        duration_ms: None,
        reply: None,
        artifact_count: 0,
        primary_artifact: None,
        title: "Bot".into(),
        participants: vec![],
        origin: None,
        link_state: None,
        updated_at_ms: 0,
    }
}

#[test]
fn missing_target_isolated_and_stale_tab_and_request_results_are_dropped() {
    let ids = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
    let mut items = vec![];
    transport::resolve(
        &ids,
        &mut |batch| {
            if batch.contains(&ids[1]) {
                return Err(Failure::Unavailable);
            }
            Ok(batch.iter().map(working).collect())
        },
        &mut items,
    )
    .unwrap();
    assert_eq!(
        items
            .iter()
            .map(|i| i.target.thread().as_uuid())
            .collect::<Vec<_>>(),
        [ids[0], ids[2]]
    );
    let mut observer = Observer::default();
    let now = Instant::now();
    let revision = Ok(("boot".into(), 8));
    observer.refresh();
    observer.stamp.1 = 2;
    for stale in [(0, 2), (1, 1)] {
        assert!(
            observer
                .apply_status(stale, revision.clone(), Some(items.clone()), now)
                .is_none()
        );
        assert!(observer.revision.is_none());
    }
    assert_eq!(
        observer.apply_status((1, 2), revision.clone(), Some(items.clone()), now),
        Some(items)
    );
    assert!(observer.poll.is_some());
    observer.refresh();
    observer.apply_status(observer.stamp, revision, Some(vec![]), now);
    assert!(observer.paused && observer.poll.is_none());
}

#[derive(Default)]
struct Status {
    polls: Cell<usize>,
    fetches: Cell<usize>,
    rev: Cell<u64>,
    denied: bool,
    offline: Cell<bool>,
}

impl Status {
    fn revision(&self) -> Result<Revision, Failure> {
        self.polls.set(self.polls.get() + 1);
        if self.offline.get() {
            return Err(Failure::Offline);
        }
        Ok(("boot".into(), self.rev.get()))
    }
}

impl transport::StatusApi for Status {
    fn summaries(&self, batch: &[Uuid]) -> Result<Vec<ReferenceSummary>, Failure> {
        self.fetches.set(self.fetches.get() + 1);
        if self.denied {
            return Err(Failure::Denied);
        }
        Ok(batch.iter().map(working).collect())
    }
}

#[test]
fn visible_status_recovers_after_an_extended_outage_without_waking_document_reads() {
    let status = Status::default();
    let mut observer = Observer {
        visible_threads: vec![Uuid::new_v4()],
        ..Default::default()
    };
    let mut now = Instant::now();
    status.offline.set(true);
    for seconds in [5, 10, 20, 30, 30] {
        assert_eq!(observer.due(None, now), (true, None));
        let (stamp, rev, items) = observer.status_job().run_at(&status, status.revision());
        observer.apply_status(stamp, rev, items, now);
        assert_eq!(observer.status_failure, Some(Failure::Offline));
        now += Duration::from_secs(seconds);
        assert_eq!(
            observer.due(None, now - Duration::from_millis(1)),
            (false, None)
        );
    }
    assert_eq!(status.fetches.get(), 0);
    status.offline.set(false);
    assert_eq!(observer.due(None, now), (true, None));
    let (stamp, rev, items) = observer.status_job().run_at(&status, status.revision());
    let items = observer.apply_status(stamp, rev, items, now).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(status.fetches.get(), 1);
    assert_eq!(observer.status_failure, None);
    assert_eq!(observer.poll, Some(now + Duration::from_secs(1)));
    assert!(observer.documents.is_empty());
}

#[test]
fn global_refusal_is_one_request_preserves_denial_and_never_retries_per_target() {
    let status = Status {
        denied: true,
        ..Default::default()
    };
    let now = Instant::now();
    let mut observer = Observer {
        visible_threads: (0..64).map(|_| Uuid::new_v4()).collect(),
        ..Default::default()
    };
    let (stamp, rev, items) = observer.status_job().run_at(&status, status.revision());
    observer.apply_status(stamp, rev, items, now);
    assert_eq!(status.fetches.get(), 1);
    assert_eq!(observer.status_failure, Some(Failure::Denied));
    assert_eq!(
        observer.due(None, now + Duration::from_secs(60)),
        (false, None)
    );
    let mut doc = Document::default();
    doc.discover();
    let (flight, replica) = doc.launch(now).unwrap();
    doc.complete(flight, replica, Err(Failure::Denied), None, now);
    assert_eq!(doc.failure, Some(Failure::Denied));
    assert!(!doc.ready);
    idle(&mut doc);
    for (code, expected) in [
        (
            koru_store_core::Code::DocumentNotFound,
            Failure::Unavailable,
        ),
        (koru_store_core::Code::Forbidden, Failure::Denied),
        (koru_store_core::Code::Unauthenticated, Failure::Denied),
        (koru_store_core::Code::StoreUnreachable, Failure::Offline),
    ] {
        assert_eq!(
            Failure::from(koru_store_core::Error::new(code, "refused")),
            expected
        );
    }
}

#[test]
fn one_authoritative_delta_reports_other_changed_origins_ahead_of_live_delivery() {
    let mut store = Store::new(3, true, 4);
    let mut live = copy(&store.doc);
    let mut state = store.open(&live);
    let first = store.origins[0];
    let second = store.origins[1];
    set(&mut store.doc, first, false);
    sync(&store.doc, &mut live);
    state.observe(&live, 0, None);
    assert_eq!(state.dirty_origins, HashSet::from([first.0]));
    set(&mut store.doc, second, false);
    store.seq = 13;
    store.run(&mut state, &live);
    idle(&mut state);
    assert_eq!(store.writes(first.0), [(true, 11), (false, 13)]);
    assert_eq!(store.writes(second.0), [(true, 11), (false, 13)]);
    assert_eq!(store.writes(store.origins[2].0), [(true, 11)]);
    sync(&store.doc, &mut live);
    state.observe(&live, 0, None);
    store.run(&mut state, &live);
    assert_eq!(store.counts(), (3, 1, 2, 5));
}

/// Exercise the real activation, Tasks source, scheduling, polling and stale
/// response paths. Replace only the gateway and the live session with fakes.
fn timed_windows(typing: bool) -> (usize, usize) {
    let store = Store::new(3, true, 5);
    let workspace = Workspace::new(copy(&store.doc));
    let status = Status::default();
    let mut windows: [Observer; 3] = Default::default();
    let mut live = copy(&store.doc);
    let mut other = copy(&store.doc);
    let ids: Vec<_> = store.origins.iter().map(|o| o.0).collect();
    let sources = HashMap::from([(store.key, ids.iter().copied().collect::<HashSet<_>>())]);
    let start = Instant::now();
    // Ten seconds. Window 0 types, window 1 imports each delta, and a
    // Tasks window shows the same three threads without a local editor.
    for tick in 0..=200 {
        let now = start + Duration::from_millis(tick * 50);
        if typing && tick > 0 {
            let node = if tick % 2 == 0 {
                store.origins[0].1
            } else {
                store.other
            };
            live.insert_text(node, live.text_len(node).unwrap(), "k")
                .unwrap();
            sync(&live, &mut other);
        }
        if tick == 100 {
            status.rev.set(1);
        }
        // A single content-free clock drives all three visible windows.
        if tick % 20 == 0 {
            let signal = status.revision();
            for window in &mut windows {
                window.observe_revision(signal.clone());
            }
        }
        for (index, window) in windows.iter_mut().enumerate() {
            let key = (index < 2).then_some(store.key);
            let doc = if index == 0 { &live } else { &other };
            if tick > 0 && key.is_some() {
                window
                    .documents
                    .get_mut(&store.key)
                    .unwrap()
                    .observe(doc, 0, Some(&doc.version()));
            }
            window.maintain(
                &workspace,
                Some((1, key, true)),
                ids.clone(),
                if index == 2 {
                    sources.clone()
                } else {
                    HashMap::new()
                },
                now,
            );
            let (probe, read) = window.due(key, now);
            if let Some(read) = read {
                assert_eq!(tick, 0, "typing scheduled observer work");
                let state = window.documents.get_mut(&read).unwrap();
                state.live = Some(doc.version());
                store.run(state, doc);
            }
            if let Some(revision) = window.revision_due(probe) {
                let (stamp, rev, items) = window.status_job().run_at(&status, Ok(revision));
                window.apply_status(stamp, rev, items, now);
            }
        }
    }
    assert_eq!(
        store.counts(),
        (9, 3, 0, 9),
        "only the three initial discoveries"
    );
    for window in &mut windows {
        let later = start + Duration::from_secs(20);
        window.maintain(&workspace, None, vec![], HashMap::new(), later);
        assert_eq!(window.deadline(), None);
        assert_eq!(window.due(None, later), (false, None));
    }
    (status.polls.get(), status.fetches.get())
}

#[test]
fn typing_and_idle_have_identical_clock_polls_and_only_fetch_on_revision_change() {
    let idle = timed_windows(false);
    assert_eq!(idle, (11, 6));
    assert_eq!(timed_windows(true), idle);
}

#[test]
fn assignment_whole_document_repair_finds_the_actual_title_when_origin_has_no_node() {
    use koru_ai_core::{
        ChatId,
        bots::{
            BotId,
            references::{LinkState, ReferenceOrigin},
        },
    };
    let mut store = Store::new(1, false, 1);
    let id = store.origins[0].0;
    store.whole_document = Some(id);
    let root = koru_workspace::document_root(&store.doc).unwrap();
    let (workspace, document) = store.key;
    let mut summary = working(&id);
    summary.origin = Some(ReferenceOrigin {
        workspace_id: workspace.as_uuid(),
        document_id: Some(document.as_uuid()),
        node_id: None,
        entity_kind: "document".into(),
        title_snapshot: "Page".into(),
    });
    summary.link_state = Some(LinkState::Pending);
    let mut observer = Observer {
        header_thread: Some(id),
        ..Observer::default()
    };
    observer.apply_status(
        observer.stamp,
        Ok(("boot".into(), 1)),
        Some(vec![summary]),
        Instant::now(),
    );
    let view = crate::bots::BotView::labelled(BotId::mint(), ChatId::from_uuid(id), "Scout", None);
    let read = |observer: &mut Observer, store: &Store| {
        let state = observer.documents.get_mut(&store.key).unwrap();
        let now = Instant::now();
        let (flight, mut replica) = state.launch(now).unwrap();
        let result = replica.reconcile(store, store.key, &flight);
        state.complete(flight, replica, result, None, now);
        idle(state);
        observer.header_view(&view).unwrap()
    };
    let header = read(&mut observer, &store);
    assert!(header.repair);
    let source = header.source.unwrap();
    assert_eq!((source.node, source.remove), (root, None));
    set(&mut store.doc, (id, root), true);
    store.seq = 12;
    observer.written(workspace, document, id, Ok(()));
    assert!(!read(&mut observer, &store).repair);
    assert_eq!(store.writes(id), [(false, 11), (true, 12)]);
}

#[test]
fn title_and_blob_have_distinct_origins_and_copies_elsewhere_do_not_link() {
    let mut store = Store::new(1, false, 2);
    let doc = &mut store.doc;
    let title = koru_workspace::document_root(doc).unwrap();
    let attachment = doc
        .insert(
            Parent::Node(title),
            Node::file(
                "Example",
                koru_core::node::BlobHash("file".into()),
                "application/octet-stream",
            )
            .unwrap(),
        )
        .unwrap();
    let title_thread = Uuid::new_v4();
    let file_thread = Uuid::new_v4();
    set(doc, (title_thread, title), true);
    let attr = bot_assignment(file_thread, "File");
    doc.set_attr(attachment, &attr).unwrap();
    let mut replica = AssignmentReplica::seed(&doc.export_snapshot().unwrap()).unwrap();
    assert!(replica.present(None, title_thread));
    assert!(replica.present(Some(attachment), file_thread));
    doc.remove_attr(attachment, attr.id).unwrap();
    set(doc, (file_thread, store.other), true);
    replica
        .advance(&doc.export_updates_since(&replica.version()).unwrap())
        .unwrap();
    assert!(!replica.present(Some(attachment), file_thread));
    assert!(replica.present(Some(store.other), file_thread));
    assert!(!replica.present(None, file_thread));
}

#[test]
fn deleting_and_restoring_an_origin_node() {
    let mut store = Store::new(1, true, 2);
    let mut live = copy(&store.doc);
    let origin = store.origins[0];
    let mut state = store.open(&live);
    store.doc.enable_undo();
    store.doc.delete(origin.1).unwrap();
    store.seq = 12;
    sync(&store.doc, &mut live);
    state.observe(&live, 0, None);
    store.run(&mut state, &live);
    assert!(store.doc.undo().unwrap());
    store.seq = 13;
    sync(&store.doc, &mut live);
    state.observe(&live, 0, None);
    store.run(&mut state, &live);
    idle(&mut state);
    assert_eq!(
        store.writes(origin.0),
        [(true, 11), (false, 12), (true, 13)]
    );
}

#[test]
fn unrelated_pills_and_mixed_external_text_deletes_do_not_wake_a_local_change_before_ack() {
    use koru_core::node::{Attr, AttrValue};
    let mut store = Store::new(1, true, 2);
    let mut live = copy(&store.doc);
    let mut second = copy(&store.doc);
    let mut state = store.open(&live);
    let mut peer = store.open(&second);
    let origin = store.origins[0];
    let tag = Attr::new("example.tag", AttrValue::Text("Research".into()));
    live.insert_pill(origin.1, 0, &tag).unwrap();
    for removed in [false, true] {
        if removed {
            live.delete_text(origin.1, 0..koru_core::text::ANCHOR_LEN)
                .unwrap();
        }
        state.observe(&live, 0, Some(&live.version()));
        sync(&live, &mut second);
        peer.observe(&second, 0, None);
        idle(&mut state);
        idle(&mut peer);
    }
    assert_eq!(store.counts(), (2, 2, 0, 2));
    // Remove a plain letter remotely and the assignment locally. The
    // external edit must not cause any read of the uncommitted change.
    let end = second.text_len(origin.1).unwrap();
    second.delete_text(origin.1, end - 1..end).unwrap();
    set(&mut live, origin, false);
    sync(&second, &mut live);
    state.observe(&live, 0, None);
    assert_eq!(state.local_unacked_origins.len(), 1);
    idle(&mut state);
    sync(&live, &mut store.doc);
    store.seq = 12;
    state.observe(&live, 0, Some(&live.version()));
    store.run(&mut state, &live);
    idle(&mut state);
    assert_eq!(store.counts(), (2, 2, 1, 3));
    assert_eq!(store.writes(origin.0).last(), Some(&(false, 12)));
}

#[test]
fn two_windows_500_rows_unrelated_typing_then_cut_three_origins() {
    let mut store = Store::new(3, true, 500);
    let mut a = copy(&store.doc);
    let mut b = copy(&store.doc);
    let mut first = store.open(&a);
    let mut second = store.open(&b);
    assert_eq!(store.counts(), (6, 2, 0, 6));
    for i in 0..200 {
        let row = if i % 2 == 0 {
            store.other
        } else {
            store.origins[0].1
        };
        a.insert_text(row, a.text_len(row).unwrap(), "k").unwrap();
        first.observe(&a, 0, Some(&a.version()));
        sync(&a, &mut b);
        second.observe(&b, 0, None);
        idle(&mut first);
        idle(&mut second);
    }
    assert_eq!(store.counts(), (6, 2, 0, 6));
    for &origin in &store.origins {
        set(&mut a, origin, false)
    }
    first.observe(&a, 0, None);
    idle(&mut first);
    sync(&a, &mut store.doc);
    store.seq = 12;
    first.observe(&a, 0, Some(&a.version()));
    sync(&store.doc, &mut b);
    second.observe(&b, 0, None);
    store.run(&mut first, &a);
    store.run(&mut second, &b);
    assert_eq!(store.counts(), (6, 2, 2, 12));
    for &(thread, _) in &store.origins {
        assert_eq!(
            store.writes(thread),
            [(true, 11), (true, 11), (false, 12), (false, 12)]
        );
    }
}

#[test]
fn opposite_external_edit_while_one_read_is_paused_then_no_more_writes() {
    for initial in [false, true] {
        let mut store = Store::new(1, initial, 2);
        let mut live = copy(&store.doc);
        let mut state = store.open(&live);
        let origin = store.origins[0];
        set(&mut store.doc, origin, !initial);
        store.seq = 12;
        sync(&store.doc, &mut live);
        state.observe(&live, 0, None);
        let captured = state.launch(Instant::now()).unwrap();
        let mut next = copy(&store.doc);
        set(&mut next, origin, initial);
        sync(&next, &mut live);
        state.observe(&live, 0, None);
        assert!(state.launch(Instant::now()).is_none());
        store.finish(&mut state, &live, captured);
        store.doc = next;
        store.seq = 13;
        store.run(&mut state, &live);
        idle(&mut state);
        assert_eq!(
            store.writes(origin.0),
            [(initial, 11), (!initial, 12), (initial, 13)]
        );
        assert_eq!((store.snapshots.get(), store.updates.get()), (1, 2));
    }
}

#[test]
fn bundled_external_restore_and_remove_advances_absent_watermark() {
    let mut store = Store::new(1, false, 2);
    let mut live = copy(&store.doc);
    let mut state = store.open(&live);
    let origin = store.origins[0];
    set(&mut store.doc, origin, true);
    set(&mut store.doc, origin, false);
    store.seq = 13;
    sync(&store.doc, &mut live);
    state.observe(&live, 0, None);
    store.run(&mut state, &live);
    idle(&mut state);
    assert_eq!(store.writes(origin.0), [(false, 11), (false, 13)]);
    for _ in 0..4 {
        store.doc.insert_text(store.other, 0, "hi").unwrap()
    }
    sync(&store.doc, &mut live);
    state.observe(&live, 0, None);
    idle(&mut state);
    assert_eq!(store.updates.get(), 1);
}

#[test]
fn lagging_live_has_no_equality_poll_and_catch_up_sends_no_duplicate_report() {
    for initial in [true, false] {
        let mut store = Store::new(1, initial, 2);
        let mut live = copy(&store.doc);
        let origin = store.origins[0];
        set(&mut store.doc, origin, !initial);
        store.seq = 12;
        let mut state = store.open(&live);
        for _ in 0..32 {
            state.observe(&live, 0, None);
            idle(&mut state);
        }
        assert_eq!(store.counts(), (1, 1, 0, 1));
        sync(&store.doc, &mut live);
        state.observe(&live, 0, None);
        store.run(&mut state, &live);
        idle(&mut state);
        assert_eq!(store.writes(origin.0), [(!initial, 12)]);
    }
}

#[test]
fn earliest_ack_wakes_without_erasing_later_uncommitted_version() {
    for same in [true, false] {
        let mut store = Store::new(2, false, 3);
        let mut live = copy(&store.doc);
        let mut state = store.open(&live);
        let first = store.origins[0];
        let second = store.origins[usize::from(!same)];
        set(&mut live, first, true);
        let a = live.version();
        state.observe(&live, 0, None);
        idle(&mut state);
        let batch_a = copy(&live);
        set(&mut live, second, !same);
        let b = live.version();
        state.observe(&live, 0, None);
        idle(&mut state);
        state.observe(&live, 1, None);
        store.run(&mut state, &live);
        idle(&mut state);
        assert_eq!(state.local_unacked_origins.len(), if same { 1 } else { 2 });
        store.doc = batch_a;
        store.seq = 12;
        state.observe(&live, 1, Some(&a));
        store.run(&mut state, &live);
        assert_eq!(state.local_unacked_origins.len(), 1);
        assert_eq!(store.writes(first.0), [(false, 11), (true, 12)]);
        for _ in 0..3 {
            state.observe(&live, 1, Some(&a));
            idle(&mut state);
        }
        sync(&live, &mut store.doc);
        store.seq = 13;
        state.observe(&live, 1, Some(&b));
        store.run(&mut state, &live);
        assert!(state.local_unacked_origins.is_empty());
        idle(&mut state);
        assert_eq!(store.writes(second.0).last(), Some(&(!same, 13)));
    }
}

#[test]
fn import_gap_reseeds_once() {
    let mut store = Store::new(1, true, 2);
    let mut live = copy(&store.doc);
    let mut state = store.open(&live);
    store.doc.insert_text(store.other, 0, "missing").unwrap();
    let skipped = store.doc.version();
    let origin = store.origins[0];
    set(&mut store.doc, origin, false);
    store.seq = 13;
    store
        .gap
        .replace(Some(store.doc.export_updates_since(&skipped).unwrap()));
    sync(&store.doc, &mut live);
    state.observe(&live, 0, None);
    store.run(&mut state, &live);
    idle(&mut state);
    assert_eq!(store.counts(), (1, 2, 1, 2));
    assert_eq!(store.writes(origin.0), [(true, 11), (false, 13)]);
}

#[test]
fn assignment_menu_remove_reports_only_the_last_origin_after_ack_even_with_copies() {
    let mut store = Store::new(1, true, 2);
    let (thread, node) = store.origins[0];
    let other = store.other;
    let first = store.doc.read(node).unwrap().content.attrs()[0].id;
    let second = store
        .doc
        .insert_pill(node, 0, &bot_assignment(thread, "Second"))
        .unwrap();
    let copied = store
        .doc
        .insert_pill(other, 0, &bot_assignment(thread, "Linked"))
        .unwrap();
    let mut live = copy(&store.doc);
    let mut state = store.open(&live);
    live.remove_assignment(other, copied, thread).unwrap();
    state.observe(&live, 0, Some(&live.version()));
    idle(&mut state);
    assert_eq!(store.writes(thread), [(true, 11)]);
    for (attr, revision, present) in [(first, 12, true), (second, 13, false)] {
        let prior = live.version();
        live.remove_assignment(node, attr, thread).unwrap();
        state.observe(&live, 0, Some(&prior));
        assert!(state.local_unacked_origins.contains_key(&thread));
        idle(&mut state);
        assert_eq!(store.writes(thread).last(), Some(&(true, revision - 1)));
        sync(&live, &mut store.doc);
        store.seq = revision;
        state.observe(&live, 0, Some(&live.version()));
        store.run(&mut state, &live);
        assert_eq!(store.writes(thread).last(), Some(&(present, revision)));
        assert!(state.local_unacked_origins.is_empty());
        idle(&mut state);
    }
    assert_eq!(store.writes(thread), [(true, 11), (true, 12), (false, 13)]);
    assert_eq!(store.snapshots.get(), 1);
    assert_eq!(store.updates.get(), 2);
}

#[test]
fn duplicate_pill_and_delete_undo_redo_burst() {
    let mut store = Store::new(1, true, 2);
    let mut live = copy(&store.doc);
    let mut state = store.open(&live);
    let origin = store.origins[0];
    set(&mut live, origin, true);
    state.observe(&live, 0, None);
    sync(&live, &mut store.doc);
    store.seq = 12;
    state.observe(&live, 0, Some(&live.version()));
    store.run(&mut state, &live);
    live.enable_undo();
    live.edit_group(|doc| doc.delete_text(origin.1, 0..2 * koru_core::text::ANCHOR_LEN))
        .unwrap();
    state.observe(&live, 0, Some(&live.version()));
    let flight = state.launch(Instant::now()).unwrap();
    sync(&live, &mut store.doc);
    store.seq = 13;
    assert!(live.undo().unwrap());
    state.observe(&live, 0, Some(&live.version()));
    assert!(live.redo().unwrap());
    state.observe(&live, 0, Some(&live.version()));
    assert!(state.launch(Instant::now()).is_none());
    store.finish(&mut state, &live, flight);
    sync(&live, &mut store.doc);
    store.seq = 15;
    store.run(&mut state, &live);
    idle(&mut state);
    assert_eq!(
        store.writes(origin.0),
        [(true, 11), (true, 12), (false, 13), (false, 15)]
    );
    assert_eq!((store.snapshots.get(), store.updates.get()), (1, 3));
}
