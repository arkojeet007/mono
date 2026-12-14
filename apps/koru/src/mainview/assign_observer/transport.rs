// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_ai_core::{
    ChatId,
    bots::{
        assignment::OriginCursor,
        references::{MAX_REFERENCE_TARGETS, ReferenceTarget},
    },
};
use koru_api_client::bot_threads::{Command, Response};

impl From<koru_store_core::Error> for Failure {
    fn from(error: koru_store_core::Error) -> Self {
        use koru_store_core::Code;
        match error.code {
            Code::Forbidden | Code::Unauthenticated => Self::Denied,
            Code::DocumentNotFound | Code::WorkspaceNotFound | Code::ProfileNotFound => {
                Self::Unavailable
            }
            _ => Self::Offline,
        }
    }
}

fn bot_failure(code: &str) -> Failure {
    match code {
        "forbidden" | "unauthenticated" | "wrong_owner" | "not_allowed" | "access_denied" => {
            Failure::Denied
        }
        "not_found" => Failure::Unavailable,
        _ => Failure::Offline,
    }
}

type Origins = (Vec<OriginCursor>, Option<OriginCursor>);

pub(super) trait Transport {
    fn origins(&self, key: Key, after: Option<OriginCursor>) -> Result<Origins, Failure>;
    fn read(&self, key: Key, from: Option<VersionVector>) -> Result<(Vec<u8>, u64), Failure>;
    fn report(&self, thread: Uuid, present: bool, seq: u64) -> Result<(), Failure>;
}

/// Ordinary Store discovery carries no bots.manage grant. Keep the two
/// sessions separate, just as the Bot tab and document editor do.
struct Gateway<'a> {
    bots: &'a Client,
    store: &'a Client,
}

impl Transport for Gateway<'_> {
    fn origins(
        &self,
        (workspace, document): Key,
        after: Option<OriginCursor>,
    ) -> Result<Origins, Failure> {
        match self
            .bots
            .ai()
            .bot_thread(&Command::AssignmentOrigins {
                workspace_id: workspace.as_uuid(),
                document_id: document.as_uuid(),
                after,
            })
            .map_err(|e| bot_failure(&e.code))?
        {
            Response::AssignmentOrigins { items, next } => {
                // A known trashed document is distinct from an inaccessible
                // one. Do not read its bytes or reconcile a guessed absence.
                if after.is_none()
                    && !items.is_empty()
                    && !koru_workspace_host::runpill::assignment_document(
                        self.store, workspace, document,
                    )?
                {
                    return Err(Failure::Removed);
                }
                Ok((items, next))
            }
            _ => Err(Failure::Offline),
        }
    }

    fn read(
        &self,
        (workspace, document): Key,
        from: Option<VersionVector>,
    ) -> Result<(Vec<u8>, u64), Failure> {
        use koru_store_core::ids::{DocumentId, WorkspaceId};
        let workspace = WorkspaceId::from_uuid(workspace.as_uuid());
        let document = DocumentId::from_uuid(document.as_uuid());
        match from {
            Some(v) => self
                .store
                .store()
                .updates_since_with_seq(workspace, document, &v.encode()),
            None => self.store.store().snapshot_with_seq(workspace, document),
        }
        .map_err(Failure::from)
    }

    fn report(&self, id: Uuid, present: bool, seq: u64) -> Result<(), Failure> {
        let thread = ChatId::from_uuid(id);
        match self
            .bots
            .ai()
            .bot_thread(&Command::ReconcileOriginLink {
                thread,
                observed_present: present,
                store_doc_rev: seq,
            })
            .map_err(|e| bot_failure(&e.code))?
        {
            Response::OriginLink { thread: actual, .. } if actual == thread => Ok(()),
            _ => Err(Failure::Offline),
        }
    }
}

/// Moved into the single worker for a read, then returned to the window.
/// There is no lock that could block the event loop on Store or the engine.
#[derive(Default)]
pub(super) struct Replica {
    pub origins: HashMap<Uuid, Option<NodeId>>,
    pub nodes: HashMap<Uuid, Option<NodeId>>,
    doc: Option<AssignmentReplica>,
    last_reported: HashMap<Uuid, (bool, u64)>,
}

impl Replica {
    pub(super) fn reported(&self, id: Uuid) -> Option<bool> {
        self.last_reported.get(&id).map(|(present, _)| *present)
    }

    pub fn reconcile(
        &mut self,
        api: &impl Transport,
        key: Key,
        flight: &InFlight,
    ) -> Result<(), Failure> {
        if flight.discover {
            let mut origins = HashMap::new();
            let mut cursor = None;
            loop {
                let (page, next) = api.origins(key, cursor)?;
                for origin in page {
                    if origins
                        .insert(origin.thread, origin.node_id.map(NodeId::from_uuid))
                        .is_some()
                    {
                        return Err(Failure::Offline);
                    }
                }
                if next.is_none() {
                    break;
                }
                if next == cursor {
                    return Err(Failure::Offline);
                }
                cursor = next;
            }
            self.origins = origins;
            self.nodes.clear();
            self.last_reported
                .retain(|id, _| self.origins.contains_key(id));
        }
        if self.origins.is_empty() {
            self.doc = None;
            return Ok(());
        }
        let (bytes, mut seq) = api.read(key, self.doc.as_ref().map(AssignmentReplica::version))?;
        if let Some(doc) = self.doc.as_mut() {
            if doc.advance(&bytes).is_err() {
                self.doc = None;
                let (bytes, rev) = api.read(key, None)?;
                seq = rev;
                self.doc = Some(AssignmentReplica::seed(&bytes).map_err(|_| Failure::Offline)?);
            }
        } else {
            self.doc = Some(AssignmentReplica::seed(&bytes).map_err(|_| Failure::Offline)?);
        }
        if seq == 0 {
            return Err(Failure::Offline);
        }
        let doc = self.doc.as_ref().ok_or(Failure::Offline)?;
        for (&thread, &origin) in &self.origins {
            let present = doc.present(origin, thread);
            self.nodes.insert(thread, doc.origin_node(origin));
            // One authoritative delta can race ahead of live notifications
            // for other origins. Report those changes in the same pass.
            let previous = self.last_reported.get(&thread);
            if previous == Some(&(present, seq))
                || (!flight.launch_all
                    && !flight.launch_origins.contains(&thread)
                    && previous.is_some_and(|(was, _)| *was == present))
            {
                continue;
            }
            api.report(thread, present, seq)?;
            self.last_reported.insert(thread, (present, seq));
        }
        Ok(())
    }
}

pub(super) struct StatusJob {
    pub stamp: Stamp,
    pub threads: Vec<Uuid>,
    pub previous: Option<Revision>,
}

pub(super) type StatusReply = (
    Stamp,
    Result<Revision, Failure>,
    Option<Vec<ReferenceSummary>>,
);

/// Only a missing target can be isolated. Never fan out on an authorization
/// failure: that refusal can apply to the entire session.
pub(super) fn resolve(
    batch: &[Uuid],
    fetch: &mut impl FnMut(&[Uuid]) -> Result<Vec<ReferenceSummary>, Failure>,
    all: &mut Vec<ReferenceSummary>,
) -> Result<(), Failure> {
    match fetch(batch) {
        Ok(items) => all.extend(items),
        Err(Failure::Unavailable) if batch.len() > 1 => {
            let (left, right) = batch.split_at(batch.len() / 2);
            resolve(left, fetch, all)?;
            resolve(right, fetch, all)?;
        }
        Err(Failure::Unavailable) => {}
        Err(e) => return Err(e),
    }
    Ok(())
}

pub(super) trait StatusApi {
    fn revision(&self) -> Result<Revision, Failure>;
    fn summaries(&self, batch: &[Uuid]) -> Result<Vec<ReferenceSummary>, Failure>;
}

impl StatusApi for Client {
    fn revision(&self) -> Result<Revision, Failure> {
        self.assignment_status()?.ok_or(Failure::Offline)
    }

    fn summaries(&self, batch: &[Uuid]) -> Result<Vec<ReferenceSummary>, Failure> {
        let targets = batch
            .iter()
            .map(|id| ReferenceTarget::Conversation {
                thread: ChatId::from_uuid(*id),
            })
            .collect();
        match self
            .ai()
            .bot_thread(&Command::ReferenceSummaries { targets })
        {
            Ok(Response::ReferenceSummaries { items }) => Ok(items),
            Ok(_) => Err(Failure::Offline),
            Err(error) => Err(bot_failure(&error.code)),
        }
    }
}

impl StatusJob {
    pub(super) fn run(self, api: &impl StatusApi) -> StatusReply {
        let revision = match api.revision() {
            Ok(revision) => revision,
            Err(error) => return (self.stamp, Err(error), Some(Vec::new())),
        };
        if Some(&revision) == self.previous.as_ref() {
            return (self.stamp, Ok(revision), None);
        }
        let mut all = Vec::new();
        for batch in self.threads.chunks(MAX_REFERENCE_TARGETS) {
            if let Err(error) = resolve(batch, &mut |ids| api.summaries(ids), &mut all) {
                return (self.stamp, Err(error), Some(Vec::new()));
            }
        }
        (self.stamp, Ok(revision), Some(all))
    }
}

pub(super) struct Work {
    pub client: Client,
    pub read: Option<(Key, InFlight, Replica)>,
    pub status: Option<StatusJob>,
}

pub(super) struct Reply {
    pub read: Option<(Key, InFlight, Replica, Result<(), Failure>)>,
    pub status: Option<StatusReply>,
}

pub(super) struct Worker {
    pub tx: std::sync::mpsc::SyncSender<Work>,
    pub rx: std::sync::mpsc::Receiver<Reply>,
}

impl Worker {
    pub fn spawn() -> Option<Self> {
        // Never request a grant from the real Agent in an application test.
        if cfg!(test) {
            return None;
        }
        let (tx, jobs) = std::sync::mpsc::sync_channel::<Work>(1);
        let (results, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("assignment-observer".into())
            .spawn(move || {
                let root = crate::search::gateway_root();
                let mut session: Option<Client> = None;
                while let Ok(job) = jobs.recv() {
                    let client = session.take().map(Ok).unwrap_or_else(|| {
                        crate::bots::link::connect_checked(root.as_deref()).map_err(Failure::from)
                    });
                    let api = client.as_ref().map_err(|failure| *failure);
                    let read = job.read.map(|(key, flight, mut replica)| {
                        let result = api.and_then(|bots| {
                            replica.reconcile(
                                &Gateway {
                                    bots,
                                    store: &job.client,
                                },
                                key,
                                &flight,
                            )
                        });
                        (key, flight, replica, result)
                    });
                    let status = job.status.map(|s| match api {
                        Ok(api) => s.run(api),
                        Err(error) => (s.stamp, Err(error), Some(Vec::new())),
                    });
                    if read.as_ref().is_none_or(|r| r.3.is_ok())
                        && status.as_ref().is_none_or(|s| s.1.is_ok())
                    {
                        session = client.ok();
                    }
                    if results.send(Reply { read, status }).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { tx, rx })
    }
}
