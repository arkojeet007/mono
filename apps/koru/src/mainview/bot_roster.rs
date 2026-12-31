// SPDX-License-Identifier: MPL-2.0

//! Navigator actions use the same settings and archive confirmation as a Bot tab.
use super::*;
use crate::bots::roster::inbox;
use crate::bots::roster::pins::Pin;
use koru_ai_core::bots::BotId;
use koru_chats_ui::inbox::ChatCommand;

fn prepend_pin_actions(
    items: &mut Vec<MenuAction>,
    roster: &crate::bots::roster::BotsRoster,
    pin: Pin,
) {
    let actions = roster.pin_actions(pin);
    if !actions.is_empty() {
        items.splice(
            0..0,
            actions
                .into_iter()
                .map(MenuAction::ChatList)
                .chain([MenuAction::Divider]),
        );
    }
}

pub(super) fn room_menu_items(
    roster: &crate::bots::roster::BotsRoster,
    chat: koru_ai_core::ChatId,
    detached: bool,
    from_list: bool,
) -> Vec<MenuAction> {
    let mut items = Vec::new();
    if roster
        .listed_room(chat)
        .is_some_and(|r| r.lifecycle == "active")
    {
        items.push(MenuAction::Inbox(ChatCommand::Find));
    }
    if detached {
        items.push(MenuAction::Inbox(ChatCommand::OpenMain));
    }
    if roster.can_float_room(chat) {
        items.push(MenuAction::FloatChat(koru_i18n::Key::SmallChatFloat));
    }
    let actions = roster.room_actions(chat);
    if !actions.is_empty() && !items.is_empty() {
        items.push(MenuAction::Divider);
    }
    items.extend(actions.into_iter().map(MenuAction::Room));
    if from_list
        && roster
            .listed_room(chat)
            .is_some_and(|room| room.lifecycle == "active")
    {
        prepend_pin_actions(&mut items, roster, Pin::Room(chat));
    }
    items
}

/// The full thread list already has a + and names the bot in its bubble action.
pub(super) fn bot_menu_items(
    roster: &mut crate::bots::roster::BotsRoster,
    bot: BotId,
) -> Vec<MenuAction> {
    let in_cloud = roster.is_in_cloud(bot);
    bot_menu_items_with_cloud(roster, bot, in_cloud)
}

pub(super) fn bot_menu_items_with_cloud(
    roster: &mut crate::bots::roster::BotsRoster,
    bot: BotId,
    in_cloud: bool,
) -> Vec<MenuAction> {
    let Some(row) = roster.menu_row(bot) else {
        return vec![];
    };
    let mut items = context_menu::bot_action_items(row.archived, row.paused, in_cloud);
    if roster.thread_options(bot).is_some() {
        if let Some(key) = roster.bubble_menu_key(bot) {
            items.splice(0..0, [MenuAction::ShowBotBubble(key), MenuAction::Divider]);
        }
    } else if !row.archived {
        items.splice(
            0..0,
            [
                MenuAction::BotNewConversation,
                MenuAction::BotViewAllThreads,
                MenuAction::Divider,
            ],
        );
        if let Some(word @ koru_i18n::Key::SmallChatFloat) = roster.float_action(bot) {
            items.insert(1, MenuAction::FloatChat(word));
        }
    }
    if !row.archived && roster.thread_options(bot).is_none() {
        prepend_pin_actions(&mut items, roster, Pin::Bot(bot));
    }
    items
}

pub(super) fn chat_create_items(room: bool) -> Vec<MenuAction> {
    use koru_i18n::Key;
    let mut items = vec![MenuAction::ChatList(Key::BotsNewBot)];
    if room {
        items.push(MenuAction::ChatList(Key::RoomNew));
    }
    items
}

pub(crate) fn bot_workspace_names(
    profile: koru_core::ProfileId,
    workspaces: &[koru_core::WorkspaceEntry],
) -> u64 {
    koru_ai_ui::ChatSurface::set_bot_workspace_names(
        profile.as_uuid(),
        workspaces
            .iter()
            .filter(|w| w.deleted_at.is_none())
            .map(|w| (w.id.as_uuid(), w.name.as_str())),
    )
}

impl MainView {
    /// The new Bot may not be listed yet. Start the same review as the
    /// navigator, using the actual tab and a fresh owner read.
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(super) fn move_active_bot_to_cloud(&mut self) -> bool {
        if !crate::bots::cloud_enabled() {
            return false;
        }
        let tab = self.tabs().active_tab();
        let TabView::Bot(view) = &tab.view else {
            return false;
        };
        let Some(bot) = view.bot() else { return false };
        let tab = tab.id;
        if !self.authorize_cloud_move(bot.as_uuid(), MenuAction::RouteGrokChat) {
            return true;
        }
        if !self.chat_move_enabled(bot.as_uuid(), MenuAction::RouteGrokChat) {
            return self.open_cloud_setup(Err(
                "No cloud computer is available right now. Your bot is still on this device.",
            ));
        }
        let Some(view) = self.asking_bot_tab_mut(tab, bot) else {
            return false;
        };
        view.set_settings_open(false);
        view.refresh_for_cloud_setup();
        self.bot_roster_action = Some((bot, tab, MenuAction::RouteGrokChat));
        true
    }

    pub(super) fn bot_in_cloud(&self, bot: BotId) -> bool {
        let connected = {
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            {
                crate::bots::cloud_enabled() && self.chat_connected(bot.as_uuid())
            }
            #[cfg(not(all(windows, feature = "cloud-bot-preview")))]
            {
                false
            }
        };
        connected || self.explore.bots().is_in_cloud(bot)
    }

    pub(crate) fn global_home(&self, id: uuid::Uuid) -> Option<koru_core::WorkspaceId> {
        self.explore.bots().global_home(id)
    }
    pub(super) fn open_inbox_menu(&mut self, subject: MenuSubject, at: (f32, f32)) -> bool {
        if let MenuSubject::RoomChat { chat, visit: None } = &subject {
            let items = room_menu_items(self.explore.bots(), *chat, false, true);
            return !items.is_empty() && self.open_subject_menu(subject, items, at);
        }
        let mut items: Vec<_> = ChatCommand::menu(false)
            .iter()
            .copied()
            .map(MenuAction::Inbox)
            .collect();
        if let MenuSubject::RoomChat { chat, .. } = &subject
            && self.explore.bots().can_float_room(*chat)
        {
            items.push(MenuAction::FloatChat(koru_i18n::Key::SmallChatFloat));
        }
        if let MenuSubject::BotChat { bot, .. } = &subject
            && let Some(word @ koru_i18n::Key::SmallChatFloat) =
                self.explore.bots().float_action(*bot)
        {
            items.push(MenuAction::FloatChat(word));
        }
        if let MenuSubject::BotChat { bot, .. } = &subject {
            items.extend([MenuAction::Divider, MenuAction::BotSettings]);
            if self.bot_in_cloud(*bot) {
                items.push(MenuAction::BotDownloadDiagnostics);
            }
        }
        self.open_subject_menu(subject, items, at)
    }
    pub(super) fn window_commands(&self) -> Vec<MenuAction> {
        use koru_i18n::Key;
        let mut items = vec![MenuAction::ChatsWindow];
        if koru_window::non_activating::is_supported() {
            if self.launched.floating {
                items.extend([
                    MenuAction::FloatChat(Key::FloatChatOn),
                    MenuAction::FloatChat(Key::FloatChatFocus),
                ]);
            } else {
                items.push(MenuAction::FloatChat(Key::FloatChatOpen));
            }
        }
        items
    }

    pub(super) fn bot_selection_items(&self, bots: &[BotId]) -> Vec<MenuAction> {
        let counts = self
            .explore
            .bots()
            .multi_routine_counts(bots)
            .unwrap_or_default();
        #[cfg_attr(not(all(windows, feature = "cloud-bot-preview")), allow(unused_mut))]
        let mut items = vec![
            MenuAction::BotsStartRoom,
            MenuAction::Divider,
            MenuAction::SetSelectedRoutines {
                enabled: true,
                count: counts.paused,
            },
            MenuAction::SetSelectedRoutines {
                enabled: false,
                count: counts.active,
            },
        ];
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if crate::bots::cloud_enabled() {
            let to_local = self.bulk_move_candidates_for(bots, true).len();
            let to_cloud = self.bulk_move_candidates_for(bots, false).len();
            items.extend([
                MenuAction::Divider,
                MenuAction::MoveSelectedBots {
                    local: true,
                    count: to_local,
                },
                MenuAction::MoveSelectedBots {
                    local: false,
                    count: to_cloud,
                },
            ]);
        }
        items
    }

    pub(super) fn choose_bot_selection_action(
        &mut self,
        bots: Vec<BotId>,
        action: MenuAction,
    ) -> bool {
        match action {
            MenuAction::BotsStartRoom => self.explore.bots_mut().begin_room_with(&bots),
            MenuAction::SetSelectedRoutines { enabled, .. } => {
                self.explore.start_bots(crate::search::gateway_root());
                self.explore
                    .bots_mut()
                    .set_selected_routines_enabled(&bots, enabled)
            }
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::MoveSelectedBots { local, .. } => {
                let started = self.ask_bulk_move_for(&bots, local);
                if started {
                    self.explore.bots_mut().clear_multi_selection();
                }
                started
            }
            _ => false,
        }
    }

    pub(super) fn choose_bot_roster_action(
        &mut self,
        bot: Option<BotId>,
        action: MenuAction,
    ) -> bool {
        if let (Some(bot), MenuAction::ChatList(word)) = (bot, action) {
            return self.explore.bots_mut().change_pin(Pin::Bot(bot), word);
        }
        if let (None, MenuAction::ChatUnread { unread, .. }) = (bot, action) {
            return self.explore.bots_mut().set_unread_filter(unread);
        }
        if let (None, MenuAction::ChatList(word)) = (bot, action) {
            use koru_i18n::Key;
            return match word {
                Key::BotsNewBot => self.open_new_bot_dialog(),
                Key::RoomNew => self.explore.bots_mut().press_key(inbox::NEW_ROOM),
                Key::InboxSearch => self.explore.bots_mut().press_key(inbox::SEARCH),
                _ => false,
            };
        }
        if let (Some(id), MenuAction::ShowBotBubble(key)) = (bot, action) {
            return self.explore.bots().can_show_bubble(id, key)
                && self
                    .explore
                    .bots_mut()
                    .request_float(id, koru_i18n::Key::SmallChatFloat, None);
        }
        if let Some(id) = bot
            && let MenuAction::FloatChat(word) = action
        {
            return self
                .explore
                .bots()
                .row(id)
                .is_some_and(|row| self.explore.bots().visible_bot(row))
                && self.explore.bots_mut().request_float(id, word, None);
        }
        if bot.is_none()
            && let MenuAction::FloatChat(word) = action
        {
            use koru_i18n::Key;
            use koru_workspace_host::FloatCommand;
            let Some(workspace) = self.current_workspace() else {
                return false;
            };
            if !self.window_commands().contains(&action) {
                return false;
            }
            let command = match word {
                Key::FloatChatOpen => FloatCommand::Show,
                Key::FloatChatOn => FloatCommand::Dock,
                Key::FloatChatFocus => FloatCommand::Focus,
                _ => return false,
            };
            self.launched.float_request = Some((workspace, command));
            return true;
        }
        if bot.is_none() && action == MenuAction::ChatsWindow {
            return self.ask_chats_window();
        }
        if self.explore.bots().writes_blocked() {
            return false;
        }
        if action == MenuAction::BotMetrics {
            use koru_ai_core::bots::MetricsScope;
            return self.open_metrics(bot.map_or(MetricsScope::Workspace, MetricsScope::Bot));
        }
        let Some(bot) = bot else {
            return match action {
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                MenuAction::MoveAllBots { local } => self.ask_bulk_move(local),
                MenuAction::BotTeamPause(_) => self.explore.bots_mut().press_team(),
                MenuAction::BotArchived(_) => self.explore.bots_mut().toggle_archived(),
                MenuAction::BotRooms => self.open_workspace_rooms(false),
                MenuAction::ManageCloudSubscription => self.open_manage_subscriptions(),
                MenuAction::OpenTrash => self.open_trash_tab(),
                _ => false,
            };
        };
        if action == MenuAction::BotViewAllThreads {
            if !self.explore.showing_bots() || !self.sidebar.is_open() {
                self.show_navigator(crate::panes::explore::NavigatorMode::Bots);
            }
            if self.bots_rail_active() {
                self.bots_rail = false;
                self.commit_sidebar_width();
            }
            let current = match &self.tabs().active_tab().view {
                TabView::Bot(view) => view.bot().map(|id| (id, view.chat_id())),
                _ => None,
            };
            self.explore.bots_mut().set_current_conversation(current);
            let requested = self.explore.bots_mut().view_all_threads(bot);
            if requested {
                self.open_requested_bot_chat();
            }
            return requested;
        }
        if action == MenuAction::BotDownloadDiagnostics {
            return self.download_bot_diagnostics(bot);
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if action == MenuAction::ControlCloud {
            return self.chat_move_enabled(bot.as_uuid(), action)
                && self.begin_cloud_check(Ok(format!("c1.{}", bot.as_uuid().simple())));
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if action == MenuAction::MoveLocal {
            return self.move_chat_local(bot.as_uuid());
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if let MenuAction::SwitchCloudMode { light } = action {
            return self.ask_cloud_mode_switch(bot.as_uuid(), light);
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        let preparing = matches!(action, MenuAction::RouteGrokChat | MenuAction::RouteLocalVm);
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if action == MenuAction::TestPodCheckout {
            return self.begin_plan_test();
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if preparing && !self.authorize_cloud_move(bot.as_uuid(), action) {
            return true;
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if preparing && !self.chat_move_enabled(bot.as_uuid(), action) {
            return false;
        }
        #[cfg(not(all(windows, feature = "cloud-bot-preview")))]
        let preparing = false;
        if !preparing
            && !matches!(
                action,
                MenuAction::EditBotIdentity
                    | MenuAction::Inbox(ChatCommand::Find)
                    | MenuAction::EditBotRole
                    | MenuAction::MoveBotFolder
                    | MenuAction::SwitchBotModel
                    | MenuAction::BotSettings
                    | MenuAction::BotSettingsPage(_)
                    | MenuAction::PauseBot
                    | MenuAction::ResumeBot
                    | MenuAction::BotNewConversation
                    | MenuAction::ArchiveBot
                    | MenuAction::TrashBot
                    | MenuAction::UnarchiveBot
            )
        {
            return false;
        }
        let Some(row) = self.explore.bots().menu_row(bot) else {
            return false;
        };
        if matches!(action, MenuAction::Inbox(_))
            && (row.archived || !self.explore.bots().visible_bot(&row))
        {
            return false;
        }
        self.open_bot_tab(row);
        let tab = self.tabs().active_tab();
        if !matches!(&tab.view, TabView::Bot(view) if view.bot() == Some(bot)) {
            return false;
        }
        let tab = tab.id;
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if preparing && let Some(view) = self.asking_bot_tab_mut(tab, bot) {
            view.set_settings_open(false);
            view.refresh_for_cloud_setup();
        }
        self.bot_roster_action = Some((bot, tab, action));
        true
    }

    pub(super) fn maintain_bot_roster_actions(&mut self) -> bool {
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if let TabView::Bot(view) = self.active_view()
            && std::mem::take(&mut view.request_cloud_move)
        {
            return self.move_active_bot_to_cloud();
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        let mut changed = self.maintain_cloud_placement()
            | self.maintain_cloud_check()
            | self.bot_context.preview.refresh();
        #[cfg(not(all(windows, feature = "cloud-bot-preview")))]
        let mut changed = false;
        if let Some((bot, tab, action)) = self.bot_roster_action {
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            if matches!(action, MenuAction::RouteGrokChat | MenuAction::RouteLocalVm)
                && self.tabs().active_tab().id != tab
            {
                self.bot_roster_action = None;
                return true;
            }
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            let context = match (&self.pane_context, &self.profile_wait.waiting) {
                (Some((_, profile, _, Some(workspace))), None) => Some((*profile, *workspace)),
                _ => None,
            };
            match self.asking_bot_tab_mut(tab, bot) {
                None => self.bot_roster_action = None,
                Some(view) if action == MenuAction::Inbox(ChatCommand::Find) => {
                    if view.find_in_chat() {
                        self.bot_roster_action = None;
                        changed = true;
                    }
                }
                Some(view) if action == MenuAction::EditBotIdentity => {
                    view.edit_identity();
                    self.bot_roster_action = None;
                    changed = true;
                }
                Some(view)
                    if matches!(
                        action,
                        MenuAction::BotSettings | MenuAction::BotSettingsPage(_)
                    ) =>
                {
                    view.set_settings_open(true);
                    if let MenuAction::BotSettingsPage(page) = action {
                        view.select_settings_page(page);
                    }
                    self.bot_roster_action = None;
                    changed = true;
                }
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                Some(view)
                    if matches!(action, MenuAction::RouteGrokChat | MenuAction::RouteLocalVm) =>
                {
                    let Some(saved) = view.cloud_selection() else {
                        return false;
                    };
                    let selected = saved.cloned().and_then(|saved| {
                        let (profile, workspace) =
                            context.ok_or("Open the Bot’s workspace first.")?;
                        if saved.id != bot
                            || !super::cloud_setup::can_move(saved.config.model.provider.as_str())
                        {
                            return Err("The selected Bot changed. Try again.");
                        }
                        cloud_setup::check_request(&saved, profile.as_uuid(), workspace.as_uuid())?;
                        Ok((saved, profile.as_uuid()))
                    });
                    self.bot_roster_action = None;
                    return self.begin_grok_move(tab, selected, action == MenuAction::RouteLocalVm);
                }
                Some(view) if view.identity_loaded() => {
                    // The Role page opens as its own tab once the Bot has
                    // said which page it is.
                    if action == MenuAction::EditBotRole {
                        changed |= view.open_role();
                        self.bot_roster_action = None;
                        return changed;
                    }
                    // The folder dialog, over the Bot's settings so the
                    // move's progress shows where it is asked for.
                    if action == MenuAction::MoveBotFolder {
                        view.set_settings_open(true);
                        changed |= view.choose_folder();
                        self.bot_roster_action = None;
                        return changed;
                    }
                    // The conversation's model picker, once its chat is
                    // read; until then the action waits.
                    if action == MenuAction::SwitchBotModel {
                        view.set_settings_open(false);
                        if view.switch_model() {
                            self.bot_roster_action = None;
                            changed = true;
                        }
                        return changed;
                    }
                    if action == MenuAction::BotNewConversation {
                        view.set_settings_open(false);
                        changed |= view.new_conversation();
                        self.bot_roster_action = None;
                        return changed;
                    }
                    if matches!(action, MenuAction::PauseBot | MenuAction::ResumeBot) {
                        changed |= view.set_paused(action == MenuAction::PauseBot);
                        self.bot_roster_action = None;
                        return changed;
                    }
                    self.bot_roster_action = None;
                    changed |= self.choose_bot_lifecycle(bot, tab, action);
                }
                _ => {}
            }
        }
        if let Some(menu) = self.explore.bots_mut().take_thread_menu() {
            let at = menu.pointer.unwrap_or_else(|| {
                self.explore
                    .chat_header_anchor(self.explore_area(), menu.button)
            });
            changed |= self.open_subject_menu_hung(
                MenuSubject::BotRoster {
                    bot: Some(menu.bot),
                },
                menu.items
                    .into_iter()
                    .map(|(key, word)| MenuAction::ThreadCommand(key, word))
                    .collect(),
                at,
                MenuAnchor::Cursor,
            );
        }
        if let Some((chat, at)) = self.explore.bots_mut().take_room_menu()
            && self.room_can_find(chat, None)
        {
            changed |= self.open_inbox_menu(MenuSubject::RoomChat { chat, visit: None }, at);
        }
        if self.explore.bots_mut().take_filter_menu() {
            changed |= self.open_subject_menu_hung(
                MenuSubject::BotRoster { bot: None },
                vec![MenuAction::ChatStatus(self.explore.bots().only_unread())],
                self.explore
                    .chat_header_anchor(self.explore_area(), inbox::FILTER),
                MenuAnchor::Cursor,
            );
        }
        if self.explore.bots_mut().take_add_menu() {
            changed |= self.open_subject_menu_hung(
                MenuSubject::BotRoster { bot: None },
                chat_create_items(self.explore.bots().offers_room()),
                self.explore
                    .chat_header_anchor(self.explore_area(), inbox::ADD),
                MenuAnchor::Cursor,
            );
        }
        if let Some((bots, at)) = self.explore.bots_mut().take_multi_menu() {
            let items = self.bot_selection_items(&bots);
            if !items.is_empty() {
                let at = at.unwrap_or_else(|| {
                    self.explore.chat_header_anchor(
                        self.explore_area(),
                        crate::bots::roster::MULTI_BAR_MORE,
                    )
                });
                changed |= self.open_subject_menu_hung(
                    MenuSubject::BotSelection { bots },
                    items,
                    at,
                    MenuAnchor::Cursor,
                );
            }
        }
        if self.explore.bots_mut().take_multi_routines_updated()
            && let Some(MenuSubject::BotSelection { bots }) =
                self.menu.as_ref().map(|m| m.subject.clone())
        {
            let at = self
                .menu
                .as_ref()
                .map(|m| {
                    let p = m.panel(self.viewport);
                    (p.x, p.y)
                })
                .unwrap_or(self.pointer);
            let items = self.bot_selection_items(&bots);
            changed |= self.open_subject_menu_hung(
                MenuSubject::BotSelection { bots },
                items,
                at,
                MenuAnchor::Cursor,
            );
        }
        if self.explore.bots_mut().take_cloud_pods() {
            changed |= self.open_cloud_pods();
        }
        changed |= self.sync_cloud_pods();
        if let Some(outcome) = self.explore.bots_mut().take_bulk_routine_result() {
            for (_, group) in self.panes.iter_groups_mut() {
                for tab in group.iter_tabs_mut() {
                    if let TabView::Bot(view) = &mut tab.view
                        && view.bot().is_some_and(|id| outcome.bots.contains(&id))
                    {
                        view.routines.bot_changed();
                    }
                }
            }
            self.explore.bots_mut().invalidate_pod_routines();
            let lang = crate::format::lang();
            let updated_s = outcome.updated.to_string();
            let failed_s = outcome.failed.to_string();
            let message = if outcome.updated > 0 && outcome.failed == 0 {
                koru_i18n::fill(
                    koru_i18n::t(
                        lang,
                        if outcome.enabled {
                            koru_i18n::Key::BotsBulkRoutinesEnabled
                        } else {
                            koru_i18n::Key::BotsBulkRoutinesPaused
                        },
                    ),
                    &[&updated_s],
                )
            } else if outcome.updated > 0 || outcome.failed > 0 {
                koru_i18n::fill(
                    koru_i18n::t(lang, koru_i18n::Key::BotsBulkRoutinesPartial),
                    &[&updated_s, &failed_s],
                )
            } else {
                koru_i18n::t(lang, koru_i18n::Key::BotsBulkRoutinesNone).to_owned()
            };
            self.toast = Some((
                koru_ui::Toast::new(message, None, Instant::now()),
                ToastPayload::None,
            ));
            changed = true;
        }
        if let Some((bot, at)) = self.explore.bots_mut().take_menu() {
            let items = if let Some(bot) = bot {
                let in_cloud = self.bot_in_cloud(bot);
                let items = bot_menu_items_with_cloud(self.explore.bots_mut(), bot, in_cloud);
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                let items = if crate::bots::cloud_enabled() {
                    let row = self.explore.bots().menu_row(bot);
                    let mut items = items;
                    context_menu::set_cloud_refusal(row.as_ref().and_then(|row| {
                        self.cloud_menu_refusal(bot.as_uuid(), row.provider.as_str())
                    }));
                    let at = items
                        .iter()
                        .position(|a| *a == MenuAction::Divider)
                        .unwrap_or(items.len());
                    if self.chat_connected(bot.as_uuid()) {
                        items.insert(at, MenuAction::MoveLocal);
                        if let Some(light) = self.cloud_watch.routes.switch_target(bot.as_uuid()) {
                            items.insert(at, MenuAction::SwitchCloudMode { light });
                        }
                        if !self.cloud_watch.routes.light(bot.as_uuid()) {
                            items.insert(at, MenuAction::ControlCloud);
                        }
                    } else if row.as_ref().is_some_and(|row| !row.archived) {
                        // Keep the action discoverable. Enablement checks both the
                        // effective provider and the shared VM slot at click time.
                        if self.chat_move_enabled(bot.as_uuid(), MenuAction::RouteLocalVm) {
                            items.insert(at, MenuAction::RouteLocalVm);
                        }
                        if self.testing_bot_plans() {
                            items.insert(at, MenuAction::TestPodCheckout);
                        }
                        if !self.testing_bot_plans() || self.cloud_watch.routes.account_pod() {
                            items.insert(at, self.chat_move_action(bot.as_uuid()));
                        }
                    }
                    items
                } else {
                    items
                };
                items
            } else {
                let roster = self.explore.bots();
                let mut items = context_menu::bots_menu_items(
                    roster.archived_open(),
                    roster.team().control().map(|control| control.words),
                );
                items.splice(0..1, self.window_commands());
                if roster.has_chat_header() {
                    items.insert(0, MenuAction::ChatList(koru_i18n::Key::InboxSearch));
                }
                items
            };
            if items.is_empty() {
                return changed;
            }
            let at = at.unwrap_or_else(|| self.explore.bots_menu_anchor(self.explore_area(), bot));
            changed |= self.open_subject_menu_hung(
                MenuSubject::BotRoster { bot },
                items,
                at,
                MenuAnchor::Cursor,
            );
        }
        changed
    }
}
