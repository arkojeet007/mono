// SPDX-License-Identifier: MPL-2.0

//! The one Loro shape the store defines.
//!
//! Everything else a workspace holds is opaque to the store — checkpoint bytes
//! and update bytes, whose meaning belongs to the application. The manifest is
//! the exception, and it exists for exactly one reason: **a workspace has to be
//! listable without opening every document in it.** That is what makes lazy
//! loading possible, and lazy loading is what keeps store startup independent
//! of how much a person has written.
//!
//! ```text
//! meta      : LoroMap    workspace_id, name, created_at, schema_version
//! documents : LoroTree   one node per document
//!                        meta = { doc_id, title, kind, deletions? }
//! ```
//!
//! A deletion adds a uniquely identified record to the mergeable `deletions`
//! map. Restore removes only the records visible to it, so a concurrent unseen
//! deletion remains active. The legacy `trashed_at`/`trashed_by` fields are
//! maintained as display hints but are not lifecycle truth in a v2 manifest.
//!
//! ## Why a tree, and why a map value for the title
//!
//! **`LoroTree` for the document list**, not a list: it already gives ordered,
//! movable, nestable children through `mov_to(tid, parent, index)`. A second
//! ordering mechanism beside it would be a second thing to converge.
//!
//! **The title is a map value, not a `LoroText`.** A `LoroText` would merge two
//! concurrent renames character by character, and "Quarterly Plaarterly Plann"
//! is a worse answer than either edit winning outright. A map key is a
//! last-writer-wins register, which is the semantic a title actually wants.
//! Body text, where merging *is* right, lives in the document — which is not
//! this file's business.
//!
//! ## Two Loro facts this file is built around
//!
//! - **`get_or_create_container` is deprecated and diverges.** It creates
//!   op-id children, so two peers creating the same node concurrently end up
//!   with two containers and one wins. `ensure_mergeable_map` is used wherever
//!   peers can race.
//! - **There is no mergeable `LoroTree::create`.** Two peers can each create a
//!   document entry before they meet, and nothing prevents it — which is fine,
//!   because two documents *are* two documents. What it does mean is that
//!   nothing here may assume a `DocumentId` maps to exactly one `TreeID`
//!   without checking; [`Manifest::reindex`] resolves duplicates by keeping the
//!   lowest `TreeID`, deterministically on every replica.
//!
//! ## Two entries for one id are one page
//!
//! Only a derived id can arrive twice — the web clipper's *Web clips* page and
//! the task pages' documents (`page_document_id`) — because only there do two
//! replicas mint the same id independently. The lowest `TreeID` is the
//! page's entry: its title, kind and place. **Every other entry still counts
//! as the same page** (web clipper D37, D45): its children are listed under
//! the page, after the winner's; Trash on any entry is the page's Trash, and
//! restore clears it on all; a parent check, an ancestor walk and a move see
//! one parent; and removal takes every entry. A read writes nothing. A removal
//! that would take another entry's children with a node it deletes moves that
//! entry to safety first, inside the same change. Nothing stored changes, and
//! a list with no duplicate behaves exactly as before.

use std::collections::{HashMap, HashSet};

use loro::{ExportMode, LoroDoc, LoroMap, LoroValue, TreeID, TreeParentId, ValueOrContainer};

use crate::errors::{Code, Error, Result};
use crate::ids::{DocumentId, WorkspaceId};
use crate::model::{DocumentEntry, Timestamp};
use crate::version::{CRDT_SCHEMA_VERSION, Compatibility};

const C_META: &str = "meta";
const C_DOCUMENTS: &str = "documents";

const K_WORKSPACE: &str = "workspace_id";
const K_NAME: &str = "name";
const K_CREATED: &str = "created_at";
const K_SCHEMA: &str = "schema_version";
const K_ICON: &str = "icon";
const K_COLOR: &str = "color";
const K_PINNED: &str = "pinned";
const K_ARCHIVED: &str = "archived";
const K_WORKSPACE_DELETED_AT: &str = "workspace_deleted_at";
const K_WORKSPACE_DELETIONS: &str = "workspace_deletions";

const K_DOC_ID: &str = "doc_id";
const K_TITLE: &str = "title";
const K_KIND: &str = "kind";
const K_MIME: &str = "mime";
/// The note document attached to a file, as its `DocumentId` storage form.
/// Written only when set: a manifest from before file notes reads back with
/// the key absent, which is what makes this additive rather than a schema
/// version bump.
const K_NOTE_DOC: &str = "note_doc";
/// Milliseconds, or absent. See [`DocumentEntry::trashed_at`].
const K_TRASHED_AT: &str = "trashed_at";
/// A display label for whoever binned it. See [`DocumentEntry::trashed_by`].
const K_TRASHED_BY: &str = "trashed_by";
/// Mergeable map keyed by a unique deletion id. Restore deletes the keys it has
/// observed, which gives delete-wins semantics to a concurrent unseen delete.
const K_DELETIONS: &str = "deletions";
const K_DELETED_AT: &str = "at";
const K_DELETED_BY: &str = "by";

/// Current authority metadata, without a potentially expensive sibling ordinal.
pub(crate) struct EntryMetadata {
    pub id: DocumentId,
    pub parent: Option<DocumentId>,
    pub title: String,
    pub kind: String,
    pub mime: Option<String>,
    pub note: Option<DocumentId>,
    pub trashed_at: Option<Timestamp>,
    pub trashed_by: Option<String>,
}

/// A workspace's manifest document.
///
/// Holds a live `LoroDoc` and an index from [`DocumentId`] to `TreeID`. The
/// index is a **cache rebuilt after every import** — a `TreeID` is `{peer,
/// counter}` and valid only inside one document, so it is never an identity and
/// never persisted.
pub struct Manifest {
    doc: LoroDoc,
    index: HashMap<DocumentId, TreeID>,
    /// Every other live entry of an id that has more than one, lowest
    /// `TreeID` first (D45). Empty for almost every list. Rebuilt with
    /// `index`, and never persisted for the same reason.
    others: HashMap<DocumentId, Vec<TreeID>>,
}

/// Whether a workspace's list once held an id: one of three answers, never
/// two (web clipper D43). See [`Manifest::history`].
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum HeldBefore {
    /// A removed entry of this list names the id.
    Yes,
    /// The history is complete and no removed entry names it.
    No,
    /// The history is trimmed, or a removed entry's id cannot be read, and
    /// nothing readable names it. Not evidence either way.
    Unknown,
}

/// The ids a list once held and let go, read once. See [`Manifest::history`].
#[derive(Clone, Debug)]
pub struct ManifestHistory {
    removed: std::collections::HashSet<DocumentId>,
    complete: bool,
}

/// Every id a purge event in one system document names: the keys of its
/// `pages.purged` map. A document with no such map names none.
///
/// One reading for the Store's batch import (row S5) and the web clipper's
/// lookup (F4), so the two cannot disagree about what a removal for good is.
pub fn purge_events_in(system_snapshot: &[u8]) -> Result<std::collections::HashSet<DocumentId>> {
    let doc = LoroDoc::new();
    doc.import(system_snapshot)
        .map_err(|_| Error::bare(Code::CorruptState))?;
    let mut purged = std::collections::HashSet::new();
    let Some(loro::ValueOrContainer::Container(container)) = doc.get_map("pages").get("purged")
    else {
        return Ok(purged);
    };
    let map = container
        .into_map()
        .map_err(|_| Error::bare(Code::CorruptState))?;
    for key in map.keys() {
        if let Some(id) = DocumentId::parse(&key) {
            purged.insert(id);
        }
    }
    Ok(purged)
}

impl ManifestHistory {
    /// Whether the list this was read from once held `id`. Says nothing
    /// about whether it holds it now; ask [`Manifest::contains`] for that.
    pub fn held_before(&self, id: DocumentId) -> HeldBefore {
        if self.removed.contains(&id) {
            HeldBefore::Yes
        } else if self.complete {
            HeldBefore::No
        } else {
            HeldBefore::Unknown
        }
    }
}

impl Manifest {
    // ------------------------------------------------------------ lifecycle

    /// A brand-new manifest for a brand-new workspace.
    pub fn create(workspace: WorkspaceId, name: &str, at: Timestamp) -> Result<Self> {
        let doc = LoroDoc::new();
        let meta = doc.get_map(C_META);
        meta.insert(K_WORKSPACE, workspace.to_storage().as_str())
            .map_err(loro_failed)?;
        meta.insert(K_NAME, name).map_err(loro_failed)?;
        meta.insert(K_CREATED, at.millis()).map_err(loro_failed)?;
        meta.insert(K_SCHEMA, CRDT_SCHEMA_VERSION)
            .map_err(loro_failed)?;
        meta.insert(K_PINNED, false).map_err(loro_failed)?;
        meta.insert(K_ARCHIVED, false).map_err(loro_failed)?;
        meta.ensure_mergeable_map(K_WORKSPACE_DELETIONS)
            .map_err(loro_failed)?;
        doc.commit();
        Ok(Self {
            doc,
            index: HashMap::new(),
            others: HashMap::new(),
        })
    }

    pub fn from_snapshot(bytes: &[u8]) -> Result<Self> {
        let doc = LoroDoc::new();
        doc.import(bytes)
            .map_err(|e| Error::new(Code::CorruptState, format!("manifest snapshot: {e}")))?;
        let mut manifest = Self {
            doc,
            index: HashMap::new(),
            others: HashMap::new(),
        };
        manifest.reindex();
        Ok(manifest)
    }

    /// Pin this replica's Loro `PeerID`.
    ///
    /// The store's durable replica calls this from a value it keeps for the
    /// life of the install. Without it a `LoroDoc`'s peer is random **per
    /// construction — including every reload from a snapshot**, so a store that
    /// restarted a hundred times would carry a hundred peers in every version
    /// vector it ever compared or encoded.
    ///
    /// The value names a *replica*, never a person and never a machine: it is
    /// minted randomly and stored, not derived from a hostname.
    pub fn set_peer_id(&self, peer: u64) -> Result<()> {
        self.doc
            .set_peer_id(peer)
            .map_err(|e| Error::new(Code::StorageFailed, format!("set_peer_id: {e}")))
    }

    pub fn peer_id(&self) -> u64 {
        self.doc.peer_id()
    }

    /// Label every commit this manifest makes, while the returned subscription
    /// lives, with `message` as its Loro commit message.
    ///
    /// **For the commits the Store makes on behalf of an app connection** —
    /// the entry a created or extracted document gets, the registration of a
    /// workspace's system document — which carry the connection's `actor/1`
    /// attribution (`contracts/connector-attribution-v1.md`). A subscription
    /// rather than `set_next_commit_message`, deliberately: a message set on
    /// the pending transaction would survive a write refused before it made
    /// an operation, and label the next commit somebody else makes. Dropping
    /// the subscription ends it.
    pub fn attribute_commits(&self, message: &str) -> loro::Subscription {
        let message: std::sync::Arc<str> = message.into();
        self.doc.subscribe_pre_commit(Box::new(move |commit| {
            commit.modifier.set_message(&message);
            true
        }))
    }

    // ------------------------------------------------------------ transport

    pub fn export_snapshot(&self) -> Result<Vec<u8>> {
        self.doc
            .export(ExportMode::snapshot())
            .map_err(|e| Error::new(Code::StorageFailed, format!("export snapshot: {e}")))
    }

    pub fn export_all_updates(&self) -> Result<Vec<u8>> {
        self.doc
            .export(ExportMode::all_updates())
            .map_err(|e| Error::new(Code::StorageFailed, format!("export updates: {e}")))
    }

    pub fn export_updates_since(&self, from: &loro::VersionVector) -> Result<Vec<u8>> {
        self.doc
            .export(ExportMode::updates(from))
            .map_err(|e| Error::new(Code::StorageFailed, format!("export updates: {e}")))
    }

    pub fn version(&self) -> loro::VersionVector {
        self.doc.oplog_vv()
    }

    pub fn frontiers(&self) -> loro::Frontiers {
        self.doc.oplog_frontiers()
    }

    /// Apply one update. **Reindexes**, so a loop around this is quadratic —
    /// use [`Manifest::import_frames`] for a batch.
    pub fn import(&mut self, bytes: &[u8]) -> Result<()> {
        self.doc
            .import(bytes)
            .map_err(|e| Error::new(Code::CrdtRejected, format!("import: {e}")))?;
        self.reindex();
        Ok(())
    }

    /// The Cloud carrier cannot acknowledge Loro's pending-ancestor queue.
    /// Mutate/reindex only after the entire staged update applies.
    pub(crate) fn import_cloud(&mut self, bytes: &[u8]) -> Result<()> {
        crate::lifecycle::validate_cloud_import(&self.doc, bytes)?;
        self.import(bytes)
    }

    /// Apply many updates, reindexing **once**.
    ///
    /// One at a time rather than `import_batch`, deliberately: a batch import
    /// resolves the frames against each other and so cannot say which one was
    /// bad, and "which frame was bad" is the whole of a recovery report.
    pub fn import_frames(&mut self, frames: &[Vec<u8>]) -> Result<()> {
        if frames.is_empty() {
            return Ok(());
        }
        for (i, frame) in frames.iter().enumerate() {
            self.doc
                .import(frame)
                .map_err(|e| Error::new(Code::CrdtRejected, format!("frame {i}: {e}")))?;
        }
        self.reindex();
        Ok(())
    }

    /// Whether this replica already has everything in a frame, read from the
    /// frame's **header alone**.
    ///
    /// The saving is the point: deciding this without decoding the body is what
    /// keeps replaying a journal proportional to what is new rather than to
    /// what exists.
    pub fn frame_is_known(&self, frame: &[u8]) -> bool {
        match LoroDoc::decode_import_blob_meta(frame, false) {
            Ok(meta) => self.version().includes_vv(&meta.partial_end_vv),
            Err(_) => false,
        }
    }

    // ------------------------------------------------------------ meta

    pub fn workspace_id(&self) -> Option<WorkspaceId> {
        WorkspaceId::parse(&self.meta_string(K_WORKSPACE)?)
    }

    pub fn name(&self) -> Option<String> {
        self.meta_string(K_NAME)
    }

    pub fn set_name(&self, name: &str) -> Result<()> {
        self.doc
            .get_map(C_META)
            .insert(K_NAME, name)
            .map_err(loro_failed)?;
        self.doc.commit();
        Ok(())
    }

    pub fn icon(&self) -> Option<String> {
        self.meta_string(K_ICON)
    }

    pub fn icon_state(&self) -> Option<Option<String>> {
        self.optional_meta_string(K_ICON)
    }

    pub fn color(&self) -> Option<String> {
        self.meta_string(K_COLOR)
    }

    pub fn color_state(&self) -> Option<Option<String>> {
        self.optional_meta_string(K_COLOR)
    }

    pub fn pinned(&self) -> Option<bool> {
        self.meta_bool(K_PINNED)
    }

    pub fn archived(&self) -> Option<bool> {
        self.meta_bool(K_ARCHIVED)
    }

    pub fn workspace_deleted_at(&self) -> Option<Timestamp> {
        self.workspace_deletion_state().flatten()
    }

    pub fn workspace_deletion_state(&self) -> Option<Option<Timestamp>> {
        let meta = self.doc.get_map(C_META);
        if deletion_map_at(&meta, K_WORKSPACE_DELETIONS).is_some() {
            return Some(
                active_deletions_at(&meta, K_WORKSPACE_DELETIONS)
                    .into_iter()
                    .map(|deletion| deletion.at)
                    .max_by_key(|at| at.millis()),
            );
        }
        meta.get(K_WORKSPACE_DELETED_AT)
            .map(|value| as_i64(value).map(Timestamp::from_millis))
    }

    /// Shared switcher appearance belongs to the workspace, not the device.
    /// Optional values are represented by absence so older manifests migrate
    /// when first edited without a schema rewrite.
    pub fn set_appearance(
        &self,
        icon: Option<&str>,
        color: Option<&str>,
        pinned: bool,
        archived: bool,
    ) -> Result<()> {
        self.writable()?;
        let meta = self.doc.get_map(C_META);
        set_optional_string(&meta, K_ICON, icon)?;
        set_optional_string(&meta, K_COLOR, color)?;
        meta.insert(K_PINNED, pinned).map_err(loro_failed)?;
        meta.insert(K_ARCHIVED, archived).map_err(loro_failed)?;
        self.doc.commit();
        Ok(())
    }

    /// Change the synced pin without rewriting independent appearance fields.
    pub fn set_pinned(&self, pinned: bool) -> Result<()> {
        self.writable()?;
        self.doc
            .get_map(C_META)
            .insert(K_PINNED, pinned)
            .map_err(loro_failed)?;
        self.doc.commit();
        Ok(())
    }

    /// Change lifecycle without rewriting independent appearance fields.
    pub fn set_archived(&self, archived: bool) -> Result<()> {
        self.writable()?;
        self.doc
            .get_map(C_META)
            .insert(K_ARCHIVED, archived)
            .map_err(loro_failed)?;
        self.doc.commit();
        Ok(())
    }

    pub fn set_workspace_deleted_at(&self, deleted_at: Option<Timestamp>) -> Result<()> {
        self.writable()?;
        let meta = self.doc.get_map(C_META);
        match deleted_at {
            Some(at) => {
                let deletions = meta
                    .ensure_mergeable_map(K_WORKSPACE_DELETIONS)
                    .map_err(loro_failed)?;
                let deletion = deletions
                    .ensure_mergeable_map(&uuid::Uuid::new_v4().to_string())
                    .map_err(loro_failed)?;
                deletion
                    .insert(K_DELETED_AT, at.millis())
                    .map_err(loro_failed)?;
                meta.insert(K_WORKSPACE_DELETED_AT, at.millis())
                    .map_err(loro_failed)?;
            }
            None => {
                if let Some(deletions) = deletion_map_at(&meta, K_WORKSPACE_DELETIONS) {
                    let observed: Vec<String> =
                        deletions.keys().map(|key| key.to_string()).collect();
                    for deletion in observed {
                        deletions.delete(&deletion).map_err(loro_failed)?;
                    }
                }
                meta.delete(K_WORKSPACE_DELETED_AT).map_err(loro_failed)?;
            }
        }
        self.doc.commit();
        Ok(())
    }

    pub fn created_at(&self) -> Option<Timestamp> {
        self.meta_i64(K_CREATED).map(Timestamp::from_millis)
    }

    pub fn schema_version(&self) -> Option<i64> {
        self.meta_i64(K_SCHEMA)
    }

    /// Whether this build may write to this manifest.
    ///
    /// A document reaches an older build through *sync*, not through a file, so
    /// this is checked on open and again before any mutation — a replica can
    /// become too new while it is already open.
    pub fn compatibility(&self) -> Compatibility {
        Compatibility::of_crdt(self.schema_version())
    }

    fn writable(&self) -> Result<()> {
        match self.compatibility() {
            Compatibility::Writable => Ok(()),
            c => Err(Error::new(Code::SchemaTooNew, c.to_string())),
        }
    }

    // ------------------------------------------------------------ documents

    /// Whether this manifest already publishes a document id.
    pub fn contains_document(&self, id: DocumentId) -> bool {
        self.index.contains_key(&id)
    }

    /// One current entry through the live ID index. No derived SQL projection
    /// participates in identity, parent or lifecycle authority.
    pub(crate) fn entry(&self, id: DocumentId) -> Result<Option<EntryMetadata>> {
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
                // Any entry of the parent's id is the parent (D45).
                if !self.is_entry_of(pid, parent) {
                    return Err(invalid());
                }
                Some(pid)
            }
            _ => return Err(invalid()),
        };
        let (trashed_at, trashed_by) = self.trash_of(id, &meta);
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

    /// Register a document. Appended under `parent`, or at the root.
    pub fn add_document(
        &mut self,
        id: DocumentId,
        title: &str,
        kind: &str,
        parent: Option<DocumentId>,
    ) -> Result<()> {
        self.add_document_at(id, title, kind, parent, None)
    }

    /// Register a document **at a position among its siblings**.
    ///
    /// `None` appends, which is what [`add_document`](Self::add_document) is.
    /// The index counts children of `parent` — trashed ones included, since the
    /// trash is a stamp rather than a second tree — so it is the coordinate
    /// [`move_document`](Self::move_document) and `DocumentEntry::ordinal`
    /// already speak.
    ///
    /// **Past the end is the end.** A new page below the last one is an
    /// ordinary request; `mov_to` refuses an index past the length, so the
    /// clamp is here rather than at each caller.
    ///
    /// Created and then moved rather than created in place: one `commit` covers
    /// both, so a subscriber sees the document arrive where it belongs and
    /// never at the end first.
    pub fn add_document_at(
        &mut self,
        id: DocumentId,
        title: &str,
        kind: &str,
        parent: Option<DocumentId>,
        index: Option<usize>,
    ) -> Result<()> {
        self.add_document_at_with_mime(id, title, kind, None, parent, index)
    }

    /// Register a document and optional listing metadata used by file rows.
    pub fn add_document_at_with_mime(
        &mut self,
        id: DocumentId,
        title: &str,
        kind: &str,
        mime: Option<&str>,
        parent: Option<DocumentId>,
        index: Option<usize>,
    ) -> Result<()> {
        self.add_document_at_with_mime_and_trash(id, title, kind, mime, parent, index, None)
    }

    /// Register a document and, when supplied, stamp it as trashed in the same
    /// manifest update. Import observers therefore see a born-trashed row,
    /// never a live row followed by a second trash publication.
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

    /// Rename a document. Last writer wins — see the module docs.
    pub fn rename_document(&mut self, id: DocumentId, title: &str) -> Result<()> {
        self.writable()?;
        let meta = self.meta_of(id)?;
        meta.insert(K_TITLE, title).map_err(loro_failed)?;
        self.doc.commit();
        Ok(())
    }

    /// Attach a note document to a file, or detach it with `None`.
    ///
    /// The link lives on the *file's* meta; the note is an ordinary manifest
    /// entry registered as the file's child, so trash and purge already follow
    /// it. Clearing deletes the key rather than writing a null, so a manifest
    /// that never had a note and one that lost it are byte-identical.
    pub fn set_note(&mut self, id: DocumentId, note: Option<DocumentId>) -> Result<()> {
        self.writable()?;
        let meta = self.meta_of(id)?;
        match note {
            Some(note) => meta
                .insert(K_NOTE_DOC, note.to_storage().as_str())
                .map_err(loro_failed)?,
            None => meta.delete(K_NOTE_DOC).map_err(loro_failed)?,
        }
        self.doc.commit();
        Ok(())
    }

    /// The note attached to a document, when it has one. `DocumentNotFound`
    /// for an id the manifest does not hold, exactly as a rename would report.
    pub fn note_of(&self, id: DocumentId) -> Result<Option<DocumentId>> {
        let meta = self.meta_of(id)?;
        Ok(meta
            .get(K_NOTE_DOC)
            .and_then(as_string)
            .as_deref()
            .and_then(DocumentId::parse))
    }

    /// The kind token a document is registered under, without walking the
    /// tree: one index lookup and one meta read. `None` for an id this
    /// manifest does not hold, and for an entry written with no kind.
    ///
    /// The store never interprets the token; this is for the two places a
    /// host has told it to (the file a note may attach to, the kinds whose
    /// history is not captured).
    pub fn kind_of(&self, id: DocumentId) -> Option<String> {
        self.meta_of(id).ok()?.get(K_KIND).and_then(as_string)
    }

    /// Move a document under a new parent, at a position among its siblings.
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
        let (under, index) = self.position_under(parent, index, tid)?;
        self.doc
            .get_tree(C_DOCUMENTS)
            .mov_to(tid, under, index)
            .map_err(loro_failed)?;
        self.doc.commit();
        Ok(())
    }

    /// Where a sibling index under `parent` lands physically.
    ///
    /// A parent with one entry is the index as given. A parent with more
    /// speaks one coordinate across all of their children, the winner's
    /// first, as the listing orders them (D45): the index falls in the first
    /// entry whose children reach it, counted without the node being moved,
    /// as `mov_to` counts. Past the end of all of them is left past the end
    /// of the last, so `mov_to` refuses it as it refuses any index past the
    /// end.
    fn position_under(
        &self,
        parent: Option<DocumentId>,
        index: usize,
        moving: TreeID,
    ) -> Result<(TreeParentId, usize)> {
        let under = self.parent_of(parent)?;
        let Some(others) = parent.and_then(|p| self.others.get(&p)) else {
            return Ok((under, index));
        };
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut entries =
            std::iter::once(under).chain(others.iter().map(|&t| TreeParentId::Node(t)));
        let mut remaining = index;
        let mut last = under;
        for entry in entries.by_ref() {
            last = entry;
            let mut count = tree.children_num(entry).unwrap_or(0);
            if tree.parent(moving) == Some(entry) {
                count = count.saturating_sub(1);
            }
            if remaining <= count {
                return Ok((entry, remaining));
            }
            remaining -= count;
        }
        Ok((last, remaining))
    }

    /// Put a document in the trash, and take it out again.
    ///
    /// **This is what *delete* means here** ([ADR-69](../../../docs/decisions/ADR-051-075.md#adr-69--trashing-a-document-is-a-move-into-a-hidden-library-node-and-nothing-ever-purges-it)):
    /// the entry stays, the bytes stay, and only [`trashed_at`] changes. Losing
    /// content is the one unrecoverable bug, so the button labelled *Move to
    /// trash* must not be able to cause it.
    ///
    /// **A trashed parent takes its subtree with it, and does so by
    /// inheritance rather than by marking each one.** A caller asks
    /// [`is_trashed`] rather than reading the field, so restoring the parent
    /// restores the lot — and a child that was trashed *on its own* before its
    /// parent went keeps its own stamp and stays in the bin when the parent
    /// comes back. Stamping the subtree instead would lose that distinction and
    /// would need every descendant rewritten on both operations.
    ///
    /// The counterpart that really destroys is [`remove_document`], and it is
    /// reached only by *Empty trash*.
    ///
    /// [`trashed_at`]: crate::model::DocumentEntry::trashed_at
    /// [`is_trashed`]: Self::is_trashed
    /// [`remove_document`]: Self::remove_document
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

    /// Take a document out of the trash.
    ///
    /// If its parent is still in the bin, first detach it to the workspace
    /// root. Restore is an explicit request for this document to become live;
    /// leaving it beneath a trashed ancestor would report success while keeping
    /// it invisible, and a saved copy beside it would inherit the same state.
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
        // Every entry of the id: Trash on any of them is the page's (D46).
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut metas = vec![self.meta_of(id)?];
        for &other in self.others.get(&id).into_iter().flatten() {
            metas.push(tree.get_meta(other).map_err(loro_failed)?);
        }
        for meta in &metas {
            if let Some(deletions) = deletion_map(meta) {
                let observed: Vec<String> = deletions.keys().map(|key| key.to_string()).collect();
                for deletion in observed {
                    deletions.delete(&deletion).map_err(loro_failed)?;
                }
            } else {
                // A v1 manifest has only the legacy register. Clearing it
                // preserves the old behavior and the first subsequent delete
                // upgrades the manifest to the observed-remove representation.
                meta.delete(K_TRASHED_AT).map_err(loro_failed)?;
                meta.delete(K_TRASHED_BY).map_err(loro_failed)?;
            }
        }
        self.doc
            .get_map(C_META)
            .insert(K_SCHEMA, CRDT_SCHEMA_VERSION)
            .map_err(loro_failed)?;
        for meta in &metas {
            write_trash_hint(meta, active_deletions(meta))?;
        }
        self.doc.commit();
        Ok(())
    }

    /// O(1) lookup of one document's current title via the manifest index.
    pub fn title_of(&self, id: DocumentId) -> Option<String> {
        let tid = *self.index.get(&id)?;
        let tree = self.doc.get_tree(C_DOCUMENTS);
        if tree.is_node_deleted(&tid).unwrap_or(false) {
            return None;
        }
        let meta = tree.get_meta(tid).ok()?;
        Some(meta.get(K_TITLE).and_then(as_string).unwrap_or_default())
    }

    /// Whether this document is in the trash — **its own stamp, or any
    /// ancestor's**.
    ///
    /// The inheritance lives here rather than in every caller, because every
    /// caller getting it right is not a thing that happens: `entries()` reports
    /// the raw field, and *this* is the question a listing actually asks.
    ///
    /// Walks only the document's own parent chain via `self.index` (O(depth))
    /// rather than materializing every entry in the workspace.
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
            if self.trash_of(cur_id, &meta).0.is_some() {
                trashed = true;
            }
            match tree.parent(cur) {
                // The parent is its id's page, whichever entry holds the
                // child (D45). A parent with no readable id ends the walk.
                Some(TreeParentId::Node(parent)) => match node_id(&tree, parent) {
                    Some(pid) if self.is_entry_of(pid, parent) => cur = self.index[&pid],
                    _ => return false,
                },
                _ => return trashed,
            }
        }
        false
    }

    /// Remove a document **and its subtree** from the manifest.
    ///
    /// This unregisters it; it does not delete its bytes. Reclaiming those is
    /// the persistence layer's decision, and keeping the two separate is what
    /// makes an accidental unregister recoverable.
    ///
    /// **Every entry of the id, and of every id under it, goes** (D45): the
    /// page and its children, listed and not, never half of a page. What is
    /// returned is [`subtree_of`](Self::subtree_of), the walk the listing
    /// makes.
    ///
    /// **Nothing outside that walk goes with it.** Deleting a node deletes
    /// everything physically under it, and another entry of a page that stays
    /// can sit there — the second *Web clips* of two, moved into a folder that
    /// is now removed. Its children belong to the page that stays, so that
    /// entry is first moved under the page's own entry, or to the top level
    /// where that cannot hold it, in this same change. A read never does
    /// this; only the removal that would otherwise take them.
    pub fn remove_document(&mut self, id: DocumentId) -> Result<Vec<DocumentId>> {
        self.writable()?;
        let removed = self.subtree_of(id)?;
        let gone: HashSet<DocumentId> = removed.iter().copied().collect();
        let doomed: HashSet<TreeID> = gone
            .iter()
            .flat_map(|&g| self.entries_of(g).collect::<Vec<_>>())
            .collect();
        let tree = self.doc.get_tree(C_DOCUMENTS);
        // Each pass moves one branch out from under a doomed node, to a place
        // no doomed node is above; a moved branch never goes back. Bounded by
        // the number of nodes all the same.
        for _ in 0..=tree.nodes().len() {
            let Some((branch, branch_id)) = self.first_survivor_under(&tree, &doomed, &gone) else {
                break;
            };
            let home = self
                .index
                .get(&branch_id)
                .copied()
                .filter(|&home| home != branch && self.is_safe(&tree, home, &doomed, branch));
            match home {
                Some(home) => tree.mov(branch, TreeParentId::Node(home)),
                None => tree.mov(branch, TreeParentId::Root),
            }
            .map_err(loro_failed)?;
        }
        let mut tops: Vec<TreeID> = doomed
            .iter()
            .copied()
            .filter(|&node| !self.has_ancestor_in(&tree, node, &doomed))
            .collect();
        tops.sort();
        for top in tops {
            tree.delete(top).map_err(loro_failed)?;
        }
        self.doc.commit();
        self.reindex();
        Ok(removed)
    }

    /// The ids [`remove_document`](Self::remove_document) would remove: `id`
    /// last, after everything listed under it, through every entry of each
    /// page. One walk for a removal and for anything that records what a
    /// removal will take, so the two cannot disagree.
    pub fn subtree_of(&self, id: DocumentId) -> Result<Vec<DocumentId>> {
        self.tree_id(id)?;
        let mut out = self.subtree(id);
        out.push(id);
        Ok(out)
    }

    pub fn contains(&self, id: DocumentId) -> bool {
        self.index.contains_key(&id)
    }

    /// What this list's history says about the ids it no longer holds, read
    /// once so that a batch asks it per entry without walking the tree again.
    ///
    /// A removed entry stays in the tree as a deleted node with its fields,
    /// so a complete history can answer "did this list ever hold that id".
    /// A trimmed one cannot: a list whose history was cut (`is_shallow`), or
    /// a removed node whose id cannot be read, makes every id it does not
    /// name **unknown** rather than "never held" (web clipper D43). Used by
    /// the batch import and the clip lookup only; which bundles may be
    /// restored is decided elsewhere and is not changed by this.
    pub fn history(&self) -> ManifestHistory {
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut removed = std::collections::HashSet::new();
        let mut complete = !self.doc.is_shallow();
        for tid in tree.nodes() {
            if !tree.is_node_deleted(&tid).unwrap_or(true) {
                continue;
            }
            let id = tree.get_meta(tid).ok().and_then(|meta| {
                meta.get(K_DOC_ID)
                    .and_then(as_string)
                    .as_deref()
                    .and_then(DocumentId::parse)
            });
            match id {
                Some(id) => {
                    removed.insert(id);
                }
                None => complete = false,
            }
        }
        ManifestHistory { removed, complete }
    }

    /// Every document, in tree order, as the rows the SQL mirror holds.
    ///
    /// This is the whole reason the manifest exists: a listing that costs one
    /// walk of a small tree rather than opening every document in the
    /// workspace.
    pub fn entries(&self) -> Vec<DocumentEntry> {
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut out = Vec::new();
        self.collect(
            &tree,
            &[TreeParentId::Root],
            None,
            &mut HashSet::new(),
            &mut out,
        );
        out
    }

    /// Every document split into live and trashed listings, in tree order.
    ///
    /// Trash is inherited from a parent, so classifying one row at a time with
    /// [`is_trashed`](Self::is_trashed) turns a listing into a quadratic walk.
    /// Carrying the inherited state down the tree answers both listings in one
    /// pass instead.
    pub fn partitioned_entries(&self) -> (Vec<DocumentEntry>, Vec<DocumentEntry>) {
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut live = Vec::new();
        let mut trashed = Vec::new();
        self.collect_partitioned(
            &tree,
            &[TreeParentId::Root],
            None,
            false,
            &mut HashSet::new(),
            &mut live,
            &mut trashed,
        );
        (live, trashed)
    }

    /// The children of a page, through every entry it has (`unders`): the
    /// winner's in tree order, then each other entry's, by tree id (D45).
    /// An ordinal counts every physical child before it across those
    /// entries, listed or not, so a page with one entry keeps the ordinals
    /// it always had and [`move_document`](Self::move_document) speaks the
    /// same coordinate. `seen` lists each id once, whatever the tree holds.
    fn collect(
        &self,
        tree: &loro::LoroTree,
        unders: &[TreeParentId],
        parent: Option<DocumentId>,
        seen: &mut HashSet<DocumentId>,
        out: &mut Vec<DocumentEntry>,
    ) {
        let mut offset = 0;
        for &under in unders {
            let children = tree.children(under).unwrap_or_default();
            let count = children.len();
            for (ordinal, tid) in children.into_iter().enumerate() {
                let Some((id, meta)) = self.listed(tree, tid) else {
                    continue;
                };
                if !seen.insert(id) {
                    continue;
                }
                let (trashed_at, trashed_by) = self.trash_of(id, &meta);
                out.push(DocumentEntry {
                    id,
                    parent,
                    ordinal: (offset + ordinal) as u32,
                    title: meta.get(K_TITLE).and_then(as_string).unwrap_or_default(),
                    kind: meta.get(K_KIND).and_then(as_string).unwrap_or_default(),
                    mime: meta.get(K_MIME).and_then(as_string),
                    note: meta
                        .get(K_NOTE_DOC)
                        .and_then(as_string)
                        .as_deref()
                        .and_then(DocumentId::parse),
                    // **Reported, not filtered.** One walk serves both the
                    // listing and the trash; a `collect` that dropped trashed
                    // rows would leave the bin unlistable and its children
                    // unreachable.
                    trashed_at,
                    trashed_by,
                });
                self.collect(tree, &self.unders_of(id), Some(id), seen, out);
            }
            offset += count;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_partitioned(
        &self,
        tree: &loro::LoroTree,
        unders: &[TreeParentId],
        parent: Option<DocumentId>,
        ancestor_trashed: bool,
        seen: &mut HashSet<DocumentId>,
        live: &mut Vec<DocumentEntry>,
        trashed: &mut Vec<DocumentEntry>,
    ) {
        let mut offset = 0;
        for &under in unders {
            let children = tree.children(under).unwrap_or_default();
            let count = children.len();
            for (ordinal, tid) in children.into_iter().enumerate() {
                let Some((id, meta)) = self.listed(tree, tid) else {
                    continue;
                };
                if !seen.insert(id) {
                    continue;
                }
                let (trashed_at, trashed_by) = self.trash_of(id, &meta);
                let entry = DocumentEntry {
                    id,
                    parent,
                    ordinal: (offset + ordinal) as u32,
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
                    &self.unders_of(id),
                    Some(id),
                    entry_trashed,
                    seen,
                    live,
                    trashed,
                );
            }
            offset += count;
        }
    }

    /// A node the listing shows: live, with a readable id, and its id's
    /// winning entry. Another entry of an id is not a row of its own; its
    /// children are listed under the winner. A node with no readable id is
    /// not addressable and cannot be reported: skipped rather than fatal, so
    /// one malformed row does not make a workspace unlistable.
    fn listed(&self, tree: &loro::LoroTree, tid: TreeID) -> Option<(DocumentId, LoroMap)> {
        if tree.is_node_deleted(&tid).unwrap_or(false) {
            return None;
        }
        let meta = tree.get_meta(tid).ok()?;
        let id = meta
            .get(K_DOC_ID)
            .and_then(as_string)
            .as_deref()
            .and_then(DocumentId::parse)?;
        (self.index.get(&id) == Some(&tid)).then_some((id, meta))
    }

    // ------------------------------------------------------------ internals

    /// Rebuild [`DocumentId`] → `TreeID` from the tree.
    ///
    /// Runs after every import because a remote change can create, move or
    /// delete a node, and a `TreeID` from before is not a stable handle. Where
    /// two nodes claim one `DocumentId` — possible, since there is no mergeable
    /// `LoroTree::create` — the **lowest `TreeID` wins**, which every replica
    /// computes identically, so they agree without exchanging anything.
    ///
    /// Every other live entry of an id is kept too, in `others`, lowest first:
    /// the same page, which the reads and checks below follow (D45).
    fn reindex(&mut self) {
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut index: HashMap<DocumentId, TreeID> = HashMap::new();
        let mut others: HashMap<DocumentId, Vec<TreeID>> = HashMap::new();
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
            match index.get_mut(&id) {
                Some(winner) => {
                    let loser = if tid < *winner {
                        std::mem::replace(winner, tid)
                    } else {
                        tid
                    };
                    others.entry(id).or_default().push(loser);
                }
                None => {
                    index.insert(id, tid);
                }
            }
        }
        for entries in others.values_mut() {
            entries.sort();
        }
        self.index = index;
        self.others = others;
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

    /// The ids above `id`, nearest first, through each parent's page rather
    /// than the entry that happens to hold the child (D45). Two entries make
    /// a cycle possible that the tree itself cannot hold, so the walk keeps
    /// the nodes it passed and refuses to go round.
    fn ancestors(&self, id: DocumentId) -> Result<Vec<DocumentId>> {
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut out = Vec::new();
        let mut cur = self.tree_id(id)?;
        let mut passed = HashSet::from([cur]);
        while let Some(TreeParentId::Node(p)) = tree.parent(cur) {
            let next = match node_id(&tree, p) {
                Some(pid) => {
                    out.push(pid);
                    match self.index.get(&pid) {
                        Some(&page) if self.is_entry_of(pid, p) => page,
                        _ => p,
                    }
                }
                None => p,
            };
            if !passed.insert(next) {
                return Err(Error::new(
                    Code::InvalidRequest,
                    "the list's parents go round in a cycle",
                ));
            }
            cur = next;
        }
        Ok(out)
    }

    /// Everything under `id`'s page, through every entry of it and of each
    /// page below. Another entry of an id found here is not followed: that
    /// page is where its winner is. A node with no readable id is walked
    /// through, as it always was.
    fn subtree(&self, id: DocumentId) -> Vec<DocumentId> {
        let tree = self.doc.get_tree(C_DOCUMENTS);
        let mut out = Vec::new();
        let mut seen = HashSet::from([id]);
        let mut stack: Vec<TreeID> = self.entries_of(id).collect();
        stack.reverse();
        while let Some(cur) = stack.pop() {
            for child in tree.children(TreeParentId::Node(cur)).unwrap_or_default() {
                if tree.is_node_deleted(&child).unwrap_or(false) {
                    continue;
                }
                match node_id(&tree, child) {
                    Some(cid) => {
                        if self.index.get(&cid) != Some(&child) || !seen.insert(cid) {
                            continue;
                        }
                        out.push(cid);
                        stack.push(child);
                        stack.extend(self.others.get(&cid).into_iter().flatten());
                    }
                    None => stack.push(child),
                }
            }
        }
        out
    }

    /// Every live entry of `id`: its winner, then the others.
    fn entries_of(&self, id: DocumentId) -> impl Iterator<Item = TreeID> + '_ {
        self.index
            .get(&id)
            .into_iter()
            .chain(self.others.get(&id).into_iter().flatten())
            .copied()
    }

    /// Where the listing looks for `id`'s children.
    fn unders_of(&self, id: DocumentId) -> Vec<TreeParentId> {
        self.entries_of(id).map(TreeParentId::Node).collect()
    }

    fn is_entry_of(&self, id: DocumentId, tid: TreeID) -> bool {
        self.index.get(&id) == Some(&tid)
            || self
                .others
                .get(&id)
                .is_some_and(|others| others.contains(&tid))
    }

    /// The page's Trash: its own entry's, or with several entries the latest
    /// active deletion on any of them (D46). `meta` is the winner's.
    fn trash_of(&self, id: DocumentId, meta: &LoroMap) -> (Option<Timestamp>, Option<String>) {
        let Some(others) = self.others.get(&id) else {
            return trash_state(meta);
        };
        let tree = self.doc.get_tree(C_DOCUMENTS);
        std::iter::once(trash_state(meta))
            .chain(
                others
                    .iter()
                    .filter_map(|&other| tree.get_meta(other).ok())
                    .map(|meta| trash_state(&meta)),
            )
            .filter(|(at, _)| at.is_some())
            .max_by_key(|(at, _)| at.map(|at| at.millis()))
            .unwrap_or((None, None))
    }

    /// The highest live node under a doomed one whose page stays: another
    /// entry of a page outside the removal, or anything else with an id the
    /// removal does not name.
    fn first_survivor_under(
        &self,
        tree: &loro::LoroTree,
        doomed: &HashSet<TreeID>,
        gone: &HashSet<DocumentId>,
    ) -> Option<(TreeID, DocumentId)> {
        let mut tops: Vec<TreeID> = doomed
            .iter()
            .copied()
            .filter(|&node| !self.has_ancestor_in(tree, node, doomed))
            .collect();
        tops.sort();
        let mut stack = tops;
        while let Some(cur) = stack.pop() {
            for child in tree.children(TreeParentId::Node(cur)).unwrap_or_default() {
                if tree.is_node_deleted(&child).unwrap_or(false) {
                    continue;
                }
                match node_id(tree, child) {
                    Some(cid) if !gone.contains(&cid) => return Some((child, cid)),
                    _ => stack.push(child),
                }
            }
        }
        None
    }

    /// Whether `node` has a doomed node above it.
    fn has_ancestor_in(
        &self,
        tree: &loro::LoroTree,
        node: TreeID,
        doomed: &HashSet<TreeID>,
    ) -> bool {
        let mut cur = node;
        while let Some(TreeParentId::Node(parent)) = tree.parent(cur) {
            if doomed.contains(&parent) {
                return true;
            }
            cur = parent;
        }
        false
    }

    /// Whether a branch moved under `home` is out of the removal's way: no
    /// doomed node is `home` or above it, and the branch is not.
    fn is_safe(
        &self,
        tree: &loro::LoroTree,
        home: TreeID,
        doomed: &HashSet<TreeID>,
        branch: TreeID,
    ) -> bool {
        let mut cur = home;
        loop {
            if cur == branch || doomed.contains(&cur) {
                return false;
            }
            match tree.parent(cur) {
                Some(TreeParentId::Node(parent)) => cur = parent,
                _ => return true,
            }
        }
    }

    fn meta_string(&self, key: &str) -> Option<String> {
        self.doc.get_map(C_META).get(key).and_then(as_string)
    }

    fn meta_i64(&self, key: &str) -> Option<i64> {
        self.doc.get_map(C_META).get(key).and_then(as_i64)
    }

    fn meta_bool(&self, key: &str) -> Option<bool> {
        let ValueOrContainer::Value(LoroValue::Bool(value)) = self.doc.get_map(C_META).get(key)?
        else {
            return None;
        };
        Some(value)
    }

    fn optional_meta_string(&self, key: &str) -> Option<Option<String>> {
        match self.doc.get_map(C_META).get(key)? {
            ValueOrContainer::Value(LoroValue::Null) => Some(None),
            ValueOrContainer::Value(LoroValue::String(value)) => Some(Some(value.to_string())),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct ActiveDeletion {
    at: Timestamp,
    by: Option<String>,
}

fn set_optional_string(map: &LoroMap, key: &str, value: Option<&str>) -> Result<()> {
    match value {
        Some(value) => map.insert(key, value).map_err(loro_failed)?,
        None => map.insert(key, LoroValue::Null).map_err(loro_failed)?,
    }
    Ok(())
}

fn deletion_map(meta: &LoroMap) -> Option<LoroMap> {
    deletion_map_at(meta, K_DELETIONS)
}

fn deletion_map_at(meta: &LoroMap, key: &str) -> Option<LoroMap> {
    let ValueOrContainer::Container(container) = meta.get(key)? else {
        return None;
    };
    container.into_map().ok()
}

fn active_deletions(meta: &LoroMap) -> Vec<ActiveDeletion> {
    active_deletions_at(meta, K_DELETIONS)
}

fn active_deletions_at(meta: &LoroMap, key: &str) -> Vec<ActiveDeletion> {
    let Some(deletions) = deletion_map_at(meta, key) else {
        return Vec::new();
    };
    deletions
        .keys()
        .filter_map(|key| {
            let ValueOrContainer::Container(container) = deletions.get(&key)? else {
                return None;
            };
            let record = container.into_map().ok()?;
            Some(ActiveDeletion {
                at: Timestamp::from_millis(record.get(K_DELETED_AT).and_then(as_i64)?),
                by: record.get(K_DELETED_BY).and_then(as_string),
            })
        })
        .collect()
}

fn trash_state(meta: &LoroMap) -> (Option<Timestamp>, Option<String>) {
    if deletion_map(meta).is_some() {
        return active_deletions(meta)
            .into_iter()
            .max_by_key(|deletion| deletion.at.millis())
            .map_or((None, None), |deletion| (Some(deletion.at), deletion.by));
    }
    (
        meta.get(K_TRASHED_AT)
            .and_then(as_i64)
            .map(Timestamp::from_millis),
        meta.get(K_TRASHED_BY).and_then(as_string),
    )
}

fn write_trash_hint(meta: &LoroMap, deletions: Vec<ActiveDeletion>) -> Result<()> {
    if let Some(deletion) = deletions
        .into_iter()
        .max_by_key(|deletion| deletion.at.millis())
    {
        meta.insert(K_TRASHED_AT, deletion.at.millis())
            .map_err(loro_failed)?;
        match deletion.by {
            Some(who) => meta.insert(K_TRASHED_BY, who).map_err(loro_failed)?,
            None => meta.delete(K_TRASHED_BY).map_err(loro_failed)?,
        }
    } else {
        meta.delete(K_TRASHED_AT).map_err(loro_failed)?;
        meta.delete(K_TRASHED_BY).map_err(loro_failed)?;
    }
    Ok(())
}

/// The id a node names, if it can be read.
fn node_id(tree: &loro::LoroTree, tid: TreeID) -> Option<DocumentId> {
    tree.get_meta(tid)
        .ok()?
        .get(K_DOC_ID)
        .and_then(as_string)
        .as_deref()
        .and_then(DocumentId::parse)
}

fn as_string(v: ValueOrContainer) -> Option<String> {
    match v.as_value()? {
        LoroValue::String(s) => Some(s.to_string()),
        _ => None,
    }
}

fn as_i64(v: ValueOrContainer) -> Option<i64> {
    match v.as_value()? {
        LoroValue::I64(i) => Some(*i),
        _ => None,
    }
}

fn loro_failed(e: impl std::fmt::Display) -> Error {
    Error::new(Code::StorageFailed, e.to_string())
}

#[cfg(test)]
mod tests;
