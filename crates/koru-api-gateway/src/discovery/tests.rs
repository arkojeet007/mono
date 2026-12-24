// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_api_gateway_core::{WORKSPACE_DESTROY_SCOPE, WORKSPACE_MIGRATE_SCOPE};

#[test]
fn bot_only_request_requires_agent_vouch_validation() {
    assert!(asks_vouched_scope(&["bots.manage".into()]));
    assert!(asks_vouched_scope(&[WORKSPACE_DESTROY_SCOPE.into()]));
    assert!(asks_vouched_scope(&[WORKSPACE_MIGRATE_SCOPE.into()]));
    assert!(!asks_vouched_scope(&[]));
    assert!(!asks_vouched_scope(&[
        "ai.chat".into(),
        "bots.manage.lookalike".into()
    ]));
}

/// **A window asking for directory access is vouched for**, as one asking
/// for a workspace's removal is: every vouched scope sends the grant to the
/// Agent, and nothing else does. Reading a folder alone is an ordinary
/// request.
#[test]
fn every_vouched_scope_asks_the_agent_and_no_other_does() {
    let scopes =
        |names: &[&str]| -> Vec<String> { names.iter().map(|name| (*name).to_owned()).collect() };
    for scope in VOUCHED_SCOPES {
        assert!(asks_vouched_scope(&scopes(&[scope])), "{scope}");
    }
    assert!(asks_vouched_scope(&scopes(&[
        koru_api_wire::directory_roots::READ_SCOPE,
        koru_api_wire::directory_roots::WRITE_SCOPE,
    ])));
    assert!(!asks_vouched_scope(&scopes(&[
        koru_api_wire::directory_roots::READ_SCOPE
    ])));
    assert!(!asks_vouched_scope(&scopes(&["store.read_documents"])));
}
