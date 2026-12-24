// SPDX-License-Identifier: MPL-2.0

//! Device-wide entry points, explicitly enabled for one installation. The
//! decision layer accepts captured raw values; it never opens a file/registry.
//! PATH order and every unrelated UTF-16 code unit are preserved. Folder menu
//! ownership is independent of whether another PATH component precedes ours.
//! The file verb is an explicit action, never a default file association.

use std::{collections::BTreeMap, io, path::Path};

pub const PREFERENCES: &str = "Software\\Koru\\DirectoryIntegration\\Preferences";
const RECEIPTS: &str = "Software\\Koru\\DirectoryIntegration\\Installations";
const FOLDERS: [&str; 2] = [
    "Software\\Classes\\Directory\\shell\\Koru.OpenFolder",
    "Software\\Classes\\Directory\\Background\\shell\\Koru.OpenFolder",
];
const FILES: &str = "Software\\Classes\\*\\shell\\Koru.OpenFile";
fn handler_key(index: usize) -> &'static str {
    if index == 2 { FILES } else { FOLDERS[index] }
}
const SZ: u32 = 1;
const EXPAND_SZ: u32 = 2;
const BINARY: u32 = 3;
const DWORD: u32 = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawValue {
    pub kind: u32,
    pub bytes: Vec<u8>,
}

impl RawValue {
    fn text(value: &[u16]) -> Self {
        Self::path_text(SZ, value, true)
    }
    fn string(value: &str) -> Self {
        Self::text(&value.encode_utf16().collect::<Vec<_>>())
    }
    fn path_text(kind: u32, value: &[u16], terminated: bool) -> Self {
        let mut bytes: Vec<_> = value.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        if terminated {
            bytes.extend([0, 0]);
        }
        Self { kind, bytes }
    }
    fn units(&self) -> io::Result<(Vec<u16>, bool)> {
        if !matches!(self.kind, SZ | EXPAND_SZ) || !self.bytes.len().is_multiple_of(2) {
            return Err(invalid(
                "a registry string has an unsupported type or byte length",
            ));
        }
        let mut units: Vec<_> = self
            .bytes
            .chunks_exact(2)
            .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
            .collect();
        let terminated = units.last() == Some(&0);
        if terminated {
            units.pop();
        }
        if units.contains(&0) {
            return Err(invalid("a registry string contains an embedded NUL"));
        }
        Ok((units, terminated))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Location {
    pub key: String,
    pub name: String,
}
fn location(key: &str, name: &str) -> Location {
    Location {
        key: key.into(),
        name: name.into(),
    }
}
fn path_location() -> Location {
    location("Environment", "Path")
}

/// Reads distinguish absence from errors, and writes preserve the raw type.
/// `None` removes only the named value, never another program's subtree.
pub trait Registry {
    fn read(&self, at: &Location) -> io::Result<Option<RawValue>>;
    fn write(&mut self, at: &Location, value: Option<&RawValue>) -> io::Result<()>;
}

#[derive(Clone, Debug)]
pub struct Installation {
    exe: Vec<u16>,
    directory: Vec<u16>,
    channel: String,
    receipt: Location,
    /// The explicit data root an isolated agent runs on. Its menu entries
    /// carry `--root`, so a right-click opens that isolated stack; it never
    /// changes PATH or the channel's preference, which are the installed
    /// build's.
    root: Option<Vec<u16>>,
}

fn normalized(value: &[u16]) -> Vec<u16> {
    let value = if value.len() >= 2
        && value.first() == Some(&(b'"' as u16))
        && value.last() == Some(&(b'"' as u16))
    {
        &value[1..value.len() - 1]
    } else {
        value
    };
    let mut value: Vec<_> = value
        .iter()
        .map(|unit| match *unit {
            47 => 92,
            65..=90 => unit + 32,
            _ => *unit,
        })
        .collect();
    while value.len() > 3 && value.last() == Some(&92) && value.get(value.len() - 2) != Some(&58) {
        value.pop();
    }
    value
}

impl Installation {
    /// Lossless Windows path supplied by the host, not resolved by this model.
    pub fn new(exe: Vec<u16>, channel: &str) -> io::Result<Self> {
        if channel.is_empty()
            || !channel
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(invalid("invalid installation channel"));
        }
        if exe.iter().any(|unit| matches!(*unit, 0 | 34 | 59)) {
            return Err(invalid(
                "the installation path cannot be represented safely in PATH",
            ));
        }
        let absolute = exe.starts_with(&[92, 92])
            || (exe.len() > 2 && exe[1] == 58 && matches!(exe[2], 92 | 47));
        let split = exe
            .iter()
            .rposition(|unit| matches!(*unit, 92 | 47))
            .ok_or_else(|| invalid("the installation path has no directory"))?;
        if !absolute
            || normalized(&exe[split + 1..]) != "koru.exe".encode_utf16().collect::<Vec<_>>()
        {
            return Err(invalid(
                "directory integration needs an absolute koru.exe path",
            ));
        }
        let directory = exe[..split + usize::from(split > 0 && exe[split - 1] == 58)].to_vec();
        let key: Vec<_> = normalized(&exe)
            .iter()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        let digest = blake3::hash(&key).to_hex();
        Ok(Self {
            exe,
            directory,
            channel: channel.into(),
            receipt: location(&format!("{RECEIPTS}\\{digest}"), "Path"),
            root: None,
        })
    }

    /// This installation as an agent with an explicit `--root` runs it.
    ///
    /// The root is written inside quotes, so it may not hold a quote or a
    /// NUL, and must be absolute; a trailing separator is dropped, because
    /// `\"` would escape the closing quote (a drive root keeps `\.`).
    pub fn with_root(mut self, root: Vec<u16>) -> io::Result<Self> {
        if root.iter().any(|unit| matches!(*unit, 0 | 34)) {
            return Err(invalid(
                "the data root cannot be represented safely in a menu command",
            ));
        }
        let mut root = root;
        while root.last().is_some_and(|unit| matches!(*unit, 92 | 47)) {
            root.pop();
        }
        let absolute = root.starts_with(&[92, 92]) || (root.len() >= 2 && root[1] == 58);
        if !absolute {
            return Err(invalid("the data root must be an absolute path"));
        }
        if root.len() == 2 {
            root.extend([92, 46]);
        }
        self.root = Some(root);
        Ok(self)
    }

    /// `"<exe>"`, and ` --root "<root>"` for an isolated agent.
    fn launcher(&self) -> Vec<u16> {
        let mut command = vec![34];
        command.extend(&self.exe);
        command.push(34);
        if let Some(root) = &self.root {
            command.extend(" --root \"".encode_utf16());
            command.extend(root);
            command.push(34);
        }
        command
    }

    fn command(&self, background: bool) -> RawValue {
        let mut command = self.launcher();
        command.extend(
            if background {
                " -- \"%V\\.\""
            } else {
                " -- \"%1\\.\""
            }
            .encode_utf16(),
        );
        RawValue::text(&command)
    }
    /// Every value a handler key holds for this installation. `KoruRoot` is
    /// `None` for an installed build, which is how enabling one removes the
    /// root an isolated agent left there.
    fn fields(&self, index: usize) -> Vec<(Location, Option<RawValue>)> {
        let root = handler_key(index);
        vec![
            (
                location(root, ""),
                Some(RawValue::string(if index == 2 {
                    "Open with Koru"
                } else {
                    "Open in Koru"
                })),
            ),
            (
                location(root, "MultiSelectModel"),
                Some(RawValue::string("Single")),
            ),
            (location(root, "KoruOwner"), Some(RawValue::text(&self.exe))),
            (
                location(root, "KoruChannel"),
                Some(RawValue::string(&self.channel)),
            ),
            (
                location(root, "KoruRoot"),
                self.root.as_deref().map(RawValue::text),
            ),
            (
                location(&format!("{root}\\command"), ""),
                Some(self.handler_command(index)),
            ),
        ]
    }
    fn handler_command(&self, index: usize) -> RawValue {
        if index != 2 {
            return self.command(index == 1);
        }
        // A regular file cannot end in a separator. Unlike folder commands it
        // needs no appended dot, which would change the target's meaning.
        let mut command = self.launcher();
        command.extend(" -- \"%1\"".encode_utf16());
        RawValue::text(&command)
    }
    fn locations(&self) -> Vec<Location> {
        let mut locations = vec![
            path_location(),
            self.receipt.clone(),
            location(PREFERENCES, &self.channel),
        ];
        for index in 0..3 {
            locations.extend(self.fields(index).into_iter().map(|(at, _)| at));
        }
        locations
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handler {
    Absent,
    ThisBuild,
    Other { channel: String, executable: String },
    Foreign,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub path_present: bool,
    pub path_owned: bool,
    /// False for an agent with an explicit root, which only owns the menus:
    /// PATH is the installed build's, so it is neither needed nor owned.
    pub path_needed: bool,
    pub folders: [Handler; 2],
    pub file: Handler,
}
impl State {
    pub fn enabled(&self) -> bool {
        (self.path_present || !self.path_needed)
            && self
                .folders
                .iter()
                .all(|owner| *owner == Handler::ThisBuild)
            && self.file == Handler::ThisBuild
    }
    pub fn owns_anything(&self) -> bool {
        self.path_owned
            || self.folders.contains(&Handler::ThisBuild)
            || self.file == Handler::ThisBuild
    }
    pub fn handlers(&self) -> [&Handler; 3] {
        [&self.folders[0], &self.folders[1], &self.file]
    }
}

#[derive(Clone, Debug)]
pub struct Snapshot(BTreeMap<Location, Option<RawValue>>);
impl Snapshot {
    pub fn capture(registry: &impl Registry, installation: &Installation) -> io::Result<Self> {
        let mut values = BTreeMap::new();
        for at in installation.locations() {
            values.insert(at.clone(), registry.read(&at)?);
        }
        Ok(Self(values))
    }
    fn get(&self, at: &Location) -> Option<&RawValue> {
        self.0.get(at).and_then(Option::as_ref)
    }
    fn path(&self) -> io::Result<(Vec<u16>, u32, bool)> {
        match self.get(&path_location()) {
            Some(raw) => raw
                .units()
                .map(|(value, terminated)| (value, raw.kind, terminated)),
            None => Ok((Vec::new(), SZ, true)),
        }
    }
    fn receipt(&self, installation: &Installation) -> io::Result<Option<bool>> {
        let Some(raw) = self.get(&installation.receipt) else {
            return Ok(None);
        };
        if raw.kind != BINARY || raw.bytes.len() < 2 || raw.bytes[0] != 1 || raw.bytes[1] > 1 {
            return Err(invalid(
                "the PATH ownership receipt is unreadable or newer than this build",
            ));
        }
        let held = RawValue {
            kind: SZ,
            bytes: raw.bytes[2..].to_vec(),
        }
        .units()?
        .0;
        if normalized(&held) != normalized(&installation.directory) {
            return Err(invalid(
                "the PATH ownership receipt names another directory",
            ));
        }
        Ok(Some(raw.bytes[1] == 1))
    }
    pub fn state(&self, installation: &Installation) -> io::Result<State> {
        let (path, _, _) = self.path()?;
        let path_present = path
            .split(|unit| *unit == 59)
            .any(|part| normalized(part) == normalized(&installation.directory));
        let path_needed = installation.root.is_none();
        let path_owned = path_needed && self.receipt(installation)?.is_some() && path_present;
        let handler = |index| {
            let root = handler_key(index);
            let command = self.get(&location(&format!("{root}\\command"), ""));
            if command.is_none() {
                return Handler::Absent;
            }
            let owner = self
                .get(&location(root, "KoruOwner"))
                .and_then(|raw| raw.units().ok());
            let channel = self
                .get(&location(root, "KoruChannel"))
                .and_then(|raw| raw.units().ok());
            let (Some((owner, _)), Some((channel, _))) = (owner, channel) else {
                return Handler::Foreign;
            };
            let Ok(other) = Installation::new(owner.clone(), &String::from_utf16_lossy(&channel))
            else {
                return Handler::Foreign;
            };
            // An isolated agent's entry names its root beside its owner.
            let other = match self.get(&location(root, "KoruRoot")) {
                None => other,
                Some(raw) => match raw.units().and_then(|(units, _)| other.with_root(units)) {
                    Ok(other) => other,
                    Err(_) => return Handler::Foreign,
                },
            };
            if command != Some(&other.handler_command(index)) {
                return Handler::Foreign;
            }
            let same_root = match (&other.root, &installation.root) {
                (None, None) => true,
                (Some(a), Some(b)) => normalized(a) == normalized(b),
                _ => false,
            };
            if normalized(&owner) == normalized(&installation.exe)
                && other.channel == installation.channel
                && same_root
            {
                Handler::ThisBuild
            } else {
                let mut executable = String::from_utf16_lossy(&owner);
                if let Some(root) = &other.root {
                    executable.push_str(" --root ");
                    executable.push_str(&String::from_utf16_lossy(root));
                }
                Handler::Other {
                    channel: other.channel,
                    executable,
                }
            }
        };
        Ok(State {
            path_present,
            path_owned,
            path_needed,
            folders: std::array::from_fn(handler),
            file: handler(2),
        })
    }
}

#[derive(Clone, Debug)]
struct Change {
    at: Location,
    before: Option<RawValue>,
    after: Option<RawValue>,
}
#[derive(Clone, Debug)]
pub struct Plan {
    changes: Vec<Change>,
    guards: Snapshot,
}

impl Plan {
    /// Uninstall removes owned entries without changing a prior explicit choice.
    pub fn prepare_cleanup(
        snapshot: &Snapshot,
        installation: &Installation,
        machine_owned: bool,
    ) -> io::Result<Self> {
        let mut plan = Self::prepare(snapshot, installation, false, machine_owned)?;
        let preference = location(PREFERENCES, &installation.channel);
        plan.changes.retain(|change| change.at != preference);
        Ok(plan)
    }
    /// `machine_owned` is checked before inspecting even the captured data.
    pub fn prepare(
        snapshot: &Snapshot,
        installation: &Installation,
        enabled: bool,
        machine_owned: bool,
    ) -> io::Result<Self> {
        if !machine_owned {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "an explicit --root agent cannot change installed integration",
            ));
        }
        let state = snapshot.state(installation)?;
        let (mut path, kind, terminated) = snapshot.path()?;
        let receipt = snapshot.receipt(installation)?;
        let mut plan = Self {
            changes: Vec::new(),
            guards: snapshot.clone(),
        };
        let mut change = |at: Location, after: Option<RawValue>| {
            let before = snapshot.get(&at).cloned();
            if before != after {
                plan.changes.push(Change { at, before, after });
            }
        };
        if enabled {
            if state.handlers().contains(&&Handler::Foreign) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "a right-click menu entry was changed outside Koru; it was left untouched",
                ));
            }
            if state.path_needed && !state.path_present {
                if kind == EXPAND_SZ && installation.directory.contains(&37) {
                    return Err(invalid(
                        "a literal percent in this installation path cannot be added to expandable PATH",
                    ));
                }
                if !path.is_empty() {
                    path.push(59);
                }
                path.extend(&installation.directory);
                change(
                    path_location(),
                    Some(RawValue::path_text(kind, &path, terminated)),
                );
                let mut bytes = vec![1, u8::from(snapshot.get(&path_location()).is_none())];
                bytes.extend(RawValue::path_text(SZ, &installation.directory, false).bytes);
                change(
                    installation.receipt.clone(),
                    Some(RawValue {
                        kind: BINARY,
                        bytes,
                    }),
                );
            }
            for index in 0..3 {
                for (at, value) in installation.fields(index) {
                    change(at, value);
                }
            }
        } else {
            // PATH is the installed build's: an isolated agent leaves it.
            if let Some(was_absent) = receipt.filter(|_| state.path_needed) {
                let parts: Vec<_> = path.split(|unit| *unit == 59).collect();
                let matches: Vec<_> = parts
                    .iter()
                    .enumerate()
                    .filter(|(_, part)| normalized(part) == normalized(&installation.directory))
                    .map(|(index, _)| index)
                    .collect();
                if matches.len() > 1 {
                    return Err(invalid(
                        "PATH has duplicate matching entries; ownership is ambiguous, so nothing was removed",
                    ));
                }
                if let Some(remove) = matches.first() {
                    let kept: Vec<_> = parts
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| index != remove)
                        .map(|(_, part)| *part)
                        .collect();
                    let joined = kept.join(&59);
                    let value = if joined.is_empty() && was_absent {
                        None
                    } else {
                        Some(RawValue::path_text(kind, &joined, terminated))
                    };
                    change(path_location(), value);
                }
                change(installation.receipt.clone(), None);
            }
            for (index, owner) in state.handlers().into_iter().enumerate() {
                if *owner == Handler::ThisBuild {
                    for (at, expected) in installation.fields(index) {
                        // Preserve a label/metadata value somebody edited independently.
                        if at.key.ends_with("\\command")
                            || at.name == "KoruOwner"
                            || at.name == "KoruRoot"
                            || snapshot.get(&at) == expected.as_ref()
                        {
                            change(at, None);
                        }
                    }
                }
            }
        }
        // The channel's remembered choice is the installed build's too.
        if state.path_needed {
            change(
                location(PREFERENCES, &installation.channel),
                Some(RawValue {
                    kind: DWORD,
                    bytes: u32::from(enabled).to_le_bytes().to_vec(),
                }),
            );
        }
        Ok(plan)
    }

    pub fn apply(&self, registry: &mut impl Registry) -> io::Result<()> {
        for (at, before) in &self.guards.0 {
            if &registry.read(at)? != before {
                return Err(changed());
            }
        }
        for (index, change) in self.changes.iter().enumerate() {
            let result = registry.read(&change.at).and_then(|current| {
                if current != change.before {
                    Err(changed())
                } else {
                    registry.write(&change.at, change.after.as_ref())
                }
            });
            if let Err(error) = result {
                let mut rollback_failed = false;
                for prior in self.changes[..=index].iter().rev() {
                    match registry.read(&prior.at) {
                        Ok(current) if current == prior.after => {
                            rollback_failed |=
                                registry.write(&prior.at, prior.before.as_ref()).is_err();
                        }
                        Ok(current) if current == prior.before => {}
                        _ => rollback_failed = true,
                    }
                }
                return Err(io::Error::new(
                    error.kind(),
                    format!(
                        "integration update failed: {error}{}",
                        if rollback_failed {
                            "; some changes could not be rolled back; inspect integration before retrying"
                        } else {
                            "; earlier changes were rolled back"
                        }
                    ),
                ));
            }
        }
        Ok(())
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn changed() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "registration changed while preparing the update; retry",
    )
}

#[cfg(windows)]
fn installation(exe: &Path, channel: &str, root: Option<&Path>) -> io::Result<Installation> {
    use std::os::windows::ffi::OsStrExt;
    let installation = Installation::new(exe.as_os_str().encode_wide().collect(), channel)?;
    match root {
        Some(root) => installation.with_root(root.as_os_str().encode_wide().collect()),
        None => Ok(installation),
    }
}

/// The integration as `exe` sees it; `root` is the agent's explicit data
/// root, whose entries carry `--root` and who owns no PATH entry.
pub fn state(exe: &Path, channel: &str, root: Option<&Path>) -> io::Result<State> {
    #[cfg(windows)]
    {
        let installation = installation(exe, channel, root)?;
        Snapshot::capture(
            &super::platform::directory::NativeRegistry::default(),
            &installation,
        )?
        .state(&installation)
    }
    #[cfg(not(windows))]
    {
        let _ = (exe, channel, root);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "directory integration is currently supported on Windows",
        ))
    }
}

/// Turn the menus (and, for an installed build, PATH) on or off. With a
/// `root`, the menus open that isolated stack and PATH is left alone.
pub fn set_enabled(
    exe: &Path,
    channel: &str,
    root: Option<&Path>,
    enabled: bool,
) -> io::Result<State> {
    update(exe, channel, root, Some(enabled), true)
}

/// Ownership-aware uninstall cleanup; the channel's explicit preference survives.
pub fn cleanup(exe: &Path, channel: &str, machine_owned: bool) -> io::Result<State> {
    update(exe, channel, None, None, machine_owned)
}

fn update(
    exe: &Path,
    channel: &str,
    root: Option<&Path>,
    enabled: Option<bool>,
    machine_owned: bool,
) -> io::Result<State> {
    if !machine_owned {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "an explicit --root agent cannot change installed integration",
        ));
    }
    #[cfg(windows)]
    {
        let _guard = super::platform::directory::UpdateGuard::acquire()?;
        let installation = installation(exe, channel, root)?;
        let mut registry = super::platform::directory::NativeRegistry::default();
        let snapshot = Snapshot::capture(&registry, &installation)?;
        let plan = match enabled {
            Some(enabled) => Plan::prepare(&snapshot, &installation, enabled, true)?,
            None => Plan::prepare_cleanup(&snapshot, &installation, true)?,
        };
        plan.apply(&mut registry)?;
        super::platform::directory::notify_shell();
        Snapshot::capture(&registry, &installation)?.state(&installation)
    }
    #[cfg(not(windows))]
    {
        let _ = (exe, channel, root, enabled);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "directory integration is currently supported on Windows",
        ))
    }
}

#[cfg(test)]
mod tests;
