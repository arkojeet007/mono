// SPDX-License-Identifier: MPL-2.0
//! Local Windows preview. The owner checks remain in the gateway. The same
//! placement lock covers chat, local Routine writes and activation.
use crate::{
    Error,
    bot_worker::runtime::preview::{Placement, authenticate, placement},
    person,
};
use std::io::{Read, Write};
use uuid::Uuid;

fn marker(bot: Uuid, command: Uuid) -> std::io::Result<std::path::PathBuf> {
    Ok(std::env::current_exe()?
        .with_file_name(format!("vm-{}.commands", bot.simple()))
        .join(command.simple().to_string()))
}

pub(crate) fn local(bot: Uuid, id: Uuid) -> Result<Placement, Error> {
    let guard = placement(bot).map_err(|_| Error::EngineUnavailable)?;
    if guard.ticket.is_some()
        || marker(bot, id)
            .and_then(|p| p.try_exists())
            .map_err(|_| Error::EngineUnavailable)?
    {
        return Err(Error::EngineUnavailable);
    }
    Ok(guard)
}

// Local controls must not report a paused or archived Bot while the
// VM continues to run. Hold placement through the local commit.
pub(crate) fn guard_changes(
    db: &crate::Database,
    req: &person::Request,
) -> Result<Vec<Placement>, Error> {
    use person::{Change, Command};
    let mut guards = vec![];
    let mut guard = |bot| -> Result<(), Error> {
        let p = placement(bot).map_err(|_| Error::EngineUnavailable)?;
        if let Some(ticket) = &p.ticket {
            if ticket.chat_models
                && matches!(
                    req.command,
                    Command::Change {
                        action: Change::ConversationSettings { .. },
                        ..
                    }
                )
            {
                req.check_placed_model(
                    db,
                    ticket.bot,
                    ticket.owner,
                    ticket.thread,
                    &ticket.provider,
                )?;
            } else {
                req.check_placed_rename(db, ticket.bot, ticket.owner)?;
            }
        }
        guards.push(p);
        Ok(())
    };
    match &req.command {
        Command::PurgeBot { bot, .. } => guard(*bot)?,
        Command::Change { action, .. } => match action {
            Change::Pause { bot, .. }
            | Change::Configure { bot, .. }
            | Change::BotLifecycle { bot, .. }
            | Change::SwitchAgent { bot, .. }
            | Change::ConversationSettings { bot, .. }
            | Change::HandoffNote { bot, .. }
            | Change::ConversationLifecycle { bot, .. }
            | Change::MoveFolder { bot, .. }
            | Change::Conversation { bot, .. } => guard(*bot)?,
            Change::Team { paused: true, .. } => {
                let mut stmt = db
                    .connection
                    .prepare("SELECT id FROM bots WHERE owner=?1")?;
                for id in stmt.query_map([&req.owner], |row| row.get::<_, String>(0))? {
                    guard(Uuid::parse_str(&id?).map_err(|_| Error::StorageUnavailable)?)?;
                }
            }
            _ => {}
        },
        _ => {}
    }
    Ok(guards)
}

pub(crate) fn remote(req: &person::Request) -> Option<Result<person::Reply, Error>> {
    use crate::cloud_requests::{Destinations, metrics_routine, routine_bot};
    static ROUTES: std::sync::Mutex<Destinations> = std::sync::Mutex::new(Destinations::new());
    let metrics = metrics_routine(&req.command);
    let bot = if let Some(id) = metrics {
        let Ok(routes) = ROUTES.lock() else {
            return Some(Err(Error::EngineUnavailable));
        };
        match routes.bot(Uuid::parse_str(&req.owner).ok()?, id) {
            Ok(bot) => bot?,
            Err(reason) => return Some(Err(reason)),
        }
    } else {
        routine_bot(&req.command)?
    };
    let Ok(guard) = placement(bot) else {
        return Some(Err(Error::EngineUnavailable));
    };
    let ticket = guard.ticket.as_ref()?;
    if ticket.bot != bot
        || ticket.owner.is_nil()
        || ticket.owner.to_string() != req.owner
        || req.sender != format!("person:{}", req.owner)
    {
        return Some(Err(Error::Unauthenticated));
    }
    let call = || -> std::io::Result<Result<person::Reply, Error>> {
        let packet = serde_json::to_vec(req)?;
        if packet.len() > 65536 {
            return Ok(Err(Error::InvalidRequest));
        }
        let mut stream = authenticate(ticket, b"routine")?;
        if let person::Command::Routine { id, .. } = &req.command {
            // A replay after a manual return must never create a second
            // schedule on Windows, even when the first reply was lost.
            let path = marker(bot, *id)?;
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)?
                .sync_all()?;
        }
        stream.write_all(&(packet.len() as u32).to_be_bytes())?;
        stream.write_all(&packet)?;
        let mut size = [0; 4];
        stream.read_exact(&mut size)?;
        let len = u32::from_be_bytes(size) as usize;
        if len == 0 || len > 1048576 {
            return Ok(Err(Error::EngineUnavailable));
        }
        let mut bytes = vec![0; len];
        stream.read_exact(&mut bytes)?;
        Ok(serde_json::from_slice(&bytes)?)
    };
    let result = call().unwrap_or(Err(Error::EngineUnavailable));
    if metrics.is_none()
        && let Ok(reply) = &result
        && let Ok(mut routes) = ROUTES.lock()
    {
        routes.observe(ticket.owner, bot, &reply.0);
    }
    Some(result)
}
