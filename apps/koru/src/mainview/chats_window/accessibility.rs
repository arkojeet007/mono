// SPDX-License-Identifier: MPL-2.0
//! Publish the same roster, card controls, conversation and details as in
//! the main window. A modal sheet or menu temporarily owns the whole tree.
use super::super::{
    accessibility::{Shell, bot_key, bot_occurrence, bot_tab_semantics, instance_of, queue_nodes},
    bot_context::panel_semantics,
    new_bot,
};
use super::*;
use crate::panes::explore::accessibility::{Context, bots};
use accesskit::{Action, ActionData, Role};
use koru_workspace_host::accessibility::{
    ControlPart, Occurrence, Revision, SemanticNode, ViewSlot,
};

const MENU: &str = "chats-window-menu";
const DETAILS: &str = "chats-window-context";

impl Chats {
    fn cx(&self, view: ViewSlot) -> Shell {
        Shell {
            window: self.window,
            view,
            viewport: self.viewport,
            lang: crate::format::lang(),
        }
    }
    fn list_cx(&self, view: ViewSlot) -> Context {
        Context {
            window: self.window,
            view,
            viewport: self.viewport,
            area: self.list,
            rail: Rect::new(0., 0., 0., 0.),
            lang: crate::format::lang(),
        }
    }
    // The same controls recur across chats. Retire their actions every time
    // the user leaves, including when returning to a cached conversation.
    fn small_id(&self, id: u64) -> u64 {
        let mut rev = Revision::new();
        rev.u64(self.visit).u64(id);
        rev.finish()
    }
    pub(super) fn revision(&self) -> u64 {
        let mut r = Revision::new();
        if let Some(s) = &self.search {
            s.revise(&mut r);
        }
        r.f32(self.viewport.0)
            .f32(self.viewport.1)
            .f32(self.list.w)
            .f32(self.body.w)
            .u64(self.visit)
            .u64(self.focus as u64)
            .str(t(
                crate::format::lang(),
                self.voice.notice.map_or(Words::BotsTitle, |n| n.0),
            ));
        if let Some(menu) = &self.menu {
            r.u64(menu.popup.row_instance(0))
                .u64(menu.popup.hover.unwrap_or(usize::MAX) as u64);
        }
        if let Some(dialog) = self.voice.consent.as_ref() {
            r.str(dialog.body())
                .bool(dialog.focused() == Some(koru_ui::confirm::Outcome::Confirm));
        }
        if let Some(dialog) = self.creation.dialog() {
            dialog.revise(&mut r);
        }
        if let Some(form) = self.roster.room_form() {
            form.revise(&mut r);
        }
        bots::revise(&self.roster, &mut r);
        r.bool(self.room_chip)
            .bool(self.section.is_some())
            .bool(self.in_queue)
            .bool(self.compact)
            .bool(self.rail_hidden())
            .str(self.compact_focus.map_or("", compact::Button::part));
        if let Some(s) = self.small() {
            s.view.revise(&mut r);
        }
        if let Some(room) = self.current_room() {
            r.u64(room.revision).str(&room.title);
        }
        if let Some(view) = self
            .active
            .and_then(|id| self.visits.get(&id))
            .and_then(Visit::bot)
        {
            view.revise(&mut r);
        } else if let Some(queue) = self.queue.as_ref() {
            queue.revise(&mut r);
        }
        if let Some(data) = &self.panel.data {
            r.u64(data.instance)
                .u64(data.revision)
                .f32(self.panel.scroll)
                .str(&self.panel.search_value())
                .bool(data.loading);
            if let Some(s) = data.routines.as_ref() {
                r.u64(s.revision);
            }
            for key in self.panel.keys() {
                r.u64(self.panel.occurrence(key).unwrap_or_default());
            }
        }
        r.finish()
    }
    pub(super) fn nodes(&self, view: ViewSlot) -> Vec<SemanticNode> {
        if let Some(s) = &self.search {
            return s.nodes(self.window, view).into_iter().collect();
        }
        if let Some(dialog) = self.creation.dialog() {
            return new_bot::dialog_semantics(dialog, &self.cx(view))
                .into_iter()
                .collect();
        }
        if let Some(form) = self.roster.room_form() {
            return form.semantics(self.window, view).into_iter().collect();
        }
        let cx = self.cx(view);
        if let Some(dialog) = self.voice.consent.as_ref() {
            return crate::input_engine::with(|engine| {
                let mut children = vec![
                    SemanticNode::new(
                        cx.instance("voice-consent-body", self.visit, ControlPart::ROOT),
                        Role::Label,
                    )
                    .with_label(dialog.body())
                    .with_bounds(dialog.body_rect(engine, self.viewport)),
                ];
                children.extend(dialog.answers(engine, self.viewport).into_iter().map(
                    |(answer, label, rect)| {
                        SemanticNode::new(
                            cx.instance("voice-consent", self.visit, consent_part(answer)),
                            if dialog.default_action() == Some(answer) {
                                Role::DefaultButton
                            } else {
                                Role::Button
                            },
                        )
                        .with_label(label)
                        .with_bounds(rect)
                        .with_action(Action::Click)
                    },
                ));
                vec![
                    SemanticNode::new(
                        cx.instance("voice-consent", self.visit, ControlPart::ROOT),
                        Role::Dialog,
                    )
                    .with_label(dialog.title())
                    .with_description(dialog.body())
                    .with_bounds(dialog.panel(engine, self.viewport))
                    .modal()
                    .with_children(children),
                ]
            });
        }
        if let Some(m) = &self.menu {
            return m
                .popup
                .items()
                .iter()
                .enumerate()
                .filter(|(_, action)| **action != MenuAction::Divider)
                .flat_map(|(i, action)| {
                    let row = SemanticNode::new(
                        cx.instance(MENU, m.popup.row_instance(i), ControlPart::ROOT),
                        Role::MenuItem,
                    )
                    .with_label(action.label().into_owned())
                    .with_bounds(m.popup.item_rect(self.viewport, i))
                    .with_actions([Action::Click, Action::Focus]);
                    let edit = matches!(action, MenuAction::ThreadPick(pick) if pick.routine)
                        .then(|| m.popup.control_rect(self.viewport, i, 0))
                        .flatten()
                        .map(|rect| {
                            SemanticNode::new(
                                cx.instance(
                                    MENU,
                                    m.popup.control_instance(i, 0),
                                    ControlPart::ROOT,
                                ),
                                Role::Button,
                            )
                            .with_label(t(crate::format::lang(), Words::RoutineEditorHeading))
                            .with_bounds(rect)
                            .with_actions([Action::Click, Action::Focus])
                        });
                    std::iter::once(row).chain(edit)
                })
                .collect();
        }
        let mut out = Vec::new();
        if let Some(rect) = self.context_button() {
            out.push(
                SemanticNode::new(
                    cx.instance(DETAILS, self.visit, ControlPart::ROOT),
                    Role::Button,
                )
                .with_label(MenuAction::ThreadDetails.label().into_owned())
                .with_bounds(rect)
                .with_toggled(self.section.is_some())
                .with_actions([Action::Click]),
            );
        }
        if self.compact && !self.panel.floating {
            if self.split_chat() && !self.rail_hidden() {
                out.extend(bots::semantics(
                    &self.roster,
                    &self.list_cx(view),
                    self.list.y,
                ));
            }
            if let Some(s) = self.small() {
                for (id, label, mut rect, action) in s.view.controls() {
                    rect.x += self.body.x;
                    rect.y += self.body.y;
                    let target = cx.instance("compact-chat", self.small_id(id), ControlPart::ROOT);
                    let node = if let Some(text) = s.view.field_value(id) {
                        SemanticNode::new(target, Role::MultilineTextInput)
                            .with_value(text)
                            .with_actions([Action::SetValue, Action::Focus, Action::Click])
                    } else if action {
                        SemanticNode::new(target, Role::Button)
                            .with_actions([Action::Click, Action::Focus])
                    } else {
                        SemanticNode::new(target, Role::Heading)
                    };
                    out.push(node.with_label(label).with_bounds(rect));
                }
                if !s.view.showing_card()
                    && let Some(body) = s.view.body()
                {
                    let mut composer = s.view.surface().composer_box();
                    composer.x += self.body.x + body.x;
                    composer.y += self.body.y + body.y;
                    out.push(
                        SemanticNode::new(
                            cx.instance("compact-composer", self.visit, ControlPart::ROOT),
                            Role::MultilineTextInput,
                        )
                        .with_label(t(cx.lang, Words::AiReplyReply))
                        .with_bounds(composer)
                        .with_action(Action::Focus),
                    );
                }
            } else {
                if let Some((_, frame)) = &self.chrome
                    && let Some(n) = frame.node(el::Key::surface("compact-chat", "heading"))
                {
                    out.push(
                        SemanticNode::new(
                            cx.surface("compact-chat", ControlPart::new("heading")),
                            Role::Heading,
                        )
                        .with_label(t(
                            cx.lang,
                            self.voice.notice.map_or(self.compact_title(), |n| n.0),
                        ))
                        .with_bounds(n.rect),
                    );
                }
                for &b in self.buttons() {
                    if let Some(rect) = self.button_bounds(b) {
                        out.push(
                            SemanticNode::new(
                                cx.instance(
                                    "compact-button",
                                    self.visit,
                                    ControlPart::new(b.part()),
                                ),
                                Role::Button,
                            )
                            .with_label(t(cx.lang, self.compact_label(b)))
                            .with_bounds(rect)
                            .with_actions([Action::Focus, Action::Click]),
                        );
                    }
                }
                if self.on_list() {
                    out.extend(bots::semantics(
                        &self.roster,
                        &self.list_cx(view),
                        self.list.y,
                    ));
                } else if let Some(q) = &self.queue {
                    out.extend(queue_nodes(&cx, q, self.body));
                }
            }
        } else if !self.panel.floating {
            if let Some((notice, _)) = self.voice.notice {
                out.push(
                    SemanticNode::new(
                        cx.surface("chats-window", ControlPart::new("title")),
                        Role::Label,
                    )
                    .with_label(t(cx.lang, notice))
                    .with_bounds(Rect::new(
                        0.,
                        0.,
                        self.viewport.0,
                        theme::CAPTION_H,
                    )),
                );
            }
            out.extend(bots::semantics(
                &self.roster,
                &self.list_cx(view),
                self.list.y,
            ));
            if let Some(bot) = self
                .active
                .and_then(|id| self.visits.get(&id))
                .and_then(Visit::bot)
            {
                out.push(bot_tab_semantics(&cx, bot, self.body));
            } else if let Some((title, members)) = self.room_label()
                && let Some(rect) = self.room_button()
            {
                out.push(
                    SemanticNode::new(
                        cx.instance("room-chip", self.visit, ControlPart::ROOT),
                        Role::Button,
                    )
                    .with_label(format!(
                        "{} · {title} · {members}",
                        t(cx.lang, Words::QueueRoom)
                    ))
                    .with_bounds(rect)
                    .with_actions([Action::Focus, Action::Click]),
                );
            } else if self.active.is_none()
                && let Some(queue) = &self.queue
            {
                out.extend(queue_nodes(&cx, queue, self.body));
            }
        }
        out.extend(panel_semantics(&self.panel, &cx));
        out
    }
    pub(super) fn focused_control(&self, view: ViewSlot) -> Option<Occurrence> {
        if let Some(s) = &self.search {
            return Some(s.focus(self.window, view));
        }
        if let Some(dialog) = self.creation.dialog() {
            return Some(new_bot::occurrence_of(&self.cx(view), dialog.focus()));
        }
        if let Some(form) = self.roster.room_form() {
            return Some(form.focused(self.window, view));
        }
        let cx = self.cx(view);
        if let Some(dialog) = self.voice.consent.as_ref() {
            return Some(cx.instance(
                "voice-consent",
                self.visit,
                dialog.focused().map_or(ControlPart::ROOT, consent_part),
            ));
        }
        if let Some(m) = &self.menu {
            return Some(cx.instance(
                MENU,
                m.popup.row_instance(m.popup.hover?),
                ControlPart::ROOT,
            ));
        }
        if let Some(b) = self.compact_focus {
            return Some(cx.instance("compact-button", self.visit, ControlPart::new(b.part())));
        }
        if self.focus == Focus::Chat
            && let Some(s) = self.small()
        {
            if let Some(id) = s.view.focused_id() {
                return Some(cx.instance("compact-chat", self.small_id(id), ControlPart::ROOT));
            }
            return (!s.view.showing_card() && s.view.body().is_some())
                .then(|| cx.instance("compact-composer", self.visit, ControlPart::ROOT));
        }
        if self.room_chip {
            return Some(cx.instance("room-chip", self.visit, ControlPart::ROOT));
        }
        match self.focus {
            Focus::List => bots::focus_occurrence(&self.roster, &self.list_cx(view)),
            Focus::Pane => Some(cx.instance(
                library::SURFACE,
                self.panel.occurrence(self.panel.focus?)?,
                ControlPart::ROOT,
            )),
            Focus::Chat => {
                if let Some(id) = self.active {
                    Some(bot_occurrence(&cx, self.visits.get(&id)?.bot()?.focus()?))
                } else {
                    Some(cx.instance(
                        "bot-queue",
                        self.queue.as_ref()?.focused_id()?,
                        ControlPart::ROOT,
                    ))
                }
            }
        }
    }
    pub(super) fn perform(
        &mut self,
        target: Occurrence,
        action: Action,
        data: Option<&ActionData>,
    ) -> bool {
        if target.window != self.window || target.view != self.slot {
            return false;
        }
        if self.search.is_some() {
            return self.search_action(target, action, data);
        }
        if let Some(dialog) = self.creation.dialog_mut() {
            let Some(key) = new_bot::new_bot_key(target) else {
                return false;
            };
            let outcome = new_bot::apply_dialog_action(dialog, key, action, data);
            return self.settle_creation(outcome);
        }
        if let Some(form) = self.roster.room_form_mut() {
            return form.action(&mut self.engine, target, action, data);
        }
        if self.voice.consent.is_some() {
            if action != Action::Click || instance_of(target, "voice-consent") != Some(self.visit) {
                return false;
            }
            use koru_ui::confirm::Outcome;
            return [Outcome::Confirm, Outcome::Cancel]
                .into_iter()
                .find(|a| consent_part(*a) == target.part)
                .is_some_and(|a| self.consent(a));
        }
        if let Some(m) = self.menu.as_mut() {
            let Some(id) = instance_of(target, MENU) else {
                return false;
            };
            if let Some((i, 0)) = m.popup.control_of_instance(id) {
                return match action {
                    Action::Click => self.choose_routine_pencil(i),
                    Action::Focus => {
                        m.popup.hover = Some(i);
                        true
                    }
                    _ => false,
                };
            }
            let Some(i) = (0..m.popup.items().len()).find(|i| m.popup.row_instance(*i) == id)
            else {
                return false;
            };
            return match action {
                Action::Focus => {
                    m.popup.hover = Some(i);
                    true
                }
                Action::Click => self.choose(Some(i)),
                _ => false,
            };
        }
        if let Some(id) = instance_of(target, DETAILS) {
            return id == self.visit && action == Action::Click && self.toggle_details();
        }
        if let Some(id) = instance_of(target, library::SURFACE) {
            self.sync_panel();
            let Some(key) = self.panel.key_for_occurrence(id) else {
                return false;
            };
            let Some(task) = self.panel.action(key) else {
                return false;
            };
            return match action {
                Action::Click => self.pane_action(task),
                Action::Focus => {
                    self.focus_on(Focus::Pane);
                    self.panel.focus = Some(key);
                    self.panel.reveal();
                    true
                }
                _ => false,
            };
        }
        if self.panel.floating {
            return false;
        }
        if let Some(id) = instance_of(target, "compact-button") {
            if id != self.visit {
                return false;
            }
            let Some(&b) = self
                .buttons()
                .iter()
                .find(|b| target.part == ControlPart::new(b.part()))
            else {
                return false;
            };
            return match action {
                Action::Focus => {
                    self.compact_focus = Some(b);
                    true
                }
                Action::Click => self.compact_action(b),
                _ => false,
            };
        }
        if let Some(id) = instance_of(target, "compact-composer") {
            if id != self.visit || action != Action::Focus {
                return false;
            }
            let Some(s) = self
                .small_mut()
                .filter(|s| !s.view.showing_card() && s.view.body().is_some())
            else {
                return false;
            };
            s.view.focus_composer();
            self.focus_on(Focus::Chat);
            return true;
        }
        if let Some(id) = instance_of(target, "compact-chat") {
            let Some((key, _, _, _)) = self.small().and_then(|s| {
                s.view
                    .controls()
                    .into_iter()
                    .find(|(key, _, _, active)| *active && self.small_id(*key) == id)
            }) else {
                return false;
            };
            let s = self.small_mut().unwrap();
            return if let (Action::SetValue, Some(ActionData::Value(text))) = (action, data) {
                s.view.set_value(key, text)
            } else {
                s.view.accessible_action(key, action)
            };
        }
        if let Some(id) = instance_of(target, "room-chip") {
            let Some(rect) = self.room_button().filter(|_| id == self.visit) else {
                return false;
            };
            return match action {
                Action::Focus => {
                    self.focus_chip();
                    true
                }
                Action::Click => self.current_menu((rect.x, rect.y + rect.h)),
                _ => false,
            };
        }
        if let Some(id) = instance_of(target, "bot-queue") {
            if self.active.is_some() || self.on_list() {
                return false;
            }
            let Some(page) = &mut self.queue else {
                return false;
            };
            let ok = if let (Action::SetValue, Some(ActionData::Value(text))) = (action, data) {
                page.set_value(id, text)
            } else {
                page.accessible_action(id, action)
            };
            if ok {
                self.compact_focus = None;
                self.focus_on(Focus::Chat);
            }
            return ok;
        }
        if self.list.w > 0. && bots::action(&mut self.roster, self.list, target, action).is_some() {
            self.compact_focus = None;
            self.focus_on(Focus::List);
            return true;
        }
        let Some(key) = bot_key(target) else {
            return false;
        };
        let Some(view) = self.active_bot() else {
            return false;
        };
        let ok = match (action, data) {
            (Action::Click, _) => view.accessibility_action(key, true),
            (Action::Focus, _) => view.accessibility_action(key, false),
            (Action::SetValue, Some(ActionData::Value(text))) => {
                view.accessibility_set_value(key, text)
            }
            _ => false,
        };
        if ok {
            self.focus_on(Focus::Chat);
        }
        ok
    }
}

pub(super) fn consent_part(outcome: koru_ui::confirm::Outcome) -> ControlPart {
    ControlPart::new(if outcome == koru_ui::confirm::Outcome::Confirm {
        "accept"
    } else {
        "cancel"
    })
}
