// SPDX-License-Identifier: MPL-2.0

use super::super::accessibility::Shell;
use super::*;
use accesskit::{Action, Role};
use koru_workspace_host::accessibility::{
    ControlPart, ObjectKey, Occurrence, Revision, SemanticNode,
};

const KIND: &str = "directory-file-close";
const ANSWERS: [ControlPart; 3] = [
    ControlPart::new("answer-0"),
    ControlPart::new("answer-1"),
    ControlPart::new("answer-2"),
];

impl MainView {
    pub(crate) fn file_close_open(&self) -> bool {
        self.directory_file_close.flow.is_some()
    }

    pub(crate) fn file_close_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        let flow = self.directory_file_close.flow.as_ref()?;
        let choice = flow.choice.as_ref()?;
        let children = choice
            .labels()
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let mut node = SemanticNode::new(
                    cx.instance(KIND, flow.instance, ANSWERS[index]),
                    Role::Button,
                )
                .with_label(label)
                .with_actions([Action::Focus, Action::Click]);
                if let Some(rect) = flow
                    .geometry
                    .as_ref()
                    .and_then(|(_, buttons)| buttons.get(index))
                {
                    node = node.with_bounds(*rect);
                }
                node
            })
            .collect();
        let mut node = SemanticNode::new(
            cx.instance(KIND, flow.instance, ControlPart::ROOT),
            Role::Dialog,
        )
        .with_label(choice.title())
        .with_description(choice.body())
        .with_children(children)
        .modal();
        if let Some((rect, _)) = &flow.geometry {
            node = node.with_bounds(*rect);
        }
        Some(node)
    }
    pub(crate) fn file_close_focus(&self, cx: &Shell) -> Option<Occurrence> {
        let flow = self.directory_file_close.flow.as_ref()?;
        let part = flow
            .choice
            .as_ref()?
            .focused_answer()
            .and_then(|index| ANSWERS.get(index))
            .copied()
            .unwrap_or(ControlPart::ROOT);
        Some(cx.instance(KIND, flow.instance, part))
    }
    pub(crate) fn file_close_target(&self, target: Occurrence) -> bool {
        let Some(flow) = &self.directory_file_close.flow else {
            return false;
        };
        matches!(target.object, ObjectKey::Instance { kind: KIND, id } if id == flow.instance)
            && (target.part == ControlPart::ROOT
                || flow.choice.as_ref().is_some_and(|choice| {
                    ANSWERS
                        .iter()
                        .take(choice.labels().len())
                        .any(|part| *part == target.part)
                }))
    }
    pub(crate) fn file_close_accessibility_action(
        &mut self,
        target: Occurrence,
        action: Action,
    ) -> bool {
        if !self.file_close_target(target) {
            return false;
        }
        let Some(index) = ANSWERS.iter().position(|part| *part == target.part) else {
            return false;
        };
        if !matches!(action, Action::Focus | Action::Click) {
            return false;
        }
        let Some(choice) = self
            .directory_file_close
            .flow
            .as_mut()
            .and_then(|flow| flow.choice.as_mut())
        else {
            return false;
        };
        if !choice.focus_answer(index) {
            return false;
        }
        if action == Action::Click {
            let outcome = choice.key(&Key::Named(winit::keyboard::NamedKey::Enter));
            self.file_close_answer(outcome);
        }
        true
    }
    pub(crate) fn file_close_revision(&self, rev: &mut Revision) {
        let Some(flow) = &self.directory_file_close.flow else {
            rev.byte(0);
            return;
        };
        rev.byte(1).u64(flow.instance);
        if let Some(choice) = &flow.choice {
            rev.str(choice.title()).str(choice.body()).u64(
                choice
                    .focused_answer()
                    .map_or(u64::MAX, |index| index as u64),
            );
            for label in choice.labels() {
                rev.str(label);
            }
        }
        if let Some((rect, _)) = &flow.geometry {
            rev.f32(rect.x).f32(rect.y).f32(rect.w).f32(rect.h);
        }
    }
}
