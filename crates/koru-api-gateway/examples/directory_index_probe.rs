// SPDX-License-Identifier: MPL-2.0

//! Opt-in Windows background-read probe. Creates fresh retained fixtures only
//! below this checkout's target directory; never run by cargo test.

#[cfg(windows)]
#[path = "../src/composition/directory_fs.rs"]
mod directory_fs;

#[cfg(windows)]
fn main() {
    use koru_api_gateway_core::directory_roots::DirectoryFs;
    use koru_api_wire::directory_roots::*;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt, symlink_dir, symlink_file};
    use std::{
        fs,
        path::Path,
        time::{Instant, SystemTime, UNIX_EPOCH},
    };

    assert_eq!(
        std::env::args().skip(1).collect::<Vec<_>>(),
        ["--isolated-fixture"]
    );
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let target = fs::canonicalize(target).unwrap();
    let plain = |path: &Path| {
        let metadata = fs::symlink_metadata(path).unwrap();
        assert!(
            metadata.is_dir() && metadata.file_attributes() & 0x400 == 0,
            "fixture parent must be an ordinary directory: {}",
            path.display()
        );
    };
    for ancestor in target.ancestors() {
        plain(ancestor);
    }
    let base = target.join("directory-index-probes");
    match fs::create_dir(&base) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => plain(&base),
        Err(error) => panic!("create fixture base: {error}"),
    }
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let fixture = base.join(format!("{nonce}-{}", std::process::id()));
    fs::create_dir(&fixture).unwrap();
    println!("retained_fixture={}", fixture.display());
    let root_path = fixture.join("root");
    fs::create_dir(&root_path).unwrap();
    let port = directory_fs::NativeDirectoryFs;
    let (canonical, identity) = port
        .identify(&DirectoryPath::from_path(&root_path))
        .unwrap();
    let root = DirectoryRoot {
        id: DirectoryRootId::new(),
        workspace: WorkspaceId::new(),
        path: canonical,
        identity,
        position: 0,
        blocked_by: None,
        mcp_access: Default::default(),
    };
    let relative = |path: &str| DirectoryPath::from_path(Path::new(path));
    fs::create_dir(root_path.join("ActualParent")).unwrap();
    fs::create_dir(root_path.join("ActualParent/NestedCase")).unwrap();
    fs::write(
        root_path.join("ActualParent/NestedCase/Visible.txt"),
        b"visible",
    )
    .unwrap();
    {
        use std::os::windows::ffi::OsStringExt;
        let raw_name = std::ffi::OsString::from_wide(&[0x61, 0xd800, 0x62]);
        fs::write(
            root_path.join("ActualParent/NestedCase").join(&raw_name),
            b"raw",
        )
        .unwrap();
        let canonical = port
            .entries(&root, &relative("ActualParent/NestedCase"))
            .unwrap();
        let alias = port
            .entries(&root, &relative("actualparent/nestedcase"))
            .unwrap();
        let paths = |listing: DirectoryListing| {
            listing
                .entries
                .into_iter()
                .map(|entry| entry.relative)
                .collect::<Vec<_>>()
        };
        assert_eq!(paths(canonical), paths(alias.clone()));
        assert!(alias.entries.iter().any(|entry| entry.relative
            == DirectoryPath::from_path(
                &Path::new("ActualParent").join("NestedCase").join(&raw_name)
            )));
        assert!(alias.entries.iter().any(|entry| {
            entry.relative
                == DirectoryPath::from_path(
                    &Path::new("ActualParent")
                        .join("NestedCase")
                        .join("Visible.txt"),
                )
        }));
    }
    assert_eq!(
        port.entries(&root, &relative("ActualParent/NestedCase/Visible.txt"))
            .unwrap_err()
            .code,
        "directory_unavailable"
    );
    fs::create_dir(root_path.join("BlockedCase")).unwrap();
    fs::write(root_path.join("BlockedCase/Child.txt"), b"excluded child").unwrap();
    fs::write(root_path.join("SecretCase.txt"), b"excluded file").unwrap();
    let secret = port.read_file(&root, &relative("SecretCase.txt")).unwrap();
    let child = port
        .read_file(&root, &relative("BlockedCase/Child.txt"))
        .unwrap();
    fs::write(
        root_path.join(".gitignore"),
        b"BlockedCase/\nSecretCase.txt\n",
    )
    .unwrap();
    assert_eq!(
        port.entries(&root, &relative("blockedcase"))
            .unwrap_err()
            .code,
        "not_found"
    );
    println!("canonical_listing_aliases=passed canonical_ignore=passed file_parent_refused=passed");
    for (name, fingerprint, save_error) in [
        ("secretcase.TXT", secret.fingerprint, "changed_on_disk"),
        ("blockedcase/child.TXT", child.fingerprint, "not_found"),
    ] {
        let aliased = relative(name);
        assert_eq!(
            port.read_file(&root, &aliased).unwrap_err().code,
            "not_found"
        );
        assert_eq!(
            port.check_file(&root, &aliased).unwrap_err().code,
            "not_found"
        );
        assert_eq!(
            port.read_index_text(&root, &aliased).unwrap_err().code,
            "not_found"
        );
        assert_eq!(
            port.index_revision(&root, &aliased).unwrap_err().code,
            "not_found"
        );
        assert_eq!(
            port.save_file(
                &root,
                &SaveDirectoryFile {
                    target: DirectoryTarget {
                        root: root.id,
                        relative: aliased
                    },
                    expected_fingerprint: fingerprint,
                    bytes: b"must not be written".to_vec(),
                }
            )
            .unwrap_err()
            .code,
            save_error
        );
    }
    assert_eq!(
        fs::read(root_path.join("SecretCase.txt")).unwrap(),
        b"excluded file"
    );
    assert_eq!(
        fs::read(root_path.join("BlockedCase/Child.txt")).unwrap(),
        b"excluded child"
    );
    let included = relative("actualparent/nestedcase/visible.TXT");
    assert_eq!(port.read_file(&root, &included).unwrap().bytes, b"visible");
    assert_eq!(port.check_file(&root, &included).unwrap().bytes, b"visible");
    assert_eq!(
        port.read_index_text(&root, &included)
            .unwrap()
            .unwrap()
            .bytes,
        b"visible"
    );
    println!("direct_alias_inclusion_read_check_index_save=passed included_alias_reads=passed");
    let budget = directory_fs::indexing::MAX_INDEX_BYTES as usize;
    let mut rows = Vec::new();
    for (name, size, expected) in [
        ("two-mib", 2 * 1024 * 1024, true),
        ("five-mib", budget, true),
        ("over-five-mib", budget + 1, false),
    ] {
        let mut bytes = vec![b'a'; size];
        bytes[..3].copy_from_slice(b"\xef\xbb\xbf");
        fs::write(root_path.join(name), &bytes).unwrap();
        let mut samples = Vec::new();
        for _ in 0..10 {
            let start = Instant::now();
            let result = port.read_index_text(&root, &relative(name)).unwrap();
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(result.is_some(), expected);
            if let Some(result) = result {
                assert_eq!(result.bytes, bytes);
            }
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "{name} bytes={size} median_ms={:.3} max_ms={:.3}",
            samples[5], samples[9]
        );
        rows.push(serde_json::json!({"name":name,"bytes":size,"median_ms":samples[5],"max_ms":samples[9]}));
    }
    fs::write(
        root_path.join("extensionless日"),
        "\u{feff}日本語 e\u{301}\r\nالعربية\r",
    )
    .unwrap();
    let raw = port
        .read_index_text(&root, &relative("extensionless日"))
        .unwrap()
        .unwrap();
    assert_eq!(
        raw.bytes,
        fs::read(root_path.join("extensionless日")).unwrap()
    );
    assert_eq!(
        raw.revision,
        port.index_revision(&root, &relative("extensionless日"))
            .unwrap()
    );
    assert_eq!(
        raw.bytes,
        port.read_file(&root, &relative("extensionless日"))
            .unwrap()
            .bytes
    );
    fs::write(root_path.join("many-lines"), vec![b'\n'; 2500]).unwrap();
    assert!(
        port.read_index_text(&root, &relative("many-lines"))
            .unwrap()
            .is_some()
    );
    assert!(port.read_file(&root, &relative("many-lines")).is_err());
    for (name, bytes) in [
        ("binary", &b"text\0binary"[..]),
        ("invalid-utf8", &[0xff, 0xfe][..]),
    ] {
        fs::write(root_path.join(name), bytes).unwrap();
        assert!(
            port.read_index_text(&root, &relative(name))
                .unwrap()
                .is_none()
        );
        assert!(
            port.entries(&root, &relative(""))
                .unwrap()
                .entries
                .iter()
                .any(|entry| entry.name == name)
        );
    }
    fs::write(root_path.join(".env"), "secret").unwrap();
    assert_eq!(
        port.read_index_text(&root, &relative(".env"))
            .unwrap_err()
            .code,
        "not_found"
    );
    assert_eq!(
        port.read_index_text(&root, &relative("absent"))
            .unwrap_err()
            .code,
        "not_found"
    );
    assert!(port.read_index_text(&root, &relative("../escape")).is_err());
    fs::create_dir(root_path.join("nested")).unwrap();
    fs::write(root_path.join("nested/changed"), "was included").unwrap();
    let ignore_changed =
        directory_fs::indexing::read_observed(&root, &relative("nested/changed"), || {
            fs::write(root_path.join("nested/.gitignore"), "changed\n").unwrap();
            Ok(())
        })
        .unwrap_err();
    assert_eq!(ignore_changed.code, "not_found");
    fs::write(root_path.join("metadata"), "unchanged bytes").unwrap();
    let metadata_changed =
        directory_fs::indexing::read_observed(&root, &relative("metadata"), || {
            let file = fs::OpenOptions::new()
                .access_mode(0x100)
                .share_mode(7)
                .open(root_path.join("metadata"))
                .unwrap(); // FILE_WRITE_ATTRIBUTES only.
            file.set_times(
                fs::FileTimes::new().set_modified(UNIX_EPOCH + std::time::Duration::from_secs(2)),
            )
            .unwrap();
            Ok(())
        })
        .unwrap_err();
    assert_eq!(metadata_changed.code, "changed_on_disk");
    fs::write(root_path.join("locked"), "kept").unwrap();
    directory_fs::indexing::read_observed(&root, &relative("locked"), || {
        assert!(fs::rename(root_path.join("locked"), root_path.join("moved")).is_err());
        assert!(fs::write(root_path.join("locked"), "overwrite").is_err());
        Ok(())
    })
    .unwrap()
    .unwrap();
    assert_eq!(fs::read(root_path.join("locked")).unwrap(), b"kept");
    let external = fixture.join("outside");
    fs::create_dir(&external).unwrap();
    fs::write(external.join("data"), "not indexed").unwrap();
    let mut links_verified = 0;
    for (link, result) in [
        (
            "file-link",
            symlink_file(external.join("data"), root_path.join("file-link")),
        ),
        (
            "dir-link",
            symlink_dir(&external, root_path.join("dir-link")),
        ),
    ] {
        match result {
            Ok(()) => {
                let target = if link == "dir-link" {
                    "dir-link/data"
                } else {
                    link
                };
                assert_eq!(
                    port.read_index_text(&root, &relative(target))
                        .unwrap_err()
                        .code,
                    "unsupported_file"
                );
                assert_eq!(
                    port.external_path(&root, &relative(link)).unwrap(),
                    DirectoryPath::from_path(&root_path.canonicalize().unwrap().join(link))
                );
                links_verified += 1;
            }
            Err(error) => println!("pending_{link}={error}"),
        }
    }
    let evidence = serde_json::json!({
        "scope":"Windows native background content reads, not index throughput",
        "timings":rows,"symlink_cases_verified":links_verified,
        "checks":["raw UTF-8/BOM","extensionless Unicode","no editor line limit","binary name-only",
            "dotfile exclusion","missing explicit error","escape refusal","ignore change before publication",
            "metadata change before publication","deny write/delete while reading",
            "canonical listing aliases and raw UTF-16","canonical ignored file/ancestor aliases refused for read/check/index/save",
            "included aliases remain readable","file-as-directory refusal","final links retain Open-in-app path"],
        "provider_no_hydration":"pending real-provider human proof; no provider configuration changed"
    });
    fs::write(
        fixture.join("evidence.json"),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    )
    .unwrap();
    println!("PASS; real cloud-provider behavior remains pending");
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Windows-only native background indexing probe");
}
