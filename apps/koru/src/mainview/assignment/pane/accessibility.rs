// SPDX-License-Identifier: MPL-2.0

use super::{
    header::{Control, SURFACE},
    *,
};
use crate::mainview::accessibility::{Shell, instance_of};
use accesskit::{Action, Role};
use koru_i18n::{Lang, t};
use koru_workspace_host::accessibility::{ControlPart, Occurrence, Revision, SemanticNode};

impl Pane {
    fn instance(&self, control: Option<Control>) -> u64 {
        let mut rev = Revision::new();
        rev.uuid(self.nonce).uuid(self.rooms.generation);
        if let Some(thread) = self.thread {
            rev.uuid(thread.as_uuid());
        }
        if let Some(control) = control {
            rev.str(&format!("{control:?}"));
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
    pub(crate) fn assignment_pane_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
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
        if p.list.is_some() {
            children.extend(self.artifact_semantics(cx, false));
        } else if p.session.is_some() && !p.rooms.overlay() {
            children.extend(self.assignment_pane_card_semantics(cx));
        }
        Some(
            SemanticNode::new(p.occurrence(cx, None), Role::Group)
                .with_label(p.label(cx.lang))
                .with_bounds(self.ai_rect())
                .with_actions(vec![Action::Focus])
                .with_children(children),
        )
    }

    pub(crate) fn assignment_pane_focus(&self, cx: &Shell) -> Option<Occurrence> {
        let p = self.assignment_slot.current.as_ref()?;
        if let Some(c) = p.header.focus {
            return Some(p.occurrence(cx, Some(c)));
        }
        if p.list.is_some() {
            return self.artifact_focus(cx, false);
        }
        if p.session.is_some()
            && !p.rooms.overlay()
            && let Some(focus) = self.assignment_pane_card_focus(cx)
        {
            return Some(focus);
        }
        Some(p.occurrence(cx, None))
    }

    pub(crate) fn assignment_pane_action(&mut self, target: Occurrence, action: Action) -> bool {
        if !self.ai_visible()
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
        if p.tab != self.tabs().active_tab().id || p.workspace != self.current_workspace() {
            return false;
        }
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
                Action::Click if c.is_some() => return self.run_assignment_control(c.unwrap()),
                Action::Focus => c,
                _ => return false,
            }
        } else if p.session.is_some()
            && !p.rooms.overlay()
            && p.list.is_none()
            && self.assignment_pane_card_action(target, action)
        {
            None
        } else {
            return false;
        };
        self.ai_focused = true;
        self.chrome_focus = None;
        self.explore.clear_focus();
        self.assignment_slot.current.as_mut().unwrap().header.focus = control;
        true
    }

    pub(crate) fn revise_assignment_pane(&self, rev: &mut Revision) {
        let Some(p) = self.assignment_slot.current.as_ref() else {
            return;
        };
        rev.uuid(p.nonce)
            .u64(p.instance(p.header.focus))
            .str(p.status(crate::format::lang()))
            .uuid(p.rooms.generation);
        if let Some(s) = &p.session {
            rev.str(&s.bot.name)
                .u64(s.summary.artifact_count)
                .u64(self.ai_chat.attention_card_revision());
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
