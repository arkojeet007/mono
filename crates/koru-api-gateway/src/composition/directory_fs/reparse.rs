// SPDX-License-Identifier: MPL-2.0

//! Cloud Files tags describe placeholders, not another named filesystem target.
//! Availability is checked separately: a recognized tag never permits recall.
//! Unknown tags remain unsupported, including non-directory reparse points.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Ordinary,
    Cloud,
    Link,
}

fn classify(attributes: u32, tag: Option<u32>) -> Kind {
    if attributes & 0x400 == 0 {
        return Kind::Ordinary;
    }
    // MS-FSCC 2.1.2.1 / WinNT.h: the sixteen Cloud Files tags are
    // 0x9000001A through 0x9000F01A, varying only CLOUD_MASK (0xF000).
    // Do not grant trust to every Microsoft or non-name-surrogate tag.
    match tag {
        Some(tag) if tag & 0x2000_0000 == 0 && tag & !0x0000_F000 == 0x9000_001A => Kind::Cloud,
        _ => Kind::Link,
    }
}

pub(super) fn locally_available(attributes: u32) -> bool {
    attributes & (0x1000 | 0x40000 | 0x400000) == 0
}

#[cfg(windows)]
pub(super) fn attribute_tag(file: &File) -> Option<(u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_TAG_INFO, FileAttributeTagInfo, GetFileInformationByHandleEx,
    };
    let mut info = FILE_ATTRIBUTE_TAG_INFO {
        FileAttributes: 0,
        ReparseTag: 0,
    };
    // The existing no-follow handle addresses the object being classified.
    // This queries attribute/tag metadata and never reads a data stream.
    let success = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    };
    (success != 0).then_some((info.FileAttributes, info.ReparseTag))
}

#[cfg(windows)]
fn handle_kind(file: &File) -> Kind {
    attribute_tag(file).map_or(Kind::Link, |(attributes, tag)| {
        classify(attributes, Some(tag))
    })
}

pub(super) fn linked_handle(file: &File, metadata: &Metadata) -> DirectoryResult<bool> {
    if metadata.file_type().is_symlink() {
        return Ok(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Ok(handle_kind(file) == Kind::Link);
        }
    }
    #[cfg(not(windows))]
    let _ = file;
    Ok(false)
}

pub(super) fn linked_path(path: &Path, metadata: &Metadata) -> DirectoryResult<bool> {
    if metadata.file_type().is_symlink() {
        return Ok(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        if metadata.file_attributes() & 0x400 != 0 {
            let file = OpenOptions::new()
                .access_mode(0)
                .share_mode(7)
                .custom_flags(
                    FILE_FLAG_BACKUP_SEMANTICS
                        | FILE_FLAG_OPEN_REPARSE_POINT
                        | FILE_FLAG_OPEN_NO_RECALL,
                )
                .open(path);
            // Enumeration already supplied the name/reparse attribute. Failure
            // to inspect its tag must preserve that name as an unsupported
            // item, rather than make every sibling disappear. Checked reads
            // still refuse this item; no content/path target is followed.
            let Ok(file) = file else {
                return Ok(true);
            };
            return Ok(handle_kind(&file) == Kind::Link);
        }
    }
    #[cfg(not(windows))]
    let _ = path;
    Ok(false)
}

#[cfg(test)]
#[path = "reparse/tests.rs"]
mod tests;
