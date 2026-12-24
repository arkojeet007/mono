// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::normalize::{EvidenceTerm, matching_evidence_spans, normalize, query_terms, snippet};
use rusqlite::params;

impl DirectoryIndex {
    /// Prefix AND matching within a name, relative path or text body. Native
    /// document results/history never enter this query. A gateway must still
    /// revalidate inclusion and availability before presenting each typed hit.
    pub fn query(&self, workspace: WorkspaceId, text: &str, limit: usize) -> Result<Page> {
        self.query_page(workspace, text, 0, limit)
    }

    pub fn query_page(
        &self,
        workspace: WorkspaceId,
        text: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Page> {
        if offset > 10_000 {
            return Err(IndexError::Invalid("query offset too large"));
        }
        if text.len() > MAX_QUERY_BYTES {
            return Err(IndexError::Invalid("query too long"));
        }
        let terms = query_terms(&normalize(text).text);
        if terms.len() > MAX_QUERY_TERMS {
            return Err(IndexError::Invalid("too many query terms"));
        }
        let mut page = Page {
            roots: self.progress(workspace)?,
            ..Page::default()
        };
        if terms.is_empty() || limit == 0 {
            return Ok(page);
        }
        // Terms are alphanumeric, but quote them anyway: user text is never an
        // FTS operator, column selector, SQL parameter name or syntax fragment.
        let expression = terms
            .iter()
            .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" AND ");
        let limit = limit.min(MAX_RESULTS);
        let mut stmt=self.conn.prepare("WITH matches AS (
          SELECT e.id,min(f.field) AS field
          FROM directory_fts JOIN fragments f ON f.id=directory_fts.rowid
          JOIN entries e ON e.id=f.entry JOIN roots r ON r.id=e.root
          WHERE directory_fts MATCH ? AND r.workspace=? AND r.available=1 AND e.generation=r.published
          GROUP BY e.id
        ) SELECT r.id,r.label,e.path,e.name,e.relative_label,e.kind,e.stamp,m.field,f.original
          FROM matches m JOIN entries e ON e.id=m.id JOIN roots r ON r.id=e.root
          JOIN fragments f ON f.entry=e.id AND f.field=m.field
          ORDER BY m.field,e.name COLLATE NOCASE,r.id,e.path LIMIT ? OFFSET ?")?;
        let mut rows = stmt.query(params![
            expression,
            workspace.to_storage(),
            limit + 1,
            offset
        ])?;
        while let Some(row) = rows.next()? {
            if page.hits.len() == limit {
                page.has_more = true;
                break;
            }
            let root: String = row.get(0)?;
            let kind: i64 = row.get(5)?;
            let field: i64 = row.get(7)?;
            let original: String = row.get(8)?;
            let (snippet, spans) = bounded_snippet(&original, &terms);
            page.hits.push(Hit {
                root: DirectoryRootId::parse(&root)
                    .ok_or(IndexError::Invalid("corrupt root id"))?,
                workspace,
                root_label: row.get(1)?,
                path: super::paths::decode(&row.get::<_, Vec<u8>>(2)?)?,
                name: row.get(3)?,
                relative_label: row.get(4)?,
                kind: match kind {
                    0 => EntryKind::File,
                    1 => EntryKind::Folder,
                    2 => EntryKind::Link,
                    _ => return Err(IndexError::Invalid("corrupt entry kind")),
                },
                stamp: row.get(6)?,
                field: match field {
                    0 => MatchedField::Name,
                    1 => MatchedField::Path,
                    2 => MatchedField::Body,
                    _ => return Err(IndexError::Invalid("corrupt match field")),
                },
                snippet,
                spans,
            });
        }
        Ok(page)
    }

    pub fn progress(&self, workspace: WorkspaceId) -> Result<Vec<RootProgress>> {
        let mut stmt = self.conn.prepare(
            "SELECT r.id,r.label,r.available,r.pending IS NOT NULL,
         (SELECT count(*) FROM entries e WHERE e.root=r.id AND e.generation=r.published),
         (SELECT count(*) FROM entries e WHERE e.root=r.id AND e.generation=r.pending),r.incomplete
         FROM roots r WHERE r.workspace=? ORDER BY r.label,r.id",
        )?;
        let mut rows = stmt.query([workspace.to_storage()])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            result.push(RootProgress {
                root: DirectoryRootId::parse(&id).ok_or(IndexError::Invalid("corrupt root id"))?,
                label: row.get(1)?,
                available: row.get(2)?,
                scanning: row.get(3)?,
                published_entries: row.get(4)?,
                staged_entries: row.get(5)?,
                incomplete: row.get(6)?,
            });
        }
        Ok(result)
    }
}

/// Reuse native normalization/evidence mapping in bounded windows instead of
/// allocating a per-byte normalization map for a multi-megabyte file per hit.
/// A snippet explains one nearby match; distant AND terms do not stretch it
/// into the whole file. Offsets address the returned authored UTF-8 snippet.
fn bounded_snippet(original: &str, terms: &[String]) -> (String, Vec<MatchSpan>) {
    let mut start = 0;
    while start < original.len() {
        let mut end = (start + 8192).min(original.len());
        while !original.is_char_boundary(end) {
            end -= 1;
        }
        let window = &original[start..end];
        let spans = matching_evidence_spans(
            window,
            terms.iter().map(|text| EvidenceTerm {
                text,
                whole_token: false,
            }),
        );
        if let Some(first) = spans.first() {
            return snippet(window, std::slice::from_ref(first), 96);
        }
        if end == original.len() {
            break;
        }
        start = end.saturating_sub(2048);
        while !original.is_char_boundary(start) {
            start += 1;
        }
    }
    let mut end = original.len().min(192);
    while !original.is_char_boundary(end) {
        end -= 1;
    }
    (original[..end].to_owned(), Vec::new())
}
