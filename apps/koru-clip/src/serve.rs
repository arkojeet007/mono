// SPDX-License-Identifier: MPL-2.0

//! One port, one attempt (`web-clip-v1` §2): `hello`, then a save.
//!
//! [`serve`] reaches Koru: the Agent, the gateway, and the Store endpoint the
//! publication is pinned to. [`converse`] is the rest, against the Store's
//! ports, so that every answer can be tested against a fake:
//!
//! - **At `hello`,** a clip that names a destination is looked up by the one
//!   lookup rule (D42), and so is every `recheck`. Only row 10 goes on to a
//!   save.
//! - **After `document_exists`,** the read-back follows the same rule.
//!
//! - **A `hello` with `purpose`** (Open in Koru, Undo) is looked up the same
//!   way and answered once from the action column ([`clip::act`]).
//!
//! **A Koru that is not running is started** for the root this helper
//! serves, within the same 15 seconds (R11, D41).
//!
//! **Cancel** (PLAN Increment 9): honoured while the page comes in, and after
//! `commit` up to the moment the publication is sent ([`crate::watch`]).
//! After that moment the Store's answer is the answer (D16): nobody is told
//! *cancelled* about a clip that is in Koru. Nothing this helper cannot prove
//! is ever answered **Saved**.

use std::cell::Cell;
use std::io::{Read, Write};
use std::time::{Duration, Instant};

use clip::act::{self, Act};
use clip::assembly::{Assembly, Capture};
use clip::contract::Cause;
use clip::contract::{
    self, Code, FromExtension, FromHelper, Hello, Missing, MissingReason, PROTOCOL, Purpose, Ready,
    ReadyState, RecheckAnswer, Rechecked, Saved, WorkspaceRef,
};
use clip::frame::{self, FrameError};
use clip::lookup::{Destination, Facts, Lookup, Row};
use clip::publish::{self, Outcome, STORE_CALL, Store};
use koru_core::ids::{DocumentId, WorkspaceId};

use crate::agent;
use crate::facts::{Placed, StoreFacts};
use crate::root::Root;
use crate::watch::{Heard, Watch};

/// How long the helper waits for Koru to answer at all (R11: `koru-mcp`'s
/// `MAX_INIT_WAIT`), shared by the Agent, its answer and the gateway.
pub const REACH_KORU: Duration = Duration::from_secs(15);

/// Why the conversation ended, for the log: a code, never content.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    /// The port closed, or the attempt finished.
    Done,
    /// Answered with this code.
    Answered(Code),
}

fn send(writer: &mut impl Write, message: &FromHelper) -> std::io::Result<()> {
    frame::write(writer, message)
}

fn fail(writer: &mut impl Write, clip_id: Option<uuid::Uuid>, code: Code) -> End {
    let _ = send(writer, &FromHelper::error(clip_id, code));
    End::Answered(code)
}

fn fail_with(
    writer: &mut impl Write,
    clip_id: Option<uuid::Uuid>,
    code: Code,
    cause: Option<Cause>,
) -> End {
    let _ = send(
        writer,
        &FromHelper::Error(contract::ErrorMessage {
            clip_id,
            code,
            cause,
            front: None,
        }),
    );
    End::Answered(code)
}

/// Read one message from the browser. `Err` is answered `protocol`.
fn next(reader: &mut impl Read) -> Result<Option<FromExtension>, Code> {
    match frame::read(reader) {
        Ok(None) => Ok(None),
        Ok(Some(body)) => contract::decode_from_extension(&body).map(Some),
        Err(FrameError::TooLong(_)) => Err(Code::Protocol),
        // The port broke: nothing to answer on.
        Err(FrameError::Io(_)) => Ok(None),
    }
}

/// Serve one port. `root` is `None` when the root is missing or invalid:
/// the browser is answered `koru_unavailable` and nothing else is tried.
///
/// The port is owned: after `commit` it is read on a thread of its own.
pub fn serve(
    root: Option<&Root>,
    reader: impl Read + Send + 'static,
    writer: &mut impl Write,
) -> End {
    serve_reaching(
        root,
        |root, deadline| {
            koru_api_client::Client::ensure_by(koru_channel::segment(), root, deadline)
        },
        reader,
        writer,
    )
}

/// [`serve`], reaching Koru through `reach`: the root's gateway by the
/// deadline, starting that root's Agent when nothing answers. Tests give a
/// `reach` that never starts a real one.
pub fn serve_reaching(
    root: Option<&Root>,
    reach: impl FnOnce(
        Option<&std::path::Path>,
        Instant,
    ) -> koru_store_core::errors::Result<koru_api_client::Client>,
    mut reader: impl Read + Send + 'static,
    writer: &mut impl Write,
) -> End {
    let hello = match next(&mut reader) {
        Ok(Some(FromExtension::Hello(hello))) => hello,
        Ok(Some(_)) | Err(_) => return fail(writer, None, Code::Protocol),
        Ok(None) => return End::Done,
    };
    let clip_id = Some(hello.clip_id);
    if hello.protocol < 1 {
        return fail(writer, clip_id, Code::Protocol);
    }
    let Some(root) = root else {
        return fail(writer, clip_id, Code::KoruUnavailable);
    };
    // One budget for all of it (R11): the gateway, starting this root's
    // Agent if Koru is not running, its readiness, and `ClipTarget`.
    let deadline = Instant::now() + REACH_KORU;
    let client = match reach(root.explicit_path(), deadline) {
        Ok(client) => client,
        // The gateway answered, and refused: never `koru_unavailable`.
        Err(error) if error.code == koru_store_core::Code::ApiVersionUnsupported => {
            return fail(writer, clip_id, Code::Refused);
        }
        Err(_) => return fail(writer, clip_id, Code::KoruUnavailable),
    };
    let Ok(agent) = agent::clip_target(root, deadline) else {
        return fail(writer, clip_id, Code::KoruUnavailable);
    };
    let koru_store = agent::koru_store(&agent.device_id);
    if hello.workspace_id.is_none()
        && hello
            .koru_store
            .as_deref()
            .is_some_and(|theirs| theirs != koru_store)
    {
        // Sent to another Koru before, with nothing here to look up:
        // sending it here could make a second clip (TECHNICAL §7).
        return fail(writer, clip_id, Code::OtherStore);
    }
    // The one endpoint the publication may go to (TECHNICAL §10).
    let pinned_port = client.store().discovery().port;
    let Ok(workspaces) = client.store().workspaces() else {
        return fail(writer, clip_id, Code::KoruUnavailable);
    };
    let known: Vec<WorkspaceRef> = workspaces
        .iter()
        .map(|workspace| WorkspaceRef {
            id: workspace.id.as_uuid(),
            name: workspace.name.clone(),
        })
        .collect();
    let front = match front_of(agent.target.as_ref(), &known, || {
        let profiles = client.store().profiles()?;
        Ok::<_, koru_store_core::errors::Error>(newest(&profiles, &workspaces))
    }) {
        Ok(front) => front,
        Err(_) => return fail(writer, clip_id, Code::KoruUnavailable),
    };
    let placed = workspaces
        .iter()
        .map(|workspace| Placed {
            workspace: WorkspaceId::from_uuid(workspace.id.as_uuid()),
            profile: workspace.owner.as_uuid(),
        })
        .collect();
    let store_reader: &koru_store_client::Client = &client.store();
    let facts = StoreFacts::new(store_reader, placed);
    let store = crate::store::ClientStore {
        client: &client,
        pinned_port,
    };
    let acts = crate::store::ClientActs {
        root,
        client: &client,
        pinned_port,
    };
    let contact = Contact {
        koru_store,
        workspaces: known,
        front,
    };
    let end = converse(&contact, &store, &acts, &facts, &hello, reader, writer);
    tracing::debug!(system_documents = facts.system_reads(), "facts read");
    end
}

/// Which workspace a clip is proposed for, and for how long it has been the
/// answer (TECHNICAL §10): the workspace the Agent names if this Store still
/// lists it, with the Agent's figure; otherwise the one `fallback` chooses,
/// which is a new answer and so has held for 0 ms. No workspace listed, none.
fn front_of<E>(
    target: Option<&koru_agent_wire::ClipTarget>,
    known: &[WorkspaceRef],
    fallback: impl FnOnce() -> Result<Option<WorkspaceRef>, E>,
) -> Result<Option<(WorkspaceRef, u64)>, E> {
    let named = target.and_then(|target| {
        let id = uuid::Uuid::parse_str(&target.workspace).ok()?;
        let workspace = known.iter().find(|workspace| workspace.id == id)?.clone();
        Some((workspace, target.settled_for_ms))
    });
    if named.is_some() || known.is_empty() {
        return Ok(named);
    }
    Ok(fallback()?.map(|workspace| (workspace, 0)))
}

/// The newest workspace of the newest Profile that has one: the answer when
/// the Agent names none this Store lists (TECHNICAL §10, "Which workspace").
fn newest(
    profiles: &[koru_store_core::Profile],
    workspaces: &[koru_store_core::Workspace],
) -> Option<WorkspaceRef> {
    let profile_created = |owner| {
        profiles
            .iter()
            .find(|profile| profile.id == owner)
            .map(|profile| profile.created_at)
    };
    workspaces
        .iter()
        .max_by_key(|workspace| (profile_created(workspace.owner), workspace.created_at))
        .map(|workspace| WorkspaceRef {
            id: workspace.id.as_uuid(),
            name: workspace.name.clone(),
        })
}

/// What `serve` found, for `converse`.
pub struct Contact {
    /// This Store's identity for the browser (Q10, TECHNICAL §19 item 25).
    pub koru_store: String,
    /// This Store's workspaces.
    pub workspaces: Vec<WorkspaceRef>,
    /// The front workspace the Agent answered, and how long it has held.
    pub front: Option<(WorkspaceRef, u64)>,
}

impl Contact {
    fn known(&self, id: uuid::Uuid) -> Option<WorkspaceRef> {
        self.workspaces
            .iter()
            .find(|workspace| workspace.id == id)
            .cloned()
    }

    /// A workspace a list was found in. Its name is the catalog's; a
    /// workspace the catalog did not list at `hello` is named by its id.
    fn named(&self, id: WorkspaceId) -> WorkspaceRef {
        self.known(id.as_uuid()).unwrap_or(WorkspaceRef {
            id: id.as_uuid(),
            name: String::new(),
        })
    }

    fn destination(&self, id: uuid::Uuid) -> Destination {
        match self.known(id) {
            Some(_) => Destination::Known(WorkspaceId::from_uuid(id)),
            None => Destination::Unknown,
        }
    }

    fn bound_here(&self, theirs: Option<&str>) -> bool {
        theirs.is_none_or(|theirs| theirs == self.koru_store)
    }
}

/// Everything after Koru is reached: the lookup at `hello`, the rechecks, the
/// save and the read-back.
pub fn converse<F: Facts + ?Sized>(
    contact: &Contact,
    store: &impl Store,
    koru: &impl Act,
    facts: &F,
    hello: &Hello,
    mut reader: impl Read + Send + 'static,
    writer: &mut impl Write,
) -> End {
    let clip_id = Some(hello.clip_id);
    let lists = Lookup::new(facts, Instant::now() + STORE_CALL);
    if hello.purpose != Purpose::Save {
        return action(contact, koru, &lists, hello, writer);
    }
    let (destination, settled_for_ms) = match hello.workspace_id {
        // The clip's destination was fixed before; it is never changed
        // without the person (TECHNICAL §6). Where the clip is now is the
        // lookup rule's to say.
        Some(id) => {
            let destination = contact.destination(id);
            let row = lists.row(
                DocumentId::from_uuid(hello.clip_id),
                destination,
                contact.bound_here(hello.koru_store.as_deref()),
            );
            tracing::debug!(
                clip = %hello.clip_id,
                row = row.number(destination),
                lists = lists.list_reads(),
                "looked up"
            );
            match row {
                Row::Held { workspace } => {
                    let _ = send(
                        writer,
                        &FromHelper::Saved(replayed(hello.clip_id, contact.named(workspace))),
                    );
                    return End::Done;
                }
                Row::InTrash => {
                    return fail_with(writer, clip_id, Code::ClipGone, Some(Cause::Trash));
                }
                Row::RemovedForGood => {
                    return fail_with(writer, clip_id, Code::ClipGone, Some(Cause::Removed));
                }
                Row::OtherStore => return fail(writer, clip_id, Code::OtherStore),
                Row::NotAFact => return fail(writer, clip_id, Code::KoruUnavailable),
                // The destination is gone and no list here holds the clip:
                // the person is asked, nothing is sent elsewhere unasked.
                _ if destination == Destination::Unknown => {
                    let _ = send(
                        writer,
                        &FromHelper::Error(contract::ErrorMessage {
                            clip_id,
                            code: Code::WorkspaceGone,
                            cause: None,
                            front: contact.front.clone().map(|(workspace, _)| workspace),
                        }),
                    );
                    return End::Answered(Code::WorkspaceGone);
                }
                // Rows 6 to 8: who owns the page is unclear (D35, D43).
                Row::LocatedNotHeld | Row::OnceHeld | Row::HistoryUnknown => {
                    return fail(writer, clip_id, Code::Unconfirmed);
                }
                Row::NotFound => (contact.named(WorkspaceId::from_uuid(id)), None),
            }
        }
        None => match contact.front.clone() {
            Some((workspace, settled)) => (workspace, Some(settled)),
            None if contact.workspaces.is_empty() => {
                let _ = send(
                    writer,
                    &FromHelper::Ready(Ready {
                        protocol: PROTOCOL.min(hello.protocol),
                        koru_version: env!("CARGO_PKG_VERSION").into(),
                        state: ReadyState::NeedsSetup,
                        koru_store: contact.koru_store.clone(),
                        workspace: None,
                        settled_for_ms: None,
                        rechecked: rechecked(contact, &lists, hello),
                    }),
                );
                return End::Done;
            }
            // Workspaces are listed but none could be chosen: not possible
            // by `newest`, and answered as Koru not answering.
            None => return fail(writer, clip_id, Code::KoruUnavailable),
        },
    };
    if send(
        writer,
        &FromHelper::Ready(Ready {
            protocol: PROTOCOL.min(hello.protocol),
            koru_version: env!("CARGO_PKG_VERSION").into(),
            state: ReadyState::Ready,
            koru_store: contact.koru_store.clone(),
            workspace: Some(destination.clone()),
            settled_for_ms,
            rechecked: rechecked(contact, &lists, hello),
        }),
    )
    .is_err()
    {
        return End::Done;
    }
    tracing::debug!(clip = %hello.clip_id, "ready");

    let capture = match receive(&mut reader, hello, &destination) {
        Ok(Some(capture)) => capture,
        Ok(None) => return End::Done,
        Err(Received::Cancelled) => {
            let _ = send(writer, &cancelled(hello.clip_id));
            return End::Done;
        }
        Err(Received::Refused(code)) => return fail(writer, clip_id, code),
    };
    tracing::debug!(
        clip = %hello.clip_id,
        bytes = capture.markdown.len(),
        pictures = capture.begin.picture_count,
        "received"
    );
    let workspace = WorkspaceId::from_uuid(destination.id);
    let title = koru_i18n::t(
        koru_i18n::Lang::for_system(koru_system_locale::system_locale().as_deref()),
        koru_i18n::Key::WebClipsPageName,
    );
    // From here the port is the watch's, up to the one send.
    let watch = Watch::start(reader, hello.clip_id);
    let heard = Cell::new(Heard::Nothing);
    let outcome = publish::publish_unless(store, facts, &lists, workspace, &capture, title, || {
        heard.set(watch.heard());
        heard.get() != Heard::Nothing
    });
    match outcome {
        Outcome::Saved {
            pictures_total,
            pictures_missing,
        } => {
            let _ = send(
                writer,
                &FromHelper::Saved(saved(
                    &capture,
                    destination,
                    pictures_total,
                    pictures_missing,
                )),
            );
            tracing::debug!(clip = %hello.clip_id, "saved");
            End::Done
        }
        Outcome::Replayed { workspace } => {
            let _ = send(
                writer,
                &FromHelper::Saved(replayed(hello.clip_id, contact.named(workspace))),
            );
            tracing::debug!(clip = %hello.clip_id, "replayed");
            End::Done
        }
        Outcome::Failed { code, cause } => fail_with(writer, clip_id, code, cause),
        // Held back at the last moment: nothing was sent.
        Outcome::Held => match heard.get() {
            Heard::Cancel => {
                let _ = send(writer, &cancelled(hello.clip_id));
                tracing::debug!(clip = %hello.clip_id, "cancelled before the send");
                End::Done
            }
            Heard::Lost => {
                tracing::debug!(clip = %hello.clip_id, "port lost before the send");
                End::Done
            }
            Heard::Protocol | Heard::Nothing => fail(writer, clip_id, Code::Protocol),
        },
    }
}

/// `cancelled`, for this helper only: slice 1 never answers `final` (D22).
fn cancelled(clip_id: uuid::Uuid) -> FromHelper {
    FromHelper::Cancelled(contract::Cancelled {
        clip_id,
        is_final: None,
    })
}

/// A `hello` for Open in Koru or Undo (D39): the lookup's action column,
/// one answer, and nothing else on the port. A clip with no destination was
/// never saved: nothing to act on.
fn action<F: Facts + ?Sized>(
    contact: &Contact,
    koru: &impl Act,
    lists: &Lookup<'_, F>,
    hello: &Hello,
    writer: &mut impl Write,
) -> End {
    let (row, number) = match hello.workspace_id {
        Some(id) => {
            let destination = contact.destination(id);
            let row = lists.row(
                DocumentId::from_uuid(hello.clip_id),
                destination,
                contact.bound_here(hello.koru_store.as_deref()),
            );
            (row, row.number(destination))
        }
        None => (Row::NotFound, 10),
    };
    let answer = act::answer(
        row,
        hello.purpose,
        hello.clip_id,
        koru,
        Instant::now() + STORE_CALL,
    );
    tracing::debug!(
        clip = %hello.clip_id,
        purpose = ?hello.purpose,
        row = number,
        lists = lists.list_reads(),
        "acted"
    );
    let end = match &answer {
        FromHelper::Error(error) => End::Answered(error.code),
        _ => End::Done,
    };
    let _ = send(writer, &answer);
    end
}

/// An earlier try's clip, found where a list holds it. In slice 1 no facts
/// are stored, so no counts: the browser words it from its record (D30).
fn replayed(clip_id: uuid::Uuid, workspace: WorkspaceRef) -> Saved {
    Saved {
        clip_id,
        workspace,
        pictures_kept: None,
        pictures_total: None,
        missing: Vec::new(),
        replayed: true,
    }
}

/// Each recheck, looked up by the one rule in its own workspace (TECHNICAL
/// §10, the `recheck` column). `absent` leaves the record as it is.
fn rechecked<F: Facts + ?Sized>(
    contact: &Contact,
    lists: &Lookup<'_, F>,
    hello: &Hello,
) -> Vec<Rechecked> {
    hello
        .recheck
        .iter()
        .map(|recheck| {
            let row = lists.row(
                DocumentId::from_uuid(recheck.clip_id),
                contact.destination(recheck.workspace_id),
                contact.bound_here(Some(&recheck.koru_store)),
            );
            let (answer, workspace) = match row {
                Row::Held { workspace } => (RecheckAnswer::Saved, Some(contact.named(workspace))),
                Row::InTrash | Row::RemovedForGood => (RecheckAnswer::Gone, None),
                Row::OtherStore => (RecheckAnswer::Elsewhere, None),
                _ => (RecheckAnswer::Absent, None),
            };
            Rechecked {
                clip_id: recheck.clip_id,
                answer,
                workspace,
            }
        })
        .collect()
}

enum Received {
    Cancelled,
    Refused(Code),
}

/// `begin`, the chunks and `commit`. `Ok(None)`: the port closed before
/// `commit`, so nothing was sent to the Store.
fn receive(
    reader: &mut impl Read,
    hello: &Hello,
    destination: &WorkspaceRef,
) -> Result<Option<Capture>, Received> {
    let mut assembly: Option<Assembly> = None;
    loop {
        let message = match next(reader) {
            Ok(Some(message)) => message,
            Ok(None) => return Ok(None),
            Err(code) => return Err(Received::Refused(code)),
        };
        match message {
            FromExtension::Begin(begin) => {
                if assembly.is_some()
                    || begin.clip_id != hello.clip_id
                    || begin.workspace_id != destination.id
                {
                    return Err(Received::Refused(Code::Protocol));
                }
                assembly = Some(Assembly::new(begin));
            }
            FromExtension::Chunk(chunk) => assembly
                .as_mut()
                .ok_or(Received::Refused(Code::Protocol))?
                .chunk(&chunk)
                .map_err(Received::Refused)?,
            FromExtension::Commit(commit) => {
                let assembly = assembly.ok_or(Received::Refused(Code::Protocol))?;
                return assembly.finish(commit).map(Some).map_err(Received::Refused);
            }
            FromExtension::Cancel(cancel) if cancel.clip_id == hello.clip_id => {
                return Err(Received::Cancelled);
            }
            FromExtension::Cancel(_) | FromExtension::Hello(_) => {
                return Err(Received::Refused(Code::Protocol));
            }
        }
    }
}

fn saved(capture: &Capture, workspace: WorkspaceRef, total: u32, missing: u32) -> Saved {
    let begin = &capture.begin;
    let mut reasons = Vec::new();
    if missing > 0 {
        reasons.push(Missing {
            reason: MissingReason::Pictures,
            count: Some(missing),
        });
    }
    for (flag, reason) in [
        (begin.text_cut, MissingReason::Text),
        (begin.still_loading, MissingReason::StillLoading),
        (capture.commit.closed_early, MissingReason::ClosedEarly),
    ] {
        if flag {
            reasons.push(Missing {
                reason,
                count: None,
            });
        }
    }
    Saved {
        clip_id: begin.clip_id,
        workspace,
        pictures_kept: Some(total - missing),
        pictures_total: Some(total),
        missing: reasons,
        replayed: false,
    }
}

#[cfg(test)]
mod tests;
