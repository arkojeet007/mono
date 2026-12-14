// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::messages::RunStats;
use serde::Deserialize;

#[derive(Default)]
pub(super) struct Fact {
    pub owner: String,
    pub workspace: String,
    pub bot: Option<String>,
    pub thread: Option<String>,
    pub routine: Option<String>,
    pub at: i64,
    pub generation: i64,
    pub outcome: String,
    pub source: usize,
    pub provider: Option<String>,
    pub account: Option<String>,
    pub model: Option<String>,
    pub active: Option<u64>,
    pub tokens: Option<CanonicalTokens>,
    pub api: Option<u64>,
    pub calls: Option<u64>,
    pub context: Option<(u64, u64)>,
    pub pages: u64,
    pub more: u64,
    pub tools: [MetricsTools; 7],
    pub named: Vec<(usize, String, MetricsTools)>,
    pub questions: [u64; 2],
    pub operations: [u64; 3],
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Details {
    run_stats: Option<RunStats>,
    provider: Option<String>,
    account: serde_json::Value,
    setup_failure: Option<serde_json::Value>,
    routine: Option<String>,
    routine_manual: bool,
}

fn outcome(state: &str, failed: bool) -> Option<&'static str> {
    match state {
        "answered" => Some("answered"),
        "interrupted" => Some("failed"),
        "stopped" | "needs_you" if failed => Some("failed"),
        "stopped" => Some("stopped"),
        _ => None,
    }
}

// ACP can report an MCP call as Other. Keep its original category but
// recognize structured tool identifiers. Never forward a path, command,
// argument list or arbitrary human-readable label.
pub(crate) fn operation(label: &str) -> Option<String> {
    if let Some(rest) = label.strip_prefix("mcp__") {
        let (server, method) = rest.split_once("__")?;
        let identifier = |s: &str| {
            !s.is_empty()
                && s.len() <= 64
                && !s.contains("__")
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        };
        if !identifier(server) || !identifier(method) {
            return None;
        }
        let server = match server {
            "koru_run" | "koru" | "koru_desktop" => "Koru",
            "treg" => "Treg",
            other => other.strip_prefix("claude_ai_").unwrap_or(other),
        };
        return Some(format!("{}/{}", server.replace('_', " "), method));
    }
    let name = label.split_whitespace().next()?;
    match name {
        "Read" | "Write" | "Edit" | "MultiEdit" | "Bash" | "PowerShell" | "ToolSearch"
        | "WebSearch" | "WebFetch" | "Grep" | "Glob" | "Task" | "Compact" | "SubagentHandback"
        | "Agent" | "TodoWrite" | "NotebookEdit" | "TaskCreate" | "TaskUpdate" | "TaskList"
        | "TaskGet" | "TaskOutput" | "Skill" => Some(name.into()),
        "grep" => Some("Grep".into()),
        _ => None,
    }
}

fn project_turn(r: &rusqlite::Row<'_>) -> Result<Option<Fact>, Error> {
    let state: String = r.get("state")?;
    let details: Details = serde_json::from_str(&r.get::<_, String>("details")?)
        .map_err(|_| Error::StorageUnavailable)?;
    let Some(outcome) = outcome(&state, details.setup_failure.is_some()) else {
        return Ok(None);
    };
    let mut f = Fact {
        owner: r.get("owner")?,
        workspace: r.get("workspace")?,
        bot: r.get("bot")?,
        thread: r.get("thread")?,
        at: r.get("created_at_ms")?,
        generation: r.get("generation")?,
        outcome: outcome.to_owned(),
        pages: r.get("pages")?,
        questions: [r.get("qa")?, r.get("qc")?],
        operations: [r.get("applied")?, r.get("refused")?, r.get("unresolved")?],
        ..Default::default()
    };
    let routine: Option<String> = r.get("rid")?;
    let manual = if state != "answered" && routine.is_some() && details.routine == routine {
        Some(details.routine_manual)
    } else {
        r.get::<_, Option<bool>>("manual")?
    };
    f.source = if let Some(manual) = manual.filter(|_| routine.is_some()) {
        f.routine = routine;
        if manual { 5 } else { 4 }
    } else if r.get("room")? {
        3
    } else if r.get("assigned")? {
        2
    } else if r.get("main_chat")? {
        0
    } else {
        1
    };
    let kind = details.account["kind"].as_str();
    if kind == Some("managed") {
        f.account = details.account["id"]
            .as_str()
            .and_then(sanitize_metrics_model)
            .filter(|s| !s.contains('/'));
    }
    if kind == Some("system_default") || f.account.is_some() {
        f.provider = details.provider.as_deref().and_then(sanitize_metrics_model);
        if f.provider.is_none() {
            f.account = None;
        }
    }
    if let Some(stats) = details.run_stats {
        f.active = Some(stats.active_ms);
        f.context = stats.context_usage;
        f.more = stats.tools_more.into();
        for tool in stats.tools {
            let k = TOOLS.iter().position(|k| *k == tool.kind).unwrap_or(6);
            let mut call = MetricsTools {
                calls: 1,
                duration_ms: tool.ms,
                succeeded: u64::from(tool.succeeded),
                ..Default::default()
            };
            if let Some(bytes) = tool.request_bytes {
                call.request_bytes.record(bytes, 1);
            }
            if let Some(bytes) = tool.result_bytes {
                call.result_bytes.record(bytes, 1);
            }
            f.tools[k].merge(&call);
            if let Some(name) = operation(&tool.label) {
                f.named.push((k, name, call));
            }
        }
        if let Some(usage) = stats.usage {
            let tokens = RunTokens {
                input: usage.input_tokens,
                output: usage.output_tokens,
                cache_read: usage.cached_input_tokens,
                cache_read_in_input: match usage.cached_input {
                    koru_session_protocol::CachedInputRelationship::Included => Some(true),
                    koru_session_protocol::CachedInputRelationship::Separate => Some(false),
                    koru_session_protocol::CachedInputRelationship::Undeclared => None,
                },
                cache_write: usage.cache_write_tokens,
                reasoning: usage.reasoning_tokens,
                model_calls: usage.model_calls,
                api_ms: usage.api_duration_ms,
                model: usage.model.map(|model| model.as_str().to_owned()),
            };
            f.tokens = canonical_token_accounting(&tokens);
            f.model = tokens.model.as_deref().and_then(sanitize_metrics_model);
            f.api = tokens.api_ms;
            f.calls = tokens.model_calls;
        }
    }
    Ok(Some(f))
}

/// The selected IDs come from the writer's purge set or a bounded read.
/// Aggregate each child independently. In particular the Bot that recorded
/// an intent may have had to retry it under a different executing lease.
pub(super) fn facts(
    c: &Connection,
    selection: &str,
    args: impl rusqlite::Params,
    mut consume: impl FnMut(Fact) -> Result<(), Error>,
) -> Result<(), Error> {
    // deliveries.turn is NOT NULL and unindexed. Build each membership set
    // once. Correlated probes rescan all deliveries per setup note and can
    // outlive the worker deadline when a busy workspace invalidates a read.
    // Text affinity on the extracted turn id lets SQLite index both joins.
    let sql=format!("WITH selected AS MATERIALIZED ({selection}),
    execution AS MATERIALIZED (
        SELECT CAST(COALESCE(json_extract(CAST(op.lease AS TEXT),'$.binding.turn.id'),tc.turn) AS TEXT) AS turn_id,
            op.scope,op.bot,op.thread,op.id,op.state
        FROM operations op LEFT JOIN tool_calls tc ON tc.binding=op.recorded_call
    ),
    pages AS (SELECT e.turn_id,COUNT(DISTINCT o.id) n FROM execution e JOIN outputs o
        ON (o.scope,o.bot,o.thread,o.operation)=(e.scope,e.bot,e.thread,e.id)
        WHERE o.kind='page' AND e.turn_id IN selected GROUP BY e.turn_id),
    ops AS (SELECT turn_id,SUM(state='applied') a,SUM(state='refused') r,SUM(state='unresolved') u
        FROM execution WHERE turn_id IN selected GROUP BY turn_id),
    qs AS (SELECT turn,SUM(state='answered') a,SUM(state='cancelled') c FROM questions WHERE turn IN selected GROUP BY turn),
    delivered AS (SELECT d.turn,ro.routine,MIN(ro.manual) manual FROM deliveries d
        JOIN delivery_obligations l ON l.delivery=d.id JOIN obligations ob ON ob.id=l.obligation
        JOIN routine_occurrences ro ON ro.message=ob.message JOIN turns t ON t.id=d.turn
        WHERE d.turn IN selected AND (d.state='accepted' OR
            (t.state<>'answered' AND d.state IN ('unknown','superseded') AND d.turn NOT IN
            (SELECT turn FROM deliveries WHERE state='accepted')))
        GROUP BY d.turn,ro.routine),
    replies AS (SELECT reply,routine,MIN(manual) manual FROM routine_occurrences WHERE reply IS NOT NULL GROUP BY reply,routine),
    notes AS (SELECT m.thread,m.accepted_at_ms stamp,t.id,COUNT(*) OVER(PARTITION BY m.thread,m.accepted_at_ms) peers
        FROM messages m JOIN turns t ON t.id=json_extract(CAST(m.payload AS TEXT),'$.references[0].turn') AND t.thread=m.thread
        WHERE m.kind='setup_note' AND json_extract(CAST(t.details AS TEXT),'$.setup_failure') IS NOT NULL
        AND json_extract(CAST(t.details AS TEXT),'$.routine') IS NULL),
    fallback AS (SELECT n.id,MIN(ro.manual) manual FROM notes n JOIN routines r ON r.thread=n.thread
        JOIN routine_occurrences ro ON ro.routine=r.id AND ro.updated_at_ms=n.stamp
        WHERE n.peers=1 AND ro.state='failed' AND ro.reason='setup' AND n.id IN selected
        AND n.id NOT IN (SELECT turn FROM deliveries) GROUP BY n.id)
    SELECT t.bot,t.thread,t.created_at_ms,t.generation,t.state,CAST(t.details AS TEXT) details,
        COALESCE(b.owner,rf.owner) owner,COALESCE(json_extract(CAST(b.access AS TEXT),'$.workspace'),rf.workspace_id) workspace,
        rf.thread IS NOT NULL room,a.thread IS NOT NULL assigned,h.kind='main' main_chat,
        r.id rid,CASE WHEN t.state='answered' THEN COALESCE(MIN(rep.manual,d.manual),rep.manual,d.manual)
             WHEN t.reply_message IS NULL THEN COALESCE(f.manual,d.manual) ELSE d.manual END manual,
        COALESCE(p.n,0) pages,COALESCE(q.a,0) qa,COALESCE(q.c,0) qc,
        COALESCE(o.a,0) applied,COALESCE(o.r,0) refused,COALESCE(o.u,0) unresolved
    FROM selected s JOIN turns t ON t.id=s.id JOIN threads h ON h.id=t.thread
    LEFT JOIN bots b ON b.id=t.bot LEFT JOIN room_floor rf ON rf.thread=t.thread
    LEFT JOIN thread_assignments a ON a.thread=t.thread
    LEFT JOIN routines r ON r.thread=t.thread AND r.bot=t.bot
    LEFT JOIN delivered d ON d.turn=t.id AND d.routine=r.id LEFT JOIN replies rep ON rep.reply=t.reply_message AND rep.routine=r.id
    LEFT JOIN fallback f ON f.id=t.id LEFT JOIN pages p ON p.turn_id=t.id
    LEFT JOIN qs q ON q.turn=t.id LEFT JOIN ops o ON o.turn_id=t.id WHERE COALESCE(a.draft,0)=0");
    let mut stmt = c.prepare(&sql)?;
    let mut rows = stmt.query(args)?;
    while let Some(row) = rows.next()? {
        if let Some(f) = project_turn(row)? {
            consume(f)?;
        }
    }
    Ok(())
}
