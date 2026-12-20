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
            assert_eq!(request.path_and_query, "/v1/account/compute/pods");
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
    assert!(matches!(
        client.bot_pods(&auth, Some(id)),
        Err(ClientError::ContractMismatch)
    ));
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
