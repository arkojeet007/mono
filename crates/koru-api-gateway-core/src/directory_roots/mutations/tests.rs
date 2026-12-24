// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn a_queued_mutation_rechecks_authoritative_binding_and_keeps_lookup_errors() {
    let expected = DirectoryRoot {
        id: DirectoryRootId::new(),
        workspace: WorkspaceId::new(),
        path: DirectoryPath::WindowsWide(vec![67, 58, 92, 97]),
        identity: DirectoryRootIdentity {
            object_key: "volume:object".into(),
            ancestor_keys: vec![],
        },
        position: 0,
        blocked_by: None,
        mcp_access: Default::default(),
    };
    let current = expected.clone();
    let lookup: search::RootLookup = Arc::new(move |_| Ok(current.clone()));
    assert_eq!(fresh_binding(&expected, &lookup).unwrap(), expected);
    for changed in [
        DirectoryRoot {
            workspace: WorkspaceId::new(),
            ..expected.clone()
        },
        DirectoryRoot {
            path: DirectoryPath::WindowsWide(vec![67, 58, 92, 98]),
            ..expected.clone()
        },
        DirectoryRoot {
            identity: DirectoryRootIdentity {
                object_key: "replacement".into(),
                ancestor_keys: vec![],
            },
            ..expected.clone()
        },
    ] {
        let lookup: search::RootLookup = Arc::new(move |_| Ok(changed.clone()));
        assert_eq!(
            fresh_binding(&expected, &lookup).unwrap_err().code,
            "directory_root_unavailable"
        );
    }
    let lookup: search::RootLookup =
        Arc::new(|_| Err(DirectoryError::new("store_unavailable", "unavailable")));
    assert_eq!(
        fresh_binding(&expected, &lookup).unwrap_err().code,
        "store_unavailable"
    );
}

#[test]
fn rename_requires_one_root_and_a_bounded_reviewed_identity() {
    let target = DirectoryTarget {
        root: DirectoryRootId::new(),
        relative: DirectoryPath::WindowsWide(vec![97]),
    };
    let mut request = RenameDirectoryEntry {
        source: target.clone(),
        destination: target,
        expected_identity: "win:1:2".into(),
    };
    assert!(validate_rename(&request).is_ok());
    request.destination.root = DirectoryRootId::new();
    assert_eq!(
        validate_rename(&request).unwrap_err().code,
        "invalid_request"
    );
    request.destination.root = request.source.root;
    request.expected_identity.clear();
    assert!(validate_rename(&request).is_err());
    request.expected_identity = "x".repeat(513);
    assert!(validate_rename(&request).is_err());
}

/// A change to a file or folder needs reading and one of the two write
/// scopes: the person's own, or the one a Bot or an agent asks for.
#[test]
fn creation_and_rename_require_both_grants_in_discovery() {
    let document = crate::public_openapi();
    for path in [
        "/v1/directory-roots/create-entry",
        "/v1/directory-roots/rename-entry",
        "/v1/directory-roots/recycle-entry",
        "/v1/directory-roots/save-file",
        "/v1/directory-roots/copy-file",
    ] {
        assert_eq!(
            document["paths"][path]["post"]["security"],
            serde_json::json!([
                {"bearerAuth":[READ_SCOPE, WRITE_SCOPE]},
                {"bearerAuth":[READ_SCOPE, AGENT_WRITE_SCOPE]}
            ])
        );
    }
    // Attaching, detaching, a folder's access and a rescan stay first-party.
    for path in ["/v1/directory-roots/access", "/v1/directory-roots/remove"] {
        assert_eq!(
            document["paths"][path]["post"]["security"],
            serde_json::json!([{"bearerAuth":[WRITE_SCOPE]}])
        );
    }
    assert_eq!(
        document["paths"]["/v1/directory-roots/refresh"]["post"]["security"],
        serde_json::json!([{"bearerAuth":[READ_SCOPE, WRITE_SCOPE]}])
    );
    assert_eq!(
        document["paths"]["/v1/directory-roots/inspect-entry"]["post"]["security"],
        serde_json::json!([{"bearerAuth":[READ_SCOPE]}])
    );
}

#[tokio::test]
async fn ambiguous_mutations_are_not_retryable_successes() {
    for code in ["creation_unconfirmed", "rename_unconfirmed"] {
        let response = failed(DirectoryError::new(
            code,
            "Refresh the folder before retrying",
        ));
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), 8192)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], code);
        assert_eq!(body["retryable"], false);
    }
}
