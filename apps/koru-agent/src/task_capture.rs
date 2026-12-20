// SPDX-License-Identifier: MPL-2.0

//! **A task typed into the global Launcher, into the tasks document**, with no
//! window open and whatever the Store is doing.
//!
//! One thread takes the records of the [capture spool](crate::capture_spool)
//! in order and has one open attempt at a time. A record leaves the disk only
//! when the Store has said the task is on *its* disk.
//!
//! **A slow Store never makes a second task.** Once an attempt has sent
//! something it stays open until the Store answers, across reconnections,
//! because the session sends the very same operations again. Another attempt
//! starts only when the first is over: this process ended, or the Store
//! refused it for good. Then the document itself is asked whether it has the
//! task, whose id was chosen before anything was written.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::time::Duration;

use koru_core::ids::ListId;
use koru_core::{NodeId, WorkspaceDoc};
use koru_store_core::errors::{Code, Error};
use koru_store_core::ids::{DocumentId, ProfileId, WorkspaceId};
use koru_store_core::peer_lease::{self, PeerLease};
use koru_workspace::pasted::is_final;
use koru_workspace::store::{ClientFactory, StoreSession};
use koru_workspace::tasks::{self, PlantedTask};
use uuid::Uuid;

use crate::capture_spool::{Captured, Record, Spool, TaskCapture};

/// How often an open attempt looks for the Store's answer.
const POLL: Duration = Duration::from_millis(15);
/// The wait before the Store is tried again, doubling up to the second.
const RETRY_FIRST: Duration = Duration::from_millis(250);
const RETRY_MOST: Duration = Duration::from_secs(5);
/// How many times the Store may refuse one record before it is set aside until
/// the Agent starts again.
const REFUSALS: u32 = 3;

/// A task that is in the Store, and what it was then.
#[derive(Clone)]
pub struct Receipt {
    /// The record it came from.
    pub id: Uuid,
    pub profile: ProfileId,
    pub workspace: WorkspaceId,
    pub document: DocumentId,
    /// The list it went to; `None` is the Inbox, also where a task goes whose
    /// list was deleted meanwhile.
    pub list: Option<String>,
    planted: PlantedTask,
}

impl Receipt {
    /// For a task that was saved with something pasted under it.
    pub fn of(
        id: Uuid,
        (profile, workspace): (ProfileId, WorkspaceId),
        saved: &koru_workspace::pasted::Saved,
    ) -> Option<Self> {
        Some(Self {
            id,
            profile,
            workspace,
            document: saved.document?,
            list: saved.list.clone(),
            planted: (**saved.task.as_ref()?).clone(),
        })
    }

    pub fn node(&self) -> NodeId {
        self.planted.node()
    }

    #[cfg(test)]
    pub(crate) fn for_test(id: Uuid, profile: ProfileId, workspace: WorkspaceId) -> Self {
        let node = NodeId::from_uuid(Uuid::new_v4());
        let mut doc = WorkspaceDoc::create(
            koru_core::WorkspaceId::from_uuid(workspace.as_uuid()),
            "Tasks",
        )
        .unwrap();
        tasks::seed_task_list(&mut doc).unwrap();
        tasks::plant_native_task_with_id(&mut doc, node, "a task", None, None, None, None).unwrap();
        Self {
            id,
            profile,
            workspace,
            document: DocumentId::new(),
            list: None,
            planted: PlantedTask::read(&doc, node).unwrap(),
        }
    }
}

impl std::fmt::Debug for Receipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Receipt({})", self.id)
    }
}

/// What became of undoing a capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TakenBack {
    Removed,
    /// Somebody worked on it since: it stays.
    Changed,
    /// The Store could not be asked.
    Failed,
}

#[derive(Clone, Debug)]
pub enum CaptureEvent {
    Saved(Box<Receipt>),
    /// It cannot be delivered now and no longer stands in the others' way. Its
    /// file stays.
    SetAside(Uuid),
    TakenBack(Uuid, TakenBack),
}

enum Job {
    Save { record: Record, refused: u32 },
    TakeBack(Box<Receipt>),
}

/// The thread, as the window thread holds it.
pub struct Captures {
    jobs: mpsc::Sender<Job>,
    stop: Arc<AtomicBool>,
}

impl Captures {
    /// Start delivering: first `waiting`, which an earlier Agent left on the
    /// disk, then whatever is [saved](Self::save).
    pub fn start(
        spool: Spool,
        store_root: PathBuf,
        connect: ClientFactory,
        waiting: Vec<Record>,
        report: impl Fn(CaptureEvent) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (jobs, inbox) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let mut worker = Worker {
            spool,
            store_root,
            connect,
            stop: stop.clone(),
            lease: None,
            report: Box::new(report),
        };
        let waiting = waiting
            .into_iter()
            .map(|record| Job::Save { record, refused: 0 })
            .collect();
        std::thread::Builder::new()
            .name("koru-agent captures".into())
            .spawn(move || worker.run(&inbox, waiting))?;
        Ok(Self { jobs, stop })
    }

    /// Deliver a record whose file is on the disk already.
    pub fn save(&self, record: Record) {
        let _ = self.jobs.send(Job::Save { record, refused: 0 });
    }

    /// Delete the task again, if nobody has touched it.
    pub fn take_back(&self, receipt: Receipt) {
        let _ = self.jobs.send(Job::TakeBack(Box::new(receipt)));
    }
}

impl Drop for Captures {
    /// The files are what remembers: whatever is open is left as a crash
    /// would leave it, and the next Agent goes on from there.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Why a job did not finish.
enum Trouble {
    /// There is no Store to talk to yet. Everything waits.
    NoStore,
    /// This one did not work. The others may.
    Refused(Error),
    /// And it never will.
    Never(Error),
    /// The Agent is going away.
    Stopped,
}

impl From<Error> for Trouble {
    fn from(error: Error) -> Self {
        if is_final(error.code) {
            Self::Never(error)
        } else {
            Self::Refused(error)
        }
    }
}

struct Worker {
    spool: Spool,
    store_root: PathBuf,
    connect: ClientFactory,
    stop: Arc<AtomicBool>,
    /// The saved writer identity, once something was written. Without one each
    /// write goes out on a fresh identity, which costs the document a few
    /// bytes and nothing else.
    lease: Option<PeerLease>,
    report: Box<dyn Fn(CaptureEvent) + Send>,
}

impl Worker {
    fn run(&mut self, inbox: &mpsc::Receiver<Job>, mut waiting: VecDeque<Job>) {
        let mut pause = RETRY_FIRST;
        // How many jobs in a row went to the back of the line.
        let mut turned_away = 0;
        while !self.stopping() {
            if waiting.is_empty() {
                match inbox.recv() {
                    Ok(job) => waiting.push_back(job),
                    Err(_) => return,
                }
            }
            loop {
                match inbox.try_recv() {
                    Ok(job) => waiting.push_back(job),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            let Some(job) = waiting.pop_front() else {
                continue;
            };
            let again = match job {
                Job::TakeBack(receipt) => {
                    let outcome = match self.take_back(&receipt) {
                        Ok(true) => TakenBack::Removed,
                        Ok(false) => TakenBack::Changed,
                        Err(_) => TakenBack::Failed,
                    };
                    (self.report)(CaptureEvent::TakenBack(receipt.id, outcome));
                    None
                }
                Job::Save { record, refused } => self.deliver(record, refused),
            };
            match again {
                None => {
                    (pause, turned_away) = (RETRY_FIRST, 0);
                    continue;
                }
                Some((job, true)) => {
                    waiting.push_front(job);
                    turned_away = 0;
                }
                Some((job, false)) => {
                    waiting.push_back(job);
                    turned_away += 1;
                    if turned_away < waiting.len() {
                        continue;
                    }
                    turned_away = 0;
                }
            }
            // Something new is worth trying at once; a closed channel is the
            // Agent going away.
            match inbox.recv_timeout(pause) {
                Ok(job) => waiting.push_back(job),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            pause = (pause * 2).min(RETRY_MOST);
        }
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Deliver one record, or answer what to try again and whether it keeps
    /// its place in the line.
    fn deliver(&mut self, mut record: Record, refused: u32) -> Option<(Job, bool)> {
        let id = record.id;
        match self.save(&mut record) {
            Ok(receipt) => {
                self.spool.remove(id);
                remember(&self.connect, &receipt);
                (self.report)(CaptureEvent::Saved(Box::new(receipt)));
                None
            }
            Err(Trouble::Stopped) => None,
            Err(Trouble::NoStore) => Some((Job::Save { record, refused }, true)),
            Err(Trouble::Refused(error)) if refused + 1 < REFUSALS => {
                tracing::info!(%id, code = ?error.code, "a captured task was not taken; trying again");
                let refused = refused + 1;
                Some((Job::Save { record, refused }, false))
            }
            Err(Trouble::Refused(error) | Trouble::Never(error)) => {
                tracing::warn!(%id, code = ?error.code, "a captured task cannot be delivered and is set aside");
                (self.report)(CaptureEvent::SetAside(id));
                None
            }
        }
    }

    fn client(&self) -> Result<koru_api_client::Client, Trouble> {
        (self.connect)().map_err(|_| Trouble::NoStore)
    }

    fn save(&mut self, record: &mut Record) -> Result<Receipt, Trouble> {
        let workspace = record.workspace_id;
        let client = self.client()?;
        let Captured::Task(task) = &record.what else {
            return Err(Error::new(Code::InvalidRequest, "not a task").into());
        };
        let list = match &task.list_id {
            Some(id) => client
                .store()
                .task_lists(workspace)?
                .into_iter()
                .any(|list| list.id == *id)
                .then(|| id.clone()),
            None => None,
        };
        let document = self.document(&client, record)?;
        let Captured::Task(task) = &record.what else {
            unreachable!("it was a task a moment ago");
        };
        let (mut session, mut doc) = self.open(workspace, document)?;
        let node = NodeId::from_uuid(task.node_id);
        if doc.read(node).is_err() {
            plant(&mut doc, node, task, list.as_deref())?;
            self.until_durable(&mut session, &mut doc)?;
        }
        session.leave();
        Ok(Receipt {
            id: record.id,
            profile: record.profile_id,
            workspace,
            document,
            list,
            planted: PlantedTask::read(&doc, node).map_err(unreadable)?,
        })
    }

    /// The tasks document this record goes into, **on the disk before it is
    /// used**: another attempt after a crash looks in the same one.
    fn document(
        &self,
        client: &koru_api_client::Client,
        record: &mut Record,
    ) -> Result<DocumentId, Trouble> {
        let workspace = record.workspace_id;
        let Captured::Task(task) = &mut record.what else {
            return Err(Error::new(Code::InvalidRequest, "not a task").into());
        };
        let chosen = task.document_id;
        let found = tasks::find_task_list(client, workspace, chosen)?;
        let document = found.or(chosen).unwrap_or_default();
        if chosen != Some(document) {
            task.document_id = Some(document);
            self.spool.write(record).map_err(|error| {
                Trouble::Refused(Error::new(Code::StorageFailed, error.kind().to_string()))
            })?;
        }
        if found.is_none() {
            tasks::create_seeded_task_list(client, workspace, document)?;
        }
        Ok(document)
    }

    /// The document as the Store has it, ready to be written on this worker's
    /// own writer identity.
    fn open(
        &mut self,
        workspace: WorkspaceId,
        document: DocumentId,
    ) -> Result<(StoreSession, WorkspaceDoc), Trouble> {
        let (session, snapshot) =
            StoreSession::join_with_client_factory(self.connect.clone(), workspace, document)?;
        let mut doc = WorkspaceDoc::from_snapshot(&snapshot).map_err(unreadable)?;
        if self.lease.is_none() {
            let owed =
                |peer| koru_workspace::store::outbox::holds_replica(Some(&self.store_root), peer);
            self.lease = PeerLease::acquire(&peer_lease::pool_dir(&self.store_root), &owed)
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "the peer pool is unusable; capturing on fresh peers");
                    None
                });
        }
        if let Some(lease) = &self.lease
            && let Err(error) = doc.doc().set_peer_id(lease.peer())
        {
            tracing::warn!(%error, "the saved peer could not be set; capturing on a fresh one");
        }
        doc.stamp_workspace_id(koru_core::WorkspaceId::from_uuid(workspace.as_uuid()))
            .map_err(unreadable)?;
        tasks::seed_task_list(&mut doc)?;
        Ok((session, doc))
    }

    /// Send what `doc` holds and **stay until the Store has it on its disk**,
    /// however long that takes.
    fn until_durable(
        &mut self,
        session: &mut StoreSession,
        doc: &mut WorkspaceDoc,
    ) -> Result<(), Trouble> {
        if let Some(lease) = &mut self.lease
            && let Err(error) = lease.sending()
        {
            // The next holder could not be told that this identity is in use.
            // The work is written on it already, so the slot is given up.
            tracing::warn!(%error, "the peer slot could not be marked");
            let _ = lease.retire();
            self.lease = None;
        }
        loop {
            // An error here is the connection's. The session says so when it
            // is final, and otherwise sends the same operations again.
            let _ = session.publish(doc);
            let _ = session.drain(doc);
            if !session.owes(doc) {
                break;
            }
            if let Some(why) = session.stopped() {
                let error = Error::new(Code::StorageFailed, why.to_owned());
                if let Some(lease) = &mut self.lease
                    && lease.retire().is_err()
                {
                    self.lease = None;
                }
                return Err(Trouble::Refused(error));
            }
            if self.stopping() {
                return Err(Trouble::Stopped);
            }
            std::thread::sleep(POLL);
        }
        if let Some(lease) = &mut self.lease
            && lease.confirmed().is_err()
        {
            self.lease = None;
        }
        Ok(())
    }

    fn take_back(&mut self, receipt: &Receipt) -> Result<bool, Trouble> {
        let (mut session, mut doc) = self.open(receipt.workspace, receipt.document)?;
        let removed = tasks::take_back(&mut doc, &receipt.planted).map_err(unreadable)?;
        if removed {
            self.until_durable(&mut session, &mut doc)?;
        }
        session.leave();
        Ok(removed)
    }
}

/// It is the newest thing in Recent. Only a list on this computer: not
/// being able to write it changes nothing about the task.
pub(crate) fn remember(connect: &ClientFactory, receipt: &Receipt) {
    let Ok(client) = connect() else { return };
    let _ = client.record_recent(&koru_api_client::RecordRecent {
        kind: koru_api_client::RecentKind::Task,
        profile_id: receipt.profile,
        workspace_id: Some(receipt.workspace),
        target_id: receipt.document.to_storage(),
        sub_id: Some(receipt.node().to_storage()),
    });
}

fn plant(
    doc: &mut WorkspaceDoc,
    node: NodeId,
    task: &TaskCapture,
    list: Option<&str>,
) -> Result<(), Error> {
    let due = task.due.as_ref().and_then(|due| due.temporal());
    let list = list.and_then(ListId::parse);
    tasks::plant_native_task_with_id(doc, node, &task.title, due, list, None, None).map(|_| ())
}

fn unreadable(error: koru_core::StoreError) -> Error {
    Error::new(Code::CorruptState, format!("the tasks document: {error}"))
}

#[cfg(test)]
mod tests;
