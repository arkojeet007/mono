// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::membership::bot_workspace;
use crate::person::Query;
use koru_time_zone::{SystemZone, ZoneRules};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) struct Snapshot {
    pub overview: MetricsOverview,
    pub bots: Vec<MetricsBotRow>,
    pub routines: Vec<MetricsRoutineRow>,
}

#[derive(Default)]
pub(super) struct Filter {
    pub bot: Option<String>,
    pub thread: Option<String>,
    pub routine: Option<String>,
    pub title: Option<String>,
}

pub(super) fn authorize(
    c: &Connection,
    who: &Person,
    ws: &str,
    scope: MetricsScope,
) -> Result<Filter, Error> {
    if who.sender.is_empty() || who.owner.is_empty() {
        return Err(Error::Unauthenticated);
    }
    let mut f = Filter::default();
    let (sql, id) = match scope {
        MetricsScope::Workspace => return Ok(f),
        MetricsScope::Bot(id) => {
            f.bot = Some(id.to_storage());
            (
                concat!(
                    "SELECT b.name,NULL,NULL FROM bots b WHERE b.owner=?1 AND ",
                    bot_workspace!(available "b.access", "?2"),
                    " AND b.id=?3"
                ),
                id.to_storage(),
            )
        }
        MetricsScope::Routine(id) => {
            f.routine = Some(id.to_storage());
            (
                concat!(
                    "SELECT r.name,r.thread,r.bot FROM routines r JOIN bots b ON b.id=r.bot
             WHERE b.owner=?1 AND ",
                    bot_workspace!(available "b.access", "?2"),
                    " AND r.id=?3 AND r.deleted_at_ms IS NULL"
                ),
                id.to_storage(),
            )
        }
        MetricsScope::Thread(id) => {
            crate::messages::authorize_thread(c, who, id.as_uuid())?;
            (concat!("SELECT COALESCE(NULLIF(t.title,''),b.name),t.id,NULL FROM threads t LEFT JOIN bots b ON b.id=t.bot
             LEFT JOIN room_floor rf ON rf.thread=t.id WHERE COALESCE(b.owner,rf.owner)=?1
             AND ", bot_workspace!(available_or_room "?2"), " AND t.id=?3"),id.to_storage())
        }
    };
    let (title, thread, bot) = c
        .query_row(sql, params![who.owner, ws, id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?
        .ok_or(Error::NotAllowed)?;
    f.title = title;
    f.thread = thread;
    f.bot = f.bot.or(bot);
    Ok(f)
}

fn record(t: &mut MetricsTotals, f: &Fact) {
    t.turns += 1;
    match f.outcome.as_str() {
        "answered" => t.answered += 1,
        "stopped" => t.stopped += 1,
        _ => t.failed += 1,
    }
    if let Some(n) = f.tokens {
        t.tokens = t.tokens.saturating_add(n.total);
        t.usage_reported_turns += 1;
    }
    if let Some(ms) = f.active {
        t.measured_turns += 1;
        t.active_ms = t.active_ms.saturating_add(ms);
    }
    t.pages += f.pages;
}

fn uuid(s: &str) -> Result<Uuid, Error> {
    Uuid::parse_str(s).map_err(|_| Error::StorageUnavailable)
}
fn bot_row(subtotal: MetricsSubtotal) -> MetricsBotRow {
    MetricsBotRow {
        bot_id: None,
        name: None,
        avatar: None,
        provider: None,
        model: None,
        subtotal: Some(subtotal),
        totals: Default::default(),
        last_context: None,
    }
}
fn routine_row(subtotal: MetricsSubtotal) -> MetricsRoutineRow {
    MetricsRoutineRow {
        routine_id: None,
        thread_id: None,
        bot_id: None,
        name: None,
        bot_name: None,
        bot_avatar: None,
        recurrence: None,
        enabled: false,
        next_due_ms: None,
        subtotal: Some(subtotal),
        totals: Default::default(),
        firings: Default::default(),
    }
}

struct Run {
    routine: Option<String>,
    at: i64,
    manual: bool,
    state: String,
}
fn firing(counts: &mut MetricsFiringCounts, r: &Run) {
    match r.state.as_str() {
        "answered" => counts.answered += 1,
        "failed" => counts.failed += 1,
        "missed" => counts.missed += 1,
        "skipped" => counts.skipped += 1,
        _ => counts.cancelled += 1,
    }
    counts.manual += u64::from(r.manual);
}

// Split each turn once, across every category and even calls whose timing
// was omitted. Give out whole-token remainders in category order so purging
// operation names cannot change category totals.
fn record_tools(f: &mut Fact, details: &mut [BTreeMap<String, MetricsTools>; 7]) {
    let calls = f.more + f.tools.iter().map(|t| t.calls).sum::<u64>();
    let mut next = [0; 7];
    if let Some(usage) = f.tokens
        && calls > 0
    {
        let assign = |tool: &mut MetricsTools, start: u64| {
            let split = |total: u64| {
                (total / calls) * tool.calls + (total % calls).saturating_sub(start).min(tool.calls)
            };
            tool.estimated_tokens.record(split(usage.total), tool.calls);
            if usage.cache_split_known {
                tool.estimated_cache_reads
                    .record(split(usage.cache_read), tool.calls);
            }
        };
        let mut start = 0;
        for (tool, offset) in f.tools.iter_mut().zip(&mut next) {
            *offset = start;
            assign(tool, start);
            start += tool.calls;
        }
        for (i, _, call) in &mut f.named {
            assign(call, next[*i]);
            next[*i] += 1;
        }
    }
    for (i, name, call) in std::mem::take(&mut f.named) {
        details[i].entry(name).or_default().merge(&call);
    }
}

// Bound the response after aggregation so a slow operation still surfaces
// when its first call comes late in the period. Ties retain name order.
fn slowest_tools(group: BTreeMap<String, MetricsTools>) -> BTreeMap<String, MetricsTools> {
    const LIMIT: usize = 64;
    if group.len() <= LIMIT {
        return group;
    }
    let mut rows: Vec<_> = group.into_iter().collect();
    rows.sort_by_key(|(_, t)| std::cmp::Reverse(t.duration_ms));
    rows.into_iter().take(LIMIT).collect()
}

pub(crate) fn history(
    c: &Connection,
    who: &Person,
    req: &MetricsRequest,
    boot: Uuid,
    rev: u64,
    zone: &SystemZone,
) -> Result<Snapshot, Error> {
    let ws = req.workspace.as_uuid().to_string();
    let filter = authorize(c, who, &ws, req.scope)?;
    let mut win = window::resolve(zone, req.range, req.window, req.window)?;
    let start = if req.range == MetricsRange::AllTime {
        0
    } else {
        win.edges[0]
    };
    let end = *win.edges.last().unwrap();
    let args = params![who.owner, ws, start, end, filter.bot, filter.thread];
    let mut work = Vec::new();
    let mut tool_details: [BTreeMap<String, MetricsTools>; 7] = Default::default();
    let sql = concat!("SELECT t.id FROM turns t JOIN bots b ON b.id=t.bot
        WHERE b.owner=?1 AND ", bot_workspace!(available "b.access", "?2"), "
        AND t.created_at_ms>=?3 AND t.created_at_ms<?4 AND (?5 IS NULL OR t.bot=?5) AND (?6 IS NULL OR t.thread=?6)");
    facts(c, sql, args, |mut f| {
        if filter.routine.is_none() || filter.routine == f.routine {
            record_tools(&mut f, &mut tool_details);
            work.push(f);
        }
        Ok(())
    })?;
    if filter.routine.is_none() {
        archive::retained(c, args, |mut f| {
            record_tools(&mut f, &mut tool_details);
            work.push(f);
            Ok(())
        })?;
    }
    let runs=c.prepare(concat!("SELECT r.id,o.occurrence_ms,o.manual,o.state FROM routine_occurrences o
        JOIN routines r ON r.id=o.routine JOIN bots b ON b.id=r.bot
        WHERE b.owner=?1 AND ", bot_workspace!(available "b.access", "?2"), " AND o.occurrence_ms>=?3 AND o.occurrence_ms<?4
        AND (?5 IS NULL OR r.bot=?5) AND (?6 IS NULL OR r.thread=?6)
        AND o.state IN ('answered','failed','missed','skipped','cancelled')
        UNION ALL SELECT NULL,occurrence_ms,manual,state FROM metrics_retained_routine_runs
        WHERE owner=?1 AND workspace=?2 AND occurrence_ms>=?3 AND occurrence_ms<?4 AND (?5 IS NULL OR surviving_bot=?5) AND ?6 IS NULL"))?
        .query_map(args,|r|Ok(Run{routine:r.get(0)?,at:r.get(1)?,manual:r.get(2)?,state:r.get(3)?}))?.collect::<Result<Vec<_>,_>>()?;
    let first = work
        .iter()
        .map(|f| f.at)
        .chain(runs.iter().map(|r| r.at))
        .min();
    if req.range == MetricsRange::AllTime {
        win = window::resolve(zone, req.range, req.window, first.unwrap_or(req.window))?;
    }
    let mut bots = BTreeMap::new();
    let mut stmt=c.prepare(concat!("SELECT b.id,b.name,b.avatar,json_extract(CAST(b.settings AS TEXT),'$.provider'),
        json_extract(CAST(b.settings AS TEXT),'$.selection.model') FROM bots b WHERE b.owner=?1
        AND ", bot_workspace!(available "b.access", "?2"), " AND b.lifecycle='active' AND (?3 IS NULL OR b.id=?3)
        AND (?4 IS NULL OR EXISTS(SELECT 1 FROM participants p WHERE p.thread=?4 AND p.participant=b.id AND p.kind='bot'))"))?;
    let mut rows = stmt.query(params![who.owner, ws, filter.bot, filter.thread])?;
    while let Some(r) = rows.next()? {
        let key: String = r.get(0)?;
        bots.insert(
            key.clone(),
            MetricsBotRow {
                bot_id: Some(BotId::from_uuid(uuid(&key)?)),
                name: r.get(1)?,
                avatar: r.get(2)?,
                provider: r.get(3)?,
                model: r
                    .get::<_, Option<String>>(4)?
                    .as_deref()
                    .and_then(sanitize_metrics_model),
                subtotal: None,
                totals: Default::default(),
                last_context: None,
            },
        );
    }
    let mut routines = BTreeMap::new();
    let mut stmt=c.prepare(concat!("SELECT r.id,r.bot,r.thread,r.name,b.name,b.avatar,r.recurrence,r.enabled,r.next_due_ms,r.deleted_at_ms
        FROM routines r JOIN bots b ON b.id=r.bot WHERE b.owner=?1 AND ", bot_workspace!(available "b.access", "?2"), "
        AND (?3 IS NULL OR r.bot=?3) AND (?4 IS NULL OR r.thread=?4)"))?;
    let mut rows = stmt.query(params![who.owner, ws, filter.bot, filter.thread])?;
    let mut show_routines = filter.thread.is_none();
    while let Some(r) = rows.next()? {
        show_routines = true;
        if r.get::<_, Option<i64>>(9)?.is_some() {
            continue;
        }
        let key: String = r.get(0)?;
        let bot: String = r.get(1)?;
        routines.insert(
            key.clone(),
            MetricsRoutineRow {
                routine_id: Some(koru_delegate_core::ScheduleId::from_uuid(uuid(&key)?)),
                thread_id: Some(koru_ai_core::ChatId::from_uuid(uuid(
                    &r.get::<_, String>(2)?,
                )?)),
                bot_id: Some(BotId::from_uuid(uuid(&bot)?)),
                name: r.get(3)?,
                bot_name: r.get(4)?,
                bot_avatar: r.get(5)?,
                recurrence: serde_json::from_slice(&r.get::<_, Vec<u8>>(6)?).ok(),
                enabled: r.get(7)?,
                next_due_ms: r.get(8)?,
                subtotal: None,
                totals: Default::default(),
                firings: Default::default(),
            },
        );
    }
    let activity = vec![MetricsActivity::default(); win.edges.len() - 1];
    let snapshot = MetricsSnapshotIdentity {
        engine_boot: boot,
        metrics_rev: rev,
        workspace: req.workspace,
        scope: req.scope,
        range: req.range,
        window: win,
    };
    let mut o = MetricsOverview {
        snapshot,
        scope_title: filter.title,
        bot_count: bots.len() as u64,
        next_window_expiry_ms: if req.range == MetricsRange::Day {
            first.map(|at| at + window::DAY + 1)
        } else {
            Some(end)
        },
        totals: Default::default(),
        mix: Default::default(),
        activity,
        active_days: 0,
        api_ms: 0,
        api_measured_turns: 0,
        model_calls: 0,
        sources: [0; 6],
        tools: Default::default(),
        tool_details: tool_details.map(slowest_tools),
        tools_more: 0,
        questions_answered: 0,
        questions_cancelled: 0,
        operations_applied: 0,
        operations_refused: 0,
        operations_unresolved: 0,
        firings: Default::default(),
        show_routines,
        by_provider_account: vec![],
    };
    let mut inactive = bot_row(MetricsSubtotal::Inactive);
    let mut deleted = bot_row(MetricsSubtotal::Deleted);
    let mut soft = routine_row(MetricsSubtotal::Inactive);
    let mut gone = routine_row(MetricsSubtotal::Deleted);
    let mut days = BTreeSet::new();
    let mut accounts = BTreeMap::new();
    let mut last = BTreeMap::new();
    for f in work {
        record(&mut o.totals, &f);
        o.sources[f.source] += 1;
        let i = o
            .snapshot
            .window
            .edges
            .partition_point(|&at| at <= f.at)
            .saturating_sub(1);
        if let Some(a) = o.activity.get_mut(i) {
            a.turns += 1;
            a.tokens += f.tokens.unwrap_or_default().total;
        }
        days.insert(zone.wall_of(f.at).date());
        let b = match &f.bot {
            None => &mut deleted,
            Some(id) => bots.get_mut(id).unwrap_or(&mut inactive),
        };
        record(&mut b.totals, &f);
        if let (Some(id), Some((used, size))) = (b.bot_id, f.context.filter(|(_, size)| *size > 0))
        {
            let rank = (f.at, f.generation, used, size);
            if last.get(&id).is_none_or(|v| rank > *v) {
                last.insert(id, rank);
                b.last_context = f.context;
            }
        }
        if f.source >= 4 {
            let row = match &f.routine {
                Some(id) => routines.get_mut(id).unwrap_or(&mut soft),
                None => &mut gone,
            };
            record(&mut row.totals, &f);
        }
        let (totals, ids) = accounts
            .entry((f.provider.clone(), f.account.clone()))
            .or_insert_with(|| (MetricsTotals::default(), BTreeSet::new()));
        record(totals, &f);
        if let Some(id) = f.bot {
            ids.insert(id);
        }
        if let Some(n) = f.tokens {
            let m = &mut o.mix;
            m.uncached_input += n.uncached_input;
            m.cache_read += n.cache_read;
            m.cache_write += n.cache_write;
            m.output_non_reasoning += n.output_non_reasoning;
            m.reasoning += n.reasoning;
            m.unsplit_input += n.unsplit_input;
            m.unsplit_output += n.unsplit_output;
            m.cache_split_reported_turns += u64::from(n.cache_split_known);
            m.reasoning_split_reported_turns += u64::from(n.reasoning_split_known);
        }
        o.api_ms += f.api.unwrap_or_default();
        o.api_measured_turns += u64::from(f.api.is_some());
        o.model_calls += f.calls.unwrap_or_default();
        o.questions_answered += f.questions[0];
        o.questions_cancelled += f.questions[1];
        o.operations_applied += f.operations[0];
        o.operations_refused += f.operations[1];
        o.operations_unresolved += f.operations[2];
        o.tools_more += f.more;
        for (dest, t) in o.tools.iter_mut().zip(f.tools) {
            dest.merge(&t);
        }
    }
    for r in runs {
        let row = match &r.routine {
            Some(id) => routines.get_mut(id).unwrap_or(&mut soft),
            None => &mut gone,
        };
        firing(&mut row.firings, &r);
        firing(&mut o.firings, &r);
    }
    o.active_days = days.len() as u32;
    for ((provider, account_id), (totals, ids)) in accounts {
        o.by_provider_account.push(MetricsAccount {
            provider,
            account_id,
            totals,
            active_in_range_bots: ids.len() as u64,
        });
    }
    Ok(Snapshot {
        overview: o,
        bots: bots
            .into_values()
            .chain(
                [inactive, deleted]
                    .into_iter()
                    .filter(|r| r.totals.turns > 0),
            )
            .collect(),
        routines: routines
            .into_values()
            .chain(
                [soft, gone]
                    .into_iter()
                    .filter(|r| r.totals.turns + r.firings.total() > 0),
            )
            .collect(),
    })
}

fn paginate<T: Clone + Serialize>(
    rows: &[T],
    req: &MetricsPageRequest,
    table: MetricsTable,
    identity: &MetricsSnapshotIdentity,
    info: impl Fn(&T) -> (Option<Uuid>, &str, &MetricsTotals),
) -> Result<(Vec<T>, Option<MetricsCursor>), Error> {
    let mut sorted: Vec<_> = rows.iter().collect();
    sorted.sort_by(|a, b| {
        let (x, name, t) = info(a);
        let (y, other, u) = info(b);
        let cmp = match req.sort {
            MetricsSort::Turns => t.turns.cmp(&u.turns),
            MetricsSort::Tokens => t.tokens.cmp(&u.tokens),
            MetricsSort::Pages => t.pages.cmp(&u.pages),
            MetricsSort::ActiveTime => t.active_ms.cmp(&u.active_ms),
            MetricsSort::Name => name.cmp(other),
        };
        x.is_none()
            .cmp(&y.is_none())
            .then_with(|| {
                if x.is_none() {
                    std::cmp::Ordering::Equal
                } else if req.descending {
                    cmp.reverse()
                } else {
                    cmp
                }
            })
            .then(x.cmp(&y))
    });
    let mut start = 0;
    if let Some(cur) = &req.cursor {
        start = cur.after as usize;
        if cur.table != table
            || cur.sort != req.sort
            || cur.descending != req.descending
            || cur.snapshot != *identity
            || start == 0
            || start >= sorted.len()
            || info(sorted[start - 1]).0 != Some(cur.last_row_key)
        {
            return Err(Error::InvalidRequest);
        }
    }
    let mut result = Vec::new();
    let mut bytes = 0;
    for (index, row) in sorted.iter().enumerate().skip(start) {
        bytes += serde_json::to_vec(row)
            .map_err(|_| Error::InvalidRequest)?
            .len()
            + 1;
        if info(row).0.is_some() && (result.len() >= 16 || bytes > 96 * 1024) {
            if index == start {
                return Err(Error::InvalidRequest);
            }
            return Ok((
                result,
                Some(MetricsCursor {
                    snapshot: identity.clone(),
                    table,
                    sort: req.sort,
                    descending: req.descending,
                    after: index as u32,
                    last_row_key: info(sorted[index - 1]).0.ok_or(Error::InvalidRequest)?,
                }),
            ));
        }
        result.push((*row).clone());
    }
    Ok((result, None))
}
pub(crate) fn value(v: impl Serialize) -> Result<crate::person::Reply, Error> {
    crate::person::Reply::checked(serde_json::to_value(v).map_err(|_| Error::InvalidRequest)?)
}
pub(crate) fn page(s: &Snapshot, q: &Query) -> Result<crate::person::Reply, Error> {
    let snapshot = s.overview.snapshot.clone();
    match q {
        Query::MetricsOverview(_) => value(MetricsOutcome::Ready(&s.overview)),
        Query::MetricsBotsPage(p) => {
            let (rows, next) = paginate(&s.bots, p, MetricsTable::Bots, &snapshot, |r| {
                (
                    r.bot_id.map(|v| v.as_uuid()),
                    r.name.as_deref().unwrap_or_default(),
                    &r.totals,
                )
            })?;
            value(MetricsOutcome::Ready(MetricsBotsPage {
                snapshot,
                rows,
                next,
            }))
        }
        Query::MetricsRoutinesPage(p) => {
            let (rows, next) = paginate(&s.routines, p, MetricsTable::Routines, &snapshot, |r| {
                (
                    r.routine_id.map(|v| v.as_uuid()),
                    r.name.as_deref().unwrap_or_default(),
                    &r.totals,
                )
            })?;
            value(MetricsOutcome::Ready(MetricsRoutinesPage {
                snapshot,
                rows,
                next,
            }))
        }
        _ => Err(Error::InvalidRequest),
    }
}
