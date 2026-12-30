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

#[test]
fn cloud_state_and_handoffs_dirs_derive_from_root() {
    let root = Path::new("koru-root");
    assert_eq!(state_dir(root), root.join("bots").join("cloud"));
    assert_eq!(handoffs_dir(root), root.join("bots").join("handoffs"));
}

#[test]
fn read_or_pool_defaults_to_pool_without_markers_and_preserves_invalid() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("does-not-exist");
    assert_eq!(Host::read(&missing).unwrap(), Host::Absent);
    assert_eq!(Host::read_or_pool(&missing).unwrap(), Host::Pool);
    assert_eq!(Host::read_or_pool(dir.path()).unwrap(), Host::Pool);

    fs::write(dir.path().join("agent37.host"), "not-a-64-hex-pin").unwrap();
    assert_eq!(Host::read(dir.path()).unwrap(), Host::Invalid);
    assert_eq!(Host::read_or_pool(dir.path()).unwrap(), Host::Invalid);
}
