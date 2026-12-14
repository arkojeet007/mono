// SPDX-License-Identifier: MPL-2.0

//! One line per request: what was asked, how big, how long, what came back.
//!
//! The store is a background process a person cannot see into. When Koru shows
//! the wrong thing, the first question is always *did it ask, and what did it
//! get* — and without this the only way to answer was to add a `println!` and
//! rebuild.
//!
//! ## What is deliberately not logged
//!
//! **The bearer token, and anything carrying it.** It is a session credential;
//! writing it to a file that rotates for seven days would make the log a
//! credential store. `Authorization` never appears here, and neither does any
//! header — a header is an open-ended place for a secret to arrive.
//!
//! **Bodies.** A request body is a person's writing. The *size* answers the
//! questions a log is for — is a snapshot enormous, is an update empty — and the
//! content answers none of them.
//!
//! **Query values.** A query string is untrusted and may carry a title, search
//! phrase, or other customer content even when a route expects only ids. Logs
//! keep the route path and discard the complete query before validation.
//!
//! ## Why the response size is sometimes unknown
//!
//! A response with a known length reports it. A streamed one does not have a
//! length until it has been sent, and buffering it to find out would make the
//! log change the behaviour it is describing. Those log `-` rather than a
//! plausible number.

//! ## Who asked, and a run of the same request
//!
//! `caller` is the label the Store already holds for the client, which is a
//! name for logs and never a person or a device. It is there when the request
//! arrives already authorized, as every request through the gateway does; a
//! request this router authenticates itself logs `-`.
//!
//! A customer's log held 20,518 lines for one route in three seconds, from a
//! caller the line did not name, and they pushed everything older out of the
//! report. So a run of the same request from the same caller writes its first
//! lines and then one line that counts the rest.
//!
//! A slow answer is written whatever the method: the window waited nine
//! seconds on a read that, being a read, left no line.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;

/// Log one request, after it has been answered.
///
/// Timed around `next.run`, so the duration is the store's own work — the
/// handler, the lock wait and the disk — and not the client's read of the
/// response.
pub async fn log_request(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    // Query values are untrusted and may be customer content even when this
    // build expects only ids. Discard them before validation and logging.
    let path = log_path(request.uri());
    let request_bytes = body_len(request.body());
    let caller = request
        .extensions()
        .get::<crate::auth::Caller>()
        .map_or_else(|| "-".to_owned(), |caller| caller.label.clone());

    let at = Instant::now();
    let response = next.run(request).await;
    let took = at.elapsed();

    let status = response.status().as_u16();
    let response_bytes = body_len(response.body());

    // A failure is worth more than an ordinary request, and a person reading a
    // log for a problem should not have to filter for it.
    //
    // **101 counts as success.** `is_success` is 2xx only, and the sync route
    // answers `101 Switching Protocols` — so every WebSocket connection, the
    // most ordinary thing this store does, logged as a warning. Caught by
    // reading the output rather than by a test, which is the argument for
    // looking at a log before shipping one.
    let ok = response.status().is_success()
        || response.status() == axum::http::StatusCode::SWITCHING_PROTOCOLS;
    let request_size = size(request_bytes);
    let response_size = size(response_bytes);
    let slow = took >= SLOW;
    if ok && !slow {
        let (ended, quiet) = run().lock().unwrap_or_else(|e| e.into_inner()).note(
            &caller,
            method.as_str(),
            &shape(&path),
            took,
            Instant::now(),
        );
        if let Some(ended) = ended {
            ended.write();
        }
        if quiet {
            return response;
        }
    }
    if ok
        && (document_read(method.as_str(), &path)
            || (method == axum::http::Method::GET && status != 101 && !slow))
    {
        // Catalog/status reads are maintenance traffic. They remain available
        // at DEBUG for diagnosis, but logging a line at INFO every two seconds
        // makes mutations and sync milestones disappear in normal console
        // output. Upgrades stay INFO because they describe a connection being
        // established rather than a routine read.
        tracing::debug!(
            %method,
            %path,
            %caller,
            status,
            req = %request_size,
            res = %response_size,
            took_ms = took.as_secs_f64() * 1000.0,
            "{method} {path} -> {status} ({response_size} in {took:.1?})"
        );
    } else if ok {
        tracing::info!(
            %method,
            %path,
            %caller,
            status,
            req = %request_size,
            res = %response_size,
            took_ms = took.as_secs_f64() * 1000.0,
            "{method} {path} -> {status} ({response_size} in {took:.1?})"
        );
    } else {
        tracing::warn!(
            %method,
            %path,
            %caller,
            status,
            req = %request_size,
            res = %response_size,
            took_ms = took.as_secs_f64() * 1000.0,
            "{method} {path} -> {status} ({took:.1?})"
        );
    }
    response
}

fn log_path(uri: &axum::http::Uri) -> String {
    uri.path().to_owned()
}

/// Successful observer reads are diagnostic traffic even though they use
/// POST. Match both concrete request paths and the shapes kept for runs.
fn document_read(method: &str, path: &str) -> bool {
    method == "POST"
        && path.starts_with("/v1/workspaces/")
        && (path.contains("/snapshot/") || path.contains("/updates-since/"))
}

/// An answer this slow is written whatever its method.
const SLOW: Duration = Duration::from_secs(1);
/// How many of a run are written before the rest are counted.
const RUN_SHOWN: u32 = 3;
/// A pause this long ends a run.
const RUN_GAP: Duration = Duration::from_secs(5);

/// The path with every id replaced, so requests for different documents on
/// one route are the same request.
fn shape(path: &str) -> String {
    path.split('/')
        .map(|part| {
            if uuid::Uuid::parse_str(part).is_ok() {
                "{id}"
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The request being repeated, and how many of it were not written.
#[derive(Default)]
struct Run {
    key: Option<(String, String, String)>,
    seen: u32,
    unwritten: u32,
    unwritten_took: Duration,
    began: Option<Instant>,
    last: Option<Instant>,
}

/// The line a finished run leaves for the requests it did not write.
#[derive(Debug, PartialEq, Eq)]
struct Ended {
    caller: String,
    method: String,
    shape: String,
    more: u32,
    took: Duration,
    over: Duration,
}

impl Ended {
    fn write(&self) {
        if document_read(&self.method, &self.shape) {
            tracing::debug!(
                method = %self.method, path = %self.shape, caller = %self.caller,
                more = self.more, took_ms = self.took.as_secs_f64() * 1000.0,
                over_ms = self.over.as_millis() as u64,
                "repeated document reads"
            );
            return;
        }
        tracing::info!(
            method = %self.method,
            path = %self.shape,
            caller = %self.caller,
            more = self.more,
            took_ms = self.took.as_secs_f64() * 1000.0,
            over_ms = self.over.as_millis() as u64,
            "{} more like the last: {} {} from {}",
            self.more,
            self.method,
            self.shape,
            self.caller,
        );
    }
}

impl Run {
    /// Count one answered request. Returns the run that this one ended, when
    /// it left requests unwritten, and whether this request's own line is
    /// left out.
    fn note(
        &mut self,
        caller: &str,
        method: &str,
        shape: &str,
        took: Duration,
        now: Instant,
    ) -> (Option<Ended>, bool) {
        let same = self
            .key
            .as_ref()
            .is_some_and(|(c, m, s)| c == caller && m == method && s == shape)
            && self
                .last
                .is_some_and(|last| now.saturating_duration_since(last) < RUN_GAP);
        if same {
            self.seen += 1;
            self.last = Some(now);
            if self.seen > RUN_SHOWN {
                self.unwritten += 1;
                self.unwritten_took += took;
                return (None, true);
            }
            return (None, false);
        }
        let ended = self.take_ended();
        self.key = Some((caller.to_owned(), method.to_owned(), shape.to_owned()));
        self.seen = 1;
        self.began = Some(now);
        self.last = Some(now);
        (ended, false)
    }

    fn take_ended(&mut self) -> Option<Ended> {
        let (caller, method, shape) = self.key.take()?;
        let more = std::mem::take(&mut self.unwritten);
        let took = std::mem::take(&mut self.unwritten_took);
        let over = match (self.began, self.last) {
            (Some(began), Some(last)) => last.saturating_duration_since(began),
            _ => Duration::ZERO,
        };
        (more > 0).then_some(Ended {
            caller,
            method,
            shape,
            more,
            took,
            over,
        })
    }
}

fn run() -> &'static Mutex<Run> {
    static RUN: std::sync::OnceLock<Mutex<Run>> = std::sync::OnceLock::new();
    RUN.get_or_init(Mutex::default)
}

/// A body's length when it declares one.
///
/// `None` for a stream, which is honest — see the module note.
fn body_len(body: &Body) -> Option<u64> {
    use http_body::Body as _;
    body.size_hint().exact()
}

/// Bytes, in the unit a person reads at a glance.
fn size(bytes: Option<u64>) -> String {
    match bytes {
        None => "-".to_string(),
        Some(n) if n < 1024 => format!("{n}B"),
        Some(n) if n < 1024 * 1024 => format!("{:.1}KB", n as f64 / 1024.0),
        Some(n) => format!("{:.1}MB", n as f64 / (1024.0 * 1024.0)),
    }
}

#[cfg(test)]
mod tests;
