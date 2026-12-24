// SPDX-License-Identifier: MPL-2.0

//! Opt-in physical filesystem probe. The argument must be a fresh fixture
//! directory; it is created, never reused or removed. Not run by cargo test.

#[path = "../src/composition/directory_fs.rs"]
mod directory_fs;

use koru_api_gateway_core::directory_roots::DirectoryFs;
use koru_api_wire::directory_roots::*;
use std::{fs, path::Path, time::Instant};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let first = args.next().expect("pass a fresh fixture directory");
    if first == "--inspect-existing" {
        inspect_links(Path::new(
            &args.next().expect("pass the isolated fixture directory"),
        ));
        return;
    }
    let path = first;
    let path = Path::new(&path);
    assert!(path.is_absolute(), "fixture directory must be absolute");
    assert!(!path.exists(), "refusing an existing fixture directory");
    fs::create_dir(path).unwrap();
    fs::write(
        path.join("notes.txt"),
        b"\xef\xbb\xbfhello\r\nworld\nlast\r",
    )
    .unwrap();
    fs::write(path.join(".env"), "not visible").unwrap();
    fs::write(path.join(".gitignore"), "ignored/\n*.log\n").unwrap();
    fs::create_dir(path.join("ignored")).unwrap();
    fs::write(path.join("ignored/secret.txt"), "not visible").unwrap();
    fs::write(path.join("build.log"), "not visible").unwrap();
    fs::create_dir(path.join("sub")).unwrap();
    fs::write(path.join("sub/.gitignore"), "!keep.log\n").unwrap();
    fs::write(path.join("sub/keep.log"), "included by local exception").unwrap();
    fs::write(path.join("sub/drop.log"), "not visible").unwrap();
    let port = directory_fs::NativeDirectoryFs;
    let (canonical, identity) = port.identify(&DirectoryPath::from_path(path)).unwrap();
    let root = DirectoryRoot {
        id: DirectoryRootId::new(),
        workspace: WorkspaceId::new(),
        path: canonical,
        identity,
        position: 0,
        blocked_by: None,
        mcp_access: Default::default(),
    };
    let relative = |value: &str| DirectoryPath::from_path(Path::new(value));
    let listing = port.entries(&root, &relative("")).unwrap();
    assert_eq!(
        listing
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["sub", "notes.txt"]
    );
    assert!(
        listing
            .entries
            .iter()
            .all(|entry| entry.modified_ms.is_some_and(|ms| ms > 0)),
        "each entry says when it last changed"
    );
    let listing = port.entries(&root, &relative("sub")).unwrap();
    assert_eq!(
        listing
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["keep.log"]
    );
    assert!(port.entries(&root, &relative("ignored")).is_err());
    assert!(port.read_file(&root, &relative(".env")).is_err());
    assert!(port.read_file(&root, &relative("../escape")).is_err());
    let opened = port.read_file(&root, &relative("notes.txt")).unwrap();
    assert_eq!(opened.bytes, fs::read(path.join("notes.txt")).unwrap());
    // Preserve the old file, replace it with identical bytes and restore its
    // mtime. A byte-only fingerprint would miss this external replacement.
    let notes = path.join("notes.txt");
    let original = path.join("notes.original.txt");
    assert!(!original.exists());
    let modified = fs::metadata(&notes).unwrap().modified().unwrap();
    fs::rename(&notes, &original).unwrap();
    fs::write(&notes, &opened.bytes).unwrap();
    fs::File::options()
        .write(true)
        .open(&notes)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    let replacement = port.read_file(&root, &relative("notes.txt")).unwrap();
    assert_eq!(replacement.bytes, opened.bytes);
    assert_ne!(replacement.fingerprint, opened.fingerprint);
    assert_eq!(fs::read(original).unwrap(), opened.bytes);
    let state = DirectoryRootState {
        root: root.clone(),
        status: DirectoryRootStatus::Active,
    };
    let found = port
        .resolve(&DirectoryPath::from_path(&path.join("sub")), &[state])
        .unwrap();
    assert_eq!(found.binding.unwrap().root.id, root.id);
    assert_eq!(found.relative, relative("sub"));
    // One line of text up to the limit reads; a byte past it does not.
    fs::write(path.join("oversize.txt"), vec![b'x'; MAX_TEXT_BYTES]).unwrap();
    assert!(port.read_file(&root, &relative("oversize.txt")).is_ok());
    for size in [MAX_TEXT_BYTES + 1, 2 * 1024 * 1024, 8 * 1024 * 1024] {
        fs::write(path.join("oversize.txt"), vec![b'x'; size]).unwrap();
        assert_eq!(
            port.read_file(&root, &relative("oversize.txt"))
                .unwrap_err()
                .code,
            "unsupported_file"
        );
    }
    fs::create_dir(path.join("many")).unwrap();
    for count in 0..10_000 {
        fs::write(path.join(format!("many/{count}.txt")), b"x").unwrap();
        if count == 999 || count == 9_999 {
            let started = Instant::now();
            let listing = port.entries(&root, &relative("many")).unwrap();
            assert_eq!(listing.entries.len(), count + 1);
            println!(
                "entries={} listing_ms={}",
                listing.entries.len(),
                started.elapsed().as_millis()
            );
        }
    }
    println!(
        "PASS: bounded reads, exact bytes, same-byte replacement identity, root lookup, traversal refusal, dotfiles and nested .gitignore. Fixture retained at {}",
        path.display()
    );
}

fn inspect_links(path: &Path) {
    assert!(path.is_absolute());
    let port = directory_fs::NativeDirectoryFs;
    let (canonical, identity) = port.identify(&DirectoryPath::from_path(path)).unwrap();
    let root = DirectoryRoot {
        id: DirectoryRootId::new(),
        workspace: WorkspaceId::new(),
        path: canonical,
        identity,
        position: 0,
        blocked_by: None,
        mcp_access: Default::default(),
    };
    let relative = |value: &str| DirectoryPath::from_path(Path::new(value));
    let listing = port.entries(&root, &relative("")).unwrap();
    let linked = listing
        .entries
        .iter()
        .find(|entry| entry.name == "linked-folder")
        .expect("harness creates linked-folder junction");
    assert_eq!(linked.kind, DirectoryEntryKind::Link);
    assert!(port.entries(&root, &relative("linked-folder")).is_err());
    assert!(
        port.read_file(&root, &relative("linked-folder/sentinel.txt"))
            .is_err()
    );
    assert!(
        port.external_path(&root, &relative("linked-folder"))
            .is_ok()
    );
    let alias = path.parent().unwrap().join("root-alias");
    let (_, alias_identity) = port.identify(&DirectoryPath::from_path(&alias)).unwrap();
    assert_eq!(alias_identity, root.identity);
    let found = port
        .resolve(
            &DirectoryPath::from_path(&alias),
            &[DirectoryRootState {
                root: root.clone(),
                status: DirectoryRootStatus::Active,
            }],
        )
        .unwrap();
    assert_eq!(found.binding.unwrap().root.id, root.id);
    #[cfg(windows)]
    {
        assert!(
            port.read_file(&root, &relative("notes.txt:hidden"))
                .is_err()
        );
        assert!(port.external_path(&root, &relative("NUL.txt")).is_err());
    }
    println!(
        "PASS: junction is a link item; no enumeration or text read through it; explicit external path allowed; root alias has the same identity; ADS/device spellings refused"
    );
}
