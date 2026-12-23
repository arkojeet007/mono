// SPDX-License-Identifier: MPL-2.0

//! Normalization of ACP discovery refusals, below the provider boundary.

use koru_session_protocol::ErrorCode;
use serde_json::Value;

use super::{ProviderDiagnostic, ProviderFailure, ProviderStage};

/// Normalize a validated ACP error object from an initialize/session-new probe.
/// The caller correlates the response first; provider text and data never leave
/// this function. `claude_wrapper` identifies the actual launched wrapper, not
/// the independent raw Claude executable.
pub fn acp_probe_failure(error: &Value, claude_wrapper: bool) -> ProviderFailure {
    let diagnostic = match error.get("code").and_then(Value::as_i64) {
        Some(-32000) => ProviderDiagnostic::AuthenticationRequired,
        Some(-32603)
            if claude_wrapper
                && error.get("message").and_then(Value::as_str) == Some("Internal error")
                && error
                    .pointer("/data/details")
                    .and_then(Value::as_str)
                    .is_some_and(|details| {
                        wrapper_runtime_missing(details) || wrapper_override_missing(details)
                    }) =>
        {
            ProviderDiagnostic::RuntimeUnavailable
        }
        _ => ProviderDiagnostic::HandshakeRejected,
    };
    ProviderFailure::new(
        if diagnostic == ProviderDiagnostic::AuthenticationRequired {
            ErrorCode::ProviderUnavailable
        } else {
            ErrorCode::ProviderFailed
        },
        ProviderStage::Initialize,
        diagnostic,
    )
}

fn wrapper_runtime_missing(message: &str) -> bool {
    let Some(platform) = message
        .strip_prefix("Claude native binary not found for ")
        .and_then(|rest| {
            rest.strip_suffix(
                ". Reinstall @anthropic-ai/claude-agent-sdk without --omit=optional, or set CLAUDE_CODE_EXECUTABLE.",
            )
        })
    else {
        return false;
    };
    // Match the fixed resolver error, never search arbitrary output. This slot
    // contains a platform token rather than a path or free text.
    matches!(
        platform,
        "win32-x64" | "win32-arm64" | "darwin-x64" | "darwin-arm64" | "linux-x64" | "linux-arm64"
    )
}

fn wrapper_override_missing(message: &str) -> bool {
    message.strip_prefix("Claude Code native binary not found at ")
        .and_then(|rest| rest.strip_suffix(". Please ensure Claude Code is installed via native installer or specify a valid path with options.pathToClaudeCodeExecutable."))
        .is_some_and(|path| !path.is_empty() && !path.chars().any(char::is_control))
}

/// Classify a turn-level provider error payload (ACP `session/prompt` error or
/// Codex `turn.error`) into a closed, content-free [`ProviderDiagnostic`].
/// Raw provider prose, stderr, and tokens never leave this function.
pub(crate) fn classify_turn_error(error: &Value) -> Option<ProviderDiagnostic> {
    let code = error
        .get("code")
        .and_then(Value::as_i64)
        .or_else(|| error.pointer("/data/status").and_then(Value::as_i64))
        .or_else(|| {
            error
                .pointer("/data/httpStatusCode")
                .and_then(Value::as_i64)
        })
        .or_else(|| error.get("httpStatusCode").and_then(Value::as_i64))
        .or_else(|| {
            error
                .pointer("/codexErrorInfo/httpConnectionFailed/httpStatusCode")
                .and_then(Value::as_i64)
        })
        .or_else(|| {
            error
                .pointer("/codexErrorInfo/responseTooManyRequests/httpStatusCode")
                .and_then(Value::as_i64)
        });
    if code == Some(-32000) || code == Some(401) {
        return Some(ProviderDiagnostic::AuthenticationRequired);
    }

    // Collect bounded structured fields inside the provider boundary for
    // closed-category matching only. Never return or log these strings.
    let mut fields = Vec::new();
    for pointer in [
        "/type",
        "/error/type",
        "/error/code",
        "/data/type",
        "/data/code",
        "/data/error/type",
        "/data/error/code",
        "/codexErrorInfo",
        "/message",
        "/data/message",
        "/data/details",
        "/additionalDetails",
    ] {
        if let Some(value) = error.pointer(pointer) {
            if let Some(text) = value.as_str() {
                fields.push(text.to_ascii_lowercase());
            } else if let Some(map) = value.as_object() {
                for key in map.keys() {
                    fields.push(key.to_ascii_lowercase());
                }
            }
        }
    }
    let has = |needles: &[&str]| {
        fields
            .iter()
            .any(|field| needles.iter().any(|needle| field.contains(needle)))
    };

    // Check billing/quota before generic rate limits because some providers
    // pair HTTP 429 with `insufficient_quota` or `usageLimitExceeded`.
    if code == Some(402)
        || has(&[
            "insufficient_quota",
            "quota_exceeded",
            "quota exceeded",
            "usagelimitexceeded",
            "usage_limit_exceeded",
            "credit balance",
            "out of credits",
            "insufficient_balance",
            "billing_hard_limit",
            "spending limit",
            "payment_required",
            "payment required",
        ])
    {
        return Some(ProviderDiagnostic::QuotaExceeded);
    }
    if code == Some(429)
        || has(&[
            "rate_limit",
            "rate limit",
            "ratelimit",
            "too_many_requests",
            "too many requests",
            "responsetoomanyrequests",
        ])
    {
        return Some(ProviderDiagnostic::RateLimited);
    }
    if matches!(code, Some(503 | 529))
        || has(&[
            "overloaded",
            "service_unavailable",
            "service unavailable",
            "temporarily unavailable",
            "server_overloaded",
        ])
    {
        return Some(ProviderDiagnostic::ProviderOverloaded);
    }
    if has(&[
        "authentication_required",
        "authentication_error",
        "unauthorized",
        "unauthenticated",
        "invalid_api_key",
        "invalid api key",
        "not logged in",
        "please sign in",
        "sign in required",
    ]) {
        return Some(ProviderDiagnostic::AuthenticationRequired);
    }
    if has(&[
        "model_not_found",
        "model_unavailable",
        "unsupported_model",
        "invalid_model",
        "unknown model",
        "does not have access to model",
        "model is not supported",
    ]) {
        return Some(ProviderDiagnostic::ModelUnavailable);
    }
    if matches!(code, Some(408 | 504))
        || has(&[
            "deadline_exceeded",
            "timed out",
            "request timeout",
            "gateway timeout",
        ])
    {
        return Some(ProviderDiagnostic::Timeout);
    }
    None
}

#[cfg(test)]
mod tests;
