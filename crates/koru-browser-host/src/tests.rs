// SPDX-License-Identifier: MPL-2.0

//! What registration writes, where, and when it writes nothing.
//!
//! **Nothing here touches a browser of the person running the suite.** The
//! decisions run against [`Fake`]; the two tests that use the real file system
//! write only under a temporary folder they create, with `home` pointed inside
//! it.
//!
//! **One test is Windows-only and has never run:** the registry writer's round
//! trip, on a scratch key of its own (PLAN Increment 12). It is compiled by
//! `cargo check --target x86_64-pc-windows-msvc -p koru-browser-host --tests`.

use super::*;
#[cfg(unix)]
use std::process::{Command, Stdio};

const ORIGIN: &str = "chrome-extension://ifdpbejdcoifdndadgliliffincnnehc/";

/// An in-memory [`Writer`] that records every write. Every setup's helper
/// (`koru-clip…`) is there unless `no_helper` says otherwise.
#[derive(Default)]
struct Fake {
    present: Vec<Location>,
    no_helper: bool,
    values: Vec<(Location, Vec<u8>)>,
    writes: Vec<Location>,
    refuse: Vec<Location>,
}

impl Fake {
    fn with(present: &[Location]) -> Self {
        Self {
            present: present.to_vec(),
            ..Self::default()
        }
    }

    fn get(&self, at: &Location) -> Option<&Vec<u8>> {
        self.values
            .iter()
            .find(|(place, _)| place == at)
            .map(|(_, bytes)| bytes)
    }

    fn set(&mut self, at: &Location, bytes: &[u8]) {
        self.values.retain(|(place, _)| place != at);
        self.values.push((at.clone(), bytes.to_vec()));
    }
}

impl Writer for Fake {
    fn exists(&self, at: &Location) -> bool {
        let helper = matches!(at, Location::File(path)
            if path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("koru-clip")));
        (helper && !self.no_helper) || self.present.contains(at)
    }

    fn read(&self, at: &Location) -> io::Result<Option<Vec<u8>>> {
        Ok(self.get(at).cloned())
    }

    fn write(&mut self, at: &Location, value: Option<&[u8]>) -> io::Result<()> {
        if self.refuse.contains(at) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.writes.push(at.clone());
        self.values.retain(|(place, _)| place != at);
        if let Some(bytes) = value {
            self.values.push((at.clone(), bytes.to_vec()));
        }
        Ok(())
    }
}

fn mac(root: &str) -> Setup {
    Setup {
        platform: Platform::MacOs,
        root: sample(root),
        explicit_root: true,
        development: true,
        helper: sample("/build/target/debug/koru-clip"),
        home: Some(sample("/Users/someone")),
        config_home: None,
        asked: true,
        into: None,
    }
}

fn support(folder: &str) -> PathBuf {
    sample("/Users/someone/Library/Application Support").join(folder)
}

fn mac_browsers() -> Vec<Location> {
    ["Google/Chrome", "Microsoft Edge", "Chromium"]
        .iter()
        .map(|folder| Location::Folder(support(folder)))
        .collect()
}

/// A browser's pointer file, joined as the product joins it: on Windows the
/// kept earlier value is named by a hash of the path's bytes, and `/` and `\`
/// are equal there as paths but not as bytes.
fn pointer_in(folder: &str) -> Location {
    Location::File(
        support(folder)
            .join("NativeMessagingHosts")
            .join("do.koru.clip.json"),
    )
}

fn chrome_pointer() -> Location {
    pointer_in("Google/Chrome")
}

fn manifest(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).expect("the manifest is JSON")
}

fn outside(root: &Path, writes: &[Location]) -> Vec<Location> {
    writes
        .iter()
        .filter(|at| match at {
            Location::File(path) | Location::Launcher(path) | Location::Folder(path) => {
                !path.starts_with(root)
            }
            Location::Registry(_) => true,
        })
        .cloned()
        .collect()
}

/// A sample path, absolute on the machine running the suite. The samples are
/// written Unix-style; on Windows they go under `C:\`, because there a path
/// with no drive is not absolute and the root check rightly refuses it (the
/// product only ever checks the platform it runs on).
fn sample(path: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!("C:{}", path.replace('/', "\\")))
    } else {
        PathBuf::from(path)
    }
}

/// A manifest's `path`, as a path, so separators compare as the platform's.
fn named(json: &serde_json::Value) -> PathBuf {
    PathBuf::from(json["path"].as_str().expect("the manifest names a path"))
}

#[test]
fn only_a_development_build_accepts_the_development_extension() {
    assert_eq!(accepted_chromium_origins(true), [ORIGIN]);
    assert!(accepted_chromium_origins(false).is_empty());
    assert!(ORIGIN.contains(DEVELOPMENT_EXTENSION_ID));
}

#[test]
fn the_root_files_are_the_manifest_and_the_launcher() {
    let setup = mac("/tmp/koru root");
    let entries = entries(&setup).unwrap();
    let places: Vec<_> = entries
        .root_files
        .iter()
        .map(|(at, _)| at.clone())
        .collect();
    assert_eq!(
        places,
        [
            Location::File(sample(
                "/tmp/koru root/browser-hosts/do.koru.clip.chromium.json"
            )),
            Location::Launcher(sample("/tmp/koru root/browser-hosts/koru-clip-launcher.sh")),
        ]
    );
    let json = manifest(&entries.root_files[0].1);
    assert_eq!(json["name"], "do.koru.clip");
    assert_eq!(json["type"], "stdio");
    assert_eq!(
        named(&json),
        sample("/tmp/koru root/browser-hosts/koru-clip-launcher.sh")
    );
    assert_eq!(json["allowed_origins"], serde_json::json!([ORIGIN]));
}

#[test]
fn macos_points_each_browser_folder_at_a_copy_of_the_manifest() {
    let entries = entries(&mac("/tmp/root")).unwrap();
    let pointers: Vec<_> = entries
        .pointers
        .iter()
        .map(|pointer| (pointer.target, pointer.when.clone(), pointer.at.clone()))
        .collect();
    let folder = |name: &str| {
        (
            Some(Location::Folder(support(name))),
            Location::File(support(name).join("NativeMessagingHosts/do.koru.clip.json")),
        )
    };
    let expect = |browser, name| {
        let (when, at) = folder(name);
        (Target::Browser(browser), when, at)
    };
    assert_eq!(
        pointers,
        [
            expect(Browser::Chrome, "Google/Chrome"),
            expect(Browser::Edge, "Microsoft Edge"),
            expect(Browser::Chromium, "Chromium"),
        ]
    );
    for pointer in &entries.pointers {
        assert_eq!(pointer.content, entries.root_files[0].1);
    }
}

#[test]
fn linux_uses_the_config_folders() {
    let mut setup = mac("/tmp/root");
    setup.platform = Platform::Linux;
    setup.home = Some(sample("/home/someone"));
    let at: Vec<_> = entries(&setup)
        .unwrap()
        .pointers
        .into_iter()
        .map(|pointer| pointer.at)
        .collect();
    assert_eq!(
        at[0],
        Location::File(sample(
            "/home/someone/.config/google-chrome/NativeMessagingHosts/do.koru.clip.json"
        ))
    );
    setup.config_home = Some(sample("/xdg"));
    let entries = entries(&setup).unwrap();
    assert_eq!(
        entries.pointers[2].at,
        Location::File(sample(
            "/xdg/chromium/NativeMessagingHosts/do.koru.clip.json"
        ))
    );
    assert_eq!(
        entries.root_files[1].0,
        Location::Launcher(sample("/tmp/root/browser-hosts/koru-clip-launcher.sh"))
    );
}

#[test]
fn windows_points_each_browser_key_at_the_manifest_in_the_root() {
    let setup = Setup {
        platform: Platform::Windows,
        root: sample("/Koru root"),
        helper: sample("/build/koru-clip.exe"),
        home: None,
        ..mac("/unused")
    };
    let mut fake = Fake::with(&[
        Location::Registry("Software\\Google\\Chrome".into()),
        Location::Registry("Software\\Microsoft\\Edge".into()),
    ]);
    let report = register(&setup, &mut fake).unwrap();
    let manifest_path = chromium_manifest(&setup.root);
    let chrome =
        Location::Registry("Software\\Google\\Chrome\\NativeMessagingHosts\\do.koru.clip".into());
    let edge =
        Location::Registry("Software\\Microsoft\\Edge\\NativeMessagingHosts\\do.koru.clip".into());
    assert_eq!(
        fake.get(&chrome).unwrap(),
        manifest_path.to_str().unwrap().as_bytes()
    );
    assert!(fake.get(&edge).is_some());
    // Chromium's key is absent, so it is not written.
    assert_eq!(report.not_present, 1);
    let launcher_at = launcher(&setup.root, Platform::Windows);
    assert!(launcher_at.ends_with("koru-clip-launcher.cmd"));
    let json = manifest(fake.get(&Location::File(manifest_path)).unwrap());
    assert_eq!(json["path"], launcher_at.to_str().unwrap());
}

#[test]
fn the_windows_launcher_quotes_and_doubles_percent() {
    let script = launcher_script(
        Platform::Windows,
        Path::new("C:\\Koru roots\\a b\\100% root"),
        Path::new("C:\\Program Files\\Koru\\koru-clip.exe"),
    )
    .unwrap();
    assert!(script.starts_with("@echo off\r\n"));
    assert!(script.contains("set \"KORU_ROOT=C:\\Koru roots\\a b\\100%% root\"\r\n"));
    assert!(script.contains("\"C:\\Program Files\\Koru\\koru-clip.exe\" %*\r\n"));
    assert!(
        launcher_script(
            Platform::Windows,
            Path::new("C:\\a\"b"),
            Path::new("C:\\h.exe")
        )
        .is_none()
    );
}

#[test]
fn the_sh_launcher_sets_the_root_and_execs_the_helper() {
    let script = launcher_script(
        Platform::MacOs,
        Path::new("/tmp/it's a root"),
        Path::new("/build/koru-clip"),
    )
    .unwrap();
    assert!(script.starts_with("#!/bin/sh\n"));
    assert!(script.contains("KORU_ROOT='/tmp/it'\\''s a root'\nexport KORU_ROOT\n"));
    assert!(script.ends_with("exec '/build/koru-clip' \"$@\"\n"));
}

#[test]
fn a_development_build_writes_nothing_unless_asked() {
    let mut setup = mac("/tmp/root");
    setup.asked = false;
    setup.explicit_root = false;
    let mut fake = Fake::with(&mac_browsers());
    assert_eq!(register(&setup, &mut fake), Err(Skipped::NotAsked));
    assert!(fake.writes.is_empty());
    assert_eq!(restore(&setup, &mut fake), Err(Skipped::NotAsked));
    assert_eq!(unregister(&setup, &mut fake), Err(Skipped::NotAsked));
    assert!(fake.writes.is_empty());
}

#[test]
fn an_explicit_root_writes_nothing_unless_asked_even_when_shipped() {
    let mut setup = mac("/tmp/root");
    setup.asked = false;
    setup.development = false;
    let mut fake = Fake::with(&mac_browsers());
    assert_eq!(register(&setup, &mut fake), Err(Skipped::NotAsked));
    assert!(fake.writes.is_empty());
}

#[test]
fn a_shipped_build_has_nobody_to_let_in_in_slice_one() {
    let mut setup = mac("/tmp/root");
    setup.asked = false;
    setup.development = false;
    setup.explicit_root = false;
    assert_eq!(setup.mode(), Ok(Mode::Installed));
    let mut fake = Fake::with(&mac_browsers());
    assert_eq!(register(&setup, &mut fake), Err(Skipped::NoAcceptedOrigins));
    assert!(fake.writes.is_empty());
}

#[test]
fn under_the_flag_only_present_browsers_are_written() {
    let setup = mac("/tmp/root");
    let mut fake = Fake::with(&[Location::Folder(support("Google/Chrome"))]);
    let report = register(&setup, &mut fake).unwrap();
    assert_eq!(report.not_present, 2);
    assert!(report.failures.is_empty());
    let outside = outside(&setup.root, &fake.writes);
    assert_eq!(outside, [chrome_pointer()]);
    let json = manifest(fake.get(&chrome_pointer()).unwrap());
    assert_eq!(
        named(&json),
        sample("/tmp/root/browser-hosts/koru-clip-launcher.sh")
    );
}

#[test]
fn into_restricts_the_registration_to_that_folder() {
    let mut setup = mac("/tmp/root");
    setup.into = Some(sample("/tmp/test chrome"));
    let mut fake = Fake::with(&mac_browsers());
    let report = register(&setup, &mut fake).unwrap();
    assert!(report.failures.is_empty());
    assert_eq!(
        outside(&setup.root, &fake.writes),
        [Location::File(sample(
            "/tmp/test chrome/NativeMessagingHosts/do.koru.clip.json"
        ))]
    );
}

#[test]
fn a_relative_into_writes_nothing_rather_than_the_persons_browsers() {
    let mut setup = mac("/tmp/root");
    setup.into = Some("test-chrome".into());
    let mut fake = Fake::with(&mac_browsers());
    assert_eq!(register(&setup, &mut fake), Err(Skipped::IntoInvalid));
    assert!(fake.writes.is_empty());
}

#[test]
fn into_on_windows_writes_nothing_rather_than_the_persons_keys() {
    let setup = Setup {
        platform: Platform::Windows,
        root: sample("/Koru root"),
        helper: sample("/build/koru-clip.exe"),
        home: None,
        into: Some(sample("/test chrome")),
        ..mac("/unused")
    };
    let mut fake = Fake::with(&[
        Location::Registry("Software\\Google\\Chrome".into()),
        Location::Registry("Software\\Microsoft\\Edge".into()),
    ]);
    assert_eq!(register(&setup, &mut fake), Err(Skipped::IntoNotOnWindows));
    assert!(fake.writes.is_empty());
}

#[test]
fn into_is_ignored_without_the_flag() {
    let mut setup = mac("/tmp/root");
    setup.asked = false;
    setup.into = Some(sample("/tmp/test chrome"));
    let mut fake = Fake::default();
    assert_eq!(register(&setup, &mut fake), Err(Skipped::NotAsked));
    assert!(fake.writes.is_empty());
}

#[test]
fn a_second_start_writes_nothing() {
    let setup = mac("/tmp/root");
    let mut fake = Fake::with(&mac_browsers());
    let first = register(&setup, &mut fake).unwrap();
    // Two root files, three pointers, three kept earlier values.
    assert_eq!(first.written, 5);
    assert_eq!(fake.writes.len(), 8);
    fake.writes.clear();
    let second = register(&setup, &mut fake).unwrap();
    assert_eq!(second.written, 0);
    assert_eq!(second.unchanged, 5);
    assert!(fake.writes.is_empty());
}

#[test]
fn restore_removes_a_registration_where_there_was_none() {
    let setup = mac("/tmp/root");
    let mut fake = Fake::with(&mac_browsers());
    register(&setup, &mut fake).unwrap();
    let report = restore(&setup, &mut fake).unwrap();
    assert_eq!(report.written, 3);
    assert!(fake.get(&chrome_pointer()).is_none());
    // Nothing kept is left behind; the root's own files stay.
    assert!(fake.values.iter().all(
        |(at, _)| matches!(at, Location::File(path) | Location::Launcher(path)
                if path.starts_with(sample("/tmp/root")) && !path.to_string_lossy().contains("before"))
    ));
}

#[test]
fn restore_puts_back_what_was_there() {
    let setup = mac("/tmp/root");
    let mut fake = Fake::with(&mac_browsers());
    fake.set(&chrome_pointer(), b"the installed Koru's manifest");
    register(&setup, &mut fake).unwrap();
    assert_ne!(
        fake.get(&chrome_pointer()).unwrap(),
        b"the installed Koru's manifest"
    );
    restore(&setup, &mut fake).unwrap();
    assert_eq!(
        fake.get(&chrome_pointer()).unwrap(),
        b"the installed Koru's manifest"
    );
}

#[test]
fn restore_leaves_a_pointer_somebody_changed_since() {
    let setup = mac("/tmp/root");
    let mut fake = Fake::with(&mac_browsers());
    fake.set(&chrome_pointer(), b"before");
    register(&setup, &mut fake).unwrap();
    // Another Koru started after this one and registered itself (R1).
    fake.set(&chrome_pointer(), b"another root's manifest");
    let report = restore(&setup, &mut fake).unwrap();
    assert_eq!(
        fake.get(&chrome_pointer()).unwrap(),
        b"another root's manifest"
    );
    assert_eq!(report.unchanged, 1);
    // And what was kept is let go, so a later restore cannot act on it.
    assert!(
        fake.values
            .iter()
            .all(|(_, bytes)| !bytes.starts_with(b"present\nbefore"))
    );
}

#[test]
fn a_registration_already_in_place_was_not_written_by_this_run() {
    let setup = mac("/tmp/root");
    let ours = entries(&setup).unwrap().pointers[0].content.clone();
    let mut fake = Fake::with(&mac_browsers());
    fake.set(&chrome_pointer(), &ours);
    register(&setup, &mut fake).unwrap();
    restore(&setup, &mut fake).unwrap();
    assert_eq!(fake.get(&chrome_pointer()).unwrap(), &ours);
}

#[test]
fn what_was_kept_survives_a_run_that_never_restored() {
    let setup = mac("/tmp/root");
    let mut fake = Fake::with(&mac_browsers());
    fake.set(&chrome_pointer(), b"original");
    register(&setup, &mut fake).unwrap();
    // The first run crashed; the next one finds its own registration and
    // must not keep that as "what was there before".
    register(&setup, &mut fake).unwrap();
    restore(&setup, &mut fake).unwrap();
    assert_eq!(fake.get(&chrome_pointer()).unwrap(), b"original");
}

#[test]
fn a_pointer_whose_earlier_value_cannot_be_kept_is_not_written() {
    let setup = mac("/tmp/root");
    let mut fake = Fake::with(&[Location::Folder(support("Google/Chrome"))]);
    fake.refuse
        .push(Location::File(before(&setup.root, &chrome_pointer())));
    let report = register(&setup, &mut fake).unwrap();
    assert_eq!(
        report.failures,
        [Failure {
            target: Some(Target::Browser(Browser::Chrome)),
            code: "before_write"
        }]
    );
    assert!(fake.get(&chrome_pointer()).is_none());
}

#[test]
fn no_browser_is_pointed_at_a_manifest_that_was_not_written() {
    let setup = mac("/tmp/root");
    let mut fake = Fake::with(&mac_browsers());
    fake.refuse
        .push(Location::File(chromium_manifest(&setup.root)));
    let report = register(&setup, &mut fake).unwrap();
    assert_eq!(report.failures[0].code, "root_write");
    assert!(outside(&setup.root, &fake.writes).is_empty());
}

#[test]
fn the_installed_form_names_the_helper_and_keeps_nothing() {
    // Slice 6's form, with a store id the list does not hold yet.
    let installed = Setup {
        asked: false,
        explicit_root: false,
        development: false,
        ..mac("/tmp/root")
    };
    let store = ["chrome-extension://storeid/"];
    let entries = entries_with(&installed, &store).unwrap();
    assert_eq!(entries.mode, Mode::Installed);
    assert_eq!(entries.root_files.len(), 1);
    let json = manifest(&entries.root_files[0].1);
    assert_eq!(named(&json), sample("/build/target/debug/koru-clip"));
    assert_eq!(json["allowed_origins"], serde_json::json!(store));

    let mut fake = Fake::with(&mac_browsers());
    let report = write_entries(&entries, &installed.root, &mut fake);
    assert_eq!(report.written, 4);
    assert!(fake.writes.iter().all(
        |at| !matches!(at, Location::File(path) if path.to_string_lossy().contains("before"))
    ));
    // Nothing kept, so the exit restores nothing: the installed Koru stays
    // registered (R1).
    assert_eq!(
        restore_entries(&entries, &installed.root, &mut fake).written,
        0
    );
    assert!(fake.get(&chrome_pointer()).is_some());
}

#[test]
fn unregister_removes_only_this_builds_registration() {
    let installed = Setup {
        asked: false,
        explicit_root: false,
        development: false,
        ..mac("/tmp/root")
    };
    let entries = entries_with(&installed, &["chrome-extension://storeid/"]).unwrap();
    let mut fake = Fake::with(&mac_browsers());
    write_entries(&entries, &installed.root, &mut fake);
    let edge = pointer_in("Microsoft Edge");
    fake.set(&edge, b"another channel's manifest");
    let report = remove_entries(&entries, &mut fake);
    // Chrome's and Chromium's pointers, then the manifest they named.
    assert_eq!(report.written, 3);
    assert!(fake.get(&chrome_pointer()).is_none());
    assert!(
        fake.get(&Location::File(chromium_manifest(&installed.root)))
            .is_none()
    );
    assert_eq!(fake.get(&edge).unwrap(), b"another channel's manifest");

    assert_eq!(classify(None, b"x"), Registration::Absent);
    assert_eq!(classify(Some(b"x"), b"x"), Registration::ThisRoot);
    assert_eq!(classify(Some(b"y"), b"x"), Registration::Other);
}

#[test]
fn unregister_under_the_flag_is_restore() {
    let setup = mac("/tmp/root");
    let mut fake = Fake::with(&mac_browsers());
    fake.set(&chrome_pointer(), b"before");
    register(&setup, &mut fake).unwrap();
    unregister(&setup, &mut fake).unwrap();
    assert_eq!(fake.get(&chrome_pointer()).unwrap(), b"before");
}

#[test]
fn state_reports_each_present_browser() {
    let setup = mac("/tmp/root");
    let mut fake = Fake::with(&mac_browsers()[..2]);
    register(&setup, &mut fake).unwrap();
    fake.set(&pointer_in("Microsoft Edge"), b"somebody else");
    assert_eq!(
        state(&setup, &fake).unwrap(),
        [
            (Target::Browser(Browser::Chrome), Registration::ThisRoot),
            (Target::Browser(Browser::Edge), Registration::Other),
        ]
    );
}

/// The real thing, in a temporary folder whose name has a space and a quote:
/// the generated launcher is run by `/bin/sh`, with a stub helper that prints
/// what it was given, and the arguments, the root and the bytes on standard
/// input all arrive unchanged.
#[cfg(unix)]
#[test]
fn the_generated_launcher_passes_everything_through() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::Builder::new()
        .prefix("koru host it's ")
        .tempdir()
        .unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("a root");
    let build = base.join("build dir");
    std::fs::create_dir_all(&build).unwrap();
    let helper = build.join(HELPER);
    std::fs::write(
        &helper,
        "#!/bin/sh\nprintf 'root=%s\\n' \"$KORU_ROOT\"\nfor a in \"$@\"; do printf 'arg=%s\\n' \"$a\"; done\ncat\n",
    )
    .unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let into = base.join("test chrome");
    let setup = Setup {
        platform: Platform::CURRENT,
        root: root.clone(),
        explicit_root: true,
        development: true,
        helper: helper.clone(),
        home: Some(base.join("home")),
        config_home: None,
        asked: true,
        into: Some(into.clone()),
    };
    let report = register(&setup, &mut NativeWriter).unwrap();
    assert!(report.failures.is_empty(), "{report:?}");
    assert_eq!(report.written, 3);

    // The browser reads the manifest from the INTO folder and runs its path.
    let pointer = into.join("NativeMessagingHosts").join("do.koru.clip.json");
    let json = manifest(&std::fs::read(&pointer).unwrap());
    let program = PathBuf::from(json["path"].as_str().unwrap());
    assert_eq!(program, launcher(&root, Platform::CURRENT));
    assert!(!base.join("home").exists());

    let mut child = Command::new(&program)
        .args([ORIGIN, "a b", "it's", "--parent-window=0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"\x05\x00\x00\x00{\"a\"}")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let mut expected = format!(
        "root={}\narg={ORIGIN}\narg=a b\narg=it's\narg=--parent-window=0\n",
        root.display()
    )
    .into_bytes();
    expected.extend_from_slice(b"\x05\x00\x00\x00{\"a\"}");
    assert_eq!(output.stdout, expected);

    // A second start writes nothing, and the exit removes the pointer it made.
    assert_eq!(register(&setup, &mut NativeWriter).unwrap().written, 0);
    let restored = restore(&setup, &mut NativeWriter).unwrap();
    assert_eq!(restored.written, 1);
    assert!(!pointer.exists());
    assert!(chromium_manifest(&root).exists());
}

/// A file somebody else had in the INTO folder is back, byte for byte.
#[cfg(unix)]
#[test]
fn restore_on_disk_puts_back_the_earlier_file() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().to_path_buf();
    let into = base.join("chrome");
    let pointer = into.join("NativeMessagingHosts").join("do.koru.clip.json");
    std::fs::create_dir_all(pointer.parent().unwrap()).unwrap();
    std::fs::write(&pointer, b"{\"earlier\":true}").unwrap();
    let setup = Setup {
        platform: Platform::CURRENT,
        root: base.join("root"),
        explicit_root: true,
        development: true,
        helper: base.join(HELPER),
        home: None,
        config_home: None,
        asked: true,
        into: Some(into),
    };
    std::fs::write(&setup.helper, b"").unwrap();
    register(&setup, &mut NativeWriter).unwrap();
    assert_ne!(std::fs::read(&pointer).unwrap(), b"{\"earlier\":true}");
    restore(&setup, &mut NativeWriter).unwrap();
    assert_eq!(std::fs::read(&pointer).unwrap(), b"{\"earlier\":true}");
    assert!(
        std::fs::read_dir(base.join("root").join(FOLDER).join("before"))
            .unwrap()
            .next()
            .is_none()
    );
}

// --- Windows: what install writes and uninstall removes (PLAN Increment 12).
// The decisions run here on the fake; the registry itself is below, and only
// on Windows.

fn windows_installed() -> Setup {
    Setup {
        platform: Platform::Windows,
        root: sample("/Koru"),
        helper: sample("/Program Files/Koru/koru-clip.exe"),
        home: None,
        asked: false,
        explicit_root: false,
        development: false,
        ..mac("/unused")
    }
}

fn windows_browsers() -> Vec<Location> {
    WINDOWS_KEYS
        .iter()
        .map(|(_, key)| Location::Registry((*key).to_owned()))
        .collect()
}

#[test]
fn windows_install_writes_only_the_hosts_key_under_each_browser_and_the_manifest() {
    let setup = windows_installed();
    let entries = entries_with(&setup, &["chrome-extension://storeid/"]).unwrap();
    let mut fake = Fake::with(&windows_browsers());
    let report = write_entries(&entries, &setup.root, &mut fake);
    assert!(report.failures.is_empty());
    let mut written = fake.writes.clone();
    written.sort_by_key(|at| format!("{at:?}"));
    assert_eq!(
        written,
        [
            Location::File(chromium_manifest(&setup.root)),
            Location::Registry("Software\\Chromium\\NativeMessagingHosts\\do.koru.clip".into()),
            Location::Registry(
                "Software\\Google\\Chrome\\NativeMessagingHosts\\do.koru.clip".into()
            ),
            Location::Registry(
                "Software\\Microsoft\\Edge\\NativeMessagingHosts\\do.koru.clip".into()
            ),
        ]
    );
    // The installed form points at koru-clip.exe itself: no launcher.
    let json = manifest(
        fake.get(&Location::File(chromium_manifest(&setup.root)))
            .unwrap(),
    );
    assert_eq!(named(&json), sample("/Program Files/Koru/koru-clip.exe"));
}

#[test]
fn windows_uninstall_removes_exactly_what_install_wrote() {
    let setup = windows_installed();
    let entries = entries_with(&setup, &["chrome-extension://storeid/"]).unwrap();
    let mut fake = Fake::with(&windows_browsers());
    // Something of the person's own, beside ours, under a browser key.
    let theirs = Location::Registry(
        "Software\\Google\\Chrome\\NativeMessagingHosts\\com.example.other".into(),
    );
    fake.set(&theirs, b"C:\\other\\manifest.json");
    let before = fake.values.clone();
    write_entries(&entries, &setup.root, &mut fake);
    let report = remove_entries(&entries, &mut fake);
    assert!(report.failures.is_empty());
    assert_eq!(report.written, 4);
    assert_eq!(fake.values, before, "as before install, theirs untouched");
}

#[test]
fn windows_uninstall_leaves_a_key_another_channel_now_holds_and_the_manifest_it_may_need() {
    let setup = windows_installed();
    let entries = entries_with(&setup, &["chrome-extension://storeid/"]).unwrap();
    let mut fake = Fake::with(&windows_browsers());
    write_entries(&entries, &setup.root, &mut fake);
    let edge =
        Location::Registry("Software\\Microsoft\\Edge\\NativeMessagingHosts\\do.koru.clip".into());
    fake.set(
        &edge,
        b"C:\\Users\\someone\\AppData\\Local\\Koru Nightly\\manifest.json",
    );
    // A key that cannot be removed keeps the manifest it may still name.
    let chrome =
        Location::Registry("Software\\Google\\Chrome\\NativeMessagingHosts\\do.koru.clip".into());
    fake.refuse.push(chrome.clone());
    let report = remove_entries(&entries, &mut fake);
    assert_eq!(report.failures.len(), 1);
    assert!(fake.get(&chrome).is_some());
    assert!(fake.get(&edge).is_some(), "another channel's");
    assert!(
        fake.get(&Location::File(chromium_manifest(&setup.root)))
            .is_some()
    );
    // Once the key comes away, a second uninstall removes the manifest too.
    fake.refuse.clear();
    let again = remove_entries(&entries, &mut fake);
    assert!(again.failures.is_empty());
    assert!(fake.get(&chrome).is_none());
    assert!(
        fake.get(&Location::File(chromium_manifest(&setup.root)))
            .is_none()
    );
    assert!(fake.get(&edge).is_some());
}

#[test]
fn windows_uninstall_leaves_a_manifest_changed_since() {
    let setup = windows_installed();
    let entries = entries_with(&setup, &["chrome-extension://storeid/"]).unwrap();
    let mut fake = Fake::with(&windows_browsers());
    write_entries(&entries, &setup.root, &mut fake);
    let manifest_at = Location::File(chromium_manifest(&setup.root));
    fake.set(&manifest_at, b"{}");
    let report = remove_entries(&entries, &mut fake);
    assert!(report.failures.is_empty());
    assert_eq!(fake.get(&manifest_at).unwrap(), b"{}");
}

/// **Windows only, and never run** (written on a Mac, PLAN Increment 12;
/// compiled by `cargo check --target x86_64-pc-windows-msvc --tests`). The
/// real registry calls, on a scratch key of this test's own directly under
/// `HKEY_CURRENT_USER\Software`, removed at the end; no browser's key is
/// touched.
#[cfg(windows)]
#[test]
fn the_registry_writer_writes_reads_and_removes_one_default_value() {
    let key = format!("Software\\koru-browser-host-test-{}", std::process::id());
    let at = Location::Registry(key.clone());
    let mut writer = NativeWriter;
    assert!(!writer.exists(&at));
    assert_eq!(writer.read(&at).unwrap(), None);
    writer
        .write(
            &at,
            Some("C:\\Koru\\browser-hosts\\do.koru.clip.json".as_bytes()),
        )
        .unwrap();
    assert!(writer.exists(&at));
    assert_eq!(
        writer.read(&at).unwrap().as_deref(),
        Some("C:\\Koru\\browser-hosts\\do.koru.clip.json".as_bytes())
    );
    // Written again with the same value: read back the same.
    writer.write(&at, Some(b"second")).unwrap();
    assert_eq!(writer.read(&at).unwrap().as_deref(), Some(&b"second"[..]));
    writer.write(&at, None).unwrap();
    assert!(!writer.exists(&at));
    assert_eq!(writer.read(&at).unwrap(), None);
    // Removing what is not there is not an error.
    writer.write(&at, None).unwrap();
}

/// A registration names the helper beside the build, so with no helper
/// nothing is written: on a Mac under the flag, and on Windows. A shipped
/// channel stops earlier today, at `NoAcceptedOrigins`; this is what holds
/// once it accepts one and no package carries `koru-clip` (the user's answer
/// to Q-I12-1, 2027-01-01).
#[test]
fn nothing_is_registered_without_the_helper_beside_the_build() {
    let windows = Setup {
        platform: Platform::Windows,
        root: sample("/Koru"),
        helper: sample("/Program Files/Koru/koru-clip.exe"),
        home: None,
        ..mac("/unused")
    };
    for (setup, browsers) in [
        (mac("/tmp/root"), mac_browsers()),
        (windows, windows_browsers()),
    ] {
        let mut fake = Fake::with(&browsers);
        fake.no_helper = true;
        assert_eq!(register(&setup, &mut fake), Err(Skipped::NoHelper));
        assert!(fake.writes.is_empty());
        assert!(!Skipped::NoHelper.is_failure());
        fake.no_helper = false;
        assert!(register(&setup, &mut fake).unwrap().written > 0);
    }
}
