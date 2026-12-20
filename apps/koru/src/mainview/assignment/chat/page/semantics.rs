// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::mainview::accessibility::{Shell, instance_of};
use accesskit::{Action, Role};
use koru_workspace_host::accessibility::{ControlPart, Occurrence, Revision, SemanticNode};

const SURFACE: &str = "assignment-page";
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Bubble,
    Group,
    Composer,
    Control(u64),
}

impl Bubble {
    pub(super) fn label(&self, lang: Lang) -> String {
        let mut s = format!("{}. {}", t(lang, Key::PageChat), self.name);
        if self.waiting > 0 {
            s.push_str(&format!(
                ". {} ({})",
                t(lang, Key::AssignmentNeedsYou),
                self.waiting
            ));
        }
        if self.working {
            s.push_str(&format!(". {}", t(lang, Key::AssignmentWorking)));
        }
        if self.unread {
            s.push_str(&format!(". {}", t(lang, Key::ChatsStatusUnread)));
        }
        s
    }
}
impl Page {
    fn id(&self, part: Part) -> u64 {
        let mut rev = Revision::new();
        if let Some(v) = &self.visit {
            rev.uuid(v.opening);
        }
        match part {
            Part::Bubble => {
                rev.uuid(self.nonce);
            }
            Part::Group => {
                rev.str("group");
            }
            Part::Composer => {
                rev.str("composer");
            }
            Part::Control(id) => {
                rev.u64(id);
            }
        }
        rev.finish()
    }
    fn occurrence(&self, cx: &Shell, part: Part) -> Occurrence {
        cx.instance(SURFACE, self.id(part), ControlPart::ROOT)
    }
    fn visible_part(&self, id: u64) -> Option<Part> {
        let bounds = self.bounds?;
        if self.bubble.is_some()
            && id == self.id(Part::Bubble)
            && self.panel.is_none_or(|c| c.y + c.h <= bounds.bubble.y)
        {
            return Some(Part::Bubble);
        }
        bounds.chat?;
        let view = self.live()?;
        if id == self.id(Part::Composer) && !view.showing_card() && view.body().is_some() {
            return Some(Part::Composer);
        }
        view.controls().into_iter().find_map(|(key, _, _, active)| {
            let part = Part::Control(key);
            (active && id == self.id(part)).then_some(part)
        })
    }
}
impl MainView {
    pub(crate) fn page_semantics(&self, cx: &Shell) -> Vec<SemanticNode> {
        let mut out = vec![];
        let p = &self.assignment_slot.page;
        let Some(bounds) = p.bounds.filter(|_| self.page_visible()) else {
            return out;
        };
        if let Some(bubble) = &p.bubble
            && p.panel.is_none_or(|c| c.y + c.h <= bounds.bubble.y)
        {
            out.push(
                SemanticNode::new(p.occurrence(cx, Part::Bubble), Role::Button)
                    .with_label(bubble.label(cx.lang))
                    .with_bounds(bounds.bubble)
                    .with_actions([Action::Focus, Action::Click]),
            );
        }
        if self.assignment_slot.covers_chat() {
            out.extend(self.page_controls_semantics(cx));
            return out;
        }
        let Some(chat) = bounds.chat else { return out };
        let mut children = self
            .page_controls_semantics(cx)
            .into_iter()
            .collect::<Vec<_>>();
        let label = t(cx.lang, Key::PageChat);
        if let Some(v) = p.live() {
            for (id, label, mut r, button) in v.controls() {
                r.x += chat.x;
                r.y += chat.y;
                let role = if button { Role::Button } else { Role::Label };
                let mut node = SemanticNode::new(p.occurrence(cx, Part::Control(id)), role)
                    .with_label(label.clone())
                    .with_bounds(r);
                if let Some(value) = v.field_value(id) {
                    node = SemanticNode::new(p.occurrence(cx, Part::Control(id)), Role::TextInput)
                        .with_label(label)
                        .with_bounds(r)
                        .with_value(value)
                        .with_actions([Action::Focus, Action::SetValue]);
                } else if button {
                    node = node.with_actions([Action::Focus, Action::Click]);
                }
                children.push(node);
            }
            if !v.showing_card()
                && let Some(body) = v.body()
            {
                let mut r = v.surface().composer_box();
                r.x += chat.x + body.x;
                r.y += chat.y + body.y;
                children.push(
                    SemanticNode::new(p.occurrence(cx, Part::Composer), Role::MultilineTextInput)
                        .with_label(t(cx.lang, Key::AiReplyReply))
                        .with_bounds(r)
                        .with_actions([Action::Focus]),
                );
            }
        }
        out.push(
            SemanticNode::new(p.occurrence(cx, Part::Group), Role::Group)
                .with_label(label)
                .with_bounds(p.panel.unwrap_or(chat))
                .with_children(children),
        );
        out
    }
    pub(crate) fn page_focus_node(&self, cx: &Shell) -> Option<Occurrence> {
        if !self.page_has_focus() {
            return None;
        }
        let p = &self.assignment_slot.page;
        let bounds = p.bounds?;
        let part = match p.focus? {
            Focus::Bubble if p.panel.is_none_or(|c| c.y + c.h <= bounds.bubble.y) => Part::Bubble,
            _ => {
                if let Some(id) = self.page_controls_focus(cx) {
                    return Some(id);
                }
                bounds.chat?;
                if let Some(view) = p.live().filter(|v| v.body().is_some()) {
                    view.focused_id().map_or(
                        if view.showing_card() {
                            Part::Group
                        } else {
                            Part::Composer
                        },
                        Part::Control,
                    )
                } else {
                    Part::Group
                }
            }
        };
        Some(p.occurrence(cx, part))
    }
    #[cfg(test)]
    pub(crate) fn page_action(&mut self, target: Occurrence, action: Action) -> Option<bool> {
        self.page_action_data(target, action, None)
    }

    pub(crate) fn page_action_data(
        &mut self,
        target: Occurrence,
        action: Action,
        data: Option<&accesskit::ActionData>,
    ) -> Option<bool> {
        let id = instance_of(target, SURFACE)?;
        let p = &self.assignment_slot.page;
        if target.part != ControlPart::ROOT || !self.page_visible() || self.blockers().is_blocking()
        {
            return Some(false);
        }
        let Some(part) = p.visible_part(id) else {
            return Some(false);
        };
        let thread = if part == Part::Bubble {
            p.bubble.as_ref().unwrap().thread
        } else {
            p.visit.as_ref().unwrap().thread
        };
        if (part == Part::Bubble || p.visit.as_ref().is_some_and(|v| v.require_origin))
            && !p
                .rows
                .iter()
                .any(|r| r.target.thread() == thread && self.page_present(p.owner.unwrap(), r))
        {
            return Some(false);
        }
        if part != Part::Bubble {
            if self.assignment_slot.covers_chat() {
                return Some(false);
            }
            if let Some(p) = self.assignment_slot.current.as_mut() {
                p.header.focus = None;
            }
        }
        Some(match (part, action) {
            (Part::Control(key), Action::SetValue) => {
                let Some(accesskit::ActionData::Value(value)) = data else {
                    return Some(false);
                };
                self.assignment_slot
                    .page
                    .live_mut()
                    .is_some_and(|v| v.set_value(key, value))
            }
            (Part::Bubble, Action::Click) => {
                self.finish_page_chat(false, true) || self.start_page_chat()
            }
            (Part::Bubble, Action::Focus) => self.focus_page_bubble(),
            (Part::Composer, Action::Focus) => {
                self.focus_page(Focus::Chat);
                self.assignment_slot
                    .page
                    .live_mut()
                    .unwrap()
                    .focus_composer();
                true
            }
            (Part::Control(key), Action::Focus | Action::Click) => {
                if !self
                    .assignment_slot
                    .page
                    .live_mut()
                    .unwrap()
                    .accessible_action(key, action)
                {
                    return Some(false);
                }
                self.focus_page(Focus::Chat);
                self.page_requests();
                true
            }
            _ => false,
        })
    }
    pub(crate) fn revise_page(&self, rev: &mut Revision) {
        let p = &self.assignment_slot.page;
        let Some(bounds) = p.bounds.filter(|_| self.page_visible()) else {
            return;
        };
        self.revise_assignment_chat(rev);
        if let Some(bubble) = &p.bubble {
            rev.str(&bubble.label(crate::format::lang()));
        }
        rev.uuid(p.nonce)
            .bool(self.page_has_focus())
            .bool(p.focus == Some(Focus::Bubble));
        for r in std::iter::once(bounds.bubble).chain(bounds.chat) {
            rev.f32(r.x).f32(r.y).f32(r.w).f32(r.h);
        }
        if let Some(v) = &p.visit {
            rev.uuid(v.opening);
            if let Some(error) = self.assignment_slot.current.as_ref().and_then(|p| p.error) {
                rev.str(t(crate::format::lang(), error));
            }
        }
        if let Some(view) = p.live() {
            view.revise(rev);
        }
    }
}
