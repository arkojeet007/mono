// SPDX-License-Identifier: MPL-2.0

//! **Remove worktree** confirmation dialog (TECHNICAL.final A2, C8, §7, §9).
//!
//! - Lists sessions that will be stopped, ignored files (up to ten + *and N
//!   more*), and uncommitted/untracked files (with *Remove anyway*).
//! - Carries the A2 warning line about other programs using the folder.
//! - When `unpublished` is non-empty, offers NO remove button — only actionable
//!   instructions (*push docs first*, *create a branch and push it*).
//! - Offers *Delete branch too* only when `check.branch_deletable` is true.
//! - When Git unlists the worktree but leaves files behind (`files_remain`),
//!   shows where they are and offers *Show in folder* (Rule 1).

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{inspect, scene, theme};
use koru_session_protocol::{ProjectId, RemovalCheck, UnpublishedCommit};
use koru_ui::Toggle;
use koru_ui::button::{self, ButtonRole, draw_button_enabled};
use koru_ui::text_paragraph::KoruTextParagraph;
use vello::Scene;
use vello::kurbo::Affine;
use winit::keyboard::{Key, ModifiersState, NamedKey};

const PANEL_MAX_W: f32 = 500.0;
const EDGE: f32 = 16.0;
const PAD: f32 = 20.0;
const RADIUS: f32 = 10.0;
const TITLE_GAP: f32 = 12.0;
const BODY_GAP: f32 = 6.0;
const TOGGLE_TOP_GAP: f32 = 12.0;
const TOGGLE_LABEL_GAP: f32 = 8.0;
const ACTIONS_TOP_GAP: f32 = 20.0;

/// Outcome of an interaction with [`RemoveWorktreeDialog`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoveDialogAction {
    Keep,
    Cancel,
    Confirm {
        project_id: ProjectId,
        worktree_path: String,
        anyway: bool,
        delete_branch: bool,
    },
    ShowInFolder {
        path: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RemovePart {
    DeleteBranch,
    Confirm,
    Cancel,
    ShowFolder,
}

/// Modal confirmation dialog for removing a worktree.
pub struct RemoveWorktreeDialog {
    pub project_id: ProjectId,
    pub worktree_name: String,
    pub worktree_path: String,
    pub check: Option<RemovalCheck>,
    pub delete_branch: bool,
    pub busy: bool,
    pub error: Option<String>,
    /// True when Git removed the worktree registration but left files on disk.
    pub files_remain: bool,
    focus: RemovePart,
    hover: Option<RemovePart>,
    toggle_rect: Rect,
    confirm_rect: Rect,
    cancel_rect: Rect,
    show_folder_rect: Rect,
}

impl RemoveWorktreeDialog {
    pub fn loading(project_id: ProjectId, worktree_name: String, worktree_path: String) -> Self {
        Self {
            project_id,
            worktree_name,
            worktree_path,
            check: None,
            delete_branch: false,
            busy: true,
            error: None,
            files_remain: false,
            focus: RemovePart::Cancel,
            hover: None,
            toggle_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            confirm_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            cancel_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            show_folder_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
        }
    }

    pub fn apply_check(&mut self, check: RemovalCheck) {
        self.busy = false;
        self.error = None;
        if !check.branch_deletable {
            self.delete_branch = false;
        }
        self.check = Some(check);
        self.focus = RemovePart::Cancel;
    }

    pub fn apply_failure(&mut self, message: String, files_remain: bool) {
        self.busy = false;
        self.error = Some(message);
        self.files_remain = files_remain;
        self.focus = if files_remain {
            RemovePart::ShowFolder
        } else {
            RemovePart::Cancel
        };
    }

    fn is_refused(&self) -> bool {
        self.check
            .as_ref()
            .is_some_and(|c| !c.unpublished.is_empty())
    }

    fn needs_anyway(&self) -> bool {
        self.check
            .as_ref()
            .is_some_and(|c| !c.uncommitted.is_empty())
    }

    fn can_confirm(&self) -> bool {
        !self.busy && !self.files_remain && self.check.is_some() && !self.is_refused()
    }

    fn focus_order(&self) -> Vec<RemovePart> {
        let mut out = Vec::new();
        if self.files_remain {
            out.push(RemovePart::ShowFolder);
            out.push(RemovePart::Cancel);
            return out;
        }
        if self
            .check
            .as_ref()
            .is_some_and(|c| c.branch_deletable && c.unpublished.is_empty())
        {
            out.push(RemovePart::DeleteBranch);
        }
        if self.can_confirm() {
            out.push(RemovePart::Confirm);
        }
        out.push(RemovePart::Cancel);
        out
    }

    pub fn key(&mut self, key: &Key, mods: ModifiersState) -> RemoveDialogAction {
        if matches!(key, Key::Named(NamedKey::Escape)) {
            return RemoveDialogAction::Cancel;
        }
        if matches!(key, Key::Named(NamedKey::Tab)) {
            let order = self.focus_order();
            if !order.is_empty() {
                let pos = order.iter().position(|p| *p == self.focus).unwrap_or(0);
                let next = if mods.shift_key() {
                    (pos + order.len() - 1) % order.len()
                } else {
                    (pos + 1) % order.len()
                };
                self.focus = order[next];
            }
            return RemoveDialogAction::Keep;
        }
        if matches!(key, Key::Named(NamedKey::Enter | NamedKey::Space)) {
            return self.activate(self.focus);
        }
        RemoveDialogAction::Keep
    }

    fn activate(&mut self, part: RemovePart) -> RemoveDialogAction {
        match part {
            RemovePart::Cancel => RemoveDialogAction::Cancel,
            RemovePart::DeleteBranch => {
                if self.check.as_ref().is_some_and(|c| c.branch_deletable) {
                    self.delete_branch = !self.delete_branch;
                }
                RemoveDialogAction::Keep
            }
            RemovePart::ShowFolder => RemoveDialogAction::ShowInFolder {
                path: self.worktree_path.clone(),
            },
            RemovePart::Confirm => {
                if !self.can_confirm() {
                    return RemoveDialogAction::Keep;
                }
                self.busy = true;
                self.error = None;
                RemoveDialogAction::Confirm {
                    project_id: self.project_id,
                    worktree_path: self.worktree_path.clone(),
                    anyway: self.needs_anyway(),
                    delete_branch: self.delete_branch,
                }
            }
        }
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) -> bool {
        let next = if self.confirm_rect.contains(x, y) {
            Some(RemovePart::Confirm)
        } else if self.cancel_rect.contains(x, y) {
            Some(RemovePart::Cancel)
        } else if self.toggle_rect.contains(x, y) {
            Some(RemovePart::DeleteBranch)
        } else if self.show_folder_rect.contains(x, y) {
            Some(RemovePart::ShowFolder)
        } else {
            None
        };
        let changed = self.hover != next;
        self.hover = next;
        changed
    }

    pub fn pointer_press(
        &mut self,
        engine: &mut TextEngine,
        x: f32,
        y: f32,
        viewport: (f32, f32),
    ) -> RemoveDialogAction {
        let layout = self.compute_layout(engine, viewport);
        self.cache_hit_rects(&layout);
        if !layout.panel.contains(x, y) || self.cancel_rect.contains(x, y) {
            return RemoveDialogAction::Cancel;
        }
        if self.show_folder_rect.contains(x, y) {
            return self.activate(RemovePart::ShowFolder);
        }
        if self.confirm_rect.contains(x, y) {
            return self.activate(RemovePart::Confirm);
        }
        if self.toggle_rect.contains(x, y) {
            return self.activate(RemovePart::DeleteBranch);
        }
        RemoveDialogAction::Keep
    }

    fn shows_delete_branch_toggle(&self) -> bool {
        !self.files_remain
            && self
                .check
                .as_ref()
                .is_some_and(|c| c.branch_deletable && c.unpublished.is_empty())
    }

    fn delete_branch_label(&self, lang: koru_i18n::Lang) -> String {
        match self.check.as_ref().and_then(|c| c.branch_name.as_deref()) {
            Some(br) => format!(
                "{} ({br})",
                koru_i18n::code::t(lang, koru_i18n::code::Key::DeleteBranchToo)
            ),
            None => koru_i18n::code::t(lang, koru_i18n::code::Key::DeleteBranchToo).to_owned(),
        }
    }

    fn confirm_label(&self, lang: koru_i18n::Lang) -> &'static str {
        if self.needs_anyway() {
            koru_i18n::code::t(lang, koru_i18n::code::Key::RemoveAnyway)
        } else {
            koru_i18n::code::t(lang, koru_i18n::code::Key::RemoveAction)
        }
    }

    fn compute_layout(&self, engine: &mut TextEngine, viewport: (f32, f32)) -> DialogLayout {
        let lang = crate::format::lang();
        let avail_w = (viewport.0 - EDGE * 2.0).max(0.0);
        let w = PANEL_MAX_W.min(avail_w.max(280.0)).min(viewport.0.max(1.0));
        let inner_w = (w - PAD * 2.0).max(1.0);

        let title = format!(
            "{} — {}",
            koru_i18n::code::t(lang, koru_i18n::code::Key::RemoveWorktree),
            self.worktree_name
        );
        let title_h = KoruTextParagraph::new(&title, theme::role::title(), "", theme::p().text)
            .measure(engine, inner_w);

        let raw_body = self.body_lines();
        let mut body_heights = Vec::with_capacity(raw_body.len());
        for (text, _) in &raw_body {
            let h = KoruTextParagraph::new(text, theme::role::meta(), "", theme::p().text_dim)
                .measure(engine, inner_w);
            body_heights.push(h);
        }

        let toggle_info = if self.shows_delete_branch_toggle() {
            let label = self.delete_branch_label(lang);
            let toggle_w = Toggle::new(self.delete_branch).width();
            let label_w = (inner_w - toggle_w - TOGGLE_LABEL_GAP).max(1.0);
            let label_layout = engine.simple_layout_wrapped(&label, theme::role::row(), label_w);
            let label_h = label_layout.height();
            let label_used_w = label_layout.width().min(label_w);
            let row_h = Toggle::H.max(label_h);
            Some((label, toggle_w, label_w, label_used_w, label_h, row_h))
        } else {
            None
        };

        let mut content_h = title_h;
        if !body_heights.is_empty() {
            content_h += TITLE_GAP;
            for (i, bh) in body_heights.iter().enumerate() {
                if i > 0 {
                    content_h += BODY_GAP;
                }
                content_h += *bh;
            }
        }
        if let Some((_, _, _, _, _, row_h)) = &toggle_info {
            content_h += TOGGLE_TOP_GAP + row_h;
        }

        let desired_h = PAD + content_h + ACTIONS_TOP_GAP + button::H + PAD;
        let avail_h = (viewport.1 - EDGE * 2.0).max(0.0);
        let max_h = avail_h.max(120.0).min(viewport.1.max(1.0));
        let h = desired_h.min(max_h);
        let panel = Rect::new(
            ((viewport.0 - w) * 0.5).max(0.0),
            ((viewport.1 - h) * 0.5).max(0.0),
            w,
            h,
        );

        let content_x = panel.x + PAD;
        let mut y = panel.y + PAD;
        let title_rect = Rect::new(content_x, y, inner_w, title_h);
        y += title_h;

        let mut body = Vec::with_capacity(raw_body.len());
        if !raw_body.is_empty() {
            y += TITLE_GAP;
            for (i, ((text, danger), bh)) in raw_body.into_iter().zip(body_heights).enumerate() {
                if i > 0 {
                    y += BODY_GAP;
                }
                body.push((text, danger, Rect::new(content_x, y, inner_w, bh)));
                y += bh;
            }
        }

        let btn_y = panel.y + panel.h - PAD - button::H;
        let content_clip = Rect::new(panel.x, panel.y, panel.w, (btn_y - panel.y - 8.0).max(0.0));

        let (toggle_switch, toggle_hit, toggle_label) =
            if let Some((label, toggle_w, label_w, label_used_w, label_h, row_h)) = toggle_info {
                y += TOGGLE_TOP_GAP;
                let switch_y = if label_h <= Toggle::H {
                    y
                } else {
                    y + (theme::role::row().metrics.line_height - Toggle::H).max(0.0) * 0.5
                };
                let switch_rect = Rect::new(content_x, switch_y, toggle_w, Toggle::H);
                let label_y = if label_h <= Toggle::H {
                    y + (Toggle::H - label_h) * 0.5
                } else {
                    y
                };
                let label_rect = Rect::new(
                    content_x + toggle_w + TOGGLE_LABEL_GAP,
                    label_y,
                    label_w,
                    label_h,
                );
                let clip_bottom = content_clip.y + content_clip.h;
                let hit_bottom = (y + row_h).min(clip_bottom);
                let hit_rect = (hit_bottom > y).then(|| {
                    Rect::new(
                        content_x,
                        y,
                        toggle_w + TOGGLE_LABEL_GAP + label_used_w,
                        hit_bottom - y,
                    )
                });
                (Some(switch_rect), hit_rect, Some((label, label_rect)))
            } else {
                (None, None, None)
            };

        let cancel_label = koru_i18n::code::t(lang, koru_i18n::code::Key::Cancel);
        let cancel_w = button::button_width(engine, cancel_label);
        let (cancel_rect, confirm_rect, show_folder_rect) = if self.files_remain {
            let show_label = koru_i18n::code::t(lang, koru_i18n::code::Key::ShowInFolder);
            let show_w = button::button_width(engine, show_label);
            let rects = button::row_from_right(panel.x + panel.w - PAD, btn_y, &[cancel_w, show_w]);
            (rects[0], None, Some(rects[1]))
        } else if self.can_confirm() {
            let confirm_w = button::button_width(engine, self.confirm_label(lang));
            let rects =
                button::row_from_right(panel.x + panel.w - PAD, btn_y, &[cancel_w, confirm_w]);
            (rects[0], Some(rects[1]), None)
        } else {
            let rects = button::row_from_right(panel.x + panel.w - PAD, btn_y, &[cancel_w]);
            (rects[0], None, None)
        };

        DialogLayout {
            panel,
            title,
            title_rect,
            body,
            toggle_switch,
            toggle_hit,
            toggle_label,
            cancel_rect,
            confirm_rect,
            show_folder_rect,
            content_clip,
        }
    }

    fn cache_hit_rects(&mut self, layout: &DialogLayout) {
        self.toggle_rect = layout.toggle_hit.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        self.confirm_rect = layout.confirm_rect.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        self.show_folder_rect = layout
            .show_folder_rect
            .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        self.cancel_rect = layout.cancel_rect;
    }

    fn body_lines(&self) -> Vec<(String, bool)> {
        let lang = crate::format::lang();
        let mut lines: Vec<(String, bool)> = Vec::new();

        if self.files_remain {
            if let Some(err) = &self.error {
                lines.push((err.clone(), true));
            }
            lines.push((
                format!(
                    "{}: {}",
                    koru_i18n::code::t(lang, koru_i18n::code::Key::FilesRemainLabel),
                    self.worktree_path
                ),
                false,
            ));
            return lines;
        }

        let Some(check) = &self.check else {
            lines.push((
                koru_i18n::code::t(lang, koru_i18n::code::Key::CheckingRemoval).to_owned(),
                false,
            ));
            return lines;
        };

        if !check.unpublished.is_empty() {
            lines.push((
                koru_i18n::code::t(lang, koru_i18n::code::Key::RemovalRefusedHeading).to_owned(),
                true,
            ));
            for item in &check.unpublished {
                let text = match item {
                    UnpublishedCommit::DetachedHead => {
                        koru_i18n::code::t(lang, koru_i18n::code::Key::RefusedDetachedHead)
                            .to_owned()
                    }
                    UnpublishedCommit::Submodule { path } => format!(
                        "{} ({path})",
                        koru_i18n::code::t(lang, koru_i18n::code::Key::RefusedSubmodule)
                    ),
                    UnpublishedCommit::InspectionFailed { detail } => detail.clone(),
                };
                lines.push((format!("• {text}"), true));
            }
            return lines;
        }

        if !check.stops.is_empty() {
            let names: Vec<&str> = check
                .stops
                .iter()
                .map(|s| s.display_name.as_str())
                .collect();
            lines.push((
                format!(
                    "{}: {}",
                    koru_i18n::code::t(lang, koru_i18n::code::Key::StopsSessionsLabel),
                    names.join(", ")
                ),
                false,
            ));
        }

        if !check.uncommitted.is_empty() {
            lines.push((
                format!(
                    "{} ({}):",
                    koru_i18n::code::t(lang, koru_i18n::code::Key::UncommittedFilesLabel),
                    check.uncommitted.len()
                ),
                true,
            ));
            for f in check.uncommitted.iter().take(6) {
                lines.push((format!("  {f}"), false));
            }
            if check.uncommitted.len() > 6 {
                lines.push((format!("  and {} more", check.uncommitted.len() - 6), false));
            }
        }

        if !check.ignored.is_empty() {
            let more = check
                .ignored_total
                .saturating_sub(check.ignored.len() as u32);
            let mut summary = check.ignored.join(", ");
            if more > 0 {
                summary.push_str(&format!(", and {more} more"));
            }
            lines.push((
                format!(
                    "{}: {summary}",
                    koru_i18n::code::t(lang, koru_i18n::code::Key::IgnoredFilesLabel)
                ),
                false,
            ));
        }

        // A2 mandatory one-line warning.
        lines.push((
            koru_i18n::code::t(lang, koru_i18n::code::Key::RemoveOtherProgramsWarning).to_owned(),
            false,
        ));

        if let Some(err) = &self.error {
            lines.push((err.clone(), true));
        }

        lines
    }

    pub fn draw(
        &mut self,
        scene_out: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
    ) {
        let layout = self.compute_layout(engine, viewport);
        self.cache_hit_rects(&layout);
        let panel = layout.panel;
        let p = theme::p();
        let lang = crate::format::lang();

        koru_ui::modal::draw(scene_out, root, viewport, |scene_out| {
            let _scope = inspect::scope(
                "RemoveWorktreeDialog",
                "component",
                root,
                scene::rect(panel.x, panel.y, panel.w, panel.h),
                |r| {
                    r.property("worktree", &self.worktree_name, "target worktree");
                    r.property("refused", self.is_refused(), "C8 unpublished commits");
                    r.property("files_remain", self.files_remain, "Rule 1 leftover files");
                },
            );
            let _panel = scene::floating_panel_scope(
                scene_out,
                root,
                panel.x,
                panel.y,
                panel.w,
                panel.h,
                &scene::Panel::popover(RADIUS),
            );

            // Clip the scrollable/wrappable upper body above the button row so
            // even a very short viewport never paints text over the buttons or
            // past the card's edge.
            {
                let clip = scene::rect(
                    layout.content_clip.x,
                    layout.content_clip.y,
                    layout.content_clip.w,
                    layout.content_clip.h,
                );
                let _clip = inspect::clip(root, clip);
                scene_out.push_clip_layer(vello::peniko::Fill::NonZero, root, &clip);

                KoruTextParagraph::new(
                    &layout.title,
                    theme::role::title(),
                    "theme::role::title()",
                    p.text,
                )
                .draw(scene_out, root, engine, layout.title_rect);

                for (text, danger, rect) in &layout.body {
                    let color = if *danger { p.close_hover } else { p.text_dim };
                    KoruTextParagraph::new(text, theme::role::meta(), "theme::role::meta()", color)
                        .draw(scene_out, root, engine, *rect);
                }

                // Optional *Delete branch too* toggle (C8: only when branch_deletable).
                if let (Some(switch_rect), Some((label, label_rect))) =
                    (layout.toggle_switch, &layout.toggle_label)
                {
                    let toggle = Toggle::new(self.delete_branch).enabled(!self.busy);
                    toggle.draw(
                        scene_out,
                        root,
                        engine,
                        switch_rect,
                        false,
                        self.hover == Some(RemovePart::DeleteBranch),
                        self.focus == RemovePart::DeleteBranch,
                    );
                    KoruTextParagraph::new(label, theme::role::row(), "theme::role::row()", p.text)
                        .draw(scene_out, root, engine, *label_rect);
                }

                scene_out.pop_layer();
            }

            // Action buttons at bottom right
            if let Some(show_rect) = layout.show_folder_rect {
                draw_button_enabled(
                    scene_out,
                    root,
                    engine,
                    show_rect,
                    koru_i18n::code::t(lang, koru_i18n::code::Key::ShowInFolder),
                    ButtonRole::Primary,
                    self.hover == Some(RemovePart::ShowFolder),
                    self.focus == RemovePart::ShowFolder,
                    true,
                );
            } else if let Some(confirm_rect) = layout.confirm_rect {
                draw_button_enabled(
                    scene_out,
                    root,
                    engine,
                    confirm_rect,
                    self.confirm_label(lang),
                    ButtonRole::Destructive,
                    self.hover == Some(RemovePart::Confirm),
                    self.focus == RemovePart::Confirm,
                    !self.busy,
                );
            }

            draw_button_enabled(
                scene_out,
                root,
                engine,
                layout.cancel_rect,
                koru_i18n::code::t(lang, koru_i18n::code::Key::Cancel),
                ButtonRole::Secondary,
                self.hover == Some(RemovePart::Cancel),
                self.focus == RemovePart::Cancel,
                !self.busy,
            );
        });
    }
}

struct DialogLayout {
    panel: Rect,
    title: String,
    title_rect: Rect,
    body: Vec<(String, bool, Rect)>,
    toggle_switch: Option<Rect>,
    toggle_hit: Option<Rect>,
    toggle_label: Option<(String, Rect)>,
    cancel_rect: Rect,
    confirm_rect: Option<Rect>,
    show_folder_rect: Option<Rect>,
    content_clip: Rect,
}

#[cfg(test)]
mod tests;
