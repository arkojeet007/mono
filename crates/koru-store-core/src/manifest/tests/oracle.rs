// SPDX-License-Identifier: MPL-2.0

//! **Today's list code, kept as the oracle** of the comparison test
//! (web clipper PLAN.final.md, Increment 3 step 3). Every function here is
//! copied verbatim from `manifest.rs` as it stood before D45 (mono
//! `4c4ecf99a`), with only `pub(crate)` and `ancestors` made `pub` and `writable` reduced to
//! a stub, since the lists compared are always current. Do not edit these to
//! follow `manifest.rs`: they are what it is compared against.

#![allow(dead_code)]

use super::*;

pub(super) struct Oracle {
    doc: LoroDoc,
    index: HashMap<DocumentId, TreeID>,
}

impl Oracle {
    pub fn from_snapshot(bytes: &[u8], peer: u64) -> Self {
        let doc = LoroDoc::new();
        doc.import(bytes).unwrap();
        doc.set_peer_id(peer).unwrap();
        let mut oracle = Self {
            doc,
            index: HashMap::new(),
        };
        oracle.reindex();
        oracle
    }

    pub fn export_snapshot(&self) -> Vec<u8> {
        self.doc.export(ExportMode::Snapshot).unwrap()
    }

    pub fn contains(&self, id: DocumentId) -> bool {
        self.index.contains_key(&id)
    }

    /// What `remove_document` would return, without removing.
    pub fn subtree_of(&self, id: DocumentId) -> Result<Vec<DocumentId>> {
        let tid = self.tree_id(id)?;
        let mut removed = self.subtree(tid);
        removed.push(id);
        Ok(removed)
    }

    fn writable(&self) -> Result<()> {
        Ok(())
    }

    pub fn entry(&self, id: DocumentId) -> Result<Option<EntryMetadata>> {
        let Some(&tid) = self.index.get(&id) else {
            return Ok(None);
        };
        let tree = self.doc.get_tree(C_DOCUMENTS);
        if tree.is_node_deleted(&tid).map_err(loro_failed)? {
            return Ok(None);
        }
        let meta = tree.get_meta(tid).map_err(loro_failed)?;
        let invalid = || {
            Error::new(
                Code::CorruptState,
                "manifest entry has invalid identity or parent",
            )
        };
        if meta
            .get(K_DOC_ID)
            .and_then(as_string)
            .as_deref()
            .and_then(DocumentId::parse)
            != Some(id)
        {
            return Err(invalid());
        }
        let parent = match tree.parent(tid) {
            Some(TreeParentId::Root) => None,
            Some(TreeParentId::Node(parent)) => {
                let parent_meta = tree.get_meta(parent).map_err(loro_failed)?;
                let pid = parent_meta
                    .get(K_DOC_ID)
                    .and_then(as_string)
                    .as_deref()
                    .and_then(DocumentId::parse)
                    .ok_or_else(invalid)?;
                if self.index.get(&pid) != Some(&parent) {
                    return Err(invalid());
                }
                Some(pid)
            }
            _ => return Err(invalid()),
        };
        let (trashed_at, trashed_by) = trash_state(&meta);
        Ok(Some(EntryMetadata {
            id,
            parent,
            title: meta.get(K_TITLE).and_then(as_string).unwrap_or_default(),
            kind: meta.get(K_KIND).and_then(as_string).unwrap_or_default(),
            mime: meta.get(K_MIME).and_then(as_string),
            note: meta
                .get(K_NOTE_DOC)
                .and_then(as_string)
                .as_deref()
                .and_then(DocumentId::parse),
            trashed_at,
            trashed_by,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_document_at_with_mime_and_trash(
        &mut self,
        id: DocumentId,
        title: &str,
        kind: &str,
        mime: Option<&str>,
        parent: Option<DocumentId>,
        index: Option<usize>,
        trashed_at: Option<Timestamp>,
    ) -> Result<()> {
        self.writable()?;
        if self.index.contains_key(&id) {
            return Err(Error::new(Code::DocumentExists, "already in this manifest"));
        }
        let under = self.parent_of(parent)?;
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let tid = tree.create(under).map_err(loro_failed)?;
        let meta = tree.get_meta(tid).map_err(loro_failed)?;
        meta.insert(K_DOC_ID, id.to_storage().as_str())
            .map_err(loro_failed)?;
        meta.insert(K_TITLE, title).map_err(loro_failed)?;
        meta.insert(K_KIND, kind).map_err(loro_failed)?;
        if let Some(mime) = mime {
            meta.insert(K_MIME, mime).map_err(loro_failed)?;
        }
        if let Some(at) = trashed_at {
            let deletions = meta
                .ensure_mergeable_map(K_DELETIONS)
                .map_err(loro_failed)?;
            let deletion = deletions
                .ensure_mergeable_map(&uuid::Uuid::new_v4().to_string())
                .map_err(loro_failed)?;
            deletion
                .insert(K_DELETED_AT, at.millis())
                .map_err(loro_failed)?;
            self.doc
                .get_map(C_META)
                .insert(K_SCHEMA, CRDT_SCHEMA_VERSION)
                .map_err(loro_failed)?;
            write_trash_hint(&meta, active_deletions(&meta))?;
        }
        if let Some(index) = index {
            // It is already the last child, so the length counts it — and an
            // index of `len` is where it already is.
            let last = tree.children_num(under).unwrap_or(0).saturating_sub(1);
            tree.mov_to(tid, under, index.min(last))
                .map_err(loro_failed)?;
        }
        self.doc.commit();
        self.index.insert(id, tid);
        Ok(())
    }

    pub fn rename_document(&mut self, id: DocumentId, title: &str) -> Result<()> {
        self.writable()?;
        let meta = self.meta_of(id)?;
        meta.insert(K_TITLE, title).map_err(loro_failed)?;
        self.doc.commit();
        Ok(())
    }

    pub fn move_document(
        &mut self,
        id: DocumentId,
        parent: Option<DocumentId>,
        index: usize,
    ) -> Result<()> {
        self.writable()?;
        if parent == Some(id) {
            return Err(Error::new(
                Code::InvalidRequest,
                "a document cannot parent itself",
            ));
        }
        if let Some(p) = parent
            && self.ancestors(p)?.contains(&id)
        {
            return Err(Error::new(
                Code::InvalidRequest,
                "that move would put a document inside its own subtree",
            ));
        }
        let tid = self.tree_id(id)?;
        let under = self.parent_of(parent)?;
        self.doc
            .get_tree(C_DOCUMENTS)
            .mov_to(tid, under, index)
            .map_err(loro_failed)?;
        self.doc.commit();
        Ok(())
    }

    pub fn trash_document(
        &mut self,
        id: DocumentId,
        at: Timestamp,
        by: Option<&str>,
    ) -> Result<()> {
        self.writable()?;
        let meta = self.meta_of(id)?;
        let deletions = meta
            .ensure_mergeable_map(K_DELETIONS)
            .map_err(loro_failed)?;
        let deletion = deletions
            .ensure_mergeable_map(&uuid::Uuid::new_v4().to_string())
            .map_err(loro_failed)?;
        deletion
            .insert(K_DELETED_AT, at.millis())
            .map_err(loro_failed)?;
        if let Some(who) = by {
            deletion.insert(K_DELETED_BY, who).map_err(loro_failed)?;
        }
        self.doc
            .get_map(C_META)
            .insert(K_SCHEMA, CRDT_SCHEMA_VERSION)
            .map_err(loro_failed)?;
        write_trash_hint(&meta, active_deletions(&meta))?;
        self.doc.commit();
        Ok(())
    }

    pub fn restore_document(&mut self, id: DocumentId) -> Result<()> {
        self.writable()?;
        let entries = self.entries();
        let inherited = entries
            .iter()
            .find(|entry| entry.id == id)
            .and_then(|entry| entry.parent)
            .is_some_and(|parent| self.is_trashed(parent));
        if inherited {
            let root_end = entries
                .iter()
                .filter(|entry| entry.id != id && entry.parent.is_none())
                .count();
            self.move_document(id, None, root_end)?;
        }
        let meta = self.meta_of(id)?;
        if let Some(deletions) = deletion_map(&meta) {
            let observed: Vec<String> = deletions.keys().map(|key| key.to_string()).collect();
            for deletion in observed {
                deletions.delete(&deletion).map_err(loro_failed)?;
            }
        } else {
            // A v1 manifest has only the legacy register. Clearing it preserves
            // the old behavior and the first subsequent delete upgrades the
            // manifest to the observed-remove representation.
            meta.delete(K_TRASHED_AT).map_err(loro_failed)?;
            meta.delete(K_TRASHED_BY).map_err(loro_failed)?;
        }
        self.doc
            .get_map(C_META)
            .insert(K_SCHEMA, CRDT_SCHEMA_VERSION)
            .map_err(loro_failed)?;
        write_trash_hint(&meta, active_deletions(&meta))?;
        self.doc.commit();
        Ok(())
    }

    pub fn is_trashed(&self, id: DocumentId) -> bool {
        let Some(mut cur) = self.index.get(&id).copied() else {
            return false;
        };
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut trashed = false;
        // Bounded by the index size so a cyclic parent chain cannot spin.
        for _ in 0..self.index.len().saturating_add(1) {
            if tree.is_node_deleted(&cur).unwrap_or(false) {
                return false;
            }
            let Ok(meta) = tree.get_meta(cur) else {
                return false;
            };
            let Some(cur_id) = meta
                .get(K_DOC_ID)
                .and_then(as_string)
                .as_deref()
                .and_then(DocumentId::parse)
            else {
                return false;
            };
            if self.index.get(&cur_id) != Some(&cur) {
                return false;
            }
            if trash_state(&meta).0.is_some() {
                trashed = true;
            }
            match tree.parent(cur) {
                Some(TreeParentId::Node(parent)) => cur = parent,
                _ => return trashed,
            }
        }
        false
    }

    pub fn remove_document(&mut self, id: DocumentId) -> Result<Vec<DocumentId>> {
        self.writable()?;
        let tid = self.tree_id(id)?;
        let mut removed = self.subtree(tid);
        removed.push(id);
        self.doc
            .get_tree(C_DOCUMENTS)
            .delete(tid)
            .map_err(loro_failed)?;
        self.doc.commit();
        self.reindex();
        Ok(removed)
    }

    pub fn entries(&self) -> Vec<DocumentEntry> {
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut out = Vec::new();
        self.collect(&tree, TreeParentId::Root, None, &mut out);
        out
    }

    pub fn partitioned_entries(&self) -> (Vec<DocumentEntry>, Vec<DocumentEntry>) {
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut live = Vec::new();
        let mut trashed = Vec::new();
        self.collect_partitioned(
            &tree,
            TreeParentId::Root,
            None,
            false,
            &mut live,
            &mut trashed,
        );
        (live, trashed)
    }

    fn collect(
        &self,
        tree: &loro::LoroTree,
        under: TreeParentId,
        parent: Option<DocumentId>,
        out: &mut Vec<DocumentEntry>,
    ) {
        let children = tree.children(under).unwrap_or_default();
        for (ordinal, tid) in children.into_iter().enumerate() {
            if tree.is_node_deleted(&tid).unwrap_or(false) {
                continue;
            }
            let Ok(meta) = tree.get_meta(tid) else {
                continue;
            };
            let Some(id) = meta
                .get(K_DOC_ID)
                .and_then(as_string)
                .as_deref()
                .and_then(DocumentId::parse)
            else {
                // A node with no readable id is not addressable and cannot be
                // reported. Skipped rather than fatal: one malformed row must
                // not make a workspace unlistable.
                continue;
            };
            // A duplicate id would produce two rows for one document. The
            // index already picked a winner; anything else is a stray.
            if self.index.get(&id) != Some(&tid) {
                continue;
            }
            let (trashed_at, trashed_by) = trash_state(&meta);
            out.push(DocumentEntry {
                id,
                parent,
                ordinal: ordinal as u32,
                title: meta.get(K_TITLE).and_then(as_string).unwrap_or_default(),
                kind: meta.get(K_KIND).and_then(as_string).unwrap_or_default(),
                mime: meta.get(K_MIME).and_then(as_string),
                note: meta
                    .get(K_NOTE_DOC)
                    .and_then(as_string)
                    .as_deref()
                    .and_then(DocumentId::parse),
                // **Reported, not filtered.** One walk serves both the listing
                // and the trash; a `collect` that dropped trashed rows would
                // leave the bin unlistable and its children unreachable.
                trashed_at,
                trashed_by,
            });
            self.collect(tree, TreeParentId::Node(tid), Some(id), out);
        }
    }

    fn collect_partitioned(
        &self,
        tree: &loro::LoroTree,
        under: TreeParentId,
        parent: Option<DocumentId>,
        ancestor_trashed: bool,
        live: &mut Vec<DocumentEntry>,
        trashed: &mut Vec<DocumentEntry>,
    ) {
        let children = tree.children(under).unwrap_or_default();
        for (ordinal, tid) in children.into_iter().enumerate() {
            if tree.is_node_deleted(&tid).unwrap_or(false) {
                continue;
            }
            let Ok(meta) = tree.get_meta(tid) else {
                continue;
            };
            let Some(id) = meta
                .get(K_DOC_ID)
                .and_then(as_string)
                .as_deref()
                .and_then(DocumentId::parse)
            else {
                continue;
            };
            if self.index.get(&id) != Some(&tid) {
                continue;
            }
            let (trashed_at, trashed_by) = trash_state(&meta);
            let entry = DocumentEntry {
                id,
                parent,
                ordinal: ordinal as u32,
                title: meta.get(K_TITLE).and_then(as_string).unwrap_or_default(),
                kind: meta.get(K_KIND).and_then(as_string).unwrap_or_default(),
                mime: meta.get(K_MIME).and_then(as_string),
                note: meta
                    .get(K_NOTE_DOC)
                    .and_then(as_string)
                    .as_deref()
                    .and_then(DocumentId::parse),
                trashed_at,
                trashed_by,
            };
            let entry_trashed = ancestor_trashed || entry.trashed_at.is_some();
            if entry_trashed {
                trashed.push(entry);
            } else {
                live.push(entry);
            }
            self.collect_partitioned(
                tree,
                TreeParentId::Node(tid),
                Some(id),
                entry_trashed,
                live,
                trashed,
            );
        }
    }

    fn reindex(&mut self) {
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut index: HashMap<DocumentId, TreeID> = HashMap::new();
        for tid in tree.nodes() {
            if tree.is_node_deleted(&tid).unwrap_or(false) {
                continue;
            }
            let Ok(meta) = tree.get_meta(tid) else {
                continue;
            };
            let Some(id) = meta
                .get(K_DOC_ID)
                .and_then(as_string)
                .as_deref()
                .and_then(DocumentId::parse)
            else {
                continue;
            };
            index
                .entry(id)
                .and_modify(|winner| {
                    if tid < *winner {
                        *winner = tid;
                    }
                })
                .or_insert(tid);
        }
        self.index = index;
    }

    fn tree_id(&self, id: DocumentId) -> Result<TreeID> {
        self.index
            .get(&id)
            .copied()
            .ok_or_else(|| Error::new(Code::DocumentNotFound, "not in this manifest"))
    }

    fn meta_of(&self, id: DocumentId) -> Result<LoroMap> {
        self.doc
            .get_tree(C_DOCUMENTS)
            .get_meta(self.tree_id(id)?)
            .map_err(loro_failed)
    }

    fn parent_of(&self, parent: Option<DocumentId>) -> Result<TreeParentId> {
        match parent {
            None => Ok(TreeParentId::Root),
            Some(p) => Ok(TreeParentId::Node(self.tree_id(p)?)),
        }
    }

    pub fn ancestors(&self, id: DocumentId) -> Result<Vec<DocumentId>> {
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut out = Vec::new();
        let mut cur = self.tree_id(id)?;
        while let Some(TreeParentId::Node(p)) = tree.parent(cur) {
            if let Ok(meta) = tree.get_meta(p)
                && let Some(pid) = meta
                    .get(K_DOC_ID)
                    .and_then(as_string)
                    .as_deref()
                    .and_then(DocumentId::parse)
            {
                out.push(pid);
            }
            cur = p;
        }
        Ok(out)
    }

    fn subtree(&self, tid: TreeID) -> Vec<DocumentId> {
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut out = Vec::new();
        let mut stack = vec![tid];
        while let Some(cur) = stack.pop() {
            for child in tree.children(TreeParentId::Node(cur)).unwrap_or_default() {
                if tree.is_node_deleted(&child).unwrap_or(false) {
                    continue;
                }
                if let Ok(meta) = tree.get_meta(child)
                    && let Some(id) = meta
                        .get(K_DOC_ID)
                        .and_then(as_string)
                        .as_deref()
                        .and_then(DocumentId::parse)
                {
                    out.push(id);
                }
                stack.push(child);
            }
        }
        out
    }
}
