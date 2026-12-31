// SPDX-License-Identifier: MPL-2.0
//! The public batch import, made repeatable and owned.
//!
//! `POST /v1/workspaces/{id}/documents/import` lists many documents as one
//! change to a workspace's list. The web clipper publishes through it
//! (`docs/features/web-clipper/TECHNICAL.final.md` §10, D21 and D31 to D36,
//! D43, D44), which asks three things of it that the first version did not
//! do:
//!
//! - **Sent again, it finishes what an interrupted try left** (P3). An
//!   import that stored a body and was cut off before the list was written
//!   used to leave a row that answered `document_exists` for ever and was
//!   never listed. Such a leftover is now listed, keeping the content
//!   already there; nothing is ever merged into it.
//! - **It decides whose page an id is before it writes** (rows S0 to S10).
//!   An id this list once held, one another workspace owns, or one removed
//!   for good is refused, for a fresh write as much as for a leftover.
//! - **Asked to, it stores all of a request or none of it** (D32): the
//!   `together` mode the clipper uses to list Web clips and its first clip
//!   in one change.
//!
//! Every importer that calls the route without `together` keeps its
//! per-entry answers.

use super::*;
use crate::manifest::HeldBefore;
use std::collections::HashSet;

/// How a batch import treats one entry's refusal.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum BatchImportMode {
    /// One entry's refusal is its own and the rest are stored. What every
    /// importer has had since the batch import was added.
    #[default]
    EachOnItsOwn,
    /// One refusal stores nothing and every entry answers with it (D32). An
    /// entry another entry names as its parent, already listed and not in
    /// Trash, counts as done and is left exactly as it is (D36). The parent
    /// of every entry must be listed and outside Trash at the moment of
    /// writing, whether or not it is part of the request.
    Together,
}

/// What the Store read about one entry before taking the list.
///
/// Read first because answering it can open other workspaces, which the
/// borrow of this workspace's open state cannot do at the same time. It is
/// all read under the one Store lock this call holds, so nothing it reads
/// can change before the entry is decided.
struct Facts {
    frozen: bool,
    purged: bool,
    /// The catalog names another workspace that keeps its claim, by the
    /// same rule [`Store::locate`] uses.
    located_elsewhere: bool,
    /// Another live workspace's list holds the id. Asked only where it
    /// decides something: a leftover body here, and a together parent not
    /// held here (D44).
    claimed_elsewhere: bool,
    /// A leftover's own accepted edits could not be made durable first.
    leftover_unflushed: Option<Error>,
}

/// What a decided entry writes.
enum Write {
    /// Row S10: nothing here yet.
    Fresh,
    /// Row S8, an empty leftover: it takes the snapshot sent. Carries the
    /// row's time, to put it back as it was found.
    FillEmpty(Timestamp),
    /// Row S8, a leftover with content: listed with the content it has.
    KeepContent,
}

enum Decision {
    Refuse(Error),
    /// D36: a together parent already listed and outside Trash.
    Satisfied,
    Write(Write),
}

/// A body this call changed, so that a failure before the list is durable
/// can return every row to how it was found.
enum Written {
    Created(DocumentId),
    Filled(DocumentId, Timestamp),
}

/// What [`Store::import_documents_answered`] did once the list's earlier
/// changes were written.
#[derive(Debug)]
pub struct ImportAnswer {
    /// One answer per entry, in order, or the error that stopped the import
    /// after that write.
    pub outcome: Result<Vec<Result<DocumentId>>>,
    /// The bytes for the list's room, from its durable version before the
    /// first write: the earlier changes that write drained, and the import's
    /// own change when it was made. **Sent whatever the outcome**, since a
    /// window never told of a drained change would not learn it from any
    /// later message, each of which starts after it. Empty when there is
    /// nothing.
    pub room: Vec<u8>,
}

fn exists(message: &str) -> Error {
    Error::new(Code::DocumentExists, message)
}

/// Row S0's failure. The import answers `storage_failed` whatever the
/// underlying code, because nothing of the request was looked at.
pub(super) fn earlier_list_changes_failed(error: Error) -> Error {
    let detail = if error.message().is_empty() {
        error.code().as_str().to_owned()
    } else {
        error.message().to_owned()
    };
    Error::new(
        Code::StorageFailed,
        format!("earlier changes to the workspace's list could not be stored: {detail}"),
    )
}

impl<C: Catalog, B: Backend> Store<C, B> {
    /// Import many documents as one change to the workspace, in the given
    /// [`BatchImportMode`].
    ///
    /// **Row S0 comes first.** An earlier change to the list can be accepted
    /// and still be waiting to be written (a sync batch whose later frame was
    /// refused returns before its flush). The import's own change is stored
    /// relative to the list in memory, so on a restart the list would not
    /// replay it. The list is therefore flushed under the lock before
    /// anything else; if that fails, nothing is written and the call answers
    /// `storage_failed`.
    ///
    /// **Each entry is then decided by rows S1 to S10**
    /// (`docs/features/web-clipper/TECHNICAL.final.md` §10), the first that
    /// matches winning. Ownership refusals answer `document_exists`, which a
    /// caller that chose the id meets with its own read of the lists.
    ///
    /// **The durable point is the list's commit.** Before it, any failure
    /// returns every row to how it was found. After it the call succeeds: the
    /// bodies are kept, and a failure to rewrite the listing or record a
    /// location is left to the repair that opening a workspace runs.
    ///
    /// Returns one answer per entry, in order, and the bytes to send to the
    /// list's room. Those start at the list's last durable version from
    /// before the flush, so a window that was never told of a drained change
    /// learns it with this one. They are empty when the list did not change.
    /// A failure after the flush drops them; a caller that sends to the room
    /// uses [`Self::import_documents_answered`], which keeps them.
    pub fn import_documents_with(
        &mut self,
        workspace: WorkspaceId,
        documents: Vec<ImportDocument>,
        mode: BatchImportMode,
        at: Timestamp,
    ) -> Result<(Vec<Result<DocumentId>>, Vec<u8>)> {
        let answer = self.import_documents_answered(workspace, documents, mode, at)?;
        answer.outcome.map(|outcomes| (outcomes, answer.room))
    }

    /// [`Self::import_documents_with`], keeping the room's bytes on every
    /// answer once the list's earlier changes are written. An error here
    /// means nothing was written.
    pub fn import_documents_answered(
        &mut self,
        workspace: WorkspaceId,
        documents: Vec<ImportDocument>,
        mode: BatchImportMode,
        at: Timestamp,
    ) -> Result<ImportAnswer> {
        let together = mode == BatchImportMode::Together;
        self.ensure_open(workspace)?;
        // S0.
        let durable_before = self.durable_manifest_version(workspace);
        self.flush_workspace_manifest(workspace, at)
            .map_err(earlier_list_changes_failed)?;
        // From here on, every answer carries what the flush drained.
        let stopped = |store: &Self, error: Error| ImportAnswer {
            outcome: Err(error),
            room: store.drained_since(workspace, durable_before.as_ref()),
        };
        if let Err(error) = self.ensure_open(workspace) {
            return Ok(stopped(self, error));
        }

        let parents: HashSet<DocumentId> = if together {
            documents.iter().filter_map(|entry| entry.parent).collect()
        } else {
            HashSet::new()
        };
        let facts = match self.import_facts(workspace, &documents, &parents, at) {
            Ok(facts) => facts,
            Err(error) => return Ok(stopped(self, error)),
        };
        if let Err(error) = self.ensure_open(workspace) {
            return Ok(stopped(self, error));
        }

        let count = documents.len();
        let open = self.open.get_mut(&workspace).expect("just opened");
        let manifest_id = open.manifest_id;
        let manifest_before = match open.manifest.export_snapshot() {
            Ok(snapshot) => snapshot,
            Err(error) => return Ok(stopped(self, error)),
        };
        let open = self.open.get_mut(&workspace).expect("just opened");
        let before = open.manifest.version();
        let broadcast_base = durable_before.unwrap_or_else(|| before.clone());
        let history = open.manifest.history();

        let mut outcomes: Vec<Result<DocumentId>> = Vec::with_capacity(count);
        let mut written: Vec<Written> = Vec::new();
        let mut listed: Vec<DocumentId> = Vec::new();
        let mut refused_whole: Option<Error> = None;
        let mut broken: Option<Error> = None;

        for (document, facts) in documents.into_iter().zip(facts) {
            let id = document.id;
            let is_parent = parents.contains(&id);
            let decision = decide(
                open,
                manifest_id,
                &history,
                &document,
                &facts,
                together,
                is_parent,
            )
            .unwrap_or_else(Decision::Refuse);
            let write = match decision {
                Decision::Refuse(error) => {
                    if together {
                        refused_whole = Some(error);
                        break;
                    }
                    outcomes.push(Err(error));
                    continue;
                }
                Decision::Satisfied => {
                    outcomes.push(Err(exists(
                        "already in this manifest; the entries under it were stored",
                    )));
                    continue;
                }
                Decision::Write(write) => write,
            };

            let body = match write {
                Write::Fresh => match open.repo.create_document(id, DocumentKind::Document, at) {
                    Err(error) => Err(error),
                    Ok(()) => match commit_body(open, id, document.snapshot, at) {
                        Ok(()) => Ok(Some(Written::Created(id))),
                        Err(error) => {
                            let _ = open.repo.drop_document(id);
                            Err(error)
                        }
                    },
                },
                Write::FillEmpty(found_at) => {
                    // An empty replica may be open; it would otherwise go on
                    // answering for the document with nothing in it.
                    open.remove_document(&id);
                    open.windows.remove(&id);
                    commit_body(open, id, document.snapshot, at)
                        .map(|()| Some(Written::Filled(id, found_at)))
                }
                Write::KeepContent => Ok(None),
            };
            let body = match body {
                Ok(body) => body,
                Err(error) => {
                    if together {
                        refused_whole = Some(error);
                        break;
                    }
                    outcomes.push(Err(error));
                    continue;
                }
            };
            // Every refusal the list gives by rule was asked above, so an
            // error here is the list itself failing part-way: the batch
            // cannot be trusted past it.
            if let Err(error) = open.manifest.add_document_at_with_mime_and_trash(
                id,
                &document.title,
                &document.kind,
                document.mime.as_deref(),
                document.parent,
                document.index,
                document.trashed_at,
            ) {
                written.extend(body);
                broken = Some(error);
                break;
            }
            written.extend(body);
            listed.push(id);
            outcomes.push(Ok(id));
        }

        let drained = |open: &Open<B::Workspace>| -> Vec<u8> {
            if broadcast_base == open.manifest.version() {
                Vec::new()
            } else {
                open.manifest
                    .export_updates_since(&broadcast_base)
                    .unwrap_or_default()
            }
        };

        let answer = |outcome, open: &Open<B::Workspace>| ImportAnswer {
            outcome,
            room: drained(open),
        };
        if let Some(error) = broken {
            put_back(open, &manifest_before, written);
            return Ok(answer(Err(error), open));
        }
        if let Some(cause) = refused_whole {
            put_back(open, &manifest_before, written);
            let answers = (0..count)
                .map(|_| Err(Error::new(cause.code(), cause.message())))
                .collect();
            return Ok(answer(Ok(answers), open));
        }
        if listed.is_empty() {
            return Ok(answer(Ok(outcomes), open));
        }

        // Debug builds only: a cut between the bodies and the list's commit,
        // for trying the publication against a running Store (web clipper
        // TECHNICAL §19 item 18).
        #[cfg(debug_assertions)]
        cut_here();

        let delta = match open.manifest.export_updates_since(&before) {
            Ok(delta) => delta,
            Err(error) => {
                put_back(open, &manifest_before, written);
                return Ok(answer(Err(error), open));
            }
        };
        if let Err(error) = commit_one(
            open,
            workspace,
            &mut self.committed,
            &mut self.sync_dirty,
            manifest_id,
            delta.clone(),
            at,
            crate::ports::UpdateOrigin::Store,
        ) {
            // Undone in memory; what the flush drained is durable and still
            // goes to the room.
            put_back(open, &manifest_before, written);
            return Ok(answer(Err(error), open));
        }

        // The durable point. Nothing below may fail the call.
        if let Err(error) = open.repo.reindex(&open.manifest.entries()) {
            tracing::warn!(
                %workspace,
                code = error.code().as_str(),
                "imported documents are listed; the listing will be rebuilt when the workspace next opens"
            );
        }
        let broadcast = open
            .manifest
            .export_updates_since(&broadcast_base)
            .unwrap_or(delta);
        for id in &listed {
            if let Err(error) = self.catalog.record_location(*id, workspace) {
                tracing::warn!(
                    document = %id,
                    %workspace,
                    code = error.code().as_str(),
                    "an imported document is listed; its location will be recorded when the workspace next opens"
                );
            }
        }
        Ok(ImportAnswer {
            outcome: Ok(outcomes),
            room: broadcast,
        })
    }

    /// The list's changes since `durable_before`: what a flush wrote that
    /// open windows may not have been sent. Empty when the base is unknown,
    /// nothing changed, or the workspace is not open.
    pub(super) fn drained_since(
        &self,
        workspace: WorkspaceId,
        durable_before: Option<&loro::VersionVector>,
    ) -> Vec<u8> {
        let (Some(base), Some(open)) = (durable_before, self.open.get(&workspace)) else {
            return Vec::new();
        };
        if *base == open.manifest.version() {
            return Vec::new();
        }
        open.manifest.export_updates_since(base).unwrap_or_default()
    }

    /// The list's version as last written, or `None` when the stored vector
    /// cannot be read (and then the drained change is not sent on; the
    /// import's own change still is).
    pub(super) fn durable_manifest_version(
        &self,
        workspace: WorkspaceId,
    ) -> Option<loro::VersionVector> {
        let open = self.open.get(&workspace)?;
        let state = open.repo.document(open.manifest_id).ok()??;
        loro::VersionVector::decode(&state.version_vector).ok()
    }

    fn import_facts(
        &mut self,
        workspace: WorkspaceId,
        documents: &[ImportDocument],
        parents: &HashSet<DocumentId>,
        at: Timestamp,
    ) -> Result<Vec<Facts>> {
        let purged = self.purge_events(workspace)?;
        let mut others: Option<Vec<WorkspaceId>> = None;
        let mut facts = Vec::with_capacity(documents.len());
        for document in documents {
            let id = document.id;
            let (held_here, body_here, is_list) = {
                let open = &self.open[&workspace];
                (
                    open.manifest.contains(id),
                    open.repo.document(id)?.is_some(),
                    open.is_manifest(id),
                )
            };
            let frozen = self.document_purge_frozen(workspace, id)?;
            let located_elsewhere = !held_here && self.located_elsewhere(workspace, id)?;
            let asks_lists = !held_here && (body_here || parents.contains(&id));
            let claimed_elsewhere =
                asks_lists && self.held_by_another_list(workspace, id, &mut others)?;
            // A leftover listed with the content it has must have that
            // content durable before the list points at it.
            let leftover_unflushed = if !held_here && body_here && !is_list {
                self.ensure_open(workspace)?;
                self.flush(workspace, id, at).err()
            } else {
                None
            };
            facts.push(Facts {
                frozen,
                purged: purged.contains(&id),
                located_elsewhere,
                claimed_elsewhere,
                leftover_unflushed,
            });
        }
        Ok(facts)
    }

    /// Row S6: the catalog names another workspace, and that workspace keeps
    /// its claim by [`Store::locate`]'s own rule (it lists the id, or holds
    /// its bytes, or cannot be opened to say otherwise). A stale row is not a
    /// claim, and is left for `locate` to repair.
    fn located_elsewhere(&mut self, here: WorkspaceId, id: DocumentId) -> Result<bool> {
        let Some(owner) = self.catalog.locate(id)? else {
            return Ok(false);
        };
        if owner == here {
            return Ok(false);
        }
        Ok(!self.owner_disclaims(owner, id)? || self.workspace_holds_document(owner, id)?)
    }

    /// Whether another live workspace's list holds `id` (D31, D44). A list
    /// can reach this computer before anything else about a move, so nothing
    /// a location lookup reads shows the claim. A workspace that cannot be
    /// opened is counted as claiming: ownership that cannot be read is
    /// unclear, and unclear ownership writes nothing (D35).
    fn held_by_another_list(
        &mut self,
        here: WorkspaceId,
        id: DocumentId,
        others: &mut Option<Vec<WorkspaceId>>,
    ) -> Result<bool> {
        if others.is_none() {
            *others = Some(
                self.catalog
                    .workspaces()?
                    .into_iter()
                    .filter(|workspace| workspace.id != here && workspace.deleted_at.is_none())
                    .map(|workspace| workspace.id)
                    .collect(),
            );
        }
        for other in others.clone().unwrap_or_default() {
            if self.ensure_open(other).is_err() {
                return Ok(true);
            }
            // Opening can find a workspace deleted by a peer and close it.
            if self
                .open
                .get(&other)
                .is_some_and(|open| open.manifest.contains(id))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Rows S1 to S10 for one entry; the first that matches wins.
fn decide<W: WorkspaceRepo + DocumentIndex>(
    open: &Open<W>,
    manifest_id: DocumentId,
    history: &crate::manifest::ManifestHistory,
    document: &ImportDocument,
    facts: &Facts,
    together: bool,
    is_parent: bool,
) -> Result<Decision> {
    let id = document.id;
    if document.snapshot.is_empty() {
        return Ok(Decision::Refuse(Error::new(
            Code::InvalidRequest,
            "an imported document snapshot is empty",
        )));
    }
    // S1, S2.
    if open.manifest.contains(id) {
        if together && is_parent && !open.manifest.is_trashed(id) {
            return Ok(Decision::Satisfied);
        }
        return Ok(Decision::Refuse(exists("already in this manifest")));
    }
    // S3, S4.
    match history.held_before(id) {
        HeldBefore::Yes => {
            return Ok(Decision::Refuse(exists(
                "this workspace's list held this document before and let it go",
            )));
        }
        HeldBefore::Unknown if together => {
            return Ok(Decision::Refuse(exists(
                "this workspace's list history is incomplete, so whose page this is cannot be known",
            )));
        }
        HeldBefore::Unknown | HeldBefore::No => {}
    }
    // S5.
    if facts.frozen || facts.purged {
        return Ok(Decision::Refuse(Error::bare(Code::InvalidRequest)));
    }
    // S6.
    if facts.located_elsewhere {
        return Ok(Decision::Refuse(exists(
            "this document belongs to another workspace",
        )));
    }
    // S7.
    if together && is_parent && facts.claimed_elsewhere {
        return Ok(Decision::Refuse(exists(
            "another workspace's list holds this document",
        )));
    }
    let write = match open.repo.document(id)? {
        // S10.
        None => Write::Fresh,
        Some(state) => {
            if let Some(error) = &facts.leftover_unflushed {
                return Ok(Decision::Refuse(Error::new(error.code(), error.message())));
            }
            // S9: anything D34 does not let the import finish.
            let finishable = id != manifest_id
                && state.kind == DocumentKind::Document
                && !facts.claimed_elsewhere
                // A seeded create binds its id to its request, and only the
                // seeded route may finish it. `Unknown` is a row with no
                // binding; an unreadable binding is not finished either.
                && matches!(
                    open.repo.creation_origin(id),
                    Ok(crate::ports::CreationOriginLookup::Missing
                        | crate::ports::CreationOriginLookup::Unknown)
                );
            if !finishable {
                return Ok(Decision::Refuse(exists("already in this workspace")));
            }
            // S8. Empty by `discard_empty_replica_document`'s own tests.
            let empty = open
                .documents
                .get(&id)
                .is_none_or(|live| live.version().is_empty())
                && open.repo.update_count(id)? == 0
                && open.repo.checkpoints(id)?.is_empty();
            if empty {
                Write::FillEmpty(state.updated_at)
            } else {
                Write::KeepContent
            }
        }
    };
    // `contains` and `is_trashed` are the parent's page, not one entry of it:
    // a Web clips with two entries is listed once, and in Trash when either
    // entry is (D37, D46). A clip registered under it goes under its winner.
    if let Some(parent) = document.parent {
        if !open.manifest.contains(parent) {
            return Ok(Decision::Refuse(Error::bare(Code::DocumentNotFound)));
        }
        // D36: on every together path, the clip alone included.
        if together && open.manifest.is_trashed(parent) {
            return Ok(Decision::Refuse(Error::new(
                Code::DocumentNotFound,
                "the parent is in Trash",
            )));
        }
    }
    Ok(Decision::Write(write))
}

fn commit_body<W: WorkspaceRepo + DocumentIndex>(
    open: &mut Open<W>,
    id: DocumentId,
    snapshot: Vec<u8>,
    at: Timestamp,
) -> Result<()> {
    open.repo
        .commit_updates(&crate::ports::UpdateBatch {
            document: id,
            updates: vec![snapshot],
            version_vector: Vec::new(),
            frontiers: Vec::new(),
            received_at: at,
            origins: vec![crate::ports::UpdateOrigin::Store],
        })
        .map(|_| ())
}

/// Before the durable point: the list as it was, and every row as it was
/// found. Best effort, as the first version's rollback was; a row this
/// cannot put back is an unlisted body, which the next try finishes.
fn put_back<W: WorkspaceRepo + DocumentIndex>(
    open: &mut Open<W>,
    manifest_before: &[u8],
    written: Vec<Written>,
) {
    if let Ok(restored) = Manifest::from_snapshot(manifest_before) {
        open.manifest = restored;
    }
    for written in written.into_iter().rev() {
        match written {
            Written::Created(id) => {
                let _ = open.repo.drop_document(id);
            }
            Written::Filled(id, found_at) => {
                open.remove_document(&id);
                open.windows.remove(&id);
                if open.repo.drop_document(id).is_ok() {
                    let _ = open
                        .repo
                        .create_document(id, DocumentKind::Document, found_at);
                }
            }
        }
    }
}

/// **Debug builds only.** If the file `KORU_DEBUG_CUT_IMPORT` names exists,
/// remove it and stop the process here, after the bodies are written and
/// before the list is committed, as a crash there would. Removing the file
/// first makes it one cut a file: the restarted Store goes on normally.
#[cfg(debug_assertions)]
fn cut_here() {
    let Some(path) = std::env::var_os(koru_env::name::KORU_DEBUG_CUT_IMPORT) else {
        return;
    };
    if std::fs::remove_file(&path).is_ok() {
        tracing::warn!("KORU_DEBUG_CUT_IMPORT: stopping between the bodies and the list commit");
        std::process::abort();
    }
}
