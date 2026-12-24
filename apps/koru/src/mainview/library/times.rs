// SPDX-License-Identifier: MPL-2.0

//! **When each of a workspace's documents last changed, fetched off the
//! frame thread** (Library PLAN.final §5.4, §5.5): what a folder page sorts
//! by and dates its rows with, asked of the store's read model
//! (`POST /v1/previews/times`) on a worker and kept by document.
//!
//! - **One answer covers the workspace**, so a sort is right for cards that
//!   are not in view yet.
//! - **Asked only while a page needs it**: a grid in its arranged order
//!   shows no date and sorts by none, and costs no request.
//! - **One request in flight**, and asked again when the listing moves or a
//!   folder comes to the front ([`LibraryTimes::refresh`]).
//! - **No document is opened** — the store answers from `projection.db`.
//!
//! `KORU_LIBRARY_DEBUG` logs each fetch's count and milliseconds; never a
//! title or an id.

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Instant;

use koru_core::{DocumentId, WorkspaceId};
use koru_store_wire::previews::{ModifiedTimesQuery, ModifiedTimesResponse};

type Answer = Result<ModifiedTimesResponse, String>;

#[derive(Default)]
pub struct LibraryTimes {
    client: Option<koru_api_client::Client>,
    /// The workspace `times` answers for.
    workspace: Option<WorkspaceId>,
    times: HashMap<DocumentId, i64>,
    /// Something may have moved since the last answer.
    stale: bool,
    inflight: Option<(mpsc::Receiver<Answer>, WorkspaceId, Instant)>,
    /// `true` once the store said it has no read model: nothing will come.
    unavailable: bool,
}

impl LibraryTimes {
    pub fn set_client(&mut self, client: Option<koru_api_client::Client>) {
        self.client = client;
    }

    /// When `document` last changed, if `workspace`'s answer has arrived
    /// and names it.
    pub fn get(&self, workspace: Option<WorkspaceId>, document: DocumentId) -> Option<i64> {
        (workspace.is_some() && self.workspace == workspace)
            .then(|| self.times.get(&document).copied())
            .flatten()
    }

    /// **Something may have moved**: the next want asks again. What is held
    /// is kept, so a page keeps its order until the new answer arrives.
    pub fn refresh(&mut self) {
        self.stale = true;
    }

    /// A page of `workspace` sorts or dates by these times: ask, unless the
    /// answer held is this workspace's and nothing moved since. Answers
    /// whether a request went out.
    pub fn want(&mut self, workspace: WorkspaceId) -> bool {
        if self.unavailable || self.inflight.is_some() {
            return false;
        }
        if self.workspace == Some(workspace) && !self.stale {
            return false;
        }
        let Some(client) = self.client.clone() else {
            return false;
        };
        let query = ModifiedTimesQuery {
            workspace: koru_store_core::ids::WorkspaceId::from_uuid(workspace.as_uuid()),
        };
        let (send, receive) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("koru-library-times".into())
            .spawn(move || {
                let _ = send.send(
                    client
                        .store()
                        .modified_times(&query)
                        .map_err(|e| e.to_string()),
                );
            });
        if spawned.is_err() {
            return false;
        }
        self.stale = false;
        self.inflight = Some((receive, workspace, Instant::now()));
        true
    }

    /// Take an answer that has arrived. Answers whether a time changed — a
    /// page to order again.
    pub fn poll(&mut self) -> bool {
        let Some((receive, workspace, started)) = &self.inflight else {
            return false;
        };
        let answer = match receive.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err("the times worker stopped".into()),
        };
        let (workspace, millis) = (*workspace, started.elapsed().as_millis());
        self.inflight = None;
        match answer {
            Ok(response) => {
                if !response.projected {
                    self.unavailable = true;
                }
                let times: HashMap<DocumentId, i64> = response
                    .times
                    .into_iter()
                    .map(|time| {
                        (
                            DocumentId::from_uuid(time.document.as_uuid()),
                            time.modified_at,
                        )
                    })
                    .collect();
                if super::library_debug() {
                    eprintln!("[library] times: {} documents, {millis} ms", times.len());
                }
                let changed = self.workspace != Some(workspace) || self.times != times;
                self.workspace = Some(workspace);
                self.times = times;
                changed
            }
            Err(why) => {
                if super::library_debug() {
                    eprintln!("[library] times failed after {millis} ms: {why}");
                }
                // Asked again the next time something moves, not every pass.
                false
            }
        }
    }

    /// Whether a request is out — the maintenance loop's reason to wake.
    pub fn busy(&self) -> bool {
        self.inflight.is_some()
    }

    /// Stand in for an answer, for a test of what a page does with one.
    #[cfg(test)]
    pub fn set_for_test(&mut self, workspace: WorkspaceId, times: &[(DocumentId, i64)]) {
        self.workspace = Some(workspace);
        self.times = times.iter().copied().collect();
        self.stale = false;
    }
}
