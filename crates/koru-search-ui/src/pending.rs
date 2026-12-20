// SPDX-License-Identifier: MPL-2.0

//! **What is on its way**: words a chat never took, and something being saved
//! while the surface waits. The host knows both; the surface shows them.

use crate::*;

/// The first words of a chat that never opened. They stay until the host is
/// told to try again or to throw them away: searching does not touch them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotSent {
    /// The host's own name for them, handed back with what was chosen.
    pub id: String,
    pub words: String,
    /// Where the chat was to be.
    pub workspace: WorkspaceId,
}

/// What the surface shows in place of its list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Something is being saved, and the surface stays until it is. Nothing
    /// on it answers but the way to stop.
    Saving { title: String, detail: String },
    /// Something to know, with nothing left to do: any key puts the surface
    /// away.
    Said { glyph: char, words: String },
}

impl LauncherSurface {
    /// The chats that were not sent, oldest first. `true` when that changed
    /// what is shown.
    pub fn set_not_sent(&mut self, not_sent: Vec<NotSent>) -> bool {
        if self.not_sent == not_sent {
            return false;
        }
        self.not_sent = not_sent;
        true
    }

    /// Say what is going on, or go back to the list, as it was left.
    pub fn set_progress(&mut self, progress: Option<Progress>) -> bool {
        if self.progress == progress {
            return false;
        }
        self.menu = SearchMenu::None;
        self.progress = progress;
        true
    }

    pub fn progress(&self) -> Option<&Progress> {
        self.progress.as_ref()
    }

    /// Whether something is being saved that the surface has to wait for.
    pub fn is_saving(&self) -> bool {
        matches!(self.progress, Some(Progress::Saving { .. }))
    }

    /// The keys while there is progress to show: `Esc` stops a save, and any
    /// key puts a notice away. `false` when there is none.
    pub(crate) fn progress_key(&mut self, key: &Key) -> bool {
        match &self.progress {
            None => return false,
            Some(Progress::Saving { .. }) => {
                if matches!(key, Key::Named(NamedKey::Escape)) {
                    self.action = Some(LauncherAction::StopSaving);
                }
            }
            Some(Progress::Said { .. }) => self.window_request = Some(WindowRequest::Close),
        }
        true
    }

    /// Try the words again, or throw them away.
    pub(crate) fn act_on_not_sent(&mut self, at: usize, again: bool) {
        let Some(id) = self.not_sent.get(at).map(|words| words.id.clone()) else {
            return;
        };
        self.action = Some(if again {
            LauncherAction::SendAgain { id }
        } else {
            LauncherAction::ThrowAway { id }
        });
    }
}
