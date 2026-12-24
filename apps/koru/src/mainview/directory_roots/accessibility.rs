// SPDX-License-Identifier: MPL-2.0

//! Native semantics for the standing shared menu/Choice, with no hidden tree.
use super::super::accessibility::Shell;
use super::*;
use accesskit::{Action, Role};
use koru_workspace_host::accessibility::{
    ControlPart, ObjectKey, Occurrence, Revision, SemanticNode,
};

const CHOOSER: &str = "directory-chooser";
const CONFIRM: &str = "directory-confirm";
const ITEM: ControlPart = ControlPart::new("item");
const ANSWERS: [ControlPart; 3] = [
    ControlPart::new("answer-0"),
    ControlPart::new("answer-1"),
    ControlPart::new("answer-2"),
];

impl MainView {
    pub(crate) fn directory_modal_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        if self.file_close_open() {
            return self.file_close_semantics(cx);
        }
        let intent = self.directory_ui.generations.active_launch()?;
        if let Some((_, choice)) = &self.directory_ui.confirm {
            let mut children = Vec::new();
            for (index, label) in choice.labels().iter().enumerate() {
                let mut node =
                    SemanticNode::new(cx.instance(CONFIRM, intent, ANSWERS[index]), Role::Button)
                        .with_label(label)
                        .with_actions([Action::Click, Action::Focus]);
                if let Some(rect) = self
                    .directory_ui
                    .confirm_geometry
                    .as_ref()
                    .and_then(|(_, buttons)| buttons.get(index))
                {
                    node = node.with_bounds(*rect);
                }
                children.push(node);
            }
            let mut node = SemanticNode::new(
                cx.instance(CONFIRM, intent, ControlPart::ROOT),
                Role::Dialog,
            )
            .with_label(choice.title())
            .with_description(choice.body())
            .with_children(children)
            .modal();
            if let Some((bounds, _)) = &self.directory_ui.confirm_geometry {
                node = node.with_bounds(*bounds);
            }
            return Some(node);
        }
        let chooser = self.directory_ui.chooser.as_ref()?;
        let children = chooser
            .menu
            .items()
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let mut bounds = chooser.menu.item_rect(cx.viewport, index);
                bounds.y -= chooser.scroll;
                let node = SemanticNode::new(
                    cx.instance(CHOOSER, chooser.a11y_ids[index], ITEM),
                    if chooser.enabled[index] {
                        Role::MenuItem
                    } else {
                        Role::Heading
                    },
                )
                .with_label(&row.name)
                .with_bounds(bounds)
                .with_position(index);
                if chooser.enabled[index] {
                    node.with_actions([Action::Click, Action::Focus, Action::ScrollIntoView])
                } else {
                    node
                }
            })
            .collect();
        Some(
            SemanticNode::new(cx.instance(CHOOSER, intent, ControlPart::ROOT), Role::Menu)
                .with_label(&chooser.title)
                .with_bounds(chooser.band(cx.viewport))
                .with_children(children)
                .modal(),
        )
    }

    pub(crate) fn directory_modal_focus(&self, cx: &Shell) -> Option<Occurrence> {
        if self.file_close_open() {
            return self.file_close_focus(cx);
        }
        let intent = self.directory_ui.generations.active_launch()?;
        if let Some((_, choice)) = &self.directory_ui.confirm {
            return Some(
                cx.instance(
                    CONFIRM,
                    intent,
                    choice
                        .focused_answer()
                        .and_then(|index| ANSWERS.get(index).copied())
                        .unwrap_or(ControlPart::ROOT),
                ),
            );
        }
        let chooser = self.directory_ui.chooser.as_ref()?;
        Some(
            chooser
                .menu
                .hover
                .and_then(|index| chooser.a11y_ids.get(index))
                .map_or_else(
                    || cx.instance(CHOOSER, intent, ControlPart::ROOT),
                    |id| cx.instance(CHOOSER, *id, ITEM),
                ),
        )
    }

    pub(crate) fn directory_modal_target(&self, target: Occurrence) -> bool {
        if self.file_close_open() {
            return self.file_close_target(target);
        }
        let Some(intent) = self.directory_ui.generations.active_launch() else {
            return false;
        };
        match target.object {
            ObjectKey::Instance { kind: CONFIRM, id } => self
                .directory_ui
                .confirm
                .as_ref()
                .is_some_and(|(_, choice)| {
                    id == intent
                        && (target.part == ControlPart::ROOT
                            || ANSWERS
                                .iter()
                                .take(choice.labels().len())
                                .any(|part| *part == target.part))
                }),
            ObjectKey::Instance { kind: CHOOSER, id } => {
                self.directory_ui.chooser.as_ref().is_some_and(|chooser| {
                    (id == intent && target.part == ControlPart::ROOT)
                        || (target.part == ITEM && chooser.a11y_ids.contains(&id))
                })
            }
            _ => false,
        }
    }

    pub(crate) fn directory_modal_action(&mut self, target: Occurrence, action: Action) -> bool {
        if self.file_close_open() {
            return self.file_close_accessibility_action(target, action);
        }
        if !self.directory_modal_target(target) {
            return false;
        }
        match target.object {
            ObjectKey::Instance { kind: CONFIRM, .. } => {
                let Some(index) = ANSWERS.iter().position(|part| *part == target.part) else {
                    return false;
                };
                if !matches!(action, Action::Click | Action::Focus) {
                    return false;
                }
                let Some((_, choice)) = self.directory_ui.confirm.as_mut() else {
                    return false;
                };
                if !choice.focus_answer(index) {
                    return false;
                }
                if action == Action::Click {
                    let outcome = choice.key(&Key::Named(NamedKey::Enter));
                    self.directory_confirmation(outcome);
                }
                true
            }
            ObjectKey::Instance { kind: CHOOSER, id } => {
                let Some(chooser) = self.directory_ui.chooser.as_mut() else {
                    return false;
                };
                let Some(index) = chooser.a11y_ids.iter().position(|row| *row == id) else {
                    return false;
                };
                if !chooser.enabled[index]
                    || !matches!(
                        action,
                        Action::Click | Action::Focus | Action::ScrollIntoView
                    )
                {
                    return false;
                }
                chooser.menu.hover = Some(index);
                chooser.keep_selected_visible(self.viewport);
                if action == Action::Click {
                    self.apply_directory_selection(index);
                }
                true
            }
            _ => false,
        }
    }

    pub(crate) fn directory_modal_revision(&self, rev: &mut Revision) {
        self.file_close_revision(rev);
        if self.file_close_open() {
            return;
        }
        rev.bool(self.directory_ui.modal());
        if let Some(intent) = self.directory_ui.generations.active_launch() {
            rev.u64(intent);
        }
        if let Some((_, choice)) = &self.directory_ui.confirm {
            rev.str(choice.title()).str(choice.body()).u64(
                choice
                    .focused_answer()
                    .map_or(u64::MAX, |index| index as u64),
            );
            for label in choice.labels() {
                rev.str(label);
            }
        }
        if let Some(chooser) = &self.directory_ui.chooser {
            rev.u64(chooser.menu.hover.map_or(u64::MAX, |index| index as u64));
            for (id, row) in chooser.a11y_ids.iter().zip(chooser.menu.items()) {
                rev.u64(*id).str(&row.name);
            }
        }
    }
}
