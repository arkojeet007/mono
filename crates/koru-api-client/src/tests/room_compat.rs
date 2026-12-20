// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::io::Read;
use std::net::TcpListener;

#[test]
fn older_service_allows_ordinary_reads_and_newer_schema_refusal_is_distinct() {
    // Use the previous gateway's HTTP shapes with today's blocking client.
    let bot = koru_ai_core::bots::BotId::from_uuid(koru_ai_core::WorkspaceId::new().as_uuid());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for (path, reply) in [
            (
                "GET /v1/status ",
                serde_json::json!({
                    "api_version": 1, "channel": "test", "started_at": 0,
                    "gateway": "ready", "store": "ready", "ai": "ready",
                    "capabilities": ["ai", "bots_metrics"],
                    "engine_boot": "prior", "assign_summary_rev": 17
                }),
            ),
            (
                "POST /v1/ai/bots/threads ",
                serde_json::json!({
                    "kind": "workspace_rooms", "items": [], "next": null
                }),
            ),
            (
                "POST /v1/ai/bots ",
                serde_json::json!({
                    "result":"chats","page":{"chats":[],"next_cursor":null}
                }),
            ),
            (
                "POST /v1/ai/bots/threads ",
                serde_json::json!({"kind":"reference_summaries","items":[]}),
            ),
            (
                "POST /v1/ai/bots/routines ",
                serde_json::json!({"kind":"reviews","page":{"bot":bot,"count":0,"items":[],"next":null}}),
            ),
            (
                "GET /v1/status ",
                serde_json::json!({"code":"schema_too_new","message":"Update required","retryable":false}),
            ),
        ] {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut lines = reader.by_ref().lines();
            assert!(lines.next().unwrap().unwrap().starts_with(path));
            let headers: Vec<_> = lines
                .map(|line| line.unwrap().to_ascii_lowercase())
                .take_while(|line| !line.is_empty())
                .collect();
            if path.starts_with("GET") {
                assert!(headers.iter().any(|h| h == "x-koru-assignment-status: 1"));
            } else {
                let length = headers
                    .iter()
                    .find_map(|h| h.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
                match reply["kind"].as_str() {
                    Some("reviews") => assert_eq!(
                        request,
                        serde_json::json!({"kind":"reviews","bot":bot,"before":null})
                    ),
                    Some("workspace_rooms") => assert_eq!(request["kind"], "workspace_rooms"),
                    Some("reference_summaries") => {
                        assert_eq!(request["kind"], "reference_summaries");
                        assert!(request.get("workspace").is_none());
                    }
                    _ => {
                        assert_eq!(request["command"], "list_bot_chats");
                        assert!(request.get("view").is_none());
                    }
                }
            }
            let status = if reply.get("code").is_some() {
                "409 Conflict"
            } else {
                "200 OK"
            };
            let body = reply.to_string();
            write!(reader.get_mut(), "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        }
    });
    let client = Client::from_gateway(koru_api_discovery::GatewayHello {
        api_version: 1,
        segment: "test".into(),
        gateway_version: "test".into(),
        api_endpoint: endpoint,
        instance_id: "test".into(),
        supervisor_launch_id: None,
        capabilities: vec!["ai".into()],
        session: koru_api_discovery::SessionCredential::new("secret".into(), i64::MAX),
    })
    .unwrap();
    let status = client.assignment_gateway_status().unwrap();
    assert_eq!(status.assign_summary_rev, Some(17));
    assert!(
        !status
            .capabilities
            .iter()
            .any(|name| name == CREATE_ROOM_CAPABILITY)
    );
    assert!(matches!(
        client.ai().bot_thread(&bot_threads::Command::WorkspaceRooms {
            include_global: false, membership: None,
            workspace: koru_ai_core::WorkspaceId::new().as_uuid(), after: None, limit: 8,
        }).unwrap(),
        bot_threads::Response::WorkspaceRooms { items, next: None, .. } if items.is_empty()
    ));
    for feature in [
        IMPORTANCE_CAPABILITY,
        HISTORY_CAPABILITY,
        QUEUE_CAPABILITY,
        THREADS_CAPABILITY,
    ] {
        assert!(!status.capabilities.iter().any(|name| name == feature));
    }
    let legacy = koru_ai_wire::BotCommand::ListBotChats {
        bot_id: bot,
        cursor: None,
        limit: 20,
        view: None,
    };
    assert!(matches!(client.ai().bots(&legacy).unwrap(),
        koru_ai_wire::BotResponse::Chats{page} if page.view.is_none()));
    assert!(matches!(
        client
            .ai()
            .bot_thread(&bot_threads::Command::ReferenceSummaries {
                include_global: false,
                workspace: None,
                targets: vec![],
            })
            .unwrap(),
        bot_threads::Response::ReferenceSummaries { stamp: None, .. }
    ));
    let request = bot_routines::Command::Reviews {
        bot,
        before: None,
        routine: None,
        thread: None,
    };
    assert!(matches!(
        client.ai().bot_routine(&request).unwrap(),
        bot_routines::Response::Reviews{page} if page.bot == bot.as_uuid() && page.items.is_empty()
    ));
    let error = client.assignment_gateway_status().err().unwrap();
    assert_eq!(error.code(), koru_store_core::Code::SchemaTooNew);
    server.join().unwrap();
}
