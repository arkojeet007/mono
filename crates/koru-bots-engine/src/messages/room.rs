// SPDX-License-Identifier: MPL-2.0
//! Only the person changes Room membership. All routing is checked against
//! the committed membership, inside the same transaction as the enqueue.
use super::*;
use crate::authority::Resolution;
use crate::membership::bot_workspace;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

const MAX_MEMBERS: usize = 8;
const MAX_OWED_AUTONOMOUS_PER_ROOM: u64 = 16;

pub(super) fn distinct(bots: &[Uuid]) -> Result<(), Error> {
    if !(1..=MAX_MEMBERS).contains(&bots.len())
        || bots
            .iter()
            .enumerate()
            .any(|(i, bot)| bot.is_nil() || bots[..i].contains(bot))
    {
        return Err(Error::InvalidRequest);
    }
    Ok(())
}

pub(super) fn authorize_member(
    c: &Connection,
    person: &Person,
    bot: Uuid,
    workspace: Uuid,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<(), Error> {
    authorize_bot(c, person, bot)?;
    crate::reach::Bot::read(c, bot)?.available(workspace, profile)
}

fn member(c: &Connection, thread: Uuid, bot: Uuid) -> Result<bool, Error> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM participants p JOIN bots b ON b.id=p.participant
         WHERE p.thread=?1 AND p.participant=?2 AND p.kind='bot' AND b.lifecycle='active')",
        params![thread.to_string(), bot.to_string()],
        |r| r.get(0),
    )?)
}

/// Authorize every member, including on receipt reads. A Room is never
/// created by granting participation to an otherwise unavailable Bot.
pub(crate) fn authorize_creation(
    c: &Connection,
    who: &Person,
    workspace: Uuid,
    bots: &[Uuid],
    lead: Uuid,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<(), Error> {
    distinct(bots)?;
    if workspace.is_nil() || bots.len() < 2 || !bots.contains(&lead) {
        return Err(Error::InvalidRequest);
    }
    for &bot in bots {
        authorize_member(c, who, bot, workspace, profile)?;
    }
    Ok(())
}

/// The parent conversation already holds the person and lead. Seed each
/// remaining Bot's settings and the floor within the same person change.
pub(crate) fn complete_creation(
    c: &Connection,
    who: &Person,
    thread: Uuid,
    workspace: Uuid,
    bots: &[Uuid],
    lead: Uuid,
    now: i64,
) -> Result<(), Error> {
    for &bot in bots {
        if bot != lead {
            collaboration::participant(c, thread, bot)?;
        }
    }
    verify_members(c, thread, bots)?;
    create(c, who, thread, workspace, lead, now)
}

fn size(c: &Connection, thread: Uuid) -> Result<usize, Error> {
    Ok(c.query_row(
        "SELECT count(*) FROM participants WHERE thread=?1 AND kind='bot'",
        [thread.to_string()],
        |r| r.get(0),
    )?)
}

pub(super) fn verify_members(c: &Connection, thread: Uuid, bots: &[Uuid]) -> Result<(), Error> {
    if size(c, thread)? != bots.len() {
        return Err(Error::NotAllowed);
    }
    for &bot in bots {
        if !member(c, thread, bot)? {
            return Err(Error::NotAllowed);
        }
    }
    Ok(())
}

pub(super) fn create(
    c: &Connection,
    who: &Person,
    thread: Uuid,
    workspace: Uuid,
    lead: Uuid,
    now: i64,
) -> Result<(), Error> {
    c.execute(
        "INSERT INTO room_floor(thread,owner,workspace_id,lead_bot,last_active_bot,updated_at_ms)
         VALUES (?1,?2,?3,?4,
           (SELECT m.sender FROM messages m JOIN participants p ON p.thread=m.thread
             AND p.participant=m.sender AND p.kind='bot'
            WHERE m.thread=?1 AND m.kind='words' AND m.state='published'
            ORDER BY m.sequence DESC LIMIT 1),?5)",
        params![
            thread.to_string(),
            who.owner,
            workspace.to_string(),
            lead.to_string(),
            now
        ],
    )?;
    Ok(())
}

/// A Room never parses names or accepts a mention as a membership grant.
pub(super) fn recipients(
    c: &Connection,
    thread: Uuid,
    envelope: &Envelope,
    now: i64,
) -> Result<Vec<Uuid>, Error> {
    let key = thread.to_string();
    let floor: Option<(Option<String>, Option<String>)> = c
        .query_row(
            "SELECT lead_bot,last_active_bot FROM room_floor WHERE thread=?1",
            [&key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((lead, last)) = floor {
        let recipients = if envelope.mentions.is_empty() {
            let lead = lead.ok_or(Error::NeedsLead)?;
            vec![id(last.unwrap_or(lead))?]
        } else {
            distinct(&envelope.mentions)?;
            envelope.mentions.clone()
        };
        for &bot in &recipients {
            if !member(c, thread, bot)? {
                return Err(Error::NotAllowed);
            }
            // The enqueue transaction checks each recipient against the Room's workspace.
        }
        c.execute(
            "UPDATE room_floor SET hop_count=0,paused_reason=NULL,updated_at_ms=?2 WHERE thread=?1",
            params![key, now],
        )?;
        Ok(recipients)
    } else {
        let bot = id(c.query_row("SELECT bot FROM threads WHERE id=?1", [&key], |r| r.get(0))?)?;
        if !envelope.mentions.is_empty() && envelope.mentions != [bot] {
            return Err(Error::NotAllowed);
        }
        Ok(vec![bot])
    }
}

#[derive(Clone, Copy, Serialize)]
pub(crate) enum Change {
    AddParticipant(Uuid),
    SetRoomLead(Uuid),
    RemoveRoomMember(Uuid),
    ContinueRoom(Uuid),
}

/// The head's immutable id changes across budget windows. Even after
/// recovery it still names the exact offered work, unlike a timestamp.
pub(crate) fn queue_target(c: &Connection, thread: Uuid) -> Result<Option<Uuid>, Error> {
    c.query_row(
        "SELECT i.id FROM inbox i JOIN messages m ON m.id=i.message
         JOIN obligations o ON o.id=i.id JOIN room_floor rf ON rf.thread=i.thread
         WHERE i.thread=?1 AND i.priority=1 AND o.state IN ('owed','delivered')
         ORDER BY m.sequence,i.recipient_ordinal,i.id LIMIT 1",
        [thread.to_string()],
        |r| r.get::<_, String>(0),
    )
    .optional()?
    .map(id)
    .transpose()
}

pub(crate) fn pause_target(c: &Connection, thread: Uuid) -> Result<Option<Uuid>, Error> {
    if c.query_row(
        "SELECT EXISTS(SELECT 1 FROM room_floor WHERE thread=?1 AND paused_reason='hop_limit')",
        [thread.to_string()],
        |r| r.get::<_, bool>(0),
    )? {
        queue_target(c, thread)
    } else {
        Ok(None)
    }
}

impl Database {
    pub fn continue_room(
        &mut self,
        person: &Person,
        command: Uuid,
        thread: Uuid,
        target: Uuid,
        now: i64,
    ) -> Result<Receipt<()>, Error> {
        change(
            self,
            person,
            command,
            thread,
            Change::ContinueRoom(target),
            now,
            None,
        )
    }
}

pub(crate) fn change(
    db: &mut Database,
    person: &Person,
    command: Uuid,
    thread: Uuid,
    change: Change,
    now: i64,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<Receipt<()>, Error> {
    if command.is_nil() || thread.is_nil() {
        return Err(Error::InvalidRequest);
    }
    let digest = receipts::digest("room", &(thread, change))?;
    let subject = person.receipt_subject();
    let tx = db.connection.transaction()?;
    authorize_thread(&tx, person, thread)?;
    if let Some(answer) = receipts::find(&tx, &subject, command, &digest)? {
        return Ok(Receipt {
            answer,
            replayed: true,
        });
    }
    let key = thread.to_string();
    let (starter, home, room): (Option<String>, String, bool) = tx
        .query_row(
            concat!(
                "SELECT t.bot, COALESCE(rf.workspace_id,a.workspace_id,",
                bot_workspace!(home "b.access"),
                "),
                rf.thread IS NOT NULL
         FROM threads t LEFT JOIN bots b ON b.id=t.bot LEFT JOIN room_floor rf ON rf.thread=t.id LEFT JOIN thread_assignments a ON a.thread=t.id
         WHERE t.id=?1 AND t.kind='conversation' AND t.lifecycle='active'
           AND COALESCE(b.owner,rf.owner)=?2"
            ),
            params![key, person.owner],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(Error::NotAllowed)?;
    let workspace = id(home)?;
    match change {
        Change::AddParticipant(bot) => {
            authorize_member(&tx, person, bot, workspace, profile)?;
            if member(&tx, thread, bot)? || size(&tx, thread)? >= MAX_MEMBERS {
                return Err(Error::Conflict);
            }
            if !room {
                let existing = id(starter.ok_or(Error::NotAllowed)?)?;
                authorize_member(&tx, person, existing, workspace, profile)?;
                create(&tx, person, thread, workspace, existing, now)?;
            } else if starter.is_none() {
                tx.execute(
                    "UPDATE threads SET bot=?2 WHERE id=?1",
                    params![key, bot.to_string()],
                )?;
                tx.execute(
                    "UPDATE room_floor SET lead_bot=?2 WHERE thread=?1",
                    params![key, bot.to_string()],
                )?;
            }
            collaboration::participant(&tx, thread, bot)?;
            // A rejoining Bot must have a single identity in the Room.
            tx.execute("UPDATE room_floor SET removed_participants_json=CAST((
                SELECT json_group_array(json(value)) FROM json_each(CAST(removed_participants_json AS TEXT))
                WHERE json_extract(value,'$.bot_id')<>?2) AS BLOB) WHERE thread=?1",
                params![key,bot.to_string()])?;
            tx.execute(
                "UPDATE room_floor SET updated_at_ms=?2 WHERE thread=?1",
                params![key, now],
            )?;
            note(
                &tx,
                thread,
                &person.sender,
                json!({"kind":"participant_added","bot":bot}),
                now,
            )?;
        }
        Change::RemoveRoomMember(bot) => {
            authorize_member(&tx, person, bot, workspace, profile)?;
            if !room || !member(&tx, thread, bot)? {
                return Err(Error::NotAllowed);
            }
            let lead: Option<String> = tx.query_row(
                "SELECT lead_bot FROM room_floor WHERE thread=?1",
                [&key],
                |r| r.get(0),
            )?;
            let lead = lead.ok_or(Error::NeedsLead)?;
            let target = bot.to_string();
            if lead == target || !member(&tx, thread, id(lead.clone())?)? {
                return Err(Error::NeedsLead);
            }
            // Do not detach a live provider or abandon a pending decision.
            let free: bool = tx.query_row(
                concat!("SELECT ", turns::floor::free!("?1", "?2", "0")),
                params![key, target],
                |r| r.get(0),
            )?;
            if !free {
                return Err(Error::TurnRunning);
            }
            turns::floor::invalidate(&tx, &key, now)?;
            tx.execute(
                "UPDATE credentials SET revoked=1 WHERE thread=?1 AND bot=?2",
                params![key, target],
            )?;
            tx.execute(
                "UPDATE obligations SET state='cancelled' WHERE thread=?1 AND bot=?2
                        AND state IN ('owed','delivered')",
                params![key, target],
            )?;
            tx.execute(
                "DELETE FROM inbox WHERE thread=?1 AND bot=?2",
                params![key, target],
            )?;
            tx.execute("UPDATE room_floor SET last_active_bot=NULLIF(last_active_bot,?2),updated_at_ms=?3,
                paused_reason=CASE WHEN EXISTS(SELECT 1 FROM inbox WHERE thread=?1 AND priority=1) THEN paused_reason END,
                removed_participants_json=CAST(json_insert(CAST(removed_participants_json AS TEXT),'$[#]',
                  json_object('bot_id',?2,'name',(SELECT name FROM bots WHERE id=?2),
                              'avatar',(SELECT avatar FROM bots WHERE id=?2))) AS BLOB)
                WHERE thread=?1",params![key,target,now])?;
            tx.execute(
                "UPDATE threads SET bot=CASE WHEN bot=?2 THEN ?3 ELSE bot END,
                        revision=revision+1 WHERE id=?1",
                params![key, target, lead],
            )?;
            tx.execute(
                "DELETE FROM conversation_settings WHERE thread=?1 AND bot=?2",
                params![key, target],
            )?;
            tx.execute(
                "DELETE FROM participants WHERE thread=?1 AND participant=?2 AND kind='bot'",
                params![key, target],
            )?;
            note(
                &tx,
                thread,
                &person.sender,
                json!({"kind":"participant_removed","bot":bot}),
                now,
            )?;
        }
        Change::SetRoomLead(bot) => {
            authorize_member(&tx, person, bot, workspace, profile)?;
            if !room || !member(&tx, thread, bot)? {
                return Err(Error::NotAllowed);
            }
            tx.execute(
                "UPDATE room_floor SET lead_bot=?2,updated_at_ms=?3 WHERE thread=?1",
                params![key, bot.to_string(), now],
            )?;
        }
        Change::ContinueRoom(target) => {
            if pause_target(&tx, thread)? != Some(target) {
                return Err(Error::StaleTurn);
            }
            if tx.execute(
                "UPDATE room_floor SET paused_reason=NULL,hop_count=0,updated_at_ms=?2
                WHERE thread=?1 AND paused_reason='hop_limit'",
                params![key, now],
            )? != 1
            {
                return Err(Error::Conflict);
            }
        }
    }
    turns::floor::invalidate(&tx, &key, now)?;
    receipts::save(&tx, &subject, command, &digest, &(), now)?;
    tx.commit()?;
    match change {
        Change::AddParticipant(bot) => {
            tracing::info!(target:"koru_bots::assign", %thread, %bot, "room participant added")
        }
        Change::RemoveRoomMember(bot) => {
            tracing::info!(target:"koru_bots::assign", %thread, %bot, "room participant removed")
        }
        Change::SetRoomLead(bot) => {
            tracing::info!(target:"koru_bots::assign", %thread, %bot, "room lead selected")
        }
        Change::ContinueRoom(_) => {
            tracing::info!(target:"koru_bots::assign", %thread, "room continued")
        }
    }
    Ok(Receipt {
        answer: (),
        replayed: false,
    })
}

fn note(
    c: &Connection,
    thread: Uuid,
    sender: &str,
    reference: Value,
    now: i64,
) -> Result<Uuid, Error> {
    let message = Uuid::new_v4();
    let content = Content {
        body: String::new(),
        attachments: vec![],
        references: vec![reference],
        in_reply_to: None,
        deadline_ms: None,
        reply_to: ReplyTo::Thread,
    };
    c.execute(
        "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms)
               VALUES (?1,?2,?3,?4,'setup_note',?5,'published',?6)",
        params![
            message.to_string(),
            thread.to_string(),
            next_sequence(c, thread)?,
            sender,
            encode(&content)?,
            now
        ],
    )?;
    Ok(message)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Handoff {
    request_id: Uuid,
    to: Uuid,
    body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    follow_up: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Suggest {
    request_id: Uuid,
    to: Uuid,
}

/// Only an answered, turn-bound handoff with a requested follow-up can
/// return the answer. Recheck both membership and the originating turn.
pub(super) fn follow_ups(
    c: &Connection,
    turn: Turn,
    room: Uuid,
) -> Result<std::collections::BTreeMap<Uuid, String>, Error> {
    let mut query=c.prepare("SELECT a.sender,json_extract(CAST(m.payload AS TEXT),'$.references[0].follow_up')
        FROM deliveries d JOIN delivery_obligations x ON x.delivery=d.id
        JOIN obligations o ON o.id=x.obligation JOIN bot_dispatches a ON a.message=o.message AND a.recipient=o.bot
        JOIN messages m ON m.id=a.message JOIN turns t ON t.id=a.origin_turn
        JOIN participants p ON p.thread=a.origin_thread AND p.participant=a.sender AND p.kind='bot'
        JOIN bots b ON b.id=a.sender JOIN threads h ON h.id=a.origin_thread
        JOIN room_floor rf ON rf.thread=a.origin_thread
        WHERE (b.scope='profile' OR json_extract(CAST(b.access AS TEXT),'$.workspace')=rf.workspace_id)
        AND d.turn=?1 AND d.state='accepted' AND o.state='delivered' AND t.stopped=0
        AND a.origin_thread=?2 AND m.thread=?2 AND h.lifecycle='active' AND b.lifecycle='active'
        AND json_extract(CAST(m.payload AS TEXT),'$.references[0].kind')='room_handoff'
        AND json_type(CAST(m.payload AS TEXT),'$.references[0].follow_up')='text' ORDER BY m.sequence")?;
    let mut tasks = std::collections::BTreeMap::<Uuid, String>::new();
    for row in query.query_map(params![turn.id.to_string(), room.to_string()], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })? {
        let (asker, task) = row?;
        tasks
            .entry(id(asker)?)
            .and_modify(|prior| {
                prior.push('\n');
                prior.push_str(&task);
            })
            .or_insert(task);
    }
    Ok(tasks)
}

/// Called only with the carrier's authenticated, turn-bound identity. The
/// provider cannot supply a thread, sender, owner or generation.
pub(crate) fn tool_scoped(
    db: &mut Database,
    identity: &Resolution,
    name: &str,
    arguments: &Value,
    now: i64,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<Value, Error> {
    let (request, to, body) = match name {
        "handoff_in_room" => {
            let h: Handoff =
                serde_json::from_value(arguments.clone()).map_err(|_| Error::InvalidRequest)?;
            if h.body.trim().is_empty() || encode(&h)?.len() > crate::person::MAX_COMMAND_BYTES {
                return Err(Error::InvalidRequest);
            }
            if h.follow_up.as_ref().is_some_and(|s| s.trim().is_empty()) {
                return Err(Error::InvalidRequest);
            }
            (h.request_id, h.to, Some((h.body, h.follow_up)))
        }
        "suggest_participant" => {
            let s: Suggest =
                serde_json::from_value(arguments.clone()).map_err(|_| Error::InvalidRequest)?;
            (s.request_id, s.to, None)
        }
        _ => return Err(Error::InvalidRequest),
    };
    let bot = identity.bot;
    let thread = identity.thread;
    if request.is_nil() || to.is_nil() || bot == to {
        return Err(Error::InvalidRequest);
    }
    let tx = db.connection.transaction()?;
    let turn = turns::turn_row(&tx, identity.binding.turn)?;
    if turn.0 != thread.to_string() || turn.1 != bot.to_string() || turn.2 != "running" {
        return Err(Error::StaleTurn);
    }
    let room: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM room_floor WHERE thread=t.id)
         FROM threads t JOIN participants p ON p.thread=t.id AND p.kind='bot'
         JOIN bots b ON b.id=p.participant
         WHERE t.id=?1 AND t.lifecycle='active' AND t.kind='conversation'
            AND b.id=?2 AND b.lifecycle='active' AND b.may_ask=1",
            params![thread.to_string(), bot.to_string()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Error::NotAllowed)?;
    let subject = format!("bot:{bot}:{thread}");
    let digest = receipts::digest(name, arguments)?;
    let room_workspace = tx
        .query_row(
            "SELECT workspace_id FROM room_floor WHERE thread=?1",
            [thread.to_string()],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .map(id)
        .transpose()?;
    let workspace =
        crate::reach::destination(&tx, bot, to, identity.task, profile, room_workspace)?;
    if let Some(answer) = receipts::find(&tx, &subject, request, &digest)? {
        return Ok(answer);
    }
    let message = if let Some((body, follow_up)) = body {
        if !room || !member(&tx, thread, to)? {
            return Err(Error::NotAllowed);
        }
        let backlog: u64 = tx.query_row(
            "SELECT count(*) FROM inbox i JOIN obligations o ON o.id=i.id
             WHERE i.thread=?1 AND i.priority=1 AND o.state IN ('owed','delivered')",
            [thread.to_string()],
            |r| r.get(0),
        )?;
        if backlog >= MAX_OWED_AUTONOMOUS_PER_ROOM {
            return Err(Error::QueueFull);
        }
        let id = Uuid::new_v4();
        let mut reference = json!({"kind":"room_handoff","to":to});
        if let Some(task) = follow_up {
            reference["follow_up"] = json!(task);
        }
        let content = Content {
            body,
            attachments: vec![],
            references: vec![reference],
            in_reply_to: None,
            deadline_ms: None,
            reply_to: ReplyTo::Thread,
        };
        tx.execute(
            "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms)
            VALUES (?1,?2,?3,?4,'words',?5,'accepted',?6)",
            params![
                id.to_string(),
                thread.to_string(),
                next_sequence(&tx, thread)?,
                bot.to_string(),
                crate::reach::directed(&tx, encode(&content)?, Some(workspace), &[to])?,
                now
            ],
        )?;
        let origin:String=tx.query_row("SELECT o.message FROM delivery_obligations x JOIN deliveries d ON x.delivery=d.id
                JOIN obligations o ON o.id=x.obligation JOIN messages m ON m.id=o.message
                WHERE d.turn=?1 AND d.state IN ('offered','accepted') AND o.bot=?2 ORDER BY m.sequence LIMIT 1",
                params![identity.binding.turn.id.to_string(),bot.to_string()],|r|r.get(0)).optional()?.ok_or(Error::NotAllowed)?;
        tx.execute("INSERT INTO bot_dispatches(message,origin_thread,origin_message,origin_turn,sender,recipient) VALUES (?1,?2,?3,?4,?5,?6)",
            params![id.to_string(),thread.to_string(),origin,identity.binding.turn.id.to_string(),bot.to_string(),to.to_string()])?;
        collaboration::enqueue_recipient(
            &tx,
            thread,
            id,
            to,
            false,
            now,
            collaboration::Order::Handoff,
        )?;
        id
    } else {
        if member(&tx, thread, to)? || size(&tx, thread)? >= MAX_MEMBERS {
            return Err(Error::Conflict);
        }
        // This note grants no access. The existing AddParticipant command
        // revalidates every constraint when the person confirms it.
        note(
            &tx,
            thread,
            &bot.to_string(),
            json!({"kind":"suggest_participant","bot":to}),
            now,
        )?
    };
    let answer = json!({"message":message,"thread":thread,"to":to});
    receipts::save(&tx, &subject, request, &digest, &answer, now)?;
    tx.commit()?;
    Ok(answer)
}
