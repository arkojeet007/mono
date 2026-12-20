// SPDX-License-Identifier: MPL-2.0

use std::sync::Mutex;

use koru_bots_engine::{
    Database,
    configuration::Configuration,
    observations::LiveEvents,
    person::{self, Change, Command, Definition, Lifecycle},
    questions::Transient,
    routines::{Change as RoutineChange, RecurrenceRule},
};
use koru_delegate_core::{BotAccess, CapturedBotPolicy};
use koru_mcp_server::bot_service_wire::{
    BotServiceOperation, PersonConversationCursor, ServiceReply,
};
use koru_store_core::model::Timestamp;
use koru_store_server::memory::MemoryStore;
use serde_json::{Value, json};
use uuid::Uuid;

use super::*;

struct InMemoryPort {
    db: Mutex<Database>,
    events: LiveEvents,
    answers: Mutex<Transient>,
    owner: String,
    sender: String,
    store: MemoryStore,
    owner_scope: koru_store_core::UserScopeId,
}

impl InMemoryPort {
    fn new() -> (Self, WorkspaceId, WorkspaceId) {
        let store = MemoryStore::open("mcp-service-p33").unwrap();
        let (owner_scope, ws_a, ws_b) = store
            .with_store(|s| {
                let at = Timestamp::now();
                let profile = s
                    .create_profile("Home", None, None, koru_store_core::Locale::default(), at)
                    .unwrap()
                    .id;
                let ws_a = s.create_workspace(profile, "Alpha", at).unwrap().id;
                let ws_b = s.create_workspace(profile, "Beta", at).unwrap().id;
                (s.local_user_scope().unwrap(), ws_a, ws_b)
            })
            .unwrap();
        let owner = owner_scope.to_storage();
        let sender = format!("person:{owner}");
        let port = Self {
            db: Mutex::new(Database::in_memory().unwrap()),
            events: LiveEvents::default(),
            answers: Mutex::new(Transient::default()),
            owner,
            sender,
            store,
            owner_scope,
        };
        (port, ws_a, ws_b)
    }

    fn exec_as(&self, owner: &str, sender: &str, command: Command) -> Result<Value, Error> {
        let mut db = self.db.lock().unwrap();
        let mut answers = self.answers.lock().unwrap();
        person::handle(
            &mut db,
            &self.events,
            &mut answers,
            person::Request {
                profile: None,
                owner: owner.to_owned(),
                sender: sender.to_owned(),
                command,
            },
            1_700_000_000_000,
        )
        .map(|reply| reply.0)
    }

    fn create_bot(&self, workspace: WorkspaceId, name: &str, memory: Option<Uuid>) -> person::Bot {
        self.create_bot_for(&self.owner, &self.sender, workspace, name, memory)
    }

    fn create_bot_for(
        &self,
        owner: &str,
        sender: &str,
        workspace: WorkspaceId,
        name: &str,
        memory: Option<Uuid>,
    ) -> person::Bot {
        let def = Definition {
            name: name.into(),
            avatar: None,
            configuration: Configuration {
                fresh_session: false,
                folder_since_ms: None,
                switched_at_ms: None,
                provider: "claude-acp".parse().unwrap(),
                selection: Default::default(),
                working_folder: None,
            },
            access: CapturedBotPolicy {
                workspace,
                destination: workspace,
                access: BotAccess::Default,
                selected_pages: Default::default(),
                connections: Default::default(),
            },
            role: None,
            knowledge: vec![],
            memory,
        };
        let raw = self
            .exec_as(
                owner,
                sender,
                Command::Change {
                    id: Uuid::new_v4(),
                    action: Change::Create {
                        bot: Uuid::new_v4(),
                        definition: def,
                    },
                },
            )
            .unwrap();
        serde_json::from_value(raw["answer"].clone()).unwrap()
    }
}

impl McpBotPort for InMemoryPort {
    fn execute_person(&self, command: Command) -> Result<Value, Error> {
        self.exec_as(&self.owner, &self.sender, command)
    }

    fn read_live_page(
        &self,
        workspace: WorkspaceId,
        document: Uuid,
    ) -> Result<Value, ServiceReply> {
        let owner_scope = self.owner_scope;
        let expected_profile = self
            .store
            .with_store(move |s| {
                let profile = s
                    .current_placement_profile(workspace)
                    .map_err(|_| Error::StorageUnavailable)?
                    .ok_or(Error::NotAllowed)?;
                Ok(profile)
            })
            .map_err(|_| ServiceReply::err("storage_unavailable", "Store unavailable"))?
            .map_err(map_engine_error)?;

        let backend = koru_ai_server::native_store_backend(
            self.store.client(),
            koru_ai_server::NativeStoreAuthority {
                directed: None,
                owner_scope,
                expected_profile,
                workspace,
            },
        );
        let context = RequestContext::selected(
            "local",
            "koru-mcp-bots-test",
            [Scope::ReadDocuments],
            [workspace],
        );
        WorkspaceToolExecutor::new(backend)
            .invoke(
                &context,
                "read_document",
                json!({
                    "workspace_id": workspace.to_storage(),
                    "document_id": document.to_string(),
                }),
            )
            .map_err(|error| ServiceReply::Err {
                code: error.code,
                message: error.message,
                details: error.details,
            })
    }

    fn create_bot(
        &self,
        _workspace: WorkspaceId,
        _name: String,
        _role: Option<String>,
        _idempotency_key: Uuid,
    ) -> ServiceReply {
        // Dedicated creation adapter tests live in `bots_engine::mcp_creation::tests`.
        ServiceReply::err("not_tested_here", "tested in mcp_creation::tests")
    }
}

#[test]
fn person_reads_cover_bots_memory_routines_seen_and_conversations_with_strict_isolation() {
    let (port, ws_a, ws_b) = InMemoryPort::new();
    let bot_a = port.create_bot(ws_a, "Scout", None);
    let paused_bot = port.create_bot(ws_a, "PausedBot", None);
    let _bot_b = port.create_bot(ws_b, "BetaBot", None);
    let foreign_owner = Uuid::new_v4().to_string();
    let foreign_bot = port.create_bot_for(
        &foreign_owner,
        &format!("person:{foreign_owner}"),
        ws_a,
        "Foreign",
        None,
    );

    // Pause paused_bot; list_bots must still include active paused Bots in ws_a only.
    port.execute_person(Command::Change {
        id: Uuid::new_v4(),
        action: Change::Pause {
            bot: paused_bot.id,
            revision: paused_bot.revision,
            paused: true,
        },
    })
    .unwrap();

    let ServiceReply::Ok { value: listed } = handle_operation(
        &port,
        BotServiceOperation::ListBots {
            workspace_id: ws_a.as_uuid(),
            after: None,
        },
    ) else {
        panic!("expected Ok from list_bots");
    };
    assert_eq!(listed["team_paused"], false);
    let items = listed["items"].as_array().unwrap();
    assert_eq!(
        items.len(),
        2,
        "must list Scout + PausedBot only (not BetaBot or Foreign)"
    );
    assert!(
        items
            .iter()
            .any(|b| b["id"] == json!(paused_bot.id) && b["paused"] == true)
    );
    assert!(!items.iter().any(|b| b["id"] == json!(foreign_bot.id)));

    // Seen list summaries + lexicographic prefix & after paging.
    port.execute_person(Command::EditSeen {
        id: Uuid::new_v4(),
        bot: bot_a.id,
        list: "links".into(),
        add: vec![
            "https://b.example".into(),
            "https://a.example".into(),
            "note:1".into(),
        ],
        remove: vec![],
    })
    .unwrap();

    let ServiceReply::Ok { value: mem_unbound } = handle_operation(
        &port,
        BotServiceOperation::ReadBotMemory { bot_id: bot_a.id },
    ) else {
        panic!("expected Ok for unbound memory");
    };
    assert!(mem_unbound["memory_page"].is_null());
    assert_eq!(mem_unbound["seen_lists"][0]["list"], "links");
    assert_eq!(mem_unbound["seen_lists"][0]["count"], 3);

    // Bound live Memory page returns real read_document projection.
    let (mem_doc, _) = port
        .store
        .with_store(move |s| {
            s.create_document(ws_a, "Scout Memory", "page", None, None, Timestamp::now())
                .unwrap()
        })
        .unwrap();
    let mut mem_crdt = koru_core::WorkspaceDoc::create(
        koru_core::WorkspaceId::from_uuid(ws_a.as_uuid()),
        "Scout Memory",
    )
    .unwrap();
    mem_crdt
        .insert(
            koru_core::Parent::Root,
            koru_core::Node::document("Scout Memory").unwrap(),
        )
        .unwrap();
    port.store
        .client()
        .apply_document_update(
            ws_a,
            mem_doc,
            mem_crdt.export_snapshot().unwrap(),
            Timestamp::now(),
        )
        .unwrap()
        .unwrap();
    let bot_with_mem = port.create_bot(ws_a, "MemoBot", Some(mem_doc.as_uuid()));
    let ServiceReply::Ok { value: mem_bound } = handle_operation(
        &port,
        BotServiceOperation::ReadBotMemory {
            bot_id: bot_with_mem.id,
        },
    ) else {
        panic!("expected Ok for bound live memory");
    };
    assert_eq!(
        mem_bound["memory_page"]["document_id"],
        mem_doc.to_storage()
    );
    assert!(
        mem_bound["memory_page"]
            .to_string()
            .contains("Scout Memory")
    );

    // Trashed bound Memory page refuses explicitly — NEVER returns memory_page: null.
    port.store
        .with_store(move |s| {
            s.trash_document_entry(ws_a, mem_doc, Timestamp::now(), None)
                .unwrap()
        })
        .unwrap();
    let trashed_reply = handle_operation(
        &port,
        BotServiceOperation::ReadBotMemory {
            bot_id: bot_with_mem.id,
        },
    );
    assert!(
        matches!(trashed_reply, ServiceReply::Err { .. }),
        "trashed bound Memory page must refuse explicitly, got {trashed_reply:?}"
    );

    // Foreign Bot memory read refuses not_allowed.
    let foreign_mem = handle_operation(
        &port,
        BotServiceOperation::ReadBotMemory {
            bot_id: foreign_bot.id,
        },
    );
    assert!(matches!(
        foreign_mem,
        ServiceReply::Err { ref code, .. } if code == "not_allowed"
    ));

    // list_seen with list + prefix + after cursor uses lexicographic ordering.
    let ServiceReply::Ok { value: seen_page } = handle_operation(
        &port,
        BotServiceOperation::ListSeen {
            bot_id: bot_a.id,
            list: Some("links".into()),
            prefix: Some("https://".into()),
            after: Some("https://a.example".into()),
        },
    ) else {
        panic!("expected Ok for list_seen page");
    };
    assert_eq!(seen_page["items"], json!(["https://b.example"]));

    // list_routines returns bot_revision and routines.
    port.execute_person(Command::Routine {
        id: Uuid::new_v4(),
        action: RoutineChange::Create {
            importance: Default::default(),
            bot: bot_a.id,
            expected_bot_revision: bot_a.revision,
            name: "Daily Brief".into(),
            objective: "Summarize tasks".into(),
            recurrence: serde_json::from_value::<RecurrenceRule>(
                json!({"type": "floating", "cron": "0 9 * * *"}),
            )
            .unwrap(),
            documents: vec![],
            selection: None,
        },
    })
    .unwrap();
    let ServiceReply::Ok { value: routines } = handle_operation(
        &port,
        BotServiceOperation::ListRoutines {
            bot_id: bot_a.id,
            after: None,
        },
    ) else {
        panic!("expected Ok for list_routines");
    };
    assert_eq!(routines["items"].as_array().unwrap().len(), 1);
    assert_eq!(routines["items"][0]["name"], "Daily Brief");

    // list_conversations includes main conversation first; read_conversation
    // checks Bot participation and rejects unrelated threads.
    let ServiceReply::Ok { value: convs } = handle_operation(
        &port,
        BotServiceOperation::ListConversations {
            bot_id: bot_a.id,
            before: None,
        },
    ) else {
        panic!("expected Ok for list_conversations");
    };
    let conv_items = convs["items"].as_array().unwrap();
    assert_eq!(conv_items[0]["id"], json!(bot_a.main_thread));
    assert_eq!(conv_items[0]["kind"], "main");

    // Cursor round-trip with PersonConversationCursor succeeds.
    let cursor = PersonConversationCursor {
        main: true,
        updated_at_ms: conv_items[0]["updated_at_ms"].as_i64().unwrap(),
        thread: bot_a.main_thread,
    };
    assert!(matches!(
        handle_operation(
            &port,
            BotServiceOperation::ListConversations {
                bot_id: bot_a.id,
                before: Some(cursor),
            }
        ),
        ServiceReply::Ok { .. }
    ));

    // Reading paused_bot's main thread while passing bot_a's id refuses not_allowed.
    let wrong_bot_thread = handle_operation(
        &port,
        BotServiceOperation::ReadConversation {
            bot_id: bot_a.id,
            conversation: paused_bot.main_thread,
            after: 0,
        },
    );
    assert!(matches!(
        wrong_bot_thread,
        ServiceReply::Err { ref code, .. } if code == "not_allowed"
    ));

    port.store.close();
}

#[test]
fn message_bot_resolves_main_thread_accepts_paused_and_refuses_retired_and_foreign() {
    let (port, ws_a, _) = InMemoryPort::new();
    let active = port.create_bot(ws_a, "Active", None);
    let paused = port.create_bot(ws_a, "Paused", None);
    let archived = port.create_bot(ws_a, "Archived", None);
    let trashed = port.create_bot(ws_a, "Trashed", None);
    let foreign_owner = Uuid::new_v4().to_string();
    let foreign_archived = port.create_bot_for(
        &foreign_owner,
        &format!("person:{foreign_owner}"),
        ws_a,
        "ForeignArchived",
        None,
    );

    port.execute_person(Command::Change {
        id: Uuid::new_v4(),
        action: Change::Pause {
            bot: paused.id,
            revision: paused.revision,
            paused: true,
        },
    })
    .unwrap();
    port.execute_person(Command::Change {
        id: Uuid::new_v4(),
        action: Change::BotLifecycle {
            bot: archived.id,
            revision: archived.revision,
            lifecycle: Lifecycle::Archived,
            source: None,
        },
    })
    .unwrap();
    port.execute_person(Command::Change {
        id: Uuid::new_v4(),
        action: Change::BotLifecycle {
            bot: trashed.id,
            revision: trashed.revision,
            lifecycle: Lifecycle::Trashed,
            source: None,
        },
    })
    .unwrap();
    port.exec_as(
        &foreign_owner,
        &format!("person:{foreign_owner}"),
        Command::Change {
            id: Uuid::new_v4(),
            action: Change::BotLifecycle {
                bot: foreign_archived.id,
                revision: foreign_archived.revision,
                lifecycle: Lifecycle::Archived,
                source: None,
            },
        },
    )
    .unwrap();

    // 1. Omitted thread resolves to stored main_thread BEFORE Command::Send (no new thread!).
    let msg_id = Uuid::new_v4();
    let ServiceReply::Ok { value: sent } = handle_operation(
        &port,
        BotServiceOperation::MessageBot {
            id: msg_id,
            to: active.id,
            body: "Morning check-in".into(),
            thread: None,
            deadline_ms: None,
            external_sender: Some("External · Claude Code · CTO".into()),
        },
    ) else {
        panic!("expected durable acceptance on active Bot");
    };
    assert_eq!(sent["answer"]["thread"], json!(active.main_thread));
    assert_eq!(sent["replayed"], false);

    // Replay with the same id returns the same receipt with replayed=true.
    let ServiceReply::Ok { value: replayed } = handle_operation(
        &port,
        BotServiceOperation::MessageBot {
            id: msg_id,
            to: active.id,
            body: "Morning check-in".into(),
            thread: None,
            deadline_ms: None,
            external_sender: Some("External · Claude Code · CTO".into()),
        },
    ) else {
        panic!("expected idempotent replay");
    };
    assert_eq!(replayed["answer"]["message"], sent["answer"]["message"]);
    assert_eq!(replayed["replayed"], true);

    // read_conversation returns the sent message in sequence order.
    let ServiceReply::Ok { value: read } = handle_operation(
        &port,
        BotServiceOperation::ReadConversation {
            bot_id: active.id,
            conversation: active.main_thread,
            after: 0,
        },
    ) else {
        panic!("expected Ok from read_conversation");
    };
    assert_eq!(read["messages"][0]["content"]["body"], "Morning check-in");
    assert_eq!(
        read["messages"][0]["content"]["references"],
        json!([{"kind": "external_sender", "label": "External · Claude Code · CTO"}])
    );

    // An internal call (external_sender = None) leaves references empty.
    let internal_id = Uuid::new_v4();
    let ServiceReply::Ok { .. } = handle_operation(
        &port,
        BotServiceOperation::MessageBot {
            id: internal_id,
            to: active.id,
            body: "From Koru".into(),
            thread: None,
            deadline_ms: None,
            external_sender: None,
        },
    ) else {
        panic!("expected durable acceptance for internal send");
    };
    let ServiceReply::Ok { value: read_after } = handle_operation(
        &port,
        BotServiceOperation::ReadConversation {
            bot_id: active.id,
            conversation: active.main_thread,
            after: 0,
        },
    ) else {
        panic!("expected Ok from read_conversation");
    };
    assert_eq!(read_after["messages"][1]["content"]["body"], "From Koru");
    assert_eq!(
        read_after["messages"][1]["content"]["references"],
        json!([])
    );

    // 2. Paused Bot accepts & queues without silently unpausing.
    let ServiceReply::Ok { value: paused_sent } = handle_operation(
        &port,
        BotServiceOperation::MessageBot {
            id: Uuid::new_v4(),
            to: paused.id,
            body: "Queued while paused".into(),
            thread: None,
            deadline_ms: None,
            external_sender: None,
        },
    ) else {
        panic!("paused Bot must accept & queue");
    };
    assert_eq!(paused_sent["answer"]["thread"], json!(paused.main_thread));
    let still_paused = read_owned_bot(&port, paused.id).unwrap();
    assert!(still_paused.paused, "sending must never silently unpause");

    // 3. Archived owned Bot refuses bot_archived.
    let arch_reply = handle_operation(
        &port,
        BotServiceOperation::MessageBot {
            id: Uuid::new_v4(),
            to: archived.id,
            body: "Hi".into(),
            thread: None,
            deadline_ms: None,
            external_sender: None,
        },
    );
    assert!(matches!(
        arch_reply,
        ServiceReply::Err { ref code, .. } if code == "bot_archived"
    ));

    // 4. Trashed owned Bot refuses bot_trashed.
    let trash_reply = handle_operation(
        &port,
        BotServiceOperation::MessageBot {
            id: Uuid::new_v4(),
            to: trashed.id,
            body: "Hi".into(),
            thread: None,
            deadline_ms: None,
            external_sender: None,
        },
    );
    assert!(matches!(
        trash_reply,
        ServiceReply::Err { ref code, .. } if code == "bot_trashed"
    ));

    // 5. Foreign archived Bot refuses not_allowed (NO lifecycle disclosure!).
    let foreign_reply = handle_operation(
        &port,
        BotServiceOperation::MessageBot {
            id: Uuid::new_v4(),
            to: foreign_archived.id,
            body: "Hi".into(),
            thread: None,
            deadline_ms: None,
            external_sender: None,
        },
    );
    assert!(matches!(
        foreign_reply,
        ServiceReply::Err { ref code, .. } if code == "not_allowed"
    ));

    // 6. Explicit thread belonging to a different Bot refuses not_allowed.
    let wrong_thread = handle_operation(
        &port,
        BotServiceOperation::MessageBot {
            id: Uuid::new_v4(),
            to: active.id,
            body: "Hi".into(),
            thread: Some(paused.main_thread),
            deadline_ms: None,
            external_sender: None,
        },
    );
    assert!(matches!(
        wrong_thread,
        ServiceReply::Err { ref code, .. } if code == "not_allowed"
    ));

    port.store.close();
}

#[test]
fn read_bot_memory_reports_in_trash_and_not_found_explicitly() {
    let (port, ws_a, _) = InMemoryPort::new();
    let trashed_doc = port
        .store
        .with_store(|s| {
            let at = Timestamp::now();
            let (id, _) = s
                .create_document(
                    ws_a,
                    "Scout Memory",
                    koru_core::explore::KIND_DOCUMENT,
                    None,
                    None,
                    at,
                )
                .unwrap();
            s.trash_document_entry(ws_a, id, at, None).unwrap();
            id
        })
        .unwrap();
    let bot_with_trashed = port.create_bot(ws_a, "TrashedMem", Some(trashed_doc.as_uuid()));
    let bot_with_missing = port.create_bot(ws_a, "MissingMem", Some(Uuid::new_v4()));

    let trashed_reply = handle_operation(
        &port,
        BotServiceOperation::ReadBotMemory {
            bot_id: bot_with_trashed.id,
        },
    );
    assert!(
        matches!(
            trashed_reply,
            ServiceReply::Err { ref code, ref message, .. }
                if code == "in_trash" && message.contains("Trash")
        ),
        "expected in_trash reply, got {trashed_reply:?}"
    );

    let missing_reply = handle_operation(
        &port,
        BotServiceOperation::ReadBotMemory {
            bot_id: bot_with_missing.id,
        },
    );
    assert!(
        matches!(
            missing_reply,
            ServiceReply::Err { ref code, .. } if code == "not_found"
        ),
        "expected not_found reply, got {missing_reply:?}"
    );

    port.store.close();
}

#[test]
fn list_bots_reports_team_paused_state() {
    let (port, ws_a, _) = InMemoryPort::new();
    let _bot = port.create_bot(ws_a, "Scout", None);

    let ServiceReply::Ok { value: before } = handle_operation(
        &port,
        BotServiceOperation::ListBots {
            workspace_id: ws_a.as_uuid(),
            after: None,
        },
    ) else {
        panic!("expected Ok");
    };
    assert_eq!(before["team_paused"], false);

    port.execute_person(Command::Change {
        id: Uuid::new_v4(),
        action: Change::Team {
            revision: 0,
            paused: true,
        },
    })
    .unwrap();

    let ServiceReply::Ok { value: paused } = handle_operation(
        &port,
        BotServiceOperation::ListBots {
            workspace_id: ws_a.as_uuid(),
            after: None,
        },
    ) else {
        panic!("expected Ok");
    };
    assert_eq!(paused["team_paused"], true);
    port.store.close();
}
