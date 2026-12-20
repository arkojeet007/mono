// SPDX-License-Identifier: MPL-2.0

//! **One task in a window of its own**: its title and checkbox, its list, due
//! date and priority, and its notes.
//!
//! The task is a page like any other, so the middle of the window *is* that
//! page — the document view a popped-out page uses, with the same editing,
//! pickers, undo and live changes. This module owns what stands around it: the
//! header with *Dock in Koru* and the window's buttons, the checkbox beside
//! the title, and the line at the bottom that says where the task is kept.

use accesskit::{Action, Role};
use koru_core::schema::WorkspaceDoc;
use koru_core::{DocumentId, NodeId, WorkspaceEntry, WorkspaceId};
use koru_draw::geometry::Rect;
use koru_draw::theme::{self, IconSize, Ink, Space, roles};
use koru_draw::{ImageCache, el, icons};
use koru_editor::Editing;
use koru_editor::chips::ChipSpec;
use koru_i18n::{Key, fill, t};
use koru_ui::caption;
use koru_window::WindowRequest;
use koru_workspace::Workspace;
use koru_workspace_host::accessibility::{
    CaptionGeometry, ControlPart, Occurrence, Revision, SemanticNode, ViewSlot, WindowSlot,
};
use koru_workspace_host::{Docked, ImeTarget, View};
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key as WinitKey, ModifiersState};
use winit::window::CursorIcon;

use crate::dock_button::{DockButton, DockLeaf};
use crate::mainview::accessibility::{Shell, element_node, instance_of, surface_of};
use crate::manager_view::DocumentPane;

/// The window's own size, and the smallest it may be made.
pub(crate) const SIZE: ((f32, f32), (f32, f32)) = ((520.0, 380.0), (380.0, 240.0));

const SURFACE: &str = "task-window";
const TITLE: el::Key = el::Key::surface(SURFACE, "title");
const DOCK: el::Key = el::Key::surface(SURFACE, "dock");
const KEPT_IN: el::Key = el::Key::surface(SURFACE, "kept-in");
const DONE: ControlPart = ControlPart::new("done");
const NOTES: ControlPart = ControlPart::new("notes");
const CHIP: &str = "task-window-chip";

/// The header is as tall as every other window's caption.
const HEADER_H: theme::Metric = theme::Metric::new("CAPTION_H", theme::CAPTION_H);
const BUTTONS_W: theme::Metric = theme::Metric::new("caption buttons", theme::CAPTION_BTN * 3.0);
/// What macOS draws over the header's left end.
const LIGHTS_W: theme::Metric =
    theme::Metric::new("traffic lights", koru_window::traffic_lights::LANE_W);

/// The checkbox beside the title: what is drawn, and what can be pressed.
const BOX: f32 = 18.0;
const BOX_TARGET: f32 = 28.0;
/// Between that and the title.
const CHECK_GAP: f32 = 3.0;

/// What the window says about the task, read from its document.
#[derive(Clone, Default, PartialEq)]
struct Face {
    title: String,
    is_task: bool,
    done: bool,
    list: Option<String>,
}

/// One chip under the title, where it was last drawn.
struct Chip {
    spec: ChipSpec,
    label: String,
    at: Rect,
}

pub struct TaskPane {
    page: DocumentPane,
    node: NodeId,
    face: Face,
    workspaces: Vec<WorkspaceEntry>,
    workspace: Option<WorkspaceId>,
    offline: bool,
    maximized: bool,
    viewport: (f32, f32),
    pointer: (f32, f32),
    tree: el::El,
    frame: el::Frame,
    cache: el::TextCache,
    /// Where the page stands between the header and the bottom line.
    body: Rect,
    chips: Vec<Chip>,
    dock: DockButton,
    outgoing: Option<WindowRequest>,
    window: WindowSlot,
}

impl TaskPane {
    fn page_for(ws: &WorkspaceDoc, node: NodeId) -> DocumentPane {
        let mut page = DocumentPane::for_task(ws, node);
        page.doc_mut()
            .set_body_placeholder(t(crate::format::lang(), Key::TaskWindowNotes).to_owned());
        page
    }

    pub fn open(ws: &WorkspaceDoc, node: NodeId) -> Self {
        let mut page = Self::page_for(ws, node);
        let mut cache = el::TextCache::default();
        let tree = el::col("Task window");
        let frame = tree.layout(
            &mut page.doc_mut().editor.view.engine,
            &mut cache,
            Rect::new(0.0, 0.0, 0.0, 0.0),
            el::FrameCx::root(),
        );
        let mut pane = Self {
            page,
            node,
            face: Face::default(),
            workspaces: Vec::new(),
            workspace: ws.id(),
            offline: false,
            maximized: false,
            viewport: SIZE.0,
            pointer: (-1.0, -1.0),
            tree,
            frame,
            cache,
            body: Rect::new(0.0, 0.0, 0.0, 0.0),
            chips: Vec::new(),
            dock: DockButton::default(),
            outgoing: None,
            window: WindowSlot::from_raw(0),
        };
        pane.read(ws);
        pane.layout();
        pane
    }

    /// The page, for everything the window has no word in: attributes,
    /// pictures, lists, tags, commands.
    pub(crate) fn page(&self) -> &DocumentPane {
        &self.page
    }

    pub(crate) fn page_mut(&mut self) -> &mut DocumentPane {
        &mut self.page
    }

    pub(crate) fn document(&self) -> DocumentId {
        self.page.document()
    }

    fn read(&mut self, ws: &WorkspaceDoc) {
        let Ok(state) = koru_core::tasks::TaskState::of(ws, self.node) else {
            // Deleted, or not here yet: what was last known stays.
            return;
        };
        let doc = self.page.doc();
        self.face = Face {
            title: doc.page_name(ws),
            is_task: state.is_task,
            done: state.fields.lifecycle == koru_core::attributes::Lifecycle::Completed,
            list: ws
                .read(self.node)
                .ok()
                .and_then(|node| node.list_id())
                .and_then(|list| doc.editor.view.lists.name(list))
                .map(str::to_owned),
        };
    }

    /// Where the task is kept, or that nothing can be kept right now.
    fn kept_in(&self) -> String {
        let lang = crate::format::lang();
        if self.offline {
            return t(lang, Key::StoreOfflineChip).to_owned();
        }
        let workspace = self
            .workspaces
            .iter()
            .find(|entry| Some(entry.id) == self.workspace)
            .map(|entry| entry.name.as_str());
        match (workspace, self.face.list.as_deref()) {
            (Some(workspace), Some(list)) => {
                fill(t(lang, Key::TaskWindowSavedTo), &[workspace, list])
            }
            (Some(place), None) | (None, Some(place)) => fill(t(lang, Key::LchSavedTo), &[place]),
            (None, None) => String::new(),
        }
    }

    fn tree(&self) -> el::El {
        let name = if self.face.title.is_empty() {
            t(crate::format::lang(), Key::DocUntitled).to_owned()
        } else {
            self.face.title.clone()
        };
        let mut header = el::row("Task header")
            .h(HEADER_H)
            .pad_start(Space::S4)
            .gap(Space::S2)
            .items_center();
        if cfg!(target_os = "macos") {
            header = header.child(el::row("Traffic lights").w(LIGHTS_W));
        }
        header = header
            .child(
                el::icon(icons::CHECK_SQUARE, IconSize::M)
                    .decorative()
                    .ink(Ink::Accent),
            )
            .child(
                el::text(name.clone())
                    .role(roles::ROW)
                    .truncate()
                    .fill()
                    .id(TITLE)
                    .semantics(el::Role::Heading)
                    .name_text(name),
            );
        if let Some(width) = self.dock.width() {
            header = header.child(
                el::leaf("Dock in Koru", DockLeaf { width })
                    .semantic()
                    .id(DOCK)
                    .name(Key::DockInKoru)
                    .semantics(el::Role::Button)
                    .hit()
                    .action(el::Action::Click),
            );
        }
        header = header.child(el::row("Window buttons").w(BUTTONS_W));
        let kept_in = self.kept_in();
        let (glyph, ink) = if self.offline {
            (icons::CLOUD_SLASH, Ink::Notice)
        } else {
            (icons::CHECK, Ink::Secondary)
        };
        let mut foot = el::row("Task kept in")
            .pad_x(Space::S4)
            .pad_y(Space::S2)
            .gap(Space::S2)
            .items_center();
        if !kept_in.is_empty() {
            foot = foot
                .child(el::icon(glyph, IconSize::S).decorative().ink(ink))
                .child(
                    el::text(kept_in.clone())
                        .role(roles::HINT)
                        .ink(ink)
                        .truncate()
                        .fill()
                        .id(KEPT_IN)
                        .semantics(el::Role::Group)
                        .name_text(kept_in),
                );
        }
        el::col("Task window")
            .child(header)
            .child(el::col("Task page").fill())
            .child(foot)
    }

    fn layout(&mut self) {
        let tree = self.tree();
        let (w, h) = self.viewport;
        let hot = self.frame.hit_at(self.pointer.0, self.pointer.1);
        let frame = tree.layout(
            &mut self.page.doc_mut().editor.view.engine,
            &mut self.cache,
            Rect::new(0.0, 0.0, w, h),
            el::FrameCx::root().with_interaction(el::Interaction {
                hot,
                focused: None,
                pressed: None,
            }),
        );
        let body = frame
            .rect_of("Task page")
            .unwrap_or(Rect::new(0.0, 0.0, w, h));
        self.tree = tree;
        self.frame = frame;
        if body != self.body {
            self.body = body;
            View::set_viewport(&mut self.page, body.w, body.h);
            Editing::view_mut(self.page.doc_mut()).embedded = Some(koru_editor::Embedded {
                clip: Rect::new(0.0, 0.0, body.w, body.h),
                panels: Rect::new(-body.x, -body.y, w, h),
            });
        }
    }

    fn header(&self) -> Rect {
        Rect::new(0.0, 0.0, self.viewport.0, theme::CAPTION_H)
    }

    fn button_at(&self, x: f32, y: f32) -> Option<caption::Action> {
        caption::direct_hit(self.header(), x, y)
    }

    fn dock_rect(&self) -> Option<Rect> {
        self.frame.node(DOCK).map(|node| node.rect)
    }

    fn local(&self, x: f32, y: f32) -> (f32, f32) {
        (x - self.body.x, y - self.body.y)
    }

    /// The checkbox's target, beside the first line of the title. `None` when
    /// what the window shows has stopped being a task, or is scrolled away.
    fn check_rect(&self) -> Option<Rect> {
        if !self.face.is_task {
            return None;
        }
        let doc = self.page.doc();
        let row = doc.editor.body.rows.first()?;
        let view = &doc.editor.view;
        // Level with the capitals, which sit above the middle of the line.
        let capitals = row.layout.lines().next().map_or(row.height * 0.5, |line| {
            let metrics = line.metrics();
            metrics.baseline - metrics.ascent * 0.35
        });
        let right = self.body.x + view.content_x + row.text_x() - CHECK_GAP;
        let middle = self.body.y + row.y - view.scroll + capitals;
        let at = Rect::new(
            right - BOX_TARGET,
            middle - BOX_TARGET * 0.5,
            BOX_TARGET,
            BOX_TARGET,
        );
        (at.y + at.h > self.body.y && at.y < self.body.y + self.body.h).then_some(at)
    }

    /// Whether the page has something open that a press anywhere is for.
    fn page_is_modal(&self) -> bool {
        let doc = self.page.doc();
        doc.editor.view.overlay.is_open() || doc.menu_open() || doc.confirm_open()
    }

    fn page_is_dragging(&self) -> bool {
        let view = &self.page.doc().editor.view;
        view.dragging || view.scroll_drag.is_some()
    }

    fn on_check(&self, x: f32, y: f32) -> bool {
        self.check_rect().is_some_and(|at| at.contains(x, y))
    }

    fn on_dock(&self, x: f32, y: f32) -> bool {
        self.dock_rect().is_some_and(|at| at.contains(x, y))
    }

    /// Whether a pointer at this point is the page's rather than the window's.
    fn on_page(&self, x: f32, y: f32) -> bool {
        self.page_is_modal()
            || self.page_is_dragging()
            || (self.body.contains(x, y) && !self.on_check(x, y))
    }

    /// Which of the window's own controls is under a point, for repainting
    /// when that changes.
    fn hot_at(&self, x: f32, y: f32) -> Option<u8> {
        if let Some(action) = self.button_at(x, y) {
            return Some(action as u8);
        }
        self.on_dock(x, y).then_some(u8::MAX)
    }

    fn set_done(&mut self, ws: &mut WorkspaceDoc, done: bool) {
        Editing::body_mut(self.page.doc_mut()).set_task_completed(ws, self.node, done);
        self.read(ws);
    }

    fn press_button(&mut self, action: caption::Action) {
        self.outgoing = Some(match action {
            caption::Action::Minimise => WindowRequest::Minimise,
            caption::Action::ToggleMaximise => WindowRequest::ToggleMaximise,
            caption::Action::Close | caption::Action::WindowMenu => WindowRequest::Close,
        });
    }

    /// The chips where this frame put them, for a screen reader.
    fn place_chips(&mut self) {
        let body = self.body;
        let (text, view) = Editing::parts(self.page.doc_mut());
        let (dx, dy) = (body.x + view.content_x, body.y - view.scroll);
        self.chips = text.rows.first().map_or_else(Vec::new, |row| {
            koru_editor::chips::chip_boxes(row, &mut view.engine, &view.tags, &view.lists)
                .into_iter()
                .zip(&row.chips)
                .map(|(placed, spec)| Chip {
                    spec: spec.clone(),
                    label: placed.label,
                    at: Rect::new(
                        placed.rect.x + dx,
                        placed.rect.y + dy,
                        placed.rect.w,
                        placed.rect.h,
                    ),
                })
                .collect()
        });
    }

    fn shell(&self, view: ViewSlot) -> Shell {
        Shell {
            window: self.window,
            view,
            viewport: self.viewport,
            lang: koru_workspace_host::accessibility::ui_lang(),
        }
    }

    /// The words of the notes. The page publishes no nodes of its own, the
    /// way a document's window does not.
    fn notes(&self) -> String {
        let rows = &self.page.doc().editor.body.rows;
        let words: Vec<&str> = rows.iter().skip(1).map(|row| row.text.as_str()).collect();
        words.join("\n")
    }
}

/// What a chip is, and what it says.
fn chip_name(lang: koru_i18n::Lang, chip: &Chip) -> String {
    let kind = match chip.spec {
        ChipSpec::List(_) => Key::A11yTaskListPicker,
        ChipSpec::Due(_) => Key::A11yTaskDuePicker,
        ChipSpec::Priority(_) => Key::A11yTaskPriorityPicker,
        ChipSpec::Tag(_) | ChipSpec::Color(_) | ChipSpec::Unset(_) => return chip.label.clone(),
    };
    format!("{}: {}", t(lang, kind), chip.label)
}

impl View for TaskPane {
    fn editing_document(&self) -> Option<(WorkspaceId, DocumentId)> {
        self.page.editing_document()
    }

    fn document_root(&self) -> Option<NodeId> {
        Some(self.node)
    }

    fn ime_target(&self) -> Option<ImeTarget> {
        let mut target = self.page.ime_target()?;
        if let Some(area) = target.cursor_area.as_mut() {
            area.x += self.body.x;
            area.y += self.body.y;
        }
        Some(target)
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = (w, h);
        self.layout();
    }

    fn set_maximized(&mut self, maximized: bool) {
        self.maximized = maximized;
    }

    fn set_mods(&mut self, mods: ModifiersState) {
        self.page.set_mods(mods);
    }

    fn set_store_trouble(&mut self, trouble: Option<koru_workspace::StoreTrouble>) -> bool {
        let offline = trouble.is_some();
        let changed = std::mem::replace(&mut self.offline, offline) != offline;
        self.page.set_store_trouble(trouble) || changed
    }

    fn set_workspace(&mut self, workspace: Option<WorkspaceId>) -> bool {
        let changed = self.workspace != workspace;
        self.workspace = workspace;
        self.page.set_workspace(workspace) || changed
    }

    fn set_pane_context(
        &mut self,
        _profiles: Vec<koru_core::ProfileSummary>,
        _current_profile: koru_core::ProfileId,
        workspaces: Vec<WorkspaceEntry>,
        current: Option<WorkspaceId>,
    ) -> bool {
        let before = self.kept_in();
        self.workspaces = workspaces;
        if current.is_some() {
            self.workspace = current;
        }
        self.kept_in() != before
    }

    /// The document was replaced. The task is shown again from the new one, or
    /// the window goes: there is no other task it could be about.
    fn reseat(&mut self, ws: &WorkspaceDoc) {
        if ws.read(self.node).is_err() {
            self.outgoing = Some(WindowRequest::Close);
            return;
        }
        self.page = Self::page_for(ws, self.node);
        self.body = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.read(ws);
        self.layout();
    }

    fn key(
        &mut self,
        ws: &mut WorkspaceDoc,
        key: &WinitKey,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        self.page.key(ws, key, text, mods)
    }

    fn mouse_down(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        self.pointer = (x, y);
        // Closing the window is never in the way of an open picker.
        if let Some(action) = self.button_at(x, y) {
            self.press_button(action);
            return true;
        }
        if !self.page_is_modal() {
            if self.on_dock(x, y) {
                self.dock.press();
                return true;
            }
            if self.header().contains(x, y) {
                self.outgoing = Some(WindowRequest::Drag);
                return true;
            }
            if self.on_check(x, y) {
                let done = !self.face.done;
                self.set_done(ws, done);
                return true;
            }
            if !self.body.contains(x, y) {
                return false;
            }
        }
        let (lx, ly) = self.local(x, y);
        self.page.mouse_down(ws, lx, ly, ctrl)
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        let before = self.hot_at(self.pointer.0, self.pointer.1);
        self.pointer = (x, y);
        let changed = before != self.hot_at(x, y);
        let (lx, ly) = if self.on_page(x, y) {
            self.local(x, y)
        } else {
            // Off the page altogether, so nothing on it stays lit.
            (-1.0e4, -1.0e4)
        };
        self.page.mouse_move(lx, ly) || changed
    }

    fn mouse_up(&mut self, ws: &mut WorkspaceDoc) -> bool {
        self.page.mouse_up(ws)
    }

    fn mouse_double_click(&mut self, ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        if !self.page_is_modal() {
            if self.hot_at(x, y).is_some() || self.on_check(x, y) {
                return true;
            }
            if self.header().contains(x, y) {
                self.outgoing = Some(WindowRequest::ToggleMaximise);
                return true;
            }
            if !self.body.contains(x, y) {
                return false;
            }
        }
        let (lx, ly) = self.local(x, y);
        self.page.mouse_double_click(ws, lx, ly)
    }

    fn context_menu(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32) -> bool {
        if !self.on_page(x, y) {
            return false;
        }
        let (lx, ly) = self.local(x, y);
        View::context_menu(self.page.doc_mut(), ws, lx, ly)
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        self.page.scroll_by(delta);
    }

    fn zoom_wheel(&mut self, delta: MouseScrollDelta, x: f32, y: f32) -> bool {
        let (lx, ly) = self.local(x, y);
        self.page.zoom_wheel(delta, lx, ly)
    }

    fn zoom_key(&mut self, intent: koru_workspace_host::ZoomIntent) -> bool {
        self.page.zoom_key(intent)
    }

    fn cursor_icon(&self) -> CursorIcon {
        if self.on_page(self.pointer.0, self.pointer.1) {
            self.page.cursor_icon()
        } else {
            koru_ui::cursor::IDLE
        }
    }

    fn adopt(&mut self, ws: &WorkspaceDoc) {
        self.page.adopt(ws);
        self.read(ws);
    }

    fn invalidate(&mut self) {
        self.page.invalidate();
        self.cache.clear();
        self.dock.remeasure();
        // The bottom line may be another height in another face.
        self.body = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.layout();
    }

    fn take_window_request(&mut self) -> Option<WindowRequest> {
        self.outgoing
            .take()
            .or_else(|| self.page.take_window_request())
    }

    fn set_dockable(&mut self, dockable: bool) -> bool {
        self.dock
            .offer(dockable, &mut self.page.doc_mut().editor.view.engine)
    }

    fn take_wants_dock(&mut self) -> bool {
        self.dock.take_pressed()
    }

    fn take_docked(&mut self) -> Option<Docked> {
        Some(Docked::Task {
            document: self.document(),
            node: self.node,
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
        let (w, h) = self.viewport;
        let whole = koru_draw::scene::rect(0.0, 0.0, w, h);
        let _scope = koru_draw::inspect::scope("KoruTaskWindow", "container", root, whole, |_| {});
        let doc = workspace.document(self.document()).unwrap_or(&workspace.ws);
        self.read(doc);
        self.layout();
        koru_draw::scene::fill(scene, root, theme::p().bg, &whole);

        let body = self.body;
        let origin = root * Affine::translate((body.x as f64, body.y as f64));
        scene.push_clip_layer(
            vello::peniko::Fill::NonZero,
            origin,
            &koru_draw::scene::rect(0.0, 0.0, body.w, body.h),
        );
        self.page.draw(
            scene,
            workspace,
            images,
            origin,
            caret_on,
            self.local(pointer.0, pointer.1),
        );
        let editor = &self.page.doc().editor;
        koru_editor::draw::draw_scrollbar(scene, origin, &editor.body, &editor.view);
        if let Some(target) = self.check_rect() {
            let inset = (BOX_TARGET - BOX) * 0.5;
            let at = Rect::new(target.x + inset, target.y + inset, BOX, BOX);
            if self.face.done {
                koru_draw::checkbox::ticked(scene, root, at);
            } else {
                koru_draw::checkbox::outline(scene, root, at, theme::p().checkbox);
            }
        }
        scene.pop_layer();
        self.place_chips();

        let header = self.header();
        let engine = &mut self.page.doc_mut().editor.view.engine;
        self.frame.paint(&self.tree, scene, root, engine);
        caption::draw_direct_controls(
            scene,
            root,
            engine,
            header,
            caption::State {
                hovered: caption::direct_hit(header, pointer.0, pointer.1),
                maximized: self.maximized,
                menu: caption::MenuVisual::Static,
            },
        );
        // Last, so a picker near an edge floats over the header and the line
        // at the bottom rather than being cut by them.
        koru_editor::draw::floating_panels(scene, origin, self.page.doc_mut());
        self.page.doc_mut().draw_menu(scene, origin, doc);
    }

    fn seat_accessibility(&mut self, window: WindowSlot, _view: ViewSlot) {
        self.window = window;
    }

    fn window_command_bounds(&self) -> CaptionGeometry {
        let [minimize, maximize, close] =
            caption::direct_controls(self.header()).map(|control| control.rect);
        CaptionGeometry {
            minimize: Some(minimize),
            maximize: Some(maximize),
            close: Some(close),
        }
    }

    fn semantics_revision(&self) -> u64 {
        let mut rev = Revision::new();
        rev.str(&self.face.title)
            .bool(self.face.is_task)
            .bool(self.face.done)
            .str(&self.kept_in())
            .str(&self.notes())
            .bool(self.dock_rect().is_some());
        for chip in &self.chips {
            rev.str(&chip.label).f32(chip.at.x).f32(chip.at.y);
        }
        if let Some(at) = self.check_rect() {
            rev.f32(at.y);
        }
        rev.f32(self.viewport.0).f32(self.viewport.1);
        rev.finish()
    }

    fn semantics(
        &self,
        view: ViewSlot,
        _scope: koru_workspace_host::accessibility::Scope,
    ) -> Vec<SemanticNode> {
        let cx = self.shell(view);
        let mut out: Vec<SemanticNode> = self
            .frame
            .semantics()
            .iter()
            .map(|node| element_node(&cx, SURFACE, node, None))
            .collect();
        // The header, then the task itself, then the line at the bottom.
        let foot = out
            .iter()
            .position(|node| node.occurrence.part.name() == KEPT_IN.part)
            .unwrap_or(out.len());
        let mut task = Vec::new();
        if let Some(at) = self.check_rect() {
            task.push(
                SemanticNode::new(cx.surface(SURFACE, DONE), Role::CheckBox)
                    .with_label(t(cx.lang, Key::TaskWindowDone))
                    .with_description(self.face.title.clone())
                    .with_toggled(self.face.done)
                    .with_bounds(at)
                    .with_action(Action::Click),
            );
        }
        task.extend(self.chips.iter().enumerate().map(|(index, chip)| {
            SemanticNode::new(
                cx.instance(CHIP, index as u64, ControlPart::ROOT),
                Role::Button,
            )
            .with_label(chip_name(cx.lang, chip))
            .with_bounds(chip.at)
            .with_action(Action::Click)
        }));
        let notes = self.notes();
        if !notes.trim().is_empty() {
            task.push(
                SemanticNode::new(cx.surface(SURFACE, NOTES), Role::Label)
                    .with_label(notes)
                    .with_bounds(self.body),
            );
        }
        out.splice(foot..foot, task);
        // **One node that is always there, with the rest under it.** After the
        // first tree a screen reader is sent only what changed, without the
        // window's own node. Notes or a chip that came later would belong to
        // nothing in that, and AccessKit ends the process over it.
        vec![
            SemanticNode::new(cx.surface(SURFACE, ControlPart::ROOT), Role::Group)
                .with_bounds(Rect::new(0.0, 0.0, self.viewport.0, self.viewport.1))
                .with_children(out),
        ]
    }

    fn accessibility_action(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: Occurrence,
        action: Action,
        _data: Option<&accesskit::ActionData>,
    ) -> bool {
        if action != Action::Click {
            return false;
        }
        if surface_of(target) == Some(SURFACE) {
            if target.part == DONE && self.face.is_task {
                let done = !self.face.done;
                self.set_done(ws, done);
                return true;
            }
            if target.part.name() == DOCK.part && self.dock_rect().is_some() {
                self.dock.press();
                return true;
            }
            return false;
        }
        let Some(at) = instance_of(target, CHIP)
            .and_then(|index| self.chips.get(index as usize))
            .map(|chip| chip.at)
        else {
            return false;
        };
        // The same press a pointer makes, on the chip's label rather than on
        // the mark that takes it off.
        let (x, y) = self.local(at.x + 4.0, at.y + at.h * 0.5);
        self.page.mouse_down(ws, x, y, false);
        self.page.mouse_up(ws);
        true
    }
}

#[cfg(test)]
mod tests;
