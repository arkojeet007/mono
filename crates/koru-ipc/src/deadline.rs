// SPDX-License-Identifier: MPL-2.0

//! Giving up on a blocking exchange at a deadline, on every platform.
//!
//! [`crate::set_timeouts`] is how a request and its reply are bounded, and on
//! Unix it is enough: a socket's receive and send timeouts end every read and
//! write that would outlast them. **On Windows it sets nothing.** The stream is
//! a named pipe, and `interprocess` answers both timeouts with an error that
//! `set_timeouts` deliberately ignores; its connect also waits without limit
//! for a pipe whose instances are all busy. So on Windows nothing a peer does
//! — accepting and then never answering, or never reading what it is sent —
//! is bounded by time.
//!
//! [`by_deadline`] is for the caller that has promised an answer by a time
//! (the web clipper's helper, to the browser) and so cannot rely on that. It
//! changes nothing for anybody else: `set_timeouts`, `connect` and
//! `connect_timed` are as they were, and off Windows the work runs where it is
//! called, exactly as before.

use std::time::Instant;

/// Run `work`, a connect and exchange on a local socket, and stop waiting for
/// it at `deadline`: `None` if it had not finished by then.
///
/// **Off Windows** `work` runs here and its own socket timeouts bound it, as
/// they always have; this returns `Some` of whatever it returned.
///
/// **On Windows** `work` runs on a thread of its own, and this waits for it
/// until `deadline` and no longer. Work given up on is not stopped, because a
/// synchronous pipe read cannot be interrupted from outside: its thread stays
/// parked until the peer answers, closes its end, or this process exits, and
/// then it drops whatever it held, the connection included, and ends. What it
/// produced is dropped unread. A request it had already sent may still be
/// acted on by the peer, just as a Unix read that timed out after a write
/// leaves the request with the peer.
pub fn by_deadline<T: Send + 'static>(
    deadline: Instant,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    #[cfg(windows)]
    {
        on_a_thread(deadline, work)
    }
    #[cfg(not(windows))]
    {
        let _ = deadline;
        Some(work())
    }
}

/// [`by_deadline`]'s Windows half. Compiled everywhere so its behaviour is
/// tested on every platform.
#[cfg_attr(not(windows), allow(dead_code))]
fn on_a_thread<T: Send + 'static>(
    deadline: Instant,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    // Room for the one answer, so a thread that finishes after the caller
    // stopped waiting never blocks on its send.
    let (answer, answered) = std::sync::mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new()
        .name("koru-ipc by deadline".into())
        .spawn(move || {
            let _ = answer.send(work());
        });
    // A thread that cannot be started is an exchange that did not happen:
    // running it here instead would be running it with no limit at all.
    spawned.ok()?;
    answered
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok()
}

#[cfg(test)]
mod tests;
