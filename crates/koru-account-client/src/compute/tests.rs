// SPDX-License-Identifier: MPL-2.0
use super::*;

struct Fixture(String);

#[test]
fn old_inventory_keeps_the_picker_without_guessing_assignments() {
    struct Legacy;
    impl Transport for Legacy {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let new = body.get("assignments").is_some();
            Ok(HttpResponse {
                status: if new { 400 } else { 200 },
                document_removal: false,
                body: if new {
                    vec![]
                } else {
                    serde_json::to_vec(&serde_json::json!([{
                        "id":uuid::Uuid::from_u128(7), "name":"Studio",
                        "region":"us","desktop":true,"status":"online"
                    }]))
                    .unwrap()
                },
            })
        }
    }
    let auth = AccountAuthorization::Bearer(&AccessToken("test-token".into()));
    let client = AccountClient::with_transport(Arc::new(Legacy));
    assert!(client.bot_pods(&auth, None).unwrap()[0].bots.is_empty());
}

#[test]
fn pages_are_bound_to_the_active_account_and_move_forward() {
    let id = ReadUuid(uuid::Uuid::from_u128(7));
    struct Pods;
    impl Transport for Pods {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            assert_eq!(
                request.path_and_query,
                "/v1/account/compute/pods?capacity=1"
            );
            assert!(
                request
                    .headers
                    .iter()
                    .any(|(key, value)| key == "authorization" && value == "Bearer test-token")
            );
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            assert_eq!(body.as_object().unwrap().len(), 3);
            assert_eq!(body["assignments"], true);
            assert_eq!(body["inventory"], true);
            assert!(body.get("after").is_some());
            Ok(HttpResponse {
                status: 200,
                document_removal: false,
                body: serde_json::to_vec(&serde_json::json!([{
                    "id":uuid::Uuid::from_u128(7),"name":"Studio","region":"us","desktop":false,"status":"offline",
                    "bots":[uuid::Uuid::from_u128(8)]
                }]))
                .unwrap(),
            })
        }
    }
    let auth = AccountAuthorization::Bearer(&AccessToken("test-token".into()));
    let client = AccountClient::with_transport(Arc::new(Pods));
    let pods = client.bot_pods(&auth, None).unwrap();
    assert_eq!(pods[0].id, id);
    assert_eq!(pods[0].bots[0].0, uuid::Uuid::from_u128(8));
    assert_eq!(pods[0].status, "offline");
    assert_eq!(pods[0].hosted_count, None);
    assert!(matches!(
        client.bot_pods(&auth, Some(id)),
        Err(ClientError::ContractMismatch)
    ));
}

#[test]
fn capacity_query_parses_extended_fields_and_falls_back_on_400() {
    use std::sync::Mutex;

    struct Extended;
    impl Transport for Extended {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            assert_eq!(
                request.path_and_query,
                "/v1/account/compute/pods?capacity=1"
            );
            let bots: Vec<_> = (10u128..18).map(uuid::Uuid::from_u128).collect();
            Ok(HttpResponse {
                status: 200,
                document_removal: false,
                body: serde_json::to_vec(&serde_json::json!([{
                    "id": uuid::Uuid::from_u128(1),
                    "name": "Pod A",
                    "region": "us",
                    "desktop": true,
                    "status": "online",
                    "bots": bots,
                    "hosted_count": 8,
                    "hosted_limit": 30,
                    "active_limit": 3,
                    "active_now": 2,
                    "queued_now": 1,
                    "desktop_count": 1,
                    "desktop_limit": 3,
                    "disk_gb": 6,
                    "disk_free_mb": 3584
                }]))
                .unwrap(),
            })
        }
    }
    let auth = AccountAuthorization::Bearer(&AccessToken("test-token".into()));
    let extended = AccountClient::with_transport(Arc::new(Extended))
        .bot_pods(&auth, None)
        .unwrap();
    assert_eq!(extended.len(), 1);
    assert_eq!(extended[0].bots.len(), 8);
    assert_eq!(extended[0].hosted_count, Some(8));
    assert_eq!(extended[0].hosted_limit, Some(30));
    assert_eq!(extended[0].active_limit, Some(3));
    assert_eq!(extended[0].active_now, Some(2));
    assert_eq!(extended[0].queued_now, Some(1));
    assert_eq!(extended[0].desktop_count, Some(1));
    assert_eq!(extended[0].desktop_limit, Some(3));
    assert_eq!(extended[0].disk_gb, Some(6));
    assert_eq!(extended[0].disk_free_mb, Some(3584));

    // Rolling upgrade: an older server rejects `?capacity=1` with 400 and
    // serves legacy 6-field JSON on plain `/v1/account/compute/pods`.
    struct RejectsQuery(Mutex<Vec<String>>);
    impl Transport for RejectsQuery {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            self.0.lock().unwrap().push(request.path_and_query.clone());
            if request.path_and_query.contains('?') {
                return Ok(HttpResponse {
                    status: 400,
                    document_removal: false,
                    body: vec![],
                });
            }
            Ok(HttpResponse {
                status: 200,
                document_removal: false,
                body: serde_json::to_vec(&serde_json::json!([{
                    "id": uuid::Uuid::from_u128(2),
                    "name": "Pod Legacy",
                    "region": "eu",
                    "desktop": true,
                    "status": "online",
                    "bots": [uuid::Uuid::from_u128(9)]
                }]))
                .unwrap(),
            })
        }
    }
    let seen = Arc::new(RejectsQuery(Mutex::new(Vec::new())));
    let legacy = AccountClient::with_transport(seen.clone())
        .bot_pods(&auth, None)
        .unwrap();
    assert_eq!(
        *seen.0.lock().unwrap(),
        vec![
            "/v1/account/compute/pods?capacity=1".to_owned(),
            "/v1/account/compute/pods".to_owned(),
        ]
    );
    assert_eq!(legacy[0].name, "Pod Legacy");
    assert_eq!(legacy[0].bots.len(), 1);
    assert_eq!(legacy[0].hosted_count, None);
    assert_eq!(legacy[0].disk_free_mb, None);
}
impl Transport for Fixture {
    fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        assert_eq!(request.method, HttpMethod::Post);
        assert_eq!(
            request.path_and_query,
            format!("/v1/account/compute/sessions/{}", uuid::Uuid::from_u128(7))
        );
        assert!(
            request
                .headers
                .iter()
                .any(|(key, value)| key == "authorization" && value == "Bearer test-token")
        );
        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body.as_object().unwrap().len(), 6);
        assert_eq!(body["intent"], "rejoin");
        assert!(body.get("owner_id").is_none());
        Ok(HttpResponse {
            status: 200,
            document_removal: false,
            body: serde_json::to_vec(&serde_json::json!({"peer":self.0})).unwrap(),
        })
    }
}

#[test]
fn only_pinned_peers_and_the_active_session() {
    let auth = AccountAuthorization::Bearer(&AccessToken("test-token".into()));
    let id = |n| ReadUuid(uuid::Uuid::from_u128(n));
    let client_key = "a".repeat(64);
    let request = Session {
        pod_id: None,
        workspace_id: id(1),
        bot_id: id(2),
        client: &client_key,
        desktop: true,
        intent: Intent::Rejoin,
        selector: "m1.fixture",
    };
    let send = |peer: String| {
        AccountClient::with_transport(Arc::new(Fixture(peer))).bot_session(&auth, id(7), &request)
    };
    assert_eq!(send("b".repeat(64)).unwrap(), "b".repeat(64));
    for bad in [
        "0".repeat(64),
        client_key.clone(),
        "https://example.invalid".into(),
    ] {
        assert!(matches!(send(bad), Err(ClientError::ContractMismatch)));
    }
}

#[test]
fn validate_pod_name_enforces_trimmed_length_and_forbids_control_chars() {
    assert_eq!(validate_pod_name("  Pod Studio  ").unwrap(), "Pod Studio");
    assert_eq!(validate_pod_name(&"a".repeat(48)).unwrap().len(), 48);
    assert!(matches!(
        validate_pod_name(""),
        Err(ClientError::InvalidRequest)
    ));
    assert!(matches!(
        validate_pod_name("   \t  "),
        Err(ClientError::InvalidRequest)
    ));
    assert!(matches!(
        validate_pod_name(&"a".repeat(49)),
        Err(ClientError::InvalidRequest)
    ));
    assert!(matches!(
        validate_pod_name("Pod\nA"),
        Err(ClientError::InvalidRequest)
    ));
    assert!(matches!(
        validate_pod_name("Pod\u{0007}A"),
        Err(ClientError::InvalidRequest)
    ));
}

#[test]
fn rename_compute_pod_sends_trimmed_name_and_maps_server_statuses() {
    let pod_id = ReadUuid(uuid::Uuid::from_u128(42));
    let auth = AccountAuthorization::Bearer(&AccessToken("test-token".into()));

    struct RenameFixture {
        status: u16,
        reply_id: ReadUuid,
        reply_name: String,
    }
    impl Transport for RenameFixture {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            assert_eq!(request.method, HttpMethod::Post);
            assert_eq!(
                request.path_and_query,
                format!(
                    "/v1/account/compute/pods/{}/rename",
                    uuid::Uuid::from_u128(42)
                )
            );
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            assert_eq!(body, serde_json::json!({ "name": "Studio Pod" }));
            Ok(HttpResponse {
                status: self.status,
                document_removal: false,
                body: if self.status == 200 {
                    serde_json::to_vec(&serde_json::json!({
                        "id": self.reply_id,
                        "name": self.reply_name,
                    }))
                    .unwrap()
                } else {
                    vec![]
                },
            })
        }
    }

    let ok = AccountClient::with_transport(Arc::new(RenameFixture {
        status: 200,
        reply_id: pod_id,
        reply_name: "Studio Pod".into(),
    }))
    .rename_compute_pod(&auth, pod_id, "  Studio Pod  ")
    .unwrap();
    assert_eq!(ok.id, pod_id);
    assert_eq!(ok.name, "Studio Pod");

    // 400 / 404 / 503 surface cleanly with status preserved.
    for status in [400, 404, 503] {
        let err = AccountClient::with_transport(Arc::new(RenameFixture {
            status,
            reply_id: pod_id,
            reply_name: "Studio Pod".into(),
        }))
        .rename_compute_pod(&auth, pod_id, "Studio Pod")
        .unwrap_err();
        assert_eq!(err, ClientError::ApiWithoutCode { status });
    }

    // Mismatched id in 200 response fails contract validation.
    let mismatch = AccountClient::with_transport(Arc::new(RenameFixture {
        status: 200,
        reply_id: ReadUuid(uuid::Uuid::from_u128(99)),
        reply_name: "Studio Pod".into(),
    }))
    .rename_compute_pod(&auth, pod_id, "Studio Pod")
    .unwrap_err();
    assert_eq!(mismatch, ClientError::ContractMismatch);

    // Invalid local requests fail before hitting transport.
    assert_eq!(
        AccountClient::with_transport(Arc::new(RenameFixture {
            status: 200,
            reply_id: pod_id,
            reply_name: "Studio Pod".into(),
        }))
        .rename_compute_pod(&auth, ReadUuid(uuid::Uuid::nil()), "Studio Pod")
        .unwrap_err(),
        ClientError::InvalidRequest
    );
    assert_eq!(
        AccountClient::with_transport(Arc::new(RenameFixture {
            status: 200,
            reply_id: pod_id,
            reply_name: "Studio Pod".into(),
        }))
        .rename_compute_pod(&auth, pod_id, "   ")
        .unwrap_err(),
        ClientError::InvalidRequest
    );
}
