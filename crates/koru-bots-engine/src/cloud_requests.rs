// SPDX-License-Identifier: MPL-2.0
//! The same allowlist at the Windows owner and in the guest.
use crate::person::{Command, Query};
use uuid::Uuid;
#[cfg(test)]
mod tests;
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
