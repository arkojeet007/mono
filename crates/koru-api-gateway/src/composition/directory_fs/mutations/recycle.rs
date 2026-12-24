// SPDX-License-Identifier: MPL-2.0

//! **Moving one item to the Recycle Bin** (the user, 2026-12-20: "I should be
//! able to delete files too").
//!
//! Windows recycles through the Shell, and the Shell takes a pathname, not a
//! handle: the object this code reviewed cannot itself be the thing it is told
//! to move, and a handle that stops the name being given to another object
//! also stops the Shell moving it (directory-workspaces VERIFICATION, I4). The
//! first delivery left Delete out for that reason. The user then chose to take
//! it as every file manager does (2026-12-20), with what can be done around it:
//!
//! - everything is checked while the name cannot change: the folders above
//!   are held, the item is the reviewed object, and it is one the workspace
//!   includes;
//! - a second handle, one the Shell can move the item past, stays open across
//!   the Shell's work, so afterwards this code knows whether the object it
//!   reviewed is the one now in the Recycle Bin, and says so when it is not;
//! - nothing is ever deleted outright: an item the Shell would remove rather
//!   than recycle is refused before it is touched.
//!
//! Whatever was moved can be restored from the Recycle Bin.

use super::*;

/// The reviewed object is not in the Recycle Bin though the Shell moved
/// something. Nothing is lost: what moved is in the Recycle Bin.
fn unconfirmed() -> DirectoryError {
    DirectoryError::new(
        "recycle_unconfirmed",
        "The item could not be confirmed in the Recycle Bin. Another item may have taken its place and been moved instead; look in the Recycle Bin.",
    )
}

#[cfg(windows)]
fn open_watch(path: &Path) -> DirectoryResult<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES,
    };
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(7) // Read, write and delete: the Shell may move the item.
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)
        .map_err(io_error)
}

/// Whether `path` — where a held object now is — lies in a volume's Recycle
/// Bin: the first folder under the volume, whichever volume it is.
#[cfg(any(windows, test))]
fn in_recycle_bin(path: &Path) -> bool {
    path.components()
        .find_map(|part| match part {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .is_some_and(|first| first.to_string_lossy().eq_ignore_ascii_case("$RECYCLE.BIN"))
}

pub(in super::super) fn recycle(
    root: &DirectoryRoot,
    request: &RecycleDirectoryEntry,
) -> DirectoryResult<DirectoryRecycleResult> {
    if request.target.root != root.id {
        return Err(invalid("The target belongs to another root"));
    }
    let relative = relative_path(&request.target.relative)?;
    if request.expected_identity.is_empty() {
        return Err(invalid("The reviewed item identity is required"));
    }
    #[cfg(not(windows))]
    {
        let _ = relative;
        return Err(unavailable());
    }
    #[cfg(windows)]
    {
        let _writer = writes::WRITER.lock().map_err(|_| {
            DirectoryError::new("filesystem_error", "A prior file operation failed")
        })?;
        let held_parent = parent(root, &relative)?;
        let source = held_parent
            .path
            .join(relative.file_name().expect("validated filename"));
        // While this is open, nothing else can be given the item's name.
        let guard = open_entry(&source, false)?;
        let metadata = guard.metadata().map_err(io_error)?;
        if file_identity(&guard)? != request.expected_identity {
            return Err(changed());
        }
        if linked(&metadata) || !local(&metadata) || (!metadata.is_dir() && !metadata.is_file()) {
            return Err(DirectoryError::new(
                "unsupported_file",
                "Open this item in its app",
            ));
        }
        let canonical = canonical_relative(root, &guard)?;
        let canonical_path = held_path(&guard)?;
        if held_parent
            .rules
            .excluded(&canonical_path, metadata.is_dir())
        {
            return Err(DirectoryError::new(
                "not_found",
                "This item is excluded from the workspace",
            ));
        }
        // The same object, through a handle the Shell can move it past.
        let watch = open_watch(&canonical_path)?;
        if file_identity(&watch)? != request.expected_identity {
            return Err(changed());
        }
        // From here until the Shell has it, the name is not held.
        drop(guard);
        shell::recycle(&canonical_path)?;
        // Where the reviewed object is now says what was moved.
        if !held_path(&watch).is_ok_and(|now| in_recycle_bin(&now)) {
            return Err(unconfirmed());
        }
        Ok(DirectoryRecycleResult {
            target: DirectoryTarget {
                root: root.id,
                relative: canonical,
            },
            kind: if metadata.is_dir() {
                DirectoryEntryKind::Directory
            } else {
                DirectoryEntryKind::File
            },
        })
    }
}

/// The Shell's own delete, told to recycle and stopped where it would not.
#[cfg(windows)]
mod shell {
    use super::*;
    use std::{cell::Cell, rc::Rc};
    use windows::Win32::Foundation::E_ABORT;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoUninitialize, IBindCtx,
    };
    use windows::Win32::UI::Shell::{
        FOF_ALLOWUNDO, FOF_NO_UI, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation,
        IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
        SHCreateItemFromParsingName, TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows::core::{HRESULT, PCWSTR, Ref, Result as ComResult};

    /// What the Shell told the sink about the one item.
    #[derive(Default)]
    struct Outcome {
        /// The Shell was going to delete it outright; it was stopped.
        refused: Cell<bool>,
        /// It is in the Recycle Bin.
        recycled: Cell<bool>,
    }

    #[windows::core::implement(IFileOperationProgressSink)]
    struct Sink(Rc<Outcome>);

    #[allow(non_snake_case)]
    impl IFileOperationProgressSink_Impl for Sink_Impl {
        fn StartOperations(&self) -> ComResult<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> ComResult<()> {
            Ok(())
        }
        fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> ComResult<()> {
            Ok(())
        }
        fn PostRenameItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> ComResult<()> {
            Ok(())
        }
        fn PreMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> ComResult<()> {
            Ok(())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> ComResult<()> {
            Ok(())
        }
        fn PreCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> ComResult<()> {
            Ok(())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> ComResult<()> {
            Ok(())
        }
        /// The Shell sets this flag only on an item it is going to recycle.
        /// Without it the item would be deleted outright — a volume with no
        /// Recycle Bin, or an item too large for it — so the delete is
        /// stopped here, before the item is touched.
        fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> ComResult<()> {
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
                self.0.refused.set(true);
                return Err(E_ABORT.into());
            }
            Ok(())
        }
        /// A recycled item comes back as the one now in the Recycle Bin.
        fn PostDeleteItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            deleted: HRESULT,
            recycled: Ref<IShellItem>,
        ) -> ComResult<()> {
            if deleted.is_ok() && !recycled.is_null() {
                self.0.recycled.set(true);
            }
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> ComResult<()> {
            Ok(())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> ComResult<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> ComResult<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> ComResult<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> ComResult<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> ComResult<()> {
            Ok(())
        }
    }

    fn com(error: windows::core::Error) -> DirectoryError {
        // HRESULT_FROM_WIN32 of file-not-found and path-not-found.
        let missing = matches!(error.code().0 as u32, 0x8007_0002 | 0x8007_0003);
        DirectoryError::new(
            if missing {
                "not_found"
            } else {
                "filesystem_error"
            },
            error.message(),
        )
    }

    /// `path` as the Shell parses it: without the long-path prefix, and ended.
    fn parsing_name(path: &Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        let verbatim: Vec<u16> = r"\\?\".encode_utf16().collect();
        let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
        let mut name: Vec<u16> = if wide.starts_with(&unc) {
            r"\\"
                .encode_utf16()
                .chain(wide[unc.len()..].iter().copied())
                .collect()
        } else if wide.starts_with(&verbatim) {
            wide[verbatim.len()..].to_vec()
        } else {
            wide
        };
        name.push(0);
        name
    }

    /// Move the item at `path` to the Recycle Bin, or leave it where it is.
    ///
    /// On a thread of its own: the Shell wants a single-threaded apartment,
    /// and the worker this is called on is not this code's to initialise.
    pub(super) fn recycle(path: &Path) -> DirectoryResult<()> {
        let name = parsing_name(path);
        std::thread::Builder::new()
            .name("koru-recycle".into())
            .spawn(move || {
                // SAFETY: initialised and uninitialised on this thread alone;
                // every COM object `operate` makes is dropped before it returns.
                unsafe {
                    CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
                        .ok()
                        .map_err(com)?;
                    let result = operate(&name);
                    CoUninitialize();
                    result
                }
            })
            .map_err(io_error)?
            .join()
            .map_err(|_| {
                DirectoryError::new("filesystem_error", "The Recycle Bin did not answer")
            })?
    }

    /// # Safety
    /// COM is initialised on this thread, and `name` ends in a NUL.
    unsafe fn operate(name: &[u16]) -> DirectoryResult<()> {
        let outcome = Rc::new(Outcome::default());
        // SAFETY: `name` is a live NUL-terminated string for each call that
        // reads it; the interfaces are used on the thread that made them.
        unsafe {
            let item: IShellItem =
                SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None::<&IBindCtx>)
                    .map_err(com)?;
            let operation: IFileOperation =
                CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(com)?;
            // No dialog of any kind: this process has no window to own one.
            operation
                .SetOperationFlags(
                    FOF_NO_UI | FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE,
                )
                .map_err(com)?;
            let sink: IFileOperationProgressSink = Sink(outcome.clone()).into();
            operation.DeleteItem(&item, &sink).map_err(com)?;
            let performed = operation.PerformOperations();
            if outcome.refused.get() {
                return Err(DirectoryError::new(
                    "recycle_unavailable",
                    "This item cannot be moved to the Recycle Bin from here. It was not deleted.",
                ));
            }
            performed.map_err(com)?;
            if operation.GetAnyOperationsAborted().map_err(com)?.as_bool()
                || !outcome.recycled.get()
            {
                return Err(DirectoryError::new(
                    "filesystem_error",
                    "The item could not be moved to the Recycle Bin",
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "recycle/tests.rs"]
mod tests;
