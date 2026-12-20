// SPDX-License-Identifier: MPL-2.0

//! What this device opened lately: recording it, clearing it, and answering
//! it by name beside a search.
//!
//! The list holds ids. A name is asked for on each read, from whoever owns it
//! and for a bounded time, so a slow owner costs its own rows their names and
//! nobody else anything. Only what the gateway can ask about is named here: a
//! settings page, a shell and an agent terminal are named by the host.

mod storage;

use std::collections::{HashMap, hash_map::Entry};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use koru_api_wire::recents::{
    ClearRecents, ClearedRecents, RecentItem, RecentKind, RecordRecent, RecordedRecent,
};
use koru_core::NodeId;
use koru_core::ids::ListId;
use koru_core::schema::WorkspaceDoc;
use koru_store_core::ids::{DocumentId, ProfileId, WorkspaceId};
use koru_store_wire::search::SearchQuery;
use koru_store_wire::tasks::{TaskListSummary, TaskQuery, TaskQueryResponse, TaskRef};

pub use storage::RecentsStore;
use storage::Row;

use crate::settings::SettingsRoute;
use crate::{GatewayPrincipal, GatewayState, failure};

const READ_SCOPE: &str = "store.read_documents";
const EDIT_SCOPE: &str = "store.edit_documents";

/// How long one owner is waited for before its rows go out unnamed. The list
/// is drawn when a tab opens, so it is worth more now than complete.
const TITLE_DEADLINE: Duration = Duration::from_millis(150);

/// The most openings one answer carries. Also within what one tasks query may
/// name ([`koru_store_wire::tasks::MAX_ONLY`]).
const MAX_ANSWER: usize = koru_store_wire::tasks::MAX_ONLY;

/// The longest target or folder recorded. Every id is far shorter.
const MAX_TEXT: usize = 4096;

pub const ROUTES: &[SettingsRoute] = &[
    SettingsRoute {
        operation_id: "recents_record",
        method: "POST",
        path: "/v1/recents",
        scope: EDIT_SCOPE,
        summary: "Put something the person just opened at the top of this device's recent list",
        returns: "when it was recorded. Opening the same thing again moves it to the top. \
                  Read the list through `POST /v1/search` with `include_recents`",
    },
    SettingsRoute {
        operation_id: "recents_clear",
        method: "DELETE",
        path: "/v1/recents",
        scope: EDIT_SCOPE,
        summary: "Forget everything one profile opened on this device",
        returns: "the profile's new clear token. Covers every workspace of that profile; \
                  another profile's list and token are untouched",
    },
];

pub(crate) fn router() -> Router<Arc<GatewayState>> {
    Router::new()
        .route("/v1/recents", post(record).delete(clear))
        .layer(DefaultBodyLimit::max(16 * 1024))
}

fn refuse(message: &str) -> Response {
    failure(StatusCode::BAD_REQUEST, "invalid_request", message)
}

fn unavailable() -> Response {
    failure(
        StatusCode::SERVICE_UNAVAILABLE,
        "capability_unavailable",
        "The recent list is unavailable on this device.",
    )
}

fn holds(principal: &GatewayPrincipal, scope: &str) -> bool {
    principal.scopes.iter().any(|held| held == scope)
}

fn editable(
    state: &GatewayState,
    principal: &GatewayPrincipal,
) -> Result<Arc<RecentsStore>, Response> {
    if !holds(principal, EDIT_SCOPE) {
        return Err(failure(
            StatusCode::FORBIDDEN,
            "permission_denied",
            "Changing the recent list needs store.edit_documents.",
        ));
    }
    state.recents.get().cloned().ok_or_else(unavailable)
}

/// What an opening must name for its kind, or why it does not. Checked on the
/// way in, so a read never has to send an owner an id that cannot parse.
fn invalid(opened: &RecordRecent) -> Option<&'static str> {
    let text = |value: &str| {
        !value.is_empty() && value.len() <= MAX_TEXT && !value.chars().any(char::is_control)
    };
    if !text(&opened.target_id) || opened.sub_id.as_deref().is_some_and(|sub| !text(sub)) {
        return Some("A recent item's target or folder is empty, too long or unprintable.");
    }
    let target = opened.target_id.as_str();
    let named = match opened.kind {
        RecentKind::Document | RecentKind::Canvas => DocumentId::parse(target).is_some(),
        RecentKind::Task => {
            DocumentId::parse(target).is_some()
                && opened.sub_id.as_deref().and_then(NodeId::parse).is_some()
        }
        RecentKind::Chat => koru_ai_core::ChatId::parse(target).is_some(),
        RecentKind::Bot => uuid::Uuid::parse_str(target).is_ok(),
        RecentKind::TaskList
        | RecentKind::Shell
        | RecentKind::AgentTerminal
        | RecentKind::Settings => true,
    };
    if !named {
        return Some("A recent item's target is not an id of its kind.");
    }
    let needs_workspace = matches!(
        opened.kind,
        RecentKind::Document | RecentKind::Canvas | RecentKind::TaskList | RecentKind::Task
    );
    (needs_workspace && opened.workspace_id.is_none())
        .then_some("This kind of recent item needs its workspace.")
}

async fn record(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    body: Result<Json<RecordRecent>, JsonRejection>,
) -> Response {
    let store = match editable(&state, &principal) {
        Ok(store) => store,
        Err(refused) => return refused,
    };
    let Ok(Json(opened)) = body else {
        return refuse("The recent item is invalid.");
    };
    if let Some(why) = invalid(&opened) {
        return refuse(why);
    }
    let opened_at_ms = crate::now_millis();
    match tokio::task::spawn_blocking(move || store.record(&opened, opened_at_ms)).await {
        Ok(Ok(())) => Json(RecordedRecent { opened_at_ms }).into_response(),
        _ => unavailable(),
    }
}

async fn clear(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    body: Result<Json<ClearRecents>, JsonRejection>,
) -> Response {
    let store = match editable(&state, &principal) {
        Ok(store) => store,
        Err(refused) => return refused,
    };
    let Ok(Json(request)) = body else {
        return refuse("Clearing the recent list needs a profile.");
    };
    let now = crate::now_millis();
    match tokio::task::spawn_blocking(move || store.clear(request.profile_id, now)).await {
        Ok(Ok(cleared_at_ms)) => Json(ClearedRecents { cleared_at_ms }).into_response(),
        _ => unavailable(),
    }
}

/// What an owner said about one row. A row nobody answered for has no entry:
/// it is shown without a name and kept.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Found {
    Named(String),
    /// In the Trash, deleted, or no longer this profile's.
    Gone,
}

type Answers = HashMap<i64, Found>;

/// The recent list beside a search: newest first, named where its owner
/// answered, and the profile's clear token.
///
/// `None` for a caller that may not read documents and for a device whose list
/// did not open. The search it rides beside is worth having either way.
pub(crate) async fn page(
    state: &Arc<GatewayState>,
    principal: &GatewayPrincipal,
    profile: ProfileId,
    scope: &SearchQuery,
) -> Option<(Vec<RecentItem>, Option<i64>)> {
    if !holds(principal, READ_SCOPE) {
        return None;
    }
    let store = state.recents.get()?.clone();
    let reading = Arc::clone(&store);
    let stored = tokio::task::spawn_blocking(move || reading.read(profile))
        .await
        .ok()?
        .inspect_err(|error| tracing::warn!(%error, "recents.db could not be read"))
        .ok()?;
    let rows: Vec<Row> = stored
        .rows
        .into_iter()
        .filter(|row| in_scope(&row.item, scope))
        .take(MAX_ANSWER)
        .collect();

    let (documents, tasks, lists, chats, bots) = tokio::join!(
        within(places(state, profile, &rows)),
        tasks(state, principal, &rows),
        lists(state, principal, &rows),
        within(chats(state, principal, profile, &rows)),
        within(bots(state, principal, &rows)),
    );
    let answers = [documents, tasks, lists, chats, bots];
    let (items, gone) = named(rows, &answers);
    if !gone.is_empty() {
        // The next read would omit them again; a failed prune costs that.
        let _ = tokio::task::spawn_blocking(move || store.prune(&gone)).await;
    }
    Some((items, stored.cleared_at_ms))
}

/// The search's own workspaces. What belongs to the profile rather than to a
/// workspace is in every scope.
fn in_scope(item: &RecentItem, scope: &SearchQuery) -> bool {
    item.workspace_id.is_none_or(|workspace| {
        (scope.workspaces.is_empty() || scope.workspaces.contains(&workspace))
            && !scope.excluded_workspaces.contains(&workspace)
    })
}

/// One owner's answer, or no answer at all once it is late.
async fn within(asked: impl Future<Output = Answers>) -> Answers {
    tokio::time::timeout(TITLE_DEADLINE, asked)
        .await
        .unwrap_or_default()
}

/// The rows as they go out, and the ones to forget. *Gone* from any owner
/// wins over a name from another.
fn named(rows: Vec<Row>, answers: &[Answers]) -> (Vec<RecentItem>, Vec<i64>) {
    let mut items = Vec::with_capacity(rows.len());
    let mut gone = Vec::new();
    for Row { row, mut item } in rows {
        let mut said = answers.iter().filter_map(|answers| answers.get(&row));
        if said.clone().any(|found| *found == Found::Gone) {
            gone.push(row);
            continue;
        }
        item.title = said.find_map(|found| match found {
            Found::Named(title) => Some(title.clone()),
            Found::Gone => None,
        });
        items.push(item);
    }
    (items, gone)
}

/// The rows of some kinds, by workspace.
fn by_workspace<'a>(
    rows: &'a [Row],
    kinds: &'static [RecentKind],
) -> HashMap<WorkspaceId, Vec<&'a Row>> {
    let mut grouped: HashMap<WorkspaceId, Vec<&Row>> = HashMap::new();
    for row in rows.iter().filter(|row| kinds.contains(&row.item.kind)) {
        if let Some(workspace) = row.item.workspace_id {
            grouped.entry(workspace).or_default().push(row);
        }
    }
    grouped
}

/// Whether each row's workspace is still this profile's, and what its
/// documents are called. One job on the Store's own thread.
async fn places(state: &Arc<GatewayState>, profile: ProfileId, rows: &[Row]) -> Answers {
    let asked: Vec<(i64, WorkspaceId, Option<DocumentId>)> = rows
        .iter()
        .filter_map(|row| {
            let document = matches!(row.item.kind, RecentKind::Document | RecentKind::Canvas)
                .then(|| DocumentId::parse(&row.item.target_id))
                .flatten();
            Some((row.row, row.item.workspace_id?, document))
        })
        .collect();
    if asked.is_empty() {
        return Answers::new();
    }
    let client = state.store.client();
    tokio::task::spawn_blocking(move || {
        client.with_store(move |store| {
            let Ok(workspaces) = store.workspaces() else {
                return Answers::new();
            };
            let mut answers = Answers::new();
            for (row, workspace, document) in asked {
                let owned = workspaces
                    .iter()
                    .any(|live| live.id == workspace && live.owner == profile);
                if !owned {
                    answers.insert(row, Found::Gone);
                    continue;
                }
                let Some(document) = document else { continue };
                // An error is a workspace that did not open, which says
                // nothing about the document.
                match store.document_entry(workspace, document) {
                    Ok(Some(entry)) if entry.trashed_at.is_none() => {
                        answers.insert(row, Found::Named(entry.title));
                    }
                    Ok(_) => {
                        answers.insert(row, Found::Gone);
                    }
                    Err(_) => {}
                }
            }
            answers
        })
    })
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default()
}

/// Tasks, one query per workspace and each on its own clock.
async fn tasks(state: &Arc<GatewayState>, principal: &GatewayPrincipal, rows: &[Row]) -> Answers {
    let grouped = by_workspace(rows, &[RecentKind::Task]);
    let asked = grouped.into_iter().map(|(workspace, rows)| {
        within(async move {
            let named: Vec<(i64, TaskRef)> = rows
                .iter()
                .filter_map(|row| {
                    Some((
                        row.row,
                        TaskRef {
                            document: DocumentId::parse(&row.item.target_id)?,
                            node: row.item.sub_id.clone()?,
                        },
                    ))
                })
                .collect();
            let query = TaskQuery {
                workspaces: vec![workspace],
                only: Some(named.iter().map(|(_, task)| task.clone()).collect()),
                ..TaskQuery::default()
            };
            let Ok(body) = serde_json::to_value(&query) else {
                return Answers::new();
            };
            let Ok(answer) =
                crate::store_json(state, principal, "POST", "/v1/tasks/query", Some(body)).await
            else {
                return Answers::new();
            };
            let Ok(answer) = serde_json::from_value::<TaskQueryResponse>(answer) else {
                return Answers::new();
            };
            let mut answers = Answers::new();
            let mut unknown = Vec::new();
            for (row, task) in named {
                let found = answer
                    .rows
                    .iter()
                    .find(|found| found.document == task.document && found.node == task.node);
                match found {
                    Some(found) if found.document_trashed || found.in_trash => {
                        answers.insert(row, Found::Gone);
                    }
                    Some(found) => {
                        answers.insert(row, Found::Named(found.title.clone()));
                    }
                    None => unknown.push((row, task)),
                }
            }
            if !unknown.is_empty() {
                answers.extend(deleted(state, workspace, unknown).await);
            }
            answers
        })
    });
    futures_util::future::join_all(asked)
        .await
        .into_iter()
        .flatten()
        .collect()
}

/// Which of the tasks the index does not hold are really gone.
///
/// The index trails an edit and cannot say by how much, so a task made a
/// moment ago looks exactly like a deleted one. Its document knows: a task
/// that is in it stays in the list, without a name until the index has it.
async fn deleted(
    state: &Arc<GatewayState>,
    workspace: WorkspaceId,
    unknown: Vec<(i64, TaskRef)>,
) -> Answers {
    let client = state.store.client();
    tokio::task::spawn_blocking(move || {
        let mut read: HashMap<DocumentId, Option<WorkspaceDoc>> = HashMap::new();
        let mut answers = Answers::new();
        for (row, task) in unknown {
            let document = match read.entry(task.document) {
                Entry::Occupied(held) => held.into_mut(),
                Entry::Vacant(empty) => {
                    let id = task.document;
                    let snapshot = client.with_store(move |store| {
                        match store.document_entry(workspace, id)? {
                            Some(entry) if entry.trashed_at.is_none() => {
                                store.snapshot(workspace, id).map(Some)
                            }
                            _ => Ok::<_, koru_store_core::errors::Error>(None),
                        }
                    });
                    empty.insert(match snapshot {
                        Ok(Ok(None)) => None,
                        Ok(Ok(Some(bytes))) => match WorkspaceDoc::from_snapshot(&bytes) {
                            Ok(document) => Some(document),
                            Err(_) => return answers,
                        },
                        _ => return answers,
                    })
                }
            };
            let held = NodeId::parse(&task.node)
                .zip(document.as_ref())
                .is_some_and(|(node, document)| {
                    koru_core::tasks::is_task_node(document, node).unwrap_or(false)
                        && !document.in_trash(node)
                });
            if !held {
                answers.insert(row, Found::Gone);
            }
        }
        answers
    })
    .await
    .unwrap_or_default()
}

/// Task lists, one read per workspace and each on its own clock. Inbox is not
/// a list with an id: the host names it, and it cannot be deleted.
async fn lists(state: &Arc<GatewayState>, principal: &GatewayPrincipal, rows: &[Row]) -> Answers {
    let grouped = by_workspace(rows, &[RecentKind::TaskList]);
    let asked = grouped.into_iter().map(|(workspace, rows)| {
        within(async move {
            let uri = format!("/v1/workspaces/{}/task-lists", workspace.to_storage());
            let Ok(answer) = crate::store_json(state, principal, "GET", &uri, None).await else {
                return Answers::new();
            };
            let Ok(lists) = serde_json::from_value::<Vec<TaskListSummary>>(answer) else {
                return Answers::new();
            };
            rows.iter()
                .filter_map(|row| {
                    let id = ListId::parse(&row.item.target_id)?.to_storage();
                    Some((
                        row.row,
                        match lists.iter().find(|list| list.id == id) {
                            Some(list) => Found::Named(list.name.clone()),
                            None => Found::Gone,
                        },
                    ))
                })
                .collect()
        })
    });
    futures_util::future::join_all(asked)
        .await
        .into_iter()
        .flatten()
        .collect()
}

/// The profile's chats, from one listing. A chat the listing does not hold is
/// asked for by itself before it is called gone: a listing leaves some out.
async fn chats(
    state: &Arc<GatewayState>,
    principal: &GatewayPrincipal,
    profile: ProfileId,
    rows: &[Row],
) -> Answers {
    let asked: Vec<(i64, koru_ai_core::ChatId)> = rows
        .iter()
        .filter(|row| row.item.kind == RecentKind::Chat)
        .filter_map(|row| Some((row.row, koru_ai_core::ChatId::parse(&row.item.target_id)?)))
        .collect();
    if asked.is_empty() || !holds(principal, koru_ai_api::AiScope::Chat.as_str()) {
        return Answers::new();
    }
    let Some(client) = state.ai_client() else {
        return Answers::new();
    };
    let context = koru_ai_api::RequestContext {
        principal: koru_ai_api::AiPrincipal {
            label: principal.label.clone(),
            scopes: vec![koru_ai_api::AiScope::Chat],
        },
        trace_id: uuid::Uuid::new_v4().to_string(),
        deadline_millis: None,
    };
    tokio::task::spawn_blocking(move || {
        let Ok(listed) = client.list_chats(context.clone(), Some(profile)) else {
            return Answers::new();
        };
        asked
            .into_iter()
            .filter_map(|(row, id)| {
                if let Some(chat) = listed.chats.iter().find(|chat| chat.id == id) {
                    return Some((row, Found::Named(chat.title.clone())));
                }
                match client.read_chat(context.clone(), id) {
                    Ok(read) if read.chat.profile_id.is_some_and(|owner| owner != profile) => {
                        Some((row, Found::Gone))
                    }
                    Ok(read) => Some((row, Found::Named(read.chat.title))),
                    Err(error) if error.code == "not_found" => Some((row, Found::Gone)),
                    Err(_) => None,
                }
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// Bots, for a caller that may manage them.
async fn bots(state: &Arc<GatewayState>, principal: &GatewayPrincipal, rows: &[Row]) -> Answers {
    let asked: Vec<(i64, uuid::Uuid)> = rows
        .iter()
        .filter(|row| row.item.kind == RecentKind::Bot)
        .filter_map(|row| Some((row.row, uuid::Uuid::parse_str(&row.item.target_id).ok()?)))
        .collect();
    if asked.is_empty() || !crate::bots_engine::permitted(principal) {
        return Answers::new();
    }
    let Some(engine) = state.bots_engine.get().cloned() else {
        return Answers::new();
    };
    tokio::task::spawn_blocking(move || {
        asked
            .into_iter()
            .filter_map(|(row, bot)| {
                engine.bot_name(bot).ok().map(|name| {
                    (
                        row,
                        match name {
                            Some(name) => Found::Named(name),
                            None => Found::Gone,
                        },
                    )
                })
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

impl GatewayState {
    /// Hand this device's recent list down once, before serving. A host that
    /// could not open it hands nothing, and the routes answer 503.
    pub fn set_recents(&self, recents: RecentsStore) -> bool {
        self.recents.set(Arc::new(recents)).is_ok()
    }
}

pub(crate) fn extend_openapi(document: &mut serde_json::Value) {
    use serde_json::json;
    let mut generator = schemars::generate::SchemaSettings::openapi3().into_generator();
    let bodies = [
        (
            generator.subschema_for::<RecordRecent>(),
            generator.subschema_for::<RecordedRecent>(),
        ),
        (
            generator.subschema_for::<ClearRecents>(),
            generator.subschema_for::<ClearedRecents>(),
        ),
    ];
    for (route, (request, response)) in ROUTES.iter().zip(bodies) {
        document["paths"][route.path][route.method.to_lowercase()] = json!({
            "operationId": route.operation_id,
            "summary": route.summary,
            "description": route.returns,
            "security": [{"bearerAuth": [route.scope]}],
            "requestBody": {"required": true, "content": {"application/json": {"schema": request}}},
            "responses": {
                "200": {"description": route.returns, "content": {"application/json": {"schema": response}}},
                "400": {"description": "The item or profile is invalid"},
                "403": {"description": "The session does not hold the scope"},
                "503": {"description": "The list is unavailable on this device"},
            },
        });
    }
    document["components"]["schemas"]
        .as_object_mut()
        .expect("the document has component schemas")
        .extend(
            generator
                .take_definitions(true)
                .into_iter()
                .map(|(name, schema)| (name, schema.into())),
        );
}

#[cfg(test)]
mod tests;
