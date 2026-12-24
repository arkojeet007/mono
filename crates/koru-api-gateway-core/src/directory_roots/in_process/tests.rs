// SPDX-License-Identifier: MPL-2.0

use super::*;
use std::path::Path;
use std::sync::Mutex;

/// A folder on disk kept in memory, answering what the native port answers.
#[derive(Default)]
struct Memory {
    files: Mutex<Vec<(DirectoryPath, Vec<u8>)>>,
    recycled: Mutex<Vec<DirectoryPath>>,
}

fn at(path: &str) -> DirectoryPath {
    DirectoryPath::from_path(Path::new(path))
}

fn fingerprint(bytes: &[u8]) -> String {
    format!(
        "{}:{}",
        bytes.len(),
        bytes.iter().map(|b| *b as u64).sum::<u64>()
    )
}

impl Memory {
    fn held(&self, path: &DirectoryPath) -> Option<Vec<u8>> {
        self.files
            .lock()
            .unwrap()
            .iter()
            .find(|(held, _)| held == path)
            .map(|(_, bytes)| bytes.clone())
    }
    fn put(&self, path: &DirectoryPath, bytes: &[u8]) -> DirectoryWriteResult {
        let mut files = self.files.lock().unwrap();
        files.retain(|(held, _)| held != path);
        files.push((path.clone(), bytes.to_vec()));
        DirectoryWriteResult {
            file: DirectoryFile {
                bytes: bytes.to_vec(),
                fingerprint: fingerprint(bytes),
            },
            recovery_paths: Vec::new(),
        }
    }
    fn info(&self, path: &DirectoryPath) -> DirectoryResult<DirectoryEntryInfo> {
        let bytes = self
            .held(path)
            .ok_or_else(|| DirectoryError::new("not_found", "fixture"))?;
        Ok(DirectoryEntryInfo {
            entry: DirectoryEntry {
                relative: path.clone(),
                name: "fixture".into(),
                kind: DirectoryEntryKind::File,
                bytes: bytes.len() as u64,
                locally_available: true,
                modified_ms: None,
            },
            identity: "object".into(),
        })
    }
}

impl DirectoryFs for Memory {
    fn supports_mutations(&self) -> bool {
        true
    }
    fn inspect_entry(
        &self,
        _: &DirectoryRoot,
        path: &DirectoryPath,
    ) -> DirectoryResult<DirectoryEntryInfo> {
        self.info(path)
    }
    fn recycle_entry(
        &self,
        _: &DirectoryRoot,
        request: &RecycleDirectoryEntry,
    ) -> DirectoryResult<DirectoryRecycleResult> {
        self.info(&request.target.relative)?;
        self.files
            .lock()
            .unwrap()
            .retain(|(held, _)| *held != request.target.relative);
        self.recycled
            .lock()
            .unwrap()
            .push(request.target.relative.clone());
        Ok(DirectoryRecycleResult {
            target: request.target.clone(),
            kind: DirectoryEntryKind::File,
        })
    }
    fn save_file(
        &self,
        _: &DirectoryRoot,
        request: &SaveDirectoryFile,
    ) -> DirectoryResult<DirectoryWriteResult> {
        let held = self
            .held(&request.target.relative)
            .ok_or_else(|| DirectoryError::new("not_found", "fixture"))?;
        if fingerprint(&held) != request.expected_fingerprint {
            return Err(DirectoryError::new("changed_on_disk", "fixture"));
        }
        Ok(self.put(&request.target.relative, &request.bytes))
    }
    fn copy_file(
        &self,
        _: &DirectoryRoot,
        request: &CopyDirectoryFile,
    ) -> DirectoryResult<DirectoryWriteResult> {
        if self.held(&request.target.relative).is_some() {
            return Err(DirectoryError::new("already_exists", "fixture"));
        }
        Ok(self.put(&request.target.relative, &request.bytes))
    }
    fn external_path(
        &self,
        _: &DirectoryRoot,
        relative: &DirectoryPath,
    ) -> DirectoryResult<DirectoryPath> {
        Ok(relative.clone())
    }
    fn identify(
        &self,
        path: &DirectoryPath,
    ) -> DirectoryResult<(DirectoryPath, DirectoryRootIdentity)> {
        Ok((
            path.clone(),
            DirectoryRootIdentity {
                object_key: "fixture".into(),
                ancestor_keys: Vec::new(),
            },
        ))
    }
    fn resolve(
        &self,
        _: &DirectoryPath,
        _: &[DirectoryRootState],
    ) -> DirectoryResult<ResolvedDirectory> {
        panic!("not needed")
    }
    fn entries(&self, _: &DirectoryRoot, _: &DirectoryPath) -> DirectoryResult<DirectoryListing> {
        Ok(DirectoryListing {
            entries: self
                .files
                .lock()
                .unwrap()
                .iter()
                .map(|(path, _)| self.info(path).unwrap().entry)
                .collect(),
        })
    }
    fn read_file(&self, _: &DirectoryRoot, path: &DirectoryPath) -> DirectoryResult<DirectoryFile> {
        let bytes = self
            .held(path)
            .ok_or_else(|| DirectoryError::new("not_found", "fixture"))?;
        Ok(DirectoryFile {
            fingerprint: fingerprint(&bytes),
            bytes,
        })
    }
}

fn code<T>(result: Result<T, FolderError>) -> String {
    match result {
        Ok(_) => "ok".into(),
        Err(FolderError::Failure(failure)) => failure.code,
        Err(FolderError::Transport(error)) => format!("transport: {error}"),
    }
}

/// A gateway over a Store of its own, one workspace, and a folder on disk
/// holding `notes.md`.
struct Host {
    _dir: tempfile::TempDir,
    state: Arc<GatewayState>,
    store: koru_store_server::StoreWorkerClient,
    disk: Arc<Memory>,
    profile: koru_store_core::ProfileId,
    workspace: WorkspaceId,
    other: WorkspaceId,
}

fn person() -> GatewayPrincipal {
    GatewayPrincipal {
        label: "desktop".into(),
        scopes: vec![READ_SCOPE.into(), WRITE_SCOPE.into()],
    }
}

impl Host {
    fn open() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let worker = koru_store_server::StoreWorker::new(
            koru_store_server::WorkerConfig::embedded(dir.path().to_path_buf(), "internal-debug"),
        )
        .spawn()
        .unwrap();
        let store = worker.client();
        let (profile, workspace, other) = store
            .with_store(|store| {
                let now = koru_store_core::Timestamp::now();
                let profile = store
                    .create_profile("Home", None, None, koru_store_core::Locale::default(), now)
                    .unwrap()
                    .id;
                (
                    profile,
                    store.create_workspace(profile, "Work", now).unwrap().id,
                    store.create_workspace(profile, "Other", now).unwrap().id,
                )
            })
            .unwrap();
        let state = GatewayState::new("internal-debug".into(), worker);
        let disk = Arc::new(Memory::default());
        disk.put(&at("notes.md"), b"first");
        assert!(state.set_directory_fs(disk.clone()));
        Self {
            _dir: dir,
            state,
            store,
            disk,
            profile,
            workspace,
            other,
        }
    }

    /// The person attaches the folder from their own window.
    async fn attach(&self) -> DirectoryRootId {
        let attached: DirectoryRootsSnapshot = decode(
            attach(
                State(self.state.clone()),
                Extension(person()),
                Json(AttachDirectory {
                    workspace: self.workspace,
                    path: at(if cfg!(windows) {
                        r"C:\fixture"
                    } else {
                        "/fixture"
                    }),
                    expected_revision: 0,
                    release_dormant: None,
                }),
            )
            .await,
        )
        .await
        .unwrap_or_else(|error| panic!("attach: {error}"));
        attached.roots[0].root.id
    }
}

/// **The tools that run in this process meet the routes' own checks.** They
/// read a folder as soon as it is attached, are refused every change while
/// it is read only, and change it once its owner — and only its owner, from
/// a window of their own — sets it to read and write.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_process_tools_read_any_folder_and_change_only_an_opened_one() {
    let host = Host::open();
    let (state, disk) = (host.state.clone(), host.disk.clone());

    // Before it is bound to a gateway, a host has no folders.
    let folders = InProcessFolders::unbound();
    let early = folders.clone();
    assert_eq!(
        code(
            tokio::task::spawn_blocking(move || early.list())
                .await
                .unwrap()
        ),
        "capability_unavailable"
    );
    assert!(folders.bind(&state));

    let person = person();
    let root = host.attach().await;
    let target = DirectoryTarget {
        root,
        relative: at("notes.md"),
    };

    let port = folders.clone();
    let read_target = target.clone();
    let (listed, read, refused_create, refused_recycle) = tokio::task::spawn_blocking(move || {
        let listed = port.list().unwrap();
        let read = port.read_file(&read_target).unwrap();
        let refused_create = code(port.copy_file(&CopyDirectoryFile {
            target: DirectoryTarget {
                root,
                relative: at("new.md"),
            },
            bytes: b"x".to_vec(),
        }));
        let refused_recycle = code(port.recycle_entry(&RecycleDirectoryEntry {
            target: read_target,
            expected_identity: "object".into(),
        }));
        (listed, read, refused_create, refused_recycle)
    })
    .await
    .unwrap();
    assert_eq!(listed.roots.len(), 1);
    assert_eq!(listed.roots[0].root.mcp_access, DirectoryMcpAccess::Read);
    assert_eq!(read.bytes, b"first");
    assert_eq!(refused_create, "folder_read_only");
    assert_eq!(refused_recycle, "folder_read_only");
    assert_eq!(disk.files.lock().unwrap().len(), 1, "nothing was created");
    assert!(disk.recycled.lock().unwrap().is_empty());

    // The tools' own caller cannot open the folder: the setting is refused
    // to it before the Store is asked.
    let by_tools = set_access(
        State(state.clone()),
        Extension(InProcessFolders::principal()),
        Json(SetDirectoryRootAccess {
            id: root,
            access: DirectoryMcpAccess::ReadWrite,
        }),
    )
    .await;
    assert_eq!(by_tools.status(), StatusCode::FORBIDDEN);

    // The person does.
    let opened: DirectoryRootsSnapshot = decode(
        set_access(
            State(state.clone()),
            Extension(person),
            Json(SetDirectoryRootAccess {
                id: root,
                access: DirectoryMcpAccess::ReadWrite,
            }),
        )
        .await,
    )
    .await
    .unwrap_or_else(|error| panic!("set access: {error}"));
    assert_eq!(
        opened.roots[0].root.mcp_access,
        DirectoryMcpAccess::ReadWrite
    );

    let port = folders.clone();
    let (saved, stale, recycled) = tokio::task::spawn_blocking(move || {
        let saved = port
            .save_file(&SaveDirectoryFile {
                target: target.clone(),
                expected_fingerprint: read.fingerprint.clone(),
                bytes: b"second".to_vec(),
            })
            .unwrap();
        let stale = code(port.save_file(&SaveDirectoryFile {
            target: target.clone(),
            expected_fingerprint: read.fingerprint,
            bytes: b"third".to_vec(),
        }));
        let recycled = port
            .recycle_entry(&RecycleDirectoryEntry {
                target,
                expected_identity: "object".into(),
            })
            .unwrap();
        (saved, stale, recycled)
    })
    .await
    .unwrap();
    assert_eq!(saved.file.bytes, b"second");
    assert_eq!(stale, "changed_on_disk");
    assert_eq!(recycled.target.relative, at("notes.md"));
    assert_eq!(*disk.recycled.lock().unwrap(), vec![at("notes.md")]);
}

/// **A Koru chat reaches the folders of the workspaces it was granted.** On
/// a host that holds folders the chat's catalog lists their tools and a call
/// goes the whole way: the chat's grant decides the workspace, the route
/// decides the folder. A host with no folders lists none of the tools.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_koru_chat_lists_and_reads_the_folders_of_a_granted_workspace() {
    use koru_ai_core::ports::{AiToolExecutionContext, AiToolExecutor as _};
    use koru_ai_core::{AiToolCall, Cancellation};

    let host = Host::open();
    let root = host.attach().await;
    let folder_tools = |tools: &dyn koru_ai_core::ports::AiToolExecutor| {
        tools
            .definitions()
            .into_iter()
            .filter(|tool| tool.name.contains("_external_"))
            .count()
    };
    let chats = tempfile::tempdir().unwrap();
    let without = koru_ai_server::AiToolDispatcher::new(
        koru_ai_server::StoreToolAdapter::new(host.store.clone()),
        koru_ai_server::ChatToolAdapter::new(chats.path().to_owned()),
    );
    assert_eq!(folder_tools(&without), 0);
    let tools = koru_ai_server::AiToolDispatcher::new(
        koru_ai_server::StoreToolAdapter::with_external_folders(
            host.store.clone(),
            Arc::new(InProcessFolders::bound(&host.state)),
        ),
        koru_ai_server::ChatToolAdapter::new(chats.path().to_owned()),
    );
    assert_eq!(folder_tools(&tools), 8);

    let (profile, workspace, other) = (host.profile, host.workspace, host.other);
    let (listed, read, refused, elsewhere, ungranted) = tokio::task::spawn_blocking(move || {
        let granted = |workspaces: Vec<WorkspaceId>| AiToolExecutionContext {
            mini_app: None,
            chat_id: koru_ai_core::ChatId::new(),
            attempt_id: koru_ai_core::InferenceAttemptId::new(),
            invocation_id: koru_ai_core::ToolInvocationId::new(),
            workspace_ids: workspaces,
            profile_id: Some(profile),
        };
        let run = |context: &AiToolExecutionContext, name: &str, arguments: serde_json::Value| {
            tools.invoke(
                context,
                &AiToolCall {
                    call_id: format!("call-{name}"),
                    name: name.into(),
                    arguments,
                    thought_signatures: Vec::new(),
                },
                &Cancellation::default(),
            )
        };
        let chat = granted(vec![workspace, other]);
        let listed = run(
            &chat,
            "list_external_folders",
            serde_json::json!({"workspace_id": workspace}),
        )
        .unwrap()
        .content;
        let folder = listed["folders"][0]["folder_id"].clone();
        let read = run(
            &chat,
            "read_external_file",
            serde_json::json!({"workspace_id": workspace, "folder_id": folder, "path": "notes.md"}),
        )
        .unwrap()
        .content;
        let refused = run(
            &chat,
            "write_external_file",
            serde_json::json!({"workspace_id": workspace, "folder_id": folder, "path": "new.md", "text": "x"}),
        )
        .unwrap_err()
        .public_message;
        // The folder belongs to one workspace: naming another the chat may
        // read does not reach it.
        let elsewhere = run(
            &chat,
            "read_external_file",
            serde_json::json!({"workspace_id": other, "folder_id": folder, "path": "notes.md"}),
        )
        .is_err();
        let ungranted = run(
            &granted(vec![other]),
            "list_external_folders",
            serde_json::json!({"workspace_id": workspace}),
        )
        .is_err();
        (listed, read, refused, elsewhere, ungranted)
    })
    .await
    .unwrap();
    assert_eq!(listed["folders"][0]["folder_id"], serde_json::json!(root));
    assert_eq!(listed["folders"][0]["access"], "read");
    assert_eq!(read["text"], "first");
    assert!(refused.contains("Read and write"), "{refused}");
    assert!(elsewhere);
    assert!(ungranted);
    assert_eq!(host.disk.files.lock().unwrap().len(), 1);
}
