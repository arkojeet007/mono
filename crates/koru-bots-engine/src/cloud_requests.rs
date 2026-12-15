// SPDX-License-Identifier: MPL-2.0
//! The same allowlist at the Windows owner and in the guest.
use crate::person::{Command, Query};
#[cfg(any(windows, test))]
use std::collections::VecDeque;
use uuid::Uuid;
#[cfg(test)]
mod tests;

/// Only a single Routine can be read through the preview computer. Other
/// reports aggregate desktop activity and stay with the desktop reader.
pub(crate) fn metrics_routine(command: &Command) -> Option<Uuid> {
    use koru_ai_core::bots::MetricsScope;
    let Command::Read { query } = command else {
        return None;
    };
    let scope = match query {
        Query::MetricsOverview(r) => r.scope,
        Query::MetricsBotsPage(p) | Query::MetricsRoutinesPage(p) => p.request.scope,
        Query::MetricsLive(r) => r.scope,
        _ => return None,
    };
    match scope {
        MetricsScope::Routine(id) => Some(id.as_uuid()),
        _ => None,
    }
}

/// Metrics requests carry a schedule ID alone. Remember IDs from the
/// authenticated guest's listing and result reads, never from chat text.
/// This is a routing hint only. The guest authorizes each read again.
#[cfg(any(windows, test))]
#[derive(Default)]
pub(crate) struct Destinations(VecDeque<(Uuid, Uuid, Option<Uuid>)>);

#[cfg(any(windows, test))]
impl Destinations {
    pub(crate) const fn new() -> Self {
        Self(VecDeque::new())
    }

    pub(crate) fn bot(&self, owner: Uuid, routine: Uuid) -> Result<Option<Uuid>, crate::Error> {
        self.0
            .iter()
            .find(|&&(o, r, _)| (o, r) == (owner, routine))
            .map(|&(_, _, b)| b.ok_or(crate::Error::NotAllowed))
            .transpose()
    }

    pub(crate) fn observe(&mut self, owner: Uuid, bot: Uuid, reply: &serde_json::Value) {
        let mut add = |value: &serde_json::Value| {
            if let Some(id) = value
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .filter(|id| !id.is_nil())
            {
                // A metrics read has no Bot ID to disambiguate two guests
                // reporting the same Routine. Never route to the last writer.
                let target = match self.bot(owner, id) {
                    Ok(None) => Some(bot),
                    Ok(Some(previous)) if previous == bot => Some(bot),
                    _ => None,
                };
                self.0.retain(|&(o, r, _)| (o, r) != (owner, id));
                self.0.push_front((owner, id, target));
                self.0.truncate(1024);
            }
        };
        add(&reply["item"]["routine"]);
        add(&reply["routine"]["id"]);
        add(&reply["answer"]["routine"]["id"]);
        for item in reply["items"].as_array().into_iter().flatten() {
            if item.get("routine").is_some() {
                add(&item["routine"]);
            } else if item["bot"].as_str().and_then(|s| Uuid::parse_str(s).ok()) == Some(bot) {
                add(&item["id"]);
            }
        }
    }
}

pub(crate) fn routine_bot(command: &Command) -> Option<Uuid> {
    Some(match command {
        Command::Routine { action, .. } => action.bot(),
        Command::SkipRoutineReview { bot, .. }
        | Command::ClearRoutineReviews { bot, .. }
        | Command::ClaimRoutineStartup { bot, .. } => *bot,
        Command::Read { query } => match query {
            Query::RoutineReceipt { action, .. } => action.bot(),
            Query::Routines { bot, .. }
            | Query::Routine { bot, .. }
            | Query::RoutineCreation { bot, .. }
            | Query::RoutineReviews { bot, .. }
            | Query::RoutineReview { bot, .. } => *bot,
            _ => return None,
        },
        _ => return None,
    })
}
