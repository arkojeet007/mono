// SPDX-License-Identifier: MPL-2.0

//! **The first words of a chat started in the global Launcher**, from Enter
//! until a chat has sent them or somebody threw them away.
//!
//! A window answers for them twice. *Received*: they are on a screen, in the
//! box of a chat. *Done*: they were sent, or the chat was closed without
//! sending. In between, the connection of the window that has them is the
//! evidence that they still are on a screen. When it ends without *Done*, or
//! no window ever came, they wait in the Launcher as *Not sent*, and only a
//! person sends them on from there.

use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::capture_spool::{Captured, PromptState, Record, Spool};
use crate::registry::ConnectionId;
use crate::route::LAUNCH_DEADLINE;

/// How long windows that outlived the Agent have to say which words they hold
/// before those are offered again. Without it a chat that is open on the
/// screen would also be *Not sent*.
const RECONNECT_GRACE: Duration = Duration::from_secs(2);

pub struct Prompts {
    spool: Spool,
    /// Oldest first.
    held: Vec<Held>,
    /// While windows may still be coming back after the Agent started.
    coming_back_until: Option<Instant>,
}

struct Held {
    record: Record,
    /// The window that has the words on its screen.
    window: Option<ConnectionId>,
    /// From before this Agent started, and not spoken for since.
    left_over: bool,
    /// When nobody has put them on a screen by then, they were not sent.
    on_screen_by: Option<Instant>,
}

impl Held {
    fn state(&self) -> PromptState {
        match &self.record.what {
            Captured::ChatPrompt(prompt) => prompt.state,
            Captured::Task(_) => PromptState::WaitingInLauncher,
        }
    }

    /// Change the state here and, when it did change, on the disk. A disk that
    /// refuses costs nothing: after a restart every state ends the same way.
    fn set(&mut self, spool: &Spool, state: PromptState) -> bool {
        let Captured::ChatPrompt(prompt) = &mut self.record.what else {
            return false;
        };
        if std::mem::replace(&mut prompt.state, state) == state {
            return false;
        }
        if let Err(error) = spool.write(&self.record) {
            tracing::warn!(id = %self.record.id, error = %error.kind(), "where a chat's words are could not be noted");
        }
        true
    }
}

impl Prompts {
    /// `left` is what an earlier Agent left on the disk.
    pub fn new(spool: Spool, left: Vec<Record>, now: Instant) -> Self {
        let held: Vec<_> = left
            .into_iter()
            .filter(|record| matches!(record.what, Captured::ChatPrompt(_)))
            .map(|record| Held {
                record,
                window: None,
                left_over: true,
                on_screen_by: None,
            })
            .collect();
        Self {
            spool,
            coming_back_until: (!held.is_empty()).then(|| now + RECONNECT_GRACE),
            held,
        }
    }

    /// New words, or old ones tried again: on the disk, and on their way to a
    /// window. An error means they are not kept, and the Launcher must.
    pub fn send(&mut self, mut record: Record, now: Instant) -> std::io::Result<()> {
        if let Captured::ChatPrompt(prompt) = &mut record.what {
            prompt.state = PromptState::PendingDelivery;
        }
        self.spool.write(&record)?;
        self.held.retain(|held| held.record.id != record.id);
        self.held.push(Held {
            record,
            window: None,
            left_over: false,
            on_screen_by: Some(now + LAUNCH_DEADLINE),
        });
        Ok(())
    }

    /// A window has them on its screen. True in every state: one that was slow
    /// takes its words out of the Launcher again.
    pub fn received(&mut self, id: &str, window: ConnectionId) -> bool {
        let Some(held) = self
            .held
            .iter_mut()
            .find(|held| held.record.id.to_string() == id)
        else {
            return false;
        };
        held.window = Some(window);
        held.left_over = false;
        held.on_screen_by = None;
        held.set(&self.spool, PromptState::DeliveredToWindow)
    }

    /// Nothing is left to lose: they were sent, or given up by a person.
    pub fn done(&mut self, id: &str) -> bool {
        let Some(at) = self
            .held
            .iter()
            .position(|held| held.record.id.to_string() == id)
        else {
            return false;
        };
        let held = self.held.remove(at);
        self.spool.remove(held.record.id);
        true
    }

    /// No window will come for them: Koru could not be started.
    pub fn undelivered(&mut self, id: &str) -> bool {
        self.held
            .iter_mut()
            .find(|held| held.record.id.to_string() == id && held.window.is_none())
            .is_some_and(|held| {
                held.on_screen_by = None;
                held.set(&self.spool, PromptState::WaitingInLauncher)
            })
    }

    /// A window is gone, and with it every word it had not answered for.
    pub fn window_gone(&mut self, window: ConnectionId) -> bool {
        let mut changed = false;
        for held in &mut self.held {
            if held.window == Some(window) {
                held.window = None;
                changed |= held.set(&self.spool, PromptState::WaitingInLauncher);
            }
        }
        changed
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let on_screen = self.held.iter().filter_map(|held| held.on_screen_by);
        self.coming_back_until.into_iter().chain(on_screen).min()
    }

    /// What no window has put on a screen by now was not sent.
    pub fn maintain(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for held in &mut self.held {
            if held.on_screen_by.is_some_and(|until| now >= until) {
                held.on_screen_by = None;
                changed |= held.set(&self.spool, PromptState::WaitingInLauncher);
            }
        }
        if self.coming_back_until.is_none_or(|until| now < until) {
            return changed;
        }
        self.coming_back_until = None;
        for held in &mut self.held {
            // What was started since then is on its way as usual.
            if std::mem::take(&mut held.left_over) {
                held.set(&self.spool, PromptState::WaitingInLauncher);
                changed = true;
            }
        }
        changed
    }

    /// What the Launcher offers as *Not sent*, oldest first.
    pub fn not_sent(&self) -> impl Iterator<Item = &Record> {
        self.held
            .iter()
            .filter(|held| held.state() == PromptState::WaitingInLauncher && !held.left_over)
            .map(|held| &held.record)
    }

    pub fn get(&self, id: Uuid) -> Option<&Record> {
        self.held
            .iter()
            .map(|held| &held.record)
            .find(|record| record.id == id)
    }
}

#[cfg(test)]
mod tests;
