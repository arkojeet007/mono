// SPDX-License-Identifier: MPL-2.0
//! Bot asks are durable messages, never held provider calls. All helpers run
//! inside the caller's engine transaction and perform no external work.
use super::*;
use crate::authority::Resolution;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ask {
    pub id: Uuid,
    pub to: Uuid,
    /// Work offered to this turn, not an arbitrary context message.
    pub source_message: Uuid,
    pub body: String,
    /// Omitted opens a side thread; supplied must be the caller's own thread.
    pub thread: Option<Uuid>,
    pub deadline_ms: Option<i64>,
}

pub(crate) fn chain(c: &Connection, thread: Uuid) -> Result<Uuid, Error> {
    let found: Option<String> = c
        .query_row(
            "SELECT chain FROM thread_chains WHERE thread=?1",
            [thread.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(found) = found {
        return id(found);
    }
    c.execute(
        "INSERT INTO bot_chains(id) VALUES (?1)",
        [thread.to_string()],
    )?;
    c.execute(
        "INSERT INTO thread_chains(thread,chain) VALUES (?1,?1)",
        [thread.to_string()],
    )?;
    Ok(thread)
}

pub(crate) fn person_message(c: &Connection, thread: Uuid) -> Result<(), Error> {
    let chain = chain(c, thread)?;
    c.execute(
        "UPDATE bot_chains SET messages=0 WHERE id=?1",
        [chain.to_string()],
    )?;
    // A person's intervention starts a new automatic exchange, while child
    // threads retain the same accounting owner and cannot reset it themselves.
    c.execute("DELETE FROM chain_bots WHERE chain=?1", [chain.to_string()])?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn permitted(c: &Connection, from: Uuid, to: Uuid) -> Result<(), Error> {
    crate::reach::destination(c, from, to, None, None, None).map(|_| ())
}

pub(crate) fn participant(c: &Connection, thread: Uuid, bot: Uuid) -> Result<(), Error> {
    if c.execute(
        "INSERT OR IGNORE INTO participants(thread,participant,kind) VALUES (?1,?2,'bot')",
        params![thread.to_string(), bot.to_string()],
    )? > 0
    {
        crate::configuration::seed(c, bot, thread)?;
    }
    Ok(())
}

pub(crate) fn wake(
    c: &Connection,
    thread: Uuid,
    message: Uuid,
    bot: Uuid,
    expired: bool,
    now: i64,
) -> Result<(), Error> {
    enqueue_recipient(c, thread, message, bot, expired, now, Order::Person(0))
}

pub(super) enum Order {
    Person(usize),
    Handoff,
}

pub(super) fn enqueue_recipient(
    c: &Connection,
    thread: Uuid,
    message: Uuid,
    bot: Uuid,
    expired: bool,
    now: i64,
    order: Order,
) -> Result<(), Error> {
    let (priority, ordinal) = match order {
        Order::Person(ordinal) => (0, ordinal),
        Order::Handoff => (1, 0),
    };
    let obligation = Uuid::new_v4();
    c.execute("INSERT INTO obligations(id,thread,message,bot,state,accepted_at_ms) VALUES (?1,?2,?3,?4,?5,?6)",
        params![obligation.to_string(),thread.to_string(),message.to_string(),bot.to_string(),if expired {"expired"} else {"owed"},now])?;
    if !expired {
        c.execute(
            "INSERT INTO inbox(id,thread,message,bot,accepted_at_ms,priority,recipient_ordinal) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                obligation.to_string(),
                thread.to_string(),
                message.to_string(),
                bot.to_string(),
                now,
                priority,
                ordinal
            ],
        )?;
    }
    c.execute(
        "UPDATE bots SET folder_frozen_at_ms=COALESCE(folder_frozen_at_ms,?2) WHERE id=?1",
        params![bot.to_string(), now],
    )?;
    Ok(())
}

pub(crate) enum Pointer {
    Conversation,
    Assignment,
    Routine { occurrence: Uuid, reply: Uuid },
}

pub(crate) fn reference(
    c: &Connection,
    thread: Uuid,
    child: Uuid,
    sender: Uuid,
    now: i64,
) -> Result<(), Error> {
    if thread != child {
        pointer(c, thread, child, sender, Pointer::Conversation, now)?;
    }
    Ok(())
}

pub(crate) fn pointer(
    c: &Connection,
    thread: Uuid,
    child: Uuid,
    sender: Uuid,
    pointer: Pointer,
    now: i64,
) -> Result<Uuid, Error> {
    if thread == child {
        return Err(Error::InvalidRequest);
    }
    let item = match pointer {
        Pointer::Conversation => json!({"thread":child}),
        Pointer::Assignment => json!({"thread":child,"ref_kind":"assignment"}),
        Pointer::Routine { occurrence, reply } => json!({
            "thread":child,"ref_kind":"routine","occurrence":occurrence,"reply":reply,"kind":"routine_result"
        }),
    };
    // Older Routine cards have an occurrence and no ref_kind. A reference
    // to another run of the same thread must never absorb this one.
    let existing:Option<String> = c.query_row(
        "SELECT id FROM messages WHERE thread=?1 AND kind='thread_reference'
         AND json_extract(CAST(payload AS TEXT),'$.references[0].thread')=?2
         AND json_extract(CAST(payload AS TEXT),'$.references[0].occurrence') IS ?3
         AND (?3 IS NOT NULL OR json_extract(CAST(payload AS TEXT),'$.references[0].ref_kind') IS ?4)
         LIMIT 1",
        params![thread.to_string(),child.to_string(),item["occurrence"].as_str(),item["ref_kind"].as_str()],
        |r| r.get(0),
    ).optional()?;
    if let Some(key) = existing {
        return id(key);
    }
    let card = Uuid::new_v4();
    let content = Content {
        body: String::new(),
        attachments: vec![],
        references: vec![item],
        in_reply_to: None,
        deadline_ms: None,
        reply_to: ReplyTo::Thread,
    };
    c.execute("INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms) VALUES (?1,?2,?3,?4,'thread_reference',?5,'published',?6)",
            params![card.to_string(),thread.to_string(),next_sequence(c,thread)?,sender.to_string(),encode(&content)?,now])?;
    Ok(card)
}

#[cfg(test)]
pub(crate) fn ask(
    db: &mut Database,
    identity: &Resolution,
    request: &Ask,
    now: i64,
) -> Result<Value, Error> {
    ask_scoped(db, identity, request, now, None)
}
pub(crate) fn ask_scoped(
    db: &mut Database,
    identity: &Resolution,
    request: &Ask,
    now: i64,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<Value, Error> {
    if request.id.is_nil()
        || request.to.is_nil()
        || request.source_message.is_nil()
        || request.body.trim().is_empty()
        || encode(request)?.len() > crate::person::MAX_COMMAND_BYTES
        || request.to == identity.bot
        || request.thread.is_some_and(|t| t != identity.thread)
    {
        return Err(Error::InvalidRequest);
    }
    let subject = format!("bot:{}:{}", identity.bot, identity.thread);
    let digest = receipts::digest("message-bot", request)?;
    let tx = db.connection.transaction()?;
    let row = turns::turn_row(&tx, identity.binding.turn)?;
    if row.2 != "running"
        || row.0 != identity.thread.to_string()
        || row.1 != identity.bot.to_string()
    {
        return Err(Error::StaleTurn);
    }
    // A legacy direct ask can create participants or open a side thread.
    // Neither is a valid substitute for the person's Room membership decision.
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM room_floor WHERE thread=?1)
              OR EXISTS(SELECT 1 FROM thread_assignments WHERE thread=?1)",
        [identity.thread.to_string()],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(Error::NotAllowed);
    }
    let workspace =
        crate::reach::destination(&tx, identity.bot, request.to, identity.task, profile, None)?;
    let may_ask: bool = tx.query_row(
        "SELECT may_ask FROM bots WHERE id=?1",
        [identity.bot.to_string()],
        |r| r.get(0),
    )?;
    if !may_ask {
        return Err(Error::NotAllowed);
    }
    if let Some(answer) = receipts::find::<Value>(&tx, &subject, request.id, &digest)? {
        return Ok(answer);
    }
    // Tool arrival may beat the provider's acceptance observation. As with a
    // native write, a bound effect may start from offered work; it does not
    // turn that delivery into accepted evidence or answer its obligations.
    let valid: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM obligations o JOIN delivery_obligations x ON x.obligation=o.id JOIN deliveries d ON d.id=x.delivery WHERE o.message=?1 AND o.bot=?2 AND o.thread=?3 AND o.state='delivered' AND d.turn=?4 AND d.state IN ('offered','accepted'))",
        params![request.source_message.to_string(),identity.bot.to_string(),identity.thread.to_string(),identity.binding.turn.id.to_string()], |r| r.get(0))?;
    if !valid {
        return Err(Error::NotAllowed);
    }
    let chain = chain(&tx, identity.thread)?;
    // **Any number of Bots; 20 messages each** (Steven, 2026-11-29: "Are
    // we capping the number of bots? If yes, let's not."). A Bot may ask
    // as many Bots as it likes, in one turn or across the exchange; what
    // stops two Bots answering each other for ever is that each may send
    // [`BOT_MESSAGES`] until the person sends a message.
    if sent(&tx, chain, identity.bot)? >= BOT_MESSAGES {
        limit_notice(&tx, chain, identity.bot, identity.binding.turn, now)?;
        let answer = json!({"status":"refused","code":"bot_chain_limit"});
        receipts::save(&tx, &subject, request.id, &digest, &answer, now)?;
        tx.commit()?;
        return Ok(answer);
    }
    let thread = if let Some(thread) = request.thread {
        thread
    } else {
        let thread = Uuid::new_v4();
        tx.execute("INSERT INTO threads(id,bot,kind,title,lifecycle,origin_thread,origin_message,created_at_ms,updated_at_ms) VALUES (?1,?2,'between_bots','','active',?3,?4,?5,?5)",
            params![thread.to_string(),identity.bot.to_string(),identity.thread.to_string(),request.source_message.to_string(),now])?;
        tx.execute(
            "INSERT INTO thread_chains(thread,chain) VALUES (?1,?2)",
            params![thread.to_string(), chain.to_string()],
        )?;
        participant(&tx, thread, identity.bot)?;
        thread
    };
    participant(&tx, thread, request.to)?;
    let (source_thread, source): (String, Vec<u8>) = tx.query_row(
        "SELECT thread,payload FROM messages WHERE id=?1",
        [request.source_message.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let source: Content = decode(&source)?;
    let deadline = match (source.deadline_ms, request.deadline_ms) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };
    let message = Uuid::new_v4();
    let content = Content {
        body: request.body.clone(),
        attachments: vec![],
        references: vec![
            json!({"kind":"origin","thread":identity.thread,"message":request.source_message}),
        ],
        in_reply_to: if thread.to_string() == source_thread {
            Some(request.source_message)
        } else {
            None
        },
        deadline_ms: deadline,
        reply_to: ReplyTo::Thread,
    };
    let sequence = next_sequence(&tx, thread)?;
    tx.execute("INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms) VALUES (?1,?2,?3,?4,'words',?5,'accepted',?6)",
        params![message.to_string(),thread.to_string(),sequence,identity.bot.to_string(),crate::reach::directed(&tx,encode(&content)?,Some(workspace),&[request.to])?,now])?;
    tx.execute("INSERT INTO bot_dispatches(message,origin_thread,origin_message,origin_turn,sender,recipient) VALUES (?1,?2,?3,?4,?5,?6)",
        params![message.to_string(),identity.thread.to_string(),request.source_message.to_string(),identity.binding.turn.id.to_string(),identity.bot.to_string(),request.to.to_string()])?;
    tx.execute(
        "INSERT OR IGNORE INTO turn_recipients(turn,bot) VALUES (?1,?2)",
        params![identity.binding.turn.id.to_string(), request.to.to_string()],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO chain_bots(chain,bot) VALUES (?1,?2),(?1,?3)",
        params![
            chain.to_string(),
            identity.bot.to_string(),
            request.to.to_string()
        ],
    )?;
    count_sent(&tx, chain, identity.bot)?;
    tx.execute(
        "UPDATE bot_chains SET messages=messages+1 WHERE id=?1",
        [chain.to_string()],
    )?;
    wake(
        &tx,
        thread,
        message,
        request.to,
        deadline.is_some_and(|d| now > d),
        now,
    )?;
    reference(&tx, identity.thread, thread, identity.bot, now)?;
    let main: String = tx.query_row(
        "SELECT id FROM threads WHERE bot=?1 AND kind='main'",
        [identity.bot.to_string()],
        |r| r.get(0),
    )?;
    reference(&tx, id(main)?, thread, identity.bot, now)?;
    let answer = json!({"status":"accepted","message":message,"thread":thread,"sequence":sequence});
    receipts::save(&tx, &subject, request.id, &digest, &answer, now)?;
    tx.commit()?;
    Ok(answer)
}

/// Called after marking accepted obligations answered, before committing
/// Publish. Continuations point to the single stored side-thread answer.
pub(crate) fn published(
    c: &Connection,
    turn: Turn,
    message: Uuid,
    thread: Uuid,
    now: i64,
) -> Result<(), Error> {
    let chain = chain(c, thread)?;
    c.execute(
        "UPDATE bot_chains SET messages=messages+1 WHERE id=?1",
        [chain.to_string()],
    )?;
    // An answer is one of the answering Bot's messages: past its allowance
    // it is published, and wakes nobody.
    let bot = id(c.query_row(
        "SELECT bot FROM turns WHERE id=?1",
        [turn.id.to_string()],
        |r| r.get::<_, String>(0),
    )?)?;
    c.execute(
        "INSERT OR IGNORE INTO chain_bots(chain,bot) VALUES (?1,?2)",
        params![chain.to_string(), bot.to_string()],
    )?;
    count_sent(c, chain, bot)?;
    if sent(c, chain, bot)? > BOT_MESSAGES {
        limit_notice(c, chain, bot, turn, now)?;
        return Ok(());
    }
    let targets: Vec<(String,String,Vec<u8>)> = c.prepare("SELECT DISTINCT a.origin_thread,a.sender,t.details FROM bot_dispatches a JOIN obligations o ON o.message=a.message AND o.bot=a.recipient JOIN turns t ON t.id=a.origin_turn JOIN threads h ON h.id=a.origin_thread JOIN messages m ON m.id=a.message WHERE o.answered_by=?1 AND json_extract(CAST(m.payload AS TEXT),'$.references[0].kind') IS NOT 'room_handoff' AND t.stopped=0 AND h.lifecycle='active' AND (json_extract(CAST(m.payload AS TEXT),'$.deadline_ms') IS NULL OR json_extract(CAST(m.payload AS TEXT),'$.deadline_ms')>=?2) AND EXISTS(SELECT 1 FROM delivery_obligations x JOIN deliveries d ON d.id=x.delivery WHERE x.obligation=o.id AND d.turn=?3 AND d.state='accepted')")?
        .query_map(params![message.to_string(),now,turn.id.to_string()], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?.collect::<Result<_,_>>()?;
    for (origin, asker, details) in targets {
        let origin = id(origin)?;
        let asker = id(asker)?;
        // A Bot explicitly trashed or archived cannot be revived by an answer.
        let active: bool = c.query_row(
            "SELECT lifecycle='active' FROM bots WHERE id=?1",
            [asker.to_string()],
            |r| r.get(0),
        )?;
        // A side conversation may have been requested before an upgrade.
        // Its reply remains readable through the original pointer. A Room
        // accepts autonomous work only through an explicit member handoff.
        let upgraded: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM room_floor WHERE thread=?1)",
            [origin.to_string()],
            |r| r.get(0),
        )?;
        if active && !upgraded {
            if let Some(workspace) = crate::reach::continuation(c, message, asker, &details)? {
                // Keep the published answer while refusing to start foreign
                // work at home after the asking Bot became ordinary.
                super::refusal::notice(
                    c,
                    asker,
                    origin,
                    message,
                    "workspace_unavailable",
                    Some(workspace),
                    now,
                )?;
            } else {
                wake(c, origin, message, asker, false, now)?;
            }
        }
    }
    Ok(())
}

/// How many messages one Bot may send to other Bots in an automatic
/// exchange before the person's next message: asks and answers alike.
const BOT_MESSAGES: u64 = 20;

/// What `bot` has sent in `chain` since the person last wrote.
fn sent(c: &Connection, chain: Uuid, bot: Uuid) -> Result<u64, Error> {
    Ok(c.query_row(
        "SELECT messages FROM chain_bots WHERE chain=?1 AND bot=?2",
        params![chain.to_string(), bot.to_string()],
        |r| r.get(0),
    )
    .optional()?
    .unwrap_or(0))
}

/// One more message from `bot` in `chain`. Its row is there: the ask or
/// the answer put it there first.
fn count_sent(c: &Connection, chain: Uuid, bot: Uuid) -> Result<(), Error> {
    c.execute(
        "UPDATE chain_bots SET messages=messages+1 WHERE chain=?1 AND bot=?2",
        params![chain.to_string(), bot.to_string()],
    )?;
    Ok(())
}

fn limit_notice(
    c: &Connection,
    thread: Uuid,
    bot: Uuid,
    turn: Turn,
    now: i64,
) -> Result<(), Error> {
    let exists: bool=c.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE thread=?1 AND kind='setup_note' AND json_extract(CAST(payload AS TEXT),'$.references[0].notice')='bot_chain_limit' AND json_extract(CAST(payload AS TEXT),'$.references[0].turn')=?2)",params![thread.to_string(),turn.id.to_string()],|r|r.get(0))?;
    if !exists {
        let content = Content {
            body: String::new(),
            attachments: vec![],
            references: vec![json!({"notice":"bot_chain_limit","turn":turn.id})],
            in_reply_to: None,
            deadline_ms: None,
            reply_to: ReplyTo::Thread,
        };
        c.execute("INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms) VALUES (?1,?2,?3,?4,'setup_note',?5,'published',?6)", params![Uuid::new_v4().to_string(),thread.to_string(),next_sequence(c,thread)?,bot.to_string(),encode(&content)?,now])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
