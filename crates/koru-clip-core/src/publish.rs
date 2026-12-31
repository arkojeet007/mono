// SPDX-License-Identifier: MPL-2.0

//! Publishing a clip through the Store's batch import (TECHNICAL §10,
//! *Publishing*; D21, D32, D36).
//!
//! **Every clip publication asks for "both or neither"**, the clip alone
//! included: the Store applies row S4 (a list whose history is unknown
//! answers `document_exists` and writes nothing, D43) only in that mode. So
//! the port has one import, and it always sends `together`.
//!
//! **Which Web clips** is [`generation`]: the lowest generation that is in
//! Trash, removed for good, located in another workspace, or once held by
//! this list and no longer is, **none of these** (TECHNICAL §7, D34). Its
//! facts are the lookup rule's, read through verified reads, never the
//! projection. When the Store answers that the clip's id exists, the
//! read-back follows the same rule ([`crate::lookup`]): unless a list holds
//! the clip, the answer is `unconfirmed`, never **Saved** (D42).

use std::time::{Duration, Instant};

use koru_core::ids::{DocumentId, WorkspaceId, web_clips_document_id};

use crate::assembly::Capture;
use crate::contract::{Cause, Code};
use crate::lookup::{Destination, Facts, Held, HeldBefore, Lookup, NotAFact, Row};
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

/// R11: what one call to the Store may take, renewal and sending included.
pub const STORE_CALL: Duration = Duration::from_secs(30);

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
    /// The batch import, **always with `together`**: one answer per entry,
    /// in order. **Sent at most once,** to the endpoint found at `hello`, by
    /// `deadline`: if the endpoint moved or the budget was spent first,
    /// nothing is sent and the answer is [`Failure::NotSent`].
    fn import_together(
        &self,
        workspace: WorkspaceId,
        entries: Vec<Entry>,
        deadline: Instant,
    ) -> Result<Vec<Answer>, Failure>;
}

/// What the browser is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Saved {
        pictures_total: u32,
        pictures_missing: u32,
    },
    /// The clip was already there, put there by an earlier try (or finished
    /// by the Store from one), and is listed in `workspace`. In slice 1 no
    /// facts are stored, so the browser words it from its own record (D30).
    Replayed { workspace: WorkspaceId },
    /// `error` with this code and cause.
    Failed { code: Code, cause: Option<Cause> },
    /// Nothing was sent: the caller held the publication back at the last
    /// moment it could ([`publish_unless`]). What to answer is the caller's.
    Held,
}

impl Outcome {
    fn failed(code: Code) -> Self {
        Self::Failed { code, cause: None }
    }
}

/// The Web clips generation a clip goes under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generation {
    /// Listed by the destination's list and not in Trash: the clip goes
    /// alone under it.
    Listed(u64),
    /// Nowhere yet: created with the clip, in the same request.
    New(u64),
    /// The list's history is unknown (D43): whether this workspace once
    /// held the generation cannot be told, so nothing is sent and the save
    /// is unconfirmed.
    Unclear(u64),
}

/// **The generation search** (TECHNICAL §7): from 0 up, the first
/// generation of `workspace`'s Web clips that is none of these, which is
/// stepped past:
///
/// - in Trash, by its own stamp or any ancestor's, across both entries of a
///   duplicated page (D45);
/// - once held by this list and no longer (D34), whether or not its new home
///   is known here;
/// - removed for good (a purge event in this workspace);
/// - located in another workspace (moved there; a move keeps the id).
///
/// A generation located in **this** workspace that the list read does not
/// hold is not stepped past: the list may be older than a concurrent save
/// that created it, and D36 wants that save's Web clips used.
///
/// **No ceiling.** Each step past is one derived id and the facts of a list
/// already read; the catalog is asked only about a generation the list says
/// nothing about, so normally once. A read that is not a fact is
/// [`NotAFact`], and nothing is sent.
pub fn generation<F: Facts + ?Sized>(
    lists: &Lookup<'_, F>,
    workspace: WorkspaceId,
) -> Result<Generation, NotAFact> {
    let list = lists.list(workspace)?;
    for generation in 0u64.. {
        let id = web_clips_document_id(workspace, generation);
        match list.held(id) {
            Held::Yes { in_trash: false } => return Ok(Generation::Listed(generation)),
            Held::Yes { in_trash: true } => continue,
            Held::No => {}
        }
        let history = list.held_before(id);
        if history == HeldBefore::Yes || list.purged(id) {
            continue;
        }
        match lists.locate(id)? {
            Some(elsewhere) if elsewhere != workspace => continue,
            _ if history == HeldBefore::Unknown => return Ok(Generation::Unclear(generation)),
            // Located here though the list read for this contact does not
            // hold it: a concurrent save listed it since (D36), or a first
            // write was interrupted (S8). The pair is sent, and the Store,
            // which checks the list under its lock, decides: satisfied,
            // finished, or refused whole and read back.
            _ => return Ok(Generation::New(generation)),
        }
    }
    unreachable!("a list holds finitely many ids")
}

/// Build and publish one clip into `workspace`'s Web clips, the generation
/// [`generation`] finds.
///
/// - **Web clips is listed:** the clip alone, under it, at index 0 (the
///   newest first). Web clips is not sent, created or touched.
/// - **It is not:** Web clips at the end of the top level (R7) and the clip
///   under it, in one request, so neither is listed without the other (P2).
///   A concurrent save that listed it first leaves it satisfied, and the
///   clip is stored under it (D36).
/// - **Whose it is cannot be told:** nothing is sent; `unconfirmed`.
///
/// `lists` is the contact's lookup, so a list read at `hello` is not read
/// again. The read-back reads afresh, from `facts`.
pub fn publish<F: Facts + ?Sized>(
    store: &impl Store,
    facts: &F,
    lists: &Lookup<'_, F>,
    workspace: WorkspaceId,
    capture: &Capture,
    web_clips_title: &str,
) -> Outcome {
    publish_unless(
        store,
        facts,
        lists,
        workspace,
        capture,
        web_clips_title,
        || false,
    )
}

/// [`publish`], asking `held` once, **immediately before the one send**
/// (step 10): `true` sends nothing and answers [`Outcome::Held`]. This is
/// where a `cancel`, or a port lost, is honoured (TECHNICAL §10, "Cancel is
/// honoured until step 10 is sent, and not after"). After it, the Store's
/// answer is the answer, whatever the browser says meanwhile (D16).
pub fn publish_unless<F: Facts + ?Sized>(
    store: &impl Store,
    facts: &F,
    lists: &Lookup<'_, F>,
    workspace: WorkspaceId,
    capture: &Capture,
    web_clips_title: &str,
    held: impl FnOnce() -> bool,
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
    let entries = match generation(lists, workspace) {
        Err(NotAFact) => return Outcome::failed(Code::KoruUnavailable),
        Ok(Generation::Unclear(_)) => return Outcome::failed(Code::Unconfirmed),
        Ok(Generation::Listed(generation)) => {
            vec![clip_entry(
                &clip,
                web_clips_document_id(workspace, generation),
            )]
        }
        Ok(Generation::New(generation)) => {
            let Ok(web_clips) = page::web_clips(workspace, generation, web_clips_title) else {
                return Outcome::Failed {
                    code: Code::WriteFailed,
                    cause: Some(Cause::Store),
                };
            };
            let parent = web_clips.id;
            vec![
                Entry {
                    page: web_clips,
                    kind: PAGE_KIND,
                    parent: None,
                    index: None,
                },
                clip_entry(&clip, parent),
            ]
        }
    };
    let sent = entries.len();
    if held() {
        return Outcome::Held;
    }
    match store.import_together(workspace, entries, Instant::now() + STORE_CALL) {
        Ok(answers) if answers.len() == sent => match answers.last() {
            Some(Answer::Stored) => Outcome::Saved {
                pictures_total: clip.pictures_total,
                pictures_missing: clip.pictures_missing,
            },
            // Another try got there first, or who owns the page is unclear
            // (rows S1 to S7): the read-back decides.
            Some(Answer::Refused(code)) if code == "document_exists" => {
                read_back(facts, workspace, clip.page.id)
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
        },
        // An answer for a different number of entries proves nothing.
        Ok(_) => Outcome::failed(Code::Unconfirmed),
        Err(Failure::NotSent) => Outcome::failed(Code::KoruUnavailable),
        Err(Failure::MayHaveBeenSent) => Outcome::failed(Code::Unconfirmed),
    }
}

/// The read-back after `document_exists`: the lookup rule's third column.
pub fn read_back<F: Facts + ?Sized>(
    facts: &F,
    workspace: WorkspaceId,
    clip: DocumentId,
) -> Outcome {
    let lookup = Lookup::new(facts, Instant::now() + STORE_CALL);
    match lookup.row(clip, Destination::Known(workspace), true) {
        Row::Held { workspace } => Outcome::Replayed { workspace },
        Row::InTrash => Outcome::Failed {
            code: Code::ClipGone,
            cause: Some(Cause::Trash),
        },
        Row::RemovedForGood => Outcome::Failed {
            code: Code::ClipGone,
            cause: Some(Cause::Removed),
        },
        // Rows 5 to 10: the request may be written, and nothing proves it.
        _ => Outcome::failed(Code::Unconfirmed),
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
