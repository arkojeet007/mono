// SPDX-License-Identifier: MPL-2.0

//! **In-chat composer-docked allowance banner (1a / 2b / 2c)**:
//! shown directly above the composer when the active Bot's agent account is at
//! 0% allowance. Reuses the compact account-tile strip `[ [D] S N + ]`, stages
//! account switch + optional deduplicated missed-routine rerun (no handoff-note
//! toggle, because an exhausted account cannot write a note), and notes that
//! switching restarts this Bot's main chat session.

use koru_draw::el::{
    Action, El, ElState, Frame, FrameCx, Key as ElKey, Leaf, Look, Ring, Role, StateRecipe,
    TextCache, boxed, col, icon, leaf, row, spacer, text,
};
use koru_draw::geometry::Rect;
use koru_draw::icons;
use koru_draw::scene;
use koru_draw::text::TextEngine;
use koru_draw::theme::{
    self, Accent, FontWeight, IconSize, Ink, Line, Metric, Profile, Radius, Space, Surface, roles,
};
use koru_i18n::{Key as Words, t};
use vello::Scene;
use vello::kurbo::Affine;
use vello::peniko::Color;

use super::ChatSurface;

const SURFACE: &str = "chat-allowance";
const ADD_KEY: ElKey = ElKey::surface(SURFACE, "add");
const RERUN_KEY: ElKey = ElKey::surface(SURFACE, "rerun");
const CONFIRM_KEY: ElKey = ElKey::surface(SURFACE, "confirm");
const TILE_PART: &str = "chat-allowance-tile";

const TILE_SIDE: Metric = Metric::new("CHAT_ALLOWANCE_TILE", 20.0);
const TILE_RING_SIDE: Metric = Metric::new("CHAT_ALLOWANCE_TILE_RING", 24.0);

fn tile_key(index: usize) -> ElKey {
    ElKey::model((index as u128) + 1, TILE_PART)
}

/// Host-supplied allowance exhaustion summary for the current Bot conversation.
#[derive(Clone, Debug, PartialEq)]
pub struct AllowanceBannerView {
    pub kind: String,
    pub provider_name: String,
    pub account_id: Option<String>,
    pub account_letter: String,
    pub account_label: String,
    pub resets_at_ms: Option<i64>,
    pub resets_short: Option<String>,
    pub missed_routines: usize,
    pub choices: Vec<crate::agent_catalog::config::picker::AccountChoice>,
    pub has_ready_alternative: bool,
}

/// Action emitted by the in-chat allowance banner for the host window to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AllowanceBannerAction {
    AddAccount(String),
    Switch {
        kind: String,
        from_label: String,
        target_account: Option<String>,
        target_label: String,
        rerun_missed: bool,
    },
}

pub(super) struct AllowanceBannerState {
    pub(super) view: Option<AllowanceBannerView>,
    staged_target: Option<Option<String>>,
    rerun_missed: bool,
    pending_action: Option<AllowanceBannerAction>,
    last_frame: Option<Frame>,
    last_rect: Option<Rect>,
    cache: TextCache,
}

impl Default for AllowanceBannerState {
    fn default() -> Self {
        Self {
            view: None,
            staged_target: None,
            rerun_missed: true,
            pending_action: None,
            last_frame: None,
            last_rect: None,
            cache: TextCache::default(),
        }
    }
}

static ROW_STATES: StateRecipe = StateRecipe {
    name: "chat allowance option",
    base: Look::NONE,
    selected: Look::NONE,
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

static PRIMARY_STATES: StateRecipe = StateRecipe {
    name: "chat allowance primary",
    base: Look::bg(Surface::Selected),
    selected: Look::bg(Surface::Selected),
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::bg(Surface::Selected),
    selected_pressed: Look::bg(Surface::Selected),
    disabled: Look::NONE,
    focus: Some(Ring::Accent(Accent::Base)),
};

static ICON_STATES: StateRecipe = StateRecipe {
    name: "chat allowance icon",
    base: Look::NONE,
    selected: Look::NONE,
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

struct BannerTileLeaf {
    letter: String,
    color: Option<Color>,
    staged: bool,
    exhausted: bool,
    dim: bool,
}

impl Leaf for BannerTileLeaf {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        let side = if self.staged || self.exhausted {
            TILE_RING_SIDE.value
        } else {
            TILE_SIDE.value
        };
        (side, side)
    }

    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        state: ElState,
    ) {
        let p = theme::p();
        let alpha = if self.dim { 0.45 } else { 1.0 };
        let ringed = self.staged || self.exhausted;
        let inner = if ringed {
            let ring = scene::rrect(at.x, at.y, at.w, at.h, 8.0);
            scene::fill(canvas, root, cx.surface(Surface::Raised), &ring);
            let ring_color = if self.staged { p.accent } else { p.notice_fg };
            scene::stroke(
                canvas,
                root,
                ring_color,
                1.5,
                &scene::rrect(at.x + 0.75, at.y + 0.75, at.w - 1.5, at.h - 1.5, 7.25),
            );
            Rect::new(
                at.x + 2.0,
                at.y + 2.0,
                (at.w - 4.0).max(0.0),
                (at.h - 4.0).max(0.0),
            )
        } else {
            if state.hovered && !self.dim {
                scene::stroke(
                    canvas,
                    root,
                    p.text_dim.multiply_alpha(0.6),
                    1.0,
                    &scene::rrect(at.x - 1.0, at.y - 1.0, at.w + 2.0, at.h + 2.0, 7.0),
                );
            }
            at
        };
        let (fill, ink) = match self.color {
            Some(color) => (color, Color::WHITE),
            None => (p.chip_bg, p.text),
        };
        scene::fill(
            canvas,
            root,
            fill.multiply_alpha(alpha),
            &scene::rrect(inner.x, inner.y, inner.w, inner.h, 6.0),
        );
        let style = roles::HINT.style().with_weight(FontWeight::SemiBold);
        let layout = engine.simple_layout(&self.letter, style);
        let (x, y) = scene::centre_in(&layout, inner);
        scene::draw_layout(canvas, root, &layout, x, y, Some(ink.multiply_alpha(alpha)));
    }
}

fn choice_remaining_label(
    choice: &crate::agent_catalog::config::picker::AccountChoice,
) -> Option<String> {
    choice
        .limits
        .iter()
        .min_by(|a, b| a.left.total_cmp(&b.left))
        .map(|limit| limit.amount.clone())
}

impl ChatSurface {
    /// Update the in-chat allowance banner state from the host.
    pub fn set_allowance_banner(&mut self, banner: Option<AllowanceBannerView>) -> bool {
        if self.allowance_banner.view == banner {
            return false;
        }
        let same_episode = match (&self.allowance_banner.view, &banner) {
            (Some(a), Some(b)) => {
                a.kind == b.kind && a.account_id == b.account_id && a.resets_at_ms == b.resets_at_ms
            }
            _ => false,
        };
        if !same_episode {
            self.allowance_banner.staged_target = None;
            self.allowance_banner.rerun_missed = true;
        }
        self.allowance_banner.view = banner;
        self.allowance_banner.last_frame = None;
        self.allowance_banner.last_rect = None;
        true
    }

    /// Pending action from the in-chat allowance banner (`+` or `Switch to …`).
    pub fn take_allowance_banner_action(&mut self) -> Option<AllowanceBannerAction> {
        self.allowance_banner.pending_action.take()
    }

    /// Whether the current conversation's account is exhausted (used to tint the
    /// composer's circular agent button ring amber).
    pub(super) fn allowance_exhausted(&self) -> bool {
        self.allowance_banner.view.is_some()
    }

    fn allowance_banner_tree(&self) -> Option<El> {
        let view = self.allowance_banner.view.as_ref()?;
        let lang = self.lang;
        let title = koru_i18n::fill(
            t(lang, Words::BotsAllowanceOutChatTitle),
            &[view.provider_name.as_str(), view.account_letter.as_str()],
        );
        let mut top = row("Chat allowance header")
            .gap(Space::S1_5)
            .items_center()
            .child(
                icon(icons::WARNING, IconSize::XS)
                    .decorative()
                    .ink(Ink::Notice),
            )
            .child(
                text(title)
                    .named("Chat allowance title")
                    .role(roles::META)
                    .ink(Ink::Notice)
                    .weight(FontWeight::SemiBold)
                    .truncate(),
            );
        if let Some(reset) = &view.resets_short {
            top = top.child(
                text(format!("\u{b7} {reset}"))
                    .named("Chat allowance reset")
                    .role(roles::META)
                    .ink(Ink::Notice),
            );
        }
        if view.missed_routines > 0 {
            let missed_str = view.missed_routines.to_string();
            let missed_label =
                koru_i18n::fill(t(lang, Words::BotsAllowanceOutMissed), &[&missed_str]);
            top = top.child(
                text(format!("\u{b7} {missed_label}"))
                    .named("Chat allowance missed")
                    .role(roles::META)
                    .ink(Ink::Notice)
                    .weight(FontWeight::SemiBold),
            );
        }
        top = top.child(spacer());

        if view.has_ready_alternative {
            let mut tiles = row("Chat allowance tiles")
                .pad_x(Space::S1)
                .pad_y(Space::S0_5)
                .gap(Space::S1)
                .items_center()
                .radius(Radius::M)
                .bg(Surface::Chip);
            for (idx, choice) in view.choices.iter().enumerate() {
                let is_exhausted =
                    choice.id == view.account_id || choice.limits.iter().any(|l| l.left <= 0.0);
                let is_staged = self.allowance_banner.staged_target.as_ref() == Some(&choice.id);
                let side = if is_staged || is_exhausted {
                    TILE_RING_SIDE
                } else {
                    TILE_SIDE
                };
                tiles = tiles.child(
                    leaf(
                        "Chat allowance tile",
                        BannerTileLeaf {
                            letter: choice.letter.clone(),
                            color: choice.color,
                            staged: is_staged,
                            exhausted: is_exhausted && !is_staged,
                            dim: !choice.usable || (is_exhausted && choice.id != view.account_id),
                        },
                    )
                    .semantic()
                    .w(side)
                    .h(side)
                    .id(tile_key(idx))
                    .hit()
                    .action(Action::Click)
                    .semantics(Role::Button)
                    .name_text(choice.label.clone())
                    .selected(is_staged)
                    .disabled(!choice.usable || is_exhausted),
                );
            }
            tiles = tiles.child(
                boxed("Chat allowance add")
                    .id(ADD_KEY)
                    .w(TILE_SIDE)
                    .h(TILE_SIDE)
                    .items_center()
                    .radius(Radius::S)
                    .states(&ICON_STATES)
                    .hit()
                    .focusable()
                    .action(Action::Click)
                    .semantics(Role::Button)
                    .name(Words::AgentAccountAdd)
                    .child(
                        icon(icons::PLUS, IconSize::XS)
                            .decorative()
                            .ink(Ink::Secondary),
                    ),
            );
            top = top.child(tiles);
        } else {
            // 2c: All accounts out.
            top = top.child(
                boxed("Chat allowance add")
                    .id(ADD_KEY)
                    .w(TILE_RING_SIDE)
                    .h(TILE_RING_SIDE)
                    .items_center()
                    .radius(Radius::M)
                    .states(&PRIMARY_STATES)
                    .hit()
                    .focusable()
                    .action(Action::Click)
                    .semantics(Role::Button)
                    .name(Words::AgentAccountAdd)
                    .child(
                        icon(icons::PLUS, IconSize::XS)
                            .decorative()
                            .ink(Ink::Accent),
                    ),
            );
        }

        let mut banner = col("ChatAllowanceBanner")
            .pad_x(Space::S3)
            .pad_y(Space::S2)
            .gap(Space::S1_5)
            .radius(Radius::M)
            .child(top);

        if !view.has_ready_alternative {
            let wait_text = koru_i18n::fill(
                t(lang, Words::BotsAllowanceOutAddOrWait),
                &[view.resets_short.as_deref().unwrap_or("—")],
            );
            banner = banner.child(
                text(wait_text)
                    .named("Chat allowance all out")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .wrap(),
            );
        } else if let Some(target_id) = &self.allowance_banner.staged_target
            && let Some(target) = view.choices.iter().find(|c| &c.id == target_id)
        {
            // 2b: Staged switch confirmation inside chat banner.
            let target_head = match choice_remaining_label(target) {
                Some(rem) => format!("{} \u{b7} {rem}", target.letter),
                None => target.label.clone(),
            };
            let mut confirm_col = col("Chat allowance staged")
                .pad(Space::S2)
                .gap(Space::S1)
                .radius(Radius::S)
                .bg(Surface::Raised)
                .child(
                    text(target_head)
                        .named("Chat allowance target")
                        .role(roles::META)
                        .ink(Ink::Primary)
                        .weight(FontWeight::SemiBold)
                        .truncate(),
                )
                .child(
                    text(t(lang, Words::BotsAllowanceOutRestartHint))
                        .named("Chat allowance restart hint")
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .wrap(),
                );

            let mut bottom = row("Chat allowance actions").gap(Space::S2).items_center();
            if view.missed_routines > 0 {
                let missed_str = view.missed_routines.to_string();
                let rerun_label =
                    koru_i18n::fill(t(lang, Words::BotsAllowanceOutRerunMissed), &[&missed_str]);
                let glyph = if self.allowance_banner.rerun_missed {
                    icons::CHECK_SQUARE
                } else {
                    icons::SQUARE
                };
                let ink = if self.allowance_banner.rerun_missed {
                    Ink::Accent
                } else {
                    Ink::Secondary
                };
                bottom = bottom.child(
                    row("Chat allowance rerun option")
                        .id(RERUN_KEY)
                        .gap(Space::S1)
                        .pad_y(Space::S0_5)
                        .items_center()
                        .radius(Radius::S)
                        .states(&ROW_STATES)
                        .hit()
                        .focusable()
                        .action(Action::Click)
                        .semantics(Role::Button)
                        .name_text(rerun_label.clone())
                        .child(icon(glyph, IconSize::XS).decorative().ink(ink))
                        .child(
                            text(rerun_label)
                                .named("Chat allowance rerun label")
                                .role(roles::META)
                                .ink(Ink::Primary),
                        ),
                );
            }
            bottom = bottom.child(spacer());
            let switch_label =
                koru_i18n::fill(t(lang, Words::BotsHandoffSwitchTo), &[&target.letter]);
            bottom = bottom.child(
                row("Chat allowance confirm")
                    .id(CONFIRM_KEY)
                    .pad_x(Space::S2)
                    .pad_y(Space::S1)
                    .radius(Radius::S)
                    .items_center()
                    .states(&PRIMARY_STATES)
                    .hit()
                    .focusable()
                    .action(Action::Click)
                    .semantics(Role::Button)
                    .name_text(switch_label.clone())
                    .child(
                        text(switch_label)
                            .named("Chat allowance confirm label")
                            .role(roles::META)
                            .ink(Ink::Accent)
                            .weight(FontWeight::SemiBold),
                    ),
            );
            confirm_col = confirm_col.child(bottom);
            banner = banner.child(confirm_col);
        }

        Some(banner)
    }

    /// Vertical space reserved above the composer for the allowance banner
    /// (including its gap above the composer). Zero when hidden.
    pub(super) fn allowance_banner_h(&mut self, width: f32) -> f32 {
        let Some(tree) = self.allowance_banner_tree() else {
            return 0.0;
        };
        let frame = tree.layout(
            &mut self.engine,
            &mut self.allowance_banner.cache,
            Rect::new(0.0, 0.0, width.max(1.0), 400.0),
            FrameCx::root(),
        );
        let h = frame.nodes.first().map_or(0.0, |n| n.rect.h);
        if h > 0.0 {
            h + Space::S1_5.px(Profile::Desktop)
        } else {
            0.0
        }
    }

    pub(super) fn draw_allowance_banner(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        composer: Rect,
    ) {
        let Some(tree) = self.allowance_banner_tree() else {
            self.allowance_banner.last_frame = None;
            self.allowance_banner.last_rect = None;
            return;
        };
        let content = self.content_rect();
        let measure = tree.layout(
            &mut self.engine,
            &mut self.allowance_banner.cache,
            Rect::new(0.0, 0.0, content.w.max(1.0), 400.0),
            FrameCx::root(),
        );
        let h = measure.nodes.first().map_or(0.0, |n| n.rect.h);
        if h <= 0.0 {
            self.allowance_banner.last_frame = None;
            self.allowance_banner.last_rect = None;
            return;
        }
        let gap = Space::S1_5.px(Profile::Desktop);
        let rect = Rect::new(
            content.x,
            composer.y - super::COMPOSER_GAP - self.queue_band_h() - h - gap * 0.5,
            content.w,
            h,
        );
        let p = theme::p();
        let r = Radius::M.px(Profile::Desktop, rect.w, rect.h);
        scene::fill(
            canvas,
            root,
            p.notice_bg,
            &scene::rrect(rect.x, rect.y, rect.w, rect.h, r),
        );
        scene::stroke(
            canvas,
            root,
            p.notice_fg.multiply_alpha(0.35),
            1.0,
            &scene::rrect(
                rect.x + 0.5,
                rect.y + 0.5,
                (rect.w - 1.0).max(0.0),
                (rect.h - 1.0).max(0.0),
                (r - 0.5).max(0.0),
            ),
        );
        let frame = tree.layout(
            &mut self.engine,
            &mut self.allowance_banner.cache,
            rect,
            FrameCx::root(),
        );
        frame.paint(&tree, canvas, root, &mut self.engine);
        self.allowance_banner.last_frame = Some(frame);
        self.allowance_banner.last_rect = Some(rect);
    }

    pub(super) fn allowance_banner_contains(&self, x: f32, y: f32) -> bool {
        self.allowance_banner
            .last_rect
            .is_some_and(|r| r.contains(x, y))
    }

    pub(super) fn allowance_banner_mouse_down(&mut self, x: f32, y: f32) -> bool {
        if !self.allowance_banner_contains(x, y) {
            return false;
        }
        let hit = self
            .allowance_banner
            .last_frame
            .as_ref()
            .and_then(|f| f.hit_at(x, y));
        let Some(key) = hit else {
            return true;
        };
        let Some(view) = self.allowance_banner.view.clone() else {
            return true;
        };
        if key == ADD_KEY {
            self.allowance_banner.pending_action =
                Some(AllowanceBannerAction::AddAccount(view.kind));
            return true;
        }
        if key == RERUN_KEY {
            self.allowance_banner.rerun_missed = !self.allowance_banner.rerun_missed;
            return true;
        }
        if key == CONFIRM_KEY {
            if let Some(target_account) = self.allowance_banner.staged_target.clone() {
                let target_label = view
                    .choices
                    .iter()
                    .find(|c| c.id == target_account)
                    .map(|c| c.letter.clone())
                    .unwrap_or_default();
                self.allowance_banner.pending_action = Some(AllowanceBannerAction::Switch {
                    kind: view.kind,
                    from_label: view.account_label,
                    target_account,
                    target_label,
                    rerun_missed: self.allowance_banner.rerun_missed && view.missed_routines > 0,
                });
                self.allowance_banner.staged_target = None;
            }
            return true;
        }
        if key.part == TILE_PART
            && let koru_draw::el::Object::Model(raw) = key.object
        {
            let idx = (raw.saturating_sub(1)) as usize;
            if let Some(choice) = view.choices.get(idx) {
                let is_exhausted =
                    choice.id == view.account_id || choice.limits.iter().any(|l| l.left <= 0.0);
                if !choice.usable || is_exhausted {
                    return true;
                }
                if self.allowance_banner.staged_target.as_ref() == Some(&choice.id) {
                    self.allowance_banner.staged_target = None;
                } else {
                    self.allowance_banner.staged_target = Some(choice.id.clone());
                    self.allowance_banner.rerun_missed = true;
                }
            }
        }
        true
    }
}
