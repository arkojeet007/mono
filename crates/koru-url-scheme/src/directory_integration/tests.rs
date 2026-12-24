// SPDX-License-Identifier: MPL-2.0

use super::*;

#[derive(Default)]
struct Memory {
    values: BTreeMap<Location, RawValue>,
    writes: usize,
    fail_at: Option<usize>,
    fail_after_write: bool,
    unreadable: Option<Location>,
}
impl Registry for Memory {
    fn read(&self, at: &Location) -> io::Result<Option<RawValue>> {
        if self.unreadable.as_ref() == Some(at) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "fixture read refusal",
            ));
        }
        Ok(self.values.get(at).cloned())
    }
    fn write(&mut self, at: &Location, value: Option<&RawValue>) -> io::Result<()> {
        self.writes += 1;
        let fail = self.fail_at == Some(self.writes);
        if fail {
            self.fail_at = None;
        }
        if !fail || self.fail_after_write {
            match value {
                Some(value) => {
                    self.values.insert(at.clone(), value.clone());
                }
                None => {
                    self.values.remove(at);
                }
            }
        }
        if fail {
            Err(io::Error::other("fixture write failure"))
        } else {
            Ok(())
        }
    }
}
fn install(channel: &str) -> Installation {
    Installation::new(
        format!("C:\\Apps\\Koru {channel}\\koru.exe")
            .encode_utf16()
            .collect(),
        channel,
    )
    .unwrap()
}
fn apply(registry: &mut Memory, installation: &Installation, enabled: bool) -> io::Result<()> {
    let snapshot = Snapshot::capture(registry, installation)?;
    Plan::prepare(&snapshot, installation, enabled, true)?.apply(registry)
}

#[test]
fn path_round_trip_preserves_type_order_empty_components_and_nonunicode_bytes() {
    for kind in [SZ, EXPAND_SZ] {
        for terminated in [true, false] {
            let mut registry = Memory::default();
            let mut units: Vec<_> = "%TOOLS%\\bin;;C:\\Other ".encode_utf16().collect();
            units.push(0xd800);
            units.push(59);
            let original = RawValue::path_text(kind, &units, terminated);
            registry.values.insert(path_location(), original.clone());
            let installation = install("nightly");
            apply(&mut registry, &installation, true).unwrap();
            let held = registry.values[&path_location()].units().unwrap().0;
            assert_eq!(&held[..units.len()], units);
            assert_eq!(
                held[units.len()],
                59,
                "preserve the preexisting trailing empty component"
            );
            apply(&mut registry, &installation, false).unwrap();
            assert_eq!(registry.values[&path_location()], original);
        }
    }
}

#[test]
fn enable_is_idempotent_and_only_owned_path_is_removed() {
    let mut registry = Memory::default();
    let installation = install("stable");
    apply(&mut registry, &installation, true).unwrap();
    let first = registry.values.clone();
    let writes = registry.writes;
    apply(&mut registry, &installation, true).unwrap();
    assert_eq!(registry.values, first);
    assert_eq!(registry.writes, writes);
    apply(&mut registry, &installation, false).unwrap();
    assert!(!registry.values.contains_key(&path_location()));
    assert!(!registry.values.contains_key(&installation.receipt));
    assert_eq!(
        registry.values[&location(PREFERENCES, "stable")].bytes,
        0u32.to_le_bytes()
    );
}

#[test]
fn uninstall_preserves_explicit_preference_while_user_disable_records_opt_out() {
    let mut registry = Memory::default();
    let installation = install("stable");
    apply(&mut registry, &installation, true).unwrap();
    let preference = location(PREFERENCES, "stable");
    let original = registry.values[&preference].clone();
    let snapshot = Snapshot::capture(&registry, &installation).unwrap();
    Plan::prepare_cleanup(&snapshot, &installation, true)
        .unwrap()
        .apply(&mut registry)
        .unwrap();
    assert_eq!(registry.values[&preference], original);
    assert!(
        !Snapshot::capture(&registry, &installation)
            .unwrap()
            .state(&installation)
            .unwrap()
            .owns_anything()
    );
    apply(&mut registry, &installation, false).unwrap();
    assert_eq!(registry.values[&preference].bytes, 0u32.to_le_bytes());
    let snapshot = Snapshot::capture(&registry, &installation).unwrap();
    Plan::prepare_cleanup(&snapshot, &installation, true)
        .unwrap()
        .apply(&mut registry)
        .unwrap();
    assert_eq!(registry.values[&preference].bytes, 0u32.to_le_bytes());
    assert!(cleanup(Path::new("not even an absolute path"), "stable", false).is_err());
}

#[test]
fn a_preexisting_user_component_is_never_claimed_or_removed() {
    let installation = install("stable");
    let original = RawValue::string("C:\\first;\"c:/apps/koru stable/\";C:\\last");
    let mut registry = Memory::default();
    registry.values.insert(path_location(), original.clone());
    apply(&mut registry, &installation, true).unwrap();
    assert!(!registry.values.contains_key(&installation.receipt));
    apply(&mut registry, &installation, false).unwrap();
    assert_eq!(registry.values[&path_location()], original);
}

#[test]
fn removing_one_channel_preserves_another_channels_menu_and_path() {
    let mut registry = Memory::default();
    let stable = install("stable");
    let beta = install("beta");
    apply(&mut registry, &stable, true).unwrap();
    apply(&mut registry, &beta, true).unwrap();
    apply(&mut registry, &stable, false).unwrap();
    let state = Snapshot::capture(&registry, &beta)
        .unwrap()
        .state(&beta)
        .unwrap();
    assert!(state.enabled());
    assert_eq!(
        registry.values[&path_location()].units().unwrap().0,
        beta.directory
    );
    assert!(matches!(
        Snapshot::capture(&registry, &stable)
            .unwrap()
            .state(&stable)
            .unwrap()
            .folders[0],
        Handler::Other { .. }
    ));
}

#[test]
fn unrelated_path_edits_and_custom_menu_values_survive_removal() {
    let mut registry = Memory::default();
    let installation = install("stable");
    apply(&mut registry, &installation, true).unwrap();
    let mut units: Vec<_> = "C:\\new-before;".encode_utf16().collect();
    units.extend(&installation.directory);
    units.extend(";C:\\new-after".encode_utf16());
    registry.values.insert(
        path_location(),
        RawValue::path_text(EXPAND_SZ, &units, true),
    );
    registry
        .values
        .insert(location(FOLDERS[0], "custom"), RawValue::string("keep"));
    registry.values.insert(
        location(FOLDERS[0], ""),
        RawValue::string("My folder action"),
    );
    apply(&mut registry, &installation, false).unwrap();
    assert_eq!(
        registry.values[&path_location()],
        RawValue {
            kind: EXPAND_SZ,
            ..RawValue::string("C:\\new-before;C:\\new-after")
        }
    );
    assert_eq!(
        registry.values[&location(FOLDERS[0], "custom")],
        RawValue::string("keep")
    );
    assert_eq!(
        registry.values[&location(FOLDERS[0], "")],
        RawValue::string("My folder action")
    );
}

#[test]
fn foreign_commands_are_not_overwritten_or_unregistered() {
    let mut registry = Memory::default();
    let installation = install("stable");
    let command = location(&format!("{}\\command", FOLDERS[0]), "");
    registry
        .values
        .insert(command.clone(), RawValue::string("other.exe --special"));
    assert!(apply(&mut registry, &installation, true).is_err());
    assert_eq!(registry.writes, 0);
    apply(&mut registry, &installation, false).unwrap();
    assert_eq!(
        registry.values[&command],
        RawValue::string("other.exe --special")
    );
}

#[test]
fn stale_snapshot_and_read_errors_never_become_empty_values() {
    let mut registry = Memory::default();
    let installation = install("stable");
    let snapshot = Snapshot::capture(&registry, &installation).unwrap();
    let plan = Plan::prepare(&snapshot, &installation, true, true).unwrap();
    registry.values.insert(
        path_location(),
        RawValue::string("another process changed PATH"),
    );
    assert_eq!(
        plan.apply(&mut registry).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(registry.writes, 0);
    registry.unreadable = Some(path_location());
    assert!(Snapshot::capture(&registry, &installation).is_err());
}

#[test]
fn partial_write_failure_restores_exact_prior_values_even_if_failed_write_applied() {
    for after_write in [false, true] {
        let mut registry = Memory::default();
        registry.values.insert(
            path_location(),
            RawValue::path_text(EXPAND_SZ, &[88, 59, 89], false),
        );
        let before = registry.values.clone();
        registry.fail_at = Some(6);
        registry.fail_after_write = after_write;
        assert!(apply(&mut registry, &install("stable"), true).is_err());
        assert_eq!(registry.values, before);
    }
}

#[test]
fn unsupported_path_values_and_duplicate_ownership_are_refused_without_writes() {
    let installation = install("stable");
    for value in [
        RawValue {
            kind: BINARY,
            bytes: vec![1, 2],
        },
        RawValue {
            kind: SZ,
            bytes: vec![1],
        },
        RawValue::text(&[65, 0, 66]),
    ] {
        let mut registry = Memory::default();
        registry.values.insert(path_location(), value);
        assert!(apply(&mut registry, &installation, true).is_err());
        assert_eq!(registry.writes, 0);
    }
    let mut registry = Memory::default();
    apply(&mut registry, &installation, true).unwrap();
    let mut duplicate = installation.directory.clone();
    duplicate.push(59);
    duplicate.extend(&installation.directory);
    registry
        .values
        .insert(path_location(), RawValue::text(&duplicate));
    let before = registry.values.clone();
    assert!(apply(&mut registry, &installation, false).is_err());
    assert_eq!(registry.values, before);
}

#[test]
fn an_uninstall_cleanup_from_an_explicit_root_refuses_before_any_platform_or_path_work() {
    assert_eq!(
        cleanup(Path::new("not even an executable"), "stable", false)
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        Plan::prepare(&Snapshot(BTreeMap::new()), &install("stable"), true, false)
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
}

fn rooted(channel: &str, root: &str) -> Installation {
    install(channel)
        .with_root(root.encode_utf16().collect())
        .unwrap()
}

fn command_of(registry: &Memory, index: usize) -> String {
    let at = location(&format!("{}\\command", handler_key(index)), "");
    String::from_utf16(&registry.values[&at].units().unwrap().0).unwrap()
}

/// **An isolated agent's menus open its own stack** (the user's note of
/// 2026-12-03): the entries carry `--root`, PATH and the channel's
/// preference are left to the installed build, and disabling removes only
/// what the isolated agent wrote.
#[test]
fn an_explicit_root_owns_the_menus_with_its_root_and_never_path() {
    let mut registry = Memory::default();
    registry.values.insert(
        path_location(),
        RawValue::path_text(SZ, &"C:\\Tools".encode_utf16().collect::<Vec<_>>(), true),
    );
    let isolated = rooted("dev", "D:\\work\\koru-root\\");
    apply(&mut registry, &isolated, true).unwrap();
    assert_eq!(
        command_of(&registry, 0),
        "\"C:\\Apps\\Koru dev\\koru.exe\" --root \"D:\\work\\koru-root\" -- \"%1\\.\""
    );
    assert_eq!(
        command_of(&registry, 2),
        "\"C:\\Apps\\Koru dev\\koru.exe\" --root \"D:\\work\\koru-root\" -- \"%1\""
    );
    let snapshot = Snapshot::capture(&registry, &isolated).unwrap();
    let state = snapshot.state(&isolated).unwrap();
    assert!(state.enabled(), "{state:?}");
    assert!(!state.path_present && !state.path_owned, "PATH untouched");
    assert!(
        !registry
            .values
            .keys()
            .any(|at| at.key == PREFERENCES || at.key.starts_with(RECEIPTS)),
        "no preference and no PATH receipt"
    );

    // The installed build, same executable and no root, sees another owner
    // it may take the menus back from.
    let installed = install("dev");
    let seen = Snapshot::capture(&registry, &installed)
        .unwrap()
        .state(&installed)
        .unwrap();
    assert!(
        matches!(&seen.folders[0], Handler::Other { executable, .. } if executable.ends_with("--root D:\\work\\koru-root"))
    );
    apply(&mut registry, &installed, true).unwrap();
    assert!(!command_of(&registry, 0).contains("--root"));
    assert!(
        !registry.values.keys().any(|at| at.name == "KoruRoot"),
        "the root went with the isolated entry"
    );

    // Another root is another owner, and disabling removes only its own.
    apply(&mut registry, &isolated, true).unwrap();
    let elsewhere = rooted("dev", "E:\\other");
    let seen = Snapshot::capture(&registry, &elsewhere)
        .unwrap()
        .state(&elsewhere)
        .unwrap();
    assert!(matches!(seen.folders[0], Handler::Other { .. }));
    apply(&mut registry, &isolated, false).unwrap();
    assert!(
        registry
            .values
            .keys()
            .all(|at| !at.key.starts_with("Software\\Classes")),
        "{:?}",
        registry.values.keys().collect::<Vec<_>>()
    );
}

#[test]
fn a_root_that_cannot_be_quoted_safely_is_refused() {
    for root in ["relative\\root", "C:\\with \"quote\""] {
        assert!(
            install("dev")
                .with_root(root.encode_utf16().collect())
                .is_err(),
            "{root}"
        );
    }
    let drive = rooted("dev", "D:\\");
    assert!(
        String::from_utf16(&drive.launcher())
            .unwrap()
            .ends_with("--root \"D:\\.\"")
    );
}

#[test]
fn quoted_lossless_commands_are_single_selection_without_default_associations() {
    let mut exe: Vec<_> = "D:\\Koru 日 & space\\".encode_utf16().collect();
    exe.push(0xd800);
    exe.extend("\\koru.exe".encode_utf16());
    let installation = Installation::new(exe.clone(), "nightly").unwrap();
    let command = installation.command(false).units().unwrap().0;
    assert_eq!(&command[1..1 + exe.len()], exe);
    assert!(command.ends_with(&"\" -- \"%1\\.\"".encode_utf16().collect::<Vec<_>>()));
    assert!(
        installation
            .command(true)
            .units()
            .unwrap()
            .0
            .ends_with(&"\" -- \"%V\\.\"".encode_utf16().collect::<Vec<_>>())
    );
    for index in 0..2 {
        assert!(
            installation
                .fields(index)
                .iter()
                .all(|(at, _)| at.key.starts_with("Software\\Classes\\Directory\\"))
        );
        assert_eq!(
            installation.fields(index)[1].1,
            Some(RawValue::string("Single"))
        );
    }
    assert!(
        installation
            .handler_command(2)
            .units()
            .unwrap()
            .0
            .ends_with(&"\" -- \"%1\"".encode_utf16().collect::<Vec<_>>())
    );
    assert_eq!(
        installation.fields(2)[0].1,
        Some(RawValue::string("Open with Koru"))
    );
    assert_eq!(
        installation.fields(2)[1].1,
        Some(RawValue::string("Single"))
    );
    assert!(
        installation
            .fields(2)
            .iter()
            .all(|(at, _)| at.key.starts_with(FILES))
    );
}

#[test]
fn drive_root_installations_do_not_become_drive_relative_path_components() {
    let installation =
        Installation::new("C:\\koru.exe".encode_utf16().collect(), "stable").unwrap();
    assert_eq!(
        installation.directory,
        "C:\\".encode_utf16().collect::<Vec<_>>()
    );
    assert_ne!(
        normalized(&installation.directory),
        normalized(&"C:".encode_utf16().collect::<Vec<_>>())
    );
}

#[test]
fn file_verb_preserves_default_associations_and_another_channels_ownership() {
    let mut registry = Memory::default();
    let association = location("Software\\Classes\\.txt", "");
    let user_choice = location(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.txt\\UserChoice",
        "ProgId",
    );
    registry
        .values
        .insert(association.clone(), RawValue::string("OtherEditor.Text"));
    registry
        .values
        .insert(user_choice.clone(), RawValue::string("OtherEditor.Text"));
    let stable = install("stable");
    let beta = install("beta");
    apply(&mut registry, &stable, true).unwrap();
    assert_eq!(
        Snapshot::capture(&registry, &stable)
            .unwrap()
            .state(&stable)
            .unwrap()
            .file,
        Handler::ThisBuild
    );
    apply(&mut registry, &beta, true).unwrap();
    Plan::prepare_cleanup(
        &Snapshot::capture(&registry, &stable).unwrap(),
        &stable,
        true,
    )
    .unwrap()
    .apply(&mut registry)
    .unwrap();
    assert_eq!(
        Snapshot::capture(&registry, &beta)
            .unwrap()
            .state(&beta)
            .unwrap()
            .file,
        Handler::ThisBuild
    );
    Plan::prepare_cleanup(&Snapshot::capture(&registry, &beta).unwrap(), &beta, true)
        .unwrap()
        .apply(&mut registry)
        .unwrap();
    assert!(
        registry
            .read(&location(&format!("{FILES}\\command"), ""))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        registry.values[&association],
        RawValue::string("OtherEditor.Text")
    );
    assert_eq!(
        registry.values[&user_choice],
        RawValue::string("OtherEditor.Text")
    );
}

#[test]
fn a_foreign_file_verb_is_never_replaced_even_when_folder_integration_is_owned() {
    let mut registry = Memory::default();
    let installation = install("stable");
    apply(&mut registry, &installation, true).unwrap();
    let command = location(&format!("{FILES}\\command"), "");
    let foreign = RawValue::string("other.exe --file");
    registry.values.insert(command.clone(), foreign.clone());
    let before = registry.values.clone();
    assert!(apply(&mut registry, &installation, true).is_err());
    assert_eq!(registry.values, before);
    Plan::prepare_cleanup(
        &Snapshot::capture(&registry, &installation).unwrap(),
        &installation,
        true,
    )
    .unwrap()
    .apply(&mut registry)
    .unwrap();
    assert_eq!(registry.values[&command], foreign);
}

#[cfg(windows)]
#[test]
fn file_command_preserves_one_lossless_argument_without_a_shell() {
    use windows_sys::Win32::{Foundation::LocalFree, UI::Shell::CommandLineToArgvW};
    let installation = install("stable");
    for target in [
        "C:\\notes & more\\-file.txt",
        "C:\\日本語 α\\100%.txt",
        "C:\\line\nname.txt",
    ] {
        let mut target: Vec<u16> = target.encode_utf16().collect();
        target.push(0xd800);
        let template = installation.handler_command(2).units().unwrap().0;
        let start = template.windows(2).position(|w| w == [37, 49]).unwrap();
        let mut expanded = template[..start].to_vec();
        expanded.extend(&target);
        expanded.extend(&template[start + 2..]);
        expanded.push(0);
        let mut count = 0;
        // SAFETY: only parses a terminated memory buffer; no command is run.
        let argv = unsafe { CommandLineToArgvW(expanded.as_ptr(), &mut count) };
        assert!(!argv.is_null());
        let args = unsafe {
            std::slice::from_raw_parts(argv, count as usize)
                .iter()
                .map(|arg| {
                    let mut len = 0;
                    while *arg.add(len) != 0 {
                        len += 1;
                    }
                    std::slice::from_raw_parts(*arg, len).to_vec()
                })
                .collect::<Vec<_>>()
        };
        unsafe {
            LocalFree(argv.cast());
        }
        assert_eq!(args, vec![installation.exe.clone(), vec![45, 45], target]);
    }
}

/// CommandLineToArgvW only parses this memory buffer; no process is launched.
#[cfg(windows)]
#[test]
fn expanded_folder_commands_preserve_spaces_unicode_and_trailing_backslashes() {
    use windows_sys::Win32::{Foundation::LocalFree, UI::Shell::CommandLineToArgvW};
    let installation =
        Installation::new(r"C:\Koru 日\koru.exe".encode_utf16().collect(), "stable").unwrap();
    for target in [
        r"C:\",
        r"C:\a folder\",
        r"C:\日本語 α\folder",
        "C:\\line\nname",
    ] {
        for background in [false, true] {
            let template =
                String::from_utf16(&installation.command(background).units().unwrap().0).unwrap();
            let expanded = template.replace(if background { "%V" } else { "%1" }, target);
            let wide: Vec<_> = expanded.encode_utf16().chain([0]).collect();
            let mut count = 0;
            // SAFETY: terminated input and live output; the returned block is freed below.
            let args = unsafe { CommandLineToArgvW(wide.as_ptr(), &mut count) };
            assert!(!args.is_null());
            let parsed = unsafe {
                std::slice::from_raw_parts(args, count as usize)
                    .iter()
                    .map(|arg| {
                        let mut len = 0;
                        while *arg.add(len) != 0 {
                            len += 1;
                        }
                        String::from_utf16(std::slice::from_raw_parts(*arg, len)).unwrap()
                    })
                    .collect::<Vec<_>>()
            };
            unsafe {
                LocalFree(args.cast());
            }
            assert_eq!(
                parsed,
                [
                    r"C:\Koru 日\koru.exe".to_owned(),
                    "--".into(),
                    format!("{target}\\.")
                ]
            );
        }
    }
}
