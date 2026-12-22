// SPDX-License-Identifier: MPL-2.0
use super::*;
use accesskit::{Action, ActionData, Role as Native};
use koru_workspace_host::accessibility::{
    ControlPart, Occurrence, Revision, SemanticNode, ViewSlot, WindowSlot,
};

impl Search {
    pub(in super::super) fn occurrence(&self, w: WindowSlot, v: ViewSlot, key: Id) -> Occurrence {
        let mut r = Revision::new();
        r.uuid(self.visit);
        if let el::Object::Model(id) = key.object {
            r.uuid(Uuid::from_u128(id));
        }
        Occurrence::instance(w, v, NAME, r.finish(), ControlPart::new(key.part))
    }
    pub(in super::super) fn focus(&self, w: WindowSlot, v: ViewSlot) -> Occurrence {
        self.occurrence(w, v, FIELD)
    }
    pub(in super::super) fn revise(&self, r: &mut Revision) {
        r.uuid(self.visit)
            .str(self.input.borrow().raw_text())
            .f32(self.scroll)
            .bool(self.frame.is_some());
        for h in &self.hits {
            r.str(&h.title)
                .str(&h.source)
                .bool(h.unread)
                .bool(self.selected == Some(h.target.key()));
        }
    }
    pub(in super::super) fn nodes(&self, w: WindowSlot, v: ViewSlot) -> Option<SemanticNode> {
        let f = self.frame.as_ref()?;
        let mut nodes = Vec::new();
        for n in &f.nodes {
            let (Some(key), Some(el::Name::Text(label))) = (n.key, &n.label) else {
                continue;
            };
            if !n.focusable {
                continue;
            }
            let id = self.occurrence(w, v, key);
            let node = if key == FIELD {
                SemanticNode::new(id, Native::TextInput)
                    .with_value(self.input.borrow().value())
                    .with_action(Action::SetValue)
            } else {
                let mut node = SemanticNode::new(id, Native::Button);
                if let Some(on) = n.selected {
                    node = node.with_toggled(on);
                }
                node
            };
            nodes.push(
                node.with_label(label.clone())
                    .with_bounds(n.hit_region().unwrap_or(n.rect))
                    .with_actions([Action::Click, Action::Focus]),
            );
        }
        Some(
            SemanticNode::new(self.occurrence(w, v, ROOT), Native::Dialog)
                .with_label(t(crate::format::lang(), Words::BotChatSearch))
                .with_bounds(f.node(ROOT)?.rect)
                .modal()
                .with_children(nodes),
        )
    }
}

impl Chats {
    pub(in super::super) fn search_action(
        &mut self,
        target: Occurrence,
        action: Action,
        data: Option<&ActionData>,
    ) -> bool {
        let Some(s) = &mut self.search else {
            return false;
        };
        let Some(id) = s.frame.as_ref().and_then(|f| {
            f.nodes
                .iter()
                .filter(|n| n.focusable)
                .filter_map(|n| n.key)
                .find(|id| s.occurrence(self.window, self.slot, *id) == target)
        }) else {
            return false;
        };
        match (action, data) {
            (Action::SetValue, Some(ActionData::Value(value))) if id == FIELD => {
                s.input.borrow_mut().set_text(&mut self.engine, value);
                s.edited(&self.roster);
                true
            }
            (Action::Focus, _) => {
                if s.hits.iter().any(|h| h.target.key() == id) {
                    s.selected = Some(id);
                    s.reveal = true;
                }
                true
            }
            (Action::Click, _) => self.choose_search(id),
            _ => false,
        }
    }
}
