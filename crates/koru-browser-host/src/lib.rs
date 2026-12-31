// SPDX-License-Identifier: MPL-2.0

//! **Telling browsers where Koru's web-clip helper is.**
//!
//! A browser extension reaches `koru-clip` by *native messaging*: the browser
//! looks a host name up in a manifest it finds in a place of its own (a file in
//! the browser's folder on macOS and Linux, a per-user registry value on
//! Windows), and starts the program the manifest names. This crate writes
//! those manifests and those pointers. It knows nothing about clips, so `koru`
//! and the Agent can call it at every start without linking the clip library
//! to write a registry value.
//!
//! The shape is `koru-url-scheme`'s: [`entries`] says what would be written
//! and is pure; [`classify`] reads one place back; [`register`],
//! [`unregister`] and [`state`] do the work through a [`Writer`], which a test
//! replaces with a fake.
//!
//! ## Who registers (R10, D41)
//!
//! **One host name, and the build started last owns it** (R1). That is why a
//! development build, or any build run on an isolated (explicit) root, writes
//! **nothing at all** unless `KORU_CLIP_REGISTER=1`: started last, it would
//! otherwise take every clip meant for the installed Koru, and a test root
//! would be written into the person's own browsers.
//!
//! Under that flag the registration names a **generated launcher inside the
//! root**, which sets `KORU_ROOT` to that root and runs the helper with the
//! browser's arguments and standard streams unchanged, so the helper serves
//! that root alone. Whatever a pointer held before is kept in the root, and
//! [`restore`] puts it back when the Agent exits, **only if the pointer still
//! holds what this root wrote**. With `KORU_CLIP_REGISTER_INTO=<folder>` as
//! well, the one pointer written is `<folder>/NativeMessagingHosts/`, and no
//! browser folder of the person's is touched. That is macOS and Linux only:
//! on Windows the browsers read the registry, so there it writes nothing.
//!
//! A shipped build on its channel's own root registers the helper itself and
//! keeps it registered; restoring is a development affordance only. In slice 1
//! a shipped build accepts no extension origin (D23), so it registers nothing.

use std::{
    io,
    path::{Path, PathBuf},
    thread::JoinHandle,
};

mod native;

pub use native::NativeWriter;

/// The native-messaging host name every browser looks up.
pub const HOST_NAME: &str = "do.koru.clip";

/// The helper's file name, beside the running executable.
pub const HELPER: &str = if cfg!(windows) {
    "koru-clip.exe"
} else {
    "koru-clip"
};

/// The id the development key gives the unpacked extension (D23).
pub const DEVELOPMENT_EXTENSION_ID: &str = "ifdpbejdcoifdndadgliliffincnnehc";

const DEVELOPMENT_ORIGINS: &[&str] = &["chrome-extension://ifdpbejdcoifdndadgliliffincnnehc/"];

/// The folder under the root that holds the manifests, the launcher and what
/// pointers held before this root replaced them.
pub const FOLDER: &str = "browser-hosts";

/// The Chromium extension origins allowed to start the helper.
///
/// **The same list the registration writes and the helper checks**, so the two
/// cannot disagree. A development build accepts only the development
/// extension; a shipped channel lists none in slice 1, and the store's id joins
/// in slice 6 (D23). Nobody can reach an installed Koru's helper by loading an
/// unpacked copy.
pub fn accepted_chromium_origins(channel_is_development: bool) -> &'static [&'static str] {
    if channel_is_development {
        DEVELOPMENT_ORIGINS
    } else {
        &[]
    }
}

/// Whether this binary is a development build: the `internal` channel, which
/// every local cargo build is and no published build is.
pub fn this_build_is_development() -> bool {
    koru_channel::ReleaseChannel::this_build_is_internal()
}

/// `<root>/browser-hosts/do.koru.clip.chromium.json`.
pub fn chromium_manifest(root: &Path) -> PathBuf {
    root.join(FOLDER).join(format!("{HOST_NAME}.chromium.json"))
}

/// `<root>/browser-hosts/koru-clip-launcher.sh`, or `.cmd` on Windows.
pub fn launcher(root: &Path, platform: Platform) -> PathBuf {
    root.join(FOLDER).join(match platform {
        Platform::Windows => "koru-clip-launcher.cmd",
        Platform::MacOs | Platform::Linux => "koru-clip-launcher.sh",
    })
}

/// Where what a pointer held before this root replaced it is kept.
fn before(root: &Path, at: &Location) -> PathBuf {
    root.join(FOLDER)
        .join("before")
        .join(format!("{:016x}", at.fingerprint()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Linux,
    Windows,
}

impl Platform {
    pub const CURRENT: Self = if cfg!(windows) {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::MacOs
    } else {
        Self::Linux
    };
}

/// One place a [`Writer`] reads, writes or looks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    /// A folder, only ever asked whether it exists.
    Folder(PathBuf),
    /// A file.
    File(PathBuf),
    /// A file that is run, so it is written executable.
    Launcher(PathBuf),
    /// A key below `HKEY_CURRENT_USER`. Its default value is what is read and
    /// written; removing it removes the key.
    Registry(String),
}

impl Location {
    /// A stable name for this place, for the file its earlier value is kept
    /// in. FNV-1a, because `std`'s hasher promises no stability across Rust
    /// versions and a value kept across a crash must be found again.
    fn fingerprint(&self) -> u64 {
        let (kind, bytes): (&[u8], Vec<u8>) = match self {
            Self::Folder(path) => (b"folder:", path.as_os_str().as_encoded_bytes().to_vec()),
            Self::File(path) | Self::Launcher(path) => {
                (b"file:", path.as_os_str().as_encoded_bytes().to_vec())
            }
            Self::Registry(key) => (b"hkcu:", key.to_ascii_lowercase().into_bytes()),
        };
        kind.iter()
            .chain(&bytes)
            .fold(0xcbf2_9ce4_8422_2325, |hash: u64, byte| {
                (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
            })
    }
}

/// Where registration reads and writes. A test supplies a fake; the
/// running program uses [`NativeWriter`].
///
/// Reads distinguish absence (`Ok(None)`) from failure. Writing `None` removes
/// the one named file or key, never anything around it.
pub trait Writer {
    fn exists(&self, at: &Location) -> bool;
    fn read(&self, at: &Location) -> io::Result<Option<Vec<u8>>>;
    fn write(&mut self, at: &Location, value: Option<&[u8]>) -> io::Result<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browser {
    Chrome,
    Edge,
    Chromium,
}

/// Whom a pointer is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Browser(Browser),
    /// The Chromium user-data folder named by `KORU_CLIP_REGISTER_INTO`.
    Into,
}

impl Target {
    pub fn code(self) -> &'static str {
        match self {
            Self::Browser(Browser::Chrome) => "chrome",
            Self::Browser(Browser::Edge) => "edge",
            Self::Browser(Browser::Chromium) => "chromium",
            Self::Into => "into",
        }
    }
}

/// What tells one browser where the manifest is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pointer {
    pub target: Target,
    /// Written only if this exists: the browser's own folder or key. `None`
    /// for the folder a person named.
    pub when: Option<Location>,
    pub at: Location,
    pub content: Vec<u8>,
}

/// How this start registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A shipped build on its channel's own root: the helper itself, kept.
    Installed,
    /// `KORU_CLIP_REGISTER=1`: a launcher in the root, restored at exit.
    Asked,
}

/// Why a start registers nothing. Only the last two are failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skipped {
    /// A development build or an explicit root, without the flag (R10).
    NotAsked,
    /// This build accepts no extension, so there is nobody to let in.
    NoAcceptedOrigins,
    /// `koru-clip` is not beside this executable, so a registration would
    /// name a program that is not there: the browser would start nothing.
    /// No package carries the helper in slice 1 (the user's answer of
    /// 2027-01-01, *"Keep it out of slice 1"*).
    NoHelper,
    /// The root or the helper path is relative, or cannot be written into a
    /// manifest or a launcher safely.
    RootInvalid,
    /// `KORU_CLIP_REGISTER_INTO` is not an absolute path. Nothing is written,
    /// rather than falling back to the person's own browsers.
    IntoInvalid,
    /// `KORU_CLIP_REGISTER_INTO` on Windows, where Chrome and Edge read the
    /// registration from the registry, never from the folder: the folder file
    /// would reach nobody, and the keys are the person's own. Nothing is
    /// written. The variable is for macOS and Linux.
    IntoNotOnWindows,
}

impl Skipped {
    pub fn code(self) -> &'static str {
        match self {
            Self::NotAsked => "not_asked",
            Self::NoAcceptedOrigins => "no_accepted_origins",
            Self::NoHelper => "no_helper",
            Self::RootInvalid => "root_invalid",
            Self::IntoInvalid => "into_invalid",
            Self::IntoNotOnWindows => "into_not_on_windows",
        }
    }

    pub fn is_failure(self) -> bool {
        matches!(
            self,
            Self::RootInvalid | Self::IntoInvalid | Self::IntoNotOnWindows
        )
    }
}

/// Everything registration needs to know, gathered once. Public fields, so a
/// test states a whole situation in one literal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setup {
    pub platform: Platform,
    /// The root this process serves.
    pub root: PathBuf,
    /// Named with `--root`, rather than the channel's own.
    pub explicit_root: bool,
    /// See [`this_build_is_development`].
    pub development: bool,
    /// `koru-clip` beside the running executable.
    pub helper: PathBuf,
    /// The person's home folder (macOS, Linux).
    pub home: Option<PathBuf>,
    /// `$XDG_CONFIG_HOME`, when set (Linux).
    pub config_home: Option<PathBuf>,
    /// `KORU_CLIP_REGISTER`.
    pub asked: bool,
    /// `KORU_CLIP_REGISTER_INTO`.
    pub into: Option<PathBuf>,
}

impl Setup {
    /// This process, serving `root`.
    pub fn from_environment(root: &Path, explicit_root: bool) -> io::Result<Self> {
        let exe = std::env::current_exe()?;
        let helper = exe
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no executable folder"))?
            .join(HELPER);
        let absolute = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        Ok(Self {
            platform: Platform::CURRENT,
            root: root.to_path_buf(),
            explicit_root,
            development: this_build_is_development(),
            helper,
            home: absolute("HOME"),
            config_home: absolute("XDG_CONFIG_HOME"),
            asked: koru_env::switch(koru_env::name::KORU_CLIP_REGISTER),
            into: koru_env::value(koru_env::name::KORU_CLIP_REGISTER_INTO).map(PathBuf::from),
        })
    }

    /// R10: a development build, or one on an isolated root, writes nothing
    /// unless asked. Asked, it writes the launcher form whatever the build.
    pub fn mode(&self) -> Result<Mode, Skipped> {
        if self.asked {
            Ok(Mode::Asked)
        } else if self.development || self.explicit_root {
            Err(Skipped::NotAsked)
        } else {
            Ok(Mode::Installed)
        }
    }
}

/// Everything one start writes: the files under the root, then the pointers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entries {
    pub mode: Mode,
    /// The manifest, and under the flag the launcher.
    pub root_files: Vec<(Location, Vec<u8>)>,
    pub pointers: Vec<Pointer>,
}

/// What registration would write. Pure: no file, no key, no environment.
pub fn entries(setup: &Setup) -> Result<Entries, Skipped> {
    entries_with(setup, accepted_chromium_origins(setup.development))
}

/// [`entries`] for a given origin list, so the installed form, which lists
/// nobody until slice 6, is testable today.
fn entries_with(setup: &Setup, origins: &[&str]) -> Result<Entries, Skipped> {
    let mode = setup.mode()?;
    if origins.is_empty() {
        return Err(Skipped::NoAcceptedOrigins);
    }
    let root = &setup.root;
    if !root.is_absolute() || !setup.helper.is_absolute() {
        return Err(Skipped::RootInvalid);
    }
    let into = match (mode, &setup.into) {
        (Mode::Asked, Some(_)) if setup.platform == Platform::Windows => {
            return Err(Skipped::IntoNotOnWindows);
        }
        (Mode::Asked, Some(into)) if !into.is_absolute() => return Err(Skipped::IntoInvalid),
        (Mode::Asked, Some(into)) => Some(into),
        _ => None,
    };
    let manifest_path = chromium_manifest(root);
    let mut root_files = Vec::new();
    let program = match mode {
        Mode::Installed => setup.helper.clone(),
        Mode::Asked => {
            let path = launcher(root, setup.platform);
            let script =
                launcher_script(setup.platform, root, &setup.helper).ok_or(Skipped::RootInvalid)?;
            root_files.push((Location::Launcher(path.clone()), script.into_bytes()));
            path
        }
    };
    let manifest = chromium_manifest_json(program.to_str().ok_or(Skipped::RootInvalid)?, origins);
    root_files.insert(0, (Location::File(manifest_path.clone()), manifest.clone()));

    let file_name = format!("{HOST_NAME}.json");
    let in_folder = |target: Target, folder: PathBuf, gated: bool| Pointer {
        target,
        when: gated.then(|| Location::Folder(folder.clone())),
        at: Location::File(folder.join("NativeMessagingHosts").join(&file_name)),
        content: manifest.clone(),
    };
    let pointers = if let Some(into) = into {
        vec![in_folder(Target::Into, into.clone(), false)]
    } else {
        match setup.platform {
            Platform::Windows => {
                let value = manifest_path.to_str().ok_or(Skipped::RootInvalid)?;
                WINDOWS_KEYS
                    .iter()
                    .map(|(browser, key)| Pointer {
                        target: Target::Browser(*browser),
                        when: Some(Location::Registry((*key).to_owned())),
                        at: Location::Registry(format!("{key}\\NativeMessagingHosts\\{HOST_NAME}")),
                        content: value.as_bytes().to_vec(),
                    })
                    .collect()
            }
            Platform::MacOs => match &setup.home {
                Some(home) => {
                    let base = home.join("Library").join("Application Support");
                    MACOS_FOLDERS
                        .iter()
                        .map(|(browser, folder)| {
                            in_folder(Target::Browser(*browser), base.join(folder), true)
                        })
                        .collect()
                }
                None => Vec::new(),
            },
            Platform::Linux => {
                let config = setup
                    .config_home
                    .clone()
                    .or_else(|| setup.home.as_ref().map(|home| home.join(".config")));
                match config {
                    Some(base) => LINUX_FOLDERS
                        .iter()
                        .map(|(browser, folder)| {
                            in_folder(Target::Browser(*browser), base.join(folder), true)
                        })
                        .collect(),
                    None => Vec::new(),
                }
            }
        }
    };
    Ok(Entries {
        mode,
        root_files,
        pointers,
    })
}

/// Each browser's own folder under `~/Library/Application Support`.
const MACOS_FOLDERS: [(Browser, &str); 3] = [
    (Browser::Chrome, "Google/Chrome"),
    (Browser::Edge, "Microsoft Edge"),
    (Browser::Chromium, "Chromium"),
];

/// Each browser's own folder under `$XDG_CONFIG_HOME` (`~/.config`).
const LINUX_FOLDERS: [(Browser, &str); 3] = [
    (Browser::Chrome, "google-chrome"),
    (Browser::Edge, "microsoft-edge"),
    (Browser::Chromium, "chromium"),
];

/// Each browser's own key under `HKEY_CURRENT_USER`. The browser writes it on
/// first run; its presence stands in for "installed", as a folder does on a Mac.
const WINDOWS_KEYS: [(Browser, &str); 3] = [
    (Browser::Chrome, "Software\\Google\\Chrome"),
    (Browser::Edge, "Software\\Microsoft\\Edge"),
    (Browser::Chromium, "Software\\Chromium"),
];

/// The Chromium host manifest, naming `program`.
pub fn chromium_manifest_json(program: &str, origins: &[&str]) -> Vec<u8> {
    let manifest = serde_json::json!({
        "name": HOST_NAME,
        "description": "Koru web clipper",
        "path": program,
        "type": "stdio",
        "allowed_origins": origins,
    });
    let mut bytes = serde_json::to_vec_pretty(&manifest).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// The launcher a registration under the flag names (D41): set `KORU_ROOT`,
/// then run the helper with the browser's arguments and standard streams
/// unchanged. `None` when a path cannot be written into it safely.
pub fn launcher_script(platform: Platform, root: &Path, helper: &Path) -> Option<String> {
    let root = root.to_str()?;
    let helper = helper.to_str()?;
    match platform {
        Platform::MacOs | Platform::Linux => {
            if root.contains('\0') || helper.contains('\0') {
                return None;
            }
            Some(format!(
                "#!/bin/sh\n\
                 # Written by Koru under KORU_CLIP_REGISTER=1. The browser starts this;\n\
                 # it serves this one root and passes everything else through.\n\
                 KORU_ROOT={}\n\
                 export KORU_ROOT\n\
                 exec {} \"$@\"\n",
                sh_quote(root),
                sh_quote(helper),
            ))
        }
        Platform::Windows => {
            // A quote or a line break cannot be in a Windows path, and would
            // end the quoted value here; refused rather than escaped.
            let unsafe_in_cmd = |text: &str| text.contains(['"', '\r', '\n', '\0']);
            if unsafe_in_cmd(root) || unsafe_in_cmd(helper) {
                return None;
            }
            // `%` is the one character cmd expands inside quotes in a batch
            // file; doubled, it is literal. Delayed expansion is off.
            Some(format!(
                "@echo off\r\n\
                 rem Written by Koru under KORU_CLIP_REGISTER=1. The browser starts this;\r\n\
                 rem it serves this one root and passes everything else through.\r\n\
                 set \"KORU_ROOT={}\"\r\n\
                 \"{}\" %*\r\n\
                 exit /b %ERRORLEVEL%\r\n",
                root.replace('%', "%%"),
                helper.replace('%', "%%"),
            ))
        }
    }
}

/// `'…'`, with each `'` written as `'\''`: the one quoting in which a POSIX
/// shell expands nothing.
fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Whose registration a place holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registration {
    Absent,
    /// Exactly what this root writes.
    ThisRoot,
    /// Anything else: another channel, another root, another program.
    Other,
    /// It could not be read.
    Unreadable,
}

/// Read one place back. Pure; the caller supplies what it holds.
pub fn classify(current: Option<&[u8]>, ours: &[u8]) -> Registration {
    match current {
        None => Registration::Absent,
        Some(bytes) if bytes == ours => Registration::ThisRoot,
        Some(_) => Registration::Other,
    }
}

/// Who each present browser reaches today, for `koru-clip doctor`.
pub fn state(setup: &Setup, writer: &impl Writer) -> Result<Vec<(Target, Registration)>, Skipped> {
    let entries = entries(setup)?;
    Ok(entries
        .pointers
        .iter()
        .filter(|pointer| pointer.when.as_ref().is_none_or(|when| writer.exists(when)))
        .map(|pointer| {
            let registration = match writer.read(&pointer.at) {
                Ok(current) => classify(current.as_deref(), &pointer.content),
                Err(_) => Registration::Unreadable,
            };
            (pointer.target, registration)
        })
        .collect())
}

/// One thing that did not work, by code. Never a path or a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub target: Option<Target>,
    pub code: &'static str,
}

/// What a call did, in counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Files and pointers written or removed.
    pub written: usize,
    /// Already as they should be, so not touched.
    pub unchanged: usize,
    /// Browsers not on this computer, so not touched.
    pub not_present: usize,
    pub failures: Vec<Failure>,
}

impl Report {
    fn fail(&mut self, target: Option<Target>, code: &'static str) {
        self.failures.push(Failure { target, code });
    }
}

/// Write what differs. Under the flag, keep what each pointer held before.
///
/// A pointer whose earlier value could not be kept is not written: a
/// registration that could not be undone is not made.
///
/// **Only when the helper is there.** A registration names `koru-clip` beside
/// this executable, so without it nothing is written, on every platform and in
/// either form.
pub fn register(setup: &Setup, writer: &mut impl Writer) -> Result<Report, Skipped> {
    let entries = entries(setup)?;
    if !writer.exists(&Location::File(setup.helper.clone())) {
        return Err(Skipped::NoHelper);
    }
    Ok(write_entries(&entries, &setup.root, writer))
}

fn write_entries(entries: &Entries, root: &Path, writer: &mut impl Writer) -> Report {
    let mut report = Report::default();
    for (at, content) in &entries.root_files {
        match writer.read(at) {
            Ok(Some(current)) if current == *content => report.unchanged += 1,
            Ok(_) => match writer.write(at, Some(content)) {
                Ok(()) => report.written += 1,
                Err(_) => report.fail(None, "root_write"),
            },
            Err(_) => report.fail(None, "root_read"),
        }
    }
    if !report.failures.is_empty() {
        // Pointing a browser at a manifest or launcher that is not there would
        // turn "not installed" into "broken".
        return report;
    }
    for pointer in &entries.pointers {
        let target = Some(pointer.target);
        if !pointer.when.as_ref().is_none_or(|when| writer.exists(when)) {
            report.not_present += 1;
            continue;
        }
        let current = match writer.read(&pointer.at) {
            Ok(current) => current,
            Err(_) => {
                report.fail(target, "pointer_read");
                continue;
            }
        };
        if classify(current.as_deref(), &pointer.content) == Registration::ThisRoot {
            // Kept as it is, and so is anything kept from before it: a run
            // that ended without restoring left both behind.
            report.unchanged += 1;
            continue;
        }
        if entries.mode == Mode::Asked {
            let kept = Location::File(before(root, &pointer.at));
            if writer
                .write(&kept, Some(&encode_before(current.as_deref())))
                .is_err()
            {
                report.fail(target, "before_write");
                continue;
            }
        }
        match writer.write(&pointer.at, Some(&pointer.content)) {
            Ok(()) => report.written += 1,
            Err(_) => report.fail(target, "pointer_write"),
        }
    }
    report
}

/// Put back what this root's registration replaced, where the pointer still
/// holds what this root wrote; anything changed since is left alone. Only a
/// registration under the flag keeps anything, so for any other this does
/// nothing.
pub fn restore(setup: &Setup, writer: &mut impl Writer) -> Result<Report, Skipped> {
    Ok(restore_entries(&entries(setup)?, &setup.root, writer))
}

fn restore_entries(entries: &Entries, root: &Path, writer: &mut impl Writer) -> Report {
    let mut report = Report::default();
    if entries.mode != Mode::Asked {
        return report;
    }
    for pointer in &entries.pointers {
        let target = Some(pointer.target);
        let kept = Location::File(before(root, &pointer.at));
        let prior = match writer.read(&kept) {
            Ok(Some(bytes)) => match decode_before(&bytes) {
                Some(prior) => prior,
                None => {
                    report.fail(target, "before_unreadable");
                    continue;
                }
            },
            // Never written by this root: not ours to touch.
            Ok(None) => continue,
            Err(_) => {
                report.fail(target, "before_read");
                continue;
            }
        };
        match writer.read(&pointer.at) {
            Ok(current)
                if classify(current.as_deref(), &pointer.content) == Registration::ThisRoot =>
            {
                if writer.write(&pointer.at, prior.as_deref()).is_err() {
                    report.fail(target, "restore_write");
                    continue;
                }
                report.written += 1;
            }
            Ok(_) => report.unchanged += 1,
            Err(_) => {
                report.fail(target, "pointer_read");
                continue;
            }
        }
        if writer.write(&kept, None).is_err() {
            report.fail(target, "before_remove");
        }
    }
    report
}

/// Remove this build's registration, for the uninstaller
/// (`koru-agent unregister-browser-hosts`). Only a pointer that holds exactly
/// what this build writes is removed, and then the manifest it pointed at, if
/// it is still exactly what this build wrote and every pointer came away:
/// what install wrote, and nothing else. Under the flag this is [`restore`].
pub fn unregister(setup: &Setup, writer: &mut impl Writer) -> Result<Report, Skipped> {
    let entries = entries(setup)?;
    Ok(if entries.mode == Mode::Asked {
        restore_entries(&entries, &setup.root, writer)
    } else {
        remove_entries(&entries, writer)
    })
}

fn remove_entries(entries: &Entries, writer: &mut impl Writer) -> Report {
    let mut report = Report::default();
    remove_pointers(entries, writer, &mut report);
    if !report.failures.is_empty() {
        // A pointer that could not be read or removed may still name the
        // manifest: removing it would turn "registered" into "broken".
        return report;
    }
    for (at, content) in &entries.root_files {
        match writer.read(at) {
            Ok(Some(current)) if current == *content => match writer.write(at, None) {
                Ok(()) => report.written += 1,
                Err(_) => report.fail(None, "root_remove"),
            },
            Ok(_) => report.unchanged += 1,
            Err(_) => report.fail(None, "root_read"),
        }
    }
    report
}

fn remove_pointers(entries: &Entries, writer: &mut impl Writer, report: &mut Report) {
    for pointer in &entries.pointers {
        let target = Some(pointer.target);
        match writer.read(&pointer.at) {
            Ok(current)
                if classify(current.as_deref(), &pointer.content) == Registration::ThisRoot =>
            {
                match writer.write(&pointer.at, None) {
                    Ok(()) => report.written += 1,
                    Err(_) => report.fail(target, "pointer_remove"),
                }
            }
            Ok(_) => report.unchanged += 1,
            Err(_) => report.fail(target, "pointer_read"),
        }
    }
}

/// The kept value: a line saying whether there was one, then its bytes.
fn encode_before(prior: Option<&[u8]>) -> Vec<u8> {
    match prior {
        None => b"absent\n".to_vec(),
        Some(bytes) => {
            let mut kept = b"present\n".to_vec();
            kept.extend_from_slice(bytes);
            kept
        }
    }
}

fn decode_before(kept: &[u8]) -> Option<Option<Vec<u8>>> {
    if kept == b"absent\n" {
        Some(None)
    } else {
        kept.strip_prefix(b"present\n")
            .map(|bytes| Some(bytes.to_vec()))
    }
}

/// Registration running on its own thread, off the window's frame loop and the
/// Agent's event loop. Dropping it leaves the registration in place.
pub struct Started {
    worker: Option<JoinHandle<Option<Setup>>>,
}

/// Register, at start, on a worker. Failures log a code once and never block
/// the start.
pub fn start(root: PathBuf, explicit_root: bool) -> Started {
    let worker = std::thread::Builder::new()
        .name("koru browser host registration".into())
        .spawn(move || {
            let setup = match Setup::from_environment(&root, explicit_root) {
                Ok(setup) => setup,
                Err(_) => {
                    log_failure(&root, "no_executable", 1);
                    return None;
                }
            };
            match register(&setup, &mut NativeWriter) {
                Ok(report) => {
                    if let Some(first) = report.failures.first() {
                        log_failure(&root, first.code, report.failures.len());
                    }
                    (setup.mode() == Ok(Mode::Asked)).then_some(setup)
                }
                Err(skipped) => {
                    if skipped.is_failure() {
                        log_failure(&root, skipped.code(), 1);
                    }
                    None
                }
            }
        });
    match worker {
        Ok(worker) => Started {
            worker: Some(worker),
        },
        Err(_) => {
            tracing::warn!(
                target: "koru::browser_host",
                code = "no_thread",
                "browser registration did not start"
            );
            Started { worker: None }
        }
    }
}

impl Started {
    /// At a clean exit: wait for the registration, then put back what it
    /// replaced, where nothing has changed it since.
    pub fn finish(mut self) {
        let Some(setup) = self
            .worker
            .take()
            .and_then(|worker| worker.join().ok().flatten())
        else {
            return;
        };
        if let Ok(report) = restore(&setup, &mut NativeWriter)
            && let Some(first) = report.failures.first()
        {
            log_failure(&setup.root, first.code, report.failures.len());
        }
    }
}

fn log_failure(root: &Path, code: &'static str, failures: usize) {
    tracing::warn!(
        target: "koru::browser_host",
        code,
        failures,
        root = %root.display(),
        "browser registration failed"
    );
}

#[cfg(test)]
mod tests;
