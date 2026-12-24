// SPDX-License-Identifier: MPL-2.0

//! **Undo for a large text: the changes, not copies of the text.**
//!
//! [`TextField`](crate::text_field::TextField) keeps a copy of its whole text
//! per step, which is right for a line of tens of bytes and wrong for a 1 MB
//! file: 128 steps would hold 128 MB. A step here is the one splice it made —
//! where, what it removed, what it put in — and the selection either side.
//! The steps follow the field's rules: a run of typing is one step, a run of
//! deleting another, the two never merge, and whitespace, a paste or a caret
//! move closes a step.

use std::collections::VecDeque;

/// What kind of edit a step collects.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(super) enum Edit {
    Typing,
    Deleting,
    /// Never merges: a paste, a cut, Enter, a dictation.
    Other,
}

/// One splice, and the selection before and after it (anchor, focus).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Change {
    pub at: usize,
    pub removed: String,
    pub inserted: String,
    pub before: (usize, usize),
    pub after: (usize, usize),
}

impl Change {
    fn bytes(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }
}

/// The steps kept, by count and by bytes: the oldest go first.
const DEPTH: usize = 128;
const BUDGET: usize = 64 << 20;

#[derive(Default)]
pub(super) struct History {
    past: VecDeque<Change>,
    future: Vec<Change>,
    /// The kind of the step still accepting more of the same edit.
    open: Option<Edit>,
    bytes: usize,
}

impl History {
    /// Record a change, merging it into the open step when it continues it.
    pub fn record(&mut self, kind: Edit, change: Change) {
        self.bytes -= self.future.drain(..).map(|c| c.bytes()).sum::<usize>();
        if self.open == Some(kind)
            && let Some(last) = self.past.back_mut()
            && merge(last, &change, kind)
        {
            self.bytes += change.bytes();
            return;
        }
        self.bytes += change.bytes();
        self.past.push_back(change);
        self.open = Some(kind);
        while self.past.len() > DEPTH || (self.bytes > BUDGET && self.past.len() > 1) {
            if let Some(oldest) = self.past.pop_front() {
                self.bytes -= oldest.bytes();
            }
        }
    }

    /// Close the open step: the next edit starts a new one.
    pub fn checkpoint(&mut self) {
        self.open = None;
    }

    /// The step undo would take back.
    pub fn peek_undo(&self) -> Option<&Change> {
        self.past.back()
    }

    /// The step redo would make again.
    pub fn peek_redo(&self) -> Option<&Change> {
        self.future.last()
    }

    /// Move the last step to the redo side, for the caller to reverse.
    pub fn undo(&mut self) -> Option<&Change> {
        let change = self.past.pop_back()?;
        self.open = None;
        self.future.push(change);
        self.future.last()
    }

    /// Move the next redo step back, for the caller to make again.
    pub fn redo(&mut self) -> Option<&Change> {
        let change = self.future.pop()?;
        self.open = None;
        self.past.push_back(change);
        self.past.back()
    }

    #[cfg(test)]
    pub fn steps(&self) -> usize {
        self.past.len()
    }
}

/// Fold `next` into `last` when it carries on the same run of edits.
fn merge(last: &mut Change, next: &Change, kind: Edit) -> bool {
    match kind {
        Edit::Typing if next.removed.is_empty() && next.at == last.at + last.inserted.len() => {
            last.inserted.push_str(&next.inserted);
        }
        // Backspace: the new deletion ends where the last one started.
        Edit::Deleting
            if next.inserted.is_empty()
                && last.inserted.is_empty()
                && next.at + next.removed.len() == last.at =>
        {
            last.removed.insert_str(0, &next.removed);
            last.at = next.at;
        }
        // Delete: the new deletion starts where the last one did.
        Edit::Deleting
            if next.inserted.is_empty() && last.inserted.is_empty() && next.at == last.at =>
        {
            last.removed.push_str(&next.removed);
        }
        _ => return false,
    }
    last.after = next.after;
    true
}
