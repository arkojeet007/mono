// SPDX-License-Identifier: MPL-2.0

use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::mpsc;
use uuid::Uuid;

use super::*;
use crate::test_support::MemoryStore;

struct ClientHandle {
    tx: mpsc::Sender<RelayFrame>,
    rx: mpsc::Receiver<RelayFrame>,
    task: tokio::task::JoinHandle<Result<(), String>>,
}

impl ClientHandle {
    fn open(server: &SessionServer, toolsets: Toolsets, tool_pages: bool) -> Self {
        let (in_tx, in_rx) = mpsc::channel::<RelayFrame>(32);
        let (out_tx, out_rx) = mpsc::channel::<RelayFrame>(32);
        let in_rx = Arc::new(tokio::sync::Mutex::new(in_rx));
        let server = server.clone();
        let session_id = Uuid::new_v4();
        let task = tokio::spawn(async move {
            server
                .serve_session(
                    session_id,
                    toolsets,
                    tool_pages,
                    SessionOrigin::default(),
                    move || {
                        let rx = in_rx.clone();
                        async move { Ok(rx.lock().await.recv().await) }
                    },
                    move |frame| {
                        let tx = out_tx.clone();
                        async move { tx.send(frame).await.map_err(|e| e.to_string()) }
                    },
                )
                .await
        });
        Self {
            tx: in_tx,
            rx: out_rx,
            task,
        }
    }

    async fn send(&self, msg: Value) {
        self.tx
            .send(RelayFrame::Message {
                line: msg.to_string(),
            })
            .await
            .expect("send frame");
    }

    async fn recv_response(&mut self) -> Value {
        loop {
            match self.rx.recv().await.expect("frame before EOF") {
                RelayFrame::Message { line } => {
                    let parsed: Value = serde_json::from_str(&line).expect("JSON-RPC response");
                    if parsed.get("id").is_some() {
                        return parsed;
                    }
                }
                RelayFrame::Close => panic!("unexpected Close before response"),
            }
        }
    }

    async fn initialize(&mut self) -> Value {
        self.send(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "relay-test", "version": "0.1.0"}
            }
        }))
        .await;
        let reply = self.recv_response().await;
        self.send(json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .await;
        reply
    }

    async fn close(self) {
        let _ = self.tx.send(RelayFrame::Close).await;
        drop(self.tx);
        self.task
            .await
            .expect("session task join")
            .expect("session clean shutdown");
    }
}

#[tokio::test]
async fn two_sessions_keep_independent_toolsets_paging_resources_views_and_upload_isolation() {
    let store = MemoryStore::new();
    let workspace = store.workspace.to_storage();
    let doc_id = store.add_page("Relay Doc").to_storage();
    let local_backend = store.backend().with_upload_origin("http://127.0.0.1:49999");
    let uploads = local_backend.uploads();
    let server = SessionServer::new(Arc::new(local_backend), HandlerFamilies::local_mcp_m2());

    // Session A: docs only, paged tools/list ON.
    let mut sess_a = ClientHandle::open(&server, Toolsets::parse("docs").unwrap(), true);
    // Session B: tasks only, paged tools/list OFF.
    let mut sess_b = ClientHandle::open(&server, Toolsets::parse("tasks").unwrap(), false);

    let init_a = sess_a.initialize().await;
    assert!(init_a["result"]["capabilities"]["tools"].is_object());
    assert!(init_a["result"]["capabilities"]["resources"].is_object());
    let init_b = sess_b.initialize().await;
    assert!(init_b["result"]["capabilities"]["tools"].is_object());

    // Session A paginates docs+views+core across multiple pages.
    let mut a_tools = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0usize;
    loop {
        pages += 1;
        let params = match &cursor {
            Some(c) => json!({"cursor": c}),
            None => json!({}),
        };
        sess_a
            .send(json!({"jsonrpc": "2.0", "id": 10 + pages, "method": "tools/list", "params": params}))
            .await;
        let reply = sess_a.recv_response().await;
        for tool in reply["result"]["tools"].as_array().unwrap() {
            a_tools.push(tool["name"].as_str().unwrap().to_owned());
        }
        cursor = reply["result"]["nextCursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    assert!(pages >= 2, "Session A must paginate with tool_pages=true");
    assert!(a_tools.iter().any(|n| n == "read_document"));
    assert!(a_tools.iter().any(|n| n == crate::apps::SHOW_DOCUMENT));
    assert!(!a_tools.iter().any(|n| n == "list_tasks"));

    // Session B returns tasks+core in one page without interfering with Session A.
    sess_b
        .send(json!({"jsonrpc": "2.0", "id": 20, "method": "tools/list"}))
        .await;
    let b_list = sess_b.recv_response().await;
    assert!(b_list["result"]["nextCursor"].is_null());
    let b_tools: Vec<&str> = b_list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(b_tools.contains(&"list_tasks"));
    assert!(!b_tools.contains(&"read_document"));

    // Resources and views work completely through the relay.
    sess_a
        .send(json!({"jsonrpc": "2.0", "id": 30, "method": "resources/list"}))
        .await;
    let res_list = sess_a.recv_response().await;
    assert!(
        res_list["result"]["resources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["uri"] == crate::ESSENTIALS_RESOURCE_URI)
    );

    let view_uri = res_list["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|r| {
            r["uri"]
                .as_str()
                .filter(|u| u.starts_with("ui://koru/document"))
        })
        .expect("document view resource listed")
        .to_owned();
    sess_a
        .send(json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "resources/read",
            "params": {"uri": view_uri}
        }))
        .await;
    let view_res = sess_a.recv_response().await;
    assert!(
        view_res["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("<!doctype html>")
    );

    sess_a
        .send(json!({
            "jsonrpc": "2.0",
            "id": 32,
            "method": "tools/call",
            "params": {
                "name": crate::apps::SHOW_DOCUMENT,
                "arguments": {"workspace_id": workspace, "document_id": doc_id}
            }
        }))
        .await;
    let shown = sess_a.recv_response().await;
    assert_eq!(shown["result"]["isError"], false);

    // Upload authority isolation: upload minted in Session A cannot be placed
    // by Session C (a second docs session on the same worker).
    let mut sess_c = ClientHandle::open(&server, Toolsets::parse("docs").unwrap(), false);
    sess_c.initialize().await;

    sess_a
        .send(json!({
            "jsonrpc": "2.0",
            "id": 40,
            "method": "tools/call",
            "params": {
                "name": "create_image_upload",
                "arguments": {"workspace_id": workspace, "name": "a.png"}
            }
        }))
        .await;
    let upload_reply = sess_a.recv_response().await;
    assert_eq!(upload_reply["result"]["isError"], false);
    let upload_id = upload_reply["result"]["structuredContent"]["upload_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let token = upload_reply["result"]["structuredContent"]["upload"]["headers"]["authorization"]
        .as_str()
        .unwrap()
        .strip_prefix(crate::image_upload::UPLOAD_AUTHORIZATION_SCHEME)
        .unwrap()
        .trim()
        .to_owned();

    // Complete upload with a minimal valid 1x1 PNG.
    let mut png = Vec::new();
    let img = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]));
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    struct FakeBlobStore;
    impl crate::ImageBlobStore for FakeBlobStore {
        fn put_image(
            &self,
            _: &str,
            bytes: Vec<u8>,
            mime: &str,
            name: Option<&str>,
        ) -> Result<koru_store_core::model::Blob, crate::ToolError> {
            Ok(koru_store_core::model::Blob {
                hash: koru_store_core::model::BlobHash::from_digest("sha256", &"a".repeat(64))
                    .unwrap(),
                mime: mime.to_owned(),
                size: bytes.len() as u64,
                filename: name.map(str::to_owned),
                created_at: koru_store_core::model::Timestamp::now(),
                attributes: Default::default(),
            })
        }
    }

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let completed = uploads
        .complete(&upload_id, &token, &png, now_ms, &FakeBlobStore)
        .expect("complete upload");
    assert_eq!(completed.upload_id, upload_id);

    // Session C reads the document to get its revision, then tries to place
    // Session A's upload_id -> must be refused (foreign principal).
    sess_c
        .send(json!({
            "jsonrpc": "2.0",
            "id": 41,
            "method": "tools/call",
            "params": {
                "name": "read_document",
                "arguments": {"workspace_id": workspace, "document_id": doc_id}
            }
        }))
        .await;
    let doc_read = sess_c.recv_response().await;
    let base_revision = doc_read["result"]["structuredContent"]["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    let root_id = doc_read["result"]["structuredContent"]["root_node_id"]
        .as_str()
        .unwrap()
        .to_owned();

    sess_c
        .send(json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "tools/call",
            "params": {
                "name": "add_image",
                "arguments": {
                    "workspace_id": workspace,
                    "document_id": doc_id,
                    "base_revision": base_revision,
                    "parent_id": root_id,
                    "upload_id": upload_id
                }
            }
        }))
        .await;
    let foreign_place = sess_c.recv_response().await;
    assert_eq!(
        foreign_place["result"]["isError"], true,
        "Session C must not place Session A's upload: {foreign_place}"
    );

    sess_a.close().await;
    sess_b.close().await;
    sess_c.close().await;
}

struct RecordingBotTools {
    calls: std::sync::Mutex<Vec<(String, Value)>>,
}

impl crate::bot_tools::BotTools for RecordingBotTools {
    fn invoke(
        &self,
        _context: &crate::RequestContext,
        tool: &str,
        arguments: Value,
    ) -> Result<Value, crate::ToolError> {
        // Validate through the exact closed Person wire parser that `mcp_worker` uses.
        let op = crate::bot_service_wire::parse_person_tool_call(tool, arguments.clone())?;
        self.calls
            .lock()
            .unwrap()
            .push((tool.to_owned(), arguments));
        Ok(json!({
            "handled": tool,
            "op": serde_json::to_value(op).unwrap()["op"],
        }))
    }
}

#[tokio::test]
async fn supervised_m3_session_routes_all_person_bot_tools_and_enforces_toolset_gating() {
    let store = MemoryStore::new();
    let backend = Arc::new(store.backend());
    let bot_tools = Arc::new(RecordingBotTools {
        calls: std::sync::Mutex::new(Vec::new()),
    });
    let server = SessionServer::new(backend.clone(), HandlerFamilies::local_mcp_with_bots())
        .with_bot_tools(bot_tools.clone());

    let mut full = ClientHandle::open(&server, Toolsets::all(), false);
    full.initialize().await;

    full.send(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}))
        .await;
    let listed = full.recv_response().await;
    let names: Vec<String> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect();
    // The 44 of the Person Bot surface and the 8 for folders on disk.
    assert_eq!(names.len(), 52);
    for expected in crate::bot_tools::PERSON_BOT_TOOLS {
        assert!(
            names.iter().any(|n| n == expected),
            "missing M3 external Bot tool {expected}"
        );
    }
    // Bot-only tools must never appear on the external Person surface.
    for bot_only in [
        "list_waiting_cards",
        "create_routine",
        "edit_routine",
        "delete_routine",
        "run_routine",
        "mark_seen",
        "send_message",
        "start_terminal",
    ] {
        assert!(
            !names.iter().any(|n| n == bot_only),
            "Bot-only tool {bot_only} leaked to external Person surface"
        );
    }

    let ws = uuid::Uuid::new_v4().to_string();
    let bot = uuid::Uuid::new_v4().to_string();
    let conv = uuid::Uuid::new_v4().to_string();
    let key = uuid::Uuid::new_v4().to_string();
    let msg_id = uuid::Uuid::new_v4().to_string();

    let calls = [
        ("list_bots", json!({"workspace_id": ws})),
        (
            "create_bot",
            json!({"workspace_id": ws, "name": "Scout", "role": "Watch status", "idempotency_key": key}),
        ),
        ("read_bot_memory", json!({"bot_id": bot})),
        ("list_routines", json!({"bot_id": bot})),
        ("list_seen", json!({"bot_id": bot})),
        (
            "message_bot",
            json!({"id": msg_id, "to": bot, "body": "Hello Scout"}),
        ),
        ("list_conversations", json!({"bot_id": bot})),
        (
            "read_conversation",
            json!({"bot_id": bot, "conversation": conv}),
        ),
    ];

    for (idx, (name, args)) in calls.iter().enumerate() {
        full.send(json!({
            "jsonrpc": "2.0",
            "id": 100 + idx,
            "method": "tools/call",
            "params": {"name": name, "arguments": args}
        }))
        .await;
        let reply = full.recv_response().await;
        assert_eq!(
            reply["result"]["isError"], false,
            "Person tool {name} failed: {reply}"
        );
        assert_eq!(reply["result"]["structuredContent"]["handled"], *name);
    }
    full.send(json!({"jsonrpc":"2.0","id":190,"method":"tools/call",
        "params":{"name":"list_waiting_cards","arguments":{}}}))
        .await;
    let refused = full.recv_response().await;
    assert_eq!(refused["result"]["isError"], true);
    assert_eq!(
        refused["result"]["structuredContent"]["code"],
        "tool_not_available"
    );
    assert_eq!(bot_tools.calls.lock().unwrap().len(), 8);

    // A narrowed `--toolsets docs` session on the same worker hides Bot groups
    // and refuses `list_bots` / `list_routines` / `read_bot_memory` with `toolset_disabled`.
    let mut docs_only = ClientHandle::open(&server, Toolsets::parse("docs").unwrap(), false);
    docs_only.initialize().await;
    for (idx, name) in ["list_bots", "list_routines", "read_bot_memory"]
        .iter()
        .enumerate()
    {
        docs_only
            .send(json!({
                "jsonrpc": "2.0",
                "id": 200 + idx,
                "method": "tools/call",
                "params": {"name": name, "arguments": {}}
            }))
            .await;
        let reply = docs_only.recv_response().await;
        assert_eq!(reply["result"]["isError"], true, "{name} should be refused");
        assert_eq!(
            reply["result"]["structuredContent"]["code"],
            "toolset_disabled"
        );
    }

    full.close().await;
    docs_only.close().await;
}

#[test]
fn format_external_sender_formats_known_clients_and_optional_labels() {
    assert_eq!(
        crate::format_external_sender(Some("claude-code"), None),
        "External · Claude Code"
    );
    assert_eq!(
        crate::format_external_sender(Some("codex-cli"), Some("CTO")),
        "External · Codex · CTO"
    );
    assert_eq!(
        crate::format_external_sender(Some("claude-code"), Some("Claude Code")),
        "External · Claude Code"
    );
    assert_eq!(
        crate::format_external_sender(None, Some("Research")),
        "External · Research"
    );
    assert_eq!(crate::format_external_sender(None, None), "External agent");
    assert_eq!(
        crate::format_external_sender(Some("my_custom_agent"), None),
        "External · My Custom Agent"
    );
    let long_label = "x".repeat(120);
    let formatted = crate::format_external_sender(Some("claude-code"), Some(&long_label));
    assert_eq!(formatted.chars().count(), crate::MAX_EXTERNAL_SENDER_CHARS);
    assert!(formatted.ends_with('…'));
}

#[tokio::test]
async fn relay_session_attributes_external_clients_but_not_internal_chat() {
    struct CapturingBotTools {
        senders: std::sync::Mutex<Vec<Option<String>>>,
    }
    impl crate::bot_tools::BotTools for CapturingBotTools {
        fn invoke(
            &self,
            context: &crate::RequestContext,
            _tool: &str,
            _arguments: Value,
        ) -> Result<Value, crate::ToolError> {
            self.senders
                .lock()
                .unwrap()
                .push(context.external_sender.clone());
            Ok(json!({"status": "accepted"}))
        }
    }

    let store = MemoryStore::new();
    let bot_tools = Arc::new(CapturingBotTools {
        senders: std::sync::Mutex::new(Vec::new()),
    });
    let server = SessionServer::new(
        Arc::new(store.backend()),
        HandlerFamilies::local_mcp_with_bots(),
    )
    .with_bot_tools(bot_tools.clone());

    let open_with_origin = |origin: SessionOrigin| {
        let (in_tx, in_rx) = mpsc::channel::<RelayFrame>(32);
        let (out_tx, out_rx) = mpsc::channel::<RelayFrame>(32);
        let in_rx = Arc::new(tokio::sync::Mutex::new(in_rx));
        let server = server.clone();
        let task = tokio::spawn(async move {
            server
                .serve_session(
                    Uuid::new_v4(),
                    Toolsets::all(),
                    false,
                    origin,
                    move || {
                        let rx = in_rx.clone();
                        async move { Ok(rx.lock().await.recv().await) }
                    },
                    move |frame| {
                        let tx = out_tx.clone();
                        async move { tx.send(frame).await.map_err(|e| e.to_string()) }
                    },
                )
                .await
        });
        ClientHandle {
            tx: in_tx,
            rx: out_rx,
            task,
        }
    };

    // 1. Outside MCP client ("claude-code" + `--client-name CTO`).
    let mut external = open_with_origin(SessionOrigin {
        internal: false,
        client_label: Some("CTO".into()),
    });
    external
        .send(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "claude-code", "version": "1.0.0"}
            }
        }))
        .await;
    let _ = external.recv_response().await;
    external
        .send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;
    external
        .send(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "message_bot",
                "arguments": {"id": Uuid::new_v4(), "to": Uuid::new_v4(), "body": "Hi from outside"}
            }
        }))
        .await;
    let reply = external.recv_response().await;
    assert_eq!(reply["result"]["isError"], false);

    // 2. Internal Koru AI chat bridge (`--internal`) must NOT be marked external.
    let mut internal = open_with_origin(SessionOrigin {
        internal: true,
        client_label: None,
    });
    internal
        .send(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "claude-code", "version": "1.0.0"}
            }
        }))
        .await;
    let _ = internal.recv_response().await;
    internal
        .send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;
    internal
        .send(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "message_bot",
                "arguments": {"id": Uuid::new_v4(), "to": Uuid::new_v4(), "body": "Hi from Koru"}
            }
        }))
        .await;
    let reply = internal.recv_response().await;
    assert_eq!(reply["result"]["isError"], false);

    let senders = bot_tools.senders.lock().unwrap().clone();
    assert_eq!(
        senders,
        vec![Some("External · Claude Code · CTO".to_owned()), None]
    );

    external.close().await;
    internal.close().await;
}
