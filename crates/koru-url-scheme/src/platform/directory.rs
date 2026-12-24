// SPDX-License-Identifier: MPL-2.0

//! Raw Windows registry operations used by the directory-entry planner. Unlike
//! the legacy URL status reader, an unreadable value is never treated as absent.

use super::wide;
use crate::directory_integration::{Location, RawValue, Registry};
use std::io;
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, HANDLE, WAIT_ABANDONED,
        WAIT_OBJECT_0,
    },
    System::{
        Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE,
            RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
            RegSetValueExW,
        },
        Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
    UI::{
        Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify},
        WindowsAndMessaging::{
            HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
        },
    },
};

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}

#[derive(Default)]
pub(crate) struct NativeRegistry;

impl Registry for NativeRegistry {
    fn read(&self, at: &Location) -> io::Result<Option<RawValue>> {
        let path = wide(&at.key);
        let mut key = std::ptr::null_mut();
        // SAFETY: both output and NUL-terminated key name outlive the call.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut key,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check(status)?;
        let key = Key(key);
        let name = wide(&at.name);
        for _ in 0..3 {
            let mut kind = 0;
            let mut length = 0;
            // SAFETY: the first call queries the exact byte count without data.
            let status = unsafe {
                RegQueryValueExW(
                    key.0,
                    name.as_ptr(),
                    std::ptr::null_mut(),
                    &mut kind,
                    std::ptr::null_mut(),
                    &mut length,
                )
            };
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            check(status)?;
            if length > 1024 * 1024 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "registry value is too large",
                ));
            }
            let mut bytes = vec![0u8; length as usize];
            // SAFETY: the allocated buffer covers the queried byte count.
            let status = unsafe {
                RegQueryValueExW(
                    key.0,
                    name.as_ptr(),
                    std::ptr::null_mut(),
                    &mut kind,
                    bytes.as_mut_ptr(),
                    &mut length,
                )
            };
            if status == ERROR_MORE_DATA {
                continue;
            }
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            check(status)?;
            bytes.truncate(length as usize);
            return Ok(Some(RawValue { kind, bytes }));
        }
        Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "registry value kept changing while it was read",
        ))
    }

    fn write(&mut self, at: &Location, value: Option<&RawValue>) -> io::Result<()> {
        let path = wide(&at.key);
        let mut key = std::ptr::null_mut();
        // SAFETY: the buffers and output key pointer outlive this operation.
        let status = unsafe {
            if value.is_some() {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    path.as_ptr(),
                    0,
                    std::ptr::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    std::ptr::null(),
                    &mut key,
                    std::ptr::null_mut(),
                )
            } else {
                RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_SET_VALUE, &mut key)
            }
        };
        if value.is_none() && status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        check(status)?;
        let key = Key(key);
        let name = wide(&at.name);
        // SAFETY: raw bytes/type are preserved and the key remains open.
        let status = unsafe {
            if let Some(value) = value {
                RegSetValueExW(
                    key.0,
                    name.as_ptr(),
                    0,
                    value.kind,
                    value.bytes.as_ptr(),
                    value.bytes.len() as u32,
                )
            } else {
                RegDeleteValueW(key.0, name.as_ptr())
            }
        };
        if value.is_none() && status == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            check(status)
        }
    }
}

fn check(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

/// Serializes Koru's installers/trays. It never waits on the UI thread. Other
/// registry writers remain protected by fresh captured-value checks, not an
/// imaginary atomic registry compare-and-swap.
pub(crate) struct UpdateGuard(HANDLE);
impl UpdateGuard {
    pub(crate) fn acquire() -> io::Result<Self> {
        let name = wide("Local\\Koru.DirectoryIntegration");
        // SAFETY: no inherited handle or initial ownership; name is terminated.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let status = unsafe { WaitForSingleObject(handle, 0) };
        if matches!(status, WAIT_OBJECT_0 | WAIT_ABANDONED) {
            Ok(Self(handle))
        } else {
            unsafe {
                CloseHandle(handle);
            }
            Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "another integration update is running; retry",
            ))
        }
    }
}
impl Drop for UpdateGuard {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

pub(crate) fn notify_shell() {
    let environment = wide("Environment");
    // SAFETY: the string remains live during the bounded synchronous broadcast;
    // Explorer refresh is a documented notification with no data pointers.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            environment.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            1000,
            std::ptr::null_mut(),
        );
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
}
