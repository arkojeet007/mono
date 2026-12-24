// SPDX-License-Identifier: MPL-2.0

//! Guarded native writes. The gateway is the only Koru writer for these files.
//! Parent and file handles stay held across staging and publication. Two
//! exclusive renames retain the original on failure; this is not a transaction
//! or a cross-process compare-and-swap. The destination can briefly be absent.
//! Once the published file is read back, the original is removed, so a save
//! that worked leaves nothing beside the file.

use super::*;
use std::sync::Mutex;

#[path = "writes/handles.rs"]
pub(super) mod handles;
#[path = "writes/staging.rs"]
mod staging;

pub(super) static WRITER: Mutex<()> = Mutex::new(());

pub(crate) struct Saved {
    pub file: DirectoryFile,
    pub recovery_paths: Vec<DirectoryPath>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SavePoint {
    Staged,
    BeforeReplace,
    OriginalBackedUp,
    Replaced,
}

fn changed() -> DirectoryError {
    DirectoryError::new(
        "changed_on_disk",
        "The file changed on disk; reload or save a copy",
    )
}

fn validate_bytes(bytes: &[u8]) -> DirectoryResult<()> {
    if bytes.len() as u64 > MAX_TEXT_BYTES {
        return Err(DirectoryError::new(
            "unsupported_file",
            "The text exceeds the editor limit",
        ));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| DirectoryError::new("unsupported_file", "Only UTF-8 text can be saved"))?;
    let mut previous = '\0';
    let mut lines = 1;
    for character in text.chars() {
        if matches!(
            character,
            '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) || (character == '\n' && previous != '\r')
        {
            lines += 1;
        }
        previous = character;
    }
    if lines > MAX_TEXT_LINES || text.contains('\0') {
        return Err(DirectoryError::new(
            "unsupported_file",
            "The text exceeds the editor limits",
        ));
    }
    Ok(())
}

fn recovery(mut error: DirectoryError, paths: &[&Path]) -> DirectoryError {
    error.recovery_paths = paths
        .iter()
        .map(|path| DirectoryPath::from_path(path))
        .collect();
    error
}

fn target_error(error: DirectoryError) -> DirectoryError {
    if matches!(error.code, "not_found" | "unsupported_file") {
        changed()
    } else {
        error
    }
}

pub(super) fn save(
    root: &DirectoryRoot,
    relative: &DirectoryPath,
    expected: &str,
    bytes: &[u8],
) -> DirectoryResult<Saved> {
    save_observed(root, relative, expected, bytes, |_| Ok(()))
}

/// The observer is an opt-in physical-probe seam, not a gateway command or an
/// environment switch. It lets the probe place an external write in each gap.
pub(crate) fn save_observed(
    root: &DirectoryRoot,
    relative: &DirectoryPath,
    expected: &str,
    bytes: &[u8],
    mut observe: impl FnMut(SavePoint) -> DirectoryResult<()>,
) -> DirectoryResult<Saved> {
    validate_bytes(bytes)?;
    let _writer = WRITER
        .lock()
        .map_err(|_| DirectoryError::new("filesystem_error", "A prior file operation failed"))?;
    let relative_path = path(relative)?;
    let parent_relative = relative_path
        .parent()
        .ok_or_else(|| DirectoryError::new("invalid_request", "Expected a file"))?;
    // Missing or excluded parents remain availability errors. Classify a
    // missing/replaced final file only after holding its validated ancestors.
    let (_, _, _parents) = checked(root, &DirectoryPath::from_path(parent_relative), false)?;
    let (destination, _, _guards) = checked(root, relative, false).map_err(target_error)?;
    let mut original = handles::open_original(&destination).map_err(target_error)?;
    let before = read_handle(&mut original).map_err(target_error)?;
    if before.fingerprint != expected {
        return Err(changed());
    }
    if original
        .metadata()
        .map_err(io_error)?
        .permissions()
        .readonly()
    {
        return Err(DirectoryError::new("read_only", "This file is read-only"));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| DirectoryError::new("invalid_request", "Expected a file"))?;
    let staged = staging::create(parent, bytes, Some((&destination, &original)))?;
    let staged_path = staged.path.clone();
    let backup = parent.join(format!(".koru-original-{}.tmp", DirectoryRootId::new()));
    let result = (|| {
        observe(SavePoint::Staged)?;
        // Recheck exclusion and root policy, while the original and every
        // ancestor remain pinned. Original bytes cannot change under our handle.
        let (_, _, _fresh_guards) = checked(root, relative, false).map_err(target_error)?;
        observe(SavePoint::BeforeReplace)?;
        handles::rename_exclusive(&original, &backup)?;
        observe(SavePoint::OriginalBackedUp)?;
        handles::rename_exclusive(&staged.file, &destination)?;
        observe(SavePoint::Replaced)?;
        // Last-write time can settle only when the writing handle closes.
        // A fresh no-follow reader verifies the published identity and bytes
        // before acknowledging the actual new baseline.
        let expected_identity = staged.identity;
        drop(staged.file);
        let file = verify_published(root, relative, &expected_identity, bytes)?;
        // The new file is on disk and read back, so the previous version has
        // done its work and goes: a save leaves nothing beside the file. It
        // stays, and is reported, only when it holds an alternate stream the
        // new file does not (Windows sharing locks apply per stream, so one
        // can be written while the default stream is held).
        let recovery_paths = if handles::retire(original, &backup, &destination) {
            Vec::new()
        } else {
            vec![DirectoryPath::from_path(&backup)]
        };
        Ok(Saved {
            file,
            recovery_paths,
        })
    })();
    result.map_err(|error| recovery(error, &[&destination, &staged_path, &backup]))
}

fn verify_published(
    root: &DirectoryRoot,
    relative: &DirectoryPath,
    expected_identity: &str,
    bytes: &[u8],
) -> DirectoryResult<DirectoryFile> {
    let (destination, _, _guards) = checked(root, relative, false).map_err(target_error)?;
    let mut published = open_text(&destination).map_err(target_error)?;
    if file_identity(&published)? != expected_identity {
        return Err(changed());
    }
    let file = read_handle(&mut published).map_err(target_error)?;
    if file.bytes != bytes {
        return Err(changed());
    }
    Ok(file)
}

pub(super) fn copy(
    root: &DirectoryRoot,
    relative: &DirectoryPath,
    bytes: &[u8],
) -> DirectoryResult<Saved> {
    copy_observed(root, relative, bytes, |_| Ok(()))
}

pub(crate) fn copy_observed(
    root: &DirectoryRoot,
    relative: &DirectoryPath,
    bytes: &[u8],
    mut observe: impl FnMut(SavePoint) -> DirectoryResult<()>,
) -> DirectoryResult<Saved> {
    validate_bytes(bytes)?;
    let _writer = WRITER
        .lock()
        .map_err(|_| DirectoryError::new("filesystem_error", "A prior file operation failed"))?;
    let relative_path = path(relative)?;
    if relative_path
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(DirectoryError::new(
            "invalid_request",
            "Expected an included relative filename",
        ));
    }
    let name = relative_path
        .file_name()
        .ok_or_else(|| DirectoryError::new("invalid_request", "Expected a filename"))?;
    #[cfg(windows)]
    if invalid_new_name(name) {
        return Err(DirectoryError::new(
            "invalid_request",
            "Device names and alternate data streams are not files",
        ));
    }
    let parent_relative = relative_path.parent().unwrap_or(Path::new(""));
    let (parent, mut rules, _guards) =
        checked(root, &DirectoryPath::from_path(parent_relative), false)?;
    if !local(&fs::metadata(&parent).map_err(io_error)?) {
        return Err(DirectoryError::new(
            "directory_unavailable",
            "The destination folder is not locally available",
        ));
    }
    rules.add(&parent)?;
    let destination = parent.join(name);
    if rules.excluded(&destination, false) {
        return Err(DirectoryError::new(
            "invalid_request",
            "The destination is excluded from the workspace",
        ));
    }
    match fs::symlink_metadata(&destination) {
        Ok(_) => {
            return Err(DirectoryError::new(
                "already_exists",
                "A file already exists at this location",
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(io_error(error)),
    }
    let staged = staging::create(&parent, bytes, None)?;
    let staged_path = staged.path.clone();
    let result = (|| {
        observe(SavePoint::Staged)?;
        let (parent, mut rules, _fresh_guards) =
            checked(root, &DirectoryPath::from_path(parent_relative), false)?;
        if !local(&fs::metadata(&parent).map_err(io_error)?) {
            return Err(DirectoryError::new(
                "directory_unavailable",
                "The destination folder is not locally available",
            ));
        }
        rules.add(&parent)?;
        if rules.excluded(&destination, false) {
            return Err(DirectoryError::new(
                "invalid_request",
                "The destination is excluded from the workspace",
            ));
        }
        observe(SavePoint::BeforeReplace)?;
        handles::rename_exclusive(&staged.file, &destination)?;
        observe(SavePoint::Replaced)?;
        let expected_identity = staged.identity;
        drop(staged.file);
        let file = verify_published(root, relative, &expected_identity, bytes)?;
        Ok(Saved {
            file,
            recovery_paths: Vec::new(),
        })
    })();
    result.map_err(|error| recovery(error, &[&destination, &staged_path]))
}

#[cfg(windows)]
pub(super) fn invalid_new_name(name: &std::ffi::OsStr) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let units: Vec<_> = name.encode_wide().collect();
    unsafe_windows_component(name)
        || units.iter().any(|unit| {
            *unit < 32
                || [b'<', b'>', b'"', b'|', b'?', b'*']
                    .iter()
                    .any(|c| *unit == u16::from(*c))
        })
        || matches!(units.last(), Some(32 | 46))
        || matches!(
            name.to_string_lossy()
                .split('.')
                .next()
                .unwrap_or("")
                .to_ascii_uppercase()
                .as_str(),
            "COM¹" | "COM²" | "COM³" | "LPT¹" | "LPT²" | "LPT³"
        )
}

#[cfg(test)]
#[path = "writes/tests.rs"]
mod tests;
