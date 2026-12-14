// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn session_probe_classifies_only_matching_nonempty_sessions_or_typed_errors() {
    let created = json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"temporary"}});
    assert_eq!(session_response(&created).unwrap(), GuestSession::Created);
    let mut error = json!({"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"private"}});
    assert_eq!(
        session_response(&error).unwrap(),
        GuestSession::SignInRequired
    );
    error["error"]["code"] = json!(-32603);
    assert_eq!(session_response(&error).unwrap(), GuestSession::Refused);
    for bad in [
        json!({"jsonrpc":"2.0","id":2,"method":"session/request_permission"}),
        json!({"jsonrpc":"2.0","id":1,"result":{"sessionId":"other"}}),
        json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":" "}}),
        json!({"jsonrpc":"2.0","id":2,"result":created["result"],"error":error["error"]}),
    ] {
        assert!(session_response(&bad).is_err())
    }
}

#[test]
fn every_desktop_managed_route_is_accounted_for() {
    for entry in koru_session_profiles::MANAGED_PROVIDER_REGISTRATIONS {
        if matches!(entry.kind, "codex" | "copilot" | "qwen" | "muse") {
            assert!(route(entry.kind).is_none() && guest_acp_version(entry.kind).is_none());
            continue;
        }
        assert!(guest_acp_version(entry.kind).is_some());
        let r = route(entry.kind).unwrap();
        assert_eq!(r.provider.as_str(), entry.kind);
        assert_eq!(
            r.arguments,
            entry
                .arguments
                .iter()
                .map(std::ffi::OsString::from)
                .collect::<Vec<_>>()
        );
    }
    for label in ["codex", "copilot", "sh", "../claude", ""] {
        assert!(route(label).is_none())
    }
}
#[test]
fn only_digest_pinned_grok_can_omit_agent_info() {
    let mut frame =
        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{}}});
    assert!(check(&frame, &AcpRoute::grok(), "2.0.21").is_ok());
    for r in [
        AcpRoute::kimi(),
        AcpRoute::opencode(),
        AcpRoute::claude_code(),
    ] {
        assert!(check(&frame, &r, "2.0.21").is_err());
    }
    frame["result"]["agentInfo"] = json!({"name":"grok","version":"0.1.0"});
    assert!(check(&frame, &AcpRoute::grok(), "2.0.21").is_err());
}

#[test]
fn rejects_permission_requests_and_unexpected_versions() {
    let route = route("opencode").unwrap();
    let mut frame = json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{},"agentInfo":{"name":"opencode","version":"1.19.6"}}});
    assert!(check(&frame, &route, "1.19.6").is_ok());
    assert!(check(&frame, &route, "2.0.0").is_err());
    frame["method"] = json!("session/request_permission");
    assert!(check(&frame, &route, "1.19.6").is_err());
}
