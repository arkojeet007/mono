// SPDX-License-Identifier: MPL-2.0
use super::*;
use rusqlite::{Connection, params};

fn name(text: &str) -> Result<(), Error> {
    if text.trim().is_empty() || text.chars().count() > 256 {
        Err(Error::InvalidRequest)
    } else {
        Ok(())
    }
}
fn pages(role: Option<Uuid>, knowledge: &[Uuid], memory: Option<Uuid>) -> Result<(), Error> {
    if knowledge.len() > 16
        || role
            .iter()
            .chain(knowledge)
            .chain(memory.iter())
            .any(Uuid::is_nil)
        || knowledge
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != knowledge.len()
    {
        Err(Error::InvalidRequest)
    } else {
        Ok(())
    }
}
fn policy(access: &CapturedBotPolicy) -> Result<(), Error> {
    if !access.valid()
        || access.workspace.as_uuid().is_nil()
        || access.selected_pages.iter().any(|id| id.as_uuid().is_nil())
        || !access.connections.is_empty()
    {
        Err(Error::InvalidRequest)
    } else {
        Ok(())
    }
}
pub(crate) fn validate_definition(d: &Definition) -> Result<(), Error> {
    name(&d.name)?;
    d.configuration.validate()?;
    pages(d.role, &d.knowledge, d.memory)?;
    policy(&d.access)
}
/// Caller owns the transaction and has checked any creation reservation.
pub(crate) fn create(
    c: &Connection,
    who: &Person,
    bot: Uuid,
    d: &Definition,
    now: i64,
) -> Result<Value, Error> {
    if bot.is_nil() {
        return Err(Error::InvalidRequest);
    }
    validate_definition(d)?;
    let exists: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1)",
        [bot.to_string()],
        |r| r.get(0),
    )?;
    if exists {
        return Err(Error::Conflict);
    }
    c.execute("INSERT INTO bots(id,owner,name,settings,access,role_page,knowledge_pages,memory_page,visibility,created_at_ms,updated_at_ms,avatar) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'private',?9,?9,?10)",params![bot.to_string(),who.owner,d.name,encode(&d.configuration)?,encode(&d.access)?,d.role.map(|id|id.to_string()),encode(&d.knowledge)?,d.memory.map(|id|id.to_string()),now,d.avatar])?;
    conversation(c, who, bot, "main", "", now)?;
    value(read::bot(c, who, bot)?)
}
pub(super) fn authorize(
    c: &Connection,
    who: &Person,
    action: &Change,
    profile: Option<&ProfileWorkspaces>,
) -> Result<(), Error> {
    match action {
        Change::SetScope {
            bot,
            workspace,
            profile: expected,
            ..
        } => {
            owner(c, who, *bot)?;
            let proof = profile.ok_or(Error::NotAllowed)?;
            if who.sender != format!("person:{}", who.owner)
                || proof.workspace != *workspace
                || proof.profile != *expected
            {
                return Err(Error::NotAllowed);
            }
            proof.selection(&who.owner)?;
            let eligible:bool=c.query_row(
                "SELECT lifecycle='active' AND json_extract(CAST(access AS TEXT),'$.workspace')=?2 FROM bots WHERE id=?1",
                params![bot.to_string(), workspace.to_string()],|row|row.get(0))?;
            if !eligible {
                return Err(Error::NotAllowed);
            }
            Ok(())
        }
        Change::CreateRoom {
            workspace,
            bots,
            lead,
            ..
        } => messages::room::authorize_creation(c, who, *workspace, bots, *lead, profile),
        Change::ConversationSettings { bot, thread, .. } => {
            owner(c, who, *bot)?;
            messages::authorize_thread(c, who, *thread)
        }
        Change::Create { bot, .. } => {
            let other: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM bots WHERE id=?1 AND owner<>?2)",
                params![bot.to_string(), who.owner],
                |r| r.get(0),
            )?;
            if other {
                Err(Error::NotAllowed)
            } else {
                Ok(())
            }
        }
        Change::HandoffNote { bot, thread, .. } | Change::SwitchAgent { bot, thread, .. } => {
            owner(c, who, *bot)?;
            messages::authorize_thread(c, who, *thread)
        }
        Change::Configure { bot, .. }
        | Change::MoveFolder { bot, .. }
        | Change::Knowledge { bot, .. }
        | Change::Memory { bot, .. }
        | Change::Library { bot, .. }
        | Change::Access { bot, .. }
        | Change::Permissions { bot, .. }
        | Change::Pause { bot, .. }
        | Change::BotLifecycle { bot, .. }
        | Change::ConversationLifecycle { bot, .. }
        | Change::Conversation { bot, .. } => owner(c, who, *bot),
        Change::ThreadLifecycle { thread, .. }
        | Change::Join { thread }
        | Change::Branch { thread, .. }
        | Change::RenameThread { thread, .. }
        | Change::Reask { thread, .. }
        | Change::RetrySetup { thread, .. } => messages::authorize_thread(c, who, *thread),
        Change::Team { .. } => Ok(()),
    }
}
fn revision(
    c: &Connection,
    who: &Person,
    key: Uuid,
    expected: u64,
    active: bool,
) -> Result<Bot, Error> {
    let bot = read::bot(c, who, key)?;
    if bot.revision != expected {
        return Err(Error::RevisionConflict);
    }
    if active && bot.lifecycle != Lifecycle::Active {
        return Err(Error::NotAllowed);
    }
    Ok(bot)
}
fn updated(c: &Connection, bot: Uuid, now: i64) -> Result<(), Error> {
    c.execute(
        "UPDATE bots SET revision=revision+1,updated_at_ms=?2 WHERE id=?1",
        params![bot.to_string(), now],
    )?;
    Ok(())
}
pub(super) fn conversation(
    c: &Connection,
    who: &Person,
    bot: Uuid,
    kind: &str,
    title: &str,
    now: i64,
) -> Result<Uuid, Error> {
    let thread = Uuid::new_v4();
    c.execute("INSERT INTO threads(id,bot,kind,title,lifecycle,created_at_ms,updated_at_ms) VALUES (?1,?2,?3,?4,'active',?5,?5)",params![thread.to_string(),bot.to_string(),kind,title,now])?;
    c.execute(
        "INSERT INTO participants(thread,participant,kind) VALUES (?1,?2,'bot'),(?1,?3,'person')",
        params![thread.to_string(), bot.to_string(), who.sender],
    )?;
    crate::configuration::seed(c, bot, thread)?;
    Ok(thread)
}
/// Archive/trash cancel queued work as well as delivered work. Messages and
/// operation evidence remain; restore never reconstructs an inbox.
pub(super) fn retire(c: &Connection, bot: Option<Uuid>, thread: Option<Uuid>) -> Result<(), Error> {
    let bot = bot.map(|id| id.to_string());
    let thread = thread.map(|id| id.to_string());
    // Restore preserves definitions and history, but never re-enables work.
    c.execute("UPDATE routines SET enabled=0,next_due_ms=NULL,revision=revision+1 WHERE (?1 IS NULL OR bot=?1) AND (?2 IS NULL OR thread=?2)",params![bot,thread])?;
    c.execute("UPDATE routine_occurrences SET state='cancelled',reason='lifecycle' WHERE state IN ('queued','running') AND routine IN (SELECT id FROM routines WHERE (?1 IS NULL OR bot=?1) AND (?2 IS NULL OR thread=?2))",params![bot,thread])?;
    c.execute("UPDATE obligations SET state='cancelled' WHERE state IN ('owed','delivered') AND (?1 IS NULL OR bot=?1) AND (?2 IS NULL OR thread=?2)",params![bot,thread])?;
    c.execute(
        "DELETE FROM inbox WHERE (?1 IS NULL OR bot=?1) AND (?2 IS NULL OR thread=?2)",
        params![bot, thread],
    )?;
    c.execute("UPDATE turns SET state='stopped',stopped=1 WHERE state IN ('queued','running','needs_you','parked','interrupted') AND (?1 IS NULL OR bot=?1) AND (?2 IS NULL OR thread=?2)",params![bot,thread])?;
    c.execute("UPDATE credentials SET revoked=1 WHERE (?1 IS NULL OR bot=?1) AND (?2 IS NULL OR thread=?2)",params![bot,thread])?;
    c.execute("UPDATE room_floor SET paused_reason=NULL WHERE paused_reason='hop_limit'
        AND (?2 IS NULL OR thread=?2) AND (?1 IS NULL OR EXISTS(
           SELECT 1 FROM participants p WHERE p.thread=room_floor.thread AND p.participant=?1 AND p.kind='bot'))
        AND NOT EXISTS (SELECT 1 FROM inbox i JOIN obligations o ON i.id=o.id
             WHERE i.thread=room_floor.thread AND i.priority=1 AND o.state IN ('owed','delivered'))",
        params![bot,thread])?;
    c.execute("UPDATE questions SET state='cancelled',delivery_state='sent' WHERE (state='open' OR delivery_state='pending') AND turn IN (SELECT id FROM turns WHERE stopped=1 AND (?1 IS NULL OR bot=?1) AND (?2 IS NULL OR thread=?2))",params![bot,thread])?;
    Ok(())
}
#[cfg(test)]
pub(super) fn apply(
    db: &mut Database,
    who: &Person,
    command: Uuid,
    action: &Change,
    now: i64,
) -> Result<Receipt<Value>, Error> {
    apply_scoped(db, who, command, action, now, None)
}
pub(super) fn apply_scoped(
    db: &mut Database,
    who: &Person,
    command: Uuid,
    action: &Change,
    now: i64,
    profile: Option<&ProfileWorkspaces>,
) -> Result<Receipt<Value>, Error> {
    if command.is_nil() {
        return Err(Error::InvalidRequest);
    }
    let digest = messages::receipts::digest("person-change", action)?;
    let subject = who.receipt_subject();
    let tx = db.connection.transaction()?;
    authorize(&tx, who, action, profile)?;
    if let Some(answer) = messages::receipts::find(&tx, &subject, command, &digest)? {
        return Ok(Receipt {
            answer,
            replayed: true,
        });
    }
    let answer = match action {
        Change::SetScope {
            bot,
            revision: expected,
            scope,
            ..
        } => {
            let next = match scope {
                koru_ai_core::bots::BotScope::Workspace => "workspace",
                koru_ai_core::bots::BotScope::Profile => "profile",
            };
            // The existing change trigger publishes the new roster revision.
            // Captured policies, pending requests and home are left intact.
            let affected = tx.execute(
                "UPDATE bots SET scope=?2,revision=revision+1,updated_at_ms=?3 WHERE id=?1 AND revision=?4",
                params![bot.to_string(), next, now, expected])?;
            if affected != 1 {
                return Err(Error::RevisionConflict);
            }
            serde_json::json!({"bot":bot,"scope":scope})
        }
        Change::Create { bot, definition: d } => {
            let reserved: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM creations WHERE bot=?1)",
                [bot.to_string()],
                |r| r.get(0),
            )?;
            if reserved {
                return Err(Error::Conflict);
            }
            create(&tx, who, *bot, d, now)?
        }
        Change::Configure {
            bot,
            revision: rev,
            name: label,
            avatar,
            configuration,
            role,
        } => {
            let current = revision(&tx, who, *bot, *rev, true)?;
            name(label)?;
            configuration.validate()?;
            pages(*role, &[], None)?;
            if current.definition.configuration.working_folder != configuration.working_folder {
                if current.folder_frozen_at_ms.is_some() {
                    return Err(Error::FolderFrozen);
                }
            }
            tx.execute(
                "UPDATE bots SET name=?2,settings=?3,avatar=?4,role_page=COALESCE(?5,role_page) WHERE id=?1",
                params![bot.to_string(), label, encode(configuration)?, avatar, role.map(|id| id.to_string())],
            )?;
            updated(&tx, *bot, now)?;
            value(read::bot(&tx, who, *bot)?)?
        }
        Change::MoveFolder {
            bot,
            revision: rev,
            folder,
        } => {
            let current = revision(&tx, who, *bot, *rev, true)?;
            if folder
                .as_deref()
                .is_some_and(|path| !crate::folders::valid_binding(path))
                || current.definition.configuration.working_folder == *folder
            {
                return Err(Error::InvalidRequest);
            }
            // **Only while it is not working**: a turn running, queued or
            // waiting on the person's answer would carry on in a folder its
            // files left. A turn that could not start holds no session.
            let working: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM turns WHERE bot=?1 AND stopped=0 AND (state IN ('queued','running') OR (state='needs_you' AND json_extract(CAST(details AS TEXT),'$.setup_failure') IS NULL)))",
                [bot.to_string()],
                |r| r.get(0),
            )?;
            if working {
                return Err(Error::TurnRunning);
            }
            let mut configuration = current.definition.configuration.clone();
            let from = configuration.working_folder.clone();
            configuration.working_folder = folder.clone();
            configuration.folder_since_ms = Some(now);
            tx.execute(
                "UPDATE bots SET settings=?2 WHERE id=?1",
                params![bot.to_string(), encode(&configuration)?],
            )?;
            updated(&tx, *bot, now)?;
            // **Every conversation it is in says so**: the person reads why
            // the next turn starts fresh, and the Bot reads where it is now.
            let threads = {
                let mut statement = tx.prepare(
                    "SELECT p.thread FROM participants p JOIN threads t ON t.id=p.thread
                     WHERE p.participant=?1 AND p.kind='bot' AND t.lifecycle='active'
                     AND NOT EXISTS(SELECT 1 FROM thread_assignments a WHERE a.thread=t.id AND a.draft=1)",
                )?;
                statement
                    .query_map([bot.to_string()], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?
            };
            for thread in threads {
                let content = crate::messages::Content {
                    body: String::new(),
                    attachments: vec![],
                    references: vec![serde_json::json!({
                        "notice": "folder_moved",
                        "from": from,
                        "to": folder,
                    })],
                    in_reply_to: None,
                    deadline_ms: None,
                    reply_to: crate::messages::ReplyTo::Thread,
                };
                let thread = Uuid::parse_str(&thread).map_err(|_| Error::StorageUnavailable)?;
                tx.execute(
                    "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms) VALUES (?1,?2,?3,?4,'setup_note',?5,'published',?6)",
                    params![
                        Uuid::new_v4().to_string(),
                        thread.to_string(),
                        crate::messages::next_sequence(&tx, thread)?,
                        bot.to_string(),
                        encode(&content)?,
                        now
                    ],
                )?;
            }
            value(read::bot(&tx, who, *bot)?)?
        }
        Change::Knowledge {
            bot,
            revision: rev,
            knowledge,
        } => {
            revision(&tx, who, *bot, *rev, true)?;
            pages(None, knowledge, None)?;
            tx.execute(
                "UPDATE bots SET knowledge_pages=?2 WHERE id=?1",
                params![bot.to_string(), encode(knowledge)?],
            )?;
            updated(&tx, *bot, now)?;
            value(read::bot(&tx, who, *bot)?)?
        }
        Change::Memory {
            bot,
            revision: rev,
            memory,
        } => {
            revision(&tx, who, *bot, *rev, true)?;
            pages(None, &[], *memory)?;
            tx.execute(
                "UPDATE bots SET memory_page=?2 WHERE id=?1",
                params![bot.to_string(), memory.map(|id| id.to_string())],
            )?;
            updated(&tx, *bot, now)?;
            value(read::bot(&tx, who, *bot)?)?
        }
        Change::Library {
            bot,
            revision: rev,
            role,
            knowledge,
            memory,
        } => {
            revision(&tx, who, *bot, *rev, true)?;
            pages(*role, knowledge, *memory)?;
            tx.execute(
                "UPDATE bots SET role_page=?2,knowledge_pages=?3,memory_page=?4 WHERE id=?1",
                params![
                    bot.to_string(),
                    role.map(|id| id.to_string()),
                    encode(knowledge)?,
                    memory.map(|id| id.to_string())
                ],
            )?;
            updated(&tx, *bot, now)?;
            value(read::bot(&tx, who, *bot)?)?
        }
        Change::Access {
            bot,
            revision: rev,
            access,
        } => {
            let prior = revision(&tx, who, *bot, *rev, true)?;
            policy(access)?;
            if prior.definition.access.workspace != access.workspace {
                return Err(Error::NotAllowed);
            }
            tx.execute(
                "UPDATE bots SET access=?2,policy_revision=policy_revision+1 WHERE id=?1",
                params![bot.to_string(), encode(access)?],
            )?;
            updated(&tx, *bot, now)?;
            value(read::bot(&tx, who, *bot)?)?
        }
        Change::Permissions {
            bot,
            revision: rev,
            policy_revision,
            access,
            selected_pages,
            connections,
            may_ask,
        } => {
            let current = revision(&tx, who, *bot, *rev, true)?;
            if current.policy_revision != *policy_revision {
                return Err(Error::RevisionConflict);
            }
            let mut policy_value = current.definition.access;
            policy_value.access = *access;
            policy_value.selected_pages = selected_pages
                .iter()
                .copied()
                .map(koru_delegate_core::DocumentId::from_uuid)
                .collect();
            if let Some(connections) = connections {
                policy_value.connections = connections.clone();
            }
            policy(&policy_value)?;
            tx.execute("UPDATE bots SET access=?2,may_ask=?3,policy_revision=policy_revision+1 WHERE id=?1",
                params![bot.to_string(),encode(&policy_value)?,may_ask.unwrap_or(current.may_ask)])?;
            updated(&tx, *bot, now)?;
            value(read::bot(&tx, who, *bot)?)?
        }
        Change::Pause {
            bot,
            revision: rev,
            paused,
        } => {
            let prior = revision(&tx, who, *bot, *rev, true)?;
            if prior.paused != *paused {
                tx.execute(
                    "UPDATE bots SET paused=?2 WHERE id=?1",
                    params![bot.to_string(), paused],
                )?;
                updated(&tx, *bot, now)?;
            }
            value(read::bot(&tx, who, *bot)?)?
        }
        Change::Team { revision, paused } => {
            let prior = read::team(&tx, who)?;
            if prior.revision != *revision {
                return Err(Error::TeamRevisionConflict);
            }
            if prior.paused != *paused {
                tx.execute("INSERT INTO team(owner,paused,revision) VALUES (?1,?2,?3) ON CONFLICT(owner) DO UPDATE SET paused=excluded.paused,revision=excluded.revision",params![who.owner,paused,revision+1])?;
            }
            value(read::team(&tx, who)?)?
        }
        Change::BotLifecycle {
            bot,
            revision: rev,
            lifecycle,
            source,
        } => {
            let prior = revision(&tx, who, *bot, *rev, false)?;
            let (lifecycle, holder) = lifecycle_ops::apply(
                &tx,
                who,
                LifecycleOperation {
                    request: command,
                    bot: *bot,
                    thread: None,
                    prior: prior.lifecycle,
                    lifecycle: *lifecycle,
                    prior_holder: prior.held_by,
                    source: *source,
                    reversed_by: None,
                    completed_at_ms: now,
                },
            )?;
            if source.is_none() {
                retire(&tx, Some(*bot), None)?;
            }
            tx.execute(
                "UPDATE bots SET lifecycle=?2,lifecycle_holder=?3,paused=1 WHERE id=?1",
                params![
                    bot.to_string(),
                    lifecycle.token(),
                    holder.as_ref().map(encode).transpose()?
                ],
            )?;
            if lifecycle == Lifecycle::Active {
                tx.execute("UPDATE threads SET bot=?1,revision=revision+1 WHERE bot IS NULL
                    AND id IN (SELECT rf.thread FROM room_floor rf JOIN participants p ON p.thread=rf.thread
                        WHERE p.kind='bot' AND p.participant=?1 AND rf.owner=?2)",
                     params![bot.to_string(),who.owner])?;
            } else {
                // The entry point for reading settings and sending messages
                // must be an active member. Archive and Trash are reversible:
                // preserve membership, speaker history and the person's lead.
                tx.execute(
                    "UPDATE threads SET bot=(
                       SELECT p.participant FROM participants p JOIN bots b ON b.id=p.participant
                       WHERE p.thread=threads.id AND p.kind='bot' AND b.lifecycle='active'
                       ORDER BY p.participant LIMIT 1), revision=revision+1
                     WHERE bot=?1 AND EXISTS(SELECT 1 FROM room_floor rf
                         WHERE rf.thread=threads.id AND rf.owner=?2)",
                    params![bot.to_string(), who.owner],
                )?;
            }
            updated(&tx, *bot, now)?;
            value(read::bot(&tx, who, *bot)?)?
        }
        Change::ConversationSettings {
            bot,
            thread,
            revision,
            provider,
            selection,
        } => {
            let before = crate::configuration::conversation(&tx, *bot, *thread)?;
            let after = crate::configuration::set_conversation(
                &tx, who, *bot, *thread, *revision, provider, selection,
            )?;
            // **A model change is recorded in the chat** (2026-12-01).
            let model = |c: &crate::configuration::Configuration| {
                c.selection
                    .model
                    .as_ref()
                    .map_or_else(|| "default".to_owned(), |m| m.as_str().to_owned())
            };
            let (from, to) = (model(&before.configuration), model(&after.configuration));
            if from != to {
                crate::handoff::model_changed(&tx, *bot, *thread, &from, &to, now)?;
            }
            value(after)?
        }
        Change::HandoffNote {
            bot,
            thread,
            revision,
            from,
            to,
        } => value(crate::handoff::ask_note(
            &tx, *bot, *thread, *revision, from, to, now,
        )?)?,
        Change::SwitchAgent {
            bot,
            thread,
            revision,
            provider,
            selection,
            from,
            to,
            handoff,
            note,
            account_switch,
        } => {
            crate::handoff::switch(
                &tx,
                *bot,
                *thread,
                *revision,
                provider,
                selection,
                from,
                to,
                handoff.as_deref(),
                *note,
                *account_switch,
                now,
            )?;
            value(crate::configuration::conversation(&tx, *bot, *thread)?)?
        }
        Change::CreateRoom {
            workspace,
            title,
            bots,
            lead,
        } => {
            name(title)?;
            let thread = conversation(&tx, who, *lead, "conversation", title, now)?;
            messages::room::complete_creation(&tx, who, thread, *workspace, bots, *lead, now)?;
            value(read::thread(&tx, who, thread)?)?
        }
        Change::Conversation { bot, title } => {
            messages::authorize_bot(&tx, who, *bot)?;
            if title.chars().count() > 256 {
                return Err(Error::InvalidRequest);
            }
            let thread = conversation(&tx, who, *bot, "conversation", title, now)?;
            let main = read::bot(&tx, who, *bot)?.main_thread;
            let content = messages::Content {
                body: String::new(),
                attachments: vec![],
                references: vec![serde_json::json!({"thread":thread})],
                in_reply_to: None,
                deadline_ms: None,
                reply_to: messages::ReplyTo::Thread,
            };
            tx.execute("INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms) VALUES (?1,?2,?3,?4,'thread_reference',?5,'published',?6)",params![Uuid::new_v4().to_string(),main.to_string(),messages::next_sequence(&tx,main)?,who.sender,encode(&content)?,now])?;
            value(read::thread(&tx, who, thread)?)?
        }
        Change::ThreadLifecycle {
            thread,
            revision,
            lifecycle,
            source,
        } => {
            let prior = read::thread(&tx, who, *thread)?;
            if prior.revision != *revision {
                return Err(Error::RevisionConflict);
            }
            lifecycle_ops::change_thread(&tx, who, command, prior, *lifecycle, *source, now)?
        }
        Change::ConversationLifecycle {
            bot,
            revision: rev,
            thread,
            lifecycle,
            source,
        } => {
            revision(&tx, who, *bot, *rev, true)?;
            let prior = read::thread(&tx, who, *thread)?;
            if prior.bot != Some(*bot) {
                return Err(Error::NotAllowed);
            }
            lifecycle_ops::change_thread(&tx, who, command, prior, *lifecycle, *source, now)?
        }
        Change::RenameThread {
            thread,
            revision,
            title,
        } => {
            name(title)?;
            let prior = read::thread(&tx, who, *thread)?;
            if prior.revision != *revision {
                return Err(Error::RevisionConflict);
            }
            tx.execute(
                "UPDATE threads SET title=?2,revision=revision+1,updated_at_ms=MAX(updated_at_ms,?3) WHERE id=?1",
                params![thread.to_string(), title, now],
            )?;
            value(read::thread(&tx, who, *thread)?)?
        }
        Change::Join { thread } => {
            let current = read::thread(&tx, who, *thread)?;
            if current.lifecycle != Lifecycle::Active {
                return Err(Error::NotAllowed);
            }
            tx.execute("INSERT OR IGNORE INTO participants(thread,participant,kind) VALUES (?1,?2,'person')",params![thread.to_string(),who.sender])?;
            serde_json::json!({"thread":thread})
        }
        Change::Branch {
            thread,
            branch,
            through,
            title,
        } => {
            name(title)?;
            branches::create(&tx, who, *thread, *branch, *through, title, now)?;
            value(read::thread(&tx, who, *branch)?)?
        }
        Change::Reask { thread, question } => {
            crate::questions::reask(&tx, who, *thread, *question, now)?;
            serde_json::json!({"question":question})
        }
        Change::RetrySetup {
            thread,
            turn,
            expected_generation,
            fresh,
        } => {
            use rusqlite::OptionalExtension;
            if expected_generation.is_some_and(|n| n == 0 || n > i64::MAX as u64) {
                return Err(Error::InvalidRequest);
            }
            let active: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM threads WHERE id=?1 AND lifecycle='active')",
                [thread.to_string()],
                |r| r.get(0),
            )?;
            if !active {
                return Err(Error::NotAllowed);
            }
            // A Room's failed speaker can be different from its lead.
            let bot = id(tx
                .query_row(
                    "SELECT t.bot FROM turns t JOIN participants p ON p.thread=t.thread
                 AND p.participant=t.bot AND p.kind='bot' WHERE t.id=?1 AND t.thread=?2",
                    params![turn.to_string(), thread.to_string()],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(Error::StaleTurn)?)?;
            messages::authorize_bot(&tx, who, bot)?;
            let changed = tx.execute(
                "UPDATE turns SET state='interrupted'
                WHERE id=?1 AND thread=?2 AND state='needs_you' AND stopped=0
                  AND (?3 IS NULL OR generation=?3)
                  AND json_extract(CAST(details AS TEXT),'$.setup_failure') IS NOT NULL
                  AND NOT EXISTS(SELECT 1 FROM turns newer WHERE newer.thread=turns.thread
                    AND newer.bot=turns.bot AND newer.generation>turns.generation)",
                params![turn.to_string(), thread.to_string(), expected_generation],
            )?;
            if changed != 1 {
                // Only an explicit assignment retry may resurrect stopped work.
                if expected_generation.is_some() {
                    return Err(Error::StaleTurn);
                }
                messages::assignment::retry(&tx, who, *thread, bot, *turn, now)?;
            }
            crate::routines::review::invalidate(&tx, bot, now)?;
            if *fresh {
                tx.execute(
                    "UPDATE turns SET details=CAST(json_set(CAST(details AS TEXT),'$.fresh_session',json('true')) AS BLOB) WHERE id=?1",
                    [turn.to_string()],
                )?;
            }
            serde_json::json!({"turn":turn})
        }
    };
    messages::receipts::save(&tx, &subject, command, &digest, &answer, now)?;
    let control = match action {
        Change::Pause { bot, paused, .. } => Some((
            *bot,
            if *paused {
                ControlKind::Pause
            } else {
                ControlKind::Resume
            },
        )),
        Change::Access { bot, .. } | Change::Permissions { bot, .. } => {
            Some((*bot, ControlKind::Access))
        }
        _ => None,
    };
    if let Some((bot, kind)) = control {
        tx.execute(
            "UPDATE receipts SET control_bot=?3,control_kind=?4 WHERE sender=?1 AND id=?2",
            params![subject, command.to_string(), bot.to_string(), kind.token()],
        )?;
    }
    tx.commit()?;
    if let Change::SetScope {
        bot,
        workspace,
        scope,
        ..
    } = action
    {
        tracing::info!(target:"koru_bots::scope", %command,%bot,%workspace,?scope,"Bot availability changed");
    }
    if let Change::CreateRoom {
        workspace, bots, ..
    } = action
    {
        tracing::info!(target: "koru_bots::queue", %command, %workspace, members = bots.len(), "room created");
    }
    Ok(Receipt {
        answer,
        replayed: false,
    })
}
