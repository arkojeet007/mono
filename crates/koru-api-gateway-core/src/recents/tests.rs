// SPDX-License-Identifier: MPL-2.0

//! The recent list over a real router, a real Store worker and a real
//! `recents.db` in memory.

use super::*;

use std::time::Instant;

use axum::body::Body;
use axum::http::{Request, header};
use koru_api_wire::{FederatedSearchRequest, FederatedSearchResponse};
use koru_core::node::Node;
use koru_core::schema::Parent;
use koru_core::system::SystemDoc;
use koru_store_core::model::Timestamp;
use tower::ServiceExt as _;

fn opened(kind: RecentKind, profile: ProfileId, target: &str) -> RecordRecent {
    RecordRecent {
        kind,
        profile_id: profile,
        workspace_id: None,
        target_id: target.into(),
        sub_id: None,
    }
}

fn targets(store: &RecentsStore, profile: ProfileId) -> Vec<String> {
    store
        .read(profile)
        .unwrap()
        .rows
        .into_iter()
        .map(|row| row.item.target_id)
        .collect()
}

// ---- the rows -------------------------------------------------------------

/// Opening a thing again moves it, for every kind: with a workspace and
/// without one, which SQLite's own idea of NULL would keep as two rows.
#[test]
fn opening_something_again_moves_it_to_the_top_for_every_kind() {
    let profile = ProfileId::new();
    for workspace_id in [None, Some(WorkspaceId::new())] {
        let store = RecentsStore::in_memory();
        for kind in RecentKind::ALL {
            let item = RecordRecent {
                workspace_id,
                ..opened(kind, profile, "same")
            };
            store.record(&item, 10).unwrap();
            store.record(&item, 20).unwrap();
        }
        let rows = store.read(profile).unwrap().rows;
        assert_eq!(rows.len(), RecentKind::ALL.len());
        assert!(rows.iter().all(|row| row.item.opened_at_ms == 20));

        store
            .record(
                &RecordRecent {
                    workspace_id,
                    ..opened(RecentKind::Document, profile, "same")
                },
                30,
            )
            .unwrap();
        let rows = store.read(profile).unwrap().rows;
        assert_eq!(rows.len(), RecentKind::ALL.len());
        assert_eq!(rows[0].item.kind, RecentKind::Document);
    }
}

#[test]
fn one_shell_in_two_folders_is_two_rows() {
    let (store, profile) = (RecentsStore::in_memory(), ProfileId::new());
    for folder in ["C:/one", "C:/two", "C:/one"] {
        let shell = RecordRecent {
            sub_id: Some(folder.into()),
            ..opened(RecentKind::Shell, profile, "pwsh")
        };
        store.record(&shell, 1).unwrap();
    }
    let folders: Vec<_> = store
        .read(profile)
        .unwrap()
        .rows
        .into_iter()
        .filter_map(|row| row.item.sub_id)
        .collect();
    assert_eq!(folders, ["C:/one", "C:/two"]);
}

/// The order is the order things were opened in, whatever the clock said.
#[test]
fn a_clock_set_back_does_not_bury_what_was_just_opened() {
    let (store, profile) = (RecentsStore::in_memory(), ProfileId::new());
    store
        .record(&opened(RecentKind::Chat, profile, "first"), 5_000)
        .unwrap();
    store
        .record(&opened(RecentKind::Chat, profile, "second"), 10)
        .unwrap();
    assert_eq!(targets(&store, profile), ["second", "first"]);
}

#[test]
fn only_the_newest_rows_are_kept() {
    let (store, profile) = (RecentsStore::in_memory(), ProfileId::new());
    for n in 0..storage::MAX_ROWS + 5 {
        store
            .record(
                &opened(RecentKind::Settings, profile, &n.to_string()),
                n as i64,
            )
            .unwrap();
    }
    let kept = targets(&store, profile);
    assert_eq!(kept.len(), storage::MAX_ROWS);
    assert_eq!(kept[0], (storage::MAX_ROWS + 4).to_string());
    assert_eq!(kept.last().unwrap(), "5");
}

/// The token is compared for difference, so two clears in one millisecond, or
/// one after the clock went back, must still differ.
#[test]
fn every_clear_answers_a_new_token() {
    let (store, profile) = (RecentsStore::in_memory(), ProfileId::new());
    assert_eq!(store.read(profile).unwrap().cleared_at_ms, None);
    let tokens = [1_000, 1_000, 5].map(|now| store.clear(profile, now).unwrap());
    assert_eq!(tokens, [1_000, 1_001, 1_002]);
    assert_eq!(store.read(profile).unwrap().cleared_at_ms, Some(1_002));
}

/// A prune names the opening it read. Reopening the thing meanwhile is a new
/// one, and stays.
#[test]
fn a_prune_does_not_remove_what_was_reopened_meanwhile() {
    let (store, profile) = (RecentsStore::in_memory(), ProfileId::new());
    let chat = opened(RecentKind::Chat, profile, "chat");
    store.record(&chat, 1).unwrap();
    store
        .record(&opened(RecentKind::Chat, profile, "other"), 2)
        .unwrap();
    let stale = store.read(profile).unwrap().rows[1].row;
    store.record(&chat, 3).unwrap();
    store.prune(&[stale]).unwrap();
    assert_eq!(targets(&store, profile), ["chat", "other"]);
}

/// On disk: it comes back after a restart, it stores no tenth kind, and a
/// database a newer build wrote is left alone.
#[test]
fn the_file_survives_a_restart_and_refuses_what_it_does_not_know() {
    let directory = tempfile::tempdir().unwrap();
    let local = directory.path().join("local");
    let profile = ProfileId::new();
    RecentsStore::open(&local)
        .unwrap()
        .record(&opened(RecentKind::Settings, profile, "general"), 1)
        .unwrap();
    assert_eq!(
        targets(&RecentsStore::open(&local).unwrap(), profile),
        ["general"]
    );

    let raw = rusqlite::Connection::open(local.join(storage::DATABASE_FILE)).unwrap();
    let tenth = raw.execute(
        "INSERT INTO recent_items (kind, profile_id, target_id, opened_at_ms)
         VALUES ('mini_app', 'p', 't', 1)",
        [],
    );
    assert!(tenth.is_err(), "the nine kinds are the schema's own rule");
    raw.execute_batch("PRAGMA user_version = 2;").unwrap();
    drop(raw);
    assert!(RecentsStore::open(&local).is_err());
}

// ---- the names ------------------------------------------------------------

#[tokio::test]
async fn an_owner_that_is_late_costs_its_rows_their_names_and_nothing_else() {
    let profile = ProfileId::new();
    let rows: Vec<Row> = [RecentKind::Chat, RecentKind::Document]
        .into_iter()
        .enumerate()
        .map(|(at, kind)| Row {
            row: at as i64,
            item: RecentItem {
                kind,
                profile_id: profile,
                workspace_id: None,
                target_id: "t".into(),
                sub_id: None,
                opened_at_ms: 1,
                title: None,
            },
        })
        .collect();
    let started = Instant::now();
    let (late, prompt) = tokio::join!(
        within(async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Answers::from([(0, Found::Gone)])
        }),
        within(async { Answers::from([(1, Found::Named("Plan".into()))]) }),
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    let (items, gone) = named(rows, &[late, prompt]);
    assert_eq!(items.len(), 2, "a late owner's rows stay in the list");
    assert_eq!(items[0].title, None);
    assert_eq!(items[1].title.as_deref(), Some("Plan"));
    assert!(gone.is_empty(), "silence is not an answer");
}

// ---- the routes -----------------------------------------------------------

struct Fixture {
    _root: tempfile::TempDir,
    state: Arc<GatewayState>,
    token: String,
    ada: ProfileId,
    grace: ProfileId,
    workspace: WorkspaceId,
}

async fn call(
    state: &Arc<GatewayState>,
    token: &str,
    method: &str,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = crate::router(Arc::clone(state))
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

fn store<R: Send + 'static>(
    state: &Arc<GatewayState>,
    job: impl FnOnce(&mut koru_store_server::WorkerStore) -> R + Send + 'static,
) -> R {
    state.store.client().with_store(job).unwrap()
}

fn at(millis: i64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn worker(root: &std::path::Path) -> koru_store_server::WorkerHandle {
    koru_store_server::StoreWorker::new(koru_store_server::WorkerConfig::embedded(
        root.to_path_buf(),
        "internal-debug",
    ))
    .spawn()
    .unwrap()
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let ai = koru_ai_server::AiWorker::new(koru_ai_server::WorkerConfig::deterministic_mock(
        root.path().join("ai"),
        "internal-debug",
    ))
    .spawn()
    .unwrap();
    let state = GatewayState::with_ai("internal-debug".into(), worker(root.path()), ai);
    assert!(state.set_recents(RecentsStore::in_memory()));
    let (token, _) = state.sessions.mint("test", &[], crate::now_millis());
    let (ada, grace, workspace) = store(&state, |store| {
        let locale = || koru_store_core::text::Locale::parse("en").unwrap();
        let ada = store
            .create_profile("Ada", None, None, locale(), at(1))
            .unwrap()
            .id;
        let grace = store
            .create_profile("Grace", None, None, locale(), at(1))
            .unwrap()
            .id;
        let workspace = store.create_workspace(ada, "Notes", at(2)).unwrap().id;
        (ada, grace, workspace)
    });
    Fixture {
        _root: root,
        state,
        token,
        ada,
        grace,
        workspace,
    }
}

impl Fixture {
    async fn open(&self, item: &RecordRecent) {
        let (status, answer) = call(
            &self.state,
            &self.token,
            "POST",
            "/v1/recents",
            serde_json::to_value(item).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    async fn search(&self, request: &FederatedSearchRequest) -> FederatedSearchResponse {
        let (status, answer) = call(
            &self.state,
            &self.token,
            "POST",
            "/v1/search",
            serde_json::to_value(request).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        serde_json::from_value(answer).unwrap()
    }

    async fn recents(&self, profile: ProfileId) -> (Vec<RecentItem>, Option<i64>) {
        let answer = self
            .search(&FederatedSearchRequest {
                profile: Some(profile),
                include_recents: true,
                ..FederatedSearchRequest::default()
            })
            .await;
        (answer.recents.unwrap(), answer.recents_cleared_at_ms)
    }

    /// Ada's list, read again until `ready`: the read model and the first open
    /// of a cold workspace both trail, and the list says so by leaving names
    /// out.
    async fn settled(&self, what: &str, ready: impl Fn(&[RecentItem]) -> bool) -> Vec<RecentItem> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let (items, _) = self.recents(self.ada).await;
            if ready(&items) {
                return items;
            }
            assert!(
                Instant::now() < deadline,
                "never settled: {what}: {items:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn item(&self, kind: RecentKind, target: String) -> RecordRecent {
        RecordRecent {
            workspace_id: Some(self.workspace),
            ..opened(kind, self.ada, &target)
        }
    }

    fn import(&self, title: &'static str, kind: &'static str, snapshot: Vec<u8>) -> DocumentId {
        let workspace = self.workspace;
        store(&self.state, move |store| {
            store
                .import_document(workspace, title, kind, None, snapshot, at(3))
                .unwrap()
                .0
        })
    }

    async fn chat(&self, title: &str) -> koru_ai_core::ChatId {
        let id = koru_ai_core::ChatId::new();
        let (status, answer) = call(
            &self.state,
            &self.token,
            "POST",
            "/v1/ai/chats",
            serde_json::json!({
                "chat_id": id,
                "title": title,
                "profile_id": self.ada,
                "model": {
                    "provider": "mock",
                    "requested_model": "deterministic-v1",
                    "default_reasoning": "default",
                },
            }),
        )
        .await;
        assert!(status.is_success(), "{answer}");
        id
    }
}

/// A document of `workspace`, which its bytes name: the read model places a
/// task by that.
fn blank(workspace: WorkspaceId) -> (WorkspaceDoc, NodeId) {
    let workspace = koru_core::WorkspaceId::from_uuid(workspace.as_uuid());
    let mut doc = WorkspaceDoc::create(workspace, "Notes").unwrap();
    let root = doc
        .insert(Parent::Root, Node::document("Tasks").unwrap())
        .unwrap();
    (doc, root)
}

/// Everything the gateway can ask about comes back with its name, in the order
/// it was opened; what only the host can name comes back without one; and what
/// is deleted afterwards leaves the list and the database.
#[tokio::test(flavor = "multi_thread")]
async fn each_owner_names_its_own_and_what_is_gone_leaves_the_list() {
    let fixture = fixture();
    let page = fixture.import(
        "Plan",
        "page",
        blank(fixture.workspace).0.export_snapshot().unwrap(),
    );
    let canvas = fixture.import(
        "Sketch",
        "canvas",
        blank(fixture.workspace).0.export_snapshot().unwrap(),
    );
    let (mut doc, root) = blank(fixture.workspace);
    let task = doc
        .insert(Parent::Node(root), Node::paragraph("Call Ana").unwrap())
        .unwrap();
    koru_core::tasks::ensure_task(&mut doc, task, koru_core::attributes::TaskReason::TasksView)
        .unwrap();
    let tasks = fixture.import("Tasks", "task-list", doc.export_snapshot().unwrap());
    let mut system = SystemDoc::create().unwrap();
    let list = system
        .create_list_under(None, "Errands", Some("teal"), 1)
        .unwrap()
        .id();
    fixture.import("System", "koru-system", system.export_snapshot().unwrap());
    let chat = fixture.chat("Trip ideas").await;

    let item = |kind, target| fixture.item(kind, target);
    fixture
        .open(&opened(RecentKind::Settings, fixture.ada, "general"))
        .await;
    for kind in [RecentKind::Shell, RecentKind::AgentTerminal] {
        fixture
            .open(&RecordRecent {
                sub_id: Some("C:/work".into()),
                ..item(kind, "pwsh".into())
            })
            .await;
    }
    fixture
        .open(&item(RecentKind::TaskList, "inbox".into()))
        .await;
    fixture
        .open(&opened(RecentKind::Chat, fixture.ada, &chat.to_storage()))
        .await;
    fixture
        .open(&item(RecentKind::TaskList, list.to_storage()))
        .await;
    fixture
        .open(&RecordRecent {
            sub_id: Some(task.to_storage()),
            ..item(RecentKind::Task, tasks.to_storage())
        })
        .await;
    fixture
        .open(&item(RecentKind::Canvas, canvas.to_storage()))
        .await;
    fixture
        .open(&item(RecentKind::Document, page.to_storage()))
        .await;

    let expected = [
        (RecentKind::Document, Some("Plan")),
        (RecentKind::Canvas, Some("Sketch")),
        (RecentKind::Task, Some("Call Ana")),
        (RecentKind::TaskList, Some("Errands")),
        (RecentKind::Chat, Some("Trip ideas")),
        (RecentKind::TaskList, None),
        (RecentKind::AgentTerminal, None),
        (RecentKind::Shell, None),
        (RecentKind::Settings, None),
    ];
    fixture
        .settled("every owner's names", |items| {
            items
                .iter()
                .map(|item| (item.kind, item.title.as_deref()))
                .eq(expected)
        })
        .await;

    // A page goes to the Trash and a chat is deleted; a list and a task that
    // do not exist stand in for deleted ones.
    let workspace = fixture.workspace;
    store(&fixture.state, move |store| {
        store
            .trash_document_entry(workspace, page, at(9), None)
            .unwrap();
    });
    let (status, _) = call(
        &fixture.state,
        &fixture.token,
        "DELETE",
        &format!("/v1/ai/chats/{}", chat.to_storage()),
        serde_json::json!({}),
    )
    .await;
    assert!(status.is_success());
    fixture
        .open(&item(RecentKind::TaskList, ListId::new().to_storage()))
        .await;
    fixture
        .open(&RecordRecent {
            sub_id: Some(NodeId::new().to_storage()),
            ..item(RecentKind::Task, tasks.to_storage())
        })
        .await;
    let left = fixture
        .settled("the deleted ones to leave", |items| items.len() == 7)
        .await;
    assert!(left.iter().all(|item| {
        item.target_id != page.to_storage() && item.target_id != chat.to_storage()
    }));
    let held = fixture
        .state
        .recents
        .get()
        .unwrap()
        .read(fixture.ada)
        .unwrap();
    assert_eq!(held.rows.len(), 7, "and they were pruned, not only hidden");

    // A workspace that is not the profile's takes its rows with it.
    let grace = fixture.grace;
    fixture
        .open(&RecordRecent {
            profile_id: grace,
            ..item(RecentKind::Canvas, canvas.to_storage())
        })
        .await;
    let deadline = Instant::now() + Duration::from_secs(30);
    while !fixture.recents(grace).await.0.is_empty() {
        assert!(Instant::now() < deadline, "Ada's workspace is not Grace's");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// **The lists route answers the rail**: depth first, each child under the
/// list it is drawn in, and numbered in that order.
#[tokio::test(flavor = "multi_thread")]
async fn a_workspaces_lists_come_back_in_rail_order() {
    let fixture = fixture();
    let mut system = SystemDoc::create().unwrap();
    let home = system
        .create_list_under(None, "Home", Some("teal"), 1)
        .unwrap()
        .id();
    let garden = system
        .create_list_under(Some(home), "Garden", None, 2)
        .unwrap()
        .id();
    system.create_list_under(None, "Work", None, 3).unwrap();
    fixture.import("System", "koru-system", system.export_snapshot().unwrap());

    let uri = format!(
        "/v1/workspaces/{}/task-lists",
        fixture.workspace.to_storage()
    );
    // Asked once: a list made a moment ago is in the answer.
    let (status, answer) = call(
        &fixture.state,
        &fixture.token,
        "GET",
        &uri,
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let lists: Vec<TaskListSummary> = serde_json::from_value(answer).unwrap();
    let shape: Vec<_> = lists
        .iter()
        .map(|list| (list.name.as_str(), list.parent_id.clone(), list.order))
        .collect();
    // A new list goes first among its siblings.
    assert_eq!(
        shape,
        [
            ("Work", None, 0),
            ("Home", None, 1),
            ("Garden", Some(home.to_storage()), 2),
        ]
    );
    assert_eq!(lists[1].color.as_deref(), Some("teal"));
    assert_eq!(lists[2].id, garden.to_storage());
}

/// **Clear is a profile's, over every one of its workspaces**, and nobody
/// else's.
#[tokio::test(flavor = "multi_thread")]
async fn clearing_one_profile_leaves_the_other_alone() {
    let fixture = fixture();
    let ada = fixture.ada;
    let second = store(&fixture.state, move |store| {
        store.create_workspace(ada, "Home", at(4)).unwrap().id
    });
    for workspace in [fixture.workspace, second] {
        fixture
            .open(&RecordRecent {
                workspace_id: Some(workspace),
                ..opened(RecentKind::Shell, ada, "pwsh")
            })
            .await;
    }
    for page in ["general", "ai"] {
        fixture
            .open(&opened(RecentKind::Settings, fixture.grace, page))
            .await;
    }
    assert_eq!(fixture.recents(ada).await.0.len(), 2);

    let (status, cleared) = call(
        &fixture.state,
        &fixture.token,
        "DELETE",
        "/v1/recents",
        serde_json::json!({ "profile_id": ada }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    let token = cleared["cleared_at_ms"].as_i64().unwrap();
    assert_eq!(fixture.recents(ada).await, (Vec::new(), Some(token)));
    let (grace, untouched) = fixture.recents(fixture.grace).await;
    assert_eq!(grace.len(), 2);
    assert_eq!(untouched, None);
}

/// The search's own workspaces scope the list. What belongs to the profile is
/// in every scope.
#[tokio::test(flavor = "multi_thread")]
async fn the_list_follows_the_searchs_workspaces() {
    let fixture = fixture();
    fixture
        .open(&fixture.item(RecentKind::Shell, "pwsh".into()))
        .await;
    fixture
        .open(&opened(RecentKind::Settings, fixture.ada, "general"))
        .await;
    let answer = fixture
        .search(&FederatedSearchRequest {
            query: SearchQuery {
                workspaces: vec![WorkspaceId::new()],
                ..SearchQuery::default()
            },
            profile: Some(fixture.ada),
            include_recents: true,
            ..FederatedSearchRequest::default()
        })
        .await;
    let kinds: Vec<_> = answer
        .recents
        .unwrap()
        .into_iter()
        .map(|item| item.kind)
        .collect();
    assert_eq!(kinds, [RecentKind::Settings]);
}

#[tokio::test(flavor = "multi_thread")]
async fn changing_the_list_needs_the_edit_scope() {
    let fixture = fixture();
    let (reader, _) = fixture.state.sessions.mint(
        "reader",
        &["store.read_documents".into()],
        crate::now_millis(),
    );
    let item = serde_json::to_value(opened(RecentKind::Settings, fixture.ada, "ai")).unwrap();
    for (method, body) in [
        ("POST", item),
        ("DELETE", serde_json::json!({ "profile_id": fixture.ada })),
    ] {
        let (status, answer) = call(&fixture.state, &reader, method, "/v1/recents", body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method}: {answer}");
    }
}

/// What cannot name anything is refused on the way in.
#[tokio::test(flavor = "multi_thread")]
async fn an_item_that_names_nothing_is_refused() {
    let fixture = fixture();
    let document = DocumentId::new().to_storage();
    let mut bodies: Vec<serde_json::Value> = [
        fixture.item(RecentKind::Document, "not-an-id".into()),
        opened(RecentKind::Document, fixture.ada, &document),
        fixture.item(RecentKind::Task, document),
        opened(RecentKind::Chat, fixture.ada, "not-an-id"),
        opened(RecentKind::Bot, fixture.ada, "not-an-id"),
        opened(RecentKind::Settings, fixture.ada, ""),
        opened(RecentKind::Settings, fixture.ada, &"x".repeat(MAX_TEXT + 1)),
        opened(RecentKind::Shell, fixture.ada, "pw\nsh"),
    ]
    .iter()
    .map(|item| serde_json::to_value(item).unwrap())
    .collect();
    bodies.push(serde_json::json!({
        "kind": "mini_app", "profile_id": fixture.ada, "target_id": "x",
    }));
    for body in bodies {
        let (status, answer) = call(
            &fixture.state,
            &fixture.token,
            "POST",
            "/v1/recents",
            body.clone(),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
    }
    assert!(fixture.recents(fixture.ada).await.0.is_empty());
}

/// **A client that never heard of the list sees exactly what it saw before**,
/// and one that did not ask sends nothing an older gateway would refuse.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_that_does_not_ask_is_unchanged() {
    let fixture = fixture();
    let plain = serde_json::to_value(FederatedSearchRequest::default()).unwrap();
    assert!(plain.get("include_recents").is_none());
    let (_, answer) = call(&fixture.state, &fixture.token, "POST", "/v1/search", plain).await;
    assert!(answer.get("recents").is_none());
    assert!(answer.get("recents_cleared_at_ms").is_none());

    let (status, answer) = call(
        &fixture.state,
        &fixture.token,
        "POST",
        "/v1/search",
        serde_json::to_value(FederatedSearchRequest {
            include_recents: true,
            ..FederatedSearchRequest::default()
        })
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        answer["message"].as_str().unwrap().contains("profile"),
        "whose list? {answer}"
    );
}

/// A device whose `recents.db` did not open still searches.
#[tokio::test(flavor = "multi_thread")]
async fn without_the_database_the_routes_say_so_and_search_still_answers() {
    let root = tempfile::tempdir().unwrap();
    let state = GatewayState::new("internal-debug".into(), worker(root.path()));
    let (token, _) = state.sessions.mint("test", &[], crate::now_millis());
    let profile = ProfileId::new();
    let item = serde_json::to_value(opened(RecentKind::Settings, profile, "ai")).unwrap();
    let (status, _) = call(&state, &token, "POST", "/v1/recents", item).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let (status, answer) = call(
        &state,
        &token,
        "POST",
        "/v1/search",
        serde_json::to_value(FederatedSearchRequest {
            profile: Some(profile),
            include_recents: true,
            ..FederatedSearchRequest::default()
        })
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(answer.get("recents").is_none());
}
