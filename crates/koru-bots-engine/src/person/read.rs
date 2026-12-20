// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::membership::bot_workspace;
use rusqlite::{Connection, OptionalExtension, params};

pub(super) fn bot(c: &Connection, who: &Person, key: Uuid) -> Result<Bot, Error> {
    owner(c, who, key)?;
    let row=c.query_row("SELECT name,settings,access,role_page,knowledge_pages,memory_page,paused,lifecycle,revision,created_at_ms,updated_at_ms,(SELECT id FROM threads WHERE bot=b.id AND kind='main'),avatar,folder_frozen_at_ms,policy_revision,lifecycle_holder,may_ask FROM bots b WHERE id=?1",[key.to_string()],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Vec<u8>>(1)?,r.get::<_,Vec<u8>>(2)?,r.get::<_,Option<String>>(3)?,r.get::<_,Vec<u8>>(4)?,r.get::<_,Option<String>>(5)?,r.get(6)?,r.get::<_,String>(7)?,r.get(8)?,r.get(9)?,r.get(10)?,r.get::<_,String>(11)?,r.get(12)?,r.get(13)?,r.get(14)?,r.get::<_,Option<Vec<u8>>>(15)?,r.get(16)?)))?;
    Ok(Bot {
        summary: None,
        id: key,
        definition: Definition {
            name: row.0,
            avatar: row.12,
            configuration: decode(&row.1)?,
            access: decode(&row.2)?,
            role: row.3.map(id).transpose()?,
            knowledge: decode(&row.4)?,
            memory: row.5.map(id).transpose()?,
        },
        paused: row.6,
        may_ask: row.16,
        lifecycle: lifecycle(row.7)?,
        held_by: row.15.as_deref().map(decode).transpose()?,
        revision: row.8,
        policy_revision: row.14,
        created_at_ms: row.9,
        updated_at_ms: row.10,
        folder_frozen_at_ms: row.13,
        main_thread: id(row.11)?,
    })
}
// Read only after thread authorization. Removed speakers retain their
// label and avatar but never grant membership.
fn room(c: &Connection, key: Uuid) -> Result<Option<crate::references::RoomInfo>, Error> {
    use crate::references::{ReferenceParticipant, RoomInfo};
    let Some((workspace,lead,last,hop_count,hop_limit,paused_reason,removed))=c.prepare_cached(
        "SELECT workspace_id,lead_bot,last_active_bot,hop_count,hop_limit,paused_reason,removed_participants_json
         FROM room_floor WHERE thread=?1")?.query_row([key.to_string()],|r|Ok((
            r.get(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,Option<String>>(2)?,
            r.get(3)?,r.get(4)?,r.get::<_,Option<String>>(5)?,r.get::<_,Vec<u8>>(6)?
        ))).optional()? else{return Ok(None)};
    let mut participants = c
        .prepare_cached(
            "SELECT b.id,b.name,b.avatar,b.lifecycle='active' FROM participants p JOIN bots b ON b.id=p.participant
        WHERE p.kind='bot' AND p.thread=?1 ORDER BY b.id=?2 DESC,b.id LIMIT 8",
        )?
        .query_map(params![key.to_string(), lead], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .map(|row| {
            let (bot, name, avatar, active) = row?;
            Ok(ReferenceParticipant {
                bot_id: id(bot)?,
                name,
                avatar,
                active,
                deleted:false,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    participants.extend(
        decode::<Vec<ReferenceParticipant>>(&removed)?
            .into_iter()
            .map(|mut p| {
                p.deleted = true;
                p.active = false;
                p
            }),
    );
    let queue_target = messages::room::queue_target(c, key)?;
    let pause_target = queue_target.filter(|_| paused_reason.as_deref() == Some("hop_limit"));
    Ok(Some(RoomInfo {
        workspace_id: id(workspace)?,
        lead_bot: lead.map(id).transpose()?,
        last_active_bot: last.map(id).transpose()?,
        hop_count,
        hop_limit,
        paused_reason,
        pause_target,
        queue_target,
        participants,
    }))
}

fn history(c: &Connection, thread: Uuid, rows: Vec<messages::Message>) -> Result<Value, Error> {
    // Only the person's history projection needs the recorded workspace.
    // Do not add it to the content given to an agent or to copied text.
    let keys = rows.iter().map(|r| r.id).collect::<Vec<_>>();
    let origins = c
        .prepare_cached(
            "SELECT id,json_extract(CAST(payload AS TEXT),'$.workspace') FROM messages
         WHERE thread=?1 AND id IN (SELECT value FROM json_each(?2))
         AND json_type(CAST(payload AS TEXT),'$.workspace')='text'",
        )?
        .query_map(
            params![
                thread.to_string(),
                serde_json::to_string(&keys).map_err(|_| Error::InvalidRequest)?
            ],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?
        .collect::<Result<std::collections::HashMap<_, _>, _>>()?;
    let room = room(c, thread)?;
    if room.is_none() && origins.is_empty() {
        return value(rows);
    }
    let by_id = room
        .into_iter()
        .flat_map(|r| r.participants)
        .map(|p| (p.bot_id.to_string(), p))
        .collect::<std::collections::HashMap<_, _>>();
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let sender = by_id.get(&row.sender);
        let workspace = origins
            .get(&row.id.to_string())
            .and_then(|v| Uuid::parse_str(v).ok());
        let mut item = value(row)?;
        if let Some(id) = workspace {
            item["workspace"] = value(id)?;
        }
        if let Some(sender) = sender {
            item["sender_info"] = value(sender)?;
        }
        items.push(item);
    }
    Ok(Value::Array(items))
}

pub(super) fn thread(c: &Connection, who: &Person, key: Uuid) -> Result<Thread, Error> {
    messages::authorize_thread(c, who, key)?;
    let row=c.query_row("SELECT bot,title,kind,lifecycle,revision,origin_thread,origin_message,lifecycle_holder,created_at_ms,updated_at_ms FROM threads WHERE id=?1",[key.to_string()],|r|Ok((r.get::<_,Option<String>>(0)?,r.get(1)?,r.get(2)?,r.get::<_,String>(3)?,r.get(4)?,r.get::<_,Option<String>>(5)?,r.get::<_,Option<String>>(6)?,r.get::<_,Option<Vec<u8>>>(7)?,r.get(8)?,r.get(9)?)))?;
    let bot = row.0.map(id).transpose()?;
    let settings = bot
        .map(|id| crate::configuration::conversation(c, id, key))
        .transpose()?;
    Ok(Thread {
        id: key,
        bot,
        room: room(c, key)?,
        title: row.1,
        kind: row.2,
        lifecycle: lifecycle(row.3)?,
        held_by: row.7.as_deref().map(decode).transpose()?,
        revision: row.4,
        origin_thread: row.5.map(id).transpose()?,
        origin_message: row.6.map(id).transpose()?,
        created_at_ms: row.8,
        updated_at_ms: row.9,
        settings,
    })
}
/// Side conversations can start entirely outside a chat window. Give old
/// and new ones the same display title without renaming anything on disk.
pub(super) fn display_thread(c: &Connection, who: &Person, key: Uuid) -> Result<Thread, Error> {
    let mut item = thread(c, who, key)?;
    item.title = display_title(c, key, item.title)?;
    Ok(item)
}

pub(super) fn display_title(c: &Connection, key: Uuid, stored: String) -> Result<String, Error> {
    let title = stored.trim();
    if title.is_empty() || title == koru_ai_core::NEW_CHAT_TITLE {
        // One indexed lookup after authorization. Never search the transcript
        // or fall through to a later reply, attachment or internal setup note.
        let first: Option<String> = c
            .query_row(
                "SELECT substr(json_extract(CAST(payload AS TEXT),'$.body'),1,512)
             FROM messages WHERE thread=?1 AND sequence=1 AND kind='words' AND state='accepted'",
                [key.to_string()],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        if let Some(title) = first.as_deref().and_then(koru_ai_core::title_from_message) {
            return Ok(title);
        }
    }
    Ok(stored)
}

pub(super) fn team(c: &Connection, who: &Person) -> Result<Team, Error> {
    Ok(c.query_row(
        "SELECT paused,revision FROM team WHERE owner=?1",
        [&who.owner],
        |r| {
            Ok(Team {
                paused: r.get(0)?,
                revision: r.get(1)?,
            })
        },
    )
    .optional()?
    .unwrap_or(Team {
        paused: false,
        revision: 0,
    }))
}
fn page<T: Serialize>(
    keys: Vec<String>,
    mut get: impl FnMut(Uuid) -> Result<T, Error>,
) -> Result<Value, Error> {
    let mut items = Vec::new();
    let mut bytes = 0;
    let mut last = None;
    let mut more = false;
    for key in keys {
        if items.len() == 64 {
            more = true;
            break;
        }
        let key = id(key)?;
        let item = get(key)?;
        let size = encode(&item)?.len();
        if size > crate::limits::MAX_PAYLOAD_BYTES / 2 {
            return Err(Error::InputTooSmall);
        }
        if bytes + size > crate::limits::MAX_PAYLOAD_BYTES / 2 {
            more = true;
            break;
        }
        bytes += size;
        items.push(item);
        last = Some(key);
    }
    value(serde_json::json!({"items":items,"next":if more {last}else{None}}))
}
#[cfg(test)]
pub(super) fn query(db: &Database, who: &Person, query: Query) -> Result<Value, Error> {
    query_at(db, who, query, Uuid::nil(), None)
}

pub(super) fn query_at(
    db: &Database,
    who: &Person,
    query: Query,
    boot: Uuid,
    profile: Option<&ProfileWorkspaces>,
) -> Result<Value, Error> {
    if let Some(proof) = profile {
        proof.selection(&who.owner)?;
    }
    match &query {
        Query::AssignmentReceipt { .. }
        | Query::ChangeReceipt {
            action: Change::CreateRoom { .. } | Change::SetScope { .. },
            ..
        }
        | Query::Bots { .. }
        | Query::Activity { .. }
        | Query::TrashedConversations { .. }
        | Query::WorkspaceRooms { .. }
        | Query::ThreadSummaries { .. } => {}
        _ if query.global_workspace().map(|id| id.as_uuid()) != profile.map(|p| p.workspace) => {
            return Err(Error::NotAllowed);
        }
        _ => {}
    }
    let boot = crate::membership::ReadAccess { boot, profile };
    let c = &db.connection;
    match query {
        Query::WorkspaceThreads(r) => value(threads::workspace(db, who, boot, r)?),
        Query::RankedConversations { bot, limit, view } => {
            value(threads::ranked(db, who, boot, bot, limit, view)?)
        }
        Query::ThreadSummaries { workspace, targets } => {
            threads::references(db, who, boot, workspace, &targets)
        }
        Query::Waiting(r) => value(queue::waiting(db, who, boot, r)?),
        Query::WaitingCards(r) => value(queue::cards(db, who, boot, r)?),
        Query::Marks(r) => value(queue::marks(db, who, boot, r)?),
        Query::Handled(r) => value(queue::history::handled(db, who, boot, r)?),
        Query::HistoryDays(r) => value(queue::history::days(db, who, boot, r)?),
        // Only the worker's independent WAL reader serves these. Never fall
        // back to scanning history on the writer if that reader is absent.
        Query::MetricsOverview(_)
        | Query::MetricsLive(_)
        | Query::MetricsBotsPage(_)
        | Query::MetricsRoutinesPage(_) => Err(Error::EngineUnavailable),
        Query::AssignmentOrigins {
            workspace_id,
            document_id,
            after,
        } => messages::assignment::origins(c, who, workspace_id, document_id, after),
        Query::AssignmentReceipt { request } => {
            value(messages::assignment::receipt(c, who, &request, profile)?)
        }
        Query::ReferenceSummaries { targets } => value(db.reference_summaries(who, &targets)?),
        Query::ThreadArtifacts {
            thread,
            before,
            limit,
        } => db.thread_artifacts(who, thread, before, limit),
        Query::SeenLists { bot } => value(db.seen_lists(who, bot)?),
        Query::SeenItems { bot, list } => value(db.seen_items(who, bot, &list)?),
        Query::SeenPage {
            bot,
            list,
            prefix,
            after,
        } => value(db.seen_page(who, bot, &list, &prefix, after.as_deref())?),
        Query::RoutineReviews {
            bot,
            before,
            routine,
            thread,
        } => match thread {
            Some(_) if before.is_some() || routine.is_some() => Err(Error::InvalidRequest),
            Some(thread) => value(db.assignment_reviews(who, bot, thread)?),
            None => value(db.routine_reviews_of(who, bot, before, routine)?),
        },
        Query::RoutineReview {
            bot,
            occurrence,
            offset,
            from_card,
        } => {
            let detail = db.routine_review(who, bot, occurrence, offset)?;
            if from_card {
                messages::authorize_bot(&db.connection, who, bot)?;
                let workspace = self::bot(&db.connection, who, bot)?
                    .definition
                    .access
                    .workspace;
                queue::authorize_result(db, who, workspace, occurrence)?;
                if detail.item.review.as_deref() != Some("pending") {
                    return Err(Error::AlreadySettled);
                }
            }
            value(detail)
        }
        Query::RoutineCreation { bot, request } => value(db.routine_creation(who, bot, request)?),
        Query::RoutineReceipt { id, action } => value(db.routine_receipt(who, id, &action)?),
        Query::Routines { bot, after, limit } => value(db.routines(who, bot, after, limit)?),
        Query::Routine {
            bot,
            routine,
            before,
            limit,
        } => value(db.routine(who, bot, routine, before, limit)?),
        Query::ConversationSettings { bot, thread } => {
            owner(c, who, bot)?;
            messages::authorize_thread(c, who, thread)?;
            value(crate::configuration::conversation(c, bot, thread)?)
        }
        Query::Handoff { bot, thread } => {
            owner(c, who, bot)?;
            messages::authorize_thread(c, who, thread)?;
            value(crate::handoff::state(c, bot, thread)?)
        }
        Query::HandoffTranscript { bot, thread } => {
            owner(c, who, bot)?;
            messages::authorize_thread(c, who, thread)?;
            value(crate::handoff::transcript(c, thread)?)
        }
        Query::ControlReceipt { bot, request } => {
            owner(c, who, bot)?;
            let token: Option<String> = c.query_row("SELECT control_kind FROM receipts WHERE sender=?1 AND id=?2 AND control_bot=?3",
                params![who.receipt_subject(),request.to_string(),bot.to_string()],|r|r.get(0)).optional()?;
            let kind = match token.as_deref().ok_or(Error::NotAllowed)? {
                "pause" => ControlKind::Pause,
                "resume" => ControlKind::Resume,
                "access" => ControlKind::Access,
                _ => return Err(Error::StorageUnavailable),
            };
            value(ControlReceipt { request, bot, kind })
        }
        Query::PurgeReceipt { purge } => value(purge.receipt(c, who)?),
        Query::ChangeReceipt { id, action } => {
            change::authorize(c, who, &action, profile)?;
            let digest = messages::receipts::digest("person-change", &action)?;
            let found = messages::receipts::find::<Value>(c, &who.receipt_subject(), id, &digest)?;
            value(found.map(|answer| Receipt {
                answer,
                replayed: true,
            }))
        }
        Query::Bot { bot: key } => {
            let mut result = bot(c, who, key)?;
            let workspace = boot.bind(result.definition.access.workspace.as_uuid())?;
            result.summary = summary::page(c, who, &workspace, &[key.to_string()])?.remove(&key);
            value(result)
        }
        Query::Bots {
            workspace,
            after,
            lifecycle,
        } => {
            let workspace = boot.bind(workspace)?;
            let keys = c
                .prepare(concat!(
                    "SELECT id FROM bots WHERE owner=?1 AND ",
                    bot_workspace!(listed "access", "scope"),
                    " AND lifecycle=?3 AND (?4 IS NULL OR id>?4) ORDER BY id LIMIT 65"
                ))?
                .query_map(
                    params![
                        who.owner,
                        workspace,
                        lifecycle.token(),
                        after.map(|x| x.to_string())
                    ],
                    |r| r.get(0),
                )?
                .collect::<Result<Vec<String>, _>>()?;
            let mut summaries = summary::page(c, who, &workspace, &keys)?;
            page(keys, |key| {
                let mut item = bot(c, who, key)?;
                item.summary = summaries.remove(&key);
                Ok(item)
            })
        }
        Query::Threads {
            bot,
            after,
            lifecycle,
        } => {
            owner(c, who, bot)?;
            let keys=c.prepare("SELECT t.id FROM threads t JOIN participants p ON p.thread=t.id WHERE t.bot=?1 AND NOT EXISTS(SELECT 1 FROM thread_assignments a WHERE a.thread=t.id AND a.draft=1) AND p.kind='person' AND p.participant=?2 AND t.lifecycle=?3 AND (?4 IS NULL OR t.id>?4) ORDER BY t.id LIMIT 65")?.query_map(params![bot.to_string(),who.sender,lifecycle.token(),after.map(|x|x.to_string())],|r|r.get(0))?.collect::<Result<Vec<String>,_>>()?;
            page(keys, |key| thread(c, who, key))
        }
        Query::Thread { thread: key } => {
            let thread = display_thread(c, who, key)?;
            // Include the current stopped assignment for explicit retry.
            // Other terminal history stays in the transcript.
            let turns = c.prepare(
                "SELECT id,bot,state,generation,session,worker_incarnation,details,reply_message,created_at_ms
                 FROM turns t WHERE thread=?1
                   AND (state IN ('running','needs_you','parked','interrupted')
                     OR (state='stopped' AND EXISTS(SELECT 1 FROM thread_assignments a
                                                    WHERE a.thread=t.thread AND a.draft=0)))
                   AND NOT EXISTS(SELECT 1 FROM turns newer WHERE newer.thread=t.thread
                                  AND newer.bot=t.bot AND newer.generation>t.generation)
                 ORDER BY created_at_ms,id LIMIT 64",
            )?
            .query_map([key.to_string()],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,u64>(3)?,r.get::<_,Option<String>>(4)?,r.get::<_,Option<String>>(5)?,r.get::<_,Vec<u8>>(6)?,r.get::<_,Option<String>>(7)?,r.get::<_,i64>(8)?)))?
            .map(|row|{let row=row?; Ok(ActiveTurn {id:id(row.0)?,bot:id(row.1)?,state:row.2,generation:row.3,session:row.4.map(id).transpose()?,worker:row.5.map(id).transpose()?,details:decode::<Value>(&row.6)?,reply_message:row.7.map(id).transpose()?,created_at_ms:row.8})}).collect::<Result<Vec<_>,Error>>()?;
            let waiting: u64 = c.query_row(
                "SELECT count(*) FROM inbox i JOIN obligations o ON o.id=i.id WHERE i.thread=?1 AND o.state='owed'",
                [key.to_string()],
                |r| r.get(0),
            )?;
            let head_sequence = c.query_row(
                "SELECT COALESCE(MAX(sequence),0) FROM messages WHERE thread=?1",
                [key.to_string()],
                |r| r.get(0),
            )?;
            let context_usage: Option<(u64, u64)> = c
                .query_row(
                    "SELECT json_extract(CAST(details AS TEXT), '$.run_stats.context_usage') \
                     FROM turns WHERE thread=?1 AND bot=?2 AND state='answered' \
                     ORDER BY generation DESC, created_at_ms DESC LIMIT 1",
                    params![key.to_string(), thread.bot.map(|id| id.to_string())],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()
                .and_then(|json| serde_json::from_str::<(u64, u64)>(&json).ok())
                .filter(|&(_, size)| size > 0);
            // A room with a global participant can route to that Bot even
            // when its starter is ordinary. Other threads route to the owner.
            let routing:Option<Option<String>>=c.query_row(
                "SELECT COALESCE(rf.workspace_id,a.workspace_id) FROM threads t
                 LEFT JOIN room_floor rf ON rf.thread=t.id
                 LEFT JOIN thread_assignments a ON a.thread=t.id AND a.draft=0
                 WHERE t.id=?1 AND EXISTS(SELECT 1 FROM participants p JOIN bots b ON b.id=p.participant
                    WHERE p.thread=t.id AND p.kind='bot' AND b.scope='profile' AND b.lifecycle='active'
                    AND (b.id=t.bot OR rf.thread IS NOT NULL))",
                [key.to_string()],|r|r.get(0)).optional()?;
            use koru_ai_core::bots::SendWorkspace;
            value(ThreadView {
                send_workspace:match routing{
                    Some(Some(ws))=>Some(SendWorkspace::Fixed(koru_ai_core::WorkspaceId::from_uuid(id(ws)?))),
                    Some(None)=>Some(SendWorkspace::Window),
                    None=>None,
                },
                origin: thread.origin_thread.map(|origin| {
                    let origin= self::thread(c,who,origin)?;
                    let Some(bot)=origin.bot else {return Ok(None)};
                    let bot=self::bot(c,who,bot)?;
                    Ok::<_,Error>(Some(Origin{thread:origin.id,bot:bot.id,name:bot.definition.name,title:origin.title,main:origin.kind=="main"}))
                }).transpose()?.flatten(),
                joined: c.query_row("SELECT EXISTS(SELECT 1 FROM participants WHERE thread=?1 AND participant=?2 AND kind='person')",params![key.to_string(),who.sender],|r|r.get(0))?,
                // The Bots in it, then any Bot deleted for good whose words
                // stay here (2026-11-24): a sender that is a Bot's id and no
                // Bot now. A person's or the engine's sender is no Bot id.
                participants: if let Some(room)=&thread.room {
                    room.participants.iter().map(|p|Participant{bot:p.bot_id,name:p.name.clone(),
                        deleted:p.deleted}).collect()
                } else {c.prepare("SELECT b.id,b.name,0 FROM participants p JOIN bots b ON b.id=p.participant WHERE p.thread=?1 AND p.kind='bot'
                    UNION SELECT DISTINCT m.sender,'',1 FROM messages m WHERE m.thread=?1 AND m.kind='words'
                        AND m.sender NOT IN (SELECT id FROM bots) AND m.sender NOT IN (SELECT participant FROM participants WHERE thread=?1)
                    ORDER BY 1")?.query_map([key.to_string()],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,bool>(2)?)))?
                    .filter_map(|row|match row{Ok((bot,name,deleted))=>Uuid::parse_str(&bot).ok().map(|bot|Ok(Participant{bot,name,deleted})),Err(e)=>Some(Err(e.into()))})
                    .collect::<Result<_,Error>>()?},
                thread,
                turns,
                waiting_messages: waiting,
                head_sequence,
                context_usage,
            })
        }
        Query::History { thread, after } => {
            history(c, thread, db.read_messages(who, thread, after)?)
        }
        Query::RecentHistory { thread, before } => {
            history(c, thread, db.read_recent_messages(who, thread, before)?)
        }
        Query::Questions { thread } => value(db.read_questions(who, thread)?),
        Query::OperationAttention { thread, after } => {
            value(db.operation_attention(who, thread, after)?)
        }
        Query::Cards { thread, after } => cards::read(c, who, thread, after),
        Query::Outputs { thread, after } => {
            messages::authorize_thread(c, who, thread)?;
            let keys=c.prepare("SELECT id FROM outputs WHERE thread=?1 AND (?2 IS NULL OR id>?2) ORDER BY id LIMIT 65")?.query_map(params![thread.to_string(),after.map(|x|x.to_string())],|r|r.get(0))?.collect::<Result<Vec<String>,_>>()?;
            page(keys, |key| {
                let row = c.query_row(
                    "SELECT message,operation,kind,reference FROM outputs WHERE id=?1",
                    [key.to_string()],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, Vec<u8>>(3)?,
                        ))
                    },
                )?;
                value(
                    serde_json::json!({"id":key,"message":row.0,"operation":row.1,"kind":row.2,"reference":decode::<Value>(&row.3)?}),
                )
            })
        }
        Query::Team => value(team(c, who)?),
        Query::Artifacts { bot, before, limit } => {
            value(lists::artifacts(c, who, bot, before, limit)?)
        }
        Query::Conversations { bot, after, limit } => {
            lists::conversations(c, who, bot, after, limit)
        }
        Query::WorkspaceRooms {
            workspace,
            after,
            limit,
        } => lists::rooms(c, who, &boot.bind(workspace)?, after, limit),
        Query::TrashedConversations {
            workspace,
            after,
            limit,
        } => lists::trashed(c, who, &boot.bind(workspace)?, after, limit),
        Query::Activity { workspace, after } => {
            lists::activity_page(c, who, &boot.bind(workspace)?, after)
        }
        Query::LifecycleOperation { bot, request } => {
            value(lifecycle_ops::read(c, who, bot, request)?)
        }
    }
}
