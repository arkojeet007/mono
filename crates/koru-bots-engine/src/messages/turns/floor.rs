// SPDX-License-Identifier: MPL-2.0

//! Person messages have an ordered queue per Room member. Autonomous
//! handoffs share one queue and wait until all person work has drained.
use crate::Error;
use rusqlite::{Connection, params};
use uuid::Uuid;

// ?2 is the engine clock in every consumer. A paused recipient keeps
// its work, including its position in the shared handoff queue.
macro_rules! room_queue {
    () => {
        "room_queue AS (
          SELECT i.thread,i.bot,i.id,i.message,i.priority,i.recipient_ordinal,i.accepted_at_ms,
                 m.sequence,o.state,
                 (i.priority=0 OR (rf.paused_reason IS NULL AND
                    (o.state='delivered' OR rf.hop_count<rf.hop_limit))) AS eligible
          FROM room_floor rf JOIN inbox i ON i.thread=rf.thread
          JOIN obligations o ON o.id=i.id JOIN messages m ON m.id=i.message
          JOIN bots b ON b.id=i.bot JOIN threads t ON t.id=i.thread
          WHERE o.state IN ('owed','delivered') AND b.lifecycle='active' AND t.lifecycle='active'
            AND EXISTS(SELECT 1 FROM participants p WHERE p.thread=i.thread AND p.participant=i.bot AND p.kind='bot')
            AND (o.state='delivered' OR json_extract(CAST(m.payload AS TEXT),'$.deadline_ms') IS NULL
                 OR json_extract(CAST(m.payload AS TEXT),'$.deadline_ms')>=?2)
            AND NOT EXISTS(SELECT 1 FROM routine_occurrences ro WHERE ro.message=m.id
                           AND ro.state='queued' AND ro.deadline_ms<=?2)
         )"
    };
}
pub(crate) use room_queue;

macro_rules! room_order {
    () => {
        "priority,sequence,recipient_ordinal,id"
    };
}
pub(crate) use room_order;

// Only independent person turns may overlap. A handoff, a decision waiting
// for a person, or an unresolved effect still holds the whole Room.
macro_rules! free {
    ($thread:literal, $bot:literal, $room:literal) => {
        concat!(
            " NOT EXISTS(SELECT 1 FROM turns r WHERE r.thread=",
            $thread,
            " AND (",
            "(",
            $room,
            " AND (r.state<>'running' OR NOT EXISTS(
                SELECT 1 FROM deliveries d JOIN delivery_obligations x ON x.delivery=d.id
                JOIN inbox i ON i.id=x.obligation WHERE d.turn=r.id AND i.priority=0)))
             OR r.bot=",
            $bot,
            ") AND r.state IN ('running','needs_you','parked'))",
            " AND NOT EXISTS(SELECT 1 FROM operations w WHERE w.thread=",
            $thread,
            " AND (",
            $room,
            " OR w.bot=",
            $bot,
            ") AND (w.state='leased' OR (w.state='unresolved'",
            " AND json_extract(CAST(w.recovery AS TEXT),'$.continued_by') IS NULL))) "
        )
    };
}
pub(crate) use free;

pub(crate) fn is_room(c: &Connection, thread: Uuid) -> Result<bool, Error> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM room_floor WHERE thread=?1)",
        [thread.to_string()],
        |r| r.get(0),
    )?)
}

/// A launch can fail before a claim exists. A delayed failure must not
/// create a second speaker or block a person who preempted that work.
pub(crate) fn failed_head(
    c: &Connection,
    thread: Uuid,
    bot: Uuid,
    now: i64,
) -> Result<Option<String>, Error> {
    let available: bool = c.query_row(
        concat!(
            " SELECT ",
            free!("?1", "?2", "1"),
            " AND EXISTS(SELECT 1 FROM bots b LEFT JOIN team tm ON tm.owner=b.owner
         WHERE b.id=?2 AND b.paused=0 AND COALESCE(tm.paused,0)=0)"
        ),
        params![thread.to_string(), bot.to_string()],
        |r| r.get(0),
    )?;
    if !available {
        return Ok(None);
    }
    Ok(prefix(c, thread, bot, now, 1, false)?
        .pop()
        .map(|(id, _)| id))
}

pub(super) fn prefix(
    tx: &Connection,
    thread: Uuid,
    bot: Uuid,
    now: i64,
    limit: usize,
    take: bool,
) -> Result<Vec<(String, String)>, Error> {
    let thread = thread.to_string();
    let bot = bot.to_string();
    let mut query = tx.prepare(concat!(
        "WITH ",
        room_queue!(),
        " SELECT bot,priority,state,id,message FROM room_queue WHERE thread=?1 AND eligible
          AND ((priority=0 AND bot=?4) OR (priority<>0 AND NOT EXISTS(
              SELECT 1 FROM room_queue WHERE thread=?1 AND eligible AND priority=0)))
          ORDER BY ",
        room_order!(),
        " LIMIT ?3"
    ))?;
    let mut ordered = query.query(params![thread, now, limit as u64, bot])?;
    let mut batch = Vec::new();
    let mut charge = false;
    while let Some(row) = ordered.next()? {
        let priority: u8 = row.get(1)?;
        if row.get::<_, String>(0)? != bot || (!batch.is_empty() && priority != 0) {
            break;
        }
        batch.push((row.get(3)?, row.get(4)?));
        if priority != 0 {
            charge = priority == 1 && row.get::<_, String>(2)? == "owed";
            break;
        }
    }
    drop(ordered);
    if charge && take {
        // The enclosing transaction also marks the single obligation
        // delivered. A retry recovers that row without a second charge.
        tx.execute(
            "UPDATE room_floor SET hop_count=hop_count+1,updated_at_ms=?2 WHERE thread=?1",
            params![thread, now],
        )?;
    }
    Ok(batch)
}

pub(crate) fn invalidate(c: &Connection, thread: &str, now: i64) -> Result<(), Error> {
    c.execute(
        "UPDATE threads SET updated_at_ms=MAX(updated_at_ms+1,?2)
               WHERE kind='main' AND bot IN
                  (SELECT participant FROM participants WHERE thread=?1 AND kind='bot')",
        params![thread, now],
    )?;
    Ok(())
}

/// Keep the error note. Settle only the failed member's delivery, or
/// the single head that could not reach a claim. Do not cancel pending
/// follow-ups, sibling recipients, open questions or handoffs.
pub(crate) fn finish_failed_member(
    tx: &Connection,
    thread: &str,
    turn: &str,
    before_claim: Option<&str>,
    now: i64,
) -> Result<(), Error> {
    let changed = tx.execute(
        "UPDATE obligations SET state='cancelled'
         WHERE thread=?1 AND state IN ('owed','delivered')
           AND id IN (SELECT id FROM inbox WHERE thread=?1 AND priority=0)
           AND (id=?3 OR id IN (SELECT x.obligation FROM delivery_obligations x
                                JOIN deliveries d ON d.id=x.delivery WHERE d.turn=?2))
           AND NOT EXISTS(SELECT 1 FROM questions WHERE turn=?2
                          AND (state='open' OR delivery_state='pending'))",
        params![thread, turn, before_claim],
    )?;
    if changed > 0 {
        tx.execute(
            "UPDATE turns SET state='stopped',stopped=1 WHERE id=?1",
            [turn],
        )?;
        tx.execute(
            "DELETE FROM inbox WHERE thread=?1 AND id IN
                (SELECT id FROM obligations WHERE thread=?1 AND state='cancelled')",
            [thread],
        )?;
        invalidate(tx, thread, now)?;
    }
    Ok(())
}

/// Older builds parked a Room behind a failed provider. Only recover
/// failures tied to an exact delivery, never guess a pre-claim recipient.
pub(super) fn recover_failed_members(tx: &Connection) -> Result<(), Error> {
    let failed = tx.prepare(
        "SELECT t.thread,t.id,t.created_at_ms FROM turns t JOIN room_floor r ON r.thread=t.thread
         WHERE t.state='needs_you' AND json_extract(CAST(t.details AS TEXT),'$.setup_failure') IS NOT NULL"
    )?.query_map([], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?)))?
        .collect::<Result<Vec<_>,_>>()?;
    for (thread, turn, now) in failed {
        finish_failed_member(tx, &thread, &turn, None, now)?;
    }
    Ok(())
}

pub(crate) fn pause_if_exhausted(c: &Connection, thread: &str, now: i64) -> Result<bool, Error> {
    let changed = c.execute(
        concat!(
            "WITH ",
            room_queue!(),
            " UPDATE room_floor SET paused_reason='hop_limit',updated_at_ms=?2
          WHERE thread=?1 AND paused_reason IS NULL AND hop_count>=hop_limit AND ",
            free!("?1", "NULL", "1"),
            " AND NOT EXISTS(SELECT 1 FROM room_queue WHERE thread=?1 AND eligible)
          AND EXISTS(SELECT 1 FROM room_queue WHERE thread=?1 AND priority=1 AND state='owed')"
        ),
        params![thread, now],
    )?;
    if changed > 0 {
        invalidate(c, thread, now)?;
    }
    Ok(changed > 0)
}
