// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn activation_round_trips_native_absolute_path_without_io() {
    #[cfg(windows)]
    let path = {
        use std::os::windows::ffi::OsStringExt;
        let mut units: Vec<_> = "C:\\work space\\line\n".encode_utf16().collect();
        units.push(0xd800);
        std::path::PathBuf::from(std::ffi::OsString::from_wide(&units))
    };
    #[cfg(not(windows))]
    let path = std::path::PathBuf::from("/work space/line\nfile");
    assert_eq!(
        decode_activation_path(&encode_activation_path(&path)),
        Some(path)
    );
}

#[test]
fn activation_rejects_relative_paths_and_malformed_payloads() {
    assert_eq!(decode_activation_path("not json"), None);
    assert_eq!(
        decode_activation_path(&encode_activation_path(std::path::Path::new("relative"))),
        None
    );
}
