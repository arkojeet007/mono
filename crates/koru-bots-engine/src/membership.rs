// SPDX-License-Identifier: MPL-2.0

//! Where a Bot may act. Callers still check owner, lifecycle, participants
//! and the request's authority. Home projections also serve retained data.

use crate::Error;
use rusqlite::Connection;
use uuid::Uuid;

/// Internal IPC only. The public person command has no field for membership.
/// The gateway takes a new snapshot for every request, including continuations.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileWorkspaces {
    pub workspace: Uuid,
    pub profile: Uuid,
    pub homes: Vec<Uuid>,
}

impl ProfileWorkspaces {
    pub fn selection(&self, owner: &str) -> Result<Uuid, Error> {
        if self.workspace.is_nil()
            || self.profile.is_nil()
            || !self.homes.contains(&self.workspace)
            || self.homes.iter().any(Uuid::is_nil)
        {
            return Err(Error::NotAllowed);
        }
        let bytes = serde_json::to_vec(&(owner, self)).map_err(|_| Error::InvalidRequest)?;
        Uuid::from_slice(&blake3::hash(&bytes).as_bytes()[..16]).map_err(|_| Error::InvalidRequest)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ReadAccess<'a> {
    pub boot: Uuid,
    pub profile: Option<&'a ProfileWorkspaces>,
}

impl From<Uuid> for ReadAccess<'_> {
    fn from(boot: Uuid) -> Self {
        Self {
            boot,
            profile: None,
        }
    }
}

impl ReadAccess<'_> {
    /// Bound as a single SQL argument so all uses of the shared visibility
    /// CTE keep their bind slots. The first element names the request, the
    /// second holds only homes the gateway proved for an opted-in read.
    pub fn bind(self, workspace: Uuid) -> Result<String, Error> {
        let homes = if let Some(profile) = self.profile {
            if profile.workspace != workspace || !profile.homes.contains(&workspace) {
                return Err(Error::NotAllowed);
            }
            profile.homes.as_slice()
        } else {
            &[]
        };
        serde_json::to_string(&(workspace, homes)).map_err(|_| Error::InvalidRequest)
    }
}

#[cfg(test)]
pub(crate) fn local_workspace(workspace: Uuid) -> String {
    ReadAccess::from(Uuid::nil()).bind(workspace).unwrap()
}

/// SQL fragments are constants. Only column names and bind slots appear in
/// the call sites, never values supplied by a person or a worker.
macro_rules! bot_workspace {
    (home $access:literal) => {
        concat!("json_extract(CAST(", $access, " AS TEXT),'$.workspace')")
    };
    // A retained Room can outlive every Bot that took part in it.
    (home_or_room) => {
        concat!("COALESCE(", bot_workspace!(home "b.access"), ",rf.workspace_id)")
    };
    (available $access:literal, $workspace:literal) => {
        bot_workspace!(@matches bot_workspace!(home $access), $workspace)
    };
    (available_or_room $workspace:literal) => {
        bot_workspace!(@matches bot_workspace!(home_or_room), $workspace)
    };
    // Only person listings use the profile proof bound in ?2. Worker
    // selectors, metrics and admission checks keep their home-only binds.
    (listed $access:literal, $scope:literal) => {
        bot_workspace!(@listed bot_workspace!(home $access), $scope)
    };
    (listed_or_room) => {
        bot_workspace!(@listed bot_workspace!(home_or_room), "b.scope")
    };
    (@listed $home:expr, $scope:literal) => {
        concat!("(", bot_workspace!(@matches $home, "json_extract(?2,'$[0]')"),
            " OR (", $scope, "='profile' AND ", $home,
            " IN (SELECT value FROM json_each(?2,'$[1]'))))")
    };
    // A global participant by itself cannot expose a draft or an
    // assignment whose source has left this profile.
    (assignment $thread:literal) => {
        concat!("NOT EXISTS(SELECT 1 FROM thread_assignments a WHERE a.thread=", $thread, "
            AND (a.draft=1 OR (json_array_length(?2,'$[1]')>0 AND (a.owner<>?1
                OR a.workspace_id NOT IN (SELECT value FROM json_each(?2,'$[1]'))))))")
    };
    (peers) => {
        bot_workspace!(@matches bot_workspace!(home "a.access"), bot_workspace!(home "b.access"))
    };
    (@matches $home:expr, $workspace:expr) => {
        concat!($home, "=", $workspace)
    };
}
pub(crate) use bot_workspace;

/// The optional list_bots selector confirms the calling Bot's home. Compare
/// parsed UUIDs here to keep accepting equivalent spellings of that UUID.
pub(crate) fn authorize_selector(c: &Connection, bot: Uuid, requested: Uuid) -> Result<(), Error> {
    let home: Option<String> = c
        .query_row(
            concat!(
                "SELECT ",
                bot_workspace!(home "access"),
                " FROM bots WHERE id=?1 AND lifecycle='active'"
            ),
            [bot.to_string()],
            |r| r.get(0),
        )
        .ok()
        .flatten();
    if home.as_deref().and_then(|s| Uuid::parse_str(s).ok()) != Some(requested) {
        return Err(Error::NotAllowed);
    }
    Ok(())
}
