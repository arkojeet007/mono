// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn one_path_and_options_are_preserved() {
    for args in [vec!["koru", "."], vec!["koru", "--no-search", "."]] {
        assert_eq!(parse(args), Ok(Command::OpenPath(PathBuf::from("."))));
    }
    assert!(parse(["koru", "notes.md", "--profil"]).is_err());
    assert!(parse(["koru", "--where", "notes.md"]).is_err());
    assert!(parse(["koru", "--new-document", "notes.md"]).is_err());
    assert!(parse(["koru", "notes.md", "--search"]).is_err());
}

#[test]
fn terminator_makes_option_spelling_a_path() {
    assert_eq!(
        parse(["koru", "--", "--help"]),
        Ok(Command::OpenPath(PathBuf::from("--help")))
    );
    assert!(parse(["koru", "--", "one", "two"]).is_err());
}

#[cfg(windows)]
#[test]
fn native_path_units_survive_parsing() {
    use std::os::windows::ffi::OsStringExt;
    let path = OsString::from_wide(&[b'C' as u16, b':' as u16, b'/' as u16, 0xd800]);
    assert_eq!(
        parse([OsString::from("koru"), path.clone()]),
        Ok(Command::OpenPath(PathBuf::from(path)))
    );
}

#[cfg(unix)]
#[test]
fn native_path_units_survive_parsing() {
    use std::os::unix::ffi::OsStringExt;
    let path = OsString::from_vec(vec![b'/', 0xff]);
    assert_eq!(
        parse([OsString::from("koru"), path.clone()]),
        Ok(Command::OpenPath(PathBuf::from(path)))
    );
}
