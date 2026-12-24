// SPDX-License-Identifier: MPL-2.0

//! An acknowledgement cannot authorize discarding later edits.
#[derive(Clone, Debug, Default)]
pub(super) struct RemovalReceipt {
    operation: u64,
    revisions: Vec<(u64, u64)>,
}
impl RemovalReceipt {
    pub fn capture(operation: u64, revisions: impl IntoIterator<Item = (u64, u64)>) -> Self {
        Self {
            operation,
            revisions: revisions.into_iter().collect(),
        }
    }
    pub fn operation(&self) -> u64 {
        self.operation
    }
    pub fn may_close(&self, operation: u64, tab: u64, revision: u64, saving: bool) -> bool {
        self.operation == operation && !saving && self.revisions.contains(&(tab, revision))
    }
}
#[cfg(test)]
mod tests;
