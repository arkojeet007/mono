// SPDX-License-Identifier: MPL-2.0
//! Exercise the two real dispatchers with the same inputs. Commands
//! needing a terminal, room, previous upload or other setup get invalid
//! arguments here and separate handler tests.
use super::*;
use koru_bots_engine::reach::Reach;
use koru_mcp_server::registry::REGISTRY;

const ENGINE: &[&str] = &[
    "list_routines",
    "create_routine",
    "edit_routine",
    "delete_routine",
    "run_routine",
    "set_routine_attention",
    "read_routine_result",
    "show_card",
    "clear_routine_reviews",
    "list_seen",
    "mark_seen",
    "forget_seen",
    "list_waiting_cards",
    "list_bots",
    "handoff_in_room",
    "suggest_participant",
    "message_bot",
    "list_conversations",
    "read_conversation",
    "read_older_messages",
    "open_terminal",
];
const WIDE: &[&str] = &[
    "create_image_upload",
    "add_image",
    "replace_image",
    "ensure_file_note",
    "save_document_version",
    "list_document_versions",
    "compare_document_versions",
    "restore_document_version",
    "list_waiting_cards",
    "create_bot",
];
const EXCLUDED: &[&str] = &[
    "extract_to_document",
    "show_document",
    "read_image",
    "watch_document",
    "claim_document",
    "release_document",
    "create_task_document_app",
    "find_task_app_lists",
    "update_task_document_app",
];

/// Two folders on disk attached to the Bot's home workspace, as the gateway
/// would answer for them: the first is read only, as every folder starts,
/// and refuses each change; the second its owner set to read and write.
pub(super) struct Disk {
    root: koru_api_wire::directory_roots::DirectoryRootId,
    opened: koru_api_wire::directory_roots::DirectoryRootId,
    workspace: WorkspaceId,
    written: Mutex<Vec<Vec<u8>>>,
}
impl Disk {
    pub(super) fn attached_to(workspace: WorkspaceId) -> Self {
        Self {
            root: koru_api_wire::directory_roots::DirectoryRootId::new(),
            opened: koru_api_wire::directory_roots::DirectoryRootId::new(),
            workspace,
            written: Mutex::new(vec![]),
        }
    }
    fn read_only<T>() -> Result<T, koru_mcp_server::FolderError> {
        Err(koru_mcp_server::FolderError::Failure(
            koru_mcp_server::FolderFailure {
                status: 403,
                code: "folder_read_only".into(),
                message: "This folder is read only for Bots and agents.".into(),
                waiting_on: vec![],
                body: None,
            },
        ))
    }
    fn binding(
        &self,
        id: koru_api_wire::directory_roots::DirectoryRootId,
        name: &str,
        position: u32,
        access: koru_api_wire::directory_roots::DirectoryMcpAccess,
    ) -> koru_api_wire::directory_roots::DirectoryRootState {
        use koru_api_wire::directory_roots::*;
        let base = if cfg!(windows) { r"C:\work" } else { "/work" };
        DirectoryRootState {
            root: DirectoryRoot {
                id,
                workspace: self.workspace,
                path: DirectoryPath::from_path(&std::path::Path::new(base).join(name)),
                identity: DirectoryRootIdentity {
                    object_key: name.into(),
                    ancestor_keys: vec![],
                },
                position,
                blocked_by: None,
                mcp_access: access,
            },
            status: DirectoryRootStatus::Active,
        }
    }
}
impl koru_mcp_server::ExternalFolders for Disk {
    fn list(
        &self,
    ) -> Result<koru_api_wire::directory_roots::DirectoryRootsSnapshot, koru_mcp_server::FolderError>
    {
        use koru_api_wire::directory_roots::*;
        Ok(DirectoryRootsSnapshot {
            revision: 2,
            roots: vec![
                self.binding(self.root, "notes", 0, DirectoryMcpAccess::Read),
                self.binding(self.opened, "drafts", 1, DirectoryMcpAccess::ReadWrite),
            ],
        })
    }
    fn entries(
        &self,
        _: &koru_api_wire::directory_roots::DirectoryTarget,
    ) -> Result<koru_api_wire::directory_roots::DirectoryListing, koru_mcp_server::FolderError>
    {
        Ok(koru_api_wire::directory_roots::DirectoryListing { entries: vec![] })
    }
    fn read_file(
        &self,
        _: &koru_api_wire::directory_roots::DirectoryTarget,
    ) -> Result<koru_api_wire::directory_roots::DirectoryFile, koru_mcp_server::FolderError> {
        Ok(koru_api_wire::directory_roots::DirectoryFile {
            bytes: b"text".to_vec(),
            fingerprint: "f".into(),
        })
    }
    fn search(
        &self,
        _: &koru_api_wire::directory_roots::DirectorySearchQuery,
    ) -> Result<koru_api_wire::directory_roots::DirectorySearchPage, koru_mcp_server::FolderError>
    {
        Ok(koru_api_wire::directory_roots::DirectorySearchPage {
            hits: vec![],
            roots: vec![],
            next_offset: None,
        })
    }
    fn inspect_entry(
        &self,
        target: &koru_api_wire::directory_roots::DirectoryTarget,
    ) -> Result<koru_api_wire::directory_roots::DirectoryEntryInfo, koru_mcp_server::FolderError>
    {
        use koru_api_wire::directory_roots::*;
        Ok(DirectoryEntryInfo {
            entry: DirectoryEntry {
                relative: target.relative.clone(),
                name: "a.md".into(),
                kind: DirectoryEntryKind::File,
                bytes: 4,
                locally_available: true,
                modified_ms: None,
            },
            identity: "object".into(),
        })
    }
    fn create_entry(
        &self,
        _: &koru_api_wire::directory_roots::CreateDirectoryEntry,
    ) -> Result<koru_api_wire::directory_roots::DirectoryEntryInfo, koru_mcp_server::FolderError>
    {
        Self::read_only()
    }
    fn rename_entry(
        &self,
        _: &koru_api_wire::directory_roots::RenameDirectoryEntry,
    ) -> Result<koru_api_wire::directory_roots::DirectoryRenameResult, koru_mcp_server::FolderError>
    {
        Self::read_only()
    }
    fn recycle_entry(
        &self,
        _: &koru_api_wire::directory_roots::RecycleDirectoryEntry,
    ) -> Result<koru_api_wire::directory_roots::DirectoryRecycleResult, koru_mcp_server::FolderError>
    {
        Self::read_only()
    }
    fn save_file(
        &self,
        _: &koru_api_wire::directory_roots::SaveDirectoryFile,
    ) -> Result<koru_api_wire::directory_roots::DirectoryWriteResult, koru_mcp_server::FolderError>
    {
        Self::read_only()
    }
    fn copy_file(
        &self,
        request: &koru_api_wire::directory_roots::CopyDirectoryFile,
    ) -> Result<koru_api_wire::directory_roots::DirectoryWriteResult, koru_mcp_server::FolderError>
    {
        if request.target.root != self.opened {
            return Self::read_only();
        }
        self.written.lock().unwrap().push(request.bytes.clone());
        Ok(koru_api_wire::directory_roots::DirectoryWriteResult {
            file: koru_api_wire::directory_roots::DirectoryFile {
                bytes: request.bytes.clone(),
                fingerprint: "g".into(),
            },
            recovery_paths: vec![],
        })
    }
}

/// **A Bot changes a folder on disk only where its owner said it may.** The
/// same call is refused in a folder left read only — with the reason, so the
/// Bot can say what its person would change — and done in one set to read
/// and write. A workspace outside the Bot's Task is refused before any
/// folder is asked.
#[test]
fn a_bot_writes_only_in_a_folder_its_owner_opened() {
    let c = Case::new(true);
    c.local
        .session
        .lock()
        .unwrap()
        .set_test_reach(Some(Reach::Workspace));
    let secret = &c.local.boundary.engine.authority;
    let home = c.local.home;
    let run = |name: &str, arguments: Value| {
        let raw = serde_json::to_vec(&arguments).unwrap();
        let call = Call::parse(Uuid::new_v4(), name.into(), &raw).unwrap();
        let binding = c.local.bind(secret, Uuid::new_v4(), &call).unwrap();
        c.local.execute(secret, binding, &call)
    };
    let listed = run("list_external_folders", json!({"workspace_id":home})).unwrap();
    let folders = listed["folders"].as_array().unwrap();
    assert_eq!(
        folders
            .iter()
            .map(|folder| folder["access"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["read", "read_write"]
    );
    let write = |folder: &Value| {
        run(
            "write_external_file",
            json!({"workspace_id":home,"folder_id":folder["folder_id"],"path":"plan.md","text":"# Plan"}),
        )
    };
    let refused = write(&folders[0]).unwrap();
    assert_eq!(refused["status"], "refused", "{refused}");
    assert_eq!(refused["code"], "folder_read_only");
    assert!(
        refused["message"].as_str().unwrap().contains("read only"),
        "{refused}"
    );
    let done = write(&folders[1]).unwrap();
    assert_ne!(done["status"], "refused", "{done}");
    assert_eq!(done["path"], "plan.md", "{done}");

    // Another workspace of the same profile is outside this Bot's Task.
    assert_ne!(c.local.ws, home);
    assert_eq!(
        run(
            "write_external_file",
            json!({"workspace_id":c.local.ws,"folder_id":folders[1]["folder_id"],"path":"plan.md","text":"x"}),
        )
        .err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        run("list_external_folders", json!({"workspace_id":c.local.ws})).err(),
        Some(Error::NotAllowed)
    );
}

pub(super) struct Chats(pub ProfileId);
impl ChatReader for Chats {
    fn invoke_for_profile(
        &self,
        profile: ProfileId,
        _: &[ProfileId],
        tool: &str,
        arguments: Value,
    ) -> Result<Value, koru_ai_core::AiError> {
        assert_eq!(profile, self.0);
        Ok(match tool {
            "list_chats" => json!({"chats":[]}),
            "read_chat" => {
                assert!(arguments["chat_id"].is_string());
                json!({"messages":[]})
            }
            "search_chats" => {
                assert!(arguments["query"].is_string());
                json!({"hits":[]})
            }
            _ => panic!("unexpected chat tool"),
        })
    }
}

#[test]
fn all_registered_tools_have_one_dispatcher_for_each_reach() {
    // 62 on main, and this branch's eight for folders on disk.
    assert_eq!(REGISTRY.len(), 70);
    for reach in [Some(Reach::Profile), Some(Reach::Workspace), None] {
        let c = Case::new(true);
        c.local.session.lock().unwrap().set_test_reach(reach);
        let secret = &c.local.boundary.engine.authority;
        let door = Door::open(secret.clone(), c.local.clone()).unwrap();
        let listed = door.catalog().unwrap();
        let home = c.local.home;
        let thread = c.local.session.lock().unwrap().thread;
        let now = Timestamp::now();
        let page = c
            .memory
            .with_store(|s| {
                s.create_document(home, "Home page", "page", None, None, now)
                    .unwrap()
                    .0
            })
            .unwrap();
        let mut doc = WorkspaceDoc::create(
            koru_core::WorkspaceId::from_uuid(home.as_uuid()),
            "Home page",
        )
        .unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("Home page").unwrap())
            .unwrap();
        c.memory
            .client()
            .apply_document_update(home, page, doc.export_snapshot().unwrap(), now)
            .unwrap()
            .unwrap();
        let mut violations = vec![];
        let mut task = Value::Null;
        let mut list_id = Value::Null;
        let mut folder = Value::Null;
        for spec in REGISTRY {
            let name = spec.name;
            let expected_engine = ENGINE.contains(&name);
            let hidden = EXCLUDED.contains(&name);
            let extra = WIDE.contains(&name);
            let allowed = !(hidden || extra && reach != Some(Reach::Profile));
            let advertised = !hidden && (!extra || reach.is_some());
            assert_eq!(
                listed.iter().any(|t| t["name"] == name),
                advertised,
                "{name} {reach:?}"
            );
            assert_eq!(
                koru_bots_engine::own_tools::handles(name),
                expected_engine,
                "{name}"
            );
            let valid = match name {
                "list_seen"
                | "list_bots"
                | "list_conversations"
                | "read_older_messages"
                | "list_routines"
                | "list_waiting_cards"
                | "get_documentation"
                | "list_workspaces"
                | "list_tasks"
                | "list_chats"
                | "read_bot_memory" => Some(json!({})),
                "read_chat" => Some(json!({"chat_id":Uuid::new_v4()})),
                "search_chats" | "search_documents" => Some(json!({"query":"page"})),
                "read_conversation" => Some(json!({"conversation":thread})),
                "mark_seen" | "forget_seen" => {
                    Some(json!({"list":"Checks","items":["one"],"id":Uuid::new_v4()}))
                }
                "list_documents" | "list_files" | "list_task_lists" | "list_external_folders" => {
                    Some(json!({"workspace_id":home}))
                }
                "search_external_files" => Some(json!({"workspace_id":home,"query":"page"})),
                "list_external_folder" => Some(json!({"workspace_id":home,"folder_id":folder})),
                "read_external_file" => {
                    Some(json!({"workspace_id":home,"folder_id":folder,"path":"a.md"}))
                }
                "create_task" => Some(json!({"workspace_id":home,"title":"Example","today":true})),
                "update_task" => Some(
                    json!({"workspace_id":home,"document_id":task["document_id"],"node_id":task["node_id"],"expected":"Example","done":true}),
                ),
                "delete_task" => Some(
                    json!({"workspace_id":home,"document_id":task["document_id"],"node_id":task["node_id"],"expected":"Example"}),
                ),
                "create_task_list" => {
                    Some(json!({"workspace_id":home,"name":"Ops","color":"blue"}))
                }
                "update_task_list" => Some(
                    json!({"workspace_id":home,"list_id":list_id,"name":"Rename","color":"teal"}),
                ),
                "search_files" => Some(json!({"workspace_id":home,"query":"page"})),
                "read_document" | "list_document_versions" => {
                    Some(json!({"workspace_id":home,"document_id":page}))
                }
                "create_document" => Some(
                    json!({"workspace_id":home,"operation_id":Uuid::new_v4(),"title":"Report"}),
                ),
                "edit_document" => Some(
                    json!({"workspace_id":home,"document_id":page,"operation_id":Uuid::new_v4(),"base_revision":revision(&doc),"operations":[{"op":"insert","parent_id":root.to_storage(),"kind":"paragraph","text":"Added"}]}),
                ),
                "save_document_version" => Some(
                    json!({"workspace_id":home,"document_id":page,"operation_id":Uuid::new_v4()}),
                ),
                "create_image_upload" => Some(json!({"workspace_id":home,"name":"pixel.png"})),
                "create_bot" => Some(
                    json!({"workspace_id":c.local.ws,"name":"Scout","idempotency_key":Uuid::new_v4()}),
                ),
                _ => None,
            };
            let positive = valid.is_some();
            let args =
                valid.unwrap_or_else(|| json!({"unknown_argument":true,"workspace_id":home}));
            let raw = serde_json::to_vec(&args).unwrap();
            if !advertised {
                assert_eq!(
                    door.call(&serde_json::to_vec(&json!({"name":name,"arguments":args})).unwrap())
                        .err(),
                    Some(Error::NotAllowed)
                );
            }
            let call = Call::parse(Uuid::new_v4(), name.into(), &raw).unwrap();
            let binding = c.local.bind(secret, Uuid::new_v4(), &call).unwrap();
            let own = c
                .local
                .session
                .lock()
                .unwrap()
                .own(secret, binding.id, &call);
            let call = Call::parse(Uuid::new_v4(), name.into(), &raw).unwrap();
            let binding = c.local.bind(secret, Uuid::new_v4(), &call).unwrap();
            let gateway = c.local.execute(secret, binding, &call);
            let (right, wrong) = if expected_engine {
                (own, gateway)
            } else {
                (gateway, own)
            };
            assert_eq!(
                wrong.err(),
                Some(Error::NotAllowed),
                "wrong dispatcher: {name} {reach:?}"
            );
            let profile_index = matches!(name, "list_chats" | "read_chat" | "search_chats");
            let expected = if !allowed || (profile_index && reach == Some(Reach::Workspace)) {
                Some(Error::NotAllowed)
            } else if positive {
                None
            } else {
                Some(Error::InvalidRequest)
            };
            if positive
                && expected.is_none()
                && let Ok(value) = &right
            {
                assert_ne!(value["status"], "refused", "{name} {reach:?}: {value}");
            }
            if let Ok(v) = &right {
                if name == "list_external_folders" {
                    assert_eq!(v["folders"][0]["access"], "read", "{reach:?}");
                    folder = v["folders"][0]["folder_id"].clone();
                }
                if name == "create_task" {
                    task = v["task"].clone();
                }
                if name == "create_task_list" {
                    list_id = v["list"]["list_id"].clone();
                }
            }
            if right.as_ref().err() != expected.as_ref() {
                violations.push((name, reach, right.err(), expected));
            }
        }
        assert!(violations.is_empty(), "{violations:?}");
    }
}

struct RefuseFallback;
impl koru_mcp_server::ImageBlobStore for RefuseFallback {
    fn put_image(
        &self,
        _: &str,
        _: Vec<u8>,
        _: &str,
        _: Option<&str>,
    ) -> Result<koru_store_core::model::Blob, koru_mcp_server::ToolError> {
        panic!("grant has a bound writer")
    }
}

#[test]
fn a_delayed_picture_upload_rechecks_the_task_and_store_placement() {
    use crate::bots_workspace::upload::check_writer;
    let c = Case::new(true);
    let local = c.local.as_ref();
    let ws = local.ws;
    let secret = &local.boundary.engine.authority;
    let args = serde_json::to_vec(&json!({"workspace_id":ws})).unwrap();
    let call = Call::parse(Uuid::new_v4(), "create_image_upload".into(), &args).unwrap();
    let binding = local.bind(secret, Uuid::new_v4(), &call).unwrap();
    let request = workspace::Request::new(secret.clone(), binding.id, &call).unwrap();
    let identity = read_authority(local.resolve(secret, binding.id, &call).unwrap())
        .unwrap()
        .target(&call)
        .unwrap();
    let authority = local.boundary.store_authority(identity).unwrap();
    check_writer(local, &request, &authority, &ws.to_storage()).unwrap();
    assert!(check_writer(local, &request, &authority, &local.home.to_storage()).is_err());
    local.session.lock().unwrap().make_local();
    assert!(check_writer(local, &request, &authority, &ws.to_storage()).is_err());
    // Losing the placement after the turn check must stop the Store hop too.
    c.memory
        .with_store(|s| s.move_workspace(ws, local.other).unwrap())
        .unwrap();
    let error = authority
        .put_image(c.memory.client(), vec![], "image/png", None)
        .err()
        .unwrap();
    assert_eq!(error.code, "permission_denied");
}

#[test]
fn uploaded_bytes_can_be_used_only_by_the_issuing_conversation_and_workspace() {
    use base64::Engine as _;
    let mut c = Case::new(false);
    let mut add = c.request.clone();
    c.request = json!({"name":"create_image_upload","arguments":{"workspace_id":c.local.ws,"name":"pixel.png"}});
    let result = c.run(Stop::None).unwrap();
    let id = result["upload_id"].as_str().unwrap();
    let token = result["upload"]["headers"]["authorization"]
        .as_str()
        .unwrap()
        .strip_prefix("Upload ")
        .unwrap();
    let png=base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=").unwrap();
    let uploads = &c.local.boundary.uploads;
    let now = Timestamp::now().millis();
    assert!(
        uploads
            .complete(id, "wrong", &png, now, &RefuseFallback)
            .is_err()
    );
    let first = uploads
        .complete(id, token, &png, now, &RefuseFallback)
        .unwrap();
    assert_eq!(
        uploads
            .complete(id, token, &png, now, &RefuseFallback)
            .unwrap(),
        first
    );
    let mut key = {
        let s = c.local.session.lock().unwrap();
        Key {
            scope: s.person.owner.clone(),
            bot: s.worker.bot,
            thread: s.thread,
            operation: c.operation,
        }
    };
    assert!(
        uploads
            .verified(&upload_scope(&key, c.local.home), id, now)
            .is_err()
    );
    key.thread = Uuid::new_v4();
    assert!(
        uploads
            .verified(&upload_scope(&key, c.local.ws), id, now)
            .is_err()
    );
    add["arguments"]["upload_id"] = id.into();
    c.request = add;
    assert_eq!(c.run(Stop::None).unwrap()["status"], "applied");
    assert_eq!(c.count(), 1);
}

#[test]
fn manual_marker_can_be_listed_compared_and_restored() {
    let mut c = Case::named("save_document_version");
    let ws = c.local.ws;
    let page = c.local.page;
    let first = c.run(Stop::None).unwrap()["entry_id"].clone();
    c.edit(|doc| {
        doc.insert(Parent::Node(c.root), Node::paragraph("Later").unwrap())
            .unwrap();
    });
    c.new_id();
    let second = c.run(Stop::None).unwrap()["entry_id"].clone();
    c.request =
        json!({"name":"list_document_versions","arguments":{"workspace_id":ws,"document_id":page}});
    let versions = c.run(Stop::None).unwrap();
    assert!(
        versions["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == first)
    );
    c.request = json!({"name":"compare_document_versions","arguments":{"workspace_id":ws,"left_entry_id":first,"right_entry_id":second}});
    assert!(c.run(Stop::None).is_ok());
    c.request = json!({"name":"restore_document_version","arguments":{"workspace_id":ws,"operation_id":Uuid::new_v4(),"document_id":page,"entry_id":first,"base_revision":revision(&c.snapshot())}});
    assert_eq!(c.run(Stop::None).unwrap()["status"], "applied");
    c.publish(3);
}
