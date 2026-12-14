// SPDX-License-Identifier: MPL-2.0

//! An open assignment is the window's sole accessible surface. Actions use
//! the same page, controls and pending-job guard as keyboard activation.
use super::*;
use crate::mainview::accessibility::{Shell, instance_of};
use accesskit::{Action as Request, ActionData, Role};
use koru_workspace_host::accessibility::{ControlPart, Occurrence, Revision, SemanticNode};
use koru_workspace_host::routing::{Blockers, PromptKind};

const SURFACE: &str = "bot-assignment";

impl Composer {
    fn enabled(&self, action: Action) -> bool {
        self.job.is_none() || (!self.submitting && matches!(action, Action::Cancel | Action::Close))
    }

    // Never bind an action to just a row index. The roster can refresh and
    // attachments can shift into a removed chip's position.
    fn instance(&self, owner: &Assignments, action: Option<Action>, index: usize) -> u64 {
        let mut rev = Revision::new();
        rev.uuid(self.draft.id)
            .uuid(self.draft.preparation)
            .str(&format!("{:?}", self.page));
        match action {
            Some(action) => {
                rev.str(&format!("{action:?}"));
                match action {
                    Action::Choose(i) => {
                        rev.uuid(owner.bots[i].id.as_uuid());
                    }
                    Action::Address(i) | Action::RemoveBot(i) => {
                        rev.uuid(self.draft.bots[i].id.as_uuid());
                    }
                    Action::Remove(i) => {
                        rev.uuid(self.draft.context[i].document_id);
                    }
                    Action::RemoveFile(i) => {
                        rev.uuid(self.draft.files[i].id.as_uuid());
                    }
                    Action::Context(i) => {
                        rev.uuid(self.pages[i].document_id);
                    }
                    _ => {}
                }
            }
            None => {
                rev.u64(index as u64);
            }
        }
        rev.finish()
    }
}

impl MainView {
    pub(crate) fn assignment_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        let owner = &self.assignments;
        let modal = owner.modal.as_ref()?;
        let rows = modal.rows(owner, cx.lang);
        let layout = Layout::new(modal, cx.viewport, cx.lang.is_rtl(), &rows);
        let mut title = t(cx.lang, Key::AssignToBot).to_owned();
        for (i, bot) in modal.draft.bots.iter().enumerate() {
            if i > 0 {
                title.push_str(", @");
            }
            title.push_str(&bot.name);
        }
        if let Some(key) = modal
            .error
            .or(owner.error.filter(|_| modal.page == Page::Bots))
        {
            title.push_str(". ");
            title.push_str(t(cx.lang, key));
        }
        let children = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let occurrence = cx.instance(
                    SURFACE,
                    modal.instance(owner, row.action, index),
                    ControlPart::ROOT,
                );
                let mut node = if let Some(action) = row.action {
                    let field = action == Action::Input;
                    let enabled = modal.enabled(action);
                    let mut node = SemanticNode::new(
                        occurrence,
                        if field { Role::TextInput } else { Role::Button },
                    )
                    .with_label(row.text)
                    .disabled(!enabled);
                    if enabled {
                        node = node.with_actions(vec![
                            Request::Focus,
                            if field {
                                Request::SetValue
                            } else {
                                Request::Click
                            },
                        ]);
                    }
                    if field {
                        node = node.with_value(modal.input.value());
                    }
                    if let Action::Address(index) = action {
                        node = node.with_selected(
                            modal.draft.mentions.contains(&modal.draft.bots[index].id),
                        );
                    }
                    if let Action::Context(index) = action {
                        node = node.with_selected(
                            modal
                                .draft
                                .context
                                .iter()
                                .any(|p| p.document_id == modal.pages[index].document_id),
                        );
                    }
                    node
                } else {
                    SemanticNode::new(occurrence, Role::Label).with_value(row.text)
                };
                if let Some(bounds) = layout.row(index) {
                    node = node.with_bounds(bounds);
                }
                node
            })
            .collect();
        Some(
            SemanticNode::new(
                cx.instance(
                    SURFACE,
                    modal.instance(owner, None, usize::MAX),
                    ControlPart::ROOT,
                ),
                Role::Dialog,
            )
            .with_label(title)
            .with_bounds(layout.bounds)
            .with_children(children)
            .modal(),
        )
    }

    pub(crate) fn assignment_focus(&self, cx: &Shell) -> Option<Occurrence> {
        let owner = &self.assignments;
        let m = owner.modal.as_ref()?;
        let rows = m.rows(owner, cx.lang);
        let enabled = || {
            rows.iter()
                .filter_map(|row| row.action)
                .filter(|&a| m.enabled(a))
        };
        let focus = enabled()
            .find(|&a| a == m.focus)
            .or_else(|| enabled().next());
        Some(cx.instance(
            SURFACE,
            m.instance(owner, focus, usize::MAX),
            ControlPart::ROOT,
        ))
    }

    fn assignment_target(&self, target: Occurrence) -> Option<(usize, Action)> {
        if self.blockers() != Blockers::Prompt(PromptKind::Delegate)
            || target.part != ControlPart::ROOT
        {
            return None;
        }
        let id = instance_of(target, SURFACE)?;
        let owner = &self.assignments;
        let m = owner.modal.as_ref()?;
        m.rows(owner, crate::format::lang())
            .iter()
            .enumerate()
            .find_map(|(i, row)| {
                let a = row.action?;
                (m.enabled(a) && m.instance(owner, Some(a), i) == id).then_some((i, a))
            })
    }

    pub(crate) fn assignment_is_target(&self, target: Occurrence) -> bool {
        self.assignment_target(target).is_some()
    }

    pub(crate) fn assignment_accessible_action(
        &mut self,
        target: Occurrence,
        request: Request,
        data: Option<&ActionData>,
    ) -> bool {
        let Some((index, action)) = self.assignment_target(target) else {
            return false;
        };
        let offset = self
            .assignments
            .modal
            .as_ref()
            .map(|m| {
                Layout::new(
                    m,
                    self.viewport,
                    crate::format::lang().is_rtl(),
                    &m.rows(&self.assignments, crate::format::lang()),
                )
                .reveal(index)
            })
            .unwrap_or_default();
        let Some(m) = self.assignments.modal.as_mut() else {
            return false;
        };
        match (request, data) {
            (Request::Focus, _) => {}
            (Request::SetValue, Some(ActionData::Value(value))) if action == Action::Input => {
                m.input.set_text(&mut self.engine, value);
            }
            (Request::Click, _) if action != Action::Input => {
                self.assignment_action(action);
                return true;
            }
            _ => return false,
        }
        m.focus = action;
        m.offset = offset;
        true
    }

    pub(crate) fn revise_assignment(&self, rev: &mut Revision) {
        let owner = &self.assignments;
        let Some(m) = owner.modal.as_ref() else {
            return;
        };
        rev.uuid(m.draft.id)
            .f32(m.anchor.0)
            .f32(m.anchor.1)
            .str(&format!("{:?}:{:?}", m.page, m.focus))
            .u64(m.offset as u64)
            .str(&m.input.value())
            .bool(m.job.is_some())
            .bool(m.submitting);
        for (i, row) in m.rows(owner, crate::format::lang()).iter().enumerate() {
            rev.u64(m.instance(owner, row.action, i)).str(&row.text);
        }
    }
}
