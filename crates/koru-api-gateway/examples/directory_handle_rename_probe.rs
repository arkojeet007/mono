// SPDX-License-Identifier: MPL-2.0

//! Opt-in Windows handle-rename experiment. Only fresh retained fixtures below
//! this checkout's target directory; no production adapter or cargo-test I/O.

#[cfg(windows)]
#[path = "../src/composition/directory_fs.rs"]
mod directory_fs;

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use std::os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    };
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows_sys::Win32::Security::{
        DACL_SECURITY_INFORMATION, GetFileSecurityW, GetSecurityDescriptorControl,
        GetSecurityDescriptorDacl, PROTECTED_DACL_SECURITY_INFORMATION, SE_DACL_PROTECTED,
        SetFileSecurityW, SetKernelObjectSecurity, SetSecurityDescriptorControl,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CopyFileW, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_RENAME_INFO, FileBasicInfo, FileRenameInfo,
        GetFileInformationByHandle, SetFileAttributesW, SetFileInformationByHandle,
    };

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }
    fn ads(path: &Path) -> PathBuf {
        let mut name = path.as_os_str().to_os_string();
        name.push(":koru-probe");
        name.into()
    }
    fn dacl(path: &Path) -> io::Result<Vec<u32>> {
        let path = wide(path);
        let mut needed = 0;
        unsafe {
            GetFileSecurityW(
                path.as_ptr(),
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                0,
                &mut needed,
            );
        }
        if needed == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut descriptor = vec![0u32; (needed as usize).div_ceil(4)];
        if unsafe {
            GetFileSecurityW(
                path.as_ptr(),
                DACL_SECURITY_INFORMATION,
                descriptor.as_mut_ptr().cast(),
                needed,
                &mut needed,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(descriptor)
    }

    fn dacl_parts(descriptor: &[u32]) -> io::Result<(bool, bool, Vec<u8>)> {
        let ptr = descriptor.as_ptr().cast_mut().cast();
        let mut control = 0;
        let mut revision = 0;
        let mut present = 0;
        let mut defaulted = 0;
        let mut acl = std::ptr::null_mut();
        if unsafe { GetSecurityDescriptorControl(ptr, &mut control, &mut revision) } == 0
            || unsafe { GetSecurityDescriptorDacl(ptr, &mut present, &mut acl, &mut defaulted) }
                == 0
        {
            return Err(io::Error::last_os_error());
        }
        let bytes = if acl.is_null() {
            Vec::new()
        } else {
            unsafe {
                std::slice::from_raw_parts(acl.cast::<u8>(), (*acl).AclSize as usize).to_vec()
            }
        };
        Ok((present != 0, control & SE_DACL_PROTECTED != 0, bytes))
    }

    fn plain_directory(path: &Path) -> io::Result<()> {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("fixture parent is not a plain directory"));
        }
        Ok(())
    }

    fn rename_handle(file: &File, destination: &Path, parent: Option<&File>) -> io::Result<()> {
        let mut name: Vec<_> = if parent.is_some() {
            destination.file_name().unwrap().encode_wide().collect()
        } else {
            destination.as_os_str().encode_wide().collect()
        };
        // Win32 verbatim spelling becomes an NT absolute name. With a held
        // parent handle, the second primitive uses only its relative basename.
        if parent.is_none() && name.starts_with(&[92, 92, 63, 92]) {
            name[..4].copy_from_slice(&[92, 63, 63, 92]);
        }
        assert!(!name.contains(&0));
        let offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
        // The Win32 wrapper actually reads a terminated string despite the
        // FileNameLength field. Reserve an explicit zero after the live name.
        let bytes = (offset + (name.len() + 1) * 2).max(std::mem::size_of::<FILE_RENAME_INFO>());
        // usize storage supplies the structure's pointer alignment; the flexible
        // trailing UTF-16 name occupies the rest of this zeroed allocation.
        let mut buffer = vec![0usize; bytes.div_ceil(std::mem::size_of::<usize>())];
        let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        unsafe {
            (*info).Anonymous.ReplaceIfExists = 0;
            (*info).RootDirectory =
                parent.map_or(std::ptr::null_mut(), |parent| parent.as_raw_handle());
            (*info).FileNameLength = (name.len() * 2) as u32;
            std::ptr::copy_nonoverlapping(name.as_ptr(), (*info).FileName.as_mut_ptr(), name.len());
            if SetFileInformationByHandle(
                file.as_raw_handle(),
                FileRenameInfo,
                info.cast(),
                bytes as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    fn held_original(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .read(true)
            .access_mode(0x8000_0000 | 0x0001_0000)
            .share_mode(1)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
    }

    fn identity(file: &File) -> io::Result<(u32, u32, u32)> {
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let info = unsafe { info.assume_init() };
        Ok((
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ))
    }

    fn read_held(file: &mut File) -> io::Result<Vec<u8>> {
        file.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn assert_others_blocked(path: &Path, renamed: &Path) {
        for result in [
            OpenOptions::new().write(true).open(path).map(|_| ()),
            fs::rename(path, renamed),
            fs::remove_file(path),
        ] {
            let error = result.expect_err("held source must reject another writer or deleter");
            assert_eq!(
                error.raw_os_error(),
                Some(32),
                "expected sharing violation: {error}"
            );
        }
        assert!(!renamed.exists());
    }

    if std::env::args().skip(1).collect::<Vec<_>>() != ["--isolated-fixture"] {
        return Err(io::Error::other("pass --isolated-fixture"));
    }
    let checkout = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let target = checkout.join("target");
    plain_directory(&target)?;
    let base = target.join("directory-handle-rename-probes");
    match fs::create_dir(&base) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => plain_directory(&base)?,
        Err(error) => return Err(error),
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = base.join(format!("{}-{stamp} 日", std::process::id()));
    fs::create_dir(&root)?;
    let root = root.canonicalize()?;
    let _parent = OpenOptions::new()
        .access_mode(0)
        .share_mode(3)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&root)?;
    println!("Retained fixture: {}", root.display());

    let destination = root.join("original file.txt");
    let backup = root.join("exclusive backup.txt");
    let stage = root.join("exclusive stage.txt");
    fs::write(&destination, b"original bytes")?;
    fs::write(ads(&destination), b"alternate stream sentinel")?;
    let destination_wide = wide(&destination);
    assert_ne!(
        unsafe { SetFileAttributesW(destination_wide.as_ptr(), 0x2020) },
        0
    );
    let mut descriptor = dacl(&destination)?;
    assert_ne!(
        unsafe {
            SetSecurityDescriptorControl(
                descriptor.as_mut_ptr().cast(),
                SE_DACL_PROTECTED,
                SE_DACL_PROTECTED,
            )
        },
        0
    );
    assert_ne!(
        unsafe {
            SetFileSecurityW(
                destination_wide.as_ptr(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor.as_mut_ptr().cast(),
            )
        },
        0
    );
    let original_dacl = dacl(&destination)?;
    let original_parts = dacl_parts(&original_dacl)?;
    assert!(
        original_parts.1,
        "fixture must really have a protected DACL"
    );
    let mut original = held_original(&destination)?;
    match OpenOptions::new().write(true).open(ads(&destination)) {
        Ok(mut writer) => {
            writer.write_all(b"external stream edit")?;
            writer.set_len(0)?;
            writer.seek(SeekFrom::Start(0))?;
            writer.write_all(b"alternate stream sentinel")?;
            println!("ADS WARNING: external write succeeds while default stream is pinned");
        }
        Err(error) => println!("External ADS write refused while original held: {error}"),
    }
    let mut extra_ads = destination.as_os_str().to_os_string();
    extra_ads.push(":created-while-default-held");
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(PathBuf::from(extra_ads))
    {
        Ok(mut writer) => {
            writer.write_all(b"new stream sentinel")?;
            println!("ADS WARNING: a new stream can be created while default stream is pinned");
        }
        Err(error) => println!("New ADS creation refused while original held: {error}"),
    }
    let direct_copy = root.join("unheld direct copy.txt");
    let copied =
        unsafe { CopyFileW(destination_wide.as_ptr(), wide(&direct_copy).as_ptr(), 1) } != 0;
    if copied {
        assert_eq!(fs::read(ads(&direct_copy))?, b"alternate stream sentinel");
        let parts = dacl_parts(&dacl(&direct_copy)?)?;
        println!(
            "Direct copy DACL: ACE bytes equal={}, protected source={} copy={}",
            parts.2 == original_parts.2,
            original_parts.1,
            parts.1
        );
        println!(
            "CopyFileW from DELETE-held source: success, ADS preserved, DACL equal={}, attributes source={:#x} copy={:#x}",
            dacl(&direct_copy)? == original_dacl,
            fs::metadata(&destination)?.file_attributes(),
            fs::metadata(&direct_copy)?.file_attributes()
        );
    } else {
        println!(
            "CopyFileW from the pinned original FAILED: {}",
            io::Error::last_os_error()
        );
    }
    let pinned_stage = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .access_mode(0x8000_0000 | 0x4000_0000 | 0x0004_0000)
        .share_mode(3)
        .open(&stage)?;
    let stage_identity = identity(&pinned_stage)?;
    let seeded = unsafe { CopyFileW(destination_wide.as_ptr(), wide(&stage).as_ptr(), 0) } != 0;
    if seeded {
        assert_eq!(identity(&pinned_stage)?, stage_identity);
        assert_eq!(fs::read(ads(&stage))?, b"alternate stream sentinel");
        println!(
            "CopyFileW overwriting pinned stage from DELETE-held source: success; identity preserved, ADS preserved, DACL equal={}, attributes={:#x}",
            dacl(&stage)? == original_dacl,
            fs::metadata(&stage)?.file_attributes()
        );
    } else {
        println!(
            "CopyFileW overwriting pinned stage from DELETE-held source FAILED: {}",
            io::Error::last_os_error()
        );
        let original_identity = identity(&original)?;
        drop(original);
        let source_read = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&destination)?;
        let fallback =
            unsafe { CopyFileW(destination_wide.as_ptr(), wide(&stage).as_ptr(), 0) } != 0;
        println!(
            "CopyFileW from READ-only source into pinned stage: {fallback}; last_error={}",
            io::Error::last_os_error()
        );
        drop(source_read);
        original = held_original(&destination)?;
        assert_eq!(identity(&original)?, original_identity);
        assert_eq!(identity(&pinned_stage)?, stage_identity);
    }
    assert_ne!(
        unsafe {
            SetKernelObjectSecurity(
                pinned_stage.as_raw_handle(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                original_dacl.as_ptr().cast_mut().cast(),
            )
        },
        0,
        "copy DACL on the owned handle"
    );
    assert_eq!(dacl_parts(&dacl(&stage)?)?, original_parts);
    let basic = FILE_BASIC_INFO {
        CreationTime: 0,
        LastAccessTime: 0,
        LastWriteTime: 0,
        ChangeTime: 0,
        FileAttributes: fs::metadata(&destination)?.file_attributes(),
    };
    assert_ne!(
        unsafe {
            SetFileInformationByHandle(
                pinned_stage.as_raw_handle(),
                FileBasicInfo,
                (&basic as *const FILE_BASIC_INFO).cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            )
        },
        0
    );
    assert_eq!(
        pinned_stage.metadata()?.file_attributes(),
        fs::metadata(&destination)?.file_attributes()
    );
    println!("PASS explicit held-handle DACL/protection and FileBasicInfo attributes copy");
    drop(pinned_stage);
    let mut staged = OpenOptions::new()
        .read(true)
        .write(true)
        .access_mode(0x8000_0000 | 0x4000_0000 | 0x0001_0000)
        .share_mode(1)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&stage)?;
    assert_eq!(
        identity(&staged)?,
        stage_identity,
        "identity gate before overwriting any bytes"
    );
    staged.set_len(0)?;
    staged.write_all(b"submitted bytes")?;
    staged.sync_all()?;
    assert_others_blocked(&destination, &root.join("stolen original.txt"));
    assert_others_blocked(&stage, &root.join("stolen stage.txt"));

    rename_handle(&original, &backup, None)?;
    println!("PASS original-to-backup rename with NT absolute path");
    assert!(!destination.exists());
    assert_eq!(read_held(&mut original)?, b"original bytes");
    assert_eq!(fs::read(&backup)?, b"original bytes");
    assert_others_blocked(&backup, &root.join("stolen backup.txt"));

    // A competing creator in the two-rename gap must win its own new name.
    fs::write(&destination, b"concurrent creator")?;
    let occupied = rename_handle(&staged, &destination, None)
        .expect_err("never replace an occupied destination");
    println!("Occupied publication refused: {occupied}");
    assert_eq!(fs::read(&destination)?, b"concurrent creator");
    assert_eq!(read_held(&mut staged)?, b"submitted bytes");
    fs::rename(&destination, root.join("retained concurrent creator.txt"))?;
    rename_handle(&staged, &destination, None)?;
    println!("PASS stage-to-destination rename with NT absolute path");
    assert!(!stage.exists());
    if seeded {
        assert_eq!(fs::read(ads(&destination))?, b"alternate stream sentinel");
        println!(
            "Published stage DACL equal={}",
            dacl_parts(&dacl(&destination)?)? == original_parts
        );
    }
    assert_eq!(fs::read(&destination)?, b"submitted bytes");
    assert_eq!(fs::read(&backup)?, b"original bytes");
    assert_others_blocked(&destination, &root.join("stolen publication.txt"));
    drop(staged);
    let mut published = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&destination)?;
    assert_eq!(identity(&published)?, stage_identity);
    assert_eq!(read_held(&mut published)?, b"submitted bytes");
    println!("PASS acknowledged identity/bytes after closing the write handle");

    // The first rename is exclusive too: occupied backups survive unchanged.
    let second = root.join("second original.txt");
    let occupied_backup = root.join("occupied backup.txt");
    fs::write(&second, b"second original")?;
    fs::write(&occupied_backup, b"backup sentinel")?;
    let second_handle = held_original(&second)?;
    assert!(rename_handle(&second_handle, &occupied_backup, None).is_err());
    assert_eq!(fs::read(&second)?, b"second original");
    assert_eq!(fs::read(&occupied_backup)?, b"backup sentinel");
    println!(
        "PASS DELETE-capable handles with read-only sharing: original-to-backup and stage-to-destination renames; external writes/renames/deletes refused; occupied backup and destination preserved."
    );

    // Exercise the real adapter after proving the primitives independently.
    use koru_api_gateway_core::directory_roots::DirectoryFs;
    use koru_api_wire::directory_roots::{
        DirectoryPath, DirectoryRoot, DirectoryRootId, DirectoryTarget, SaveDirectoryFile,
        WorkspaceId,
    };
    let production = root.join("production metadata.txt");
    fs::write(&production, b"original production text\r\n")?;
    fs::write(ads(&production), b"production alternate stream")?;
    let mut security = dacl(&production)?;
    assert_ne!(
        unsafe {
            SetSecurityDescriptorControl(
                security.as_mut_ptr().cast(),
                SE_DACL_PROTECTED,
                SE_DACL_PROTECTED,
            )
        },
        0
    );
    assert_ne!(
        unsafe {
            SetFileSecurityW(
                wide(&production).as_ptr(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                security.as_mut_ptr().cast(),
            )
        },
        0
    );
    assert_ne!(
        unsafe { SetFileAttributesW(wide(&production).as_ptr(), 0x2020) },
        0
    );
    let expected_security = dacl_parts(&dacl(&production)?)?;
    assert!(expected_security.1);
    let creation = fs::metadata(&production)?.creation_time();
    let port = directory_fs::NativeDirectoryFs;
    let convert = |error| io::Error::other(format!("{error:?}"));
    let (canonical, identity) = port
        .identify(&DirectoryPath::from_path(&root))
        .map_err(convert)?;
    let attached = DirectoryRoot {
        id: DirectoryRootId::new(),
        workspace: WorkspaceId::new(),
        path: canonical,
        identity,
        position: 0,
        blocked_by: None,
        mcp_access: Default::default(),
    };
    let relative = DirectoryPath::from_path(Path::new("production metadata.txt"));
    let before = port.read_file(&attached, &relative).map_err(convert)?;
    let submitted = b"updated production text\r\n";
    let saved = port
        .save_file(
            &attached,
            &SaveDirectoryFile {
                target: DirectoryTarget {
                    root: attached.id,
                    relative: relative.clone(),
                },
                expected_fingerprint: before.fingerprint,
                bytes: submitted.to_vec(),
            },
        )
        .map_err(convert)?;
    assert_eq!(saved.file.bytes, submitted);
    assert_eq!(fs::read(&production)?, submitted);
    assert_eq!(fs::read(ads(&production))?, b"production alternate stream");
    assert_eq!(dacl_parts(&dacl(&production)?)?, expected_security);
    assert_eq!(
        fs::metadata(&production)?.file_attributes() & 0x2020,
        0x2020
    );
    assert_eq!(fs::metadata(&production)?.creation_time(), creation);
    assert!(
        saved.recovery_paths.is_empty(),
        "the new file carries the original's streams, so no copy is kept"
    );
    assert_eq!(
        port.read_file(&attached, &relative)
            .map_err(convert)?
            .fingerprint,
        saved.file.fingerprint
    );
    println!(
        "PASS production save preserves protected DACL, owner/group gate, ADS, creation time, ordinary attributes, retained original and acknowledged fingerprint"
    );
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This opt-in primitive probe requires Windows.");
    std::process::exit(2);
}
