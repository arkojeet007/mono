// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn only_the_one_use_local_viewer_can_open() {
    let url = format!("http://127.0.0.1:49261/#{}", "a".repeat(43));
    assert!(allowed(&url));
    for invalid in [
        url.replace("127.0.0.1", "example.org"),
        url.replace("49261", "0"),
        url.replace("/#", "/other#"),
        format!("{url}/"),
        url.replace("49261", "49261@host"),
    ] {
        assert!(!allowed(&invalid));
    }
}
