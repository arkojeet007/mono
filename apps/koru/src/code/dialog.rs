// SPDX-License-Identifier: MPL-2.0

//! **Project Git Settings** dialog and shared [`AgentOption`] model for Koru
//! Code forms (TECHNICAL.final C5, C6, C7, §5, §7, §9).
//!
//! Built from existing KoruUI primitives (`koru_ui::modal::draw`,
//! `scene::floating_panel`, `TextInput`, `draw_button_enabled`) and wrapped in
//! `inspect::scope` so F12 shows the dialog and every field.

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{inspect, scene, theme};
use koru_session_protocol::{ProjectGitSettings, ProjectId};
use koru_ui::button::{self, ButtonRole, draw_button_enabled};
use koru_ui::text_input::{InputStyle, TextInput};
use vello::Scene;
use vello::kurbo::Affine;
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// One selectable coding agent offered by the Code project / worktree / session forms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentOption {
    pub id: String,
    pub label: String,
    pub model: String,
    pub mode: String,
    pub ready: bool,
    pub readiness: koru_ai_ui::agent_catalog::config::picker::Readiness,
    pub reasoning: koru_ai_core::ReasoningChoice,
    pub fast: Option<bool>,
}

/// Action returned by [`ProjectGitSettingsDialog`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectGitSettingsAction {
    Keep,
    Cancel,
    Save {
        project_id: ProjectId,
        settings: ProjectGitSettings,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsField {
    Folder,
    Setup,
    Prefix,
    Save,
    Cancel,
}

/// Modal form for per-project `koru.*` Git config settings (C5, C6, C7).
pub struct ProjectGitSettingsDialog {
    pub project_id: ProjectId,
    pub project_name: String,
    pub folder_input: TextInput,
    pub setup_input: TextInput,
    pub prefix_input: TextInput,
    pub existing_agent: Option<String>,
    focus: SettingsField,
    folder_rect: Rect,
    setup_rect: Rect,
    prefix_rect: Rect,
    save_rect: Rect,
    cancel_rect: Rect,
    hover: Option<SettingsField>,
}

impl ProjectGitSettingsDialog {
    pub fn open(
        engine: &mut TextEngine,
        project_id: ProjectId,
        project_name: String,
        settings: &ProjectGitSettings,
    ) -> Self {
        let mut folder_input = TextInput::new(engine, theme::role::row());
        folder_input.set_text(engine, settings.worktree_folder.as_deref().unwrap_or(""));
        let mut setup_input = TextInput::new(engine, theme::role::row());
        setup_input.set_text(engine, settings.setup.as_deref().unwrap_or(""));
        let mut prefix_input = TextInput::new(engine, theme::role::row());
        prefix_input.set_text(engine, settings.branch_prefix.as_deref().unwrap_or(""));
        Self {
            project_id,
            project_name,
            folder_input,
            setup_input,
            prefix_input,
            existing_agent: settings.agent.clone(),
            focus: SettingsField::Setup,
            folder_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            setup_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            prefix_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            save_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            cancel_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            hover: None,
        }
    }

    fn build_save(&self) -> ProjectGitSettingsAction {
        let non_empty = |s: &str| {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_owned())
            }
        };
        ProjectGitSettingsAction::Save {
            project_id: self.project_id,
            settings: ProjectGitSettings {
                worktree_folder: non_empty(self.folder_input.raw_text()),
                setup: non_empty(self.setup_input.raw_text()),
                agent: self.existing_agent.clone(),
                branch_prefix: non_empty(self.prefix_input.raw_text()),
            },
        }
    }

    pub fn key(
        &mut self,
        engine: &mut TextEngine,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> ProjectGitSettingsAction {
        if matches!(key, Key::Named(NamedKey::Escape)) {
            return ProjectGitSettingsAction::Cancel;
        }
        if matches!(key, Key::Named(NamedKey::Tab)) {
            let order = [
                SettingsField::Folder,
                SettingsField::Setup,
                SettingsField::Prefix,
                SettingsField::Save,
                SettingsField::Cancel,
            ];
            let pos = order.iter().position(|f| *f == self.focus).unwrap_or(0);
            let next = if mods.shift_key() {
                (pos + order.len() - 1) % order.len()
            } else {
                (pos + 1) % order.len()
            };
            self.focus = order[next];
            return ProjectGitSettingsAction::Keep;
        }
        if matches!(key, Key::Named(NamedKey::Enter)) {
            if self.focus == SettingsField::Cancel {
                return ProjectGitSettingsAction::Cancel;
            }
            return self.build_save();
        }
        match self.focus {
            SettingsField::Folder => {
                self.folder_input.key(engine, key, text, mods);
            }
            SettingsField::Setup => {
                self.setup_input.key(engine, key, text, mods);
            }
            SettingsField::Prefix => {
                self.prefix_input.key(engine, key, text, mods);
            }
            _ => {}
        }
        ProjectGitSettingsAction::Keep
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) -> bool {
        let next = if self.save_rect.contains(x, y) {
            Some(SettingsField::Save)
        } else if self.cancel_rect.contains(x, y) {
            Some(SettingsField::Cancel)
        } else if self.folder_rect.contains(x, y) {
            Some(SettingsField::Folder)
        } else if self.setup_rect.contains(x, y) {
            Some(SettingsField::Setup)
        } else if self.prefix_rect.contains(x, y) {
            Some(SettingsField::Prefix)
        } else {
            None
        };
        let changed = self.hover != next;
        self.hover = next;
        changed
    }

    pub fn pointer_press(
        &mut self,
        x: f32,
        y: f32,
        viewport: (f32, f32),
    ) -> ProjectGitSettingsAction {
        let panel = self.panel_rect(viewport);
        if !panel.contains(x, y) || self.cancel_rect.contains(x, y) {
            return ProjectGitSettingsAction::Cancel;
        }
        if self.save_rect.contains(x, y) {
            return self.build_save();
        }
        if self.folder_rect.contains(x, y) {
            self.focus = SettingsField::Folder;
        } else if self.setup_rect.contains(x, y) {
            self.focus = SettingsField::Setup;
        } else if self.prefix_rect.contains(x, y) {
            self.focus = SettingsField::Prefix;
        }
        ProjectGitSettingsAction::Keep
    }

    fn panel_rect(&self, viewport: (f32, f32)) -> Rect {
        let w = 480.0_f32.min((viewport.0 - 32.0).max(280.0));
        let h = 340.0_f32.min((viewport.1 - 32.0).max(240.0));
        Rect::new(
            ((viewport.0 - w) * 0.5).max(16.0),
            ((viewport.1 - h) * 0.5).max(16.0),
            w,
            h,
        )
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
                "ProjectGitSettingsDialog",
                "component",
                root,
                scene::rect(panel.x, panel.y, panel.w, panel.h),
                |r| {
                    r.property("project", &self.project_name, "target project");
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
            let inner_w = panel.w - pad * 2.0;

            let title = format!(
                "{} — {}",
                koru_i18n::code::t(lang, koru_i18n::code::Key::ProjectSettings),
                self.project_name
            );
            let tl = engine.simple_layout(&title, theme::role::title());
            scene::draw_layout(scene_out, root, &tl, panel.x + pad, y, Some(p.text));
            y += tl.height() + 14.0;

            let fl = engine.simple_layout(
                koru_i18n::code::t(lang, koru_i18n::code::Key::WorktreeFolderLabel),
                theme::role::meta(),
            );
            scene::draw_layout(scene_out, root, &fl, panel.x + pad, y, Some(p.text_dim));
            y += fl.height() + 4.0;
            self.folder_rect = Rect::new(panel.x + pad, y, inner_w, 32.0);
            let folder_focused = self.focus == SettingsField::Folder;
            self.folder_input.draw(
                scene_out,
                root,
                engine,
                self.folder_rect,
                InputStyle::form(folder_focused),
                Some(".wt"),
                folder_focused,
            );
            y += 42.0;

            let sl = engine.simple_layout(
                koru_i18n::code::t(lang, koru_i18n::code::Key::SetupCommandLabel),
                theme::role::meta(),
            );
            scene::draw_layout(scene_out, root, &sl, panel.x + pad, y, Some(p.text_dim));
            y += sl.height() + 4.0;
            self.setup_rect = Rect::new(panel.x + pad, y, inner_w, 32.0);
            let setup_focused = self.focus == SettingsField::Setup;
            self.setup_input.draw(
                scene_out,
                root,
                engine,
                self.setup_rect,
                InputStyle::form(setup_focused),
                Some("bash scripts/setup/worktree.sh"),
                setup_focused,
            );
            y += 36.0;
            // C7 PowerShell warning right under the setup command field.
            let warn = engine.simple_layout(
                koru_i18n::code::t(lang, koru_i18n::code::Key::SetupFailFastHint),
                theme::role::meta(),
            );
            scene::draw_layout(scene_out, root, &warn, panel.x + pad, y, Some(p.text_dim));
            y += warn.height() + 12.0;

            let pl = engine.simple_layout(
                koru_i18n::code::t(lang, koru_i18n::code::Key::BranchPrefixLabel),
                theme::role::meta(),
            );
            scene::draw_layout(scene_out, root, &pl, panel.x + pad, y, Some(p.text_dim));
            y += pl.height() + 4.0;
            self.prefix_rect = Rect::new(panel.x + pad, y, inner_w, 32.0);
            let prefix_focused = self.focus == SettingsField::Prefix;
            self.prefix_input.draw(
                scene_out,
                root,
                engine,
                self.prefix_rect,
                InputStyle::form(prefix_focused),
                Some("feat/"),
                prefix_focused,
            );

            let btn_y = panel.y + panel.h - pad - button::H;
            let save_w = button::MIN_W.max(96.0);
            let cancel_w = button::MIN_W;
            self.save_rect = Rect::new(panel.x + panel.w - pad - save_w, btn_y, save_w, button::H);
            self.cancel_rect = Rect::new(
                self.save_rect.x - button::GAP - cancel_w,
                btn_y,
                cancel_w,
                button::H,
            );
            draw_button_enabled(
                scene_out,
                root,
                engine,
                self.cancel_rect,
                koru_i18n::code::t(lang, koru_i18n::code::Key::Cancel),
                ButtonRole::Secondary,
                self.hover == Some(SettingsField::Cancel),
                self.focus == SettingsField::Cancel,
                true,
            );
            draw_button_enabled(
                scene_out,
                root,
                engine,
                self.save_rect,
                koru_i18n::code::t(lang, koru_i18n::code::Key::SaveAction),
                ButtonRole::Primary,
                self.hover == Some(SettingsField::Save),
                self.focus == SettingsField::Save,
                true,
            );
        });
    }
}
