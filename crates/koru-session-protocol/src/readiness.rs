// SPDX-License-Identifier: MPL-2.0

use crate::{CapabilitySet, ExecutableAvailability, ProviderKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Safe host-owned discovery projection. Raw executable presence remains local
/// to the window; this row describes only the registered managed adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderReadiness {
    pub kind: ProviderKind,
    pub availability: ExecutableAvailability,
    pub capabilities: CapabilitySet,
    pub failure: Option<ProviderReadinessFailure>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderReadinessFailure {
    pub stage: ProviderStage,
    pub diagnostic: ProviderDiagnostic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProviderStage {
    Discovery,
    Version,
    Spawn,
    Initialize,
    Read,
    Write,
    Submit,
    Cancel,
    Approval,
    Shutdown,
}

/// The message a session failure carries when the refused thing was the
/// reasoning level rather than the model: the code alone is the refused
/// model's (`provider_model_unavailable`), so a chat could not say which.
pub const REASONING_REJECTED: &str = "reasoning_rejected";

/// Closed, content-free diagnostic detail suitable for developer support logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProviderDiagnostic {
    MissingExecutable,
    AuthenticationRequired,
    RuntimeUnavailable,
    InvalidVersion,
    VersionRejected,
    HandshakeRejected,
    Timeout,
    Spawn,
    Io,
    MalformedFrame,
    FrameTooLarge,
    Backpressure,
    UnexpectedExit,
    InvalidState,
    InvalidInput,
    /// The agent did not offer, or did not apply, the reasoning level a
    /// session was started with (agent-models D19). The failure's code is
    /// `ProviderModelUnavailable`; this says it was the level, not the model.
    ReasoningRejected,
    /// The provider rejected the request because a rate limit was reached.
    RateLimited,
    /// The provider account ran out of credits, quota, or hit a billing limit.
    QuotaExceeded,
    /// The provider reported temporary overload or service unavailability.
    ProviderOverloaded,
    /// The requested model is unavailable or unsupported by the provider.
    ModelUnavailable,
}

impl ProviderDiagnostic {
    /// Closed, content-free snake_case token suitable for `SessionFailure.message`
    /// and support diagnostics. Never carries raw provider text.
    pub fn as_token(self) -> &'static str {
        match self {
            Self::MissingExecutable => "missing_executable",
            Self::AuthenticationRequired => "authentication_required",
            Self::RuntimeUnavailable => "runtime_unavailable",
            Self::InvalidVersion => "invalid_version",
            Self::VersionRejected => "version_rejected",
            Self::HandshakeRejected => "handshake_rejected",
            Self::Timeout => "timeout",
            Self::Spawn => "spawn",
            Self::Io => "io",
            Self::MalformedFrame => "malformed_frame",
            Self::FrameTooLarge => "frame_too_large",
            Self::Backpressure => "backpressure",
            Self::UnexpectedExit => "unexpected_exit",
            Self::InvalidState => "invalid_state",
            Self::InvalidInput => "invalid_input",
            Self::ReasoningRejected => REASONING_REJECTED,
            Self::RateLimited => "rate_limited",
            Self::QuotaExceeded => "quota_exceeded",
            Self::ProviderOverloaded => "provider_overloaded",
            Self::ModelUnavailable => "model_unavailable",
        }
    }

    /// Parse a closed token produced by [`Self::as_token`]. Arbitrary text
    /// returns `None`.
    pub fn from_token(token: &str) -> Option<Self> {
        Some(match token {
            "missing_executable" => Self::MissingExecutable,
            "authentication_required" => Self::AuthenticationRequired,
            "runtime_unavailable" => Self::RuntimeUnavailable,
            "invalid_version" => Self::InvalidVersion,
            "version_rejected" => Self::VersionRejected,
            "handshake_rejected" => Self::HandshakeRejected,
            "timeout" => Self::Timeout,
            "spawn" => Self::Spawn,
            "io" => Self::Io,
            "malformed_frame" => Self::MalformedFrame,
            "frame_too_large" => Self::FrameTooLarge,
            "backpressure" => Self::Backpressure,
            "unexpected_exit" => Self::UnexpectedExit,
            "invalid_state" => Self::InvalidState,
            "invalid_input" => Self::InvalidInput,
            REASONING_REJECTED => Self::ReasoningRejected,
            "rate_limited" => Self::RateLimited,
            "quota_exceeded" => Self::QuotaExceeded,
            "provider_overloaded" => Self::ProviderOverloaded,
            "model_unavailable" => Self::ModelUnavailable,
            _ => return None,
        })
    }
}
