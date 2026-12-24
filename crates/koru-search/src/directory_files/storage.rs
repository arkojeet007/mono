// SPDX-License-Identifier: MPL-2.0

use super::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const APPLICATION_ID: i64 = 0x4b444952; // KDIR, independent of native search.db.
const SCHEMA: &str = "
CREATE TABLE roots (
 id TEXT PRIMARY KEY, workspace TEXT NOT NULL, identity TEXT NOT NULL,
 label TEXT NOT NULL, available INTEGER NOT NULL, published TEXT, pending TEXT,
 incomplete INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX roots_workspace ON roots(workspace);
CREATE TABLE entries (
 id INTEGER PRIMARY KEY, root TEXT NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
 generation TEXT NOT NULL, path BLOB NOT NULL, name TEXT NOT NULL,
 relative_label TEXT NOT NULL, kind INTEGER NOT NULL, stamp TEXT NOT NULL,
 UNIQUE(root,generation,path)
);
CREATE TABLE fragments (
 id INTEGER PRIMARY KEY, entry INTEGER NOT NULL REFERENCES entries(id) ON DELETE CASCADE,
 field INTEGER NOT NULL, original TEXT NOT NULL, normalized TEXT NOT NULL,
 UNIQUE(entry,field)
);
CREATE VIRTUAL TABLE directory_fts USING fts5(normalized, content='fragments', content_rowid='id', tokenize='unicode61 remove_diacritics 0');
CREATE TRIGGER fragment_insert AFTER INSERT ON fragments BEGIN
 INSERT INTO directory_fts(rowid,normalized) VALUES(new.id,new.normalized); END;
CREATE TRIGGER fragment_delete AFTER DELETE ON fragments BEGIN
 INSERT INTO directory_fts(directory_fts,rowid,normalized) VALUES('delete',old.id,old.normalized); END;
CREATE TRIGGER fragment_update AFTER UPDATE ON fragments BEGIN
 INSERT INTO directory_fts(directory_fts,rowid,normalized) VALUES('delete',old.id,old.normalized);
 INSERT INTO directory_fts(rowid,normalized) VALUES(new.id,new.normalized); END;
";

pub struct DirectoryIndex {
    pub(super) conn: Connection,
    path: Option<PathBuf>,
}

impl DirectoryIndex {
    /// `path` names directory-search.db, not an authoritative Store database.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        Self::over(Connection::open(path)?, Some(path.to_owned()))
    }

    pub fn in_memory() -> Result<Self> {
        Self::over(Connection::open_in_memory()?, None)
    }

    /// Independent reader/writer connections; the writer's transaction publishes
    /// an entire generation to readers at once. No reader observes staged rows.
    pub fn pair(path: &Path) -> Result<(Self, Self)> {
        Ok((Self::open(path)?, Self::open(path)?))
    }

    pub fn pair_in_memory(name: &koru_sqlite::MemoryName) -> Result<(Self, Self)> {
        Ok((
            Self::over(koru_sqlite::open_memory(name)?, None)?,
            Self::over(koru_sqlite::open_memory(name)?, None)?,
        ))
    }

    pub(super) fn over(conn: Connection, path: Option<PathBuf>) -> Result<Self> {
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let app: i64 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let tables: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'",
            [],
            |r| r.get(0),
        )?;
        // Refuse foreign/newer files before changing even their journal mode.
        if version != 0 && version != SCHEMA_VERSION {
            return Err(IndexError::IncompatibleSchema { found: version });
        }
        if (version == 0 && (tables != 0 || app != 0)) || (version != 0 && app != APPLICATION_ID) {
            return Err(IndexError::ForeignDatabase);
        }
        conn.busy_timeout(Duration::from_secs(2))?;
        // In-memory tests and large query sorts must never spill to temp files.
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        // koru_sqlite's shared-memory helper normally permits dirty reads. This
        // index promises completed-generation visibility, so preserve isolation
        // even in the pure-test composition (it does not pretend to emulate WAL).
        conn.pragma_update(None, "read_uncommitted", false)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        if version == 0 {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        Ok(Self { conn, path })
    }

    /// Labels change cheaply. Rebinding an id to another workspace/native object
    /// invalidates its old rows and tokens before the new binding can be queried.
    pub fn update_root(&self, root: &RootSpec) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        update_root(&tx, root)?;
        tx.commit()?;
        Ok(())
    }

    /// The supplied list is authoritative; absence is proof of removal only here,
    /// never in an interrupted filesystem scan. Unavailable bindings stay listed.
    pub fn reconcile_roots(&self, roots: &[RootSpec]) -> Result<()> {
        let unique: std::collections::HashSet<_> = roots.iter().map(|r| r.root).collect();
        if unique.len() != roots.len() {
            return Err(IndexError::Invalid("duplicate root binding"));
        }
        let tx = self.conn.unchecked_transaction()?;
        let ids = {
            let mut q = tx.prepare("SELECT id FROM roots")?;
            q.query_map([], |r| r.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        for id in ids {
            if !roots.iter().any(|r| r.root.to_storage() == id) {
                tx.execute("DELETE FROM roots WHERE id=?", [id])?;
            }
        }
        for root in roots {
            update_root(&tx, root)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn begin_scan(&self, root: &RootSpec) -> Result<ScanToken> {
        let token = ScanToken {
            root: root.root,
            generation: uuid::Uuid::new_v4().to_string(),
        };
        let tx = self.conn.unchecked_transaction()?;
        update_root(&tx, root)?;
        discard_staging(&tx, root.root)?;
        tx.execute(
            "UPDATE roots SET available=1,pending=? WHERE id=?",
            params![token.generation, root.root.to_storage()],
        )?;
        tx.commit()?;
        Ok(token)
    }

    pub fn stage(&self, token: &ScanToken, entries: &[Entry]) -> Result<bool> {
        validate_batch(entries)?;
        let tx = self.conn.unchecked_transaction()?;
        if !current(&tx, token)? {
            return Ok(false);
        }
        for entry in entries {
            put_entry(&tx, token.root, &token.generation, entry)?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn token_is_current(&self, token: &ScanToken) -> Result<bool> {
        current(&self.conn, token)
    }

    /// Bounded address-only pages for a final inclusion recheck. None means the
    /// scan was superseded. Do not hold the caller's index lock during native I/O.
    pub fn staged_paths(
        &self,
        token: &ScanToken,
        offset: usize,
        limit: usize,
    ) -> Result<Option<Vec<DirectoryPath>>> {
        Ok(self
            .staged_observations(token, offset, limit)?
            .map(|rows| rows.into_iter().map(|(path, _)| path).collect()))
    }

    /// Bounded path/revision pages for final native inclusion and metadata
    /// validation. No file body is read or copied. A stale token returns None.
    pub fn staged_observations(
        &self,
        token: &ScanToken,
        offset: usize,
        limit: usize,
    ) -> Result<Option<Vec<(DirectoryPath, String)>>> {
        let tx = self.conn.unchecked_transaction()?;
        if !current(&tx, token)? {
            return Ok(None);
        }
        let mut stmt = tx.prepare(
            "SELECT path,stamp FROM entries WHERE root=? AND generation=? ORDER BY path LIMIT ? OFFSET ?",
        )?;
        let rows = stmt.query_map(
            params![
                token.root.to_storage(),
                token.generation,
                limit.min(MAX_BATCH_ENTRIES),
                offset
            ],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?)),
        )?;
        let mut result = Vec::new();
        for row in rows {
            let (path, stamp) = row?;
            result.push((super::paths::decode(&path)?, stamp));
        }
        Ok(Some(result))
    }

    /// The only scan operation allowed to delete unseen entries. Caller must
    /// have completed traversal and revalidated the authoritative binding.
    pub fn complete_scan(&self, token: &ScanToken) -> Result<bool> {
        let tx = self.conn.unchecked_transaction()?;
        if !current(&tx, token)? {
            return Ok(false);
        }
        tx.execute(
            "UPDATE roots SET published=pending,pending=NULL,incomplete=0 WHERE id=?",
            [token.root.to_storage()],
        )?;
        tx.execute(
            "DELETE FROM entries WHERE root=? AND generation<>?",
            params![token.root.to_storage(), token.generation],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn cancel_scan(&self, token: &ScanToken) -> Result<bool> {
        let tx = self.conn.unchecked_transaction()?;
        if !current(&tx, token)? {
            return Ok(false);
        }
        discard_staging(&tx, token.root)?;
        tx.commit()?;
        Ok(true)
    }

    /// Publish verified siblings when a child could not be inspected. This is
    /// explicitly not deletion evidence: retain every unseen published path.
    /// Query callers must still validate retained rows against native policy.
    pub fn complete_partial_scan(&self, token: &ScanToken) -> Result<bool> {
        let tx = self.conn.unchecked_transaction()?;
        if !current(&tx, token)? {
            return Ok(false);
        }
        let published: Option<String> = tx.query_row(
            "SELECT published FROM roots WHERE id=?",
            [token.root.to_storage()],
            |r| r.get(0),
        )?;
        if let Some(published) = published {
            tx.execute("DELETE FROM entries WHERE root=? AND generation=? AND path IN (SELECT path FROM entries WHERE root=? AND generation=?)", params![token.root.to_storage(),published,token.root.to_storage(),token.generation])?;
            tx.execute(
                "UPDATE entries SET generation=? WHERE root=? AND generation=?",
                params![published, token.root.to_storage(), token.generation],
            )?;
            tx.execute(
                "UPDATE roots SET pending=NULL,incomplete=1 WHERE id=?",
                [token.root.to_storage()],
            )?;
        } else {
            tx.execute(
                "UPDATE roots SET published=pending,pending=NULL,incomplete=1 WHERE id=?",
                [token.root.to_storage()],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Hides retained rows immediately without inventing deletion evidence.
    pub fn set_unavailable(&self, root: DirectoryRootId) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        discard_staging(&tx, root)?;
        tx.execute(
            "UPDATE roots SET available=0 WHERE id=?",
            [root.to_storage()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Authoritative policy/root removal, also invalidating all queued work.
    pub fn invalidate_root(&self, root: DirectoryRootId) -> Result<()> {
        self.conn
            .execute("DELETE FROM roots WHERE id=?", [root.to_storage()])?;
        Ok(())
    }

    /// A verified native change invalidates an older full scan before updating
    /// the published rows, so its completion cannot resurrect removed content.
    pub fn upsert_entries(&self, root: &RootSpec, entries: &[Entry]) -> Result<()> {
        validate_batch(entries)?;
        let tx = self.conn.unchecked_transaction()?;
        update_root(&tx, root)?;
        discard_staging(&tx, root.root)?;
        let generation: Option<String> = tx.query_row(
            "SELECT published FROM roots WHERE id=?",
            [root.root.to_storage()],
            |r| r.get(0),
        )?;
        let generation = generation.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        tx.execute(
            "UPDATE roots SET published=?,available=1 WHERE id=?",
            params![generation, root.root.to_storage()],
        )?;
        for entry in entries {
            put_entry(&tx, root.root, &generation, entry)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Exact relative paths only. Recursive removals must name the observed
    /// descendants or invalidate the root; display-label prefixes are unsafe.
    pub fn remove_entries(&self, root: DirectoryRootId, paths: &[DirectoryPath]) -> Result<()> {
        if paths.len() > MAX_BATCH_ENTRIES {
            return Err(IndexError::Invalid("entry batch too large"));
        }
        let paths = paths
            .iter()
            .map(super::paths::encode)
            .collect::<Result<Vec<_>>>()?;
        let tx = self.conn.unchecked_transaction()?;
        discard_staging(&tx, root)?;
        for path in paths {
            tx.execute(
                "DELETE FROM entries WHERE root=? AND path=?",
                params![root.to_storage(), path],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn stats(&self) -> Result<Stats> {
        let (roots,published_entries,staged_entries,body_bytes) = self.conn.query_row("SELECT
          (SELECT count(*) FROM roots),
          (SELECT count(*) FROM entries e JOIN roots r ON r.id=e.root WHERE e.generation=r.published),
          (SELECT count(*) FROM entries e JOIN roots r ON r.id=e.root WHERE e.generation=r.pending),
          (SELECT coalesce(sum(length(cast(original AS BLOB))),0) FROM fragments WHERE field=2)",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
        let pages: u64 = self
            .conn
            .pragma_query_value(None, "page_count", |r| r.get(0))?;
        let size: u64 = self
            .conn
            .pragma_query_value(None, "page_size", |r| r.get(0))?;
        Ok(Stats {
            roots,
            published_entries,
            staged_entries,
            body_bytes,
            sqlite_bytes: pages.saturating_mul(size),
        })
    }

    /// Explicit physical diagnostics, off the UI thread. In-memory indexes
    /// perform no filesystem calls. Missing sidecars are normal; other errors
    /// remain visible rather than being reported as zero bytes.
    pub fn disk_stats(&self) -> Result<DiskStats> {
        let Some(path) = &self.path else {
            return Ok(DiskStats::default());
        };
        fn bytes(path: &Path) -> std::io::Result<u64> {
            match std::fs::metadata(path) {
                Ok(m) => Ok(m.len()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
                Err(e) => Err(e),
            }
        }
        let sidecar = |suffix: &str| {
            let mut p = path.as_os_str().to_os_string();
            p.push(suffix);
            PathBuf::from(p)
        };
        Ok(DiskStats {
            database: Some(path.clone()),
            database_bytes: bytes(path)?,
            wal_bytes: bytes(&sidecar("-wal"))?,
            shared_memory_bytes: bytes(&sidecar("-shm"))?,
        })
    }
}

fn update_root(conn: &Connection, root: &RootSpec) -> Result<()> {
    if root.identity.is_empty() || root.identity.len() > 32768 || root.label.len() > 32768 {
        return Err(IndexError::Invalid("invalid root metadata"));
    }
    conn.execute(
        "DELETE FROM roots WHERE id=? AND (workspace<>? OR identity<>?)",
        params![
            root.root.to_storage(),
            root.workspace.to_storage(),
            root.identity
        ],
    )?;
    conn.execute("INSERT INTO roots(id,workspace,identity,label,available) VALUES(?,?,?,?,1) ON CONFLICT(id) DO UPDATE SET label=excluded.label",params![root.root.to_storage(),root.workspace.to_storage(),root.identity,root.label])?;
    Ok(())
}
pub(super) fn current(conn: &Connection, token: &ScanToken) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM roots WHERE id=? AND pending=? AND available=1",
            params![token.root.to_storage(), token.generation],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}
fn discard_staging(conn: &Connection, root: DirectoryRootId) -> Result<()> {
    conn.execute(
        "DELETE FROM entries WHERE root=? AND generation=(SELECT pending FROM roots WHERE id=?)",
        params![root.to_storage(), root.to_storage()],
    )?;
    conn.execute(
        "UPDATE roots SET pending=NULL WHERE id=?",
        [root.to_storage()],
    )?;
    Ok(())
}
fn validate_batch(entries: &[Entry]) -> Result<()> {
    if entries.len() > MAX_BATCH_ENTRIES {
        return Err(IndexError::Invalid("entry batch too large"));
    }
    let body_bytes = entries
        .iter()
        .filter_map(|e| e.body.as_ref())
        .try_fold(0usize, |sum, b| sum.checked_add(b.len()));
    if body_bytes.is_none_or(|bytes| bytes > MAX_BATCH_BODY_BYTES) {
        return Err(IndexError::Invalid("entry batch body budget exceeded"));
    }
    for e in entries {
        super::paths::encode(&e.path)?;
        if e.name.len() > 32768 || e.relative_label.len() > 131072 || e.stamp.len() > 32768 {
            return Err(IndexError::Invalid("entry metadata too large"));
        }
    }
    Ok(())
}
fn put_entry(
    conn: &Connection,
    root: DirectoryRootId,
    generation: &str,
    entry: &Entry,
) -> Result<()> {
    let path = super::paths::encode(&entry.path)?;
    conn.execute(
        "DELETE FROM entries WHERE root=? AND generation=? AND path=?",
        params![root.to_storage(), generation, path],
    )?;
    let kind = match entry.kind {
        EntryKind::File => 0,
        EntryKind::Folder => 1,
        EntryKind::Link => 2,
    };
    conn.execute("INSERT INTO entries(root,generation,path,name,relative_label,kind,stamp) VALUES(?,?,?,?,?,?,?)",params![root.to_storage(),generation,path,entry.name,entry.relative_label,kind,entry.stamp])?;
    let id = conn.last_insert_rowid();
    let body = entry.body.as_deref().filter(|b| {
        entry.kind == EntryKind::File && b.len() <= MAX_BODY_BYTES && !b.contains('\0')
    });
    for (field, text) in [
        (0, Some(entry.name.as_str())),
        (1, Some(entry.relative_label.as_str())),
        (2, body),
    ] {
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            conn.execute(
                "INSERT INTO fragments(entry,field,original,normalized) VALUES(?,?,?,?)",
                params![id, field, text, crate::normalize::normalize(text).text],
            )?;
        }
    }
    Ok(())
}
