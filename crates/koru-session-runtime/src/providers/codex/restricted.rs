// SPDX-License-Identifier: MPL-2.0

//! Policy shared by the guest version probe and the managed Codex adapter.
//! No platform default turns this on. The host must first qualify the image,
//! effective tools, account and guest authority, then supply the exact pin.

use super::{modes, provider_kind};
use crate::providers::{
    AgentInput, ManagedProviderRequest, ProviderDiagnostic, ProviderFailure, ProviderStage,
};
use koru_session_protocol::{DelegationLaunch, ErrorCode};
use serde_json::Value;

#[cfg(target_os = "linux")]
mod group;
#[cfg(target_os = "linux")]
pub(in crate::providers) use group::ProviderGroup;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::RestrictedCodex;
#[cfg(test)]
mod tests;

const SCRATCH: &str = "/run/koru-cli/scratch";
const BINARY: &str = "/usr/libexec/koru-codex";

fn refuse() -> ProviderFailure {
    ProviderFailure::new(
        ErrorCode::ProviderIncompatible,
        ProviderStage::Initialize,
        ProviderDiagnostic::HandshakeRejected,
    )
}

fn check_version(
    pin: &super::ProviderVersion,
    success: bool,
    bytes: &[u8],
) -> Result<(), ProviderFailure> {
    if bytes.len() > 4096 || super::probe::read_print(success, bytes)? != *pin {
        return Err(refuse());
    }
    Ok(())
}

fn check_request(
    request: &ManagedProviderRequest,
    omit_workspace_tools: bool,
) -> Result<(), ProviderFailure> {
    if request.provider != provider_kind()
        || request.account.is_some()
        || request.executable != BINARY
        || request.working_directory.as_os_str() != SCRATCH
        || request.questions
        || !request.mcp_servers.is_empty()
        || request
            .selection
            .as_ref()
            .and_then(|s| s.mode.as_ref())
            .map(|m| m.as_str())
            != Some(modes::AUTO_REVIEW)
    {
        return Err(refuse());
    }
    tool_port(
        request.delegation.as_ref().ok_or_else(refuse)?,
        omit_workspace_tools,
    )?;
    Ok(())
}

fn tool_port(
    launch: &DelegationLaunch,
    omit_workspace_tools: bool,
) -> Result<u16, ProviderFailure> {
    // A fixed tool catalog in the helper must never expand the issued grant.
    if launch.model.is_some()
        || launch.resume.is_some()
        || launch.credential.is_none()
        || launch.children_allowed
    {
        return Err(refuse());
    }
    if omit_workspace_tools {
        if !launch.tools.is_empty() {
            return Err(refuse());
        }
    } else if launch.tools.len() != 2
        || !["read_document", "create_document"]
            .iter()
            .all(|name| launch.tools.iter().any(|t| t.as_str() == *name))
    {
        return Err(refuse());
    }
    let port = launch
        .mcp_endpoint
        .as_str()
        .strip_prefix("http://127.0.0.1:")
        .and_then(|s| s.strip_suffix("/mcp"))
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|p| *p != 0)
        .ok_or_else(refuse)?;
    Ok(port)
}

pub(super) fn check_input(input: &AgentInput) -> Result<(), ProviderFailure> {
    if input.mode.as_ref().map(|m| m.as_str()) != Some(modes::AUTO_REVIEW)
        || !input.attachments.is_empty()
        || !input.references.is_empty()
        || !input.skills.is_empty()
    {
        return Err(refuse());
    }
    Ok(())
}

pub(super) fn check_thread(thread: &Value) -> Result<(), ProviderFailure> {
    if thread["approvalsReviewer"] != "auto_review"
        || thread["approvalPolicy"] != "on-request"
        || thread["sandbox"]["type"] != "workspaceWrite"
        || thread["sandbox"]["networkAccess"] != false
    {
        return Err(refuse());
    }
    Ok(())
}

fn empty(events: &str) -> bool {
    let mut values = events.lines().filter_map(|s| s.strip_prefix("populated "));
    values.next() == Some("0") && values.next().is_none()
}

fn incarnation_name(incarnation: [u8; 16]) -> String {
    format!("providers-{:032x}", u128::from_be_bytes(incarnation))
}

fn valid_incarnation(name: &str) -> bool {
    name.strip_prefix("providers-")
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}
