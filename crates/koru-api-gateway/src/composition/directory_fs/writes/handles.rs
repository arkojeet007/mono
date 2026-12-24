// SPDX-License-Identifier: MPL-2.0

//! Publication uses already-owned file handles. A pathname may be replaced by
//! another process; it must never choose the source object of a rename.

use super::*;

#[cfg(windows)]
pub(super) fn open_original(path: &Path) -> DirectoryResult<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
    OpenOptions::new()
        .access_mode(0x8000_0000 | 0x0001_0000) // GENERIC_READ | DELETE
        .share_mode(1) // readers only; refuse other writes and namespace changes
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(io_error)
}

#[cfg(not(windows))]
pub(super) fn open_original(_path: &Path) -> DirectoryResult<File> {
    Err(unavailable())
}

#[cfg(windows)]
pub(in super::super) fn rename_exclusive(file: &File, destination: &Path) -> DirectoryResult<()> {
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_RENAME_INFO, FileRenameInfo, SetFileInformationByHandle,
    };
    let mut name: Vec<u16> = destination.as_os_str().encode_wide().collect();
    // checked() returns canonical Win32 verbatim paths. FileRenameInfo needs
    // the NT spelling, including for UNC and names beyond MAX_PATH.
    if !name.starts_with(&[92, 92, 63, 92]) || name.contains(&0) {
        return Err(DirectoryError::new(
            "invalid_request",
            "Expected a canonical destination",
        ));
    }
    name[1] = 63; // \\?\ -> \??\, preserving every remaining UTF-16 unit
    let name_bytes = name
        .len()
        .checked_mul(2)
        .and_then(|length| u32::try_from(length).ok())
        .ok_or_else(|| DirectoryError::new("invalid_request", "The destination is too long"))?;
    name.push(0);
    // The Win32 wrapper needs an actual trailing NUL even though the length
    // excludes it. Without it the physical probe observed a garbage suffix.
    let bytes = (std::mem::offset_of!(FILE_RENAME_INFO, FileName) + name.len() * 2)
        .max(std::mem::size_of::<FILE_RENAME_INFO>());
    let mut buffer = vec![0usize; bytes.div_ceil(std::mem::size_of::<usize>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: aligned zeroed storage includes the struct and full NUL-terminated
    // name. The borrowed DELETE-capable handle remains live for the call.
    let renamed = unsafe {
        (*info).Anonymous.ReplaceIfExists = 0;
        (*info).RootDirectory = std::ptr::null_mut();
        (*info).FileNameLength = name_bytes;
        std::ptr::copy_nonoverlapping(name.as_ptr(), (*info).FileName.as_mut_ptr(), name.len());
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            bytes as u32,
        )
    };
    if renamed == 0 {
        let error = std::io::Error::last_os_error();
        return Err(if error.kind() == std::io::ErrorKind::AlreadyExists {
            DirectoryError::new("already_exists", "A file already exists at this location")
        } else {
            io_error(error)
        });
    }
    Ok(())
}

#[cfg(not(windows))]
pub(in super::super) fn rename_exclusive(_file: &File, _destination: &Path) -> DirectoryResult<()> {
    Err(unavailable())
}

/// **The previous version goes once the new one is verified**, unless it
/// carries something the new file does not.
///
/// Windows sharing locks are per stream: another program can add or change an
/// alternate stream of the original while its default stream is held, and the
/// stage copied the streams as they were when it was made. So the named
/// streams of both are read and compared here, and the original is deleted
/// through the handle that has held it since before publication only when
/// they are the same. Whatever differs, or cannot be read, keeps the original
/// where it is; the caller reports that path.
///
/// What remains is the instant between this comparison and the delete, on a
/// file whose name was made up a moment ago.
#[cfg(windows)]
pub(super) fn retire(original: File, backup: &Path, published: &Path) -> bool {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FileDispositionInfo, SetFileInformationByHandle,
    };
    let same = (|| {
        let current = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(7)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(published)
            .map_err(io_error)?;
        Ok::<_, DirectoryError>(
            named_streams(&original, backup)? == named_streams(&current, published)?,
        )
    })();
    if !matches!(same, Ok(true)) {
        return false;
    }
    let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    // SAFETY: the exact structure and its size, on a live handle opened with
    // DELETE access. The file goes when this handle closes below.
    let deleted = unsafe {
        SetFileInformationByHandle(
            original.as_raw_handle(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } != 0;
    drop(original);
    deleted
}

#[cfg(not(windows))]
pub(super) fn retire(_original: File, _backup: &Path, _published: &Path) -> bool {
    false
}

/// Every stream of `file` but its default one, by name, with its bytes.
/// `path` is where `file` is now; a named stream is read through it.
#[cfg(windows)]
fn named_streams(file: &File, path: &Path) -> DirectoryResult<Vec<(Vec<u16>, Vec<u8>)>> {
    use std::os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FileStreamInfo, GetFileInformationByHandleEx, GetVolumeInformationByHandleW,
    };
    /// The volume keeps named streams at all (NTFS does; FAT and exFAT do not).
    const FILE_NAMED_STREAMS: u32 = 0x0004_0000;
    /// More than this in named streams is not compared: the original stays.
    const MOST: u64 = 1024 * 1024;
    let last = || io_error(std::io::Error::last_os_error());
    let mut flags = 0u32;
    // SAFETY: a live handle; every buffer but the flags is absent and sized zero.
    if unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut flags,
            std::ptr::null_mut(),
            0,
        )
    } == 0
    {
        return Err(last());
    }
    if flags & FILE_NAMED_STREAMS == 0 {
        return Ok(Vec::new());
    }
    // Aligned for the entries' 64-bit fields. A list that does not fit is an
    // error here, which keeps the original.
    let mut buffer = vec![0u64; 8 * 1024];
    let size = buffer.len() * std::mem::size_of::<u64>();
    // SAFETY: a live handle and a writable buffer of the size given.
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStreamInfo,
            buffer.as_mut_ptr().cast(),
            size as u32,
        )
    } == 0
    {
        let error = std::io::Error::last_os_error();
        // ERROR_HANDLE_EOF: the file has no stream to list.
        return if error.raw_os_error() == Some(38) {
            Ok(Vec::new())
        } else {
            Err(io_error(error))
        };
    }
    // SAFETY: the same allocation, read as the bytes the call filled.
    let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), size) };
    let field = |at: usize| -> DirectoryResult<u32> {
        bytes
            .get(at..at + 4)
            .map(|four| u32::from_le_bytes(four.try_into().expect("four bytes")))
            .ok_or_else(|| DirectoryError::new("filesystem_error", "Unreadable stream list"))
    };
    let mut streams = Vec::new();
    let mut total = 0u64;
    let mut at = 0usize;
    loop {
        // FILE_STREAM_INFO: next entry, name length in bytes, two 64-bit
        // sizes, then the name.
        let next = field(at)? as usize;
        let length = field(at + 4)? as usize;
        let name: Vec<u16> = bytes
            .get(at + 24..at + 24 + length)
            .ok_or_else(|| DirectoryError::new("filesystem_error", "Unreadable stream list"))?
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        if name != "::$DATA".encode_utf16().collect::<Vec<_>>() {
            // Its size is known before a byte of it is read.
            total += u64::from(field(at + 8)?) | (u64::from(field(at + 12)?) << 32);
            if total > MOST {
                return Err(DirectoryError::new(
                    "filesystem_error",
                    "The file's alternate streams are too large to compare",
                ));
            }
            let mut full: Vec<u16> = path.as_os_str().encode_wide().collect();
            full.extend(&name);
            let content = fs::read(std::ffi::OsString::from_wide(&full)).map_err(io_error)?;
            streams.push((name, content));
        }
        if next == 0 {
            break;
        }
        at += next;
    }
    streams.sort();
    Ok(streams)
}

#[cfg(not(windows))]
fn unavailable() -> DirectoryError {
    DirectoryError::new(
        "capability_unavailable",
        "Safe native file publication is unavailable on this platform",
    )
}
