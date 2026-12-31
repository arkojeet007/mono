// SPDX-License-Identifier: MPL-2.0

use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use koru_sqlite::{Migration, Schema};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::Error;

pub(crate) mod compatibility;

pub const DATABASE_NAME: &str = "engine.db";
pub(crate) const SCHEMA: Schema = Schema {
    database: DATABASE_NAME,
    understood: 10,
    migrations: &[
        Migration {
            rebuild_tables: false,
            to: 1,
            name: "001_engine.sql",
            sql: include_str!("../migrations/001_engine.sql"),
            columns: &[],
        },
        Migration {
            rebuild_tables: false,
            to: 2,
            name: "002_routines.sql",
            sql: include_str!("../migrations/002_routines.sql"),
            columns: &[],
        },
        Migration {
            rebuild_tables: false,
            to: 3,
            name: "003_routine_review.sql",
            sql: include_str!("../migrations/003_routine_review.sql"),
            columns: &[],
        },
        Migration {
            rebuild_tables: false,
            to: 4,
            name: "004_routine_deletion.sql",
            sql: include_str!("../migrations/004_routine_deletion.sql"),
            columns: &[("routines", "deleted_at_ms", "INTEGER")],
        },
        Migration {
            rebuild_tables: false,
            to: 5,
            name: "005_seen_lists.sql",
            sql: include_str!("../migrations/005_seen_lists.sql"),
            columns: &[],
        },
        Migration {
            rebuild_tables: false,
            to: 6,
            name: "006_bot_messages.sql",
            sql: include_str!("../migrations/006_bot_messages.sql"),
            columns: &[(
                "chain_bots",
                "messages",
                "INTEGER NOT NULL DEFAULT 0 CHECK(messages >= 0)",
            )],
        },
        Migration {
            rebuild_tables: false,
            to: 7,
            name: "007_bot_assignments.sql",
            sql: include_str!("../migrations/007_bot_assignments.sql"),
            columns: &[],
        },
        Migration {
            rebuild_tables: true,
            to: 8,
            name: "008_room_floor.sql",
            sql: include_str!("../migrations/008_room_floor.sql"),
            columns: &[],
        },
        Migration {
            rebuild_tables: false,
            to: 9,
            name: "009_bot_metrics.sql",
            sql: include_str!("../migrations/009_bot_metrics.sql"),
            columns: &[],
        },
        Migration {
            rebuild_tables: false,
            to: 10,
            name: "010_routine_importance.sql",
            sql: include_str!("../migrations/010_routine_importance.sql"),
            columns: &[
                (
                    "routines",
                    "importance",
                    "TEXT NOT NULL DEFAULT 'normal' CHECK(importance IN ('high','normal','low'))",
                ),
                ("questions", "answered_at_ms", "INTEGER"),
                (
                    "bots",
                    "scope",
                    "TEXT NOT NULL DEFAULT 'workspace' CHECK(scope IN ('workspace','profile'))",
                ),
            ],
        },
    ],
};

/// Owned by the engine actor. No connection is shared with a Bot worker.
pub struct Database {
    pub(crate) connection: Connection,
    pub(crate) root: Option<PathBuf>,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(crate) cloud_inbox: crate::cloud_inbox::Inbox,
    assign_summary_rev: Arc<AtomicU64>,
    metrics_dirty: Arc<std::sync::atomic::AtomicU8>,
}

impl Database {
    pub fn open(root: &Path) -> Result<Self, Error> {
        let mut db = Self::from_connection(koru_sqlite::open_with_preflight(
            &SCHEMA,
            &root.join("bots").join(DATABASE_NAME),
            compatibility::preflight,
        )?)?;
        db.root = Some(root.to_path_buf());
        Ok(db)
    }

    /// Same schema and durability configuration, with no filesystem effects.
    pub fn in_memory() -> Result<Self, Error> {
        Self::from_connection(koru_sqlite::open_in_memory(&SCHEMA)?)
    }

    /// Only the engine actor touches this connection. Group the affected rows
    /// of one transaction into a single invalidation. Queue maintenance,
    /// worker heartbeats and ordinary reads leave the revision untouched.
    pub(crate) fn from_connection(mut connection: Connection) -> Result<Self, Error> {
        let assign_summary_rev = Arc::new(AtomicU64::new(0));
        let revision = assign_summary_rev.clone();
        let changed = Arc::new(AtomicBool::new(false));
        let dirty = changed.clone();
        // Update hooks run before commit. The actor consumes only committed
        // flags between commands, after SQLite has returned to the caller.
        let staged = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let updates = staged.clone();
        let metrics_dirty = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let committed = metrics_dirty.clone();
        connection.update_hook(Some(move |_, _: &str, table: &str, _| {
            let bits = match table {
                "turns"
                | "threads"
                | "thread_assignments"
                | "bots"
                | "room_floor"
                | "routines"
                | "routine_occurrences"
                | "operations"
                | "outputs"
                | "tool_calls"
                | "questions"
                | "deliveries"
                | "delivery_obligations"
                | "obligations"
                | "participants"
                | "messages"
                | "metrics_retained_turns"
                | "metrics_retained_turn_tools"
                | "metrics_retained_routine_runs" => 3,
                "inbox" | "team" | "workers" => 2,
                _ => 0,
            };
            if bits != 0 {
                updates.fetch_or(bits, Ordering::Relaxed);
            }
            if matches!(
                table,
                "thread_assignments"
                    | "room_floor"
                    | "thread_artifacts"
                    | "threads"
                    | "participants"
                    | "bots"
                    | "inbox"
                    | "obligations"
                    | "messages"
                    | "routines"
                    | "turns"
                    | "routine_occurrences"
                    | "questions"
                    | "outputs"
                    | "delivery_obligations"
            ) {
                dirty.store(true, Ordering::Relaxed);
            }
        }))?;
        let pending = changed.clone();
        let committing = staged.clone();
        connection.commit_hook(Some(move || {
            committed.fetch_or(committing.swap(0, Ordering::Relaxed), Ordering::Release);
            if pending.swap(false, Ordering::Relaxed) {
                revision.fetch_add(1, Ordering::Relaxed);
            }
            false
        }))?;
        connection.rollback_hook(Some(move || {
            changed.store(false, Ordering::Relaxed);
            staged.store(0, Ordering::Relaxed);
        }))?;
        Ok(Self {
            connection,
            root: None,
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            cloud_inbox: Default::default(),
            assign_summary_rev,
            metrics_dirty,
        })
    }

    pub(crate) fn take_metrics_changes(&self) -> (bool, bool) {
        let bits = self.metrics_dirty.swap(0, Ordering::AcqRel);
        (bits & 1 != 0, bits & 2 != 0)
    }

    pub fn assign_summary_rev(&self) -> u64 {
        self.assign_summary_rev.load(Ordering::Relaxed)
    }

    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(crate) fn invalidate_inbox(&self) {
        self.assign_summary_rev.fetch_add(1, Ordering::Relaxed);
    }

    pub fn status(&self) -> Result<Status, Error> {
        status(&self.connection)
    }
}

/// Counts and timestamps only. Names, credentials and conversation content
/// have no representation in a diagnostic response.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub awake_bots: u64,
    pub running_turns: u64,
    pub queued_turns: u64,
    pub inbox_depth: u64,
    pub workers: Vec<WorkerStatus>,
    /// The next scheduled occurrence; None when every Routine is off.
    pub next_routine_at_ms: Option<i64>,
    #[serde(default)]
    pub active_assignments: u64,
    #[serde(default)]
    pub draft_assignments: u64,
    #[serde(default)]
    pub pending_origin_links: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerStatus {
    pub bot: String,
    pub incarnation: String,
    pub started_at_ms: i64,
    pub last_heard_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub schema_version: i64,
    pub supported_version: i64,
    /// A newer or otherwise unreadable schema still reports its version.
    pub status: Option<Status>,
    pub status_error: Option<Error>,
}

/// Opens read-only, never creates a directory, migrates or contacts a worker.
/// The diagnostic remains useful when the worker refuses a newer schema.
pub fn inspect(root: &Path) -> Result<Diagnostic, Error> {
    let connection = Connection::open_with_flags(
        root.join("bots").join(DATABASE_NAME),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(std::time::Duration::from_secs(2))?;
    diagnose(&connection)
}

fn diagnose(connection: &Connection) -> Result<Diagnostic, Error> {
    let version = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let result = if version > SCHEMA.understood {
        Err(Error::SchemaTooNew)
    } else {
        compatibility::preflight(connection)
            .map_err(Error::from)
            .and_then(|()| status(connection))
    };
    Ok(Diagnostic {
        schema_version: version,
        supported_version: SCHEMA.understood,
        status: result.as_ref().ok().cloned(),
        status_error: result.err(),
    })
}

fn status(connection: &Connection) -> Result<Status, Error> {
    // One SQLite read transaction gives counts and worker rows one snapshot.
    let transaction = connection.unchecked_transaction()?;
    let count = |sql| transaction.query_row(sql, [], |row| row.get::<_, u64>(0));
    let awake_bots = count("SELECT count(*) FROM workers")?;
    let running_turns = count("SELECT count(*) FROM turns WHERE state = 'running'")?;
    let queued_turns = count("SELECT count(*) FROM turns WHERE state = 'queued'")?;
    let inbox_depth = count("SELECT count(*) FROM inbox")?;
    let workers = transaction
        .prepare("SELECT bot, incarnation, started_at_ms, last_heard_at_ms FROM workers ORDER BY bot LIMIT 1024")?
        .query_map([], |row| {
            Ok(WorkerStatus {
                bot: row.get(0)?,
                incarnation: row.get(1)?,
                started_at_ms: row.get(2)?,
                last_heard_at_ms: row.get(3)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let next_routine_at_ms = transaction.query_row(
        "SELECT MIN(next_due_ms) FROM routines WHERE enabled=1",
        [],
        |r| r.get(0),
    )?;
    // The read-only diagnostic may inspect a database from before assignments.
    let (active_assignments, draft_assignments, pending_origin_links) = if count(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name='thread_assignments'",
    )? > 0
    {
        transaction.query_row(
            "SELECT count(*) FILTER (WHERE a.draft=0 AND t.lifecycle='active'),
                        count(*) FILTER (WHERE a.draft=1),
                        count(*) FILTER (WHERE a.draft=0 AND a.link_state='pending')
                 FROM thread_assignments a JOIN threads t ON t.id=a.thread",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?
    } else {
        (0, 0, 0)
    };
    transaction.commit()?;
    Ok(Status {
        awake_bots,
        running_turns,
        queued_turns,
        inbox_depth,
        workers,
        next_routine_at_ms,
        active_assignments,
        draft_assignments,
        pending_origin_links,
    })
}

#[cfg(test)]
mod tests;
