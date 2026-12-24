// SPDX-License-Identifier: MPL-2.0

//! A bounded live-file buffer. The container runs every read/write request on a
//! worker; this view owns only text, selection and explicit-save state.

pub(crate) mod accessibility;
mod formatted;
mod preview;
mod rename;
mod state;
mod status;
mod text_access;
pub use rename::RenameOutcome;
use state::{ReadDecision, SaveState};
pub use state::{ReadIntent, ReadTicket};
pub use status::{Disconnect, Problem, action_label};

use crate::result_document::ResultDocument;
use koru_api_client::directory_roots::{DirectoryFile, DirectoryPath, DirectoryTarget};
use koru_core::schema::WorkspaceDoc;
use koru_draw::{ImageCache, geometry::Rect, scene, text::TextEngine, theme};
use koru_ui::text_field::{BlockTextArea, Typed};
use koru_workspace::Workspace;
#[cfg(test)]
use koru_workspace_host::directory_roots::text::TextError;
use koru_workspace_host::{View, directory_roots::text::FileText};
use vello::{Scene, kurbo::Affine};
use winit::{
    event::MouseScrollDelta,
    keyboard::{Key, ModifiersState},
    window::CursorIcon,
};

pub enum NotepadRequest {
    Save {
        request_id: u64,
        target: DirectoryTarget,
        expected_fingerprint: String,
        bytes: Vec<u8>,
    },
    /// Choose an attached-root destination and create exclusively. The source
    /// tab never adopts that destination or its baseline implicitly.
    SaveCopy {
        request_id: u64,
        bytes: Vec<u8>,
    },
    Read {
        target: DirectoryTarget,
        ticket: ReadTicket,
    },
    ConfirmReload,
    OpenInApp {
        target: DirectoryTarget,
    },
    /// The `…` was pressed through accessibility: the container opens the
    /// file's menu under it, as a click on the button it draws there does.
    OpenMenu,
    /// Build the formatted page from `text`, on a worker; the snapshot goes
    /// to [`NotepadView::apply_page`].
    BuildPage {
        request_id: u64,
        text: String,
    },
    /// Turn the edited page back into the file's text, on a worker: `base`
    /// with only the edited blocks rewritten. The text goes to
    /// [`NotepadView::apply_page_text`].
    WritePage {
        request_id: u64,
        base: String,
        snapshot: Vec<u8>,
    },
    /// An action only the container can carry out: what a preview becomes,
    /// a rename, showing or copying the file's path, copying a problem's
    /// details.
    Run(Action),
    /// An edit was refused; the container says so in a toast.
    EditRejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStatus {
    Loading,
    Ready,
    ChangedOnDisk,
    Unavailable,
    Unsupported,
}

pub enum FileFailure {
    ChangedOnDisk,
    Unsupported(String),
    Unavailable(String),
    Other(String),
}

struct Buffer {
    source: FileText,
    editor: BlockTextArea,
    saved: SaveState,
}

pub struct NotepadView {
    target: DirectoryTarget,
    name: String,
    // Loading/failed opens have no buffer. A failed later read retains this.
    buffer: Option<Buffer>,
    engine: TextEngine,
    status: FileStatus,
    root_removed: bool,
    target_unconfirmed: bool,
    rename: Option<rename::Pending>,
    next_request: u64,
    pending_read: Option<ReadTicket>,
    pending_copy: Option<u64>,
    requests: Vec<NotepadRequest>,
    /// Why autosave has stopped, if it has: the banner.
    problem: Option<Problem>,
    /// The autosave, retry and label clocks.
    timers: status::Timers,
    /// The server's reason a file cannot be shown, for its empty state.
    unsupported: Option<String>,
    /// Where the banner's or empty state's buttons were last drawn.
    surface_buttons: Vec<(Rect, Action)>,
    /// Where the banner ended when last drawn; the status row starts there.
    banner_bottom: f32,
    /// What a search hit asked to land on, until there is text to land in:
    /// the file's, once read, or its page's, once built and sized.
    landing: Option<String>,
    recovery_paths: Vec<DirectoryPath>,
    viewport: Rect,
    content_top: f32,
    dragging: bool,
    pointer: (f32, f32),
    focused: bool,
    layout_revision: u64,
    painted_revision: Option<u64>,
    /// The font and size the plain text was last set in ([`plain_look`]).
    plain_look: Option<PlainLook>,
    text_access: std::cell::RefCell<text_access::TextAccess>,
    /// A Markdown file shown as a page; `None` shows the text.
    formatted: Option<formatted::Formatted>,
    /// A file no attached folder holds, shown read-only under a banner.
    preview: Option<preview::Preview>,
}

/// What the file's `…` menu does. The menu is the container's — the same
/// menu a page's `…` opens — and asks the view which rows can run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Reload,
    SaveCopy,
    OpenInApp,
    /// A Markdown file's page, shown as its text.
    ShowPlain,
    /// A Markdown file's text, shown as a page.
    ShowFormatted,
    /// A preview's file, imported as a Koru document.
    Convert,
    /// A preview's file, copied into one of the workspace's attached folders.
    AddToFolder,
    /// A preview's file, imported as a file of the workspace.
    ImportFile,
    /// The file changed outside Koru: write these edits over it.
    KeepMine,
    /// Write again, or reach the file again.
    TryAgain,
    /// Reach the file again after it moved while opening.
    Reopen,
    /// Put a problem's raw message on the clipboard.
    CopyDetails,
    /// Rename the file, as the folder tree's menu does.
    Rename,
    /// Show the file in the system's file manager.
    ShowInFolder,
    /// Put the file's full path on the clipboard.
    CopyPath,
}

impl Action {
    /// The menu's rows, in order. Saving is not one: edits save themselves,
    /// and Ctrl+S still writes at once.
    pub const ALL: [Action; 6] = [
        Action::SaveCopy,
        Action::Rename,
        Action::Reload,
        Action::ShowInFolder,
        Action::OpenInApp,
        Action::CopyPath,
    ];
}

fn label(key: koru_i18n::Key) -> &'static str {
    koru_i18n::t(crate::format::lang(), key)
}

impl NotepadView {
    /// A loading pane is distinct from a valid empty file.
    pub fn loading(target: DirectoryTarget, name: String) -> Self {
        #[cfg(not(test))]
        let engine = TextEngine::new();
        #[cfg(test)]
        let engine = TextEngine::from_font_cx(parley::FontContext {
            collection: parley::fontique::Collection::new(parley::fontique::CollectionOptions {
                system_fonts: false,
                ..Default::default()
            }),
            source_cache: Default::default(),
        });
        Self::loading_with_engine(target, name, engine)
    }

    fn loading_with_engine(target: DirectoryTarget, name: String, engine: TextEngine) -> Self {
        // A Markdown file opens as a page.
        let formatted = formatted::is_markdown_name(&name).then(formatted::Formatted::default);
        let mut view = Self {
            target,
            name,
            buffer: None,
            engine,
            status: FileStatus::Loading,
            root_removed: false,
            target_unconfirmed: false,
            rename: None,
            next_request: 0,
            pending_read: None,
            pending_copy: None,
            requests: Vec::new(),
            problem: None,
            timers: status::Timers::default(),
            unsupported: None,
            surface_buttons: Vec::new(),
            banner_bottom: 0.0,
            landing: None,
            recovery_paths: Vec::new(),
            viewport: Rect::new(0.0, 0.0, 0.0, 0.0),
            content_top: 76.0,
            dragging: false,
            pointer: (0.0, 0.0),
            focused: true,
            layout_revision: 0,
            painted_revision: None,
            plain_look: None,
            text_access: std::cell::RefCell::default(),
            formatted,
            preview: None,
        };
        view.request_check();
        view
    }

    #[cfg(test)]
    pub fn new(
        target: DirectoryTarget,
        file: DirectoryFile,
        name: String,
    ) -> Result<Self, TextError> {
        let source = FileText::decode(&file.bytes)?;
        let mut view = Self::loading(target, name);
        view.requests.clear();
        view.pending_read = None;
        view.install(source, file.fingerprint);
        Ok(view)
    }

    pub fn target(&self) -> &DirectoryTarget {
        &self.target
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    #[cfg(test)]
    pub fn status(&self) -> FileStatus {
        self.status
    }
    pub fn is_dirty(&self) -> bool {
        self.page_edited()
            || self
                .buffer
                .as_ref()
                .is_some_and(|b| b.saved.dirty(b.editor.raw_text()))
    }
    pub fn is_saving(&self) -> bool {
        self.page_writing()
            || self.pending_copy.is_some()
            || self
                .buffer
                .as_ref()
                .is_some_and(|b| b.saved.pending.is_some())
    }
    pub fn requires_close_guard(&self) -> bool {
        self.is_dirty() || self.is_saving()
    }
    pub fn can_restore_target(&self) -> bool {
        !self.root_removed && !self.target_unconfirmed && self.preview.is_none()
    }
    pub fn is_dragging(&self) -> bool {
        self.dragging || self.page().is_some_and(|page| page.is_dragging())
    }
    #[cfg(test)]
    pub fn raw_text(&self) -> Option<&str> {
        self.buffer.as_ref().map(|b| b.editor.raw_text())
    }
    #[cfg(test)]
    pub fn fingerprint(&self) -> Option<&str> {
        self.buffer.as_ref().map(|b| b.saved.fingerprint.as_str())
    }
    pub fn revision(&self) -> Option<u64> {
        self.buffer.as_ref().map(|b| b.saved.revision)
    }
    pub fn take_requests(&mut self) -> Vec<NotepadRequest> {
        std::mem::take(&mut self.requests)
    }

    #[cfg(test)]
    pub fn recovery_paths(&self) -> &[DirectoryPath] {
        &self.recovery_paths
    }
    /// What the banner says is wrong, for a dialog that has to say it too.
    pub fn problem_reason(&self) -> Option<String> {
        self.problem.as_ref()?;
        self.banner().and_then(|banner| banner.reason)
    }

    fn record_recovery(&mut self, paths: Vec<DirectoryPath>) {
        // This is the latest operation's status, not a recovery-history UI.
        // Replacing these presentation values never removes any disk artifact.
        self.recovery_paths.clear();
        for path in paths {
            if !self.recovery_paths.contains(&path) {
                self.recovery_paths.push(path);
            }
        }
    }

    fn recovery_label(&self) -> Option<String> {
        if self.recovery_paths.is_empty() {
            return None;
        }
        let mut text = label(koru_i18n::Key::DirectoryRecoveryFiles).to_owned();
        for path in &self.recovery_paths {
            if let Ok(path) = path.to_path_buf() {
                // As a person writes it: without the long-path prefix.
                let shown = path.to_string_lossy();
                let shown = match shown.strip_prefix(r"\\?\UNC\") {
                    Some(rest) => format!(r"\\{rest}"),
                    None => shown.strip_prefix(r"\\?\").unwrap_or(&shown).to_owned(),
                };
                text.push('\n');
                text.push_str(&shown);
            }
        }
        Some(text)
    }

    /// The keyboard goes to the text. Kept as the accessibility verb's name;
    /// there is no other target in the pane to take it from since the
    /// actions moved to the `…` menu.
    pub fn focus_editor(&mut self) {}

    /// **Where the `…` sits**, pane-local: the top right, the slot a page's
    /// `…` takes in its title row. The container draws and presses it.
    pub fn menu_rect(&self) -> Rect {
        let side = koru_editor::rowlayout::TITLE_ACTION_SIDE;
        let (left, width) = self.chrome_column();
        Rect::new(
            (left + width - side).max(0.0),
            self.banner_bottom + 8.0,
            side,
            side,
        )
    }

    /// Where the status line and the `…` sit across the pane: over the
    /// page's own text column when the file shows formatted, so the `…`
    /// ends where the content does rather than at the pane's far edge;
    /// over the text otherwise.
    fn chrome_column(&self) -> (f32, f32) {
        if self.formatted.is_some() || self.buffer.is_some() {
            self.text_column()
        } else {
            (12.0, (self.viewport.w - 24.0).max(1.0))
        }
    }

    /// **The column a file's text is read in**: the one its formatted page
    /// uses, so the same file shown as plain text starts and ends where the
    /// page does (the user, 2026-12-20: plain text "should still follow the
    /// content page width").
    fn text_column(&self) -> (f32, f32) {
        crate::result_document::ResultDocument::text_column(self.viewport.w)
    }

    /// Set the plain text as the page sets prose, and in the page's column,
    /// if either has changed since it was last drawn — a font or a text size
    /// chosen in Settings, or a pane made wider.
    fn fit_plain_text(&mut self) {
        let rect = self.text_rect();
        let (x, width) = self.text_column();
        let look = plain_look();
        let Some(buffer) = &mut self.buffer else {
            return;
        };
        if self.plain_look != Some(look) {
            buffer.editor.set_style(look.0);
            buffer.editor.set_face(Some(look.1));
            self.plain_look = Some(look);
            self.layout_revision = self.layout_revision.wrapping_add(1);
        }
        let start = (x - rect.x).max(0.0);
        buffer
            .editor
            .set_text_column(Some((start, width.min(rect.w - start))));
    }

    /// Whether the menu's `action` row can run now.
    pub fn enabled(&self, action: Action) -> bool {
        if self.is_renaming() {
            return false;
        }
        match action {
            Action::Reload => !self.root_removed && !self.is_saving(),
            Action::KeepMine => {
                self.problem == Some(Problem::Conflict)
                    && self.buffer.is_some()
                    && !self.is_saving()
                    && self.pending_read.is_none()
            }
            Action::TryAgain => match &self.problem {
                Some(Problem::SaveFailed(_)) => !self.is_saving(),
                Some(Problem::Disconnected(
                    Disconnect::Unavailable(_) | Disconnect::RenameUnconfirmed,
                )) => !self.root_removed && self.pending_read.is_none(),
                _ => false,
            },
            Action::Reopen => {
                self.problem == Some(Problem::Disconnected(Disconnect::RenamedWhileOpening))
                    && self.pending_read.is_none()
            }
            Action::CopyDetails => self
                .problem
                .as_ref()
                .and_then(Problem::details)
                .is_some_and(|details| !details.is_empty()),
            Action::Rename => {
                self.preview.is_none()
                    && !self.root_removed
                    && !self.target_unconfirmed
                    && !self.is_saving()
            }
            Action::ShowInFolder | Action::CopyPath => {
                !self.root_removed && !self.target_unconfirmed
            }
            Action::SaveCopy => {
                self.preview.is_none() && self.buffer.is_some() && self.pending_copy.is_none()
            }
            Action::Convert | Action::AddToFolder | Action::ImportFile => {
                self.preview_enabled(action)
            }
            Action::OpenInApp => !self.root_removed && !self.target_unconfirmed,
            Action::ShowPlain => self.page().is_some() && !self.is_saving(),
            Action::ShowFormatted => {
                self.is_markdown()
                    && self.formatted.is_none()
                    && self.buffer.is_some()
                    && !self.is_saving()
            }
        }
    }

    fn request_id(&mut self) -> u64 {
        self.next_request = self
            .next_request
            .checked_add(1)
            .expect("notepad request ids exhausted");
        self.next_request
    }

    pub fn request_save(&mut self) {
        if self.root_removed
            || self.target_unconfirmed
            || self.status != FileStatus::Ready
            || !self.is_dirty()
            || self.is_saving()
        {
            return;
        }
        // A page's edits become the buffer's text first; the save follows.
        if self.save_formatted() {
            return;
        }
        self.save_buffer();
    }

    /// Save the buffer's text as it is.
    fn save_buffer(&mut self) {
        if self.root_removed
            || self.target_unconfirmed
            || self.status != FileStatus::Ready
            || !self.is_dirty()
            || self.is_saving()
        {
            return;
        }
        let id = self.request_id();
        let b = self.buffer.as_mut().unwrap();
        match b.source.encode(b.editor.raw_text()) {
            Ok(bytes) => {
                if !b.saved.begin_save(id, b.editor.raw_text()) {
                    return;
                }
                let request = NotepadRequest::Save {
                    request_id: id,
                    target: self.target.clone(),
                    expected_fingerprint: b.saved.fingerprint.clone(),
                    bytes,
                };
                if let Some(rename) = &mut self.rename {
                    rename.queued_save = Some(request);
                } else {
                    self.requests.push(request);
                }
            }
            Err(_) => self.requests.push(NotepadRequest::EditRejected),
        }
    }

    pub fn request_save_copy(&mut self) {
        if self.buffer.is_none() || self.pending_copy.is_some() || self.is_renaming() {
            return;
        }
        if self.copy_formatted() {
            return;
        }
        self.copy_buffer();
    }

    /// Save a copy of the buffer's text as it is.
    fn copy_buffer(&mut self) {
        if self.buffer.is_none() || self.pending_copy.is_some() || self.is_renaming() {
            return;
        }
        let id = self.request_id();
        let b = self.buffer.as_ref().unwrap();
        match b.source.encode(b.editor.raw_text()) {
            Ok(bytes) => {
                self.pending_copy = Some(id);
                self.requests.push(NotepadRequest::SaveCopy {
                    request_id: id,
                    bytes,
                });
            }
            Err(_) => self.requests.push(NotepadRequest::EditRejected),
        }
    }

    /// Call even after a cancelled destination picker to release this request.
    pub fn apply_copy_result(
        &mut self,
        request_id: u64,
        result: Option<Result<(), String>>,
        recovery_paths: Vec<DirectoryPath>,
    ) -> bool {
        if self.pending_copy != Some(request_id) {
            return false;
        }
        self.pending_copy = None;
        let Some(result) = result else {
            // Cancelling the picker did not perform another file operation.
            return true;
        };
        self.record_recovery(recovery_paths);
        // Saying so is the container's: a toast, which can open the copy.
        let _ = result;
        true
    }

    pub fn apply_saved(
        &mut self,
        request_id: u64,
        fingerprint: String,
        recovery_paths: Vec<DirectoryPath>,
    ) -> bool {
        let Some(b) = &mut self.buffer else {
            return false;
        };
        if !b.saved.acknowledged(request_id, fingerprint) {
            return false;
        }
        self.record_recovery(recovery_paths);
        self.timers.retry = None;
        self.timers.retried = false;
        if self.root_removed {
            self.root_removed();
        } else {
            self.status = FileStatus::Ready;
            if matches!(self.problem, Some(Problem::SaveFailed(_))) {
                self.problem = None;
            }
            // Typing went on while it was written: the rest follows.
            if self.is_dirty() {
                self.timers.autosave = Some(std::time::Instant::now());
            }
        }
        true
    }

    pub fn apply_save_error(
        &mut self,
        request_id: u64,
        failure: FileFailure,
        recovery_paths: Vec<DirectoryPath>,
    ) -> bool {
        let Some(b) = &mut self.buffer else {
            return false;
        };
        if !b.saved.failed(request_id) {
            return false;
        }
        self.record_recovery(recovery_paths);
        match failure {
            FileFailure::ChangedOnDisk => {
                self.status = FileStatus::ChangedOnDisk;
                self.problem = Some(Problem::Conflict);
            }
            FileFailure::Unavailable(message) => {
                self.status = FileStatus::Unavailable;
                self.problem = Some(Problem::Disconnected(Disconnect::Unavailable(message)));
            }
            FileFailure::Unsupported(message) => self.problem = Some(Problem::Broken(message)),
            // **Once more, quietly**, before it is a banner: most failed
            // writes are a file held open for a moment by something else.
            FileFailure::Other(message) => {
                if self.timers.retried {
                    self.timers.retried = false;
                    self.problem = Some(Problem::SaveFailed(message));
                } else {
                    self.timers.retried = true;
                    self.timers.retry = Some(std::time::Instant::now() + status::RETRY_AFTER);
                }
            }
        }
        if self.root_removed {
            self.root_removed();
        }
        true
    }

    pub fn request_check(&mut self) {
        if self.root_removed || self.target_unconfirmed || self.is_renaming() {
            return;
        }
        // Repeated focus events coalesce, but never delay editing.
        if self.pending_read.is_none() && !self.is_saving() {
            self.read(ReadIntent::Check);
        }
    }

    pub fn request_reload(&mut self, discard_changes: bool) {
        if self.root_removed || self.is_renaming() {
            return;
        }
        if self.is_saving() {
            return;
        }
        if self.is_dirty() && !discard_changes {
            self.requests.push(NotepadRequest::ConfirmReload);
            return;
        }
        self.read(ReadIntent::Reload { discard_changes });
    }

    /// The attached folder holding this file, named `folder`, was removed.
    pub fn folder_removed(&mut self, folder: Option<String>) {
        self.problem = Some(Problem::Disconnected(Disconnect::FolderRemoved(folder)));
        self.root_removed();
    }

    pub fn root_removed(&mut self) {
        self.abandon_rename();
        self.root_removed = true;
        self.timers.autosave = None;
        self.timers.retry = None;
        if !matches!(
            self.problem,
            Some(Problem::Disconnected(Disconnect::FolderRemoved(_)))
        ) {
            self.problem = Some(Problem::Disconnected(Disconnect::FolderRemoved(None)));
        }
        self.pending_read = None;
        self.requests.retain(|request| {
            !matches!(
                request,
                NotepadRequest::Read { .. } | NotepadRequest::ConfirmReload
            )
        });
        self.status = FileStatus::Unavailable;
    }

    /// Reach the file again where the tab thinks it is: after it was
    /// unavailable, or a rename could not be confirmed. A read never writes,
    /// so this is safe whatever is there now; edits meet it as a conflict.
    fn reconnect(&mut self) {
        if self.root_removed || self.pending_read.is_some() {
            return;
        }
        self.target_unconfirmed = false;
        let intent = if self.buffer.is_some() {
            ReadIntent::Check
        } else {
            ReadIntent::Reload {
                discard_changes: false,
            }
        };
        self.read(intent);
    }

    fn read(&mut self, intent: ReadIntent) {
        let ticket = ReadTicket {
            request_id: self.request_id(),
            baseline: self.buffer.as_ref().map(|b| b.saved.baseline()),
            intent,
        };
        self.pending_read = Some(ticket);
        self.requests.push(NotepadRequest::Read {
            target: self.target.clone(),
            ticket,
        });
    }

    pub fn apply_read(&mut self, ticket: ReadTicket, file: DirectoryFile) -> bool {
        if self.pending_read != Some(ticket) {
            return false;
        }
        self.pending_read = None;
        // *Keep mine*: what is on disk now becomes the baseline these edits
        // replace, and they are written over it at once.
        if ticket.intent == ReadIntent::Adopt {
            let Some(b) = &mut self.buffer else {
                return false;
            };
            if ticket.baseline != Some(b.saved.baseline()) || b.saved.pending.is_some() {
                return false;
            }
            b.saved.fingerprint = file.fingerprint;
            self.status = FileStatus::Ready;
            self.problem = None;
            self.request_save();
            return true;
        }
        let mut decision = match &self.buffer {
            Some(b) => b
                .saved
                .decide_read(ticket, &file.fingerprint, b.editor.raw_text()),
            None if ticket.baseline.is_none() => ReadDecision::Replace,
            None => ReadDecision::Stale,
        };
        if decision == ReadDecision::Replace
            && (self
                .buffer
                .as_ref()
                .is_some_and(|b| b.editor.is_composing())
                || (self.page_edited()
                    && !matches!(
                        ticket.intent,
                        ReadIntent::Reload {
                            discard_changes: true
                        }
                    )))
        {
            // Provisional IME text is deliberately absent from raw_text and
            // the authored revision; it still must not disappear on a check.
            decision = ReadDecision::Changed;
        }
        match decision {
            ReadDecision::Stale => return false,
            ReadDecision::Same => {
                self.status = FileStatus::Ready;
                // The file is reachable and as this tab left it. Only a write
                // that keeps failing is still a problem.
                if !matches!(self.problem, Some(Problem::SaveFailed(_))) {
                    self.problem = None;
                }
                if self.is_dirty() {
                    self.timers.autosave = Some(std::time::Instant::now());
                }
                return true;
            }
            ReadDecision::Changed => {
                if FileText::decode(&file.bytes).is_err() {
                    self.status = FileStatus::Unsupported;
                    self.problem = Some(Problem::Broken(
                        label(koru_i18n::Key::FileNotEditableReason).to_owned(),
                    ));
                } else {
                    self.status = FileStatus::ChangedOnDisk;
                    self.problem = Some(Problem::Conflict);
                }
            }
            ReadDecision::Replace => match FileText::decode(&file.bytes) {
                Ok(source) => {
                    let was_loaded = self.buffer.is_some();
                    self.install(source, file.fingerprint);
                    if was_loaded {
                        self.timers.updated_until =
                            Some(std::time::Instant::now() + status::UPDATED_FOR);
                    }
                }
                Err(_) => {
                    self.status = FileStatus::Unsupported;
                    if self.buffer.is_some() {
                        self.problem = Some(Problem::Broken(
                            label(koru_i18n::Key::FileNotEditableReason).to_owned(),
                        ));
                    }
                }
            },
        }
        true
    }

    pub fn apply_read_error(&mut self, ticket: ReadTicket, failure: FileFailure) -> bool {
        if self.pending_read != Some(ticket) {
            return false;
        }
        self.pending_read = None;
        if let Some(b) = &self.buffer {
            // Errors from before a successful save are stale too. Typing does
            // not invalidate an availability observation, but keeps its buffer.
            if ticket
                .baseline
                .is_none_or(|old| old.generation != b.saved.baseline().generation)
                || b.saved.pending.is_some()
            {
                return false;
            }
        }
        self.failure(failure);
        true
    }

    /// A read that failed: what the tab can say about its file now.
    fn failure(&mut self, failure: FileFailure) {
        match failure {
            FileFailure::Unsupported(message) => {
                self.status = FileStatus::Unsupported;
                if self.buffer.is_some() {
                    self.problem = Some(Problem::Broken(message));
                } else {
                    self.unsupported = Some(message);
                }
            }
            FileFailure::ChangedOnDisk => {
                self.status = FileStatus::ChangedOnDisk;
                self.problem = Some(Problem::Conflict);
            }
            FileFailure::Unavailable(message) => {
                self.status = FileStatus::Unavailable;
                self.problem = Some(Problem::Disconnected(Disconnect::Unavailable(message)));
            }
            FileFailure::Other(message) => {
                if self.buffer.is_none() {
                    self.status = FileStatus::Unavailable;
                }
                self.problem = Some(Problem::Broken(message));
            }
        }
    }

    fn install(&mut self, source: FileText, fingerprint: String) {
        self.target_unconfirmed = false;
        self.layout_revision = self.layout_revision.wrapping_add(1);
        if let Some(b) = &mut self.buffer {
            b.editor.set_text(&mut self.engine, source.text());
            configure(&mut b.editor, &source);
            b.saved.reloaded(source.text(), fingerprint);
            b.source = source;
        } else {
            let (style, face) = plain_look();
            let mut editor = BlockTextArea::new(&mut self.engine, style);
            editor.set_face(Some(face));
            self.plain_look = Some((style, face));
            editor.set_text(&mut self.engine, source.text());
            configure(&mut editor, &source);
            editor.select_byte_range(&mut self.engine, 0, 0);
            let saved = SaveState::new(source.text(), fingerprint);
            self.buffer = Some(Buffer {
                source,
                editor,
                saved,
            });
        }
        self.status = FileStatus::Ready;
        // Fresh text from the file answers every question about it.
        self.problem = None;
        self.unsupported = None;
        // The page is rebuilt from the text that was just read.
        if self.formatted.is_some() {
            self.build_page();
        }
        self.land_in_text();
    }

    /// **Open at what was searched for**, the way a document's search hit
    /// does: the first occurrence is selected and scrolled to (ASCII case
    /// ignored). Waits for the text when the file is still being read, and
    /// for the page when it is shown formatted.
    pub fn land_on_text(&mut self, text: &str) {
        self.landing = Some(text.to_owned());
        self.land_in_text();
    }

    /// The plain text's half of [`land_on_text`](Self::land_on_text); a page
    /// lands when it is sized (`size_page`).
    fn land_in_text(&mut self) {
        if self.formatted.is_some() {
            return;
        }
        let Some(b) = &mut self.buffer else {
            return;
        };
        let Some(text) = self.landing.take() else {
            return;
        };
        if let Some(range) = crate::result_document::find_ignoring_case(b.editor.raw_text(), &text)
        {
            b.editor
                .select_byte_range(&mut self.engine, range.start, range.end);
        }
    }

    pub fn begin_composition(&mut self) -> bool {
        self.buffer
            .as_mut()
            .is_some_and(|b| b.editor.begin_composition(&mut self.engine))
    }
    pub fn is_composing(&self) -> bool {
        self.buffer
            .as_ref()
            .is_some_and(|b| b.editor.is_composing())
    }
    pub fn editor_input_active(&self) -> bool {
        self.focused && self.buffer.is_some() && self.formatted.is_none() && self.preview.is_none()
    }

    pub fn paste_text(&mut self, text: &str) -> bool {
        if self.preview.is_some() {
            return false;
        }
        if self.formatted.is_some() {
            let Some(page) = self.page_mut() else {
                return false;
            };
            page.paste_text(text);
            self.page_input();
            return true;
        }
        let inserted = self
            .buffer
            .as_mut()
            .is_some_and(|b| b.editor.insert_text(&mut self.engine, text));
        self.changed();
        inserted
    }

    pub fn ime_preedit(&mut self, text: &str) -> bool {
        if !self.is_composing() && !self.begin_composition() {
            return false;
        }
        self.update_composition(text);
        true
    }

    pub fn ime_commit(&mut self, text: &str) -> bool {
        if self.is_composing() {
            self.commit_composition(text);
            true
        } else {
            self.paste_text(text)
        }
    }
    pub fn update_composition(&mut self, text: &str) {
        self.layout_revision = self.layout_revision.wrapping_add(1);
        if let Some(b) = &mut self.buffer {
            b.editor.update_composition(&mut self.engine, text);
        }
        self.changed();
    }
    pub fn commit_composition(&mut self, text: &str) {
        self.layout_revision = self.layout_revision.wrapping_add(1);
        if let Some(b) = &mut self.buffer {
            b.editor.commit_composition(&mut self.engine, text);
        }
        self.changed();
    }
    pub fn cancel_composition(&mut self) {
        self.layout_revision = self.layout_revision.wrapping_add(1);
        if let Some(b) = &mut self.buffer {
            b.editor.cancel_composition(&mut self.engine);
        }
    }
    pub fn composition_rect(&self) -> Option<Rect> {
        self.buffer
            .as_ref()?
            .editor
            .composition_rect_in(self.text_rect())
    }

    /// Candidate placement is available before the first native preedit too.
    pub fn ime_cursor_rect(&self) -> Option<Rect> {
        self.composition_rect()
            .or_else(|| self.buffer.as_ref()?.editor.caret_rect_in(self.text_rect()))
    }

    fn changed(&mut self) {
        let mut edited = false;
        if let Some(b) = &mut self.buffer {
            let before = b.saved.revision;
            b.saved.observe(b.editor.raw_text());
            if b.saved.revision != before {
                self.layout_revision = self.layout_revision.wrapping_add(1);
                edited = true;
            }
            if b.editor.take_edit_rejected() {
                self.requests.push(NotepadRequest::EditRejected);
            }
        }
        if edited {
            self.schedule_autosave(std::time::Instant::now());
        }
    }
    fn text_rect(&self) -> Rect {
        Rect::new(
            12.0,
            self.content_top,
            (self.viewport.w - 24.0).max(1.0),
            (self.viewport.h - self.content_top - 12.0).max(1.0),
        )
    }
    /// Run the menu's `action` row; a row that cannot run now does nothing.
    pub fn action(&mut self, action: Action) {
        if !self.enabled(action) {
            return;
        }
        match action {
            Action::Reload => self.request_reload(false),
            Action::KeepMine => self.read(ReadIntent::Adopt),
            Action::TryAgain if matches!(self.problem, Some(Problem::SaveFailed(_))) => {
                self.problem = None;
                self.timers.retried = false;
                self.request_save();
            }
            Action::TryAgain | Action::Reopen => self.reconnect(),
            Action::CopyDetails | Action::Rename | Action::ShowInFolder | Action::CopyPath => {
                self.requests.push(NotepadRequest::Run(action));
            }
            Action::SaveCopy => self.request_save_copy(),
            Action::OpenInApp => self.requests.push(NotepadRequest::OpenInApp {
                target: self.target.clone(),
            }),
            Action::ShowPlain => self.show_plain(),
            Action::ShowFormatted => self.show_formatted(),
            // Into an attached folder: the copy Save a copy makes, which the
            // container then opens in this tab as the file it now is.
            Action::AddToFolder => self.copy_buffer(),
            Action::Convert | Action::ImportFile => {
                self.requests.push(NotepadRequest::Run(action));
            }
        }
    }
}

/// A font stack and raw weight, with the size and leading it is set at.
type PlainLook = (theme::TextStyle, (&'static str, f32));

/// **How a file's plain text is set: as a page sets prose.** The document
/// body font, at the document text size and its leading — the person's own
/// settings — so the plain view of a file and its formatted one differ only
/// in what they show (the user, 2026-12-20: plain text "should still follow
/// the content page width, font size and font family").
fn plain_look() -> PlainLook {
    let metrics = theme::DocMetrics::at(theme::doc_scale());
    (
        theme::TextStyle::new(
            theme::TextMetrics::new(metrics.glyph, metrics.line),
            theme::FontWeight::Regular,
        ),
        (theme::body_stack(), theme::body_font().weight()),
    )
}

fn configure(editor: &mut BlockTextArea, source: &FileText) {
    editor.set_newline(source.preferred_newline());
    let source = source.clone();
    editor.set_edit_validator(Some(Box::new(move |current, range, replacement| {
        source.validate_edit(current, range, replacement).is_ok()
    })));
}

impl View for NotepadView {
    fn key(
        &mut self,
        _ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if koru_keys::registry::get(koru_keys::ShortcutId::SaveDirectoryFile)
            .chord
            .matches(key, text, mods)
        {
            // Ctrl+S after a write failed is *Try again*.
            if matches!(self.problem, Some(Problem::SaveFailed(_))) {
                self.action(Action::TryAgain);
            } else {
                self.request_save();
            }
            return true;
        }
        // A preview is read: keys that would change it do nothing.
        if self.preview.is_some() && !preview::reads_only(key, mods) {
            return false;
        }
        if self.formatted.is_some() {
            let handled = self
                .page_mut()
                .is_some_and(|page| page.key(key, text, mods));
            self.page_input();
            return handled;
        }
        let handled = self
            .buffer
            .as_mut()
            .is_some_and(|b| b.editor.key(&mut self.engine, key, text, mods) == Typed::Handled);
        self.changed();
        handled
    }
    fn mouse_down(&mut self, _ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        if let Some(action) = self.surface_hit(x, y) {
            self.action(action);
            return true;
        }
        if self.formatted.is_some() {
            let top = self.content_top;
            let handled = y >= top
                && self
                    .page_mut()
                    .is_some_and(|page| page.mouse_down(x, y - top, ctrl));
            self.page_input();
            return handled;
        }
        let rect = self.text_rect();
        self.dragging = self
            .buffer
            .as_mut()
            .is_some_and(|b| b.editor.click(&mut self.engine, rect, x, y));
        self.changed();
        self.dragging
    }
    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        self.pointer = (x, y);
        if self.formatted.is_some() {
            let top = self.content_top;
            return self
                .page_mut()
                .is_some_and(|page| page.mouse_move(x, y - top));
        }
        let rect = self.text_rect();
        if self.dragging
            && let Some(b) = &mut self.buffer
        {
            b.editor.drag(&mut self.engine, rect, x, y);
        }
        true
    }
    fn mouse_up(&mut self, _ws: &mut WorkspaceDoc) -> bool {
        if self.formatted.is_some() {
            let released = self.page_mut().is_some_and(|page| page.mouse_up());
            self.page_input();
            return released;
        }
        if let Some(b) = &mut self.buffer {
            b.editor.release();
        }
        std::mem::take(&mut self.dragging)
    }
    fn mouse_double_click(&mut self, _ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        if self.formatted.is_some() {
            let top = self.content_top;
            return y >= top
                && self
                    .page_mut()
                    .is_some_and(|page| page.mouse_double_click(x, y - top));
        }
        let rect = self.text_rect();
        let handled = self
            .buffer
            .as_mut()
            .is_some_and(|b| b.editor.double_click(&mut self.engine, rect, x, y));
        self.changed();
        handled
    }
    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        if let Some(page) = self.page_mut() {
            page.scroll_by(delta);
            return;
        }
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => y * plain_look().0.metrics.line_height * 3.0,
            MouseScrollDelta::PixelDelta(p) => p.y as f32,
        };
        if let Some(b) = &mut self.buffer {
            b.editor.scroll_by(-dy);
        }
    }
    fn set_viewport(&mut self, w: f32, h: f32) {
        if self.viewport.w != w {
            self.layout_revision = self.layout_revision.wrapping_add(1);
        }
        self.viewport = Rect::new(0.0, 0.0, w, h);
    }
    fn cursor_icon(&self) -> CursorIcon {
        if let Some(page) = self.page() {
            return if self.pointer.1 >= self.content_top {
                page.cursor_icon()
            } else {
                CursorIcon::Default
            };
        }
        if self.buffer.is_some() && self.text_rect().contains(self.pointer.0, self.pointer.1) {
            CursorIcon::Text
        } else {
            CursorIcon::Default
        }
    }
    fn set_window_focused(&mut self, focused: bool) {
        let returned = focused && !self.focused;
        self.focused = focused;
        if !focused {
            self.cancel_composition();
            if let Some(b) = &mut self.buffer {
                b.editor.release();
            }
            self.dragging = false;
        } else if returned {
            self.request_check();
        }
    }
    /// **The frames nobody else asks for.**
    ///
    /// *A page in motion.* A notch of the wheel glides and a selection
    /// dragged past the edge scrolls on, and both move only when a frame is
    /// drawn. The page says when it is moving; this used to answer `false`
    /// for every Markdown file, so a glide advanced only on the frame the
    /// next notch happened to cause — a few milliseconds into a glide that
    /// notch had just restarted. The page crawled while the wheel turned and
    /// jumped on the next frame anything else caused.
    ///
    /// *A file's text still being laid out*, a few blocks a frame after the
    /// ones on screen, until every block is.
    ///
    /// Both end on their own: the page by being drawn, which is what
    /// advances it, and a pane that cannot be shown draws neither.
    fn animating(&self) -> bool {
        if self.not_editable() {
            return false;
        }
        if self.formatted.is_some() {
            return self.page().is_some_and(ResultDocument::is_animating);
        }
        self.buffer
            .as_ref()
            .is_some_and(|b| b.editor.layout_pending())
    }
    fn adopt(&mut self, _ws: &WorkspaceDoc) {}
    fn reseat(&mut self, _ws: &WorkspaceDoc) {}
    fn invalidate(&mut self) {
        self.layout_revision = self.layout_revision.wrapping_add(1);
        if let Some(page) = self.page_mut() {
            page.invalidate();
        }
        if let Some(buffer) = &mut self.buffer {
            let (style, face) = plain_look();
            buffer.editor.set_style(style);
            buffer.editor.set_face(Some(face));
            self.plain_look = Some((style, face));
        }
    }
    fn draw(
        &mut self,
        canvas: &mut Scene,
        _workspace: &Workspace,
        images: &ImageCache,
        root: Affine,
        caret_on: bool,
        pointer: (f32, f32),
    ) {
        // The banner first, across the top; the status row under it, with
        // the `…` (the container's) at its right.
        self.draw_banner(canvas, root);
        self.banner_bottom = self.banner_h();
        let (shown, warning) = self
            .status_label(std::time::Instant::now())
            .unwrap_or(("", false));
        let mut status = shown.to_owned();
        if let Some(recovery) = self.recovery_label() {
            if !status.is_empty() {
                status.push('\n');
            }
            status.push_str(&recovery);
        }
        let menu = self.menu_rect();
        let (left, _) = self.chrome_column();
        let layout = self.engine.simple_layout_wrapped(
            &status,
            theme::role::hint(),
            (menu.x - left - 8.0).max(1.0),
        );
        let status_y = menu.y + ((menu.h - layout.height()) * 0.5).max(0.0);
        let ink = warning.then(|| theme::p().notice_fg);
        scene::draw_layout(canvas, root, &layout, left, status_y, ink);
        self.content_top = (status_y + layout.height()).max(menu.y + menu.h) + 12.0;
        if self.not_editable() {
            self.draw_not_editable(canvas, root, self.content_top);
            return;
        }
        if self.formatted.is_some() {
            self.draw_page(canvas, images, root, caret_on, pointer);
            return;
        }
        self.fit_plain_text();
        let rect = self.text_rect();
        if let Some(b) = &mut self.buffer {
            b.editor
                .draw(canvas, root, &mut self.engine, rect, None, self.focused);
            self.painted_revision = Some(self.layout_revision);
        }
    }
}

#[cfg(test)]
mod component_tests;
#[cfg(test)]
mod tests;
