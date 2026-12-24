// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn unauthorized_search_never_looks_up_files_or_index() {
    for (scopes, write) in [
        (vec![], false),
        (vec![WRITE_SCOPE.into()], false),
        (vec![], true),
        (vec![READ_SCOPE.into()], true),
        (vec![WRITE_SCOPE.into()], true),
    ] {
        let principal = GatewayPrincipal {
            label: "scope probe".into(),
            scopes,
        };
        let result = search_gate_port(
            &principal,
            write,
            || panic!("unauthorized search reached filesystem capability"),
            || panic!("unauthorized search reached local index"),
        );
        assert!(matches!(result, Err(response) if response.status() == StatusCode::FORBIDDEN));
    }
}

#[test]
fn hosts_without_files_never_expose_search_even_with_grants() {
    let principal = GatewayPrincipal {
        label: "host probe".into(),
        scopes: vec![READ_SCOPE.into(), WRITE_SCOPE.into()],
    };
    for write in [false, true] {
        let result = search_gate_port(
            &principal,
            write,
            || None,
            || panic!("host without filesystem reached index"),
        );
        assert!(
            matches!(result,Err(response) if response.status()==StatusCode::SERVICE_UNAVAILABLE)
        );
    }
}

#[test]
fn refresh_openapi_requires_both_grants_but_queries_are_read_only() {
    let document = crate::public_openapi();
    assert_eq!(
        document["paths"]["/v1/directory-roots/refresh"]["post"]["security"],
        serde_json::json!([{"bearerAuth":[READ_SCOPE,WRITE_SCOPE]}])
    );
    for path in [
        "/v1/directory-roots/search",
        "/v1/directory-roots/index-stats",
    ] {
        assert_eq!(
            document["paths"][path]["post"]["security"],
            serde_json::json!([{"bearerAuth":[READ_SCOPE]}])
        );
    }
}
