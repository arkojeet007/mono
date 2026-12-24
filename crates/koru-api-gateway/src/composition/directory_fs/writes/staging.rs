// SPDX-License-Identifier: MPL-2.0

//! A stage remains an owned object, not a pathname selected again at publish.
//! The CopyFileW destination is pinned against replacement; reopening checks
//! its captured identity before truncating even one byte. See the opt-in
//! directory_handle_rename_probe for the Windows sharing/metadata experiments.

use super::*;

pub(super) struct Stage {
    pub path: PathBuf,
    pub file: File,
    pub identity: String,
}

#[cfg(any(windows, test))]
fn supported_attributes(attributes: u32) -> DirectoryResult<u32> {
    if attributes & 1 != 0 {
        return Err(DirectoryError::new("read_only", "This file is read-only"));
    }
    // Ordinary attributes that FileBasicInfo can preserve on the owned handle.
    // Compression, encryption, sparse/reparse/cloud/integrity flags require
    // separate platform proof. Refuse them before creating a stage.
    const ORDINARY: u32 = 0x1 | 0x2 | 0x4 | 0x20 | 0x80 | 0x100 | 0x2000;
    if attributes & !ORDINARY != 0 {
        return Err(DirectoryError::new(
            "unsupported_file",
            "This file's attributes cannot be preserved safely; open it in its app",
        ));
    }
    Ok(attributes)
}

#[cfg(not(windows))]
pub(super) fn create(
    _parent: &Path,
    _bytes: &[u8],
    _original: Option<(&Path, &File)>,
) -> DirectoryResult<Stage> {
    Err(DirectoryError::new(
        "capability_unavailable",
        "Safe file staging is not available on this platform yet",
    ))
}

#[cfg(windows)]
pub(super) fn create(
    parent: &Path,
    bytes: &[u8],
    original: Option<(&Path, &File)>,
) -> DirectoryResult<Stage> {
    native::create(parent, bytes, original)
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Security::{
        DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetKernelObjectSecurity,
        GetLengthSid, GetSecurityDescriptorControl, GetSecurityDescriptorDacl,
        GetSecurityDescriptorGroup, GetSecurityDescriptorOwner, IsValidSid,
        OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, SE_DACL_PROTECTED,
        SetKernelObjectSecurity, UNPROTECTED_DACL_SECURITY_INFORMATION,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CopyFileW, FILE_BASIC_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FileBasicInfo,
        GetFileInformationByHandleEx, SetFileInformationByHandle,
    };

    fn last_error() -> DirectoryError {
        io_error(std::io::Error::last_os_error())
    }

    fn basic(file: &File) -> DirectoryResult<FILE_BASIC_INFO> {
        let mut info = std::mem::MaybeUninit::<FILE_BASIC_INFO>::uninit();
        // SAFETY: exact structure/size and a live handle.
        if unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                info.as_mut_ptr().cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            )
        } == 0
        {
            return Err(last_error());
        }
        Ok(unsafe { info.assume_init() })
    }

    fn descriptor(file: &File) -> DirectoryResult<Vec<u32>> {
        const INFO: u32 =
            DACL_SECURITY_INFORMATION | OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION;
        let mut needed = 0;
        // SAFETY: the sizing call supplies no data buffer.
        let success = unsafe {
            GetKernelObjectSecurity(
                file.as_raw_handle(),
                INFO,
                std::ptr::null_mut(),
                0,
                &mut needed,
            )
        };
        if success == 0 && std::io::Error::last_os_error().raw_os_error() != Some(122) {
            return Err(last_error());
        }
        if needed == 0 || needed > 1024 * 1024 {
            return Err(DirectoryError::new(
                "unsupported_file",
                "The file's permissions cannot be copied safely",
            ));
        }
        let mut bytes = vec![0u32; (needed as usize).div_ceil(4)];
        // SAFETY: aligned storage covers the queried byte count.
        if unsafe {
            GetKernelObjectSecurity(
                file.as_raw_handle(),
                INFO,
                bytes.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        } == 0
        {
            return Err(last_error());
        }
        Ok(bytes)
    }

    #[derive(PartialEq, Eq)]
    struct Acl {
        present: bool,
        protected: bool,
        bytes: Option<Vec<u8>>,
        owner: Option<Vec<u8>>,
        group: Option<Vec<u8>>,
    }

    fn sid_bytes(sid: *mut std::ffi::c_void) -> DirectoryResult<Option<Vec<u8>>> {
        if sid.is_null() {
            return Ok(None);
        }
        // SAFETY: this pointer came from a live OS-produced descriptor.
        unsafe {
            if IsValidSid(sid) == 0 {
                return Err(DirectoryError::new(
                    "unsupported_file",
                    "The file's security identity is invalid",
                ));
            }
            Ok(Some(
                std::slice::from_raw_parts(sid.cast::<u8>(), GetLengthSid(sid) as usize).to_vec(),
            ))
        }
    }

    fn acl(descriptor: &[u32]) -> DirectoryResult<Acl> {
        let pointer = descriptor.as_ptr().cast_mut().cast();
        let mut control = 0;
        let mut revision = 0;
        let mut present = 0;
        let mut defaulted = 0;
        let mut acl = std::ptr::null_mut();
        let mut owner = std::ptr::null_mut();
        let mut group = std::ptr::null_mut();
        // SAFETY: the OS produced this self-relative descriptor. Both queries
        // borrow it; the ACL bytes are copied before its allocation can move.
        unsafe {
            if GetSecurityDescriptorControl(pointer, &mut control, &mut revision) == 0
                || GetSecurityDescriptorDacl(pointer, &mut present, &mut acl, &mut defaulted) == 0
                || GetSecurityDescriptorOwner(pointer, &mut owner, &mut defaulted) == 0
                || GetSecurityDescriptorGroup(pointer, &mut group, &mut defaulted) == 0
            {
                return Err(last_error());
            }
            Ok(Acl {
                present: present != 0,
                protected: control & SE_DACL_PROTECTED != 0,
                bytes: (!acl.is_null()).then(|| {
                    std::slice::from_raw_parts(acl.cast::<u8>(), (*acl).AclSize as usize).to_vec()
                }),
                owner: sid_bytes(owner)?,
                group: sid_bytes(group)?,
            })
        }
    }

    struct OriginalMetadata {
        basic: FILE_BASIC_INFO,
        descriptor: Vec<u32>,
        acl: Acl,
    }

    impl OriginalMetadata {
        fn read(file: &File) -> DirectoryResult<Self> {
            let metadata = file.metadata().map_err(io_error)?;
            if !metadata.is_file() || linked(&metadata) {
                return Err(DirectoryError::new(
                    "unsupported_file",
                    "Only an ordinary file can be saved",
                ));
            }
            let basic = basic(file)?;
            supported_attributes(basic.FileAttributes)?;
            let descriptor = descriptor(file)?;
            let acl = acl(&descriptor)?;
            Ok(Self {
                basic,
                descriptor,
                acl,
            })
        }

        fn apply(&self, file: &File) -> DirectoryResult<()> {
            let protection = if self.acl.protected {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
            // CopyFileW preserved ACE bytes in the native probe but dropped
            // protection and NOT_CONTENT_INDEXED. Copy them explicitly through
            // the owned handle, with WRITE_DAC granted at exclusive creation.
            // Raw descriptor equality is not meaningful: layouts can differ.
            if unsafe {
                SetKernelObjectSecurity(
                    file.as_raw_handle(),
                    DACL_SECURITY_INFORMATION | protection,
                    self.descriptor.as_ptr().cast_mut().cast(),
                )
            } == 0
            {
                return Err(last_error());
            }
            if acl(&descriptor(file)?)? != self.acl {
                return Err(DirectoryError::new(
                    "unsupported_file",
                    "The file's permissions could not be preserved",
                ));
            }
            let basic_info = FILE_BASIC_INFO {
                CreationTime: self.basic.CreationTime,
                LastAccessTime: self.basic.LastAccessTime,
                LastWriteTime: 0,
                ChangeTime: 0,
                FileAttributes: self.basic.FileAttributes,
            };
            // Zero write/change timestamps leave ordinary edit-time updates to
            // Windows. Creation time and supported attributes remain intact.
            if unsafe {
                SetFileInformationByHandle(
                    file.as_raw_handle(),
                    FileBasicInfo,
                    (&basic_info as *const FILE_BASIC_INFO).cast(),
                    std::mem::size_of::<FILE_BASIC_INFO>() as u32,
                )
            } == 0
            {
                return Err(last_error());
            }
            self.verify_basic(file)
        }

        fn verify_basic(&self, file: &File) -> DirectoryResult<()> {
            let current = basic(file)?;
            // Editing may set ARCHIVE; NORMAL is a representation of no other
            // attributes. Neither change strips a user-selected property.
            if current.CreationTime != self.basic.CreationTime
                || (current.FileAttributes & !0xa0) != (self.basic.FileAttributes & !0xa0)
            {
                return Err(DirectoryError::new(
                    "unsupported_file",
                    "The file's metadata could not be preserved",
                ));
            }
            Ok(())
        }

        fn verify(&self, file: &File) -> DirectoryResult<()> {
            self.verify_basic(file)?;
            // Owner/group are never silently changed to the stage creator.
            // If Windows cannot retain them, refuse before publication rather
            // than requesting elevated ownership privileges or weakening ACLs.
            if acl(&descriptor(file)?)? != self.acl {
                return Err(DirectoryError::new(
                    "unsupported_file",
                    "The file's permissions or ownership could not be preserved",
                ));
            }
            Ok(())
        }
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    pub(super) fn create(
        parent: &Path,
        bytes: &[u8],
        original: Option<(&Path, &File)>,
    ) -> DirectoryResult<Stage> {
        // Check preservation support before creating even a disposable artifact.
        let metadata = original
            .map(|(_, file)| OriginalMetadata::read(file))
            .transpose()?;
        let path = parent.join(format!(".koru-save-{}.tmp", DirectoryRootId::new()));
        let initial = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .access_mode(
                0x8000_0000
                    | 0x4000_0000
                    | if original.is_some() {
                        0x0004_0000
                    } else {
                        0x0001_0000
                    },
            )
            .share_mode(if original.is_some() { 3 } else { 1 })
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .map_err(io_error)?;
        // Only a successful exclusive create establishes recovery ownership.
        let mut owned = true;
        let result = (|| {
            let identity = file_identity(&initial)?;
            let mut file = if let Some((source, _)) = original {
                // The caller pins source with a READ+DELETE/shareREAD handle.
                // This initial stage allows CopyFileW's writes but denies
                // deletion/substitution throughout the copy. Do not use an
                // unpinned CopyFileW-created path as proof of ownership.
                if unsafe { CopyFileW(wide(source).as_ptr(), wide(&path).as_ptr(), 0) } == 0 {
                    return Err(last_error());
                }
                if file_identity(&initial)? != identity {
                    return Err(changed());
                }
                metadata
                    .as_ref()
                    .expect("existing-file metadata")
                    .apply(&initial)?;
                owned = false;
                drop(initial);
                let file = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .access_mode(0x8000_0000 | 0x4000_0000 | 0x0001_0000)
                    .share_mode(1)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(&path)
                    .map_err(io_error)?;
                if file_identity(&file)? != identity || linked(&file.metadata().map_err(io_error)?)
                {
                    return Err(changed());
                }
                owned = true;
                metadata
                    .as_ref()
                    .expect("existing-file metadata")
                    .verify(&file)?;
                file
            } else {
                initial
            };
            // No default-stream write occurs until ownership is established.
            // set_len changes only that stream; CopyFileW's ADS remain intact.
            file.set_len(0).map_err(io_error)?;
            file.write_all(bytes).map_err(io_error)?;
            file.sync_all().map_err(io_error)?;
            file.seek(SeekFrom::Start(0)).map_err(io_error)?;
            let mut written = Vec::new();
            (&mut file)
                .take(bytes.len() as u64 + 1)
                .read_to_end(&mut written)
                .map_err(io_error)?;
            if written != bytes {
                return Err(DirectoryError::new(
                    "filesystem_error",
                    "Staged bytes could not be verified",
                ));
            }
            if let Some(metadata) = &metadata {
                metadata.verify(&file)?;
            }
            Ok(Stage {
                path: path.clone(),
                file,
                identity,
            })
        })();
        result.map_err(|mut error| {
            if owned {
                error.recovery_paths = vec![DirectoryPath::from_path(&path)];
            }
            error
        })
    }
}

#[cfg(test)]
#[path = "staging/tests.rs"]
mod tests;
