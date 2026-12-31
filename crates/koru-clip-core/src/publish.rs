// SPDX-License-Identifier: MPL-2.0

//! Publishing a clip through the Store's batch import (TECHNICAL §10,
//! *Publishing*; D21, D32, D36).
//!
//! **Every clip publication asks for "both or neither"**, the clip alone
//! included: the Store applies row S4 (a list whose history is unknown
//! answers `document_exists` and writes nothing, D43) only in that mode. So
//! the port has one import, and it always sends `together`.
//!
//! **Slice 1, Increment 1** publishes into generation 0 and answers from the
//! import's own reply. The lookup rule, the read-back after `document_exists`
//! and the send that cannot move are Increment 4; the generation search is
//! Increment 5. Until then, anything this cannot prove is `unconfirmed`, never
//! **Saved**.

use koru_core::ids::{DocumentId, WorkspaceId, web_clips_document_id};

use crate::assembly::Capture;
use crate::contract::{Cause, Code};
use crate::page::{self, Clip, PAGE_KIND, Page};

/// The capability a Store offers when it honours `together`. A Store without
/// it ignores the field, so it is asked for first.
pub const TOGETHER_CAPABILITY: &str = "documents-import-together-v1";

/// One entry of a batch import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub page: Page,
    pub kind: &'static str,
    /// `None` is the workspace's top level, at its end.
    pub parent: Option<DocumentId>,
    /// Where among the parent's children; `None` is the end.
    pub index: Option<usize>,
}

/// The Store's answer for one entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Stored,
    /// Refused with the route's stable code (`document_exists`,
    /// `storage_failed`, …).
    Refused(String),
}

/// Whether a page is listed in a workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listing {
    Listed,
    /// Listed, and in Trash (its own or an ancestor's).
    InTrash,
    NotListed,
}

/// How a call to the Store failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Nothing of the request left this process.
    NotSent,
    /// The request may have reached the Store: no answer, or a broken
    /// connection after it was sent. **Never sent again by the helper**; the
    /// browser's own retry is a new attempt (D18).
    MayHaveBeenSent,
}

/// The Store, as the publication needs it. **Blocking**: called on the
/// helper's own threads, never from an async task.
pub trait Store {
    /// Whether the Store honours `together` ([`TOGETHER_CAPABILITY`]).
    fn imports_together(&self) -> Result<bool, Failure>;
    /// Whether `document` is listed in `workspace`.
    fn listing(&self, workspace: WorkspaceId, document: DocumentId) -> Result<Listing, Failure>;
    /// The batch import, **always with `together`**: one answer per entry,
    /// in order.
    fn import_together(
        &self,
        workspace: WorkspaceId,
        entries: Vec<Entry>,
    ) -> Result<Vec<Answer>, Failure>;
}

/// What the browser is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Saved {
        pictures_total: u32,
        pictures_missing: u32,
    },
    /// `error` with this code and cause.
    Failed { code: Code, cause: Option<Cause> },
}

impl Outcome {
    fn failed(code: Code) -> Self {
        Self::Failed { code, cause: None }
    }
}

/// Build and publish one clip into `workspace`'s Web clips, generation 0.
///
/// - **Web clips is listed:** the clip alone, under it, at index 0 (the
///   newest first). Web clips is not sent, created or touched.
/// - **It is not:** Web clips at the end of the top level (R7) and the clip
///   under it, in one request, so neither is listed without the other (P2).
/// - **It is in Trash:** nothing is sent and the answer is `unconfirmed`;
///   stepping to the next generation is Increment 5.
pub fn publish(
    store: &impl Store,
    workspace: WorkspaceId,
    capture: &Capture,
    web_clips_title: &str,
) -> Outcome {
    match store.imports_together() {
        Ok(true) => {}
        // A Store that would ignore `together` cannot be asked for both or
        // neither, so nothing is sent: an older Koru.
        Ok(false) | Err(_) => return Outcome::failed(Code::KoruUnavailable),
    }
    let Ok(clip) = page::build_clip(workspace, capture) else {
        return Outcome::Failed {
            code: Code::WriteFailed,
            cause: Some(Cause::Store),
        };
    };
    let web_clips_id = web_clips_document_id(workspace, 0);
    let entries = match store.listing(workspace, web_clips_id) {
        Ok(Listing::Listed) => vec![clip_entry(&clip, web_clips_id)],
        Ok(Listing::NotListed) => {
            let Ok(web_clips) = page::web_clips(workspace, 0, web_clips_title) else {
                return Outcome::Failed {
                    code: Code::WriteFailed,
                    cause: Some(Cause::Store),
                };
            };
            vec![
                Entry {
                    page: web_clips,
                    kind: PAGE_KIND,
                    parent: None,
                    index: None,
                },
                clip_entry(&clip, web_clips_id),
            ]
        }
        Ok(Listing::InTrash) => return Outcome::failed(Code::Unconfirmed),
        Err(_) => return Outcome::failed(Code::KoruUnavailable),
    };
    let sent = entries.len();
    match store.import_together(workspace, entries) {
        Ok(answers) if answers.len() == sent => answer(&clip, answers.last()),
        // An answer for a different number of entries proves nothing.
        Ok(_) => Outcome::failed(Code::Unconfirmed),
        Err(Failure::NotSent) => Outcome::failed(Code::KoruUnavailable),
        Err(Failure::MayHaveBeenSent) => Outcome::failed(Code::Unconfirmed),
    }
}

fn clip_entry(clip: &Clip, web_clips: DocumentId) -> Entry {
    Entry {
        page: clip.page.clone(),
        kind: PAGE_KIND,
        parent: Some(web_clips),
        index: Some(0),
    }
}

/// The clip's own answer decides. A listed Web clips answers
/// `document_exists` and is left alone (D36), which is not a failure.
fn answer(clip: &Clip, clip_answer: Option<&Answer>) -> Outcome {
    match clip_answer {
        Some(Answer::Stored) => Outcome::Saved {
            pictures_total: clip.pictures_total,
            pictures_missing: clip.pictures_missing,
        },
        // Another try got there first, or the page's owner is unclear: the
        // read-back that could prove it saved is Increment 4.
        Some(Answer::Refused(code)) if code == "document_exists" => {
            Outcome::failed(Code::Unconfirmed)
        }
        Some(Answer::Refused(code)) => Outcome::Failed {
            code: Code::WriteFailed,
            cause: Some(match code.as_str() {
                "disk_full" => Cause::DiskFull,
                "read_only" => Cause::ReadOnly,
                _ => Cause::Store,
            }),
        },
        None => Outcome::failed(Code::Unconfirmed),
    }
}
