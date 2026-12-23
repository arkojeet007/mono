// SPDX-License-Identifier: MPL-2.0
//! Provider choices retained with the Bot. A missing/invalid choice is setup
//! work; no provider or model is guessed when starting a worker assignment.
use crate::{
    Database, Error,
    authority::{self, Worker},
};
use koru_session_protocol::{LaunchSelection, ProviderKind};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
pub struct ConversationSettings {
    pub revision: u64,
    /// Model choices belong to this participant; the folder is read from the
    /// Bot at projection time and is never captured as a conversation choice.
    pub configuration: Configuration,
}

pub(crate) fn seed(c: &Connection, bot: Uuid, thread: Uuid) -> Result<(), Error> {
    c.execute("INSERT INTO conversation_settings(thread,bot,settings) SELECT ?1,id,CAST(json_remove(CAST(settings AS TEXT),'$.working_folder') AS BLOB) FROM bots WHERE id=?2",
        params![thread.to_string(),bot.to_string()])?;
    Ok(())
}

pub(crate) fn conversation(
    c: &Connection,
    bot: Uuid,
    thread: Uuid,
) -> Result<ConversationSettings, Error> {
    let (revision, saved, current): (u64,Vec<u8>,Vec<u8>) = c.query_row(
        "SELECT s.revision,s.settings,b.settings FROM conversation_settings s JOIN bots b ON b.id=s.bot WHERE s.bot=?1 AND s.thread=?2",
        params![bot.to_string(),thread.to_string()], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(Error::NotAllowed)?;
    let mut configuration: Configuration =
        serde_json::from_slice(&saved).map_err(|_| Error::StorageUnavailable)?;
    let current: Configuration =
        serde_json::from_slice(&current).map_err(|_| Error::StorageUnavailable)?;
    configuration.working_folder = current.working_folder;
    configuration.folder_since_ms = current.folder_since_ms;
    Ok(ConversationSettings {
        revision,
        configuration,
    })
}

/// **A Routine's model and effort** (2026-11-26), kept as its conversation's
/// settings: its runs start with them. The agent, the approval mode and
/// Fast stay as they were.
pub(crate) fn set_run_selection(
    c: &Connection,
    bot: Uuid,
    thread: Uuid,
    selection: &crate::routines::RunSelection,
) -> Result<(), Error> {
    let mut settings = conversation(c, bot, thread)?.configuration;
    if settings.selection.model == selection.model
        && settings.selection.reasoning == selection.effort
    {
        return Ok(());
    }
    settings.selection.model = selection.model.clone();
    settings.selection.reasoning = selection.effort;
    settings.working_folder = None;
    c.execute("UPDATE conversation_settings SET settings=?3,revision=revision+1 WHERE thread=?1 AND bot=?2",
        params![thread.to_string(),bot.to_string(),serde_json::to_vec(&settings).map_err(|_| Error::InvalidRequest)?])?;
    Ok(())
}

pub(crate) fn set_conversation(
    c: &Connection,
    who: &crate::messages::Person,
    bot: Uuid,
    thread: Uuid,
    revision: u64,
    provider: &ProviderKind,
    selection: &LaunchSelection,
) -> Result<ConversationSettings, Error> {
    crate::messages::authorize_bot(c, who, bot)?;
    crate::messages::authorize_thread(c, who, thread)?;
    let allowed: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM participants p JOIN threads t ON t.id=p.thread WHERE p.thread=?1 AND p.participant=?2 AND p.kind='bot' AND t.lifecycle='active')", params![thread.to_string(),bot.to_string()], |r| r.get(0))?;
    if !allowed {
        return Err(Error::NotAllowed);
    }
    let prior = conversation(c, bot, thread)?;
    if prior.revision != revision {
        return Err(Error::RevisionConflict);
    }
    let current: Vec<u8> = c.query_row(
        "SELECT settings FROM bots WHERE id=?1",
        [bot.to_string()],
        |r| r.get(0),
    )?;
    let current: Configuration =
        serde_json::from_slice(&current).map_err(|_| Error::StorageUnavailable)?;
    if prior.configuration.provider != *provider || current.provider != *provider {
        return Err(Error::InvalidRequest);
    }
    let saved = Configuration {
        fresh_session: false,
        folder_since_ms: None,
        switched_at_ms: prior.configuration.switched_at_ms,
        provider: provider.clone(),
        selection: selection.clone(),
        working_folder: None,
    };
    c.execute("UPDATE conversation_settings SET settings=?3,revision=revision+1 WHERE thread=?1 AND bot=?2",
        params![thread.to_string(),bot.to_string(),serde_json::to_vec(&saved).map_err(|_| Error::InvalidRequest)?])?;
    conversation(c, bot, thread)
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Configuration {
    pub provider: ProviderKind,
    #[serde(default)]
    pub selection: LaunchSelection,
    /// A selected folder's verified canonical display binding. None uses the
    /// Bot's managed workspace. It freezes when the first input is accepted.
    #[serde(default)]
    pub working_folder: Option<String>,
    /// **When the Bot last moved to another folder** (2026-12-01), read
    /// from the Bot like the folder. A saved agent session from before it
    /// ran in the old folder and is never resumed: each conversation's next
    /// turn starts a new session there, rebuilt from the conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_since_ms: Option<i64>,
    /// **When the conversation last moved to another agent** (2026-12-01),
    /// kept with the conversation's own settings: a saved session from
    /// before it, of any agent, is never resumed, so going back to an agent
    /// never picks up a session that missed what the other one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switched_at_ms: Option<i64>,
    /// **Start new** (2026-11-23): set only in what a worker is handed for
    /// an attempt the person asked to start fresh, never stored. The worker
    /// then ignores the saved agent session and opens a new one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub fresh_session: bool,
}

impl Configuration {
    pub(crate) fn validate(&self) -> Result<(), Error> {
        if self
            .working_folder
            .as_ref()
            .is_some_and(|path| !crate::folders::valid_binding(path))
        {
            return Err(Error::InvalidRequest);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupFailure {
    Configuration,
    Context,
    Provider,
    // Content-free diagnostics retained for the run history.
    MissingExecutable,
    ProviderVersion,
    ProviderTimeout,
    ProviderHandshake,
    ProviderExited,
    ModelUnavailable,
    ReasoningRejected,
    Input,
    Retirement,
    /// **The agent refused the session's settings** — its model, level or
    /// mode (`CapabilityNotNegotiated`). First named for agents whose
    /// sub-agents Koru cannot switch off (2026-11-24), which Bots now run
    /// (2026-12-01). No retry changes it; another model or agent can.
    Unsupported,
    /// **The Bot's bound Memory page is in the Trash.** The Bot stops rather
    /// than running without memory, so the person can restore the page or
    /// choose another.
    MemoryInTrash,
    /// **The Bot's selected account needs sign-in** (either cleared/expired
    /// credentials locally or `AuthenticationRequired` from the provider).
    AuthenticationRequired,
    /// **The agent started the turn and then ended unexpectedly before
    /// answering** (e.g. a transport error, crash, or failed turn after the
    /// session was already running). Retry or Stop still recover, but the UI
    /// should not claim the Bot could not start.
    RunEnded,
    /// **The provider rate-limited the request.**
    RateLimited,
    /// **The provider account ran out of credits, quota, or hit a billing limit.**
    QuotaExceeded,
    /// **The provider reported temporary overload or service unavailability.**
    ProviderOverloaded,
}
impl Database {
    pub fn configuration(&self, who: Worker, thread: uuid::Uuid) -> Result<Configuration, Error> {
        authority::membership(&self.connection, who, thread)?;
        let bytes: Vec<u8> = self.connection.query_row(
            "SELECT settings FROM bots WHERE id=?1",
            [who.bot.to_string()],
            |r| r.get(0),
        )?;
        let current: Configuration =
            serde_json::from_slice(&bytes).map_err(|_| Error::InvalidRequest)?;
        let mut saved = conversation(&self.connection, who.bot, thread)?.configuration;
        if current.provider != saved.provider {
            return Err(Error::InvalidRequest);
        }
        // The newest turn, interrupted by the person's *Start new*, or
        // explicitly retried after Stop revoked its provider credential.
        saved.fresh_session = self.connection.query_row(
            "SELECT COALESCE((SELECT state IN ('interrupted','stopped') AND json_extract(CAST(details AS TEXT),'$.fresh_session')=1 FROM turns WHERE bot=?1 AND thread=?2 ORDER BY generation DESC LIMIT 1),0)",
            [who.bot.to_string(), thread.to_string()],
            |r| r.get(0),
        )?;
        Ok(saved)
    }
    #[cfg(test)]
    pub(crate) fn setup_failure(
        &mut self,
        who: Worker,
        assignment: uuid::Uuid,
        thread: uuid::Uuid,
        session: Option<uuid::Uuid>,
        code: SetupFailure,
        now: i64,
    ) -> Result<(), Error> {
        self.setup_failure_at_launch(who, assignment, thread, session, code, now, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn setup_failure_at_launch(
        &mut self,
        who: Worker,
        assignment: uuid::Uuid,
        thread: uuid::Uuid,
        session: Option<uuid::Uuid>,
        code: SetupFailure,
        now: i64,
        provenance: Option<&crate::carrier::LaunchProvenance>,
    ) -> Result<(), Error> {
        use rusqlite::{OptionalExtension, params};
        let tx = self.connection.transaction()?;
        authority::membership(&tx, who, thread)?;
        let subject = format!("setup:{}:{}", who.bot, who.incarnation);
        let digest = crate::messages::receipts::digest("setup-failed", &(thread, session, code))?;
        if crate::messages::receipts::find::<()>(&tx, &subject, assignment, &digest)?.is_some() {
            return Ok(());
        }
        let existing:Option<(String,String)>=tx.query_row("SELECT id,state FROM turns WHERE bot=?1 AND thread=?2 AND worker_incarnation=?3 AND session=?4 ORDER BY generation DESC LIMIT 1",
            params![who.bot.to_string(),thread.to_string(),who.incarnation.to_string(),session.map(|id|id.to_string())],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        if existing.as_ref().is_some_and(|(_, state)| {
            matches!(state.as_str(), "answered" | "stopped" | "needs_you")
        }) {
            return Ok(());
        }
        use crate::messages::turns::floor;
        let room = floor::is_room(&tx, thread)?;
        let mut before_claim = None;
        if room {
            let current = match &existing {
                Some((_, state)) => state == "running",
                None => {
                    before_claim = floor::failed_head(&tx, thread, who.bot, now)?;
                    before_claim.is_some()
                }
            };
            if !current {
                return Err(Error::StaleTurn);
            }
        }
        let turn = if let Some((turn, _)) = existing {
            tx.execute("UPDATE turns SET state='needs_you',details=CAST(json_set(CAST(details AS TEXT),'$.setup_failure',?2) AS BLOB) WHERE id=?1",params![turn,serde_json::to_value(code).map_err(|_|Error::InvalidRequest)?.as_str()])?;
            turn
        } else {
            let turn = uuid::Uuid::new_v4().to_string();
            let details = crate::carrier::turn_details(provenance, Some(code))?;
            let grant = crate::routines::grant(&tx, who.bot, thread)?;
            tx.execute("INSERT INTO turns(id,thread,bot,session,grant,state,generation,worker_incarnation,details,created_at_ms) SELECT ?1,?2,id,?3,?8,'needs_you',(SELECT COALESCE(MAX(generation),0)+1 FROM turns WHERE bot=?4 AND thread=?2),?5,?6,?7 FROM bots WHERE id=?4",params![turn,thread.to_string(),session.map(|id|id.to_string()),who.bot.to_string(),who.incarnation.to_string(),details,now,grant])?;
            turn
        };
        let content = crate::messages::Content {
            body: String::new(),
            attachments: vec![],
            references: vec![
                serde_json::json!({"notice":"session_setup_failed","turn":turn,"reason":code}),
            ],
            in_reply_to: None,
            deadline_ms: None,
            reply_to: crate::messages::ReplyTo::Thread,
        };
        tx.execute("INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms) VALUES (?1,?2,?3,?4,'setup_note',?5,'published',?6)",params![uuid::Uuid::new_v4().to_string(),thread.to_string(),crate::messages::next_sequence(&tx,thread)?,who.bot.to_string(),serde_json::to_vec(&content).map_err(|_|Error::InvalidRequest)?,now])?;
        // A Routine's own run that could not start fails and lets the next
        // firing try, instead of waiting for a person (routines::fail_setup).
        crate::routines::schedule::fail_setup(&tx, thread, &turn, now)?;
        if room {
            floor::finish_failed_member(
                &tx,
                &thread.to_string(),
                &turn,
                before_claim.as_deref(),
                now,
            )?;
        }
        crate::routines::review::invalidate(&tx, who.bot, now)?;
        tx.execute(
            "UPDATE credentials SET revoked=1 WHERE bot=?1 AND thread=?2 AND worker_incarnation=?3",
            params![
                who.bot.to_string(),
                thread.to_string(),
                who.incarnation.to_string()
            ],
        )?;
        crate::messages::receipts::save(&tx, &subject, assignment, &digest, &(), now)?;
        tx.commit()?;
        Ok(())
    }
}
