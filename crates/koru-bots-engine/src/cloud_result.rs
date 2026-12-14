// SPDX-License-Identifier: MPL-2.0
//! Temporary successful Routine results for the single-Bot qualification guest.
//! Only the engine knows the delivery, the launch identity and elapsed time.
use crate::messages::{MAX_TOOL_TIMES, RunStats, ToolTime};
use crate::metrics::sanitize_metrics_model;
use koru_session_protocol::{AgentUsage, CachedInputRelationship};
use serde::Deserialize;
use std::io;
use uuid::Uuid;

#[cfg(test)]
mod tests;

pub(super) const LIMIT: usize = 128 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultFrame {
    work: Uuid,
    reply: String,
    usage: Option<AgentUsage>,
    tools: Vec<ToolTime>,
    tools_more: u32,
    requested_model: Option<String>,
    context_usage: Option<(u64, u64)>,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unconfirmed Routine result")
}

pub(super) fn decode(id: Uuid, bytes: &[u8]) -> io::Result<(String, RunStats)> {
    if bytes.len() > LIMIT {
        return Err(invalid());
    }
    // RunStats types are deliberately extensible on disk. The temporary
    // worker pipe accepts a narrower set of fields, including nested ones.
    let mut raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if let Some(usage) = raw.get_mut("usage").and_then(|u| u.as_object_mut()) {
        if usage.keys().any(|key| {
            !matches!(
                key.as_str(),
                "input_tokens"
                    | "output_tokens"
                    | "cached_input_tokens"
                    | "cached_input"
                    | "cache_write_tokens"
                    | "reasoning_tokens"
                    | "model_calls"
                    | "api_duration_ms"
                    | "model"
            )
        }) {
            return Err(invalid());
        }
        if usage
            .get("model")
            .and_then(|v| v.as_str())
            .is_some_and(|m| sanitize_metrics_model(m).is_none())
        {
            usage.remove("model");
        }
    }
    if let Some(tools) = raw.get("tools").and_then(|v| v.as_array())
        && tools
            .iter()
            .filter_map(|v| v.as_object())
            .flat_map(|t| t.keys())
            .any(|key| {
                !matches!(
                    key.as_str(),
                    "label" | "kind" | "ms" | "succeeded" | "request_bytes" | "result_bytes"
                )
            })
    {
        return Err(invalid());
    }
    let mut f: ResultFrame = serde_json::from_value(raw).map_err(|_| invalid())?;
    f.requested_model = f
        .requested_model
        .as_deref()
        .and_then(sanitize_metrics_model);
    if f.work != id
        || id.is_nil()
        || f.reply.trim().is_empty()
        || f.reply.len() > 16384
        || f.tools.len() > MAX_TOOL_TIMES
        || (f.tools_more != 0 && f.tools.len() != MAX_TOOL_TIMES)
        || f.tools_more > 2048
        || f.context_usage.is_some_and(|(_, size)| size == 0)
    {
        return Err(invalid());
    }
    for t in &f.tools {
        // This bridge admits only the restricted browser and discovery events.
        // A display title or raw CLI argument is never an operation name.
        if !matches!(t.kind.as_str(), "other" | "web_search" | "mcp_tool")
            || !t.label.is_empty()
                && (t.label.chars().any(char::is_whitespace)
                    || crate::metrics::project::operation(&t.label).is_none())
            || t.ms > 120_000
            || t.request_bytes.is_some_and(|n| n > 1_048_576)
            || t.result_bytes.is_some_and(|n| n > 1_048_576)
        {
            return Err(invalid());
        }
    }
    if let Some(u) = &f.usage
        && (matches!(u.cached_input, CachedInputRelationship::Separate)
            || (u.cached_input == CachedInputRelationship::Included
                && matches!((u.input_tokens,u.cached_input_tokens), (Some(n),Some(c)) if c > n))
            || matches!((u.output_tokens,u.reasoning_tokens), (Some(n),Some(r)) if r > n)
            || [
                u.input_tokens,
                u.output_tokens,
                u.cached_input_tokens,
                u.cache_write_tokens,
                u.reasoning_tokens,
                u.model_calls,
                u.api_duration_ms,
            ]
            .into_iter()
            .flatten()
            .any(|n| n > i64::MAX as u64))
    {
        return Err(invalid());
    }
    Ok((
        f.reply.trim().to_owned(),
        RunStats {
            usage: f.usage,
            tools: f.tools,
            tools_more: f.tools_more,
            requested_model: f.requested_model,
            context_usage: f.context_usage,
            ..Default::default()
        },
    ))
}

fn sum(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    a?.checked_add(b?).filter(|n| *n <= i64::MAX as u64)
}

fn merge_usage(a: Option<AgentUsage>, b: Option<AgentUsage>) -> Option<AgentUsage> {
    let (a, b) = (a?, b?);
    // Never turn partial coverage into a reported total. Incompatible cache
    // conventions cannot be combined without changing the meaning of input.
    let same = a.cached_input == b.cached_input;
    Some(AgentUsage {
        input_tokens: same.then(|| sum(a.input_tokens, b.input_tokens)).flatten(),
        output_tokens: sum(a.output_tokens, b.output_tokens),
        cached_input_tokens: sum(a.cached_input_tokens, b.cached_input_tokens),
        cached_input: if same {
            a.cached_input
        } else {
            CachedInputRelationship::Undeclared
        },
        cache_write_tokens: sum(a.cache_write_tokens, b.cache_write_tokens),
        reasoning_tokens: sum(a.reasoning_tokens, b.reasoning_tokens),
        model_calls: sum(a.model_calls, b.model_calls),
        api_duration_ms: sum(a.api_duration_ms, b.api_duration_ms),
        model: if a.model == b.model { a.model } else { None },
    })
}

pub(super) fn combine(
    items: Vec<(String, RunStats)>,
    active_ms: u64,
) -> Option<(String, RunStats)> {
    let mut items = items.into_iter();
    let (mut body, mut stats) = items.next()?;
    stats.active_ms = active_ms;
    for (reply, mut next) in items {
        if body.len() + 1 + reply.len() > crate::limits::MAX_PAYLOAD_BYTES {
            return None;
        }
        body.push('\n');
        body.push_str(&reply);
        stats.usage = merge_usage(stats.usage.take(), next.usage);
        stats.context_usage = next.context_usage;
        if stats.requested_model != next.requested_model {
            stats.requested_model = None;
        }
        let left = MAX_TOOL_TIMES - stats.tools.len();
        stats.tools_more = stats
            .tools_more
            .saturating_add(next.tools_more)
            .saturating_add(next.tools.len().saturating_sub(left) as u32);
        next.tools.truncate(left);
        stats.tools.extend(next.tools);
    }
    // Leave room for the turn identifiers, command and JSON object keys.
    let size = serde_json::to_vec(&(&body, &stats)).ok()?.len();
    (size <= crate::limits::MAX_PAYLOAD_BYTES - 1024).then_some((body, stats))
}
