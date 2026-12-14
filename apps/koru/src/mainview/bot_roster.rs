// SPDX-License-Identifier: MPL-2.0

//! Navigator actions use the same settings and archive confirmation as a Bot tab.
use super::*;
use koru_ai_core::bots::BotId;

impl MainView {
    pub(super) fn choose_bot_roster_action(
        &mut self,
        bot: Option<BotId>,
        action: MenuAction,
    ) -> bool {
        let Some(bot) = bot else {
            return match action {
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                MenuAction::TestCloudRuntime => self.open_cloud_setup(Ok("trial".into())),
                MenuAction::BotTeamPause(_) => self.explore.bots_mut().press_team(),
                MenuAction::BotArchived(_) => self.explore.bots_mut().toggle_archived(),
                MenuAction::OpenTrash => self.open_trash_tab(),
                _ => false,
            };
        };
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        let preparing = matches!(
            action,
            MenuAction::PrepareCloudBot
                | MenuAction::CheckCloudDestination
                | MenuAction::PrepareGrokMove
                | MenuAction::TestGrokReply
                | MenuAction::RouteGrokChat
        );
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if preparing && self.cloud_check.is_some() {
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
            view.refresh_for_cloud_setup();
        }
        self.bot_roster_action = Some((bot, tab, action));
        true
    }

    pub(super) fn maintain_bot_roster_actions(&mut self) -> bool {
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        let mut changed = self.maintain_cloud_check();
        #[cfg(not(all(windows, feature = "cloud-bot-preview")))]
        let mut changed = false;
        if let Some((bot, tab, action)) = self.bot_roster_action {
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            if matches!(
                action,
                MenuAction::PrepareCloudBot
                    | MenuAction::CheckCloudDestination
                    | MenuAction::PrepareGrokMove
                    | MenuAction::TestGrokReply
                    | MenuAction::RouteGrokChat
            ) && self.tabs().active_tab().id != tab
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
                    if matches!(
                        action,
                        MenuAction::PrepareCloudBot
                            | MenuAction::CheckCloudDestination
                            | MenuAction::PrepareGrokMove
                            | MenuAction::TestGrokReply
                            | MenuAction::RouteGrokChat
                    ) =>
                {
                    let Some(saved) = view.cloud_selection() else {
                        return false;
                    };
                    if matches!(
                        action,
                        MenuAction::PrepareGrokMove
                            | MenuAction::TestGrokReply
                            | MenuAction::RouteGrokChat
                    ) {
                        let selected = saved.cloned().and_then(|saved| {
                            let (profile, workspace) =
                                context.ok_or("Open the Bot’s workspace first.")?;
                            if saved.id != bot
                                || saved.config.model.provider.as_str() != "agent-grok"
                            {
                                return Err("The selected Bot changed. Try again.");
                            }
                            cloud_setup::check_request(
                                &saved,
                                profile.as_uuid(),
                                workspace.as_uuid(),
                            )?;
                            Ok((saved, profile.as_uuid()))
                        });
                        self.bot_roster_action = None;
                        return self.begin_grok_move(
                            tab,
                            selected,
                            action == MenuAction::TestGrokReply,
                            action == MenuAction::RouteGrokChat,
                        );
                    }
                    let request = saved.and_then(|saved| {
                        if saved.id != bot {
                            return Err("The selected Bot changed. Try again.");
                        }
                        if action == MenuAction::CheckCloudDestination {
                            let (profile, workspace) =
                                context.ok_or("Open the Bot’s workspace first.")?;
                            return cloud_setup::check_request(
                                saved,
                                profile.as_uuid(),
                                workspace.as_uuid(),
                            );
                        }
                        cloud_setup::request(saved)
                    });
                    self.bot_roster_action = None;
                    if action == MenuAction::CheckCloudDestination {
                        return self.begin_cloud_check(request);
                    }
                    return self.open_cloud_setup(request);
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
        if let Some((bot, at)) = self.explore.bots_mut().take_menu() {
            let items = if let Some(bot) = bot {
                let row = self.explore.bots().menu_row(bot);
                let archived = row.as_ref().is_some_and(|row| row.archived);
                let paused = row.as_ref().is_some_and(|row| row.paused);
                // Settings, per-Bot Pause/Resume, and the Bot's lifecycle
                // (Archive / Unarchive and Trash).
                let mut items = vec![MenuAction::BotSettings];
                if !archived {
                    #[cfg(all(windows, feature = "cloud-bot-preview"))]
                    {
                        if row.is_some_and(|row| row.provider.as_str() == "agent-grok") {
                            items.push(MenuAction::PrepareGrokMove);
                            items.push(MenuAction::TestGrokReply);
                            items.push(MenuAction::RouteGrokChat);
                        }
                        items.push(MenuAction::CheckCloudDestination);
                        items.push(MenuAction::PrepareCloudBot);
                    }
                    items.push(if paused {
                        MenuAction::ResumeBot
                    } else {
                        MenuAction::PauseBot
                    });
                }
                items.push(MenuAction::Divider);
                items.push(if archived {
                    MenuAction::UnarchiveBot
                } else {
                    MenuAction::ArchiveBot
                });
                items.push(MenuAction::TrashBot);
                items
            } else {
                let mut items = Vec::new();
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                items.push(MenuAction::TestCloudRuntime);
                if let Some(control) = self.explore.bots().team().control() {
                    items.push(MenuAction::BotTeamPause(control.words));
                }
                items.push(MenuAction::BotArchived(self.explore.bots().archived_open()));
                items.push(MenuAction::OpenTrash);
                items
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
