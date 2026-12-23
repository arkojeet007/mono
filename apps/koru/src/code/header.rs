// SPDX-License-Identifier: MPL-2.0

//! **Koru Projects session chrome** for project `TabView::AiChat` and `TabView::Session`:
//! - Below the chat composer (`FOOTER_HEIGHT = 28`): quiet folder path and Git
//!   branch line aligned with the composer's centered column (`800px` max).
//! - Above the chat (only when a worktree has a pending unsent task,
//!   `BANNER_HEIGHT = 40`): the *Send task* confirmation banner (§7 step 4).
//!
//! Switching between Chat UI and Terminal UI lives in the tab right-click menu,
//! and the right-hand Files pane is toggled via `Ctrl+J` and the window header's
//! context-pane button.

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{icons, inspect, scene, theme};
use koru_session_protocol::{ProjectId, WorktreeStatus, WorktreeSummary};
use koru_ui::button::{ActionButton, ActionStyle};
use vello::Scene;
use vello::kurbo::Affine;
use winit::window::CursorIcon;

use crate::code::projection::format_head_label;

/// Height of the quiet folder + branch footer strip below the chat composer.
pub const FOOTER_HEIGHT: f32 = 28.0;

/// Height when the *Send task* pending-task banner is visible above the chat.
pub const BANNER_HEIGHT: f32 = 40.0;

/// Matches `koru-ai-ui`'s centered composer column (`CONTENT_MAX_W = 800.0`, `PAD = 16.0`).
const COMPOSER_COLUMN_MAX_W: f32 = 800.0;
const COMPOSER_COLUMN_PAD: f32 = 16.0;

/// Which surface currently hosts this header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionHeaderMode {
    Chat,
    Terminal,
}

/// Data the session header displays above a project's Chat or Terminal tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeHeaderData {
    pub mode: SessionHeaderMode,
    pub project_id: ProjectId,
    pub project_name: String,
    pub session_name: String,
    pub folder_path: String,
    pub worktree: Option<WorktreeSummary>,
    pub status: Option<WorktreeStatus>,
    /// True when `git fetch` failed at creation and Koru started from the local copy (C11).
    pub fetch_failed: bool,
    /// When the chat already had other messages, the original task waits here
    /// until the person clicks *Send task* (§7 step 4).
    pub pending_manual_task: Option<String>,
    /// Whether the right-hand Files explorer pane is currently open.
    pub files_pane_open: bool,
}

/// Actions emitted when the person clicks a control in the session chrome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeaderAction {
    SendPendingTask {
        project_id: ProjectId,
        worktree_path: String,
        task: String,
    },
    /// Open the worktree folder in the OS file manager (Explorer / Finder).
    OpenFolder { path: String },
}

/// Interactive state and cached hit rectangles for [`WorktreeHeaderData`].
pub struct WorktreeHeader {
    send_task_rect: Rect,
    hover_send_task: bool,
    folder_rect: Rect,
    hover_folder: bool,
}

impl Default for WorktreeHeader {
    fn default() -> Self {
        Self {
            send_task_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            hover_send_task: false,
            folder_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            hover_folder: false,
        }
    }
}

impl WorktreeHeader {
    /// Height reserved at the top of the tab (non-zero only when a pending manual
    /// task banner is visible).
    pub fn total_height(data: &WorktreeHeaderData) -> f32 {
        if data.pending_manual_task.is_some() {
            BANNER_HEIGHT
        } else {
            0.0
        }
    }

    /// Height reserved below the chat composer for the folder & branch strip.
    pub fn footer_height(data: &WorktreeHeaderData) -> f32 {
        match data.mode {
            SessionHeaderMode::Chat => FOOTER_HEIGHT,
            SessionHeaderMode::Terminal => 0.0,
        }
    }

    pub fn is_hovered(&self) -> bool {
        self.hover_send_task || self.hover_folder
    }

    pub fn cursor_icon(&self) -> CursorIcon {
        if self.is_hovered() {
            koru_ui::cursor::PRESS
        } else {
            CursorIcon::Default
        }
    }

    /// Draw the optional top pending-task manual send banner (§7 step 4).
    /// No-op when `data.pending_manual_task` is `None`.
    pub fn draw(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        rect: Rect,
        data: &WorktreeHeaderData,
    ) {
        let Some(task) = &data.pending_manual_task else {
            self.send_task_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
            return;
        };
        let p = theme::p();
        let lang = crate::format::lang();
        let pad_left = 16.0_f32;
        let pad_right = 12.0_f32;
        let banner = Rect::new(rect.x, rect.y, rect.w, BANNER_HEIGHT);

        let _scope = inspect::scope(
            "PendingTaskBanner",
            "surface",
            root,
            scene::rect(banner.x, banner.y, banner.w, banner.h),
            |r| {
                r.property("project", &data.project_name, "project name");
            },
        );

        scene::fill(
            scene_out,
            root,
            p.ground,
            &scene::rect(banner.x, banner.y, banner.w, banner.h),
        );
        scene::fill(
            scene_out,
            root,
            p.panel_border,
            &scene::rect(banner.x, banner.y + banner.h - 1.0, banner.w, 1.0),
        );

        let send_label = koru_i18n::code::t(lang, koru_i18n::code::Key::SendTask);
        let send_btn = ActionButton::new(send_label, ActionStyle::Primary, None);
        let sw = send_btn.width(engine);
        let sx = banner.x + banner.w - pad_right - sw;
        let sy = banner.y + (banner.h - ActionButton::H) * 0.5;
        self.send_task_rect = Rect::new(sx, sy, sw, ActionButton::H);
        send_btn.draw(
            scene_out,
            root,
            engine,
            self.send_task_rect,
            self.hover_send_task,
        );

        let preview = single_line_preview(task, 90);
        let prompt_text = format!(
            "{}: {preview}",
            koru_i18n::code::t(lang, koru_i18n::code::Key::PendingTaskLabel)
        );
        let layout = engine.simple_layout(&prompt_text, theme::role::meta());
        let ty = scene::centre_y_in(&layout, banner);
        scene::draw_layout(
            scene_out,
            root,
            &layout,
            banner.x + pad_left,
            ty,
            Some(p.text),
        );
    }

    /// Draw the quiet folder + Git branch strip directly beneath the chat composer.
    ///
    /// When `aligned_to_composer` is true, `rect` is already positioned and sized
    /// directly under the composer box; otherwise it centers inside `rect`.
    pub fn draw_composer_footer(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        rect: Rect,
        aligned_to_composer: bool,
        data: &WorktreeHeaderData,
    ) {
        if rect.h <= 0.0 || rect.w <= 0.0 {
            self.folder_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
            return;
        }
        let p = theme::p();
        let (col_x, col_w) = if aligned_to_composer {
            (rect.x, rect.w)
        } else {
            let w = (rect.w - COMPOSER_COLUMN_PAD * 2.0)
                .max(1.0)
                .min(COMPOSER_COLUMN_MAX_W);
            (rect.x + (rect.w - w) * 0.5, w)
        };
        let max_x = col_x + col_w;
        let bar = Rect::new(col_x, rect.y, col_w, rect.h);

        let branch_label = data
            .worktree
            .as_ref()
            .map(|w| format_head_label(&w.head))
            .filter(|b| !b.is_empty());

        let _scope = inspect::scope(
            "ChatComposerFooter",
            "surface",
            root,
            scene::rect(bar.x, bar.y, bar.w, bar.h),
            |r| {
                r.property("folder", &data.folder_path, "working folder");
                if let Some(ref b) = branch_label {
                    r.property("branch", b, "git branch");
                }
            },
        );

        // Reserve space for the branch indicator on the right of the folder path if present.
        let branch_ico = branch_label
            .as_ref()
            .map(|_| engine.icon_layout(icons::GIT_BRANCH, 13.0));
        let branch_layout = branch_label
            .as_ref()
            .map(|b| engine.simple_layout(b, theme::role::meta()));
        let branch_total_w = match (&branch_ico, &branch_layout) {
            (Some(ico), Some(lbl)) => 14.0 + ico.width() + 5.0 + lbl.width(),
            _ => 0.0,
        };

        let folder_ico = engine.icon_layout(icons::FOLDER, 13.0);
        let raw_folder = short_folder_display(&data.folder_path, &data.project_name);
        let capped_folder = abbreviate_middle(&raw_folder, FOLDER_MAX_CHARS);
        let pill_pad_x = 6.0_f32;
        let folder_start_x = col_x;
        let text_start_x = folder_start_x + pill_pad_x + folder_ico.width() + 5.0;
        let folder_max_w = (max_x - text_start_x - pill_pad_x - branch_total_w - 4.0).max(40.0);
        let elided_folder = engine.elided(&capped_folder, theme::role::meta(), folder_max_w);
        let folder_layout = engine.simple_layout(&elided_folder, theme::role::meta());
        let folder_pill_w =
            pill_pad_x + folder_ico.width() + 5.0 + folder_layout.width() + pill_pad_x;
        let folder_pill_h = (bar.h - 4.0).max(18.0);
        let folder_pill = Rect::new(
            folder_start_x,
            bar.y + (bar.h - folder_pill_h) * 0.5,
            folder_pill_w,
            folder_pill_h,
        );
        self.folder_rect = if !data.folder_path.is_empty() {
            folder_pill
        } else {
            Rect::new(0.0, 0.0, 0.0, 0.0)
        };
        if self.hover_folder && !data.folder_path.is_empty() {
            scene::fill(
                scene_out,
                root,
                p.hover_tint,
                &scene::rrect(
                    folder_pill.x,
                    folder_pill.y,
                    folder_pill.w,
                    folder_pill.h,
                    4.0,
                ),
            );
        }
        let folder_color = if self.hover_folder && !data.folder_path.is_empty() {
            p.text
        } else {
            p.text_dim
        };
        let fiy = scene::centre_y_in(&folder_ico, bar);
        scene::draw_layout(
            scene_out,
            root,
            &folder_ico,
            folder_start_x + pill_pad_x,
            fiy,
            Some(folder_color),
        );
        let fly = scene::centre_y_in(&folder_layout, bar);
        scene::draw_layout(
            scene_out,
            root,
            &folder_layout,
            text_start_x,
            fly,
            Some(folder_color),
        );
        let mut x = folder_pill.x + folder_pill.w;

        if let (Some(ico), Some(lbl)) = (branch_ico, branch_layout) {
            x += 10.0;
            if x + ico.width() + 5.0 + lbl.width() <= max_x {
                let biy = scene::centre_y_in(&ico, bar);
                let bly = scene::centre_y_in(&lbl, bar);
                scene::draw_layout(scene_out, root, &ico, x, biy, Some(p.text_dim));
                scene::draw_layout(
                    scene_out,
                    root,
                    &lbl,
                    x + ico.width() + 5.0,
                    bly,
                    Some(p.text_dim),
                );
            }
        }
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) -> bool {
        let next_send = self.send_task_rect.contains(x, y);
        let next_folder = self.folder_rect.contains(x, y);
        let changed = self.hover_send_task != next_send || self.hover_folder != next_folder;
        self.hover_send_task = next_send;
        self.hover_folder = next_folder;
        changed
    }

    pub fn pointer_press(
        &mut self,
        x: f32,
        y: f32,
        data: &WorktreeHeaderData,
    ) -> Option<HeaderAction> {
        if self.send_task_rect.contains(x, y)
            && let Some(task) = &data.pending_manual_task
        {
            return Some(HeaderAction::SendPendingTask {
                project_id: data.project_id,
                worktree_path: data.folder_path.clone(),
                task: task.clone(),
            });
        }
        if self.folder_rect.contains(x, y) && !data.folder_path.is_empty() {
            return Some(HeaderAction::OpenFolder {
                path: data.folder_path.clone(),
            });
        }
        None
    }
}

/// Maximum character length for the displayed worktree folder path (`A…B`).
const FOLDER_MAX_CHARS: usize = 20;

/// Shorten `text` in the middle as `start…end` when longer than `max_chars`,
/// keeping the beginning and the trailing folder name visible.
pub(crate) fn abbreviate_middle(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 3 {
        return text.to_owned();
    }
    let keep = max_chars - 1;
    let head = keep / 3;
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

fn short_folder_display(folder_path: &str, fallback_project: &str) -> String {
    if folder_path.is_empty() {
        return fallback_project.to_owned();
    }
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from);
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let path = std::path::Path::new(folder_path);
    if let Some(h) = home
        && let Ok(rel) = path.strip_prefix(&h)
    {
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.is_empty() {
            return "~".to_owned();
        }
        return format!("~/{rel_str}");
    }
    folder_path.replace('\\', "/")
}

fn single_line_preview(text: &str, max_chars: usize) -> String {
    let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (i, ch) in clean.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}
