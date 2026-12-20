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
}

impl AccountClient {
    pub fn bot_pods(
        &self,
        authorization: &AccountAuthorization<'_>,
        after: Option<ReadUuid>,
    ) -> Result<Vec<Pod>, ClientError> {
        let page = |body: serde_json::Value| {
            self.send_json_at(
                RouteId::CreateProfile,
                "/v1/account/compute/pods".into(),
                &body,
                authorization,
            )
        };
        // A previous preview API rejects unknown fields. Keep the picker
        // available there without assuming any Bot-to-Pod correspondence.
        let pods: Vec<Pod> = match page(serde_json::json!({
            "after":after, "inventory":true, "assignments":true
        })) {
            Err(ClientError::ApiWithoutCode { status: 400 }) => {
                page(serde_json::json!({"after":after, "inventory":true}))?
            }
            result => result?,
        };
        let mut last = after.map(|id| id.0).unwrap_or_default();
        if pods.len() > 64 {
            return Err(ClientError::ContractMismatch);
        }
        let mut assigned = std::collections::BTreeSet::new();
        for p in &pods {
            if p.id.0 <= last
                || p.bots.len() > 5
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
