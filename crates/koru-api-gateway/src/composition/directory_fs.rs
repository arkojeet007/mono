// SPDX-License-Identifier: MPL-2.0

//! The desktop filesystem adapter. No traversal follows a linked directory;
//! every operation rechecks the root's native identity and its relative path.

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use koru_api_gateway_core::directory_roots::{
    DirectoryError, DirectoryFs, DirectoryIndexFile, DirectoryResult,
};
use koru_api_wire::directory_roots::*;
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::Read,
    path::{Component, Path, PathBuf},
};

pub(super) struct NativeDirectoryFs;
#[path = "directory_fs/indexing.rs"]
pub(super) mod indexing;
#[path = "directory_fs/reparse.rs"]
mod reparse;
use reparse::{linked_handle, linked_path};
#[path = "directory_fs/paths.rs"]
mod paths;
use paths::held_path;
#[path = "directory_fs/mutations.rs"]
pub(super) mod mutations;
#[path = "directory_fs/writes.rs"]
pub(super) mod writes;
const MAX_TEXT_BYTES: u64 = koru_api_wire::directory_roots::MAX_TEXT_BYTES as u64;
const MAX_TEXT_LINES: usize = koru_api_wire::directory_roots::MAX_TEXT_LINES;
const MAX_IGNORE_BYTES: u64 = 1024 * 1024;

fn io_error(error: std::io::Error) -> DirectoryError {
    DirectoryError::new(
        if error.kind() == std::io::ErrorKind::NotFound {
            "not_found"
        } else {
            "filesystem_error"
        },
        error.to_string(),
    )
}
fn path(value: &DirectoryPath) -> DirectoryResult<PathBuf> {
    let path = value
        .to_path_buf()
        .map_err(|error| DirectoryError::new("invalid_request", error.to_string()))?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        if path.as_os_str().encode_wide().any(|c| c == 0) {
            return Err(DirectoryError::new("invalid_request", "NUL in path"));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        if path.as_os_str().as_bytes().contains(&0) {
            return Err(DirectoryError::new("invalid_request", "NUL in path"));
        }
    }
    Ok(path)
}

#[cfg(windows)]
fn identity(path: &Path) -> DirectoryResult<String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
    };
    let file = OpenOptions::new()
        .access_mode(0)
        .share_mode(7)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL)
        .open(path)
        .map_err(io_error)?;
    file_identity(&file)
}
#[cfg(windows)]
fn file_identity(file: &File) -> DirectoryResult<String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // SAFETY: live borrowed handle and writable output of the documented size.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(io_error(std::io::Error::last_os_error()));
    }
    let info = unsafe { info.assume_init() };
    Ok(format!(
        "win:{}:{:08x}{:08x}",
        info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
    ))
}
#[cfg(unix)]
fn file_identity(file: &File) -> DirectoryResult<String> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().map_err(io_error)?;
    Ok(format!("unix:{}:{}", meta.dev(), meta.ino()))
}
#[cfg(unix)]
fn identity(path: &Path) -> DirectoryResult<String> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(path).map_err(io_error)?;
    Ok(format!("unix:{}:{}", meta.dev(), meta.ino()))
}

fn directory_identity(path: &Path) -> DirectoryResult<DirectoryRootIdentity> {
    let object_key = identity(path)?;
    let ancestor_keys = path
        .ancestors()
        .skip(1)
        .map(identity)
        .collect::<DirectoryResult<Vec<_>>>()?;
    Ok(DirectoryRootIdentity {
        object_key,
        ancestor_keys,
    })
}

/// When the entry last changed, as the metadata a listing already read
/// says. No second read of the disk; `None` where the platform gives none.
fn modified_ms(meta: &Metadata) -> Option<i64> {
    let since = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    i64::try_from(since.as_millis()).ok()
}

fn local(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // OFFLINE, RECALL_ON_OPEN, RECALL_ON_DATA_ACCESS. Metadata inspection
        // itself does not read file data or request placeholder hydration.
        reparse::locally_available(meta.file_attributes())
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

fn linked(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Metadata alone has no tag. Callers that permit Cloud Files must use
        // linked_path/linked_handle; mutation staging remains conservative.
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    false
}

/// Windows denies rename/unlink of these handles for the duration of one
/// operation. Holding every ancestor closes the check/open replacement gap.
#[cfg(windows)]
fn hold_directory(path: &Path) -> DirectoryResult<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    let file = OpenOptions::new()
        .access_mode(0)
        .share_mode(3)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)
        .map_err(io_error)?;
    let meta = file.metadata().map_err(io_error)?;
    if !meta.is_dir() || linked_handle(&file, &meta)? {
        return Err(DirectoryError::new(
            "unsupported_file",
            "Linked folders must be opened in their app",
        ));
    }
    // Before any child path or .gitignore lookup, refuse a parent whose
    // namespace may need remote population. A Cloud tag alone is not enough.
    if !local(&meta) {
        return Err(DirectoryError::new(
            "directory_unavailable",
            "Folder is not locally available",
        ));
    }
    Ok(file)
}
#[cfg(not(windows))]
fn hold_directory(_path: &Path) -> DirectoryResult<File> {
    Err(DirectoryError::new(
        "capability_unavailable",
        "Safe native directory access is not available on this platform yet",
    ))
}

fn open_text(path: &Path) -> DirectoryResult<File> {
    open_text_mode(path, true)
}

fn open_background_text(path: &Path) -> DirectoryResult<File> {
    if !local(&fs::symlink_metadata(path).map_err(io_error)?) {
        return Err(DirectoryError::new(
            "directory_unavailable",
            "The file is not locally available",
        ));
    }
    let file = open_text_mode(path, false)?;
    if !local(&file.metadata().map_err(io_error)?) {
        return Err(DirectoryError::new(
            "directory_unavailable",
            "The file is not locally available",
        ));
    }
    Ok(file)
}

fn open_text_mode(path: &Path, allow_hydration: bool) -> DirectoryResult<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        options.share_mode(1).custom_flags(
            FILE_FLAG_OPEN_REPARSE_POINT
                | if allow_hydration {
                    0
                } else {
                    FILE_FLAG_OPEN_NO_RECALL
                },
        );
    }
    #[cfg(not(windows))]
    let _ = allow_hydration;
    let file = options.open(path).map_err(io_error)?;
    let meta = file.metadata().map_err(io_error)?;
    if !meta.is_file() || linked_handle(&file, &meta)? {
        return Err(DirectoryError::new(
            "unsupported_file",
            "Open linked items in their app",
        ));
    }
    Ok(file)
}

fn root_path(root: &DirectoryRoot) -> DirectoryResult<PathBuf> {
    let base = path(&root.path)?;
    if identity(&base)? != root.identity.object_key {
        return Err(DirectoryError::new(
            "directory_root_unavailable",
            "The folder at this location is not the attached folder",
        ));
    }
    Ok(base)
}

#[cfg(windows)]
fn unsafe_windows_component(name: &std::ffi::OsStr) -> bool {
    use std::os::windows::ffi::OsStrExt;
    if name.encode_wide().any(|unit| unit == b':' as u16) {
        return true;
    }
    let name = name.to_string_lossy();
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

struct Rules(Vec<Gitignore>);
impl Rules {
    fn add(&mut self, directory: &Path) -> DirectoryResult<()> {
        let ignore_path = directory.join(".gitignore");
        let meta = match fs::symlink_metadata(&ignore_path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(io_error(error)),
        };
        if !meta.is_file() || !local(&meta) || linked_path(&ignore_path, &meta)? {
            return Err(DirectoryError::new(
                "directory_unavailable",
                "Cannot safely read this folder's .gitignore",
            ));
        }
        if meta.len() > MAX_IGNORE_BYTES {
            return Err(DirectoryError::new(
                "directory_unavailable",
                ".gitignore is too large to read safely",
            ));
        }
        let mut bytes = Vec::new();
        let file = open_background_text(&ignore_path)?;
        if !local(&file.metadata().map_err(io_error)?) {
            return Err(DirectoryError::new(
                "directory_unavailable",
                ".gitignore is not locally available",
            ));
        }
        file.take(MAX_IGNORE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        if bytes.len() as u64 > MAX_IGNORE_BYTES {
            return Err(DirectoryError::new(
                "directory_unavailable",
                ".gitignore grew beyond its read limit",
            ));
        }
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| DirectoryError::new("directory_unavailable", ".gitignore is not UTF-8"))?;
        let mut builder = GitignoreBuilder::new(directory);
        for line in text.trim_start_matches('\u{feff}').lines() {
            builder
                .add_line(Some(ignore_path.clone()), line)
                .map_err(|_| {
                    DirectoryError::new("directory_unavailable", "Could not parse .gitignore rules")
                })?;
        }
        self.0.push(builder.build().map_err(|_| {
            DirectoryError::new("directory_unavailable", "Could not build .gitignore rules")
        })?);
        Ok(())
    }
    fn excluded(&self, path: &Path, directory: bool) -> bool {
        if path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'))
        {
            return true;
        }
        for rules in self.0.iter().rev() {
            let result = rules.matched(path, directory);
            if result.is_ignore() {
                return true;
            }
            if result.is_whitelist() {
                return false;
            }
        }
        false
    }
}

/// Check each component before going farther. An excluded or linked ancestor
/// cannot be escaped by requesting its descendant directly through the API.
fn checked(
    root: &DirectoryRoot,
    relative: &DirectoryPath,
    allow_final_link: bool,
) -> DirectoryResult<(PathBuf, Rules, Vec<File>)> {
    let mut current = root_path(root)?;
    let mut guards = Vec::new();
    for ancestor in current.ancestors().collect::<Vec<_>>().into_iter().rev() {
        guards.push(hold_directory(ancestor)?);
    }
    // A rename between the first identity read and taking the guards is a
    // refusal; all subsequent path operations refer to the held directory.
    root_path(root)?;
    let root_guard = guards.last().ok_or_else(|| {
        DirectoryError::new("directory_root_unavailable", "The root could not be held")
    })?;
    if file_identity(root_guard)? != root.identity.object_key {
        return Err(DirectoryError::new(
            "directory_root_unavailable",
            "The root changed while opening",
        ));
    }
    current = held_path(root_guard)?;
    let relative = path(relative)?;
    let components: Vec<_> = relative.components().collect();
    if components
        .iter()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(DirectoryError::new(
            "invalid_request",
            "Expected a relative path without traversal",
        ));
    }
    #[cfg(windows)]
    if components
        .iter()
        .any(|part| unsafe_windows_component(part.as_os_str()))
    {
        return Err(DirectoryError::new(
            "invalid_request",
            "Device names and alternate data streams are not directory files",
        ));
    }
    let mut rules = Rules(Vec::new());
    for (index, component) in components.iter().enumerate() {
        rules.add(&current)?;
        // Resolve spelling through the no-follow metadata handle before
        // matching case-sensitive ignore rules or descending. Opening by an
        // alias must never give a different inclusion decision or index key.
        let object = paths::metadata_handle(&current.join(component.as_os_str()))?;
        let meta = object.metadata().map_err(io_error)?;
        let canonical = held_path(&object)?;
        if canonical.parent() != Some(current.as_path()) {
            return Err(DirectoryError::new(
                "directory_root_unavailable",
                "The item changed while resolving its canonical path",
            ));
        }
        if rules.excluded(&canonical, meta.is_dir()) {
            return Err(DirectoryError::new(
                "not_found",
                "This path is excluded from the workspace",
            ));
        }
        let is_link = linked_handle(&object, &meta)?;
        if is_link && !(allow_final_link && index + 1 == components.len()) {
            return Err(DirectoryError::new(
                "unsupported_file",
                "Linked items must be opened in their app",
            ));
        }
        if meta.is_dir() && !is_link {
            let guard = hold_directory(&canonical)?;
            if file_identity(&guard)? != file_identity(&object)? {
                return Err(DirectoryError::new(
                    "directory_root_unavailable",
                    "The folder changed while opening",
                ));
            }
            guards.push(guard);
        }
        if index + 1 != components.len() && (!meta.is_dir() || !local(&meta)) {
            return Err(DirectoryError::new(
                "directory_unavailable",
                "This folder is not locally available",
            ));
        }
        current = canonical;
    }
    Ok((current, rules, guards))
}

impl DirectoryFs for NativeDirectoryFs {
    fn supports_mutations(&self) -> bool {
        cfg!(windows)
    }

    fn inspect_entry(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryEntryInfo> {
        mutations::inspect(root, relative)
    }

    fn create_entry(
        &self,
        root: &DirectoryRoot,
        request: &CreateDirectoryEntry,
    ) -> DirectoryResult<DirectoryEntryInfo> {
        mutations::create(root, request)
    }

    fn rename_entry(
        &self,
        root: &DirectoryRoot,
        request: &RenameDirectoryEntry,
    ) -> DirectoryResult<DirectoryRenameResult> {
        mutations::rename(root, request)
    }

    fn recycle_entry(
        &self,
        root: &DirectoryRoot,
        request: &RecycleDirectoryEntry,
    ) -> DirectoryResult<DirectoryRecycleResult> {
        mutations::recycle(root, request)
    }

    fn read_index_text(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<Option<DirectoryIndexFile>> {
        indexing::read(root, relative)
    }
    fn index_revision(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<String> {
        indexing::current_revision(root, relative)
    }

    fn check_file(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryFile> {
        let (file_path, _, _guards) = checked(root, relative, false)?;
        let mut file = open_background_text(&file_path)?;
        read_handle(&mut file)
    }
    fn save_file(
        &self,
        root: &DirectoryRoot,
        request: &SaveDirectoryFile,
    ) -> DirectoryResult<DirectoryWriteResult> {
        let saved = writes::save(
            root,
            &request.target.relative,
            &request.expected_fingerprint,
            &request.bytes,
        )?;
        Ok(DirectoryWriteResult {
            file: saved.file,
            recovery_paths: saved.recovery_paths,
        })
    }
    fn copy_file(
        &self,
        root: &DirectoryRoot,
        request: &CopyDirectoryFile,
    ) -> DirectoryResult<DirectoryWriteResult> {
        let saved = writes::copy(root, &request.target.relative, &request.bytes)?;
        Ok(DirectoryWriteResult {
            file: saved.file,
            recovery_paths: saved.recovery_paths,
        })
    }
    fn external_path(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryPath> {
        let (path, _, _guards) = checked(root, relative, true)?;
        Ok(DirectoryPath::from_path(&path))
    }
    fn identify(
        &self,
        value: &DirectoryPath,
    ) -> DirectoryResult<(DirectoryPath, DirectoryRootIdentity)> {
        let value = path(value)?;
        if !value.is_absolute() {
            return Err(DirectoryError::new(
                "invalid_request",
                "Folder path must be absolute",
            ));
        }
        let canonical = fs::canonicalize(value).map_err(io_error)?;
        if !fs::metadata(&canonical).map_err(io_error)?.is_dir() {
            return Err(DirectoryError::new("invalid_request", "Choose a folder"));
        }
        let identity = directory_identity(&canonical)?;
        Ok((DirectoryPath::from_path(&canonical), identity))
    }
    fn resolve(
        &self,
        value: &DirectoryPath,
        roots: &[DirectoryRootState],
    ) -> DirectoryResult<ResolvedDirectory> {
        let requested = path(value)?;
        let metadata = fs::symlink_metadata(&requested).map_err(io_error)?;
        let is_directory = fs::metadata(&requested).map_err(io_error)?.is_dir();
        let value = if !is_directory && linked_path(&requested, &metadata)? {
            let parent = requested.parent().ok_or_else(|| {
                DirectoryError::new("invalid_request", "File has no parent folder")
            })?;
            fs::canonicalize(parent).map_err(io_error)?.join(
                requested
                    .file_name()
                    .ok_or_else(|| DirectoryError::new("invalid_request", "File has no name"))?,
            )
        } else {
            fs::canonicalize(requested).map_err(io_error)?
        };
        // Identity matching also handles alternate case, junction aliases and
        // volume spellings. Never enumerate the selected folder here.
        let mut inactive = None;
        for ancestor in value.ancestors().skip(usize::from(!is_directory)) {
            let key = identity(ancestor)?;
            for binding in roots
                .iter()
                .filter(|binding| binding.root.identity.object_key == key)
            {
                let relative = value.strip_prefix(ancestor).expect("ancestor prefix");
                let found = ResolvedDirectory {
                    binding: Some(binding.clone()),
                    relative: DirectoryPath::from_path(relative),
                    is_directory,
                };
                if binding.status == DirectoryRootStatus::Active {
                    return Ok(found);
                }
                if inactive.is_none() {
                    inactive = Some(found);
                }
            }
        }
        if let Some(found) = inactive {
            return Ok(found);
        }
        Ok(ResolvedDirectory {
            binding: None,
            relative: DirectoryPath::from_path(Path::new("")),
            is_directory,
        })
    }
    fn entries(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryListing> {
        let (directory, mut rules, _guards) = checked(root, relative, false)?;
        let unavailable = || {
            DirectoryError::new(
                "directory_unavailable",
                "Folder changed while resolving its canonical path",
            )
        };
        let root_guard = hold_directory(&root_path(root)?)?;
        if file_identity(&root_guard)? != root.identity.object_key {
            return Err(unavailable());
        }
        let base = held_path(&root_guard)?;
        let meta = fs::symlink_metadata(&directory).map_err(io_error)?;
        if !meta.is_dir() || !local(&meta) || linked_path(&directory, &meta)? {
            return Err(DirectoryError::new(
                "directory_unavailable",
                "Folder is not locally available",
            ));
        }
        rules.add(&directory)?;
        let mut entries = Vec::new();
        for entry in fs::read_dir(&directory).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let entry_path = entry.path();
            let meta = fs::symlink_metadata(&entry_path).map_err(io_error)?;
            if rules.excluded(&entry_path, meta.is_dir()) {
                continue;
            }
            let kind = if linked_path(&entry_path, &meta)? {
                DirectoryEntryKind::Link
            } else if meta.is_dir() {
                DirectoryEntryKind::Directory
            } else {
                DirectoryEntryKind::File
            };
            entries.push(DirectoryEntry {
                relative: DirectoryPath::from_path(entry_path.strip_prefix(&base).map_err(
                    |_| {
                        DirectoryError::new(
                            "directory_root_unavailable",
                            "Folder changed while listing",
                        )
                    },
                )?),
                name: entry.file_name().to_string_lossy().into_owned(),
                kind,
                bytes: meta.len(),
                locally_available: local(&meta),
                modified_ms: modified_ms(&meta),
            });
        }
        entries.sort_by(|a, b| {
            (
                a.kind != DirectoryEntryKind::Directory,
                a.name.to_lowercase(),
            )
                .cmp(&(
                    b.kind != DirectoryEntryKind::Directory,
                    b.name.to_lowercase(),
                ))
        });
        Ok(DirectoryListing { entries })
    }
    fn read_file(
        &self,
        root: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryFile> {
        let (file_path, _, _guards) = checked(root, relative, false)?;
        let mut file = open_text(&file_path)?;
        read_handle(&mut file)
    }
}

fn read_handle(file: &mut File) -> DirectoryResult<DirectoryFile> {
    let before = file.metadata().map_err(io_error)?;
    if !before.is_file() || linked_handle(file, &before)? || before.len() > MAX_TEXT_BYTES {
        return Err(DirectoryError::new(
            "unsupported_file",
            "Open this file in its app",
        ));
    }
    // Explicit opening may hydrate a file; background indexing never calls
    // this operation. Limit reads even if another app grows the file.
    let mut bytes = Vec::new();
    (&mut *file)
        .take(MAX_TEXT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| DirectoryError::new("unsupported_file", "Only UTF-8 text can be edited"))?;
    let mut lines = 1;
    let mut previous = '\0';
    for character in text.chars() {
        if matches!(
            character,
            '\r' | '\u{000b}' | '\u{000c}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
        ) || (character == '\n' && previous != '\r')
        {
            lines += 1;
        }
        previous = character;
    }
    if bytes.len() as u64 > MAX_TEXT_BYTES || lines > MAX_TEXT_LINES || text.contains('\0') {
        return Err(DirectoryError::new(
            "unsupported_file",
            "Open this file in its app",
        ));
    }
    // Bind the edit baseline to this exact file, not just equal content.
    // A same-byte replacement by another app is still an external change.
    let metadata = file.metadata().map_err(io_error)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(file_identity(file)?.as_bytes());
    hasher.update(&metadata.len().to_le_bytes());
    let modified = metadata.modified().map_err(io_error)?;
    hasher.update(format!("{modified:?}").as_bytes());
    hasher.update(&bytes);
    let fingerprint = hasher.finalize().to_hex().to_string();
    Ok(DirectoryFile { bytes, fingerprint })
}
