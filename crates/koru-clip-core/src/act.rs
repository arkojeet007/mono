// SPDX-License-Identifier: MPL-2.0

//! Open in Koru and Undo (D39; TECHNICAL §6, §8 "Undo, and Open in Koru",
//! §10's action column).
//!
//! Each is one `hello` with a `purpose`, on a port of its own, answered once.
//! The lookup rule says where the clip is, from verified reads; this module
//! says what to do there and what to answer:
//!
//! | Row | `open` | `undo` |
//! | --- | --- | --- |
//! | 1, 2: a list holds it outside Trash | ask the Agent: `opened` | the Trash route there: `undone` |
//! | 3: in Trash | `clip_gone` (Trash) | `undone` |
//! | 4: removed for good | `clip_gone` (removed) | `clip_gone` (removed) |
//! | 5: another Store | `other_store` | `other_store` |
//! | 6, 7, 8, 10 | `unconfirmed` | `unconfirmed` |
//! | 9: a read failed | `koru_unavailable` | `koru_unavailable` |
//!
//! **`unconfirmed` and `koru_unavailable` mean nothing was done** here, and
//! the button stays. A call that may have reached Koru and went unanswered is
//! `koru_unavailable` too: pressed again, the lookup finds the clip where the
//! first press left it, and a clip already in Trash answers `undone`.
//!
//! **Never `saved` or `ready`.** An action names a clip that is already saved,
//! so a replayed state is exactly what it finds; it acts on it.

use std::time::Instant;

use koru_core::ids::{DocumentId, WorkspaceId};

use crate::contract::{Acted, Cause, Code, ErrorMessage, FromHelper, Purpose};
use crate::lookup::Row;

/// The Trash route's code for a page already in Trash.
pub const IN_TRASH: &str = "document_in_trash";
/// The Trash route's code for a page this workspace's list no longer holds.
pub const REMOVED: &str = "document_removed";

/// How a call to Koru ended without doing what was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Nothing of the request left this process.
    NotSent,
    /// The request may have reached Koru, and no answer came.
    MayHaveBeenSent,
    /// Koru answered with this code.
    Refused(String),
}

/// What the two actions call.
pub trait Act {
    /// Ask Koru to open `clip`. `Ok` once Koru accepted the request.
    fn open(&self, clip: DocumentId, deadline: Instant) -> Result<(), Failure>;
    /// Move `clip` to Trash in `workspace`, through the Store the lookup
    /// read, sent at most once.
    fn trash(
        &self,
        workspace: WorkspaceId,
        clip: DocumentId,
        deadline: Instant,
    ) -> Result<(), Failure>;
}

fn acted(clip_id: uuid::Uuid) -> Acted {
    Acted { clip_id }
}

fn error(clip_id: uuid::Uuid, code: Code, cause: Option<Cause>) -> FromHelper {
    FromHelper::Error(ErrorMessage {
        clip_id: Some(clip_id),
        code,
        cause,
        front: None,
    })
}

/// The one answer to a `hello` whose `purpose` is `open` or `undo`, for the
/// clip in `row`, after acting on it if the row says to. A `save` purpose is
/// not an action and is answered `protocol`.
pub fn answer(
    row: Row,
    purpose: Purpose,
    clip_id: uuid::Uuid,
    koru: &impl Act,
    deadline: Instant,
) -> FromHelper {
    let clip = DocumentId::from_uuid(clip_id);
    match (row, purpose) {
        (_, Purpose::Save) => error(clip_id, Code::Protocol, None),
        (Row::Held { .. }, Purpose::Open) => match koru.open(clip, deadline) {
            Ok(()) => FromHelper::Opened(acted(clip_id)),
            Err(_) => error(clip_id, Code::KoruUnavailable, None),
        },
        (Row::Held { workspace }, Purpose::Undo) => match koru.trash(workspace, clip, deadline) {
            Ok(()) => FromHelper::Undone(acted(clip_id)),
            // Put in Trash since the lookup read the list: done all the same.
            Err(Failure::Refused(code)) if code == IN_TRASH => FromHelper::Undone(acted(clip_id)),
            Err(Failure::Refused(code)) if code == REMOVED => {
                error(clip_id, Code::ClipGone, Some(Cause::Removed))
            }
            // Refused for any other reason: nothing was done.
            Err(Failure::Refused(_)) => error(clip_id, Code::Unconfirmed, None),
            Err(Failure::NotSent | Failure::MayHaveBeenSent) => {
                error(clip_id, Code::KoruUnavailable, None)
            }
        },
        (Row::InTrash, Purpose::Open) => error(clip_id, Code::ClipGone, Some(Cause::Trash)),
        (Row::InTrash, Purpose::Undo) => FromHelper::Undone(acted(clip_id)),
        (Row::RemovedForGood, _) => error(clip_id, Code::ClipGone, Some(Cause::Removed)),
        (Row::OtherStore, _) => error(clip_id, Code::OtherStore, None),
        (Row::NotAFact, _) => error(clip_id, Code::KoruUnavailable, None),
        (Row::LocatedNotHeld | Row::OnceHeld | Row::HistoryUnknown | Row::NotFound, _) => {
            error(clip_id, Code::Unconfirmed, None)
        }
    }
}
