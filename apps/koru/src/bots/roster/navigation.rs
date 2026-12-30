// SPDX-License-Identifier: MPL-2.0

//! Local navigation: row actions and conversation metadata. The rows are
//! in order of activity ([`BotsRoster::apply_order`]).
//! Read markers remain in the Chats navigator's shared SeenBook.

use super::pins::Pin;
use super::*;
use koru_ai_core::ChatId;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Navigation {
    pub menu: Option<(Option<BotId>, Option<(f32, f32)>)>,
    pub multi_menu: Option<(Vec<BotId>, Option<(f32, f32)>)>,
    pub drag: Option<Drag>,
    pub unread: HashSet<BotId>,
    // Use the same groups as the Inbox, even when a Bot's last result
    // was just handled. Per-Bot polls are a fallback for older gateways.
    pub(super) results: std::collections::HashMap<BotId, bool>,
    cloud_queues: std::collections::HashMap<BotId, bool>,
    pub current: Option<ChatId>,
    /// A nested Room opens in the center while this Bot's directory stays in the sidebar.
    pub(super) thread_room: Option<ThreadRoom>,
    pub pending_threads: Option<(BotId, threads::RowIntent)>,
    floating: Vec<uuid::Uuid>,
    float_request: Option<FloatRequest>,
}

pub(super) struct ThreadRoom {
    pub room: ChatId,
    pub bot: BotId,
    pub reader: ChatId,
    pub previous: Option<ChatId>,
}

enum FloatRequest {
    Bot(BotId, Words, Option<(i32, i32)>),
    Room(ChatId),
}

pub(super) struct Drag {
    source: Pin,
    start: (f32, f32),
    drop: Option<(Pin, bool)>,
    armed: bool,
}

pub(crate) fn more_key(bot: BotId) -> Key {
    Key::model(bot.as_uuid().as_u128(), "bot-more")
}

pub(super) fn face_key(bot: BotId) -> Key {
    Key::model(bot.as_uuid().as_u128(), "bot-avatar")
}

impl BotsRoster {
    pub(crate) fn placement(&self, bot: BotId) -> Option<koru_ai_ui::bot_move::Badge> {
        self.face_state
            .borrow()
            .moves
            .iter()
            .find(|m| m.0 == bot)
            .map(|m| m.1)
    }

    /// Whether `bot` is currently hosted in the cloud (as opposed to local or
    /// still moving to the cloud for the first time).
    pub(crate) fn is_in_cloud(&self, bot: BotId) -> bool {
        use koru_ai_ui::bot_move::Badge;
        self.bot_cloud_status(bot).is_some()
            || matches!(
                self.placement(bot),
                Some(
                    Badge::Ready
                        | Badge::Desktop
                        | Badge::Reconnecting
                        | Badge::Disconnected
                        | Badge::UpgradeToDesktop
                        | Badge::DowngradeToLight
                        | Badge::Local
                )
            )
    }

    pub(crate) fn set_floating(&mut self, ids: &[uuid::Uuid]) -> bool {
        if self.navigation.floating == ids {
            return false;
        }
        self.navigation.floating = ids.to_vec();
        true
    }
    pub(crate) fn floating(&self, bot: BotId) -> bool {
        self.navigation.floating.contains(&bot.as_uuid())
    }
    pub(crate) fn global_home(&self, id: uuid::Uuid) -> Option<koru_core::WorkspaceId> {
        if self.listener.is_none() || self.writes_blocked() || self.problem.is_some() {
            return None;
        }
        let snapshot = self.snapshot.as_ref().filter(|s| s.features.scope)?;
        let bot = snapshot.bots.iter().find(|b| {
            b.id.as_uuid() == id
                && b.lifecycle.is_active()
                && b.summary
                    .as_ref()
                    .is_some_and(|s| s.scope == koru_ai_core::bots::BotScope::Profile)
        })?;
        Some(koru_core::WorkspaceId::from_uuid(
            bot.home_workspace.as_uuid(),
        ))
    }

    pub(crate) fn float_action(&self, bot: BotId) -> Option<Words> {
        let row = self.row(bot)?;
        (koru_window::non_activating::is_supported()
            && (self.workspace == Some(row.home) || self.global_home(bot.as_uuid()).is_some())
            && !self.writes_blocked()
            && !row.archived)
            .then(|| {
                if self.floating(bot) {
                    Words::FloatBotBack
                } else {
                    Words::SmallChatFloat
                }
            })
    }
    pub(crate) fn float_label(&self, bot: &RosterBot) -> String {
        if self.floating(bot.id) {
            t(self.lang, Words::FloatBotBack).to_owned()
        } else {
            koru_i18n::fill(t(self.lang, Words::FloatBotName), &[&bot.name])
        }
    }
    pub(crate) fn request_float(
        &mut self,
        bot: BotId,
        action: Words,
        at: Option<(i32, i32)>,
    ) -> bool {
        if self.float_action(bot) != Some(action) {
            return false;
        }
        self.navigation.float_request = Some(FloatRequest::Bot(bot, action, at));
        true
    }
    pub(crate) fn floating_room_owner(&self, chat: ChatId) -> Option<&RosterBot> {
        let room = self.listed_room(chat)?;
        if self.writes_blocked()
            || room.lifecycle != "active"
            || self.workspace?.as_uuid() != room.room.workspace_id
        {
            return None;
        }
        self.row(BotId::from_uuid(room.bot?))
            .filter(|owner| !owner.archived)
    }
    pub(crate) fn can_float_room(&self, chat: ChatId) -> bool {
        koru_window::non_activating::is_supported()
            && !self.navigation.floating.contains(&chat.as_uuid())
            && self.floating_room_owner(chat).is_some()
    }
    pub(crate) fn request_float_room(&mut self, chat: ChatId) -> bool {
        if !self.can_float_room(chat) {
            return false;
        }
        self.navigation.float_request = Some(FloatRequest::Room(chat));
        true
    }
    pub(crate) fn take_float(&mut self) -> Option<koru_workspace_host::FloatCommand> {
        use koru_workspace_host::{FloatCommand, ItemAction};
        let (id, action) = match self.navigation.float_request.take()? {
            FloatRequest::Bot(bot, word, at) if self.float_action(bot) == Some(word) => {
                let action = if word == Words::FloatBotBack {
                    ItemAction::Dock
                } else {
                    ItemAction::Pin(at)
                };
                (bot.as_uuid(), action)
            }
            FloatRequest::Room(chat) if self.can_float_room(chat) => {
                (chat.as_uuid(), ItemAction::Pin(None))
            }
            _ => return None,
        };
        Some(FloatCommand::Item {
            workspace: koru_core::WorkspaceId::from_uuid(self.workspace?.as_uuid()),
            id,
            action,
        })
    }
    pub(crate) fn drop_outside(&mut self, (x, y): (f32, f32), viewport: (f32, f32)) -> bool {
        let Some(bot) = self.carried_bot() else {
            return false;
        };
        if x >= 0. && y >= 0. && x < viewport.0 && y < viewport.1 {
            return false;
        }
        self.cancel_drag();
        self.request_float(
            bot,
            Words::SmallChatFloat,
            Some((x.round() as i32, y.round() as i32)),
        )
    }
    pub(crate) fn current_thread(&self, bot: BotId) -> Option<ChatId> {
        self.navigation
            .current
            .filter(|_| self.selected == Some(bot))
    }
    pub(crate) fn room_directory(&self, room: ChatId) -> Option<(BotId, ChatId)> {
        let origin = self.navigation.thread_room.as_ref()?;
        ((origin.room == room || origin.previous == Some(room))
            && self
                .row(origin.bot)
                .is_some_and(|row| !row.archived && self.visible_bot(row)))
        .then_some((origin.bot, origin.reader))
    }
    pub(crate) fn release_room_directory(&mut self) {
        self.navigation.thread_room = None;
    }
    pub(crate) fn set_current_conversation(&mut self, current: Option<(BotId, ChatId)>) -> bool {
        let chat = current.map(|(_, chat)| chat);
        let origin = chat.and_then(|chat| self.room_directory(chat));
        if let Some(source) = self.navigation.thread_room.as_mut()
            && Some(source.room) == chat
        {
            source.previous = None;
        }
        if origin.is_none() && chat != self.navigation.current {
            self.navigation.thread_room = None;
        }
        let bot = origin.map(|(bot, _)| bot).or_else(|| {
            current
                .filter(|(_, chat)| !self.rooms().iter().any(|r| r.thread == chat.as_uuid()))
                .map(|(bot, _)| bot)
        });
        let changed = self.navigation.current != chat || self.selected != bot;
        self.navigation.current = chat;
        if self.selected != bot {
            self.threads = Default::default();
        }
        if self
            .navigation
            .pending_threads
            .is_some_and(|(id, _)| Some(id) != bot)
        {
            self.navigation.pending_threads = None;
        }
        self.selected = bot;
        if changed {
            self.keep_focus();
        }
        changed
    }

    pub(crate) fn menu_row(&self, bot: BotId) -> Option<RosterBot> {
        self.row(bot).cloned().or_else(|| self.archived_row(bot))
    }

    pub(crate) fn request_menu(&mut self, at: (f32, f32)) {
        self.navigation.menu = Some((None, Some(at)));
    }

    pub(crate) fn take_menu(&mut self) -> Option<(Option<BotId>, Option<(f32, f32)>)> {
        self.navigation.menu.take()
    }

    pub(crate) fn take_multi_menu(&mut self) -> Option<(Vec<BotId>, Option<(f32, f32)>)> {
        self.navigation.multi_menu.take()
    }

    /// **A right-click on a Bot's row raises its ⋯ menu** where the pointer
    /// is (2026-11-24: "right click on bot row should show the same context
    /// menu"). `true` when it landed on a Bot, archived ones included.
    pub(crate) fn context_menu(&mut self, area: Rect, top: f32, x: f32, y: f32) -> bool {
        let Some(key) = self.with_input_frame(area, top, |_, frame| frame.hit_at(x, y)) else {
            return false;
        };
        if self.thread_menu(key, Some((x, y))) || self.room_menu(key, (x, y)) {
            self.clear_multi_selection();
            return true;
        }
        let bot = self
            .bots
            .iter()
            .map(|bot| bot.id)
            .chain(self.archived.iter().map(|bot| bot.id))
            .find(|bot| {
                key == row_key(*bot)
                    || key == more_key(*bot)
                    || key == archived_key(*bot)
                    || self.thread_control_owner(key) == Some(*bot)
            });
        let Some(bot) = bot else {
            return false;
        };
        self.cancel_drag();
        if self.multi_selection.len() >= 2 && self.multi_selection.contains(&bot) {
            self.navigation.multi_menu = Some((self.multi_selection.clone(), Some((x, y))));
            return true;
        }
        self.clear_multi_selection();
        self.navigation.menu = Some((Some(bot), Some((x, y))));
        true
    }

    /// **The Bot being carried**, once the drag has armed: out of the
    /// column it opens where it is dropped (2026-11-24: "Allow me to drag
    /// the bot into the view and open in a split view").
    pub(crate) fn carried_bot(&self) -> Option<BotId> {
        self.navigation
            .drag
            .as_ref()
            .filter(|drag| drag.armed)
            .and_then(|drag| match drag.source {
                Pin::Bot(b) => Some(b),
                Pin::Room(_) => None,
            })
    }

    pub(super) fn row_action(
        &self,
        key: Key,
        label: Words,
        glyph: Option<char>,
        selected: bool,
    ) -> El {
        let mut button = row("Bot row action")
            .id(key)
            .w(metrics::NAV_ROW_MIN)
            .h(metrics::NAV_ROW_MIN)
            .items_center()
            .focusable()
            .action(Action::Click)
            .action(Action::Focus)
            .semantics(Role::Button)
            .name(label)
            .radius(Radius::S);
        if let Some(glyph) = glyph {
            button = button
                .hit()
                .states(&BOT_ROW_STATES)
                .selected(selected)
                .child(koru_draw::el::spacer())
                .child(icon(glyph, IconSize::S).decorative().ink(if selected {
                    Ink::Accent
                } else {
                    Ink::Secondary
                }))
                .child(koru_draw::el::spacer());
        }
        button
    }

    pub(super) fn more_button(&self, bot: BotId) -> El {
        let shown = self.focus == Some(more_key(bot)) || self.hover == Some(bot);
        let button = self.row_action(
            more_key(bot),
            Words::A11yMoreActions,
            shown.then_some(icons::DOTS_THREE),
            false,
        );
        if !shown && self.pins().contains(&Pin::Bot(bot)) {
            button
                .child(koru_draw::el::spacer())
                .child(
                    icon(icons::PUSH_PIN, IconSize::S)
                        .decorative()
                        .ink(Ink::Secondary),
                )
                .child(koru_draw::el::spacer())
        } else {
            button
        }
    }

    pub(crate) fn unread_mark(&self) -> El {
        koru_draw::el::leaf(
            "Bot unread conversations",
            MarkLeaf(ChatStatus::Unread, false),
        )
        .decorative()
    }

    pub(crate) fn pointer_active(&self) -> bool {
        self.navigation.drag.is_some()
    }

    pub(crate) fn drag_armed(&self) -> bool {
        self.navigation.drag.as_ref().is_some_and(|drag| drag.armed)
    }

    pub(super) fn begin_drag(&mut self, bot: BotId, area: Rect, top: f32, x: f32, y: f32) {
        let _ = (area, top);
        if self.bots.iter().any(|row| row.id == bot) {
            self.start_pin_drag(Pin::Bot(bot), x, y);
        } else {
            self.ask_open(bot);
        }
    }

    pub(super) fn start_pin_drag(&mut self, source: Pin, x: f32, y: f32) {
        self.navigation.drag = Some(Drag {
            source,
            start: (x, y),
            drop: None,
            armed: false,
        });
    }
    pub(super) fn pin_drop(&self) -> Option<(Key, bool)> {
        self.navigation
            .drag
            .as_ref()?
            .drop
            .map(|(p, after)| (p.key(), after))
    }
    pub(super) fn move_drag(&mut self, area: Rect, top: f32, x: f32, y: f32) -> bool {
        let Some(drag) = self.navigation.drag.as_mut() else {
            return false;
        };
        if !drag.armed && (x - drag.start.0).hypot(y - drag.start.1) < 5.0 {
            return false;
        }
        drag.armed = true;
        let source = drag.source;
        drag.drop = None;
        if x >= area.x
            && x <= area.x + area.w
            && y >= top
            && y <= area.y + area.h
            && self.pins().contains(&source)
        {
            let pins = self.visible_pins();
            let target = self.with_input_frame(area, top, |_, frame| {
                pins.into_iter().find_map(|p| {
                    let r = frame.node(p.key())?.rect;
                    (y >= r.y && y < r.y + r.h && p != source).then_some((p, y > r.y + r.h / 2.))
                })
            });
            self.navigation.drag.as_mut().unwrap().drop = target;
        }
        true
    }

    pub(crate) fn mouse_up(&mut self) -> bool {
        let Some(drag) = self.navigation.drag.take() else {
            return false;
        };
        if !drag.armed {
            match drag.source {
                Pin::Bot(bot) => {
                    self.ask_open(bot);
                }
                Pin::Room(_) => {
                    self.press_chat(drag.source.key());
                }
            }
        } else if let Some((target, after)) = drag.drop {
            self.save_pins(self.reordered(drag.source, target, after));
        }
        true
    }

    pub(crate) fn cancel_drag(&mut self) -> bool {
        self.navigation.drag.take().is_some()
    }

    /// **The most recently active Bot first** (Steven, 2026-11-25: "Sort
    /// bots by latest activity to the top"): by when anything last
    /// happened in its conversations. Bots with equal times keep the
    /// service's order.
    pub(super) fn apply_order(&mut self) {
        self.bots.sort_by_key(|row| {
            std::cmp::Reverse(
                row.summary
                    .as_ref()
                    .map_or(0, |summary| summary.active_at_ms),
            )
        });
    }

    pub(super) fn navigation_workspace_changed(&mut self) {
        self.navigation.drag = None;
        self.navigation.menu = None;
        self.navigation.multi_menu = None;
        self.navigation.floating.clear();
        self.navigation.float_request = None;
        self.navigation.unread.clear();
        self.navigation.cloud_queues.clear();
        self.navigation.results.clear();
        self.navigation.current = None;
        self.navigation.pending_threads = None;
    }

    pub(super) fn carried_key(&self) -> Option<Key> {
        self.navigation
            .drag
            .as_ref()
            .filter(|drag| drag.armed)
            .map(|drag| drag.source.key())
    }

    pub(crate) fn has_unread(&self, bot: BotId) -> bool {
        self.row(bot).is_some_and(|row| {
            let results = self
                .navigation
                .results
                .get(&bot)
                .copied()
                .or_else(|| self.navigation.cloud_queues.get(&bot).copied());
            summary::needs_attention(row, self.navigation.unread.contains(&bot), results)
        })
    }

    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(crate) fn update_cloud_queue(&mut self, bot: BotId, pending: bool) -> bool {
        self.navigation.cloud_queues.insert(bot, pending) != Some(pending)
    }

    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(crate) fn set_cloud_queues(
        &mut self,
        queues: std::collections::HashMap<BotId, bool>,
    ) -> bool {
        if self.navigation.cloud_queues == queues {
            return false;
        }
        self.navigation.cloud_queues = queues;
        true
    }

    pub(crate) fn set_unread(&mut self, unread: HashSet<BotId>) -> bool {
        if self.navigation.unread == unread {
            return false;
        }
        self.navigation.unread = unread;
        self.keep_focus();
        true
    }
}
