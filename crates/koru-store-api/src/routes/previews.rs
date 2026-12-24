// SPDX-License-Identifier: MPL-2.0

//! `POST /v1/previews` and `POST /v1/previews/times` — what a Library card
//! draws and what the Library sorts by (Library PLAN.final §5.4–§5.5).
//!
//! **The tasks route's shape**: check the scope, hand the typed body to a port
//! the daemon installed, return what it answers. The answer lives in
//! `projection.db`, which this crate does not link, so wire types cross the
//! seam and projection types never do. Both go through `spawn_blocking`, for
//! the tasks route's reason: the port reads SQLite on a real thread.
//!
//! **A missing service is not an error**: a store built without a read model
//! still serves documents, and a card that is told `projected: false` keeps
//! its title rather than drawing a failure.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Extension, State};
use koru_store_core::errors::Code;
use koru_store_core::model::Scope;
use koru_store_wire::previews::{
    MAX_DOCUMENTS, ModifiedTimesQuery, ModifiedTimesResponse, PreviewQuery, PreviewResponse,
};

use crate::auth::Caller;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// What the API needs to answer the two questions. The daemon implements it
/// over `projection.db`. Blocking on purpose, and `Send + Sync` because one
/// instance answers every request.
pub trait PreviewService: Send + Sync + 'static {
    fn previews(&self, query: &PreviewQuery) -> Result<PreviewResponse, String>;
    fn modified_times(&self, query: &ModifiedTimesQuery) -> Result<ModifiedTimesResponse, String>;
}

/// The previews of the documents named — the cards in view.
pub async fn previews(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    Json(mut body): Json<PreviewQuery>,
) -> ApiResult<Json<PreviewResponse>> {
    caller.require(Scope::ReadDocuments)?;
    // **Truncated, not refused**: a caller asking for more cards than fit on a
    // screen is being hopeful rather than wrong.
    body.documents.truncate(MAX_DOCUMENTS);
    blocking(move || match state.preview_service() {
        Some(service) => service.previews(&body),
        None => Ok(PreviewResponse {
            previews: Vec::new(),
            projected: false,
        }),
    })
    .await
}

/// Every document's last change in a workspace — what a grid sorts by.
pub async fn modified_times(
    State(state): State<Arc<AppState>>,
    Extension(caller): Extension<Caller>,
    Json(body): Json<ModifiedTimesQuery>,
) -> ApiResult<Json<ModifiedTimesResponse>> {
    caller.require(Scope::ReadDocuments)?;
    blocking(move || match state.preview_service() {
        Some(service) => service.modified_times(&body),
        None => Ok(ModifiedTimesResponse {
            times: Vec::new(),
            projected: false,
        }),
    })
    .await
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> ApiResult<Json<T>> {
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(answer)) => Ok(Json(answer)),
        Ok(Err(why)) => Err(ApiError::new(Code::StorageFailed, why)),
        Err(join) => Err(ApiError::new(
            Code::Internal,
            format!("the previews thread did not finish: {join}"),
        )),
    }
}
