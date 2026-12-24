// SPDX-License-Identifier: MPL-2.0

use super::*;
use rusqlite::params;

impl DirectoryIndex {
    /// A local update cannot complete the unvisited portions of an interrupted
    /// whole-root scan. Published rows remain available for fresh validation.
    pub fn mark_incomplete(&self, root: DirectoryRootId) -> Result<()> {
        self.conn.execute(
            "UPDATE roots SET incomplete=1 WHERE id=?",
            [root.to_storage()],
        )?;
        Ok(())
    }

    /// Publish verified destination subtrees atomically. Source retirement is
    /// known native-operation evidence; only complete destination traversal can
    /// delete unseen destination rows. Unrelated rows and bodies survive.
    pub fn complete_scoped_scan(
        &self,
        token: &ScanToken,
        retired: &[DirectoryPath],
        scopes: &[(DirectoryPath, bool)],
    ) -> Result<bool> {
        if retired.len() > 128 || scopes.is_empty() || scopes.len() > 128 {
            return Err(IndexError::Invalid("invalid scoped scan size"));
        }
        for path in retired.iter().chain(scopes.iter().map(|(path, _)| path)) {
            paths::encode(path)?;
        }
        let tx = self.conn.unchecked_transaction()?;
        if !storage::current(&tx, token)? {
            return Ok(false);
        }
        let (published, incomplete): (Option<String>, bool) = tx.query_row(
            "SELECT published,incomplete FROM roots WHERE id=?",
            [token.root.to_storage()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        // Validate staged ownership before deleting anything. Keyset pages are
        // bounded and carry addresses only; no filesystem call occurs here.
        for generation in [Some(token.generation.as_str()), published.as_deref()]
            .into_iter()
            .flatten()
        {
            let staged = generation == token.generation;
            let mut after = 0i64;
            loop {
                let rows = {
                    let mut stmt = tx.prepare("SELECT id,path FROM entries WHERE root=? AND generation=? AND id>? ORDER BY id LIMIT 256")?;
                    stmt.query_map(params![token.root.to_storage(), generation, after], |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
                    })?
                    .collect::<std::result::Result<Vec<_>, _>>()?
                };
                if rows.is_empty() {
                    break;
                }
                for (id, raw) in rows {
                    after = id;
                    let path = paths::decode(&raw)?;
                    let covered = scopes
                        .iter()
                        .map(|(prefix, complete)| Ok((path_within(&path, prefix)?, *complete)))
                        .collect::<Result<Vec<_>>>()?;
                    if staged {
                        if !covered.iter().any(|(inside, _)| *inside) {
                            return Err(IndexError::Invalid("staged path outside rename scope"));
                        }
                    } else if retired
                        .iter()
                        .map(|prefix| path_within(&path, prefix))
                        .collect::<Result<Vec<_>>>()?
                        .into_iter()
                        .any(|inside| inside)
                        || covered
                            .iter()
                            .any(|(inside, complete)| *inside && *complete)
                    {
                        tx.execute("DELETE FROM entries WHERE id=?", [id])?;
                    }
                }
            }
        }
        let generation = published.as_deref().unwrap_or(&token.generation);
        if published.is_some() {
            tx.execute("DELETE FROM entries WHERE root=? AND generation=? AND path IN (SELECT path FROM entries WHERE root=? AND generation=?)", params![token.root.to_storage(),generation,token.root.to_storage(),token.generation])?;
            tx.execute(
                "UPDATE entries SET generation=? WHERE root=? AND generation=?",
                params![generation, token.root.to_storage(), token.generation],
            )?;
        }
        tx.execute(
            "UPDATE roots SET published=?,pending=NULL,incomplete=? WHERE id=?",
            params![
                generation,
                incomplete || published.is_none() || scopes.iter().any(|(_, complete)| !complete),
                token.root.to_storage()
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
