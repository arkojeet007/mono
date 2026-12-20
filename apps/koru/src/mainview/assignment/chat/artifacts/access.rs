// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::mainview::accessibility::{Shell, instance_of};
use accesskit::{Action, Role};
use koru_editor::assignments::AssignmentControl;
use koru_workspace_host::{
    accessibility::{ControlPart, Occurrence, Revision, SemanticNode},
    routing::{Blockers, PromptKind},
};

const CHOICE: &str = "assignment-artifact";
const HALF: &str = "assignment-half";

impl List {
    fn id(&self, row: Option<Row>) -> u64 {
        let mut rev = Revision::new();
        rev.uuid(self.nonce);
        match row {
            None => {}
            Some(Row::Item(i)) => {
                rev.byte(1).uuid(self.items[i].id);
            }
            Some(Row::Thread) => {
                rev.byte(2);
            }
            Some(Row::More) => {
                rev.byte(3);
                if let Some(c) = self.next {
                    rev.uuid(c.id);
                }
            }
            Some(Row::Retry) => {
                rev.byte(4);
                if let Some(a) = &self.requested {
                    rev.uuid(a.id);
                }
            }
        }
        rev.finish()
    }
}

impl MainView {
    pub(crate) fn clear_artifact_half_focus(&mut self) {
        self.assignment_slot.gallery.split_focus = None;
    }

    pub(crate) fn artifact_half_key(
        &mut self,
        key: &winit::keyboard::Key,
        mods: winit::keyboard::ModifiersState,
    ) -> bool {
        use winit::keyboard::{Key as Input, NamedKey};
        let Some(id) = self.assignment_slot.gallery.split_focus.take() else {
            return false;
        };
        if !mods.is_empty() || self.ai_focused || self.blockers().is_blocking() {
            return false;
        }
        for s in self.assignment_halves() {
            let artifact = s.split.filter(|_| self.half_id(&s, true) == id);
            if artifact.is_none() && self.half_id(&s, false) != id {
                continue;
            }
            match key {
                Input::Named(NamedKey::Enter | NamedKey::Space) => {
                    return if let Some(split) = artifact {
                        self.activate_artifact_half(split)
                    } else {
                        self.open_assignment_chat(ChatId::from_uuid(s.thread))
                    };
                }
                Input::Named(NamedKey::ContextMenu) => {
                    self.assignment_slot.gallery.split_focus = Some(id);
                    return self.open_assignment_menu(Some(s.bot.centre()));
                }
                Input::Named(NamedKey::ArrowRight | NamedKey::ArrowLeft) if s.split.is_some() => {
                    self.assignment_slot.gallery.split_focus =
                        Some(self.half_id(&s, *key == Input::Named(NamedKey::ArrowRight)));
                    return true;
                }
                _ => return false,
            }
        }
        false
    }

    pub(crate) fn artifact_semantics(&self, cx: &Shell, popup: bool) -> Option<SemanticNode> {
        let list = self.assignment_slot.list(popup)?;
        let items = list
            .hits
            .iter()
            .map(|(row, rect, label)| {
                SemanticNode::new(
                    cx.instance(CHOICE, list.id(Some(*row)), ControlPart::ROOT),
                    Role::Button,
                )
                .with_label(label)
                .with_bounds(*rect)
                .with_actions([Action::Click, Action::Focus])
            })
            .collect::<Vec<_>>();
        let label = list.error.unwrap_or_else(|| {
            if list.pending() {
                Key::ArtifactsLoading
            } else if list.items.is_empty() {
                Key::AssignmentArtifactEmpty
            } else {
                Key::ArtifactsTitle
            }
        });
        let mut node = SemanticNode::new(
            cx.instance(CHOICE, list.id(None), ControlPart::ROOT),
            if popup { Role::Dialog } else { Role::Group },
        )
        .with_label(t(cx.lang, label))
        .with_children(items);
        if let Some(area) = list.area {
            node = node.with_bounds(area);
        }
        Some(node)
    }

    pub(crate) fn artifact_focus(&self, cx: &Shell, popup: bool) -> Option<Occurrence> {
        let l = self.assignment_slot.list(popup)?;
        let row = l.focus.filter(|r| l.hits.iter().any(|(a, _, _)| a == r));
        Some(cx.instance(CHOICE, l.id(row), ControlPart::ROOT))
    }

    fn artifact_target(&self, target: Occurrence) -> Option<(bool, Row)> {
        let id = instance_of(target, CHOICE)?;
        let popup = self.assignment_slot.artifact_popup();
        if target.part != ControlPart::ROOT
            || if popup {
                self.blockers() != Blockers::Prompt(PromptKind::Delegate)
                    || self.assignment_slot.gallery.popup.as_ref()?.owner != self.artifact_owner()
            } else {
                !self.page_owner_current() || self.blockers().is_blocking()
            }
        {
            return None;
        }
        let l = self.assignment_slot.list(popup)?;
        l.hits
            .iter()
            .find_map(|(a, _, _)| (l.id(Some(*a)) == id).then_some((popup, *a)))
    }

    pub(crate) fn artifact_is_target(&self, target: Occurrence) -> bool {
        self.artifact_target(target).is_some()
    }

    pub(crate) fn artifact_action(&mut self, target: Occurrence, action: Action) -> bool {
        if !matches!(
            action,
            Action::Focus | Action::Click | Action::ShowContextMenu
        ) {
            return false;
        }
        if let Some((popup, row)) = self.artifact_target(target) {
            if action == Action::ShowContextMenu {
                return false;
            }
            if !popup {
                self.focus_page_chat();
                self.assignment_slot.current.as_mut().unwrap().header.focus = None;
            }
            self.assignment_slot.list_mut(popup).unwrap().focus = Some(row);
            return action == Action::Focus || self.activate_artifact_row(popup, row);
        }
        if self.blockers().is_blocking() || target.part != ControlPart::ROOT {
            return false;
        }
        let Some(id) = instance_of(target, HALF) else {
            return false;
        };
        let Some(control) = self.assignment_halves().into_iter().find(|s| {
            self.half_id(s, false) == id || (s.split.is_some() && self.half_id(s, true) == id)
        }) else {
            return false;
        };
        if matches!(action, Action::Focus | Action::ShowContextMenu) {
            self.ai_focused = false;
            self.chrome_focus = None;
            self.explore.clear_focus();
            self.assignment_slot.gallery.split_focus = Some(id);
            action == Action::Focus || self.open_assignment_menu(Some(control.bot.centre()))
        } else if let Some(split) = control.split
            && self.half_id(&control, true) == id
        {
            self.activate_artifact_half(split)
        } else {
            self.open_assignment_chat(ChatId::from_uuid(control.thread))
        }
    }

    pub(in crate::mainview::assignment::chat) fn assignment_halves(
        &self,
    ) -> Vec<AssignmentControl> {
        if !crate::bots::shown() {
            return vec![];
        }
        // Both controls on a split target the same occurrence. The Tasks
        // note's leaf is local to its own band, not to the entire tab.
        let tab = self.tabs().active_tab();
        let mut out = match &tab.view {
            TabView::Leaf(leaf) if tab.edits().is_some() => leaf.assignment_controls(),
            TabView::Tasks(tasks) => {
                let mut controls = Vec::new();
                if let Some((leaf, band, offset, focused)) = tasks.assignment_note()
                    && tab.edits().is_some()
                {
                    for mut c in leaf.assignment_controls() {
                        c.bot.x += offset.0;
                        c.bot.y += offset.1;
                        let (x, y) = c.bot.centre();
                        if !band.contains(x, y) {
                            continue;
                        }
                        if let Some(s) = &mut c.split {
                            s.bot = c.bot;
                            s.artifact.x += offset.0;
                            s.artifact.y += offset.1;
                        }
                        if !focused {
                            c.focus = None;
                        }
                        controls.push(c);
                    }
                }
                controls.extend(tasks.assignment_controls());
                controls
            }
            _ => return vec![],
        };
        for c in &mut out {
            // Keep the thread button operable offline; only an authorized,
            // current primary supports an independent artifact button.
            if let Some(s) = c.split
                && self
                    .assignment_summary(c.thread)
                    .is_none_or(|s| s.primary_artifact.is_none())
            {
                c.bot.w += s.artifact.w;
                c.split = None;
                c.focus = c.focus.map(|_| false);
            }
        }
        out
    }

    pub(in crate::mainview::assignment::chat) fn half_id(
        &self,
        s: &AssignmentControl,
        artifact: bool,
    ) -> u64 {
        let mut rev = Revision::new();
        rev.u64(self.tabs().active_tab().id)
            .uuid(s.thread)
            .uuid(s.attr.as_uuid())
            .bool(s.split.is_some())
            .bool(artifact)
            .f32(s.bot.x)
            .f32(s.bot.y);
        if artifact
            && let Some(a) = self
                .assignment_summary(s.thread)
                .and_then(|s| s.primary_artifact.as_ref())
        {
            rev.uuid(a.id);
        }
        rev.finish()
    }

    pub(crate) fn assignment_half_semantics(&self, cx: &Shell) -> Vec<SemanticNode> {
        let mut out = vec![];
        let v = self.focused_view_rect();
        for s in self.assignment_halves() {
            let summary = self.assignment_summary(s.thread);
            let name = summary
                .and_then(|s| s.participants.first())
                .map_or(s.label.as_str(), |b| b.name.as_str());
            for (artifact, mut r) in
                std::iter::once((false, s.bot)).chain(s.split.map(|p| (true, p.artifact)))
            {
                r.x += v.x;
                r.y += v.y;
                let label = if artifact {
                    let Some(summary) = summary else { continue };
                    if summary.artifact_count > 1 {
                        format!(
                            "{} ({})",
                            t(cx.lang, Key::ArtifactsTitle),
                            summary.artifact_count
                        )
                    } else {
                        format!(
                            "{} {}",
                            t(cx.lang, Key::ArtifactsOpen),
                            self.assignment_primary_title(s.thread).unwrap_or_default()
                        )
                    }
                } else if s.split.is_none() && !s.label.is_empty() {
                    fill(t(cx.lang, Key::AssignmentArtifactThread), &[&s.label])
                } else if name.is_empty() {
                    t(cx.lang, Key::AssignOpenThread).to_owned()
                } else {
                    fill(t(cx.lang, Key::AssignmentArtifactThread), &[name])
                };
                out.push(
                    SemanticNode::new(
                        cx.instance(HALF, self.half_id(&s, artifact), ControlPart::ROOT),
                        Role::Button,
                    )
                    .with_bounds(r)
                    .with_label(label)
                    .with_actions([
                        Action::Click,
                        Action::Focus,
                        Action::ShowContextMenu,
                    ]),
                );
            }
        }
        out
    }

    pub(crate) fn assignment_half_focus(&self, cx: &Shell) -> Option<Occurrence> {
        let focus = self.assignment_slot.gallery.split_focus;
        for s in self.assignment_halves() {
            for a in [true, false] {
                if a && s.split.is_none() {
                    continue;
                }
                let id = self.half_id(&s, a);
                if focus == Some(id) || (focus.is_none() && s.focus == Some(a)) {
                    return Some(cx.instance(HALF, id, ControlPart::ROOT));
                }
            }
        }
        None
    }

    pub(crate) fn revise_artifacts(&self, rev: &mut Revision) {
        for l in [
            self.assignment_slot.list(true),
            self.assignment_slot.list(false),
        ]
        .into_iter()
        .flatten()
        {
            rev.uuid(l.nonce)
                .u64(l.id(l.focus))
                .bool(l.pending())
                .u64(l.offset as u64);
            for (a, r, label) in &l.hits {
                rev.u64(l.id(Some(*a)))
                    .str(label)
                    .f32(r.x)
                    .f32(r.y)
                    .f32(r.w);
            }
        }
        if let Some(id) = self.assignment_slot.gallery.split_focus {
            rev.u64(id);
        }
        for s in self.assignment_halves() {
            rev.u64(self.half_id(&s, true))
                .str(&s.label)
                .f32(s.bot.w)
                .f32(s.split.map_or(0., |s| s.artifact.w))
                .byte(match s.focus {
                    None => 0,
                    Some(false) => 1,
                    Some(true) => 2,
                });
        }
    }
}
