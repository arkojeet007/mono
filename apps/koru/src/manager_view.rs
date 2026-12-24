// SPDX-License-Identifier: MPL-2.0

//! The windows the manager can host, as one type.
//!
//! [`MainView`] is the container — tabs and side columns. A popped-out document
//! is a [`BuiltInDocument`] on its own, which is a *different* view type. The
//! shell's [`Host`] trait has a single `V`, and every pane holds one, so the two
//! are unified here as [`ManagerView`].
//!
//! That is the whole reason this module exists. Nothing else needs to know both
//! kinds at once: the shell routes by [`View`], and each arm delegates to the
//! view it holds. The container owns the tab strip and the pop-out gesture; the
//! document window owns its close-choice dialog.
//!
//! ## Why the close dialog lives here and not in `koru-document`
//!
//! "Restore as a tab" only means something when there is a container to restore
//! *into*. The standalone `koru-document` binary has no container, so it has no
//! such dialog. The dialog is a property of a document window the *container*
//! popped out, which is exactly what [`DocumentPane`] wraps.

use koru_core::NodeId;
use koru_core::schema::WorkspaceDoc;
use koru_document::BuiltInDocument;
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{ImageCache, icons, scene, theme};
use koru_editor::Editing;
use koru_window::WindowRequest;
use koru_workspace::Workspace;
use koru_workspace_host::{PopoutClose, Settings, View};
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState};
use winit::window::CursorIcon;

use crate::mainview::MainView;

/// One window: the tab container, or a single document popped out on its own.
///
/// `Host::V` is a single type, and every pane the shell opens holds one — so
/// the container and a popped-out document share this enum rather than the shell
/// learning a second view type. Each arm delegates [`View`] straight through.
///
/// **All arms are boxed, and must stay boxed.** `MainView` is tens of
/// kilobytes and `koru-workspace-host` moves `Host::V` by value across
/// `about_to_wait`, `open_document`, `open_pane` and `HashMap::insert`.
/// Unboxed, detaching a tab stacked enough copies (>1 MB) to overflow the
/// main thread's 1 MB Windows stack (`0xc00000fd`) in both debug and release
/// builds. Boxing keeps `ManagerView` at two words.
pub enum ManagerView {
    Container(Box<MainView>),
    Document(Box<DocumentPane>),
    /// One task on its own ([`TaskPane`](crate::task_pane::TaskPane)).
    Task(Box<crate::task_pane::TaskPane>),
    /// An ordinary chat window with its own keyboard, drafts and lifecycle.
    Chats(Box<crate::mainview::chats_window::Chats>),
    Bubble(Box<crate::bubble::Bubble>),
}

/// A document that *is* its window, popped out of a container's tab strip.
///
/// It wraps a [`BuiltInDocument`] that owns its window chrome, and adds the one
/// thing a popped-out document has that a standalone one does not: a close-choice
/// dialog, because closing it can either leave the document closed or restore it
/// as a tab in the container it came from.
pub struct DocumentPane {
    doc: BuiltInDocument,
    /// The original resident authority, independent of global active context.
    resident: Option<(koru_core::WorkspaceId, koru_core::DocumentId)>,
    /// The document node, remembered so "restore as a tab" can name it without
    /// re-asking the editor for its root.
    node: NodeId,
    /// Survives source retirement, when the host can no longer look up its root.
    document: koru_core::DocumentId,
    /// The close-choice overlay, open while the user decides what closing does.
    close: Option<CloseDialog>,
    /// A pending request to restore the document as a container tab. The shell
    /// drains it and routes it to the container, then closes this window.
    wants_restore_tab: bool,
    /// *Support replied · Open* over the document — the same widget the
    /// document's search surface uses, so the notice reaches the active
    /// window whatever kind it is (D18).
    support_toast: Option<koru_ui::Toast>,
    /// The toast's *Open*, forwarded through `take_pane_request`.
    pending_request: Option<koru_workspace_host::PaneRequest>,
    /// True once a close is going ahead, so the dialog does not re-open in
    /// response to the close request it itself produced.
    closing: bool,
    /// The remembered close choice in force this run. `Ask` means the dialog is
    /// shown; the shell passes the persisted value in when the pane is built.
    popout_close: PopoutClose,
    /// A window-level request the dialog (or a vetoed close) asked the shell to
    /// perform. Separate from the document's own request so the dialog can emit
    /// a close after resolving without going through the document.
    outgoing: Option<WindowRequest>,
    /// A new remembered choice the user made this run, if any. The shell writes
    /// it to `Settings`.
    pending_setting: Option<PopoutClose>,
    /// The task this window's caret was last in — the caret half of the
    /// content-burst boundary (ADR-273). A popped-out document is a window and
    /// therefore has a caret of its own; the container's copy is on `MainView`.
    task_caret: crate::tasks::TaskCaret,
    /// *Dock in Koru*, in the caption.
    dock: crate::dock_button::DockButton,
}

impl DocumentPane {
    /// The pane a task's own window shows the task in: the page with its title
    /// as its first line, the task's list, date and priority under it, and no
    /// caption — the window around it draws that.
    pub(crate) fn for_task(ws: &WorkspaceDoc, task: NodeId) -> Self {
        let mut doc = BuiltInDocument::open(ws, task);
        doc.editor.body.title_chips_below = true;
        doc.editor.body.rebuild(ws);
        Editing::set_view_mode(&mut doc, theme::ViewMode::Full);
        Self::over(ws, doc, task, PopoutClose::Close)
    }

    /// The document is being deleted for good: the window goes, unasked.
    /// Answers whether this window was on it.
    fn quiesce(&mut self, document: koru_core::DocumentId, root: Option<NodeId>) -> bool {
        if self.document != document && root != Some(self.node) {
            return false;
        }
        self.closing = true;
        self.close = None;
        self.wants_restore_tab = false;
        self.pending_request = None;
        self.outgoing = Some(WindowRequest::Close);
        true
    }

    fn content_bursts(&mut self, ws: &WorkspaceDoc) -> Vec<koru_core::EntityRef> {
        let edits = Editing::body_mut(&mut self.doc).take_task_text_edits();
        let Self {
            doc, task_caret, ..
        } = self;
        task_caret.dispatched(edits, || Editing::body(doc).caret_task(ws))
    }

    pub(crate) fn doc(&self) -> &BuiltInDocument {
        &self.doc
    }

    pub(crate) fn doc_mut(&mut self) -> &mut BuiltInDocument {
        &mut self.doc
    }

    pub(crate) fn document(&self) -> koru_core::DocumentId {
        self.document
    }

    /// Where *Dock in Koru* stands in the caption.
    fn dock_rect(&self) -> Option<Rect> {
        let cap = koru_document::caption::strip(self.viewport().0);
        self.dock
            .rect(cap, self.doc.caption_right()? - crate::dock_button::GAP)
    }

    /// Where a toast sits over this window: the whole viewport, the toast's
    /// own placement rule putting it at the bottom.
    fn toast_area(&self) -> koru_draw::geometry::Rect {
        let (w, h) = self.doc.editor.view.viewport;
        koru_draw::geometry::Rect::new(0.0, 0.0, w, h)
    }

    /// The toast's *Open*, drained by the shell like the container's requests.
    fn take_pane_request(&mut self) -> Option<koru_workspace_host::PaneRequest> {
        self.pending_request.take()
    }

    /// Open `doc` in its own window, sharing the live workspace. `popout_close`
    /// is the remembered close choice (the shell reads it from `Settings`).
    pub fn open(ws: &WorkspaceDoc, doc: NodeId, popout_close: PopoutClose) -> Self {
        let view = BuiltInDocument::open(ws, doc).owns_the_window(ws);
        Self::over(ws, view, doc, popout_close)
    }

    fn over(
        ws: &WorkspaceDoc,
        view: BuiltInDocument,
        doc: NodeId,
        popout_close: PopoutClose,
    ) -> Self {
        Self {
            doc: view,
            resident: ws.id().zip(ws.stamped_document_id()),
            node: doc,
            document: ws.own_document_id().unwrap_or_else(|| ws.document_id(doc)),
            close: None,
            support_toast: None,
            pending_request: None,
            wants_restore_tab: false,
            closing: false,
            popout_close,
            outgoing: None,
            pending_setting: None,
            task_caret: crate::tasks::TaskCaret::default(),
            dock: crate::dock_button::DockButton::default(),
        }
    }

    /// The viewport, read from the editor so the dialog can centre in it.
    fn viewport(&self) -> (f32, f32) {
        self.doc.editor.view.viewport
    }

    /// Apply a close choice taken either from the dialog or a remembered setting.
    ///
    /// `remember` writes the choice back via [`take_popout_close_setting`]; the
    /// shell persists it. Either way the window is asked to close, and "restore"
    /// flags a tab restore for the shell to drain.
    fn choose(&mut self, choice: CloseChoice, remember: bool) {
        let setting = match choice {
            CloseChoice::Restore => PopoutClose::RestoreTab,
            CloseChoice::Close => PopoutClose::Close,
        };
        if remember {
            self.popout_close = setting;
            self.pending_setting = Some(setting);
        }
        if matches!(choice, CloseChoice::Restore) {
            self.wants_restore_tab = true;
        }
        self.closing = true;
        self.close = None;
        self.outgoing = Some(WindowRequest::Close);
    }
}

impl View for DocumentPane {
    fn editing_document(&self) -> Option<(koru_core::WorkspaceId, koru_core::DocumentId)> {
        self.resident
    }

    fn ime_target(&self) -> Option<koru_workspace_host::ImeTarget> {
        if self.close.is_some() {
            return None;
        }
        View::ime_target(&self.doc)
    }

    fn ime(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: koru_workspace_host::ImeTargetId,
        event: &winit::event::Ime,
    ) -> bool {
        // A close dialog withdraws input, but the old owner must still be
        // cancellable after the dialog has appeared.
        if self.close.is_some() && !matches!(event, winit::event::Ime::Disabled) {
            return false;
        }
        View::ime(&mut self.doc, ws, target, event)
    }

    /// **Straight through to the document, which draws its own caption.**
    ///
    /// A popped-out window shares the container's workspace, so it is owed the
    /// same answer about the store. Without this line the pane swallowed it and
    /// the one window somebody had put a document into to concentrate on was
    /// the one window that never said the store was away.
    fn set_store_trouble(&mut self, trouble: Option<koru_workspace::StoreTrouble>) -> bool {
        View::set_store_trouble(&mut self.doc, trouble)
    }

    /// The document was **replaced**, not edited. Every `ChangeTracker` under
    /// this view is a subscription on the old one and is dead, so this rebuilds
    /// rather than patching — `adopt` cannot help here and never will.
    fn reseat(&mut self, ws: &WorkspaceDoc) {
        // The node this window was showing lived in the closed document, so
        // there is no id left to reopen at — `first` lands on whatever the new
        // workspace's library offers, the same as a cold start.
        self.doc = BuiltInDocument::first(ws);
        self.resident = ws.id().zip(ws.stamped_document_id());
        if let Some(root) = View::document_root(&self.doc) {
            self.node = root;
            self.document = ws.own_document_id().unwrap_or_else(|| ws.document_id(root));
        }
    }

    fn key(
        &mut self,
        ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        // The dialog is modal: Esc cancels (closes the document), Enter confirms
        // the default (restore tab), and anything else is swallowed so typing
        // does not reach the editor behind it.
        if self.close.is_some() {
            use winit::keyboard::NamedKey;
            match key {
                Key::Named(NamedKey::Escape) => self.choose(CloseChoice::Close, false),
                Key::Named(NamedKey::Enter) => {
                    let remember = self.close.as_ref().is_some_and(|d| d.remember);
                    self.choose(CloseChoice::Restore, remember);
                }
                _ => {}
            }
            return true;
        }
        BuiltInDocument::key(&mut self.doc, ws, key, text, mods)
    }

    fn mouse_down(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        // The dialog takes the click first; resolving a choice ends the
        // interaction, so the hit and the "remember" flag are read out before
        // `choose` borrows `self` again.
        let viewport = self.viewport();
        if let Some(hit) = self.close.as_ref().and_then(|d| d.hit_at(viewport, x, y)) {
            let remember = self.close.as_ref().is_some_and(|d| d.remember);
            match hit {
                CloseHit::Remember => {
                    if let Some(d) = self.close.as_mut() {
                        d.remember = !d.remember;
                    }
                }
                CloseHit::Restore => self.choose(CloseChoice::Restore, remember),
                CloseHit::Close => self.choose(CloseChoice::Close, remember),
            }
            return true;
        }
        if self.close.is_some() {
            // A click outside the dialog dismisses it and closes the document,
            // the way cancelling a native close confirm does.
            self.choose(CloseChoice::Close, false);
            return true;
        }
        if self.support_toast.is_some() {
            let over = self.toast_area();
            let engine = &mut self.doc.editor.view.engine;
            if let Some(toast) = self.support_toast.as_mut() {
                match toast.mouse_down(engine, over, over.y + over.h, x, y) {
                    koru_ui::toast::Outcome::Action => {
                        self.support_toast = None;
                        self.pending_request = Some(koru_workspace_host::PaneRequest::OpenSupport);
                        return true;
                    }
                    koru_ui::toast::Outcome::Dismiss => {
                        self.support_toast = None;
                        return true;
                    }
                    koru_ui::toast::Outcome::Secondary | koru_ui::toast::Outcome::Miss => {}
                }
            }
        }
        if self.dock_rect().is_some_and(|at| at.contains(x, y)) {
            self.dock.press();
            return true;
        }
        BuiltInDocument::mouse_down(&mut self.doc, ws, x, y, ctrl)
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self.close.is_some() {
            let viewport = self.viewport();
            let new = self.close.as_ref().and_then(|d| d.hit_at(viewport, x, y));
            let mut changed = false;
            if let Some(d) = self.close.as_mut() {
                changed = new != d.hover;
                d.hover = new;
            }
            return changed;
        }
        let on_dock = self.dock_rect().is_some_and(|at| at.contains(x, y));
        let changed = std::mem::replace(&mut self.dock.hovered, on_dock) != on_dock;
        BuiltInDocument::mouse_move(&mut self.doc, x, y) || changed
    }

    fn mouse_up(&mut self, ws: &mut WorkspaceDoc) -> bool {
        if self.close.is_some() {
            return false;
        }
        Editing::mouse_up(&mut self.doc, ws)
    }

    fn mouse_double_click(&mut self, ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        if self.close.is_some() || self.dock_rect().is_some_and(|at| at.contains(x, y)) {
            return true;
        }
        BuiltInDocument::mouse_double_click(&mut self.doc, ws, x, y)
    }

    fn cursor_icon(&self) -> CursorIcon {
        // The dialog owns the pointer while it is open, so the document's
        // I-beam cannot show through it. It does not change shape over the
        // buttons or the checkbox — Koru does not use the hand cursor
        // (`docs/features/design/DESIGN.md`) — and the arms are the record of what is pressable.
        if let Some(dialog) = &self.close {
            return match dialog.hover {
                Some(CloseHit::Restore) | Some(CloseHit::Close) | Some(CloseHit::Remember) => {
                    koru_ui::cursor::PRESS
                }
                None => koru_ui::cursor::IDLE,
            };
        }
        View::cursor_icon(&self.doc)
    }

    // The zoom gestures reach the document for its diagram viewer; the
    // close dialog, when it stands, lets nothing through.
    fn zoom_wheel(&mut self, delta: MouseScrollDelta, x: f32, y: f32) -> bool {
        if self.close.is_some() {
            return false;
        }
        View::zoom_wheel(&mut self.doc, delta, x, y)
    }

    fn zoom_key(&mut self, intent: koru_workspace_host::ZoomIntent) -> bool {
        if self.close.is_some() {
            return false;
        }
        View::zoom_key(&mut self.doc, intent)
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        if self.close.is_some() {
            return;
        }
        Editing::scroll_by(&mut self.doc, delta);
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        Editing::set_viewport(&mut self.doc, w, h);
    }

    fn set_mods(&mut self, mods: ModifiersState) {
        self.doc.editor.view.mods = mods;
    }

    fn set_maximized(&mut self, maximized: bool) {
        View::set_maximized(&mut self.doc, maximized);
    }

    fn set_pinned(&mut self, pinned: bool) {
        View::set_pinned(&mut self.doc, pinned);
    }

    fn adopt(&mut self, ws: &WorkspaceDoc) {
        Editing::adopt(&mut self.doc, ws);
    }

    fn invalidate(&mut self) {
        View::invalidate(&mut self.doc);
        self.dock.remeasure();
    }

    fn set_dockable(&mut self, dockable: bool) -> bool {
        let changed = self.dock.offer(dockable, &mut self.doc.editor.view.engine);
        if changed {
            let width = self
                .dock_rect()
                .map_or(0.0, |at| at.w + crate::dock_button::GAP);
            self.doc.reserve_caption(width);
        }
        changed
    }

    fn take_wants_dock(&mut self) -> bool {
        self.dock.take_pressed()
    }

    fn take_docked(&mut self) -> Option<koru_workspace_host::Docked> {
        Some(koru_workspace_host::Docked::Page {
            page: self.node,
            at: crate::mainview::place_in(&self.doc),
        })
    }

    fn draw(
        &mut self,
        scene: &mut Scene,
        workspace: &Workspace,
        images: &ImageCache,
        root: Affine,
        caret_on: bool,
        pointer: (f32, f32),
    ) {
        View::draw(
            &mut self.doc,
            scene,
            workspace,
            images,
            root,
            caret_on,
            pointer,
        );
        if let Some(at) = self.dock_rect() {
            let engine = &mut self.doc.editor.view.engine;
            self.dock.draw(scene, root, engine, at);
        }
        if self.close.is_some() {
            // Read the viewport out (a copy) and borrow the engine directly, so
            // neither holds `self` across the other.
            let viewport = self.doc.editor.view.viewport;
            let engine = &mut self.doc.editor.view.engine;
            if let Some(dialog) = self.close.as_ref() {
                dialog.draw(scene, root, engine, viewport);
            }
        }
        if self.support_toast.is_some() {
            let now = std::time::Instant::now();
            let over = self.toast_area();
            let engine = &mut self.doc.editor.view.engine;
            if let Some(toast) = self.support_toast.as_ref()
                && let Some(alpha) = toast.alpha(now)
            {
                toast.draw(scene, root, engine, over, over.y + over.h, alpha, now);
            }
        }
    }

    /// *Support replied · Open* over the document (D18: the active window,
    /// whichever kind it is).
    fn show_support_reply(&mut self) -> bool {
        let lang = crate::format::lang();
        self.support_toast = Some(koru_ui::Toast::new(
            koru_i18n::t(lang, koru_i18n::Key::SupportReplied).to_string(),
            Some(koru_i18n::t(lang, koru_i18n::Key::SupportOpen)),
            std::time::Instant::now(),
        ));
        true
    }

    fn maintenance_deadline(&self) -> Option<std::time::Instant> {
        self.maintenance_clock().map(|(at, _)| at)
    }

    fn maintenance_clock(&self) -> Option<(std::time::Instant, &'static str)> {
        let toast = self.support_toast.as_ref().map(|_| {
            (
                std::time::Instant::now() + std::time::Duration::from_millis(250),
                "view:support_toast",
            )
        });
        match (toast, View::maintenance_clock(&self.doc)) {
            (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
            (a, b) => a.or(b),
        }
    }

    fn maintain(&mut self, ws: &mut WorkspaceDoc, now: std::time::Instant) -> bool {
        let expired = self
            .support_toast
            .as_ref()
            .is_some_and(|t| t.alpha(now).is_none());
        if expired {
            self.support_toast = None;
        }
        View::maintain(&mut self.doc, ws, now) || expired
    }

    fn document_root(&self) -> Option<NodeId> {
        Some(self.node)
    }

    fn take_wants_open(&mut self) -> Option<NodeId> {
        View::take_wants_open(&mut self.doc)
    }

    fn take_wants_sharing_toggle(&mut self) -> bool {
        View::take_wants_sharing_toggle(&mut self.doc)
    }

    fn take_wants_image(&mut self) -> Option<NodeId> {
        View::take_wants_image(&mut self.doc)
    }

    fn take_wants_attachment(&mut self) -> Option<NodeId> {
        View::take_wants_attachment(&mut self.doc)
    }

    fn take_wants_dictation(&mut self) -> bool {
        View::take_wants_dictation(&mut self.doc)
    }

    fn insert_attachment(
        &mut self,
        ws: &mut WorkspaceDoc,
        node: NodeId,
        files: &[(koru_core::DocumentId, String)],
    ) {
        View::insert_attachment(&mut self.doc, ws, node, files)
    }

    fn attachment_cancelled(&mut self, ws: &mut WorkspaceDoc, node: NodeId) {
        View::attachment_cancelled(&mut self.doc, ws, node)
    }

    fn take_wants_file_action(
        &mut self,
    ) -> Option<(koru_core::DocumentId, koru_workspace_host::FileAction)> {
        View::take_wants_file_action(&mut self.doc)
    }

    fn take_wants_save_diagram_as(
        &mut self,
        ws: &WorkspaceDoc,
    ) -> Option<koru_workspace_host::SaveDiagram> {
        View::take_wants_save_diagram_as(&mut self.doc, ws)
    }

    fn take_wants_copy_diagram(&mut self) -> Option<koru_workspace_host::CopyDiagram> {
        View::take_wants_copy_diagram(&mut self.doc)
    }

    fn take_wants_create_tag(&mut self) -> Option<(Vec<NodeId>, String)> {
        View::take_wants_create_tag(&mut self.doc)
    }

    fn take_wants_join_new_list(&mut self) -> Option<(Vec<NodeId>, String, Option<String>)> {
        View::take_wants_join_new_list(&mut self.doc)
    }

    fn take_wants_create_list(&mut self) -> Option<koru_workspace_host::tasks::ListCreate> {
        View::take_wants_create_list(&mut self.doc)
    }

    fn take_wants_list_edits(&mut self) -> Vec<koru_workspace_host::tasks::ListEdit> {
        View::take_wants_list_edits(&mut self.doc)
    }

    fn take_wants_task_commands(&mut self) -> Vec<koru_workspace_host::tasks::TaskCommand> {
        View::take_wants_task_commands(&mut self.doc)
    }

    fn take_wants_task_view(&mut self) -> Option<NodeId> {
        View::take_wants_task_view(&mut self.doc)
    }

    fn take_wants_task_list(&mut self) -> Option<koru_core::ids::ListId> {
        View::take_wants_task_list(&mut self.doc)
    }

    fn task_command_failed(
        &mut self,
        command: &koru_workspace_host::tasks::TaskCommand,
        error: &str,
    ) -> bool {
        View::task_command_failed(&mut self.doc, command, error)
    }

    fn task_command_landed(&mut self, landed: &koru_workspace_host::tasks::Landed) -> bool {
        View::task_command_landed(&mut self.doc, landed)
    }

    fn take_wants_workspace_word(&mut self) -> Option<(String, String)> {
        View::take_wants_workspace_word(&mut self.doc)
    }

    fn set_tag_table(&mut self, tags: &[koru_core::system::TagEntry]) -> bool {
        View::set_tag_table(&mut self.doc, tags)
    }

    fn set_list_table(&mut self, lists: &[koru_core::system::ListNode]) -> bool {
        View::set_list_table(&mut self.doc, lists)
    }

    fn set_workspace(&mut self, workspace: Option<koru_core::WorkspaceId>) -> bool {
        View::set_workspace(&mut self.doc, workspace)
    }

    fn take_wants_copy_image(&mut self) -> Option<String> {
        View::take_wants_copy_image(&mut self.doc)
    }

    fn take_wants_open_image(
        &mut self,
        ws: &WorkspaceDoc,
    ) -> Option<koru_workspace_host::OpenDocumentImage> {
        View::take_wants_open_image(&mut self.doc, ws)
    }

    fn show_document_image(
        &mut self,
        node: NodeId,
        title: String,
        image: std::sync::Arc<koru_ui::media_viewer::ViewerImage>,
    ) -> bool {
        View::show_document_image(&mut self.doc, node, title, image)
    }

    fn take_wants_save_image_as(&mut self) -> Option<koru_workspace_host::SaveDocumentImage> {
        View::take_wants_save_image_as(&mut self.doc)
    }

    fn take_wants_save_reading(&mut self) -> Option<String> {
        View::take_wants_save_reading(&mut self.doc)
    }

    fn take_wants_reading_offers(&mut self) -> Option<String> {
        View::take_wants_reading_offers(&mut self.doc)
    }

    fn take_wants_read_again(&mut self) -> Option<String> {
        View::take_wants_read_again(&mut self.doc)
    }

    fn set_reading_offers(
        &mut self,
        target: &koru_workspace_host::reading_file::ReadingTarget,
        offers: Option<koru_workspace_host::reading_requests::ReadingOffers>,
    ) -> bool {
        View::set_reading_offers(&mut self.doc, target, offers)
    }

    fn take_wants_picture_texts(&mut self) -> Vec<String> {
        View::take_wants_picture_texts(&mut self.doc)
    }

    fn set_picture_text(&mut self, hash: &str, text: Option<&str>) -> bool {
        View::set_picture_text(&mut self.doc, hash, text)
    }

    fn take_wants_copy_html(&mut self) -> Option<(String, String)> {
        View::take_wants_copy_html(&mut self.doc)
    }

    fn apply_pending_image_cut(&mut self, ws: &mut WorkspaceDoc) -> bool {
        View::apply_pending_image_cut(&mut self.doc, ws)
    }

    fn insert_image(
        &mut self,
        ws: &mut WorkspaceDoc,
        node: NodeId,
        hash: &str,
        mime: &str,
        width: Option<u32>,
        height: Option<u32>,
    ) {
        View::insert_image(&mut self.doc, ws, node, hash, mime, width, height);
    }

    fn append_image(
        &mut self,
        ws: &mut WorkspaceDoc,
        hash: &str,
        mime: &str,
        width: Option<u32>,
        height: Option<u32>,
    ) {
        View::append_image(&mut self.doc, ws, hash, mime, width, height);
    }

    fn take_wants_paste_image(&mut self) -> Option<koru_workspace_host::PasteTarget> {
        View::take_wants_paste_image(&mut self.doc)
    }

    fn take_wants_paste_rich(&mut self) -> Option<(koru_workspace_host::PasteTarget, String)> {
        View::take_wants_paste_rich(&mut self.doc)
    }

    fn paste_images(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: Option<koru_workspace_host::PasteTarget>,
        images: &[koru_workspace_host::PastedImage],
    ) {
        View::paste_images(&mut self.doc, ws, target, images);
    }

    fn paste_text(&mut self, ws: &mut WorkspaceDoc, text: &str) {
        View::paste_text(&mut self.doc, ws, text);
    }

    fn begin_image_import(
        &mut self,
        ws: &WorkspaceDoc,
        ticket: koru_workspace_host::ImageTicket,
        place: &koru_workspace_host::ImagePlace,
    ) {
        View::begin_image_import(&mut self.doc, ws, ticket, place);
    }

    fn size_image_import(
        &mut self,
        ticket: koru_workspace_host::ImageTicket,
        sizes: &[(u32, u32)],
    ) {
        View::size_image_import(&mut self.doc, ticket, sizes);
    }

    fn finish_image_import(
        &mut self,
        ws: &mut WorkspaceDoc,
        ticket: koru_workspace_host::ImageTicket,
        place: koru_workspace_host::ImagePlace,
        images: &[koru_workspace_host::PastedImage],
    ) {
        View::finish_image_import(&mut self.doc, ws, ticket, place, images);
    }

    fn end_image_import(&mut self, ticket: koru_workspace_host::ImageTicket) -> bool {
        View::end_image_import(&mut self.doc, ticket)
    }

    fn image_mip_side(&self) -> Option<koru_workspace_host::ImageMipSide> {
        View::image_mip_side(&self.doc)
    }

    fn paste_rich(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: Option<koru_workspace_host::PasteTarget>,
        blocks: &[koru_workspace_host::RichBlock],
    ) {
        View::paste_rich(&mut self.doc, ws, target, blocks);
    }

    fn animating(&self) -> bool {
        View::animating(&self.doc)
    }

    fn take_wants_restore_tab(&mut self) -> Option<NodeId> {
        self.wants_restore_tab.then_some(self.node)
    }

    fn take_window_request(&mut self) -> Option<WindowRequest> {
        if let Some(req) = self.outgoing.take() {
            return Some(req);
        }
        View::take_window_request(&mut self.doc)
    }

    /// Veto an immediate close when the dialog should be shown: open it, and the
    /// shell leaves the window up. A remembered choice (or an already-started
    /// close) lets the close through.
    fn request_close(&mut self) -> bool {
        if self.closing {
            return false;
        }
        match self.popout_close {
            PopoutClose::Ask => {
                self.close = Some(CloseDialog::new());
                true
            }
            PopoutClose::Close => {
                self.choose(CloseChoice::Close, false);
                false
            }
            PopoutClose::RestoreTab => {
                self.choose(CloseChoice::Restore, false);
                false
            }
        }
    }

    fn take_popout_close_setting(&mut self) -> Option<PopoutClose> {
        self.pending_setting.take()
    }

    fn set_popout_close(&mut self, choice: PopoutClose) {
        self.popout_close = choice;
    }

    fn restore(&mut self, _ws: &Workspace, _settings: &Settings) {}
    fn capture(&self, _settings: &mut Settings) {}
}

/// **Hand one `View` method to whichever window this is.**
///
/// [`ManagerView`] implements [`View`] by hand, one `match` per method, and
/// the shell calls every method on *this* enum — so a method the container
/// implements and this file never names falls through to the trait's default,
/// which is a real implementation and a plausible answer. Nothing fails to
/// compile and nothing is logged; the feature is simply never called.
///
/// It has bitten six times. The sixth was *Change…* in the delegate dialog:
/// the picker opened, a folder was chosen, and
/// [`View::delegate_folder_chosen`] answered `false` here without ever
/// reaching the container — so the row kept the old folder, nothing was
/// stored, and a refused folder said nothing either. Twenty methods were in
/// that state at once, including the crumb a finished run leaves in the
/// document it came from.
///
/// Every method written through this macro is one **both** arms answer for
/// themselves. [`DocumentPane`] implements [`View`] too, so a popped-out
/// window with no opinion inherits exactly the default it would have inherited
/// by being forgotten — what changes is that the container is no longer
/// forgotten alongside it, and adding one is a line rather than six.
macro_rules! forward_to_the_window {
    ($( fn $name:ident(&mut self $(, $arg:ident: $ty:ty)* $(,)?) $(-> $ret:ty)?; )+) => {
        $(
            fn $name(&mut self $(, $arg: $ty)*) $(-> $ret)? {
                match self {
                    Self::Container(view) => view.$name($($arg),*),
                    Self::Document(view) => view.$name($($arg),*),
                    Self::Chats(view) => view.$name($($arg),*),
                    Self::Bubble(view) => view.$name($($arg),*),
                    Self::Task(view) => view.$name($($arg),*),
                }
            }
        )+
    };
}

impl ManagerView {
    /// **The activity drain, and the one place it happens** ([ADR-286]).
    ///
    /// Every event the shell delivers to a window arrives at this enum: it is a
    /// pane's whole view, so a task gesture — a checkbox, a `/due`, a chip's
    /// `×`, a menu row — has finished by the time one of the arms below
    /// returns. That is the moment to drain: the command has run, the document
    /// is no longer borrowed, and the intents the view left behind can go to
    /// the host wrapper that owns their attribution and their scheduling.
    ///
    /// It hangs off the five arms that are handed a `WorkspaceDoc` — the ones
    /// that can have changed something. A pointer move, a scroll or a viewport
    /// change cannot produce a command, so they are not asked.
    ///
    /// Written as a pass-through over the answer rather than a bare call so a
    /// dispatch arm reads as one expression and cannot return early past it.
    ///
    /// [ADR-286]: ../../../docs/decisions/ADR-276-300.md#adr-286-taskboundary--six-canonical-commands-own-task-state-and-every-host-is-a-thin-wrapper-around-them
    fn dispatched(&mut self, ws: &WorkspaceDoc, handled: bool) -> bool {
        let mut revealed = false;
        let owed = match self {
            Self::Container(v) => {
                let owed = v.take_task_activity();
                // With the written document in hand: the mark carries the
                // write's version, so the surfaces can wait for the read
                // model to include it rather than draw the first answer back.
                v.note_task_activity(ws, &owed);
                // **And the ask to be shown on the Tasks page, here, after
                // every dispatch** — its doc said it was drained on this
                // sweep, but it was drained only when a document arrival
                // happened to run the explore gestures, so *View in Tasks*
                // pressed in a document already open did nothing (finding 32).
                revealed = v.drain_task_view_request(ws);
                owed
            }
            Self::Document(v) => Editing::body_mut(&mut v.doc).take_task_activity(),
            Self::Chats(_) | Self::Bubble(_) => return handled,
            Self::Task(t) => Editing::body_mut(t.page_mut().doc_mut()).take_task_activity(),
        };
        // **The invalidation moved inside the drain**, and this is what it used
        // to be: `task_counts_invalidate` here, on the container arm, so the
        // rail's numbers did not wait for a coarse tick after the checkbox you
        // just pressed. It was right about the moment and wrong about the
        // reach — the page in front of you is a third reading of the same
        // facts and was left on that tick, which is how a queue came to say
        // *Nothing waiting* beside a rail that had already counted the row.
        //
        // `MainView::take_task_activity` now marks all three, so the signal has
        // one home rather than two that agree until one of them is edited.
        crate::tasks::attempt(owed);
        self.content_bursts(ws);
        handled || revealed
    }

    /// **The content-burst half of the same drain** ([ADR-286]).
    ///
    /// It hangs here rather than beside the activity sink because the two owe
    /// different things: an intent is a command's answer and goes out as it
    /// stands, while a text edit is one keystroke of a burst nobody has decided
    /// the end of yet. What the editors noted is handed to the window's
    /// [`TaskCaret`], which is the only thing that decides a boundary, and what
    /// it answers is emitted.
    ///
    /// **The caret is read lazily.** `caret_task` is a document read, and the
    /// overwhelming majority of events edit no task and leave no burst open —
    /// so the closure is not called at all unless one of those two is true.
    ///
    /// [`TaskCaret`]: crate::tasks::TaskCaret
    /// [ADR-286]: ../../../docs/decisions/ADR-276-300.md#adr-286-taskboundary--six-canonical-commands-own-task-state-and-every-host-is-a-thin-wrapper-around-them
    fn content_bursts(&mut self, ws: &WorkspaceDoc) {
        let ended = match self {
            Self::Container(v) => v.drain_content_bursts(ws),
            Self::Document(v) => v.content_bursts(ws),
            Self::Chats(_) | Self::Bubble(_) => return,
            Self::Task(t) => t.page_mut().content_bursts(ws),
        };
        crate::tasks::content_changed(&ended);
    }
}

impl View for ManagerView {
    fn profile_item_home(&self, id: uuid::Uuid) -> Option<koru_core::WorkspaceId> {
        match self {
            Self::Container(v) => v.global_home(id),
            Self::Chats(v) => v.profile_item_home(id),
            Self::Bubble(v) => v.profile_item_home(id),
            _ => None,
        }
    }
    fn floating_item_scope(&self) -> Option<(koru_core::WorkspaceId, bool)> {
        match self {
            Self::Bubble(v) => v.floating_item_scope(),
            _ => None,
        }
    }
    fn set_profile_item(&mut self, home: Option<koru_core::WorkspaceId>) {
        match self {
            Self::Bubble(v) => v.set_profile_item(home),
            Self::Chats(v) => v.set_profile_item(home),
            _ => {}
        }
    }
    fn companion_item(&self) -> Option<koru_workspace_host::FloatingWindow> {
        match self {
            Self::Chats(v) => v.companion_item(),
            _ => None,
        }
    }
    fn floating_companion(&self) -> bool {
        matches!(self,Self::Chats(view) if view.floating_companion())
    }
    fn floating_shape(&self) -> Option<koru_window::FloatingShape> {
        match self {
            Self::Bubble(v) => v.floating_shape(),
            _ => None,
        }
    }
    forward_to_the_window! {
        fn take_float_command(&mut self) -> Option<koru_workspace_host::FloatCommand>;
        fn sync_floating_items(&mut self, ids:&[uuid::Uuid]) -> bool;
        fn sync_workspace_float(&mut self, enabled:bool, open:bool, reveal:bool) -> bool;
    }
    fn window_family(&self) -> Option<&'static str> {
        match self {
            Self::Chats(view) => view.window_family(),
            Self::Bubble(view) => view.window_family(),
            _ => None,
        }
    }
    fn take_container_request(&mut self) -> Option<koru_workspace_host::ContainerRequest> {
        match self {
            Self::Chats(view) => view.take_container_request(),
            Self::Bubble(view) => view.take_container_request(),
            _ => None,
        }
    }
    fn serve_container_request(&mut self, request: Box<dyn std::any::Any>) -> bool {
        match self {
            Self::Container(view) => view.receive_chat_window(request),
            _ => false,
        }
    }
    fn child_document_request(&self) -> Option<koru_workspace_host::ChildDocumentRequest> {
        match self {
            Self::Container(view) => view.child_document_request(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => None,
        }
    }

    fn editing_document(&self) -> Option<(koru_core::WorkspaceId, koru_core::DocumentId)> {
        match self {
            Self::Container(view) => view.editing_document(),
            Self::Document(view) => view.editing_document(),
            Self::Chats(t) => t.editing_document(),
            Self::Bubble(t) => t.editing_document(),
            Self::Task(t) => t.editing_document(),
        }
    }

    fn ime_target(&self) -> Option<koru_workspace_host::ImeTarget> {
        match self {
            Self::Container(view) => view.ime_target(),
            Self::Document(view) => view.ime_target(),
            Self::Chats(t) => t.ime_target(),
            Self::Bubble(t) => t.ime_target(),
            Self::Task(t) => t.ime_target(),
        }
    }

    fn ime(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: koru_workspace_host::ImeTargetId,
        event: &winit::event::Ime,
    ) -> bool {
        let handled = match self {
            Self::Container(view) => view.ime(ws, target, event),
            Self::Document(view) => view.ime(ws, target, event),
            Self::Chats(t) => t.ime(ws, target, event),
            Self::Bubble(t) => t.ime(ws, target, event),
            Self::Task(t) => t.page_mut().ime(ws, target, event),
        };
        if handled && matches!(event, winit::event::Ime::Commit(_)) {
            self.dispatched(ws, handled)
        } else {
            handled
        }
    }

    forward_to_the_window! {
        fn set_dockable(&mut self, dockable: bool) -> bool;
        fn sync_standalone_chats(&mut self, open: bool) -> bool;
        fn take_wants_dock(&mut self) -> bool;
        fn take_docked(&mut self) -> Option<koru_workspace_host::Docked>;
        fn keep_docked(&mut self, item: koru_workspace_host::Docked);
        fn dock(&mut self, ws: &WorkspaceDoc, item: koru_workspace_host::Docked, replace: bool) -> Option<koru_workspace_host::Docked>;
    }

    forward_to_the_window! {
        fn begin_file_image_open(&mut self, file: koru_core::DocumentId) -> bool;
        fn show_file_reading(&mut self, file: koru_core::DocumentId, details: Result<koru_workspace_host::reading_details::ReadingDetails, String>) -> bool;
        fn document_is_back(&mut self, document: koru_core::DocumentId);
        fn show_file_image(&mut self, file: koru_core::DocumentId, name: String, image: std::sync::Arc<koru_ui::media_viewer::ViewerImage>) -> bool;
        fn take_wanted_images(&mut self) -> Vec<String>;
    }
    fn set_window_focused(&mut self, focused: bool) {
        match self {
            Self::Container(view) => view.set_window_focused(focused),
            Self::Chats(c) => c.set_window_focused(focused),
            Self::Bubble(c) => c.set_window_focused(focused),
            Self::Document(_) | Self::Task(_) => {}
        }
    }
    // The host holds this wrapper, not MainView. Forward the container's
    // prepared projection and action route; popout semantics remain unsupported.
    fn seat_accessibility(
        &mut self,
        window: koru_workspace_host::accessibility::WindowSlot,
        view: koru_workspace_host::accessibility::ViewSlot,
    ) {
        match self {
            Self::Container(container) => View::seat_accessibility(&mut **container, window, view),
            Self::Document(_) => {}
            Self::Chats(t) => t.seat_accessibility(window, view),
            Self::Bubble(t) => t.seat_accessibility(window, view),
            Self::Task(t) => t.seat_accessibility(window, view),
        }
    }

    fn semantics(
        &self,
        view: koru_workspace_host::accessibility::ViewSlot,
        scope: koru_workspace_host::accessibility::Scope,
    ) -> Vec<koru_workspace_host::accessibility::SemanticNode> {
        match self {
            Self::Container(container) => View::semantics(&**container, view, scope),
            Self::Document(_) => Vec::new(),
            Self::Chats(t) => t.semantics(view, scope),
            Self::Bubble(t) => t.semantics(view, scope),
            Self::Task(t) => t.semantics(view, scope),
        }
    }

    fn accessibility_retired(&self) -> Vec<koru_workspace_host::accessibility::Occurrence> {
        match self {
            Self::Container(container) => View::accessibility_retired(&**container),
            Self::Chats(c) => c.accessibility_retired(),
            Self::Bubble(c) => c.accessibility_retired(),
            Self::Document(_) | Self::Task(_) => Vec::new(),
        }
    }

    fn accessibility_focus(
        &self,
        view: koru_workspace_host::accessibility::ViewSlot,
    ) -> Option<koru_workspace_host::accessibility::Occurrence> {
        match self {
            Self::Container(container) => View::accessibility_focus(&**container, view),
            Self::Chats(c) => c.accessibility_focus(view),
            Self::Bubble(c) => c.accessibility_focus(view),
            Self::Document(_) | Self::Task(_) => None,
        }
    }

    fn window_command_bounds(&self) -> koru_workspace_host::accessibility::CaptionGeometry {
        match self {
            Self::Container(container) => View::window_command_bounds(&**container),
            Self::Document(_) => Default::default(),
            Self::Chats(t) => t.window_command_bounds(),
            Self::Bubble(t) => t.window_command_bounds(),
            Self::Task(t) => t.window_command_bounds(),
        }
    }

    fn semantics_revision(&self) -> u64 {
        match self {
            Self::Container(container) => View::semantics_revision(&**container),
            Self::Document(_) => 0,
            Self::Chats(t) => t.semantics_revision(),
            Self::Bubble(t) => t.semantics_revision(),
            Self::Task(t) => t.semantics_revision(),
        }
    }

    fn accessibility_action(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: koru_workspace_host::accessibility::Occurrence,
        action: accesskit::Action,
        data: Option<&accesskit::ActionData>,
    ) -> bool {
        match self {
            // The trait route also drains the ordinary post-gesture requests.
            Self::Container(container) => {
                View::accessibility_action(&mut **container, ws, target, action, data)
            }
            Self::Document(_) => false,
            Self::Chats(c) => c.accessibility_action(ws, target, action, data),
            Self::Bubble(c) => c.accessibility_action(ws, target, action, data),
            Self::Task(t) => {
                let handled = t.accessibility_action(ws, target, action, data);
                self.dispatched(ws, handled)
            }
        }
    }

    fn open_all_reminders(&mut self) -> bool {
        match self {
            Self::Container(c) => c.open_all_reminders(),
            // Reminder chrome belongs to the container caption, not a
            // document that was popped into its own window.
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn is_global_search(&self) -> bool {
        match self {
            Self::Container(view) => view.is_global_search(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn is_feedback_window(&self) -> bool {
        match self {
            Self::Container(view) => view.is_feedback_window(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    // ---- the support chat and its icon (ADR-276)

    fn is_support_window(&self) -> bool {
        match self {
            Self::Container(view) => view.is_support_window(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn is_auxiliary(&self) -> bool {
        match self {
            Self::Container(view) => view.is_auxiliary(),
            Self::Bubble(view) => view.is_auxiliary(),
            Self::Chats(view) => view.is_auxiliary(),
            Self::Document(_) | Self::Task(_) => false,
        }
    }

    fn floating_window(&self) -> Option<koru_workspace_host::FloatingWindow> {
        match self {
            Self::Container(view) => view.floating_window(),
            Self::Bubble(view) => view.floating_window(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) => None,
        }
    }

    fn fixed_width(&self) -> bool {
        match self {
            Self::Container(view) => view.fixed_width(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn preferred_window_size(&self) -> Option<((f32, f32), (f32, f32))> {
        match self {
            Self::Container(view) => view.preferred_window_size(),
            Self::Document(_) => None,
            Self::Chats(c) => c.preferred_window_size(),
            Self::Bubble(c) => c.preferred_window_size(),
            Self::Task(_) => Some(crate::task_pane::SIZE),
        }
    }

    fn attach_surface_host(&mut self, host: koru_workspace_host::native_surface::SurfaceHost) {
        if let Self::Chats(view) = self {
            view.attach_surface_host(host);
            return;
        }
        if let Self::Bubble(view) = self {
            view.attach_surface_host(host);
            return;
        }
        if let Self::Container(view) = self {
            view.attach_surface_host(host);
        }
    }

    fn native_surface(
        &mut self,
    ) -> Option<(
        koru_workspace_host::native_surface::SharedSurface,
        koru_workspace_host::native_surface::Placement,
    )> {
        match self {
            Self::Container(view) => view.native_surface(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => None,
        }
    }

    fn native_surface_failed(&mut self, error: koru_workspace_host::native_surface::SurfaceError) {
        if let Self::Container(view) = self {
            view.native_surface_failed(error);
        }
    }

    fn take_background_intent(
        &mut self,
    ) -> Option<koru_workspace_host::native_surface::BackgroundIntent> {
        match self {
            Self::Container(view) => view.take_background_intent(),
            Self::Bubble(view) => view.take_background_intent(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) => None,
        }
    }

    fn background_deadline(&self) -> Option<std::time::Instant> {
        match self {
            Self::Container(view) => view.background_deadline(),
            Self::Bubble(view) => view.background_deadline(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) => None,
        }
    }

    fn assignment_written(
        &mut self,
        workspace: koru_core::WorkspaceId,
        document: koru_core::DocumentId,
        thread: uuid::Uuid,
        result: Result<(), koru_store_core::Code>,
    ) {
        if let Self::Container(view) = self {
            view.assignment_written(workspace, document, thread, result);
        }
    }

    fn maintain_assignments(
        &mut self,
        workspace: &koru_workspace::Workspace,
        now: std::time::Instant,
        visible: bool,
        focused: bool,
    ) -> bool {
        match self {
            Self::Container(view) => view.maintain_assignments(workspace, now, visible, focused),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn background_maintain(&mut self, now: std::time::Instant, app_hidden: bool) -> bool {
        match self {
            Self::Container(view) => view.background_maintain(now, app_hidden),
            Self::Bubble(view) => view.background_maintain(now, app_hidden),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) => false,
        }
    }

    fn visible_after_restore(&self) -> bool {
        match self {
            Self::Container(view) => view.visible_after_restore(),
            Self::Bubble(view) => view.visible_after_restore(),
            Self::Chats(view) => view.visible_after_restore(),
            Self::Document(_) | Self::Task(_) => true,
        }
    }

    fn window_shown(&mut self) {
        match self {
            Self::Container(view) => view.window_shown(),
            Self::Chats(view) => view.window_shown(),
            Self::Bubble(view) => view.window_shown(),
            _ => {}
        }
    }

    fn show_support_reply(&mut self) -> bool {
        match self {
            Self::Container(view) => view.show_support_reply(),
            Self::Document(pane) => pane.show_support_reply(),
            Self::Chats(t) => t.show_support_reply(),
            Self::Bubble(t) => t.show_support_reply(),
            Self::Task(t) => t.page_mut().show_support_reply(),
        }
    }

    fn popup_chosen(&mut self, id: &str) -> bool {
        match self {
            Self::Container(view) => view.popup_chosen(id),
            Self::Bubble(view) => view.popup_chosen(id),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) => false,
        }
    }

    fn open_whats_new(&mut self, version: &str) -> bool {
        match self {
            Self::Container(view) => view.open_whats_new(version),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn open_feedback_tab(&mut self) -> bool {
        match self {
            Self::Container(view) => view.open_send_feedback_tab(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn close_feedback_tab(&mut self) -> bool {
        match self {
            Self::Container(view) => view.close_feedback_tab(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn open_search_target(
        &mut self,
        ws: &WorkspaceDoc,
        document: Option<NodeId>,
        node: Option<NodeId>,
        trash_root: Option<NodeId>,
        match_text: Option<&str>,
    ) -> bool {
        match self {
            Self::Container(view) => {
                view.open_search_target(ws, document, node, trash_root, match_text)
            }
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn open_tasks_target(
        &mut self,
        target: koru_workspace_host::TasksTarget,
        match_text: Option<&str>,
    ) -> bool {
        match self {
            Self::Container(view) => view.open_tasks_target(target, match_text),
            // A document popped into its own window hosts no Tasks tab.
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn open_file_search_target(&mut self, file: NodeId) -> bool {
        match self {
            Self::Container(view) => view.open_file_search_target(file),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn reseat(&mut self, ws: &WorkspaceDoc) {
        match self {
            Self::Container(c) => c.reseat(ws),
            Self::Document(d) => d.reseat(ws),
            Self::Chats(t) => t.reseat(ws),
            Self::Bubble(t) => t.reseat(ws),
            Self::Task(t) => t.reseat(ws),
        }
    }

    fn show_active_document(
        &mut self,
        ws: &koru_core::schema::WorkspaceDoc,
        active: Option<koru_core::DocumentId>,
    ) -> bool {
        match self {
            Self::Container(c) => c.show_active_document(ws, active),
            // A popped-out window is already showing its one document.
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn set_store_trouble(&mut self, trouble: Option<koru_workspace::StoreTrouble>) -> bool {
        match self {
            Self::Container(c) => c.set_store_trouble(trouble),
            // A popped-out document window has no caption of its own to say it
            // in. The container it came from is still saying it.
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn set_durability(&mut self, durability: &koru_workspace::durability::Durability) {
        match self {
            Self::Container(c) => c.set_durability(durability),
            // **Not forwarded, and that is a gap rather than a decision about
            // popped-out windows.** `koru-document` publishes no semantics of
            // its own yet, so a view there has nowhere to put this; forwarding
            // it would look like coverage and deliver nothing. Recorded in
            // `docs/features/accessibility/README.md`.
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => {}
        }
    }

    fn set_trashed(&mut self, trashed: Vec<koru_core::explore::ExploreEntry>) -> bool {
        match self {
            Self::Container(c) => c.set_trashed(trashed),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn set_trash_empties(&mut self, empties: bool) -> bool {
        match self {
            Self::Container(c) => c.set_trash_empties(empties),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn set_entries(
        &mut self,
        entries: Vec<koru_core::explore::ExploreEntry>,
        active: Option<koru_core::DocumentId>,
    ) -> bool {
        match self {
            Self::Container(c) => c.set_entries(entries, active),
            // A popped-out document window has no explore pane to fill.
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn complete_new_page_link(
        &mut self,
        ws: &mut WorkspaceDoc,
        profile: koru_core::ProfileId,
        workspace: koru_core::WorkspaceId,
        document: koru_core::DocumentId,
        title: String,
    ) -> bool {
        match self {
            Self::Container(c) => c.complete_new_page_link(ws, profile, workspace, document, title),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn complete_selection_move(
        &mut self,
        ws: &mut WorkspaceDoc,
        document: koru_core::DocumentId,
        node: Option<koru_core::NodeId>,
        title: String,
    ) -> bool {
        match self {
            Self::Container(c) => c.complete_selection_move(ws, document, node, title),
            // A popped-out document disables the move row; nothing to finish.
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn cancel_selection_move(&mut self) -> bool {
        match self {
            Self::Container(c) => c.cancel_selection_move(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn set_pane_context(
        &mut self,
        profiles: Vec<koru_core::ProfileSummary>,
        current_profile: koru_core::ProfileId,
        workspaces: Vec<koru_core::WorkspaceEntry>,
        current: Option<koru_core::WorkspaceId>,
    ) -> bool {
        match self {
            Self::Container(c) => {
                c.set_pane_context(profiles, current_profile, workspaces, current)
            }
            // A popped-out document window has no pane to put one in.
            Self::Document(_) => false,
            // This one says which workspace the task is kept in.
            Self::Chats(t) => t.set_pane_context(profiles, current_profile, workspaces, current),
            Self::Bubble(t) => t.set_pane_context(profiles, current_profile, workspaces, current),
            Self::Task(t) => t.set_pane_context(profiles, current_profile, workspaces, current),
        }
    }

    // Account and Profile lifecycle events arrive at this wrapper from the host.
    // Keep the entire round trip here: state, admission, results, and local ACKs.
    fn set_account_state(&mut self, state: koru_agent_wire::AccountState) -> bool {
        match self {
            Self::Container(c) => c.set_account_state(state),
            Self::Chats(c) => c.set_account_state(state),
            Self::Bubble(c) => c.set_account_state(state),
            Self::Document(_) | Self::Task(_) => false,
        }
    }

    fn account_result(
        &mut self,
        generation: u64,
        result: koru_agent_wire::AccountOperationResult,
    ) -> bool {
        match self {
            Self::Container(c) => c.account_result(generation, result),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn account_scoped_result(
        &mut self,
        owner_scope: u64,
        generation: u64,
        result: koru_agent_wire::AccountOperationResult,
    ) -> bool {
        match self {
            Self::Container(c) => c.account_scoped_result(owner_scope, generation, result),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn account_command_admitted(
        &mut self,
        admission: koru_workspace_host::account_ui::CommandAdmission,
    ) -> bool {
        match self {
            Self::Container(c) => c.account_command_admitted(admission),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn account_command_failed(
        &mut self,
        failure: koru_workspace_host::account_ui::CommandFailure,
    ) -> bool {
        match self {
            Self::Container(c) => c.account_command_failed(failure),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn set_profile_workspace_counts(
        &mut self,
        counts: std::collections::HashMap<koru_core::ProfileId, usize>,
    ) -> bool {
        match self {
            Self::Container(c) => c.set_profile_workspace_counts(counts),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn set_profile_workspaces(
        &mut self,
        workspaces: std::collections::HashMap<koru_core::ProfileId, Vec<koru_core::WorkspaceEntry>>,
    ) -> bool {
        match self {
            Self::Container(c) => c.set_profile_workspaces(workspaces),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn set_retained_profiles(&mut self, profiles: Vec<koru_core::ProfileSummary>) -> bool {
        match self {
            Self::Container(c) => c.set_retained_profiles(profiles),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn set_hidden_profile_count(&mut self, count: usize) -> bool {
        match self {
            Self::Container(c) => c.set_hidden_profile_count(count),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn local_profile_account_bound(&mut self, profile: koru_core::ProfileId) -> bool {
        match self {
            Self::Container(c) => c.local_profile_account_bound(profile),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn local_profile_account_bind_failed(
        &mut self,
        profile: koru_core::ProfileId,
        code: &str,
    ) -> bool {
        match self {
            Self::Container(c) => c.local_profile_account_bind_failed(profile, code),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn connected_profile_creation_failed(&mut self, message: &str) -> bool {
        match self {
            Self::Container(c) => c.connected_profile_creation_failed(message),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn connected_profile_creation_conflict(&mut self) -> bool {
        match self {
            Self::Container(c) => c.connected_profile_creation_conflict(),
            _ => false,
        }
    }

    fn show_profile_manager(&mut self, profile: koru_core::ProfileId) -> bool {
        match self {
            Self::Container(c) => c.show_profile_manager(profile),
            _ => false,
        }
    }

    fn create_profile_with_workspace(
        &mut self,
        request: koru_api_client::CreateProfileWithWorkspace,
        reply: std::sync::mpsc::Sender<
            koru_store_core::errors::Result<koru_api_client::CreatedProfile>,
        >,
    ) -> bool {
        match self {
            Self::Container(c) => c.create_profile_with_workspace(request, reply),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn ensure_live_workspace(
        &mut self,
        owner: koru_store_core::ProfileId,
        name: String,
        attempt: u64,
        reply: std::sync::mpsc::Sender<
            koru_store_core::errors::Result<koru_api_client::EnsuredWorkspace>,
        >,
    ) -> bool {
        match self {
            Self::Container(c) => c.ensure_live_workspace(owner, name, attempt, reply),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn workspace_retired(
        &self,
        profile: koru_core::ProfileId,
        workspace: koru_core::WorkspaceId,
    ) -> bool {
        match self {
            Self::Container(c) => c.workspace_retired(profile, workspace),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn profile_has_live_content(&self, profile: koru_core::ProfileId) -> bool {
        match self {
            Self::Container(c) => c.profile_has_live_content(profile),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn profile_removal(
        &self,
        profile: koru_core::ProfileId,
    ) -> Option<Option<koru_store_core::profile_removal::RemovalMark>> {
        match self {
            Self::Container(c) => c.profile_removal(profile),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => None,
        }
    }

    fn set_profile_wait(
        &mut self,
        waiting: Option<koru_workspace_host::profile_wait::ProfileWait>,
    ) -> bool {
        match self {
            Self::Container(c) => c.set_profile_wait(waiting),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn connected_profile_connection_paused(
        &mut self,
        owner_scope: u64,
        profile: koru_core::ProfileId,
        retry: koru_agent_wire::AccountCommand,
    ) -> bool {
        match self {
            Self::Container(c) => {
                c.connected_profile_connection_paused(owner_scope, profile, retry)
            }
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn connected_profile_ready(&mut self, owner_scope: u64, profile: koru_core::ProfileId) -> bool {
        match self {
            Self::Container(c) => c.connected_profile_ready(owner_scope, profile),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn local_profile_restored(&mut self, profile: koru_core::ProfileId) -> bool {
        match self {
            Self::Container(c) => c.local_profile_restored(profile),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn local_profile_restore_failed(&mut self, message: &str) -> bool {
        match self {
            Self::Container(c) => c.local_profile_restore_failed(message),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn local_profile_removed(&mut self, profile: koru_core::ProfileId) -> bool {
        match self {
            Self::Container(c) => c.local_profile_removed(profile),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn local_profile_remove_failed(&mut self, profile: koru_core::ProfileId, code: &str) -> bool {
        match self {
            Self::Container(c) => c.local_profile_remove_failed(profile, code),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn deleted_profile_continued_offline(&mut self, profile: koru_core::ProfileId) -> bool {
        match self {
            Self::Container(c) => c.deleted_profile_continued_offline(profile),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn deleted_profile_continue_offline_failed(&mut self, profile: koru_core::ProfileId) -> bool {
        match self {
            Self::Container(c) => c.deleted_profile_continue_offline_failed(profile),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn show_first_minutes(&mut self, owner: &str, profile: &str, workspace: &str) -> bool {
        match self {
            Self::Container(c) => c.show_first_minutes(owner, profile, workspace),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn set_reminder_startup(&mut self, facts: koru_window::ReminderStartupFacts) -> bool {
        match self {
            Self::Container(c) => c.set_reminder_startup(facts),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn reminder_startup_result(
        &mut self,
        result: koru_workspace_host::ReminderStartupResult,
    ) -> bool {
        match self {
            Self::Container(c) => c.reminder_startup_result(result),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    /// Native notification Snooze arrives at the shell's `ManagerView`, not
    /// directly at `MainView`. Falling through to `View`'s default `false`
    /// silently discarded the validated gesture after navigation succeeded.
    fn reminder_snooze(&mut self, intent: koru_workspace_host::ReminderSnoozeIntent) -> bool {
        match self {
            Self::Container(c) => c.reminder_snooze(intent),
            // A popped-out document has no reminder bell or All Reminders
            // surface in which to own the duration picker.
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    /// **Both of these have to be forwarded, and both were missed.**
    ///
    /// The shell pushes to a *pane*, and a pane's view is this enum — so a
    /// default `false` here is not "this window does not want it", it is the
    /// message being dropped on the floor one level above the thing that wanted
    /// it. The manager showed a dash in every column for exactly this reason,
    /// and the error dialog could not be raised at all.
    fn set_workspace_stats(&mut self, stats: Vec<koru_workspace_host::WorkspaceStat>) -> bool {
        match self {
            Self::Container(c) => c.set_workspace_stats(stats),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    /// Move to… listings, Ctrl+M, and transfer failure — same floor-drop trap
    /// as workspace stats: the shell talks to this enum, not to `MainView`.
    fn set_move_to_workspace_entries(
        &mut self,
        workspace: koru_core::WorkspaceId,
        entries: Vec<koru_core::explore::ExploreEntry>,
    ) -> bool {
        match self {
            Self::Container(c) => c.set_move_to_workspace_entries(workspace, entries),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn open_move_to(&mut self) -> bool {
        match self {
            Self::Container(c) => c.open_move_to(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn transfer_failed(&mut self) -> bool {
        match self {
            Self::Container(c) => c.transfer_failed(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn report_error(&mut self, error: koru_workspace_host::ErrorReport) -> bool {
        match self {
            Self::Container(c) => c.report_error(error),
            // A popped-out document window draws no modal of its own, so it
            // declines and the shell falls back to a native dialog rather than
            // to silence.
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn show_notice(&mut self, message: String) -> bool {
        match self {
            Self::Container(c) => c.show_notice(message),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn show_notice_reveal(&mut self, message: String, path: std::path::PathBuf) -> bool {
        match self {
            Self::Container(c) => c.show_notice_reveal(message, path),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn show_import_progress(
        &mut self,
        message: String,
        progress: koru_workspace_host::ImportNoticeProgress,
    ) -> bool {
        match self {
            Self::Container(c) => c.show_import_progress(message, progress),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn update_import_progress(
        &mut self,
        message: String,
        progress: koru_workspace_host::ImportNoticeProgress,
    ) -> bool {
        match self {
            Self::Container(c) => c.update_import_progress(message, progress),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn cancel_import_progress(&mut self, message: String) -> bool {
        match self {
            Self::Container(c) => c.cancel_import_progress(message),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn clear_import_progress(&mut self) -> bool {
        match self {
            Self::Container(c) => c.clear_import_progress(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn show_import_notice(
        &mut self,
        message: String,
        target: koru_workspace_host::ImportNoticeTarget,
    ) -> bool {
        match self {
            Self::Container(c) => c.show_import_notice(message, target),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn show_import_notice_reading(
        &mut self,
        message: String,
        target: koru_workspace_host::ImportNoticeTarget,
        reading: koru_workspace_host::reader_offer::ImportReading,
    ) -> bool {
        match self {
            Self::Container(c) => c.show_import_notice_reading(message, target, reading),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn reader_answered(&mut self, state: Option<&koru_store_wire::reader::ReaderState>) -> bool {
        match self {
            Self::Container(c) => c.reader_answered(state),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn show_import_preview(&mut self, preview: koru_workspace_host::ImportPreview) -> bool {
        match self {
            Self::Container(c) => c.show_import_preview(preview),
            // Import belongs to the workspace manager; a popped-out document
            // has no surface for this modal.
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn take_pane_request(&mut self) -> Option<koru_workspace_host::PaneRequest> {
        match self {
            Self::Container(c) => c.take_pane_request(),
            Self::Document(pane) => pane.take_pane_request(),
            Self::Chats(t) => t.take_pane_request(),
            Self::Bubble(t) => t.take_pane_request(),
            Self::Task(t) => t.page_mut().take_pane_request(),
        }
    }

    fn create_document_failed(&mut self) {
        if let Self::Container(c) = self {
            koru_workspace_host::View::create_document_failed(&mut **c);
        }
    }

    fn draft_document_content(
        &self,
        profile: koru_core::ProfileId,
        workspace: Option<koru_core::WorkspaceId>,
    ) -> Option<Result<koru_core::schema::Cutting, koru_core::StoreError>> {
        match self {
            Self::Container(c) => c.draft_document_content(profile, workspace),
            _ => None,
        }
    }

    fn created_document(&mut self, ws: &mut WorkspaceDoc, document: koru_core::DocumentId) -> bool {
        match self {
            Self::Container(c) => c.created_document(ws, document),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn prepare_document_creation_close(&mut self) -> bool {
        match self {
            Self::Container(c) => c.prepare_document_creation_close(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => true,
        }
    }

    fn key(
        &mut self,
        ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        let handled = match self {
            Self::Container(v) => v.key(ws, key, text, mods),
            Self::Document(v) => v.key(ws, key, text, mods),
            Self::Chats(t) => t.key(ws, key, text, mods),
            Self::Bubble(t) => t.key(ws, key, text, mods),
            Self::Task(t) => t.key(ws, key, text, mods),
        };
        self.dispatched(ws, handled)
    }

    fn mouse_down(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        let handled = match self {
            Self::Container(v) => v.mouse_down(ws, x, y, ctrl),
            Self::Document(v) => v.mouse_down(ws, x, y, ctrl),
            Self::Chats(t) => t.mouse_down(ws, x, y, ctrl),
            Self::Bubble(t) => t.mouse_down(ws, x, y, ctrl),
            Self::Task(t) => t.mouse_down(ws, x, y, ctrl),
        };
        self.dispatched(ws, handled)
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        match self {
            Self::Container(v) => v.mouse_move(x, y),
            Self::Document(v) => v.mouse_move(x, y),
            Self::Chats(t) => t.mouse_move(x, y),
            Self::Bubble(t) => t.mouse_move(x, y),
            Self::Task(t) => t.mouse_move(x, y),
        }
    }

    fn mouse_up(&mut self, ws: &mut WorkspaceDoc) -> bool {
        let handled = match self {
            Self::Container(v) => v.mouse_up(ws),
            Self::Document(v) => v.mouse_up(ws),
            Self::Chats(t) => t.mouse_up(ws),
            Self::Bubble(t) => t.mouse_up(ws),
            Self::Task(t) => t.mouse_up(ws),
        };
        self.dispatched(ws, handled)
    }

    fn context_menu(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32) -> bool {
        let handled = match self {
            Self::Container(v) => v.context_menu(ws, x, y),
            Self::Document(v) => v.context_menu(ws, x, y),
            Self::Chats(t) => t.context_menu(ws, x, y),
            Self::Bubble(t) => t.context_menu(ws, x, y),
            Self::Task(t) => t.context_menu(ws, x, y),
        };
        self.dispatched(ws, handled)
    }

    fn mouse_double_click(&mut self, ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        let handled = match self {
            Self::Container(v) => v.mouse_double_click(ws, x, y),
            Self::Document(v) => v.mouse_double_click(ws, x, y),
            Self::Chats(t) => t.mouse_double_click(ws, x, y),
            Self::Bubble(t) => t.mouse_double_click(ws, x, y),
            Self::Task(t) => t.mouse_double_click(ws, x, y),
        };
        self.dispatched(ws, handled)
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        match self {
            Self::Container(v) => v.scroll_by(delta),
            Self::Document(v) => v.scroll_by(delta),
            Self::Chats(t) => t.scroll_by(delta),
            Self::Bubble(t) => t.scroll_by(delta),
            Self::Task(t) => t.scroll_by(delta),
        }
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        match self {
            Self::Container(v) => v.set_viewport(w, h),
            Self::Document(v) => v.set_viewport(w, h),
            Self::Chats(t) => t.set_viewport(w, h),
            Self::Bubble(t) => t.set_viewport(w, h),
            Self::Task(t) => t.set_viewport(w, h),
        }
    }

    fn set_mods(&mut self, mods: ModifiersState) {
        match self {
            Self::Container(v) => v.set_mods(mods),
            Self::Document(v) => v.set_mods(mods),
            Self::Chats(t) => t.set_mods(mods),
            Self::Bubble(t) => t.set_mods(mods),
            Self::Task(t) => t.set_mods(mods),
        }
    }

    fn set_maximized(&mut self, maximized: bool) {
        match self {
            Self::Container(v) => v.set_maximized(maximized),
            Self::Document(v) => v.set_maximized(maximized),
            Self::Chats(t) => t.set_maximized(maximized),
            Self::Bubble(t) => t.set_maximized(maximized),
            Self::Task(t) => t.set_maximized(maximized),
        }
    }

    fn set_pinned(&mut self, pinned: bool) {
        match self {
            Self::Container(v) => v.set_pinned(pinned),
            Self::Document(v) => v.set_pinned(pinned),
            Self::Chats(t) => t.set_pinned(pinned),
            Self::Bubble(t) => t.set_pinned(pinned),
            Self::Task(t) => t.page_mut().set_pinned(pinned),
        }
    }

    fn cursor_icon(&self) -> CursorIcon {
        match self {
            Self::Container(v) => v.cursor_icon(),
            Self::Document(v) => v.cursor_icon(),
            Self::Chats(t) => t.cursor_icon(),
            Self::Bubble(t) => t.cursor_icon(),
            Self::Task(t) => t.cursor_icon(),
        }
    }

    fn adopt(&mut self, ws: &WorkspaceDoc) {
        match self {
            Self::Container(v) => v.adopt(ws),
            Self::Document(v) => v.adopt(ws),
            Self::Chats(t) => t.adopt(ws),
            Self::Bubble(t) => t.adopt(ws),
            Self::Task(t) => t.adopt(ws),
        }
    }

    fn invalidate(&mut self) {
        match self {
            Self::Container(v) => v.invalidate(),
            Self::Document(v) => v.invalidate(),
            Self::Chats(t) => t.invalidate(),
            Self::Bubble(t) => t.invalidate(),
            Self::Task(t) => t.invalidate(),
        }
    }

    fn draw(
        &mut self,
        scene: &mut Scene,
        workspace: &Workspace,
        images: &ImageCache,
        root: Affine,
        caret_on: bool,
        pointer: (f32, f32),
    ) {
        match self {
            Self::Container(v) => v.draw(scene, workspace, images, root, caret_on, pointer),
            Self::Document(v) => v.draw(scene, workspace, images, root, caret_on, pointer),
            Self::Chats(t) => t.draw(scene, workspace, images, root, caret_on, pointer),
            Self::Bubble(t) => t.draw(scene, workspace, images, root, caret_on, pointer),
            Self::Task(t) => t.draw(scene, workspace, images, root, caret_on, pointer),
        }
    }

    fn document_root(&self) -> Option<NodeId> {
        match self {
            Self::Container(v) => v.document_root(),
            Self::Document(v) => v.document_root(),
            Self::Chats(t) => t.document_root(),
            Self::Bubble(t) => t.document_root(),
            Self::Task(t) => t.document_root(),
        }
    }

    fn active_tab_title(&self) -> Option<String> {
        match self {
            Self::Container(v) => v.active_tab_title(),
            Self::Document(v) => v.active_tab_title(),
            Self::Chats(t) => t.active_tab_title(),
            Self::Bubble(t) => t.active_tab_title(),
            Self::Task(t) => t.page().active_tab_title(),
        }
    }

    fn tab_presence(&self, document: koru_core::DocumentId) -> koru_workspace_host::TabPresence {
        match self {
            Self::Container(v) => v.tab_presence(document),
            Self::Document(v) => v.tab_presence(document),
            Self::Chats(t) => t.tab_presence(document),
            Self::Bubble(t) => t.tab_presence(document),
            Self::Task(t) => t.page().tab_presence(document),
        }
    }

    fn unpin_document(&mut self, document: koru_core::DocumentId) -> bool {
        match self {
            Self::Container(v) => v.unpin_document(document),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn quiesce_purged_document(
        &mut self,
        document: koru_core::DocumentId,
        root: Option<NodeId>,
    ) -> bool {
        match self {
            Self::Container(v) => v.quiesce_purged_document(document, root),
            Self::Document(v) => v.quiesce(document, root),
            Self::Chats(_) | Self::Bubble(_) => false,
            Self::Task(t) => t.page_mut().quiesce(document, root),
        }
    }

    fn set_pending_document_deletions(&mut self, count: usize) -> bool {
        match self {
            Self::Container(v) => v.set_pending_document_deletions(count),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn take_review_document_deletions(&mut self) -> bool {
        match self {
            Self::Container(v) => v.take_review_document_deletions(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn pinned_search_rows(
        &self,
    ) -> Vec<(String, koru_core::DocumentId, koru_core::WorkspaceId, bool)> {
        match self {
            Self::Container(v) => v.pinned_search_rows(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => Vec::new(),
        }
    }

    fn take_wants_open(&mut self) -> Option<NodeId> {
        match self {
            Self::Container(v) => v.take_wants_open(),
            Self::Document(v) => v.take_wants_open(),
            Self::Chats(t) => t.take_wants_open(),
            Self::Bubble(t) => t.take_wants_open(),
            Self::Task(t) => t.page_mut().take_wants_open(),
        }
    }

    fn take_wants_stay_focused(&mut self) -> bool {
        match self {
            Self::Container(v) => v.take_wants_stay_focused(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn open_background_tab(
        &mut self,
        ws: &WorkspaceDoc,
        document: koru_core::DocumentId,
        home: Option<koru_core::WorkspaceId>,
    ) -> bool {
        match self {
            Self::Container(v) => v.open_background_tab(ws, document, home),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn take_wants_popout(&mut self) -> Option<NodeId> {
        match self {
            Self::Container(v) => v.take_wants_popout(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => None,
        }
    }

    fn pane_drag_document(&self) -> Option<NodeId> {
        match self {
            Self::Container(v) => v.pane_drag_document(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => None,
        }
    }

    fn foreign_tab_hover(&mut self, ws: &WorkspaceDoc, doc: NodeId, x: f32, y: f32) -> bool {
        match self {
            Self::Container(v) => v.foreign_tab_hover(ws, doc, x, y),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn foreign_tab_leave(&mut self) {
        match self {
            Self::Container(v) => {
                v.foreign_tab_leave();
            }
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => {}
        }
    }

    fn foreign_tab_drop(&mut self, ws: &WorkspaceDoc, doc: NodeId, x: f32, y: f32) -> bool {
        match self {
            Self::Container(v) => v.foreign_tab_drop(ws, doc, x, y),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn complete_foreign_drop(&mut self) {
        match self {
            Self::Container(v) => v.complete_foreign_drop(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => {}
        }
    }

    fn set_foreign_targeted(&mut self, targeted: bool) -> bool {
        match self {
            Self::Container(v) => v.set_foreign_targeted(targeted),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn take_wants_session_popout(&mut self) -> Option<koru_session_protocol::SessionId> {
        match self {
            Self::Container(v) => v.take_wants_session_popout(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => None,
        }
    }

    fn open_on(&mut self, opens_on: Box<dyn std::any::Any>) -> bool {
        match (self, opens_on.downcast()) {
            (Self::Container(v), Ok(seat)) => {
                let seat: Option<crate::mainview::launcher::Seat> = *seat;
                seat.map(|seat| v.take_seat(seat)).is_some()
            }
            _ => false,
        }
    }

    fn take_wants_new_window(&mut self) -> Option<Box<dyn std::any::Any>> {
        match self {
            Self::Container(v) => v.take_wants_new_window(),
            Self::Chats(v) => v.take_wants_new_window(),
            Self::Document(_) | Self::Task(_) | Self::Bubble(_) => None,
        }
    }

    fn shows_session(&self, session: koru_session_protocol::SessionId) -> bool {
        match self {
            Self::Container(v) => v.shows_session(session),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn open_new_session_chooser(&mut self) -> bool {
        match self {
            Self::Container(v) => v.open_new_session_chooser(),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn open_session_tab(&mut self, session: koru_session_protocol::SessionId) -> bool {
        match self {
            Self::Container(v) => v.open_session_tab(session),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn open_chat_tab(&mut self, chat: &str, block: Option<&str>) -> bool {
        match self {
            Self::Container(v) => v.open_chat_tab(chat, block),
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn take_wants_restore_tab(&mut self) -> Option<NodeId> {
        match self {
            Self::Container(v) => v.take_wants_restore_tab(),
            Self::Document(v) => v.take_wants_restore_tab(),
            Self::Chats(t) => t.take_wants_restore_tab(),
            Self::Bubble(t) => t.take_wants_restore_tab(),
            Self::Task(t) => t.page_mut().take_wants_restore_tab(),
        }
    }

    fn restore_tab(&mut self, ws: &WorkspaceDoc, doc: NodeId) {
        if let Self::Container(v) = self {
            v.restore_tab(ws, doc);
        }
    }

    fn take_window_request(&mut self) -> Option<WindowRequest> {
        match self {
            Self::Container(v) => v.take_window_request(),
            Self::Document(v) => v.take_window_request(),
            Self::Chats(t) => t.take_window_request(),
            Self::Bubble(t) => t.take_window_request(),
            Self::Task(t) => t.take_window_request(),
        }
    }

    fn request_close(&mut self) -> bool {
        match self {
            Self::Container(v) => v.request_close(),
            Self::Document(v) => v.request_close(),
            Self::Chats(t) => t.request_close(),
            Self::Bubble(t) => t.request_close(),
            Self::Task(t) => t.page_mut().request_close(),
        }
    }

    fn is_container(&self) -> bool {
        match self {
            Self::Container(_) => true,
            Self::Document(_) | Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn request_runtime_transition(
        &mut self,
        target: koru_workspace_host::RuntimeTransition,
    ) -> bool {
        match self {
            Self::Container(view) => view.request_runtime_transition(target),
            Self::Document(view) => view.request_runtime_transition(target),
            Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => false,
        }
    }

    fn cancel_runtime_transition(&mut self) {
        match self {
            Self::Container(view) => view.cancel_runtime_transition(),
            Self::Document(view) => view.cancel_runtime_transition(),
            Self::Task(_) | Self::Chats(_) | Self::Bubble(_) => {}
        }
    }

    fn take_wants_sharing_toggle(&mut self) -> bool {
        match self {
            Self::Container(v) => v.take_wants_sharing_toggle(),
            Self::Document(v) => v.take_wants_sharing_toggle(),
            Self::Chats(t) => t.take_wants_sharing_toggle(),
            Self::Bubble(t) => t.take_wants_sharing_toggle(),
            Self::Task(t) => t.page_mut().take_wants_sharing_toggle(),
        }
    }

    fn take_wants_image(&mut self) -> Option<NodeId> {
        match self {
            Self::Container(v) => v.take_wants_image(),
            Self::Document(v) => v.take_wants_image(),
            Self::Chats(t) => t.take_wants_image(),
            Self::Bubble(t) => t.take_wants_image(),
            Self::Task(t) => t.page_mut().take_wants_image(),
        }
    }

    fn take_wants_attachment(&mut self) -> Option<NodeId> {
        match self {
            Self::Container(v) => v.take_wants_attachment(),
            Self::Document(v) => v.take_wants_attachment(),
            Self::Chats(t) => t.take_wants_attachment(),
            Self::Bubble(t) => t.take_wants_attachment(),
            Self::Task(t) => t.page_mut().take_wants_attachment(),
        }
    }

    fn take_wants_dictation(&mut self) -> bool {
        match self {
            Self::Container(v) => v.take_wants_dictation(),
            Self::Document(v) => v.take_wants_dictation(),
            Self::Chats(t) => t.take_wants_dictation(),
            Self::Bubble(t) => t.take_wants_dictation(),
            Self::Task(t) => t.page_mut().take_wants_dictation(),
        }
    }

    // **Six voice methods used to stop here.** `ManagerView` forwards the
    // `View` trait by hand, so a method added to `MainView` and not listed
    // again in this file silently falls through to the trait default and is
    // never called - the hazard AGENTS.md records as having bitten four
    // times. It bit a fifth: every one of these defaulted, so dictation never
    // reached a surface and `show_voice_consent` answered `false` for a view
    // that has a perfectly good consent step. The visible symptom was a toast
    // saying another question was already on screen when none was.
    fn show_voice_consent(
        &mut self,
        offer: koru_workspace_host::voice_install::VoiceOffer,
    ) -> bool {
        match self {
            Self::Container(v) => v.show_voice_consent(offer),
            Self::Document(v) => v.show_voice_consent(offer),
            Self::Chats(t) => t.show_voice_consent(offer),
            Self::Bubble(t) => t.show_voice_consent(offer),
            Self::Task(t) => t.page_mut().show_voice_consent(offer),
        }
    }

    fn dictate(&mut self, ws: &mut WorkspaceDoc, action: &koru_dictation::DictationAction) -> bool {
        match self {
            Self::Container(v) => v.dictate(ws, action),
            Self::Document(v) => v.dictate(ws, action),
            Self::Chats(t) => t.dictate(ws, action),
            Self::Bubble(t) => t.dictate(ws, action),
            Self::Task(t) => t.page_mut().dictate(ws, action),
        }
    }

    fn dictation_status(&mut self, status: Option<koru_dictation::Status>) -> bool {
        match self {
            Self::Container(v) => v.dictation_status(status),
            Self::Document(v) => v.dictation_status(status),
            Self::Chats(t) => t.dictation_status(status),
            Self::Bubble(t) => t.dictation_status(status),
            Self::Task(t) => t.page_mut().dictation_status(status),
        }
    }

    fn dictation_hit(&self, x: f32, y: f32) -> bool {
        match self {
            Self::Container(v) => v.dictation_hit(x, y),
            Self::Document(v) => v.dictation_hit(x, y),
            Self::Chats(t) => t.dictation_hit(x, y),
            Self::Bubble(t) => t.dictation_hit(x, y),
            Self::Task(t) => t.page().dictation_hit(x, y),
        }
    }

    fn dictation_cancel_hit(&self, x: f32, y: f32) -> bool {
        match self {
            Self::Container(v) => v.dictation_cancel_hit(x, y),
            Self::Document(v) => v.dictation_cancel_hit(x, y),
            Self::Chats(t) => t.dictation_cancel_hit(x, y),
            Self::Bubble(t) => t.dictation_cancel_hit(x, y),
            Self::Task(t) => t.page().dictation_cancel_hit(x, y),
        }
    }

    fn dictation_send_hit(&self, x: f32, y: f32) -> bool {
        match self {
            Self::Container(v) => v.dictation_send_hit(x, y),
            Self::Document(v) => v.dictation_send_hit(x, y),
            Self::Chats(t) => t.dictation_send_hit(x, y),
            Self::Bubble(t) => t.dictation_send_hit(x, y),
            Self::Task(t) => t.page().dictation_send_hit(x, y),
        }
    }

    fn arm_dictation_send(&mut self) {
        match self {
            Self::Container(v) => v.arm_dictation_send(),
            Self::Document(v) => v.arm_dictation_send(),
            Self::Chats(t) => t.arm_dictation_send(),
            Self::Bubble(t) => t.arm_dictation_send(),
            Self::Task(t) => t.page_mut().arm_dictation_send(),
        }
    }

    fn dictation_switch_high_accuracy_hit(&self, x: f32, y: f32) -> bool {
        match self {
            Self::Container(v) => v.dictation_switch_high_accuracy_hit(x, y),
            Self::Document(v) => v.dictation_switch_high_accuracy_hit(x, y),
            Self::Chats(t) => t.dictation_switch_high_accuracy_hit(x, y),
            Self::Bubble(t) => t.dictation_switch_high_accuracy_hit(x, y),
            Self::Task(t) => t.page().dictation_switch_high_accuracy_hit(x, y),
        }
    }

    fn arm_chat_voice_download(&mut self) {
        match self {
            Self::Container(v) => v.arm_chat_voice_download(),
            Self::Document(v) => v.arm_chat_voice_download(),
            Self::Chats(t) => t.arm_chat_voice_download(),
            Self::Bubble(t) => t.arm_chat_voice_download(),
            Self::Task(t) => t.page_mut().arm_chat_voice_download(),
        }
    }

    fn dictation_records(&self) -> bool {
        match self {
            Self::Container(v) => v.dictation_records(),
            Self::Document(v) => v.dictation_records(),
            Self::Chats(t) => t.dictation_records(),
            Self::Bubble(t) => t.dictation_records(),
            Self::Task(t) => t.page().dictation_records(),
        }
    }

    fn dictation_refused(&mut self, refusal: koru_dictation::Refusal) -> bool {
        match self {
            Self::Container(v) => v.dictation_refused(refusal),
            Self::Document(v) => v.dictation_refused(refusal),
            Self::Chats(t) => t.dictation_refused(refusal),
            Self::Bubble(t) => t.dictation_refused(refusal),
            Self::Task(t) => t.page_mut().dictation_refused(refusal),
        }
    }

    fn voice_models_changed(&mut self) -> bool {
        match self {
            Self::Container(v) => v.voice_models_changed(),
            Self::Document(v) => v.voice_models_changed(),
            Self::Chats(t) => t.voice_models_changed(),
            Self::Bubble(t) => t.voice_models_changed(),
            Self::Task(t) => t.page_mut().voice_models_changed(),
        }
    }

    fn voice_meter_wanted(&self) -> bool {
        match self {
            Self::Container(v) => v.voice_meter_wanted(),
            Self::Document(v) => v.voice_meter_wanted(),
            Self::Chats(t) => t.voice_meter_wanted(),
            Self::Bubble(t) => t.voice_meter_wanted(),
            Self::Task(t) => t.page().voice_meter_wanted(),
        }
    }

    fn voice_meter_level(&mut self, level: u8) -> bool {
        match self {
            Self::Container(v) => v.voice_meter_level(level),
            Self::Document(v) => v.voice_meter_level(level),
            Self::Chats(t) => t.voice_meter_level(level),
            Self::Bubble(t) => t.voice_meter_level(level),
            Self::Task(t) => t.page_mut().voice_meter_level(level),
        }
    }

    // The download surface, and the same trap: with these defaulted the
    // consent step could be answered and then nothing would report progress,
    // because the trait falls back to a plain notice or to nothing at all.
    fn show_voice_download(&mut self, message: String, fraction: Option<f32>) -> bool {
        match self {
            Self::Container(v) => v.show_voice_download(message, fraction),
            Self::Document(v) => v.show_voice_download(message, fraction),
            Self::Chats(t) => t.show_voice_download(message, fraction),
            Self::Bubble(t) => t.show_voice_download(message, fraction),
            Self::Task(t) => t.page_mut().show_voice_download(message, fraction),
        }
    }

    fn update_voice_download(&mut self, message: String, fraction: Option<f32>) -> bool {
        match self {
            Self::Container(v) => v.update_voice_download(message, fraction),
            Self::Document(v) => v.update_voice_download(message, fraction),
            Self::Chats(t) => t.update_voice_download(message, fraction),
            Self::Bubble(t) => t.update_voice_download(message, fraction),
            Self::Task(t) => t.page_mut().update_voice_download(message, fraction),
        }
    }

    fn cancel_voice_download(&mut self, message: String) -> bool {
        match self {
            Self::Container(v) => v.cancel_voice_download(message),
            Self::Document(v) => v.cancel_voice_download(message),
            Self::Chats(t) => t.cancel_voice_download(message),
            Self::Bubble(t) => t.cancel_voice_download(message),
            Self::Task(t) => t.page_mut().cancel_voice_download(message),
        }
    }

    fn clear_voice_download(&mut self) -> bool {
        match self {
            Self::Container(v) => v.clear_voice_download(),
            Self::Document(v) => v.clear_voice_download(),
            Self::Chats(t) => t.clear_voice_download(),
            Self::Bubble(t) => t.clear_voice_download(),
            Self::Task(t) => t.page_mut().clear_voice_download(),
        }
    }

    fn insert_attachment(
        &mut self,
        ws: &mut WorkspaceDoc,
        node: NodeId,
        files: &[(koru_core::DocumentId, String)],
    ) {
        match self {
            Self::Container(v) => v.insert_attachment(ws, node, files),
            Self::Document(v) => v.insert_attachment(ws, node, files),
            Self::Chats(t) => t.insert_attachment(ws, node, files),
            Self::Bubble(t) => t.insert_attachment(ws, node, files),
            Self::Task(t) => t.page_mut().insert_attachment(ws, node, files),
        }
    }

    fn attachment_cancelled(&mut self, ws: &mut WorkspaceDoc, node: NodeId) {
        match self {
            Self::Container(v) => v.attachment_cancelled(ws, node),
            Self::Document(v) => v.attachment_cancelled(ws, node),
            Self::Chats(t) => t.attachment_cancelled(ws, node),
            Self::Bubble(t) => t.attachment_cancelled(ws, node),
            Self::Task(t) => t.page_mut().attachment_cancelled(ws, node),
        }
    }

    fn take_wants_file_action(
        &mut self,
    ) -> Option<(koru_core::DocumentId, koru_workspace_host::FileAction)> {
        match self {
            Self::Container(v) => v.take_wants_file_action(),
            Self::Document(v) => v.take_wants_file_action(),
            Self::Chats(t) => t.take_wants_file_action(),
            Self::Bubble(t) => t.take_wants_file_action(),
            Self::Task(t) => t.page_mut().take_wants_file_action(),
        }
    }

    fn take_wants_save_diagram_as(
        &mut self,
        ws: &WorkspaceDoc,
    ) -> Option<koru_workspace_host::SaveDiagram> {
        match self {
            Self::Container(v) => v.take_wants_save_diagram_as(ws),
            Self::Document(v) => v.take_wants_save_diagram_as(ws),
            Self::Chats(t) => t.take_wants_save_diagram_as(ws),
            Self::Bubble(t) => t.take_wants_save_diagram_as(ws),
            Self::Task(t) => t.page_mut().take_wants_save_diagram_as(ws),
        }
    }

    fn take_wants_copy_diagram(&mut self) -> Option<koru_workspace_host::CopyDiagram> {
        match self {
            Self::Container(v) => v.take_wants_copy_diagram(),
            Self::Document(v) => v.take_wants_copy_diagram(),
            Self::Chats(t) => t.take_wants_copy_diagram(),
            Self::Bubble(t) => t.take_wants_copy_diagram(),
            Self::Task(t) => t.page_mut().take_wants_copy_diagram(),
        }
    }

    fn take_wants_workspace_word(&mut self) -> Option<(String, String)> {
        match self {
            Self::Container(v) => v.take_wants_workspace_word(),
            Self::Document(v) => v.take_wants_workspace_word(),
            Self::Chats(t) => t.take_wants_workspace_word(),
            Self::Bubble(t) => t.take_wants_workspace_word(),
            Self::Task(t) => t.page_mut().take_wants_workspace_word(),
        }
    }

    fn take_wants_create_tag(&mut self) -> Option<(Vec<NodeId>, String)> {
        match self {
            Self::Container(v) => v.take_wants_create_tag(),
            Self::Document(v) => v.take_wants_create_tag(),
            Self::Chats(t) => t.take_wants_create_tag(),
            Self::Bubble(t) => t.take_wants_create_tag(),
            Self::Task(t) => t.page_mut().take_wants_create_tag(),
        }
    }

    fn take_wants_join_new_list(&mut self) -> Option<(Vec<NodeId>, String, Option<String>)> {
        match self {
            Self::Container(v) => v.take_wants_join_new_list(),
            Self::Document(v) => v.take_wants_join_new_list(),
            Self::Chats(t) => t.take_wants_join_new_list(),
            Self::Bubble(t) => t.take_wants_join_new_list(),
            Self::Task(t) => t.page_mut().take_wants_join_new_list(),
        }
    }

    fn take_wants_create_list(&mut self) -> Option<koru_workspace_host::tasks::ListCreate> {
        match self {
            Self::Container(v) => v.take_wants_create_list(),
            Self::Document(v) => v.take_wants_create_list(),
            Self::Chats(t) => t.take_wants_create_list(),
            Self::Bubble(t) => t.take_wants_create_list(),
            Self::Task(t) => t.page_mut().take_wants_create_list(),
        }
    }

    fn take_wants_list_edits(&mut self) -> Vec<koru_workspace_host::tasks::ListEdit> {
        match self {
            Self::Container(v) => v.take_wants_list_edits(),
            Self::Document(v) => v.take_wants_list_edits(),
            Self::Chats(t) => t.take_wants_list_edits(),
            Self::Bubble(t) => t.take_wants_list_edits(),
            Self::Task(t) => t.page_mut().take_wants_list_edits(),
        }
    }

    forward_to_the_window! {
        fn take_wants_page_documents(&mut self) -> Vec<koru_core::ids::PageKey>;
        fn set_page_state(&mut self, state: &koru_workspace::pages::PageState) -> bool;
        fn take_wants_page_retry(&mut self) -> Vec<koru_core::ids::PageKey>;
        fn take_wants_page_of(&mut self) -> Vec<koru_core::DocumentId>;
        fn set_page_of(&mut self, document: koru_core::DocumentId, page: Option<koru_core::ids::PageKey>) -> bool;
        fn take_wants_page_decisions(&mut self) -> Vec<(koru_core::ids::PageKey, koru_workspace::pages::PageDecision)>;
        fn take_wants_page_attachments(&mut self) -> Vec<koru_core::ids::PageKey>;
    }

    /// **Every task the Tasks page asked for, on its way to the one hand that
    /// can write it.**
    ///
    /// This arm did not exist, and its absence is the whole of acceptance
    /// findings 1, 3 and 4. `View::take_wants_task_commands` has a default that
    /// answers `Vec::new()` — right for the twenty views that never queue one
    /// — and this enum is what the shell holds, so the sweep asked the wrapper,
    /// the wrapper answered "nothing", and every tick, every removal and every
    /// capture sat in `MainView::task_commands` for ever. No error, no toast,
    /// nothing in the log: the queue was never read, so nothing ever failed.
    ///
    /// The three drains above it were forwarded, which is why making a list
    /// worked and ticking a task did not.
    fn take_wants_task_commands(&mut self) -> Vec<koru_workspace_host::tasks::TaskCommand> {
        match self {
            Self::Container(v) => v.take_wants_task_commands(),
            Self::Document(v) => v.take_wants_task_commands(),
            Self::Chats(t) => t.take_wants_task_commands(),
            Self::Bubble(t) => t.take_wants_task_commands(),
            Self::Task(t) => t.page_mut().take_wants_task_commands(),
        }
    }

    /// **Forwarded, and written the same turn the arm was added.** The last
    /// drain to reach this enum was `take_wants_task_commands`, whose missing
    /// arm was acceptance findings 1, 3 and 4: a default that answers `None` is
    /// right for twenty views and silent for the one that meant it. A
    /// popped-out document raises this too, and its answer is drained by the
    /// container it came from.
    fn take_wants_task_view(&mut self) -> Option<NodeId> {
        match self {
            Self::Container(v) => v.take_wants_task_view(),
            Self::Document(v) => v.take_wants_task_view(),
            Self::Chats(t) => t.take_wants_task_view(),
            Self::Bubble(t) => t.take_wants_task_view(),
            Self::Task(t) => t.page_mut().take_wants_task_view(),
        }
    }

    fn take_wants_task_list(&mut self) -> Option<koru_core::ids::ListId> {
        match self {
            Self::Container(v) => v.take_wants_task_list(),
            Self::Document(v) => v.take_wants_task_list(),
            Self::Chats(t) => t.take_wants_task_list(),
            Self::Bubble(t) => t.take_wants_task_list(),
            Self::Task(t) => t.page_mut().take_wants_task_list(),
        }
    }

    /// And the way back, for the same reason it exists at all: a refused
    /// `Create` has taken somebody's typing with it, and the view can only put
    /// the words back if it is told. Forwarded here or the capture row stays
    /// empty after a failure nobody was shown.
    fn task_command_failed(
        &mut self,
        command: &koru_workspace_host::tasks::TaskCommand,
        error: &str,
    ) -> bool {
        match self {
            Self::Container(v) => v.task_command_failed(command, error),
            Self::Document(v) => v.task_command_failed(command, error),
            Self::Chats(t) => t.task_command_failed(command, error),
            Self::Bubble(t) => t.task_command_failed(command, error),
            Self::Task(t) => t.page_mut().task_command_failed(command, error),
        }
    }

    /// The receipt, forwarded for the reason the refusal is: a default that
    /// answers nothing is right for every view but the one that holds the
    /// Tasks surfaces, and that one is behind this enum.
    fn task_command_landed(&mut self, landed: &koru_workspace_host::tasks::Landed) -> bool {
        match self {
            Self::Container(v) => v.task_command_landed(landed),
            Self::Document(v) => v.task_command_landed(landed),
            Self::Chats(t) => t.task_command_landed(landed),
            Self::Bubble(t) => t.task_command_landed(landed),
            Self::Task(t) => t.page_mut().task_command_landed(landed),
        }
    }

    fn set_tag_table(&mut self, tags: &[koru_core::system::TagEntry]) -> bool {
        match self {
            Self::Container(v) => v.set_tag_table(tags),
            Self::Document(v) => v.set_tag_table(tags),
            Self::Chats(t) => t.set_tag_table(tags),
            Self::Bubble(t) => t.set_tag_table(tags),
            Self::Task(t) => t.page_mut().set_tag_table(tags),
        }
    }

    fn set_list_table(&mut self, lists: &[koru_core::system::ListNode]) -> bool {
        match self {
            Self::Container(v) => v.set_list_table(lists),
            Self::Document(v) => v.set_list_table(lists),
            Self::Chats(t) => t.set_list_table(lists),
            Self::Bubble(t) => t.set_list_table(lists),
            Self::Task(t) => t.page_mut().set_list_table(lists),
        }
    }

    fn set_workspace(&mut self, workspace: Option<koru_core::WorkspaceId>) -> bool {
        match self {
            Self::Container(v) => v.set_workspace(workspace),
            Self::Document(v) => v.set_workspace(workspace),
            Self::Chats(t) => t.set_workspace(workspace),
            Self::Bubble(t) => t.set_workspace(workspace),
            Self::Task(t) => t.set_workspace(workspace),
        }
    }

    fn take_wants_copy_image(&mut self) -> Option<String> {
        match self {
            Self::Container(v) => v.take_wants_copy_image(),
            Self::Document(v) => v.take_wants_copy_image(),
            Self::Chats(t) => t.take_wants_copy_image(),
            Self::Bubble(t) => t.take_wants_copy_image(),
            Self::Task(t) => t.page_mut().take_wants_copy_image(),
        }
    }

    fn take_wants_open_image(
        &mut self,
        ws: &WorkspaceDoc,
    ) -> Option<koru_workspace_host::OpenDocumentImage> {
        match self {
            Self::Container(v) => v.take_wants_open_image(ws),
            Self::Document(v) => v.take_wants_open_image(ws),
            Self::Chats(t) => t.take_wants_open_image(ws),
            Self::Bubble(t) => t.take_wants_open_image(ws),
            Self::Task(t) => t.page_mut().take_wants_open_image(ws),
        }
    }

    fn show_document_image(
        &mut self,
        node: NodeId,
        title: String,
        image: std::sync::Arc<koru_ui::media_viewer::ViewerImage>,
    ) -> bool {
        match self {
            Self::Container(v) => v.show_document_image(node, title, image),
            Self::Document(v) => v.show_document_image(node, title, image),
            Self::Chats(t) => t.show_document_image(node, title, image),
            Self::Bubble(t) => t.show_document_image(node, title, image),
            Self::Task(t) => t.page_mut().show_document_image(node, title, image),
        }
    }

    fn take_wants_save_image_as(&mut self) -> Option<koru_workspace_host::SaveDocumentImage> {
        match self {
            Self::Container(v) => v.take_wants_save_image_as(),
            Self::Document(v) => v.take_wants_save_image_as(),
            Self::Chats(t) => t.take_wants_save_image_as(),
            Self::Bubble(t) => t.take_wants_save_image_as(),
            Self::Task(t) => t.page_mut().take_wants_save_image_as(),
        }
    }

    fn take_wants_save_reading(&mut self) -> Option<String> {
        match self {
            Self::Container(v) => v.take_wants_save_reading(),
            Self::Document(v) => v.take_wants_save_reading(),
            Self::Chats(t) => t.take_wants_save_reading(),
            Self::Bubble(t) => t.take_wants_save_reading(),
            Self::Task(t) => t.page_mut().take_wants_save_reading(),
        }
    }

    fn take_wants_reading_offers(&mut self) -> Option<String> {
        match self {
            Self::Container(v) => v.take_wants_reading_offers(),
            Self::Document(v) => v.take_wants_reading_offers(),
            Self::Chats(t) => t.take_wants_reading_offers(),
            Self::Bubble(t) => t.take_wants_reading_offers(),
            Self::Task(t) => t.page_mut().take_wants_reading_offers(),
        }
    }

    fn take_wants_read_again(&mut self) -> Option<String> {
        match self {
            Self::Container(v) => v.take_wants_read_again(),
            Self::Document(v) => v.take_wants_read_again(),
            Self::Chats(t) => t.take_wants_read_again(),
            Self::Bubble(t) => t.take_wants_read_again(),
            Self::Task(t) => t.page_mut().take_wants_read_again(),
        }
    }

    fn set_reading_offers(
        &mut self,
        target: &koru_workspace_host::reading_file::ReadingTarget,
        offers: Option<koru_workspace_host::reading_requests::ReadingOffers>,
    ) -> bool {
        match self {
            Self::Container(v) => v.set_reading_offers(target, offers),
            Self::Document(v) => v.set_reading_offers(target, offers),
            Self::Chats(t) => t.set_reading_offers(target, offers),
            Self::Bubble(t) => t.set_reading_offers(target, offers),
            Self::Task(t) => t.page_mut().set_reading_offers(target, offers),
        }
    }

    fn take_wants_picture_texts(&mut self) -> Vec<String> {
        match self {
            Self::Container(v) => v.take_wants_picture_texts(),
            Self::Document(v) => v.take_wants_picture_texts(),
            Self::Chats(t) => t.take_wants_picture_texts(),
            Self::Bubble(t) => t.take_wants_picture_texts(),
            Self::Task(t) => t.page_mut().take_wants_picture_texts(),
        }
    }

    fn set_picture_text(&mut self, hash: &str, text: Option<&str>) -> bool {
        match self {
            Self::Container(v) => v.set_picture_text(hash, text),
            Self::Document(v) => v.set_picture_text(hash, text),
            Self::Chats(t) => t.set_picture_text(hash, text),
            Self::Bubble(t) => t.set_picture_text(hash, text),
            Self::Task(t) => t.page_mut().set_picture_text(hash, text),
        }
    }

    fn take_wants_copy_html(&mut self) -> Option<(String, String)> {
        match self {
            Self::Container(v) => v.take_wants_copy_html(),
            Self::Document(v) => v.take_wants_copy_html(),
            Self::Chats(t) => t.take_wants_copy_html(),
            Self::Bubble(t) => t.take_wants_copy_html(),
            Self::Task(t) => t.page_mut().take_wants_copy_html(),
        }
    }

    fn apply_pending_image_cut(&mut self, ws: &mut WorkspaceDoc) -> bool {
        match self {
            Self::Container(v) => v.apply_pending_image_cut(ws),
            Self::Document(v) => v.apply_pending_image_cut(ws),
            Self::Chats(t) => t.apply_pending_image_cut(ws),
            Self::Bubble(t) => t.apply_pending_image_cut(ws),
            Self::Task(t) => t.page_mut().apply_pending_image_cut(ws),
        }
    }

    fn insert_image(
        &mut self,
        ws: &mut WorkspaceDoc,
        node: NodeId,
        hash: &str,
        mime: &str,
        width: Option<u32>,
        height: Option<u32>,
    ) {
        match self {
            Self::Container(v) => v.insert_image(ws, node, hash, mime, width, height),
            Self::Document(v) => v.insert_image(ws, node, hash, mime, width, height),
            Self::Chats(c) => c.insert_image(ws, node, hash, mime, width, height),
            Self::Bubble(c) => c.insert_image(ws, node, hash, mime, width, height),
            Self::Task(t) => t
                .page_mut()
                .insert_image(ws, node, hash, mime, width, height),
        }
    }

    fn append_image(
        &mut self,
        ws: &mut WorkspaceDoc,
        hash: &str,
        mime: &str,
        width: Option<u32>,
        height: Option<u32>,
    ) {
        match self {
            Self::Container(v) => v.append_image(ws, hash, mime, width, height),
            Self::Document(v) => v.append_image(ws, hash, mime, width, height),
            Self::Chats(t) => t.append_image(ws, hash, mime, width, height),
            Self::Bubble(t) => t.append_image(ws, hash, mime, width, height),
            Self::Task(t) => t.page_mut().append_image(ws, hash, mime, width, height),
        }
    }

    fn take_wants_paste_image(&mut self) -> Option<koru_workspace_host::PasteTarget> {
        match self {
            Self::Container(v) => v.take_wants_paste_image(),
            Self::Document(v) => v.take_wants_paste_image(),
            Self::Chats(t) => t.take_wants_paste_image(),
            Self::Bubble(t) => t.take_wants_paste_image(),
            Self::Task(t) => t.page_mut().take_wants_paste_image(),
        }
    }

    fn take_wants_paste_rich(&mut self) -> Option<(koru_workspace_host::PasteTarget, String)> {
        match self {
            Self::Container(v) => v.take_wants_paste_rich(),
            Self::Document(v) => v.take_wants_paste_rich(),
            Self::Chats(t) => t.take_wants_paste_rich(),
            Self::Bubble(t) => t.take_wants_paste_rich(),
            Self::Task(t) => t.page_mut().take_wants_paste_rich(),
        }
    }

    fn paste_images(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: Option<koru_workspace_host::PasteTarget>,
        images: &[koru_workspace_host::PastedImage],
    ) {
        match self {
            Self::Container(v) => v.paste_images(ws, target, images),
            Self::Document(v) => v.paste_images(ws, target, images),
            Self::Chats(t) => t.paste_images(ws, target, images),
            Self::Bubble(t) => t.paste_images(ws, target, images),
            Self::Task(t) => t.page_mut().paste_images(ws, target, images),
        }
    }

    fn paste_text(&mut self, ws: &mut WorkspaceDoc, text: &str) {
        match self {
            Self::Container(v) => v.paste_text(ws, text),
            Self::Document(v) => v.paste_text(ws, text),
            Self::Chats(t) => t.paste_text(ws, text),
            Self::Bubble(t) => t.paste_text(ws, text),
            Self::Task(t) => t.page_mut().paste_text(ws, text),
        }
    }

    fn begin_image_import(
        &mut self,
        ws: &WorkspaceDoc,
        ticket: koru_workspace_host::ImageTicket,
        place: &koru_workspace_host::ImagePlace,
    ) {
        match self {
            Self::Container(v) => v.begin_image_import(ws, ticket, place),
            Self::Document(v) => v.begin_image_import(ws, ticket, place),
            Self::Chats(t) => t.begin_image_import(ws, ticket, place),
            Self::Bubble(t) => t.begin_image_import(ws, ticket, place),
            Self::Task(t) => t.page_mut().begin_image_import(ws, ticket, place),
        }
    }

    fn size_image_import(
        &mut self,
        ticket: koru_workspace_host::ImageTicket,
        sizes: &[(u32, u32)],
    ) {
        match self {
            Self::Container(v) => v.size_image_import(ticket, sizes),
            Self::Document(v) => v.size_image_import(ticket, sizes),
            Self::Chats(t) => t.size_image_import(ticket, sizes),
            Self::Bubble(t) => t.size_image_import(ticket, sizes),
            Self::Task(t) => t.page_mut().size_image_import(ticket, sizes),
        }
    }

    fn finish_image_import(
        &mut self,
        ws: &mut WorkspaceDoc,
        ticket: koru_workspace_host::ImageTicket,
        place: koru_workspace_host::ImagePlace,
        images: &[koru_workspace_host::PastedImage],
    ) {
        match self {
            Self::Container(v) => v.finish_image_import(ws, ticket, place, images),
            Self::Document(v) => v.finish_image_import(ws, ticket, place, images),
            Self::Chats(t) => t.finish_image_import(ws, ticket, place, images),
            Self::Bubble(t) => t.finish_image_import(ws, ticket, place, images),
            Self::Task(t) => t.page_mut().finish_image_import(ws, ticket, place, images),
        }
    }

    fn end_image_import(&mut self, ticket: koru_workspace_host::ImageTicket) -> bool {
        match self {
            Self::Container(v) => v.end_image_import(ticket),
            Self::Document(v) => v.end_image_import(ticket),
            Self::Chats(t) => t.end_image_import(ticket),
            Self::Bubble(t) => t.end_image_import(ticket),
            Self::Task(t) => t.page_mut().end_image_import(ticket),
        }
    }

    fn image_mip_side(&self) -> Option<koru_workspace_host::ImageMipSide> {
        match self {
            Self::Container(v) => v.image_mip_side(),
            Self::Document(v) => v.image_mip_side(),
            Self::Chats(t) => t.image_mip_side(),
            Self::Bubble(t) => t.image_mip_side(),
            Self::Task(t) => t.page().image_mip_side(),
        }
    }

    fn paste_rich(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: Option<koru_workspace_host::PasteTarget>,
        blocks: &[koru_workspace_host::RichBlock],
    ) {
        match self {
            Self::Container(v) => v.paste_rich(ws, target, blocks),
            Self::Document(v) => v.paste_rich(ws, target, blocks),
            Self::Chats(t) => t.paste_rich(ws, target, blocks),
            Self::Bubble(t) => t.paste_rich(ws, target, blocks),
            Self::Task(t) => t.page_mut().paste_rich(ws, target, blocks),
        }
    }

    fn animating(&self) -> bool {
        match self {
            Self::Container(v) => v.animating(),
            Self::Document(v) => v.animating(),
            Self::Chats(t) => t.animating(),
            Self::Bubble(t) => t.animating(),
            Self::Task(t) => t.page().animating(),
        }
    }

    fn maintenance_deadline(&self) -> Option<std::time::Instant> {
        match self {
            Self::Container(v) => v.maintenance_deadline(),
            Self::Document(v) => v.maintenance_deadline(),
            Self::Chats(t) => t.maintenance_deadline(),
            Self::Bubble(t) => t.maintenance_deadline(),
            Self::Task(t) => t.page().maintenance_deadline(),
        }
    }

    fn maintenance_clock(&self) -> Option<(std::time::Instant, &'static str)> {
        match self {
            Self::Container(v) => v.maintenance_clock(),
            Self::Document(v) => v.maintenance_clock(),
            Self::Chats(t) => t.maintenance_clock(),
            Self::Bubble(t) => t.maintenance_clock(),
            Self::Task(t) => t.page().maintenance_clock(),
        }
    }

    fn maintain(&mut self, ws: &mut WorkspaceDoc, now: std::time::Instant) -> bool {
        match self {
            Self::Container(v) => v.maintain(ws, now),
            Self::Document(v) => v.maintain(ws, now),
            Self::Chats(t) => t.maintain(ws, now),
            Self::Bubble(t) => t.maintain(ws, now),
            Self::Task(t) => t.page_mut().maintain(ws, now),
        }
    }

    fn last_maintain_was_ambient_only(&self) -> bool {
        match self {
            Self::Container(v) => v.last_maintain_was_ambient_only(),
            Self::Document(v) => v.last_maintain_was_ambient_only(),
            Self::Chats(t) => t.last_maintain_was_ambient_only(),
            Self::Bubble(t) => t.last_maintain_was_ambient_only(),
            Self::Task(t) => t.page().last_maintain_was_ambient_only(),
        }
    }

    fn ambient_dirty_patches(
        &mut self,
        scale_zoom: f64,
        viewport_w: u32,
        viewport_h: u32,
    ) -> Option<Vec<koru_workspace_host::AmbientPatch>> {
        match self {
            Self::Container(v) => v.ambient_dirty_patches(scale_zoom, viewport_w, viewport_h),
            Self::Document(v) => v.ambient_dirty_patches(scale_zoom, viewport_w, viewport_h),
            Self::Chats(c) => c.ambient_dirty_patches(scale_zoom, viewport_w, viewport_h),
            Self::Bubble(c) => c.ambient_dirty_patches(scale_zoom, viewport_w, viewport_h),
            Self::Task(t) => t
                .page_mut()
                .ambient_dirty_patches(scale_zoom, viewport_w, viewport_h),
        }
    }

    fn cycle_tab(&mut self, delta: i32) -> bool {
        match self {
            Self::Container(v) => v.cycle_tab(delta),
            Self::Document(v) => v.cycle_tab(delta),
            Self::Chats(t) => t.cycle_tab(delta),
            Self::Bubble(t) => t.cycle_tab(delta),
            Self::Task(t) => t.page_mut().cycle_tab(delta),
        }
    }

    /// **Forgetting this arm is how Alt+Arrow and the mouse's thumb buttons did
    /// nothing at all**: the shell calls every `View` method on *this* enum, so
    /// a method it does not forward silently falls back to the trait's no-op.
    /// Every arm above exists for the same reason.
    fn navigate_history(&mut self, ws: &WorkspaceDoc, delta: i32) -> bool {
        match self {
            Self::Container(v) => v.navigate_history(ws, delta),
            Self::Chats(v) => v.navigate_history(ws, delta),
            // A popped-out document is one document in one window; there is
            // nowhere it has been.
            Self::Document(_) | Self::Task(_) | Self::Bubble(_) => false,
        }
    }

    fn restore(&mut self, ws: &Workspace, settings: &Settings) {
        match self {
            Self::Container(v) => v.restore(ws, settings),
            Self::Document(v) => v.restore(ws, settings),
            Self::Chats(t) => t.restore(ws, settings),
            Self::Bubble(t) => t.restore(ws, settings),
            Self::Task(t) => t.page_mut().restore(ws, settings),
        }
    }

    fn capture(&self, settings: &mut Settings) {
        match self {
            Self::Container(v) => v.capture(settings),
            Self::Document(v) => v.capture(settings),
            Self::Chats(t) => t.capture(settings),
            Self::Bubble(t) => t.capture(settings),
            Self::Task(t) => t.page().capture(settings),
        }
    }

    fn take_popout_close_setting(&mut self) -> Option<PopoutClose> {
        match self {
            Self::Container(v) => v.take_popout_close_setting(),
            Self::Document(v) => v.take_popout_close_setting(),
            Self::Chats(t) => t.take_popout_close_setting(),
            Self::Bubble(t) => t.take_popout_close_setting(),
            Self::Task(t) => t.page_mut().take_popout_close_setting(),
        }
    }

    fn set_popout_close(&mut self, choice: PopoutClose) {
        match self {
            Self::Container(v) => v.set_popout_close(choice),
            Self::Document(v) => v.set_popout_close(choice),
            Self::Chats(_) | Self::Bubble(_) => {}
            Self::Task(_) => {}
        }
    }

    // ---- what only a container answers, forwarded once each
    //
    // Thirteen of these were hand-written on dev in the same window this
    // branch macro'd them: the account family below is dev's, arm by arm,
    // and duplicating it here is a compile error rather than a silent
    // disagreement. What is left is what only this branch forwards.
    //
    // See `forward_to_the_window!`. These reached the trait's default until
    // ADR-367 — the account panel, the profile list's own answers, the first
    // minutes of a new profile, the crumb a finished run leaves behind, and
    // the folder a delegated run is given. SESSIONRECORD added the path a
    // recording is saved to, the same trap one window over.
    forward_to_the_window! {
        fn adopt_preferences(&mut self, settings: &Settings);
        // DocumentPane intentionally inherits no child-host or task-receipt
        // state; forwarding preserves its defaults without dropping the
        // container's live requests and correlated receipts.
        fn accept_child_document(&mut self, request: koru_workspace_host::ChildDocumentRequest, doc: &WorkspaceDoc) -> bool;
        fn child_document_loaded(&mut self, request: koru_workspace_host::ChildDocumentRequest, doc: &WorkspaceDoc) -> bool;
        fn child_document_failed(&mut self, request: koru_workspace_host::ChildDocumentRequest);
        fn task_command_rejected(&mut self, command: &koru_workspace_host::tasks::TaskCommand, error: &str) -> bool;
        fn task_command_observed(&mut self, landed: &koru_workspace_host::tasks::Landed) -> bool;
        fn adopt_startup_preferences(&mut self, settings: &Settings);
        fn delegate_folder_chosen(
            &mut self,
            chosen: koru_workspace_host::DelegateFolder,
        ) -> bool;
        fn on_workspace_switched(&mut self, ws: &Workspace, settings: &Settings);
        fn recording_path_chosen(&mut self, chosen: std::path::PathBuf) -> bool;
        fn ai_chat_folder_chosen(&mut self, chosen: std::path::PathBuf) -> bool;
        fn project_folder_chosen(&mut self, chosen: std::path::PathBuf) -> bool;
        fn ai_computer_path_chosen(&mut self, chosen: std::path::PathBuf) -> bool;
        fn directory_path_requested(&mut self, path: std::path::PathBuf) -> bool;
        fn open_directory_target(&mut self, workspace: koru_core::WorkspaceId, target: koru_api_client::directory_roots::DirectoryTarget, kind: koru_api_client::directory_roots::DirectoryEntryKind, match_text: Option<String>) -> bool;
        fn prepare_directory_removal(&mut self, operation: u64, root: koru_api_client::directory_roots::DirectoryRootId);
        fn prepare_directory_rename(&mut self, operation:u64, source:&koru_api_client::directory_roots::DirectoryTarget, subtree:bool, capture:bool) -> bool;
        fn directory_mutation_finished(&mut self, operation:u64, request:&koru_workspace_host::directory_roots::rename::MutationRequest, result:&Result<koru_workspace_host::directory_roots::rename::MutationResult,koru_workspace_host::directory_roots::rename::MutationFailure>);
        fn finish_directory_removal(&mut self, operation: u64, root: koru_api_client::directory_roots::DirectoryRootId, snapshot: Option<koru_api_client::directory_roots::DirectoryRootsSnapshot>);
        fn directory_roots_changed(&mut self, snapshot: &koru_api_client::directory_roots::DirectoryRootsSnapshot);
        fn directory_root_chosen(&mut self, path: std::path::PathBuf) -> bool;
        fn directory_copy_chosen(&mut self, tab:u64, request:u64, path:Option<std::path::PathBuf>) -> bool;
        fn directory_workspace_created(&mut self, intent:u64, workspace: Result<koru_core::WorkspaceId, String>, path: std::path::PathBuf) -> bool;
        fn directory_navigation_finished(&mut self, origin:uuid::Uuid, intent:u64, path:std::path::PathBuf, result:Result<(),String>) -> bool;
        fn directory_navigation_cancelled(&mut self, origin:uuid::Uuid, intent:u64) -> bool;
        fn ai_workspace_file_imported(
            &mut self,
            op: uuid::Uuid,
            result: Result<koru_core::DocumentId, String>,
        ) -> bool;
        fn recording_event(&mut self, event: koru_workspace_host::RecordingEvent) -> bool;
        fn take_recording_telemetry(&mut self) -> Option<koru_recording::SessionTelemetry>;
        fn set_file_fetching(&mut self, file: koru_core::DocumentId, fetching: bool);
        fn set_remote_files(&mut self, remote: Vec<koru_core::DocumentId>) -> bool;
        fn show_notice_open_another_profile(&mut self, message: String) -> bool;
        fn take_wants_run_pills(&mut self) -> Vec<koru_workspace_host::runpill::RunPill>;
        fn take_wants_assignment_pills(&mut self) -> Vec<koru_workspace_host::runpill::AssignmentPill>;
        fn take_wants_chat_origin_pills(&mut self) -> Vec<koru_workspace_host::runpill::ChatOriginPill>;
        fn take_wants_schedule_pills(&mut self) -> Vec<koru_workspace_host::schedulepill::SchedulePill>;
        // A canvas tab claims the zoom gestures from the display zoom (CANVAS
        // P1.4); a popped-out page has none of its own, and declines by default.
        fn zoom_wheel(&mut self, delta: MouseScrollDelta, x: f32, y: f32) -> bool;
        fn zoom_key(&mut self, intent: koru_workspace_host::ZoomIntent) -> bool;
        // A canvas writes a held arrow key's nudge when the key comes up; a
        // popped-out page ends nothing on a release, and declines by default.
        fn key_up(&mut self, ws: &mut WorkspaceDoc, key: &Key) -> bool;
    }
}

// ============================================================== the close dialog

/// What a close-choice button does.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum CloseChoice {
    /// Close the window and restore the document as a tab in the container.
    Restore,
    /// Close the window and leave the document closed everywhere.
    Close,
}

/// Which interactive part of the dialog a point is over.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum CloseHit {
    Restore,
    Close,
    Remember,
}

/// The modal that asks what closing a popped-out document window should do.
///
/// Geometry only — like the tab menu, it knows nothing about documents. The
/// pane decides what a choice means; this just lays out, hit-tests and draws.
struct CloseDialog {
    hover: Option<CloseHit>,
    remember: bool,
}

impl CloseDialog {
    fn new() -> Self {
        Self {
            hover: None,
            remember: false,
        }
    }
}

// Metrics, kept in step with the other floating overlays.
const DLG_W: f32 = 320.0;
const DLG_PAD: f32 = 18.0;
const DLG_RADIUS: f32 = 8.0;
const DLG_BTN_H: f32 = 32.0;
const DLG_BTN_GAP: f32 = 10.0;
const DLG_CHECK: f32 = 14.0;

impl CloseDialog {
    /// The panel's height, summed from its rows so it cannot drift from drawing.
    fn height() -> f32 {
        // title + subtitle + buttons + remember row, each with its own band.
        DLG_PAD * 2.0 + theme::PILL_FONT_SIZE + 6.0 + 13.0 + 10.0 + DLG_BTN_H + 12.0 + DLG_CHECK
    }

    /// Where the panel sits, centred in the viewport.
    fn panel(&self, viewport: (f32, f32)) -> Rect {
        let h = Self::height();
        let x = (viewport.0 - DLG_W).max(8.0) * 0.5;
        let y = (viewport.1 - h).max(8.0) * 0.5;
        Rect::new(x, y, DLG_W, h)
    }

    fn buttons(&self, viewport: (f32, f32)) -> (Rect, Rect) {
        let p = self.panel(viewport);
        let y = p.y + DLG_PAD + theme::PILL_FONT_SIZE + 6.0 + 13.0 + 10.0;
        let w = (p.w - DLG_PAD * 2.0 - DLG_BTN_GAP) * 0.5;
        let left = Rect::new(p.x + DLG_PAD, y, w, DLG_BTN_H);
        let right = Rect::new(left.x + w + DLG_BTN_GAP, y, w, DLG_BTN_H);
        (left, right)
    }

    fn remember_rect(&self, viewport: (f32, f32)) -> Rect {
        let p = self.panel(viewport);
        let y = self.buttons(viewport).0.y + DLG_BTN_H + 12.0;
        Rect::new(p.x + DLG_PAD, y, DLG_CHECK, DLG_CHECK)
    }

    /// Which part sits under `(x, y)`, or `None` outside the panel.
    fn hit_at(&self, viewport: (f32, f32), x: f32, y: f32) -> Option<CloseHit> {
        let p = self.panel(viewport);
        if !p.contains(x, y) {
            return None;
        }
        let (restore, close) = self.buttons(viewport);
        if restore.contains(x, y) {
            return Some(CloseHit::Restore);
        }
        if close.contains(x, y) {
            return Some(CloseHit::Close);
        }
        // The checkbox hit includes its label, the whole width to the panel edge.
        let r = self.remember_rect(viewport);
        if y >= r.y && y <= r.y + r.h {
            return Some(CloseHit::Remember);
        }
        None
    }

    fn draw(&self, scene: &mut Scene, root: Affine, engine: &mut TextEngine, viewport: (f32, f32)) {
        let p = self.panel(viewport);
        let pal = theme::p();

        // A scrim over the whole window, so the editor behind reads as inert.
        scene::fill(
            scene,
            root,
            pal.scrim,
            &scene::rect(0.0, 0.0, viewport.0, viewport.1),
        );

        // Shadow, body, border — the recipe every floating surface shares.
        scene::floating_panel(
            scene,
            root,
            p.x,
            p.y,
            p.w,
            p.h,
            &scene::Panel::popover(DLG_RADIUS),
        );

        let title = engine.simple_layout("Close this window?", theme::role::row());
        scene::draw_layout_first_line(
            scene,
            root,
            &title,
            p.x + DLG_PAD,
            p.y + DLG_PAD,
            Some(pal.text),
        );

        let sub = engine.simple_layout(
            "Restore the document as a tab, or close it.",
            theme::role::row(),
        );
        scene::draw_layout_first_line(
            scene,
            root,
            &sub,
            p.x + DLG_PAD,
            p.y + DLG_PAD + theme::PILL_FONT_SIZE + 6.0,
            Some(pal.text_dim),
        );

        let (restore, close) = self.buttons(viewport);
        self.draw_button(
            scene,
            root,
            engine,
            restore,
            "Restore tab",
            self.hover == Some(CloseHit::Restore),
            true,
        );
        self.draw_button(
            scene,
            root,
            engine,
            close,
            "Close",
            self.hover == Some(CloseHit::Close),
            false,
        );

        // The "remember" checkbox and its label.
        let r = self.remember_rect(viewport);
        let box_colour = if self.remember {
            pal.accent
        } else {
            pal.panel_border
        };
        scene::stroke(
            scene,
            root,
            box_colour,
            theme::BORDER_W,
            &scene::rrect(r.x, r.y, r.w, r.h, 3.0),
        );
        if self.remember {
            let tick = engine.icon_layout(icons::CHECK, theme::CAPTION_ICON);
            scene::draw_layout(
                scene,
                root,
                &tick,
                r.x + (r.w - tick.width()) * 0.5,
                r.y + (r.h - tick.height()) * 0.5,
                Some(pal.accent),
            );
        }
        let label = engine.simple_layout("Remember my choice", theme::role::row());
        scene::draw_layout_first_line(
            scene,
            root,
            &label,
            r.x + r.w + 8.0,
            r.y + (r.h - label.height()) * 0.5,
            Some(if self.hover == Some(CloseHit::Remember) {
                pal.text
            } else {
                pal.text_dim
            }),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_button(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        r: Rect,
        label: &str,
        hot: bool,
        primary: bool,
    ) {
        let pal = theme::p();
        let (fill_colour, text_colour) = if primary {
            (pal.accent, pal.on_accent)
        } else if hot {
            (pal.hover_tint, pal.text)
        } else {
            (pal.row_hint, pal.text)
        };
        scene::fill(
            scene,
            root,
            fill_colour,
            &scene::rrect(r.x, r.y, r.w, r.h, 6.0),
        );
        let layout = engine.simple_layout(label, theme::role::row());
        let line_h = layout
            .lines()
            .next()
            .map_or(0.0, |l| l.metrics().line_height);
        scene::draw_layout_first_line(
            scene,
            root,
            &layout,
            r.x + (r.w - layout.width()) * 0.5,
            r.y + (r.h - line_h) * 0.5,
            Some(text_colour),
        );
    }
}

#[cfg(test)]
mod tests;
