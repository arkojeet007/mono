// SPDX-License-Identifier: MPL-2.0

//! **The first message of a chat a surface started, accepted.**
//!
//! A host that opens a chat *about* something — a paragraph of a page
//! (`/chat`, ADR-000-objectlinks) — links the two only once the chat has a
//! message in it. "The chat exists" is the wrong moment: pasting a picture
//! or attaching a file makes the chat with nothing sent, and a chat nobody
//! wrote in must leave no link behind. So the surface says one thing, once:
//! the service accepted the first message of a chat started here, and this
//! is what the person typed in it.
//!
//! The same host needs the passage in the composer before anything is typed;
//! [`ChatSurface::insert_quote`] is that door.

use koru_ai_core::ChatId;

use crate::{ChatSurface, Focus};

/// **The first message of a chat a surface started, accepted by the
/// service** ([`ChatSurface::take_first_turn_accepted`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstTurn {
    pub chat: ChatId,
    /// What the person typed in that message, on one line, without the page
    /// it was opened on and without quoted passages. Empty when they sent
    /// only those.
    pub opening: String,
}

impl ChatSurface {
    /// Note a chat this surface just started as waiting for its first
    /// accepted message, replacing any earlier note: the stand-in that one
    /// was about is gone.
    pub(crate) fn await_first_turn(&mut self, chat: ChatId) {
        self.awaiting_first_turn = Some(chat);
        self.first_turn_words = None;
        self.first_turn_accepted = None;
    }

    /// A message is leaving for `chat`: keep what was typed in it while the
    /// chat still awaits its first acceptance. Called before the composer is
    /// set aside. A send that fails comes back and is captured again.
    pub(crate) fn note_first_turn_words(&mut self, chat: ChatId) {
        if self.awaiting_first_turn == Some(chat) {
            self.first_turn_words = Some(self.composer.typed_words());
        }
    }

    /// The service accepted a message. If it is the first of a chat started
    /// here, and that chat is the one on screen, say so once.
    pub(crate) fn note_first_turn_accepted(&mut self) {
        let Some(chat) = self.awaiting_first_turn else {
            return;
        };
        if self.shown_chat_id() != Some(chat) {
            return;
        }
        self.awaiting_first_turn = None;
        self.first_turn_accepted = Some(FirstTurn {
            chat,
            opening: self.first_turn_words.take().unwrap_or_default(),
        });
    }

    /// **The first message of a chat this surface started was accepted**:
    /// handed to the host once, with the chat and what the person typed.
    ///
    /// Acceptance, not creation. A pasted picture, an attached or imported
    /// file, a creation the service refuses and a send that fails all leave
    /// this empty, and so does every message after the first.
    pub fn take_first_turn_accepted(&mut self) -> Option<FirstTurn> {
        self.first_turn_accepted.take()
    }

    /// **Quote a passage into the message being typed**, as *Add to chat*
    /// does with a selection: a quote chip at the caret on a line of its own,
    /// the caret under it, the keyboard in the composer. For a host that
    /// opens a chat about a passage. Call it after
    /// [`attach_document`](Self::attach_document), which sets the whole
    /// message and would replace a quote put there first. `false` for a
    /// passage with nothing in it.
    pub fn insert_quote(&mut self, passage: &str) -> bool {
        if !self.composer.insert_quote(passage) {
            return false;
        }
        self.focus = Focus::Composer;
        self.composer.set_focused(true);
        true
    }
}

#[cfg(test)]
mod tests;
