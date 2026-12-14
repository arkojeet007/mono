// SPDX-License-Identifier: MPL-2.0
//! An attention card belongs to its chat. Unlike the work reader, it leaves
//! the rest of the window reachable. The two hosts use the same painted keys.
use super::bot_work::{control, occurrence};
use super::*;
use koru_ai_ui::{BotWorkSemantics, ChatSurface};
use koru_draw::el::Key as ElKey;

#[cfg(test)]
mod tests;

const MAIN: &str = "bot-attention";
const PANE: &str = "assignment-attention";

fn card_node(
    cx: &Shell,
    surface: &'static str,
    card: BotWorkSemantics,
    offset: (f32, f32),
) -> SemanticNode {
    let moved = |r: Rect| Rect::new(r.x + offset.0, r.y + offset.1, r.w, r.h);
    let mut children = Vec::with_capacity(card.controls.len() + 1);
    if !card.details.is_empty() {
        children.push(
            SemanticNode::new(
                cx.surface(surface, ControlPart::new("details")),
                Role::Label,
            )
            .with_label(card.details),
        );
    }
    children.extend(card.controls.into_iter().map(|mut item| {
        item.bounds = moved(item.bounds);
        control(cx, item)
    }));
    SemanticNode::new(cx.surface(surface, ControlPart::ROOT), Role::Group)
        .with_label(card.name)
        .with_bounds(moved(card.bounds))
        .with_children(children)
}

/// The composer's sentinel is intentionally outside the button list. Its
/// enclosing chat owns focus in that case, so never return a missing node.
pub(super) fn focus(cx: &Shell, card: &BotWorkSemantics) -> Option<Occurrence> {
    card.controls
        .iter()
        .find(|item| item.key == card.focus)
        .map(|item| occurrence(cx, item.key))
}

#[derive(Debug, PartialEq, Eq)]
enum Request {
    Focus(ElKey),
    Activate(ElKey),
}

/// Resolve against the current selection, even when the platform queued a
/// request before the preceding question was answered in another surface.
fn request(
    cx: &Shell,
    card: &BotWorkSemantics,
    target: Occurrence,
    action: Action,
) -> Option<Request> {
    let key = card
        .controls
        .iter()
        .find(|item| occurrence(cx, item.key) == target)?
        .key;
    match action {
        Action::Focus => Some(Request::Focus(key)),
        Action::Click => Some(Request::Activate(key)),
        _ => None,
    }
}

fn dispatch(surface: &mut ChatSurface, request: Request) -> bool {
    match request {
        Request::Focus(key) => surface.attention_card_focus(key),
        Request::Activate(key) => surface.attention_card_activate(key),
    }
}

impl MainView {
    /// The same visibility gate for both kinds of chat content. A hidden
    /// card must not fall through to the transcript anchors behind it.
    pub(super) fn visible_chat_surface(&self) -> Option<&ChatSurface> {
        let surface = self.bot_work_surface()?;
        if self.profile_wait_visible()
            || self.bots_empty_visible()
            || (self.bot_context.floating
                && self.bot_context_current()
                && self.bot_context_unobstructed())
        {
            return None;
        }
        if let TabView::Bot(view) = &self.tabs().active_tab().view
            && !(view.shows_conversation() && view.conversation_visible())
        {
            return None;
        }
        Some(surface)
    }

    pub(super) fn main_attention_card_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        let card = self.visible_chat_surface()?.attention_card_semantics()?;
        let area = self.focused_view_rect();
        Some(card_node(cx, MAIN, card, (area.x, area.y)))
    }

    pub(super) fn main_attention_card_action(
        &mut self,
        cx: &Shell,
        card: &BotWorkSemantics,
        target: Occurrence,
        action: Action,
    ) -> bool {
        let Some(request) = request(cx, card, target, action) else {
            return false;
        };
        if !self
            .bot_work_surface_mut()
            .is_some_and(|surface| dispatch(surface, request))
        {
            return false;
        }
        self.release_tab_keyboard();
        self.chrome_focus = None;
        self.reminder_shell.blur_bell();
        self.reminder_creation.blur_pill();
        self.blur_bot_context();
        self.explore.clear_focus();
        self.ai_focused = false;
        true
    }

    // The assignment host decides when its slot is mounted and its composer
    // owns the keyboard. Its viewport is already in window coordinates.
    pub(crate) fn assignment_pane_card_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        let card = self.ai_chat.attention_card_semantics()?;
        Some(card_node(cx, PANE, card, (0.0, 0.0)))
    }

    pub(crate) fn assignment_pane_card_focus(&self, cx: &Shell) -> Option<Occurrence> {
        focus(cx, &self.ai_chat.attention_card_semantics()?)
    }

    pub(crate) fn assignment_pane_card_action(
        &mut self,
        target: Occurrence,
        action: Action,
    ) -> bool {
        if self.blockers().is_blocking()
            || (self.bot_context.floating
                && self.bot_context_current()
                && self.bot_context_unobstructed())
        {
            return false;
        }
        let Some(card) = self.ai_chat.attention_card_semantics() else {
            return false;
        };
        let Some(request) = request(&self.shell(target.view), &card, target, action) else {
            return false;
        };
        dispatch(&mut self.ai_chat, request)
    }
}
