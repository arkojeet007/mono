// SPDX-License-Identifier: MPL-2.0
//! Request a Bot connection from the active account worker. No provider
//! credentials, local paths or account bearer tokens go to the peer.
use super::*;
use koru_account_wire::cloud_plan::ReadUuid;

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Intent {
    Login,
    Offer,
    /// Startup recovery must never create a replacement.
    Rejoin,
}

#[derive(Serialize)]
pub struct Session<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pod_id: Option<ReadUuid>,
    pub workspace_id: ReadUuid,
    pub bot_id: ReadUuid,
    pub desktop: bool,
    pub intent: Intent,
    pub client: &'a str,
    pub selector: &'a str,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    peer: String,
}

fn pin(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && key.bytes().any(|b| b != b'0')
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pod {
    pub id: ReadUuid,
    #[serde(default)]
    pub bots: Vec<ReadUuid>,
    pub name: String,
    pub region: String,
    pub desktop: bool,
    pub status: String,
    #[serde(default)]
    pub hosted_count: Option<u16>,
    #[serde(default)]
    pub hosted_limit: Option<u16>,
    #[serde(default)]
    pub active_limit: Option<u16>,
    #[serde(default)]
    pub active_now: Option<u16>,
    #[serde(default)]
    pub queued_now: Option<u16>,
    #[serde(default)]
    pub desktop_count: Option<u16>,
    #[serde(default)]
    pub desktop_limit: Option<u16>,
    #[serde(default)]
    pub disk_gb: Option<u16>,
    #[serde(default)]
    pub disk_free_mb: Option<u32>,
}

/// Validate and trim a Compute Pod display name (`1..=48` non-control chars).
pub fn validate_pod_name(raw: &str) -> Result<String, ClientError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 48 || trimmed.chars().any(char::is_control) {
        return Err(ClientError::InvalidRequest);
    }
    Ok(trimmed.to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenamedPod {
    pub id: ReadUuid,
    pub name: String,
}

fn is_bad_request<T>(result: &Result<T, ClientError>) -> bool {
    matches!(
        result,
        Err(ClientError::ApiWithoutCode { status: 400 } | ClientError::Api { status: 400, .. })
    )
}

impl AccountClient {
    pub fn bot_pods(
        &self,
        authorization: &AccountAuthorization<'_>,
        after: Option<ReadUuid>,
    ) -> Result<Vec<Pod>, ClientError> {
        let page = |path: &str, body: serde_json::Value| {
            self.send_json_at(RouteId::CreateProfile, path.into(), &body, authorization)
        };
        let with_assignments = serde_json::json!({
            "after": after, "inventory": true, "assignments": true
        });
        // Request extended capacity telemetry via `?capacity=1` (requires
        // `inventory: true`). Older deployed servers reject any query string
        // with 400 Bad Request, and even older ones reject `assignments`; fall
        // back cleanly across both boundaries during rolling upgrades.
        let pods: Vec<Pod> = match page(
            "/v1/account/compute/pods?capacity=1",
            with_assignments.clone(),
        ) {
            res if is_bad_request(&res) => match page("/v1/account/compute/pods", with_assignments)
            {
                legacy if is_bad_request(&legacy) => page(
                    "/v1/account/compute/pods",
                    serde_json::json!({"after": after, "inventory": true}),
                )?,
                result => result?,
            },
            result => result?,
        };
        let mut last = after.map(|id| id.0).unwrap_or_default();
        if pods.len() > 64 {
            return Err(ClientError::ContractMismatch);
        }
        let mut assigned = std::collections::BTreeSet::new();
        for p in &pods {
            if p.id.0 <= last
                || p.bots.len() > 64
                || p.bots.iter().any(|b| b.0.is_nil() || !assigned.insert(b.0))
                || !matches!(
                    p.status.as_str(),
                    "online" | "held" | "full" | "offline" | "unavailable"
                )
                || (p.status != "online" && p.desktop)
                || p.name.trim().is_empty()
                || p.name.chars().count() > 48
                || p.name.chars().any(char::is_control)
                || !matches!(p.region.as_str(), "us" | "eu" | "ap-south")
            {
                return Err(ClientError::ContractMismatch);
            }
            last = p.id.0;
        }
        Ok(pods)
    }

    /// Rename an existing Compute Pod owned by the active account.
    /// Sends `POST /v1/account/compute/pods/{id}/rename` with `{"name": "<trimmed>"}`.
    pub fn rename_compute_pod(
        &self,
        authorization: &AccountAuthorization<'_>,
        pod_id: ReadUuid,
        name: &str,
    ) -> Result<RenamedPod, ClientError> {
        if pod_id.0.is_nil() {
            return Err(ClientError::InvalidRequest);
        }
        let trimmed = validate_pod_name(name)?;
        let reply: RenamedPod = self.send_json_at(
            RouteId::CreateProfile,
            format!("/v1/account/compute/pods/{}/rename", pod_id.0),
            &serde_json::json!({ "name": trimmed }),
            authorization,
        )?;
        let confirmed =
            validate_pod_name(&reply.name).map_err(|_| ClientError::ContractMismatch)?;
        if reply.id != pod_id || confirmed != reply.name {
            return Err(ClientError::ContractMismatch);
        }
        Ok(reply)
    }

    /// Retain the same request ID for a rejoin. Each new connection
    /// supplies its own fresh public key. The reply is a peer pin only.
    pub fn bot_session(
        &self,
        authorization: &AccountAuthorization<'_>,
        request: ReadUuid,
        session: &Session<'_>,
    ) -> Result<String, ClientError> {
        if request.0.is_nil()
            || session.pod_id.is_some_and(|id| id.0.is_nil())
            || session.workspace_id.0.is_nil()
            || session.bot_id.0.is_nil()
            || !pin(session.client)
            || !session.selector.starts_with("m1.")
            || session.selector.len() > 800
            || !session
                .selector
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.')
        {
            return Err(ClientError::InvalidRequest);
        }
        let route: Route = self.send_json_at(
            RouteId::CreateProfile,
            format!("/v1/account/compute/sessions/{}", request.0),
            session,
            authorization,
        )?;
        if !pin(&route.peer) || route.peer == session.client {
            return Err(ClientError::ContractMismatch);
        }
        Ok(route.peer)
    }
}

#[cfg(test)]
mod tests;
