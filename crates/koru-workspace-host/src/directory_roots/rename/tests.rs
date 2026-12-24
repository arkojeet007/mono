// SPDX-License-Identifier: MPL-2.0
use super::*;

fn target(path: &[u8]) -> DirectoryTarget {
    DirectoryTarget {
        root: koru_api_client::directory_roots::DirectoryRootId::parse(
            "00000000-0000-0000-0000-000000000001",
        )
        .unwrap(),
        relative: DirectoryPath::UnixBytes(path.to_vec()),
    }
}

#[test]
fn preserves_raw_suffix_and_requires_component_boundary() {
    let source = target(b"old");
    let destination = target(b"new");
    assert_eq!(
        remap(&target(b"old/\xff.txt"), &source, &destination, true),
        Some(target(b"new/\xff.txt"))
    );
    assert!(remap(&target(b"old-name"), &source, &destination, true).is_none());
    assert!(remap(&target(b"old/child"), &source, &destination, false).is_none());
    assert!(remap(&target(b"old/../child"), &source, &destination, true).is_none());
    let mut foreign = target(b"old");
    foreign.root = koru_api_client::directory_roots::DirectoryRootId::parse(
        "00000000-0000-0000-0000-000000000002",
    )
    .unwrap();
    assert!(remap(&foreign, &source, &destination, true).is_none());
}

#[test]
fn windows_separator_alias_preserves_unpaired_units() {
    let root = target(b"x").root;
    let make = |path: &[u16]| DirectoryTarget {
        root,
        relative: DirectoryPath::WindowsWide(path.to_vec()),
    };
    assert_eq!(
        remap(
            &make(&[97, 47, 98, 92, 0xd800]),
            &make(&[97, 92, 98]),
            &make(&[97, 92, 99]),
            true
        ),
        Some(make(&[97, 92, 99, 92, 0xd800])),
    );
}
