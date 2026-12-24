// SPDX-License-Identifier: MPL-2.0

//! Pure buffer generations: worker replies can observe a buffer, never own it.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadBaseline {
    pub generation: u64,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadIntent {
    Check,
    Reload {
        discard_changes: bool,
    },
    /// *Keep mine*: learn what is on disk now, to write over it.
    Adopt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadTicket {
    pub request_id: u64,
    pub baseline: Option<ReadBaseline>,
    pub intent: ReadIntent,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ReadDecision {
    Stale,
    Same,
    Changed,
    Replace,
}

pub(super) struct PendingSave {
    pub request_id: u64,
    pub text: String,
}

pub(super) struct SaveState {
    pub text: String,
    pub fingerprint: String,
    pub pending: Option<PendingSave>,
    observed: String,
    pub revision: u64,
    generation: u64,
}

impl SaveState {
    pub fn new(text: &str, fingerprint: String) -> Self {
        Self {
            text: text.to_owned(),
            observed: text.to_owned(),
            fingerprint,
            pending: None,
            revision: 0,
            generation: 0,
        }
    }

    pub fn observe(&mut self, current: &str) {
        if current != self.observed {
            self.observed.clear();
            self.observed.push_str(current);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// The buffer was edited somewhere other than its text — the formatted
    /// page — so a read requested before now no longer describes it.
    pub fn touch(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn baseline(&self) -> ReadBaseline {
        ReadBaseline {
            generation: self.generation,
            revision: self.revision,
        }
    }

    pub fn begin_save(&mut self, request_id: u64, current: &str) -> bool {
        if self.pending.is_some() || !self.dirty(current) {
            return false;
        }
        self.pending = Some(PendingSave {
            request_id,
            text: current.to_owned(),
        });
        true
    }

    pub fn acknowledged(&mut self, request_id: u64, fingerprint: String) -> bool {
        if !self
            .pending
            .as_ref()
            .is_some_and(|p| p.request_id == request_id)
        {
            return false;
        }
        self.text = self.pending.take().unwrap().text;
        self.fingerprint = fingerprint;
        self.generation = self.generation.wrapping_add(1);
        true
    }

    pub fn failed(&mut self, request_id: u64) -> bool {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.request_id == request_id)
        {
            self.pending = None;
            true
        } else {
            false
        }
    }

    pub fn dirty(&self, current: &str) -> bool {
        current != self.text
    }

    pub fn decide_read(
        &self,
        ticket: ReadTicket,
        fingerprint: &str,
        current: &str,
    ) -> ReadDecision {
        let Some(baseline) = ticket.baseline else {
            return ReadDecision::Stale;
        };
        if self.pending.is_some() || baseline.generation != self.generation {
            return ReadDecision::Stale;
        }
        if matches!(ticket.intent, ReadIntent::Check) && fingerprint == self.fingerprint {
            return ReadDecision::Same;
        }
        if baseline.revision != self.revision {
            return ReadDecision::Changed;
        }
        if self.dirty(current)
            && !matches!(
                ticket.intent,
                ReadIntent::Reload {
                    discard_changes: true
                }
            )
        {
            return ReadDecision::Changed;
        }
        ReadDecision::Replace
    }

    pub fn reloaded(&mut self, text: &str, fingerprint: String) {
        self.text = text.to_owned();
        self.observed = text.to_owned();
        self.fingerprint = fingerprint;
        self.revision = self.revision.wrapping_add(1);
        self.generation = self.generation.wrapping_add(1);
    }
}
