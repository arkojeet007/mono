// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::membership::bot_workspace;
use std::collections::BTreeMap;

fn add(counts: &mut MetricsLiveCounts, state: &str, n: u32) {
    match state {
        "running" => counts.running += n,
        "failed" => counts.failed_start += n,
        "needs_you" => counts.needs_you += n,
        _ => counts.queued += n,
    }
}
pub(crate) fn live(
    c: &Connection,
    who: &Person,
    r: &MetricsLiveRequest,
    boot: Uuid,
    rev: u64,
    slots: (u32, u32),
    now: i64,
) -> Result<MetricsLiveSnapshot, Error> {
    if r.visible_bots.len() > 64 {
        return Err(Error::InvalidRequest);
    }
    let ws = r.workspace.as_uuid().to_string();
    let f = query::authorize(c, who, &ws, r.scope)?;
    let mut visible: BTreeMap<_, _> = r
        .visible_bots
        .iter()
        .map(|id| (id.to_storage(), (*id, MetricsLiveCounts::default())))
        .collect();
    let mut workspace = MetricsLiveCounts::default();
    let mut scoped = MetricsLiveCounts::default();
    let mut stmt=c.prepare(concat!("WITH owned AS (SELECT id FROM bots WHERE owner=?1
        AND ", bot_workspace!(available "access", "?2"), " AND lifecycle='active'),
        work AS (SELECT t.bot,t.thread,CASE WHEN t.state='needs_you' AND json_extract(CAST(t.details AS TEXT),'$.setup_failure') IS NOT NULL
            THEN 'failed' ELSE t.state END state FROM turns t WHERE t.bot IN owned AND t.state IN ('needs_you','running','parked','queued')
        UNION ALL SELECT i.bot,i.thread,'queued' FROM inbox i JOIN obligations o ON o.id=i.id
            LEFT JOIN routine_occurrences ro ON ro.message=i.message
            WHERE i.bot IN owned AND o.state='owed' AND (ro.deadline_ms IS NULL OR ro.deadline_ms>?3))
        SELECT bot,state,(?4 IS NULL OR bot=?4) AND (?5 IS NULL OR thread=?5) selected,count(*)
        FROM work GROUP BY bot,state,selected"))?;
    let mut rows = stmt.query(params![who.owner, ws, now, f.bot, f.thread])?;
    while let Some(row) = rows.next()? {
        let bot: String = row.get(0)?;
        let state: String = row.get(1)?;
        let n = row.get(3)?;
        add(&mut workspace, &state, n);
        if row.get(2)? {
            add(&mut scoped, &state, n);
            if let Some((_, v)) = visible.get_mut(&bot) {
                add(v, &state, n);
            }
        }
    }
    let (awake_workers,next_due_ms,deadline):(u32,Option<i64>,Option<i64>)=c.query_row(concat!("WITH owned AS
        (SELECT id FROM bots WHERE owner=?1 AND ", bot_workspace!(available "access", "?2"), " AND lifecycle='active')
        SELECT (SELECT count(*) FROM workers WHERE bot IN owned),
        (SELECT MIN(next_due_ms) FROM routines WHERE enabled=1 AND deleted_at_ms IS NULL AND bot IN owned AND next_due_ms>?3),
        (SELECT MIN(o.deadline_ms) FROM routine_occurrences o JOIN routines r ON r.id=o.routine
            WHERE o.state='queued' AND r.bot IN owned AND o.deadline_ms>?3)"),params![who.owner,ws,now],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    let next_expiry_ms = next_due_ms.into_iter().chain(deadline).min();
    Ok(MetricsLiveSnapshot {
        engine_boot: boot,
        metrics_live_rev: rev,
        live_seq: r.live_seq,
        next_expiry_ms,
        workspace,
        scoped,
        device_slots: slots.0,
        occupied: slots.1,
        awake_workers,
        next_due_ms,
        visible: visible.into_values().collect(),
    })
}
