// SPDX-License-Identifier: MPL-2.0

//! Google's Antigravity CLI (`agy acp --stdio`, 1.5.30), replayed from
//! sanitized fixtures.
use super::*;

const INITIALIZE: &str = include_str!("fixtures/antigravity-1.5.30/initialize.json");
const NEW_SESSION: &str = include_str!("fixtures/antigravity-1.5.30/new-session.json");

fn antigravity_harness(initialize: Value) -> Harness {
    let mut h = harness(FakeAcpConfig::default(), None, None);
    h.control.config.route = AcpRoute::antigravity();
    h.control.config.executable_version = h.control.config.route.supported_versions[0].clone();
    let mut frames = h.injected.lock().unwrap();
    frames.push_back(initialize);
    frames.push_back(serde_json::from_str(NEW_SESSION).unwrap());
    drop(frames);
    h
}

fn fixture_initialize() -> Value {
    serde_json::from_str(INITIALIZE).unwrap()
}

#[test]
fn a_chat_session_starts_with_its_bridge_and_no_authenticate_call() {
    let mut h = antigravity_harness(fixture_initialize());
    h.control.config.mcp_servers = vec![crate::providers::McpServerLaunch {
        name: "koru".into(),
        command: "koru-mcp".into(),
        args: vec!["serve".into(), "--stdio".into()],
        env: Vec::new(),
    }];
    let caps = start(&mut h.control);
    assert_eq!(caps.provider.as_str(), "antigravity");
    assert_eq!(caps.executable_version.as_str(), "1.5.30");
    assert!(caps.capabilities.supports(capability::PROVIDER_MODELS));
    // Uncontrolled children: never delegatable, which a chat does not need.
    assert_eq!(
        caps.delegation.child_sessions,
        ChildSessionPolicy::Uncontrolled
    );
    let models: Vec<_> = h
        .control
        .model_options()
        .iter()
        .map(|model| (model.id.as_str(), model.group.as_str()))
        .collect();
    assert_eq!(
        models,
        [
            ("model-a", "antigravity"),
            ("model-b", "antigravity"),
            ("model-c", "antigravity")
        ]
    );
    let state = h.state.lock().unwrap();
    // Its OAuth methods open a browser; `agy login` decides.
    assert!(
        !state
            .sent()
            .iter()
            .any(|frame| frame["method"] == "authenticate")
    );
    let session = state
        .sent()
        .iter()
        .find(|frame| frame["method"] == "session/new")
        .unwrap();
    let bridge = &session["params"]["mcpServers"][0];
    assert_eq!(bridge["name"], "koru");
    assert_eq!(bridge["command"], "koru-mcp");
    assert_eq!(bridge["args"], json!(["serve", "--stdio"]));
    assert!(
        bridge.get("type").is_none(),
        "stdio is ACP's untagged shape"
    );
    assert!(!format!("{caps:?}").contains("private-session"));
}

#[test]
fn antigravity_runs_agy_acp_stdio_and_shuts_down_on_eof() {
    let route = AcpRoute::antigravity();
    assert_eq!(
        route.arguments,
        [
            std::ffi::OsString::from("acp"),
            std::ffi::OsString::from("--stdio"),
        ]
    );
    assert!(route.cached_auth_method.is_none());
    let mut h = antigravity_harness(fixture_initialize());
    start(&mut h.control);
    h.control.shutdown().unwrap();
    let state = h.state.lock().unwrap();
    assert_eq!(state.shutdowns, 1);
}
