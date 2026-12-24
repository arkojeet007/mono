// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn only_the_documented_cloud_tag_family_is_traversable() {
    for variant in 0..16 {
        let tag = 0x9000_001A | (variant << 12);
        assert_eq!(classify(0x400, Some(tag)), Kind::Cloud);
        assert_eq!(classify(0x410, Some(tag)), Kind::Cloud);
        assert_eq!(classify(0x400, Some(tag | 0x2000_0000)), Kind::Link);
    }
}

#[test]
fn links_unknown_and_legacy_placeholders_are_refused_for_files_and_folders() {
    for tag in [
        None,
        Some(0),
        Some(0xA000_0003),
        Some(0xA000_000C),
        Some(0xA000_001D),
        Some(0x8000_0015),
        Some(0x8000_0021),
        Some(0x9000_001C),
        Some(0x9000_0027),
        Some(0x8000_0017),
        Some(0x9001_001A),
        Some(0x8000_001A),
    ] {
        for attributes in [0x400, 0x410] {
            assert_eq!(classify(attributes, tag), Kind::Link);
        }
    }
}

#[test]
fn cloud_classification_never_changes_availability_bits() {
    for availability in [0x1000, 0x40000, 0x400000, 0x441000] {
        assert_eq!(
            classify(0x400 | availability, Some(0x9000_001A)),
            Kind::Cloud
        );
        assert!(!locally_available(0x400 | availability));
    }
    assert_eq!(classify(0x20, None), Kind::Ordinary);
    assert_eq!(classify(0x10, None), Kind::Ordinary);
    assert!(locally_available(0x400));
    assert!(locally_available(0x400 | 0x80000));
}
