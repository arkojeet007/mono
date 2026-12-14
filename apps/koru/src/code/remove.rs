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
use vello::Scene;
use vello::kurbo::Affine;
use winit::keyboard::{Key, ModifiersState, NamedKey};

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

    pub fn pointer_press(&mut self, x: f32, y: f32, viewport: (f32, f32)) -> RemoveDialogAction {
        let panel = self.panel_rect(viewport);
        if !panel.contains(x, y) || self.cancel_rect.contains(x, y) {
            return RemoveDialogAction::Cancel;
        }
        if self.show_folder_rect.contains(x, y) {
            return self.activate(RemovePart::ShowFolder);
        }
        if self.toggle_rect.contains(x, y) {
            return self.activate(RemovePart::DeleteBranch);
        }
        if self.confirm_rect.contains(x, y) {
            return self.activate(RemovePart::Confirm);
        }
        RemoveDialogAction::Keep
    }

    fn panel_rect(&self, viewport: (f32, f32)) -> Rect {
        let w = 500.0_f32.min((viewport.0 - 32.0).max(300.0));
        let lines = self.body_lines().len() as f32;
        let extra = if self
            .check
            .as_ref()
            .is_some_and(|c| c.branch_deletable && c.unpublished.is_empty())
        {
            34.0
        } else {
            0.0
        };
        let h = (140.0 + lines * 20.0 + extra).clamp(200.0, (viewport.1 - 32.0).max(220.0));
        Rect::new(
            ((viewport.0 - w) * 0.5).max(16.0),
            ((viewport.1 - h) * 0.5).max(16.0),
            w,
            h,
        )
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
        let panel = self.panel_rect(viewport);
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
            scene::floating_panel(
                scene_out,
                root,
                panel.x,
                panel.y,
                panel.w,
                panel.h,
                &scene::Panel::popover(10.0),
            );

            let pad = 20.0_f32;
            let mut y = panel.y + pad;

            let title = format!(
                "{} — {}",
                koru_i18n::code::t(lang, koru_i18n::code::Key::RemoveWorktree),
                self.worktree_name
            );
            let tl = engine.simple_layout(&title, theme::role::title());
            scene::draw_layout(scene_out, root, &tl, panel.x + pad, y, Some(p.text));
            y += tl.height() + 12.0;

            for (text, danger) in self.body_lines() {
                let l = engine.simple_layout(&text, theme::role::meta());
                let color = if danger { p.close_hover } else { p.text_dim };
                scene::draw_layout(scene_out, root, &l, panel.x + pad, y, Some(color));
                y += 20.0;
            }

            // Optional *Delete branch too* toggle (C8: only when branch_deletable).
            if !self.files_remain
                && let Some(check) = &self.check
                && check.branch_deletable
                && check.unpublished.is_empty()
            {
                y += 6.0;
                let toggle = Toggle::new(self.delete_branch).enabled(!self.busy);
                self.toggle_rect = Rect::new(panel.x + pad, y, toggle.width(), Toggle::H);
                toggle.draw(
                    scene_out,
                    root,
                    engine,
                    self.toggle_rect,
                    false,
                    self.hover == Some(RemovePart::DeleteBranch),
                    self.focus == RemovePart::DeleteBranch,
                );
                let label = match &check.branch_name {
                    Some(br) => format!(
                        "{} ({br})",
                        koru_i18n::code::t(lang, koru_i18n::code::Key::DeleteBranchToo)
                    ),
                    None => {
                        koru_i18n::code::t(lang, koru_i18n::code::Key::DeleteBranchToo).to_owned()
                    }
                };
                let bl = engine.simple_layout(&label, theme::role::row());
                let ty = scene::centre_y_in(&bl, self.toggle_rect);
                scene::draw_layout(
                    scene_out,
                    root,
                    &bl,
                    self.toggle_rect.x + self.toggle_rect.w + 8.0,
                    ty,
                    Some(p.text),
                );
            } else {
                self.toggle_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
            }

            // Action buttons at bottom right
            let btn_y = panel.y + panel.h - pad - button::H;
            let mut right_x = panel.x + panel.w - pad;

            self.confirm_rect = Rect::new(0.0, 0.0, 0.0, 0.0);
            self.show_folder_rect = Rect::new(0.0, 0.0, 0.0, 0.0);

            if self.files_remain {
                let sw = button::MIN_W.max(128.0);
                right_x -= sw;
                self.show_folder_rect = Rect::new(right_x, btn_y, sw, button::H);
                draw_button_enabled(
                    scene_out,
                    root,
                    engine,
                    self.show_folder_rect,
                    koru_i18n::code::t(lang, koru_i18n::code::Key::ShowInFolder),
                    ButtonRole::Primary,
                    self.hover == Some(RemovePart::ShowFolder),
                    self.focus == RemovePart::ShowFolder,
                    true,
                );
                right_x -= button::GAP;
            } else if self.can_confirm() {
                let label = if self.needs_anyway() {
                    koru_i18n::code::t(lang, koru_i18n::code::Key::RemoveAnyway)
                } else {
                    koru_i18n::code::t(lang, koru_i18n::code::Key::RemoveAction)
                };
                let cw = button::MIN_W.max(128.0);
                right_x -= cw;
                self.confirm_rect = Rect::new(right_x, btn_y, cw, button::H);
                draw_button_enabled(
                    scene_out,
                    root,
                    engine,
                    self.confirm_rect,
                    label,
                    ButtonRole::Destructive,
                    self.hover == Some(RemovePart::Confirm),
                    self.focus == RemovePart::Confirm,
                    !self.busy,
                );
                right_x -= button::GAP;
            }

            let cancel_w = button::MIN_W;
            self.cancel_rect = Rect::new(right_x - cancel_w, btn_y, cancel_w, button::H);
            draw_button_enabled(
                scene_out,
                root,
                engine,
                self.cancel_rect,
                koru_i18n::code::t(lang, koru_i18n::code::Key::Cancel),
                ButtonRole::Secondary,
                self.hover == Some(RemovePart::Cancel),
                self.focus == RemovePart::Cancel,
                !self.busy,
            );
        });
    }
}
