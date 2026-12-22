// SPDX-License-Identifier: MPL-2.0

//! The registered worker's private control channel. Identity comes from the
//! one-use registration, never from these deserialized command bodies.

use crate::{
    Database, Error,
    authority::{self, Binding, Descriptor, Issued, Mint, Secret, Worker},
    capacity::{Admission, Reservation},
    messages::{Delivery, Resume, RunStats, Turn},
};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::sync::mpsc;
use uuid::Uuid;

/// Only the identity used to launch this attempt crosses the worker channel.
/// In particular this cannot contain the process environment or credentials.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchProvenance {
    pub provider: String,
    pub account: LaunchAccount,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LaunchAccount {
    Managed { id: String },
    SystemDefault,
    Unknown,
}

pub(crate) fn turn_details(
    provenance: Option<&LaunchProvenance>,
    failure: Option<crate::configuration::SetupFailure>,
) -> Result<Vec<u8>, Error> {
    #[derive(Serialize)]
    struct Details<'a> {
        #[serde(flatten)]
        provenance: Option<&'a LaunchProvenance>,
        #[serde(skip_serializing_if = "Option::is_none")]
        setup_failure: Option<crate::configuration::SetupFailure>,
    }
    serde_json::to_vec(&Details {
        provenance,
        setup_failure: failure,
    })
    .map_err(|_| Error::InvalidRequest)
}

#[derive(Serialize, Deserialize)]
pub enum Command {
    Poll,
    Answers {
        reservation: Reservation,
        turn: Turn,
    },
    AnswerSent {
        reservation: Reservation,
        turn: Turn,
        question: Uuid,
        command: Uuid,
    },
    Context {
        reservation: Reservation,
    },
    Configuration {
        reservation: Reservation,
    },
    Publish {
        reservation: Reservation,
        request: crate::messages::Publish,
    },
    Event {
        reservation: Reservation,
        turn: Turn,
        event: koru_session_protocol::AgentEvent,
    },
    SetupFailed {
        reservation: Reservation,
        code: crate::configuration::SetupFailure,
        #[serde(default)]
        provenance: Option<LaunchProvenance>,
    },
    Head {
        reservation: Reservation,
    },
    Started {
        reservation: Reservation,
    },
    Mint {
        reservation: Reservation,
        request: Mint,
    },
    Claim {
        #[serde(default)]
        task: Option<crate::reach::Task>,
        reservation: Reservation,
        session: Uuid,
        resume: Resume,
        budget: usize,
        #[serde(default)]
        provenance: Option<LaunchProvenance>,
    },
    Catalog {
        reservation: Reservation,
        session: Uuid,
        secret: Secret,
    },
    Bind {
        reservation: Reservation,
        session: Uuid,
        secret: Secret,
        command: Uuid,
        descriptor: Descriptor,
    },
    OwnTool {
        reservation: Reservation,
        session: Uuid,
        secret: Secret,
        binding: Uuid,
        door_call: Uuid,
        tool: String,
        arguments: Vec<u8>,
    },
    Accepted {
        reservation: Reservation,
        turn: Turn,
        delivery: Uuid,
    },
    OfferSteer {
        reservation: Reservation,
        turn: Turn,
        budget: usize,
    },
    RejectSteer {
        reservation: Reservation,
        turn: Turn,
        delivery: Uuid,
    },
    Unknown {
        reservation: Reservation,
        turn: Turn,
        delivery: Uuid,
    },
    Retired {
        reservation: Reservation,
        turn: Option<Turn>,
        #[serde(default)]
        stats: Option<RunStats>,
    },
}

#[derive(Serialize, Deserialize)]
pub enum Reply {
    Work {
        starts: Vec<Reservation>,
        stops: Vec<Reservation>,
    },
    Issued(Issued),
    Delivery(Option<Delivery>),
    Answers(Vec<crate::questions::Delivery>),
    CatalogGrant(serde_json::Value),
    Bound(Binding),
    Tool(serde_json::Value),
    LoadContext(crate::workspace::Sources),
    Context(crate::workspace::Context),
    Configuration(crate::configuration::Configuration),
    Published(crate::messages::Published),
    Observed(crate::observations::Observation),
    ContextPending,
    Head(Option<Uuid>),
    Done,
    Refused(Error),
    AssignedConfiguration(crate::configuration::Configuration),
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    CloudConversation {
        configuration: crate::configuration::Configuration,
        owner: Uuid,
        main: Uuid,
        thread: Uuid,
        room: bool,
    },
}

/// Only the engine can establish that a reservation is for a private
/// conversation belonging to the same owner as the main chat. Never infer
/// this from an incoming message, an assignment or a caller-supplied title.
#[cfg(all(windows, feature = "cloud-bot-preview"))]
pub(crate) fn owner_conversation(
    db: &Database,
    bot: Uuid,
    thread: Uuid,
) -> Result<Option<(Uuid, Uuid)>, Error> {
    let binding = db.connection.query_row(
        "SELECT b.owner, main.id FROM threads t
         JOIN bots b ON b.id=t.bot
         JOIN threads main ON main.bot=b.id AND main.kind='main'
         WHERE t.id=?1 AND t.bot=?2 AND t.kind='conversation' AND t.lifecycle='active'
           AND t.origin_thread IS NULL AND t.origin_message IS NULL
           AND NOT EXISTS (SELECT 1 FROM thread_assignments a WHERE a.thread=t.id)
           AND NOT EXISTS (SELECT 1 FROM room_floor r WHERE r.thread=t.id)
           AND (SELECT COUNT(*) FROM participants WHERE thread=t.id)=2
           AND EXISTS (SELECT 1 FROM participants p WHERE p.thread=t.id AND p.kind='bot' AND p.participant=b.id)
           AND EXISTS (SELECT 1 FROM participants p WHERE p.thread=t.id AND p.kind='person' AND p.participant='person:'||b.owner)",
        [thread.to_string(), bot.to_string()],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    ).optional()?;
    Ok(binding.and_then(|(owner, main)| Some((owner.parse().ok()?, main.parse().ok()?))))
}

/// A Room reservation can be for any member, including a non-lead Bot.
/// This binding authorizes only the isolated, text-only peer transport.
#[cfg(all(windows, feature = "cloud-bot-preview"))]
pub(crate) fn room_conversation(
    db: &Database,
    bot: Uuid,
    thread: Uuid,
) -> Result<Option<(Uuid, Uuid)>, Error> {
    let binding = db.connection.query_row(
        "SELECT b.owner, main.id FROM room_floor r
         JOIN threads t ON t.id=r.thread
         JOIN participants p ON p.thread=t.id AND p.kind='bot'
         JOIN bots b ON b.id=p.participant AND b.owner=r.owner AND b.lifecycle='active'
         JOIN threads main ON main.bot=b.id AND main.kind='main'
         WHERE t.id=?1 AND b.id=?2 AND t.kind='conversation' AND t.lifecycle='active'
           AND t.origin_thread IS NULL AND t.origin_message IS NULL
           AND NOT EXISTS (SELECT 1 FROM thread_assignments a WHERE a.thread=t.id)
           AND EXISTS (SELECT 1 FROM participants WHERE thread=t.id AND kind='person' AND participant='person:'||b.owner)
           AND NOT EXISTS (SELECT 1 FROM participants WHERE thread=t.id AND kind='person' AND participant!='person:'||b.owner)",
        [thread.to_string(), bot.to_string()],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    ).optional()?;
    Ok(binding.and_then(|(owner, main)| Some((owner.parse().ok()?, main.parse().ok()?))))
}

pub struct Request {
    pub worker: Worker,
    pub command: Command,
    pub reply: mpsc::SyncSender<Reply>,
}

#[cfg(test)]
pub(crate) fn handle(
    db: &mut Database,
    admission: &mut Admission,
    answers: &mut crate::questions::Transient,
    who: Worker,
    command: Command,
    now: i64,
) -> Reply {
    handle_scoped(db, admission, answers, who, command, now, None)
}

pub(crate) fn handle_scoped(
    db: &mut Database,
    admission: &mut Admission,
    answers: &mut crate::questions::Transient,
    who: Worker,
    command: Command,
    now: i64,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Reply {
    execute(db, admission, answers, who, command, now, profile).unwrap_or_else(Reply::Refused)
}

fn execute(
    db: &mut Database,
    admission: &mut Admission,
    answers: &mut crate::questions::Transient,
    who: Worker,
    command: Command,
    now: i64,
    profile: Option<&crate::membership::ProfileWorkspaces>,
) -> Result<Reply, Error> {
    authority::worker(&db.connection, who)?;
    if matches!(command, Command::Poll) {
        return Ok(Reply::Work {
            starts: admission.assigned(who.bot, who.incarnation),
            stops: admission.retiring(who.bot, who.incarnation),
        });
    }
    let reservation = match &command {
        Command::Poll => unreachable!(),
        Command::Started { reservation }
        | Command::Answers { reservation, .. }
        | Command::AnswerSent { reservation, .. }
        | Command::Context { reservation }
        | Command::Configuration { reservation }
        | Command::Publish { reservation, .. }
        | Command::Event { reservation, .. }
        | Command::SetupFailed { reservation, .. }
        | Command::Head { reservation }
        | Command::Mint { reservation, .. }
        | Command::Claim { reservation, .. }
        | Command::Catalog { reservation, .. }
        | Command::Bind { reservation, .. }
        | Command::OwnTool { reservation, .. }
        | Command::Accepted { reservation, .. }
        | Command::OfferSteer { reservation, .. }
        | Command::RejectSteer { reservation, .. }
        | Command::Unknown { reservation, .. }
        | Command::Retired { reservation, .. } => *reservation,
    };
    if reservation.key.bot != who.bot {
        return Err(Error::Unauthenticated);
    }
    if !matches!(command, Command::Retired { .. }) && !admission.owns(reservation, who.incarnation)
    {
        return Err(Error::StaleTurn);
    }
    match command {
        Command::Poll => unreachable!(),
        Command::Answers { turn, .. } => {
            check_turn(db, who, reservation, turn)?;
            return db
                .pending_question_answers(turn, answers)
                .map(Reply::Answers);
        }
        Command::AnswerSent {
            turn,
            question,
            command,
            ..
        } => {
            check_turn(db, who, reservation, turn)?;
            db.question_answer_sent(turn, question, command)?;
            answers.prune(db);
        }
        Command::Started { .. } => admission.started(reservation, who.incarnation)?,
        Command::Context { .. } => {
            let sources = db.launch_sources(who, reservation.key.thread, now, profile)?;
            if let Some(crate::reach::Launch::Skip) = sources.launch {
                return Ok(Reply::Context(crate::workspace::Context {
                    launch: sources.launch,
                    limit: None,
                    role: None,
                    knowledge: Vec::new(),
                    memory: None,
                }));
            }
            return Ok(Reply::LoadContext(sources));
        }
        Command::Configuration { .. } => {
            let thread = reservation.key.thread;
            let configuration = db.configuration(who, thread)?;
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            if let Some(((owner, main), room)) = match owner_conversation(db, who.bot, thread)? {
                Some(binding) => Some((binding, false)),
                None => room_conversation(db, who.bot, thread)?.map(|binding| (binding, true)),
            } {
                return Ok(Reply::CloudConversation {
                    configuration,
                    owner,
                    main,
                    thread,
                    room,
                });
            }
            // Only an authorized, submitted assignment selects the extra
            // instructions. A message reference is caller-provided data.
            let assigned = db.connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM thread_assignments WHERE thread=?1 AND draft=0)",
                [thread.to_string()],
                |row| row.get(0),
            )?;
            return Ok(if assigned {
                Reply::AssignedConfiguration(configuration)
            } else {
                Reply::Configuration(configuration)
            });
        }
        Command::Publish { request, .. } => {
            check_turn(db, who, reservation, request.turn)?;
            return db
                .publish_reply(&request, now)
                .map(|receipt| Reply::Published(receipt.answer));
        }
        Command::Event { turn, event, .. } => {
            check_turn(db, who, reservation, turn)?;
            let live: bool = db.connection.query_row(
                "SELECT state IN ('running','needs_you') AND stopped=0 FROM turns WHERE id=?1",
                [turn.id.to_string()],
                |r| r.get(0),
            )?;
            if !live {
                return Err(Error::StaleTurn);
            }
            let value = serde_json::to_value(&event).map_err(|_| Error::InvalidRequest)?;
            if value
                .get("turn_id")
                .is_some_and(|id| id.as_str() != Some(&turn.id.to_string()))
            {
                return Err(Error::StaleTurn);
            }
            if matches!(
                event,
                koru_session_protocol::AgentEvent::ApprovalRequired { .. }
                    | koru_session_protocol::AgentEvent::ApprovalResolved { .. }
                    | koru_session_protocol::AgentEvent::ApprovalExpired { .. }
                    | koru_session_protocol::AgentEvent::QuestionsRequired { .. }
                    | koru_session_protocol::AgentEvent::QuestionsResolved { .. }
            ) {
                db.question_event(turn, &event, now)?;
                answers.prune(db);
            }
            return Ok(Reply::Observed(crate::observations::Observation {
                thread: reservation.key.thread,
                bot: who.bot,
                turn,
                event,
            }));
        }
        Command::SetupFailed {
            code, provenance, ..
        } => {
            let session = admission.provider(reservation, who.incarnation)?;
            db.setup_failure_at_launch(
                who,
                reservation.assignment,
                reservation.key.thread,
                session,
                code,
                now,
                provenance.as_ref(),
            )?;
            // A failure before Mint has no credential for refresh_stops to
            // observe. Keep its Room reservation fenced until Retired too.
            if session.is_none()
                && crate::messages::turns::floor::is_room(&db.connection, reservation.key.thread)?
            {
                admission.stopping(reservation, who.incarnation)?;
            }
        }
        Command::Head { .. } => {
            return db
                .session_head(who, reservation.key.thread)
                .map(Reply::Head);
        }
        Command::Catalog {
            session, secret, ..
        } => {
            check_session(db, admission, who, reservation, session, &secret)?;
            return db
                .session_catalog_grant(who, &secret)
                .map(Reply::CatalogGrant);
        }
        Command::Bind {
            session,
            secret,
            command,
            descriptor,
            ..
        } => {
            check_session(db, admission, who, reservation, session, &secret)?;
            return db
                .bind_descriptor(who, &secret, &descriptor, command, now)
                .map(Reply::Bound);
        }
        Command::OwnTool {
            session,
            secret,
            binding,
            door_call,
            tool,
            arguments,
            ..
        } => {
            check_session(db, admission, who, reservation, session, &secret)?;
            let call = authority::Call::parse(door_call, tool, &arguments)?;
            return crate::own_tools::execute_scoped(db, &secret, binding, &call, now, profile)
                .map(Reply::Tool);
        }
        Command::Mint { request, .. } => {
            if request.thread != reservation.key.thread {
                return Err(Error::NotAllowed);
            }
            if !admission.may_claim(db, reservation)? {
                return Err(Error::StaleTurn);
            }
            let issued = db.mint_session(who, request, now)?;
            if !issued.replayed {
                admission.bind_provider(reservation, who.incarnation, issued.session)?;
            }
            return Ok(Reply::Issued(issued));
        }
        Command::Claim {
            task,
            session,
            resume,
            budget,
            provenance,
            ..
        } => {
            if admission.provider(reservation, who.incarnation)? != Some(session) {
                return Err(Error::StaleTurn);
            }
            if !admission.may_claim(db, reservation)? {
                return Ok(Reply::Delivery(None));
            }
            return Ok(Reply::Delivery(db.claim_launched_session(
                who,
                session,
                resume,
                budget,
                now,
                provenance.as_ref(),
                crate::reach::Access {
                    proof: profile,
                    expected: task,
                },
            )?));
        }
        Command::Accepted { turn, delivery, .. } => {
            check_turn(db, who, reservation, turn)?;
            db.delivery_accepted(turn, delivery)?;
        }
        Command::OfferSteer { turn, budget, .. } => {
            check_turn(db, who, reservation, turn)?;
            return db
                .offer_steer_scoped(turn, budget, now, profile)
                .map(Reply::Delivery);
        }
        Command::RejectSteer { turn, delivery, .. } => {
            check_turn(db, who, reservation, turn)?;
            db.reject_steer(turn, delivery)?;
        }
        Command::Unknown { turn, delivery, .. } => {
            check_turn(db, who, reservation, turn)?;
            db.mark_delivery_unknown(turn, delivery)?;
        }
        Command::Retired { turn, stats, .. } => {
            retire(db, admission, who, reservation, turn, stats)?;
            answers.prune(db);
        }
    }
    Ok(Reply::Done)
}

/// Commit all evidence before the admission slot becomes reusable or a
/// pending purge can wake up. A failed transaction leaves the slot intact.
fn retire(
    db: &mut Database,
    admission: &mut Admission,
    who: Worker,
    reservation: Reservation,
    turn: Option<Turn>,
    stats: Option<RunStats>,
) -> Result<(), Error> {
    // provider checks the full assignment, session and incarnation,
    // including during Stop. A missing or stale optional turn cannot
    // prevent the physical reservation from retiring.
    let provider = admission.provider(reservation, who.incarnation)?;
    let tx = db.connection.transaction()?;
    // A Claim reply may have been lost before the driver learned its
    // turn ID. Find the engine's own turn for this provider anyway;
    // worker uncertainty must not strand a running turn forever.
    if let Some(session) = provider {
        let row: Option<(String,u64)> = tx.query_row(
            "SELECT id,generation FROM turns WHERE bot=?1 AND thread=?2 AND worker_incarnation=?3 AND session=?4 ORDER BY generation DESC LIMIT 1",
            rusqlite::params![who.bot.to_string(),reservation.key.thread.to_string(),who.incarnation.to_string(),session.to_string()], |r|Ok((r.get(0)?,r.get(1)?)),
        ).optional()?;
        if let Some((id, generation)) = row {
            let current = Turn {
                id: Uuid::parse_str(&id).map_err(|_| Error::StorageUnavailable)?,
                generation,
                worker: who.incarnation,
                session,
            };
            crate::messages::turns::interrupt_turn_in_tx(&tx, current)?;
            if turn == Some(current)
                && let Some(stats) = stats
            {
                tx.execute(
                    "UPDATE turns SET details=CAST(json_set(CAST(details AS TEXT),'$.run_stats',json(?1)) AS BLOB)
                     WHERE id=?2 AND bot=?3 AND thread=?4 AND generation=?5 AND session=?6
                     AND worker_incarnation=?7 AND state<>'answered'
                     AND json_extract(CAST(details AS TEXT),'$.run_stats') IS NULL",
                    rusqlite::params![
                        serde_json::to_string(&stats).map_err(|_| Error::InvalidRequest)?,
                        id, who.bot.to_string(), reservation.key.thread.to_string(),
                        generation, session.to_string(), who.incarnation.to_string(),
                    ],
                )?;
            }
        }
    }
    // Failed launch can have minted a credential without opening a
    // turn. Confirmed retirement must revoke that authority too.
    tx.execute(
        "UPDATE credentials SET revoked=1 WHERE bot=?1 AND thread=?2 AND worker_incarnation=?3",
        rusqlite::params![
            who.bot.to_string(),
            reservation.key.thread.to_string(),
            who.incarnation.to_string()
        ],
    )?;
    tx.commit()?;
    admission.retired(reservation, who.incarnation)
}

fn check_session(
    db: &Database,
    admission: &Admission,
    who: Worker,
    reservation: Reservation,
    session: Uuid,
    secret: &Secret,
) -> Result<(), Error> {
    if admission.provider(reservation, who.incarnation)? != Some(session) {
        return Err(Error::StaleTurn);
    }
    db.check_session(who, reservation.key.thread, session, secret)
}

fn check_turn(
    db: &Database,
    who: Worker,
    reservation: Reservation,
    turn: Turn,
) -> Result<(), Error> {
    if turn.worker != who.incarnation {
        return Err(Error::StaleTurn);
    }
    let exact: bool = db.connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns WHERE id=?1 AND bot=?2 AND thread=?3 AND worker_incarnation=?4 AND generation=?5 AND session=?6)",
        rusqlite::params![turn.id.to_string(),who.bot.to_string(),reservation.key.thread.to_string(),who.incarnation.to_string(),turn.generation,turn.session.to_string()],|r|r.get(0),
    )?;
    if exact { Ok(()) } else { Err(Error::StaleTurn) }
}

#[cfg(test)]
mod tests;
