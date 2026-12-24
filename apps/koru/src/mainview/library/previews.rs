// SPDX-License-Identifier: MPL-2.0

//! **The Library's previews, fetched off the frame thread** (Library
//! PLAN.final §5.4): what each card in view draws, asked of the store's read
//! model (`POST /v1/previews`) on a worker and kept by document.
//!
//! The rules the plan sets, and where each is kept:
//!
//! - **Only the cards in view are asked for.** The folder page says which
//!   items it has laid out ([`crate::library_page::LibraryPage::in_view`]);
//!   nothing else is fetched.
//! - **One request in flight.** What is wanted while one is out waits for it,
//!   so a fast scroll is one request per pause, not one per frame.
//! - **Asked again when the listing moves.** A preview is keyed by the read
//!   model's revision; a document edited since is asked again on the next
//!   listing push or the next time its folder comes in front
//!   ([`LibraryPreviews::refresh`]), and a card whose revision did not move
//!   keeps its laid-out miniature.
//! - **No document is opened** — the store answers from `projection.db`.
//!
//! `KORU_LIBRARY_DEBUG` logs each fetch's counts and milliseconds; never a
//! title, a text or an id.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use koru_core::DocumentId;
use koru_store_wire::previews::{DocumentPreview, PreviewQuery, PreviewResponse};

/// The most nodes a page's card asks for: its first screen, and some.
pub const PAGE_NODES: usize = 40;

fn debug() -> bool {
    super::library_debug()
}

type Answer = Result<PreviewResponse, String>;

#[derive(Default)]
pub struct LibraryPreviews {
    client: Option<koru_api_client::Client>,
    /// The latest answer per document.
    cache: HashMap<DocumentId, Arc<DocumentPreview>>,
    /// Asked since the last refresh — answered, absent from the read model,
    /// or in flight — so a card is not asked for twice between refreshes.
    asked: HashSet<DocumentId>,
    /// Wanted while a request was out.
    queued: Vec<DocumentId>,
    inflight: Option<(mpsc::Receiver<Answer>, Instant, usize)>,
    /// `false` once the store said it has no read model: nothing will come.
    unavailable: bool,
}

impl LibraryPreviews {
    pub fn set_client(&mut self, client: Option<koru_api_client::Client>) {
        self.client = client;
    }

    /// The preview `document` has, if one has arrived.
    pub fn get(&self, document: DocumentId) -> Option<Arc<DocumentPreview>> {
        self.cache.get(&document).cloned()
    }

    /// **Everything may have moved**: the next want asks again. The cache is
    /// kept — a card draws its last preview until the new one arrives, and
    /// one whose revision did not move keeps its miniature.
    pub fn refresh(&mut self) {
        self.asked.clear();
    }

    /// The cards in view want these; ask for the ones not yet asked.
    /// Answers whether a request went out.
    pub fn want(&mut self, documents: &[DocumentId]) -> bool {
        if self.unavailable {
            return false;
        }
        let fresh: Vec<DocumentId> = documents
            .iter()
            .copied()
            .filter(|d| !self.asked.contains(d))
            .collect();
        if fresh.is_empty() {
            return false;
        }
        if self.inflight.is_some() {
            for d in fresh {
                if !self.queued.contains(&d) {
                    self.queued.push(d);
                }
            }
            return false;
        }
        self.start(fresh)
    }

    fn start(&mut self, documents: Vec<DocumentId>) -> bool {
        let Some(client) = self.client.clone() else {
            return false;
        };
        let documents: Vec<DocumentId> = documents
            .into_iter()
            .take(koru_store_wire::previews::MAX_DOCUMENTS)
            .collect();
        for d in &documents {
            self.asked.insert(*d);
        }
        let asked = documents.len();
        let query = PreviewQuery {
            documents: documents
                .into_iter()
                .map(|d| koru_store_core::ids::DocumentId::from_uuid(d.as_uuid()))
                .collect(),
            nodes: PAGE_NODES,
        };
        let (send, receive) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("koru-library-previews".into())
            .spawn(move || {
                let _ = send.send(client.store().previews(&query).map_err(|e| e.to_string()));
            });
        if spawned.is_ok() {
            self.inflight = Some((receive, Instant::now(), asked));
            true
        } else {
            false
        }
    }

    /// Take an answer that has arrived, and send what waited for it. Answers
    /// whether a preview changed — a card to draw again.
    pub fn poll(&mut self) -> bool {
        let Some((receive, started, asked)) = &self.inflight else {
            return false;
        };
        let answer = match receive.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err("the previews worker stopped".into()),
        };
        let (millis, asked) = (started.elapsed().as_millis(), *asked);
        self.inflight = None;
        let mut changed = false;
        match answer {
            Ok(response) => {
                if !response.projected {
                    self.unavailable = true;
                }
                let answered = response.previews.len();
                let mut moved = 0;
                for preview in response.previews {
                    let document = DocumentId::from_uuid(preview.document.as_uuid());
                    let same = self
                        .cache
                        .get(&document)
                        .is_some_and(|had| had.revision == preview.revision);
                    if !same {
                        moved += 1;
                        self.cache.insert(document, Arc::new(preview));
                        changed = true;
                    }
                }
                if debug() {
                    eprintln!(
                        "[library] previews: asked {asked}, answered {answered}, new {moved}, {millis} ms"
                    );
                }
            }
            Err(why) => {
                if debug() {
                    eprintln!("[library] previews failed after {millis} ms: {why}");
                }
            }
        }
        let queued = std::mem::take(&mut self.queued);
        if !queued.is_empty() {
            self.want(&queued);
        }
        changed
    }

    /// Whether a request is out — the maintenance loop's reason to wake.
    pub fn busy(&self) -> bool {
        self.inflight.is_some()
    }
}

#[cfg(test)]
mod tests;
