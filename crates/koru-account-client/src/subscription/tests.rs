// SPDX-License-Identifier: MPL-2.0

use super::*;
use serde_json::json;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
struct Script {
    pages: Mutex<std::collections::VecDeque<serde_json::Value>>,
    requests: Mutex<Vec<HttpRequest>>,
    cancel: Arc<AtomicBool>,
    cancel_on_read: bool,
}
impl Transport for Script {
    fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        self.requests.lock().unwrap().push(request);
        if self.cancel_on_read {
            self.cancel.store(true, Ordering::SeqCst);
        }
        let page = self
            .pages
            .lock()
            .unwrap()
            .pop_front()
            .ok_or(TransportError::Unavailable)?;
        Ok(HttpResponse {
            document_removal: false,
            status: 200,
            body: serde_json::to_vec(&page).unwrap(),
        })
    }
}
fn script(pages: Vec<serde_json::Value>) -> Arc<Script> {
    Arc::new(Script {
        pages: Mutex::new(pages.into()),
        requests: Mutex::new(vec![]),
        cancel: Arc::new(AtomicBool::new(false)),
        cancel_on_read: false,
    })
}
fn run(transport: Arc<Script>) -> Result<bool, ClientError> {
    let cancel = transport.cancel.clone();
    AccountClient::with_transport(transport).has_cloud_subscription(
        &AccountAuthorization::Bearer(&AccessToken("secret-only-in-header".into())),
        &|| cancel.load(Ordering::SeqCst),
    )
}
#[test]
fn history_must_finish_before_absence_and_any_nonterminal_purchase_goes_to_management() {
    for status in [
        "active",
        "incomplete",
        "trialing",
        "past_due",
        "unpaid",
        "paused",
    ] {
        let transport = script(vec![
            json!({"subscriptions":[{"status":"canceled"}],"next_cursor":"next_page"}),
            json!({"subscriptions":[{"status":status}],"next_cursor":"not_needed"}),
        ]);
        assert!(run(transport.clone()).unwrap());
        let requests = transport.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[1].path_and_query,
            "/v1/account/subscription?limit=25&cursor=next_page"
        );
        assert!(
            requests
                .iter()
                .all(|r| !r.path_and_query.contains("secret"))
        );
        assert!(requests.iter().all(|r| {
            r.headers
                .iter()
                .any(|(k, v)| k == "authorization" && v == "Bearer secret-only-in-header")
        }));
    }
    assert!(
        !run(script(vec![
            json!({"subscriptions":[],"next_cursor":"next"}),
            json!({"subscriptions":[{"status":"incomplete_expired"}],"next_cursor":null})
        ]))
        .unwrap()
    );
}
#[test]
fn errors_missing_cursor_unknown_status_and_nonprogress_never_mean_unsubscribed() {
    for pages in [
        vec![json!({"subscriptions":[]})],
        vec![json!({"subscriptions":[{"status":"future_state"}],"next_cursor":null})],
        vec![json!({"subscriptions":[],"next_cursor":"https://other.example"})],
        vec![
            json!({"subscriptions":[],"next_cursor":"again"}),
            json!({"subscriptions":[],"next_cursor":"again"}),
        ],
        vec![json!({"subscriptions":[],"next_cursor":"unavailable"})],
        (0..32)
            .map(|n| json!({"subscriptions":[],"next_cursor":format!("page_{n}")}))
            .collect(),
    ] {
        assert!(run(script(pages)).is_err());
    }
}
#[test]
fn cancellation_during_the_final_http_response_discards_the_decision() {
    let transport = Arc::new(Script {
        pages: Mutex::new(vec![json!({"subscriptions":[],"next_cursor":null})].into()),
        requests: Mutex::new(vec![]),
        cancel: Arc::new(AtomicBool::new(false)),
        cancel_on_read: true,
    });
    assert!(run(transport).is_err());
}

#[test]
fn checkout_handoff_sends_ab_codes_and_falls_back_on_legacy_400() {
    struct HandoffTransport {
        responses: Mutex<std::collections::VecDeque<HttpResponse>>,
        bodies: Mutex<Vec<serde_json::Value>>,
    }
    impl Transport for HandoffTransport {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            self.bodies
                .lock()
                .unwrap()
                .push(serde_json::from_slice(&request.body).unwrap());
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .ok_or(TransportError::Unavailable)
        }
    }
    let transport = Arc::new(HandoffTransport {
        responses: Mutex::new(
            vec![
                HttpResponse {
                    document_removal: false,
                    status: 400,
                    body: serde_json::to_vec(&json!({"error":{"code":"invalid_request"}})).unwrap(),
                },
                HttpResponse {
                    document_removal: false,
                    status: 200,
                    body: serde_json::to_vec(&json!({
                        "checkout_url": "https://www.koru.do/en/subscribe?handoff=tok"
                    }))
                    .unwrap(),
                },
            ]
            .into(),
        ),
        bodies: Mutex::new(vec![]),
    });
    let client = AccountClient::with_transport(transport.clone());
    let url = client
        .create_checkout_handoff(
            &AccountAuthorization::Bearer(&AccessToken("secret".into())),
            "y1",
            None,
            "en",
            43210,
            "state-1",
            CheckoutHandoffAb {
                code: Some("sync"),
                header: Some("purpose"),
                billing: Some("yearly"),
            },
        )
        .unwrap();
    assert_eq!(url, "https://www.koru.do/en/subscribe?handoff=tok");
    let bodies = transport.bodies.lock().unwrap();
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0]["code"], "sync");
    assert_eq!(bodies[0]["header"], "purpose");
    assert_eq!(bodies[0]["billing"], "yearly");
    assert!(bodies[1].get("code").is_none());
    assert!(bodies[1].get("header").is_none());
    assert!(bodies[1].get("billing").is_none());
}

#[test]
fn checkout_handoff_route_is_admitted_by_transport_path_guard() {
    assert!(crate::is_allowed_api_path(
        "/v1/billing/stripe/checkout-handoff"
    ));
    assert!(crate::is_allowed_api_path("/v2/account/cloud-plan"));
    assert!(!crate::is_allowed_api_path(
        "/v1/billing/stripe/checkout-handoff#frag"
    ));
    assert!(!crate::is_allowed_api_path("/v1/other"));
    for route in koru_account_wire::ROUTES {
        assert!(
            crate::is_allowed_api_path(route.path),
            "catalog route {:?} ({}) must pass transport path guard",
            route.id,
            route.path
        );
    }
}

#[test]
fn cloud_access_is_independent_of_a_purchase_to_manage_and_reports_kind() {
    for (subscriptions, access, current, kind) in [
        (
            json!([]),
            true,
            false,
            Some(SubscriptionKind::Complimentary),
        ),
        (json!([]), false, false, None),
        (
            json!([{"status":"past_due"}]),
            false,
            true,
            Some(SubscriptionKind::PastDue),
        ),
        (
            json!([{"status":"trialing"}]),
            true,
            true,
            Some(SubscriptionKind::Trialing),
        ),
        (
            json!([{"status":"trialing"},{"status":"active"}]),
            true,
            true,
            Some(SubscriptionKind::Active),
        ),
        (json!([{"status":"canceled"}]), false, false, None),
    ] {
        let client = AccountClient::with_transport(script(vec![json!({
            "subscriptions": subscriptions, "next_cursor": null, "cloud_access": access
        })]));
        assert_eq!(
            client
                .cloud_subscription_status(
                    &AccountAuthorization::Bearer(&AccessToken("memory-only".into())),
                    &|| false
                )
                .unwrap(),
            CloudSubscriptionStatus {
                current,
                cloud_access: access,
                kind,
            }
        );
    }
}
