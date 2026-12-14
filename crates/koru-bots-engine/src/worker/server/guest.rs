// SPDX-License-Identifier: MPL-2.0

//! The connected qualification image has one synthetic owner and one Bot.
//! Enrollment supplies the Bot ID. The ledger must agree on every attach,
//! including after recovery. No workspace or hosted account grant is issued.

use crate::{
    Database, Error,
    authority::Worker,
    capacity::{Admission, SessionKey},
    person::{Command, Query, Request},
};
use koru_delegate_core::{BotAccess, CapturedBotPolicy, WorkspaceId};
use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

pub(super) const OWNER: &str = "fixture";
pub(super) const SENDER: &str = "person:fixture";

/// Check the live Agent again at the handoff to a worker. Keep the path for
/// reporting and retiring an already admitted turn open during shutdown.
pub(super) fn admit_command(
    command: &crate::carrier::Command,
    admission: &Admission,
    who: Worker,
    require_live: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    use crate::carrier::Command::*;
    match command {
        Poll if admission.assigned(who.bot, who.incarnation).is_empty() => Ok(()),
        Poll
        | Configuration { .. }
        | Context { .. }
        | Head { .. }
        | Started { .. }
        | Mint { .. }
        | Claim { .. }
        | OfferSteer { .. }
        | Catalog { .. }
        | Bind { .. }
        | OwnTool { .. } => require_live(),
        Answers { .. }
        | AnswerSent { .. }
        | Publish { .. }
        | Event { .. }
        | SetupFailed { .. }
        | Accepted { .. }
        | RejectSteer { .. }
        | Unknown { .. }
        | Retired { .. } => Ok(()),
    }
}

pub(super) struct Binding {
    bot: Uuid,
    policy: CapturedBotPolicy,
}

impl Binding {
    pub(super) fn attach(db: &Database, bot: Uuid) -> Result<Self, Error> {
        if bot.is_nil() {
            return Err(Error::NotAllowed);
        }
        // Mirrors routine_recovery's synthetic creation policy. Never derive
        // the expected destination from the disk we are about to authorize.
        let workspace = WorkspaceId::from_uuid(Uuid::new_v5(&bot, b"workspace"));
        let binding = Self {
            bot,
            policy: CapturedBotPolicy {
                workspace,
                destination: workspace,
                access: BotAccess::Default,
                selected_pages: Default::default(),
                connections: Default::default(),
            },
        };
        binding.verify(db)?;
        Ok(binding)
    }

    pub(super) fn verify_bot(&self, db: &Database, bot: Uuid) -> Result<(), Error> {
        if bot != self.bot {
            return Err(Error::NotAllowed);
        }
        self.verify(db)
    }

    pub(super) fn verify(&self, db: &Database) -> Result<(), Error> {
        let access: Vec<u8> = db
            .connection
            .prepare_cached(
                "SELECT access FROM bots WHERE id=?1 AND owner=?2 AND lifecycle='active'
                 AND NOT EXISTS(SELECT 1 FROM bots WHERE id<>?1)",
            )?
            .query_row(params![self.bot.to_string(), OWNER], |r| r.get(0))
            .optional()?
            .ok_or(Error::NotAllowed)?;
        let policy: CapturedBotPolicy =
            serde_json::from_slice(&access).map_err(|_| Error::NotAllowed)?;
        if policy != self.policy {
            return Err(Error::NotAllowed);
        }
        Ok(())
    }

    fn conversation(&self, db: &Database, thread: Uuid) -> Result<(), Error> {
        // A Send without a thread creates a conversation. Neither Routine
        // threads nor other participants' conversations belong to this link.
        let allowed: bool = db
            .connection
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM threads t
                 JOIN participants p ON p.thread=t.id AND p.kind='person' AND p.participant=?3
                 JOIN participants b ON b.thread=t.id AND b.kind='bot' AND b.participant=?2
                 WHERE t.id=?1 AND t.bot=?2 AND t.lifecycle='active' AND t.kind='conversation'
                   AND (SELECT count(*) FROM participants WHERE thread=t.id)=2)",
            )?
            .query_row(
                params![thread.to_string(), self.bot.to_string(), SENDER],
                |r| r.get(0),
            )?;
        if !allowed {
            return Err(Error::NotAllowed);
        }
        Ok(())
    }

    pub(super) fn person(&self, db: &Database, request: &Request) -> Result<(), Error> {
        if request.owner != OWNER || request.sender != SENDER {
            return Err(Error::NotAllowed);
        }
        self.verify(db)?;
        match &request.command {
            Command::Send { envelope } if envelope.to == self.bot => envelope
                .thread
                .map_or(Ok(()), |id| self.conversation(db, id)),
            Command::Read {
                query: Query::History { thread, .. },
            } => self.conversation(db, *thread),
            _ => Err(Error::NotAllowed),
        }
    }

    pub(super) fn start(&self, db: &Database, key: SessionKey) -> Result<(), Error> {
        self.verify_bot(db, key.bot)?;
        self.conversation(db, key.thread)
    }

    pub(super) fn worker(
        &self,
        db: &Database,
        admission: &Admission,
        who: Worker,
        registered: Option<Uuid>,
    ) -> Result<(), Error> {
        // The carrier also verifies the persisted incarnation and reservation.
        // Reject a stale launcher registration even while Ended is pending.
        if registered != Some(who.incarnation) {
            return Err(Error::WorkerReplaced);
        }
        self.verify_bot(db, who.bot)?;
        if admission
            .any_session(|key| key.bot != self.bot || self.conversation(db, key.thread).is_err())
        {
            return Err(Error::NotAllowed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
