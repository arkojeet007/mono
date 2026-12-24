// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn canonical_receipts_refuse_root_siblings_and_traversal() {
    let root = Path::new("/workspace");
    assert!(beneath(root, root, false).is_err());
    assert!(beneath(root, root, true).is_ok());
    assert!(beneath(root, Path::new("/workspace-other/file"), false).is_err());
    assert!(beneath(root, Path::new("/workspace/../elsewhere/file"), false).is_err());
    assert_eq!(
        beneath(root, Path::new("/workspace/folder/file"), false).unwrap(),
        DirectoryPath::from_path(Path::new("folder/file"))
    );
}

#[cfg(windows)]
#[test]
fn canonical_receipts_preserve_non_unicode_units_and_do_not_fold_case() {
    use std::os::windows::ffi::OsStringExt;
    let root = Path::new(r"\\?\C:\Root");
    let name = std::ffi::OsString::from_wide(&[b'a' as u16, 0xd800, b'z' as u16]);
    let item = root.join(&name);
    assert_eq!(
        beneath(root, &item, false).unwrap(),
        DirectoryPath::from_path(Path::new(&name))
    );
    assert!(beneath(root, Path::new(r"\\?\C:\root\file"), false).is_err());
}
