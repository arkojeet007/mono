// SPDX-License-Identifier: MPL-2.0

//! Marks live on the reader only. Compare against the previous *whole*
//! workspace before replacing any of its groups. A change of lead can put a
//! pause in a different page, but it cannot make that pause new.

use super::{Groups, Id, Problem, Reader, Wake};
use koru_ai_core::{WorkspaceId, bots::queue::*};
use std::{
    collections::{BTreeMap, HashMap},
    time::Instant,
};
use uuid::Uuid;

type GroupId = Option<Uuid>;
pub(super) type Digests = BTreeMap<GroupId, (String, String)>;

pub(super) fn digests(groups: &[Group], include: impl Fn(GroupId) -> bool) -> Digests {
    groups
        .iter()
        .filter(|g| include(g.bot))
        .map(|g| (g.bot, (g.cards_digest.clone(), g.replies_digest.clone())))
        .collect()
}

pub(super) fn summarize(bot: GroupId, marks: impl IntoIterator<Item = Mark>) -> Group {
    Group::summarize(
        bot,
        marks,
        None,
        |hash: &mut blake3::Hasher, bytes| {
            hash.update(bytes);
        },
        |hash| hash.finalize().to_hex().to_string(),
    )
}

struct Hidden {
    groups: Groups,
    /// Present only until the first complete comparison after this press.
    observed: Option<Digests>,
    failures: u8,
}

#[derive(Default)]
pub(super) struct Book {
    hidden: HashMap<Id, Hidden>,
    kept: Option<Complete>,
    retry: bool,
    #[cfg(test)]
    pub(super) peak_mark_bytes: usize,
}

struct Complete {
    digests: Digests,
    /// Sorted by card identity, or by group and conversation for replies.
    marks: Vec<GroupMark>,
}

fn identity(entry: &GroupMark) -> (Mark, GroupId) {
    match entry.mark {
        Mark::Card(_) => (entry.mark, None),
        Mark::Reply { thread, .. } => (
            Mark::Reply {
                thread,
                position: 0,
            },
            entry.bot,
        ),
    }
}

impl Complete {
    fn new_mark(&self, entry: &GroupMark) -> bool {
        let Ok(index) = self.marks.binary_search_by_key(&identity(entry), identity) else {
            return true;
        };
        entry.mark > self.marks[index].mark
    }
}

/// A single attempt owns all its pages. An error drops the entire value.
/// No other attempt has a sender, cursor or destination into this buffer.
struct Read {
    stamp: Stamp,
    cursor: Option<MarksCursor>,
    marks: Vec<GroupMark>,
    peak_bytes: usize,
}

impl Read {
    fn push(&mut self, page: MarksPage, retained: usize) -> Result<(), Problem> {
        if page.stamp != self.stamp
            || self
                .cursor
                .is_some_and(|prior| page.marks.iter().any(|mark| *mark <= prior.after))
            || page.next.is_some_and(|cursor| {
                cursor.stamp != self.stamp
                    || self.cursor.is_some_and(|prior| cursor.after <= prior.after)
                    || page.marks.last() != Some(&cursor.after)
            })
        {
            hub_debug!(expected = ?self.stamp,
                received = ?page.stamp, "discarded late or incomplete marks page");
            return Err(Problem::Offline);
        }
        self.cursor = page.next;
        if self.marks.is_empty() {
            self.marks = page.marks;
            self.peak_bytes = retained + self.marks.capacity() * size_of::<GroupMark>();
        } else {
            self.marks.reserve_exact(page.marks.len());
            self.peak_bytes = self.peak_bytes.max(
                retained + (self.marks.capacity() + page.marks.capacity()) * size_of::<GroupMark>(),
            );
            self.marks.extend(page.marks);
        }
        Ok(())
    }
}

impl Book {
    #[cfg(test)]
    pub(super) fn held(&self) -> Option<usize> {
        self.kept.as_ref().map(|set| set.marks.len())
    }

    pub(super) fn hide(&mut self, id: Id, groups: Groups, observed: Digests) {
        self.hidden.insert(
            id,
            Hidden {
                groups,
                observed: Some(observed),
                failures: 0,
            },
        );
    }

    pub(super) fn regroup(&mut self, id: Id, groups: Groups) {
        if let Some(hidden) = self.hidden.get_mut(&id) {
            hidden.groups = groups;
        }
    }
    pub(super) fn show(&mut self, id: Id) {
        self.hidden.remove(&id);
        if self.hidden.is_empty() {
            self.kept = None;
            self.retry = false;
        }
    }

    pub(super) fn release(&mut self) -> Vec<(Id, Wake)> {
        self.kept = None;
        self.retry = false;
        self.hidden
            .drain()
            .map(|(id, _)| (id, Wake::Unavailable))
            .collect()
    }

    pub(super) fn pending(&self) -> bool {
        self.retry || self.hidden.values().any(|hidden| hidden.observed.is_some())
    }

    pub(super) fn failed(&mut self) -> Vec<(Id, Wake)> {
        self.retry = true;
        let mut wake = Vec::new();
        for (&id, hidden) in &mut self.hidden {
            hidden.failures += 1;
            if hidden.failures == 5 {
                wake.push((id, Wake::Incomplete));
            }
        }
        for &(id, _) in &wake {
            self.show(id);
        }
        wake
    }

    pub(super) fn refresh(
        &mut self,
        workspace: WorkspaceId,
        rows: &Rows,
        reader: &mut impl Reader,
    ) -> Result<Vec<(Id, Wake)>, Problem> {
        if self.hidden.is_empty() {
            return Ok(Vec::new());
        }
        let start = Instant::now();
        let prior = self.kept.as_ref();
        let current = digests(&rows.groups, |_| true);
        let changed: Vec<_> = current
            .iter()
            .filter_map(|(bot, digest)| {
                (prior.and_then(|old| old.digests.get(bot)) != Some(digest)).then_some(*bot)
            })
            .collect();
        let mut read = Read {
            stamp: rows.stamp,
            cursor: None,
            marks: Vec::new(),
            peak_bytes: 0,
        };
        let retained = prior.map_or(0, |p| p.marks.capacity() * size_of::<GroupMark>());
        if !changed.is_empty() {
            loop {
                let page = reader.marks(Marks {
                    include_global: rows.stamp.membership.is_some(),
                    workspace,
                    groups: changed.clone(),
                    cursor: read.cursor,
                })?;
                hub_debug!(
                    ?workspace,
                    groups = changed.len(),
                    first = prior.is_none(),
                    continuation = read.cursor.is_some(),
                    marks = page.marks.len(),
                    "read hidden groups"
                );
                read.push(page, retained)?;
                if read.cursor.is_none() {
                    break;
                }
            }
        }

        // Check both digests before consuming any baseline. Counts alone
        // cannot detect a missing final page of replies or a repeated card.
        read.marks.sort_unstable();
        let mut rest = &read.marks[..];
        for bot in changed.iter().copied() {
            let n = rest.partition_point(|entry| entry.bot <= bot);
            let (part, remaining) = rest.split_at(n);
            if part.first().is_some_and(|entry| entry.bot != bot) {
                return Err(Problem::Offline);
            }
            let group = summarize(bot, part.iter().map(|entry| entry.mark));
            if current[&bot] != (group.cards_digest, group.replies_digest) {
                hub_debug!(?workspace, ?bot, "discarded incomplete group");
                return Err(Problem::Offline);
            }
            rest = remaining;
        }
        if !rest.is_empty() {
            return Err(Problem::Offline);
        }
        // The transport may yield groups in either order. Compare every
        // changed group to the same old set before removing any identities.
        let mut arrivals = HashMap::new();
        if let Some(old) = prior {
            for mark in &read.marks {
                if old.new_mark(mark) {
                    match mark.mark {
                        Mark::Reply { thread, position } => {
                            arrivals.insert(mark.bot, Wake::Reply { thread, position });
                        }
                        Mark::Card(_) => {
                            arrivals.entry(mark.bot).or_insert(Wake::Card);
                        }
                    }
                }
            }
        }
        let mut wake = Vec::new();
        for (&id, hidden) in &mut self.hidden {
            hidden.failures = 0;
            let new = match hidden.observed.take() {
                Some(mut observed) => {
                    // The shared bubble may have gained or lost a Bot while
                    // reading. Compare the same selection on both sides.
                    observed.retain(|bot, _| hidden.groups.includes(*bot));
                    (observed != digests(&rows.groups, |bot| hidden.groups.includes(bot)))
                        .then_some(Wake::DuringBaseline)
                }
                None => arrivals
                    .iter()
                    .filter(|(bot, _)| hidden.groups.includes(**bot))
                    .map(|(_, reason)| *reason)
                    .max_by_key(|reason| matches!(reason, Wake::Reply { .. })),
            };
            if let Some(reason) = new {
                wake.push((id, reason));
            }
        }
        self.retry = false;
        for &(id, _) in &wake {
            self.show(id);
        }
        if self.hidden.is_empty() {
            return Ok(wake);
        }
        if let Some(old) = self.kept.take() {
            if old.digests == current {
                self.kept = Some(old);
                return Ok(wake);
            }
            read.marks.extend(old.marks.into_iter().filter(|mark| {
                current.contains_key(&mark.bot) && changed.binary_search(&mark.bot).is_err()
            }));
        }
        read.marks.sort_unstable_by_key(identity);
        hub_debug!(
            ?workspace,
            marks = read.marks.len(),
            peak_mark_bytes = read.peak_bytes,
            elapsed_us = start.elapsed().as_micros() as u64,
            "installed complete marks"
        );
        #[cfg(test)]
        {
            self.peak_mark_bytes = read.peak_bytes;
        }
        self.kept = Some(Complete {
            digests: current,
            marks: read.marks,
        });
        Ok(wake)
    }
}
