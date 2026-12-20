// SPDX-License-Identifier: MPL-2.0
//! The day and month are two reads of the same visible outcomes. Neither
//! depends on when a worker delivered an answer or on today's pending set.
use super::*;
use crate::questions::Question;

// Each occurrence has exactly one current review. A conversation reply can
// move a cleared result across both section and day without appending a row.
const EVENTS: &str = ", outcomes AS (
 SELECT q.answered_at_ms AS at_ms, q.id AS event, t.bot, t.thread, v.room,
        r.id AS routine, COALESCE(r.importance,'normal') AS importance,
        NULL AS result_sequence, 0 AS result,
        CASE json_extract(CAST(q.answer AS TEXT),'$.answer.decision')
          WHEN 'approve' THEN 'approved' WHEN 'reject' THEN 'declined'
          ELSE 'answered' END AS outcome
 FROM questions q JOIN turns t ON t.id=q.turn
 JOIN visible v ON v.id=t.thread JOIN active b ON b.id=t.bot
 LEFT JOIN routines r ON r.thread=t.thread AND r.bot=t.bot
 WHERE (v.local OR b.scope='profile') AND q.answered_at_ms IS NOT NULL AND q.state='answered'
 UNION ALL
 SELECT o.reviewed_at_ms, o.id, r.bot, r.thread, v.room, r.id, r.importance,
        card.sequence, 1, CASE WHEN o.review='skipped' THEN 'cleared'
          WHEN o.handled_by_message IS NOT NULL THEN 'replied' ELSE 'done' END
 FROM routine_occurrences o JOIN routines r ON r.id=o.routine
 JOIN visible v ON v.id=r.thread JOIN active b ON b.id=r.bot
 JOIN messages m ON m.id=o.reply AND m.thread=r.thread AND m.sender=r.bot
 JOIN messages card ON card.id=o.card AND card.kind='thread_reference'
    AND card.state='published' AND card.sender=r.bot
 JOIN threads main ON main.id=card.thread AND main.bot=r.bot AND main.kind='main'
 WHERE o.reviewed_at_ms IS NOT NULL AND o.review IN ('handled','skipped')
   AND m.state='published' AND m.kind='words'
)";

pub(in crate::person) fn days<'access>(
    db: &Database,
    who: &Person,
    boot: impl Into<crate::membership::ReadAccess<'access>>,
    request: HistoryDays,
) -> Result<HistoryMonth, Error> {
    let ends = request.boundaries_ms;
    if !(2..=32).contains(&ends.len()) || ends.windows(2).any(|w| w[0] >= w[1]) {
        return Err(Error::InvalidRequest);
    }
    let scope = Scope::new(db, who, boot, request.workspace, None)?;
    let mut month = HistoryMonth {
        stamp: scope.stamp,
        days: vec![false; ends.len() - 1],
        before_ms: None,
        after_ms: None,
        any: false,
    };
    let mut query = scope
        .c
        .prepare_cached(&format!("{VISIBLE}{EVENTS} SELECT at_ms FROM outcomes"))?;
    let times = query.query_map(params![who.owner, scope.workspace, who.sender], |r| {
        r.get::<_, i64>(0)
    })?;
    for time in times {
        let at = time?;
        month.any = true;
        match ends.partition_point(|end| *end <= at) {
            0 => month.before_ms = Some(month.before_ms.unwrap_or(at).max(at)),
            i if i == ends.len() => month.after_ms = Some(month.after_ms.unwrap_or(at).min(at)),
            i => month.days[i - 1] = true,
        }
    }
    Ok(month)
}

pub(in crate::person) fn handled<'access>(
    db: &Database,
    who: &Person,
    boot: impl Into<crate::membership::ReadAccess<'access>>,
    request: Handled,
) -> Result<HistoryPage<Question>, Error> {
    if request.start_ms >= request.end_ms {
        return Err(Error::InvalidRequest);
    }
    let scope = Scope::new(
        db,
        who,
        boot,
        request.workspace,
        request.cursor.map(|c| c.stamp),
    )?;
    let mut page = HistoryPage {
        stamp: scope.stamp,
        counts: HistoryCounts::default(),
        rows: Vec::new(),
        next: None,
    };
    let day = format!("{VISIBLE}{EVENTS} ");
    let mut counts = scope.c.prepare_cached(&format!(
        "{day}
          SELECT outcome,count(*) FROM outcomes WHERE at_ms>=?4 AND at_ms<?5 GROUP BY outcome"
    ))?;
    let mut grouped = counts.query(params![
        who.owner,
        scope.workspace,
        who.sender,
        request.start_ms,
        request.end_ms
    ])?;
    while let Some(group) = grouped.next()? {
        let count = group.get(1)?;
        match group.get::<_, String>(0)?.as_str() {
            "answered" => page.counts.answered = count,
            "approved" => page.counts.approved = count,
            "declined" => page.counts.declined = count,
            "done" => page.counts.done = count,
            "replied" => page.counts.replied = count,
            "cleared" => page.counts.cleared = count,
            _ => return Err(Error::StorageUnavailable),
        }
    }
    let cleared = request.section == HistorySection::Cleared;
    let (time, result, key) = match request.cursor {
        None => (request.end_ms, false, Uuid::nil()),
        Some(cursor) if (request.start_ms..request.end_ms).contains(&cursor.at_ms) => {
            match cursor.id {
                CardId::Question(key) if !cleared => (cursor.at_ms, false, key),
                CardId::Result(key) => (cursor.at_ms, true, key),
                _ => return Err(Error::InvalidRequest),
            }
        }
        _ => return Err(Error::InvalidRequest),
    };
    let mut query = scope.c.prepare_cached(&format!(
        "{day}
          SELECT at_ms,event,bot,thread,room,routine,importance,result_sequence,result,outcome
          FROM outcomes WHERE at_ms>=?4 AND at_ms<?5 AND (outcome='cleared')=?6
            AND (at_ms,result,event)<(?7,?8,?9)
          ORDER BY at_ms DESC,result DESC,event DESC LIMIT 51"
    ))?;
    let mut rows = query.query(params![
        who.owner,
        scope.workspace,
        who.sender,
        request.start_ms,
        request.end_ms,
        cleared,
        time,
        result,
        key.to_string()
    ])?;
    let mut bytes = crate::person::encode(&page)?.len();
    let mut cursor = None;
    while let Some(r) = rows.next()? {
        if page.rows.len() == 50 {
            page.next = cursor;
            break;
        }
        let at_ms = r.get(0)?;
        let key = id(r.get(1)?)?;
        let is_result: bool = r.get(8)?;
        let card = if is_result {
            CardId::Result(key)
        } else {
            CardId::Question(key)
        };
        let outcome = match r.get::<_, String>(9)?.as_str() {
            "approved" => HistoryOutcome::Approved,
            "declined" => HistoryOutcome::Declined,
            "answered" => HistoryOutcome::Answered,
            "cleared" => HistoryOutcome::Cleared,
            "replied" => HistoryOutcome::Replied,
            "done" => HistoryOutcome::Done,
            _ => return Err(Error::StorageUnavailable),
        };
        let address = Address {
            order: Order {
                level: crate::routines::level(&r.get::<_, String>(6)?)?,
                to_read: is_result,
                at_ms,
                id: card,
            },
            thread: id(r.get(3)?)?,
            bot: Some(id(r.get(2)?)?),
            room: r.get(4)?,
            routine: r.get::<_, Option<String>>(5)?.map(id).transpose()?,
            result_sequence: r.get(7)?,
        };
        let item = HistoryRow {
            at_ms,
            outcome,
            row: row(scope.c, address, 1)?,
            question: if is_result {
                None
            } else {
                Some(crate::questions::answered(scope.c, key)?)
            },
        };
        bytes += crate::person::encode(&item)?.len() + 1;
        let next = HistoryCursor {
            stamp: scope.stamp,
            at_ms,
            id: card,
        };
        if bytes + crate::person::encode(&next)?.len() + 32 > limits::MAX_PAGE_BYTES {
            page.next = Some(cursor.ok_or(Error::InputTooSmall)?);
            break;
        }
        cursor = Some(next);
        page.rows.push(item);
    }
    Ok(page)
}
