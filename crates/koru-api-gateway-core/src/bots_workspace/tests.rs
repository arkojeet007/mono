// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_bots_engine::{authority::Binding, messages::Turn};
use std::cell::RefCell;

pub(super) struct ResolverFixture(
    pub(super) RefCell<Result<Resolution, Error>>,
    RefCell<usize>,
    RefCell<(Option<Uuid>, Vec<koru_bots_engine::seen::List>)>,
    std::cell::Cell<bool>,
    std::cell::Cell<Option<Uuid>>,
);
impl Resolver for ResolverFixture {
    fn catalog(&self, _: &Secret) -> Result<(Value, bool), Error> {
        self.0
            .borrow()
            .clone()
            .map(|resolved| (resolved.captured_grant, self.3.get()))
    }
    fn resolve(&self, _: &Secret, _: Uuid, _: &Call) -> Result<Resolution, Error> {
        *self.1.borrow_mut() += 1;
        self.0.borrow().clone()
    }
    fn resolve_bot_memory(
        &self,
        _: &Secret,
        _: Uuid,
        _: &Call,
        _: Option<&ProfileWorkspaces>,
    ) -> Result<MemoryBinding, Error> {
        *self.1.borrow_mut() += 1;
        let resolved = self.0.borrow().clone()?;
        let (page, lists) = self.2.borrow().clone();
        Ok(MemoryBinding {
            resolution: resolved,
            target_home: self.4.get(),
            page,
            lists,
        })
    }
}

#[test]
fn discovery_uses_captured_grant_and_revocation_is_not_cached() {
    let (resolver, secret, _, _) = fixture();
    let tools = catalog(&resolver, &secret).unwrap();
    assert_eq!(
        tools.as_array().unwrap().len(),
        koru_mcp_server::native::NATIVE_READ_TOOLS.len()
            + koru_mcp_server::native::NATIVE_WRITE_TOOLS.len()
            + koru_mcp_server::native::NATIVE_TASK_WRITE_TOOLS.len()
            + koru_mcp_server::native::NATIVE_FOLDER_WRITE_TOOLS.len()
            + koru_mcp_server::bot_tools::engine_tools_for(
                koru_mcp_server::registry::CallerKind::Bot
            )
            .count()
            + 2 // read_bot_memory and publish_artifact (gateway)
    );
    for tool in tools.as_array().unwrap() {
        let write = matches!(
            tool["name"].as_str(),
            Some("create_document" | "edit_document")
        );
        assert_eq!(
            tool["inputSchema"]["properties"]
                .get("operation_id")
                .is_some(),
            write
        );
        if write {
            assert!(
                tool["inputSchema"]["required"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == "operation_id")
            );
        }
    }
    assert_eq!(*resolver.1.borrow(), 0, "discovery has no resource call");
    *resolver.0.borrow_mut() = Err(Error::CredentialRevoked);
    assert_eq!(
        catalog(&resolver, &secret).err(),
        Some(Error::CredentialRevoked)
    );
}
pub(super) fn fixture() -> (ResolverFixture, Secret, Uuid, Call) {
    let workspace = WorkspaceId::new();
    let grant = serde_json::to_value(CapturedBotPolicy {
        workspace,
        destination: workspace,
        access: koru_delegate_core::BotAccess::Default,
        selected_pages: Default::default(),
        connections: Default::default(),
    })
    .unwrap();
    let binding = Binding {
        id: Uuid::new_v4(),
        turn: Turn {
            id: Uuid::new_v4(),
            generation: 1,
            worker: Uuid::new_v4(),
            session: Uuid::new_v4(),
        },
    };
    let resolved = Resolution {
        task: None,
        scope: Uuid::new_v4().to_string(),
        bot: Uuid::new_v4(),
        thread: Uuid::new_v4(),
        binding,
        captured_grant: grant.clone(),
        current_grant: grant,
    };
    (
        ResolverFixture(
            RefCell::new(Ok(resolved)),
            RefCell::new(0),
            RefCell::new((None, Vec::new())),
            Default::default(),
            Default::default(),
        ),
        Secret::parse("ab".repeat(32)).unwrap(),
        binding.id,
        Call::parse(Uuid::new_v4(), "read_document".into(), br#"{}"#).unwrap(),
    )
}

#[test]
fn every_forwarding_attempt_resolves_again_and_revocation_prevents_store_access() {
    let (resolver, secret, binding, call) = fixture();
    let request = || workspace::Request::new(secret.clone(), binding, &call).unwrap();
    assert!(execute(&resolver, request(), |_, _| Ok(Value::Null)).is_ok());
    *resolver.0.borrow_mut() = Err(Error::CredentialRevoked);
    assert_eq!(
        execute(&resolver, request(), |_, _| panic!(
            "revoked call reached Store"
        )),
        Err(Error::CredentialRevoked)
    );
    assert_eq!(*resolver.1.borrow(), 2);
}

#[test]
fn current_grant_cannot_move_a_captured_session_to_another_workspace() {
    let (resolver, secret, binding, call) = fixture();
    {
        let mut result = resolver.0.borrow_mut();
        let resolved = result.as_mut().unwrap();
        let other = WorkspaceId::new().to_storage();
        resolved.current_grant["workspace"] = Value::String(other.clone());
        resolved.current_grant["destination"] = Value::String(other);
    }
    let request = workspace::Request::new(secret, binding, &call).unwrap();
    assert_eq!(
        execute(&resolver, request, |_, _| panic!(
            "widened grant reached Store"
        )),
        Err(Error::NotAllowed)
    );
}

#[test]
fn no_mutation_or_unsupported_tool_can_use_the_read_adapter() {
    for tool in [
        "create_document",
        "edit_document",
        "create_task",
        "update_task",
        "delete_task",
        "create_task_list",
        "update_task_list",
        "ensure_file_note",
        "save_document_version",
        "list_document_versions",
        "create_task_document_app",
        "show_document",
        "claim_document",
        "remember_memory",
        "list_waiting_cards",
        "unknown",
    ] {
        let (resolver, secret, binding, _) = fixture();
        let call = Call::parse(Uuid::new_v4(), tool.into(), br#"{}"#).unwrap();
        let request = workspace::Request::new(secret, binding, &call).unwrap();
        assert_eq!(
            execute(&resolver, request, |_, _| panic!(
                "mutation or unsupported tool reached read adapter: {tool}"
            )),
            Err(Error::NotAllowed)
        );
    }
}

#[test]
fn duplicate_keys_are_refused_before_resolution() {
    let (resolver, secret, binding, call) = fixture();
    let mut request = workspace::Request::new(secret, binding, &call).unwrap();
    request.arguments = br#"{"document_id":"one","document_id":"two"}"#.to_vec();
    assert_eq!(
        execute(&resolver, request, |_, _| panic!()),
        Err(Error::InvalidRequest)
    );
    assert_eq!(*resolver.1.borrow(), 0);
}

#[test]
fn context_requires_engine_authority_and_reads_only_configured_current_pages() {
    let (resolver, engine_authority, _, _) = fixture();
    assert!(same_authority(&engine_authority, &engine_authority));
    assert!(!same_authority(
        &Secret::parse("cd".repeat(32)).unwrap(),
        &engine_authority
    ));
    let resolved = resolver.0.borrow().clone().unwrap();
    let role = Uuid::new_v4();
    let knowledge = Uuid::new_v4();
    let memory = Uuid::new_v4();
    let sources = workspace::Sources {
        launch: None,
        limit: None,
        scope: resolved.scope,
        grant: resolved.current_grant,
        role: Some(role),
        knowledge: vec![knowledge],
        memory: Some(memory),
    };
    let mut seen = vec![];
    let context = load_context(sources.clone(), |_, id| {
        seen.push(id);
        Ok(serde_json::json!({"text":"current synthetic page"}))
    })
    .unwrap();
    assert_eq!(seen, vec![role, knowledge, memory]);
    assert_eq!(context.role.unwrap().id, role);
    assert_eq!(context.knowledge[0].id, knowledge);
    assert_eq!(context.memory.unwrap().id, memory);
    assert_eq!(
        load_context(sources.clone(), |_, _| Err(Error::NotAllowed)).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        load_context(sources, |_, _| Ok(Value::String("x".repeat(1024 * 1024)))).err(),
        Some(Error::InputTooSmall)
    );
}

#[test]
fn generated_bot_catalog_passes_door_and_session_launch_codec() {
    use koru_bots_engine::door::{Door, Port};
    use koru_session_protocol::{DelegationLaunch, McpToolAllowlist, McpToolName};

    let (resolver, secret, _, _) = fixture();
    for global in [true, false] {
        resolver.3.set(global);
        // Eight of each are the tools for folders on disk.
        let count = if global { 61 } else { 51 };
        let combined = catalog(&resolver, &secret)
            .unwrap()
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(combined.len(), count);

        struct StaticDoorPort(Vec<Value>);
        impl Port for StaticDoorPort {
            fn catalog(&self, _: &Secret) -> Result<Vec<Value>, Error> {
                Ok(self.0.clone())
            }
            fn bind(&self, _: &Secret, _: Uuid, _: &Call) -> Result<Binding, Error> {
                Err(Error::NoTurn)
            }
            fn execute(&self, _: &Secret, _: Binding, _: &Call) -> Result<Value, Error> {
                Err(Error::NotAllowed)
            }
            fn journal(&self, _: Binding, _: &str) -> Result<(), Error> {
                Ok(())
            }
        }

        let door = Door::open(
            secret.clone(),
            std::sync::Arc::new(StaticDoorPort(combined)),
        )
        .expect("door accepts the complete Bot catalog");
        let listed = door.catalog().unwrap();
        assert_eq!(listed.len(), count);
        assert_eq!(
            listed.iter().any(|t| t["name"] == "list_waiting_cards"),
            global
        );
        for name in ["handoff_in_room", "suggest_participant"] {
            assert!(listed.iter().any(|t| t["name"] == name));
        }
        assert!(listed.iter().any(|t| t["name"] == "publish_artifact"));

        for name in [
            "create_bot",
            "add_image",
            "restore_document_version",
            "replace_image",
            "save_document_version",
            "create_image_upload",
            "list_document_versions",
            "compare_document_versions",
            "ensure_file_note",
        ] {
            assert_eq!(listed.iter().any(|t| t["name"] == name), global);
            if !global {
                let raw = serde_json::json!({"name":name,"arguments":{}}).to_string();
                assert_eq!(door.call(raw.as_bytes()).err(), Some(Error::NotAllowed));
            }
        }
        for tool in &listed {
            let write = matches!(
                tool["name"].as_str(),
                Some(
                    "create_document"
                        | "edit_document"
                        | "restore_document_version"
                        | "add_image"
                        | "replace_image"
                        | "save_document_version"
                        | "ensure_file_note"
                )
            );
            let schema = &tool["inputSchema"];
            assert_eq!(schema["properties"].get("operation_id").is_some(), write);
            assert_eq!(
                schema["required"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|v| v == "operation_id")),
                write
            );
            if matches!(
                tool["name"].as_str(),
                Some("create_document" | "edit_document")
            ) {
                let schema_text = schema.to_string();
                for name in ["add_tag", "remove_tag"] {
                    assert_eq!(
                        schema_text.contains(name),
                        global,
                        "{} {name}",
                        tool["name"]
                    );
                }
                assert!(tool["description"].as_str().unwrap().contains("tag"));
                if tool["name"] == "create_document" {
                    assert_eq!(
                        schema["properties"].get("parent_document_id").is_some(),
                        global
                    );
                    assert!(schema["properties"].get("idempotency_key").is_none());
                }
            }
            if tool["name"] == "add_image" {
                assert!(schema["properties"].get("node_id").is_none());
            }
        }
        for disallowed in ["extract_to_document", "claim_document", "nonexistent_tool"] {
            let raw = serde_json::json!({"name": disallowed, "arguments": {}}).to_string();
            assert_eq!(
                door.call(raw.as_bytes()).err(),
                Some(Error::NotAllowed),
                "door must reject {disallowed} outside session allowlist"
            );
        }

        let names: Vec<McpToolName> = listed
            .iter()
            .map(|tool| {
                tool["name"]
                    .as_str()
                    .expect("tool name")
                    .parse::<McpToolName>()
                    .expect("valid MCP tool name")
            })
            .collect();
        let allowlist = McpToolAllowlist::new(names).expect("Bot tools pass MAX_MCP_TOOLS");
        assert_eq!(allowlist.len(), count);

        let launch = DelegationLaunch {
            model: None,
            mcp_endpoint: "http://127.0.0.1:4200/mcp".parse().unwrap(),
            credential: None,
            tools: allowlist.clone(),
            resume: None,
            children_allowed: true,
        };
        let wire = serde_json::to_vec(&launch).unwrap();
        let decoded: DelegationLaunch = serde_json::from_slice(&wire).unwrap();
        assert_eq!(decoded.tools, allowlist);
    }
}

#[test]
fn engine_handles_and_shared_bounds_match_registry_contract() {
    use koru_mcp_server::{bot_tools, registry};
    use std::collections::BTreeSet;

    let expected_engine: BTreeSet<&str> = bot_tools::ENGINE_TOOLS.iter().copied().collect();
    let handled_from_registry: BTreeSet<&str> = registry::REGISTRY
        .iter()
        .filter(|spec| koru_bots_engine::own_tools::handles(spec.name))
        .map(|spec| spec.name)
        .collect();
    assert_eq!(
        handled_from_registry, expected_engine,
        "engine own_tools::handles must match registry ENGINE_TOOLS exactly"
    );
    assert!(!koru_bots_engine::own_tools::handles("create_bot"));
    assert!(!koru_bots_engine::own_tools::handles("read_bot_memory"));
    assert!(!koru_bots_engine::own_tools::handles("publish_artifact"));
    assert!(!koru_bots_engine::own_tools::handles("read_document"));
    assert!(!koru_bots_engine::own_tools::handles("unknown_tool"));

    // Seen-list bounds agree between engine and shared MCP declarations.
    assert_eq!(koru_bots_engine::seen::LIST_CAP, bot_tools::SEEN_LIST_CAP);
    assert_eq!(
        koru_bots_engine::seen::LISTS_PER_BOT,
        bot_tools::SEEN_LISTS_PER_BOT
    );
    assert_eq!(koru_bots_engine::seen::NAME_MAX, bot_tools::SEEN_NAME_MAX);
    assert_eq!(koru_bots_engine::seen::ITEM_MAX, bot_tools::SEEN_ITEM_MAX);
    assert_eq!(
        koru_bots_engine::seen::ITEMS_PER_CALL,
        bot_tools::SEEN_ITEMS_PER_CALL
    );

    // Terminal program keys agree between engine and shared MCP declarations.
    let engine_programs: Vec<&str> = koru_bots_engine::open_terminal::PROGRAMS
        .iter()
        .map(|(key, _)| *key)
        .collect();
    assert_eq!(engine_programs.as_slice(), bot_tools::TERMINAL_PROGRAMS);
    assert_eq!(koru_bots_engine::open_terminal::TOOL, "open_terminal");

    // Recurrence types agree between schema and typed RecurrenceRule parser.
    assert_eq!(bot_tools::RECURRENCE_TYPES, &["floating", "zoned"]);
    let floating: koru_bots_engine::routines::RecurrenceRule =
        serde_json::from_value(serde_json::json!({"type": "floating", "cron": "0 9 * * *"}))
            .expect("floating recurrence parses");
    let zoned: koru_bots_engine::routines::RecurrenceRule = serde_json::from_value(
        serde_json::json!({"type": "zoned", "cron": "0 9 * * MON-FRI", "zone": "UTC"}),
    )
    .expect("zoned recurrence parses");
    assert_ne!(floating, zoned);
}

#[test]
fn boundary_reads_tasks_files_and_chats_with_authority_and_meaningful_refusals() {
    use koru_ai_core::{AiError, AiErrorClass, ProfileId};
    use koru_store_core::model::Timestamp;
    use koru_store_server::memory::MemoryStore;
    use std::sync::{Arc, Mutex};

    let memory = MemoryStore::open("bots-workspace-m1").unwrap();
    let (owner, profile_a, profile_b, workspace, sibling) = memory
        .with_store(|store| {
            let at = Timestamp::now();
            let profile_a = store
                .create_profile("Home", None, None, koru_store_core::Locale::default(), at)
                .unwrap()
                .id;
            let profile_b = store
                .create_profile("Other", None, None, koru_store_core::Locale::default(), at)
                .unwrap()
                .id;
            let workspace = store
                .create_workspace(profile_a, "Bot Home", at)
                .unwrap()
                .id;
            let sibling = store.create_workspace(profile_a, "Sibling", at).unwrap().id;
            (
                store.local_user_scope().unwrap(),
                profile_a,
                profile_b,
                workspace,
                sibling,
            )
        })
        .unwrap();

    // Add a real task in the Bot's home workspace and another in a sibling workspace.
    for (ws, title, task_text) in [
        (workspace, "Daily", "Review today's roadmap"),
        (sibling, "Other", "Sibling workspace task"),
    ] {
        let (doc_id, _) = memory
            .with_store(move |store| {
                store
                    .create_document(ws, title, "page", None, None, Timestamp::now())
                    .unwrap()
            })
            .unwrap();
        let mut doc =
            koru_core::WorkspaceDoc::create(koru_core::WorkspaceId::from_uuid(ws.as_uuid()), title)
                .unwrap();
        let root = doc
            .insert(
                koru_core::Parent::Root,
                koru_core::Node::document(title).unwrap(),
            )
            .unwrap();
        let task = doc
            .insert(
                koru_core::Parent::Node(root),
                koru_core::Node::task(task_text).unwrap(),
            )
            .unwrap();
        doc.set_attr(
            task,
            &koru_core::Attr::new(
                koru_core::attributes::KEY_TASK,
                koru_core::AttrValue::Text("explicit".into()),
            ),
        )
        .unwrap();
        memory
            .client()
            .apply_document_update(ws, doc_id, doc.export_snapshot().unwrap(), Timestamp::now())
            .unwrap()
            .unwrap();
        let ticket = memory.request_sweep(ws).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !memory.swept(ws, ticket) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    struct FakeChatReader {
        seen_profiles: Mutex<Vec<ProfileId>>,
        on_call: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }
    impl ChatReader for FakeChatReader {
        fn invoke_for_profile(
            &self,
            profile: ProfileId,
            _removed_profiles: &[ProfileId],
            tool: &str,
            arguments: Value,
        ) -> Result<Value, AiError> {
            self.seen_profiles.lock().unwrap().push(profile);
            if let Some(hook) = self.on_call.lock().unwrap().take() {
                hook();
            }
            match tool {
                "list_chats" => Ok(serde_json::json!({
                    "chats": [{ "chat_id": Uuid::new_v4().to_string(), "title": "Profile A chat" }],
                    "next_cursor": null
                })),
                "search_chats" => {
                    if arguments.get("cursor").and_then(Value::as_str) == Some("bad") {
                        return Err(AiError::new(
                            AiErrorClass::Configuration,
                            "The chat tool cursor is invalid.",
                            false,
                        ));
                    }
                    Ok(serde_json::json!({ "hits": [], "next_cursor": null }))
                }
                "read_chat" => Err(AiError::new(
                    AiErrorClass::Storage,
                    "Chat not found.",
                    false,
                )),
                _ => Err(AiError::new(AiErrorClass::Provider, "unknown", false)),
            }
        }
    }

    let chat_reader = Arc::new(FakeChatReader {
        seen_profiles: Mutex::new(Vec::new()),
        on_call: Mutex::new(None),
    });
    let boundary = Boundary {
        state: std::sync::Weak::new(),
        uploads: koru_mcp_server::ImageUploads::new(),
        upload_server: Default::default(),
        attachments: None,
        engine: Engine {
            endpoint: koru_ipc::Endpoint::for_service_channel_root(
                "bots-test-unused",
                "internal-debug",
                &std::path::PathBuf::from("unused"),
            )
            .unwrap(),
            authority: Secret::parse("ab".repeat(32)).unwrap(),
        },
        store: memory.client(),
        chats: Some(chat_reader.clone()),
        folders: None,
        incarnation: Uuid::new_v4(),
    };

    let grant = serde_json::to_value(CapturedBotPolicy {
        workspace,
        destination: workspace,
        access: koru_delegate_core::BotAccess::Default,
        selected_pages: Default::default(),
        connections: Default::default(),
    })
    .unwrap();
    let binding = Binding {
        id: Uuid::new_v4(),
        turn: Turn {
            id: Uuid::new_v4(),
            generation: 1,
            worker: Uuid::new_v4(),
            session: Uuid::new_v4(),
        },
    };
    let resolved = Resolution {
        task: None,
        scope: owner.to_storage(),
        bot: Uuid::new_v4(),
        thread: Uuid::new_v4(),
        binding,
        captured_grant: grant.clone(),
        current_grant: grant,
    };
    let resolver = ResolverFixture(
        RefCell::new(Ok(resolved)),
        RefCell::new(0),
        RefCell::new((None, Vec::new())),
        Default::default(),
        Default::default(),
    );
    let secret = Secret::parse("cd".repeat(32)).unwrap();

    let run_tool = |tool: &str, args: Value| {
        let call = Call::parse(
            Uuid::new_v4(),
            tool.into(),
            &serde_json::to_vec(&args).unwrap(),
        )
        .unwrap();
        let req = workspace::Request::new(secret.clone(), binding.id, &call).unwrap();
        execute(&resolver, req, |identity, call| {
            boundary.read(identity, call)
        })
    };

    // Tasks read with empty workspace_ids narrows to home workspace only.
    let tasks = run_tool("list_tasks", serde_json::json!({})).unwrap();
    let rows = tasks["tasks"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["title"], "Review today's roadmap");

    // Workspaces, docs, documentation and files all succeed through the boundary.
    let listed_ws = run_tool("list_workspaces", serde_json::json!({})).unwrap();
    assert_eq!(listed_ws["workspaces"].as_array().unwrap().len(), 1);
    assert_eq!(listed_ws["workspaces"][0]["id"], workspace.to_storage());

    let listed_docs = run_tool(
        "list_documents",
        serde_json::json!({ "workspace_id": workspace.to_storage() }),
    )
    .unwrap();
    assert_eq!(listed_docs["documents"].as_array().unwrap().len(), 1);

    let docs_help = run_tool("get_documentation", serde_json::json!({})).unwrap();
    assert!(docs_help.is_object());

    let listed_files = run_tool(
        "list_files",
        serde_json::json!({ "workspace_id": workspace.to_storage() }),
    )
    .unwrap();
    assert!(listed_files["files"].as_array().unwrap().is_empty());

    // Foreign workspace on list_files refuses with NotAllowed, not StorageUnavailable.
    assert_eq!(
        run_tool(
            "list_files",
            serde_json::json!({ "workspace_id": sibling.to_storage() }),
        )
        .unwrap_err(),
        Error::NotAllowed
    );

    // Chat reads pass the Bot's home-workspace placement Profile and preserve refusals.
    let chats = run_tool("list_chats", serde_json::json!({})).unwrap();
    assert_eq!(chats["chats"].as_array().unwrap().len(), 1);
    assert_eq!(*chat_reader.seen_profiles.lock().unwrap(), vec![profile_a]);
    assert_eq!(
        run_tool(
            "search_chats",
            serde_json::json!({ "query": "brief", "cursor": "bad" }),
        )
        .unwrap_err(),
        Error::InvalidRequest
    );
    assert_eq!(
        run_tool(
            "read_chat",
            serde_json::json!({ "chat_id": Uuid::new_v4().to_string() }),
        )
        .unwrap_err(),
        Error::NotFound
    );

    // Mid-read placement change during a chat read discards the result and refuses.
    let store_client = memory.client();
    *chat_reader.on_call.lock().unwrap() = Some(Box::new(move || {
        store_client
            .with_store(move |store| store.move_workspace(workspace, profile_b).unwrap())
            .unwrap();
    }));
    assert_eq!(
        run_tool("list_chats", serde_json::json!({})).unwrap_err(),
        Error::NotAllowed
    );

    // Revocation refuses before touching any adapter.
    *resolver.0.borrow_mut() = Err(Error::CredentialRevoked);
    assert_eq!(
        run_tool("list_tasks", serde_json::json!({})).unwrap_err(),
        Error::CredentialRevoked
    );

    drop(boundary);
    memory.close();
}

#[test]
fn bot_read_bot_memory_enforces_self_null_vs_bound_and_refuses_inaccessible() {
    let (resolver, secret, binding, _) = fixture();
    let self_bot = resolver.0.borrow().as_ref().unwrap().bot;
    let foreign_bot = Uuid::new_v4();
    let seen = vec![koru_bots_engine::seen::List {
        name: "daily-links".into(),
        count: 3,
        updated_at_ms: 1_700_000_000_000,
    }];

    // 1. Unbound Memory returns memory_page: null + seen_lists without touching Store.
    *resolver.2.borrow_mut() = (None, seen.clone());
    let call_unbound = Call::parse(Uuid::new_v4(), "read_bot_memory".into(), br#"{}"#).unwrap();
    let req = workspace::Request::new(secret.clone(), binding, &call_unbound).unwrap();
    let answer = execute_read_bot_memory(&resolver, req, None, |_, _| {
        panic!("unbound memory must not read Store")
    })
    .unwrap();
    assert_eq!(answer["bot_id"], serde_json::json!(self_bot));
    assert!(answer["memory_page"].is_null());
    assert_eq!(answer["seen_lists"][0]["list"], "daily-links");
    assert_eq!(answer["seen_lists"][0]["count"], 3);

    // 2. Explicit self bot_id succeeds and reads the bound page.
    let mem_page = Uuid::new_v4();
    *resolver.2.borrow_mut() = (Some(mem_page), seen.clone());
    let args_self = serde_json::to_vec(&serde_json::json!({"bot_id": self_bot})).unwrap();
    let call_self = Call::parse(Uuid::new_v4(), "read_bot_memory".into(), &args_self).unwrap();
    let req = workspace::Request::new(secret.clone(), binding, &call_self).unwrap();
    let answer = execute_read_bot_memory(&resolver, req, None, |_, page_id| {
        let page_id = page_id.unwrap();
        assert_eq!(page_id, mem_page);
        Ok(serde_json::json!({"document_id": page_id.to_string(), "title": "Memory"}))
    })
    .unwrap();
    assert_eq!(answer["memory_page"]["title"], "Memory");

    // 3. Missing or trashed bound page refuses explicitly — NEVER silently returns null.
    let req = workspace::Request::new(secret.clone(), binding, &call_self).unwrap();
    assert_eq!(
        execute_read_bot_memory(&resolver, req, None, |_, _| Err(Error::NotFound)).err(),
        Some(Error::NotFound)
    );

    // 4. Foreign bot_id refuses NotAllowed BEFORE reading Store.
    let args_foreign = serde_json::to_vec(&serde_json::json!({"bot_id": foreign_bot})).unwrap();
    let call_foreign =
        Call::parse(Uuid::new_v4(), "read_bot_memory".into(), &args_foreign).unwrap();
    let req = workspace::Request::new(secret, binding, &call_foreign).unwrap();
    assert_eq!(
        execute_read_bot_memory(&resolver, req, None, |_, _| {
            panic!("foreign bot_id must refuse before Store")
        })
        .err(),
        Some(Error::NotAllowed)
    );
}

#[test]
fn load_context_maps_trashed_memory_page_to_memory_in_trash() {
    let ws = WorkspaceId::new();
    let owner = Uuid::new_v4();
    let role_id = Uuid::new_v4();
    let memory_id = Uuid::new_v4();
    let grant = serde_json::to_value(CapturedBotPolicy {
        workspace: ws,
        destination: ws,
        access: koru_delegate_core::BotAccess::Default,
        selected_pages: Default::default(),
        connections: Default::default(),
    })
    .unwrap();
    let sources = workspace::Sources {
        launch: None,
        limit: None,
        scope: owner.to_string(),
        grant: grant.clone(),
        role: Some(role_id),
        knowledge: vec![],
        memory: Some(memory_id),
    };
    let err = load_context(sources, |_, id| {
        if id == memory_id {
            Err(Error::InTrash)
        } else {
            Ok(serde_json::json!({"title": "Role"}))
        }
    })
    .err();
    assert_eq!(err, Some(Error::MemoryInTrash));

    // A trashed Role page stays InTrash, not MemoryInTrash.
    let role_trashed = workspace::Sources {
        launch: None,
        limit: None,
        scope: owner.to_string(),
        grant,
        role: Some(role_id),
        knowledge: vec![],
        memory: Some(memory_id),
    };
    let err = load_context(role_trashed, |_, id| {
        if id == role_id {
            Err(Error::InTrash)
        } else {
            Ok(serde_json::json!({"title": "Memory"}))
        }
    })
    .err();
    assert_eq!(err, Some(Error::InTrash));
}

#[test]
fn task_write_authority_intersects_captured_and_current_page_grants() {
    let ws = WorkspaceId::new();
    let page_a = koru_store_core::DocumentId::new();
    let page_b = koru_store_core::DocumentId::new();
    let page_c = koru_store_core::DocumentId::new();
    let make_res = |captured_access, captured_pages, current_access, current_pages| {
        let captured = serde_json::to_value(CapturedBotPolicy {
            workspace: ws,
            destination: ws,
            access: captured_access,
            selected_pages: captured_pages,
            connections: Default::default(),
        })
        .unwrap();
        let current = serde_json::to_value(CapturedBotPolicy {
            workspace: ws,
            destination: ws,
            access: current_access,
            selected_pages: current_pages,
            connections: Default::default(),
        })
        .unwrap();
        Resolution {
            task: None,
            scope: Uuid::new_v4().to_string(),
            bot: Uuid::new_v4(),
            thread: Uuid::new_v4(),
            binding: Binding {
                id: Uuid::new_v4(),
                turn: Turn {
                    id: Uuid::new_v4(),
                    generation: 1,
                    worker: Uuid::new_v4(),
                    session: Uuid::new_v4(),
                },
            },
            captured_grant: captured,
            current_grant: current,
        }
    };

    // Both Workspace -> Workspace scope.
    let (_, scope) = task_write_authority(make_res(
        koru_delegate_core::BotAccess::Workspace,
        Default::default(),
        koru_delegate_core::BotAccess::Workspace,
        Default::default(),
    ))
    .unwrap();
    assert!(matches!(
        scope,
        koru_ai_server::NativePageEditScope::Workspace
    ));

    // Narrowing from Workspace to Default intersects to current selected_pages.
    let (_, scope) = task_write_authority(make_res(
        koru_delegate_core::BotAccess::Workspace,
        Default::default(),
        koru_delegate_core::BotAccess::Default,
        [page_a].into_iter().collect(),
    ))
    .unwrap();
    match scope {
        koru_ai_server::NativePageEditScope::Selected(pages) => {
            assert!(pages.contains(&page_a));
            assert!(!pages.contains(&page_b));
        }
        other => panic!("expected Selected scope, got {other:?}"),
    }

    // Both Default -> intersection of selected_pages.
    let (_, scope) = task_write_authority(make_res(
        koru_delegate_core::BotAccess::Default,
        [page_a, page_b].into_iter().collect(),
        koru_delegate_core::BotAccess::Default,
        [page_b, page_c].into_iter().collect(),
    ))
    .unwrap();
    match scope {
        koru_ai_server::NativePageEditScope::Selected(pages) => {
            assert_eq!(pages.len(), 1);
            assert!(pages.contains(&page_b));
        }
        other => panic!("expected Selected scope, got {other:?}"),
    }
}

#[test]
fn global_memory_targets_the_named_home_only_with_profile_reach() {
    use koru_bots_engine::reach::Reach;
    let (resolver, secret, binding, _) = fixture();
    let home = read_authority(resolver.0.borrow().clone().unwrap())
        .unwrap()
        .workspace
        .as_uuid();
    let workspace = Uuid::new_v4();
    let target = Uuid::new_v4();
    let bot = Uuid::new_v4();
    let page = Uuid::new_v4();
    let proof = ProfileWorkspaces {
        workspace: home,
        profile: Uuid::new_v4(),
        homes: vec![home, workspace, target],
    };
    resolver.4.set(Some(target));
    resolver.2.borrow_mut().0 = Some(page);
    let call = Call::parse(
        Uuid::new_v4(),
        "read_bot_memory".into(),
        &serde_json::to_vec(&serde_json::json!({"bot_id":bot})).unwrap(),
    )
    .unwrap();
    let req = || workspace::Request::new(secret.clone(), binding, &call).unwrap();
    resolver.0.borrow_mut().as_mut().unwrap().task = Some(Task {
        workspace,
        reach: Reach::Profile,
    });
    let answer = execute_read_bot_memory(&resolver, req(), Some(&proof), |identity, id| {
        assert_eq!(identity.workspace.as_uuid(), target);
        assert_eq!(identity.directed.unwrap().0.as_uuid(), home);
        assert_eq!(identity.directed.unwrap().1.workspace, workspace);
        assert_eq!(id, Some(page));
        Ok(serde_json::json!({"document":id}))
    })
    .unwrap();
    assert_eq!(answer["bot_id"], serde_json::json!(bot));
    assert_eq!(answer["memory_page"]["document"], serde_json::json!(page));
    resolver.2.borrow_mut().0 = None;
    assert_eq!(
        execute_read_bot_memory(&resolver, req(), Some(&proof), |_, id| {
            assert_eq!(id, None);
            Err(Error::NotAllowed)
        })
        .err(),
        Some(Error::NotAllowed)
    );
    for missing in [workspace, target, home] {
        let mut lost = proof.clone();
        lost.homes.retain(|id| *id != missing);
        assert_eq!(
            execute_read_bot_memory(&resolver, req(), Some(&lost), |_, _| panic!()).err(),
            Some(Error::NotAllowed)
        );
    }
    resolver.0.borrow_mut().as_mut().unwrap().task = Some(Task {
        workspace: home,
        reach: Reach::Workspace,
    });
    assert_eq!(
        execute_read_bot_memory(&resolver, req(), Some(&proof), |_, _| panic!()).err(),
        Some(Error::NotAllowed)
    );
}
