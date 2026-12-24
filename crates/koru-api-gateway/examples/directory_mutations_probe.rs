// SPDX-License-Identifier: MPL-2.0

//! Opt-in physical create/rename probe. Never a cargo test: every filesystem
//! operation uses freshly minted retained fixtures. No recycling or deletion.

#[path = "../src/composition/directory_fs.rs"]
mod directory_fs;

use directory_fs::{
    NativeDirectoryFs,
    mutations::{self, MutationPoint},
};
use koru_api_gateway_core::directory_roots::{DirectoryError, DirectoryFs, DirectoryResult};
use koru_api_wire::directory_roots::*;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const ORIGINAL: &[u8] = b"owned original bytes\r\n";
const OTHER: &[u8] = b"owned collision bytes\n";

fn ok<T>(result: DirectoryResult<T>) -> T {
    result.unwrap_or_else(|e| panic!("{}: {}", e.code, e.message))
}
fn refused<T>(result: DirectoryResult<T>, codes: &[&str]) -> DirectoryError {
    match result {
        Ok(_) => panic!("expected refusal {codes:?}"),
        Err(e) => {
            assert!(
                codes.contains(&e.code),
                "unexpected {}: {}",
                e.code,
                e.message
            );
            e
        }
    }
}
fn write_new(path: &Path, bytes: &[u8]) -> Result {
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}
fn target(root: &DirectoryRoot, path: impl AsRef<Path>) -> DirectoryTarget {
    DirectoryTarget {
        root: root.id,
        relative: DirectoryPath::from_path(path.as_ref()),
    }
}
fn binding(path: &Path) -> DirectoryRoot {
    let (path, identity) = ok(NativeDirectoryFs.identify(&DirectoryPath::from_path(path)));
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
fn create(root: &DirectoryRoot, name: &str, kind: DirectoryCreateKind) -> CreateDirectoryEntry {
    CreateDirectoryEntry {
        target: target(root, name),
        kind,
    }
}
fn rename(root: &DirectoryRoot, source: &str, destination: &str) -> RenameDirectoryEntry {
    let source = target(root, source);
    let identity = ok(NativeDirectoryFs.inspect_entry(root, &source.relative)).identity;
    RenameDirectoryEntry {
        source,
        destination: target(root, destination),
        expected_identity: identity,
    }
}
fn injected() -> DirectoryError {
    DirectoryError::new(
        "fixture_interruption",
        "Injected owned-fixture interruption",
    )
}
fn passed(label: &str) {
    println!("PASS {label}");
}

fn fixture_base() -> Result<PathBuf> {
    // Works both from target/directory-mutations-prep and crates/koru-api-gateway.
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    if !checkout
        .join("crates/koru-api-gateway/src/composition/directory_fs.rs")
        .is_file()
    {
        return Err("unexpected checkout".into());
    }
    let base = checkout.join("target/directory-mutations-probes");
    fs::create_dir_all(&base)?;
    let canonical = base.canonicalize()?;
    if !canonical.starts_with(checkout.canonicalize()?) {
        return Err("fixture base escaped checkout".into());
    }
    Ok(canonical)
}

fn child(case: &str, path: &Path) -> Result {
    let base = fixture_base()?;
    let path = path.canonicalize()?;
    if !path.starts_with(&base)
        || path == base
        || fs::read(path.join("owned-fixture"))? != b"directory-mutations-probe"
    {
        return Err("not an owned child fixture".into());
    }
    let root = binding(&path);
    match case {
        "created" => {
            ok(mutations::create_observed(
                &root,
                &create(&root, "created.txt", DirectoryCreateKind::File),
                |point| {
                    if point == MutationPoint::Created {
                        std::process::exit(73);
                    }
                    Ok(())
                },
            ));
        }
        "renamed" => {
            write_new(&path.join("original.txt"), ORIGINAL)?;
            let request = rename(&root, "original.txt", "renamed.txt");
            ok(mutations::rename_observed(&root, &request, |point| {
                if point == MutationPoint::Renamed {
                    std::process::exit(73);
                }
                Ok(())
            }));
        }
        _ => return Err("unknown child checkpoint".into()),
    }
    Err("child did not reach its checkpoint".into())
}

#[cfg(windows)]
fn probe(run: &Path) -> Result {
    let working = run.join("working");
    fs::create_dir(&working)?;
    let root = binding(&working);
    write_new(&working.join(".gitignore"), b"ignored.txt\n*.private\n")?;
    let outside = run.join("outside-owned.txt");
    write_new(&outside, b"outside sentinel")?;

    let unicode = "日本語 α empty.txt";
    let made =
        ok(NativeDirectoryFs
            .create_entry(&root, &create(&root, unicode, DirectoryCreateKind::File)));
    assert_eq!(made.entry.kind, DirectoryEntryKind::File);
    assert_eq!(fs::read(working.join(unicode))?, b"");
    let inspected = ok(NativeDirectoryFs.inspect_entry(&root, &target(&root, unicode).relative));
    assert_eq!(made.identity, inspected.identity);
    passed("empty Unicode file creation and held identity inspection");

    {
        use std::os::windows::ffi::OsStringExt;
        let name = PathBuf::from(std::ffi::OsString::from_wide(&[0x61, 0xd800, 0x62]));
        let destination = PathBuf::from(std::ffi::OsString::from_wide(&[0x63, 0xd800, 0x64]));
        let created = ok(NativeDirectoryFs.create_entry(
            &root,
            &CreateDirectoryEntry {
                target: target(&root, &name),
                kind: DirectoryCreateKind::File,
            },
        ));
        assert_eq!(created.entry.relative, DirectoryPath::from_path(&name));
        let renamed = ok(NativeDirectoryFs.rename_entry(
            &root,
            &RenameDirectoryEntry {
                source: target(&root, &name),
                destination: target(&root, &destination),
                expected_identity: created.identity,
            },
        ));
        assert_eq!(renamed.source.relative, DirectoryPath::from_path(&name));
        assert_eq!(
            renamed.entry.entry.relative,
            DirectoryPath::from_path(&destination)
        );
        assert_eq!(fs::read(working.join(&destination))?, b"");
        passed("non-Unicode UTF-16 create/rename receipts preserve the exact native path");
    }

    write_new(&working.join("occupied.txt"), OTHER)?;
    refused(
        NativeDirectoryFs.create_entry(
            &root,
            &create(&root, "occupied.txt", DirectoryCreateKind::File),
        ),
        &["already_exists"],
    );
    refused(
        NativeDirectoryFs.create_entry(
            &root,
            &create(&root, "occupied.txt", DirectoryCreateKind::Directory),
        ),
        &["already_exists"],
    );
    assert_eq!(fs::read(working.join("occupied.txt"))?, OTHER);
    passed("file/folder creation collisions preserve existing bytes");

    for kind in [DirectoryCreateKind::File, DirectoryCreateKind::Directory] {
        refused(
            NativeDirectoryFs.create_entry(&root, &create(&root, "occupied.txt/not-a-child", kind)),
            &["directory_unavailable"],
        );
    }
    assert!(!working.join("not-a-child").exists());
    assert_eq!(fs::read(working.join("occupied.txt"))?, OTHER);
    passed("regular-file parent is refused without selecting its ancestor directory");

    for name in [
        "",
        "../escape.txt",
        ".hidden",
        "ignored.txt",
        "new.private",
        "CON",
        "aux.txt",
        "file:stream",
        "trailing.",
        "trailing ",
        "star*.txt",
    ] {
        refused(
            NativeDirectoryFs.create_entry(&root, &create(&root, name, DirectoryCreateKind::File)),
            &["invalid_request", "not_found"],
        );
    }
    assert!(!run.join("escape.txt").exists());
    passed("root-self, traversal, ignored/dot and Windows reserved names refused");

    fs::create_dir(working.join("ActualParent"))?;
    write_new(&working.join("ActualParent/ActualSource.txt"), ORIGINAL)?;
    let alias_request = rename(
        &root,
        "actualparent/actualsource.TXT",
        "actualparent/NewName.txt",
    );
    let alias_result = ok(NativeDirectoryFs.rename_entry(&root, &alias_request));
    assert_eq!(
        alias_result.source,
        target(&root, Path::new("ActualParent").join("ActualSource.txt"))
    );
    assert_eq!(
        alias_result.entry.entry.relative,
        target(&root, Path::new("ActualParent").join("NewName.txt")).relative
    );
    assert_eq!(alias_result.entry.identity, alias_request.expected_identity);
    assert_eq!(
        fs::read(working.join("ActualParent/NewName.txt"))?,
        ORIGINAL
    );
    let case_only = rename(
        &root,
        "ActualParent/NewName.txt",
        "ActualParent/newname.txt",
    );
    refused(
        NativeDirectoryFs.rename_entry(&root, &case_only),
        &["already_exists"],
    );
    assert_eq!(
        fs::read(working.join("ActualParent/NewName.txt"))?,
        ORIGINAL
    );
    passed(
        "canonical held-handle receipts normalize parent/source aliases; case-only rename refuses collision",
    );

    ok(NativeDirectoryFs.create_entry(
        &root,
        &create(&root, "folder", DirectoryCreateKind::Directory),
    ));
    write_new(&working.join("folder/child.txt"), ORIGINAL)?;
    write_new(&working.join("folder/.hidden"), OTHER)?;
    write_new(
        &working.join("folder/secret.private"),
        b"excluded descendant",
    )?;
    let request = rename(&root, "folder", "renamed 日本語");
    let before = request.expected_identity.clone();
    let result = ok(NativeDirectoryFs.rename_entry(&root, &request));
    assert_eq!(result.entry.identity, before);
    assert_eq!(result.source, request.source);
    assert_eq!(result.entry.entry.relative, request.destination.relative);
    assert!(!working.join("folder").exists());
    assert_eq!(
        fs::read(working.join("renamed 日本語/child.txt"))?,
        ORIGINAL
    );
    assert_eq!(fs::read(working.join("renamed 日本語/.hidden"))?, OTHER);
    assert_eq!(
        fs::read(working.join("renamed 日本語/secret.private"))?,
        b"excluded descendant"
    );
    passed("directory rename retains identity and all children including excluded entries");

    write_new(&working.join("source.txt"), ORIGINAL)?;
    let request = rename(&root, "source.txt", "occupied.txt");
    refused(
        NativeDirectoryFs.rename_entry(&root, &request),
        &["already_exists"],
    );
    assert_eq!(fs::read(working.join("source.txt"))?, ORIGINAL);
    let mut wrong = rename(&root, "source.txt", "wrong-id.txt");
    wrong.expected_identity = "not-the-reviewed-object".into();
    refused(
        NativeDirectoryFs.rename_entry(&root, &wrong),
        &["changed_on_disk"],
    );
    let mut cross = rename(&root, "source.txt", "elsewhere.txt");
    cross.destination.root = DirectoryRootId::new();
    refused(
        NativeDirectoryFs.rename_entry(&root, &cross),
        &["invalid_request"],
    );
    let mut other_parent = rename(&root, "source.txt", "renamed 日本語/moved.txt");
    refused(
        NativeDirectoryFs.rename_entry(&root, &other_parent),
        &["invalid_request"],
    );
    other_parent.source = target(&root, "");
    refused(
        NativeDirectoryFs.rename_entry(&root, &other_parent),
        &["invalid_request"],
    );
    for destination in [".hidden-rename", "ignored.txt", "CON", "target:stream"] {
        let request = rename(&root, "source.txt", destination);
        refused(
            NativeDirectoryFs.rename_entry(&root, &request),
            &["invalid_request"],
        );
    }
    assert_eq!(fs::read(working.join("source.txt"))?, ORIGINAL);
    assert_eq!(fs::read(working.join("occupied.txt"))?, OTHER);
    passed(
        "rename collision, wrong identity, cross-root/parent and excluded names refuse without moving source",
    );

    write_new(&working.join("replaced.txt"), ORIGINAL)?;
    let stale = rename(&root, "replaced.txt", "must-not-rename.txt");
    fs::rename(
        working.join("replaced.txt"),
        working.join("retained-old-object.txt"),
    )?;
    write_new(&working.join("replaced.txt"), OTHER)?;
    refused(
        NativeDirectoryFs.rename_entry(&root, &stale),
        &["changed_on_disk"],
    );
    assert_eq!(fs::read(working.join("replaced.txt"))?, OTHER);
    assert_eq!(fs::read(working.join("retained-old-object.txt"))?, ORIGINAL);
    passed("same-path replacement invalidates reviewed native identity");

    let guarded = rename(&root, "source.txt", "guarded-renamed.txt");
    ok(mutations::rename_observed(&root, &guarded, |point| {
        if point == MutationPoint::BeforeRename {
            assert!(
                fs::rename(&working, run.join("unexpected-moved-working")).is_err(),
                "ancestor was not pinned"
            );
            assert!(
                fs::rename(
                    working.join("source.txt"),
                    working.join("unexpected-moved-source.txt")
                )
                .is_err(),
                "source was not pinned"
            );
        }
        Ok(())
    }));
    assert_eq!(fs::read(working.join("guarded-renamed.txt"))?, ORIGINAL);
    passed("held ancestors and source prevent rename substitution during publication");

    write_new(&working.join("race-source.txt"), ORIGINAL)?;
    let collision = rename(&root, "race-source.txt", "raced-destination.txt");
    refused(
        mutations::rename_observed(&root, &collision, |point| {
            if point == MutationPoint::BeforeRename {
                write_new(&working.join("raced-destination.txt"), OTHER).unwrap();
            }
            Ok(())
        }),
        &["already_exists"],
    );
    assert_eq!(fs::read(working.join("race-source.txt"))?, ORIGINAL);
    assert_eq!(fs::read(working.join("raced-destination.txt"))?, OTHER);
    passed("last-gap rename collision preserves both objects");

    let directory_race = create(&root, "raced-folder", DirectoryCreateKind::Directory);
    refused(
        mutations::create_observed(&root, &directory_race, |point| {
            if point == MutationPoint::BeforeCreate {
                write_new(&working.join("raced-folder"), OTHER).unwrap();
            }
            Ok(())
        }),
        &["already_exists"],
    );
    assert_eq!(fs::read(working.join("raced-folder"))?, OTHER);
    passed("last-gap folder creation collision preserves existing object");

    // Inclusion rules must be read again after the final observation hook.
    write_new(&working.join("policy-source.txt"), ORIGINAL)?;
    let policy_rename = rename(&root, "policy-source.txt", "policy-destination.txt");
    refused(
        mutations::rename_observed(&root, &policy_rename, |point| {
            if point == MutationPoint::BeforeRename {
                fs::write(
                    working.join(".gitignore"),
                    b"ignored.txt\n*.private\npolicy-destination.txt\n",
                )
                .unwrap();
            }
            Ok(())
        }),
        &["invalid_request", "not_found"],
    );
    assert_eq!(fs::read(working.join("policy-source.txt"))?, ORIGINAL);
    assert!(!working.join("policy-destination.txt").exists());
    let policy_create = create(&root, "policy-folder", DirectoryCreateKind::Directory);
    refused(
        mutations::create_observed(&root, &policy_create, |point| {
            if point == MutationPoint::BeforeCreate {
                fs::write(
                    working.join(".gitignore"),
                    b"ignored.txt\n*.private\npolicy-destination.txt\npolicy-folder/\n",
                )
                .unwrap();
            }
            Ok(())
        }),
        &["invalid_request", "not_found"],
    );
    assert!(!working.join("policy-folder").exists());
    passed("changed ignore rules invalidate create/rename before publication");

    for (name, kind) in [
        ("ambiguous-file.txt", DirectoryCreateKind::File),
        ("ambiguous-folder", DirectoryCreateKind::Directory),
    ] {
        let request = create(&root, name, kind);
        refused(
            mutations::create_observed(&root, &request, |point| {
                if point == MutationPoint::Created {
                    if kind == DirectoryCreateKind::Directory {
                        write_new(&working.join(name).join("new-content.txt"), OTHER).unwrap();
                    }
                    return Err(injected());
                }
                Ok(())
            }),
            &["creation_unconfirmed"],
        );
        if kind == DirectoryCreateKind::File {
            assert_eq!(fs::read(working.join(name))?, b"");
        } else {
            assert_eq!(fs::read(working.join(name).join("new-content.txt"))?, OTHER);
        }
    }
    passed("ambiguous post-create failures preserve new file/folder content without cleanup");

    let replaced = create(&root, "post-create-replaced.txt", DirectoryCreateKind::File);
    refused(
        mutations::create_observed(&root, &replaced, |point| {
            if point == MutationPoint::Created {
                fs::rename(
                    working.join("post-create-replaced.txt"),
                    working.join("retained-empty-created.txt"),
                )
                .unwrap();
                write_new(&working.join("post-create-replaced.txt"), OTHER).unwrap();
            }
            Ok(())
        }),
        &["creation_unconfirmed"],
    );
    assert_eq!(fs::read(working.join("retained-empty-created.txt"))?, b"");
    assert_eq!(fs::read(working.join("post-create-replaced.txt"))?, OTHER);
    passed("post-create object replacement is reported without deleting either version");

    let post = rename(&root, "race-source.txt", "post-rename.txt");
    refused(
        mutations::rename_observed(&root, &post, |point| {
            if point == MutationPoint::Renamed {
                Err(injected())
            } else {
                Ok(())
            }
        }),
        &["rename_unconfirmed"],
    );
    assert!(!working.join("race-source.txt").exists());
    assert_eq!(fs::read(working.join("post-rename.txt"))?, ORIGINAL);
    passed("post-rename failure reports ambiguity while preserving renamed bytes");

    write_new(&working.join("readonly.txt"), ORIGINAL)?;
    let mut permissions = fs::metadata(working.join("readonly.txt"))?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(working.join("readonly.txt"), permissions)?;
    let request = rename(&root, "readonly.txt", "readonly-renamed.txt");
    match NativeDirectoryFs.rename_entry(&root, &request) {
        Ok(_) => {
            assert_eq!(fs::read(working.join("readonly-renamed.txt"))?, ORIGINAL);
            assert!(
                fs::metadata(working.join("readonly-renamed.txt"))?
                    .permissions()
                    .readonly()
            );
            println!("READONLY native rename succeeded and preserved the attribute");
        }
        Err(e) => {
            assert_eq!(fs::read(working.join("readonly.txt"))?, ORIGINAL);
            assert!(
                fs::metadata(working.join("readonly.txt"))?
                    .permissions()
                    .readonly()
            );
            println!("READONLY native rename refused safely: {}", e.code);
        }
    }
    passed("read-only source is preserved; no attribute weakening or forced retry");

    match std::os::windows::fs::symlink_file(&outside, working.join("linked.txt")) {
        Ok(()) => {
            let request = rename(&root, "linked.txt", "linked-renamed.txt");
            refused(
                NativeDirectoryFs.rename_entry(&root, &request),
                &["unsupported_file"],
            );
            let request = rename(&root, "post-rename.txt", "link-collision.txt");
            refused(
                mutations::rename_observed(&root, &request, |point| {
                    if point == MutationPoint::BeforeRename {
                        std::os::windows::fs::symlink_file(
                            &outside,
                            working.join("link-collision.txt"),
                        )
                        .unwrap();
                    }
                    Ok(())
                }),
                &["already_exists"],
            );
            assert_eq!(fs::read(&outside)?, b"outside sentinel");
            assert_eq!(fs::read(working.join("post-rename.txt"))?, ORIGINAL);
            passed(
                "source links refused and late destination link preserved without following its target",
            );
        }
        Err(e) => println!("SKIP native symlink cases: {e}"),
    }

    for case in ["created", "renamed"] {
        let path = run.join(format!("child-{case}"));
        fs::create_dir(&path)?;
        write_new(&path.join("owned-fixture"), b"directory-mutations-probe")?;
        let status = std::process::Command::new(std::env::current_exe()?)
            .arg("--crash")
            .arg(case)
            .arg(&path)
            .status()?;
        assert_eq!(status.code(), Some(73));
        if case == "created" {
            assert_eq!(fs::read(path.join("created.txt"))?, b"");
        } else {
            assert!(!path.join("original.txt").exists());
            assert_eq!(fs::read(path.join("renamed.txt"))?, ORIGINAL);
        }
    }
    passed(
        "process exit after creation/rename retains acknowledged namespace outcomes; not power-loss proof",
    );
    assert_eq!(fs::read(&outside)?, b"outside sentinel");
    Ok(())
}

fn main() -> Result {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() == 3 && args[0] == "--crash" {
        return child(
            args[1].to_str().ok_or("invalid checkpoint")?,
            Path::new(&args[2]),
        );
    }
    if args != [std::ffi::OsString::from("--isolated-fixture")] {
        return Err("pass --isolated-fixture".into());
    }
    #[cfg(not(windows))]
    return Err("Windows native probe only".into());
    #[cfg(windows)]
    {
        let run = fixture_base()?.join(format!(
            "{}-{} 日本語",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        ));
        fs::create_dir(&run)?;
        println!("Retained owned fixture: {}", run.display());
        probe(&run)?;
        println!("PASS create/rename fixture; no recycling, user data, or fixture cleanup");
        Ok(())
    }
}
