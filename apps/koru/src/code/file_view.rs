// SPDX-License-Identifier: MPL-2.0

//! Lightweight read-only code/text file preview tab (`TabView::CodeFile`),
//! opened when clicking a file in the Koru Projects [`FilesPane`].
//!
//! Reads up to 512 KiB off-thread so large files never block the window thread,
//! shapes only the visible line slice per frame (`O(visible_lines)`), and shows
//! a clean notice with *Show in folder* for binary files.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use koru_core::schema::WorkspaceDoc;
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{inspect, scene, theme};
use koru_ui::button::{ActionButton, ActionStyle};
use koru_workspace::Workspace;
use koru_workspace_host::View;
use koru_workspace_host::app::Wake;
use vello::Scene;
use vello::kurbo::{Affine, RoundedRect};
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState};
use winit::window::CursorIcon;

use crate::code::files_pane::file_icon_for_name;

const HEADER_H: f32 = 44.0;
const GUTTER_W: f32 = 54.0;
const LINE_H: f32 = 20.0;
const MAX_PREVIEW_BYTES: usize = 512 * 1024;

enum LoadedFile {
    Loading,
    Text { lines: Vec<String>, truncated: bool },
    Binary { size_bytes: u64 },
    Error(String),
}

/// Read-only preview tab for a single file on disk.
pub struct CodeFileView {
    path: PathBuf,
    display_name: String,
    parent_label: String,
    engine: TextEngine,
    viewport: (f32, f32),
    scroll_y: f32,
    content: LoadedFile,
    rx: Option<mpsc::Receiver<LoadedFile>>,
    reveal_rect: Rect,
    hover_reveal: bool,
}

impl CodeFileView {
    pub fn open(path: PathBuf, wake: Option<winit::event_loop::EventLoopProxy<Wake>>) -> Self {
        let display_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let parent_label = path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();

        let (tx, rx) = mpsc::channel();
        let path_bg = path.clone();
        std::thread::Builder::new()
            .name("koru-code-file-read".into())
            .spawn(move || {
                let loaded = read_file_preview(&path_bg);
                let _ = tx.send(loaded);
                if let Some(proxy) = wake {
                    let _ = proxy.send_event(Wake::Session);
                }
            })
            .ok();

        Self {
            path,
            display_name,
            parent_label,
            engine: TextEngine::new(),
            viewport: (0.0, 0.0),
            scroll_y: 0.0,
            content: LoadedFile::Loading,
            rx: Some(rx),
            reveal_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            hover_reveal: false,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn title(&self) -> &str {
        &self.display_name
    }

    pub fn poll(&mut self) -> bool {
        let Some(rx) = self.rx.as_ref() else {
            return false;
        };
        match rx.try_recv() {
            Ok(loaded) => {
                self.content = loaded;
                self.rx = None;
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
                false
            }
        }
    }

    fn clamp_scroll(&mut self) {
        let body_h = (self.viewport.1 - HEADER_H).max(0.0);
        let content_h = match &self.content {
            LoadedFile::Text { lines, truncated } => {
                (lines.len() as f32 + if *truncated { 2.0 } else { 0.0 }) * LINE_H + 24.0
            }
            _ => 0.0,
        };
        let max_scroll = (content_h - body_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }
}

impl View for CodeFileView {
    fn key(
        &mut self,
        _ws: &mut WorkspaceDoc,
        _key: &Key,
        _text: Option<&str>,
        _mods: ModifiersState,
    ) -> bool {
        false
    }

    fn mouse_down(&mut self, _ws: &mut WorkspaceDoc, x: f32, y: f32, _ctrl: bool) -> bool {
        if self.reveal_rect.contains(x, y) {
            let _ = koru_workspace_host::reveal::reveal(&self.path);
            return true;
        }
        false
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        let next = self.reveal_rect.contains(x, y);
        if next != self.hover_reveal {
            self.hover_reveal = next;
            true
        } else {
            false
        }
    }

    fn mouse_up(&mut self, _ws: &mut WorkspaceDoc) -> bool {
        false
    }

    fn mouse_double_click(&mut self, _ws: &WorkspaceDoc, _x: f32, _y: f32) -> bool {
        false
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => -y * LINE_H * 3.0,
            MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
        };
        self.scroll_y += dy;
        self.clamp_scroll();
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = (w, h);
        self.clamp_scroll();
    }

    fn cursor_icon(&self) -> CursorIcon {
        if self.hover_reveal {
            koru_ui::cursor::PRESS
        } else {
            CursorIcon::Default
        }
    }

    fn adopt(&mut self, _ws: &WorkspaceDoc) {}

    fn reseat(&mut self, _ws: &WorkspaceDoc) {}

    fn invalidate(&mut self) {}

    fn maintain(&mut self, _ws: &mut WorkspaceDoc, _now: std::time::Instant) -> bool {
        self.poll()
    }

    fn draw(
        &mut self,
        scene_out: &mut Scene,
        _workspace: &Workspace,
        _images: &koru_draw::ImageCache,
        root: Affine,
        _caret_on: bool,
        _pointer: (f32, f32),
    ) {
        self.poll();
        let p = theme::p();
        let (vw, vh) = self.viewport;
        let _scope = inspect::scope(
            "CodeFileView",
            "surface",
            root,
            scene::rect(0.0, 0.0, vw, vh),
            |r| {
                r.property("file", &self.display_name, "previewed file");
            },
        );

        scene::fill(scene_out, root, p.bg, &scene::rect(0.0, 0.0, vw, vh));

        // Header bar (h = 44)
        let header = Rect::new(0.0, 0.0, vw, HEADER_H);
        scene::fill(
            scene_out,
            root,
            p.panel_border,
            &scene::rect(0.0, HEADER_H - 1.0, vw, 1.0),
        );

        let reveal_btn = ActionButton::new("Show in folder", ActionStyle::Secondary, None);
        let rw = reveal_btn.width(&mut self.engine);
        let reveal_rect = Rect::new(
            (vw - 12.0 - rw).max(16.0),
            (HEADER_H - ActionButton::H) * 0.5,
            rw,
            ActionButton::H,
        );
        self.reveal_rect = reveal_rect;
        reveal_btn.draw(
            scene_out,
            root,
            &mut self.engine,
            reveal_rect,
            self.hover_reveal,
        );

        let mut x = 16.0_f32;
        let max_x = (reveal_rect.x - 12.0).max(x);
        let ico = self
            .engine
            .icon_layout(file_icon_for_name(&self.display_name), 16.0);
        let iy = scene::centre_y_in(&ico, header);
        scene::draw_layout(scene_out, root, &ico, x, iy, Some(p.text_dim));
        x += ico.width() + 8.0;

        let title = self.engine.simple_layout(
            &self.display_name,
            theme::role::ui().with_weight(theme::FontWeight::SemiBold),
        );
        let ty = scene::centre_y_in(&title, header);
        scene::draw_layout(scene_out, root, &title, x, ty, Some(p.text));
        x += title.width() + 10.0;

        if !self.parent_label.is_empty() && x + 40.0 < max_x {
            let elided = self
                .engine
                .elided(&self.parent_label, theme::role::meta(), max_x - x);
            let parent = self.engine.simple_layout(&elided, theme::role::meta());
            let py = scene::centre_y_in(&parent, header);
            scene::draw_layout(scene_out, root, &parent, x, py, Some(p.text_dim));
        }

        // Body
        let body = Rect::new(0.0, HEADER_H, vw, (vh - HEADER_H).max(0.0));
        if body.h <= 0.0 {
            return;
        }

        match &self.content {
            LoadedFile::Loading => {
                let lbl = self.engine.simple_layout("Loading…", theme::role::row());
                scene::draw_layout(
                    scene_out,
                    root,
                    &lbl,
                    body.x + 24.0,
                    body.y + 24.0,
                    Some(p.text_dim),
                );
            }
            LoadedFile::Binary { size_bytes } => {
                let kb = (*size_bytes as f64 / 1024.0).max(0.1);
                let msg =
                    format!("Binary file ({kb:.1} KB) — preview is only shown for text files.");
                let lbl = self.engine.simple_layout_wrapped(
                    &msg,
                    theme::role::row(),
                    (body.w - 48.0).max(120.0),
                );
                scene::draw_layout(
                    scene_out,
                    root,
                    &lbl,
                    body.x + 24.0,
                    body.y + 28.0,
                    Some(p.text_dim),
                );
            }
            LoadedFile::Error(err) => {
                let err_copy = err.clone();
                let lbl = self.engine.simple_layout_wrapped(
                    &err_copy,
                    theme::role::row(),
                    (body.w - 48.0).max(120.0),
                );
                scene::draw_layout(
                    scene_out,
                    root,
                    &lbl,
                    body.x + 24.0,
                    body.y + 28.0,
                    Some(p.notice_fg),
                );
            }
            LoadedFile::Text { lines, truncated } => {
                let lines_len = lines.len();
                let truncated = *truncated;
                // Line number gutter background + divider
                scene::fill(
                    scene_out,
                    root,
                    p.ground,
                    &scene::rect(body.x, body.y, GUTTER_W, body.h),
                );
                scene::fill(
                    scene_out,
                    root,
                    p.panel_border,
                    &scene::rect(body.x + GUTTER_W, body.y, 1.0, body.h),
                );

                let clip = RoundedRect::new(
                    body.x as f64,
                    body.y as f64,
                    (body.x + body.w) as f64,
                    (body.y + body.h) as f64,
                    0.0,
                );
                scene_out.push_clip_layer(vello::peniko::Fill::NonZero, root, &clip);

                let top_pad = 10.0_f32;
                let first = ((self.scroll_y - top_pad) / LINE_H).floor().max(0.0) as usize;
                let count = (body.h / LINE_H).ceil() as usize + 2;
                let end = (first + count).min(lines_len);
                let code_stack = theme::code_stack();
                let code_x = body.x + GUTTER_W + 14.0;

                // Borrow lines by index through a local snapshot slice of visible lines
                let slice: Vec<String> = match &self.content {
                    LoadedFile::Text { lines, .. } => lines[first..end].to_vec(),
                    _ => Vec::new(),
                };

                for (offset, text_line) in slice.iter().enumerate() {
                    let line_idx = first + offset;
                    let ly = body.y + top_pad + line_idx as f32 * LINE_H - self.scroll_y;
                    let row_rect = Rect::new(body.x, ly, body.w, LINE_H);

                    let num_str = format!("{}", line_idx + 1);
                    let num_layout = self.engine.layout_in_stack(
                        &num_str,
                        code_stack,
                        theme::role::meta().metrics.size,
                        400.0,
                        None,
                    );
                    let nx = body.x + GUTTER_W - 10.0 - num_layout.width();
                    let ny = scene::centre_y_in(&num_layout, row_rect);
                    scene::draw_layout(scene_out, root, &num_layout, nx, ny, Some(p.text_dim));

                    if !text_line.is_empty() {
                        let line_layout = self.engine.layout_in_stack(
                            text_line,
                            code_stack,
                            theme::role::terminal().metrics.size,
                            400.0,
                            None,
                        );
                        let ty = scene::centre_y_in(&line_layout, row_rect);
                        scene::draw_layout(scene_out, root, &line_layout, code_x, ty, Some(p.text));
                    }
                }

                if truncated {
                    let ny = body.y + top_pad + lines_len as f32 * LINE_H - self.scroll_y + 8.0;
                    let note = self
                        .engine
                        .simple_layout("Preview truncated at 512 KB.", theme::role::meta());
                    scene::draw_layout(scene_out, root, &note, code_x, ny, Some(p.text_dim));
                }

                scene_out.pop_layer();
            }
        }
    }
}

fn read_file_preview(path: &Path) -> LoadedFile {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) => return LoadedFile::Error(format!("Could not read file: {e}")),
    };
    let total_size = meta.len();
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) => return LoadedFile::Error(format!("Could not open file: {e}")),
    };
    let mut buf = Vec::with_capacity((total_size as usize).min(MAX_PREVIEW_BYTES + 1));
    if let Err(e) = file
        .by_ref()
        .take((MAX_PREVIEW_BYTES + 1) as u64)
        .read_to_end(&mut buf)
    {
        return LoadedFile::Error(format!("Could not read file: {e}"));
    }
    let truncated = buf.len() > MAX_PREVIEW_BYTES;
    if truncated {
        buf.truncate(MAX_PREVIEW_BYTES);
    }
    if buf.contains(&0) {
        return LoadedFile::Binary {
            size_bytes: total_size,
        };
    }
    let text = match String::from_utf8(buf) {
        Ok(s) => s,
        Err(err) if truncated => String::from_utf8_lossy(err.as_bytes()).into_owned(),
        Err(_) => {
            return LoadedFile::Binary {
                size_bytes: total_size,
            };
        }
    };
    let lines = text
        .lines()
        .map(|l| l.replace('\t', "    "))
        .collect::<Vec<_>>();
    LoadedFile::Text { lines, truncated }
}
