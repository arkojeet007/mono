// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_session_protocol::{AgentTurnId, LaunchSelection, McpToolAllowlist};

fn request() -> ManagedProviderRequest {
    ManagedProviderRequest {
        provider: provider_kind(),
        executable: BINARY.into(),
        working_directory: SCRATCH.into(),
        delegation: Some(DelegationLaunch {
            model: None,
            mcp_endpoint: "http://127.0.0.1:4000/mcp".parse().unwrap(),
            credential: Some("fake-credential".parse().unwrap()),
            tools: McpToolAllowlist::new(
                ["create_document", "read_document"]
                    .into_iter()
                    .map(|s| s.parse().unwrap()),
            )
            .unwrap(),
            resume: None,
            children_allowed: false,
        }),
        selection: Some(LaunchSelection {
            mode: Some("auto-review".parse().unwrap()),
            ..Default::default()
        }),
        mcp_servers: vec![],
        questions: false,
        account: None,
    }
}

#[test]
fn refuses_ambient_desktop_state_or_changed_launch_before_probing() {
    assert!(check_request(&request(), false).is_ok());
    let changes: &[fn(&mut ManagedProviderRequest)] = &[
        |r| {
            r.account = Some(koru_agent_accounts::AccountEnv {
                account: "desktop".into(),
                set: vec![],
                unset: vec![],
            })
        },
        |r| r.executable = "codex".into(),
        |r| r.working_directory = "/".into(),
        |r| r.questions = true,
        |r| r.selection = None,
        |r| r.delegation = None,
        |r| r.delegation.as_mut().unwrap().children_allowed = true,
        |r| r.delegation.as_mut().unwrap().credential = None,
        |r| r.delegation.as_mut().unwrap().tools = Default::default(),
        |r| {
            r.delegation.as_mut().unwrap().mcp_endpoint =
                "http://example.org:4000/mcp".parse().unwrap()
        },
        |r| r.delegation.as_mut().unwrap().mcp_endpoint = "http://127.0.0.1:0/mcp".parse().unwrap(),
    ];
    for change in changes {
        let mut r = request();
        change(&mut r);
        assert!(check_request(&r, false).is_err());
    }
}

#[test]
fn a_guest_without_workspace_tools_accepts_only_an_empty_catalog() {
    let mut r = request();
    assert!(check_request(&r, true).is_err());
    r.delegation.as_mut().unwrap().tools = Default::default();
    assert!(check_request(&r, true).is_ok());
    assert!(check_request(&r, false).is_err());
    r.delegation.as_mut().unwrap().credential = None;
    assert!(check_request(&r, true).is_err());
}

#[test]
fn checks_each_turn_and_refuses_a_missing_or_downgraded_reply() {
    let mut input = AgentInput {
        turn_id: AgentTurnId::mint(),
        text: "news".into(),
        mode: Some("auto-review".parse().unwrap()),
        attachments: vec![],
        references: vec![],
        skills: vec![],
        fast: None,
        reasoning: None,
        model: None,
    };
    assert!(check_input(&input).is_ok());
    for mode in [None, Some("ask"), Some("full-access")] {
        input.mode = mode.map(|s| s.parse().unwrap());
        assert!(check_input(&input).is_err());
    }
    let mut reply = serde_json::json!({
        "sandbox":{"type":"workspaceWrite", "networkAccess":false},
        "approvalPolicy":"on-request",
        "approvalsReviewer":"auto_review"
    });
    assert!(check_thread(&reply).is_ok());
    reply["sandbox"]["networkAccess"] = true.into();
    assert!(check_thread(&reply).is_err());
    reply["sandbox"]["networkAccess"] = false.into();
    reply["sandbox"]["type"] = "readOnly".into();
    assert!(check_thread(&reply).is_err());
    assert!(check_thread(&Value::Null).is_err());
}

#[test]
fn a_newer_supported_version_still_fails_the_guest_pin() {
    let pin = "0.166.0".parse().unwrap();
    let exact = b"codex-cli 0.166.0\n";
    assert!(check_version(&pin, true, exact).is_ok());
    assert!(check_version(&pin, false, exact).is_err());
    assert!(check_version(&pin, true, b"codex-cli 0.167.0\n").is_err());
    assert!(check_version(&pin, true, &[b'x'; 4097]).is_err());
}

#[test]
fn cleanup_is_scoped_and_requires_positive_empty_evidence() {
    let name = incarnation_name([1; 16]);
    assert!(valid_incarnation(&name));
    assert!(!valid_incarnation("trusted"));
    assert!(!valid_incarnation("providers-"));
    assert!(!valid_incarnation(&format!("{name}/session")));
    assert!(empty("populated 0\nfrozen 0\n"));
    for events in ["", "frozen 0", "populated 1", "populated 0\npopulated 1"] {
        assert!(!empty(events));
    }
}
