// SPDX-License-Identifier: MPL-2.0

//! Right-hand **Files** explorer pane drawn beside a project's Chat or Terminal
//! surface (Frames 3 & 4 of `koru-code-experience.pen`).
//!
//! Layout:
//! - `w = 300px`, left 1px hairline border (`p.panel_border`), `fill = p.bg`.
//! - Header (`h = 44px`, `pad = [0, 10]`, bottom 1px border): active `Files`
//!   tab pill only (Changes/Git diff is deferred to its own rung; no Preview).
//! - `Find files` filter input (`h = 30px`, `fill = p.ground`, `r = 6`).
//! - Scrollable indented directory/file tree (`row h = 26px`, `indent = 16px`).
//!
//! All filesystem reads run off-thread and deliver results over an `mpsc`
//! channel so drawing and typing never block on disk I/O.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{icons, inspect, scene, theme};
use koru_ui::text_input::{InputStyle, TextInput};
use koru_workspace_host::app::Wake;
use vello::Scene;
use vello::kurbo::{Affine, RoundedRect};
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::CursorIcon;

/// Default width of the right-hand Files explorer pane.
pub const FILES_PANE_WIDTH: f32 = 300.0;
/// Minimum resizable width of the Files explorer pane.
pub const FILES_PANE_MIN_WIDTH: f32 = 180.0;
/// Maximum resizable width of the Files explorer pane.
pub const FILES_PANE_MAX_WIDTH: f32 = 600.0;
/// Half-width of the drag-resize hit target along the left border of the Files pane.
pub const DIVIDER_HIT_HALF_W: f32 = 4.0;

const HEADER_H: f32 = 44.0;
const ROW_H: f32 = 26.0;
const INDENT_STEP: f32 = 16.0;
const SEARCH_H: f32 = 30.0;
const MAX_SEARCH_INDEX_ENTRIES: usize = 2_000;

/// One entry in a directory listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

/// Flattened visible row in the explorer tree or filtered list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisibleRow {
    pub label: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub depth: usize,
    pub expanded: bool,
}

/// Action emitted by [`FilesPane`] on pointer interaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilesPaneAction {
    OpenFile(PathBuf),
}

enum ScanMessage {
    DirListed {
        generation: u64,
        dir: PathBuf,
        entries: Vec<FileEntry>,
    },
    IndexBuilt {
        generation: u64,
        files: Vec<PathBuf>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaneHover {
    Search,
    Row(usize),
}

/// Self-contained Files explorer panel rendered on the right of a Code session.
pub struct FilesPane {
    root: Option<PathBuf>,
    generation: u64,
    children: HashMap<PathBuf, Vec<FileEntry>>,
    loading_dirs: HashSet<PathBuf>,
    expanded: HashSet<PathBuf>,
    indexed_files: Option<Vec<PathBuf>>,
    indexing: bool,
    selected: Option<PathBuf>,
    filter_input: Option<TextInput>,
    /// True whenever the Files pane owns keyboard focus (clicking the search
    /// input OR any row in the tree focuses it so typing immediately filters).
    pane_focused: bool,
    scroll: f32,
    visible_rows: Vec<VisibleRow>,
    rows_dirty: bool,
    rect: Rect,
    search_rect: Rect,
    search_input_rect: Rect,
    list_rect: Rect,
    hover: Option<PaneHover>,
    scan_tx: mpsc::Sender<ScanMessage>,
    scan_rx: mpsc::Receiver<ScanMessage>,
    wake: Option<winit::event_loop::EventLoopProxy<Wake>>,
}

impl Default for FilesPane {
    fn default() -> Self {
        Self::new(None)
    }
}

impl FilesPane {
    pub fn new(wake: Option<winit::event_loop::EventLoopProxy<Wake>>) -> Self {
        let (scan_tx, scan_rx) = mpsc::channel();
        let zero = Rect::new(0.0, 0.0, 0.0, 0.0);
        Self {
            root: None,
            generation: 0,
            children: HashMap::new(),
            loading_dirs: HashSet::new(),
            expanded: HashSet::new(),
            indexed_files: None,
            indexing: false,
            selected: None,
            filter_input: None,
            pane_focused: false,
            scroll: 0.0,
            visible_rows: Vec::new(),
            rows_dirty: true,
            rect: zero,
            search_rect: zero,
            search_input_rect: zero,
            list_rect: zero,
            hover: None,
            scan_tx,
            scan_rx,
            wake,
        }
    }

    pub fn set_wake(&mut self, wake: Option<winit::event_loop::EventLoopProxy<Wake>>) {
        self.wake = wake;
    }

    pub fn is_focused(&self) -> bool {
        self.pane_focused
    }

    pub fn blur(&mut self) {
        self.pane_focused = false;
    }

    #[cfg(test)]
    pub fn selected_path(&self) -> Option<&Path> {
        self.selected.as_deref()
    }

    /// Point the explorer at `folder` (no-op if unchanged).
    pub fn set_root(&mut self, folder: Option<PathBuf>) -> bool {
        if self.root == folder {
            return false;
        }
        self.root = folder;
        self.reload();
        true
    }

    /// Re-scan the root and any currently expanded directories off-thread.
    pub fn reload(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.children.clear();
        self.loading_dirs.clear();
        self.indexed_files = None;
        self.indexing = false;
        self.scroll = 0.0;
        self.rows_dirty = true;
        if let Some(root) = self.root.clone() {
            self.spawn_list_dir(root.clone());
            let expanded: Vec<PathBuf> = self.expanded.iter().cloned().collect();
            for dir in expanded {
                if dir != root && dir.starts_with(&root) {
                    self.spawn_list_dir(dir);
                }
            }
            if self.filter_text().is_some_and(|q| !q.is_empty()) {
                self.spawn_build_index(root);
            }
        }
    }

    /// Drain completed off-thread directory/index scans. Returns `true` if redraw is needed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(msg) = self.scan_rx.try_recv() {
            match msg {
                ScanMessage::DirListed {
                    generation,
                    dir,
                    entries,
                } if generation == self.generation => {
                    self.loading_dirs.remove(&dir);
                    self.children.insert(dir, entries);
                    self.rows_dirty = true;
                    changed = true;
                }
                ScanMessage::IndexBuilt { generation, files } if generation == self.generation => {
                    self.indexing = false;
                    self.indexed_files = Some(files);
                    self.rows_dirty = true;
                    changed = true;
                }
                _ => {}
            }
        }
        changed
    }

    fn filter_text(&self) -> Option<&str> {
        self.filter_input.as_ref().map(|i| i.raw_text().trim())
    }

    fn ensure_filter_input(&mut self, engine: &mut TextEngine) -> &mut TextInput {
        self.filter_input
            .get_or_insert_with(|| TextInput::new(engine, theme::role::ui()))
    }

    fn spawn_list_dir(&mut self, dir: PathBuf) {
        if !self.loading_dirs.insert(dir.clone()) {
            return;
        }
        let tx = self.scan_tx.clone();
        let wake = self.wake.clone();
        let generation = self.generation;
        std::thread::Builder::new()
            .name("koru-code-files-dir".into())
            .spawn(move || {
                let entries = read_dir_entries(&dir);
                let _ = tx.send(ScanMessage::DirListed {
                    generation,
                    dir,
                    entries,
                });
                if let Some(proxy) = wake {
                    let _ = proxy.send_event(Wake::Session);
                }
            })
            .ok();
    }

    fn spawn_build_index(&mut self, root: PathBuf) {
        if self.indexing || self.indexed_files.is_some() {
            return;
        }
        self.indexing = true;
        let tx = self.scan_tx.clone();
        let wake = self.wake.clone();
        let generation = self.generation;
        std::thread::Builder::new()
            .name("koru-code-files-index".into())
            .spawn(move || {
                let files = collect_all_files(&root, MAX_SEARCH_INDEX_ENTRIES);
                let _ = tx.send(ScanMessage::IndexBuilt { generation, files });
                if let Some(proxy) = wake {
                    let _ = proxy.send_event(Wake::Session);
                }
            })
            .ok();
    }

    fn rebuild_rows_if_dirty(&mut self) {
        if !self.rows_dirty {
            return;
        }
        self.rows_dirty = false;
        self.visible_rows.clear();
        let Some(root) = self.root.clone() else {
            return;
        };
        let query = self
            .filter_text()
            .map(|q| q.to_ascii_lowercase())
            .unwrap_or_default();

        if !query.is_empty() {
            if let Some(files) = &self.indexed_files {
                for path in files {
                    let rel = path
                        .strip_prefix(&root)
                        .unwrap_or(path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    if rel.to_ascii_lowercase().contains(&query) {
                        self.visible_rows.push(VisibleRow {
                            label: rel,
                            path: path.clone(),
                            is_dir: false,
                            depth: 0,
                            expanded: false,
                        });
                    }
                }
            } else {
                // Fall back to already-loaded entries until index finishes.
                collect_filtered_loaded(
                    &root,
                    &root,
                    &self.children,
                    &query,
                    &mut self.visible_rows,
                );
            }
            self.clamp_scroll();
            return;
        }

        append_tree_rows(
            &root,
            0,
            &self.children,
            &self.expanded,
            &mut self.visible_rows,
        );
        self.clamp_scroll();
    }

    fn clamp_scroll(&mut self) {
        let content_h = self.visible_rows.len() as f32 * ROW_H;
        let max_scroll = (content_h - self.list_rect.h).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max_scroll);
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.rect.contains(x, y)
    }

    pub fn draw(
        &mut self,
        scene_out: &mut Scene,
        root_xf: Affine,
        engine: &mut TextEngine,
        rect: Rect,
        caret_on: bool,
    ) {
        self.rect = rect;
        self.poll();
        self.rebuild_rows_if_dirty();
        let p = theme::p();

        let _scope = inspect::scope(
            "FilesPane",
            "surface",
            root_xf,
            scene::rect(rect.x, rect.y, rect.w, rect.h),
            |r| {
                r.property("rows", self.visible_rows.len(), "visible file rows");
            },
        );

        // Background + left divider
        scene::fill(
            scene_out,
            root_xf,
            p.bg,
            &scene::rect(rect.x, rect.y, rect.w, rect.h),
        );
        scene::fill(
            scene_out,
            root_xf,
            p.panel_border,
            &scene::rect(rect.x, rect.y, 1.0, rect.h),
        );

        // 1. Header strip (h = 44, single active "Files" pill)
        let header_rect = Rect::new(rect.x + 1.0, rect.y, (rect.w - 1.0).max(0.0), HEADER_H);
        scene::fill(
            scene_out,
            root_xf,
            p.panel_border,
            &scene::rect(
                header_rect.x,
                header_rect.y + header_rect.h - 1.0,
                header_rect.w,
                1.0,
            ),
        );

        let f_ico = engine.icon_layout(icons::FILES, 14.0);
        let f_lbl = engine.simple_layout("Files", theme::role::ui());
        let pill_h = 28.0_f32;
        let pill_w = 9.0 + f_ico.width() + 6.0 + f_lbl.width() + 9.0;
        let pill_rect = Rect::new(
            header_rect.x + 10.0,
            header_rect.y + (header_rect.h - pill_h) * 0.5,
            pill_w,
            pill_h,
        );
        scene::fill(
            scene_out,
            root_xf,
            p.tab_chosen,
            &scene::rrect(pill_rect.x, pill_rect.y, pill_rect.w, pill_rect.h, 6.0),
        );
        let fiy = scene::centre_y_in(&f_ico, pill_rect);
        let fly = scene::centre_y_in(&f_lbl, pill_rect);
        scene::draw_layout(
            scene_out,
            root_xf,
            &f_ico,
            pill_rect.x + 9.0,
            fiy,
            Some(p.text),
        );
        scene::draw_layout(
            scene_out,
            root_xf,
            &f_lbl,
            pill_rect.x + 9.0 + f_ico.width() + 6.0,
            fly,
            Some(p.text),
        );

        // 2. Body
        let body_x = rect.x + 1.0 + 6.0;
        let body_w = (rect.w - 1.0 - 12.0).max(0.0);
        let mut y = rect.y + HEADER_H + 10.0;

        // 3. Find files search input (h = 30, fill = p.ground, r = 6)
        let search_rect = Rect::new(body_x + 4.0, y, (body_w - 8.0).max(0.0), SEARCH_H);
        self.search_rect = search_rect;
        let search_rr = scene::rrect(
            search_rect.x,
            search_rect.y,
            search_rect.w,
            search_rect.h,
            6.0,
        );
        scene::fill(scene_out, root_xf, p.ground, &search_rr);
        if self.pane_focused {
            scene::stroke(scene_out, root_xf, p.accent, 1.0, &search_rr);
        }
        let s_ico = engine.icon_layout(icons::SEARCH, 14.0);
        let siy = scene::centre_y_in(&s_ico, search_rect);
        scene::draw_layout(
            scene_out,
            root_xf,
            &s_ico,
            search_rect.x + 10.0,
            siy,
            Some(p.text_dim),
        );

        let input_x = search_rect.x + 10.0 + s_ico.width() + 6.0;
        let input_rect = Rect::new(
            input_x,
            search_rect.y + 3.0,
            (search_rect.x + search_rect.w - 8.0 - input_x).max(20.0),
            search_rect.h - 6.0,
        );
        self.search_input_rect = input_rect;
        let focused = self.pane_focused;
        let filter = self.ensure_filter_input(engine);
        filter.draw(
            scene_out,
            root_xf,
            engine,
            input_rect,
            InputStyle::bare(theme::role::ui()).caret_shown(caret_on),
            Some("Find files"),
            focused,
        );
        y += SEARCH_H + 8.0;

        // 4. Scrollable tree list
        let list_h = (rect.y + rect.h - y - 6.0).max(0.0);
        let list_rect = Rect::new(body_x, y, body_w, list_h);
        self.list_rect = list_rect;
        self.clamp_scroll();

        if list_rect.h <= 0.0 || list_rect.w <= 0.0 {
            return;
        }

        if self.root.is_none() {
            let empty =
                engine.simple_layout("Set a project folder to browse files", theme::role::meta());
            scene::draw_layout(
                scene_out,
                root_xf,
                &empty,
                list_rect.x + 8.0,
                list_rect.y + 8.0,
                Some(p.text_dim),
            );
            return;
        }

        if self.visible_rows.is_empty() {
            let msg = if !self.loading_dirs.is_empty() || self.indexing {
                "Loading…"
            } else if self.filter_text().is_some_and(|q| !q.is_empty()) {
                "No matching files"
            } else {
                "Empty folder"
            };
            let empty = engine.simple_layout(msg, theme::role::meta());
            scene::draw_layout(
                scene_out,
                root_xf,
                &empty,
                list_rect.x + 8.0,
                list_rect.y + 8.0,
                Some(p.text_dim),
            );
            return;
        }

        // Clip rows to list_rect
        let clip_rr = RoundedRect::new(
            list_rect.x as f64,
            list_rect.y as f64,
            (list_rect.x + list_rect.w) as f64,
            (list_rect.y + list_rect.h) as f64,
            0.0,
        );
        scene_out.push_clip_layer(vello::peniko::Fill::NonZero, root_xf, &clip_rr);

        let first = (self.scroll / ROW_H).floor().max(0.0) as usize;
        let visible_count = (list_rect.h / ROW_H).ceil() as usize + 2;
        let end = (first + visible_count).min(self.visible_rows.len());

        for idx in first..end {
            let row = &self.visible_rows[idx];
            let ry = list_rect.y + idx as f32 * ROW_H - self.scroll;
            let row_rect = Rect::new(list_rect.x, ry, list_rect.w, ROW_H);

            let is_selected = self.selected.as_ref() == Some(&row.path);
            let is_hovered = self.hover == Some(PaneHover::Row(idx));
            if is_selected {
                scene::fill(
                    scene_out,
                    root_xf,
                    p.row_chosen,
                    &scene::rrect(row_rect.x, row_rect.y, row_rect.w, row_rect.h, 6.0),
                );
            } else if is_hovered {
                scene::fill(
                    scene_out,
                    root_xf,
                    p.hover_tint,
                    &scene::rrect(row_rect.x, row_rect.y, row_rect.w, row_rect.h, 6.0),
                );
            }

            let mut rx = row_rect.x + 8.0 + row.depth as f32 * INDENT_STEP;
            let caret_slot = 12.0_f32;
            if row.is_dir {
                let caret_ch = if row.expanded {
                    icons::CARET_DOWN
                } else {
                    icons::CARET_RIGHT
                };
                let caret = engine.icon_layout(caret_ch, 11.0);
                let cy = scene::centre_y_in(&caret, row_rect);
                scene::draw_layout(scene_out, root_xf, &caret, rx, cy, Some(p.text_dim));
            }
            rx += caret_slot + 4.0;

            let glyph = if row.is_dir {
                icons::FOLDER
            } else {
                file_icon_for_name(&row.label)
            };
            let ico = engine.icon_layout(glyph, 15.0);
            let iy = scene::centre_y_in(&ico, row_rect);
            scene::draw_layout(scene_out, root_xf, &ico, rx, iy, Some(p.text_dim));
            rx += ico.width() + 6.0;

            let max_label_w = (row_rect.x + row_rect.w - 8.0 - rx).max(16.0);
            let elided = engine.elided(&row.label, theme::role::ui(), max_label_w);
            let lbl = engine.simple_layout(&elided, theme::role::ui());
            let ly = scene::centre_y_in(&lbl, row_rect);
            scene::draw_layout(scene_out, root_xf, &lbl, rx, ly, Some(p.text));
        }

        scene_out.pop_layer();
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) -> bool {
        let next = if !self.rect.contains(x, y) {
            None
        } else if self.search_rect.contains(x, y) {
            Some(PaneHover::Search)
        } else if let Some(idx) = self.row_at(x, y) {
            Some(PaneHover::Row(idx))
        } else {
            None
        };
        if next != self.hover {
            self.hover = next;
            true
        } else {
            false
        }
    }

    /// Single-click inside the Files pane selects rows and focuses the pane
    /// (so typing immediately filters), without auto-opening files.
    /// Double-click or pressing Enter opens a selected file.
    pub fn pointer_press(
        &mut self,
        engine: &mut TextEngine,
        x: f32,
        y: f32,
    ) -> (bool, Option<FilesPaneAction>) {
        if !self.rect.contains(x, y) {
            let was = self.pane_focused;
            self.pane_focused = false;
            return (was, None);
        }

        self.pane_focused = true;

        if self.search_rect.contains(x, y) {
            let input_rect = self.search_input_rect;
            let input = self.ensure_filter_input(engine);
            input.click(engine, input_rect, x, y);
            return (true, None);
        }

        if let Some(idx) = self.row_at(x, y) {
            let row = self.visible_rows[idx].clone();
            self.selected = Some(row.path.clone());
            if row.is_dir {
                self.toggle_dir(&row.path);
            }
            return (true, None);
        }
        (true, None)
    }

    /// Double-click on a file row opens it in a read-only preview tab.
    pub fn pointer_double_click(&mut self, x: f32, y: f32) -> Option<FilesPaneAction> {
        if !self.rect.contains(x, y) {
            return None;
        }
        self.pane_focused = true;
        let idx = self.row_at(x, y)?;
        let row = self.visible_rows[idx].clone();
        self.selected = Some(row.path.clone());
        if !row.is_dir {
            Some(FilesPaneAction::OpenFile(row.path))
        } else {
            None
        }
    }

    pub fn key(
        &mut self,
        engine: &mut TextEngine,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> (bool, Option<FilesPaneAction>) {
        if !self.pane_focused {
            return (false, None);
        }
        self.rebuild_rows_if_dirty();

        match key {
            Key::Named(NamedKey::Escape) => {
                if self.filter_text().is_some_and(|q| !q.is_empty()) {
                    let input = self.ensure_filter_input(engine);
                    input.set_text(engine, "");
                    self.scroll = 0.0;
                    self.rows_dirty = true;
                } else {
                    self.pane_focused = false;
                }
                return (true, None);
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.step_selection(1);
                return (true, None);
            }
            Key::Named(NamedKey::ArrowUp) => {
                self.step_selection(-1);
                return (true, None);
            }
            Key::Named(NamedKey::ArrowRight) if self.filter_text().is_none_or(|q| q.is_empty()) => {
                if let Some(row) = self.selected_row().cloned()
                    && row.is_dir
                    && !row.expanded
                {
                    self.toggle_dir(&row.path);
                }
                return (true, None);
            }
            Key::Named(NamedKey::ArrowLeft) if self.filter_text().is_none_or(|q| q.is_empty()) => {
                if let Some(row) = self.selected_row().cloned()
                    && row.is_dir
                    && row.expanded
                {
                    self.toggle_dir(&row.path);
                }
                return (true, None);
            }
            Key::Named(NamedKey::Enter) => {
                let target = self
                    .selected_row()
                    .or_else(|| self.visible_rows.first())
                    .cloned();
                if let Some(row) = target {
                    self.selected = Some(row.path.clone());
                    if row.is_dir {
                        self.toggle_dir(&row.path);
                        return (true, None);
                    }
                    return (true, Some(FilesPaneAction::OpenFile(row.path)));
                }
                return (true, None);
            }
            _ => {}
        }

        // Any typing, Backspace, Delete, or editing key auto-filters the file tree.
        let before = self
            .filter_input
            .as_ref()
            .map(|i| i.raw_text().to_owned())
            .unwrap_or_default();
        let input = self.ensure_filter_input(engine);
        input.key(engine, key, text, mods);
        let after = input.raw_text().to_owned();
        if before != after {
            self.scroll = 0.0;
            self.rows_dirty = true;
            if !after.trim().is_empty()
                && let Some(root) = self.root.clone()
            {
                self.spawn_build_index(root);
            }
            self.rebuild_rows_if_dirty();
            if let Some(first) = self.visible_rows.first() {
                self.selected = Some(first.path.clone());
            }
        }
        (true, None)
    }

    fn selected_row(&self) -> Option<&VisibleRow> {
        let sel = self.selected.as_ref()?;
        self.visible_rows.iter().find(|r| &r.path == sel)
    }

    fn step_selection(&mut self, dir: isize) {
        if self.visible_rows.is_empty() {
            return;
        }
        let cur = self
            .selected
            .as_ref()
            .and_then(|sel| self.visible_rows.iter().position(|r| &r.path == sel));
        let next = match cur {
            Some(i) => {
                if dir > 0 {
                    (i + 1).min(self.visible_rows.len() - 1)
                } else {
                    i.saturating_sub(1)
                }
            }
            None => {
                if dir > 0 {
                    0
                } else {
                    self.visible_rows.len() - 1
                }
            }
        };
        self.selected = Some(self.visible_rows[next].path.clone());
        let top = next as f32 * ROW_H;
        let bottom = top + ROW_H;
        if top < self.scroll {
            self.scroll = top;
        } else if bottom > self.scroll + self.list_rect.h && self.list_rect.h > 0.0 {
            self.scroll = (bottom - self.list_rect.h).max(0.0);
        }
    }

    pub fn scroll_by(&mut self, delta: MouseScrollDelta) -> bool {
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => -y * ROW_H * 2.5,
            MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
        };
        let before = self.scroll;
        self.scroll += dy;
        self.clamp_scroll();
        (self.scroll - before).abs() > 0.01
    }

    pub fn cursor_icon(&self) -> CursorIcon {
        match self.hover {
            Some(PaneHover::Search) => CursorIcon::Text,
            Some(PaneHover::Row(_)) => koru_ui::cursor::PRESS,
            None => CursorIcon::Default,
        }
    }

    pub fn toggle_dir(&mut self, dir: &Path) {
        if self.expanded.contains(dir) {
            self.expanded.remove(dir);
        } else {
            self.expanded.insert(dir.to_path_buf());
            if !self.children.contains_key(dir) {
                self.spawn_list_dir(dir.to_path_buf());
            }
        }
        self.rows_dirty = true;
    }

    fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.list_rect.contains(x, y) {
            return None;
        }
        let rel_y = y - self.list_rect.y + self.scroll;
        if rel_y < 0.0 {
            return None;
        }
        let idx = (rel_y / ROW_H).floor() as usize;
        (idx < self.visible_rows.len()).then_some(idx)
    }

    /// Pure in-memory fixture injection for unit tests (never touches disk).
    #[cfg(test)]
    pub fn set_fixture_for_test(
        &mut self,
        root: PathBuf,
        entries: HashMap<PathBuf, Vec<FileEntry>>,
        indexed_files: Vec<PathBuf>,
    ) {
        self.root = Some(root);
        self.children = entries;
        self.indexed_files = Some(indexed_files);
        self.expanded.clear();
        self.rows_dirty = true;
        self.rebuild_rows_if_dirty();
    }

    #[cfg(test)]
    pub fn visible_rows_for_test(&mut self) -> &[VisibleRow] {
        self.rebuild_rows_if_dirty();
        &self.visible_rows
    }

    #[cfg(test)]
    pub fn set_filter_for_test(&mut self, engine: &mut TextEngine, query: &str) {
        let input = self.ensure_filter_input(engine);
        input.set_text(engine, query);
        self.rows_dirty = true;
        self.rebuild_rows_if_dirty();
    }
}

/// Directory and noise names omitted from the file tree and search index.
pub fn should_skip_entry(name: &str) -> bool {
    matches!(
        name,
        ".git" | "node_modules" | "target" | ".DS_Store" | "Thumbs.db"
    )
}

/// Choose a Phosphor icon for a file name based on its extension.
pub fn file_icon_for_name(name: &str) -> char {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some(
            "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "py" | "go" | "java" | "kt"
            | "swift" | "c" | "cc" | "cpp" | "h" | "hpp" | "cs" | "rb" | "php" | "sh" | "bat"
            | "ps1" | "html" | "css" | "scss" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql"
            | "vue" | "svelte",
        ) => icons::FILE_CODE,
        Some("md" | "markdown" | "mdx") => icons::FILE_MD,
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp") => icons::FILE_IMAGE,
        Some("pdf") => icons::FILE_PDF,
        Some("zip" | "tar" | "gz" | "7z" | "rar") => icons::FILE_ZIP,
        Some("txt" | "log" | "env" | "gitignore" | "lock") => icons::DOCUMENT,
        _ => icons::FILE,
    }
}

fn append_tree_rows(
    dir: &Path,
    depth: usize,
    children: &HashMap<PathBuf, Vec<FileEntry>>,
    expanded: &HashSet<PathBuf>,
    out: &mut Vec<VisibleRow>,
) {
    let Some(entries) = children.get(dir) else {
        return;
    };
    for entry in entries {
        let is_expanded = entry.is_dir && expanded.contains(&entry.path);
        out.push(VisibleRow {
            label: entry.name.clone(),
            path: entry.path.clone(),
            is_dir: entry.is_dir,
            depth,
            expanded: is_expanded,
        });
        if is_expanded {
            append_tree_rows(&entry.path, depth + 1, children, expanded, out);
        }
    }
}

fn collect_filtered_loaded(
    root: &Path,
    dir: &Path,
    children: &HashMap<PathBuf, Vec<FileEntry>>,
    query_lower: &str,
    out: &mut Vec<VisibleRow>,
) {
    let Some(entries) = children.get(dir) else {
        return;
    };
    for entry in entries {
        if entry.is_dir {
            collect_filtered_loaded(root, &entry.path, children, query_lower, out);
        } else {
            let rel = entry
                .path
                .strip_prefix(root)
                .unwrap_or(&entry.path)
                .to_string_lossy()
                .replace('\\', "/");
            if rel.to_ascii_lowercase().contains(query_lower) {
                out.push(VisibleRow {
                    label: rel,
                    path: entry.path.clone(),
                    is_dir: false,
                    depth: 0,
                    expanded: false,
                });
            }
        }
    }
}

fn read_dir_entries(dir: &Path) -> Vec<FileEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for item in rd.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if should_skip_entry(&name) {
            continue;
        }
        let path = item.path();
        let is_dir = item.file_type().map(|t| t.is_dir()).unwrap_or(false);
        entries.push(FileEntry { name, path, is_dir });
    }
    sort_entries(&mut entries);
    entries
}

fn sort_entries(entries: &mut [FileEntry]) {
    entries.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
}

fn collect_all_files(root: &Path, limit: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if out.len() >= limit {
            break;
        }
        let entries = read_dir_entries(&dir);
        let mut subdirs = Vec::new();
        for entry in entries {
            if entry.is_dir {
                subdirs.push(entry.path);
            } else {
                out.push(entry.path);
                if out.len() >= limit {
                    break;
                }
            }
        }
        // Push subdirs in reverse so alphabetical order is preserved.
        for sub in subdirs.into_iter().rev() {
            stack.push(sub);
        }
    }
    out
}
