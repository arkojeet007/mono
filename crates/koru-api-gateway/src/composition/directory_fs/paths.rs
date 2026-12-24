// SPDX-License-Identifier: MPL-2.0

//! Metadata-only no-follow opens and canonical spelling from their held
//! objects; never opens file content. The reader's Cloud availability policy
//! still applies, and real-provider no-hydration acceptance remains separate.
use super::*;

#[cfg(windows)]
pub(super) fn metadata_handle(path: &Path) -> DirectoryResult<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    OpenOptions::new()
        .access_mode(0)
        .share_mode(7)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT,
        )
        .open(path)
        .map_err(io_error)
}

#[cfg(not(windows))]
pub(super) fn metadata_handle(_path: &Path) -> DirectoryResult<File> {
    Err(DirectoryError::new(
        "capability_unavailable",
        "Canonical native paths are unavailable on this platform",
    ))
}

#[cfg(windows)]
pub(super) fn held_path(file: &File) -> DirectoryResult<PathBuf> {
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
    let unavailable = || {
        DirectoryError::new(
            "directory_unavailable",
            "Could not determine the folder's canonical path",
        )
    };
    let mut buffer = vec![0u16; 512];
    loop {
        // SAFETY: live borrowed handle and writable buffer of the stated size.
        // Zero means FILE_NAME_NORMALIZED | VOLUME_NAME_DOS. Never fall back
        // to FILE_NAME_OPENED: that would preserve caller aliases as index keys.
        let length = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                0,
            )
        };
        if length == 0 {
            return Err(unavailable());
        }
        if length as usize >= buffer.len() {
            if length > 32768 {
                return Err(unavailable());
            }
            buffer.resize(length as usize + 1, 0);
            continue;
        }
        buffer.truncate(length as usize);
        return Ok(PathBuf::from(std::ffi::OsString::from_wide(&buffer)));
    }
}

#[cfg(not(windows))]
pub(super) fn held_path(_file: &File) -> DirectoryResult<PathBuf> {
    Err(DirectoryError::new(
        "capability_unavailable",
        "Canonical native paths are unavailable on this platform",
    ))
}
