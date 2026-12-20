// SPDX-License-Identifier: MPL-2.0

//! Engine tools use the same arrival binding as workspace tools. Selectors
//! choose resources, never the identity that authorizes a tool.
use crate::authority::Resolution;
use crate::membership::{ProfileWorkspaces, bot_workspace};
use crate::{
    Database, Error,
    authority::{Call, Secret},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

// A named read and a listing must agree even when a Room has an
// assignment whose source was moved. Validate both independently. A
// limited turn may always read the thread it is already answering.
const IN_REACH: &str = "(:homes IS NULL OR (
    NOT EXISTS(SELECT 1 FROM room_floor rf WHERE rf.thread=t.id AND (rf.owner<>:owner
        OR rf.workspace_id NOT IN (SELECT value FROM json_each(:homes))
        OR (:limited IS NOT NULL AND rf.workspace_id<>:limited)))
    AND NOT EXISTS(SELECT 1 FROM thread_assignments a WHERE a.thread=t.id AND (a.owner<>:owner
        OR a.workspace_id NOT IN (SELECT value FROM json_each(:homes))
        OR (:limited IS NOT NULL AND a.workspace_id<>:limited)))
    AND (:limited IS NULL OR t.id=:current OR EXISTS(SELECT 1 FROM room_floor WHERE thread=t.id)
        OR EXISTS(SELECT 1 FROM thread_assignments WHERE thread=t.id AND draft=0))))";

pub fn handles(name: &str) -> bool {
    crate::routines::tools::handles(name)
        || crate::seen::handles(name)
        || matches!(
            name,
            "read_routine_result"
                | "read_older_messages"
                | "message_bot"
                | "handoff_in_room"
                | "suggest_participant"
                | "list_conversations"
                | "read_conversation"
                | "list_bots"
                | "list_waiting_cards"
                | "open_terminal"
        )
}

#[cfg(test)]
pub(crate) fn execute(
    db: &mut Database,
    secret: &Secret,
    binding: Uuid,
    call: &Call,
    now: i64,
) -> Result<Value, Error> {
    execute_scoped(db, secret, binding, call, now, None)
}

/// A selector names a resource. It never replaces the authenticated caller
/// or the captured turn used to authorize the call. Only read handlers take it.
pub(crate) fn named(
    c: &rusqlite::Connection,
    identity: &Resolution,
    requested: Option<Uuid>,
    proof: Option<&ProfileWorkspaces>,
) -> Result<Uuid, Error> {
    let Some(target) = requested.filter(|id| *id != identity.bot) else {
        return Ok(identity.bot);
    };
    let profile = proof.ok_or(Error::NotAllowed)?;
    if !identity.task.is_some_and(crate::reach::Task::wide) {
        return Err(Error::NotAllowed);
    }
    let bot = crate::reach::Bot::read(c, target)?;
    if bot.owner != identity.scope || !profile.homes.contains(&bot.home()?) {
        return Err(Error::NotAllowed);
    }
    Ok(target)
}

/// Both engine-only reads and the gateway Memory resolver enter here
/// after resolving a fresh turn binding. A limited task never becomes wide.
pub(crate) fn profile_reads<'a>(
    c: &rusqlite::Connection,
    identity: &Resolution,
    profile: Option<&'a ProfileWorkspaces>,
) -> Result<Option<&'a ProfileWorkspaces>, Error> {
    let Some(task) = identity.task else {
        return Ok(None);
    };
    let proof = profile.ok_or(Error::NotAllowed)?;
    let caller = crate::reach::Bot::read(c, identity.bot)?;
    if !caller.global
        || caller.owner != identity.scope
        || !proof.homes.contains(&proof.workspace)
        || (proof.workspace != caller.home()? && proof.workspace != task.workspace)
    {
        return Err(Error::NotAllowed);
    }
    caller.available(task.workspace, Some(proof))?;
    Ok(task.wide().then_some(proof))
}

/// The page itself stays behind the Store read boundary. The worker
/// supplies only the authorized page binding and that Bot's seen lists.
pub(crate) fn memory(
    db: &mut Database,
    secret: &Secret,
    binding: Uuid,
    descriptor: &crate::authority::Descriptor,
    selection: Option<crate::worker::MemoryRead>,
) -> Result<crate::worker::Reply, Error> {
    if descriptor.tool() != "read_bot_memory" {
        return Err(Error::NotAllowed);
    }
    let tx = db.connection.transaction()?;
    let c = &tx;
    let resolution = crate::authority::calls::resolve_on(c, secret, binding, descriptor)?;
    let target = if let Some(selection) = selection {
        let requested = descriptor.memory_target(selection.arguments)?;
        let wide = profile_reads(c, &resolution, selection.profile.as_ref())?;
        named(c, &resolution, requested, wide)?
    } else {
        // An older gateway requested only the authenticated Bot's own page.
        if resolution.task.is_some() {
            return Err(Error::NotAllowed);
        }
        resolution.bot
    };
    let target_home = if resolution.task.is_some() {
        let home = crate::reach::Bot::read(c, resolution.bot)?.home()?;
        let dest = crate::reach::Bot::read(c, target)?.home()?;
        crate::reach::Task::authorize(resolution.task, home, dest)?;
        Some(dest)
    } else {
        None
    };
    let raw: Option<String> = c
        .query_row(
            "SELECT memory_page FROM bots WHERE id=?1 AND lifecycle='active'",
            [target.to_string()],
            |r| r.get(0),
        )
        .map_err(|_| Error::NotAllowed)?;
    let memory_page = raw
        .map(|id| Uuid::parse_str(&id).map_err(|_| Error::StorageUnavailable))
        .transpose()?;
    let seen_lists = crate::seen::bot_lists(c, target)?;
    tx.commit()?;
    Ok(crate::worker::Reply::BotMemory {
        resolution,
        target_home,
        memory_page,
        seen_lists,
    })
}

pub(crate) fn execute_scoped(
    db: &mut Database,
    secret: &Secret,
    binding: Uuid,
    call: &Call,
    now: i64,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<Value, Error> {
    let identity = db.resolve_call(secret, binding, call)?;
    let restricted = identity
        .task
        .filter(|t| !t.wide())
        .map(|t| t.workspace.to_string());
    let wide = profile_reads(&db.connection, &identity, profile)?;
    if identity.task.is_some() {
        let home = crate::reach::Bot::read(&db.connection, identity.bot)?.home()?;
        // Routines and persistent seen lists are home resources.
        if crate::routines::tools::handles(call.tool())
            || crate::seen::handles(call.tool())
            || call.tool() == "read_routine_result"
        {
            crate::reach::Task::authorize(identity.task, home, home)?;
        }
    }
    if crate::routines::tools::handles(call.tool()) {
        return crate::routines::tools::execute(db, &identity, call, now, wide);
    }
    if crate::seen::handles(call.tool()) {
        return crate::seen::execute(db, &identity, call, now, wide);
    }
    match call.tool() {
        "handoff_in_room" | "suggest_participant" => crate::messages::room::tool_scoped(
            db,
            &identity,
            call.tool(),
            call.arguments(),
            now,
            profile,
        ),
        "read_routine_result" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Arguments {
                occurrence: Uuid,
                #[serde(default)]
                offset: usize,
            }
            let args: Arguments = serde_json::from_value(call.arguments().clone())
                .map_err(|_| Error::InvalidRequest)?;
            let detail = crate::messages::routine_context::read(
                &db.connection,
                identity.bot,
                identity.thread,
                args.occurrence,
                args.offset,
            )?;
            let response = json!({"occurrence":args.occurrence,"reply":detail.item.reply,"text":detail.text,"offset":detail.offset,"next":detail.next});
            if serde_json::to_vec(&response)
                .map_err(|_| Error::InvalidRequest)?
                .len()
                > crate::limits::MAX_PAYLOAD_BYTES
            {
                return Err(Error::InputTooSmall);
            }
            Ok(response)
        }
        "message_bot" => {
            let request = serde_json::from_value(call.arguments().clone())
                .map_err(|_| Error::InvalidRequest)?;
            crate::messages::collaboration::ask_scoped(db, &identity, &request, now, profile)
        }
        "open_terminal" => {
            let kind: String = db.connection.query_row(
                "SELECT kind FROM threads WHERE id=?1",
                [identity.thread.to_string()],
                |row| row.get(0),
            )?;
            crate::open_terminal::execute(call.arguments(), &kind)
        }
        "list_waiting_cards" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Arguments {
                cursor: Option<String>,
            }
            let proof = wide.ok_or(Error::NotAllowed)?;
            let args: Arguments = serde_json::from_value(call.arguments().clone())
                .map_err(|_| Error::InvalidRequest)?;
            let (owner, sender, _) =
                crate::routines::tools::metadata(&db.connection, identity.bot)?;
            let who = crate::messages::Person { owner, sender };
            crate::person::queue::profile_cards(
                db,
                &who,
                proof,
                identity.binding.turn.id,
                args.cursor.as_deref(),
            )
        }
        "list_bots" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Arguments {
                #[serde(default)]
                workspace_id: Option<Uuid>,
                after: Option<Uuid>,
            }
            let args: Arguments = serde_json::from_value(call.arguments().clone())
                .map_err(|_| Error::InvalidRequest)?;
            if let Some(wide) = wide {
                if args
                    .workspace_id
                    .is_some_and(|id| !wide.homes.contains(&id))
                {
                    return Err(Error::NotAllowed);
                }
            } else if let Some(task) = identity.task {
                if args.workspace_id.is_some_and(|id| id != task.workspace) {
                    return Err(Error::NotAllowed);
                }
            } else if let Some(requested_workspace) = args.workspace_id {
                crate::membership::authorize_selector(
                    &db.connection,
                    identity.bot,
                    requested_workspace,
                )?;
            }
            let mut items: Vec<Value> = db
                .connection
                .prepare(concat!(
                    "SELECT b.id,b.name, ",bot_workspace!(home "b.access"),", EXISTS(
                    SELECT 1 FROM room_floor rf JOIN participants p ON p.thread=rf.thread
                    WHERE rf.thread=?3 AND p.kind='bot' AND p.participant=b.id)
                 FROM bots a JOIN bots b ON b.owner=a.owner
                 WHERE a.id=?1 AND b.lifecycle='active' AND b.id<>a.id AND b.id>?2
                    AND ((?5 IS NULL AND ",
                    bot_workspace!(available "b.access","COALESCE(?4,json_extract(CAST(a.access AS TEXT),'$.workspace'))"),
                    ") OR (?5 IS NOT NULL AND ",bot_workspace!(home "b.access")," IN (SELECT value FROM json_each(?5)) AND (?6 IS NULL OR ",bot_workspace!(available "b.access","?6"),")))
                 ORDER BY b.id LIMIT 65"
                ))?
                .query_map(
                    rusqlite::params![
                        identity.bot.to_string(),
                        args.after.map(|id| id.to_string()).unwrap_or_default(),
                        identity.thread.to_string(),
                        identity.task.map(|t|t.workspace.to_string()),
                        wide.map(|p|serde_json::to_string(&p.homes)).transpose().map_err(|_|Error::InvalidRequest)?,
                        args.workspace_id.map(|id|id.to_string())
                    ],
                    |r| {
                        let mut item =
                            json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?});
                        if wide.is_some(){ item["workspace_id"]=json!(r.get::<_,String>(2)?); }
                        if r.get::<_, bool>(3)? {
                            item["room_member"] = json!(true);
                        }
                        Ok(item)
                    },
                )?
                .collect::<Result<_, _>>()?;
            let more = items.len() > 64;
            items.truncate(64);
            let next = if more {
                items.last().map(|v| v["id"].clone())
            } else {
                None
            };
            Ok(json!({"items":items,"next":next}))
        }
        // **A Bot's main conversation reaches its others** (Steven,
        // 2026-11-26: "The main thread should have access to all threads so
        // it can pick up any conversation"): WebDev answered Market in a side
        // thread, and in its main chat could not see what was asked there.
        "list_conversations" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Before {
                at_ms: i64,
                id: Uuid,
            }
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Arguments {
                #[serde(default)]
                bot_id: Option<Uuid>,
                #[serde(default)]
                before: Option<Before>,
            }
            let args: Arguments = serde_json::from_value(call.arguments().clone())
                .map_err(|_| Error::InvalidRequest)?;
            let target = named(&db.connection, &identity, args.bot_id, wide)?;
            let (at, after_id) = match &args.before {
                Some(before) => (Some(before.at_ms), before.id.to_string()),
                None => (None, String::new()),
            };
            let homes = identity
                .task
                .and(profile)
                .map(|p| serde_json::to_string(&p.homes).map_err(|_| Error::InvalidRequest))
                .transpose()?;
            let mut items: Vec<Value> = db.connection.prepare(&format!(
                "SELECT t.id,t.kind,t.title,t.updated_at_ms,
                   (SELECT count(*) FROM messages m WHERE m.thread=t.id AND m.kind='words'),
                   (SELECT r.name FROM routines r WHERE r.thread=t.id),
                   (SELECT group_concat(b.name, ', ') FROM participants p JOIN bots b ON b.id=p.participant WHERE p.thread=t.id AND p.kind='bot' AND p.participant<>:bot)
                 FROM threads t JOIN participants me ON me.thread=t.id AND me.participant=:bot AND me.kind='bot'
                 WHERE t.lifecycle='active' AND t.id<>:current
                   AND NOT EXISTS(SELECT 1 FROM thread_assignments a WHERE a.thread=t.id AND a.draft=1)
                   AND {IN_REACH}
                   AND (:at IS NULL OR t.updated_at_ms<:at OR (t.updated_at_ms=:at AND t.id<:after))
                 ORDER BY t.updated_at_ms DESC,t.id DESC LIMIT 33",
            ))?
            .query_map(
                rusqlite::named_params!{":bot":target.to_string(),":current":identity.thread.to_string(),":at":at,":after":after_id,":limited":restricted,":homes":homes,":owner":identity.scope},
                |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "kind": r.get::<_, String>(1)?,
                        "title": r.get::<_, Option<String>>(2)?,
                        "updated_at_ms": r.get::<_, i64>(3)?,
                        "messages": r.get::<_, i64>(4)?,
                        "routine": r.get::<_, Option<String>>(5)?,
                        "with": r.get::<_, Option<String>>(6)?,
                    }))
                },
            )?
            .collect::<Result<_, _>>()?;
            let more = items.len() > 32;
            items.truncate(32);
            let next = more
                .then(|| items.last())
                .flatten()
                .map(|last| json!({"at_ms": last["updated_at_ms"], "id": last["id"]}));
            Ok(json!({"items": items, "next": next}))
        }
        "read_conversation" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Arguments {
                #[serde(default)]
                bot_id: Option<Uuid>,
                conversation: Uuid,
                #[serde(default)]
                after: u64,
            }
            let args: Arguments = serde_json::from_value(call.arguments().clone())
                .map_err(|_| Error::InvalidRequest)?;
            let target = named(&db.connection, &identity, args.bot_id, wide)?;
            if identity.task.is_some() {
                let homes = serde_json::to_string(&profile.ok_or(Error::NotAllowed)?.homes)
                    .map_err(|_| Error::InvalidRequest)?;
                let active:bool=db.connection.query_row(
                    &format!("SELECT EXISTS(SELECT 1 FROM threads t WHERE t.id=:thread AND t.lifecycle='active' AND {IN_REACH})"),
                    rusqlite::named_params!{":thread":args.conversation.to_string(),":current":identity.thread.to_string(),":limited":restricted,":homes":homes,":owner":identity.scope},
                    |r|r.get(0),
                )?;
                if !active {
                    return Err(Error::NotAllowed);
                }
            }
            // The selected Bot must also be a participant. Drafts stay hidden.
            let messages = db.read_messages_for_bot(target, args.conversation, args.after)?;
            let names: std::collections::HashMap<String, String> = db
                .connection
                .prepare("SELECT b.id,b.name FROM participants p JOIN bots b ON b.id=p.participant WHERE p.thread=?1 AND p.kind='bot'")?
                .query_map([args.conversation.to_string()], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<Result<_, _>>()?;
            let me = identity.bot.to_string();
            let messages: Vec<Value> = messages
                .into_iter()
                .map(|message| {
                    let from = if message.sender == me {
                        "you".to_owned()
                    } else if message.sender.starts_with("person:") {
                        "the person".to_owned()
                    } else if let Some(name) = names.get(&message.sender) {
                        name.clone()
                    } else {
                        message.sender.clone()
                    };
                    let mut value = serde_json::to_value(&message).unwrap_or(Value::Null);
                    value["from"] = json!(from);
                    value
                })
                .collect();
            let next = messages.last().map(|m| m["sequence"].clone());
            Ok(json!({"conversation": args.conversation, "messages": messages, "next": next}))
        }
        "read_older_messages" => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Arguments {
                #[serde(default)]
                after: u64,
            }
            let args: Arguments = serde_json::from_value(call.arguments().clone())
                .map_err(|_| Error::InvalidRequest)?;
            let messages = db.read_messages_for_bot(identity.bot, identity.thread, args.after)?;
            Ok(json!({"messages": messages}))
        }
        _ => Err(Error::NotAllowed),
    }
}
