// SPDX-License-Identifier: MPL-2.0
//! The same contextual pane as the main Bot tab. The menu retains its
//! subject (not an index into the filtered roster) until the person chooses.
use super::*;

impl Chats {
    pub(super) fn set_section(&mut self, section: Option<Section>) {
        if section.is_none() {
            self.panel_entered = None;
        } else if self.compact
            && self.section.is_none()
            && !koru_workspace_host::environment::reduced_motion().unwrap_or(false)
        {
            self.panel_entered = Some(Instant::now());
        }
        self.section = section;
        self.panel = library::Surface::default();
        if let Some(s) = self.small_mut() {
            s.view.set_context_open(section.is_some());
        }
        if let Some(view) = self.active_bot() {
            view.set_chat_context_visible(section.is_some());
            let activity = section == Some(Section::BotActivity);
            if activity && !view.ranked_threads() {
                view.conversation_list_moved();
            }
            view.show_context_library(section == Some(Section::Artifacts));
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            view.show_profile(section == Some(Section::BotProfile));
            let bot = view.bot();
            view.routines
                .show(bot, activity || section == Some(Section::Routines));
        }
        if section.is_none() && self.focus == Focus::Pane {
            self.focus_on(Focus::Chat);
            if let Some(s) = self.small_mut().filter(|s| !s.view.showing_card()) {
                s.view.focus_composer();
            }
        }
    }

    pub(super) fn sync_panel(&mut self) -> bool {
        let Some(section) = self.section else {
            return false;
        };
        let visit = self.visit;
        let mut data = self.active_bot().and_then(|view| match section {
            Section::BotActivity => view.context_activity(visit),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Section::BotProfile => view.context_profile(visit),
            Section::Routines => {
                let mut data = view.context_subject(visit)?;
                data.section = Section::Routines;
                data.routines = Some(
                    context_routines::Data::from_state(&view.routines)
                        .with_creation(view.can_create_routine()),
                );
                Some(data)
            }
            _ => view.context_library_data(visit),
        });
        if let (Some(data), Some(chat)) = (&mut data, self.active) {
            data.current = chat;
            crate::mainview::bot_context::describe_bot(data, &self.roster, None);
        }
        self.panel
            .update(data, self.panel.area, self.panel.floating)
    }

    pub(super) fn pane_action(&mut self, action: library::Action) -> bool {
        use library::Action;
        match action {
            Action::Search => {
                self.focus_on(Focus::Pane);
                self.panel.focus = Some(library::SEARCH);
                true
            }
            Action::Escape | Action::Close => {
                self.set_section(None);
                self.layout();
                true
            }
            Action::Section(s) => {
                self.set_section(Some(s));
                self.layout();
                self.focus_on(Focus::Pane);
                true
            }
            Action::Settings(bot, _) | Action::EditRole(bot)
                if self
                    .panel
                    .data
                    .as_ref()
                    .is_some_and(|d| d.bot == bot && d.section == Section::BotProfile) =>
            {
                let target = match action {
                    Action::Settings(_, page) => MenuAction::BotSettingsPage(page),
                    _ => MenuAction::EditBotRole,
                };
                self.forward(Forward::BotAction(bot, target))
            }
            Action::ChatMenu => {
                let at = self
                    .panel
                    .with_frame(|f| {
                        f.node(library::CHAT_MENU)
                            .map(|n| (n.rect.x, n.rect.y + n.rect.h))
                    })
                    .flatten()
                    .unwrap_or(self.pointer);
                self.current_menu(at)
            }
            Action::Routine(context_routines::Action::Menu(schedule)) => {
                let Some(chat) = self.active else {
                    return false;
                };
                let Some(view) = self
                    .active_bot()
                    .filter(|v| v.routines.expanded == Some(schedule))
                else {
                    return false;
                };
                let bot = view.bot();
                let deletable = view.routines.deletable(schedule);
                let at = self
                    .panel
                    .with_frame(|f| {
                        f.node(context_routines::menu_key(schedule))
                            .map(|n| (n.rect.x + n.rect.w, n.rect.y + n.rect.h))
                    })
                    .flatten()
                    .unwrap_or(self.pointer);
                let mut items = super::super::context_menu::routine_detail_items();
                if !deletable {
                    items.retain(|i| !matches!(i, MenuAction::RoutineDelete | MenuAction::Divider));
                }
                let mut popup = ContextMenu::aligned(
                    &mut self.engine,
                    MenuSubject::Routine { schedule },
                    at,
                    items,
                    koru_ui::menu::Anchor::ButtonRight,
                );
                let enabled = vec![true; popup.items().len()];
                popup.step(&enabled, 1);
                self.menu = Some(Menu {
                    popup,
                    parent: None,
                    bot,
                    chat: Some(chat),
                    from_list: false,
                });
                true
            }
            Action::Routine(context_routines::Action::Metrics(id)) => {
                self.handle_chat_request(ChatRequest::Metrics(id))
            }
            Action::Thread(chat) if self.active_bot().is_some_and(|v| v.activity_room(chat)) => {
                self.open_room(chat) || self.forward(Forward::Room(chat))
            }
            Action::Open(page) => self.page(page.document.as_uuid()),
            Action::Routine(action) => self
                .active_bot()
                .is_some_and(|v| v.perform_context_routine(action)),
            action => self
                .active_bot()
                .is_some_and(|v| v.perform_context_library(action)),
        }
    }

    fn show_menu(
        &mut self,
        bot: Option<BotId>,
        chat: ChatId,
        at: (f32, f32),
        from_list: bool,
    ) -> bool {
        let mut items: Vec<_> = ChatCommand::menu(true)
            .iter()
            .copied()
            .map(MenuAction::Inbox)
            .collect();
        if bot.is_none() && self.roster.listed_room(chat).is_some() {
            items = super::super::bot_roster::room_menu_items(&self.roster, chat, true, from_list);
        } else if let Some(bot) = bot {
            if from_list {
                items = super::super::bot_roster::bot_menu_items(&mut self.roster, bot);
                if items.is_empty() {
                    return false;
                }
                items.push(MenuAction::Divider);
                items.push(MenuAction::Inbox(ChatCommand::OpenMain));
            } else if self.roster.float_action(bot) == Some(Words::SmallChatFloat) {
                items.push(MenuAction::FloatChat(Words::SmallChatFloat));
            }
        }
        if !from_list
            && let Some(bot) = bot
            && self.roster.listed_room(chat).is_none()
        {
            items.extend([MenuAction::Divider, MenuAction::BotSettings]);
            if self.roster.is_in_cloud(bot) {
                items.push(MenuAction::BotDownloadDiagnostics);
            }
        }
        let subject = if bot.is_none() {
            MenuSubject::RoomChat { chat, visit: None }
        } else {
            MenuSubject::BotRoster { bot }
        };
        let mut popup = ContextMenu::new(&mut self.engine, subject, at, items);
        let enabled = vec![true; popup.items().len()];
        popup.step(&enabled, 1);
        self.menu = Some(Menu {
            popup,
            parent: None,
            bot,
            chat: Some(chat),
            from_list,
        });
        true
    }
    pub(super) fn thread_menu(&mut self, bot: BotId, at: (f32, f32)) -> bool {
        let Some(chat) = self.active else {
            return false;
        };
        let items = super::super::context_menu::thread_items(self.roster.thread_picker(bot, chat));
        if items.is_empty() {
            return false;
        }
        let mut popup = ContextMenu::new(
            &mut self.engine,
            MenuSubject::BotRoster { bot: Some(bot) },
            at,
            items,
        );
        let enabled = vec![true; popup.items().len()];
        popup.step(&enabled, 1);
        self.menu = Some(Menu {
            popup,
            parent: None,
            bot: Some(bot),
            chat: Some(chat),
            from_list: false,
        });
        true
    }

    pub(super) fn current_menu(&mut self, at: (f32, f32)) -> bool {
        let Some(chat) = self.active else {
            return false;
        };
        let bot = self
            .active_bot()
            .and_then(|v| v.bot())
            .or_else(|| self.small().filter(|s| !s.room).map(|s| s.bot.id));
        self.show_menu(bot, chat, at, false)
    }
    pub(super) fn list_menu(&mut self, key: koru_draw::el::Key) -> bool {
        let at = if self.compact && !self.split_chat() {
            self.button_bounds(compact::Button::Create)
        } else {
            self.roster
                .with_input_frame(self.list, self.list.y, |_, frame| {
                    frame.node(key).map(|n| n.rect)
                })
        }
        .map_or(self.pointer, |r| (r.x, r.y + r.h));
        let items = if key == roster::inbox::FILTER {
            if !roster::inbox::SHOW_STATUS_FILTER {
                return false;
            }
            vec![MenuAction::ChatStatus(self.roster.only_unread())]
        } else if key == roster::inbox::ADD {
            super::super::bot_roster::chat_create_items(self.roster.offers_room())
        } else {
            let mut items = vec![MenuAction::ChatList(Words::BotChatSearch)];
            if self.split_chat() {
                items.extend([
                    MenuAction::Divider,
                    MenuAction::ChatList(Words::FloatChatHideRail),
                ]);
            } else if !self.compact {
                items.extend([
                    MenuAction::Divider,
                    MenuAction::ChatList(Words::FloatChatDock),
                ]);
            }
            items.extend([
                MenuAction::Divider,
                MenuAction::BotArchived(self.roster.archived_open()),
            ]);
            items
        };
        let mut popup = ContextMenu::new(
            &mut self.engine,
            MenuSubject::BotRoster { bot: None },
            at,
            items,
        );
        let enabled = vec![true; popup.items().len()];
        popup.step(&enabled, 1);
        self.menu = Some(Menu {
            popup,
            parent: None,
            chat: None,
            bot: None,
            from_list: true,
        });
        true
    }

    pub(super) fn menu_requests(&mut self) -> bool {
        if let Some(menu) = self.roster.take_thread_menu() {
            let bot = menu.bot;
            let at = menu.pointer.unwrap_or_else(|| {
                self.roster
                    .with_input_frame(self.list, self.list.y, |_, frame| {
                        frame
                            .node(menu.button)
                            .map(|n| (n.rect.x, n.rect.y + n.rect.h))
                    })
                    .unwrap_or(self.pointer)
            });
            let mut popup = ContextMenu::new(
                &mut self.engine,
                MenuSubject::BotRoster { bot: Some(bot) },
                at,
                menu.items
                    .into_iter()
                    .map(|(k, word)| MenuAction::ThreadCommand(k, word))
                    .collect(),
            );
            let enabled = vec![true; popup.items().len()];
            popup.step(&enabled, 1);
            self.menu = Some(Menu {
                popup,
                parent: None,
                bot: Some(bot),
                chat: None,
                from_list: true,
            });
            return true;
        }
        if self.roster.take_filter_menu() {
            return self.list_menu(roster::inbox::FILTER);
        }
        if self.roster.take_add_menu() {
            return self.list_menu(roster::inbox::ADD);
        }
        if let Some((chat, at)) = self.roster.take_room_menu() {
            return self.show_menu(None, chat, at, true);
        }
        if let Some((bots, at)) = self.roster.take_multi_menu() {
            let mut items = Vec::new();
            if self.roster.can_start_room_with(&bots) {
                items.push(MenuAction::BotsStartRoom);
            }
            if !self.roster.writes_blocked()
                && !self.roster.multi_routines_toggling()
                && let Some(counts) = self.roster.multi_routine_counts(&bots)
            {
                let mut routine_items = Vec::new();
                if counts.paused > 0 {
                    routine_items.push(MenuAction::SetSelectedRoutines {
                        enabled: true,
                        count: counts.paused,
                    });
                }
                if counts.active > 0 {
                    routine_items.push(MenuAction::SetSelectedRoutines {
                        enabled: false,
                        count: counts.active,
                    });
                }
                if !routine_items.is_empty() {
                    if !items.is_empty() {
                        items.push(MenuAction::Divider);
                    }
                    items.extend(routine_items);
                }
            }
            if !items.is_empty() {
                let anchor = at
                    .or_else(|| {
                        self.roster
                            .with_input_frame(self.list, self.list.y, |_, frame| {
                                frame
                                    .node(roster::MULTI_BAR_MORE)
                                    .map(|n| (n.rect.x, n.rect.y + n.rect.h))
                            })
                    })
                    .unwrap_or(self.pointer);
                let mut popup = ContextMenu::new(
                    &mut self.engine,
                    MenuSubject::BotSelection { bots },
                    anchor,
                    items,
                );
                let enabled = vec![true; popup.items().len()];
                popup.step(&enabled, 1);
                self.menu = Some(Menu {
                    popup,
                    parent: None,
                    bot: None,
                    chat: None,
                    from_list: true,
                });
                return true;
            }
        }
        if let Some((bot, at)) = self.roster.take_menu() {
            let Some(bot) = bot else {
                return self.list_menu(roster::inbox::OPTIONS);
            };
            if let Some(chat) = self.roster.row(bot).map(|r| r.main_chat) {
                let anchor = at.or_else(|| {
                    let key = self.roster.thread_options(bot)?;
                    self.roster
                        .with_input_frame(self.list, self.list.y, |_, frame| {
                            frame.node(key).map(|n| (n.rect.x, n.rect.y + n.rect.h))
                        })
                });
                return self.show_menu(Some(bot), chat, anchor.unwrap_or(self.pointer), true);
            }
        }
        if let Some((chat, (x, y))) = self.active_bot().and_then(BotView::take_chat_menu) {
            let bot = self.active_bot().and_then(|v| v.bot());
            return self.show_menu(bot, chat, (self.body.x + x, self.body.y + y), false);
        }
        false
    }

    pub(super) fn open_filter_choices(&mut self) -> bool {
        let Some(m) = self.menu.as_mut() else {
            return false;
        };
        let [action @ MenuAction::ChatStatus(_)] = m.popup.items() else {
            return false;
        };
        let Some(items) = super::super::context_menu::submenu(*action) else {
            return false;
        };
        let mut choices = ContextMenu::as_submenu(
            &mut self.engine,
            m.popup.subject.clone(),
            m.popup.item_rect(self.viewport, 0),
            items,
            self.viewport,
        );
        choices.hover = choices
            .items()
            .iter()
            .position(|item| matches!(item, MenuAction::ChatUnread { selected: true, .. }));
        m.popup.hover = Some(0);
        m.parent = Some(std::mem::replace(&mut m.popup, choices));
        true
    }

    pub(super) fn choose_routine_pencil(&mut self, index: usize) -> bool {
        let Some(menu) = self.menu.as_ref() else {
            return false;
        };
        let Some(MenuAction::ThreadPick(pick)) = menu.popup.items().get(index) else {
            return false;
        };
        let (Some(bot), Some(chat)) = (menu.bot, menu.chat) else {
            return false;
        };
        if self.active != Some(chat) {
            return false;
        }
        let Some(thread) = self.roster.picked_routine_thread(bot, chat, *pick) else {
            return false;
        };
        let Some(row) = self.roster.row(bot).cloned() else {
            return false;
        };
        self.menu = None;
        self.forward(Forward::EditThreadRoutine(row, thread))
    }

    pub(super) fn choose(&mut self, index: Option<usize>) -> bool {
        if index == Some(0) && self.open_filter_choices() {
            return true;
        }
        let Some(menu) = self.menu.take() else {
            return false;
        };
        let Some(action) = index.and_then(|i| menu.popup.items().get(i)).copied() else {
            return true;
        };
        if let MenuSubject::BotSelection { bots } = menu.popup.subject {
            return match action {
                MenuAction::BotsStartRoom => self.roster.begin_room_with(&bots),
                MenuAction::SetSelectedRoutines { enabled, .. } => {
                    self.roster.set_selected_routines_enabled(&bots, enabled)
                }
                _ => false,
            };
        }
        if let MenuSubject::Routine { schedule } = menu.popup.subject {
            if self.active != menu.chat
                || !self
                    .active_bot()
                    .is_some_and(|v| v.bot() == menu.bot && v.routines.expanded == Some(schedule))
            {
                return false;
            }
            let routine = match action {
                MenuAction::ViewMetrics => context_routines::Action::Metrics(schedule),
                MenuAction::RoutineAccess => context_routines::Action::AccessPage(schedule, true),
                MenuAction::RoutineDelete => context_routines::Action::Delete(schedule),
                _ => return false,
            };
            return self.pane_action(library::Action::Routine(routine));
        }
        if let MenuAction::ThreadCommand(key, _) = action {
            self.roster.choose_thread_command(key);
            return true;
        }
        let Some(id) = menu.chat else {
            return match action {
                MenuAction::BotArchived(_) => self.roster.toggle_archived(),
                MenuAction::ChatList(Words::FloatChatDock) if !self.compact => {
                    self.queue_forward(Forward::Dock, true)
                }
                MenuAction::ChatList(Words::FloatChatHideRail) if self.split_chat() => {
                    self.hide_rail()
                }
                MenuAction::ChatUnread { unread, .. } => self.roster.set_unread_filter(unread),
                MenuAction::ChatList(Words::BotsNewBot) => self.start_creation(),
                MenuAction::ChatList(Words::RoomNew) => {
                    self.roster.press_key(roster::inbox::NEW_ROOM)
                }
                MenuAction::ChatList(Words::BotChatSearch) => self.open_search(),
                _ => false,
            };
        };
        let row = menu.bot.and_then(|b| self.roster.row(b)).cloned();
        let room = self.roster.listed_room(id).is_some();
        if menu.from_list
            && !(if room {
                self.roster.visible_room(id)
            } else {
                row.as_ref()
                    .is_some_and(|row| row.main_chat == id && self.roster.visible_bot(row))
            })
        {
            return true;
        }
        if !menu.from_list && self.active != Some(id) {
            return true;
        }
        if let MenuAction::ChatList(word) = action {
            let pin = menu
                .bot
                .map(roster::pins::Pin::Bot)
                .unwrap_or(roster::pins::Pin::Room(id));
            return self.roster.change_pin(pin, word);
        }
        if let MenuAction::Room(action) = action {
            use roster::inbox::RoomAction;
            if !room || menu.bot.is_some() || !self.roster.can_change_room(id, action) {
                return true;
            }
            match action {
                RoomAction::Cancel => {}
                _ => {
                    self.roster.change_room(id, action);
                }
            }
            return true;
        }
        if menu.from_list
            && !room
            && let Some(row) = row.as_ref()
        {
            if self.roster.writes_blocked() {
                return true;
            }
            match action {
                MenuAction::ShowBotBubble(key) => {
                    if self.roster.can_show_bubble(row.id, key) {
                        self.roster
                            .request_float(row.id, Words::SmallChatFloat, None);
                    }
                    return true;
                }
                MenuAction::BotViewAllThreads if !row.archived => {
                    if self.roster.view_all_threads(row.id) {
                        self.expand_avatar_rail();
                        self.requests();
                        if self.compact && !self.split_chat() {
                            return self.back_to_list();
                        }
                        self.focus_on(Focus::List);
                        self.layout();
                    }
                    return true;
                }
                MenuAction::BotNewConversation if !row.archived => {
                    if self
                        .active_bot()
                        .and_then(|v| v.bot())
                        .or_else(|| self.small().filter(|v| !v.room).map(|s| s.bot.id))
                        != Some(row.id)
                    {
                        self.open(row.clone(), id);
                    }
                    self.pending_thread = Some(row.id);
                    self.thread_requests();
                    return true;
                }
                MenuAction::BotSettings
                | MenuAction::BotMetrics
                | MenuAction::BotDownloadDiagnostics
                | MenuAction::PauseBot
                | MenuAction::ResumeBot
                | MenuAction::ArchiveBot
                | MenuAction::TrashBot
                | MenuAction::UnarchiveBot => {
                    return self.forward(Forward::BotAction(row.id, action));
                }
                _ => {}
            }
        }
        if let MenuAction::ThreadPick(pick) = action {
            if self.roster.choose_thread(pick) && pick.key.part == roster::threads::ALL {
                if self.compact && !self.split_chat() {
                    return self.back_to_list();
                }
                self.expand_avatar_rail();
                self.focus_on(Focus::List);
                self.layout();
            }
            return true;
        }
        if matches!(
            action,
            MenuAction::BotSettings | MenuAction::BotDownloadDiagnostics
        ) && !room
            && let Some(bot) = menu.bot
        {
            return self.forward(Forward::BotAction(bot, action));
        }
        if action == MenuAction::ThreadDetails {
            return self.toggle_details();
        }
        if room && action == MenuAction::FloatChat(Words::SmallChatFloat) {
            self.roster.request_float_room(id);
            return true;
        }
        if let MenuAction::FloatChat(word) = action
            && let Some(row) = row.as_ref()
        {
            self.roster.request_float(row.id, word, None);
            return true;
        }
        let MenuAction::Inbox(action) = action else {
            return true;
        };
        match action {
            ChatCommand::Find => {
                if room {
                    self.open_room(id);
                } else if let Some(row) = row {
                    self.open(row, id);
                }
                if self.active == Some(id) {
                    if self.panel.floating {
                        self.set_section(None);
                        self.layout();
                    }
                    self.focus_on(Focus::Chat);
                    self.find_chat();
                }
            }
            ChatCommand::OpenMain => {
                if room {
                    self.open_in_main(Forward::Room(id));
                } else if let Some(row) = row {
                    self.open_in_main(Forward::Chat(row, id));
                }
            }
        }
        true
    }
}
