// SPDX-License-Identifier: MPL-2.0

//! One reply-action list owns availability, placement, glyphs and tooltips.
use super::*;
use koru_draw::theme::{Profile, Space};
use koru_i18n::{Key as Words, t};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ReplyAction {
    Copy,
    /// Reply to this message: a bar above the input (2026-11-30).
    Reply,
    /// Forward it to a Bot or a chat (2026-11-30).
    Forward,
    Branch,
    Store,
    Link,
    Retry,
    Details,
}

impl ReplyAction {
    fn glyph(self) -> char {
        match self {
            Self::Copy => icons::COPY,
            Self::Reply => icons::REPLY,
            Self::Forward => icons::FORWARD,
            Self::Branch => icons::GIT_BRANCH,
            Self::Store => icons::FLOPPY_DISK,
            Self::Link => icons::LINK,
            Self::Retry => icons::REDO,
            Self::Details => icons::ANCHOR,
        }
    }

    pub(crate) fn words(self) -> Words {
        match self {
            Self::Copy => Words::AiReplyCopy,
            Self::Reply => Words::AiReplyReply,
            Self::Forward => Words::AiReplyForward,
            Self::Branch => Words::AiReplyBranch,
            Self::Store => Words::AiReplySave,
            Self::Link => Words::AiReplyLink,
            Self::Retry => Words::AiReplyRetry,
            Self::Details => Words::AiReplyDetails,
        }
    }
}

impl ChatSurface {
    pub(crate) fn reply_actions(
        &self,
        message: &MessageLayout,
    ) -> impl Iterator<Item = ReplyAction> {
        use ReplyAction::*;
        let assistant = message.role == ChatRole::Assistant && message.id.is_some();
        let normal = assistant && !self.observing_bot_thread() && !message.folded_empty_answer();
        let complete = normal && message.state == MessageState::Complete;
        let branch = !self.bot_chat_flow();
        // Engine block IDs are layout keys, not durable Link targets. A Bot
        // reply is saved from the engine's own copy, by its message.
        let durable_blocks = self.managed.is_none();
        let savable = durable_blocks
            || message
                .id
                .is_some_and(|id| self.bot_reply_sequence(id).is_some());
        let retry = normal
            && matches!(
                message.state,
                MessageState::Failed | MessageState::Interrupted
            )
            && message.id.is_some_and(|id| self.offers_retry(id));
        let details = assistant
            && self.bot_chat_flow()
            && message
                .id
                .is_some_and(|id| self.bot_work_replies.contains(&id));
        // **The person's own message**: Copy, Reply and Forward, beside it
        // (2026-11-30: "We need a forward message and reply message").
        let own = message.role == ChatRole::User
            && message.id.is_some()
            && !self.observing_bot_thread()
            && !message.markdown.trim().is_empty();
        [Copy, Reply, Forward, Branch, Store, Link, Retry, Details]
            .into_iter()
            .filter(move |action| match action {
                // The person's own words copy too (2026-12-01: "Allow me to
                // copy my messages").
                Copy => complete || own,
                Reply | Forward => complete || own,
                Branch => complete && branch,
                Store => complete && savable,
                Link => complete && durable_blocks,
                Retry => retry,
                Details => details,
            })
    }

    pub(crate) fn side_actions_fit(&self, message: &MessageLayout, width: f32) -> bool {
        if !message.bot_prose
            || message.role != ChatRole::Assistant
            || !message.state.is_terminal()
            || message.folded_empty_answer()
        {
            return false;
        }
        let Some(id) = message.id else { return false };
        // Allow Copy, Reply, Forward and Save even if Save is unavailable.
        // Measuring every card must not scan the managed message history.
        let slots = 4
            + usize::from(self.managed.is_none())
            + usize::from(self.bot_work_replies.contains(&id));
        let gap = Space::S0_5.px(Profile::Desktop);
        let required = Space::S1_5.px(Profile::Desktop) + slots as f32 * (ACTION_H + gap) - gap;
        let area = Rect::new(0., 0., width, 0.);
        message_card(area, 0., 0., message).w + required <= width
    }

    pub(crate) fn reply_action_rect(
        &self,
        message: &MessageLayout,
        card: Rect,
        index: usize,
    ) -> Rect {
        let rect = action_rect(card, index);
        // The person's own card sits on the right, so its actions sit to its
        // left. External agents and Bot replies have space to their right.
        if message.role == ChatRole::User || message.side_actions {
            let gap = Space::S0_5.px(Profile::Desktop);
            let x = if message.side_actions || message.is_external_sender() {
                card.x + card.w + Space::S1_5.px(Profile::Desktop) + index as f32 * (ACTION_H + gap)
            } else {
                let count = self.reply_actions(message).count();
                card.x
                    - Space::S1_5.px(Profile::Desktop)
                    - (count - index) as f32 * (ACTION_H + gap)
                    + gap
            };
            return Rect::new(x, card.y + card.h - ACTION_H, ACTION_H, ACTION_H);
        }
        if self.bot_chat_flow() {
            let icon_inset = (ACTION_H - theme::CAPTION_ICON) * 0.5;
            Rect::new(
                card.x + message.padding_x() - icon_inset
                    + index as f32 * (ACTION_H + Space::S0_5.px(Profile::Desktop)),
                if message.folded_empty_answer() {
                    card.y
                } else {
                    rect.y
                },
                rect.w,
                rect.h,
            )
        } else {
            rect
        }
    }

    fn reply_actions_visible(&self, index: usize, message: &MessageLayout) -> bool {
        self.response_message_hover == Some(index)
            // The Save prompt hangs from its icon: the row stays while open.
            || (message.id.is_some() && self.destination_open == message.id)
            || message
                .id
                .is_some_and(|id| self.work_focus() == Some(work_view::WorkHit::Header(id)))
    }

    pub(crate) fn draw_reply_actions(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        index: usize,
        card: Rect,
    ) {
        let message = &self.message_layouts[index];
        if !self.reply_actions_visible(index, message) {
            return;
        }
        let actions: Vec<_> = self
            .reply_actions(message)
            .enumerate()
            .map(|(slot, action)| {
                (
                    action,
                    self.reply_action_rect(message, card, slot),
                    action == ReplyAction::Link && message.blocks.is_empty(),
                )
            })
            .collect();
        let Some((_, first, _)) = actions.first() else {
            return;
        };
        let last = actions.last().unwrap().1;
        let focused = message
            .id
            .is_some_and(|id| self.work_focus() == Some(work_view::WorkHit::Header(id)));
        let _row = koru_draw::inspect::scope(
            "Reply actions",
            "row",
            root,
            scene::rect(first.x, first.y, last.x + last.w - first.x, first.h),
            |record| {
                record.property("gap", "2", "Space::S0_5");
            },
        );
        for (action, rect, disabled) in actions {
            let _button = koru_draw::inspect::scope(
                "Reply action",
                "button",
                root,
                scene::rect(rect.x, rect.y, rect.w, rect.h),
                |record| {
                    record.property("accessible name", t(self.lang, action.words()), "koru_i18n");
                },
            );
            IconButton::new(action.glyph(), rect)
                .with_state(IconButtonState {
                    hovered: rect.contains(self.pointer.0, self.pointer.1),
                    active: false,
                    disabled,
                })
                .draw(canvas, root, &mut self.engine);
            if focused && action == ReplyAction::Details && koru_draw::focus::shown() {
                scene::stroke(
                    canvas,
                    root,
                    theme::p().focus_ring,
                    theme::BORDER_W,
                    &scene::rrect(
                        rect.x,
                        rect.y,
                        rect.w,
                        rect.h,
                        theme::tokens::Radius::M.px(Profile::Desktop, rect.w, rect.h),
                    ),
                );
            }
        }
    }

    fn reply_action_hit(&self, x: f32, y: f32) -> Option<(usize, ReplyAction, Rect)> {
        let area = self.conversation_hit_rect;
        if !area.contains(x, y) || self.review_covers(x, y) {
            return None;
        }
        for (index, message) in self.message_layouts.iter().enumerate() {
            if !self.reply_actions_visible(index, message) {
                continue;
            }
            let card = message_card(
                area,
                area.y - self.conversation_scroll + message.top,
                self.shown_message_height(message),
                message,
            );
            for (slot, action) in self.reply_actions(message).enumerate() {
                let rect = self.reply_action_rect(message, card, slot);
                if rect.contains(x, y) {
                    return Some((index, action, rect));
                }
            }
        }
        None
    }

    /// Where the Save icon that opened the name prompt is now — on the
    /// Routine card, or on its reply in the transcript while that is in view.
    pub(crate) fn save_anchor(&self) -> Option<Rect> {
        let message = self.destination_open?;
        if let Some(rect) = self.review_save_anchor(message) {
            return Some(rect);
        }
        let area = self.conversation_hit_rect;
        let layout = self
            .message_layouts
            .iter()
            .find(|m| m.id == Some(message))?;
        let card = message_card(
            area,
            area.y - self.conversation_scroll + layout.top,
            self.shown_message_height(layout),
            layout,
        );
        let slot = self
            .reply_actions(layout)
            .position(|action| action == ReplyAction::Store)?;
        let rect = self.reply_action_rect(layout, card, slot);
        (rect.y >= area.y && rect.y + rect.h <= area.y + area.h).then_some(rect)
    }

    pub(crate) fn response_action_at(&self, x: f32, y: f32) -> Option<ResponseAction> {
        let (index, action, _) = self.reply_action_hit(x, y)?;
        let message = &self.message_layouts[index];
        let id = message.id?;
        // Quoting or forwarding an assistant's prose must not turn a
        // displayed name into an addressed recipient in the next message.
        let text = || {
            if message.role == ChatRole::Assistant && message.markdown.contains("[[koru://bot/") {
                koru_ai_core::render_prompt_text(&message.markdown)
            } else {
                message.markdown.clone()
            }
        };
        Some(match action {
            ReplyAction::Copy => ResponseAction::Copy(text()),
            ReplyAction::Reply => ResponseAction::Reply(text()),
            ReplyAction::Forward => ResponseAction::Forward(text()),
            ReplyAction::Branch => ResponseAction::Branch(id),
            ReplyAction::Store => ResponseAction::Store(id),
            ReplyAction::Link => ResponseAction::Link(message.blocks.first()?.id),
            ReplyAction::Retry => ResponseAction::Retry(id),
            ReplyAction::Details => ResponseAction::Details(id),
        })
    }

    pub(crate) fn response_action_hover_at(&self, x: f32, y: f32) -> Option<(usize, ReplyAction)> {
        self.reply_action_hit(x, y)
            .map(|(index, action, _)| (index, action))
    }

    pub(crate) fn reply_tooltip_at(&self, x: f32, y: f32) -> Option<TooltipContent> {
        use std::hash::{Hash, Hasher};
        let (index, action, rect) = self.reply_action_hit(x, y)?;
        let mut key = std::collections::hash_map::DefaultHasher::new();
        self.message_layouts[index].id.hash(&mut key);
        action.hash(&mut key);
        Some(TooltipContent::new(
            key.finish(),
            rect,
            t(self.lang, action.words()),
        ))
    }
}

#[cfg(test)]
mod tests;
