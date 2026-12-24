// SPDX-License-Identifier: MPL-2.0

//! Opt-in physical write probes; never run by cargo test. One fresh absolute
//! fixture directory is required. All files and recovery artifacts are retained.

#[path = "../src/composition/directory_fs.rs"]
mod directory_fs;

use directory_fs::{
    NativeDirectoryFs,
    writes::{self, SavePoint},
};
use koru_api_gateway_core::directory_roots::{DirectoryError, DirectoryFs, DirectoryResult};
use koru_api_wire::directory_roots::*;
use std::{
    fs,
    path::{Path, PathBuf},
};

type ProbeResult = Result<(), Box<dyn std::error::Error>>;
const ORIGINAL: &[u8] = b"\xef\xbb\xbforiginal\r\nsecond\nthird\r";
const EDITED: &[u8] = b"\xef\xbb\xbf edited \r\nsecond\nthird\r";

fn ok<T>(result: DirectoryResult<T>) -> T {
    result.unwrap_or_else(|error| {
        panic!(
            "{}: {} ({:?})",
            error.code, error.message, error.recovery_paths
        )
    })
}
fn refused<T>(result: DirectoryResult<T>, code: &str) -> DirectoryError {
    match result {
        Ok(_) => panic!("expected {code}"),
        Err(error) => {
            assert_eq!(error.code, code, "{}", error.message);
            error
        }
    }
}
fn target(root: &DirectoryRoot, name: &str) -> DirectoryTarget {
    DirectoryTarget {
        root: root.id,
        relative: DirectoryPath::from_path(Path::new(name)),
    }
}
fn fixture(root: &DirectoryRoot, name: &str) -> (DirectoryTarget, DirectoryFile) {
    fs::write(root.path.to_path_buf().unwrap().join(name), ORIGINAL).unwrap();
    let target = target(root, name);
    let file = ok(NativeDirectoryFs.read_file(root, &target.relative));
    (target, file)
}
fn save(
    root: &DirectoryRoot,
    target: &DirectoryTarget,
    baseline: &DirectoryFile,
) -> DirectoryResult<DirectoryWriteResult> {
    NativeDirectoryFs.save_file(
        root,
        &SaveDirectoryFile {
            target: target.clone(),
            expected_fingerprint: baseline.fingerprint.clone(),
            bytes: EDITED.to_vec(),
        },
    )
}
fn recovery(error: &DirectoryError, prefix: &str) -> PathBuf {
    error
        .recovery_paths
        .iter()
        .filter_map(|path| path.to_path_buf().ok())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(prefix))
        })
        .unwrap_or_else(|| panic!("no typed {prefix} recovery path"))
}
fn passed(label: &str) {
    println!("PASS {label}");
}

fn interrupt_child(base: &Path, phase: &str) -> ProbeResult {
    let (path, identity) = ok(NativeDirectoryFs.identify(&DirectoryPath::from_path(base)));
    let root = DirectoryRoot {
        id: DirectoryRootId::new(),
        workspace: WorkspaceId::new(),
        path,
        identity,
        position: 0,
        blocked_by: None,
        mcp_access: Default::default(),
    };
    let (file, baseline) = fixture(&root, "original.txt");
    ok(writes::save_observed(
        &root,
        &file.relative,
        &baseline.fingerprint,
        EDITED,
        |point| {
            if matches!(
                (phase, point),
                ("staged", SavePoint::Staged)
                    | ("backed-up", SavePoint::OriginalBackedUp)
                    | ("replaced", SavePoint::Replaced)
            ) {
                // Exit without running destructors or returning through the
                // write worker. The parent verifies bytes in a new process.
                std::process::exit(77);
            }
            Ok(())
        },
    ));
    Err("interruption phase was not reached".into())
}

fn process_interruptions(base: &Path) -> ProbeResult {
    for phase in ["staged", "backed-up", "replaced"] {
        let child_root = base.join(format!("process-{phase}"));
        let mut command = std::process::Command::new(std::env::current_exe()?);
        command.arg(&child_root).arg(format!("--interrupt={phase}"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        assert_eq!(command.status()?.code(), Some(77));
        if phase == "backed-up" {
            assert!(!child_root.join("original.txt").exists());
            for (prefix, bytes) in [(".koru-save-", EDITED), (".koru-original-", ORIGINAL)] {
                let artifact = fs::read_dir(&child_root)?
                    .map(Result::unwrap)
                    .find(|entry| entry.file_name().to_string_lossy().starts_with(prefix))
                    .unwrap();
                assert_eq!(fs::read(artifact.path())?, bytes);
            }
            passed("process exit between exclusive renames retains original and staged bytes");
            continue;
        }
        assert_eq!(
            fs::read(child_root.join("original.txt"))?,
            if phase == "staged" { ORIGINAL } else { EDITED }
        );
        let prefix = if phase == "staged" {
            ".koru-save-"
        } else {
            ".koru-original-"
        };
        let retained = fs::read_dir(&child_root)?
            .map(Result::unwrap)
            .find(|entry| entry.file_name().to_string_lossy().starts_with(prefix))
            .expect("interrupted process left recovery artifact")
            .path();
        assert_eq!(
            fs::read(retained)?,
            if phase == "staged" { EDITED } else { ORIGINAL }
        );
        passed(&format!(
            "process exit after {phase} preserves both byte versions without destructors"
        ));
    }
    Ok(())
}

fn journey(base: &Path) -> ProbeResult {
    let files = base.join("files α日");
    fs::create_dir(&files)?;
    let (path, identity) = ok(NativeDirectoryFs.identify(&DirectoryPath::from_path(&files)));
    let root = DirectoryRoot {
        id: DirectoryRootId::new(),
        workspace: WorkspaceId::new(),
        path,
        identity,
        position: 0,
        blocked_by: None,
        mcp_access: Default::default(),
    };

    let (file, baseline) = fixture(&root, "exact α日.txt");
    let saved = ok(save(&root, &file, &baseline));
    assert_eq!(saved.file.bytes, EDITED);
    assert_ne!(saved.file.fingerprint, baseline.fingerprint);
    // A save that worked leaves nothing beside the file: neither the stage
    // nor the previous version.
    assert!(saved.recovery_paths.is_empty());
    assert_eq!(fs::read(files.join("exact α日.txt"))?, EDITED);
    assert!(!fs::read_dir(&files)?.any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".koru-")
    }));
    refused(save(&root, &file, &baseline), "changed_on_disk");
    assert_eq!(fs::read(files.join("exact α日.txt"))?, EDITED);
    passed("exact BOM/mixed endings, new baseline, retained original, stale-save refusal");

    let (file, baseline) = fixture(&root, "readonly.txt");
    let path = files.join("readonly.txt");
    let original_permissions = fs::metadata(&path)?.permissions();
    let mut readonly = original_permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly)?;
    let result = save(&root, &file, &baseline);
    fs::set_permissions(&path, original_permissions)?;
    refused(result, "read_only");
    assert_eq!(fs::read(path)?, ORIGINAL);
    passed("read-only save preserves original bytes");

    let (file, baseline) = fixture(&root, "identity.txt");
    let path = files.join("identity.txt");
    let modified = fs::metadata(&path)?.modified()?;
    fs::rename(&path, files.join("identity-original.txt"))?;
    fs::write(&path, ORIGINAL)?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(modified)?;
    refused(save(&root, &file, &baseline), "changed_on_disk");
    assert_eq!(fs::read(path)?, ORIGINAL);
    passed("same-byte same-mtime replacement is a different file");

    let (file, baseline) = fixture(&root, "deleted.txt");
    fs::rename(
        files.join("deleted.txt"),
        files.join("deleted-original.txt"),
    )?;
    refused(save(&root, &file, &baseline), "changed_on_disk");
    assert!(!files.join("deleted.txt").exists());
    passed("deleted target is not recreated by Save");

    let (file, baseline) = fixture(&root, "staging.txt");
    let error = refused(
        writes::save_observed(
            &root,
            &file.relative,
            &baseline.fingerprint,
            EDITED,
            |point| {
                if point == SavePoint::Staged {
                    return Err(DirectoryError::new(
                        "probe_interrupted",
                        "interrupted after staging",
                    ));
                }
                Ok(())
            },
        ),
        "probe_interrupted",
    );
    assert_eq!(fs::read(files.join("staging.txt"))?, ORIGINAL);
    assert_eq!(fs::read(recovery(&error, ".koru-save-"))?, EDITED);
    passed("interruption after staging retains original and flushed replacement");

    let (file, baseline) = fixture(&root, "race-before-check.txt");
    ok(writes::save_observed(
        &root,
        &file.relative,
        &baseline.fingerprint,
        EDITED,
        |point| {
            if point == SavePoint::Staged {
                assert!(fs::write(files.join("race-before-check.txt"), b"external edit").is_err());
            }
            Ok(())
        },
    ));
    assert_eq!(fs::read(files.join("race-before-check.txt"))?, EDITED);
    passed("held original refuses external writes during staging");

    let (file, baseline) = fixture(&root, "race-final-gap.txt");
    ok(writes::save_observed(
        &root,
        &file.relative,
        &baseline.fingerprint,
        EDITED,
        |point| {
            if point == SavePoint::BeforeReplace {
                assert!(fs::write(files.join("race-final-gap.txt"), b"external gap edit").is_err());
            }
            Ok(())
        },
    ));
    assert_eq!(fs::read(files.join("race-final-gap.txt"))?, EDITED);
    passed("held original refuses external writes before publication");

    let (file, baseline) = fixture(&root, "destination-collision.txt");
    let error = refused(
        writes::save_observed(
            &root,
            &file.relative,
            &baseline.fingerprint,
            EDITED,
            |point| {
                if point == SavePoint::OriginalBackedUp {
                    fs::write(
                        files.join("destination-collision.txt"),
                        b"external new occupant",
                    )
                    .unwrap();
                }
                Ok(())
            },
        ),
        "already_exists",
    );
    assert_eq!(
        fs::read(files.join("destination-collision.txt"))?,
        b"external new occupant"
    );
    assert_eq!(fs::read(recovery(&error, ".koru-original-"))?, ORIGINAL);
    assert_eq!(fs::read(recovery(&error, ".koru-save-"))?, EDITED);
    passed("destination collision between renames preserves all three versions");

    let (file, baseline) = fixture(&root, "after-replace.txt");
    let error = refused(
        writes::save_observed(
            &root,
            &file.relative,
            &baseline.fingerprint,
            EDITED,
            |point| {
                if point == SavePoint::Replaced {
                    return Err(DirectoryError::new(
                        "probe_interrupted",
                        "interrupted after replacement",
                    ));
                }
                Ok(())
            },
        ),
        "probe_interrupted",
    );
    assert_eq!(fs::read(files.join("after-replace.txt"))?, EDITED);
    assert_eq!(fs::read(recovery(&error, ".koru-original-"))?, ORIGINAL);
    passed("ambiguous post-replacement outcome retains both versions");

    let copy = target(&root, "copy.txt");
    let saved = ok(NativeDirectoryFs.copy_file(
        &root,
        &CopyDirectoryFile {
            target: copy.clone(),
            bytes: EDITED.to_vec(),
        },
    ));
    assert_eq!(saved.file.bytes, EDITED);
    refused(
        NativeDirectoryFs.copy_file(
            &root,
            &CopyDirectoryFile {
                target: copy,
                bytes: b"must not overwrite".to_vec(),
            },
        ),
        "already_exists",
    );
    assert_eq!(fs::read(files.join("copy.txt"))?, EDITED);
    for name in [".env", "new.txt:stream", "NUL", "trailing."] {
        assert!(
            NativeDirectoryFs
                .copy_file(
                    &root,
                    &CopyDirectoryFile {
                        target: target(&root, name),
                        bytes: EDITED.to_vec()
                    }
                )
                .is_err()
        );
    }
    passed("Save a copy creates exclusively and refuses excluded/invalid destinations");

    let copy = target(&root, "copy-race.txt");
    let error = refused(
        writes::copy_observed(&root, &copy.relative, EDITED, |point| {
            if point == SavePoint::BeforeReplace {
                fs::write(files.join("copy-race.txt"), b"occupied during staging").unwrap();
            }
            Ok(())
        }),
        "already_exists",
    );
    assert_eq!(
        fs::read(files.join("copy-race.txt"))?,
        b"occupied during staging"
    );
    assert_eq!(fs::read(recovery(&error, ".koru-save-"))?, EDITED);
    passed("copy publication collision preserves both files");

    let copy = target(&root, "newly-ignored.txt");
    let error = refused(
        writes::copy_observed(&root, &copy.relative, EDITED, |point| {
            if point == SavePoint::Staged {
                fs::write(files.join(".gitignore"), b"newly-ignored.txt\n").unwrap();
            }
            Ok(())
        }),
        "invalid_request",
    );
    assert!(!files.join("newly-ignored.txt").exists());
    assert_eq!(fs::read(recovery(&error, ".koru-save-"))?, EDITED);
    passed("changed ignore policy is rechecked before copy publication");

    let relative = PathBuf::from("long-path-segment-".repeat(5))
        .join("another-long-segment-".repeat(5))
        .join("third-long-segment-".repeat(5))
        .join("file α日.txt");
    fs::create_dir_all(files.join(relative.parent().unwrap()))?;
    fs::write(files.join(&relative), ORIGINAL)?;
    let file = DirectoryTarget {
        root: root.id,
        relative: DirectoryPath::from_path(&relative),
    };
    let baseline = ok(NativeDirectoryFs.read_file(&root, &file.relative));
    assert_eq!(ok(save(&root, &file, &baseline)).file.bytes, EDITED);
    passed("replacement supports paths longer than MAX_PATH with Unicode names");

    // Ancestor handles must prevent redirecting a queued save by moving the
    // folder and replacing it with a junction while the worker is running.
    let (file, baseline) = fixture(&root, "held-ancestor.txt");
    let renamed = base.join("attempted-root-rename");
    ok(writes::save_observed(
        &root,
        &file.relative,
        &baseline.fingerprint,
        EDITED,
        |point| {
            if point == SavePoint::Staged {
                assert!(
                    fs::rename(&files, &renamed).is_err(),
                    "held root was moved during Save"
                );
            }
            Ok(())
        },
    ));
    assert_eq!(fs::read(files.join("held-ancestor.txt"))?, EDITED);
    passed("held ancestor refuses rename while a save is in flight");

    #[cfg(windows)]
    {
        let outside = base.join("outside-sentinel.txt");
        fs::write(&outside, b"outside content must remain untouched")?;
        let link = files.join("link-capability.txt");
        // Do not change developer-mode or security settings to enable this.
        match std::os::windows::fs::symlink_file(&outside, &link) {
            Ok(()) => {
                assert!(
                    NativeDirectoryFs
                        .read_file(&root, &target(&root, "link-capability.txt").relative)
                        .is_err()
                );
                let (file, baseline) = fixture(&root, "link-race.txt");
                let result = writes::save_observed(
                    &root,
                    &file.relative,
                    &baseline.fingerprint,
                    EDITED,
                    |point| {
                        if point == SavePoint::BeforeReplace {
                            assert!(
                                fs::rename(
                                    files.join("link-race.txt"),
                                    files.join("link-race-original.txt")
                                )
                                .is_err()
                            );
                            assert!(
                                std::os::windows::fs::symlink_file(
                                    &outside,
                                    files.join("link-race.txt")
                                )
                                .is_err()
                            );
                        }
                        Ok(())
                    },
                );
                ok(result);
                assert_eq!(
                    fs::read(&outside)?,
                    b"outside content must remain untouched"
                );
                assert_eq!(fs::read(files.join("link-race.txt"))?, EDITED);
                passed("held destination refuses a last-gap symbolic link swap");

                for copy in [false, true] {
                    let name = if copy {
                        "stage-link-copy.txt"
                    } else {
                        "stage-link-save.txt"
                    };
                    let known: std::collections::HashSet<_> = fs::read_dir(&files)?
                        .map(|entry| entry.unwrap().path())
                        .collect();
                    let mut swap_stage = |point| {
                        if point == SavePoint::BeforeReplace {
                            let stage = fs::read_dir(&files)
                                .unwrap()
                                .map(Result::unwrap)
                                .map(|entry| entry.path())
                                .find(|path| {
                                    !known.contains(path)
                                        && path
                                            .file_name()
                                            .unwrap()
                                            .to_string_lossy()
                                            .starts_with(".koru-save-")
                                })
                                .expect("this operation's new stage");
                            assert!(
                                fs::rename(&stage, files.join(format!("{name}.staged-original")))
                                    .is_err()
                            );
                            assert!(std::os::windows::fs::symlink_file(&outside, &stage).is_err());
                        }
                        Ok(())
                    };
                    let result = if copy {
                        writes::copy_observed(
                            &root,
                            &target(&root, name).relative,
                            EDITED,
                            &mut swap_stage,
                        )
                    } else {
                        let (file, baseline) = fixture(&root, name);
                        writes::save_observed(
                            &root,
                            &file.relative,
                            &baseline.fingerprint,
                            EDITED,
                            &mut swap_stage,
                        )
                    };
                    ok(result);
                    assert_eq!(
                        fs::read(&outside)?,
                        b"outside content must remain untouched"
                    );
                    assert_eq!(fs::read(files.join(name))?, EDITED);
                    passed(if copy {
                        "held copy stage refuses a symbolic-link source swap"
                    } else {
                        "held save stage refuses a symbolic-link source swap"
                    });
                }
            }
            Err(error) if error.raw_os_error() == Some(1314) => {
                println!(
                    "PENDING symbolic-link last-gap probe: this process lacks link creation privilege"
                );
            }
            Err(error) => return Err(error.into()),
        }
    }

    assert!(!files.join(".koru").exists());
    Ok(())
}

fn main() -> ProbeResult {
    let mut args = std::env::args_os().skip(1);
    let root = PathBuf::from(
        args.next()
            .ok_or("pass one fresh absolute fixture directory")?,
    );
    let mode = args.next();
    if args.next().is_some() || !root.is_absolute() || root.exists() {
        return Err("fixture must be fresh and absolute".into());
    }
    let phase = match mode.as_deref().and_then(|mode| mode.to_str()) {
        None if mode.is_none() => None,
        Some("--interrupt=staged") => Some("staged"),
        Some("--interrupt=replaced") => Some("replaced"),
        Some("--interrupt=backed-up") => Some("backed-up"),
        _ => return Err("unknown probe mode".into()),
    };
    fs::create_dir(&root)?;
    if let Some(phase) = phase {
        return interrupt_child(&root, phase);
    }
    journey(&root)?;
    process_interruptions(&root)?;
    println!(
        "{{\"status\":\"passed\",\"scope\":\"native file save/copy\",\"fixtures\":\"retained\",\"cross_process_cas\":false}}"
    );
    Ok(())
}
