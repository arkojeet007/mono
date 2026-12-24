// SPDX-License-Identifier: MPL-2.0
//! Room navigation only changes the pane. Chat ownership stays with the tab.
use super::*;
use crate::mainview::{MenuAction, MenuSubject, NewDocument, PromptPurpose, context_menu};
use koru_ai_core::{ChatId, bots::BotId};
use koru_api_client::bot_threads::Command as Thread;
use room::{Command, Panel};
use uuid::Uuid;

impl MainView {
    pub(super) fn sync_room_subject(&mut self) -> bool {
        let TabView::Bot(view) = &mut self.panes.focused_mut().tabs_mut().active_mut().view else {
            return false;
        };
        view.sync_room(self.explore.bots().listed_room(view.chat_id()))
    }
    fn current_room_panel(&self) -> Option<&Panel> {
        let TabView::Bot(view) = &self.tabs().active_tab().view else {
            return None;
        };
        view.room_panel()
    }
    fn member_cloud_badge(&self, bot: BotId) -> Option<koru_ai_ui::bot_move::Badge> {
        if let Some(badge) = self.explore.bots().placement(bot) {
            return Some(badge);
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        {
            let id = bot.as_uuid();
            let routes = &self.cloud_watch.routes;
            if routes.reachable(id) || routes.disconnected(id) {
                return Some(if routes.reconnecting(id) {
                    koru_ai_ui::bot_move::Badge::Reconnecting
                } else if routes.disconnected(id) {
                    koru_ai_ui::bot_move::Badge::Disconnected
                } else if routes.can_view(id) {
                    koru_ai_ui::bot_move::Badge::Desktop
                } else {
                    koru_ai_ui::bot_move::Badge::Ready
                });
            }
        }
        None
    }
    pub(super) fn describe_room(&self, data: &mut Data) {
        let Some(r) = data.room.as_mut() else { return };
        if r.selected.is_none() {
            r.can_add = !self.explore.bots().room_candidates(&r.info).is_empty();
            r.shared = self
                .assignment_primary_title(r.chat.as_uuid())
                .map(|title| {
                    let count = self
                        .assignment_summary(r.chat.as_uuid())
                        .map_or(1, |s| s.artifact_count);
                    if count > 1 {
                        format!("{title}  +{}", count - 1)
                    } else {
                        title
                    }
                });
            for member in r
                .info
                .participants
                .iter()
                .filter(|m| m.active && !m.deleted)
            {
                let id = BotId::from_uuid(member.bot_id);
                let paused = self.explore.bots().row(id).is_some_and(|b| b.paused);
                let status = self.bot_location(id, data.lang);
                let queued = self
                    .explore
                    .bots()
                    .bot_cloud_status(id)
                    .and_then(|c| c.queued)
                    .filter(|pos| *pos > 0);
                let subtitle = if let Some(pos) = queued {
                    let q = koru_i18n::fill(
                        koru_i18n::t(data.lang, koru_i18n::Key::CloudPodsStateQueued),
                        &[&pos.to_string()],
                    );
                    format!("{status} · {q}")
                } else if paused {
                    format!(
                        "{status} · {}",
                        koru_i18n::t(data.lang, koru_i18n::Key::BotsPaused)
                    )
                } else if let Some(state) =
                    super::activity_label(self.explore.bots(), id, data.lang)
                {
                    format!("{status} · {state}")
                } else {
                    status
                };
                r.status.insert(id, subtitle);
                if let Some(badge) = self.member_cloud_badge(id) {
                    r.cloud.insert(id, badge);
                }
            }
        }
    }
    fn room_subject(&self) -> Option<MenuSubject> {
        let tab = self.tabs().active_tab();
        let TabView::Bot(view) = &tab.view else {
            return None;
        };
        Some(MenuSubject::BotChat {
            bot: view.bot()?,
            tab: tab.id,
            chat: view.room_panel()?.chat,
        })
    }
    pub(in crate::mainview) fn room_notch(&mut self, at: (f32, f32)) -> bool {
        let Some(subject) = self.room_subject() else {
            return false;
        };
        let mut items = vec![
            MenuAction::RoomPanel(Command::Overview),
            MenuAction::Inbox(koru_chats_ui::inbox::ChatCommand::Find),
            MenuAction::Divider,
        ];
        if self.room_command_allowed(Command::Add) {
            items.push(MenuAction::RoomPanel(Command::Add));
        }
        items.push(MenuAction::RoomPanel(Command::Rename));
        self.open_subject_menu_hung(subject, items, at, crate::mainview::MenuAnchor::Cursor)
    }
    pub(in crate::mainview) fn room_member_menu_at(&mut self, x: f32, y: f32) -> bool {
        let Some(Action::Room(Command::Inspect(bot) | Command::MemberMenu(bot))) = self
            .bot_context
            .hit(x, y)
            .and_then(|key| self.bot_context.action(key))
        else {
            return false;
        };
        if self
            .current_room_panel()
            .is_none_or(|panel| panel.selected.is_some())
            || !self.room_command_allowed(Command::MemberMenu(bot))
        {
            return false;
        }
        let Some(subject) = self.room_subject() else {
            return false;
        };
        let items = self.member_actions(bot);
        !items.is_empty()
            && self.open_subject_menu_hung(
                subject,
                items,
                (x, y),
                crate::mainview::MenuAnchor::Cursor,
            )
    }
    pub(super) fn member_actions(&self, bot: BotId) -> Vec<MenuAction> {
        let Some(panel) = self.current_room_panel() else {
            return vec![];
        };
        [
            Command::MakeLeader(panel.chat, bot),
            Command::Remove(panel.chat, bot),
        ]
        .into_iter()
        .filter(|&c| self.room_command_allowed(c))
        .map(MenuAction::RoomPanel)
        .collect()
    }
    pub(in crate::mainview) fn room_command_allowed(&self, command: Command) -> bool {
        let Some(panel) = self.current_room_panel() else {
            return false;
        };
        match command {
            Command::Inspect(id) => panel.contains(id),
            Command::MemberMenu(id) => {
                panel.contains(id) && panel.info.lead_bot != Some(id.as_uuid())
            }
            Command::MakeLeader(chat, id)
            | Command::Remove(chat, id)
            | Command::ConfirmRemove(chat, id) => {
                chat == panel.chat
                    && panel.contains(id)
                    && !self.explore.bots().room_change_pending()
                    && panel.info.lead_bot != Some(id.as_uuid())
                    && (matches!(command, Command::MakeLeader(..)) || panel.info.lead_bot.is_some())
            }
            Command::Invite(id) => self
                .explore
                .bots()
                .room_candidates(&panel.info)
                .iter()
                .any(|(bot, _)| *bot == id),
            Command::Add => !self.explore.bots().room_candidates(&panel.info).is_empty(),
            Command::Rename => panel.revision > 0,
            _ => true,
        }
    }
    pub(in crate::mainview) fn rename_active_room(
        &mut self,
        chat: ChatId,
        revision: u64,
        title: String,
    ) -> bool {
        if !self
            .current_room_panel()
            .is_some_and(|p| p.chat == chat && p.revision == revision)
            || title.trim().is_empty()
        {
            return false;
        }
        self.explore.start_bots(crate::search::gateway_root());
        self.explore.bots_mut().submit_room_change(Thread::Rename {
            id: Uuid::new_v4(),
            thread: chat,
            revision,
            title,
        })
    }
    pub(in crate::mainview) fn room_panel_command(&mut self, command: Command) -> bool {
        if !self.room_command_allowed(command) {
            return false;
        }
        let Some(panel) = self.current_room_panel() else {
            return false;
        };
        let chat = panel.chat;
        match command {
            Command::Close => self.context.is_open() && self.toggle_context(),
            Command::Shared => {
                if self
                    .assignment_summary(chat.as_uuid())
                    .is_some_and(|s| s.artifact_count > 1)
                    && let Some(anchor) = self
                        .bot_context
                        .with_frame(|f| f.node(room::SHARED).map(|n| n.rect))
                        .flatten()
                {
                    return self.request_artifact(chat.as_uuid(), Some(anchor));
                }
                self.open_assignment_artifact(chat.as_uuid())
            }
            Command::MemberMenu(bot) => {
                let Some(subject) = self.room_subject() else {
                    return false;
                };
                let at = self
                    .bot_context
                    .with_frame(|f| {
                        f.node(room::actions_key(bot))
                            .map(|n| (n.rect.x, n.rect.y + n.rect.h))
                    })
                    .flatten()
                    .unwrap_or(self.pointer);
                self.open_subject_menu(subject, self.member_actions(bot), at)
            }
            Command::CancelRemove => true,
            Command::Remove(_, bot) => {
                let Some(subject) = self.room_subject() else {
                    return false;
                };
                let Some(m) = panel.members().find(|m| m.bot_id == bot.as_uuid()) else {
                    return false;
                };
                context_menu::set_forward_names(
                    [
                        (bot.as_uuid(), m.name.clone()),
                        (chat.as_uuid(), panel.title.clone()),
                    ]
                    .into_iter()
                    .collect(),
                );
                self.open_subject_menu(
                    subject,
                    vec![
                        MenuAction::RoomPanel(Command::CancelRemove),
                        MenuAction::RoomPanel(Command::ConfirmRemove(chat, bot)),
                    ],
                    self.pointer,
                )
            }
            Command::MakeLeader(_, bot) | Command::ConfirmRemove(_, bot) => {
                let id = Uuid::new_v4();
                let request = if matches!(command, Command::MakeLeader(..)) {
                    Thread::SetRoomLead {
                        id,
                        thread: chat,
                        bot,
                    }
                } else {
                    Thread::RemoveRoomMember {
                        id,
                        thread: chat,
                        bot,
                    }
                };
                self.explore.start_bots(crate::search::gateway_root());
                self.explore.bots_mut().submit_room_change(request)
            }
            Command::Invite(bot) => {
                self.explore.start_bots(crate::search::gateway_root());
                self.explore
                    .bots_mut()
                    .submit_room_change(Thread::AddParticipant {
                        id: Uuid::new_v4(),
                        thread: chat,
                        bot,
                    })
            }
            Command::Rename => {
                let (revision, title) = (panel.revision, panel.title.clone());
                if self.new_document.is_some() {
                    return false;
                }
                self.new_document = Some(NewDocument::with_purpose(
                    &mut self.engine,
                    PromptPurpose::RenameRoom(chat, revision),
                    &title,
                ));
                true
            }
            Command::More | Command::Add => {
                let Some(subject) = self.room_subject() else {
                    return false;
                };
                let add = command == Command::Add;
                let candidates = if add {
                    self.explore.bots().room_candidates(&panel.info)
                } else {
                    let hidden = panel.split(self.bot_context.area.w).1;
                    hidden
                        .into_iter()
                        .filter_map(|id| {
                            Some((
                                id,
                                panel
                                    .members()
                                    .find(|m| m.bot_id == id.as_uuid())?
                                    .name
                                    .clone(),
                            ))
                        })
                        .collect()
                };
                if candidates.is_empty() {
                    return false;
                }
                context_menu::set_forward_names(
                    candidates
                        .iter()
                        .map(|(id, name)| (id.as_uuid(), name.clone()))
                        .collect(),
                );
                let items = candidates
                    .into_iter()
                    .map(|(id, _)| {
                        MenuAction::RoomPanel(if add {
                            Command::Invite(id)
                        } else {
                            Command::Inspect(id)
                        })
                    })
                    .collect();
                let key = if add { room::ADD } else { room::MORE };
                let at = self
                    .bot_context
                    .with_frame(|frame| {
                        frame
                            .node(key)
                            .map(|n| (n.rect.x + n.rect.w, n.rect.y + n.rect.h + 4.))
                    })
                    .flatten()
                    .unwrap_or(self.pointer);
                self.open_subject_menu(subject, items, at)
            }
            Command::Overview | Command::Inspect(_) => {
                let entering = panel.selected.is_none();
                let id = if let Command::Inspect(id) = command {
                    Some(id)
                } else {
                    None
                };
                let TabView::Bot(view) = self.active_view() else {
                    return false;
                };
                if !view.room_panel.as_mut().is_some_and(|p| p.choose(id)) {
                    return false;
                }
                if entering || id.is_none() {
                    self.context_view.select(Section::BotActivity);
                }
                if !self.context.is_open() {
                    self.toggle_context();
                }
                self.sync_bot_context();
                self.focus_bot_context();
                true
            }
        }
    }
}
