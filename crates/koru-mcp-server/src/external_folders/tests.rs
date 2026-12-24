// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::test_support::MemoryStore;
use crate::{Backend as _, RequestContext};
use koru_api_client::directory_roots::{
    DirectoryEntry, DirectoryRoot, DirectoryRootIdentity, DirectoryRootState, PublicFailure,
    WorkspaceId,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// **An agent's path stays inside the folder**: names joined by `/` (or `\`),
/// `.` ignored, and nothing that climbs out or names a drive or a root.
#[test]
fn a_path_is_relative_to_the_folder_and_never_leaves_it() {
    let ok = relative_path("docs/guide/README.md").unwrap();
    assert_eq!(relative_text(&ok), "docs/guide/README.md");
    assert_eq!(
        relative_text(&relative_path(r"docs\guide").unwrap()),
        "docs/guide"
    );
    assert_eq!(relative_text(&relative_path("./docs/").unwrap()), "docs");
    assert_eq!(relative_text(&relative_path("").unwrap()), "");
    for bad in ["../secret", "docs/../../x", "C:", "C:/Windows", ".."] {
        assert!(relative_path(bad).is_err(), "{bad} must be refused");
    }
}

/// A folder's place reads as a person writes it, without Windows' long-path
/// prefix, and its name is its last part.
#[test]
fn a_folder_is_named_and_placed_as_a_person_reads_it() {
    assert_eq!(
        shown(Path::new(r"\\?\D:\projects\koru-docs")),
        r"D:\projects\koru-docs"
    );
    assert_eq!(shown(Path::new(r"\\?\UNC\server\share")), r"\\server\share");
    assert_eq!(folder_name(Path::new("/home/me/notes")), "notes");
}

/// The eight tools are a toolset of their own, so a host can leave folders
/// on disk out with `--toolsets`, and they are four that read and four that
/// change.
#[test]
fn the_folder_tools_are_the_folders_toolset() {
    for name in NAMES {
        assert_eq!(
            crate::toolsets::Toolset::of(name),
            Some(crate::toolsets::Toolset::Folders),
            "{name}"
        );
    }
    let mut both: Vec<&str> = READ_NAMES.into_iter().chain(WRITE_NAMES).collect();
    both.sort_unstable();
    let mut all = NAMES.to_vec();
    all.sort_unstable();
    assert_eq!(both, all);
}

/// **A rename stays where the item is**: the new name is one name.
#[test]
fn a_new_name_is_one_name_in_the_same_folder() {
    let entry = relative_path("docs/guide/old.md").unwrap();
    assert_eq!(
        relative_text(&sibling(&entry, "new.md").unwrap()),
        "docs/guide/new.md"
    );
    let top = relative_path("old.md").unwrap();
    assert_eq!(relative_text(&sibling(&top, "new.md").unwrap()), "new.md");
    for bad in ["", "a/b", r"a\b", "..", ".", "../x", "C:"] {
        assert!(sibling(&entry, bad).is_err(), "{bad:?} must be refused");
    }
}

/// A folder on disk as the gateway would answer for it, kept in memory. It
/// refuses what the gateway refuses: a change in a folder that is read only,
/// a save against text that changed, a name that is taken.
struct Disk {
    root: DirectoryRootId,
    workspace: WorkspaceId,
    access: Mutex<DirectoryMcpAccess>,
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    folders: Mutex<Vec<String>>,
    recycled: Mutex<Vec<String>>,
    /// A second folder, held by another workspace.
    elsewhere: DirectoryRootId,
}

fn refusal(status: u16, code: &str, message: &str) -> PublicError {
    PublicError::Failure(PublicFailure {
        status,
        code: code.into(),
        message: message.into(),
        waiting_on: Vec::new(),
        body: None,
    })
}

fn fingerprint(bytes: &[u8]) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

impl Disk {
    fn new(workspace: StoreWorkspaceId) -> Arc<Self> {
        Arc::new(Self {
            root: DirectoryRootId::new(),
            workspace: WorkspaceId::from_uuid(workspace.as_uuid()),
            access: Mutex::new(DirectoryMcpAccess::Read),
            files: Mutex::new(BTreeMap::from([(
                "notes/today.md".to_owned(),
                b"first".to_vec(),
            )])),
            folders: Mutex::new(vec!["notes".to_owned()]),
            recycled: Mutex::new(Vec::new()),
            elsewhere: DirectoryRootId::new(),
        })
    }

    fn open(&self) {
        *self.access.lock().unwrap() = DirectoryMcpAccess::ReadWrite;
    }

    fn binding(&self, id: DirectoryRootId, workspace: WorkspaceId) -> DirectoryRootState {
        DirectoryRootState {
            root: DirectoryRoot {
                id,
                workspace,
                path: DirectoryPath::from_path(Path::new(if cfg!(windows) {
                    r"C:\work\project"
                } else {
                    "/work/project"
                })),
                identity: DirectoryRootIdentity {
                    object_key: id.to_storage(),
                    ancestor_keys: Vec::new(),
                },
                position: 0,
                blocked_by: None,
                mcp_access: if id == self.root {
                    *self.access.lock().unwrap()
                } else {
                    DirectoryMcpAccess::ReadWrite
                },
            },
            status: DirectoryRootStatus::Active,
        }
    }

    fn writable(&self) -> Result<(), PublicError> {
        if self.access.lock().unwrap().allows_writing() {
            return Ok(());
        }
        Err(refusal(
            403,
            "folder_read_only",
            "This folder is read only for Bots and agents.",
        ))
    }

    fn entry(&self, path: &str, kind: DirectoryEntryKind, bytes: u64) -> DirectoryEntry {
        DirectoryEntry {
            relative: relative_path(path).unwrap(),
            name: path.rsplit('/').next().unwrap_or(path).to_owned(),
            kind,
            bytes,
            locally_available: true,
            modified_ms: None,
        }
    }

    fn found(&self, target: &DirectoryTarget) -> Result<DirectoryEntryInfo, PublicError> {
        let path = relative_text(&target.relative);
        let entry = if let Some(bytes) = self.files.lock().unwrap().get(&path) {
            self.entry(&path, DirectoryEntryKind::File, bytes.len() as u64)
        } else if self.folders.lock().unwrap().contains(&path) {
            self.entry(&path, DirectoryEntryKind::Directory, 0)
        } else {
            return Err(refusal(404, "not_found", "No such item"));
        };
        Ok(DirectoryEntryInfo {
            entry,
            identity: format!("object:{path}"),
        })
    }

    fn written(&self, path: &str) -> DirectoryWriteResult {
        let bytes = self.files.lock().unwrap()[path].clone();
        DirectoryWriteResult {
            file: DirectoryFile {
                fingerprint: fingerprint(&bytes),
                bytes,
            },
            recovery_paths: Vec::new(),
        }
    }
}

impl ExternalFolders for Disk {
    fn list(&self) -> Result<DirectoryRootsSnapshot, PublicError> {
        Ok(DirectoryRootsSnapshot {
            revision: 1,
            roots: vec![
                self.binding(self.root, self.workspace),
                self.binding(self.elsewhere, WorkspaceId::new()),
            ],
        })
    }
    fn entries(&self, target: &DirectoryTarget) -> Result<DirectoryListing, PublicError> {
        let inside = relative_text(&target.relative);
        let files = self.files.lock().unwrap();
        Ok(DirectoryListing {
            entries: files
                .iter()
                .filter(|(path, _)| {
                    path.rsplit_once('/').map_or("", |(parent, _)| parent) == inside
                })
                .map(|(path, bytes)| self.entry(path, DirectoryEntryKind::File, bytes.len() as u64))
                .collect(),
        })
    }
    fn read_file(&self, target: &DirectoryTarget) -> Result<DirectoryFile, PublicError> {
        let path = relative_text(&target.relative);
        let files = self.files.lock().unwrap();
        let bytes = files
            .get(&path)
            .ok_or_else(|| refusal(404, "not_found", "No such file"))?
            .clone();
        Ok(DirectoryFile {
            fingerprint: fingerprint(&bytes),
            bytes,
        })
    }
    fn search(&self, _: &DirectorySearchQuery) -> Result<DirectorySearchPage, PublicError> {
        Ok(DirectorySearchPage {
            hits: Vec::new(),
            roots: Vec::new(),
            next_offset: None,
        })
    }
    fn inspect_entry(&self, target: &DirectoryTarget) -> Result<DirectoryEntryInfo, PublicError> {
        self.found(target)
    }
    fn create_entry(
        &self,
        request: &CreateDirectoryEntry,
    ) -> Result<DirectoryEntryInfo, PublicError> {
        self.writable()?;
        let path = relative_text(&request.target.relative);
        let mut folders = self.folders.lock().unwrap();
        if folders.contains(&path) {
            return Err(refusal(409, "already_exists", "An item already exists"));
        }
        folders.push(path.clone());
        drop(folders);
        self.found(&request.target)
    }
    fn rename_entry(
        &self,
        request: &RenameDirectoryEntry,
    ) -> Result<DirectoryRenameResult, PublicError> {
        self.writable()?;
        let from = relative_text(&request.source.relative);
        let to = relative_text(&request.destination.relative);
        if request.expected_identity != format!("object:{from}") {
            return Err(refusal(409, "changed_on_disk", "The item changed"));
        }
        let mut files = self.files.lock().unwrap();
        if files.contains_key(&to) {
            return Err(refusal(409, "already_exists", "An item already exists"));
        }
        let bytes = files
            .remove(&from)
            .ok_or_else(|| refusal(404, "not_found", "No such item"))?;
        files.insert(to, bytes);
        drop(files);
        Ok(DirectoryRenameResult {
            source: request.source.clone(),
            entry: self.found(&request.destination)?,
        })
    }
    fn recycle_entry(
        &self,
        request: &RecycleDirectoryEntry,
    ) -> Result<DirectoryRecycleResult, PublicError> {
        self.writable()?;
        let path = relative_text(&request.target.relative);
        if request.expected_identity != format!("object:{path}") {
            return Err(refusal(409, "changed_on_disk", "The item changed"));
        }
        self.files
            .lock()
            .unwrap()
            .remove(&path)
            .ok_or_else(|| refusal(404, "not_found", "No such item"))?;
        self.recycled.lock().unwrap().push(path);
        Ok(DirectoryRecycleResult {
            target: request.target.clone(),
            kind: DirectoryEntryKind::File,
        })
    }
    fn save_file(&self, request: &SaveDirectoryFile) -> Result<DirectoryWriteResult, PublicError> {
        self.writable()?;
        let path = relative_text(&request.target.relative);
        let mut files = self.files.lock().unwrap();
        let held = files
            .get(&path)
            .ok_or_else(|| refusal(404, "not_found", "No such file"))?;
        if fingerprint(held) != request.expected_fingerprint {
            return Err(refusal(409, "changed_on_disk", "The file changed on disk"));
        }
        files.insert(path.clone(), request.bytes.clone());
        drop(files);
        Ok(self.written(&path))
    }
    fn copy_file(&self, request: &CopyDirectoryFile) -> Result<DirectoryWriteResult, PublicError> {
        self.writable()?;
        let path = relative_text(&request.target.relative);
        let mut files = self.files.lock().unwrap();
        if files.contains_key(&path) {
            return Err(refusal(409, "already_exists", "An item already exists"));
        }
        files.insert(path.clone(), request.bytes.clone());
        drop(files);
        Ok(self.written(&path))
    }
}

struct Case {
    disk: Arc<Disk>,
    backend: LocalBackend,
    workspace: String,
}

impl Case {
    /// A host that holds the folders itself, as the gateway does for Koru
    /// chats and Bots.
    fn new() -> Self {
        let store = MemoryStore::new();
        let disk = Disk::new(store.workspace());
        Self {
            backend: store.backend().with_external_folders(disk.clone()),
            workspace: store.workspace().to_storage(),
            disk,
        }
    }

    fn call(&self, tool: &str, mut arguments: Value) -> Result<Value, ToolError> {
        arguments["workspace_id"] = json!(self.workspace);
        if arguments.get("folder_id").is_none() && tool != LIST_FOLDERS {
            arguments["folder_id"] = json!(self.disk.root.to_storage());
        }
        self.backend
            .invoke(&RequestContext::local(), tool, arguments)
    }

    fn text(&self, path: &str) -> Option<String> {
        self.disk
            .files
            .lock()
            .unwrap()
            .get(path)
            .map(|bytes| String::from_utf8(bytes.clone()).unwrap())
    }
}

/// **A host that holds the folders answers the tools itself**, and an agent
/// sees each folder's access: read, until its owner opens it.
#[test]
fn a_folder_lists_with_the_access_its_owner_gave_it() {
    let case = Case::new();
    let listed = case.call(LIST_FOLDERS, json!({})).unwrap();
    let folders = listed["folders"].as_array().unwrap();
    assert_eq!(folders.len(), 1, "another workspace's folder is not listed");
    assert_eq!(folders[0]["folder_id"], case.disk.root.to_storage());
    assert_eq!(folders[0]["name"], "project");
    assert_eq!(folders[0]["access"], "read");

    case.disk.open();
    let listed = case.call(LIST_FOLDERS, json!({})).unwrap();
    assert_eq!(listed["folders"][0]["access"], "read_write");
}

/// **Read only means nothing changes**, whichever of the four an agent tries,
/// and the refusal says where the setting is.
#[test]
fn a_read_only_folder_takes_no_change() {
    let case = Case::new();
    for (tool, arguments) in [
        (WRITE, json!({"path": "new.md", "text": "hello"})),
        (CREATE_FOLDER, json!({"path": "drafts"})),
        (
            RENAME,
            json!({"path": "notes/today.md", "new_name": "x.md"}),
        ),
        (RECYCLE, json!({"path": "notes/today.md"})),
    ] {
        let error = case.call(tool, arguments).unwrap_err();
        assert_eq!(error.code, "folder_read_only", "{tool}");
    }
    assert_eq!(case.text("notes/today.md").as_deref(), Some("first"));
    assert_eq!(case.disk.files.lock().unwrap().len(), 1);
    assert!(case.disk.recycled.lock().unwrap().is_empty());
    // Reading still works.
    let read = case.call(READ, json!({"path": "notes/today.md"})).unwrap();
    assert_eq!(read["text"], "first");
}

/// **A file is created, or saved over what was read — never over what was
/// not.** Without a fingerprint a taken name is refused; with one, a file
/// changed since the read is refused.
#[test]
fn a_file_is_created_or_saved_over_exactly_what_was_read() {
    let case = Case::new();
    case.disk.open();

    let made = case
        .call(WRITE, json!({"path": "notes/new.md", "text": "one"}))
        .unwrap();
    assert_eq!(made["created"], true);
    assert_eq!(made["path"], "notes/new.md");
    assert_eq!(made["bytes"], 3);
    assert_eq!(case.text("notes/new.md").as_deref(), Some("one"));

    // The same call again does not write over the file it just made.
    let taken = case
        .call(WRITE, json!({"path": "notes/new.md", "text": "two"}))
        .unwrap_err();
    assert_eq!(taken.code, "already_exists");
    assert!(taken.message.contains("fingerprint"), "{}", taken.message);
    assert_eq!(case.text("notes/new.md").as_deref(), Some("one"));

    // Read, then save over what was read.
    let read = case.call(READ, json!({"path": "notes/today.md"})).unwrap();
    let saved = case
        .call(
            WRITE,
            json!({"path": "notes/today.md", "text": "second", "fingerprint": read["fingerprint"]}),
        )
        .unwrap();
    assert_eq!(saved["created"], false);
    assert_eq!(case.text("notes/today.md").as_deref(), Some("second"));
    assert_ne!(saved["fingerprint"], read["fingerprint"]);

    // The old fingerprint no longer names the file: someone else's text is
    // not written over.
    let stale = case
        .call(
            WRITE,
            json!({"path": "notes/today.md", "text": "third", "fingerprint": read["fingerprint"]}),
        )
        .unwrap_err();
    assert_eq!(stale.code, "changed_on_disk");
    assert_eq!(case.text("notes/today.md").as_deref(), Some("second"));

    // The fingerprint a save answers is the one the next save takes.
    case.call(
        WRITE,
        json!({"path": "notes/today.md", "text": "third", "fingerprint": saved["fingerprint"]}),
    )
    .unwrap();
    assert_eq!(case.text("notes/today.md").as_deref(), Some("third"));
}

/// A partial read still answers the whole file's fingerprint.
#[test]
fn a_partial_read_names_the_whole_file() {
    let case = Case::new();
    let whole = case.call(READ, json!({"path": "notes/today.md"})).unwrap();
    let part = case
        .call(
            READ,
            json!({"path": "notes/today.md", "offset": 1, "length": 2}),
        )
        .unwrap();
    assert_eq!(part["text"], "ir");
    assert_eq!(part["eof"], false);
    assert_eq!(part["fingerprint"], whole["fingerprint"]);
}

/// A folder is made, an item renamed where it is, and an item moved to the
/// Recycle Bin — each reported by the path it now has.
#[test]
fn a_folder_is_made_an_item_renamed_and_an_item_moved_to_the_recycle_bin() {
    let case = Case::new();
    case.disk.open();

    let made = case
        .call(CREATE_FOLDER, json!({"path": "notes/drafts"}))
        .unwrap();
    assert_eq!(made["path"], "notes/drafts");
    assert_eq!(made["kind"], "folder");

    let renamed = case
        .call(
            RENAME,
            json!({"path": "notes/today.md", "new_name": "yesterday.md"}),
        )
        .unwrap();
    assert_eq!(renamed["from"], "notes/today.md");
    assert_eq!(renamed["path"], "notes/yesterday.md");
    assert_eq!(case.text("notes/yesterday.md").as_deref(), Some("first"));
    assert_eq!(case.text("notes/today.md"), None);

    // A name with a folder in it would be a move, which this is not.
    let moved = case
        .call(
            RENAME,
            json!({"path": "notes/yesterday.md", "new_name": "../up.md"}),
        )
        .unwrap_err();
    assert_eq!(moved.code, "invalid_request");

    let gone = case
        .call(RECYCLE, json!({"path": "notes/yesterday.md"}))
        .unwrap();
    assert_eq!(gone["moved_to"], "recycle_bin");
    assert_eq!(gone["path"], "notes/yesterday.md");
    assert_eq!(
        *case.disk.recycled.lock().unwrap(),
        vec!["notes/yesterday.md".to_owned()]
    );
    assert_eq!(case.text("notes/yesterday.md"), None);
}

/// **The attached folder itself is not an item to change**, and a folder of
/// another workspace is not reached by naming its id under this one.
#[test]
fn the_folder_itself_and_another_workspaces_folder_are_out_of_reach() {
    let case = Case::new();
    case.disk.open();
    for (tool, arguments) in [
        (WRITE, json!({"path": "", "text": "x"})),
        (CREATE_FOLDER, json!({"path": "/"})),
        (RENAME, json!({"path": "", "new_name": "other"})),
        (RECYCLE, json!({"path": "."})),
    ] {
        let error = case.call(tool, arguments).unwrap_err();
        assert_eq!(error.code, "invalid_request", "{tool}");
        assert!(error.message.contains("not the folder itself"), "{tool}");
    }
    let elsewhere = case.disk.elsewhere.to_storage();
    for (tool, arguments) in [
        (LIST_ENTRIES, json!({"folder_id": elsewhere})),
        (READ, json!({"folder_id": elsewhere, "path": "a.md"})),
        (
            WRITE,
            json!({"folder_id": elsewhere, "path": "a.md", "text": "x"}),
        ),
        (RECYCLE, json!({"folder_id": elsewhere, "path": "a.md"})),
    ] {
        let error = case.call(tool, arguments).unwrap_err();
        assert_eq!(error.code, "invalid_request", "{tool}");
        assert!(
            error.message.contains("not a folder of this workspace"),
            "{tool}"
        );
    }
    assert_eq!(case.disk.files.lock().unwrap().len(), 1);
}
