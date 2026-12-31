// SPDX-License-Identifier: MPL-2.0

//! **A browser's port, for tests.** The helper owns its port and, after
//! `commit`, reads it on a thread of its own ([`crate::watch`]). A port the
//! browser keeps open does not end when its bytes do: it waits. So a test
//! port does too, until its [`Browser`] end closes it or is dropped.
//!
//! [`Browser::settled`] waits until the helper has read every byte sent so
//! far and is waiting for more, or has stopped reading. That is what makes
//! "the cancel was there before the send" a fact in a test, not a race.

use std::io::{self, Read};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

#[derive(Default)]
struct Counts {
    sent: usize,
    taken: usize,
    waiting: bool,
    dropped: bool,
}

#[derive(Default)]
struct Shared {
    counts: Mutex<Counts>,
    changed: Condvar,
}

impl Shared {
    fn update(&self, change: impl FnOnce(&mut Counts)) {
        change(&mut self.counts.lock().unwrap_or_else(PoisonError::into_inner));
        self.changed.notify_all();
    }
}

/// The helper's end.
pub struct Port {
    from_browser: mpsc::Receiver<Vec<u8>>,
    buffer: Vec<u8>,
    at: usize,
    shared: Arc<Shared>,
}

/// The browser's end: send more, close, or wait for the helper to catch up.
pub struct Browser {
    to_helper: Option<mpsc::Sender<Vec<u8>>>,
    shared: Arc<Shared>,
}

impl Port {
    /// A port the browser keeps open after `bytes`.
    pub fn open(bytes: Vec<u8>) -> (Self, Browser) {
        let (to_helper, from_browser) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let mut browser = Browser {
            to_helper: Some(to_helper),
            shared: Arc::clone(&shared),
        };
        browser.send(bytes);
        (
            Self {
                from_browser,
                buffer: Vec::new(),
                at: 0,
                shared,
            },
            browser,
        )
    }

    /// A port that ends after `bytes`, as one the browser closed.
    pub fn closed(bytes: Vec<u8>) -> Self {
        let (port, mut browser) = Self::open(bytes);
        browser.close();
        port
    }
}

impl Read for Port {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.at == self.buffer.len() {
            self.shared.update(|c| c.waiting = true);
            let next = self.from_browser.recv();
            self.shared.update(|c| c.waiting = false);
            match next {
                Ok(bytes) => {
                    self.buffer = bytes;
                    self.at = 0;
                    self.shared.update(|c| c.taken += 1);
                }
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.buffer.len() - self.at);
        out[..n].copy_from_slice(&self.buffer[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        self.shared.update(|c| c.dropped = true);
    }
}

impl Browser {
    /// More bytes on the port.
    pub fn send(&mut self, bytes: Vec<u8>) {
        if let Some(to_helper) = &self.to_helper {
            self.shared.update(|c| c.sent += 1);
            to_helper.send(bytes).expect("the helper's end is gone");
        }
    }

    /// The browser closes the port: the helper reads its end.
    pub fn close(&mut self) {
        self.to_helper = None;
    }

    /// Wait until the helper has taken every send so far and waits for
    /// more, or has stopped reading for good. A closed port is settled only
    /// when the helper has stopped reading: its end is what it must hear.
    /// Ten seconds at most.
    pub fn settled(&self) {
        let closed = self.to_helper.is_none();
        let counts = self
            .shared
            .counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (counts, timeout) = self
            .shared
            .changed
            .wait_timeout_while(counts, Duration::from_secs(10), |c| {
                !(c.dropped || (!closed && c.taken == c.sent && c.waiting))
            })
            .unwrap_or_else(PoisonError::into_inner);
        assert!(
            !timeout.timed_out(),
            "the helper did not read the port: {} sent, {} taken",
            counts.sent,
            counts.taken
        );
    }
}
