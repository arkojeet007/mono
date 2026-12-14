// SPDX-License-Identifier: MPL-2.0
//! Opt-in workspace and engine observations for visible first-party views.
use super::*;

impl Gateway {
    /// A single content-free engine read serves both opt-ins. Even when
    /// revisions are unchanged, access to the workspace can have changed.
    async fn probe(
        self: Arc<Self>,
        workspace: Option<koru_ai_core::WorkspaceId>,
    ) -> Result<EngineStatus, Error> {
        let permit = self.acquire(workspace.is_some()).await?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if let Some(workspace) = workspace {
                let owner = self.authority.owner().map_err(authority_error)?;
                self.window_workspace(owner, workspace)?;
            }
            (self.engine_status)().ok_or(Error::EngineUnavailable)
        })
        .await
        .map_err(|_| Error::EngineUnavailable)?
    }
}

pub(crate) async fn status(
    gateway: Option<Arc<Gateway>>,
    principal: &GatewayPrincipal,
    headers: &axum::http::HeaderMap,
    mut status: koru_api_wire::GatewayStatus,
) -> Response {
    let assignments = headers
        .get("x-koru-assignment-status")
        .is_some_and(|v| v == "1");
    let metrics = headers
        .get(koru_api_wire::METRICS_STATUS_HEADER)
        .is_some_and(|v| v == "1");
    if !metrics && !assignments {
        return Json(status).into_response();
    }
    if !permitted(principal) {
        return crate::failure(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Bot status requires Bot management access.",
        );
    }
    let workspace = if metrics {
        let mut ids = headers
            .get_all(koru_api_wire::METRICS_WORKSPACE_HEADER)
            .iter();
        let Some(id) = ids
            .next()
            .and_then(|v| v.to_str().ok())
            .and_then(|v| uuid::Uuid::parse_str(v).ok())
            .filter(|id| !id.is_nil() && ids.next().is_none())
        else {
            return crate::failure(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Metrics requires one workspace ID.",
            );
        };
        Some(koru_ai_core::WorkspaceId::from_uuid(id))
    } else {
        None
    };
    let result = match gateway {
        Some(gateway) => gateway.probe(workspace).await,
        None => Err(Error::EngineUnavailable),
    };
    match result {
        Ok(probe) => {
            status.engine_boot = Some(probe.boot);
            status.assign_summary_rev = assignments.then_some(probe.assignment);
            if metrics {
                status.metrics_supported = Some(probe.metrics.is_some());
                (status.metrics_rev, status.metrics_live_rev) = probe.metrics.unzip();
            }
        }
        // Preserve the legacy assignment-only response with no revisions.
        Err(_) if !metrics => {}
        Err(Error::NotAllowed | Error::Unauthenticated) => {
            return crate::failure(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Workspace access denied.",
            );
        }
        Err(_) => {
            return crate::failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "gateway_unavailable",
                "Bot status is unavailable.",
            );
        }
    }
    Json(status).into_response()
}
