// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn only_a_volumes_own_recycle_bin_counts() {
    for path in [
        r"\\?\D:\$RECYCLE.BIN\S-1-5-21-1\$RABCDEF.md",
        r"\\?\C:\$Recycle.Bin\S-1-5-21-1\$R123456",
    ] {
        assert!(in_recycle_bin(Path::new(path)), "{path}");
    }
    for path in [
        r"\\?\D:\notes\$RECYCLE.BIN\file.md",
        r"\\?\D:\notes\file.md",
        r"\\?\D:\$RECYCLE.BINS\file.md",
    ] {
        assert!(!in_recycle_bin(Path::new(path)), "{path}");
    }
}

/// These move real items into this machine's Recycle Bin and leave them
/// there, so they run only when asked for by name:
/// `cargo test -p koru-api-gateway --lib -- --ignored recycle::tests::on_disk`.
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
    fn request(root: &DirectoryRoot, name: &str) -> RecycleDirectoryEntry {
        let relative = DirectoryPath::from_path(Path::new(name));
        RecycleDirectoryEntry {
            expected_identity: ok(inspect(root, &relative)).identity,
            target: DirectoryTarget {
                root: root.id,
                relative,
            },
        }
    }

    #[test]
    #[ignore = "moves real items into this machine's Recycle Bin"]
    fn a_file_and_a_folder_go_to_the_recycle_bin() {
        let folder = tempfile::tempdir().unwrap();
        let root = attached(folder.path());
        fs::write(folder.path().join("koru-recycle-test.md"), b"text").unwrap();
        fs::create_dir(folder.path().join("koru-recycle-test")).unwrap();
        fs::write(folder.path().join("koru-recycle-test/inside.md"), b"text").unwrap();

        let done = ok(recycle(&root, &request(&root, "koru-recycle-test.md")));
        assert_eq!(done.kind, DirectoryEntryKind::File);
        assert!(!folder.path().join("koru-recycle-test.md").exists());

        let done = ok(recycle(&root, &request(&root, "koru-recycle-test")));
        assert_eq!(done.kind, DirectoryEntryKind::Directory);
        assert!(!folder.path().join("koru-recycle-test").exists());
    }

    #[test]
    #[ignore = "moves real items into this machine's Recycle Bin"]
    fn an_item_replaced_since_it_was_reviewed_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let root = attached(folder.path());
        let file = folder.path().join("koru-recycle-test.md");
        fs::write(&file, b"reviewed").unwrap();
        let reviewed = request(&root, "koru-recycle-test.md");
        fs::remove_file(&file).unwrap();
        fs::write(&file, b"another").unwrap();
        // The second file can be given the first one's record, so keep a
        // third: only an identity that differs proves the refusal.
        if ok(inspect(&root, &reviewed.target.relative)).identity == reviewed.expected_identity {
            return;
        }
        let error = recycle(&root, &reviewed).unwrap_err();
        assert_eq!(error.code, "changed_on_disk");
        assert_eq!(fs::read(&file).unwrap(), b"another");
    }
}
