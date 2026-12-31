// SPDX-License-Identifier: MPL-2.0

//! **A request sent at most once, to one endpoint, within one budget.**
//!
//! The ordinary send ([`Client::send_with_retry_policy`]) renews a due
//! credential before it reads the endpoint, and after a 401 sends again on the
//! renewed one. Both can move a request to another gateway, and a check made
//! outside the call can pass and the request still go elsewhere. A caller that
//! has to know where its one request went (the web clipper's publication,
//! TECHNICAL §10, *One publication a helper, to one Store*) uses this instead:
//!
//! - **The endpoint is compared at each actual send,** after any due renewal
//!   and before the one resend after a 401. If it moved, nothing is sent.
//! - **One deadline covers renewal and sending.** Renewal goes through the
//!   caller's deadline-taking renewal, never the client's ordinary one, which
//!   has its own bound. The deadline is checked immediately before each send,
//!   and what is left of it bounds the request.
//! - **The calling thread sends.** Nothing is handed to a worker that could
//!   send after this call has returned.
//! - **A transport failure is never retried.** After the request may have
//!   left, the caller is told so, and decides.

use std::time::Instant;

use koru_store_core::errors::{Error, Result};
use koru_store_core::ids::{DocumentId, WorkspaceId};
use koru_store_wire::{ImportDocuments, ImportedDocuments};

use super::{Client, Current, Discovery, PublicFailure};

/// The caller's renewal, **bounded by the deadline it is given**. Answers the
/// new endpoint and credential, or fails by then.
pub type RenewBy<'a> = &'a (dyn Fn(Instant) -> Result<Discovery> + Sync);

/// Where the request must go, and by when.
#[derive(Clone, Copy, Debug)]
pub struct Pin {
    /// The port the caller found: the request is sent there or not at all.
    pub port: u16,
    pub deadline: Instant,
}

/// Why nothing was sent.
#[derive(Debug)]
pub enum Unsent {
    /// The endpoint is no longer the pinned one.
    EndpointMoved,
    /// The budget was spent before the request could be sent.
    BudgetSpent,
    /// A renewal that was needed failed, or there was none to ask.
    Renewal(Error),
    /// The connection could not be opened, so no byte of the request left.
    Unreachable(Error),
}

/// How a pinned send ended without an answer to decode.
#[derive(Debug)]
pub enum OnceError {
    /// Nothing of the request left this process.
    Unsent(Unsent),
    /// The request may have reached the Store: no answer, a broken connection
    /// once it was sent, or an answer that could not be read.
    MayHaveBeenSent(Error),
    /// The Store answered with a refusal. Boxed: it carries the whole body.
    Refused(Box<PublicFailure>),
}

impl Client {
    /// **The batch import, sent once** (`POST /v1/workspaces/{id}/documents/import`)
    /// to the pinned endpoint by the pinned deadline. For a caller that must
    /// never have sent it twice, nor to another gateway.
    pub fn import_documents_once(
        &self,
        workspace: WorkspaceId,
        body: &ImportDocuments,
        pin: Pin,
        renew_by: Option<RenewBy<'_>>,
    ) -> std::result::Result<ImportedDocuments, OnceError> {
        self.post_public_json_once(
            &format!("/v1/workspaces/{}/documents/import", workspace.to_storage()),
            body,
            pin,
            renew_by,
        )
    }

    /// **One listed page to Trash, sent once**
    /// (`POST /v1/workspaces/{id}/documents/{document}/trash`,
    /// `document-trash-v1`) to the pinned endpoint by the pinned deadline: the
    /// web clipper's Undo, which must act in the Store it read. A refusal
    /// (`document_in_trash`, `document_removed`, ...) comes back as
    /// [`OnceError::Refused`].
    pub fn trash_document_once(
        &self,
        workspace: WorkspaceId,
        document: DocumentId,
        pin: Pin,
        renew_by: Option<RenewBy<'_>>,
    ) -> std::result::Result<(), OnceError> {
        self.post_once(
            &format!(
                "/v1/workspaces/{}/documents/{}/trash",
                workspace.to_storage(),
                document.to_storage()
            ),
            &[],
            pin,
            renew_by,
            |client, response| client.answer_empty(response),
        )
    }

    /// `POST` `body` to `path`, **at most once, to `pin.port`, by
    /// `pin.deadline`**. `renew_by` renews a due or rejected credential within
    /// the deadline; without one, the credential held is used as it is and a
    /// rejection is the answer.
    pub fn post_public_json_once<B: serde::Serialize, T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        pin: Pin,
        renew_by: Option<RenewBy<'_>>,
    ) -> std::result::Result<T, OnceError> {
        let body = serde_json::to_vec(body).map_err(|error| {
            OnceError::Unsent(Unsent::Renewal(Error::new(
                koru_store_core::Code::Internal,
                format!("could not encode the request: {error}"),
            )))
        })?;
        self.post_once(path, &body, pin, renew_by, |client, response| {
            client.answer(response)
        })
    }

    /// The one send, with its renewals, read by `read`.
    fn post_once<T>(
        &self,
        path: &str,
        body: &[u8],
        pin: Pin,
        renew_by: Option<RenewBy<'_>>,
        read: impl Fn(&Self, reqwest::blocking::Response) -> std::result::Result<T, OnceError>,
    ) -> std::result::Result<T, OnceError> {
        if self.credential_due()
            && let Some(renew_by) = renew_by
        {
            self.renew_by(renew_by, pin.deadline, None)?;
        }
        let endpoint = self.endpoint();
        let response = match self.send_pinned(path, body, &endpoint, pin)? {
            response if response.status() == reqwest::StatusCode::UNAUTHORIZED => {
                // A rejected credential was not acted on: authentication runs
                // before every handler. Renewed, the request may go once more.
                let Some(renew_by) = renew_by else {
                    return read(self, response);
                };
                let renewed = self.renew_by(renew_by, pin.deadline, Some(&endpoint.token))?;
                if renewed.token == endpoint.token {
                    return read(self, response);
                }
                self.send_pinned(path, body, &renewed, pin)?
            }
            response => response,
        };
        read(self, response)
    }

    fn credential_due(&self) -> bool {
        super::now_millis()
            >= self
                .current
                .read()
                .expect("store discovery lock poisoned")
                .refresh_at_millis
    }

    /// Renew through the caller's bounded renewal, under the client's gate.
    /// `rejected`: renew only if the credential held is still that one, as
    /// another clone may have renewed first.
    fn renew_by(
        &self,
        renew_by: RenewBy<'_>,
        deadline: Instant,
        rejected: Option<&str>,
    ) -> std::result::Result<Discovery, OnceError> {
        let _gate = self.refresh_gate.lock().unwrap_or_else(|e| e.into_inner());
        let held = self.endpoint();
        if rejected.is_some_and(|rejected| held.token != rejected) {
            return Ok(held);
        }
        if Instant::now() >= deadline {
            return Err(OnceError::Unsent(Unsent::BudgetSpent));
        }
        let renewed =
            renew_by(deadline).map_err(|error| OnceError::Unsent(Unsent::Renewal(error)))?;
        *self.current.write().expect("store discovery lock poisoned") =
            Current::new(renewed.clone());
        Ok(renewed)
    }

    /// One actual send: the endpoint and the deadline are checked here, at
    /// the last moment, and what is left of the deadline bounds the request.
    fn send_pinned(
        &self,
        path: &str,
        body: &[u8],
        endpoint: &Discovery,
        pin: Pin,
    ) -> std::result::Result<reqwest::blocking::Response, OnceError> {
        if endpoint.port != pin.port {
            return Err(OnceError::Unsent(Unsent::EndpointMoved));
        }
        let left = pin
            .deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .ok_or(OnceError::Unsent(Unsent::BudgetSpent))?;
        self.http
            .post(format!("{}{path}", endpoint.base_url()))
            .bearer_auth(&endpoint.token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_vec())
            .timeout(left)
            .send()
            .map_err(|error| {
                let connect = error.is_connect();
                let error = super::unreachable_store(error);
                if connect {
                    OnceError::Unsent(Unsent::Unreachable(error))
                } else {
                    OnceError::MayHaveBeenSent(error)
                }
            })
    }

    /// An answer with no body to read: success, or the Store's refusal.
    fn answer_empty(
        &self,
        response: reqwest::blocking::Response,
    ) -> std::result::Result<(), OnceError> {
        match self.check_public(response) {
            Ok(_) => Ok(()),
            Err(super::PublicError::Failure(failure)) => Err(OnceError::Refused(Box::new(failure))),
            Err(super::PublicError::Transport(error)) => Err(OnceError::MayHaveBeenSent(error)),
        }
    }

    fn answer<T: serde::de::DeserializeOwned>(
        &self,
        response: reqwest::blocking::Response,
    ) -> std::result::Result<T, OnceError> {
        match self.decode_public(response) {
            Ok(answer) => Ok(answer),
            Err(super::PublicError::Failure(failure)) => Err(OnceError::Refused(Box::new(failure))),
            // The Store acted, or may have: its answer could not be read.
            Err(super::PublicError::Transport(error)) => Err(OnceError::MayHaveBeenSent(error)),
        }
    }
}

#[cfg(test)]
mod tests;
