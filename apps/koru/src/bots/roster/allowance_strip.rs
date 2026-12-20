// SPDX-License-Identifier: MPL-2.0

//! **Global Bots pane allowance strip (2.1 / 2a / 2c)**:
//! shown at the top of the Bots sidebar whenever one or more active Bots are
//! blocked on an agent account at 0% allowance. Dismissible per
//! `(kind, account_id, resets_at_ms)` episode, reuses the compact account-tile
//! strip `[ [D] S N + ]`, and stages switch + optional main-chat handover +
//! deduplicated missed-routine reruns.

use std::collections::HashSet;

use koru_ai_core::ChatId;
use koru_ai_core::bots::BotId;
use koru_draw::el::{
    Action, El, ElState, FrameCx, Key, Leaf, Look, Ring, Role, StateRecipe, boxed, col, icon, leaf,
    row, spacer, text,
};
use koru_draw::geometry::Rect;
use koru_draw::icons;
use koru_draw::text::TextEngine;
use koru_draw::theme::{
    self, Accent, FontWeight, IconSize, Ink, Line, Metric, Radius, Space, Surface, alias, roles,
};
use koru_i18n::{Key as Words, Lang, t};
use vello::Scene;
use vello::kurbo::Affine;
use vello::peniko::Color;

use super::{BOT_ROW_STATES, SURFACE};
use crate::agent_accounts::choice_remaining_label;
use crate::bots::allowance::{EpisodeKey, ExhaustedGroup, MissedRoutine};

pub(crate) const ALLOWANCE_DISMISS: Key = Key::surface(SURFACE, "allowance-dismiss");
pub(crate) const ALLOWANCE_ADD: Key = Key::surface(SURFACE, "allowance-add");
pub(crate) const ALLOWANCE_HANDOVER_TOGGLE: Key = Key::surface(SURFACE, "allowance-handover");
pub(crate) const ALLOWANCE_RERUN_TOGGLE: Key = Key::surface(SURFACE, "allowance-rerun");
pub(crate) const ALLOWANCE_CONFIRM: Key = Key::surface(SURFACE, "allowance-confirm");
pub(crate) const ALLOWANCE_TILE_PART: &str = "allowance-tile";

const TILE_SIDE: Metric = Metric::new("BOTS_ALLOWANCE_TILE", 20.0);
const TILE_RING_SIDE: Metric = Metric::new("BOTS_ALLOWANCE_TILE_RING", 24.0);
const DISMISS_BTN: Metric = Metric::new("BOTS_ALLOWANCE_DISMISS", 20.0);
const DOT_SIZE: Metric = Metric::new("BOTS_ALLOWANCE_DOT", 8.0);

pub(crate) fn tile_key(index: usize) -> Key {
    Key::model((index as u128) + 1, ALLOWANCE_TILE_PART)
}

/// Action emitted by the Global Bots pane allowance strip for `MainView` to run.
#[derive(Clone, Debug)]
pub(crate) enum AllowanceAction {
    AddAccount(String),
    Switch {
        episode: EpisodeKey,
        kind: String,
        from_label: String,
        target_account: Option<String>,
        target_label: String,
        bots: Vec<BotId>,
        bot_chats: Vec<(BotId, ChatId)>,
        hand_over_main: bool,
        missed_routines: Vec<MissedRoutine>,
    },
}

/// Interactive state held by `BotsRoster` for the allowance notice strip.
pub(crate) struct AllowanceState {
    pub dismissed: HashSet<EpisodeKey>,
    pub staged_episode: Option<EpisodeKey>,
    pub staged_target: Option<Option<String>>,
    pub hand_over_main: bool,
    pub rerun_missed: bool,
    pub pending_action: Option<AllowanceAction>,
    pub last_accounts_gen: u64,
    pub last_allowance_gen: u64,
}

impl Default for AllowanceState {
    fn default() -> Self {
        Self {
            dismissed: HashSet::new(),
            staged_episode: None,
            staged_target: None,
            hand_over_main: true,
            rerun_missed: true,
            pending_action: None,
            last_accounts_gen: crate::agent_accounts::generation(),
            last_allowance_gen: crate::bots::allowance::generation(),
        }
    }
}

impl AllowanceState {
    /// First non-dismissed exhausted group affecting the workspace's Bots.
    pub(crate) fn active_group(&self, bots: &[super::RosterBot]) -> Option<ExhaustedGroup> {
        crate::bots::allowance::exhausted_groups(bots)
            .into_iter()
            .find(|group| !self.dismissed.contains(&group.episode))
    }

    /// Currently staged target account id for `episode`, if any.
    pub(crate) fn staged_for(&self, episode: &EpisodeKey) -> Option<&Option<String>> {
        if self.staged_episode.as_ref() == Some(episode) {
            self.staged_target.as_ref()
        } else {
            None
        }
    }

    /// Handle a click on one of the strip's keys. Returns `true` if handled.
    pub(crate) fn press(&mut self, key: Key, bots: &[super::RosterBot]) -> bool {
        let Some(group) = self.active_group(bots) else {
            return false;
        };
        if key == ALLOWANCE_DISMISS {
            self.dismissed.insert(group.episode.clone());
            if self.staged_episode.as_ref() == Some(&group.episode) {
                self.staged_episode = None;
                self.staged_target = None;
            }
            return true;
        }
        if key == ALLOWANCE_ADD {
            self.pending_action = Some(AllowanceAction::AddAccount(group.account.kind.clone()));
            return true;
        }
        if key == ALLOWANCE_HANDOVER_TOGGLE {
            self.hand_over_main = !self.hand_over_main;
            return true;
        }
        if key == ALLOWANCE_RERUN_TOGGLE {
            self.rerun_missed = !self.rerun_missed;
            return true;
        }
        if key == ALLOWANCE_CONFIRM {
            if let Some(target_account) = self.staged_for(&group.episode).cloned() {
                let target_label = group
                    .account
                    .choices
                    .iter()
                    .find(|c| c.id == target_account)
                    .map(|c| c.letter.clone())
                    .unwrap_or_default();
                let missed = if self.rerun_missed {
                    group.missed_routines.clone()
                } else {
                    Vec::new()
                };
                self.pending_action = Some(AllowanceAction::Switch {
                    episode: group.episode.clone(),
                    kind: group.account.kind.clone(),
                    from_label: group.account.account_label.clone(),
                    target_account,
                    target_label,
                    bots: group.bots.clone(),
                    bot_chats: group.bot_chats.clone(),
                    hand_over_main: self.hand_over_main,
                    missed_routines: missed,
                });
                self.staged_episode = None;
                self.staged_target = None;
                return true;
            }
            return false;
        }
        if key.part == ALLOWANCE_TILE_PART
            && let koru_draw::el::Object::Model(raw) = key.object
        {
            let idx = (raw.saturating_sub(1)) as usize;
            if let Some(choice) = group.account.choices.get(idx) {
                let is_exhausted = choice.id == group.account.account_id
                    || choice.limits.iter().any(|l| l.left <= 0.0);
                if !choice.usable || is_exhausted {
                    return true;
                }
                if self.staged_for(&group.episode) == Some(&choice.id) {
                    self.staged_episode = None;
                    self.staged_target = None;
                } else {
                    self.staged_episode = Some(group.episode.clone());
                    self.staged_target = Some(choice.id.clone());
                    self.hand_over_main = true;
                    self.rerun_missed = true;
                }
                return true;
            }
        }
        false
    }

    /// Whether `key` belongs to the allowance strip.
    pub(crate) fn owns_key(key: Key) -> bool {
        key == ALLOWANCE_DISMISS
            || key == ALLOWANCE_ADD
            || key == ALLOWANCE_HANDOVER_TOGGLE
            || key == ALLOWANCE_RERUN_TOGGLE
            || key == ALLOWANCE_CONFIRM
            || key.part == ALLOWANCE_TILE_PART
    }
}

static PRIMARY_BTN_STATES: StateRecipe = StateRecipe {
    name: "allowance primary button",
    base: Look::bg(Surface::Selected),
    selected: Look::bg(Surface::Selected),
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::bg(Surface::Selected),
    selected_pressed: Look::bg(Surface::Selected),
    disabled: Look::NONE,
    focus: Some(Ring::Accent(Accent::Base)),
};

static ICON_BTN_STATES: StateRecipe = StateRecipe {
    name: "allowance icon action",
    base: Look::NONE,
    selected: Look::NONE,
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

/// Account tile leaf matching the model picker's `[ [D] S N + ]` strip, with
/// an amber ring on exhausted accounts and primary ring on staged accounts.
struct AllowanceTileLeaf {
    letter: String,
    color: Option<Color>,
    staged: bool,
    exhausted: bool,
    dim: bool,
}

impl Leaf for AllowanceTileLeaf {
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
        scene: &mut Scene,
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
            let ring = koru_draw::scene::rrect(at.x, at.y, at.w, at.h, 8.0);
            koru_draw::scene::fill(scene, root, cx.surface(Surface::Raised), &ring);
            let ring_color = if self.staged { p.accent } else { p.notice_fg };
            koru_draw::scene::stroke(
                scene,
                root,
                ring_color,
                1.5,
                &koru_draw::scene::rrect(at.x + 0.75, at.y + 0.75, at.w - 1.5, at.h - 1.5, 7.25),
            );
            Rect::new(
                at.x + 2.0,
                at.y + 2.0,
                (at.w - 4.0).max(0.0),
                (at.h - 4.0).max(0.0),
            )
        } else {
            if state.hovered && !self.dim {
                koru_draw::scene::stroke(
                    scene,
                    root,
                    p.text_dim.multiply_alpha(0.6),
                    1.0,
                    &koru_draw::scene::rrect(at.x - 1.0, at.y - 1.0, at.w + 2.0, at.h + 2.0, 7.0),
                );
            }
            at
        };
        let (fill, ink) = match self.color {
            Some(color) => (color, Color::WHITE),
            None => (p.chip_bg, p.text),
        };
        koru_draw::scene::fill(
            scene,
            root,
            fill.multiply_alpha(alpha),
            &koru_draw::scene::rrect(inner.x, inner.y, inner.w, inner.h, 6.0),
        );
        let style = roles::HINT.style().with_weight(FontWeight::SemiBold);
        let layout = engine.simple_layout(&self.letter, style);
        let (x, y) = koru_draw::scene::centre_in(&layout, inner);
        koru_draw::scene::draw_layout(scene, root, &layout, x, y, Some(ink.multiply_alpha(alpha)));
    }
}

/// Amber status dot worn by Bots paused due to allowance exhaustion.
pub(super) struct AmberDotLeaf;

impl Leaf for AmberDotLeaf {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (DOT_SIZE.value, DOT_SIZE.value)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        _: &mut TextEngine,
        at: Rect,
        _: &FrameCx,
        _: ElState,
    ) {
        let p = theme::p();
        let r = (at.w.min(at.h) * 0.5).max(3.0);
        let circle = vello::kurbo::Circle::new((at.x + at.w * 0.5, at.y + at.h * 0.5), r as f64);
        koru_draw::scene::fill(scene, root, p.notice_fg, &circle);
    }
}

/// Build the Global Bots pane allowance strip element tree when an active
/// non-dismissed exhausted group exists.
pub(super) fn build(state: &AllowanceState, bots: &[super::RosterBot], lang: Lang) -> Option<El> {
    let group = state.active_group(bots)?;
    let title = koru_i18n::fill(
        t(lang, Words::BotsAllowanceOutTitle),
        &[
            group.account.provider_name.as_str(),
            group.account.account_letter.as_str(),
        ],
    );
    let mut header = row("Allowance strip header")
        .gap(Space::S1_5)
        .items_center()
        .child(
            icon(icons::WARNING, IconSize::XS)
                .decorative()
                .ink(Ink::Notice),
        )
        .child(
            text(title)
                .named("Allowance title")
                .role(roles::META)
                .ink(Ink::Notice)
                .weight(FontWeight::SemiBold)
                .fill()
                .truncate(),
        );
    if let Some(reset) = &group.account.resets_short {
        header = header.child(
            text(reset.clone())
                .named("Allowance reset")
                .role(roles::META)
                .ink(Ink::Notice),
        );
    }
    header = header.child(
        boxed("Allowance dismiss")
            .id(ALLOWANCE_DISMISS)
            .w(DISMISS_BTN)
            .h(DISMISS_BTN)
            .items_center()
            .radius(Radius::S)
            .states(&ICON_BTN_STATES)
            .hit()
            .focusable()
            .action(Action::Click)
            .semantics(Role::Button)
            .name(Words::AiDismissNotice)
            .child(
                icon(icons::WINDOW_CLOSE, IconSize::XS)
                    .decorative()
                    .ink(Ink::Secondary),
            ),
    );

    let bots_str = group.bots.len().to_string();
    let routines_str = group.active_routines.to_string();
    let sub_text = if group.bots.len() == 1 {
        koru_i18n::fill(t(lang, Words::BotsAllowanceOutSubOne), &[&routines_str])
    } else {
        koru_i18n::fill(
            t(lang, Words::BotsAllowanceOutSub),
            &[&bots_str, &routines_str],
        )
    };
    let mut sub_row = row("Allowance summary")
        .gap(Space::S1_5)
        .items_center()
        .child(
            text(sub_text)
                .named("Allowance bots count")
                .role(roles::META)
                .ink(Ink::Secondary)
                .fill()
                .truncate(),
        );
    if !group.missed_routines.is_empty() {
        let missed_str = group.missed_routines.len().to_string();
        let missed_label = koru_i18n::fill(t(lang, Words::BotsAllowanceOutMissed), &[&missed_str]);
        sub_row = sub_row.child(
            text(missed_label)
                .named("Allowance missed count")
                .role(roles::META)
                .ink(Ink::Notice)
                .weight(FontWeight::SemiBold),
        );
    }

    let staged = state.staged_for(&group.episode);
    let mut strip = row("Allowance account strip")
        .gap(Space::S1_5)
        .items_center();

    if group.account.has_ready_alternative {
        strip = strip.child(
            text(t(lang, Words::BotsAllowanceOutSwitchLabel))
                .named("Allowance switch label")
                .role(roles::META)
                .ink(Ink::Secondary),
        );
        let mut tiles = row("Allowance account tiles")
            .pad_x(Space::S1)
            .pad_y(Space::S0_5)
            .gap(Space::S1)
            .items_center()
            .radius(Radius::M)
            .bg(Surface::Chip);
        for (idx, choice) in group.account.choices.iter().enumerate() {
            let is_exhausted = choice.id == group.account.account_id
                || choice.limits.iter().any(|l| l.left <= 0.0);
            let is_staged = staged == Some(&choice.id);
            let side = if is_staged || is_exhausted {
                TILE_RING_SIDE
            } else {
                TILE_SIDE
            };
            tiles = tiles.child(
                leaf(
                    "Allowance account tile",
                    AllowanceTileLeaf {
                        letter: choice.letter.clone(),
                        color: choice.color,
                        staged: is_staged,
                        exhausted: is_exhausted && !is_staged,
                        dim: !choice.usable
                            || (is_exhausted && choice.id != group.account.account_id),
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
            boxed("Allowance add account")
                .id(ALLOWANCE_ADD)
                .w(TILE_SIDE)
                .h(TILE_SIDE)
                .items_center()
                .radius(Radius::S)
                .states(&ICON_BTN_STATES)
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
        strip = strip.child(tiles);
    } else {
        // 2c: All accounts out — highlight + Add account or wait for reset.
        let wait_text = koru_i18n::fill(
            t(lang, Words::BotsAllowanceOutAddOrWait),
            &[group.account.resets_short.as_deref().unwrap_or("—")],
        );
        strip = strip
            .child(
                text(wait_text)
                    .named("Allowance all out hint")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .fill()
                    .wrap(),
            )
            .child(
                boxed("Allowance add account")
                    .id(ALLOWANCE_ADD)
                    .w(TILE_RING_SIDE)
                    .h(TILE_RING_SIDE)
                    .items_center()
                    .radius(Radius::M)
                    .states(&PRIMARY_BTN_STATES)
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

    let mut card = col("Allowance strip card")
        .pad(Space::S2)
        .gap(Space::S1_5)
        .radius(Radius::M)
        .bg(Surface::Raised)
        .child(header)
        .child(sub_row)
        .child(strip);

    // 2a: Staged confirmation box when a ready target account tile is clicked.
    if let Some(target_id) = staged
        && let Some(target) = group.account.choices.iter().find(|c| &c.id == target_id)
    {
        let mut confirm_box = col("Allowance staged confirm")
            .pad(Space::S2)
            .gap(Space::S1_5)
            .radius(Radius::S)
            .bg(Surface::Ground);

        let target_head = match choice_remaining_label(target) {
            Some(rem) => format!("{} \u{b7} {rem}", target.letter),
            None => target.label.clone(),
        };
        confirm_box = confirm_box.child(
            text(target_head)
                .named("Allowance target status")
                .role(roles::META)
                .ink(Ink::Primary)
                .weight(FontWeight::SemiBold)
                .truncate(),
        );

        let handover_label = if group.bots.len() == 1 {
            t(lang, Words::BotsAllowanceOutHandOverMainOne).to_owned()
        } else {
            koru_i18n::fill(t(lang, Words::BotsAllowanceOutHandOverMain), &[&bots_str])
        };
        confirm_box = confirm_box.child(checkbox_row(
            "Allowance handover option",
            ALLOWANCE_HANDOVER_TOGGLE,
            state.hand_over_main,
            handover_label,
        ));

        if !group.missed_routines.is_empty() {
            let missed_str = group.missed_routines.len().to_string();
            let rerun_label =
                koru_i18n::fill(t(lang, Words::BotsAllowanceOutRerunMissed), &[&missed_str]);
            confirm_box = confirm_box.child(checkbox_row(
                "Allowance rerun option",
                ALLOWANCE_RERUN_TOGGLE,
                state.rerun_missed,
                rerun_label,
            ));
        }

        let switch_label = koru_i18n::fill(t(lang, Words::BotsHandoffSwitchTo), &[&target.letter]);
        confirm_box = confirm_box.child(
            row("Allowance confirm button")
                .id(ALLOWANCE_CONFIRM)
                .pad_x(Space::S2)
                .pad_y(Space::S1)
                .radius(Radius::S)
                .items_center()
                .states(&PRIMARY_BTN_STATES)
                .hit()
                .focusable()
                .action(Action::Click)
                .semantics(Role::Button)
                .name_text(switch_label.clone())
                .child(spacer())
                .child(
                    text(switch_label)
                        .named("Allowance confirm label")
                        .role(roles::META)
                        .ink(Ink::Accent)
                        .weight(FontWeight::SemiBold),
                )
                .child(spacer()),
        );

        card = card.child(confirm_box);
    }

    Some(
        col("Bots allowance section")
            .pad_x(alias::ROW_PLATE_INSET)
            .child(card),
    )
}

fn checkbox_row(name: &'static str, key: Key, checked: bool, label: String) -> El {
    let glyph = if checked {
        icons::CHECK_SQUARE
    } else {
        icons::SQUARE
    };
    let ink = if checked { Ink::Accent } else { Ink::Secondary };
    row(name)
        .id(key)
        .gap(Space::S1_5)
        .pad_y(Space::S0_5)
        .items_center()
        .radius(Radius::S)
        .states(&BOT_ROW_STATES)
        .hit()
        .focusable()
        .action(Action::Click)
        .semantics(Role::Button)
        .name_text(label.clone())
        .child(icon(glyph, IconSize::XS).decorative().ink(ink))
        .child(
            text(label)
                .named("Allowance option label")
                .role(roles::META)
                .ink(Ink::Primary)
                .fill()
                .wrap(),
        )
}
