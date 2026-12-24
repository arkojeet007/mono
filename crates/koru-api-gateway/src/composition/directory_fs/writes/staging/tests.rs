// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn unsupported_special_attributes_fail_before_staging_instead_of_being_stripped() {
    for attributes in [
        0x10, 0x40, 0x200, 0x400, 0x800, 0x1000, 0x4000, 0x8000, 0x10000, 0x20000, 0x40000,
        0x80000, 0x100000, 0x400000, 0x80000000,
    ] {
        assert_eq!(
            supported_attributes(attributes | 0x20).unwrap_err().code,
            "unsupported_file"
        );
    }
    assert_eq!(supported_attributes(0x2021).unwrap_err().code, "read_only");
    for attributes in [0x80, 0x20, 0x2020, 0x2026, 0x2126] {
        assert_eq!(supported_attributes(attributes).unwrap(), attributes);
    }
}
