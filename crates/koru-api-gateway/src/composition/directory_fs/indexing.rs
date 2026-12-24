// SPDX-License-Identifier: MPL-2.0

//! Background-only text reads for the disposable directory index. This path
//! never calls the editor reader, lays out text or asks a provider to hydrate.

use super::*;
use koru_api_gateway_core::directory_roots::DirectoryIndexFile;
use std::time::SystemTime;

pub(crate) const MAX_INDEX_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
struct Observation {
    identity: String,
    bytes: u64,
    modified: SystemTime,
    attributes: u32,
    tag: u32,
}

fn unavailable() -> DirectoryError {
    DirectoryError::new("directory_unavailable", "The file is not locally available")
}

fn changed() -> DirectoryError {
    DirectoryError::new(
        "changed_on_disk",
        "The file changed while indexing; refresh to retry",
    )
}

fn observe_file(file: &File) -> DirectoryResult<Observation> {
    let metadata = file.metadata().map_err(io_error)?;
    if !local(&metadata) {
        return Err(unavailable());
    }
    if !metadata.is_file() || linked_handle(file, &metadata)? {
        return Err(DirectoryError::new(
            "unsupported_file",
            "Only ordinary local files can be indexed",
        ));
    }
    #[cfg(windows)]
    let (attributes, tag) = reparse::attribute_tag(file).ok_or_else(unavailable)?;
    #[cfg(not(windows))]
    let (attributes, tag) = (0, 0);
    Ok(Observation {
        identity: file_identity(file)?,
        bytes: metadata.len(),
        modified: metadata.modified().map_err(io_error)?,
        attributes,
        tag,
    })
}

/// A UTF-8 BOM is valid and retained. There is deliberately no line count or
/// extension classification: extensionless text and large line counts qualify.
fn supported(bytes: &[u8]) -> bool {
    bytes.len() as u64 <= MAX_INDEX_BYTES
        && !bytes.contains(&0)
        && std::str::from_utf8(bytes).is_ok()
}

fn read_body(reader: &mut impl Read, declared_bytes: u64) -> std::io::Result<Option<Vec<u8>>> {
    if declared_bytes > MAX_INDEX_BYTES {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity((declared_bytes + 1) as usize);
    reader.take(MAX_INDEX_BYTES + 1).read_to_end(&mut bytes)?;
    Ok(supported(&bytes).then_some(bytes))
}

pub(super) fn read(
    root: &DirectoryRoot,
    relative: &DirectoryPath,
) -> DirectoryResult<Option<DirectoryIndexFile>> {
    read_observed(root, relative, || Ok(()))
}

/// Opt-in physical probe seam, after the bounded read and before revalidation.
/// No gateway command or environment variable exposes this callback.
pub(crate) fn read_observed(
    root: &DirectoryRoot,
    relative: &DirectoryPath,
    after_read: impl FnOnce() -> DirectoryResult<()>,
) -> DirectoryResult<Option<DirectoryIndexFile>> {
    let (file_path, _, _guards) = checked(root, relative, false)?;
    let metadata = fs::symlink_metadata(&file_path).map_err(io_error)?;
    if !local(&metadata) {
        return Err(unavailable());
    }
    if !metadata.is_file() {
        return Ok(None);
    }
    // OPEN_NO_RECALL plus pre/post-open availability checks and no-follow,
    // deny-write/delete handles are the existing conservative Windows policy.
    let mut file = open_background_text(&file_path)?;
    let before = observe_file(&file)?;
    let bytes = read_body(&mut file, before.bytes).map_err(io_error)?;
    after_read()?;

    // Rebuild the in-root ignore stack. Reading an earlier rule successfully
    // is not permission to publish after another app changes that rule.
    let (current_path, _, _fresh_guards) = checked(root, relative, false)?;
    let current = open_background_text(&current_path)?;
    let after = observe_file(&file)?;
    if before != after || after != observe_file(&current)? {
        return Err(changed());
    }
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    if bytes.len() as u64 != after.bytes {
        return Err(changed());
    }
    Ok(Some(DirectoryIndexFile {
        bytes,
        revision: revision(&after),
    }))
}

fn revision(observation: &Observation) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(observation.identity.as_bytes());
    hasher.update(&observation.bytes.to_le_bytes());
    hasher.update(format!("{:?}", observation.modified).as_bytes());
    hasher.update(&observation.attributes.to_le_bytes());
    hasher.update(&observation.tag.to_le_bytes());
    hasher.finalize().to_hex().to_string()
}

pub(super) fn current_revision(
    root: &DirectoryRoot,
    relative: &DirectoryPath,
) -> DirectoryResult<String> {
    let (path, _, _guards) = checked(root, relative, false)?;
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        OpenOptions::new()
            .access_mode(0)
            .share_mode(1)
            .custom_flags(FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(io_error)?
    };
    #[cfg(windows)]
    {
        Ok(revision(&observe_file(&file)?))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(unavailable())
    }
}

#[cfg(test)]
#[path = "indexing/tests.rs"]
mod tests;
