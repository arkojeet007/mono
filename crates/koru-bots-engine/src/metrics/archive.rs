// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::membership::bot_workspace;
use rusqlite::Transaction;

/// Called inside the deletion transaction. A failure rolls back both the
/// deletion and any new archive rows, including changes to surviving links.
pub(crate) fn archive_departing(
    tx: &Transaction<'_>,
    deleted_bot: Option<Uuid>,
) -> Result<(), Error> {
    let bot = deleted_bot.map(|b| b.to_string());
    tx.execute(
        "UPDATE metrics_retained_turns SET surviving_bot=NULL WHERE surviving_bot=?1",
        [&bot],
    )?;
    tx.execute(
        "UPDATE metrics_retained_routine_runs SET surviving_bot=NULL WHERE surviving_bot=?1",
        [&bot],
    )?;
    tx.execute("UPDATE metrics_retained_turns SET surviving_thread=NULL WHERE surviving_thread IN purge_threads",[])?;
    let departing = tx
        .prepare("SELECT id FROM purge_threads")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<std::collections::HashSet<String>, _>>()?;
    let mut insert=tx.prepare("INSERT INTO metrics_retained_turns(
        id,owner,workspace,surviving_bot,surviving_thread,created_at_ms,turn_generation,outcome,
        work_source,provider,account_kind,account_id,model,active_ms,usage_reported,total_tokens,
        uncached_input_tokens,cache_read_tokens,cache_write_tokens,output_non_reasoning_tokens,
        reasoning_tokens,unsplit_input_tokens,unsplit_output_tokens,cache_split_known,
        reasoning_split_known,api_duration_ms,model_calls,context_used,context_size,page_outputs,
        tools_more,questions_answered,questions_cancelled,operations_applied,operations_refused,
        operations_unresolved
        ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33,?34,?35,?36)")?;
    facts(tx, "SELECT id FROM purge_turns", [], |mut f| {
        if f.bot == bot {
            f.bot = None;
        }
        if f.thread.as_ref().is_some_and(|id| departing.contains(id)) {
            f.thread = None;
        }
        let id = Uuid::new_v4().to_string();
        let kind = if f.provider.is_none() {
            "unknown"
        } else if f.account.is_some() {
            "managed"
        } else {
            "system_default"
        };
        let n = f.tokens.unwrap_or_default();
        insert.execute(params![
            id,
            f.owner,
            f.workspace,
            f.bot,
            f.thread,
            f.at,
            f.generation,
            f.outcome,
            SOURCES[f.source],
            f.provider,
            kind,
            f.account,
            f.model,
            f.active,
            f.tokens.is_some(),
            f.tokens.map(|t| t.total),
            n.uncached_input,
            n.cache_read,
            n.cache_write,
            n.output_non_reasoning,
            n.reasoning,
            n.unsplit_input,
            n.unsplit_output,
            n.cache_split_known,
            n.reasoning_split_known,
            f.api,
            f.calls,
            f.context.map(|v| v.0),
            f.context.map(|v| v.1),
            f.pages,
            f.more,
            f.questions[0],
            f.questions[1],
            f.operations[0],
            f.operations[1],
            f.operations[2]
        ])?;
        for (k, t) in TOOLS.iter().zip(f.tools) {
            if t.calls > 0 {
                tx.execute(
                    "INSERT INTO metrics_retained_turn_tools VALUES(?1,?2,?3,?4,?5)",
                    params![id, k, t.calls, t.succeeded, t.duration_ms],
                )?;
            }
        }
        Ok(())
    })?;
    tx.execute(concat!("INSERT INTO metrics_retained_routine_runs
        SELECT lower(hex(randomblob(16))),b.owner,", bot_workspace!(home "b.access"), ",
        CASE WHEN r.bot=?1 THEN NULL ELSE r.bot END,o.occurrence_ms,o.manual,o.state
        FROM routine_occurrences o JOIN routines r ON r.id=o.routine JOIN bots b ON b.id=r.bot
        WHERE o.state IN ('answered','failed','missed','skipped','cancelled')
        AND (r.bot=?1 OR r.thread IN purge_threads OR o.message IN purge_messages OR o.reply IN purge_messages OR o.card IN purge_messages)"),[bot])?;
    Ok(())
}

pub(super) fn retained(
    c: &Connection,
    args: impl rusqlite::Params,
    mut consume: impl FnMut(Fact) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut stmt=c.prepare("SELECT * FROM metrics_retained_turns WHERE owner=?1 AND workspace=?2
        AND created_at_ms>=?3 AND created_at_ms<?4 AND (?5 IS NULL OR surviving_bot=?5) AND (?6 IS NULL OR surviving_thread=?6)")?;
    let mut tools=c.prepare("SELECT tool_kind,calls,succeeded,duration_ms FROM metrics_retained_turn_tools WHERE retained_turn_id=?1")?;
    let mut rows = stmt.query(args)?;
    while let Some(r) = rows.next()? {
        let source: String = r.get("work_source")?;
        let mut f = Fact {
            bot: r.get("surviving_bot")?,
            thread: r.get("surviving_thread")?,
            at: r.get("created_at_ms")?,
            generation: r.get("turn_generation")?,
            outcome: r.get("outcome")?,
            source: SOURCES
                .iter()
                .position(|s| *s == source)
                .ok_or(Error::StorageUnavailable)?,
            provider: r.get("provider")?,
            account: r.get("account_id")?,
            model: r.get("model")?,
            active: r.get("active_ms")?,
            tokens: if r.get("usage_reported")? {
                Some(CanonicalTokens {
                    total: r.get("total_tokens")?,
                    uncached_input: r.get("uncached_input_tokens")?,
                    cache_read: r.get("cache_read_tokens")?,
                    cache_write: r.get("cache_write_tokens")?,
                    output_non_reasoning: r.get("output_non_reasoning_tokens")?,
                    reasoning: r.get("reasoning_tokens")?,
                    unsplit_input: r.get("unsplit_input_tokens")?,
                    unsplit_output: r.get("unsplit_output_tokens")?,
                    cache_split_known: r.get("cache_split_known")?,
                    reasoning_split_known: r.get("reasoning_split_known")?,
                })
            } else {
                None
            },
            api: r.get("api_duration_ms")?,
            calls: r.get("model_calls")?,
            context: r
                .get::<_, Option<u64>>("context_used")?
                .zip(r.get("context_size")?),
            pages: r.get("page_outputs")?,
            more: r.get("tools_more")?,
            questions: [r.get("questions_answered")?, r.get("questions_cancelled")?],
            operations: [
                r.get("operations_applied")?,
                r.get("operations_refused")?,
                r.get("operations_unresolved")?,
            ],
            ..Default::default()
        };
        let mut children = tools.query([r.get::<_, String>("id")?])?;
        while let Some(t) = children.next()? {
            let kind: String = t.get(0)?;
            let k = TOOLS
                .iter()
                .position(|s| *s == kind)
                .ok_or(Error::StorageUnavailable)?;
            f.tools[k] = MetricsTools {
                calls: t.get(1)?,
                succeeded: t.get(2)?,
                duration_ms: t.get(3)?,
                ..Default::default()
            };
        }
        consume(f)?;
    }
    Ok(())
}
