// SPDX-License-Identifier: MPL-2.0

//! Local navigation: row actions and conversation metadata. The rows are
//! in order of activity ([`BotsRoster::apply_order`]).
//! Read markers remain in the Chats navigator's shared SeenBook.

use super::*;
use koru_ai_core::ChatId;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Navigation {
    pub control: Option<BotId>,
    pub menu: Option<(Option<BotId>, Option<(f32, f32)>)>,
    pub drag: Option<Drag>,
    pub unread: HashSet<BotId>,
    // The local Routine snapshot is frozen for the duration of a cloud move.
    cloud_queues: std::collections::HashMap<BotId, bool>,
    pub current: Option<ChatId>,
}

pub(super) struct Drag {
    bot: BotId,
    start: (f32, f32),
    original: Vec<BotId>,
    armed: bool,
}

pub(crate) fn more_key(bot: BotId) -> Key {
    Key::model(bot.as_uuid().as_u128(), "bot-more")
}

pub(super) fn control_key(bot: BotId) -> Key {
    Key::model(bot.as_uuid().as_u128(), "bot-control")
}

pub(super) fn face_key(bot: BotId) -> Key {
    Key::model(bot.as_uuid().as_u128(), "bot-avatar")
}

impl BotsRoster {
    pub(super) fn placement(&self, bot: BotId) -> Option<koru_ai_ui::bot_move::Badge> {
        self.face_state
            .borrow()
            .moves
            .iter()
            .find(|m| m.0 == bot)
            .map(|m| m.1)
    }

    pub(super) fn desktop(&self, bot: BotId) -> bool {
        self.placement(bot) == Some(koru_ai_ui::bot_move::Badge::Desktop)
    }

    pub(super) fn control_button(&self, bot: BotId) -> El {
        let button = koru_draw::el::boxed("Take control")
            .id(control_key(bot))
            .w(metrics::NAV_ROW_MIN)
            .h(metrics::NAV_ROW_MIN)
            .items_center()
            .focusable()
            .action(Action::Click)
            .action(Action::Focus)
            .semantics(Role::Button)
            .name_text("Take control".to_owned())
            .radius(Radius::S);
        // Keep one lane and keyboard stop. The dot and monitor share its
        // center, even as the pointer crosses from the row onto the button.
        if self.hover != Some(bot)
            && self.hover_archived != Some(control_key(bot))
            && self.focus != Some(control_key(bot))
        {
            return if self.has_unread(bot) {
                button.child(self.unread_mark())
            } else {
                button
            };
        }
        button
            .hit()
            .states(&BOT_ROW_STATES)
            .child(koru_draw::el::spacer())
            .child(
                icon(icons::DESKTOP, IconSize::S)
                    .decorative()
                    .named("Bot desktop icon")
                    .ink(Ink::Secondary),
            )
            .child(koru_draw::el::spacer())
    }

    #[cfg(any(test, all(windows, feature = "cloud-bot-preview")))]
    pub(crate) fn take_control(&mut self) -> Option<BotId> {
        self.navigation
            .control
            .take()
            .filter(|&bot| self.has(bot) && self.desktop(bot))
    }
    pub(crate) fn set_current_conversation(&mut self, current: Option<(BotId, ChatId)>) -> bool {
        let chat = current.map(|(_, chat)| chat);
        let bot = current.map(|(bot, _)| bot);
        let changed = self.navigation.current != chat || self.selected != bot;
        self.navigation.current = chat;
        self.selected = bot;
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

    /// **A right-click on a Bot's row raises its ⋯ menu** where the pointer
    /// is (2026-11-24: "right click on bot row should show the same context
    /// menu"). `true` when it landed on a Bot, archived ones included.
    pub(crate) fn context_menu(&mut self, area: Rect, top: f32, x: f32, y: f32) -> bool {
        let Some(key) = self.with_input_frame(area, top, |_, frame| frame.hit_at(x, y)) else {
            return false;
        };
        let bot = self
            .bots
            .iter()
            .map(|bot| bot.id)
            .chain(self.archived.iter().map(|bot| bot.id))
            .find(|bot| {
                key == row_key(*bot)
                    || key == more_key(*bot)
                    || key == control_key(*bot)
                    || key == archived_key(*bot)
            });
        let Some(bot) = bot else {
            return false;
        };
        self.cancel_drag();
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
            .map(|drag| drag.bot)
    }

    /// **The row's ⋯, for the keyboard only** (2026-11-24: "We can remove
    /// the ... menu from the bots since we have right menu"). The pointer
    /// raises the menu with a right-click, so the lane neither shows the ⋯
    /// on hover nor takes a press; Tab still stops on it, and it shows
    /// while it holds the focus, so the menu is reachable without a mouse.
    /// The *Runs on this computer* mark is off for now (2026-11-24).
    pub(super) fn more_button(&self, bot: BotId) -> El {
        let shown = self.focus == Some(more_key(bot));
        let button = koru_draw::el::boxed("Bot actions")
            .id(more_key(bot))
            .w(metrics::TRAILING_LANE_W)
            .h(metrics::NAV_ROW_MIN)
            .focusable()
            .action(Action::Click)
            .action(Action::Focus)
            .semantics(Role::Button)
            .name(Words::A11yMoreActions)
            .radius(Radius::S);
        if shown {
            button
                .hit()
                .states(&BOT_ROW_STATES)
                .child(icon(icons::DOTS_THREE, IconSize::S).decorative())
        } else {
            button
        }
    }

    pub(super) fn unread_mark(&self) -> El {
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
            self.navigation.drag = Some(Drag {
                bot,
                start: (x, y),
                original: self.bots.iter().map(|row| row.id).collect(),
                armed: false,
            });
        } else {
            self.ask_open(bot);
        }
    }

    pub(super) fn move_drag(&mut self, area: Rect, top: f32, x: f32, y: f32) -> bool {
        let Some(drag) = self.navigation.drag.as_mut() else {
            return false;
        };
        if !drag.armed && (x - drag.start.0).hypot(y - drag.start.1) < 5.0 {
            return false;
        }
        drag.armed = true;
        // **The list is in order of activity** (Steven, 2026-11-25: "Sort
        // bots by latest activity to the top"), so a drag no longer moves a
        // row in it: the Bot is on its way to a pane, and the list stands.
        let original = drag.original.clone();
        let _ = (area, top);
        self.bots.sort_by_key(|row| {
            original
                .iter()
                .position(|id| *id == row.id)
                .unwrap_or(usize::MAX)
        });
        true
    }

    pub(crate) fn mouse_up(&mut self) -> bool {
        let Some(drag) = self.navigation.drag.take() else {
            return false;
        };
        if !drag.armed {
            self.ask_open(drag.bot);
        }
        true
    }

    pub(crate) fn cancel_drag(&mut self) -> bool {
        let Some(drag) = self.navigation.drag.take() else {
            return false;
        };
        self.bots.sort_by_key(|row| {
            drag.original
                .iter()
                .position(|id| *id == row.id)
                .unwrap_or(usize::MAX)
        });
        true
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
        self.navigation.unread.clear();
        self.navigation.cloud_queues.clear();
        self.navigation.current = None;
    }

    pub(super) fn carried_key(&self) -> Option<Key> {
        self.navigation
            .drag
            .as_ref()
            .filter(|drag| drag.armed)
            .map(|drag| row_key(drag.bot))
    }

    pub(crate) fn has_unread(&self, bot: BotId) -> bool {
        self.row(bot).is_some_and(|row| {
            summary::needs_attention(
                row,
                self.navigation.unread.contains(&bot),
                self.navigation.cloud_queues.get(&bot).copied(),
            )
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
        true
    }
}
