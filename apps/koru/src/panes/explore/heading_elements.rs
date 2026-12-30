// SPDX-License-Identifier: MPL-2.0

//! The navigator heading's title and action share their element allocation.

use super::*;
use koru_draw::el::{
    Action, El, ElState, Frame, FrameCx, Interaction, Key, Leaf, Role, boxed, icon, leaf, row,
    spacer, text,
};
use koru_draw::theme::{IconSize, Ink, Radius, Space, metrics, roles};

pub(super) const TITLE: Key = Key::surface("explore", "heading");
pub(super) const CODE_FILTER: Key = Key::surface("explore", "code-filter");
pub(super) const CODE_NEW: Key = Key::surface("explore", "code-new");
pub(super) const ACTIONS: Key = Key::surface("explore", "actions");
/// The Library's `+`: what can be added here — a document, a folder, an
/// import, an external folder (Library P1, the user's 2026-12-02 note).
pub(super) const NEW: Key = Key::surface("explore", "new");
pub(super) const BOTS_MORE: Key = Key::surface("explore", "bots-more");

struct CodeFilterGlyph {
    active: bool,
}

impl Leaf for CodeFilterGlyph {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (16.0, 16.0)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        _: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _: ElState,
    ) {
        let (x, y) = at.centre();
        let color = if self.active {
            cx.palette().accent
        } else {
            cx.palette().text_dim
        };
        for (dy, width) in [(-3.0, 13.0), (0.0, 9.0), (3.0, 5.0)] {
            koru_draw::scene::fill(
                scene,
                root,
                color,
                &koru_draw::scene::rrect(x - width * 0.5, y + dy - 0.6, width, 1.2, 0.6),
            );
        }
    }
}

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
        let label = self.heading_label();
        let code_mode = self.mode == NavigatorMode::Code;
        let mut heading = row("Navigator heading")
            .pad_start(theme::Tagged::new(
                "NAV_TITLE_PAD",
                Space::Px(leading_x(0.0)),
            ))
            .gap(if code_mode { Space::S0_5 } else { Space::S2 });
        if code_mode {
            heading = heading.items_center();
        }
        heading = heading.child(pane_title(TITLE, &label));
        let room = width >= metrics::RAIL_SQUARE.value + Space::S3.px(theme::Profile::Desktop);
        if room && matches!(self.mode, NavigatorMode::Library | NavigatorMode::Chats) {
            let (btn_name, glyph, key) = if self.mode == NavigatorMode::Chats {
                ("New chat", icons::NOTE_PENCIL, koru_i18n::Key::ChatsNew)
            } else {
                ("Navigator new", icons::PLUS, koru_i18n::Key::LibraryAdd)
            };
            heading = heading.child(
                boxed(btn_name)
                    .id(NEW)
                    .w(metrics::RAIL_SQUARE)
                    .h(metrics::RAIL_SQUARE)
                    .items_center()
                    .hit()
                    .focusable()
                    .semantics(Role::Button)
                    .name(key)
                    .action(Action::Click)
                    .radius(Radius::M)
                    .states(&crate::panes::sidebar::rail_elements::RAIL_SQUARE_STATES)
                    .child(spacer())
                    .child(icon(glyph, IconSize::Caption).decorative())
                    .child(spacer()),
            );
        }
        // In Code mode, `[filter] [+] […]` mirrors Bots/Chats' heading controls:
        // `30×30` buttons, `Space::S0_5` gap, `IconSize::M` glyphs, and hover
        // tooltips. Filter toggles hiding inactive worktrees, `+` opens a
        // project folder, and `…` opens the Bots-style context menu.
        let code_action = crate::bots::roster::inbox::HEADER_ACTION_SIZE;
        if code_mode && width >= code_action.value * 3.0 + Space::S3.px(theme::Profile::Desktop) {
            let filter_label = koru_i18n::code::t(
                crate::format::lang(),
                if self.code_hide_inactive {
                    koru_i18n::code::Key::ShowAllWorktrees
                } else {
                    koru_i18n::code::Key::HideInactiveWorktrees
                },
            );
            heading = heading.child(
                boxed("Filter inactive worktrees")
                    .id(CODE_FILTER)
                    .w(code_action)
                    .h(code_action)
                    .items_center()
                    .hit()
                    .focusable()
                    .selected(self.code_hide_inactive)
                    .semantics(Role::Button)
                    .name_text(filter_label)
                    .action(Action::Click)
                    .radius(Radius::M)
                    .states(&crate::bots::roster::BOT_ROW_STATES)
                    .child(spacer())
                    .child(
                        leaf(
                            "Hide inactive worktrees",
                            CodeFilterGlyph {
                                active: self.code_hide_inactive,
                            },
                        )
                        .decorative(),
                    )
                    .child(spacer()),
            );
        }
        if code_mode && width >= code_action.value * 2.0 + Space::S3.px(theme::Profile::Desktop) {
            heading = heading.child(
                boxed("Open project")
                    .id(CODE_NEW)
                    .w(code_action)
                    .h(code_action)
                    .items_center()
                    .hit()
                    .focusable()
                    .semantics(Role::Button)
                    .name_text(koru_i18n::code::t(
                        crate::format::lang(),
                        koru_i18n::code::Key::OpenProjectTab,
                    ))
                    .action(Action::Click)
                    .radius(Radius::M)
                    .states(&crate::bots::roster::BOT_ROW_STATES)
                    .child(spacer())
                    .child(
                        icon(icons::PLUS, IconSize::M)
                            .decorative()
                            .ink(Ink::Secondary),
                    )
                    .child(spacer()),
            );
        }
        // The Bots heading's button is *New bot* (Bots P1.8 S8; QUESTIONS
        // O155: it opens the New bot dialog), while there is a workspace to
        // create one in.
        let creates_bot = self.mode == NavigatorMode::Bots && self.current.is_some();
        let action_size = if code_mode {
            code_action
        } else {
            metrics::RAIL_SQUARE
        };
        if width >= action_size.value + Space::S3.px(theme::Profile::Desktop)
            && (!actions::available(self.mode).is_empty() || creates_bot)
        {
            let (glyph, name) = if creates_bot {
                (icons::PLUS, koru_i18n::Key::BotsNewBot)
            } else {
                (icons::DOTS_THREE, koru_i18n::Key::A11yMoreActions)
            };
            let action_icon = if code_mode {
                icon(glyph, IconSize::M).decorative().ink(Ink::Secondary)
            } else {
                icon(glyph, IconSize::Caption).decorative()
            };
            heading = heading.child(
                boxed("Navigator actions")
                    .id(ACTIONS)
                    .w(action_size)
                    .h(action_size)
                    .items_center()
                    .hit()
                    .focusable()
                    .semantics(Role::Button)
                    .name(name)
                    .action(Action::Click)
                    .radius(Radius::M)
                    .states(if code_mode {
                        &crate::bots::roster::BOT_ROW_STATES
                    } else {
                        &crate::panes::sidebar::rail_elements::RAIL_SQUARE_STATES
                    })
                    .child(spacer())
                    .child(action_icon)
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

    /// Tooltip target for the navigator heading's icon buttons, matching
    /// Bots' header tooltips (`Filters`, `New chat`, `More actions`).
    pub(crate) fn heading_tooltip(
        &self,
        area: Rect,
        x: f32,
        y: f32,
    ) -> Option<(u64, Rect, String)> {
        if area.w <= 0.0
            || self.popover_open()
            || self.showing_bots_rail(area)
            || self.roster_owns_heading()
            || !self.heading_band(area).contains(x, y)
        {
            return None;
        }
        self.with_heading_frame(area, |frame| {
            let key = frame.hit_at(x, y)?;
            let id = match key {
                CODE_FILTER => (1u64 << 61) + if self.code_hide_inactive { 14 } else { 10 },
                CODE_NEW => (1u64 << 61) + 11,
                ACTIONS => (1u64 << 61) + 12,
                BOTS_MORE => (1u64 << 61) + 13,
                NEW => (1u64 << 61) + 15,
                _ => return None,
            };
            let node = frame.node(key)?;
            let label = match node.label.as_ref()? {
                koru_draw::el::Name::Text(text) => text.clone(),
                koru_draw::el::Name::Key(key) => {
                    koru_i18n::t(crate::format::lang(), *key).to_owned()
                }
            };
            Some((id, node.rect, label))
        })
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
            hot: if self.new_hover {
                Some(NEW)
            } else if self.bots_more_hover {
                Some(BOTS_MORE)
            } else if self.code_filter_hover {
                Some(CODE_FILTER)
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
