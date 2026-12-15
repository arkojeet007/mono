// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn only_an_exact_pin_enables_the_shared_host() {
    let pin = &[b'a'; 64][..];
    assert_eq!(Host::from_markers(None, None), Host::Absent);
    assert_eq!(Host::from_markers(Some(pin), None), Host::Single);
    assert_eq!(Host::from_markers(Some(pin), Some(pin)), Host::Shared);
    assert_eq!(Host::from_markers(None, Some(pin)), Host::Invalid);
    for bad in [&[][..], &[b'a'; 65], &[b'b'; 64], &[b'A'; 64]] {
        assert_eq!(Host::from_markers(Some(pin), Some(bad)), Host::Invalid);
    }
    for bad in [&[][..], &[b'a'; 65], &[b'A'; 64], &[b'x'; 64]] {
        assert_eq!(Host::from_markers(Some(bad), Some(bad)), Host::Invalid);
    }
}
