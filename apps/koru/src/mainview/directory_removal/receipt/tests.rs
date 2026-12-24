// SPDX-License-Identifier: MPL-2.0
use super::*;
#[test]
fn late_ack_cannot_discard_later_edits_new_tabs_or_pending_saves() {
    let receipt = RemovalReceipt::capture(9, [(12, 7)]);
    assert!(receipt.may_close(9, 12, 7, false));
    assert!(!receipt.may_close(9, 12, 8, false));
    assert!(!receipt.may_close(9, 12, 7, true));
    assert!(!receipt.may_close(9, 13, 7, false));
    assert!(!receipt.may_close(10, 12, 7, false));
}
