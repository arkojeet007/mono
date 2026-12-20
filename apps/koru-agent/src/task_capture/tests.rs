// SPDX-License-Identifier: MPL-2.0

//! A real gateway over a real Store in a folder of its own, and a wire between
//! them that can be cut or made slow. What is counted is always the tasks in
//! the document, as the next reader would find them.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Mutex;
use std::time::Instant;

use koru_api_client::Client;
use koru_api_gateway_core::{Admission, GatewayState};
use koru_core::Parent;
use koru_store_core::{Locale, Timestamp};

use super::*;
use crate::capture_spool::Due;

/// A wire that passes everything on, unless told to keep the Store's answers.
#[derive(Default)]
struct Wire {
    /// Nothing gets through in either direction: there is no Store.
    cut: AtomicBool,
    /// What the sync socket answers waits here until this is false again.
    slow: AtomicBool,
    /// The answer to the next POST with this in it never arrives.
    lose: Mutex<Option<&'static str>>,
}

mod pasted;

impl Wire {
    fn to(self: &Arc<Self>, port: u16) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let here = listener.local_addr().unwrap().port();
        let wire = self.clone();
        std::thread::spawn(move || {
            for near in listener.incoming().flatten() {
                if wire.cut.load(Ordering::Relaxed) {
                    let _ = near.shutdown(Shutdown::Both);
                    continue;
                }
                let Ok(far) = TcpStream::connect(("127.0.0.1", port)) else {
                    continue;
                };
                wire.clone().join(near, far);
            }
        });
        here
    }

    fn join(self: Arc<Self>, near: TcpStream, far: TcpStream) {
        let sync = Arc::new(AtomicBool::new(false));
        let lost = Arc::new(AtomicBool::new(false));
        let ways = [
            (near.try_clone().unwrap(), far.try_clone().unwrap(), true),
            (far, near, false),
        ];
        for (mut from, mut to, asking) in ways {
            let (wire, sync, lost) = (self.clone(), sync.clone(), lost.clone());
            std::thread::spawn(move || {
                let mut bytes = vec![0; 64 * 1024];
                let mut first = true;
                while let Ok(read @ 1..) = from.read(&mut bytes) {
                    if asking && first && bytes.starts_with(b"GET /v1/sync") {
                        sync.store(true, Ordering::Relaxed);
                    }
                    if asking {
                        let mut lose = wire.lose.lock().unwrap();
                        let said = String::from_utf8_lossy(&bytes[..read]);
                        if lose.is_some_and(|what| said.contains("POST ") && said.contains(what)) {
                            *lose = None;
                            lost.store(true, Ordering::Relaxed);
                        }
                    } else if lost.load(Ordering::Relaxed) {
                        break;
                    }
                    // The handshake always passes.
                    while !asking
                        && !first
                        && sync.load(Ordering::Relaxed)
                        && wire.slow.load(Ordering::Relaxed)
                    {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    first = false;
                    if wire.cut.load(Ordering::Relaxed) || to.write_all(&bytes[..read]).is_err() {
                        break;
                    }
                }
                let _ = to.shutdown(Shutdown::Both);
                let _ = from.shutdown(Shutdown::Both);
            });
        }
    }
}

/// A computer with Koru's Store on it, and somebody capturing tasks.
struct Desk {
    root: tempfile::TempDir,
    state: Arc<GatewayState>,
    wire: Arc<Wire>,
    /// The way straight to the Store, for looking.
    direct: ClientFactory,
    /// The way a capture takes, over the wire.
    connect: ClientFactory,
    profile: ProfileId,
    workspace: WorkspaceId,
    said: Arc<Mutex<Vec<CaptureEvent>>>,
    _runtime: tokio::runtime::Runtime,
}

fn factory(port: u16, token: &str, until: i64) -> ClientFactory {
    let endpoint = format!("http://127.0.0.1:{port}");
    let token = token.to_owned();
    Arc::new(move || {
        let discovery =
            koru_api_client::Discovery::from_loopback_endpoint(&endpoint, token.clone(), until)?;
        let client = Client::new(discovery);
        client.store().documents(WorkspaceId::new()).map_or_else(
            |error| match error.code {
                Code::WorkspaceNotFound => Ok(()),
                _ => Err(error),
            },
            |_| Ok(()),
        )?;
        Ok(client)
    })
}

impl Desk {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = koru_store_server::StoreWorker::new(
            // The shape with no reader process and no network.
            koru_store_server::WorkerConfig::mobile(
                root.path().join("store"),
                koru_channel::segment(),
            ),
        )
        .spawn()
        .unwrap();
        let (profile, workspace) = store
            .client()
            .with_store(|store| {
                let at = Timestamp::now();
                let profile = store
                    .create_profile("Personal", None, None, Locale::default(), at)
                    .unwrap();
                let workspace = store.create_workspace(profile.id, "Notes", at).unwrap();
                (profile.id, workspace.id)
            })
            .unwrap();
        let state =
            GatewayState::new_with_services(koru_channel::segment().into(), store, None, None);
        let now = Timestamp::now().millis();
        let (token, until) = state
            .sessions
            .mint_admitted("koru", &[], Admission::Vouched, now);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let router = koru_api_gateway_core::router(state.clone());
        runtime.spawn(async move { axum::serve(listener, router).await });
        let wire = Arc::new(Wire::default());
        Self {
            direct: factory(port, &token, until),
            connect: factory(wire.to(port), &token, until),
            root,
            state,
            wire,
            profile,
            workspace,
            said: Arc::default(),
            _runtime: runtime,
        }
    }

    fn store_root(&self) -> PathBuf {
        self.root.path().join("store")
    }

    fn spool(&self) -> Spool {
        Spool::beside(&self.store_root())
    }

    fn a_task(&self, title: &str) -> Record {
        Record::new(
            self.profile,
            self.workspace,
            Captured::Task(TaskCapture {
                document_id: None,
                node_id: Uuid::new_v4(),
                title: title.into(),
                due: None,
                list_id: None,
            }),
        )
    }

    /// An Agent starting: it takes up what is on the disk.
    fn agent(&self) -> Captures {
        let said = self.said.clone();
        Captures::start(
            self.spool(),
            self.store_root(),
            self.connect.clone(),
            self.spool().open(),
            move |event| said.lock().unwrap().push(event),
        )
        .unwrap()
    }

    /// Enter in the Launcher.
    fn capture(&self, agent: &Captures, record: &Record) {
        self.spool().write(record).unwrap();
        agent.save(record.clone());
    }

    fn document(&self) -> Option<WorkspaceDoc> {
        let client = (self.direct)().unwrap();
        let id = tasks::find_task_list(&client, self.workspace, None).unwrap()?;
        let snapshot = client.store().snapshot(self.workspace, id).unwrap();
        Some(WorkspaceDoc::from_snapshot(&snapshot).unwrap())
    }

    /// The titles in the tasks document, in order.
    fn titles(&self) -> Vec<String> {
        let Some(doc) = self.document() else {
            return Vec::new();
        };
        let roots = doc.children(Parent::Root).unwrap();
        assert_eq!(roots.len(), 1, "one title row");
        doc.children(Parent::Node(roots[0]))
            .unwrap()
            .into_iter()
            .filter(|node| koru_core::tasks::is_task_node(&doc, *node).unwrap())
            .map(|node| {
                let node = doc.read(node).unwrap();
                node.content.as_text().unwrap().to_owned()
            })
            .collect()
    }

    fn receipts(&self) -> Vec<Receipt> {
        self.said
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                CaptureEvent::Saved(receipt) => Some((**receipt).clone()),
                _ => None,
            })
            .collect()
    }

    #[track_caller]
    fn until(&self, what: &str, mut holds: impl FnMut(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !holds(self) {
            assert!(Instant::now() < end, "never happened: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[track_caller]
    fn saved(&self, count: usize) {
        self.until("saved", |desk| desk.receipts().len() == count);
        assert!(self.spool().open().is_empty(), "the files are gone");
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.state.stop_workers();
    }
}

/// **The Store is stopped before Enter and started later**, and no Koru window
/// is ever opened.
#[test]
fn a_task_captured_without_a_store_is_there_once_when_it_starts() {
    let desk = Desk::new();
    desk.wire.cut.store(true, Ordering::Relaxed);
    let agent = desk.agent();
    desk.capture(&agent, &desk.a_task("Buy oat milk"));
    std::thread::sleep(Duration::from_millis(400));
    assert!(desk.titles().is_empty());
    desk.wire.cut.store(false, Ordering::Relaxed);
    desk.saved(1);
    assert_eq!(desk.titles(), ["Buy oat milk"]);
}

/// **The Agent dies right after Enter**: only the file is left.
#[test]
fn a_task_whose_agent_died_at_once_is_there_once_after_the_next_start() {
    let desk = Desk::new();
    desk.spool().write(&desk.a_task("Buy oat milk")).unwrap();
    let _agent = desk.agent();
    desk.saved(1);
    assert_eq!(desk.titles(), ["Buy oat milk"]);
}

/// **The Agent dies after the Store wrote and before it heard so.**
#[test]
fn a_task_the_store_has_already_is_not_written_again() {
    let desk = Desk::new();
    desk.wire.slow.store(true, Ordering::Relaxed);
    let agent = desk.agent();
    desk.capture(&agent, &desk.a_task("Buy oat milk"));
    desk.until("the Store has it", |desk| desk.titles().len() == 1);
    assert!(desk.receipts().is_empty(), "nobody has heard");
    drop(agent);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(desk.spool().open().len(), 1, "the file is still there");

    desk.wire.slow.store(false, Ordering::Relaxed);
    let _agent = desk.agent();
    desk.saved(1);
    assert_eq!(desk.titles(), ["Buy oat milk"]);
}

/// **Two captures while the Store starts**: both, once each, in order.
#[test]
fn captures_made_while_the_store_starts_arrive_in_order() {
    let desk = Desk::new();
    desk.wire.cut.store(true, Ordering::Relaxed);
    let agent = desk.agent();
    desk.capture(&agent, &desk.a_task("first"));
    std::thread::sleep(Duration::from_millis(100));
    desk.capture(&agent, &desk.a_task("second"));
    desk.wire.cut.store(false, Ordering::Relaxed);
    desk.saved(2);
    assert_eq!(desk.titles(), ["first", "second"]);
}

/// **The Store is slow, not stopped**, and another task is captured while the
/// first one waits for its answer.
#[test]
fn a_slow_store_gets_each_task_once() {
    let desk = Desk::new();
    desk.wire.slow.store(true, Ordering::Relaxed);
    let agent = desk.agent();
    desk.capture(&agent, &desk.a_task("first"));
    std::thread::sleep(Duration::from_millis(500));
    desk.capture(&agent, &desk.a_task("second"));
    std::thread::sleep(Duration::from_millis(500));
    assert!(desk.receipts().is_empty());
    desk.wire.slow.store(false, Ordering::Relaxed);
    desk.saved(2);
    assert_eq!(desk.titles(), ["first", "second"]);
}

/// The connection drops while the answer is on its way: the same attempt goes
/// on over the next one.
#[test]
fn a_dropped_connection_does_not_make_a_second_task() {
    let desk = Desk::new();
    desk.wire.slow.store(true, Ordering::Relaxed);
    let agent = desk.agent();
    desk.capture(&agent, &desk.a_task("Buy oat milk"));
    desk.until("the Store has it", |desk| desk.titles().len() == 1);
    desk.wire.cut.store(true, Ordering::Relaxed);
    desk.wire.slow.store(false, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(200));
    desk.wire.cut.store(false, Ordering::Relaxed);
    desk.saved(1);
    assert_eq!(desk.titles(), ["Buy oat milk"]);
}

/// A workspace that never had a task gets its tasks document, with a title row
/// and the task under it, and the next capture uses the same one.
#[test]
fn the_first_task_of_a_workspace_makes_its_tasks_document() {
    let desk = Desk::new();
    let agent = desk.agent();
    let mut record = desk.a_task("Call the bank");
    let Captured::Task(task) = &mut record.what else {
        unreachable!()
    };
    task.due = Some(Due::Date {
        date: "2026-12-18".into(),
    });
    desk.capture(&agent, &record);
    desk.saved(1);
    desk.capture(&agent, &desk.a_task("and another"));
    desk.saved(2);
    assert_eq!(desk.titles(), ["Call the bank", "and another"]);
    let receipts = desk.receipts();
    assert_eq!(receipts[0].document, receipts[1].document);
    let doc = desk.document().unwrap();
    let due = doc.read(receipts[0].node()).unwrap().due();
    assert!(due.is_some(), "the date came with it");
    // What an open Tasks page asks when it is told that something moved.
    let query = koru_store_wire::tasks::TaskQuery {
        workspaces: vec![desk.workspace],
        limit: 25,
        ..Default::default()
    };
    let client = (desk.direct)().unwrap();
    desk.until("the Tasks page has both", |_| {
        client.store().query_tasks(&query).unwrap().rows.len() == 2
    });
}

/// Dying between remembering the document and making it: the next start makes
/// that very one.
#[test]
fn a_document_that_was_chosen_and_never_made_is_made_once() {
    let desk = Desk::new();
    let mut record = desk.a_task("Buy oat milk");
    let chosen = DocumentId::new();
    let Captured::Task(task) = &mut record.what else {
        unreachable!()
    };
    task.document_id = Some(chosen);
    desk.spool().write(&record).unwrap();
    let _agent = desk.agent();
    desk.saved(1);
    assert_eq!(desk.receipts()[0].document, chosen);
    assert_eq!(desk.titles(), ["Buy oat milk"]);
}

/// **One that can never be delivered stands in nobody's way**, and its file
/// stays.
#[test]
fn a_task_for_a_workspace_that_is_gone_is_set_aside() {
    let desk = Desk::new();
    let agent = desk.agent();
    let mut lost = desk.a_task("lost");
    lost.workspace_id = WorkspaceId::new();
    desk.capture(&agent, &lost);
    desk.capture(&agent, &desk.a_task("Buy oat milk"));
    desk.until("saved", |desk| desk.receipts().len() == 1);
    assert_eq!(desk.titles(), ["Buy oat milk"]);
    assert!(
        desk.said
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, CaptureEvent::SetAside(id) if *id == lost.id))
    );
    assert!(desk.spool().open() == [lost]);
}

#[test]
fn a_task_for_a_deleted_list_goes_to_the_inbox() {
    let desk = Desk::new();
    let agent = desk.agent();
    let mut record = desk.a_task("Buy oat milk");
    let Captured::Task(task) = &mut record.what else {
        unreachable!()
    };
    task.list_id = Some(ListId::new().to_storage());
    desk.capture(&agent, &record);
    desk.saved(1);
    let receipt = &desk.receipts()[0];
    assert_eq!(receipt.list, None);
    let doc = desk.document().unwrap();
    let task = doc.read(receipt.node()).unwrap();
    assert!(task.attr(koru_core::attributes::KEY_LIST).is_none());
}

/// Undo takes the task away again, unless somebody has worked on it.
#[test]
fn undo_removes_a_task_nobody_touched() {
    let desk = Desk::new();
    let agent = desk.agent();
    desk.capture(&agent, &desk.a_task("Buy oat milk"));
    desk.capture(&agent, &desk.a_task("Call the bank"));
    desk.saved(2);
    let receipts = desk.receipts();

    // Somebody writes a note under the second.
    let (mut session, snapshot) = StoreSession::join_with_client_factory(
        desk.direct.clone(),
        desk.workspace,
        receipts[1].document,
    )
    .unwrap();
    let mut doc = WorkspaceDoc::from_snapshot(&snapshot).unwrap();
    doc.insert(
        Parent::Node(receipts[1].node()),
        koru_core::Node::paragraph("ask about the card").unwrap(),
    )
    .unwrap();
    while session.owes(&doc) {
        session.publish(&doc).unwrap();
        session.drain(&mut doc).unwrap();
        std::thread::sleep(POLL);
    }

    for receipt in &receipts {
        agent.take_back(receipt.clone());
    }
    let outcomes = |desk: &Desk| -> Vec<TakenBack> {
        desk.said
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                CaptureEvent::TakenBack(_, outcome) => Some(*outcome),
                _ => None,
            })
            .collect()
    };
    desk.until("undone", |desk| outcomes(desk).len() == 2);
    assert_eq!(outcomes(&desk), [TakenBack::Removed, TakenBack::Changed]);
    assert_eq!(desk.titles(), ["Call the bank"]);
}

/// Many captures leave the document with the writers it had: the same saved
/// identity is used again, and handed on clean.
#[test]
fn captures_write_on_one_saved_identity() {
    let desk = Desk::new();
    for title in ["one", "two", "three"] {
        let agent = desk.agent();
        desk.capture(&agent, &desk.a_task(title));
        desk.until("saved", |desk| {
            desk.titles().last().is_some_and(|t| t == title)
        });
        desk.until("its file is gone", |desk| desk.spool().open().is_empty());
        drop(agent);
        std::thread::sleep(Duration::from_millis(50));
    }
    let writers = desk.document().unwrap().version().len();
    // The one that made the document, and the one every capture wrote on.
    assert!(writers <= 2, "{writers} writers for three tasks");
}

/// **A document named in the Launcher while the Store is still starting** is
/// there once, whole, under the id that is opened afterwards.
#[test]
fn a_named_document_waits_for_the_store_and_is_made_once() {
    let desk = Desk::new();
    desk.wire.cut.store(true, Ordering::Relaxed);
    let (told, heard) = std::sync::mpsc::channel();
    let document = DocumentId::new();
    let _save = koru_workspace::pasted::Saving::start(
        desk.connect.clone(),
        desk.workspace,
        koru_workspace::pasted::Content::Text(String::new()),
        koru_workspace::pasted::Into::Document {
            id: document,
            title: "Plans".into(),
        },
        move |ended| told.send(ended.is_ok()).unwrap(),
    )
    .unwrap();
    assert!(heard.recv_timeout(Duration::from_millis(300)).is_err());
    desk.wire.cut.store(false, Ordering::Relaxed);
    assert!(heard.recv_timeout(Duration::from_secs(20)).unwrap());

    let client = (desk.direct)().unwrap();
    let listed = client.store().documents(desk.workspace).unwrap();
    let plans: Vec<_> = listed
        .iter()
        .filter(|entry| entry.title == "Plans")
        .collect();
    assert!(matches!(&plans[..], [entry] if entry.id == document));
    let snapshot = client.store().snapshot(desk.workspace, document).unwrap();
    let doc = WorkspaceDoc::from_snapshot(&snapshot).unwrap();
    let roots = doc.children(Parent::Root).unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(doc.children(Parent::Node(roots[0])).unwrap().len(), 1);
}

/// Stopped before the Store was there, nothing is made and nobody is told.
#[test]
fn a_named_document_that_was_stopped_is_not_made() {
    let desk = Desk::new();
    desk.wire.cut.store(true, Ordering::Relaxed);
    let (told, heard) = std::sync::mpsc::channel();
    let document = DocumentId::new();
    let save = koru_workspace::pasted::Saving::start(
        desk.connect.clone(),
        desk.workspace,
        koru_workspace::pasted::Content::Text(String::new()),
        koru_workspace::pasted::Into::Document {
            id: document,
            title: "Plans".into(),
        },
        move |ended| told.send(ended.is_ok()).unwrap(),
    )
    .unwrap();
    save.stop();
    // Its end of the line is dropped with the thread.
    assert_eq!(
        heard.recv_timeout(Duration::from_secs(20)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    );
    desk.wire.cut.store(false, Ordering::Relaxed);
    let client = (desk.direct)().unwrap();
    let listed = client.store().documents(desk.workspace).unwrap();
    assert!(listed.iter().all(|entry| entry.title != "Plans"));
}
