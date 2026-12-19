// SPDX-License-Identifier: MPL-2.0

//! Navigator actions use the same settings and archive confirmation as a Bot tab.
use super::*;
use koru_ai_core::bots::BotId;

impl MainView {
    /// The new Bot may not be listed yet. Start the same review as the
    /// navigator, using the actual tab and a fresh owner read.
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(super) fn move_active_bot_to_cloud(&mut self) -> bool {
        let tab = self.tabs().active_tab();
        let TabView::Bot(view) = &tab.view else {
            return false;
        };
        let Some(bot) = view.bot() else { return false };
        let tab = tab.id;
        if !self.authorize_cloud_move(bot.as_uuid()) {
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
    pub(super) fn choose_bot_roster_action(
        &mut self,
        bot: Option<BotId>,
        action: MenuAction,
    ) -> bool {
        if action == MenuAction::BotMetrics {
            use koru_ai_core::bots::MetricsScope;
            return self.open_metrics(bot.map_or(MetricsScope::Workspace, MetricsScope::Bot));
        }
        let Some(bot) = bot else {
            return match action {
                MenuAction::BotTeamPause(_) => self.explore.bots_mut().press_team(),
                MenuAction::BotArchived(_) => self.explore.bots_mut().toggle_archived(),
                MenuAction::BotRooms => self.open_workspace_rooms(false),
                MenuAction::OpenTrash => self.open_trash_tab(),
                _ => false,
            };
        };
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
        if preparing && !self.authorize_cloud_move(bot.as_uuid()) {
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
                    | MenuAction::EditBotRole
                    | MenuAction::MoveBotFolder
                    | MenuAction::SwitchBotModel
                    | MenuAction::BotSettings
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
                Some(view) if action == MenuAction::EditBotIdentity => {
                    view.edit_identity();
                    self.bot_roster_action = None;
                    changed = true;
                }
                Some(view) if action == MenuAction::BotSettings => {
                    view.set_settings_open(true);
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
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if let Some(bot) = self.explore.bots_mut().take_control() {
            changed |= self.choose_bot_roster_action(Some(bot), MenuAction::ControlCloud);
        }
        if let Some((bot, at)) = self.explore.bots_mut().take_menu() {
            let items = if let Some(bot) = bot {
                let row = self.explore.bots().menu_row(bot);
                let archived = row.as_ref().is_some_and(|row| row.archived);
                let paused = row.as_ref().is_some_and(|row| row.paused);
                let items = context_menu::bot_action_items(archived, paused);
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                let items = {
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
                    } else if !archived && row.is_some() {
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
                };
                items
            } else {
                let roster = self.explore.bots();
                context_menu::bots_menu_items(
                    roster.archived_open(),
                    roster.team().control().map(|control| control.words),
                )
            };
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
