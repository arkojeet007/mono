// SPDX-License-Identifier: MPL-2.0
//! **Delete forever** (Steven, 2026-11-24): a Bot in Trash, or one of its
//! conversations in Trash, is removed with everything the engine kept for
//! it, in one transaction.
//!
//! What stays, by his decisions:
//! - the pages it made — they are the workspace's pages, not the engine's;
//! - its messages in a conversation another Bot still takes part in, which
//!   that Bot then holds; their sender names a Bot that no longer exists,
//!   and readers say so.
//! - Rooms, their history and their files, until the person explicitly
//!   deletes the Room, even if all its Bots are gone.
//! - the receipts of commands about it, so a replay answers as before.
//! - content-free usage totals, stripped of the removed identities.
//!
//! The answer names the conversations removed, so their attached files can
//! go, and the Bot's Role and Memory pages, which leave with it. Files and
//! pages are removed by the caller: the engine holds no file or page effect.
use super::*;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

/// Exact deletion and replay identity, including the reviewed Room state.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Purge {
    Bot {
        id: Uuid,
        bot: Uuid,
    },
    Thread {
        id: Uuid,
        bot: Option<Uuid>,
        thread: Uuid,
        room: Option<RoomConfirmation>,
    },
}

impl Purge {
    fn key(self) -> Result<(Uuid, [u8; 32]), Error> {
        let (id, digest) = match self {
            Self::Bot { id, bot } => (id, messages::receipts::digest("purge-bot", &bot)?),
            Self::Thread {
                id,
                bot,
                thread,
                room,
            } => (
                id,
                match room {
                    Some(confirmed) => {
                        messages::receipts::digest("purge-room", &(bot, thread, confirmed))?
                    }
                    None => messages::receipts::digest("purge-thread", &(bot, thread))?,
                },
            ),
        };
        if id.is_nil() {
            return Err(Error::InvalidRequest);
        }
        Ok((id, digest))
    }

    pub(super) fn receipt(
        self,
        c: &Connection,
        who: &Person,
    ) -> Result<Option<Receipt<Purged>>, Error> {
        let (id, digest) = self.key()?;
        let answer = messages::receipts::find(c, &who.receipt_subject(), id, &digest)?;
        Ok(answer.map(|answer| Receipt {
            answer,
            replayed: true,
        }))
    }

    /// The actor may park a valid request while providers retire. Return
    /// without holding a transaction, then recheck every guard on wake.
    pub(crate) fn attempt(
        self,
        db: &mut Database,
        who: &Person,
        now: i64,
        begin: impl FnOnce() -> Result<bool, Error>,
        stop: impl FnOnce(Uuid) -> Result<(), Error>,
    ) -> Result<Option<Receipt<Purged>>, Error> {
        let tx = db.connection.transaction()?;
        // Check replay first, since the original owner rows may be gone.
        if let Some(receipt) = self.receipt(&tx, who)? {
            return Ok(Some(receipt));
        }
        let mut answer = match self {
            Self::Bot { bot, .. } => validate_bot(&tx, who, bot)?,
            Self::Thread {
                bot, thread, room, ..
            } => validate_thread(&tx, who, bot, thread, room)?,
        };
        if !begin()? {
            return Ok(None);
        }
        tx.execute_batch("PRAGMA defer_foreign_keys=ON;")?;
        tx.execute_batch(SETUP)?;
        let deleted_bot = match self {
            Self::Bot { bot, .. } => {
                // Trash already revoked credentials. Enforce that fence here
                // too, without opening interrupt_worker's nested transaction.
                tx.execute(
                    "UPDATE credentials SET revoked=1 WHERE bot=?1 AND revoked=0",
                    [bot.to_string()],
                )?;
                stop(bot)?;
                select_bot(&tx, who, bot, now)?;
                answer.threads = threads(&tx)?;
                Some(bot)
            }
            Self::Thread { thread, .. } => {
                tx.execute(
                    "INSERT INTO purge_threads VALUES (?1)",
                    [thread.to_string()],
                )?;
                None
            }
        };
        let bot_key = deleted_bot
            .map(|bot| format!("'{bot}'"))
            .unwrap_or_else(|| "''".into());
        tx.execute_batch(&SELECT_PURGE.replace("?1", &bot_key))?;
        crate::metrics::archive_departing(&tx, deleted_bot)?;
        tx.execute_batch(&DELETE_PURGE.replace("?1", &bot_key))?;
        let (command, digest) = self.key()?;
        messages::receipts::save(&tx, &who.receipt_subject(), command, &digest, &answer, now)?;
        tx.commit()?;
        Ok(Some(Receipt {
            answer,
            replayed: false,
        }))
    }
}

/// What a delete forever removed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Purged {
    pub bot: Option<Uuid>,
    /// The whole Bot, not one of its conversations.
    pub whole: bool,
    /// Every conversation removed.
    pub threads: Vec<Uuid>,
    /// The Bot's home workspace, where its pages are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Uuid>,
    /// Its Role and Memory pages, which leave with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<Uuid>,
}

/// The rows a delete removes, chosen before anything is removed.
const SETUP: &str = "
CREATE TEMP TABLE IF NOT EXISTS purge_threads(id TEXT PRIMARY KEY);
CREATE TEMP TABLE IF NOT EXISTS purge_turns(id TEXT PRIMARY KEY);
CREATE TEMP TABLE IF NOT EXISTS purge_messages(id TEXT PRIMARY KEY);
DELETE FROM purge_threads; DELETE FROM purge_turns; DELETE FROM purge_messages;";

/// Remove every row of the conversations in `purge_threads`, and — for a
/// whole Bot, `?1` — every row of the Bot's anywhere else. The references
/// are checked once, at the commit.
const SELECT_PURGE: &str = "
INSERT INTO purge_turns SELECT id FROM turns WHERE bot=?1 OR thread IN (SELECT id FROM purge_threads);
INSERT INTO purge_messages SELECT id FROM messages WHERE thread IN (SELECT id FROM purge_threads);";

const DELETE_PURGE: &str = "
UPDATE threads SET origin_thread=NULL,origin_message=NULL
 WHERE origin_thread IN (SELECT id FROM purge_threads) AND id NOT IN (SELECT id FROM purge_threads);
UPDATE routine_occurrences SET handled_by_message=NULL WHERE handled_by_message IN (SELECT id FROM purge_messages);
DELETE FROM thread_artifacts WHERE thread IN (SELECT id FROM purge_threads);
DELETE FROM room_floor WHERE thread IN (SELECT id FROM purge_threads);
DELETE FROM thread_assignments WHERE thread IN (SELECT id FROM purge_threads);
UPDATE thread_artifacts SET bot=NULL WHERE bot=?1 AND thread NOT IN (SELECT id FROM purge_threads);
DELETE FROM outputs WHERE bot=?1 OR thread IN (SELECT id FROM purge_threads) OR message IN (SELECT id FROM purge_messages);
DELETE FROM operations WHERE bot=?1 OR thread IN (SELECT id FROM purge_threads)
 OR recorded_call IN (SELECT binding FROM tool_calls WHERE turn IN (SELECT id FROM purge_turns));
DELETE FROM tool_calls WHERE turn IN (SELECT id FROM purge_turns);
DELETE FROM questions WHERE turn IN (SELECT id FROM purge_turns);
DELETE FROM delivery_obligations
 WHERE delivery IN (SELECT id FROM deliveries WHERE turn IN (SELECT id FROM purge_turns))
 OR obligation IN (SELECT id FROM obligations WHERE bot=?1 OR thread IN (SELECT id FROM purge_threads) OR message IN (SELECT id FROM purge_messages));
DELETE FROM deliveries WHERE turn IN (SELECT id FROM purge_turns);
DELETE FROM obligations WHERE bot=?1 OR thread IN (SELECT id FROM purge_threads) OR message IN (SELECT id FROM purge_messages);
DELETE FROM inbox WHERE bot=?1 OR thread IN (SELECT id FROM purge_threads) OR message IN (SELECT id FROM purge_messages);
DELETE FROM turn_recipients WHERE bot=?1 OR turn IN (SELECT id FROM purge_turns);
DELETE FROM bot_dispatches WHERE sender=?1 OR recipient=?1
 OR message IN (SELECT id FROM purge_messages) OR origin_message IN (SELECT id FROM purge_messages)
 OR origin_thread IN (SELECT id FROM purge_threads) OR origin_turn IN (SELECT id FROM purge_turns);
DELETE FROM turns WHERE id IN (SELECT id FROM purge_turns);
DELETE FROM credentials WHERE bot=?1 OR thread IN (SELECT id FROM purge_threads);
DELETE FROM attachments WHERE thread IN (SELECT id FROM purge_threads) OR message IN (SELECT id FROM purge_messages);
DELETE FROM message_copies WHERE message IN (SELECT id FROM purge_messages) OR source IN (SELECT id FROM purge_messages);
DELETE FROM routine_occurrences WHERE routine IN (SELECT id FROM routines WHERE bot=?1 OR thread IN (SELECT id FROM purge_threads))
 OR message IN (SELECT id FROM purge_messages) OR reply IN (SELECT id FROM purge_messages) OR card IN (SELECT id FROM purge_messages);
DELETE FROM routines WHERE bot=?1 OR thread IN (SELECT id FROM purge_threads);
DELETE FROM conversation_settings WHERE bot=?1 OR thread IN (SELECT id FROM purge_threads);
DELETE FROM participants WHERE (kind='bot' AND participant=?1) OR thread IN (SELECT id FROM purge_threads);
DELETE FROM lifecycle_changes WHERE bot=?1 OR thread IN (SELECT id FROM purge_threads);
DELETE FROM chain_bots WHERE bot=?1 OR chain IN (SELECT id FROM purge_threads);
DELETE FROM thread_chains WHERE thread IN (SELECT id FROM purge_threads) OR chain IN (SELECT id FROM purge_threads);
DELETE FROM bot_chains WHERE id IN (SELECT id FROM purge_threads);
DELETE FROM messages WHERE id IN (SELECT id FROM purge_messages);
DELETE FROM seen_items WHERE bot=?1;
DELETE FROM workers WHERE bot=?1;
DELETE FROM threads WHERE id IN (SELECT id FROM purge_threads);
DELETE FROM bots WHERE id=?1;";

fn threads(c: &Connection) -> Result<Vec<Uuid>, Error> {
    c.prepare("SELECT id FROM purge_threads ORDER BY id")?
        .query_map([], |r| r.get::<_, String>(0))?
        .map(|row| id(row?))
        .collect()
}

/// Direct execution for embedders without a worker pool.
pub(crate) fn bot(
    db: &mut Database,
    who: &Person,
    command: Uuid,
    bot: Uuid,
    now: i64,
) -> Result<Receipt<Purged>, Error> {
    Purge::Bot { id: command, bot }
        .attempt(db, who, now, || Ok(true), |_| Ok(()))?
        .ok_or(Error::TurnRunning)
}

fn validate_bot(tx: &Connection, who: &Person, bot: Uuid) -> Result<Purged, Error> {
    let row: Option<(String, String, Option<String>, Option<String>, Vec<u8>)> = tx
        .query_row(
            "SELECT owner,lifecycle,role_page,memory_page,access FROM bots WHERE id=?1",
            [bot.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((owner, lifecycle, role, memory, access)) = row else {
        return Err(Error::NotAllowed);
    };
    if owner != who.owner {
        return Err(Error::NotAllowed);
    }
    // Only from Trash: Trash is where its work was settled.
    if lifecycle != "trashed" {
        return Err(Error::NotAllowed);
    }
    let access: serde_json::Value = decode(&access)?;
    let workspace = access["workspace"]
        .as_str()
        .and_then(|w| Uuid::parse_str(w).ok());
    Ok(Purged {
        bot: Some(bot),
        whole: true,
        threads: Vec::new(),
        workspace,
        pages: [role, memory]
            .into_iter()
            .flatten()
            .filter_map(|page| Uuid::parse_str(&page).ok())
            .collect(),
    })
}

fn select_bot(tx: &Transaction<'_>, who: &Person, bot: Uuid, now: i64) -> Result<(), Error> {
    // An unsubmitted reservation is private to the exact original selection.
    // Retire it even if the deleted Bot was not the first assignee.
    let drafts = tx
        .prepare(
            "SELECT a.thread FROM thread_assignments a JOIN participants p ON p.thread=a.thread
         WHERE a.owner=?1 AND a.draft=1 AND p.kind='bot' AND p.participant=?2",
        )?
        .query_map(params![who.owner, bot.to_string()], |r| {
            r.get::<_, String>(0)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for draft in drafts {
        messages::assignment::remove_draft(tx, &who.owner, &draft)?;
        tx.execute("INSERT INTO purge_threads VALUES (?1)", [draft])?;
    }
    // Preserve attribution independently of artifacts, including people
    // reading a Room after every participating Bot has been removed.
    tx.execute(
        "UPDATE room_floor SET removed_participants_json=CAST(json_insert(
           CAST(removed_participants_json AS TEXT),'$[#]',json_object('bot_id',?1,
           'name',(SELECT name FROM bots WHERE id=?1),'avatar',(SELECT avatar FROM bots WHERE id=?1))) AS BLOB)
         WHERE thread IN (SELECT thread FROM participants WHERE kind='bot' AND participant=?1)
           AND NOT EXISTS (SELECT 1 FROM json_each(CAST(removed_participants_json AS TEXT))
                           WHERE json_extract(value,'$.bot_id')=?1)",[bot.to_string()])?;
    tx.execute("UPDATE room_floor SET lead_bot=NULLIF(lead_bot,?1),last_active_bot=NULLIF(last_active_bot,?1),
            updated_at_ms=?2,paused_reason=CASE WHEN EXISTS(
               SELECT 1 FROM inbox i JOIN obligations o ON o.id=i.id
               WHERE i.thread=room_floor.thread AND i.bot<>?1 AND i.priority=1 AND o.state IN ('owed','delivered')
            ) THEN paused_reason ELSE NULL END
         WHERE thread IN (SELECT thread FROM participants WHERE kind='bot' AND participant=?1)
           OR lead_bot=?1 OR last_active_bot=?1",params![bot.to_string(),now])?;
    // Its conversations — except one another Bot still takes part in, which
    // that Bot now holds.
    tx.execute(
        "INSERT INTO purge_threads SELECT t.id FROM threads t WHERE t.bot=?1
         AND NOT EXISTS(SELECT 1 FROM room_floor rf WHERE rf.thread=t.id)
         AND NOT (t.kind='between_bots' AND EXISTS(SELECT 1 FROM participants p JOIN bots b ON b.id=p.participant
             WHERE p.thread=t.id AND p.kind='bot' AND p.participant<>?1))",
        [bot.to_string()],
    )?;
    tx.execute(
        "UPDATE threads SET bot=(SELECT p.participant FROM participants p JOIN bots b ON b.id=p.participant
             WHERE p.thread=threads.id AND p.kind='bot' AND p.participant<>?1
               AND (b.lifecycle='active' OR NOT EXISTS(SELECT 1 FROM room_floor rf WHERE rf.thread=threads.id))
             ORDER BY p.participant LIMIT 1),
         revision=revision+1
         WHERE bot=?1 AND id NOT IN (SELECT id FROM purge_threads)",
        [bot.to_string()],
    )?;
    // A conversation it took part in that another Bot started stays that
    // Bot's. Only ordinary conversations disappear with their last Bot.
    tx.execute(
        "INSERT OR IGNORE INTO purge_threads SELECT t.id FROM threads t JOIN participants me ON me.thread=t.id
         WHERE me.kind='bot' AND me.participant=?1 AND t.kind='between_bots'
         AND NOT EXISTS(SELECT 1 FROM room_floor rf WHERE rf.thread=t.id)
         AND NOT EXISTS(SELECT 1 FROM participants p JOIN bots b ON b.id=p.participant
             WHERE p.thread=t.id AND p.kind='bot' AND p.participant<>?1)",
        [bot.to_string()],
    )?;
    Ok(())
}

/// **Delete one conversation in Trash forever.** The Bot and its other
/// conversations are untouched; the main conversation is never one.
pub(crate) fn thread(
    db: &mut Database,
    who: &Person,
    command: Uuid,
    bot: Option<Uuid>,
    thread: Uuid,
    room: Option<RoomConfirmation>,
    now: i64,
) -> Result<Receipt<Purged>, Error> {
    Purge::Thread {
        id: command,
        bot,
        thread,
        room,
    }
    .attempt(db, who, now, || Ok(true), |_| Ok(()))?
    .ok_or(Error::TurnRunning)
}

fn validate_thread(
    tx: &Connection,
    who: &Person,
    bot: Option<Uuid>,
    thread: Uuid,
    room: Option<RoomConfirmation>,
) -> Result<Purged, Error> {
    messages::authorize_thread(tx, who, thread)?;
    if bot.is_some() == room.is_some() {
        return Err(Error::NotAllowed);
    }
    let row: Option<(String, String, String,u64,Option<Vec<u8>>)> = tx
        .query_row(
            "SELECT COALESCE(b.owner,rf.owner),t.kind,t.lifecycle,t.revision,t.lifecycle_holder FROM threads t
             LEFT JOIN bots b ON b.id=t.bot LEFT JOIN room_floor rf ON rf.thread=t.id
             WHERE t.id=?1 AND ((?2 IS NULL AND rf.thread IS NOT NULL)
                          OR (rf.thread IS NULL AND t.bot=?2))",
            params![thread.to_string(), bot.map(|b| b.to_string())],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?,r.get(3)?,r.get(4)?)),
        )
        .optional()?;
    let Some((owner, kind, lifecycle, revision, holder)) = row else {
        return Err(Error::NotAllowed);
    };
    if owner != who.owner {
        return Err(Error::NotAllowed);
    }
    if kind == "main" || lifecycle != "trashed" {
        return Err(Error::NotAllowed);
    }
    if let Some(confirmed) = room {
        let held: LifecycleHolder = decode(holder.as_deref().ok_or(Error::Conflict)?)?;
        if revision != confirmed.revision
            || held.request != confirmed.source
            || held.lifecycle != Lifecycle::Trashed
        {
            return Err(Error::Conflict);
        }
    }
    Ok(Purged {
        bot,
        whole: false,
        threads: vec![thread],
        workspace: None,
        pages: vec![],
    })
}
