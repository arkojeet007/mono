// SPDX-License-Identifier: MPL-2.0

//! Leaving is a decision about exact tab instances and authored revisions.
//! Saving is asynchronous; neither a pending write nor later typing is consent.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub tab: u64,
    pub revision: u64,
    pub dirty: bool,
    pub saving: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Next {
    Ready,
    Prompt(u64),
    Wait(u64),
}

#[derive(Clone, Default)]
pub(super) struct Guard {
    targets: Vec<u64>,
    approvals: Vec<(u64, u64)>,
}

impl Guard {
    pub fn new(targets: Vec<u64>) -> Self {
        Self {
            targets,
            approvals: Vec::new(),
        }
    }
    pub fn targets(&self) -> Vec<u64> {
        self.targets.clone()
    }
    pub fn discard(&mut self, tab: u64, revision: u64) {
        if !self.targets.contains(&tab) {
            return;
        }
        self.approvals.retain(|(id, _)| *id != tab);
        self.approvals.push((tab, revision));
    }
    pub fn next(&self, snapshots: &[Snapshot]) -> Next {
        for tab in &self.targets {
            let Some(now) = snapshots.iter().find(|s| s.tab == *tab) else {
                continue;
            };
            // Even a now-clean buffer can have a different snapshot in flight.
            if now.saving {
                return Next::Wait(*tab);
            }
            if now.dirty && !self.approvals.contains(&(*tab, now.revision)) {
                return Next::Prompt(*tab);
            }
        }
        Next::Ready
    }
    pub fn covers(&self, snapshots: &[Snapshot]) -> bool {
        snapshots
            .iter()
            .all(|s| !s.dirty && !s.saving || self.targets.contains(&s.tab))
            && self.next(snapshots) == Next::Ready
    }
}

#[cfg(test)]
mod tests;
