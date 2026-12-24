// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn only_bounded_utf8_is_accepted_before_any_native_work() {
    for bytes in [
        &[0xff][..],
        b"nul\0text",
        &vec![b'a'; MAX_TEXT_BYTES as usize + 1],
    ] {
        assert!(validate_bytes(bytes).is_err());
    }
    assert!(validate_bytes(b"\xef\xbb\xbf a\r\nb\nc\r").is_ok());
    assert!(validate_bytes(&vec![b'a'; MAX_TEXT_BYTES as usize]).is_ok());
}

#[test]
fn every_engine_hard_break_obeys_the_same_line_budget() {
    for newline in [
        "\n", "\r\n", "\r", "\u{b}", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}",
    ] {
        assert!(validate_bytes(newline.repeat(MAX_TEXT_LINES - 1).as_bytes()).is_ok());
        assert!(validate_bytes(newline.repeat(MAX_TEXT_LINES).as_bytes()).is_err());
    }
}

#[cfg(windows)]
#[test]
fn new_windows_names_refuse_ambiguous_and_device_spellings() {
    for name in [
        "NUL",
        "COM1.txt",
        "LPT².log",
        "file:stream",
        "trailing.",
        "trailing ",
        "a?b",
        "a|b",
        "a\nb",
    ] {
        assert!(invalid_new_name(std::ffi::OsStr::new(name)), "{name:?}");
    }
    for name in ["report α日.txt", "COM10.txt", "a-b_2.md"] {
        assert!(!invalid_new_name(std::ffi::OsStr::new(name)), "{name:?}");
    }
}

/// Saves against a real folder: what is on disk afterwards is the claim.
#[cfg(windows)]
mod on_disk {
    use super::*;

    fn ok<T>(result: DirectoryResult<T>) -> T {
        result.unwrap_or_else(|error| panic!("{}: {}", error.code, error.message))
    }
    fn attached(folder: &Path) -> DirectoryRoot {
        let (path, identity) = ok(NativeDirectoryFs.identify(&DirectoryPath::from_path(folder)));
        DirectoryRoot {
            id: DirectoryRootId::new(),
            workspace: WorkspaceId::new(),
            path,
            identity,
            position: 0,
            blocked_by: None,
            mcp_access: Default::default(),
        }
    }
    /// The save's own files still in `folder`.
    fn left_behind(folder: &Path) -> Vec<String> {
        fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".koru-"))
            .collect()
    }
    fn stream(file: &Path, name: &str) -> PathBuf {
        let mut path = file.as_os_str().to_owned();
        path.push(":");
        path.push(name);
        PathBuf::from(path)
    }
    fn notes(folder: &Path) -> (DirectoryRoot, PathBuf, DirectoryPath, String) {
        let root = attached(folder);
        let file = folder.join("notes.md");
        fs::write(&file, b"before").unwrap();
        let relative = DirectoryPath::from_path(Path::new("notes.md"));
        let fingerprint = ok(NativeDirectoryFs.read_file(&root, &relative)).fingerprint;
        (root, file, relative, fingerprint)
    }

    #[test]
    fn a_save_that_worked_leaves_nothing_beside_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let (root, file, relative, fingerprint) = notes(folder.path());
        let saved = ok(save(&root, &relative, &fingerprint, b"after"));
        assert!(saved.recovery_paths.is_empty());
        assert_eq!(fs::read(&file).unwrap(), b"after");
        assert_eq!(left_behind(folder.path()), Vec::<String>::new());
    }

    #[test]
    fn a_files_alternate_stream_is_carried_over_and_nothing_is_left() {
        let folder = tempfile::tempdir().unwrap();
        let (root, file, relative, _) = notes(folder.path());
        fs::write(stream(&file, "origin"), b"kept").unwrap();
        let fingerprint = ok(NativeDirectoryFs.read_file(&root, &relative)).fingerprint;
        let saved = ok(save(&root, &relative, &fingerprint, b"after"));
        assert!(saved.recovery_paths.is_empty());
        assert_eq!(fs::read(&file).unwrap(), b"after");
        assert_eq!(fs::read(stream(&file, "origin")).unwrap(), b"kept");
        assert_eq!(left_behind(folder.path()), Vec::<String>::new());
    }

    #[test]
    fn a_stream_written_during_the_save_keeps_the_previous_version() {
        let folder = tempfile::tempdir().unwrap();
        let (root, file, relative, fingerprint) = notes(folder.path());
        // The stage has copied the file's streams by now; this one arrives
        // on the original after that, so the new file never gets it.
        let saved = ok(save_observed(
            &root,
            &relative,
            &fingerprint,
            b"after",
            |point| {
                if point == SavePoint::Staged {
                    fs::write(stream(&file, "late"), b"late").unwrap();
                }
                Ok(())
            },
        ));
        assert_eq!(fs::read(&file).unwrap(), b"after");
        assert_eq!(saved.recovery_paths.len(), 1);
        let kept = saved.recovery_paths[0].to_path_buf().unwrap();
        assert_eq!(fs::read(&kept).unwrap(), b"before");
        assert_eq!(fs::read(stream(&kept, "late")).unwrap(), b"late");
    }
}
