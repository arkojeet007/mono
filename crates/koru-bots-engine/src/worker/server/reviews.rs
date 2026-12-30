// SPDX-License-Identifier: MPL-2.0
//! Reuse the per-Bot review poll. Finish pagination on this bounded connection
//! thread after returning the first page, never on the SQLite actor.
use super::{ActorCommand, Database, Error, Reply, mpsc};
use crate::{
    bot_worker::runtime::preview::placement,
    cloud_inbox::{Update, collect},
    cloud_route::remote,
    person::{Command, Query, Request},
    routines::review,
};
use koru_agent_accounts::cloud_routes::Route;
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

pub(super) struct Change(Route, u64, Update);

impl Change {
    pub fn apply(self, db: &mut Database) {
        let Self(route, version, update) = self;
        if let Some(root) = db.root.as_deref()
            && let Ok(guard) = placement(root, route.bot)
            && guard.ticket.as_ref().is_some_and(|t| t.route() == route)
        {
            db.apply_reviews(route, version, update);
        }
    }
}

pub(super) fn forward(
    root: &Path,
    req: &Request,
    actor: &mpsc::SyncSender<ActorCommand>,
    send: impl FnOnce(Reply),
) -> bool {
    static VERSION: AtomicU64 = AtomicU64::new(1);
    let version = VERSION.fetch_add(1, Ordering::Relaxed);
    let Some(result) = remote(root, req) else {
        return false;
    };
    let (route, reply) = match result {
        Ok(pair) => pair,
        Err(error) => {
            send(Reply::Refused(error));
            return true;
        }
    };
    let bot = route.bot;
    let read = |query| {
        let request = Request {
            owner: req.owner.clone(),
            sender: req.sender.clone(),
            profile: None,
            command: Command::Read { query },
        };
        let (current, reply) = remote(root, &request).ok_or(Error::EngineUnavailable)??;
        if current != route {
            return Err(Error::EngineUnavailable);
        }
        Ok(reply.0)
    };
    let page = match &req.command {
        Command::Routine { action, .. }
        | Command::Read {
            query: Query::RoutineReceipt { action, .. },
        } => {
            use crate::routines::{Change as Action, Changed};
            if let Action::SetImportance { routine, level, .. } = action
                && let Ok(receipt) =
                    serde_json::from_value::<crate::messages::Receipt<Changed>>(reply.0.clone())
                && !receipt.replayed
                && receipt.answer.routine.id == *routine
                && receipt.answer.routine.bot == bot
                && receipt.answer.routine.importance == *level
            {
                let _ = actor.send(ActorCommand::Reviews(Change(
                    route,
                    version,
                    Update::Importance {
                        routine: *routine,
                        thread: receipt.answer.routine.thread,
                        level: *level,
                    },
                )));
            }
            if let Action::Edit { routine, .. } | Action::Timing { routine, .. } = action
                && let Ok(receipt) =
                    serde_json::from_value::<crate::messages::Receipt<Changed>>(reply.0.clone())
                && receipt.answer.routine.id == *routine
                && receipt.answer.routine.bot == bot
                && !receipt.answer.routine.thread.is_nil()
            {
                let saved = receipt.answer.routine;
                let _ = actor.send(ActorCommand::Reviews(Change(
                    route,
                    VERSION.fetch_add(1, Ordering::Relaxed),
                    Update::Edited {
                        routine: saved.id,
                        thread: saved.thread,
                        revision: saved.revision,
                        name: saved.name,
                        next_due_ms: saved.next_due_ms,
                    },
                )));
            }
            send(Reply::Person(reply));
            return true;
        }
        Command::SkipRoutineReview { occurrence, .. } => {
            if let Ok(receipt) =
                serde_json::from_value::<crate::messages::Receipt<review::Item>>(reply.0.clone())
                && receipt.answer.occurrence == *occurrence
                && matches!(
                    receipt.answer.review.as_deref(),
                    Some("handled" | "skipped")
                )
            {
                // A page started before this receipt must never restore the card.
                let settled = VERSION.fetch_add(1, Ordering::Relaxed);
                let _ = actor.send(ActorCommand::Reviews(Change(
                    route,
                    settled,
                    Update::Settled(*occurrence),
                )));
            }
            send(Reply::Person(reply));
            return true;
        }
        Command::Read {
            query:
                Query::RoutineReviews {
                    before: None,
                    routine: None,
                    thread: None,
                    ..
                },
        } => {
            let page = reply.0.clone();
            send(Reply::Person(reply));
            page
        }
        Command::ClearRoutineReviews { .. } => {
            send(Reply::Person(reply));
            let Ok(page) = read(Query::RoutineReviews {
                bot,
                before: None,
                routine: None,
                thread: None,
            }) else {
                return true;
            };
            page
        }
        _ => {
            send(Reply::Person(reply));
            return true;
        }
    };
    if let Ok(first) = serde_json::from_value(page) {
        match collect(bot, first, read) {
            Ok(results) => {
                tracing::debug!(target:"koru_bots::queue",%bot, results=results.items.len(), "loaded Pod reviews");
                let _ = actor.send(ActorCommand::Reviews(Change(
                    route,
                    version,
                    Update::Refresh(results),
                )));
            }
            Err(reason) => {
                tracing::debug!(target:"koru_bots::queue",%bot,?reason,"incomplete Pod review refresh")
            }
        }
    }
    true
}
