// SPDX-License-Identifier: MPL-2.0
//! Device-local Bot reply positions. A position of zero is an explicit
//! look before the first reply. Missing history starts as read.
use crate::seen::MAX_MARKS;
use koru_ai_core::ChatId;
use std::collections::VecDeque;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplyBook {
    // Newest change first. Reobserving the same reply does not move it.
    positions: VecDeque<(ChatId, u64)>,
}

impl ReplyBook {
    pub fn position(&self, thread: ChatId) -> Option<u64> {
        self.positions
            .iter()
            .find(|(id, _)| *id == thread)
            .map(|(_, position)| *position)
    }
    pub fn unread(&self, thread: ChatId, newest: u64) -> bool {
        self.position(thread).is_some_and(|seen| newest > seen)
    }
    /// Initialize an older conversation the first time it is listed. A
    /// later refresh must leave an unread reply unread.
    pub fn observe(&mut self, thread: ChatId, newest: u64) -> bool {
        self.position(thread).is_none() && self.seen(thread, newest)
    }
    pub fn seen(&mut self, thread: ChatId, position: u64) -> bool {
        if let Some(i) = self.positions.iter().position(|(id, _)| *id == thread) {
            if self.positions[i].1 >= position {
                return false;
            }
            self.positions.remove(i);
        }
        self.positions.push_front((thread, position));
        self.positions.truncate(MAX_MARKS);
        true
    }
    pub fn forget(&mut self, thread: ChatId) -> bool {
        let len = self.positions.len();
        self.positions.retain(|(id, _)| *id != thread);
        len != self.positions.len()
    }
    /// A restored window can advance an existing mark. Its older history
    /// fills remaining space without displacing newer process observations.
    pub fn merge(&mut self, other: Self) {
        let mut advanced = Vec::new();
        for (id, position) in other.positions {
            if let Some(previous) = self.position(id) {
                if position > previous {
                    advanced.push((id, position));
                }
            } else if self.positions.len() < MAX_MARKS {
                self.positions.push_back((id, position));
            }
        }
        for (id, position) in advanced.into_iter().rev() {
            self.seen(id, position);
        }
    }
    pub fn parse(line: &str) -> Self {
        let mut book = Self::default();
        for entry in line.split(',') {
            let Some((id, position)) = entry.trim().split_once(':') else {
                continue;
            };
            let (Some(id), Ok(position)) = (ChatId::parse(id), position.parse::<u64>()) else {
                continue;
            };
            if let Some((_, seen)) = book.positions.iter_mut().find(|(thread, _)| *thread == id) {
                *seen = (*seen).max(position);
            } else if book.positions.len() < MAX_MARKS {
                book.positions.push_back((id, position));
            }
        }
        book
    }
    pub fn to_storage(&self) -> String {
        self.positions
            .iter()
            .map(|(thread, position)| format!("{}:{position}", thread.to_storage()))
            .collect::<Vec<_>>()
            .join(",")
    }
}

#[cfg(test)]
mod tests;
