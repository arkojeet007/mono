// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct Fixture {
    open: AtomicBool,
    revoked: AtomicBool,
    bound: AtomicUsize,
}
impl Port for Fixture {
    fn catalog(&self, _: &Secret) -> Result<Vec<Value>, Error> {
        if self.revoked.load(Ordering::Acquire) {
            return Err(Error::CredentialRevoked);
        }
        Ok(vec![
            serde_json::json!({
                "name": "read_older_messages",
                "description": "Read an ordered page of messages in this conversation.",
                "inputSchema": {"type": "object", "properties": {"after": {"type": "integer", "minimum": 0}}, "additionalProperties": false}
            }),
            serde_json::json!({"name":"edit_document","inputSchema":{"type":"object"}}),
        ])
    }
    fn bind(&self, _: &Secret, _: Uuid, _: &Call) -> Result<Binding, Error> {
        if !self.open.load(Ordering::Acquire) {
            return Err(Error::NoTurn);
        }
        self.bound.fetch_add(1, Ordering::Relaxed);
        Ok(Binding {
            id: Uuid::new_v4(),
            turn: crate::messages::Turn {
                id: Uuid::new_v4(),
                generation: 1,
                worker: Uuid::new_v4(),
                session: Uuid::new_v4(),
            },
        })
    }
    fn journal(&self, _: Binding, _: &str) -> Result<(), Error> {
        Ok(())
    }
    fn execute(&self, _: &Secret, _: Binding, call: &Call) -> Result<Value, Error> {
        if call.tool() == "edit_document" {
            return Ok(
                serde_json::json!({"status":"refused","code":"tag_not_found","details":{"tag":"Missing"}}),
            );
        }
        Ok(serde_json::json!({"messages":[]}))
    }
}
fn fixture() -> (Arc<Fixture>, Door) {
    let port = Arc::new(Fixture {
        open: AtomicBool::new(false),
        revoked: AtomicBool::new(false),
        bound: AtomicUsize::new(0),
    });
    let door = Door::open(Secret::parse("ab".repeat(32)).unwrap(), port.clone()).unwrap();
    (port, door)
}
#[test]
fn discovery_before_turn_is_static_but_tool_calls_require_a_turn() {
    let (port, door) = fixture();
    let reply = rpc(&door, br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#).unwrap().unwrap();
    assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
    let call = br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read_older_messages","arguments":{}}}"#;
    assert_eq!(
        rpc(&door, call).unwrap().unwrap()["result"]["structuredContent"]["code"],
        "no_turn"
    );
    port.open.store(true, Ordering::Release);
    assert_eq!(
        rpc(&door, call).unwrap().unwrap()["result"]["isError"],
        false
    );
    assert_eq!(port.bound.load(Ordering::Relaxed), 1);
    port.revoked.store(true, Ordering::Release);
    assert_eq!(
        rpc(&door, br#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#).err(),
        Some(Error::CredentialRevoked)
    );
}

#[test]
fn missing_tag_is_an_error_with_the_offending_name_in_both_formats() {
    let (port, door) = fixture();
    port.open.store(true, Ordering::Release);
    let reply=rpc(&door,br#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"edit_document","arguments":{}}}"#).unwrap().unwrap();
    let result = &reply["result"];
    assert_eq!(result["isError"], true);
    assert_eq!(result["structuredContent"]["details"]["tag"], "Missing");
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Missing")
    );
}

#[test]
fn unlisted_profile_tools_have_explanatory_text_before_binding() {
    let (port, door) = fixture();
    port.open.store(true, Ordering::Release);
    for name in [
        "list_waiting_cards",
        "create_bot",
        "restore_document_version",
        "add_image",
        "replace_image",
        "create_image_upload",
        "ensure_file_note",
        "save_document_version",
        "list_document_versions",
        "compare_document_versions",
    ] {
        let call=serde_json::to_vec(&serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":name,"arguments":{}}})).unwrap();
        let result = rpc(&door, &call).unwrap().unwrap();
        let result = &result["result"];
        assert_eq!(result["isError"], true);
        assert_eq!(result["structuredContent"]["code"], "not_allowed");
        assert!(
            result["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("requires a global Bot")
        );
    }
    assert_eq!(port.bound.load(Ordering::Relaxed), 0);
}
#[test]
fn duplicate_keys_in_outer_packet_do_not_disappear_before_binding() {
    let (port, door) = fixture();
    port.open.store(true, Ordering::Release);
    assert_eq!(rpc(&door, br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"read_older_messages","arguments":{"after":0,"after":1}}}"#).err(), Some(Error::InvalidRequest));
    assert_eq!(port.bound.load(Ordering::Relaxed), 0);
}
#[tokio::test]
async fn http_requires_exact_host_bearer_and_no_browser_origin() {
    let (_, door) = fixture();
    let registry = Arc::new(Registry::default());
    let secret = door.secret.clone();
    registry.install(door).unwrap();
    let state = Arc::new(HttpState {
        registry: registry.clone(),
        host: "127.0.0.1:43210".into(),
        calls: Arc::new(Semaphore::new(1)),
    });
    for (host, bearer, origin, expected) in [
        (
            "127.0.0.1:43210",
            format!("Bearer {}", secret.expose()),
            false,
            StatusCode::OK,
        ),
        (
            "rebound.example:43210",
            format!("Bearer {}", secret.expose()),
            false,
            StatusCode::FORBIDDEN,
        ),
        (
            "127.0.0.1:43210",
            "Bearer invalid".into(),
            false,
            StatusCode::UNAUTHORIZED,
        ),
        (
            "127.0.0.1:43210",
            format!("Bearer {}", secret.expose()),
            true,
            StatusCode::FORBIDDEN,
        ),
    ] {
        let mut request = axum::http::Request::builder()
            .header("host", host)
            .header("authorization", bearer);
        if origin {
            request = request.header("origin", "http://example.test");
        }
        let request = request
            .body(axum::body::Body::from(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
            ))
            .unwrap();
        assert_eq!(
            handle_request(State(state.clone()), request).await.status(),
            expected
        );
    }
    registry.remove(&secret);
    assert!(
        registry
            .resolve(&format!("Bearer {}", secret.expose()))
            .is_err()
    );
}

/// **A refused schedule says why** (the Bot's report, 2026-11-24): the
/// dialect's own words beside `invalid_schedule`, and nothing beside any
/// other refusal.
#[test]
fn a_refused_schedule_says_why() {
    let call = |cron: &str| {
        serde_json::json!({"name":"edit_routine","arguments":{
            "recurrence":{"type":"floating","cron":cron}
        }})
    };
    assert_eq!(
        schedule_reason(Error::InvalidSchedule, &call("0 */5 * * *")).as_deref(),
        Some(
            "hour must be one value, `*/N` with N one of 2, 3, 4, 6, 8 or 12, or a comma-separated list of distinct hours"
        )
    );
    assert_eq!(
        schedule_reason(Error::InvalidSchedule, &call("*/180 * * * *")).as_deref(),
        Some("minute step must be between 1 and 59")
    );
    let zoned = serde_json::json!({"name":"create_routine","arguments":{
        "recurrence":{"type":"zoned","cron":"0 9 * * *","zone":"Mars/Olympus"}
    }});
    assert!(schedule_reason(Error::InvalidSchedule, &zoned).is_some());
    assert_eq!(
        schedule_reason(Error::InvalidRequest, &call("*/180 * * * *")),
        None
    );
}
