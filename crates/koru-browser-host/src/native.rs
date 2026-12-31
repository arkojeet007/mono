// SPDX-License-Identifier: MPL-2.0

//! The real [`Writer`]: files everywhere, and on Windows the registry.
//!
//! **Thin on purpose.** Every decision is in the crate root and tested against
//! a fake; this only moves bytes. The Windows half cannot be compiled on the
//! Mac slice 1 is built on (D28), which is one more reason to keep it small.

use std::{fs, io, path::Path};

use crate::{Location, Writer};

/// Files through `std::fs`, keys through the Windows registry.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativeWriter;

impl Writer for NativeWriter {
    fn exists(&self, at: &Location) -> bool {
        match at {
            Location::Folder(path) => path.is_dir(),
            Location::File(path) | Location::Launcher(path) => path.is_file(),
            Location::Registry(key) => registry::exists(key),
        }
    }

    fn read(&self, at: &Location) -> io::Result<Option<Vec<u8>>> {
        match at {
            Location::File(path) => read_file(path),
            // A launcher that lost its executable bit reads as absent, so it
            // is written again.
            Location::Launcher(path) => Ok(read_file(path)?.filter(|_| is_executable(path))),
            Location::Registry(key) => registry::read(key),
            Location::Folder(_) => Err(io::ErrorKind::InvalidInput.into()),
        }
    }

    fn write(&mut self, at: &Location, value: Option<&[u8]>) -> io::Result<()> {
        match (at, value) {
            (Location::File(path), Some(bytes)) => write_file(path, bytes, false),
            (Location::Launcher(path), Some(bytes)) => write_file(path, bytes, true),
            (Location::File(path) | Location::Launcher(path), None) => {
                match fs::remove_file(path) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                    _ => Ok(()),
                }
            }
            (Location::Registry(key), value) => registry::write(key, value),
            (Location::Folder(_), _) => Err(io::ErrorKind::InvalidInput.into()),
        }
    }
}

fn read_file(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Written beside, then renamed over, so a browser never reads half a
/// manifest. The temporary name carries the process id: `koru` and the Agent
/// register the same root at the same moment. Nothing is flushed.
fn write_file(path: &Path, bytes: &[u8], executable: bool) -> io::Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    fs::create_dir_all(folder)?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut temporary = name.to_os_string();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = folder.join(temporary);
    let written = fs::write(&temporary, bytes)
        .and_then(|()| set_executable(&temporary, executable))
        .and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

#[cfg(unix)]
fn set_executable(path: &Path, executable: bool) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if executable {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
    } else {
        Ok(())
    }
}

#[cfg(not(unix))]
fn set_executable(_path: &Path, _executable: bool) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(_path: &Path) -> bool {
    true
}

#[cfg(not(windows))]
mod registry {
    use std::io;

    pub fn exists(_key: &str) -> bool {
        false
    }

    pub fn read(_key: &str) -> io::Result<Option<Vec<u8>>> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn write(_key: &str, _value: Option<&[u8]>) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// The default value of one key under `HKEY_CURRENT_USER`, as `REG_SZ`.
/// The calls are `koru-url-scheme`'s, which this follows line for line.
#[cfg(windows)]
mod registry {
    use std::{ffi::OsStr, io, os::windows::ffi::OsStrExt};

    use windows_sys::Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE,
            REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegOpenKeyExW, RegQueryValueExW,
            RegSetValueExW,
        },
    };

    fn wide(value: &str) -> Vec<u16> {
        OsStr::new(value).encode_wide().chain(Some(0)).collect()
    }

    fn open(key: &str, access: u32) -> Result<HKEY, u32> {
        let path = wide(key);
        let mut handle: HKEY = std::ptr::null_mut();
        // SAFETY: `path` is NUL-terminated and outlives the call; `handle` is
        // written only on success.
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, access, &mut handle) };
        if status == ERROR_SUCCESS {
            Ok(handle)
        } else {
            Err(status)
        }
    }

    pub fn exists(key: &str) -> bool {
        match open(key, KEY_QUERY_VALUE) {
            Ok(handle) => {
                // SAFETY: `handle` is open.
                unsafe { RegCloseKey(handle) };
                true
            }
            Err(_) => false,
        }
    }

    pub fn read(key: &str) -> io::Result<Option<Vec<u8>>> {
        let handle = match open(key, KEY_QUERY_VALUE) {
            Ok(handle) => handle,
            Err(ERROR_FILE_NOT_FOUND) => return Ok(None),
            Err(status) => return Err(io::Error::from_raw_os_error(status as i32)),
        };
        let name = wide("");
        let mut kind = 0u32;
        let mut bytes = 0u32;
        // SAFETY: `handle` is open and `name` NUL-terminated; null data asks
        // for the size.
        let status = unsafe {
            RegQueryValueExW(
                handle,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                std::ptr::null_mut(),
                &mut bytes,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            unsafe { RegCloseKey(handle) };
            return Ok(None);
        }
        if status != ERROR_SUCCESS || kind != REG_SZ {
            unsafe { RegCloseKey(handle) };
            // Something else's value, of another type: not ours to rewrite.
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut buffer = vec![0u16; bytes as usize / size_of::<u16>() + 1];
        let mut length = bytes;
        // SAFETY: the buffer holds at least `bytes` bytes.
        let status = unsafe {
            RegQueryValueExW(
                handle,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                buffer.as_mut_ptr().cast(),
                &mut length,
            )
        };
        unsafe { RegCloseKey(handle) };
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let units = &buffer[..(length as usize / size_of::<u16>()).min(buffer.len())];
        let units = match units.iter().position(|unit| *unit == 0) {
            Some(end) => &units[..end],
            None => units,
        };
        String::from_utf16(units)
            .map(|text| Some(text.into_bytes()))
            .map_err(|_| io::ErrorKind::InvalidData.into())
    }

    pub fn write(key: &str, value: Option<&[u8]>) -> io::Result<()> {
        let path = wide(key);
        let Some(value) = value else {
            // SAFETY: `path` is NUL-terminated. The key is the host's own and
            // has no subkeys.
            let status = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, path.as_ptr()) };
            return if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(status as i32))
            };
        };
        let text =
            std::str::from_utf8(value).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
        let mut handle: HKEY = std::ptr::null_mut();
        // SAFETY: as `koru-url-scheme`'s `write_all`.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                std::ptr::null_mut(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut handle,
                std::ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let name = wide("");
        let data = wide(text);
        // SAFETY: `handle` is open; both buffers are NUL-terminated and the
        // length is in bytes.
        let status = unsafe {
            RegSetValueExW(
                handle,
                name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * size_of::<u16>()) as u32,
            )
        };
        unsafe { RegCloseKey(handle) };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(status as i32))
        }
    }
}
