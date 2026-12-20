// SPDX-License-Identifier: MPL-2.0

//! `recents.db`: the rows, and nothing about what they mean.
//!
//! A disposable cache on this device. It commits with `synchronous = NORMAL`
//! because losing the last entry to a power cut costs nobody anything, and it
//! stores ids only: a title kept here would be a second copy that goes stale.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use koru_api_wire::recents::{RecentItem, RecentKind, RecordRecent};
use koru_sqlite::{Migration, OpenError, Schema};
use koru_store_core::ids::{ProfileId, WorkspaceId};
use rusqlite::{Connection, OptionalExtension as _, params};

pub const DATABASE_FILE: &str = "recents.db";

/// The most rows kept, over every profile on the device.
pub(super) const MAX_ROWS: usize = 200;

const SCHEMA: Schema = Schema {
    database: DATABASE_FILE,
    understood: 1,
    migrations: &[Migration {
        rebuild_tables: false,
        to: 1,
        name: "001_recents_initial.sql",
        sql: include_str!("../../migrations/001_recents_initial.sql"),
        columns: &[],
    }],
};

/// One stored row. `row` names this opening of it: opening the thing again
/// makes a new one, so a prune that raced a reopening removes nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub row: i64,
    pub item: RecentItem,
}

/// What one read of a profile's list answers.
pub(super) struct Page {
    pub rows: Vec<Row>,
    pub cleared_at_ms: Option<i64>,
}

pub struct RecentsStore {
    connection: Mutex<Connection>,
}

impl RecentsStore {
    /// Open `recents.db` inside `directory`, creating both.
    pub fn open(directory: &Path) -> Result<Self, OpenError> {
        let connection = koru_sqlite::open(&SCHEMA, &directory.join(DATABASE_FILE))?;
        Self::over(connection)
    }

    #[cfg(test)]
    pub(super) fn in_memory() -> Self {
        Self::over(koru_sqlite::open_in_memory(&SCHEMA).expect("an in-memory recents.db"))
            .expect("a relaxed in-memory recents.db")
    }

    fn over(connection: Connection) -> Result<Self, OpenError> {
        connection
            .execute_batch("PRAGMA synchronous = NORMAL;")
            .map_err(|error| OpenError::Storage {
                database: DATABASE_FILE,
                operation: "relax the durability of",
                detail: error.to_string(),
            })?;
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    /// Every statement here is whole on its own or inside a transaction, so a
    /// panic that poisoned the lock left no half-written state behind it.
    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Put one opening at the top of the list, and drop what fell off its end.
    pub(super) fn record(&self, opened: &RecordRecent, now_ms: i64) -> rusqlite::Result<()> {
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        // REPLACE deletes the earlier opening through the identity index and
        // inserts a new row, so the row id alone is the order: a clock set
        // back cannot bury what was opened a moment ago.
        transaction.execute(
            "INSERT OR REPLACE INTO recent_items
                 (kind, profile_id, workspace_id, target_id, sub_id, opened_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                opened.kind.token(),
                opened.profile_id.to_storage(),
                opened.workspace_id.map(|id| id.to_storage()),
                opened.target_id,
                opened.sub_id,
                now_ms,
            ],
        )?;
        transaction.execute(
            "DELETE FROM recent_items WHERE id NOT IN
                 (SELECT id FROM recent_items ORDER BY id DESC LIMIT ?1)",
            params![MAX_ROWS as i64],
        )?;
        transaction.commit()
    }

    /// One profile's list, newest first, and its Clear token.
    pub(super) fn read(&self, profile: ProfileId) -> rusqlite::Result<Page> {
        let connection = self.lock();
        let mut statement = connection.prepare_cached(
            "SELECT id, kind, workspace_id, target_id, sub_id, opened_at_ms
             FROM recent_items WHERE profile_id = ?1 ORDER BY id DESC",
        )?;
        let mut rows = Vec::new();
        let mut found = statement.query(params![profile.to_storage()])?;
        while let Some(row) = found.next()? {
            let kind: String = row.get(1)?;
            let workspace: Option<String> = row.get(2)?;
            // A kind outside the nine cannot be stored, and an id that no
            // longer parses names nothing: neither is worth failing a read.
            let (Some(kind), Some(workspace_id)) = (
                RecentKind::parse(&kind),
                workspace.map_or(Some(None), |id| WorkspaceId::parse(&id).map(Some)),
            ) else {
                continue;
            };
            rows.push(Row {
                row: row.get(0)?,
                item: RecentItem {
                    kind,
                    profile_id: profile,
                    workspace_id,
                    target_id: row.get(3)?,
                    sub_id: row.get(4)?,
                    opened_at_ms: row.get(5)?,
                    title: None,
                },
            });
        }
        let cleared_at_ms = connection
            .query_row(
                "SELECT cleared_at_ms FROM profile_state WHERE profile_id = ?1",
                params![profile.to_storage()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(Page {
            rows,
            cleared_at_ms,
        })
    }

    /// Forget one profile's list in every workspace, and answer the new token.
    ///
    /// The token always differs from the last one, even for two clears in one
    /// millisecond or after the clock was set back: a window that compares the
    /// two would otherwise miss the second.
    pub(super) fn clear(&self, profile: ProfileId, now_ms: i64) -> rusqlite::Result<i64> {
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        transaction.execute(
            "DELETE FROM recent_items WHERE profile_id = ?1",
            params![profile.to_storage()],
        )?;
        let token = transaction.query_row(
            "INSERT INTO profile_state (profile_id, cleared_at_ms) VALUES (?1, ?2)
             ON CONFLICT(profile_id) DO UPDATE
                 SET cleared_at_ms = MAX(excluded.cleared_at_ms, cleared_at_ms + 1)
             RETURNING cleared_at_ms",
            params![profile.to_storage(), now_ms],
            |row| row.get(0),
        )?;
        transaction.commit()?;
        Ok(token)
    }

    /// Drop openings whose thing is gone.
    pub(super) fn prune(&self, rows: &[i64]) -> rusqlite::Result<()> {
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        for row in rows {
            transaction.execute("DELETE FROM recent_items WHERE id = ?1", params![row])?;
        }
        transaction.commit()
    }
}
