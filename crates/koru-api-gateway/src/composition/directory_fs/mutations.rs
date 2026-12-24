// SPDX-License-Identifier: MPL-2.0

//! Collision-refusing creation and handle-bound rename. Recycling is kept
//! apart in [`recycle`]: Shell's pathname-based deletion does not preserve the
//! held source-object identity (see directory-workspaces VERIFICATION, I4),
//! and that file says what is done about it.
//!
//! All native calls run on the existing blocking worker. A rename keeps every
//! validated ancestor and a DELETE-capable source handle alive through the
//! exclusive publication. A failed/ambiguous creation never removes a pathname.

use super::*;

#[path = "mutations/recycle.rs"]
mod recycle;
#[cfg(test)]
#[path = "mutations/tests.rs"]
mod tests;
pub(super) use recycle::recycle;

fn beneath(root: &Path, item: &Path, allow_root: bool) -> DirectoryResult<DirectoryPath> {
    let relative = item.strip_prefix(root).map_err(|_| changed())?;
    if (!allow_root && relative.as_os_str().is_empty())
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(changed());
    }
    Ok(DirectoryPath::from_path(relative))
}

fn canonical_relative(root: &DirectoryRoot, file: &File) -> DirectoryResult<DirectoryPath> {
    let root_file = hold_directory(&root_path(root)?)?;
    if file_identity(&root_file)? != root.identity.object_key {
        return Err(changed());
    }
    beneath(&held_path(&root_file)?, &held_path(file)?, false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MutationPoint {
    BeforeCreate,
    Created,
    BeforeRename,
    Renamed,
}

fn invalid(message: &str) -> DirectoryError {
    DirectoryError::new("invalid_request", message)
}
fn changed() -> DirectoryError {
    DirectoryError::new("changed_on_disk", "The item changed; refresh and try again")
}
fn ambiguous_creation() -> DirectoryError {
    DirectoryError::new(
        "creation_unconfirmed",
        "The item may have been created, but its current state could not be verified. Refresh the folder before trying again.",
    )
}
fn ambiguous_rename() -> DirectoryError {
    DirectoryError::new(
        "rename_unconfirmed",
        "The item was renamed, but its current state could not be confirmed. Refresh the folder.",
    )
}
#[cfg(not(windows))]
fn unavailable() -> DirectoryError {
    DirectoryError::new(
        "capability_unavailable",
        "Safe native file creation and rename are unavailable on this platform",
    )
}

/// The root itself is a binding, never a mutation target. Existing ancestor
/// paths are checked separately, so only the final component is a new name.
fn relative_path(relative: &DirectoryPath) -> DirectoryResult<PathBuf> {
    let relative = path(relative)?;
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(invalid("Expected a file or folder below the attached root"));
    }
    #[cfg(windows)]
    if relative
        .components()
        .any(|part| unsafe_windows_component(part.as_os_str()))
    {
        return Err(invalid(
            "Device names and alternate streams are not workspace items",
        ));
    }
    Ok(relative)
}

struct Parent {
    path: PathBuf,
    rules: Rules,
    _guards: Vec<File>,
}

fn parent(root: &DirectoryRoot, relative: &Path) -> DirectoryResult<Parent> {
    let relative = relative.parent().unwrap_or(Path::new(""));
    // checked() returns canonical, included spelling, including final files.
    // Verify this is a directory; never select its last guard as the parent.
    let (path, mut rules, guards) = checked(root, &DirectoryPath::from_path(relative), false)?;
    let meta = fs::symlink_metadata(&path).map_err(io_error)?;
    // Mutations keep the conservative reparse policy. The indexing reader's
    // proven CLOUD-tag allowance is not proof of safe metadata mutation.
    if !meta.is_dir() || !local(&meta) || linked(&meta) {
        return Err(DirectoryError::new(
            "directory_unavailable",
            "The parent folder is not available for native changes",
        ));
    }
    rules.add(&path)?;
    Ok(Parent {
        path,
        rules,
        _guards: guards,
    })
}

fn destination(parent: &Parent, relative: &Path, directory: bool) -> DirectoryResult<PathBuf> {
    let name = relative
        .file_name()
        .ok_or_else(|| invalid("Expected an item name"))?;
    #[cfg(windows)]
    if writes::invalid_new_name(name) {
        return Err(invalid("This name cannot be used for a file or folder"));
    }
    let destination = parent.path.join(name);
    if parent.rules.excluded(&destination, directory) {
        return Err(invalid("The destination is excluded from the workspace"));
    }
    Ok(destination)
}

fn refuse_collision(destination: &Path) -> DirectoryResult<()> {
    match fs::symlink_metadata(destination) {
        Ok(_) => Err(DirectoryError::new(
            "already_exists",
            "An item already exists at this location",
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(error)),
    }
}

#[cfg(windows)]
fn open_entry(path: &Path, rename: bool) -> DirectoryResult<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES,
    };
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | if rename { 0x0001_0000 } else { 0 })
        .share_mode(3) // Permit ordinary reads/writes; prevent name substitution.
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)
        .map_err(io_error)
}

#[cfg(not(windows))]
fn open_entry(_path: &Path, _rename: bool) -> DirectoryResult<File> {
    Err(unavailable())
}

fn info(file: &File, relative: &DirectoryPath) -> DirectoryResult<DirectoryEntryInfo> {
    let metadata = file.metadata().map_err(io_error)?;
    let relative_path = relative_path(relative)?;
    let kind = if linked(&metadata) {
        DirectoryEntryKind::Link
    } else if metadata.is_dir() {
        DirectoryEntryKind::Directory
    } else if metadata.is_file() {
        DirectoryEntryKind::File
    } else {
        return Err(DirectoryError::new(
            "unsupported_file",
            "Open this item in its app",
        ));
    };
    Ok(DirectoryEntryInfo {
        identity: file_identity(file)?,
        entry: DirectoryEntry {
            relative: relative.clone(),
            name: relative_path
                .file_name()
                .expect("validated final component")
                .to_string_lossy()
                .into_owned(),
            kind,
            bytes: metadata.len(),
            locally_available: local(&metadata),
            modified_ms: modified_ms(&metadata),
        },
    })
}

pub(super) fn inspect(
    root: &DirectoryRoot,
    relative: &DirectoryPath,
) -> DirectoryResult<DirectoryEntryInfo> {
    let relative_path = relative_path(relative)?;
    let parent = parent(root, &relative_path)?;
    let source = parent
        .path
        .join(relative_path.file_name().expect("validated filename"));
    let file = open_entry(&source, false)?;
    let metadata = file.metadata().map_err(io_error)?;
    if parent.rules.excluded(&source, metadata.is_dir()) {
        return Err(DirectoryError::new(
            "not_found",
            "This item is excluded from the workspace",
        ));
    }
    let canonical = canonical_relative(root, &file)?;
    let canonical_source = parent
        .path
        .join(path(&canonical)?.file_name().ok_or_else(changed)?);
    if parent.rules.excluded(&canonical_source, metadata.is_dir()) {
        return Err(DirectoryError::new(
            "not_found",
            "This item is excluded from the workspace",
        ));
    }
    info(&file, &canonical)
}

pub(super) fn create(
    root: &DirectoryRoot,
    request: &CreateDirectoryEntry,
) -> DirectoryResult<DirectoryEntryInfo> {
    create_observed(root, request, |_| Ok(()))
}

pub(crate) fn create_observed(
    root: &DirectoryRoot,
    request: &CreateDirectoryEntry,
    mut observe: impl FnMut(MutationPoint) -> DirectoryResult<()>,
) -> DirectoryResult<DirectoryEntryInfo> {
    if request.target.root != root.id {
        return Err(invalid("The target belongs to another root"));
    }
    let relative = relative_path(&request.target.relative)?;
    #[cfg(not(windows))]
    {
        let _ = (&relative, &mut observe);
        return Err(unavailable());
    }
    #[cfg(windows)]
    {
        if request.kind == DirectoryCreateKind::File {
            // Apply the mutation policy before Copy can create anything. The
            // indexing boundary may allow a known cloud tag that this narrower
            // write operation has not established as safely mutable.
            let held_parent = parent(root, &relative)?;
            let target = destination(&held_parent, &relative, false)?;
            refuse_collision(&target)?;
            // Copy already uses the shared write lock, an exclusively created
            // empty stage, held-handle publication and final fingerprint check.
            observe(MutationPoint::BeforeCreate)?;
            let refreshed_parent = parent(root, &relative)?;
            if destination(&refreshed_parent, &relative, false)? != target {
                return Err(changed());
            }
            let saved = writes::copy(root, &request.target.relative, &[])?;
            observe(MutationPoint::Created).map_err(|_| ambiguous_creation())?;
            return (|| {
                let parent = parent(root, &relative)?;
                let target = destination(&parent, &relative, false)?;
                let mut file = open_background_text(&target)?;
                if read_handle(&mut file)?.fingerprint != saved.file.fingerprint {
                    return Err(changed());
                }
                info(&file, &canonical_relative(root, &file)?)
            })()
            .map_err(|_| ambiguous_creation());
        }
        let _writer = writes::WRITER.lock().map_err(|_| {
            DirectoryError::new("filesystem_error", "A prior file operation failed")
        })?;
        let held_parent = parent(root, &relative)?;
        let target = destination(&held_parent, &relative, true)?;
        refuse_collision(&target)?;
        observe(MutationPoint::BeforeCreate)?;
        let refreshed_parent = parent(root, &relative)?;
        let refreshed_target = destination(&refreshed_parent, &relative, true)?;
        if refreshed_target != target {
            return Err(changed());
        }
        refuse_collision(&target)?;
        // CreateDirectoryW (through std) refuses collisions atomically. It does
        // not return a source handle. Never remove this path on a later failure:
        // another application may already have populated or replaced it.
        fs::create_dir(&target).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                DirectoryError::new("already_exists", "An item already exists at this location")
            } else {
                io_error(error)
            }
        })?;
        observe(MutationPoint::Created).map_err(|_| ambiguous_creation())?;
        (|| {
            let file = open_entry(&target, false)?;
            let meta = file.metadata().map_err(io_error)?;
            if !meta.is_dir() || linked(&meta) || !local(&meta) {
                return Err(ambiguous_creation());
            }
            info(&file, &canonical_relative(root, &file)?)
        })()
        .map_err(|_| ambiguous_creation())
    }
}

pub(super) fn rename(
    root: &DirectoryRoot,
    request: &RenameDirectoryEntry,
) -> DirectoryResult<DirectoryRenameResult> {
    rename_observed(root, request, |_| Ok(()))
}

pub(crate) fn rename_observed(
    root: &DirectoryRoot,
    request: &RenameDirectoryEntry,
    mut observe: impl FnMut(MutationPoint) -> DirectoryResult<()>,
) -> DirectoryResult<DirectoryRenameResult> {
    if request.source.root != root.id || request.destination.root != root.id {
        return Err(invalid("Rename must stay within one attached root"));
    }
    let source_relative = relative_path(&request.source.relative)?;
    let destination_relative = relative_path(&request.destination.relative)?;
    if source_relative.parent() != destination_relative.parent() {
        return Err(invalid("Rename must keep the item in its current folder"));
    }
    if request.expected_identity.is_empty() {
        return Err(invalid("The reviewed item identity is required"));
    }
    #[cfg(not(windows))]
    {
        let _ = &mut observe;
        return Err(unavailable());
    }
    #[cfg(windows)]
    {
        let _writer = writes::WRITER.lock().map_err(|_| {
            DirectoryError::new("filesystem_error", "A prior file operation failed")
        })?;
        // Hold the parent, not checked(source)'s final directory guard: that
        // separate handle would deny our own target's DELETE access.
        let held_parent = parent(root, &source_relative)?;
        let source = held_parent
            .path
            .join(source_relative.file_name().expect("validated filename"));
        let file = open_entry(&source, true)?;
        let metadata = file.metadata().map_err(io_error)?;
        if file_identity(&file)? != request.expected_identity {
            return Err(changed());
        }
        if linked(&metadata) || !local(&metadata) || (!metadata.is_dir() && !metadata.is_file()) {
            return Err(DirectoryError::new(
                "unsupported_file",
                "Open this item in its app",
            ));
        }
        let canonical_source = canonical_relative(root, &file)?;
        let canonical_source_path = held_path(&file)?;
        if held_parent
            .rules
            .excluded(&canonical_source_path, metadata.is_dir())
        {
            return Err(DirectoryError::new(
                "not_found",
                "This item is excluded from the workspace",
            ));
        }
        let target = destination(&held_parent, &destination_relative, metadata.is_dir())?;
        let receipt_source = DirectoryTarget {
            root: root.id,
            relative: canonical_source.clone(),
        };
        if source == target {
            return Ok(DirectoryRenameResult {
                source: receipt_source,
                entry: info(&file, &canonical_source)?,
            });
        }
        refuse_collision(&target)?;
        observe(MutationPoint::BeforeRename)?;
        let refreshed_parent = parent(root, &source_relative)?;
        let refreshed_target =
            destination(&refreshed_parent, &destination_relative, metadata.is_dir())?;
        if refreshed_target != target || held_path(&file)? != canonical_source_path {
            return Err(changed());
        }
        if refreshed_parent
            .rules
            .excluded(&canonical_source_path, metadata.is_dir())
        {
            return Err(DirectoryError::new(
                "not_found",
                "This item is excluded from the workspace",
            ));
        }
        refuse_collision(&target)?;
        writes::handles::rename_exclusive(&file, &target)?;
        observe(MutationPoint::Renamed).map_err(|_| ambiguous_rename())?;
        // A held source handle supplies both the acknowledged identity and
        // metadata; reopening the destination would reintroduce substitution.
        (|| {
            if held_path(&file)? != target {
                return Err(changed());
            }
            Ok(DirectoryRenameResult {
                source: receipt_source,
                entry: info(&file, &canonical_relative(root, &file)?)?,
            })
        })()
        .map_err(|_: DirectoryError| ambiguous_rename())
    }
}
