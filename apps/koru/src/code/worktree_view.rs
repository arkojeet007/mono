// SPDX-License-Identifier: MPL-2.0

//! Full-tab **Worktree Overview** (`TabView::CodeWorktree`), matching Frames 5 & 6
//! of `koru-code-experience.pen`:
//!
//! - **Frame 5 (`Worktree · Sessions`)**: lists all running sessions (live Koru
//!   terminals + open Koru AI chats) with live state (`Needs you`, `Working`,
//!   `Idle`), and all ended/resumable sessions (`Ended — Pick up where the agent
//!   left off`) from Koru chats and external CLIs (Claude, Codex, Antigravity,
//!   OpenCode).
//! - **Frame 6 (`Worktree · No sessions`)**: empty placeholder with `+ New
//!   session`, a reusable `koru_ui::chip::Chip` quick-start agent bar (same
//!   chip contract as Settings → Agent Runtimes), and *Remove worktree…*.

use koru_core::schema::WorkspaceDoc;
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{icons, inspect, scene, theme};
use koru_session_protocol::ProjectId;
use koru_ui::button::{self, ButtonRole, draw_button_enabled};
use koru_ui::chip::Chip;
use koru_workspace::Workspace;
use koru_workspace_host::View;
use vello::Scene;
use vello::kurbo::{Affine, Circle, Line, Stroke};
use vello::peniko::Fill;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState};
use winit::window::CursorIcon;

use crate::code::agent_option::AgentOption;
use crate::code::agent_picker::draw_agent_mark;
use crate::code::sessions::{
    WorktreeSessionItem, WorktreeSessionTarget, format_relative_time, now_epoch_ms,
};

const HEADER_H: f32 = 44.0;
const OVERVIEW_MAX_W: f32 = 760.0;
const EMPTY_MAX_W: f32 = 460.0;
const SESSION_ROW_H: f32 = 56.0;
const CHIP_MARK_SLOT: f32 = 20.0;
const CHIP_MARK_SIZE: f32 = 14.0;

/// Live/ended state of a session inside a worktree.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum WorktreeSessionState {
    NeedsYou,
    Working,
    /// Work finished in a background session and has not been viewed yet.
    Done,
    #[default]
    Idle,
    Ended,
}

/// Derive the user-visible [`WorktreeSessionState`] for a Koru host session.
pub fn session_state_of(summary: &koru_session_protocol::SessionSummary) -> WorktreeSessionState {
    use koru_session_protocol::{AttentionReason, ManagedState, ProcessState};
    if matches!(
        summary.process,
        ProcessState::Exited { .. } | ProcessState::Failed { .. }
    ) {
        return WorktreeSessionState::Ended;
    }
    if summary.attention.requires_user
        || matches!(
            summary.managed,
            Some(ManagedState::WaitingForApproval | ManagedState::WaitingForInput)
        )
    {
        return WorktreeSessionState::NeedsYou;
    }
    if matches!(summary.managed, Some(ManagedState::Running))
        || summary.process == ProcessState::Starting
        || summary.raw_working
    {
        return WorktreeSessionState::Working;
    }
    if summary.attention.reason == Some(AttentionReason::Completed) {
        return WorktreeSessionState::Done;
    }
    WorktreeSessionState::Idle
}

/// Semantic accent color for completed background sessions (`Done`).
pub fn done_state_color() -> vello::peniko::Color {
    theme::accent_tone("green").map_or(theme::p().accent, |tone| tone.swatch)
}

/// Subtitle shown on an Ended session card row: `Provider · Surface`, or
/// `Provider · Surface · Account` when the agent has multiple accounts.
pub(crate) fn ended_session_subtitle(item: &WorktreeSessionItem) -> String {
    match item.account_label.as_deref() {
        Some(account) if !account.trim().is_empty() => format!(
            "{} · {} · {}",
            item.provider_label,
            item.surface_label,
            account.trim()
        ),
        _ => format!("{} · {}", item.provider_label, item.surface_label),
    }
}

/// Derive `(provider_id, provider_label)` compatible with `draw_agent_mark`
/// from a Koru host [`SessionSummary`].
pub fn provider_for_session_summary(
    summary: &koru_session_protocol::SessionSummary,
) -> (String, String) {
    let key = match &summary.profile {
        koru_session_protocol::SessionProfileKey::BuiltIn(k) => k.as_str().to_owned(),
        koru_session_protocol::SessionProfileKey::Custom(k) => k.to_string(),
    };
    let k = key.to_ascii_lowercase();
    if k.contains("claude") {
        ("agent-claude".to_owned(), "Claude".to_owned())
    } else if k.contains("codex") {
        ("agent-codex".to_owned(), "Codex".to_owned())
    } else if k.contains("antigravity") || k.contains("agy") {
        ("agent-antigravity".to_owned(), "Antigravity".to_owned())
    } else if k.contains("opencode") {
        ("agent-opencode".to_owned(), "OpenCode".to_owned())
    } else if k.contains("grok") {
        ("agent-grok".to_owned(), "Grok".to_owned())
    } else if k.contains("kimi") {
        ("agent-kimi".to_owned(), "Kimi".to_owned())
    } else if k.contains("copilot") {
        ("agent-copilot".to_owned(), "GitHub Copilot".to_owned())
    } else if k.contains("qwen") {
        ("agent-qwen".to_owned(), "Qwen Code".to_owned())
    } else if k.contains("gemini") {
        ("agent-gemini".to_owned(), "Gemini".to_owned())
    } else {
        let lower = summary.display_name.to_ascii_lowercase();
        if lower.contains("claude") {
            ("agent-claude".to_owned(), "Claude".to_owned())
        } else if lower.contains("codex") {
            ("agent-codex".to_owned(), "Codex".to_owned())
        } else if lower.contains("antigravity") || lower.contains("agy") {
            ("agent-antigravity".to_owned(), "Antigravity".to_owned())
        } else {
            ("terminal".to_owned(), "Terminal".to_owned())
        }
    }
}

/// One live session shown under **Running** in the Worktree Overview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningSessionRow {
    pub title: String,
    pub provider_id: String,
    pub provider_label: String,
    pub surface_label: String,
    pub detail: Option<String>,
    pub state: WorktreeSessionState,
    pub updated_at_ms: i64,
    pub target: WorktreeSessionTarget,
}

/// Authoritative snapshot pushed by `MainView` into [`WorktreeOverviewView`].
#[derive(Clone, Debug)]
pub struct WorktreeOverviewData {
    pub project_id: ProjectId,
    pub project_name: String,
    pub worktree_name: String,
    pub worktree_path: String,
    pub is_home: bool,
    pub can_remove: bool,
    pub diff_label: String,
    pub running: Vec<RunningSessionRow>,
    pub ended: Vec<WorktreeSessionItem>,
    pub loading_ended: bool,
    pub agents: Vec<AgentOption>,
}

/// User intent emitted by [`WorktreeOverviewView`] for `MainView` to carry out.
#[derive(Clone, Debug, PartialEq)]
pub enum WorktreeOverviewAction {
    NewSession {
        project_id: ProjectId,
        worktree_path: String,
        worktree_name: String,
        agent_id: Option<String>,
    },
    OpenMenu {
        project_id: ProjectId,
        worktree_path: String,
        /// View-local coordinates below the `⋯` button.
        at: (f32, f32),
    },
    OpenRunning {
        project_id: ProjectId,
        worktree_path: String,
        target: WorktreeSessionTarget,
    },
    ResumeEnded {
        project_id: ProjectId,
        worktree_path: String,
        item: WorktreeSessionItem,
    },
    RemoveWorktree {
        project_id: ProjectId,
        worktree_name: String,
        worktree_path: String,
    },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum HoverTarget {
    HeaderNewSession,
    HeaderMenu,
    EmptyNewSession,
    AgentChip(usize),
    RemoveLink,
    RunningRow(usize),
    EndedRow(usize),
}

pub struct WorktreeOverviewView {
    data: WorktreeOverviewData,
    engine: TextEngine,
    viewport: (f32, f32),
    scroll_y: f32,
    content_h: f32,
    hover: Option<HoverTarget>,
    pending_action: Option<WorktreeOverviewAction>,

    // Laid-out hit rects (view-local coordinates).
    header_new_rect: Rect,
    header_menu_rect: Rect,
    empty_new_rect: Rect,
    agent_chip_rects: Vec<(usize, Rect)>,
    remove_link_rect: Rect,
    running_row_rects: Vec<(usize, Rect)>,
    ended_row_rects: Vec<(usize, Rect)>,
}

impl WorktreeOverviewView {
    pub fn new(data: WorktreeOverviewData) -> Self {
        Self {
            data,
            engine: TextEngine::new(),
            viewport: (0.0, 0.0),
            scroll_y: 0.0,
            content_h: 0.0,
            hover: None,
            pending_action: None,
            header_new_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            header_menu_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            empty_new_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            agent_chip_rects: Vec::new(),
            remove_link_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            running_row_rects: Vec::new(),
            ended_row_rects: Vec::new(),
        }
    }

    pub fn project_id(&self) -> ProjectId {
        self.data.project_id
    }

    pub fn worktree_path(&self) -> &str {
        &self.data.worktree_path
    }

    pub fn update_data(&mut self, data: WorktreeOverviewData) -> bool {
        let same = self.data.project_id == data.project_id
            && self.data.project_name == data.project_name
            && self.data.worktree_name == data.worktree_name
            && self.data.worktree_path == data.worktree_path
            && self.data.is_home == data.is_home
            && self.data.can_remove == data.can_remove
            && self.data.diff_label == data.diff_label
            && self.data.running == data.running
            && self.data.ended == data.ended
            && self.data.loading_ended == data.loading_ended
            && self.data.agents == data.agents;
        if same {
            return false;
        }
        self.data = data;
        self.clamp_scroll();
        true
    }

    pub fn take_action(&mut self) -> Option<WorktreeOverviewAction> {
        self.pending_action.take()
    }

    fn clamp_scroll(&mut self) {
        let body_h = (self.viewport.1 - HEADER_H).max(0.0);
        let max_scroll = (self.content_h - body_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<HoverTarget> {
        if self.header_new_rect.contains(x, y) {
            return Some(HoverTarget::HeaderNewSession);
        }
        if self.header_menu_rect.contains(x, y) {
            return Some(HoverTarget::HeaderMenu);
        }
        if y < HEADER_H {
            return None;
        }
        if self.empty_new_rect.contains(x, y) {
            return Some(HoverTarget::EmptyNewSession);
        }
        if let Some((idx, _)) = self.agent_chip_rects.iter().find(|(_, r)| r.contains(x, y)) {
            return Some(HoverTarget::AgentChip(*idx));
        }
        if self.remove_link_rect.contains(x, y) {
            return Some(HoverTarget::RemoveLink);
        }
        if let Some((idx, _)) = self
            .running_row_rects
            .iter()
            .find(|(_, r)| r.contains(x, y))
        {
            return Some(HoverTarget::RunningRow(*idx));
        }
        if let Some((idx, _)) = self.ended_row_rects.iter().find(|(_, r)| r.contains(x, y)) {
            return Some(HoverTarget::EndedRow(*idx));
        }
        None
    }

    fn draw_header(&mut self, scene_out: &mut Scene, root: Affine, w: f32) {
        let p = theme::p();
        let _scope = inspect::scope(
            "WorktreeOverviewHeader",
            "container",
            root,
            scene::rect(0.0, 0.0, w, HEADER_H),
            |r| {
                r.property("project", &self.data.project_name, "project");
                r.property("worktree", &self.data.worktree_name, "worktree");
            },
        );
        scene::fill(scene_out, root, p.bg, &scene::rect(0.0, 0.0, w, HEADER_H));
        scene::stroke(
            scene_out,
            root,
            p.panel_border,
            1.0,
            &Line::new(
                (0.0, HEADER_H as f64 - 0.5),
                (w as f64, HEADER_H as f64 - 0.5),
            ),
        );

        // Right-side controls first so left breadcrumb knows its max width.
        let menu_size = 28.0;
        let menu_x = (w - 12.0 - menu_size).max(16.0);
        let btn_y = (HEADER_H - 28.0) * 0.5;
        self.header_menu_rect = Rect::new(menu_x, btn_y, menu_size, menu_size);

        let new_label = "+ New session";
        let new_w = button::button_width(&mut self.engine, new_label).max(114.0);
        let new_x = (menu_x - 8.0 - new_w).max(16.0);
        self.header_new_rect = Rect::new(new_x, btn_y, new_w, 28.0);

        draw_button_enabled(
            scene_out,
            root,
            &mut self.engine,
            self.header_new_rect,
            new_label,
            ButtonRole::Primary,
            self.hover == Some(HoverTarget::HeaderNewSession),
            false,
            true,
        );
        if self.hover == Some(HoverTarget::HeaderMenu) {
            scene::fill(
                scene_out,
                root,
                p.hover_tint,
                &scene::rrect(
                    self.header_menu_rect.x,
                    self.header_menu_rect.y,
                    self.header_menu_rect.w,
                    self.header_menu_rect.h,
                    6.0,
                ),
            );
        }
        let dots = self.engine.icon_layout(icons::DOTS_THREE, 16.0);
        let dx = self.header_menu_rect.x + (self.header_menu_rect.w - dots.width()) * 0.5;
        let dy = scene::centre_y_in(&dots, self.header_menu_rect);
        scene::draw_layout(scene_out, root, &dots, dx, dy, Some(p.text));

        // Left breadcrumb: [folder] project / [branch|house] worktree [diff chip] [This PC chip]
        let left_limit = (new_x - 12.0).max(80.0);
        let mut x = 16.0;
        let row_rect = Rect::new(0.0, 0.0, w, HEADER_H);

        let proj_ico = self.engine.icon_layout(icons::FOLDER, 15.0);
        scene::draw_layout(
            scene_out,
            root,
            &proj_ico,
            x,
            scene::centre_y_in(&proj_ico, row_rect),
            Some(p.text_dim),
        );
        x += proj_ico.width() + 7.0;

        let proj_text = self.engine.elided(
            &self.data.project_name,
            theme::role::ui(),
            (left_limit - x).max(40.0),
        );
        let proj_l = self.engine.simple_layout(&proj_text, theme::role::ui());
        scene::draw_layout(
            scene_out,
            root,
            &proj_l,
            x,
            scene::centre_y_in(&proj_l, row_rect),
            Some(p.text),
        );
        x += proj_l.width() + 8.0;

        if x + 40.0 < left_limit {
            let slash = self.engine.simple_layout("/", theme::role::ui());
            scene::draw_layout(
                scene_out,
                root,
                &slash,
                x,
                scene::centre_y_in(&slash, row_rect),
                Some(p.text_dim),
            );
            x += slash.width() + 8.0;

            let wt_glyph = if self.data.is_home {
                icons::HOUSE
            } else {
                icons::GIT_BRANCH
            };
            let wt_ico = self.engine.icon_layout(wt_glyph, 14.0);
            scene::draw_layout(
                scene_out,
                root,
                &wt_ico,
                x,
                scene::centre_y_in(&wt_ico, row_rect),
                Some(p.text),
            );
            x += wt_ico.width() + 6.0;

            let wt_max = (left_limit - x).max(40.0);
            let wt_fit = self
                .engine
                .elided(&self.data.worktree_name, theme::role::ui(), wt_max);
            let wt_l = self.engine.simple_layout(&wt_fit, theme::role::ui());
            scene::draw_layout(
                scene_out,
                root,
                &wt_l,
                x,
                scene::centre_y_in(&wt_l, row_rect),
                Some(p.text),
            );
            x += wt_l.width() + 10.0;
        }

        // Diff chip (+128 −12 / No changes)
        if !self.data.diff_label.is_empty() {
            let diff_l = self
                .engine
                .simple_layout(&self.data.diff_label, theme::role::meta());
            let chip_w = diff_l.width() + 16.0;
            if x + chip_w <= left_limit {
                let chip_h = 22.0;
                let chip_r = Rect::new(x, (HEADER_H - chip_h) * 0.5, chip_w, chip_h);
                scene::fill(
                    scene_out,
                    root,
                    p.ground,
                    &scene::rrect(chip_r.x, chip_r.y, chip_r.w, chip_r.h, 4.0),
                );
                scene::draw_layout(
                    scene_out,
                    root,
                    &diff_l,
                    chip_r.x + 8.0,
                    scene::centre_y_in(&diff_l, chip_r),
                    Some(p.text_dim),
                );
                x += chip_w + 8.0;
            }
        }

        // "This PC" chip
        let pc_ico = self.engine.icon_layout(icons::DESKTOP, 13.0);
        let pc_l = self.engine.simple_layout("This PC", theme::role::meta());
        let pc_w = pc_ico.width() + 5.0 + pc_l.width() + 16.0;
        if x + pc_w <= left_limit {
            let chip_h = 22.0;
            let chip_r = Rect::new(x, (HEADER_H - chip_h) * 0.5, pc_w, chip_h);
            scene::fill(
                scene_out,
                root,
                p.ground,
                &scene::rrect(chip_r.x, chip_r.y, chip_r.w, chip_r.h, 4.0),
            );
            scene::draw_layout(
                scene_out,
                root,
                &pc_ico,
                chip_r.x + 8.0,
                scene::centre_y_in(&pc_ico, chip_r),
                Some(p.text_dim),
            );
            scene::draw_layout(
                scene_out,
                root,
                &pc_l,
                chip_r.x + 8.0 + pc_ico.width() + 5.0,
                scene::centre_y_in(&pc_l, chip_r),
                Some(p.text_dim),
            );
        }
    }

    fn draw_empty_state(&mut self, scene_out: &mut Scene, root: Affine, body: Rect) {
        let p = theme::p();
        let col_w = EMPTY_MAX_W.min((body.w - 48.0).max(260.0));
        let col_x = body.x + (body.w - col_w) * 0.5;

        // Pre-measure agent chips using the shared `koru_ui::chip::Chip` contract
        // (same layout & styling as Settings → Agent Runtimes).
        let chip_rows = self.layout_agent_chips(col_x, 0.0, col_w);
        let chips_h = chip_rows
            .iter()
            .map(|(_, r)| r.y + r.h)
            .fold(0.0f32, f32::max);

        let desc = if self.data.diff_label == "No changes" || self.data.diff_label.is_empty() {
            format!(
                "Start an agent here, in chat or in a terminal. It works on branch {}, which has no changes yet.",
                self.data.worktree_name
            )
        } else {
            format!(
                "Start an agent here, in chat or in a terminal. It works on branch {} ({}).",
                self.data.worktree_name, self.data.diff_label
            )
        };
        let heading_l = self
            .engine
            .simple_layout("No sessions in this worktree", theme::role::title());
        let desc_l = self
            .engine
            .simple_layout_wrapped_centered(&desc, theme::role::ui(), col_w);

        let mut total_h = 48.0 + 18.0 + heading_l.height() + 8.0 + desc_l.height() + 22.0 + 32.0;
        if !chip_rows.is_empty() {
            total_h += 22.0 + 18.0 + 10.0 + chips_h;
        }
        if self.data.can_remove {
            total_h += 24.0 + 1.0 + 18.0 + 20.0;
        }
        self.content_h = total_h + 64.0;

        let start_y = (body.y + (body.h - total_h) * 0.42).max(body.y + 32.0) - self.scroll_y;
        let mut y = start_y;

        let _scope = inspect::scope(
            "WorktreeEmptyState",
            "container",
            root,
            scene::rect(col_x, start_y, col_w, total_h),
            |r| {
                r.property("worktree", &self.data.worktree_name, "worktree");
            },
        );

        // 48×48 rounded icon tile
        let tile = Rect::new(col_x + (col_w - 48.0) * 0.5, y, 48.0, 48.0);
        scene::fill(
            scene_out,
            root,
            p.ground,
            &scene::rrect(tile.x, tile.y, tile.w, tile.h, 12.0),
        );
        let ico = self.engine.icon_layout(icons::CHATS_CIRCLE, 24.0);
        scene::draw_layout(
            scene_out,
            root,
            &ico,
            tile.x + (tile.w - ico.width()) * 0.5,
            scene::centre_y_in(&ico, tile),
            Some(p.text_dim),
        );
        y += 48.0 + 18.0;

        // Heading
        scene::draw_layout(
            scene_out,
            root,
            &heading_l,
            col_x + (col_w - heading_l.width()) * 0.5,
            y,
            Some(p.text),
        );
        y += heading_l.height() + 8.0;

        // Subtitle
        scene::draw_layout(scene_out, root, &desc_l, col_x, y, Some(p.text_dim));
        y += desc_l.height() + 22.0;

        // Primary "+ New session" button
        let new_label = "+ New session";
        let btn_w = button::button_width(&mut self.engine, new_label).max(126.0);
        let btn_r = Rect::new(col_x + (col_w - btn_w) * 0.5, y, btn_w, 32.0);
        self.empty_new_rect = btn_r;
        draw_button_enabled(
            scene_out,
            root,
            &mut self.engine,
            btn_r,
            new_label,
            ButtonRole::Primary,
            self.hover == Some(HoverTarget::EmptyNewSession),
            false,
            true,
        );
        y += 32.0;

        // "Or start with" + reusable `koru_ui::chip::Chip` agent chips
        if !chip_rows.is_empty() {
            y += 22.0;
            let or_l = self
                .engine
                .simple_layout("Or start with", theme::role::meta());
            scene::draw_layout(
                scene_out,
                root,
                &or_l,
                col_x + (col_w - or_l.width()) * 0.5,
                y,
                Some(p.text_dim),
            );
            y += or_l.height() + 10.0;

            let positioned = self.layout_agent_chips(col_x, y, col_w);
            self.agent_chip_rects = positioned.clone();
            for (idx, rect) in positioned {
                let agent = &self.data.agents[idx];
                let chip = Chip::new(&agent.label, false).leading(CHIP_MARK_SLOT);
                let hovered = self.hover == Some(HoverTarget::AgentChip(idx));
                chip.draw(scene_out, root, &mut self.engine, rect, hovered, false);
                let lead = chip.leading_rect(rect);
                let mark_box = Rect::new(
                    lead.x,
                    lead.y + (lead.h - CHIP_MARK_SIZE) * 0.5,
                    CHIP_MARK_SIZE,
                    CHIP_MARK_SIZE,
                );
                draw_agent_mark(
                    scene_out,
                    root,
                    &mut self.engine,
                    &agent.id,
                    mark_box,
                    if hovered { p.text } else { p.text_dim },
                );
            }
            y += chips_h;
        }

        // "Done with this worktree? Remove worktree…"
        if self.data.can_remove {
            y += 24.0;
            scene::stroke(
                scene_out,
                root,
                p.panel_border,
                1.0,
                &Line::new((col_x as f64, y as f64), ((col_x + col_w) as f64, y as f64)),
            );
            y += 18.0;
            let q_l = self
                .engine
                .simple_layout("Done with this worktree?", theme::role::ui());
            let link_l = self
                .engine
                .simple_layout("Remove worktree…", theme::role::ui());
            let row_w = q_l.width() + 6.0 + link_l.width();
            let rx = col_x + (col_w - row_w) * 0.5;
            scene::draw_layout(scene_out, root, &q_l, rx, y, Some(p.text_dim));
            let lx = rx + q_l.width() + 6.0;
            let link_color = if self.hover == Some(HoverTarget::RemoveLink) {
                p.close_hover
            } else {
                p.close_hover
            };
            scene::draw_layout(scene_out, root, &link_l, lx, y, Some(link_color));
            self.remove_link_rect = Rect::new(
                lx - 4.0,
                y - 3.0,
                link_l.width() + 8.0,
                link_l.height() + 6.0,
            );
        }
    }

    /// Arrange enabled agents as centered wrapping `koru_ui::chip::Chip` rows.
    fn layout_agent_chips(&mut self, col_x: f32, top_y: f32, col_w: f32) -> Vec<(usize, Rect)> {
        let mut rows: Vec<Vec<(usize, f32)>> = Vec::new();
        let mut current: Vec<(usize, f32)> = Vec::new();
        let mut cur_w = 0.0f32;
        for (idx, agent) in self.data.agents.iter().enumerate() {
            if !agent.ready {
                continue;
            }
            let w = Chip::new(&agent.label, false)
                .leading(CHIP_MARK_SLOT)
                .width(&mut self.engine)
                .max(koru_ui::chip::MIN_W);
            let next_w = if current.is_empty() {
                w
            } else {
                cur_w + koru_ui::chip::GAP + w
            };
            if !current.is_empty() && next_w > col_w {
                rows.push(std::mem::take(&mut current));
                cur_w = w;
            } else {
                cur_w = next_w;
            }
            current.push((idx, w));
        }
        if !current.is_empty() {
            rows.push(current);
        }
        let mut out = Vec::new();
        let mut y = top_y;
        for row in rows {
            let total_w: f32 = row.iter().map(|(_, w)| *w).sum::<f32>()
                + row.len().saturating_sub(1) as f32 * koru_ui::chip::GAP;
            let mut x = col_x + (col_w - total_w) * 0.5;
            for (idx, w) in row {
                out.push((idx, Rect::new(x, y, w, Chip::H)));
                x += w + koru_ui::chip::GAP;
            }
            y += Chip::H + koru_ui::chip::GAP;
        }
        out
    }

    fn draw_sessions_list(&mut self, scene_out: &mut Scene, root: Affine, body: Rect) {
        let p = theme::p();
        let now_ms = now_epoch_ms();
        let col_w = OVERVIEW_MAX_W.min((body.w - 48.0).max(320.0));
        let col_x = body.x + (body.w - col_w) * 0.5;
        let mut y = body.y + 32.0 - self.scroll_y;
        let top_y = y;

        let total = self.data.running.len() + self.data.ended.len();
        let heading = if total == 1 {
            "1 session in this worktree".to_owned()
        } else {
            format!("{total} sessions in this worktree")
        };
        let heading_l = self.engine.simple_layout(&heading, theme::role::title());
        scene::draw_layout(scene_out, root, &heading_l, col_x, y, Some(p.text));
        y += heading_l.height() + 10.0;

        // Status summary strip
        let needs_you = self
            .data
            .running
            .iter()
            .filter(|s| s.state == WorktreeSessionState::NeedsYou)
            .count();
        let working = self
            .data
            .running
            .iter()
            .filter(|s| s.state == WorktreeSessionState::Working)
            .count();
        let done = self
            .data
            .running
            .iter()
            .filter(|s| s.state == WorktreeSessionState::Done)
            .count();
        let idle = self
            .data
            .running
            .iter()
            .filter(|s| s.state == WorktreeSessionState::Idle)
            .count();
        let ended = self.data.ended.len();

        let mut sx = col_x;
        let strip_h = 20.0;
        let strip_r = Rect::new(col_x, y, col_w, strip_h);
        if needs_you > 0 {
            sx = self.draw_summary_stat(
                scene_out,
                root,
                sx,
                strip_r,
                WorktreeSessionState::NeedsYou,
                &format!("{needs_you} needs you"),
                p.notice_fg,
            );
        }
        if working > 0 {
            sx = self.draw_summary_stat(
                scene_out,
                root,
                sx,
                strip_r,
                WorktreeSessionState::Working,
                &format!("{working} working"),
                p.text_dim,
            );
        }
        if done > 0 {
            sx = self.draw_summary_stat(
                scene_out,
                root,
                sx,
                strip_r,
                WorktreeSessionState::Done,
                &format!("{done} done"),
                done_state_color(),
            );
        }
        if idle > 0 {
            sx = self.draw_summary_stat(
                scene_out,
                root,
                sx,
                strip_r,
                WorktreeSessionState::Idle,
                &format!("{idle} idle"),
                p.text_dim,
            );
        }
        if ended > 0 && self.data.running.is_empty() {
            let _ = self.draw_summary_stat(
                scene_out,
                root,
                sx,
                strip_r,
                WorktreeSessionState::Ended,
                &format!("{ended} ended"),
                p.text_dim,
            );
        }
        y += strip_h + 26.0;

        // Running section
        if !self.data.running.is_empty() {
            let sec_l = self.engine.simple_layout("Running", theme::role::ui());
            scene::draw_layout(scene_out, root, &sec_l, col_x, y, Some(p.text));
            y += sec_l.height() + 8.0;

            let card_h = self.data.running.len() as f32 * SESSION_ROW_H;
            let card_r = Rect::new(col_x, y, col_w, card_h);
            let card_rr = scene::rrect(card_r.x, card_r.y, card_r.w, card_r.h, 8.0);
            scene::fill(scene_out, root, p.bg, &card_rr);

            for idx in 0..self.data.running.len() {
                let row_r = Rect::new(col_x, y + idx as f32 * SESSION_ROW_H, col_w, SESSION_ROW_H);
                self.running_row_rects.push((idx, row_r));
                let hovered = self.hover == Some(HoverTarget::RunningRow(idx));
                if hovered {
                    let radius = if self.data.running.len() == 1 {
                        8.0
                    } else {
                        0.0
                    };
                    scene::fill(
                        scene_out,
                        root,
                        p.hover_tint,
                        &scene::rrect(row_r.x, row_r.y, row_r.w, row_r.h, radius),
                    );
                }
                if idx > 0 {
                    scene::stroke(
                        scene_out,
                        root,
                        p.panel_border,
                        1.0,
                        &Line::new(
                            (row_r.x as f64, row_r.y as f64 + 0.5),
                            ((row_r.x + row_r.w) as f64, row_r.y as f64 + 0.5),
                        ),
                    );
                }
                let item = self.data.running[idx].clone();
                let subtitle = match item.detail.as_deref() {
                    Some(d) if !d.is_empty() => {
                        format!("{} · {} · {d}", item.provider_label, item.surface_label)
                    }
                    _ => format!("{} · {}", item.provider_label, item.surface_label),
                };
                let (action_label, action_role) = if item.state == WorktreeSessionState::NeedsYou {
                    ("Answer", ButtonRole::Primary)
                } else {
                    ("Open", ButtonRole::Secondary)
                };
                self.draw_session_card_row(
                    scene_out,
                    root,
                    row_r,
                    &item.provider_id,
                    &item.title,
                    &subtitle,
                    item.state,
                    item.updated_at_ms,
                    now_ms,
                    action_label,
                    action_role,
                    hovered,
                    false,
                );
            }
            scene::stroke(scene_out, root, p.panel_border, 1.0, &card_rr);
            y += card_h + 26.0;
        }

        // Ended section
        if !self.data.ended.is_empty() {
            let sec_l = self.engine.simple_layout("Ended", theme::role::ui());
            scene::draw_layout(scene_out, root, &sec_l, col_x, y, Some(p.text));
            let sub_l = self
                .engine
                .simple_layout("Pick up where the agent left off", theme::role::meta());
            scene::draw_layout(
                scene_out,
                root,
                &sub_l,
                col_x + sec_l.width() + 10.0,
                y + (sec_l.height() - sub_l.height()) * 0.5,
                Some(p.text_dim),
            );
            y += sec_l.height() + 8.0;

            let card_h = self.data.ended.len() as f32 * SESSION_ROW_H;
            let card_r = Rect::new(col_x, y, col_w, card_h);
            let card_rr = scene::rrect(card_r.x, card_r.y, card_r.w, card_r.h, 8.0);
            scene::fill(scene_out, root, p.bg, &card_rr);

            for idx in 0..self.data.ended.len() {
                let row_r = Rect::new(col_x, y + idx as f32 * SESSION_ROW_H, col_w, SESSION_ROW_H);
                self.ended_row_rects.push((idx, row_r));
                let hovered = self.hover == Some(HoverTarget::EndedRow(idx));
                if hovered {
                    let radius = if self.data.ended.len() == 1 { 8.0 } else { 0.0 };
                    scene::fill(
                        scene_out,
                        root,
                        p.hover_tint,
                        &scene::rrect(row_r.x, row_r.y, row_r.w, row_r.h, radius),
                    );
                }
                if idx > 0 {
                    scene::stroke(
                        scene_out,
                        root,
                        p.panel_border,
                        1.0,
                        &Line::new(
                            (row_r.x as f64, row_r.y as f64 + 0.5),
                            ((row_r.x + row_r.w) as f64, row_r.y as f64 + 0.5),
                        ),
                    );
                }
                let item = self.data.ended[idx].clone();
                let subtitle = ended_session_subtitle(&item);
                self.draw_session_card_row(
                    scene_out,
                    root,
                    row_r,
                    &item.provider_id,
                    &item.title,
                    &subtitle,
                    WorktreeSessionState::Ended,
                    item.updated_at_ms,
                    now_ms,
                    "Resume",
                    ButtonRole::Secondary,
                    hovered,
                    true,
                );
            }
            scene::stroke(scene_out, root, p.panel_border, 1.0, &card_rr);
            y += card_h + 24.0;
        }

        self.content_h = (y - top_y) + 48.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_summary_stat(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        x: f32,
        strip: Rect,
        state: WorktreeSessionState,
        label: &str,
        text_color: vello::peniko::Color,
    ) -> f32 {
        let icon_box = Rect::new(x, strip.y + (strip.h - 14.0) * 0.5, 14.0, 14.0);
        draw_session_state_icon(scene_out, root, &mut self.engine, state, icon_box);
        let l = self.engine.simple_layout(label, theme::role::ui());
        scene::draw_layout(
            scene_out,
            root,
            &l,
            x + 14.0 + 6.0,
            scene::centre_y_in(&l, strip),
            Some(text_color),
        );
        x + 14.0 + 6.0 + l.width() + 18.0
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_session_card_row(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        row: Rect,
        provider_id: &str,
        title: &str,
        subtitle: &str,
        state: WorktreeSessionState,
        updated_at_ms: i64,
        now_ms: i64,
        action_label: &str,
        action_role: ButtonRole,
        hovered: bool,
        dimmed: bool,
    ) {
        let p = theme::p();

        // Leading 28×28 brand tile
        let tile = Rect::new(row.x + 14.0, row.y + (row.h - 28.0) * 0.5, 28.0, 28.0);
        scene::fill(
            scene_out,
            root,
            p.ground,
            &scene::rrect(tile.x, tile.y, tile.w, tile.h, 7.0),
        );
        let mark_box = Rect::new(tile.x + 6.0, tile.y + 6.0, 16.0, 16.0);
        if provider_id == "terminal" {
            let ico = self.engine.icon_layout(icons::TERMINAL, 15.0);
            scene::draw_layout(
                scene_out,
                root,
                &ico,
                tile.x + (tile.w - ico.width()) * 0.5,
                scene::centre_y_in(&ico, tile),
                Some(p.text_dim),
            );
        } else {
            draw_agent_mark(
                scene_out,
                root,
                &mut self.engine,
                provider_id,
                mark_box,
                if dimmed { p.text_dim } else { p.text },
            );
        }

        // Right-side columns: [Status 102] [When 70] [Action 84]
        let action_w = 78.0;
        let action_r = Rect::new(
            row.x + row.w - 14.0 - action_w,
            row.y + (row.h - 28.0) * 0.5,
            action_w,
            28.0,
        );
        draw_button_enabled(
            scene_out,
            root,
            &mut self.engine,
            action_r,
            action_label,
            action_role,
            hovered,
            false,
            true,
        );

        let when_w = 68.0;
        let when_x = action_r.x - 10.0 - when_w;
        let rel = if updated_at_ms > 0 {
            let r = format_relative_time(updated_at_ms, now_ms);
            if r == "just now" { "now".to_owned() } else { r }
        } else {
            String::new()
        };
        if !rel.is_empty() {
            let rel_l = self.engine.simple_layout(&rel, theme::role::meta());
            scene::draw_layout(
                scene_out,
                root,
                &rel_l,
                when_x,
                scene::centre_y_in(&rel_l, row),
                Some(p.text_dim),
            );
        }

        let status_w = 104.0;
        let status_x = when_x - 10.0 - status_w;
        let (status_text, status_color) = match state {
            WorktreeSessionState::NeedsYou => ("Needs you", p.notice_fg),
            WorktreeSessionState::Working => ("Working", p.text_dim),
            WorktreeSessionState::Done => ("Done", done_state_color()),
            WorktreeSessionState::Idle => ("Idle", p.text_dim),
            WorktreeSessionState::Ended => ("Ended", p.text_dim),
        };
        let state_box = Rect::new(status_x, row.y + (row.h - 14.0) * 0.5, 14.0, 14.0);
        draw_session_state_icon(scene_out, root, &mut self.engine, state, state_box);
        let st_l = self.engine.simple_layout(status_text, theme::role::meta());
        scene::draw_layout(
            scene_out,
            root,
            &st_l,
            status_x + 14.0 + 6.0,
            scene::centre_y_in(&st_l, row),
            Some(status_color),
        );

        // Middle text column: elided title + subtitle
        let text_x = tile.x + tile.w + 12.0;
        let text_w = (status_x - 14.0 - text_x).max(60.0);
        let title_fit = self.engine.elided(title, theme::role::ui(), text_w);
        let title_l = self.engine.simple_layout(&title_fit, theme::role::ui());
        let sub_fit = self.engine.elided(subtitle, theme::role::meta(), text_w);
        let sub_l = self.engine.simple_layout(&sub_fit, theme::role::meta());
        let block_h = title_l.height() + 2.0 + sub_l.height();
        let ty = row.y + (row.h - block_h) * 0.5;
        scene::draw_layout(
            scene_out,
            root,
            &title_l,
            text_x,
            ty,
            Some(if dimmed { p.text_dim } else { p.text }),
        );
        scene::draw_layout(
            scene_out,
            root,
            &sub_l,
            text_x,
            ty + title_l.height() + 2.0,
            Some(p.text_dim),
        );
    }
}

/// Draw the 14×14 state glyph shared by the Worktree Overview and Code sidebar:
/// - `NeedsYou`: pause mark in `notice_fg`
/// - `Working`: open ring (`CIRCLE_NOTCH`) in `accent`
/// - `Done`: check mark inside a circle in green
/// - `Idle`: stroked empty circle in `text_dim`
/// - `Ended`: dashed stroked circle in `text_dim`
pub fn draw_session_state_icon(
    scene_out: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    state: WorktreeSessionState,
    slot: Rect,
) {
    let p = theme::p();
    let (cx, cy) = slot.centre();
    let r = (slot.w.min(slot.h) * 0.42).max(4.5) as f64;
    match state {
        WorktreeSessionState::NeedsYou => {
            let circle = Circle::new((cx as f64, cy as f64), r);
            scene::stroke(scene_out, root, p.notice_fg, 1.3, &circle);
            let ico = engine.icon_layout(icons::PAUSE, (slot.h * 0.56).max(8.0));
            scene::draw_layout(
                scene_out,
                root,
                &ico,
                slot.x + (slot.w - ico.width()) * 0.5,
                scene::centre_y_in(&ico, slot),
                Some(p.notice_fg),
            );
        }
        WorktreeSessionState::Working => {
            let ico = engine.icon_layout(icons::CIRCLE_NOTCH, (slot.h * 0.95).max(12.0));
            scene::draw_layout(
                scene_out,
                root,
                &ico,
                slot.x + (slot.w - ico.width()) * 0.5,
                scene::centre_y_in(&ico, slot),
                Some(p.accent),
            );
        }
        WorktreeSessionState::Done => {
            let color = done_state_color();
            let circle = Circle::new((cx as f64, cy as f64), r);
            scene::stroke(scene_out, root, color, 1.3, &circle);
            let ico = engine.icon_layout(icons::CHECK, (slot.h * 0.56).max(8.0));
            scene::draw_layout(
                scene_out,
                root,
                &ico,
                slot.x + (slot.w - ico.width()) * 0.5,
                scene::centre_y_in(&ico, slot),
                Some(color),
            );
        }
        WorktreeSessionState::Idle => {
            let circle = Circle::new((cx as f64, cy as f64), r);
            scene::stroke(scene_out, root, p.text_dim, 1.3, &circle);
        }
        WorktreeSessionState::Ended => {
            let circle = Circle::new((cx as f64, cy as f64), r);
            let dashed = Stroke::new(1.3).with_dashes(0.0, [2.4, 2.4]);
            scene_out.stroke(&dashed, root, p.text_dim, None, &circle);
        }
    }
}

impl View for WorktreeOverviewView {
    fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport = (width, height);
        self.clamp_scroll();
    }

    fn adopt(&mut self, _ws: &WorkspaceDoc) {}

    fn reseat(&mut self, _ws: &WorkspaceDoc) {}

    fn invalidate(&mut self) {}

    fn draw(
        &mut self,
        scene_out: &mut Scene,
        _workspace: &Workspace,
        _images: &koru_draw::ImageCache,
        transform: Affine,
        _caret_on: bool,
        _pointer: (f32, f32),
    ) {
        let (w, h) = self.viewport;
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let p = theme::p();
        let _scope = inspect::scope(
            "WorktreeOverviewView",
            "surface",
            transform,
            scene::rect(0.0, 0.0, w, h),
            |r| {
                r.property("worktree", &self.data.worktree_name, "worktree");
                r.property("running", self.data.running.len() as u64, "running count");
                r.property("ended", self.data.ended.len() as u64, "ended count");
            },
        );
        scene::fill(scene_out, transform, p.bg, &scene::rect(0.0, 0.0, w, h));

        self.header_new_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.header_menu_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.empty_new_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.agent_chip_rects.clear();
        self.remove_link_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.running_row_rects.clear();
        self.ended_row_rects.clear();

        self.draw_header(scene_out, transform, w);

        let body = Rect::new(0.0, HEADER_H, w, (h - HEADER_H).max(0.0));
        scene_out.push_clip_layer(
            Fill::NonZero,
            transform,
            &scene::rect(body.x, body.y, body.w, body.h),
        );
        if self.data.running.is_empty() && self.data.ended.is_empty() {
            if self.data.loading_ended {
                let msg = format!("Looking for sessions in {}…", self.data.worktree_name);
                let l = self.engine.simple_layout(&msg, theme::role::meta());
                scene::draw_layout(
                    scene_out,
                    transform,
                    &l,
                    body.x + (body.w - l.width()) * 0.5,
                    body.y + body.h * 0.42,
                    Some(p.text_dim),
                );
            } else {
                self.draw_empty_state(scene_out, transform, body);
            }
        } else {
            self.draw_sessions_list(scene_out, transform, body);
        }
        scene_out.pop_layer();
    }

    fn key(
        &mut self,
        _ws: &mut WorkspaceDoc,
        _key: &Key,
        _text: Option<&str>,
        _mods: ModifiersState,
    ) -> bool {
        false
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        let next = self.hit_at(x, y);
        let changed = next != self.hover;
        self.hover = next;
        changed
    }

    fn mouse_down(&mut self, _ws: &mut WorkspaceDoc, x: f32, y: f32, _ctrl: bool) -> bool {
        let Some(hit) = self.hit_at(x, y) else {
            return false;
        };
        match hit {
            HoverTarget::HeaderNewSession | HoverTarget::EmptyNewSession => {
                self.pending_action = Some(WorktreeOverviewAction::NewSession {
                    project_id: self.data.project_id,
                    worktree_path: self.data.worktree_path.clone(),
                    worktree_name: self.data.worktree_name.clone(),
                    agent_id: None,
                });
                true
            }
            HoverTarget::HeaderMenu => {
                self.pending_action = Some(WorktreeOverviewAction::OpenMenu {
                    project_id: self.data.project_id,
                    worktree_path: self.data.worktree_path.clone(),
                    at: (
                        self.header_menu_rect.x,
                        self.header_menu_rect.y + self.header_menu_rect.h + 4.0,
                    ),
                });
                true
            }
            HoverTarget::AgentChip(idx) => {
                if let Some(agent) = self.data.agents.get(idx) {
                    self.pending_action = Some(WorktreeOverviewAction::NewSession {
                        project_id: self.data.project_id,
                        worktree_path: self.data.worktree_path.clone(),
                        worktree_name: self.data.worktree_name.clone(),
                        agent_id: Some(agent.id.clone()),
                    });
                    return true;
                }
                false
            }
            HoverTarget::RemoveLink => {
                if self.data.can_remove {
                    self.pending_action = Some(WorktreeOverviewAction::RemoveWorktree {
                        project_id: self.data.project_id,
                        worktree_name: self.data.worktree_name.clone(),
                        worktree_path: self.data.worktree_path.clone(),
                    });
                    return true;
                }
                false
            }
            HoverTarget::RunningRow(idx) => {
                if let Some(row) = self.data.running.get(idx) {
                    self.pending_action = Some(WorktreeOverviewAction::OpenRunning {
                        project_id: self.data.project_id,
                        worktree_path: self.data.worktree_path.clone(),
                        target: row.target.clone(),
                    });
                    return true;
                }
                false
            }
            HoverTarget::EndedRow(idx) => {
                if let Some(item) = self.data.ended.get(idx).cloned() {
                    self.pending_action = Some(WorktreeOverviewAction::ResumeEnded {
                        project_id: self.data.project_id,
                        worktree_path: self.data.worktree_path.clone(),
                        item,
                    });
                    return true;
                }
                false
            }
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
            MouseScrollDelta::LineDelta(_, y) => -y * 36.0,
            MouseScrollDelta::PixelDelta(pos) => -(pos.y as f32),
        };
        self.scroll_y += dy;
        self.clamp_scroll();
    }

    fn cursor_icon(&self) -> CursorIcon {
        if self.hover.is_some() {
            koru_ui::cursor::PRESS
        } else {
            CursorIcon::Default
        }
    }
}
