// SPDX-License-Identifier: MPL-2.0
//! Directed work. An absent turn record means home-only, for good. The
//! gateway supplies live placement, never the agent or a message reference.
use crate::{Error, membership::ProfileWorkspaces};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod source;

/// The worker remembers the exact pre-launch choice until claim. This is
/// carried only on trusted IPC. Nothing new is kept in the provider journal.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Launch {
    Skip,
    Start {
        task: Option<Task>,
        resume: Option<Uuid>,
    },
}
#[derive(Clone, Copy, Default)]
pub(crate) struct Access<'a> {
    pub proof: Option<&'a ProfileWorkspaces>,
    pub expected: Option<Task>,
}
pub(crate) use source::{Decision, Refusal, candidate, decision};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    Workspace,
    Profile,
}

/// Present on a global Bot's turn, including one limited to its own home.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub workspace: Uuid,
    pub reach: Reach,
}

impl Task {
    pub fn wide(self) -> bool {
        self.reach == Reach::Profile
    }

    /// A caller must also prove that home, request and target are currently
    /// accessible in one profile. This is independent of the page policy.
    pub fn authorize(task: Option<Self>, home: Uuid, target: Uuid) -> Result<(), Error> {
        let allowed = match task {
            None => target == home,
            Some(task) => task.wide() || target == task.workspace,
        };
        if allowed && !home.is_nil() && !target.is_nil() {
            return Ok(());
        }
        tracing::info!(target:"koru_bots::scope", %home, %target, question=2, "workspace refused");
        Err(Error::NotAllowed)
    }

    pub(crate) fn details(bytes: &[u8]) -> Result<Option<Self>, Error> {
        let value: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|_| Error::SchemaTooNew)?;
        if value.get("workspace").is_none() && value.get("reach").is_none() {
            return Ok(None);
        }
        let task: Self = serde_json::from_value(value).map_err(|_| Error::SchemaTooNew)?;
        if task.workspace.is_nil() {
            return Err(Error::SchemaTooNew);
        }
        Ok(Some(task))
    }

    pub(crate) fn stamp(self, bytes: Vec<u8>) -> Result<Vec<u8>, Error> {
        let mut value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| Error::StorageUnavailable)?;
        value["workspace"] = serde_json::json!(self.workspace);
        value["reach"] = serde_json::json!(self.reach);
        serde_json::to_vec(&value).map_err(|_| Error::InvalidRequest)
    }
}

pub(crate) struct Bot {
    pub owner: String,
    pub global: bool,
    home: Option<String>,
}

impl Bot {
    pub fn read(c: &Connection, bot: Uuid) -> Result<Self, Error> {
        c.query_row(
            "SELECT owner,scope='profile',json_extract(CAST(access AS TEXT),'$.workspace')
            FROM bots WHERE id=?1 AND lifecycle='active'",
            [bot.to_string()],
            |row| {
                Ok(Self {
                    owner: row.get(0)?,
                    global: row.get(1)?,
                    home: row.get(2)?,
                })
            },
        )
        .optional()?
        .ok_or(Error::NotAllowed)
    }
    pub fn home(&self) -> Result<Uuid, Error> {
        self.home
            .as_deref()
            .and_then(|id| Uuid::parse_str(id).ok())
            .filter(|id| !id.is_nil())
            .ok_or(Error::NotAllowed)
    }
    pub fn available(
        &self,
        workspace: Uuid,
        proof: Option<&ProfileWorkspaces>,
    ) -> Result<(), Error> {
        let home = self.home()?;
        if let Some(proof) = proof {
            if !proof.homes.contains(&home)
                || !proof.homes.contains(&workspace)
                || proof.profile.is_nil()
            {
                return Err(Error::NotAllowed);
            }
        }
        if home == workspace || (self.global && proof.is_some()) {
            Ok(())
        } else {
            Err(Error::NotAllowed)
        }
    }
}

/// Use the saved limits of this exact turn. A downgrade invalidates a
/// running global task's credential even for its next home call.
pub(crate) fn running(c: &Connection, bot: Uuid, turn: Uuid) -> Result<Option<Task>, Error> {
    let (bytes, global): (Vec<u8>, bool) = c
        .query_row(
            "SELECT t.details,b.scope='profile' FROM turns t JOIN bots b ON b.id=t.bot
        WHERE t.id=?1 AND t.bot=?2 AND b.lifecycle='active'",
            params![turn.to_string(), bot.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or(Error::NotAllowed)?;
    let task = Task::details(&bytes)?;
    if task.is_some() && !global {
        return Err(Error::NotAllowed);
    }
    Ok(task)
}

/// Worker calls and Room handovers start at the caller's recorded
/// workspace. An ordinary recipient always executes at its own home.
pub(crate) fn destination(
    c: &Connection,
    from: Uuid,
    to: Uuid,
    task: Option<Task>,
    proof: Option<&ProfileWorkspaces>,
    room: Option<Uuid>,
) -> Result<Uuid, Error> {
    let a = Bot::read(c, from)?;
    let b = Bot::read(c, to)?;
    if a.owner != b.owner {
        return Err(Error::NotAllowed);
    }
    let home = a.home()?;
    let request = task.map_or(home, |t| t.workspace);
    let target = if b.global { request } else { b.home()? };
    if let Some(room) = room {
        if room != request || room != target {
            return Err(Error::NotAllowed);
        }
    }
    a.available(request, proof)?;
    if target != request && proof.is_none() {
        return Err(Error::NotAllowed);
    }
    if let Err(error) = Task::authorize(task, home, target).and_then(|_| b.available(target, proof))
    {
        tracing::info!(target:"koru_bots::scope",%from,%to,%target, question=3,"ask refused");
        return Err(error);
    }
    Ok(target)
}

/// Keep ordinary encoded content byte for byte. This is also used on
/// publication when one stored answer wakes one or more asking tasks.
pub(crate) fn directed(
    c: &Connection,
    bytes: Vec<u8>,
    workspace: Option<Uuid>,
    recipients: &[Uuid],
) -> Result<Vec<u8>, Error> {
    let mut globals = Vec::new();
    for &bot in recipients {
        let global: bool = c.query_row(
            "SELECT scope='profile' FROM bots WHERE id=?1",
            [bot.to_string()],
            |r| r.get(0),
        )?;
        if global && !globals.contains(&bot) {
            globals.push(bot);
        }
    }
    if globals.is_empty() {
        return Ok(bytes);
    }
    let workspace = workspace.filter(|w| !w.is_nil()).ok_or(Error::NotAllowed)?;
    let mut value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| Error::InvalidRequest)?;
    value["workspace"] = serde_json::json!(workspace);
    value["global_recipients"] = serde_json::json!(globals);
    serde_json::to_vec(&value).map_err(|_| Error::InvalidRequest)
}

/// A question or a side-thread reply resumes the asking turn at its
/// original workspace. Keep the answer itself single-copy. A downgrade
/// can make resuming there impossible. Return that workspace for refusal.
pub(crate) fn continuation(
    c: &Connection,
    message: Uuid,
    bot: Uuid,
    details: &[u8],
) -> Result<Option<Uuid>, Error> {
    let row = Bot::read(c, bot)?;
    let task = Task::details(details)?;
    if !row.global {
        return match task {
            None => Ok(None),
            Some(task) => Ok((task.workspace != row.home()?).then_some(task.workspace)),
        };
    }
    let workspace = task.map_or(row.home()?, |task| task.workspace);
    let bytes: Vec<u8> = c.query_row(
        "SELECT payload FROM messages WHERE id=?1",
        [message.to_string()],
        |r| r.get(0),
    )?;
    let mut value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| Error::StorageUnavailable)?;
    if let Some(ids) = value["global_recipients"].as_array_mut() {
        if !ids.contains(&serde_json::json!(bot)) {
            ids.push(serde_json::json!(bot));
        }
        if value["workspace"] != serde_json::json!(workspace) {
            return Err(Error::InvalidRequest);
        }
    } else {
        value["workspace"] = serde_json::json!(workspace);
        value["global_recipients"] = serde_json::json!([bot]);
    }
    c.execute(
        "UPDATE messages SET payload=?2 WHERE id=?1",
        params![
            message.to_string(),
            serde_json::to_vec(&value).map_err(|_| Error::StorageUnavailable)?
        ],
    )?;
    Ok(None)
}

/// A single side-thread reply must not resume distinct original limits.
/// This matters when an ordinary Bot receives asks from wide tasks.
pub(crate) fn origin(c: &Connection, message: &str) -> Result<Option<Task>, Error> {
    let bytes:Option<Vec<u8>>=c.query_row(
        "SELECT t.details FROM bot_dispatches d JOIN turns t ON t.id=d.origin_turn WHERE d.message=?1",
        [message],|r|r.get(0)
    ).optional()?;
    Ok(bytes.as_deref().map(Task::details).transpose()?.flatten())
}
