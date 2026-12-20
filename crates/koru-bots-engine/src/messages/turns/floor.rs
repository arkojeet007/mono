// SPDX-License-Identifier: MPL-2.0

//! One durable queue. Admission chooses among its heads and the claim
//! transaction takes a bounded prefix of exactly the same order.
use crate::Error;
use rusqlite::{Connection, params};
use uuid::Uuid;

// ?2 is the engine clock in every consumer. Do not filter temporary pauses
// here. A paused recipient still occupies its place between other speakers.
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

// A regular conversation owns a floor per Bot. Room membership makes the
// entire thread exclusive, including unresolved effects after a restart.
macro_rules! free {
    ($thread:literal, $bot:literal, $room:literal) => {
        concat!(
            " NOT EXISTS(SELECT 1 FROM turns r WHERE r.thread=",
            $thread,
            " AND (",
            $room,
            " OR r.bot=",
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
pub(crate) fn may_fail_start(
    c: &Connection,
    thread: Uuid,
    bot: Uuid,
    now: i64,
) -> Result<bool, Error> {
    Ok(c.query_row(
        concat!(
            "WITH ",
            room_queue!(),
            " SELECT ",
            free!("?1", "NULL", "1"),
            " AND EXISTS(SELECT 1 FROM bots b LEFT JOIN team tm ON tm.owner=b.owner
         WHERE b.id=?3 AND b.paused=0 AND COALESCE(tm.paused,0)=0 AND b.id=(
            SELECT bot FROM room_queue WHERE thread=?1 AND eligible ORDER BY ",
            room_order!(),
            " LIMIT 1))"
        ),
        params![thread.to_string(), now, bot.to_string()],
        |r| r.get(0),
    )?)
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
        "WITH ", room_queue!(),
        " SELECT bot,priority,state,id,message FROM room_queue WHERE thread=?1 AND eligible ORDER BY ",
        room_order!(), " LIMIT ?3"
    ))?;
    let mut ordered = query.query(params![thread, now, limit as u64])?;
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
