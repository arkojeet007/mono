// SPDX-License-Identifier: MPL-2.0

//! The active tab supplies Library data. No document/history target is used
//! as Bot authority, and no second reader or editor lives in this host.
use super::{
    MainView,
    chat_requests::{ChatHost, ChatRequest},
    tab::TabView,
};

mod rooms;
#[cfg(test)]
mod tests;
use crate::bots::view::context_library::room;
use crate::bots::view::context_library::{Action, Data, sections_order};
use crate::panes::context::Section;
use koru_draw::el::Key;
use koru_draw::geometry::Rect;
use koru_draw::{scene, theme};
use vello::{Scene, kurbo::Affine};
use winit::keyboard::{Key as InputKey, ModifiersState};

fn state_label(state: koru_ai_core::bots::BotActivityState, lang: koru_i18n::Lang) -> &'static str {
    use koru_ai_core::bots::BotActivityState::*;
    koru_i18n::t(
        lang,
        match state {
            NeedsYou | CouldNotStart => koru_i18n::Key::AssignmentNeedsYou,
            Running => koru_i18n::Key::AiAgentWorking,
        },
    )
}

fn activity_label(
    roster: &crate::bots::BotsRoster,
    bot: koru_ai_core::bots::BotId,
    lang: koru_i18n::Lang,
) -> Option<&'static str> {
    roster
        .activity()
        .iter()
        .filter(|e| e.bot_id == bot)
        .min_by_key(|e| matches!(e.state, koru_ai_core::bots::BotActivityState::Running))
        .map(|e| state_label(e.state, lang))
}

pub(super) fn describe_bot(
    data: &mut Data,
    roster: &crate::bots::BotsRoster,
    location: Option<String>,
) {
    data.status = match (activity_label(roster, data.bot, data.lang), location) {
        (Some(state), Some(place)) => Some(format!("{state} · {place}")),
        (Some(state), None) => Some(state.to_owned()),
        (None, place) => place,
    };
    if data.section == Section::BotActivity {
        for entry in roster.activity().iter().filter(|e| e.bot_id == data.bot) {
            if data.threads.iter().any(|r| r.chat == entry.chat_id) {
                continue;
            }
            let title = data
                .room
                .as_ref()
                .filter(|r| r.chat == entry.chat_id)
                .map(|r| r.title.as_str())
                .or_else(|| roster.known_title(entry.chat_id));
            if let Some(title) = title {
                data.active_chats.push((
                    title.to_owned(),
                    state_label(entry.state, data.lang).to_owned(),
                ));
                if data.active_chats.len() == 3 {
                    break;
                }
            }
        }
    }
}

impl MainView {
    fn bot_location(&self, _bot: koru_ai_core::bots::BotId, _lang: koru_i18n::Lang) -> String {
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if crate::bots::cloud_enabled() {
            let routes = &self.cloud_watch.routes;
            let id = _bot.as_uuid();
            let (_, state) = routes.location(id);
            return match routes.pod_name(id, &self.account_state) {
                Some(pod) if routes.reachable(id) => pod.to_owned(),
                Some(pod) => format!("{pod} · {state}"),
                None => state.to_owned(),
            };
        }
        koru_i18n::t(_lang, koru_i18n::Key::ScheduleNavigatorThisDevice).to_owned()
    }
    fn active_context_library(&self) -> Option<Data> {
        let tab = self.tabs().active_tab();
        match &tab.view {
            TabView::Bot(view) => {
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                if crate::bots::cloud_enabled()
                    && self.context_view.section() == Section::BotProfile
                {
                    use crate::cloud_desktop::words;
                    let mut data = view.context_profile(tab.id)?;
                    let id = data.bot.as_uuid();
                    let profile = data.profile.as_mut()?;
                    profile.location = self.cloud_watch.routes.location_label(id, Some(data.lang));
                    if let Some(home) = profile.home.and_then(|id| self.workspace_name(id)) {
                        profile.workspace = Some(home);
                    }
                    profile.placed = self.chat_connected(id);
                    profile.move_label = if profile.placed {
                        koru_i18n::t(data.lang, koru_i18n::Key::BotProfileMove)
                    } else {
                        words::CLOUD[data.lang as usize]
                    };
                    profile.enabled = view.bot() == Some(data.bot)
                        && self.chat_move_enabled(id, self.chat_move_action(id));
                    return Some(data);
                }
                let data = if self.context_view.section() == Section::BotActivity {
                    view.context_activity(tab.id)
                } else if self.context_view.section() == Section::Routines {
                    let mut data = view.context_subject(tab.id)?;
                    data.section = Section::Routines;
                    // What the window already knows of the Bot's work now:
                    // the roster's activity read. Nothing is asked for it.
                    let mut activity = crate::bots::view::context_routines::Activity::default();
                    for entry in self.explore.bots().activity() {
                        if entry.bot_id != data.bot {
                            continue;
                        }
                        match entry.state {
                            koru_ai_core::bots::BotActivityState::NeedsYou
                            | koru_ai_core::bots::BotActivityState::CouldNotStart => {
                                activity.needs_you.push(entry.chat_id.as_uuid())
                            }
                            koru_ai_core::bots::BotActivityState::Running => {
                                activity.running.push(entry.chat_id.as_uuid())
                            }
                        }
                    }
                    data.routines = Some(
                        crate::bots::view::context_routines::Data::from_state(&view.routines)
                            .with_creation(
                                view.bot() == Some(data.bot) && view.can_create_routine(),
                            )
                            .knowing(
                                activity,
                                if view.bot() == Some(data.bot) {
                                    view.home_name()
                                } else {
                                    None
                                },
                            ),
                    );
                    Some(data)
                } else {
                    view.context_library_data(tab.id)
                };
                data
            }
            _ => None,
        }
    }
    // Check the subject without building the Bot's rows just to test availability.
    fn has_bot_context(&self) -> bool {
        let tab = self.tabs().active_tab();
        matches!(&tab.view, TabView::Bot(view) if view.context_subject(tab.id).is_some())
    }
    pub(super) fn context_sections(&self) -> Vec<Section> {
        if self.has_bot_context() {
            sections_order().to_vec()
        } else if self.snapshot_target_agrees() {
            Section::visible()
        } else {
            Vec::new()
        }
    }
    pub(super) fn context_has_sections(&self) -> bool {
        self.snapshot_target_agrees() || self.has_bot_context()
    }
    pub(super) fn bot_context_stands(&self) -> bool {
        self.context.is_open() && self.has_bot_context()
    }
    pub(super) fn bot_context_unobstructed(&self) -> bool {
        !self.blockers().is_blocking()
            && self.file_preview.is_none()
            && !self.explore.popover_open()
    }
    pub(super) fn bot_context_current(&self) -> bool {
        if !self.bot_context_stands() {
            return false;
        }
        let tab = self.tabs().active_tab();
        let active = match &tab.view {
            TabView::Bot(view) => view.context_identity(tab.id, self.context_view.section()),
            _ => None,
        };
        active
            == self.bot_context.data.as_ref().map(|d| {
                (
                    d.tab,
                    d.bot,
                    d.instance,
                    d.revision,
                    d.section,
                    d.routines.as_ref().map(|r| r.revision),
                )
            })
    }
    pub(super) fn toggle_chat_context(&mut self) -> bool {
        self.sync_bot_context();
        if !self.has_bot_context() {
            return false;
        }
        if !self.context.is_open() {
            let first = self.context_sections()[0];
            self.context_view.select(first);
        }
        self.toggle_context()
    }
    pub(super) fn sync_bot_context(&mut self) -> bool {
        let room_changed = self.sync_room_subject();
        // Decide which readers to rebind before building their rows.
        let tab = self.tabs().active_tab();
        let data = match &tab.view {
            TabView::Bot(view) => view.context_subject(tab.id),
            _ => None,
        };
        let sections = sections_order();
        if data.is_some() {
            if !sections.contains(&self.context_view.section()) {
                self.context_document_section = self.context_view.section();
                self.context_view.select(self.context_bot_section);
            } else {
                self.context_bot_section = self.context_view.section();
            }
        } else if !matches!(&self.tabs().active_tab().view, TabView::Bot(view) if view.bot().is_some())
            && sections.contains(&self.context_view.section())
        {
            // A new conversation tab knows its Bot before its settings arrive.
            // Clear the previous tab's rows below, but keep the section until
            // we actually leave the Bot tabs.
            self.context_view.select(self.context_document_section);
        }
        let visible = self.context.is_open();
        let active = data
            .as_ref()
            .filter(|_| visible)
            .map(|d| (d.tab, d.instance));
        let section = self.context_view.section();
        let desired = data.as_ref().filter(|_| visible).map(|d| {
            (
                d.tab,
                d.instance,
                d.bot,
                section,
                d.room.as_ref().map(|r| r.selected),
            )
        });
        let current = self.bot_context.data.as_ref().map(|d| {
            (
                d.tab,
                d.instance,
                d.bot,
                d.section,
                d.room.as_ref().map(|r| r.selected),
            )
        });
        let active_shown = match &self.tabs().active_tab().view {
            TabView::Bot(view) if view.room_panel().is_some_and(|r| r.selected.is_none()) => true,
            TabView::Bot(_) if matches!(section, Section::BotActivity | Section::BotProfile) => {
                true
            }
            TabView::Bot(view) if section == Section::Routines => view.routines.visible(),
            TabView::Bot(view) => view.context_library_shown(),
            _ => false,
        };
        if current != desired || desired.is_some() && !active_shown {
            self.each_tab_mut(|tab| match &mut tab.view {
                TabView::Bot(view) => {
                    let visible = active.is_some()
                        && view.context_subject(tab.id).map(|d| (d.tab, d.instance)) == active;
                    view.set_chat_context_visible(visible);
                    let room = view.room_panel().is_some();
                    let reading = visible && view.room_panel().is_none_or(|r| r.selected.is_some());
                    let activity = section == Section::BotActivity;
                    if visible && activity && !room && !view.ranked_threads() {
                        view.conversation_list_moved();
                    }
                    let bot = view.context_bot();
                    #[cfg(all(windows, feature = "cloud-bot-preview"))]
                    view.show_profile(reading && section == Section::BotProfile);
                    view.bind_context_artifacts();
                    let changed =
                        view.show_context_library(reading && section == Section::Artifacts);
                    changed
                        | view
                            .routines
                            .show(bot, reading && (section == Section::Routines || activity))
                }
                _ => false,
            });
        }
        if self
            .context_return_tab
            .as_ref()
            .is_some_and(|(tab, instance, _)| Some((*tab, *instance)) != active)
        {
            self.context_return_tab = None;
        }
        let floating = self.regions.context.w < theme::CONTEXT_W;
        let area = if floating {
            let gutter = theme::NAV_PAD;
            let width = self
                .context
                .full()
                .min((self.viewport.0 - gutter * 2.0).max(0.0));
            Rect::new(
                (self.viewport.0 - gutter - width).max(0.0),
                self.regions.context.y + gutter,
                width,
                (self.regions.context.h - gutter * 2.0).max(0.0),
            )
        } else {
            self.context_rect()
        };
        let data = visible.then(|| self.active_context_library()).flatten();
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        let data = data.map(|mut d| {
            if crate::bots::cloud_enabled() {
                d.pod_name = self
                    .cloud_watch
                    .routes
                    .pod_name(d.bot.as_uuid(), &self.account_state)
                    .map(str::to_owned);
            }
            d
        });
        let data = data.map(|mut d| {
            if d.room.as_ref().is_some_and(|r| r.selected.is_none()) {
                self.describe_room(&mut d);
            } else {
                let location = self.bot_location(d.bot, d.lang);
                describe_bot(&mut d, self.explore.bots(), Some(location));
            }
            d
        });
        // Resolve the pose during painting. The shared clock never changes
        // the context data, layout, scroll position or focused control.
        self.bot_context.live_face = data.as_ref().map(|d| self.explore.bots().live_face(d.bot));
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        let preview_changed = self.bot_context.preview.select(
            crate::bots::cloud_enabled()
                .then(|| {
                    data.as_ref()
                        .filter(|d| d.room.as_ref().is_none_or(|r| r.selected.is_some()))
                        .and_then(|d| self.cloud_watch.routes.preview(d.bot.as_uuid()))
                })
                .flatten(),
        );
        let changed = self.bot_context.update(data, area, floating) || room_changed;
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        let changed = changed || preview_changed;
        if self.bot_context.data.is_some()
            && floating
            && self.bot_context.focus.is_none()
            && self.bot_context_unobstructed()
        {
            self.take_bot_context_focus();
        }
        changed
    }
    pub(super) fn draw_bot_context(&mut self, scene_out: &mut Scene, root: Affine) {
        self.sync_bot_context();
        if !self.bot_context_current() {
            return;
        }
        let area = self.bot_context.area;
        let _scope = koru_draw::inspect::scope(
            "Bot context panel",
            "container",
            root,
            scene::rect(area.x, area.y, area.w, area.h),
            |_| {},
        );
        if self.bot_context.floating {
            scene::floating_panel(
                scene_out,
                root,
                area.x,
                area.y,
                area.w,
                area.h,
                &scene::Panel::popover(theme::NAV_PAD),
            );
        } else {
            scene::fill(
                scene_out,
                root,
                theme::p().pane_bg,
                &scene::rect(area.x, area.y, area.w, area.h),
            );
            // The hairline down its inside edge, the explore column's own
            // (2026-11-24: "Add a border too ... match the style of the
            // explore border").
            scene::fill(
                scene_out,
                root,
                theme::p().panel_border,
                &scene::rect(area.x, area.y, 0.5, area.h),
            );
        }
        self.bot_context.paint(&mut self.engine, scene_out, root);
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        {
            let visible = self
                .bot_context
                .with_frame(|frame| {
                    frame
                        .node(crate::bots::view::context_library::PREVIEW)
                        .is_some_and(|n| {
                            let r = n.rect;
                            r.w > 0. && r.h > 0. && r.y < area.y + area.h && r.y + r.h > area.y
                        })
                })
                .unwrap_or(false);
            self.bot_context
                .preview
                .show(visible, self.agent.wake_proxy());
        }
    }
    pub(super) fn focus_bot_context(&mut self) -> bool {
        self.sync_bot_context();
        self.take_bot_context_focus()
    }
    fn take_bot_context_focus(&mut self) -> bool {
        if !self.bot_context_current() || !self.bot_context_unobstructed() {
            return false;
        }
        let tab = self.tabs().active_tab();
        if self.context_return_tab.is_none() {
            let focus = match &tab.view {
                TabView::Bot(view) => view.focus(),
                _ => None,
            };
            let instance = self
                .bot_context
                .data
                .as_ref()
                .expect("current Bot context")
                .instance;
            self.context_return_tab = Some((tab.id, instance, focus));
        }
        self.release_tab_keyboard();
        self.chrome_focus = None;
        self.reminder_shell.blur_bell();
        self.reminder_creation.blur_pill();
        self.explore.clear_focus();
        self.ai_focused = false;
        self.bot_context.focus_first()
    }
    pub(super) fn blur_bot_context(&mut self) -> bool {
        self.bot_context.focus.take().is_some()
    }
    pub(super) fn return_bot_context_focus(&mut self) {
        let back = self.context_return_tab.take();
        self.bot_context.focus = None;
        self.bot_context.pressed = None;
        self.bot_context.drag = None;
        if let Some((tab, instance, Some(key))) = back {
            if self
                .active_context_library()
                .is_some_and(|data| data.tab == tab && data.instance == instance)
            {
                if let TabView::Bot(view) = self.active_view() {
                    view.accessibility_action(key, false);
                }
            }
        }
    }
    pub(super) fn dismiss_bot_context(&mut self) {
        self.return_bot_context_focus();
        if self.bot_context.floating {
            self.context.set_immediately(false);
            self.relayout();
        }
    }
    /// The Routine whose row is under `(x, y)` in the Bot panel: its name,
    /// its switch or its run button (2026-11-26).
    pub(super) fn routine_row_at(&self, x: f32, y: f32) -> Option<koru_delegate_core::ScheduleId> {
        use crate::bots::view::context_routines::Action as Routine;
        let key = self.bot_context.hit(x, y)?;
        match self.bot_context.action(key)? {
            Action::Routine(Routine::Details(id) | Routine::Toggle(id) | Routine::Test(id)) => {
                Some(id)
            }
            _ => None,
        }
    }

    pub(super) fn bot_context_action(&mut self, key: Key) -> bool {
        self.sync_bot_context();
        if !self.bot_context_current() {
            return false;
        }
        let Some(action) = self.bot_context.action(key) else {
            return false;
        };
        self.apply_bot_context_action(action)
    }
    pub(super) fn apply_bot_context_action(&mut self, action: Action) -> bool {
        if action == Action::Close {
            return self.bot_context_current() && self.toggle_context();
        }
        if let Action::Room(command) = action {
            return self.bot_context_current() && self.room_panel_command(command);
        }
        if action == Action::Search {
            self.bot_context.focus = Some(crate::bots::view::context_library::SEARCH);
            return true;
        }
        if let Action::Settings(bot, _) | Action::EditRole(bot) | Action::Move(bot, _) = action {
            if !self.bot_context_current()
                || !self
                    .bot_context
                    .data
                    .as_ref()
                    .is_some_and(|d| d.bot == bot && d.section == Section::BotProfile)
            {
                return false;
            }
            if let Action::Settings(_, page) = action {
                return self
                    .choose_bot_roster_action(Some(bot), super::MenuAction::BotSettingsPage(page));
            }
            if let Action::EditRole(_) = action {
                return self.choose_bot_roster_action(Some(bot), super::MenuAction::EditBotRole);
            }
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            if let Action::Move(_, placed) = action {
                if !matches!(&self.tabs().active_tab().view, TabView::Bot(v) if v.bot()==Some(bot))
                    || self.chat_connected(bot.as_uuid()) != placed
                {
                    return false;
                }
                return if placed {
                    self.move_chat_local(bot.as_uuid())
                } else {
                    self.move_active_bot_to_cloud()
                };
            }
            return false;
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if let Action::Control(bot) = action {
            return self.bot_context_current()
                && self.bot_context.data.as_ref().is_some_and(|d| d.bot == bot)
                && self.cloud_watch.routes.can_view(bot.as_uuid())
                && self.choose_bot_roster_action(Some(bot), super::MenuAction::ControlCloud);
        }
        if let Action::Routine(crate::bots::view::context_routines::Action::Menu(id)) = action {
            if !self.bot_context_current() {
                return false;
            }
            let Some(rect) = self
                .bot_context
                .with_frame(|f| {
                    f.node(crate::bots::view::context_routines::menu_key(id))
                        .map(|n| n.rect)
                })
                .flatten()
            else {
                return false;
            };
            return self.open_subject_menu(
                super::MenuSubject::Routine { schedule: id },
                super::context_menu::routine_detail_items(),
                (rect.x + rect.w, rect.y + rect.h),
            );
        }
        if action == Action::ChatMenu {
            use crate::bots::view::context_library::CHAT_MENU;
            let Some(rect) = self
                .bot_context
                .with_frame(|f| f.node(CHAT_MENU).map(|n| n.rect))
                .flatten()
            else {
                return false;
            };
            let tab = self.tabs().active_tab();
            let TabView::Bot(view) = &tab.view else {
                return false;
            };
            let Some(bot) = view.bot() else {
                return false;
            };
            if let Some(room) = view.room_panel() {
                if let Some(id) = room.selected {
                    let in_cloud = self.bot_in_cloud(id);
                    let mut items = super::bot_roster::bot_menu_items_with_cloud(
                        self.explore.bots_mut(),
                        id,
                        in_cloud,
                    );
                    let actions = self.member_actions(id);
                    if !actions.is_empty() {
                        items.push(super::MenuAction::Divider);
                        items.extend(actions);
                    }
                    return !items.is_empty()
                        && self.open_subject_menu(
                            super::MenuSubject::BotRoster { bot: Some(id) },
                            items,
                            (rect.x, rect.y + rect.h),
                        );
                }
                return self.room_notch((rect.x, rect.y + rect.h));
            }
            return self.open_inbox_menu(
                super::MenuSubject::BotChat {
                    bot,
                    tab: tab.id,
                    chat: view.chat_id(),
                },
                (rect.x, rect.y + rect.h),
            );
        }
        if let Action::Section(section) = &action {
            let changed = self.context_view.select(*section);
            self.sync_bot_context();
            self.focus_bot_context();
            return changed;
        }
        if action == Action::Escape {
            self.dismiss_bot_context();
            return true;
        }
        if let Action::Routine(crate::bots::view::context_routines::Action::Metrics(id)) = &action {
            return self.handle_chat_request(ChatRequest::Metrics(*id));
        }
        if let Action::Routine(crate::bots::view::context_routines::Action::Review(occurrence)) =
            &action
            && let TabView::Bot(view) = &self.tabs().active_tab().view
            && let Some(bot) = view.room_panel().and_then(|r| r.selected)
        {
            if !self.bot_context_current() {
                return false;
            }
            return self.review_room_member_result(bot, *occurrence);
        }
        if let Action::Thread(chat) = &action
            && let TabView::Bot(view) = &self.tabs().active_tab().view
            && view.activity_room(*chat)
        {
            return self.open_workspace_room(*chat);
        }
        let dismiss = matches!(action, Action::Open(_) | Action::Thread(_));
        let changed = match self.active_view() {
            TabView::Bot(view) => match action {
                Action::Routine(action) => view.perform_context_routine(action),
                other => view.perform_context_library(other),
            },
            _ => false,
        };
        // *Edit timing* asked for its dialog: the window opens it, seeded
        // from what the pane last read. The pane keeps the keyboard's place,
        // so it is where the keyboard returns when the dialog closes.
        let tab = self.tabs().active_tab().id;
        let timing = match self.active_view() {
            TabView::Bot(view) => view.take_routine_timing_request().zip(view.context_bot()),
            _ => None,
        };
        if let Some((seed, bot)) = timing {
            self.request_routine_editor(bot, seed.schedule);
        }
        self.open_routine_notes();
        // *Delete* asks first, in the window's one confirm.
        let delete = match self.active_view() {
            TabView::Bot(view) => view.take_routine_delete_request().zip(view.context_bot()),
            _ => None,
        };
        if let Some(((schedule, name), bot)) = delete {
            self.ask_delete_routine(bot, tab, schedule, &name);
        }
        let create = match self.active_view() {
            TabView::Bot(view) => {
                if view.take_routine_create_request() {
                    view.bot()
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(bot) = create {
            self.begin_routine_creation(bot, tab);
        }
        if changed {
            self.sync_bot_context();
        }
        if changed && dismiss {
            self.context_return_tab = None;
            self.bot_context.focus = None;
            if self.bot_context.floating {
                self.context.set_immediately(false);
                self.relayout();
            }
        }
        changed
    }
    pub(super) fn bot_context_key(
        &mut self,
        key: &InputKey,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        self.sync_bot_context();
        if !self.bot_context_current() || !self.bot_context_unobstructed() {
            return false;
        }
        if self.bot_context.floating {
            use super::keys::Chord;
            if matches!(
                super::keys::resolve(key, text, mods),
                Some(
                    Chord::ToggleContext
                        | Chord::NextContextSection
                        | Chord::FocusChrome
                        | Chord::FocusChromeBack
                )
            ) {
                return false;
            }
            if self.bot_context.focus.is_none() {
                self.focus_bot_context();
            }
        }
        if self.bot_context.search_key(key, text, mods) {
            return true;
        }
        let Some(action) = self.bot_context.key(key, mods) else {
            return self.bot_context.floating;
        };
        if let Some(action) = action {
            self.apply_bot_context_action(action);
        }
        true
    }
    pub(super) fn bot_context_press(&mut self, x: f32, y: f32, ctrl: bool) -> bool {
        self.sync_bot_context();
        if !self.bot_context_current() || !self.bot_context_unobstructed() {
            return false;
        }
        if !self.bot_context.area.contains(x, y) {
            self.blur_bot_context();
            if self.bot_context.floating {
                self.dismiss_bot_context();
                self.bot_context_release_owed = true;
                return true;
            }
            return false;
        }
        self.focus_bot_context();
        self.bot_context_release_owed = true;
        self.bot_context.pressed = None;
        self.bot_context.drag = None;
        if ctrl || self.mods.control_key() || self.mods.alt_key() || self.mods.super_key() {
            return true;
        }
        if self.bot_context.press_scrollbar(x, y) {
            return true;
        }
        self.bot_context.pressed = self
            .bot_context
            .hit(x, y)
            .filter(|key| self.bot_context.action(*key).is_some());
        self.bot_context.focus = self.bot_context.pressed;
        self.bot_context.search_click(x, y);
        true
    }
    pub(super) fn bot_context_release(&mut self) -> bool {
        if !std::mem::take(&mut self.bot_context_release_owed) {
            return false;
        }
        self.sync_bot_context();
        self.bot_context.drag = None;
        let pressed = self.bot_context.pressed.take();
        if self.bot_context_current() {
            let (x, y) = self.pointer;
            if let Some(key) = pressed.filter(|key| self.bot_context.hit(x, y) == Some(*key)) {
                self.bot_context_action(key);
            }
        }
        true
    }

    pub(super) fn bot_context_hover(&mut self, x: f32, y: f32) -> Option<bool> {
        self.sync_bot_context();
        if !self.bot_context_current() || !self.bot_context_unobstructed() {
            return None;
        }
        if self.bot_context.drag_to(y) {
            self.tooltip.clear();
            return Some(true);
        }
        let hot = self
            .bot_context
            .hit(x, y)
            .filter(|key| self.bot_context.action(*key).is_some());
        let changed = self.bot_context.hot != hot;
        self.bot_context.hot = hot;
        if !self.bot_context.area.contains(x, y) {
            return None;
        }
        let cleared = self.explore.clear_hover() | self.context_view.clear_hover();
        // Only run usage adds information. Row labels are for accessibility.
        let tooltip = hot.and_then(|key| {
            let TabView::Bot(view) = self.active_view() else {
                return None;
            };
            let words = view
                .room_panel()
                .filter(|p| p.selected.is_some())
                .and_then(|p| {
                    p.members().find(|m| {
                        room::member_key(koru_ai_core::bots::BotId::from_uuid(m.bot_id)) == key
                    })
                })
                .map(|m| m.name.clone())
                .or_else(|| view.run_tooltip(key))?;
            self.bot_context
                .with_frame(|frame| {
                    let node = frame.node(key)?;
                    // **It wraps** (2026-11-26): a run's whole result as one
                    // line ran across the window and was cut off.
                    Some(
                        koru_ui::tooltip::TooltipContent::new(
                            self.bot_context.occurrence(key).unwrap_or(0),
                            node.rect,
                            words,
                        )
                        .wrapped(),
                    )
                })
                .flatten()
        });
        // The ordinary tooltip owner still schedules and draws this content.
        let tip_changed = self.tooltip.set_hover(tooltip, std::time::Instant::now());
        Some(changed || cleared || tip_changed)
    }

    fn context_occurrence(
        &self,
        cx: &super::accessibility::Shell,
        key: Key,
    ) -> Option<koru_workspace_host::accessibility::Occurrence> {
        use koru_workspace_host::accessibility::ControlPart;
        Some(cx.instance(
            crate::bots::view::context_library::SURFACE,
            self.bot_context.occurrence(key)?,
            ControlPart::ROOT,
        ))
    }
    pub(super) fn bot_context_semantics(
        &self,
        cx: &super::accessibility::Shell,
    ) -> Option<koru_workspace_host::accessibility::SemanticNode> {
        if !self.bot_context_current() || !self.bot_context_unobstructed() {
            return None;
        }
        panel_semantics(&self.bot_context, cx)
    }
    pub(super) fn bot_context_accessible_focus(
        &self,
        cx: &super::accessibility::Shell,
    ) -> Option<koru_workspace_host::accessibility::Occurrence> {
        if !self.bot_context_current() || !self.bot_context_unobstructed() {
            return None;
        }
        self.context_occurrence(cx, self.bot_context.focus?)
    }
    pub(super) fn bot_context_accessible_action(
        &mut self,
        target: koru_workspace_host::accessibility::Occurrence,
        action: accesskit::Action,
    ) -> bool {
        use koru_workspace_host::accessibility::{ControlPart, ObjectKey};
        self.sync_bot_context();
        if !self.bot_context_current() || !self.bot_context_unobstructed() {
            return false;
        }
        let ObjectKey::Instance { kind, id } = target.object else {
            return false;
        };
        if kind != crate::bots::view::context_library::SURFACE || target.part != ControlPart::ROOT {
            return false;
        }
        let Some(key) = self.bot_context.key_for_occurrence(id) else {
            return false;
        };
        if self.bot_context.action(key).is_none() {
            return false;
        }
        match action {
            accesskit::Action::Click => self.bot_context_action(key),
            accesskit::Action::Focus => {
                self.focus_bot_context();
                self.bot_context.focus = Some(key);
                self.bot_context.reveal();
                true
            }
            _ => false,
        }
    }
    pub(super) fn revise_bot_context(
        &self,
        rev: &mut koru_workspace_host::accessibility::Revision,
    ) {
        rev.bool(self.bot_context_current());
        if !self.bot_context_current() {
            return;
        }
        let area = self.bot_context.area;
        rev.f32(area.x)
            .f32(area.y)
            .f32(area.w)
            .f32(area.h)
            .f32(self.bot_context.scroll)
            .str(&self.bot_context.search_value());
        if let Some(data) = &self.bot_context.data {
            rev.u64(data.tab)
                .u64(data.instance)
                .u64(data.revision)
                .bool(data.loading);
            for page in &data.pages {
                rev.str(&page.label);
            }
            for notice in &data.notices {
                rev.str(notice);
            }
            for key in self.bot_context.keys() {
                rev.u64(self.bot_context.occurrence(key).unwrap_or(0));
            }
        }
        rev.u64(
            self.bot_context
                .focus
                .and_then(|key| self.bot_context.occurrence(key))
                .unwrap_or(0),
        );
    }
}

pub(super) fn panel_semantics(
    panel: &crate::bots::view::context_library::Surface,
    cx: &super::accessibility::Shell,
) -> Option<koru_workspace_host::accessibility::SemanticNode> {
    let occurrence = |key| {
        Some(cx.instance(
            crate::bots::view::context_library::SURFACE,
            panel.occurrence(key)?,
            koru_workspace_host::accessibility::ControlPart::ROOT,
        ))
    };
    use crate::bots::view::context_library::BODY;
    use accesskit::{Action as A, Role};
    use koru_workspace_host::accessibility::SemanticNode;
    let data = panel.data.as_ref()?;
    let children = panel
        .with_frame(|frame| {
            let mut nodes: Vec<_> = frame.nodes.iter().filter(|node| node.focusable).collect();
            nodes.sort_by_key(|node| match node.key {
                Some(crate::bots::view::context_library::ACTIVITY_SECTION) => 0,
                Some(crate::bots::view::context_library::ROUTINES_SECTION) => 1,
                Some(crate::bots::view::context_library::ARTIFACTS_SECTION) => 2,
                Some(crate::bots::view::context_library::PROFILE_SECTION) => 3,
                _ => 4,
            });
            nodes
                .into_iter()
                .filter_map(|node| {
                    let key = node.key?;
                    let label = match node.label.as_ref()? {
                        koru_draw::el::Name::Text(words) => words.clone(),
                        koru_draw::el::Name::Key(words) => koru_i18n::t(data.lang, *words).into(),
                    };
                    // A Routine's switch is a switch: on or off as the
                    // owner last confirmed, never by color alone.
                    let switch = data
                        .routines
                        .as_ref()
                        .and_then(|routines| routines.switch_state(key));
                    let search = key == crate::bots::view::context_library::SEARCH;
                    let mut control = SemanticNode::new(
                        occurrence(key)?,
                        if search {
                            Role::TextInput
                        } else if switch.is_some() {
                            Role::Switch
                        } else {
                            Role::Button
                        },
                    )
                    .with_label(label)
                    .disabled(node.disabled);
                    if search {
                        control = control.with_value(panel.search_value());
                    } else if let Some(on) = switch {
                        control = control.with_toggled(on);
                    } else if let Some(selected) = node.selected {
                        control = control.with_selected(selected);
                    }
                    if let Some(bounds) = node
                        .hit_region()
                        .filter(|bounds| bounds.w > 0.0 && bounds.h > 0.0)
                    {
                        control = control.with_bounds(bounds);
                    }
                    if !node.disabled {
                        control = control.with_actions([A::Click, A::Focus]);
                    }
                    Some(control)
                })
                .collect()
        })
        .unwrap_or_default();
    let mut label = koru_i18n::t(
        data.lang,
        if data.room.as_ref().is_some_and(|p| p.selected.is_none()) {
            koru_i18n::Key::RoomDetails
        } else if data.section == Section::BotProfile {
            koru_i18n::Key::SetupProfileLabel
        } else if data.section == Section::BotActivity {
            koru_i18n::Key::RunTabActivity
        } else if data.section == Section::Routines {
            koru_i18n::Key::BotsRoutines
        } else {
            koru_i18n::Key::BotsLibrary
        },
    )
    .to_owned();
    if matches!(data.section, Section::Routines | Section::BotProfile) {
        // Read-only observations are semantic text too, not just paint
        // between actionable controls. Use the same allocated frame.
        if let Some(lines) = panel.with_frame(|frame| {
            frame
                .nodes
                .iter()
                .filter(|node| !node.focusable)
                .filter_map(|node| match node.label.as_ref()? {
                    koru_draw::el::Name::Text(value) => Some(value.clone()),
                    koru_draw::el::Name::Key(words) => {
                        Some(koru_i18n::t(data.lang, *words).to_owned())
                    }
                })
                .collect::<Vec<_>>()
        }) {
            for line in lines {
                label.push_str(". ");
                label.push_str(&line);
            }
        }
    }
    for notice in &data.notices {
        label.push_str(". ");
        label.push_str(notice);
    }
    Some(
        SemanticNode::new(occurrence(BODY)?, Role::Group)
            .with_label(label)
            .with_bounds(panel.area)
            .with_children(children),
    )
}
