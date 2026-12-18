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

impl AccountClient {
    /// Retain the same request ID for a rejoin. Each new connection
    /// supplies its own fresh public key. The reply is a peer pin only.
    pub fn bot_session(
        &self,
        authorization: &AccountAuthorization<'_>,
        request: ReadUuid,
        session: &Session<'_>,
    ) -> Result<String, ClientError> {
        if request.0.is_nil()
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
