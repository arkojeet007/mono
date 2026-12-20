// SPDX-License-Identifier: MPL-2.0
//! HTTP handlers with a controlled engine transport and in-memory authority.
use super::*;
use axum::{
    Router,
    body::Body,
    http::Request,
    routing::{get, post},
};
use koru_ai_core::bots::{
    BotCommand, BotResponse, MetricsLiveRequest, MetricsOutcome, MetricsPageRequest, MetricsRange,
    MetricsRequest, MetricsScope, MetricsSort,
};
use koru_api_wire::{
    DomainReadiness, GatewayStatus, METRICS_STATUS_HEADER, METRICS_WORKSPACE_HEADER,
};
use serde_json::json;
use tower::ServiceExt;

const WINDOW: &str = "/v1/ai/bots";
const ENGINE: &str = "/v1/ai/bots/engine";

fn routes(gateway: Arc<Gateway>) -> Router {
    let status = crate::StatusInput {
        ready: Some(GatewayStatus {
            api_version: koru_api_wire::API_VERSION,
            capabilities: vec![koru_api_wire::BOTS_METRICS_CAPABILITY.into()],
            channel: "test".into(),
            started_at: 0,
            gateway: DomainReadiness::Ready,
            store: DomainReadiness::Ready,
            ai: DomainReadiness::Ready,
            engine_boot: None,
            assign_summary_rev: None,
            metrics_supported: None,
            metrics_rev: None,
            metrics_live_rev: None,
        }),
        bots: Some(gateway.clone()),
    };
    Router::new()
        .route("/v1/status", get(crate::status))
        .with_state(status)
        .merge(
            Router::new()
                .route(WINDOW, post(crate::ai::bot_command))
                .route(ENGINE, post(super::super::command))
                .with_state(BotInput {
                    gateway: Some(gateway),
                    client: None,
                }),
        )
}

async fn call(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn probe(workspace: WorkspaceId) -> Request<Body> {
    Request::get("/v1/status")
        .extension(Fixture::principal())
        .header(METRICS_STATUS_HEADER, "1")
        .header(METRICS_WORKSPACE_HEADER, workspace.as_uuid().to_string())
        .body(Body::empty())
        .unwrap()
}

#[test]
fn worker_absence_alone_is_not_a_schema_warning() {
    let cache = super::super::probe::Compatibility::default();
    let absent = || Err::<(), _>(Error::EngineUnavailable);
    let diagnostic = |status_error| {
        Ok(koru_bots_engine::Diagnostic {
            schema_version: 10,
            supported_version: 10,
            status: None,
            status_error,
        })
    };
    let now = std::time::Instant::now();
    let later = now + std::time::Duration::from_secs(11);
    assert_eq!(
        cache.check_at(absent(), now, || Err(Error::StorageUnavailable)),
        absent()
    );
    assert_eq!(
        cache.check_at(absent(), now, || panic!("cooldown")),
        absent()
    );
    assert_eq!(
        cache.check_at(absent(), later, || diagnostic(Some(Error::SchemaTooNew))),
        Err(Error::SchemaTooNew)
    );
    assert_eq!(
        cache.check(absent(), || panic!("cached refusal")),
        Err(Error::SchemaTooNew)
    );
    cache.check(Ok(()), || panic!()).unwrap();
    assert_eq!(
        cache.check(absent(), || {
            cache.check(Ok(()), || panic!()).unwrap();
            diagnostic(Some(Error::SchemaTooNew))
        }),
        absent()
    );
    for error in [
        None,
        Some(Error::StorageUnavailable),
        Some(Error::SchemaTooNew),
    ] {
        cache.check(Ok(()), || panic!()).unwrap();
        let expected = if error == Some(Error::SchemaTooNew) {
            Error::SchemaTooNew
        } else {
            Error::EngineUnavailable
        };
        assert_eq!(cache.check(absent(), || diagnostic(error)), Err(expected));
        assert_eq!(
            cache.check(Err::<(), _>(Error::NotAllowed), || panic!()),
            Err(Error::NotAllowed)
        );
    }
}

#[tokio::test]
async fn opted_in_assignment_probe_distinguishes_startup_from_incompatible_work() {
    for incompatible in [false, true] {
        let mut gateway = Fixture::new().gateway;
        gateway.engine_status = Arc::new(move || {
            Err(if incompatible {
                Error::SchemaTooNew
            } else {
                Error::EngineUnavailable
            })
        });
        let app = routes(Arc::new(gateway));
        let request = Request::get("/v1/status")
            .extension(Fixture::principal())
            .header("x-koru-assignment-status", "1")
            .body(Body::empty())
            .unwrap();
        let (status, body) = call(&app, request).await;
        if incompatible {
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(body["code"], "schema_too_new");
        } else {
            assert_eq!(status, StatusCode::OK);
            assert!(body["assign_summary_rev"].is_null());
        }
    }
}

fn data(path: &str, payload: &impl serde::Serialize) -> Request<Body> {
    Request::post(path)
        .extension(Fixture::principal())
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(payload).unwrap()))
        .unwrap()
}

fn requests(workspace: WorkspaceId) -> Vec<(BotCommand, Query)> {
    let request = MetricsRequest {
        workspace,
        scope: MetricsScope::Workspace,
        range: MetricsRange::Week,
        window: 1_700_000_000_000,
        requester_id: Uuid::new_v4(),
        request_seq: 1,
    };
    let page = MetricsPageRequest {
        request: request.clone(),
        sort: MetricsSort::Tokens,
        descending: true,
        cursor: None,
        expected_snapshot: None,
    };
    let live = MetricsLiveRequest {
        workspace,
        scope: request.scope,
        visible_bots: vec![],
        requester_id: request.requester_id,
        live_seq: 1,
    };
    vec![
        (
            BotCommand::MetricsOverview(request.clone()),
            Query::MetricsOverview(request),
        ),
        (
            BotCommand::MetricsBotsPage(page.clone()),
            Query::MetricsBotsPage(page.clone()),
        ),
        (
            BotCommand::MetricsRoutinesPage(page.clone()),
            Query::MetricsRoutinesPage(page),
        ),
        (
            BotCommand::MetricsLive(live.clone()),
            Query::MetricsLive(live),
        ),
    ]
}

#[tokio::test]
async fn metrics_status_probes_once_and_distinguishes_legacy_from_outage() {
    let Fixture {
        mut gateway,
        authority,
        ..
    } = Fixture::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let boot = Uuid::new_v4();
    gateway.engine_status = Arc::new(move || {
        let n = count.fetch_add(1, Ordering::Relaxed);
        (n < 2)
            .then(|| EngineStatus {
                boot: boot.to_string(),
                assignment: 5,
                capabilities: vec![],
                metrics: (n == 0).then_some((8, 13)),
            })
            .ok_or(Error::EngineUnavailable)
    });
    let app = routes(Arc::new(gateway));
    let mut denied = probe(authority.home);
    denied
        .extensions_mut()
        .get_mut::<GatewayPrincipal>()
        .unwrap()
        .scopes
        .clear();
    assert_eq!(call(&app, denied).await.0, StatusCode::FORBIDDEN);
    for id in [
        None,
        Some("bad"),
        Some("00000000-0000-0000-0000-000000000000"),
    ] {
        let mut bad = probe(authority.home);
        bad.headers_mut().remove(METRICS_WORKSPACE_HEADER);
        if let Some(id) = id {
            bad.headers_mut()
                .insert(METRICS_WORKSPACE_HEADER, id.parse().unwrap());
        }
        assert_eq!(call(&app, bad).await.0, StatusCode::BAD_REQUEST);
    }
    let mut duplicate = probe(authority.home);
    duplicate.headers_mut().append(
        METRICS_WORKSPACE_HEADER,
        Uuid::new_v4().to_string().parse().unwrap(),
    );
    assert_eq!(call(&app, duplicate).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(authority.reads.load(Ordering::Relaxed), 0);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let mut both = probe(authority.home);
    both.headers_mut()
        .insert("x-koru-assignment-status", "1".parse().unwrap());
    let (code, first) = call(&app, both).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(first["assign_summary_rev"], 5);
    assert_eq!(first["engine_boot"], boot.to_string());
    assert_eq!(first["metrics_supported"], true);
    assert_eq!(first["metrics_rev"], 8);
    assert_eq!(first["metrics_live_rev"], 13);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    let (code, legacy) = call(&app, probe(authority.home)).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(legacy["metrics_supported"], false);
    assert!(legacy.get("assign_summary_rev").is_none());
    assert!(legacy.get("metrics_rev").is_none());
    assert!(legacy.get("metrics_live_rev").is_none());
    assert_eq!(
        call(&app, probe(authority.home)).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(calls.load(Ordering::Relaxed), 3);
}

#[tokio::test]
async fn both_metrics_routes_recheck_workspace_access_on_every_read_and_quiet_probe() {
    let Fixture {
        mut gateway,
        authority,
        ..
    } = Fixture::new();
    let home = authority.home;
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let boot = Uuid::new_v4();
    gateway.engine_status = Arc::new(move || {
        count.fetch_add(1, Ordering::Relaxed);
        Ok(EngineStatus {
            boot: boot.to_string(),
            assignment: 2,
            capabilities: vec![],
            metrics: Some((3, 8)),
        })
    });
    let data_calls = calls.clone();
    let metrics = gateway.metrics_permits.clone();
    let control = gateway.permits.clone();
    gateway.call = Arc::new(move |request| {
        assert_eq!(control.available_permits(), 8);
        assert_eq!(metrics.available_permits(), 3);
        let Command::Read { query } = request.command else {
            panic!("unexpected write")
        };
        assert_eq!(query.metrics_workspace(), Some(home));
        data_calls.fetch_add(1, Ordering::Relaxed);
        Ok(person::Reply(json!({"outcome":"superseded"})))
    });
    let app = routes(Arc::new(gateway));
    assert_eq!(call(&app, probe(home)).await.0, StatusCode::OK);
    for (window, query) in requests(home) {
        let (code, value) = call(&app, data(WINDOW, &window)).await;
        assert_eq!(code, StatusCode::OK, "{value}");
        let reply = serde_json::from_value::<BotResponse>(value).unwrap();
        assert!(matches!(
            reply,
            BotResponse::MetricsOverview(MetricsOutcome::Superseded)
                | BotResponse::MetricsBotsPage(MetricsOutcome::Superseded)
                | BotResponse::MetricsRoutinesPage(MetricsOutcome::Superseded)
                | BotResponse::MetricsLive(MetricsOutcome::Superseded)
        ));
        let (code, reply) = call(&app, data(ENGINE, &Command::Read { query })).await;
        assert_eq!(code, StatusCode::OK, "{reply}");
        assert_eq!(reply, json!({"outcome":"superseded"}));
    }
    assert_eq!(calls.load(Ordering::Relaxed), 9);
    for denied in [&authority.workspace_revoked, &authority.owner_moved] {
        denied.store(true, Ordering::Relaxed);
        assert_eq!(call(&app, probe(home)).await.0, StatusCode::FORBIDDEN);
        for (window, query) in requests(home) {
            assert_eq!(
                call(&app, data(WINDOW, &window)).await.0,
                StatusCode::FORBIDDEN
            );
            assert_eq!(
                call(&app, data(ENGINE, &Command::Read { query })).await.0,
                StatusCode::FORBIDDEN
            );
        }
        assert_eq!(calls.load(Ordering::Relaxed), 9);
        denied.store(false, Ordering::Relaxed);
    }
}

#[tokio::test]
async fn denied_scope_cannot_trigger_a_workspace_read() {
    let Fixture {
        mut gateway,
        authority,
        ..
    } = Fixture::new();
    let home = authority.home;
    let blocked = MetricsScope::Thread(koru_ai_core::ChatId::from_uuid(Uuid::new_v4()));
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    gateway.call = Arc::new(move |request| {
        observed.fetch_add(1, Ordering::Relaxed);
        let Command::Read {
            query: Query::MetricsOverview(r),
        } = request.command
        else {
            panic!("unexpected engine request");
        };
        assert_eq!(r.scope, blocked);
        Err(Error::NotAllowed)
    });
    gateway.engine_status = Arc::new(|| {
        Ok(EngineStatus {
            boot: Uuid::new_v4().to_string(),
            assignment: 0,
            capabilities: vec![],
            metrics: Some((1, 1)),
        })
    });
    let app = routes(Arc::new(gateway));
    let scoped = MetricsRequest {
        workspace: home,
        scope: blocked,
        range: MetricsRange::Week,
        window: 1_700_000_000_000,
        requester_id: Uuid::new_v4(),
        request_seq: 1,
    };
    for mut request in [
        data(WINDOW, &BotCommand::MetricsOverview(scoped.clone())),
        data(
            ENGINE,
            &Command::Read {
                query: Query::MetricsOverview(scoped.clone()),
            },
        ),
    ] {
        request
            .extensions_mut()
            .get_mut::<GatewayPrincipal>()
            .unwrap()
            .scopes
            .clear();
        assert_eq!(call(&app, request).await.0, StatusCode::FORBIDDEN);
    }
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let (status, error) = call(
        &app,
        data(WINDOW, &BotCommand::MetricsOverview(scoped.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error["code"], BotError::Forbidden.code());
    assert_eq!(
        call(
            &app,
            data(
                ENGINE,
                &Command::Read {
                    query: Query::MetricsOverview(scoped)
                }
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(call(&app, probe(home)).await.0, StatusCode::OK);
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn both_routes_reject_oversized_metrics_arrays_before_ipc() {
    use koru_ai_core::bots::{BotId, MetricsSnapshotIdentity, ResolvedTimeWindow};
    let Fixture {
        gateway, authority, ..
    } = Fixture::new();
    let home = authority.home;
    let app = routes(Arc::new(gateway));
    let mut oversized = vec![];
    for (_, query) in requests(home) {
        match query {
            Query::MetricsLive(mut live) => {
                live.visible_bots = vec![BotId::from_uuid(Uuid::new_v4()); 65];
                oversized.push((
                    BotCommand::MetricsLive(live.clone()),
                    Query::MetricsLive(live),
                ));
            }
            Query::MetricsBotsPage(mut page) => {
                page.expected_snapshot = Some(MetricsSnapshotIdentity {
                    engine_boot: Uuid::new_v4(),
                    metrics_rev: 1,
                    workspace: home,
                    scope: page.request.scope,
                    range: page.request.range,
                    window: ResolvedTimeWindow {
                        sample_ms: page.request.window,
                        edges: vec![0; 32],
                        displayed_days: 30,
                    },
                });
                oversized.push((
                    BotCommand::MetricsBotsPage(page.clone()),
                    Query::MetricsBotsPage(page),
                ));
            }
            _ => {}
        }
    }
    assert_eq!(oversized.len(), 2);
    for (window, query) in oversized {
        assert_eq!(
            call(&app, data(WINDOW, &window)).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            call(&app, data(ENGINE, &Command::Read { query })).await.0,
            StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn metrics_backlog_leaves_stop_and_room_stop_available() {
    let Fixture {
        mut gateway,
        authority,
        ..
    } = Fixture::new();
    let home = authority.home;
    let controls = gateway.permits.clone();
    let held = gateway
        .metrics_permits
        .clone()
        .try_acquire_many_owned(4)
        .unwrap();
    gateway.call = Arc::new(move |request| {
        assert_eq!(controls.available_permits(), 7);
        match request.command {
            Command::Read {
                query: Query::Thread { thread },
            } => Ok(person::Reply(json!({
                "thread": {
                    "id":thread, "title":"Room", "kind":"room", "lifecycle":"active",
                    "revision":1, "created_at_ms":0, "updated_at_ms":1,
                    "room": {"workspace_id":home.as_uuid(), "hop_count":0, "hop_limit":1, "participants":[]}
                },
                "turns":[], "waiting_messages":0, "head_sequence":0, "joined":true, "participants":[]
            }))),
            Command::Stop { .. } | Command::StopRoom { .. } => {
                Ok(person::Reply(json!({"stopped":true})))
            }
            _ => panic!("unexpected command"),
        }
    });
    let app = routes(Arc::new(gateway));
    for command in [
        Command::Stop {
            id: Uuid::new_v4(),
            turn: koru_bots_engine::messages::Turn {
                id: Uuid::new_v4(),
                generation: 1,
                worker: Uuid::new_v4(),
                session: Uuid::new_v4(),
            },
        },
        Command::StopRoom {
            id: Uuid::new_v4(),
            thread: Uuid::new_v4(),
            target: Uuid::new_v4(),
        },
    ] {
        let (code, reply) = call(&app, data(ENGINE, &command)).await;
        assert_eq!(code, StatusCode::OK, "{reply}");
        assert_eq!(reply["stopped"], true);
    }
    drop(held);
}
