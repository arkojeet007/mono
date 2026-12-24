// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::{Admission, effective_scopes};
use koru_store_core::model::Scope;

#[test]
fn file_writes_require_both_explicit_grants_before_port_lookup() {
    for scopes in [vec![], vec![READ_SCOPE.into()], vec![WRITE_SCOPE.into()]] {
        let principal = GatewayPrincipal {
            label: "desktop".into(),
            scopes,
        };
        let result = write_gate_port(&principal, || {
            panic!("incomplete grants reached native port")
        });
        assert!(matches!(result, Err(response) if response.status() == StatusCode::FORBIDDEN));
    }
    let principal = GatewayPrincipal {
        label: "desktop".into(),
        scopes: vec![READ_SCOPE.into(), WRITE_SCOPE.into()],
    };
    assert!(
        matches!(write_gate_port(&principal, || None), Err(response) if response.status() == StatusCode::SERVICE_UNAVAILABLE)
    );
}

#[tokio::test]
async fn ambiguous_write_errors_keep_lossless_recovery_paths_and_do_not_retry() {
    let path = DirectoryPath::WindowsWide(vec![67, 58, 92, 0xd800]);
    let mut error = DirectoryError::new("filesystem_error", "replacement could not finish");
    error.recovery_paths.push(path.clone());
    let response = failed(error);
    let bytes = axum::body::to_bytes(response.into_body(), 8192)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["retryable"], false);
    let paths: Vec<DirectoryPath> = serde_json::from_value(body["recovery_paths"].clone()).unwrap();
    assert_eq!(paths, vec![path]);
}

/// **Reading is asked for; writing is asked for and vouched for.** Neither is
/// a default. An ordinary caller — the MCP bridge — that names the read scope
/// gets it, and never the write scope.
#[test]
fn directory_read_needs_a_request_and_write_needs_agent_vouching_too() {
    let requested = vec![READ_SCOPE.to_owned(), WRITE_SCOPE.to_owned()];
    for admission in [Admission::Ordinary, Admission::Vouched] {
        let defaults = effective_scopes(&[], admission);
        assert!(!defaults.contains(&requested[0]));
        assert!(!defaults.contains(&requested[1]));
    }
    assert_eq!(
        effective_scopes(&requested, Admission::Ordinary),
        vec![READ_SCOPE.to_owned()]
    );
    assert_eq!(effective_scopes(&requested, Admission::Vouched), requested);
    for name in ["store.read_directory_roots", "store.edit_directory_roots"] {
        assert!(effective_scopes(&[name.into()], Admission::Ordinary).is_empty());
        assert!(effective_scopes(&[name.into()], Admission::Vouched).is_empty());
    }
}

/// **An ordinary or MCP caller reads and never writes**: asking for both, it
/// reaches the port to read and is refused before any port lookup to write.
#[test]
fn ordinary_and_mcp_requests_read_and_are_denied_writes_before_any_port_lookup() {
    for label in ["ordinary", "mcp"] {
        let principal = GatewayPrincipal {
            label: label.into(),
            scopes: effective_scopes(
                &[READ_SCOPE.into(), WRITE_SCOPE.into()],
                Admission::Ordinary,
            ),
        };
        let read = gate_port(&principal, READ_SCOPE, || None);
        assert!(
            matches!(read, Err(response) if response.status() == StatusCode::SERVICE_UNAVAILABLE),
            "reading passes the scope and reaches the port"
        );
        let write = gate_port(&principal, WRITE_SCOPE, || {
            panic!("unauthorized request reached filesystem port")
        });
        assert!(matches!(write, Err(response) if response.status() == StatusCode::FORBIDDEN));
        let refused = write_gate_port(&principal, || {
            panic!("unauthorized request reached filesystem port")
        });
        assert!(matches!(refused, Err(response) if response.status() == StatusCode::FORBIDDEN));
        let caller = store_caller(&principal);
        assert!(caller.scopes.contains(&Scope::ReadDirectoryRoots));
        assert!(!caller.scopes.contains(&Scope::EditDirectoryRoots));
    }
}

#[test]
fn read_and_write_are_separate_store_grants() {
    for (scope, expected) in [
        (READ_SCOPE, Scope::ReadDirectoryRoots),
        (WRITE_SCOPE, Scope::EditDirectoryRoots),
    ] {
        let principal = GatewayPrincipal {
            label: "desktop".into(),
            scopes: effective_scopes(&[scope.into()], Admission::Vouched),
        };
        assert_eq!(store_caller(&principal).scopes, vec![expected]);
        let result = gate_port(&principal, scope, || None);
        assert!(
            matches!(result, Err(response) if response.status() == StatusCode::SERVICE_UNAVAILABLE)
        );
        let other = if scope == READ_SCOPE {
            WRITE_SCOPE
        } else {
            READ_SCOPE
        };
        let refused = gate_port(&principal, other, || {
            panic!("the other directory scope must not reach a filesystem port")
        });
        assert!(matches!(refused, Err(response) if response.status() == StatusCode::FORBIDDEN));
    }
}

/// **A file at the edit limit can be saved**: its bytes travel as a JSON
/// array of numbers, four times the file and more than axum's default body,
/// so the save and copy routes carry their own limit. Past it, the body is
/// refused before anything reads it.
#[tokio::test]
async fn a_save_at_the_edit_limit_is_not_refused_for_its_size() {
    use axum::http::{Request, header};
    use tower::ServiceExt as _;
    let root = tempfile::tempdir().unwrap();
    let worker = koru_store_server::StoreWorker::new(koru_store_server::WorkerConfig::embedded(
        root.path().to_path_buf(),
        "internal-debug",
    ))
    .spawn()
    .unwrap();
    let state = GatewayState::new("internal-debug".into(), worker);
    let (token, _) = state.sessions.mint_admitted(
        "desktop",
        &[READ_SCOPE.into(), WRITE_SCOPE.into()],
        Admission::Vouched,
        crate::now_millis(),
    );
    let save = |bytes: Vec<u8>| SaveDirectoryFile {
        target: DirectoryTarget {
            root: DirectoryRootId::new(),
            relative: DirectoryPath::UnixBytes(b"notes.md".to_vec()),
        },
        expected_fingerprint: "f".into(),
        bytes,
    };
    for (uri, size, refused) in [
        ("/v1/directory-roots/save-file", MAX_TEXT_BYTES, false),
        ("/v1/directory-roots/copy-file", MAX_TEXT_BYTES, false),
        (
            "/v1/directory-roots/save-file",
            MAX_WRITE_BODY_BYTES / 2,
            true,
        ),
    ] {
        let body = serde_json::to_vec(&save(vec![255; size])).unwrap();
        let response = crate::router(Arc::clone(&state))
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status() == StatusCode::PAYLOAD_TOO_LARGE,
            refused,
            "{uri} with {size} bytes: {}",
            response.status()
        );
    }
}

fn folder(access: DirectoryMcpAccess) -> DirectoryRoot {
    DirectoryRoot {
        id: DirectoryRootId::new(),
        workspace: WorkspaceId::new(),
        path: DirectoryPath::from_path(std::path::Path::new(if cfg!(windows) {
            r"C:\fixture"
        } else {
            "/fixture"
        })),
        identity: DirectoryRootIdentity {
            object_key: "fixture".into(),
            ancestor_keys: Vec::new(),
        },
        position: 0,
        blocked_by: None,
        mcp_access: access,
    }
}

/// **The agents' write scope is asked for, like reading, and vouched for by
/// nobody.** It is no default, and it brings neither the person's own write
/// scope nor the Store permission that attaches a folder or changes its
/// access.
#[test]
fn the_agents_write_scope_is_requestable_and_grants_no_registry_change() {
    let asked = vec![READ_SCOPE.to_owned(), AGENT_WRITE_SCOPE.to_owned()];
    for admission in [Admission::Ordinary, Admission::Vouched] {
        assert!(!effective_scopes(&[], admission).contains(&asked[1]));
        assert_eq!(effective_scopes(&asked, admission), asked);
    }
    let principal = GatewayPrincipal {
        label: "mcp".into(),
        scopes: effective_scopes(&asked, Admission::Ordinary),
    };
    let caller = store_caller(&principal);
    assert!(caller.scopes.contains(&Scope::ReadDirectoryRoots));
    assert!(!caller.scopes.contains(&Scope::EditDirectoryRoots));
    // Attaching, detaching and the access itself stay behind the vouched scope.
    let registry = gate_port(&principal, WRITE_SCOPE, || {
        panic!("an agent reached the folder registry")
    });
    assert!(matches!(registry, Err(response) if response.status() == StatusCode::FORBIDDEN));
    let refresh = write_gate_port(&principal, || panic!("an agent reached a first-party gate"));
    assert!(matches!(refresh, Err(response) if response.status() == StatusCode::FORBIDDEN));
}

/// **A Bot or an agent writes where the person opened the folder to it, and
/// nowhere else.** The person's own window writes in both.
#[test]
fn an_agent_writes_only_in_a_folder_set_to_read_and_write() {
    let agent = GatewayPrincipal {
        label: "mcp".into(),
        scopes: vec![READ_SCOPE.into(), AGENT_WRITE_SCOPE.into()],
    };
    let person = GatewayPrincipal {
        label: "desktop".into(),
        scopes: vec![READ_SCOPE.into(), WRITE_SCOPE.into()],
    };
    // Both pass the scope check and reach the port.
    for principal in [&agent, &person] {
        assert!(matches!(
            file_write_gate_port(principal, || None),
            Err(response) if response.status() == StatusCode::SERVICE_UNAVAILABLE
        ));
    }
    let closed = folder(DirectoryMcpAccess::Read);
    let open = folder(DirectoryMcpAccess::ReadWrite);
    let refused = permit_write(&agent, &closed).expect_err("a read-only folder");
    assert_eq!(refused.code, "folder_read_only");
    assert!(
        refused.message.contains("MCP access"),
        "{}",
        refused.message
    );
    assert_eq!(failed(refused).status(), StatusCode::FORBIDDEN);
    assert!(permit_write(&agent, &open).is_ok());
    assert!(permit_write(&person, &closed).is_ok());
    assert!(permit_write(&person, &open).is_ok());
}

/// Neither write scope alone, and no reading scope alone, reaches the port.
#[test]
fn a_change_to_a_file_needs_reading_and_one_of_the_two_write_scopes() {
    for scopes in [
        vec![],
        vec![READ_SCOPE.to_owned()],
        vec![AGENT_WRITE_SCOPE.to_owned()],
        vec![WRITE_SCOPE.to_owned()],
        vec![WRITE_SCOPE.to_owned(), AGENT_WRITE_SCOPE.to_owned()],
    ] {
        let principal = GatewayPrincipal {
            label: "mcp".into(),
            scopes,
        };
        let result = file_write_gate_port(&principal, || {
            panic!("incomplete grants reached native port")
        });
        assert!(matches!(result, Err(response) if response.status() == StatusCode::FORBIDDEN));
    }
}
