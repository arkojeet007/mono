// SPDX-License-Identifier: MPL-2.0
//! Opt-in workspace and engine observations for visible first-party views.
use super::*;
use std::time::{Duration, Instant};

#[derive(PartialEq, Eq)]
enum Observation {
    Compatible,
    Incompatible,
    RetryAt(Instant),
}

/// An incompatible database stops the worker before its IPC loop. Diagnose
/// transport failures off the reactor. A successful contact invalidates the
/// result even if the request itself was refused. A busy or missing database
/// at startup permits another check on demand after the cooldown.
#[derive(Default)]
pub(super) struct Compatibility(std::sync::Mutex<Option<Observation>>);

impl Compatibility {
    pub(super) fn check<T>(
        &self,
        response: Result<T, Error>,
        inspect: impl FnOnce() -> Result<koru_bots_engine::Diagnostic, Error>,
    ) -> Result<T, Error> {
        self.check_at(response, Instant::now(), inspect)
    }

    pub(super) fn check_at<T>(
        &self,
        response: Result<T, Error>,
        now: Instant,
        inspect: impl FnOnce() -> Result<koru_bots_engine::Diagnostic, Error>,
    ) -> Result<T, Error> {
        let lock = || self.0.lock().unwrap_or_else(|e| e.into_inner());
        match response {
            Ok(reply) => {
                *lock() = None;
                Ok(reply)
            }
            Err(Error::EngineUnavailable) => {
                let retry = now + Duration::from_secs(10);
                {
                    let mut memo = lock();
                    match *memo {
                        Some(Observation::Incompatible) => return Err(Error::SchemaTooNew),
                        Some(Observation::Compatible) => return Err(Error::EngineUnavailable),
                        Some(Observation::RetryAt(at)) if now < at => {
                            return Err(Error::EngineUnavailable);
                        }
                        _ => *memo = Some(Observation::RetryAt(retry)),
                    }
                }
                // Neither another reader nor a worker that came up while we
                // checked should wait on SQLite or receive a stale diagnosis.
                let diagnosis = inspect();
                let mut memo = lock();
                if *memo == Some(Observation::RetryAt(retry))
                    && let Ok(report) = diagnosis
                {
                    match report.status_error {
                        Some(Error::SchemaTooNew) => {
                            *memo = Some(Observation::Incompatible);
                            return Err(Error::SchemaTooNew);
                        }
                        None => *memo = Some(Observation::Compatible),
                        Some(_) => {}
                    }
                }
                Err(Error::EngineUnavailable)
            }
            Err(error) => Err(error),
        }
    }
}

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
            (self.engine_status)()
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
            if assignments {
                // The gateway and supervised worker can be from different builds.
                // Advertise only commands both understand, on the existing probe.
                status
                    .capabilities
                    .extend(probe.capabilities.into_iter().filter(|name| {
                        koru_ai_core::bots::ENGINE_CAPABILITIES.contains(&name.as_str())
                    }));
            }
            if metrics {
                status.metrics_supported = Some(probe.metrics.is_some());
                (status.metrics_rev, status.metrics_live_rev) = probe.metrics.unzip();
            }
        }
        Err(Error::SchemaTooNew) => return window_failed(Error::SchemaTooNew),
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
