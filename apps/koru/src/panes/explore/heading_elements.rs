// SPDX-License-Identifier: MPL-2.0

//! The navigator heading's title and action share their element allocation.

use super::*;
use koru_draw::el::{
    Action, El, Frame, FrameCx, Interaction, Key, Role, boxed, icon, row, spacer, text,
};
use koru_draw::theme::{IconSize, Ink, Radius, Space, metrics, roles};

pub(super) const TITLE: Key = Key::surface("explore", "heading");
pub(super) const CODE_NEW: Key = Key::surface("explore", "code-new");
pub(super) const ACTIONS: Key = Key::surface("explore", "actions");
pub(super) const BOTS_MORE: Key = Key::surface("explore", "bots-more");

pub(crate) fn pane_title(key: Key, title: &str) -> El {
    text(title)
        .id(key)
        .role(roles::PANE_TITLE)
        .ink(Ink::Secondary)
        .fill()
        .truncate()
        .semantics(Role::Heading)
        .name_text(title)
}

impl ExploreView {
    pub(super) fn roster_owns_heading(&self) -> bool {
        self.mode == NavigatorMode::Bots
            && self.current.is_some()
            && (self.bots.has_chat_header() || self.bots.lane_expanded())
    }

    pub(crate) fn chat_header_anchor(&self, area: Rect, key: Key) -> (f32, f32) {
        self.bots
            .with_input_frame(self.above_footer(area), self.rows_top(area), |_, frame| {
                frame
                    .node(key)
                    .map_or((area.x, area.y), |n| (n.rect.x, n.rect.y + n.rect.h))
            })
    }

    pub(crate) fn bots_menu_anchor(
        &self,
        area: Rect,
        bot: Option<koru_ai_core::bots::BotId>,
    ) -> (f32, f32) {
        if bot.is_none() && self.roster_owns_heading() {
            return self.chat_header_anchor(area, crate::bots::roster::inbox::OPTIONS);
        }
        let rect = bot
            .and_then(|bot| {
                self.bots.with_input_frame(
                    self.above_footer(area),
                    self.rows_top(area),
                    |_, frame| {
                        frame
                            .node(
                                self.bots
                                    .thread_options(bot)
                                    .unwrap_or_else(|| crate::bots::roster::more_key(bot)),
                            )
                            .map(|node| node.rect)
                    },
                )
            })
            .unwrap_or_else(|| self.heading_part_rect(area, BOTS_MORE));
        // The menu hangs right from the button's left edge, out over the
        // view rather than back over the list (2026-11-24: "start the menu
        // on the right, not left").
        (rect.x, rect.y + rect.h)
    }

    fn heading_tree(&self, width: f32) -> El {
        if self.roster_owns_heading()
            || (self.mode == NavigatorMode::Bots && width < koru_draw::theme::SIDEBAR_MIN_W - 32.0)
        {
            return row("Navigator heading");
        }
        let mut heading = row("Navigator heading")
            .pad_start(theme::Tagged::new(
                "NAV_TITLE_PAD",
                Space::Px(leading_x(0.0)),
            ))
            .gap(Space::S2)
            .child(pane_title(TITLE, self.mode.label()));
        // In Code mode, `+` (New project) sits immediately left of `…`
        // (matching Bots' `[+] […]` layout), replacing the old "Projects +"
        // sub-header row in the tree.
        if self.mode == NavigatorMode::Code
            && width >= metrics::RAIL_SQUARE.value * 2.0 + Space::S3.px(theme::Profile::Desktop)
        {
            heading = heading.child(
                boxed("New project")
                    .id(CODE_NEW)
                    .w(metrics::RAIL_SQUARE)
                    .h(metrics::RAIL_SQUARE)
                    .items_center()
                    .hit()
                    .focusable()
                    .semantics(Role::Button)
                    .name_text(koru_i18n::code::t(
                        crate::format::lang(),
                        koru_i18n::code::Key::NewProject,
                    ))
                    .action(Action::Click)
                    .radius(Radius::M)
                    .states(&crate::panes::sidebar::rail_elements::RAIL_SQUARE_STATES)
                    .child(spacer())
                    .child(icon(icons::PLUS, IconSize::Caption).decorative())
                    .child(spacer()),
            );
        }
        // The Bots heading's button is *New bot* (Bots P1.8 S8; QUESTIONS
        // O155: it opens the New bot dialog), while there is a workspace to
        // create one in.
        let creates_bot = self.mode == NavigatorMode::Bots && self.current.is_some();
        if width >= metrics::RAIL_SQUARE.value + Space::S3.px(theme::Profile::Desktop)
            && (!actions::available(self.mode).is_empty()
                || self.mode == NavigatorMode::Chats
                || creates_bot)
        {
            let (glyph, name) = if self.mode == NavigatorMode::Chats {
                (icons::NOTE_PENCIL, koru_i18n::Key::ChatsNew)
            } else if creates_bot {
                (icons::PLUS, koru_i18n::Key::BotsNewBot)
            } else {
                (icons::DOTS_THREE, koru_i18n::Key::A11yMoreActions)
            };
            heading = heading.child(
                boxed("Navigator actions")
                    .id(ACTIONS)
                    .w(metrics::RAIL_SQUARE)
                    .h(metrics::RAIL_SQUARE)
                    .items_center()
                    .hit()
                    .focusable()
                    .semantics(Role::Button)
                    .name(name)
                    .action(Action::Click)
                    .radius(Radius::M)
                    .states(&crate::panes::sidebar::rail_elements::RAIL_SQUARE_STATES)
                    .child(spacer())
                    .child(icon(glyph, IconSize::Caption).decorative())
                    .child(spacer()),
            );
        }
        if self.mode == NavigatorMode::Bots {
            heading = heading.child(
                boxed("Bots roster actions")
                    .id(BOTS_MORE)
                    .w(metrics::RAIL_SQUARE)
                    .h(metrics::RAIL_SQUARE)
                    .items_center()
                    .hit()
                    .focusable()
                    .semantics(Role::Button)
                    .name(koru_i18n::Key::A11yMoreActions)
                    .action(Action::Click)
                    .radius(Radius::M)
                    .states(&crate::panes::sidebar::rail_elements::RAIL_SQUARE_STATES)
                    .child(spacer())
                    .child(icon(icons::DOTS_THREE, IconSize::Caption).decorative())
                    .child(spacer()),
            );
        }
        heading
    }

    pub(crate) fn with_heading_frame<R>(&self, area: Rect, read: impl FnOnce(&Frame) -> R) -> R {
        let band = self.heading_band(area);
        let tree = self.heading_tree(band.w);
        crate::input_engine::with(|engine| {
            let frame = tree.layout(
                engine,
                &mut self.heading_layout.borrow_mut(),
                band,
                FrameCx::root(),
            );
            read(&frame)
        })
    }

    pub(super) fn heading_part_rect(&self, area: Rect, key: Key) -> Rect {
        let zero = Rect::new(area.x + area.w, self.heading_band(area).y, 0.0, 0.0);
        if area.w <= 0.0 {
            return zero;
        }
        self.with_heading_frame(area, |frame| frame.node(key).map_or(zero, |node| node.rect))
    }

    pub(super) fn paint_heading_elements(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        area: Rect,
    ) {
        if area.w <= 0.0 || self.showing_bots_rail(area) {
            return;
        }
        let band = self.heading_band(area);
        let tree = self.heading_tree(band.w);
        let interaction = Interaction {
            hot: if self.bots_more_hover {
                Some(BOTS_MORE)
            } else if self.code_new_hover {
                Some(CODE_NEW)
            } else {
                self.actions_hover.then_some(ACTIONS)
            },
            ..Interaction::default()
        };
        let frame = tree.layout(
            engine,
            &mut self.heading_layout.borrow_mut(),
            band,
            FrameCx::root().with_interaction(interaction),
        );
        frame.paint(&tree, scene, root, engine);
    }
}
