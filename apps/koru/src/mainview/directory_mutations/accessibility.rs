// SPDX-License-Identifier: MPL-2.0
use super::super::accessibility::Shell;
use super::*;
use accesskit::{Action, Role};
use koru_workspace_host::accessibility::{
    ControlPart, ObjectKey, Occurrence, Revision, SemanticNode,
};
const KIND: &str = "directory-name";
const FIELD: ControlPart = ControlPart::new("field");
impl MainView {
    pub(crate) fn directory_name_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        let draft = self.directory_mutations.draft.as_ref()?;
        let prompt = self.new_document.as_ref()?;
        let (title, value, bounds, hint) = prompt.directory_name_access(cx.viewport)?;
        let field = SemanticNode::new(cx.instance(KIND, draft.request, FIELD), Role::TextInput)
            .with_label(label(koru_i18n::Key::DirectoryEntryName))
            .with_value(value)
            .with_bounds(bounds)
            .with_action(Action::Focus);
        Some(
            SemanticNode::new(
                cx.instance(KIND, draft.request, ControlPart::ROOT),
                Role::Dialog,
            )
            .with_label(title)
            .with_description(hint.unwrap_or(label(koru_i18n::Key::DirectoryEntryHint)))
            .with_bounds(new_document::NewDocument::panel(cx.viewport))
            .with_children(vec![field])
            .modal(),
        )
    }
    pub(crate) fn directory_name_focus(&self, cx: &Shell) -> Option<Occurrence> {
        self.new_document
            .as_ref()?
            .directory_name_access(cx.viewport)?;
        Some(cx.instance(
            KIND,
            self.directory_mutations.draft.as_ref()?.request,
            FIELD,
        ))
    }
    pub(crate) fn directory_name_target(&self, target: Occurrence) -> bool {
        self.blockers()==koru_workspace_host::routing::Blockers::Prompt(koru_workspace_host::routing::PromptKind::NewDocument)
            && self.new_document.as_ref().and_then(|prompt|prompt.directory_name_access(self.viewport)).is_some()
            && self.directory_mutations.draft.as_ref().is_some_and(|draft|matches!(target.object,ObjectKey::Instance{kind:KIND,id} if id==draft.request))
            && (target.part==FIELD || target.part==ControlPart::ROOT)
    }
    pub(crate) fn directory_name_action(&self, target: Occurrence, action: Action) -> bool {
        self.directory_name_target(target) && target.part == FIELD && action == Action::Focus
    }
    pub(crate) fn directory_name_revision(&self, rev: &mut Revision) {
        if let (Some(draft), Some((title, value, _, hint))) = (
            &self.directory_mutations.draft,
            self.new_document
                .as_ref()
                .and_then(|prompt| prompt.directory_name_access(self.viewport)),
        ) {
            rev.u64(draft.request)
                .str(title)
                .str(value)
                .str(hint.unwrap_or(""));
        }
    }
}
