// SPDX-License-Identifier: MPL-2.0
//! Typed local file prompts, rename receipts, and native-result presentation.
use super::*;
use crate::notepad_view::RenameOutcome;
use koru_api_client::directory_roots::*;
use koru_core::WorkspaceId;
use koru_workspace_host::directory_roots::rename::{
    Mutation, MutationFailure, MutationRequest, MutationResult, remap,
};
use std::sync::mpsc::{self, Receiver};
mod accessibility;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EntryAction {
    NewFile,
    NewFolder,
    Rename,
    /// To the system's Recycle Bin. No name is asked for: the entry is
    /// inspected, a folder asks its one question, and it goes.
    Recycle,
}
struct Draft {
    workspace: WorkspaceId,
    request: u64,
    target: DirectoryTarget,
    action: EntryAction,
    identity: Option<String>,
    subtree: bool,
    original_name: String,
    submitted_name: Option<String>,
    failed: bool,
    /// A folder made by *New folder*, whose name is then typed in its row
    /// (the user's 2026-12-03 note).
    then_rename: bool,
}
struct Inspect {
    workspace: WorkspaceId,
    request: u64,
    target: DirectoryTarget,
    /// What the inspection is for: a rename, or the Recycle Bin.
    action: EntryAction,
    receive: Receiver<Result<DirectoryEntryInfo, String>>,
    retry_name: Option<String>,
}
struct Rename {
    operation: u64,
    source: DirectoryTarget,
    subtree: bool,
    captured: std::collections::HashMap<u64, DirectoryTarget>,
}
#[derive(Default)]
pub(super) struct State {
    origin: Option<uuid::Uuid>,
    next: u64,
    draft: Option<Draft>,
    inspect: Option<Inspect>,
    pub(super) supported: Option<bool>,
    capability: Option<Receiver<bool>>,
    probed: bool,
    rename: Option<Rename>,
    pending_error: Option<String>,
    /// A just-made folder whose rename waits for its row to be listed.
    rename_when_shown: Option<DirectoryTarget>,
}
impl State {
    pub(super) fn deadline(&self) -> Option<Instant> {
        (self.inspect.is_some() || self.capability.is_some())
            .then(|| Instant::now() + std::time::Duration::from_millis(30))
    }
}
fn label(key: koru_i18n::Key) -> &'static str {
    koru_i18n::t(crate::format::lang(), key)
}
fn client() -> Result<koru_api_client::Client, String> {
    if cfg!(test) {
        return Err(label(koru_i18n::Key::DirectoryUnavailable).into());
    }
    match crate::search::gateway_root() {
        Some(root) => koru_api_client::Client::connect_at_first_party(
            koru_channel::segment(),
            root,
            &[READ_SCOPE, WRITE_SCOPE],
        ),
        None => koru_api_client::Client::connect_first_party(
            koru_channel::segment(),
            &[READ_SCOPE, WRITE_SCOPE],
        ),
    }
    .map_err(|e| e.to_string())
}
/// The row id an entry of an external folder has in the tree.
fn external_node(target: &DirectoryTarget) -> koru_core::NodeId {
    crate::panes::explore::ExploreView::external_node(target)
}
/// `base`, or `base (2)`, `base (3)`… — the first that none of `taken` is,
/// compared as the file system does on Windows and macOS: without case.
fn free_name(base: &str, taken: &[String]) -> String {
    let used = |name: &str| {
        taken
            .iter()
            .any(|t| t.to_lowercase() == name.to_lowercase())
    };
    if !used(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base} ({n})"))
        .find(|name| !used(name))
        .expect("an unbounded range has a free name")
}
fn destination(target: &DirectoryTarget, name: &str, rename: bool) -> Option<DirectoryTarget> {
    if name.is_empty()
        || matches!(name, "." | "..")
        || name.chars().any(|c| matches!(c, '/' | '\\' | '\0'))
    {
        return None;
    }
    let path = target.relative.to_path_buf().ok()?;
    let parent = if rename {
        path.parent()?
    } else {
        path.as_path()
    };
    Some(DirectoryTarget {
        root: target.root,
        relative: DirectoryPath::from_path(&parent.join(name)),
    })
}
impl MainView {
    pub(super) fn cancel_directory_entry_prompt(&mut self) {
        self.directory_mutations.draft = None;
        self.directory_mutations.inspect = None;
    }
    pub(super) fn start_directory_entry_prompt(
        &mut self,
        target: DirectoryTarget,
        action: EntryAction,
    ) {
        if self.directory_mutations.supported != Some(true) {
            return;
        }
        let Some(workspace) = self.current_workspace() else {
            return;
        };
        let retry_name = self
            .directory_mutations
            .draft
            .as_ref()
            .filter(|draft| {
                draft.failed
                    && draft.workspace == workspace
                    && draft.target == target
                    && draft.action == action
            })
            .and_then(|draft| draft.submitted_name.clone());
        self.directory_mutations.pending_error = None;
        self.directory_mutations
            .origin
            .get_or_insert_with(uuid::Uuid::new_v4);
        self.directory_mutations.next = self
            .directory_mutations
            .next
            .checked_add(1)
            .expect("directory prompt IDs exhausted");
        let request = self.directory_mutations.next;
        // Both act on the object that is there now, so both read its identity
        // first: an entry replaced since the menu opened is refused.
        if matches!(action, EntryAction::Rename | EntryAction::Recycle) {
            let (send, receive) = mpsc::channel();
            let path = target.clone();
            if !cfg!(test) {
                let _ = std::thread::Builder::new()
                    .name("directory-inspect".into())
                    .spawn(move || {
                        let result = client().and_then(|client| {
                            client
                                .directory_roots()
                                .inspect_entry(&path)
                                .map_err(|e| e.to_string())
                        });
                        let _ = send.send(result);
                    });
            }
            self.directory_mutations.inspect = Some(Inspect {
                workspace,
                request,
                target,
                action,
                receive,
                retry_name,
            });
        } else {
            let new_folder = action == EntryAction::NewFolder;
            let free = new_folder.then(|| {
                free_name(
                    label(koru_i18n::Key::DirectoryNewFolder),
                    &self.listed_names(&target),
                )
            });
            self.directory_mutations.draft = Some(Draft {
                workspace,
                request,
                target,
                action,
                identity: None,
                subtree: false,
                original_name: String::new(),
                submitted_name: None,
                failed: false,
                then_rename: new_folder,
            });
            // *New folder* makes the folder at once, under a name nothing in
            // it has, and its name is then typed in its row — as a Koru
            // folder's is.
            match free {
                Some(name) => self.submit_directory_entry_name(name),
                None => self.show_directory_name_prompt(retry_name.as_deref().unwrap_or("")),
            }
        }
    }
    /// The rename a just-made folder waits on, once its row is in the tree.
    pub(super) fn directory_rows_shown(&mut self) {
        let Some(target) = self.directory_mutations.rename_when_shown.clone() else {
            return;
        };
        let ready = self
            .directory_mutations
            .draft
            .as_ref()
            .is_some_and(|draft| draft.action == EntryAction::Rename && draft.target == target);
        if ready && self.explore.directory_row(external_node(&target)).is_some() {
            self.directory_mutations.rename_when_shown = None;
            let seed = self
                .directory_mutations
                .draft
                .as_ref()
                .map(|draft| draft.original_name.clone())
                .unwrap_or_default();
            self.show_directory_name_prompt(&seed);
        }
    }
    fn show_directory_name_prompt(&mut self, seed: &str) {
        let Some(draft) = &self.directory_mutations.draft else {
            return;
        };
        // An entry the tree shows is renamed in its row, like any row; one
        // that is not there yet (a folder just made) waits for it.
        if draft.action == EntryAction::Rename {
            let node = external_node(&draft.target);
            if self.explore.directory_row(node).is_some() {
                self.workspace_rename =
                    Some(WorkspaceRename::for_external(&mut self.engine, node, seed));
                return;
            }
            if self.directory_mutations.rename_when_shown.as_ref() == Some(&draft.target) {
                return;
            }
        }
        let purpose = match draft.action {
            EntryAction::NewFile => new_document::Purpose::DirectoryFile,
            EntryAction::NewFolder => new_document::Purpose::DirectoryFolder,
            EntryAction::Rename => new_document::Purpose::DirectoryRename,
            EntryAction::Recycle => return,
        };
        self.new_document = Some(new_document::NewDocument::directory(
            &mut self.engine,
            purpose,
            seed,
        ));
    }
    pub(super) fn submit_directory_entry_name(&mut self, name: String) {
        let Some(draft) = &self.directory_mutations.draft else {
            return;
        };
        if self.current_workspace() != Some(draft.workspace) {
            self.new_document = None;
            self.directory_mutations.draft = None;
            return;
        }
        let rename = matches!(draft.action, EntryAction::Rename);
        if rename && name == draft.original_name {
            self.new_document = None;
            self.directory_mutations.draft = None;
            return;
        }
        let Some(target) = destination(&draft.target, &name, rename) else {
            if let Some(prompt) = &mut self.new_document {
                prompt.set_hint(Some(label(koru_i18n::Key::DirectoryEntryName).into()));
            }
            return;
        };
        let mutation = match draft.action {
            EntryAction::Rename => Mutation::Rename {
                entry: RenameDirectoryEntry {
                    source: draft.target.clone(),
                    destination: target,
                    expected_identity: draft.identity.clone().expect("inspected before prompt"),
                },
                subtree: draft.subtree,
            },
            // Nothing is named on the way to the Recycle Bin.
            EntryAction::Recycle => return,
            EntryAction::NewFile | EntryAction::NewFolder => {
                Mutation::Create(CreateDirectoryEntry {
                    target,
                    kind: if matches!(draft.action, EntryAction::NewFile) {
                        DirectoryCreateKind::File
                    } else {
                        DirectoryCreateKind::Directory
                    },
                })
            }
        };
        let request = MutationRequest {
            origin: self.directory_mutations.origin.unwrap(),
            request: draft.request,
            workspace: draft.workspace,
            mutation,
        };
        if let Some(draft) = &mut self.directory_mutations.draft {
            draft.submitted_name = Some(name);
            draft.failed = false;
        }
        self.new_document = None;
        self.ask_pane(PaneRequest::MutateDirectoryEntry(request));
    }
    /// **Send the inspected entry to the Recycle Bin**: the one the menu was
    /// opened over, by the identity read when it was chosen.
    pub(super) fn submit_directory_recycle(&mut self) {
        let Some(draft) = &self.directory_mutations.draft else {
            return;
        };
        if draft.action != EntryAction::Recycle {
            return;
        }
        let Some(identity) = draft.identity.clone() else {
            return;
        };
        if self.current_workspace() != Some(draft.workspace) {
            self.directory_mutations.draft = None;
            return;
        }
        let request = MutationRequest {
            origin: *self
                .directory_mutations
                .origin
                .get_or_insert_with(uuid::Uuid::new_v4),
            request: draft.request,
            workspace: draft.workspace,
            mutation: Mutation::Recycle {
                entry: RecycleDirectoryEntry {
                    target: draft.target.clone(),
                    expected_identity: identity,
                },
                subtree: draft.subtree,
            },
        };
        self.ask_pane(PaneRequest::MutateDirectoryEntry(request));
    }
    /// The folder's question was answered no, or put away: nothing happens.
    pub(super) fn cancel_directory_recycle(&mut self) {
        if self
            .directory_mutations
            .draft
            .as_ref()
            .is_some_and(|draft| draft.action == EntryAction::Recycle)
        {
            self.directory_mutations.draft = None;
        }
    }
    /// **A file that went to the Recycle Bin closes its tab**, and so does
    /// each file inside a folder that went. A tab holding edits its file never
    /// got stays open: it has the only copy of them, and it says its file is
    /// gone the way it does when one is removed outside Koru.
    fn close_recycled_tabs(&mut self, source: &DirectoryTarget, subtree: bool) {
        let mut closed = Vec::new();
        for (_, group) in self.panes.iter_groups_mut() {
            let mut close = Vec::new();
            for (index, tab) in group.tabs_mut().iter_mut().enumerate() {
                let id = tab.id;
                let Some(file) = tab.notepad_view_mut() else {
                    continue;
                };
                if remap(file.target(), source, source, subtree).is_none() {
                    continue;
                }
                if file.requires_close_guard() {
                    file.request_check();
                } else {
                    close.push(index);
                    closed.push(id);
                }
            }
            let changed = !close.is_empty();
            for index in close.into_iter().rev() {
                group.take_tab(index);
            }
            if group.is_empty() {
                *group = panes::TabGroup::new(tab::Tab::welcome());
            }
            if changed {
                group.slides.clear();
            }
        }
        for id in closed {
            self.forget_file_tab(id);
        }
        self.ensure_tab_visible(self.tabs().active());
    }
    pub(super) fn maintain_directory_mutations(&mut self) -> bool {
        let mut changed = false;
        if !self.blockers().is_blocking()
            && let Some(message) = self.directory_mutations.pending_error.take()
        {
            changed |= self.report_error(koru_workspace_host::ErrorReport::new(
                label(koru_i18n::Key::DirectoryError),
                message,
            ));
        }
        if !self.directory_mutations.probed
            && self.current_workspace().is_some()
            && !self.search_only
        {
            self.directory_mutations.probed = true;
            let (send, receive) = mpsc::channel();
            if !cfg!(test) {
                let _ = std::thread::Builder::new()
                    .name("directory-capability".into())
                    .spawn(move || {
                        let _ = send.send(client().is_ok_and(|client| {
                            client
                                .capabilities()
                                .iter()
                                .any(|cap| cap == "directory-mutations")
                        }));
                    });
            }
            self.directory_mutations.capability = Some(receive);
        }
        if let Some(receive) = &self.directory_mutations.capability {
            let result = match receive.try_recv() {
                Ok(value) => Some(value),
                Err(mpsc::TryRecvError::Disconnected) => Some(false),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(value) = result {
                self.directory_mutations.supported = Some(value);
                self.explore.directory_tree.can_mutate = value;
                self.directory_mutations.capability = None;
                changed = true;
            }
        }
        if let Some(pending) = &self.directory_mutations.inspect {
            let result = match pending.receive.try_recv() {
                Ok(value) => Some(value),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(label(koru_i18n::Key::DirectoryUnavailable).into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                let pending = self.directory_mutations.inspect.take().unwrap();
                if self.current_workspace() == Some(pending.workspace)
                    && self.directory_mutations.next == pending.request
                    && self.new_document.is_none()
                    && !self.blockers().is_blocking()
                {
                    match result {
                        Ok(info) => {
                            let seed = info.entry.name.clone();
                            let folder = info.entry.kind == DirectoryEntryKind::Directory;
                            self.directory_mutations.draft = Some(Draft {
                                workspace: pending.workspace,
                                request: pending.request,
                                target: DirectoryTarget {
                                    root: pending.target.root,
                                    relative: info.entry.relative,
                                },
                                action: pending.action,
                                identity: Some(info.identity),
                                subtree: folder,
                                original_name: seed.clone(),
                                submitted_name: None,
                                failed: false,
                                then_rename: false,
                            });
                            match pending.action {
                                // A folder asks first: all it holds goes with
                                // it. A file goes at once; either comes back
                                // from the Recycle Bin.
                                EntryAction::Recycle if folder => {
                                    self.confirm_directory_recycle(&seed)
                                }
                                EntryAction::Recycle => self.submit_directory_recycle(),
                                _ => self.show_directory_name_prompt(
                                    pending.retry_name.as_deref().unwrap_or(&seed),
                                ),
                            }
                        }
                        Err(message) => {
                            self.report_error(koru_workspace_host::ErrorReport::new(
                                label(koru_i18n::Key::DirectoryError),
                                message,
                            ));
                        }
                    }
                }
                changed = true;
            }
        }
        changed
    }
    pub(super) fn prepare_entry_rename(
        &mut self,
        operation: u64,
        source: &DirectoryTarget,
        subtree: bool,
        capture: bool,
    ) -> bool {
        if self
            .directory_mutations
            .rename
            .as_ref()
            .is_some_and(|old| old.operation != operation)
        {
            return false;
        }
        let mut captured = std::collections::HashMap::new();
        let mut accepted = true;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                let id = tab.id;
                if let Some(file) = tab.notepad_view_mut() {
                    if remap(file.target(), source, source, subtree).is_some() {
                        accepted &= file.begin_rename(operation);
                        if capture {
                            captured.insert(id, file.target().clone());
                        }
                    }
                }
            }
        }
        self.directory_mutations.rename = Some(Rename {
            operation,
            source: source.clone(),
            subtree,
            captured,
        });
        accepted
    }
    pub(super) fn join_directory_rename(&self, tab: &mut Tab) {
        if let (Some(rename), Some(file)) =
            (&self.directory_mutations.rename, tab.notepad_view_mut())
        {
            if remap(
                file.target(),
                &rename.source,
                &rename.source,
                rename.subtree,
            )
            .is_some()
            {
                file.begin_rename(rename.operation);
            }
        }
    }
    pub(super) fn finish_entry_mutation(
        &mut self,
        operation: u64,
        request: &MutationRequest,
        result: &Result<MutationResult, MutationFailure>,
    ) {
        if let (Mutation::Rename { entry, subtree }, Err(failure)) = (&request.mutation, result) {
            if failure.unconfirmed {
                self.directory_files
                    .recents
                    .forget_entry(&entry.source, *subtree);
                self.recents_stale = true;
            }
        }
        let matching = self
            .directory_mutations
            .rename
            .as_ref()
            .is_some_and(|rename| rename.operation == operation);
        let receipt = matching.then(|| self.directory_mutations.rename.take().unwrap());
        if let Some(receipt) = receipt {
            for (_, group) in self.panes.iter_groups_mut() {
                for tab in group.tabs_mut().iter_mut() {
                    let id = tab.id;
                    if let Some(file) = tab.notepad_view_mut() {
                        let outcome = match result {
                            Ok(MutationResult::Renamed(renamed)) => {
                                let target = DirectoryTarget {
                                    root: renamed.source.root,
                                    relative: renamed.entry.entry.relative.clone(),
                                };
                                if receipt.captured.get(&id) == Some(file.target()) {
                                    remap(file.target(), &renamed.source, &target, receipt.subtree)
                                        .map_or(RenameOutcome::Detached, RenameOutcome::Moved)
                                } else {
                                    RenameOutcome::Detached
                                }
                            }
                            Err(failure) if failure.unconfirmed => RenameOutcome::Unconfirmed,
                            _ => RenameOutcome::Unchanged,
                        };
                        file.finish_rename(operation, outcome);
                        if file.target().root == receipt.source.root {
                            file.request_check();
                        }
                        tab.label = file.name().to_owned();
                    }
                }
            }
        }
        if let Ok(MutationResult::Renamed(renamed)) = result {
            let target = DirectoryTarget {
                root: renamed.source.root,
                relative: renamed.entry.entry.relative.clone(),
            };
            let subtree = matches!(&request.mutation, Mutation::Rename { subtree: true, .. });
            self.directory_files
                .recents
                .remap(&renamed.source, &target, subtree);
            // A mention follows its folder: the pill's id stays, and what it
            // names is where the folder now is.
            self.directory_files
                .mentions
                .remap(&renamed.source, &target, subtree);
            // ...and so does the way its page is looked at.
            self.library_views.remap(&renamed.source, &target, subtree);
            self.recents_stale = true;
            self.directory_entry_changed(&renamed.source, Some(&target), subtree);
        } else if let Mutation::Create(entry) = &request.mutation {
            if result.is_ok() {
                self.directory_entry_changed(&entry.target, None, false);
            }
        }
        match (&request.mutation, result) {
            (Mutation::Recycle { .. }, Ok(MutationResult::Recycled(recycled))) => {
                let subtree = recycled.kind == DirectoryEntryKind::Directory;
                self.directory_files
                    .recents
                    .forget_entry(&recycled.target, subtree);
                self.recents_stale = true;
                self.close_recycled_tabs(&recycled.target, subtree);
                // Its row, the rows inside it and any page over it: gone as
                // they are when it is removed outside Koru.
                self.disk_entry_gone(&recycled.target);
                self.refresh_directory_tree();
            }
            // It may be gone all the same: what is there is read again.
            (Mutation::Recycle { entry, subtree }, Err(failure)) if failure.unconfirmed => {
                self.directory_files
                    .recents
                    .forget_entry(&entry.target, *subtree);
                self.recents_stale = true;
                self.directory_ui.refresh_requested.set(true);
            }
            _ => {}
        }
        if self.directory_mutations.origin == Some(request.origin)
            && self
                .directory_mutations
                .draft
                .as_ref()
                .is_some_and(|draft| draft.request == request.request)
        {
            match result {
                Ok(answer) => {
                    let then_rename = self
                        .directory_mutations
                        .draft
                        .take()
                        .is_some_and(|draft| draft.then_rename);
                    if self.current_workspace() == Some(request.workspace)
                        && !self.blockers().is_blocking()
                    {
                        match answer {
                            MutationResult::Created(info) => {
                                let root = match &request.mutation {
                                    Mutation::Create(entry) => entry.target.root,
                                    _ => unreachable!(),
                                };
                                let made = DirectoryTarget {
                                    root,
                                    relative: info.entry.relative.clone(),
                                };
                                self.open_directory_search_target(
                                    request.workspace,
                                    made.clone(),
                                    info.entry.kind,
                                    None,
                                );
                                if then_rename {
                                    self.directory_mutations.rename_when_shown = Some(made.clone());
                                    self.start_directory_entry_prompt(made, EntryAction::Rename);
                                }
                            }
                            MutationResult::Renamed(_) | MutationResult::Recycled(_) => {}
                        }
                    }
                }
                Err(failure) => {
                    if let Some(draft) = &mut self.directory_mutations.draft {
                        draft.failed = true;
                    }
                    self.directory_mutations.pending_error = Some(failure.message.clone());
                }
            }
        }
        self.mark_tab_widths_stale();
        self.size_visible_groups();
    }
}
