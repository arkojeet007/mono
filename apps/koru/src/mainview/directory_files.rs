// SPDX-License-Identifier: MPL-2.0

//! Local file work is addressed by a tab instance and the editor's request
//! ticket. A late reply can never write into a replacement tab or buffer.
use super::*;
use crate::notepad_view::{FileFailure, NotepadRequest, NotepadView, ReadTicket};
use koru_api_client::directory_roots::*;
use koru_workspace_host::directory_roots::session::{FileTabRef, FolderMentions, RecentFiles};
use std::{
    cell::Cell,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

mod ime;

#[derive(Default)]
pub(super) struct DirectoryFiles {
    pub(super) recents: RecentFiles,
    /// The folders on disk this device's documents mention, by the id each
    /// mention's pill carries. Kept in the local settings: a document never
    /// says where a folder is.
    pub(super) mentions: FolderMentions,
    /// What `@` offers of the folders on disk, each under the id its pill
    /// would carry: the one it is already mentioned under, else one made for
    /// the offer, which is kept only if the folder is chosen.
    pub(super) mention_offer: std::collections::HashMap<DirectoryTarget, uuid::Uuid>,
    /// The same offer as the picker's rows, in the tree's order.
    pub(super) mention_choices: Vec<koru_editor::components::entity_picker::ExtraChoice>,
    jobs: Vec<Job>,
    copies: Vec<(u64, u64, Vec<u8>)>,
    /// Copies a tab becomes once written, `(tab, request, revision)`: a
    /// preview's *Add to folder*, or a tab that cannot save to its own file.
    /// Only while the tab is still at that revision — typing during the
    /// picker keeps the tab where it is.
    adopting: Vec<(u64, u64, u64)>,
    restored: Vec<u64>,
    explicit_loads: std::collections::HashSet<u64>,
    pub(super) reactivated: Cell<bool>,
    focused: Option<u64>,
    /// Copies that failed this pass, said in a toast once the views are done.
    failed_copies: Vec<String>,
    /// What the last *Copy path* or *Copy details* put on the clipboard.
    #[cfg(test)]
    pub(super) clipboard: Option<String>,
}
struct Job {
    tab: u64,
    operation: Operation,
    receiver: Receiver<Reply>,
}
#[derive(Clone, Copy)]
enum Operation {
    Read(ReadTicket),
    Save(u64),
    Copy(u64),
    Page(u64),
    PageText(u64),
}
impl Operation {
    fn failed(self, failure: Failure) -> Reply {
        match self {
            Self::Read(ticket) => Reply::Read(ticket, Err(failure)),
            Self::Save(id) => Reply::Save(id, Err(failure)),
            Self::Copy(id) => Reply::Copy(id, Err(failure)),
            Self::Page(id) => Reply::Page(id, None),
            Self::PageText(id) => Reply::PageText(id, None),
        }
    }
}
enum Reply {
    Read(ReadTicket, Result<DirectoryFile, Failure>),
    Save(u64, Result<DirectoryWriteResult, Failure>),
    /// The copy made, and where: a preview opens it in its tab.
    Copy(
        u64,
        Result<(DirectoryTarget, DirectoryWriteResult), Failure>,
    ),
    /// A Markdown file's page, built: the document's snapshot, or `None`
    /// when the text is not a document Koru can build.
    Page(u64, Option<Vec<u8>>),
    /// An edited page as the file's text, or `None` when it would not export.
    PageText(u64, Option<String>),
    /// **The path names a folder, not a file**: a tab restored from the line
    /// an external folder's page is saved as. Its listing, already read.
    Folder(DirectoryTarget, DirectoryListing),
}
struct Failure {
    failure: FileFailure,
    recovery: Vec<DirectoryPath>,
}
impl Failure {
    fn message(message: String) -> Self {
        Self {
            failure: FileFailure::Unavailable(message),
            recovery: Vec::new(),
        }
    }
    fn public(error: PublicError) -> Self {
        let recovery = recovery_paths(&error);
        let failure = match &error {
            PublicError::Failure(f) if f.code == "changed_on_disk" => FileFailure::ChangedOnDisk,
            PublicError::Failure(f) if f.code == "unsupported_file" => {
                FileFailure::Unsupported(f.message.clone())
            }
            PublicError::Failure(f) if f.code == "read_only" => FileFailure::Other(format!(
                "{}: {}",
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::TerminalReadOnly),
                f.message
            )),
            // The file or its folder cannot be reached: the tab is
            // disconnected from it.
            PublicError::Failure(f)
                if matches!(
                    f.code.as_str(),
                    "not_found" | "directory_unavailable" | "directory_root_unavailable"
                ) =>
            {
                FileFailure::Unavailable(f.message.clone())
            }
            // It was reached and refused — access denied, a disk error: the
            // write failed, and says why.
            PublicError::Failure(f) => FileFailure::Other(f.message.clone()),
            _ => FileFailure::Unavailable(error.to_string()),
        };
        Self { failure, recovery }
    }
}
fn label_of(key: koru_i18n::Key) -> &'static str {
    koru_i18n::t(crate::format::lang(), key)
}

impl DirectoryFiles {
    /// The next instant a file tab's clock has something to do.
    pub(super) fn tabs_deadline<'a>(
        tabs: impl Iterator<Item = &'a crate::notepad_view::NotepadView>,
    ) -> Option<Instant> {
        tabs.filter_map(crate::notepad_view::NotepadView::wake_at)
            .min()
    }

    /// Drop everything in flight for tab `id`, whose file was replaced.
    pub(super) fn forget_tab(&mut self, id: u64) {
        self.jobs.retain(|job| job.tab != id);
        self.copies.retain(|(tab, _, _)| *tab != id);
        self.adopting.retain(|(tab, _, _)| *tab != id);
        self.restored.retain(|tab| *tab != id);
        self.explicit_loads.remove(&id);
    }
    pub(super) fn deadline(&self) -> Option<Instant> {
        (!self.jobs.is_empty()).then(|| Instant::now() + Duration::from_millis(30))
    }
    fn work(
        &mut self,
        tab: u64,
        operation: Operation,
        task: impl FnOnce(Result<koru_api_client::Client, Failure>) -> Reply + Send + 'static,
    ) {
        let root = crate::search::gateway_root();
        let (sender, receiver) = mpsc::channel();
        // Unit tests never start a transport, even through a dependency.
        if cfg!(test) {
            return;
        }
        // A failed spawn/panic disconnects the receiver; polling translates it
        // into this operation's failure, so no editor remains saving forever.
        let _ = std::thread::Builder::new()
            .name("koru-file-pane".into())
            .spawn(move || {
                let scopes = &[READ_SCOPE, WRITE_SCOPE];
                let client = match root {
                    Some(root) => koru_api_client::Client::connect_at_first_party(
                        koru_channel::segment(),
                        root,
                        scopes,
                    ),
                    None => koru_api_client::Client::connect_first_party(
                        koru_channel::segment(),
                        scopes,
                    ),
                }
                .map_err(|error| Failure::message(error.to_string()));
                let _ = sender.send(task(client));
            });
        self.jobs.push(Job {
            tab,
            operation,
            receiver,
        });
    }

    /// Work that needs no connection — a Markdown file's page, built or
    /// written back — on a worker. Pure, so a unit test runs it in place.
    fn compute(
        &mut self,
        tab: u64,
        operation: Operation,
        task: impl FnOnce() -> Reply + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        if cfg!(test) {
            let _ = sender.send(task());
        } else {
            let _ = std::thread::Builder::new()
                .name("koru-file-page".into())
                .spawn(move || {
                    let _ = sender.send(task());
                });
        }
        self.jobs.push(Job {
            tab,
            operation,
            receiver,
        });
    }
}

/// A preview's file, read from disk: the bytes, and a fingerprint of its
/// size and modification time so a focus check notices a change. A file too
/// large to edit is not read at all; the tab says Koru cannot show it.
fn read_preview(path: &std::path::Path) -> Result<DirectoryFile, Failure> {
    use koru_workspace_host::directory_roots::text::MAX_EDIT_BYTES;
    let unsupported = || Failure {
        failure: FileFailure::Unsupported(String::new()),
        recovery: Vec::new(),
    };
    let metadata = std::fs::metadata(path).map_err(|error| Failure::message(error.to_string()))?;
    if !metadata.is_file() || metadata.len() > MAX_EDIT_BYTES as u64 {
        return Err(unsupported());
    }
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    let bytes = std::fs::read(path).map_err(|error| Failure::message(error.to_string()))?;
    Ok(DirectoryFile {
        fingerprint: format!("{}:{modified}", bytes.len()),
        bytes,
    })
}

/// The page a Markdown file is shown as: the document Koru reads in `text`.
fn build_page(text: &str) -> Option<Vec<u8>> {
    koru_markdown_view::MarkdownDocument::of(text)
        .ok()
        .map(|document| document.snapshot().to_vec())
}

/// The edited page as the file's text: `base`, with only the blocks the page
/// changed rewritten.
fn write_page(base: &str, snapshot: &[u8]) -> Option<String> {
    let doc = koru_core::schema::WorkspaceDoc::from_snapshot(snapshot).ok()?;
    let edited = koru_markdown_view::MarkdownDocument::of_document(&doc).ok()?;
    Some(koru_markdown_view::splice(base, edited.markdown()))
}
pub(super) fn file_name(target: &DirectoryTarget) -> String {
    target
        .relative
        .to_path_buf()
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| {
            koru_i18n::t(crate::format::lang(), koru_i18n::Key::DirectoryUnavailable).to_owned()
        })
}
impl MainView {
    pub(super) fn restored_directory_file(
        &mut self,
        root: DirectoryRootId,
        relative: DirectoryPath,
    ) -> Tab {
        let target = DirectoryTarget { root, relative };
        let mut tab = Tab::notepad(NotepadView::loading(target.clone(), file_name(&target)));
        self.join_directory_rename(&mut tab);
        self.directory_files.restored.push(tab.id);
        tab
    }
    /// Tab `id` no longer shows a file: nothing in flight for the file it
    /// showed may reach what replaced it.
    pub(super) fn forget_file_tab(&mut self, id: u64) {
        self.directory_files.forget_tab(id);
    }
    pub(super) fn file_view_mut(&mut self, id: u64) -> Option<&mut NotepadView> {
        self.panes
            .iter_groups_mut()
            .flat_map(|(_, group)| group.tabs_mut().iter_mut())
            .find(|tab| tab.id == id)
            .and_then(Tab::notepad_view_mut)
    }
    /// The tab editing the file at `target`, in any group.
    pub(super) fn directory_file_tab_mut(
        &mut self,
        target: &DirectoryTarget,
    ) -> Option<&mut NotepadView> {
        self.panes
            .iter_groups_mut()
            .flat_map(|(_, group)| group.tabs_mut().iter_mut())
            .filter_map(Tab::notepad_view_mut)
            .find(|view| !view.is_preview() && view.target() == target)
    }
    pub(super) fn open_directory_file(&mut self, target: DirectoryTarget) -> bool {
        if let Some(file) = FileTabRef::new(target.root, target.relative.clone()) {
            self.directory_files.recents.record(file);
        }
        let existing = self.panes.iter_groups().find_map(|(path, group)| {
            group
                .tabs()
                .iter()
                .enumerate()
                .find(|(_, tab)| {
                    tab.notepad_view()
                        .is_some_and(|view| view.target() == &target)
                })
                .map(|(index, _)| (path.clone(), index))
        });
        if let Some((path, index)) = existing {
            self.panes.set_focus(path);
            self.select(index);
            return true;
        }
        let mut tab = Tab::notepad(NotepadView::loading(target.clone(), file_name(&target)));
        self.join_directory_rename(&mut tab);
        self.directory_files.explicit_loads.insert(tab.id);
        self.tabs_mut().push(tab);
        self.slides_mut().clear();
        self.relayout();
        self.select(self.tabs().len() - 1);
        true
    }
    /// **A text file opens where it was clicked**: in the tab in front, as a
    /// page does, so going through a folder's files does not leave a tab for
    /// each. A tab that holds something it would lose — unsaved text, a draft,
    /// a pin — is kept, and the file opens beside it. Back returns to the
    /// place the tab showed before.
    pub(super) fn open_directory_file_here(&mut self, target: DirectoryTarget) -> bool {
        let open_elsewhere = self.panes.iter_groups().any(|(_, group)| {
            group.tabs().iter().any(|tab| {
                tab.notepad_view()
                    .is_some_and(|view| view.target() == &target)
            })
        });
        let active = self.tabs().active_tab();
        let id = active.id;
        let replaceable = !active.is_pinned()
            && (active.is_reusable()
                || active
                    .notepad_view()
                    .is_some_and(|view| !view.requires_close_guard()));
        if open_elsewhere || !replaceable {
            return self.open_directory_file(target);
        }
        if let Some(file) = FileTabRef::new(target.root, target.relative.clone()) {
            self.directory_files.recents.record(file);
        }
        self.record_jump();
        // The file this tab showed, if any, is gone: nothing still on its way
        // for it may reach the one that replaces it.
        self.directory_files.forget_tab(id);
        let mut fresh = Tab::notepad(NotepadView::loading(target.clone(), file_name(&target)));
        self.join_directory_rename(&mut fresh);
        self.directory_files.explicit_loads.insert(id);
        let tab = self.tabs_mut().active_mut();
        tab.view = fresh.view;
        tab.label = fresh.label;
        tab.document = None;
        tab.invalidate_size();
        self.mark_tab_widths_stale();
        self.slides_mut().clear();
        self.relayout();
        true
    }
    /// **A file no attached folder holds, opened from outside** — *Open
    /// with Koru* on a text file: a read-only preview, in a tab of its own
    /// beside what is open, or the tab that already previews it.
    pub(super) fn open_file_preview(&mut self, path: PathBuf) -> bool {
        let existing = self.panes.iter_groups().find_map(|(group_path, group)| {
            group
                .tabs()
                .iter()
                .position(|tab| {
                    tab.notepad_view()
                        .is_some_and(|view| view.preview_path() == Some(path.as_path()))
                })
                .map(|index| (group_path.clone(), index))
        });
        if let Some((group, index)) = existing {
            self.panes.set_focus(group);
            self.select(index);
            return true;
        }
        let convert = koru_workspace_host::formats::dropped_content_format(&path).is_some();
        let Some(view) = NotepadView::preview(path, convert) else {
            return false;
        };
        let tab = Tab::notepad(view);
        self.tabs_mut().push(tab);
        self.slides_mut().clear();
        self.relayout();
        self.select(self.tabs().len() - 1);
        true
    }

    /// A preview's file becomes a Koru document or a file of the workspace,
    /// through the same import a drop onto the window runs.
    fn import_preview(&mut self, action: crate::notepad_view::Action, path: PathBuf) {
        use koru_workspace_host::ImportSourceSelection;
        match action {
            crate::notepad_view::Action::Convert => {
                if let Some(format) = koru_workspace_host::formats::dropped_content_format(&path) {
                    self.ask_pane(PaneRequest::ImportContent {
                        format,
                        source: ImportSourceSelection::Files(vec![path]),
                    });
                }
            }
            crate::notepad_view::Action::ImportFile => {
                self.ask_pane(PaneRequest::ImportFiles(ImportSourceSelection::Files(
                    vec![path],
                )));
            }
            _ => {}
        }
    }

    /// A toast about a file: an event that is already over.
    fn file_toast(
        &mut self,
        message: String,
        action: Option<&'static str>,
        payload: super::ToastPayload,
    ) {
        self.toast = Some((
            koru_ui::Toast::new(message, action, Instant::now()),
            payload,
        ));
    }

    /// The file tab `tab` on disk: a preview's own path, or its attached
    /// folder's path joined with where the file sits in it.
    fn file_tab_path(&mut self, tab: u64) -> Option<PathBuf> {
        let view = self.file_view_mut(tab)?;
        if let Some(path) = view.preview_path() {
            return Some(path.to_path_buf());
        }
        let target = view.target().clone();
        self.directory_file_path(&target)
    }

    /// What a file tab asked the window to do: the things only the window can.
    fn run_file_action(&mut self, tab: u64, action: crate::notepad_view::Action) {
        use crate::notepad_view::Action;
        match action {
            Action::Convert | Action::ImportFile => {
                if let Some(path) = self
                    .file_view_mut(tab)
                    .and_then(|view| view.preview_path().map(std::path::Path::to_path_buf))
                {
                    self.import_preview(action, path);
                }
            }
            Action::Rename => {
                if let Some(target) = self.file_view_mut(tab).map(|view| view.target().clone()) {
                    self.start_directory_entry_prompt(
                        target,
                        super::directory_mutations::EntryAction::Rename,
                    );
                }
            }
            Action::ShowInFolder => {
                if let Some(path) = self.file_tab_path(tab) {
                    self.reveal_on_disk(path);
                }
            }
            Action::CopyPath => {
                if let Some(path) = self.file_tab_path(tab) {
                    self.put_file_text(path.to_string_lossy().into_owned());
                    self.file_toast(
                        label_of(koru_i18n::Key::FilePathCopied).to_owned(),
                        None,
                        super::ToastPayload::None,
                    );
                }
            }
            Action::CopyDetails => {
                let details = self
                    .file_view_mut(tab)
                    .and_then(|view| view.problem().and_then(|p| p.details()).map(str::to_owned));
                if let Some(details) = details {
                    self.put_file_text(details);
                    self.file_toast(
                        label_of(koru_i18n::Key::FileDetailsCopied).to_owned(),
                        None,
                        super::ToastPayload::None,
                    );
                }
            }
            _ => {}
        }
    }

    /// Text onto the system clipboard; a test reads it back instead.
    fn put_file_text(&mut self, text: String) {
        #[cfg(not(test))]
        koru_editor::clipboard::put_system_text(&text);
        #[cfg(test)]
        {
            self.directory_files.clipboard = Some(text);
        }
    }

    /// The tab `id` becomes the file at `target`: a preview added to a
    /// folder, or a tab that saved a copy because it could not save to its own
    /// file. Editable, read through the Store.
    fn adopt_copy(&mut self, id: u64, target: DirectoryTarget) -> bool {
        if let Some(file) = FileTabRef::new(target.root, target.relative.clone()) {
            self.directory_files.recents.record(file);
        }
        self.directory_files.forget_tab(id);
        let mut fresh = Tab::notepad(NotepadView::loading(target.clone(), file_name(&target)));
        self.join_directory_rename(&mut fresh);
        let mut replaced = false;
        for (_, group) in self.panes.iter_groups_mut() {
            if let Some(tab) = group.tabs_mut().iter_mut().find(|tab| tab.id == id) {
                tab.view = fresh.view;
                tab.label = fresh.label;
                tab.invalidate_size();
                replaced = true;
                break;
            }
        }
        if replaced {
            self.directory_files.explicit_loads.insert(id);
            self.mark_tab_widths_stale();
            self.refresh_directory_tree();
        }
        replaced
    }

    pub(super) fn directory_copy_destination(
        &mut self,
        tab: u64,
        request: u64,
        path: Option<PathBuf>,
    ) -> bool {
        let Some(index) = self
            .directory_files
            .copies
            .iter()
            .position(|(id, ticket, _)| *id == tab && *ticket == request)
        else {
            return false;
        };
        let (_, _, bytes) = self.directory_files.copies.remove(index);
        let Some(path) = path else {
            if let Some(view) = self.file_view_mut(tab) {
                view.apply_copy_result(request, None, Vec::new());
            }
            return true;
        };
        self.directory_files
            .work(tab, Operation::Copy(request), move |client| {
                Reply::Copy(
                    request,
                    client.and_then(|client| {
                        let label = |key| koru_i18n::t(crate::format::lang(), key).to_owned();
                        let parent =
                            path.parent()
                                .filter(|_| path.is_absolute())
                                .ok_or_else(|| {
                                    Failure::message(label(
                                        koru_i18n::Key::DirectoryCopyAttachedFolder,
                                    ))
                                })?;
                        let name = path.file_name().ok_or_else(|| {
                            Failure::message(label(koru_i18n::Key::DirectoryCopyFileName))
                        })?;
                        let resolved = client
                            .directory_roots()
                            .resolve(&ResolveDirectory {
                                path: DirectoryPath::from_path(parent),
                            })
                            .map_err(Failure::public)?;
                        let binding = resolved
                            .binding
                            .filter(|binding| binding.status == DirectoryRootStatus::Active)
                            .ok_or_else(|| {
                                Failure::message(label(koru_i18n::Key::DirectoryCopyAttachedFolder))
                            })?;
                        let mut relative = resolved
                            .relative
                            .to_path_buf()
                            .map_err(|error| Failure::message(error.to_string()))?;
                        relative.push(name);
                        let target = DirectoryTarget {
                            root: binding.root.id,
                            relative: DirectoryPath::from_path(&relative),
                        };
                        client
                            .directory_roots()
                            .copy_file(&CopyDirectoryFile {
                                target: target.clone(),
                                bytes,
                            })
                            .map(|result| (target, result))
                            .map_err(Failure::public)
                    }),
                )
            });
        true
    }
    pub(super) fn maintain_directory_files(&mut self) -> bool {
        let mut changed = false;
        let live: std::collections::HashSet<_> = self
            .panes
            .iter_groups()
            .flat_map(|(_, group)| group.tabs().iter().map(|tab| tab.id))
            .collect();
        self.directory_files
            .explicit_loads
            .retain(|id| live.contains(id));
        self.directory_files.restored.retain(|id| live.contains(id));
        self.directory_files
            .copies
            .retain(|(id, _, _)| live.contains(id));
        // Only a successful registry read proves absence. Unavailable roots
        // remain real loading/error panes and can recover when the root returns.
        if let Some(snapshot) = &self.directory_ui.snapshot {
            let roots: Vec<_> = snapshot
                .roots
                .iter()
                .map(|binding| binding.root.id)
                .collect();
            self.directory_files
                .recents
                .retain_known_roots(|root| roots.contains(&root));
            let mentioned = self.directory_files.mentions.iter().count();
            self.directory_files
                .mentions
                .retain_known_roots(|root| roots.contains(&root));
            if self.directory_files.mentions.iter().count() != mentioned {
                self.refresh_entity_folders();
            }
            self.library_views
                .retain_known_roots(|root| roots.contains(&root));
            let restored = std::mem::take(&mut self.directory_files.restored);
            for (_, group) in self.panes.iter_groups_mut() {
                let indexes: Vec<_> = group
                    .tabs()
                    .iter()
                    .enumerate()
                    .filter(|(_, tab)| {
                        restored.contains(&tab.id)
                            && tab.notepad_view().is_some_and(|view| {
                                !roots.contains(&view.target().root) && !view.requires_close_guard()
                            })
                    })
                    .map(|(index, _)| index)
                    .collect();
                for index in indexes.into_iter().rev() {
                    changed |= group.close_tab(index);
                }
            }
        }
        let focused = self
            .tabs()
            .active_tab()
            .notepad_view()
            .map(|_| self.tabs().active_tab().id);
        let reactivated = self.directory_files.reactivated.replace(false);
        if reactivated {
            for (_, group) in self.panes.iter_groups_mut() {
                for tab in group.tabs_mut().iter_mut() {
                    if let Some(view) = tab.notepad_view_mut() {
                        view.request_check();
                    }
                }
            }
        }
        if focused != self.directory_files.focused {
            self.directory_files.focused = focused;
            if let Some(id) = focused
                && let Some(view) = self.file_view_mut(id)
            {
                view.request_check();
            }
        }
        // The autosave, retry and label clocks, for every file tab — a tab
        // behind another still saves what was typed in it.
        let now = Instant::now();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let Some(view) = tab.notepad_view_mut() {
                    changed |= view.tick(now);
                }
            }
        }
        let mut replies = Vec::new();
        let mut opened = Vec::new();
        let mut toasts = Vec::new();
        self.directory_files
            .jobs
            .retain(|job| match job.receiver.try_recv() {
                Ok(reply) => {
                    replies.push((job.tab, reply));
                    false
                }
                Err(mpsc::TryRecvError::Empty) => true,
                Err(mpsc::TryRecvError::Disconnected) => {
                    replies.push((
                        job.tab,
                        job.operation.failed(Failure::message(
                            koru_i18n::t(
                                crate::format::lang(),
                                koru_i18n::Key::DirectoryUnavailable,
                            )
                            .to_owned(),
                        )),
                    ));
                    false
                }
            });
        for (tab, reply) in replies {
            // The tab was restored over a folder: it becomes the folder's
            // page, with the listing that told us so.
            let reply = match reply {
                Reply::Folder(folder, listing) => {
                    if self.file_view_mut(tab).is_some() {
                        self.adopt_disk_listing(&folder, listing);
                        self.become_disk_folder(tab, folder);
                        changed = true;
                    }
                    continue;
                }
                reply => reply,
            };
            let Some(view) = self.file_view_mut(tab) else {
                continue;
            };
            match reply {
                Reply::Read(ticket, Ok(file)) => {
                    changed |= view.apply_read(ticket, file);
                }
                Reply::Read(ticket, Err(error)) => {
                    changed |= view.apply_read_error(ticket, error.failure);
                }
                // Answered above, before the tab's view was borrowed.
                Reply::Folder(..) => {}
                Reply::Save(id, Ok(result)) => {
                    view.apply_saved(id, result.file.fingerprint, result.recovery_paths);
                    changed = true;
                }
                Reply::Save(id, Err(error)) => {
                    view.apply_save_error(id, error.failure, error.recovery);
                    changed = true;
                }
                Reply::Copy(id, result) => {
                    // **A copy the tab becomes** — a preview added to a
                    // folder, or a tab that could not save to its own file:
                    // the tab opens the copy, editable, where it was written.
                    let now_revision = view.revision().unwrap_or(0);
                    let adopt = self
                        .directory_files
                        .adopting
                        .iter()
                        .position(|(t, request, _)| *t == tab && *request == id)
                        .map(|index| self.directory_files.adopting.remove(index))
                        .is_some_and(|(_, _, revision)| revision == now_revision);
                    match &result {
                        Ok((target, _)) if adopt => {
                            opened.push((tab, target.clone()));
                            toasts.push((
                                koru_i18n::Key::FileCopyAdopted,
                                None,
                                super::ToastPayload::None,
                            ));
                        }
                        Ok((target, _)) => toasts.push((
                            koru_i18n::Key::DirectoryCopySaved,
                            Some(koru_i18n::Key::FileOpenCopy),
                            super::ToastPayload::OpenDirectoryFile(target.clone()),
                        )),
                        Err(_) => {}
                    }
                    let (answer, recovery) = match result {
                        Ok((_, result)) => (Ok(()), result.recovery_paths),
                        Err(error) => {
                            let message = match error.failure {
                                FileFailure::ChangedOnDisk => koru_i18n::t(
                                    crate::format::lang(),
                                    koru_i18n::Key::DirectoryExternalChanged,
                                )
                                .to_owned(),
                                FileFailure::Unavailable(message)
                                | FileFailure::Unsupported(message)
                                | FileFailure::Other(message) => message,
                            };
                            (Err(message), error.recovery)
                        }
                    };
                    if let Err(message) = &answer {
                        self.directory_files.failed_copies.push(message.clone());
                    }
                    let Some(view) = self.file_view_mut(tab) else {
                        continue;
                    };
                    view.apply_copy_result(id, Some(answer), recovery);
                    changed = true;
                }
                Reply::Page(id, snapshot) => changed |= view.apply_page(id, snapshot),
                Reply::PageText(id, text) => changed |= view.apply_page_text(id, text),
            }
        }
        for (tab, target) in opened {
            changed |= self.adopt_copy(tab, target);
        }
        for (message, action, payload) in toasts {
            self.file_toast(label_of(message).to_owned(), action.map(label_of), payload);
        }
        for message in std::mem::take(&mut self.directory_files.failed_copies) {
            self.file_toast(
                format!(
                    "{} {message}",
                    label_of(koru_i18n::Key::DirectorySaveFailed)
                ),
                None,
                super::ToastPayload::None,
            );
        }
        // Whether *Add to folder* has anywhere to go, for every preview.
        let folders = !self.attached_folder_paths().is_empty();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let Some(view) = tab.notepad_view_mut() {
                    changed |= view.set_preview_folders(folders);
                }
            }
        }
        let mut requests = Vec::new();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                let id = tab.id;
                if let Some(view) = tab.notepad_view_mut() {
                    requests.extend(
                        view.take_requests()
                            .into_iter()
                            .map(|request| (id, request)),
                    );
                }
            }
        }
        for (tab, request) in requests {
            changed = true;
            match request {
                // A preview's file is no attached folder's: it is read from
                // disk directly, on a worker, and never through the Store.
                NotepadRequest::Read { ticket, .. }
                    if let Some(path) = self
                        .file_view_mut(tab)
                        .and_then(|view| view.preview_path().map(std::path::Path::to_path_buf)) =>
                {
                    self.directory_files
                        .compute(tab, Operation::Read(ticket), move || {
                            Reply::Read(ticket, read_preview(&path))
                        })
                }
                NotepadRequest::Read { target, ticket } => {
                    let unavailable = self.directory_ui.supported == Some(false)
                        || self.directory_ui.snapshot.as_ref().is_some_and(|snapshot| {
                            snapshot
                                .roots
                                .iter()
                                .find(|binding| binding.root.id == target.root)
                                .is_none_or(|binding| binding.status != DirectoryRootStatus::Active)
                        });
                    if unavailable {
                        let message = koru_i18n::t(
                            crate::format::lang(),
                            koru_i18n::Key::DirectoryUnavailable,
                        )
                        .to_owned();
                        if let Some(view) = self.file_view_mut(tab) {
                            changed |=
                                view.apply_read_error(ticket, FileFailure::Unavailable(message));
                        }
                        continue;
                    }
                    let background =
                        matches!(ticket.intent, crate::notepad_view::ReadIntent::Check)
                            && !self.directory_files.explicit_loads.remove(&tab);
                    let unread = ticket.baseline.is_none();
                    self.directory_files
                        .work(tab, Operation::Read(ticket), move |client| {
                            let client = match client {
                                Ok(client) => client,
                                Err(failure) => return Reply::Read(ticket, Err(failure)),
                            };
                            let roots = client.directory_roots();
                            let read = if background {
                                roots.check_file(&target)
                            } else {
                                roots.read_file(&target)
                            };
                            match read {
                                Ok(file) => Reply::Read(ticket, Ok(file)),
                                // **A tab that has shown nothing yet, over a
                                // path that does not read as a file**, may
                                // be a folder whose page was open when the
                                // window closed: its listing answers, and
                                // only a folder has one. A file already
                                // shown is never asked this.
                                Err(error) if unread => match roots.entries(&target) {
                                    Ok(listing) => Reply::Folder(target, listing),
                                    Err(_) => Reply::Read(ticket, Err(Failure::public(error))),
                                },
                                Err(error) => Reply::Read(ticket, Err(Failure::public(error))),
                            }
                        })
                }
                NotepadRequest::Save {
                    request_id,
                    target,
                    expected_fingerprint,
                    bytes,
                } => self
                    .directory_files
                    .work(tab, Operation::Save(request_id), move |client| {
                        Reply::Save(
                            request_id,
                            client.and_then(|client| {
                                client
                                    .directory_roots()
                                    .save_file(&SaveDirectoryFile {
                                        target,
                                        expected_fingerprint,
                                        bytes,
                                    })
                                    .map_err(Failure::public)
                            }),
                        )
                    }),
                NotepadRequest::SaveCopy { request_id, bytes } => {
                    let Some(view) = self.file_view_mut(tab) else {
                        continue;
                    };
                    let name = view.name().to_owned();
                    if view.is_preview() || view.problem().is_some() {
                        let revision = view.revision().unwrap_or(0);
                        self.directory_files
                            .adopting
                            .push((tab, request_id, revision));
                    }
                    let Some(view) = self.file_view_mut(tab) else {
                        continue;
                    };
                    // A preview's copy is *Add to folder*: the dialog opens in
                    // the workspace's first attached folder and says so.
                    let adding = view.is_preview();
                    let (start, title) = if adding {
                        (
                            self.attached_folder_paths().into_iter().next(),
                            Some(
                                koru_i18n::t(
                                    crate::format::lang(),
                                    koru_i18n::Key::FilePreviewAddToFolder,
                                )
                                .to_owned(),
                            ),
                        )
                    } else {
                        (None, None)
                    };
                    self.directory_files.copies.push((tab, request_id, bytes));
                    self.ask_pane(PaneRequest::ChooseDirectoryFileCopy {
                        tab,
                        request: request_id,
                        name,
                        start,
                        title,
                    });
                }
                NotepadRequest::ConfirmReload => self.confirm_directory_reload(tab),
                NotepadRequest::OpenInApp { target } => {
                    let preview = self
                        .file_view_mut(tab)
                        .and_then(|view| view.preview_path().map(std::path::Path::to_path_buf));
                    match preview {
                        // Off the window thread: the shell can take a while.
                        Some(path) => {
                            std::thread::Builder::new()
                                .name("koru-open-preview".into())
                                .spawn(move || {
                                    let _ = koru_window::open_path(&path);
                                })
                                .ok();
                        }
                        None => {
                            self.directory_action(crate::panes::directory_tree::Action::OpenInApp(
                                target,
                            ));
                        }
                    }
                }
                NotepadRequest::Run(action) => self.run_file_action(tab, action),
                NotepadRequest::EditRejected => self.file_toast(
                    label_of(koru_i18n::Key::FileEditRejected).to_owned(),
                    None,
                    super::ToastPayload::None,
                ),
                // Pressed by a screen reader: the menu a click on the `…`
                // opens, under the same button — only for the tab in front,
                // which is the only one that shows it.
                NotepadRequest::BuildPage { request_id, text } => {
                    self.directory_files
                        .compute(tab, Operation::Page(request_id), move || {
                            Reply::Page(request_id, build_page(&text))
                        })
                }
                NotepadRequest::WritePage {
                    request_id,
                    base,
                    snapshot,
                } => {
                    self.directory_files
                        .compute(tab, Operation::PageText(request_id), move || {
                            Reply::PageText(request_id, write_page(&base, &snapshot))
                        })
                }
                NotepadRequest::OpenMenu => {
                    if self.tabs().active_tab().id == tab
                        && let Some(button) = self.document_ai_button()
                    {
                        self.open_document_menu(button.rect());
                    }
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests;
