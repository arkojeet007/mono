// SPDX-License-Identifier: MPL-2.0

//! One port, one attempt (`web-clip-v1` §2): `hello`, then a save.
//!
//! **Slice 1, Increment 1: the ordinary case on a warm Koru.** What later
//! increments add is marked where it goes: the lookup rule at `hello` and the
//! read-back (4), Open and Undo (6), a Koru that is not running (7), and
//! Cancel after the send (9). Until then nothing this helper cannot prove is
//! ever answered **Saved**.

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use clip::assembly::{Assembly, Capture};
use clip::contract::{
    self, Code, FromExtension, FromHelper, Hello, Missing, MissingReason, PROTOCOL, Purpose, Ready,
    ReadyState, RecheckAnswer, Rechecked, Saved, WorkspaceRef,
};
use clip::frame::{self, FrameError};
use clip::publish::{self, Outcome};
use koru_core::ids::WorkspaceId;

use crate::agent;
use crate::root::Root;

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
pub fn serve(root: Option<&Root>, reader: &mut impl Read, writer: &mut impl Write) -> End {
    let hello = match next(reader) {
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
    // Open in Koru and Undo are Increment 6. To an action, `unconfirmed`
    // means nothing was done, and the button stays.
    if hello.purpose != Purpose::Save {
        return fail(writer, clip_id, Code::Unconfirmed);
    }

    let deadline = Instant::now() + REACH_KORU;
    let Ok(agent) = agent::clip_target(root, deadline) else {
        // A Koru that is not running is started in Increment 7.
        return fail(writer, clip_id, Code::KoruUnavailable);
    };
    let koru_store = agent::koru_store(&agent.device_id);
    if hello
        .koru_store
        .as_deref()
        .is_some_and(|theirs| theirs != koru_store)
    {
        // Sent to another Koru before: sending it here could make a second
        // clip (TECHNICAL §7, *In the browser*).
        return fail(writer, clip_id, Code::OtherStore);
    }
    let client = match koru_api_client::Client::connect_by(
        koru_channel::segment(),
        root.explicit_path(),
        &[],
        deadline,
    ) {
        Ok(client) => client,
        // The gateway answered, and refused: never `koru_unavailable`.
        Err(error) if error.code == koru_store_core::Code::ApiVersionUnsupported => {
            return fail(writer, clip_id, Code::Refused);
        }
        Err(_) => return fail(writer, clip_id, Code::KoruUnavailable),
    };
    let Ok(workspaces) = client.store().workspaces() else {
        return fail(writer, clip_id, Code::KoruUnavailable);
    };
    let known = |id: uuid::Uuid| {
        workspaces
            .iter()
            .find(|workspace| workspace.id.as_uuid() == id)
            .map(|workspace| WorkspaceRef {
                id,
                name: workspace.name.clone(),
            })
    };
    let front = agent.target.as_ref().and_then(|target| {
        uuid::Uuid::parse_str(&target.workspace)
            .ok()
            .and_then(known)
            .map(|workspace| (workspace, target.settled_for_ms))
    });
    let rechecked = rechecked(&hello, &koru_store);
    let (destination, settled_for_ms) = match hello.workspace_id {
        // The clip's destination was fixed before; it is never changed
        // without the person (TECHNICAL §6).
        Some(id) => match known(id) {
            Some(workspace) => (workspace, None),
            None => {
                let _ = send(
                    writer,
                    &FromHelper::Error(contract::ErrorMessage {
                        clip_id,
                        code: Code::WorkspaceGone,
                        cause: None,
                        front: front.map(|(workspace, _)| workspace),
                    }),
                );
                return End::Answered(Code::WorkspaceGone);
            }
        },
        None => match front {
            Some((workspace, settled)) => (workspace, Some(settled)),
            None if workspaces.is_empty() => {
                let _ = send(
                    writer,
                    &FromHelper::Ready(Ready {
                        protocol: PROTOCOL.min(hello.protocol),
                        koru_version: env!("CARGO_PKG_VERSION").into(),
                        state: ReadyState::NeedsSetup,
                        koru_store,
                        workspace: None,
                        settled_for_ms: None,
                        rechecked,
                    }),
                );
                return End::Done;
            }
            // No window has said what it shows: remembering the last one
            // past its window is Increment 7.
            None => return fail(writer, clip_id, Code::KoruUnavailable),
        },
    };
    if send(
        writer,
        &FromHelper::Ready(Ready {
            protocol: PROTOCOL.min(hello.protocol),
            koru_version: env!("CARGO_PKG_VERSION").into(),
            state: ReadyState::Ready,
            koru_store,
            workspace: Some(destination.clone()),
            settled_for_ms,
            rechecked,
        }),
    )
    .is_err()
    {
        return End::Done;
    }
    tracing::debug!(clip = %hello.clip_id, "ready");

    let capture = match receive(reader, &hello, &destination) {
        Ok(Some(capture)) => capture,
        Ok(None) => return End::Done,
        Err(Received::Cancelled) => {
            let _ = send(
                writer,
                &FromHelper::Cancelled(contract::Cancelled {
                    clip_id: hello.clip_id,
                    is_final: None,
                }),
            );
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
    let store = crate::store::ClientStore { client: &client };
    match publish::publish(&store, workspace, &capture, title) {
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
        Outcome::Failed { code, cause } => {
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
    }
}

/// Each recheck answered without the lookup rule (Increment 4): a record
/// sent to another Store is `elsewhere`; anything else `absent`, which leaves
/// the record exactly as it is.
fn rechecked(hello: &Hello, koru_store: &str) -> Vec<Rechecked> {
    hello
        .recheck
        .iter()
        .map(|recheck| Rechecked {
            clip_id: recheck.clip_id,
            answer: if recheck.koru_store == koru_store {
                RecheckAnswer::Absent
            } else {
                RecheckAnswer::Elsewhere
            },
            workspace: None,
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
mod tests {
    use super::*;

    fn framed(messages: &[serde_json::Value]) -> Vec<u8> {
        messages
            .iter()
            .flat_map(|message| frame::encode(message).unwrap())
            .collect()
    }

    fn answers(mut written: &[u8]) -> Vec<FromHelper> {
        let mut out = Vec::new();
        while let Some(body) = frame::read(&mut written).unwrap() {
            out.push(contract::decode_from_helper(&body).unwrap());
        }
        out
    }

    const CLIP: &str = "0d0d0d0d-0d0d-4d0d-8d0d-0d0d0d0d0d0d";

    fn hello(extra: serde_json::Value) -> serde_json::Value {
        let mut hello = serde_json::json!({
            "type": "hello", "protocol": 1, "extension_version": "0.1.0",
            "browser": "chrome", "clip_id": CLIP, "recheck": []
        });
        hello
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        hello
    }

    fn run(root: Option<&Root>, input: &[serde_json::Value]) -> (End, Vec<FromHelper>) {
        let input = framed(input);
        let mut written = Vec::new();
        let end = serve(root, &mut input.as_slice(), &mut written);
        (end, answers(&written))
    }

    #[test]
    fn a_missing_root_is_koru_unavailable_and_nothing_else_is_tried() {
        let (end, out) = run(None, &[hello(serde_json::json!({}))]);
        assert_eq!(end, End::Answered(Code::KoruUnavailable));
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn anything_but_hello_first_is_protocol() {
        let (end, _) = run(
            None,
            &[serde_json::json!({"type": "cancel", "clip_id": CLIP})],
        );
        assert_eq!(end, End::Answered(Code::Protocol));
    }

    #[test]
    fn an_action_is_unconfirmed_until_increment_6() {
        let root = Root {
            path: std::env::temp_dir(),
            explicit: true,
        };
        let (end, out) = run(
            Some(&root),
            &[hello(serde_json::json!({"purpose": "open"}))],
        );
        assert_eq!(end, End::Answered(Code::Unconfirmed));
        assert_eq!(
            out,
            vec![FromHelper::error(
                Some(CLIP.parse().unwrap()),
                Code::Unconfirmed
            )]
        );
    }

    /// No Agent on an unrelated root: answered within the bound, as
    /// `koru_unavailable`, never `refused`.
    #[test]
    fn no_koru_on_the_root_is_koru_unavailable() {
        let empty = tempfile::tempdir().unwrap();
        let root = Root {
            path: empty.path().to_path_buf(),
            explicit: true,
        };
        let started = Instant::now();
        let (end, _) = run(Some(&root), &[hello(serde_json::json!({}))]);
        assert_eq!(end, End::Answered(Code::KoruUnavailable));
        assert!(started.elapsed() < REACH_KORU);
    }

    #[test]
    fn a_closed_port_before_anything_is_not_answered() {
        let (end, out) = run(None, &[]);
        assert_eq!((end, out.len()), (End::Done, 0));
    }

    #[test]
    fn saved_names_every_missing_reason() {
        let mut capture = clip_capture();
        capture.begin.text_cut = true;
        capture.begin.still_loading = true;
        capture.commit.closed_early = true;
        let workspace = WorkspaceRef {
            id: uuid::Uuid::nil(),
            name: "W".into(),
        };
        let saved = saved(&capture, workspace, 6, 2);
        assert_eq!(
            (saved.pictures_kept, saved.pictures_total),
            (Some(4), Some(6))
        );
        let reasons: Vec<_> = saved.missing.iter().map(|missing| missing.reason).collect();
        assert_eq!(
            reasons,
            vec![
                MissingReason::Pictures,
                MissingReason::Text,
                MissingReason::StillLoading,
                MissingReason::ClosedEarly
            ]
        );
        assert!(!saved.replayed);
    }

    fn clip_capture() -> Capture {
        let begin: contract::Begin = serde_json::from_value(serde_json::json!({
            "clip_id": CLIP, "workspace_id": CLIP, "clicked_at": 1, "kind": "article",
            "url": "https://example.org/", "title": "t", "still_loading": false,
            "text_cut": false, "picture_count": 0
        }))
        .unwrap();
        Capture {
            commit: contract::Commit {
                clip_id: begin.clip_id,
                sent: vec![],
                left_out: vec![],
                closed_early: false,
            },
            begin,
            markdown: String::new(),
            listed: Default::default(),
        }
    }
}
