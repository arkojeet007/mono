// SPDX-License-Identifier: MPL-2.0

//! What the Launcher outside Koru started, from the moment it arrives here to
//! the moment nothing of it can be lost.
//!
//! The Agent keeps what somebody wrote until this process says it is safe, so
//! **what is said here decides whether words are kept**. An [`Arrival`] says it
//! by being dropped: a window that closes, a tab that closes and a message that
//! was accepted all end in one, and a process that dies says nothing — which is
//! the answer that keeps the words.

use std::sync::atomic::AtomicUsize;

use std::time::{Duration, Instant};

use koru_agent_wire::{AckState, LauncherIntent, Request};

use super::*;

/// Intents remembered, newest last. One arrives for each thing somebody starts
/// by hand, and a repeat follows within seconds or not at all.
const REMEMBERED: usize = 128;
/// How long leaving waits for the last answers to be written.
const LAST_WORDS: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct Intents {
    held: Mutex<Vec<Held>>,
    /// This process is being closed for an update, or by the Agent's own quit:
    /// its windows go without anybody having closed a chat.
    leaving: AtomicBool,
    /// Answers given to the writer and not yet written.
    unwritten: Arc<AtomicUsize>,
}

struct Held {
    id: String,
    /// `None` until a window shows it.
    said: Option<AckState>,
}

impl AgentLink {
    /// An intent came off the wire. `Some` when it is new here; a repeat is
    /// answered with how far the first one got, and opens nothing.
    pub(crate) fn intent_arrived(
        &self,
        id: String,
        intent: LauncherIntent,
    ) -> Option<FromTheAgent> {
        {
            let mut held = self.intents.held();
            if let Some(known) = held.iter().find(|held| held.id == id) {
                let said = known.said;
                drop(held);
                if let Some(state) = said {
                    self.answer_intent(&id, state);
                }
                return None;
            }
            held.push(Held {
                id: id.clone(),
                said: None,
            });
            if held.len() > REMEMBERED {
                held.remove(0);
            }
        }
        Some(FromTheAgent::Launch { id, intent })
    }

    /// The answer to intent `id`, for whatever opens it to carry.
    pub fn arrival(&self, id: String) -> Arrival {
        Arrival {
            link: self.clone(),
            id,
            shown: false,
        }
    }

    /// Say again what was said: an Agent that restarted knows only what is on
    /// its disk, and an answer can be lost with the connection that carried it.
    pub(super) fn replay_intents(&self) {
        let said: Vec<_> = self
            .intents
            .held()
            .iter()
            .filter_map(|held| Some((held.id.clone(), held.said?)))
            .collect();
        for (id, state) in said {
            self.answer_intent(&id, state);
        }
    }

    fn answer_intent(&self, id: &str, state: AckState) {
        if self.current_writer().is_none() {
            return;
        }
        self.intents.unwritten.fetch_add(1, Ordering::AcqRel);
        self.request(Request::AckLauncherIntent {
            id: id.to_owned(),
            state,
        });
    }

    /// Count an answer as written. The writer thread's.
    pub(super) fn count_written(unwritten: &AtomicUsize, message: &FromShell) {
        if matches!(
            message,
            FromShell::Request {
                body: Request::AckLauncherIntent { .. },
                ..
            }
        ) {
            let _ = unwritten.try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                left.checked_sub(1)
            });
        }
    }

    pub(super) fn unwritten_answers(&self) -> Arc<AtomicUsize> {
        // A new connection starts with nothing queued on it.
        self.intents.unwritten.store(0, Ordering::Release);
        Arc::clone(&self.intents.unwritten)
    }

    /// This process is going away, or — when an update was refused — is not.
    /// Chats that go with it were not closed by anybody.
    pub fn leaving(&self, leaving: bool) {
        self.intents.leaving.store(leaving, Ordering::Release);
    }

    /// The loop is over: windows that are still up go without having been
    /// closed, and the answers of the ones that were get a moment to be
    /// written.
    pub fn last_words(&self) {
        self.leaving(true);
        let until = Instant::now() + LAST_WORDS;
        while self.current_writer().is_some()
            && self.intents.unwritten.load(Ordering::Acquire) > 0
            && Instant::now() < until
        {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn is_leaving(&self) -> bool {
        self.intents.leaving.load(Ordering::Acquire) || self.quit_announced.load(Ordering::Acquire)
    }
}

impl Intents {
    fn held(&self) -> std::sync::MutexGuard<'_, Vec<Held>> {
        self.held.lock().unwrap_or_else(|held| held.into_inner())
    }

    fn say(&self, id: &str, state: AckState) {
        if let Some(held) = self.held().iter_mut().find(|held| held.id == id) {
            held.said = Some(state);
        }
    }
}

/// One intent, carried by what opens it.
///
/// **Dropping it is an answer.** After [`Self::shown`], that nothing is left to
/// lose; before, that nothing opened — and then it is forgotten here, so that
/// the same one can be sent again.
pub struct Arrival {
    link: AgentLink,
    id: String,
    shown: bool,
}

impl Arrival {
    /// A window shows it, with the words in their box.
    pub fn shown(&mut self) {
        self.shown = true;
        self.link.intents.say(&self.id, AckState::Received);
        self.link.answer_intent(&self.id, AckState::Received);
    }

    /// It is open, and it carried no words that could still be lost.
    pub fn done(mut self) {
        self.shown = true;
    }
}

impl Drop for Arrival {
    fn drop(&mut self) {
        if !self.shown {
            self.link.intents.held().retain(|held| held.id != self.id);
        } else if !self.link.is_leaving() {
            self.link.intents.say(&self.id, AckState::Done);
            self.link.answer_intent(&self.id, AckState::Done);
        }
    }
}

#[cfg(test)]
mod tests;
