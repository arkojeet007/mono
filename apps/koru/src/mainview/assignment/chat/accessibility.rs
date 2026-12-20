// SPDX-License-Identifier: MPL-2.0

use super::{
    header::{Control, SURFACE},
    *,
};
use crate::mainview::accessibility::{Shell, instance_of};
use accesskit::{Action, Role};
use koru_i18n::{Lang, t};
use koru_workspace_host::accessibility::{ControlPart, Occurrence, Revision, SemanticNode};

impl Details {
    fn instance(&self, control: Option<Control>) -> u64 {
        let mut rev = Revision::new();
        rev.uuid(self.nonce).uuid(self.rooms.generation);
        if let Some(thread) = self.thread {
            rev.uuid(thread.as_uuid());
        }
        if let Some(control) = control {
            rev.str(&format!("{control:?}"));
            if control == Control::Stop
                && let Some(summary) = self.summary()
            {
                rev.u64(summary.updated_at_ms as u64);
            }
            if let Control::Pick(i) | Control::EntryMetrics(i) = control
                && let Some(entry) = self.rooms.entry(i)
            {
                rev.uuid(entry.id);
            }
            if control == Control::Origin
                && let Some(source) = self.summary().and_then(|s| s.origin.as_ref())
            {
                rev.uuid(source.workspace_id);
                if let Some(document) = source.document_id {
                    rev.uuid(document);
                }
                if let Some(node) = source.node_id {
                    rev.uuid(node);
                }
            }
        }
        rev.finish()
    }

    fn occurrence(&self, cx: &Shell, control: Option<Control>) -> Occurrence {
        cx.instance(SURFACE, self.instance(control), ControlPart::ROOT)
    }

    fn label(&self, lang: Lang) -> String {
        let mut name = if self.rooms.overlay() {
            t(lang, self.rooms.heading()).to_owned()
        } else {
            format!("{}. {}", self.names(lang), self.status(lang))
        };
        if let Some(key) = self.rooms.notice {
            name.push_str(&format!(". {}", t(lang, key)))
        }
        if self.rooms.held.is_some()
            && !self.rooms.overlay()
            && self.list.is_none()
            && let Some((speaker, body)) = self.rooms.message(lang)
        {
            name.push_str(&format!(". {speaker}. {body}"));
        }
        name
    }
}

impl MainView {
    pub(crate) fn page_controls_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        let p = self.assignment_slot.current.as_ref()?;
        let mut children: Vec<_> = p
            .header
            .controls()
            .map(|(c, r)| {
                let label = if c == Control::Artifacts {
                    format!(
                        "{} ({})",
                        c.label(cx.lang),
                        p.summary().map_or(0, |s| s.artifact_count)
                    )
                } else {
                    p.room_label(c, cx.lang)
                };
                let mut node = SemanticNode::new(p.occurrence(cx, Some(c)), Role::Button)
                    .with_label(label)
                    .with_bounds(r)
                    .with_actions(vec![Action::Focus, Action::Click]);
                if matches!(c, Control::Thread | Control::Artifacts) {
                    node = node.with_selected((c == Control::Artifacts) == p.list.is_some());
                }
                node
            })
            .collect();
        for member in p.rooms.members_page() {
            if let Some(bounds) = p.header.member_bounds(member.bot_id) {
                let mut id = Revision::new();
                id.uuid(p.nonce)
                    .uuid(p.rooms.generation)
                    .uuid(member.bot_id);
                let mut name = rooms::participant_label(member, cx.lang);
                if p.rooms.room.as_ref().and_then(|r| r.lead_bot) == Some(member.bot_id) {
                    name.push_str(&format!(" · {}", t(cx.lang, Key::RoomPaneLead)));
                }
                children.push(
                    SemanticNode::new(
                        cx.instance("room-member", id.finish(), ControlPart::ROOT),
                        Role::Label,
                    )
                    .with_label(name)
                    .with_bounds(bounds),
                );
            }
        }
        if p.list.is_some() {
            children.extend(self.artifact_semantics(cx, false));
        }
        Some(
            SemanticNode::new(p.occurrence(cx, None), Role::Group)
                .with_label(p.label(cx.lang))
                .with_bounds(p.header.area()?)
                .with_actions(vec![Action::Focus])
                .with_children(children),
        )
    }

    pub(crate) fn page_controls_focus(&self, cx: &Shell) -> Option<Occurrence> {
        let p = self.assignment_slot.current.as_ref()?;
        if let Some(c) = p.header.focus {
            return Some(p.occurrence(cx, Some(c)));
        }
        if p.list.is_some() {
            return self.artifact_focus(cx, false);
        }
        self.assignment_slot
            .covers_chat()
            .then(|| p.occurrence(cx, None))
    }

    pub(crate) fn page_controls_action(&mut self, target: Occurrence, action: Action) -> bool {
        if !self.page_owner_current()
            || self.blockers().is_blocking()
            || (self.bot_context.floating
                && self.bot_context_current()
                && self.bot_context_unobstructed())
        {
            return false;
        }
        let Some(p) = self.assignment_slot.current.as_ref() else {
            return false;
        };
        let control = if let Some(id) = instance_of(target, SURFACE) {
            let c = p
                .header
                .controls()
                .map(|(c, _)| c)
                .find(|c| p.instance(Some(*c)) == id);
            if target.part != ControlPart::ROOT || (c.is_none() && id != p.instance(None)) {
                return false;
            }
            match action {
                Action::Click if c.is_some() => {
                    self.focus_page_chat();
                    return self.run_assignment_control(c.unwrap());
                }
                Action::Focus => c,
                _ => return false,
            }
        } else {
            return false;
        };
        self.focus_page_chat();
        self.assignment_slot.current.as_mut().unwrap().header.focus = control;
        true
    }

    pub(crate) fn revise_assignment_chat(&self, rev: &mut Revision) {
        let Some(p) = self.assignment_slot.current.as_ref() else {
            return;
        };
        rev.uuid(p.nonce)
            .u64(p.instance(p.header.focus))
            .str(p.status(crate::format::lang()))
            .uuid(p.rooms.generation);
        if let Some(s) = &p.session {
            rev.str(&s.bot.name).u64(s.summary.artifact_count);
        }
        for (control, r) in p.header.controls() {
            rev.u64(p.instance(Some(control)))
                .f32(r.x)
                .f32(r.y)
                .f32(r.w)
                .f32(r.h);
        }
    }
}
