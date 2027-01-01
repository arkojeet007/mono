// SPDX-License-Identifier: MPL-2.0

//! Asking the Agent where a clip goes (`ClipTarget`), and who this Koru is;
//! and asking it to open a clip (`OpenLink`, D39).

use std::io::Write as _;
use std::time::{Duration, Instant};

use koru_agent_wire::{
    AgentGreeting, FRAME_VERSION, FromAgent, FromShell, PROTOCOL_VERSION, Request, Response,
    ShellHello,
};

use crate::root::{self, Root};

/// What the Agent said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// This device's id, from the Agent's welcome: what `koru_store` is
    /// derived from.
    pub device_id: String,
    pub target: Option<koru_agent_wire::ClipTarget>,
}

/// Why the Agent could not answer. Every case is `koru_unavailable` to the
/// browser: not running, not answering in time, or an older Agent that does
/// not speak this protocol.
#[derive(Debug)]
pub struct Unavailable(pub &'static str);

/// What remains of `deadline`, or `Unavailable` once it has passed.
fn left(deadline: Instant) -> Result<Duration, Unavailable> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        Err(Unavailable("deadline"))
    } else {
        Ok(left)
    }
}

/// Dial the Agent of `root`, greet it, and ask `ClipTarget`, all by
/// `deadline`.
pub fn clip_target(root: &Root, deadline: Instant) -> Result<Answer, Unavailable> {
    match ask(root, Request::ClipTarget, deadline)? {
        (device_id, Response::ClipTarget { target }) => Ok(Answer { device_id, target }),
        // Refused, or answered something else: an Agent that does not know
        // the question.
        _ => Err(Unavailable("refused")),
    }
}

/// Ask the Agent of `root` to open `document` (Open in Koru, D39), by
/// `deadline`. `Ok` once the Agent **accepted** the link: it finds where the
/// page lives and brings a window to it on its own thread, so this says
/// nothing about the window (proved by hand, S3).
pub fn open_link(
    root: &Root,
    document: koru_core::ids::DocumentId,
    deadline: Instant,
) -> Result<(), Unavailable> {
    let request = Request::OpenLink {
        document: document.as_uuid().to_string(),
        node: None,
    };
    match ask(root, request, deadline)? {
        (_, Response::Ok) => Ok(()),
        _ => Err(Unavailable("refused")),
    }
}

/// Dial the Agent of `root`, greet it, send `request`, and read its answer,
/// all by `deadline`. Answers the device id from the welcome, and the
/// response.
///
/// **On Windows the socket timeouts below set nothing** (a named pipe has
/// none), so the whole exchange runs under [`koru_ipc::by_deadline`], which
/// stops waiting at `deadline`: an Agent that accepts and never answers is
/// `Unavailable("deadline")` by then. Elsewhere it runs here, as before.
fn ask(
    root: &Root,
    request: Request,
    deadline: Instant,
) -> Result<(String, Response), Unavailable> {
    let endpoint = root::agent_endpoint(root).map_err(|_| Unavailable("endpoint"))?;
    koru_ipc::by_deadline(deadline, move || exchange(&endpoint, request, deadline))
        .unwrap_or(Err(Unavailable("deadline")))
}

/// [`ask`]'s connect and exchange, every wait cut to what remains of
/// `deadline`.
fn exchange(
    endpoint: &koru_ipc::Endpoint,
    request: Request,
    deadline: Instant,
) -> Result<(String, Response), Unavailable> {
    let stream = koru_ipc::connect_timed(endpoint, left(deadline)?)
        .map_err(|_| Unavailable("not_running"))?;
    let device_id = greet(&stream, deadline)?;
    koru_ipc::set_timeouts(&stream, Some(left(deadline)?));
    let mut write = &stream;
    koru_ipc::frame::write_frame(
        &mut write,
        FRAME_VERSION,
        &FromShell::Request {
            id: 1,
            body: request,
        },
    )
    .and_then(|()| write.flush())
    .map_err(|_| Unavailable("send"))?;
    // Pushes may arrive before the answer; skip them, a bounded number.
    let mut read = &stream;
    for _ in 0..16 {
        koru_ipc::set_timeouts(&stream, Some(left(deadline)?));
        let (version, raw) =
            koru_ipc::frame::read_raw(&mut read).map_err(|_| Unavailable("no_answer"))?;
        if version != FRAME_VERSION {
            return Err(Unavailable("frame"));
        }
        match koru_ipc::frame::decode::<FromAgent>(&raw).map_err(|_| Unavailable("decode"))? {
            FromAgent::Response { id: 1, body } => return Ok((device_id, body)),
            FromAgent::Response { .. } | FromAgent::Push { .. } => continue,
        }
    }
    Err(Unavailable("no_answer"))
}

fn greet(stream: &koru_ipc::Stream, deadline: Instant) -> Result<String, Unavailable> {
    koru_ipc::set_timeouts(stream, Some(left(deadline)?));
    let mut write = stream;
    let hello = ShellHello {
        // What is calling, never who.
        product: "koru-clip".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        protocol_version: PROTOCOL_VERSION,
    };
    koru_ipc::frame::write_frame(&mut write, FRAME_VERSION, &hello)
        .and_then(|()| write.flush())
        .map_err(|_| Unavailable("greet"))?;
    let mut read = stream;
    let (version, body) =
        koru_ipc::frame::read_raw(&mut read).map_err(|_| Unavailable("no_greeting"))?;
    if version != FRAME_VERSION {
        return Err(Unavailable("frame"));
    }
    match koru_ipc::frame::decode::<AgentGreeting>(&body).map_err(|_| Unavailable("decode"))? {
        AgentGreeting::Welcome(welcome) => Ok(welcome.device_id),
        // An older Agent refuses a newer protocol here (protocol 58 added
        // `ClipTarget`): `koru_unavailable`, never `refused`.
        AgentGreeting::Refused { .. } => Err(Unavailable("older_agent")),
    }
}

/// `koru_store`: an opaque value from this Koru's device id, which the
/// extension only compares (contract §5). Derived, so the device id itself
/// never reaches the browser.
pub fn koru_store(device_id: &str) -> String {
    const NAMESPACE: uuid::Uuid = uuid::uuid!("9b7d3f0e-2b1a-4f63-9a54-2f0f4f6f3c11");
    format!(
        "store-{}",
        uuid::Uuid::new_v5(&NAMESPACE, device_id.as_bytes()).simple()
    )
}
