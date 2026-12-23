// SPDX-License-Identifier: MPL-2.0

//! A popover menu: labelled rows, an optional leading icon or check, an
//! optional chord hint, dividers, and keyboard stepping.
//!
//! **Subject-free, like everything in this crate.** The host describes each
//! row through [`MenuItem`] and decides what choosing one does; what lives
//! here is the menu's geometry and drawing — where it sits, which row the
//! pointer is over, how it paints. That split keeps the geometry testable
//! without a viewport, and it is what lets the container's context menus and
//! the search window's `…` menu share one implementation rather than two
//! recipes drifting apart.
//!
//! The items are fixed when the menu opens, and the width is measured from
//! them then: a menu whose rows were recomputed each frame could relabel
//! itself between the press and the release, and a panel that resizes under
//! the pointer is worse than one occasionally a few pixels too wide.

use std::borrow::Cow;

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{scene, theme};
use vello::Scene;
use vello::kurbo::Affine;

mod inspection;
pub use inspection::KoruMenuInspection;

/// Shared recipe for padded action rows in application popovers.
pub struct ActionRow;

/// The same hairline and vertical spacing in element and painted menus.
pub struct MenuDivider;

impl MenuDivider {
    pub const HEIGHT: f32 = 9.0;

    pub fn element() -> koru_draw::el::El {
        koru_draw::el::col("Menu divider")
            .pad_y(theme::Space::S1)
            .child(koru_draw::el::divider(theme::Line::Divider))
    }

    fn draw(scene: &mut Scene, root: Affine, bounds: Rect) {
        let stroke = theme::BORDER_W as f32;
        scene::fill(
            scene,
            root,
            theme::p().panel_border,
            &scene::rect(
                bounds.x,
                bounds.y + (bounds.h - stroke) * 0.5,
                bounds.w,
                stroke,
            ),
        );
    }
}

impl ActionRow {
    pub const PAD: theme::Space = theme::Space::S2;
    pub const GAP: theme::Space = theme::Space::S3;
    pub const ICON: theme::IconSize = theme::IconSize::M;
    pub const RADIUS: theme::Radius = theme::Radius::M;

    pub fn height() -> f32 {
        theme::text_metrics::SM.line_height + 2.0 * Self::PAD.px(theme::Profile::Desktop)
    }
}

/// One row, as the host describes it. Only [`label`](MenuItem::label) is
/// required; every other answer has a default that leaves the row plain.
pub trait MenuItem {
    fn label(&self) -> Cow<'_, str>;
    /// Use the padded application-popover action recipe.
    fn padded_action(&self) -> bool {
        false
    }
    /// A font stack the label is set in instead of the interface face — a
    /// font picker's rows each show the family they name. Measured in that
    /// face too, so the panel is as wide as the widest *drawn* row.
    fn font_stack(&self) -> Option<&'static str> {
        None
    }
    /// The glyph drawn ahead of the label, if the row carries one.
    fn icon(&self) -> Option<char> {
        None
    }
    /// Whether the glyph draws in the solid weight — "on", not "available".
    fn filled_icon(&self) -> bool {
        false
    }
    /// A colour square in the leading slot instead of a glyph — the accent
    /// token the row's subject wears, or `Some(None)` for a subject that has
    /// none and draws the neutral square. A row with both keeps the glyph.
    fn swatch(&self) -> Option<Option<&str>> {
        None
    }
    /// **A square the host paints itself**, ahead of the label: its side in
    /// pixels. The menu only keeps the room — the label starts past it — and
    /// [`Menu::lead_rect`] says where it is; a preview of what the row
    /// chooses (a face in a style list) goes there. `0` for none. A row with
    /// a glyph, a brand mark or a swatch keeps that instead.
    fn reserved_lead(&self) -> f32 {
        0.0
    }
    /// Levels a nested row is indented, so a list's tree shape reads in the
    /// flat rows of a menu. `0` for a top-level row.
    fn indent(&self) -> usize {
        0
    }
    /// The letter underlined in the label and chosen by a plain key while the
    /// menu is open. `None` for a row without one.
    fn mnemonic(&self) -> Option<char> {
        None
    }
    /// A product's mark drawn as vector path data — for a row naming a
    /// third-party product whose logo the icon font cannot carry (a launch
    /// profile's row). When set it takes the leading slot and
    /// [`icon`](MenuItem::icon) is not consulted.
    fn brand_icon(&self) -> Option<&'static koru_draw::brand::BrandIcon> {
        None
    }
    /// The chord that does the same thing, drawn right-aligned and dimmed. A
    /// blank column says "no shortcut" more honestly than an invented chord.
    fn shortcut(&self) -> Option<String> {
        None
    }
    /// A `›` at the end of the row. A supplied hint sits before it.
    fn has_submenu(&self) -> bool {
        false
    }
    /// A horizontal rule. An item as far as indices go — so an `enabled`
    /// slice lines up without the host saying which rows are real — but never
    /// hovered, never chosen, and shorter.
    fn divider(&self) -> bool {
        false
    }
    /// A toggle row: `Some(state)` reserves the check lane at the row's
    /// **right-hand end** and draws the check there when set, so toggling never
    /// shifts anything; `None` is an ordinary row. On the right rather than
    /// leading the label, so a menu's labels line up at one edge whether a row
    /// is a toggle or not, and a leading icon or swatch keeps its place.
    fn checked(&self) -> Option<bool> {
        None
    }
    /// Chosen-or-not styling: named in red while it can be chosen, dimmed
    /// like everything else when it cannot — a red row you cannot press reads
    /// as an error rather than a warning.
    fn destructive(&self) -> bool {
        false
    }
    /// Why a dimmed row cannot be chosen, drawn as a hint beside it. A dimmed
    /// row that does not explain itself is a dead end.
    fn disabled_reason(&self) -> Option<Cow<'static, str>> {
        None
    }
    fn height(&self) -> f32 {
        if self.divider() { DIVIDER_H } else { ITEM_H }
    }
    /// Whether the pointer and the keyboard may land here.
    fn selectable(&self) -> bool {
        !self.divider()
    }
    /// Small controls at this row's right-hand end, in place of the chord
    /// column — the `−  100%  +  ↺` of a stepper.
    ///
    /// A row that has these is **not chosen as a whole**: it should answer
    /// `false` to [`selectable`](MenuItem::selectable), so the pointer and the
    /// keyboard land on the controls rather than on the row, and pressing one
    /// leaves the menu open. [`Menu::control_at`] is the hit test.
    fn controls(&self) -> Vec<Control> {
        Vec::new()
    }
    /// Group a stepper's buttons and readout on one quiet rounded plate.
    fn controls_plate(&self) -> bool {
        false
    }
    /// Read-only information at the menu's foot, with a quiet background.
    fn footer(&self) -> bool {
        false
    }
    /// A release card in place of a label — the help popover's *What's new*:
    /// a badge, a date, a title, a line or two under it and a button at its
    /// foot. The row is still chosen as a whole (the card's `›`), and its
    /// button is the row's one [`Control`](MenuItem::controls), which
    /// [`Menu::control_rect`] places at the card's foot rather than in the
    /// chord column. A card is as tall as its text, measured when the menu
    /// opens; [`Menu::at_width`] gives it [`CARD_FALLBACK_H`].
    fn card(&self) -> Option<MenuCard> {
        None
    }
    /// A glyph where a chord would be — the `↗` of a row that leaves the app
    /// for the browser. Dimmed like a chord, and never beside one.
    fn trailing_icon(&self) -> Option<char> {
        None
    }
    /// A dot at the row's right-hand end: there is news behind this heading.
    fn unread(&self) -> bool {
        false
    }
    /// An accent token the row's leading icon is drawn in, rather than the
    /// row's ink — a priority's flag in its level's colour. `None`, the
    /// default, draws the icon as the label is drawn.
    fn icon_accent(&self) -> Option<&str> {
        None
    }
}

/// What a card row shows. See [`MenuItem::card`].
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct MenuCard {
    /// The small chip leading the card's first line — `STABLE · 1.0.1`.
    pub badge: String,
    /// Beside the chip, dimmed. Empty when unknown.
    pub date: String,
    pub title: String,
    /// A sentence or two under the title. Empty for none.
    pub body: String,
    /// The button at the card's foot — its label and whether it can be
    /// pressed — or `None` for no button. Its glyph is the row's first
    /// control's.
    pub button: Option<(String, bool)>,
}

/// One cell at a row's right-hand end.
///
/// **Subject-free, like the rest of this widget**: a button carries a glyph and
/// whether it can be pressed, and what pressing it *means* is the host's — it
/// gets back the cell's index and decides. The readout between two buttons is
/// the value they move, and is never pressable; a stepper whose number was also
/// a button would be a row with three different things to click and no way to
/// tell which is which.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Control {
    /// A pressable glyph. `enabled` is `false` at the end of its range —
    /// drawn dim and refusing the press, rather than vanishing and shifting
    /// the cells beside it under the pointer.
    Button {
        glyph: char,
        enabled: bool,
    },
    /// What the buttons move. Fixed width (see [`READOUT_W`]) so `100%`
    /// becoming `90%` does not slide the `+` out from under the pointer.
    Readout(String),
    /// One choice in a segmented control. All cells in the row must
    /// be segments; labels are measured once when the menu opens.
    Segment {
        label: String,
        selected: bool,
    },
    Toggle {
        on: bool,
    },
    /// A reserved text-action cell. Hidden cells keep neighboring targets stable.
    Link {
        label: String,
        visible: bool,
    },
}

impl Control {
    /// How wide this cell is. **Arithmetic, never measured**: the hit test has
    /// no `TextEngine`, and a stepper whose targets moved with the digits in
    /// them would be a stepper you cannot hold down.
    pub const fn width(&self) -> f32 {
        match self {
            Self::Button { .. } => CONTROL_W,
            Self::Readout(_) => READOUT_W,
            Self::Segment { .. } => crate::Segmented::MIN_W,
            Self::Toggle { .. } => crate::Toggle::TRACK_W,
            Self::Link { .. } => READOUT_W,
        }
    }

    const fn pressable(&self) -> bool {
        matches!(
            self,
            Self::Button { enabled: true, .. }
                | Self::Segment { .. }
                | Self::Toggle { .. }
                | Self::Link { visible: true, .. }
        )
    }
}

/// The total width a row's controls occupy.
fn controls_width(controls: &[Control]) -> f32 {
    controls.iter().map(Control::width).sum()
}

/// The narrowest and widest a menu gets. The floor stops a two-letter menu
/// reading as a tooltip; the ceiling stops a long label turning it into a
/// panel.
pub const MIN_W: f32 = 148.0;
pub const MAX_W: f32 = 300.0;
/// Air either side of a row's contents — shared across both iconized and
/// text-only menus so every popover wears one horizontal rhythm (matching
/// [`ActionRow`]).
pub const ROW_PAD_X: f32 = 12.0;

fn row_pad(item: &impl MenuItem) -> f32 {
    if item.padded_action() {
        PAD + ActionRow::PAD.px(theme::Profile::Desktop)
    } else {
        ROW_PAD_X
    }
}

/// Shared leading rail `(slot_w, gutter_w)` for `items`: when `show_icons` is
/// true and any row carries an icon, brand mark, swatch or reserved lead,
/// every row in the menu aligns its label past the same `gutter_w` and centers
/// its leading visual inside `slot_w`. When no row carries a leading visual —
/// or when `show_icons` is false — both are `0.0`.
fn lead_metrics<T: MenuItem>(engine: &mut TextEngine, items: &[T], show_icons: bool) -> (f32, f32) {
    if !show_icons {
        return (0.0, 0.0);
    }
    let mut slot_w: f32 = 0.0;
    let mut gutter_w: f32 = 0.0;
    for item in items
        .iter()
        .filter(|item| !item.divider() && item.card().is_none())
    {
        let (slot, gap) = if item.brand_icon().is_some() {
            (row_icon(item), icon_gap(item))
        } else if let Some(glyph) = leading(item) {
            let w = engine
                .icon_layout(glyph, row_icon(item))
                .width()
                .max(row_icon(item));
            (w, icon_gap(item))
        } else if item.swatch().is_some() {
            (SWATCH, 8.0)
        } else if item.reserved_lead() > 0.0 {
            (item.reserved_lead(), 8.0)
        } else {
            (0.0, 0.0)
        };
        if slot > 0.0 {
            slot_w = slot_w.max(slot);
            gutter_w = gutter_w.max(slot + gap);
        }
    }
    (slot_w, gutter_w)
}

/// Font-free counterpart to [`lead_metrics`] for [`Menu::at_width`].
fn lead_metrics_fallback<T: MenuItem>(items: &[T], show_icons: bool) -> (f32, f32) {
    if !show_icons {
        return (0.0, 0.0);
    }
    let mut slot_w: f32 = 0.0;
    let mut gutter_w: f32 = 0.0;
    for item in items
        .iter()
        .filter(|item| !item.divider() && item.card().is_none())
    {
        let (slot, gap) = if item.brand_icon().is_some() || leading(item).is_some() {
            (row_icon(item), icon_gap(item))
        } else if item.swatch().is_some() {
            (SWATCH, 8.0)
        } else if item.reserved_lead() > 0.0 {
            (item.reserved_lead(), 8.0)
        } else {
            (0.0, 0.0)
        };
        if slot > 0.0 {
            slot_w = slot_w.max(slot);
            gutter_w = gutter_w.max(slot + gap);
        }
    }
    (slot_w, gutter_w)
}

fn row_icon(item: &impl MenuItem) -> f32 {
    if item.padded_action() {
        ActionRow::ICON.px(theme::Profile::Desktop)
    } else {
        theme::CAPTION_ICON
    }
}

fn icon_gap(item: &impl MenuItem) -> f32 {
    if item.padded_action() {
        ActionRow::GAP.px(theme::Profile::Desktop)
    } else {
        8.0
    }
}
/// The least space between a label and its chord, so the two never touch.
const SHORTCUT_GAP: f32 = 28.0;
/// Between a menu and the button it belongs to.
const BUTTON_GAP: f32 = 4.0;
/// The colour square a row may lead with — the rail's, at a row's scale.
const SWATCH: f32 = 12.0;
/// How far each nesting level indents a row's leading slot and label.
const INDENT: f32 = 16.0;
/// A stepper button's square. Wider than the glyph inside it on purpose: this
/// is a target pressed repeatedly, so it is sized for the finger rather than
/// for the mark.
const CONTROL_W: f32 = 26.0;
/// The readout between two stepper buttons. Fixed, and wide enough for the
/// longest value a stepper here shows (`200%`).
pub const READOUT_W: f32 = 46.0;
const ITEM_H: f32 = theme::ROW_H;
const DIVIDER_H: f32 = MenuDivider::HEIGHT;
/// A card's panel is inset from the row's edges by this, top and bottom too.
const CARD_INSET: f32 = 6.0;
/// Air inside the card.
const CARD_PAD: f32 = 10.0;
/// The badge chip's height; its text is `role::hint`.
const CARD_BADGE_H: f32 = 20.0;
/// Between the card's lines.
const CARD_GAP: f32 = 6.0;
const CARD_BUTTON_H: f32 = 28.0;
const CARD_BUTTON_MIN_W: f32 = 96.0;
const CARD_RADIUS: f32 = 8.0;
/// The least width a menu with a card gets: a title that wraps to two lines
/// rather than four.
pub const CARD_MIN_W: f32 = 272.0;
/// A card row's height when nothing measured it — see [`Menu::at_width`].
pub const CARD_FALLBACK_H: f32 = 132.0;
/// The dot an unread heading wears.
const UNREAD_DOT: f32 = 8.0;
/// The padding band above and below the rows.
pub const PAD: f32 = theme::PANEL_PAD;
const RADIUS: f32 = 8.0;
/// Kept off the window edge so the shadow and border are not flush with it.
pub const EDGE_MARGIN: f32 = 4.0;

/// Which corner of the menu is pinned to the point it was opened at.
///
/// A right-click has no width, so the menu hangs down-and-right from the
/// cursor, the way a native one does. A **button** does have a width, and the
/// `…` sits at the right-hand end of a row — so a menu that hung right from
/// it would immediately hit the window edge and clamp, landing somewhere with
/// no relationship to the thing pressed.
#[derive(Copy, Clone, PartialEq, Debug)]
pub enum Anchor {
    /// Top-left at the point. For a right-click.
    Cursor,
    /// Top-**right** at the point. For a button at the right of a row.
    ButtonRight,
    /// Under a button this tall whose top-left corner is the point, and over
    /// it where there is no room under it.
    Button { height: f32 },
    /// **Centred on the point.** For a menu a key opened, with nothing
    /// under the pointer to hang it from — the window's middle, usually.
    Centre,
}

/// What a row leads with, if anything: its own icon. A toggle's check is
/// not a lead — it sits in [`check_lane`] at the row's right-hand end.
fn leading<T: MenuItem>(item: &T) -> Option<char> {
    item.icon()
}

/// The room a toggle row's check takes at the far right, with the gap before
/// it; nothing for a row that is not a toggle. Reserved whether or not the
/// check is set, so toggling never moves the row's other trailing content.
fn check_lane<T: MenuItem>(engine: &mut TextEngine, item: &T) -> f32 {
    if item.checked().is_some() {
        SHORTCUT_GAP
            + engine
                .icon_layout(koru_draw::icons::CHECK, theme::CAPTION_ICON)
                .width()
    } else {
        0.0
    }
}

/// How wide the panel has to be to hold `items` comfortably: the widest row
/// wins — left pad, the leading slot when the row has one, the label, a gap
/// and the chord or submenu caret when the row has one, right pad. Dividers
/// are skipped; they carry nothing and would measure as empty.
///
/// Public so a host can ask the same question about its own rows — the menu
/// measures them itself at open time.
pub fn measure_width<T: MenuItem>(engine: &mut TextEngine, items: &[T]) -> f32 {
    measure_width_for(engine, items, true)
}

fn measure_width_for<T: MenuItem>(engine: &mut TextEngine, items: &[T], show_icons: bool) -> f32 {
    let (_, lead_gutter) = lead_metrics(engine, items, show_icons);
    let mut widest: f32 = 0.0;
    for item in items.iter().filter(|item| !item.divider()) {
        // A card asks for room, not for its text's width: its text wraps to
        // whatever the panel gives it.
        if item.card().is_some() {
            widest = widest.max(CARD_MIN_W);
            continue;
        }
        let mut w = row_pad(item) * 2.0 + label_layout(engine, item).width();
        if item.unread() {
            w += SHORTCUT_GAP + UNREAD_DOT;
        }
        // Control rows need room for their contents even when the whole row
        // is not selectable.
        let controls = item.controls();
        if let Some(labels) = segment_labels(&controls) {
            w += crate::Segmented::width(engine, &labels);
            if !item.label().is_empty() {
                w += SHORTCUT_GAP;
            }
        } else if !controls.is_empty() {
            w += if item.shortcut().is_some() {
                8.0
            } else {
                SHORTCUT_GAP
            } + controls_width(&controls);
        }
        if !(item.label().is_empty() && !controls.is_empty()) {
            w += lead_gutter;
        }
        w += trailing_width(engine, item);
        widest = widest.max(w);
    }
    widest.clamp(MIN_W, MAX_W)
}

/// What a row draws at its right edge — the submenu's `›`, a chord or a
/// trailing glyph, and a toggle's check past it — with the gaps before them:
/// the room its label leaves.
fn trailing_width<T: MenuItem>(engine: &mut TextEngine, item: &T) -> f32 {
    check_lane(engine, item) + trailing_content_width(engine, item)
}

/// [`trailing_width`] without the check lane.
fn trailing_content_width<T: MenuItem>(engine: &mut TextEngine, item: &T) -> f32 {
    let hint = item.shortcut();
    let caret = if item.has_submenu() {
        let gap = if hint.is_some() {
            ROW_PAD_X
        } else {
            SHORTCUT_GAP
        };
        gap + engine
            .icon_layout(koru_draw::icons::CARET_RIGHT, theme::CAPTION_ICON)
            .width()
    } else {
        0.0
    };
    caret
        + if let Some(chord) = hint {
            SHORTCUT_GAP + engine.simple_layout(&chord, theme::role::hint()).width()
        } else if caret == 0.0
            && let Some(glyph) = item.trailing_icon()
        {
            SHORTCUT_GAP + engine.icon_layout(glyph, theme::CAPTION_ICON).width()
        } else {
            0.0
        }
}

/// A row's label, in its own face when it names one.
fn label_layout<T: MenuItem>(engine: &mut TextEngine, item: &T) -> parley::Layout<theme::Brush> {
    match item.font_stack() {
        Some(stack) => engine.simple_layout_in(item.label().as_ref(), theme::role::row(), stack),
        None => engine.simple_layout(item.label().as_ref(), theme::role::row()),
    }
}

/// What a row's geometry needs beyond its item: a card's measured height and
/// its button's width. Measured once, when the menu opens, by the constructors
/// that have a `TextEngine`; every other row is `item.height()`, so the
/// arithmetic below stays arithmetic.
#[derive(Clone, PartialEq, Debug)]
struct RowMetrics {
    height: f32,
    button_w: f32,
    segments: Option<crate::Segmented>,
}

fn segment_labels(controls: &[Control]) -> Option<Vec<&str>> {
    if controls.is_empty() {
        return None;
    }
    controls
        .iter()
        .map(|control| match control {
            Control::Segment { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect()
}

fn measure_rows<T: MenuItem>(engine: &mut TextEngine, items: &[T], width: f32) -> Vec<RowMetrics> {
    items
        .iter()
        .map(|item| match item.card() {
            Some(card) => {
                let glyph = item.controls().first().and_then(|c| match c {
                    Control::Button { glyph, .. } => Some(*glyph),
                    _ => None,
                });
                measure_card(engine, &card, glyph, width)
            }
            None => RowMetrics {
                height: item.height(),
                button_w: 0.0,
                segments: segment_labels(&item.controls())
                    .map(|labels| crate::Segmented::layout(engine, &labels, 0.0, 0.0)),
            },
        })
        .collect()
}

/// The rows' geometry without a font: a card is [`CARD_FALLBACK_H`] tall
/// with a [`CARD_BUTTON_MIN_W`] button.
fn fallback_rows<T: MenuItem>(items: &[T]) -> Vec<RowMetrics> {
    items
        .iter()
        .map(|item| {
            if item.card().is_some() {
                RowMetrics {
                    height: CARD_FALLBACK_H,
                    button_w: CARD_BUTTON_MIN_W,
                    segments: None,
                }
            } else {
                RowMetrics {
                    height: item.height(),
                    button_w: 0.0,
                    segments: None,
                }
            }
        })
        .collect()
}

/// How wide a card's text runs at a panel width.
fn card_inner_w(width: f32) -> f32 {
    (width - (CARD_INSET + CARD_PAD) * 2.0).max(1.0)
}

fn measure_card(
    engine: &mut TextEngine,
    card: &MenuCard,
    glyph: Option<char>,
    width: f32,
) -> RowMetrics {
    let inner = card_inner_w(width);
    let mut h = CARD_INSET + CARD_PAD + CARD_BADGE_H;
    if !card.title.is_empty() {
        h += CARD_GAP
            + engine
                .simple_layout_wrapped(&card.title, theme::role::section_heading(), inner)
                .height();
    }
    if !card.body.is_empty() {
        h += CARD_GAP * 0.5
            + engine
                .simple_layout_wrapped(&card.body, theme::role::row(), inner)
                .height();
    }
    let mut button_w = 0.0;
    if let Some((label, _)) = &card.button {
        h += CARD_GAP + CARD_BUTTON_H;
        let text = engine.simple_layout(label, theme::role::row()).width();
        let icon = glyph.map_or(0.0, |g| {
            engine.icon_layout(g, theme::CAPTION_ICON).width() + 6.0
        });
        button_w = (text + icon + 24.0).max(CARD_BUTTON_MIN_W);
    }
    h += CARD_PAD + CARD_INSET;
    RowMetrics {
        height: h,
        button_w,
        segments: None,
    }
}

/// A menu over whatever was clicked: the rows, the anchor, and the pointer's
/// row. What a row *does* is the host's business.
#[derive(Clone)]
pub struct Menu<T: MenuItem> {
    /// Where the press landed, in window space. The menu opens there.
    anchor: (f32, f32),
    /// Which of its corners that point is.
    align: Anchor,
    /// Which row the pointer is over, if any. Tracked whether or not the row
    /// is enabled; drawing and acting gate on `enabled` separately.
    pub hover: Option<usize>,
    /// Which control of which row the pointer is over — a stepper row's own
    /// hover, kept apart from [`hover`](Self::hover) because they are different
    /// shapes: a row lights the full width, a control lights its own square.
    pub control_hover: Option<(usize, usize)>,
    /// Measured from the items at open time. See [`measure_width`].
    width: f32,
    /// Whether rows draw their leading icon/brand/swatch slot. Text-only
    /// contextual menus set this `false` so every label aligns on one left
    /// rail without hiding shared item metadata from other menus.
    show_icons: bool,
    /// Shared leading visual column width (`0.0` when text-only or no row has
    /// a leading icon/brand/swatch/reserved slot).
    lead_slot: f32,
    /// Shared leading gutter width (`lead_slot + gap`) reserved ahead of every
    /// row's label in an iconized menu so labels never staircase.
    lead_gutter: f32,
    /// Fixed when the menu opened — see the module docs.
    items: Vec<T>,
    /// One per item, in step with `items`. See [`RowMetrics`].
    rows: Vec<RowMetrics>,
}

impl<T: MenuItem> Menu<T> {
    /// A menu hanging down-and-right from the point, for a right-click.
    pub fn new(engine: &mut TextEngine, anchor: (f32, f32), items: Vec<T>) -> Self {
        Self::aligned(engine, anchor, items, Anchor::Cursor)
    }

    /// ...with the corner said out loud. What a `…` button uses.
    pub fn aligned(
        engine: &mut TextEngine,
        anchor: (f32, f32),
        items: Vec<T>,
        align: Anchor,
    ) -> Self {
        Self::build(engine, anchor, items, align, true)
    }

    /// A text-only menu: leading icons, brand marks, swatches and reserved
    /// lead slots are omitted from both measurement and painting so every row
    /// starts on one clean vertical rail. Right-hand shortcuts, submenu carets
    /// and toggle checks remain intact.
    pub fn text_only(
        engine: &mut TextEngine,
        anchor: (f32, f32),
        items: Vec<T>,
        align: Anchor,
    ) -> Self {
        Self::build(engine, anchor, items, align, false)
    }

    fn build(
        engine: &mut TextEngine,
        anchor: (f32, f32),
        items: Vec<T>,
        align: Anchor,
        show_icons: bool,
    ) -> Self {
        // Measured now, for the reason the items are fixed now: the panel
        // must not resize under the pointer because something else changed.
        let (lead_slot, lead_gutter) = lead_metrics(engine, &items, show_icons);
        let width = measure_width_for(engine, &items, show_icons);
        let rows = measure_rows(engine, &items, width);
        Self {
            anchor,
            align,
            hover: None,
            control_hover: None,
            width,
            show_icons,
            lead_slot,
            lead_gutter,
            items,
            rows,
        }
    }

    /// A flyout beside its parent row: **prefer the right**, fall back left,
    /// with the row tops lined up so the pointer's horizontal handoff never
    /// crosses another parent row.
    pub fn as_submenu(
        engine: &mut TextEngine,
        parent: Rect,
        items: Vec<T>,
        viewport: (f32, f32),
    ) -> Self {
        Self::build_submenu(engine, parent, items, viewport, true)
    }

    /// A text-only flyout beside its parent row — see [`Self::text_only`] and
    /// [`Self::as_submenu`].
    pub fn as_submenu_text_only(
        engine: &mut TextEngine,
        parent: Rect,
        items: Vec<T>,
        viewport: (f32, f32),
    ) -> Self {
        Self::build_submenu(engine, parent, items, viewport, false)
    }

    fn build_submenu(
        engine: &mut TextEngine,
        parent: Rect,
        items: Vec<T>,
        viewport: (f32, f32),
        show_icons: bool,
    ) -> Self {
        let (lead_slot, lead_gutter) = lead_metrics(engine, &items, show_icons);
        let width = measure_width_for(engine, &items, show_icons);
        let rows = measure_rows(engine, &items, width);
        let right_x = parent.x + parent.w;
        let fits_right = right_x + width <= viewport.0 - EDGE_MARGIN;
        let (anchor, align) = if fits_right {
            ((right_x, parent.y), Anchor::Cursor)
        } else {
            ((parent.x, parent.y), Anchor::ButtonRight)
        };
        Self {
            anchor,
            align,
            hover: None,
            control_hover: None,
            width,
            show_icons,
            lead_slot,
            lead_gutter,
            items,
            rows,
        }
    }

    /// The same menu at a width somebody else measured.
    ///
    /// For tests, and it is what keeps this widget's geometry testable
    /// **without a font**: everything below the width — the clamp, the row
    /// arithmetic, the hit test — is arithmetic, and making all of it wait on
    /// a `TextEngine` to answer one question would be the wrong trade. Public
    /// rather than `cfg(test)` because the hosts' test suites live in their
    /// own crates, where this crate's `cfg(test)` never fires.
    pub fn at_width(anchor: (f32, f32), items: Vec<T>, align: Anchor, width: f32) -> Self {
        let (lead_slot, lead_gutter) = lead_metrics_fallback(&items, true);
        let rows = fallback_rows(&items);
        Self {
            anchor,
            align,
            hover: None,
            control_hover: None,
            width,
            show_icons: true,
            lead_slot,
            lead_gutter,
            items,
            rows,
        }
    }

    /// Whether this menu draws leading icons (false for [`Self::text_only`]
    /// and [`Self::as_submenu_text_only`]).
    pub fn shows_icons(&self) -> bool {
        self.show_icons
    }

    /// The shared leading gutter width reserved ahead of every row's label
    /// (`0.0` when text-only or when no row carries a leading visual).
    pub fn lead_gutter(&self) -> f32 {
        self.lead_gutter
    }

    /// Where this menu was anchored. For tests — the point of an anchor is
    /// where the panel lands, which `panel` already answers; this exists so a
    /// test can say *which button asked* without also asserting the clamping.
    pub fn anchor_for_test(&self) -> (f32, f32) {
        self.anchor
    }

    /// Move an open menu to a new anchor point.
    ///
    /// **The one thing that legitimately changes a live menu**, and it is
    /// geometry rather than rows: display zoom divides the viewport the anchor
    /// was captured in, so the button a menu hangs from moves while the point
    /// does not. A menu with a zoom stepper in it makes that happen on every
    /// press, which is what this is for. The rows and the measured width are
    /// untouched — text lays out in logical units, which zoom does not move.
    pub fn set_anchor(&mut self, anchor: (f32, f32)) {
        self.anchor = anchor;
    }

    pub fn items(&self) -> &[T] {
        &self.items
    }

    /// The rows, mutable, for the one change an open menu may see: a toggle
    /// row's `checked` answer after it was chosen and the menu stayed open.
    pub fn items_mut(&mut self) -> &mut [T] {
        &mut self.items
    }

    /// The panel's height: a `PAD` above and below the row band. Summed from
    /// the rows rather than multiplied, because they are not all one height.
    pub fn height(&self) -> f32 {
        PAD * 2.0
            + (0..self.items.len())
                .map(|i| self.row_height(i))
                .sum::<f32>()
    }

    /// Row `i`'s height: measured for a card, the item's own otherwise.
    fn row_height(&self, i: usize) -> f32 {
        match self.rows.get(i) {
            Some(m) => m.height,
            None => self.items.get(i).map_or(ITEM_H, MenuItem::height),
        }
    }

    /// The card's panel inside row `i`, inset from the row's edges; `None`
    /// for a row that is not a card.
    pub fn card_rect(&self, viewport: (f32, f32), i: usize) -> Option<Rect> {
        self.items.get(i)?.card()?;
        let r = self.item_rect(viewport, i);
        Some(Rect::new(
            r.x + CARD_INSET,
            r.y + CARD_INSET,
            (r.w - CARD_INSET * 2.0).max(0.0),
            (r.h - CARD_INSET * 2.0).max(0.0),
        ))
    }

    /// The button at card `i`'s foot — its one control.
    fn card_button_rect(&self, viewport: (f32, f32), i: usize) -> Option<Rect> {
        let card = self.items.get(i)?.card()?;
        card.button.as_ref()?;
        let r = self.card_rect(viewport, i)?;
        let w = self.rows.get(i).map_or(CARD_BUTTON_MIN_W, |m| m.button_w);
        Some(Rect::new(
            r.x + CARD_PAD,
            r.y + r.h - CARD_PAD - CARD_BUTTON_H,
            w,
            CARD_BUTTON_H,
        ))
    }

    /// Where the menu sits in window space — anchored at the press, then
    /// shifted back inside the viewport when it would overflow an edge.
    pub fn panel(&self, viewport: (f32, f32)) -> Rect {
        let h = self.height();
        let mut x = match self.align {
            Anchor::Cursor | Anchor::Button { .. } => self.anchor.0,
            // The point is the menu's right edge, so it hangs back under the
            // button rather than out past it.
            Anchor::ButtonRight => self.anchor.0 - self.width,
            Anchor::Centre => self.anchor.0 - self.width * 0.5,
        };
        let mut y = match self.align {
            Anchor::Centre => self.anchor.1 - h * 0.5,
            Anchor::Button { height } => {
                let under = self.anchor.1 + height + BUTTON_GAP;
                let over = self.anchor.1 - BUTTON_GAP - h;
                if under + h > viewport.1 - EDGE_MARGIN && over >= EDGE_MARGIN {
                    over
                } else {
                    under
                }
            }
            _ => self.anchor.1,
        };
        if x + self.width > viewport.0 - EDGE_MARGIN {
            x = (viewport.0 - EDGE_MARGIN - self.width).max(EDGE_MARGIN);
        }
        x = x.max(EDGE_MARGIN);
        if y + h > viewport.1 - EDGE_MARGIN {
            y = (viewport.1 - EDGE_MARGIN - h).max(EDGE_MARGIN);
        }
        Rect::new(x, y, self.width, h)
    }

    /// The row rectangle for `item`, in window space.
    ///
    /// Walks the rows, because a divider is shorter than an item. This is the
    /// only place that arithmetic exists — hit-testing and drawing both come
    /// here, so a divider added to one list cannot shift the other's targets.
    pub fn item_rect(&self, viewport: (f32, f32), item: usize) -> Rect {
        let p = self.panel(viewport);
        let mut y = p.y + PAD;
        for earlier in 0..item.min(self.items.len()) {
            y += self.row_height(earlier);
        }
        Rect::new(p.x, y, p.w, self.row_height(item))
    }

    /// **Where row `item`'s reserved square is** ([`MenuItem::reserved_lead`]),
    /// for the host to paint into after [`Menu::draw`]. `None` for a row
    /// that reserves none or leads with something of the menu's own.
    pub fn lead_rect(&self, viewport: (f32, f32), item: usize) -> Option<Rect> {
        if !self.show_icons {
            return None;
        }
        let row = self.items.get(item)?;
        let side = row.reserved_lead();
        if side <= 0.0
            || leading(row).is_some()
            || row.brand_icon().is_some()
            || row.swatch().is_some()
        {
            return None;
        }
        let r = self.item_rect(viewport, item);
        let x = r.x
            + row_pad(row)
            + row.indent() as f32 * INDENT
            + (self.lead_slot - side).max(0.0) * 0.5;
        Some(Rect::new(x, r.y + (r.h - side) * 0.5, side, side))
    }

    /// Which row sits under `(x, y)`, or `None` if the point is outside the
    /// menu, in its padding band, or on a divider. Whether the row found is
    /// actionable is a separate question (`enabled`).
    pub fn item_at(&self, viewport: (f32, f32), x: f32, y: f32) -> Option<usize> {
        if !self.panel(viewport).contains(x, y) {
            return None;
        }
        (0..self.items.len())
            .find(|&i| self.items[i].selectable() && self.item_rect(viewport, i).contains(x, y))
    }

    /// The rectangle of control `control` on row `item`, in window space.
    ///
    /// The band is laid out **right to left from the row's trailing pad**, the
    /// same edge a chord is aligned to, and each cell takes its own fixed
    /// width. Pure arithmetic, like [`item_rect`](Self::item_rect): the hit
    /// test and the paint both come here, so a target can never be somewhere
    /// the glyph is not.
    pub fn control_rect(&self, viewport: (f32, f32), item: usize, control: usize) -> Option<Rect> {
        let row = self.items.get(item)?;
        let controls = row.controls();
        if control >= controls.len() {
            return None;
        }
        // A card's control is the button at its foot.
        if row.card().is_some() {
            return (control == 0)
                .then(|| self.card_button_rect(viewport, item))
                .flatten();
        }
        let r = self.item_rect(viewport, item);
        if let Some(segments) = self.segmented(viewport, item) {
            return segments.segments.get(control).copied();
        }
        // A row that is nothing but its controls — a strip of buttons — spreads
        // them across its width, each in a cell of its own, rather than
        // packing them into the chord column.
        if row.label().is_empty() {
            let inner_w = (r.w - ROW_PAD_X * 2.0).max(0.0);
            let cell = inner_w / controls.len() as f32;
            return Some(Rect::new(
                r.x + ROW_PAD_X + cell * control as f32,
                r.y,
                cell,
                r.h,
            ));
        }
        let check = if row.checked().is_some() {
            SHORTCUT_GAP + theme::CAPTION_ICON
        } else {
            0.0
        };
        let mut x = r.x + r.w - row_pad(row) - controls_width(&controls) - check;
        for earlier in controls.iter().take(control) {
            x += earlier.width();
        }
        Some(Rect::new(x, r.y, controls[control].width(), r.h))
    }

    fn segmented(&self, viewport: (f32, f32), item: usize) -> Option<crate::Segmented> {
        let controls = self.items.get(item)?.controls();
        let labels = segment_labels(&controls)?;
        let r = self.item_rect(viewport, item);
        let mut layout = self.rows.get(item)?.segments.clone().unwrap_or_else(|| {
            let w = (r.w - ROW_PAD_X * 2.0).max(1.0);
            let cell = (w - crate::Segmented::INSET * 2.0) / labels.len() as f32;
            crate::Segmented {
                bounds: Rect::new(0.0, 0.0, w, crate::Segmented::H),
                segments: (0..labels.len())
                    .map(|i| {
                        Rect::new(
                            crate::Segmented::INSET + cell * i as f32,
                            crate::Segmented::INSET,
                            cell,
                            crate::Segmented::H - crate::Segmented::INSET * 2.0,
                        )
                    })
                    .collect(),
            }
        });
        let x = if self.items[item].label().is_empty() {
            r.x + (r.w - layout.bounds.w) * 0.5
        } else {
            r.x + r.w - row_pad(&self.items[item]) - layout.bounds.w
        };
        let y = r.y + (r.h - layout.bounds.h) * 0.5;
        layout.bounds.x += x;
        layout.bounds.y += y;
        for cell in &mut layout.segments {
            cell.x += x;
            cell.y += y;
        }
        Some(layout)
    }

    /// Which control of which row sits under `(x, y)`.
    ///
    /// **Answers for a dimmed button too.** The caller needs to know the press
    /// landed on the stepper at all — a `−` at 50% must swallow the press and
    /// leave the menu up, not read as a click on the panel and dismiss it.
    /// Whether it *does* anything is [`Control::Button::enabled`], which the
    /// caller already has to consult.
    pub fn control_at(&self, viewport: (f32, f32), x: f32, y: f32) -> Option<(usize, usize)> {
        if !self.panel(viewport).contains(x, y) {
            return None;
        }
        for i in 0..self.items.len() {
            // The rects come from `control_rect` rather than being walked here:
            // it is the only place the band's arithmetic exists, so a target
            // can never end up somewhere the glyph is not.
            let cells = self.items[i].controls().len();
            for c in 0..cells {
                if self
                    .control_rect(viewport, i, c)
                    .is_some_and(|r| r.contains(x, y))
                {
                    return Some((i, c));
                }
            }
        }
        None
    }

    /// Whether pressing the control under `(x, y)` would do something —
    /// `control_at` narrowed to the buttons that are actually live.
    pub fn pressable_control_at(
        &self,
        viewport: (f32, f32),
        x: f32,
        y: f32,
    ) -> Option<(usize, usize)> {
        let (i, c) = self.control_at(viewport, x, y)?;
        self.items
            .get(i)?
            .controls()
            .get(c)
            .is_some_and(Control::pressable)
            .then_some((i, c))
    }

    /// Step the highlight, skipping dividers and disabled rows, wrapping at
    /// either end and starting from whichever end you arrived from.
    pub fn step(&mut self, enabled: &[bool], delta: isize) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        let usable = |i: usize| self.items[i].selectable() && *enabled.get(i).unwrap_or(&false);
        let start = match self.hover {
            Some(i) => i as isize,
            None if delta > 0 => -1,
            None => n as isize,
        };
        for step in 1..=n as isize {
            let i = (start + delta * step).rem_euclid(n as isize) as usize;
            if usable(i) {
                self.hover = Some(i);
                return;
            }
        }
    }

    /// A hint beside a dimmed row, saying why it cannot be chosen. Drawn only
    /// for the row under the pointer, and only when there is a reason worth
    /// giving.
    fn draw_disabled_hint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
        enabled: &[bool],
        association: &KoruMenuInspection<'_>,
    ) {
        let Some(i) = self.hover.filter(|&i| enabled.get(i) == Some(&false)) else {
            return;
        };
        let Some(why) = self.items.get(i).and_then(MenuItem::disabled_reason) else {
            return;
        };
        let p = theme::p();
        let r = self.item_rect(viewport, i);
        let label = engine.simple_layout(&why, theme::role::hint());
        let pad = 7.0;
        let (w, h) = (label.width() + pad * 2.0, label.height() + pad * 2.0);
        // To the left of the menu, so it does not cover the rows below the one
        // it is about; flipped to the right when there is no room.
        let x = if r.x - 6.0 - w >= 4.0 {
            r.x - 6.0 - w
        } else {
            (r.x + r.w + 6.0).min((viewport.0 - w - 4.0).max(4.0))
        };
        let y = (r.y + (r.h - h) * 0.5).clamp(4.0, (viewport.1 - h - 4.0).max(4.0));
        let _inspection = inspection::disabled_hint(root, Rect::new(x, y, w, h), i, association);
        scene::floating_panel(scene, root, x, y, w, h, &scene::Panel::tooltip(6.0));
        crate::typography::line(
            "Disabled reason",
            scene,
            root,
            &label,
            x + pad,
            y + pad,
            theme::role::hint(),
            "theme::role::hint()",
            p.bubble_fg,
        );
    }

    /// Paint one row's trailing controls: a dim square behind the one under the
    /// pointer, then each glyph centred in its own cell, with the readout
    /// between them in the ordinary text colour.
    ///
    /// A disabled button keeps its cell and draws dim — the range it has run
    /// out of is information, and a control that vanished at 50% would move
    /// the `+` under the pointer mid-press.
    fn draw_controls(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
        item: usize,
    ) {
        if self.items[item].checked().is_some()
            && self.hover != Some(item)
            && !self.control_hover.is_some_and(|(row, _)| row == item)
        {
            return;
        }
        if let Some(segmented) = self.segmented(viewport, item) {
            let controls = self.items[item].controls();
            let labels = segment_labels(&controls).expect("segmented row");
            let selected = controls
                .iter()
                .position(|control| matches!(control, Control::Segment { selected: true, .. }));
            let hovered = self
                .control_hover
                .filter(|(row, _)| *row == item)
                .map(|(_, cell)| cell);
            segmented.draw(scene, root, engine, &labels, selected, hovered, 1.0);
            return;
        }
        let pal = theme::p();
        let has_plate = self.items[item].controls_plate();
        if has_plate {
            let cells: Vec<_> = self.items[item]
                .controls()
                .iter()
                .enumerate()
                .filter(|(_, c)| !matches!(c, Control::Link { .. }))
                .filter_map(|(c, _)| self.control_rect(viewport, item, c))
                .collect();
            if let (Some(first), Some(last)) = (cells.first(), cells.last()) {
                scene::fill(
                    scene,
                    root,
                    pal.chip_bg,
                    &scene::rrect(
                        first.x,
                        first.y + 4.0,
                        last.x + last.w - first.x,
                        (first.h - 8.0).max(0.0),
                        6.0,
                    ),
                );
            }
        }
        for (c, control) in self.items[item].controls().iter().enumerate() {
            let Some(cell) = self.control_rect(viewport, item, c) else {
                continue;
            };
            let _inspection = inspection::control(
                root,
                cell,
                control,
                c,
                self.control_hover == Some((item, c)),
            );
            match control {
                Control::Button { glyph, enabled } => {
                    if *enabled && self.control_hover == Some((item, c)) {
                        // A spread strip's cell can be wider than a button; the
                        // square stays a button's width, centred on its glyph.
                        // Inside a plated control (e.g. the zoom stepper), match
                        // the plate's vertical inset and radius so the hover
                        // never overflows its container.
                        let hw = cell.w.min(CONTROL_W);
                        let (inset_y, radius) = if has_plate { (4.0, 6.0) } else { (2.0, 5.0) };
                        scene::fill(
                            scene,
                            root,
                            pal.hover_tint,
                            &scene::rrect(
                                cell.x + (cell.w - hw) * 0.5,
                                cell.y + inset_y,
                                hw,
                                (cell.h - inset_y * 2.0).max(0.0),
                                radius,
                            ),
                        );
                    }
                    let icon = engine.icon_layout(*glyph, row_icon(&self.items[item]));
                    scene::draw_layout(
                        scene,
                        root,
                        &icon,
                        cell.x + (cell.w - icon.width()) * 0.5,
                        scene::centre_y_in(&icon, cell),
                        Some(if *enabled { pal.text } else { pal.text_dim }),
                    );
                }
                Control::Readout(value) => {
                    let label = engine.simple_layout(value, theme::role::row());
                    let y = crate::typography::control_label_y(engine, cell);
                    crate::typography::line(
                        "Control value",
                        scene,
                        root,
                        &label,
                        cell.x + (cell.w - label.width()) * 0.5,
                        y,
                        theme::role::row(),
                        "theme::role::row()",
                        pal.text,
                    );
                }
                Control::Segment { .. } => {}
                Control::Toggle { on } => {
                    crate::Toggle::new(*on).draw(
                        scene,
                        root,
                        engine,
                        cell,
                        false,
                        self.control_hover == Some((item, c)),
                        false,
                    );
                }
                Control::Link { label, visible } => {
                    if *visible {
                        let label = engine.elided_in(
                            label,
                            theme::role::hint(),
                            theme::ui_stack(),
                            (cell.w - 8.0).max(0.0),
                        );
                        let label = engine.simple_layout(&label, theme::role::hint());
                        let y = crate::typography::control_label_y_for(
                            engine,
                            cell,
                            theme::role::hint(),
                        );
                        scene::draw_layout(
                            scene,
                            root,
                            &label,
                            cell.x + (cell.w - label.width()) * 0.5,
                            y,
                            Some(pal.accent),
                        );
                    }
                }
            }
        }
    }

    /// Paint a card row: an inset panel — lit a shade while the row is hovered,
    /// the way a plain row is — with the badge chip and the date on its first
    /// line and a `›` at the line's end, the title and body wrapped under
    /// them, and the button at its foot. The button is the row's one control
    /// and draws from [`Menu::control_rect`], so the press and the paint agree.
    #[allow(clippy::too_many_arguments)]
    fn draw_card(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
        i: usize,
        card: &MenuCard,
        on: bool,
    ) {
        let pal = theme::p();
        let Some(r) = self.card_rect(viewport, i) else {
            return;
        };
        let hovered = self.hover == Some(i) && on;
        let _inspection = inspection::card(root, r, card, i, hovered);
        scene::fill(
            scene,
            root,
            if hovered { pal.hover_tint } else { pal.chip_bg },
            &scene::rrect(r.x, r.y, r.w, r.h, CARD_RADIUS),
        );
        scene::stroke(
            scene,
            root,
            pal.panel_border,
            1.0,
            &scene::rrect(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0, CARD_RADIUS),
        );
        let text = if on { pal.text } else { pal.text_dim };
        let inner_x = r.x + CARD_PAD;
        let inner_w = card_inner_w(self.width);
        let mut y = r.y + CARD_PAD;
        // The badge chip, the date beside it, the › at the far end.
        let badge = engine.simple_layout(&card.badge, theme::role::hint());
        let badge_w = badge.width() + 12.0;
        scene::fill(
            scene,
            root,
            pal.panel_bg,
            &scene::rrect(inner_x, y, badge_w, CARD_BADGE_H, 4.0),
        );
        crate::typography::line(
            "Card badge",
            scene,
            root,
            &badge,
            inner_x + 6.0,
            y + (CARD_BADGE_H - scene::first_line_height(&badge)) * 0.5,
            theme::role::hint(),
            "theme::role::hint()",
            pal.accent,
        );
        if !card.date.is_empty() {
            let date = engine.simple_layout(&card.date, theme::role::meta());
            crate::typography::line(
                "Card date",
                scene,
                root,
                &date,
                inner_x + badge_w + 8.0,
                y + (CARD_BADGE_H - scene::first_line_height(&date)) * 0.5,
                theme::role::meta(),
                "theme::role::meta()",
                pal.text_dim,
            );
        }
        let caret = engine.icon_layout(koru_draw::icons::CARET_RIGHT, theme::CAPTION_ICON);
        scene::draw_layout(
            scene,
            root,
            &caret,
            r.x + r.w - CARD_PAD - caret.width(),
            y + (CARD_BADGE_H - caret.height()) * 0.5,
            Some(pal.text_dim),
        );
        y += CARD_BADGE_H;
        if !card.title.is_empty() {
            y += CARD_GAP;
            let title =
                engine.simple_layout_wrapped(&card.title, theme::role::section_heading(), inner_w);
            scene::draw_layout(scene, root, &title, inner_x, y, Some(text));
            y += title.height();
        }
        if !card.body.is_empty() {
            y += CARD_GAP * 0.5;
            let body = engine.simple_layout_wrapped(&card.body, theme::role::row(), inner_w);
            scene::draw_layout(scene, root, &body, inner_x, y, Some(pal.text_dim));
        }
        let Some((label, enabled)) = &card.button else {
            return;
        };
        let Some(b) = self.card_button_rect(viewport, i) else {
            return;
        };
        let glyph = self.items[i].controls().first().and_then(|c| match c {
            Control::Button { glyph, .. } => Some(*glyph),
            _ => None,
        });
        let lit = *enabled && self.control_hover == Some((i, 0));
        let _button = inspection::control(
            root,
            b,
            &Control::Button {
                glyph: glyph.unwrap_or(' '),
                enabled: *enabled,
            },
            0,
            lit,
        );
        let (fill, ink) = if *enabled {
            (pal.accent, pal.on_accent)
        } else {
            (pal.hover_tint, pal.text_dim)
        };
        scene::fill(scene, root, fill, &scene::rrect(b.x, b.y, b.w, b.h, 6.0));
        if lit {
            scene::fill(
                scene,
                root,
                pal.hover_tint,
                &scene::rrect(b.x, b.y, b.w, b.h, 6.0),
            );
        }
        let label = engine.simple_layout(label, theme::role::row());
        let icon = glyph.map(|g| engine.icon_layout(g, theme::CAPTION_ICON));
        let icon_w = icon.as_ref().map_or(0.0, |l| l.width() + 6.0);
        let mut x = b.x + (b.w - label.width() - icon_w) * 0.5;
        if let Some(icon) = &icon {
            scene::draw_layout(
                scene,
                root,
                icon,
                x,
                b.y + (b.h - icon.height()) * 0.5,
                Some(ink),
            );
            x += icon_w;
        }
        crate::typography::line(
            "Card button",
            scene,
            root,
            &label,
            x,
            b.y + (b.h - scene::first_line_height(&label)) * 0.5,
            theme::role::row(),
            "theme::role::row()",
            ink,
        );
    }

    /// Paint the menu. `enabled[i]` is whether row `i` may be chosen; a
    /// disabled row is drawn dimmed and shows no hover, the way a toolbar
    /// button that would do nothing is dimmed rather than hidden.
    pub fn draw(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
        enabled: &[bool],
    ) {
        self.draw_with_inspection(
            scene,
            root,
            engine,
            viewport,
            enabled,
            KoruMenuInspection::default(),
        );
    }

    /// The ordinary painter with optional host-owned occurrence evidence.
    /// Associations describe existing identities; they never publish native
    /// accessibility nodes or retain the host callback beyond this draw.
    pub fn draw_with_inspection(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
        enabled: &[bool],
        association: KoruMenuInspection<'_>,
    ) {
        let p = self.panel(viewport);
        let pal = theme::p();
        let inspection = inspection::menu(root, p, self.align, self.show_icons, &association);

        // Shadow, body, border — the recipe every floating surface shares, and
        // it lives in `scene` rather than here because two panels open at once
        // wearing different shadows is worse than either alone.
        scene::floating_panel(
            scene,
            root,
            p.x,
            p.y,
            p.w,
            p.h,
            &scene::Panel::popover(RADIUS),
        );

        for (i, item) in self.items.iter().enumerate() {
            let r = self.item_rect(viewport, i);
            let _inspection = inspection::row(
                root,
                r,
                item,
                i,
                enabled.get(i).copied().unwrap_or(false),
                self.hover == Some(i),
                self.show_icons,
                &association,
            );
            if item.divider() {
                MenuDivider::draw(
                    scene,
                    root,
                    Rect::new(r.x + PAD, r.y, (r.w - PAD * 2.0).max(0.0), r.h),
                );
                continue;
            }
            let on = enabled.get(i).copied().unwrap_or(false);
            if item.footer() {
                scene::fill(
                    scene,
                    root,
                    pal.hover_tint,
                    &scene::rrect(p.x + 1.0, r.y, p.w - 2.0, r.h + PAD - 1.0, RADIUS),
                );
                scene.stroke(
                    &vello::kurbo::Stroke::new(theme::BORDER_W).with_dashes(0.0, [2.0, 3.0]),
                    root,
                    pal.panel_border,
                    None,
                    &vello::kurbo::Line::new(
                        (f64::from(r.x + ROW_PAD_X), f64::from(r.y)),
                        (f64::from(r.x + r.w - ROW_PAD_X), f64::from(r.y)),
                    ),
                );
            }
            if let Some(card) = item.card() {
                self.draw_card(scene, root, engine, viewport, i, &card, on);
                continue;
            }
            if self.hover == Some(i) && on {
                let inset = PAD;
                let radius = ActionRow::RADIUS.px(theme::Profile::Desktop, r.w, r.h);
                scene::fill(
                    scene,
                    root,
                    pal.hover_tint,
                    &scene::rrect(p.x + inset, r.y, p.w - inset * 2.0, r.h, radius),
                );
            }
            let label = label_layout(engine, item);
            let colour = match (on, item.destructive()) {
                (false, _) => pal.text_dim,
                (true, true) => pal.close_hover,
                (true, false) => pal.text,
            };
            let pad = row_pad(item);
            // Every row in an iconized menu aligns its label past the shared
            // `lead_gutter` so mixed rows never staircase. Text-only menus
            // omit all leading visuals (`lead_gutter == 0.0`) and align labels
            // directly on `p.x + pad`.
            let lead_x = p.x + pad + item.indent() as f32 * INDENT;
            let text_x = if self.show_icons && self.lead_gutter > 0.0 {
                if leading(item).is_none()
                    && item.brand_icon().is_none()
                    && let Some(token) = item.swatch()
                {
                    // The rail's swatch, at the row's scale and the same accent
                    // token: the square in the sidebar and the square in the
                    // picker are one list.
                    let fill = token
                        .and_then(theme::accent_tone)
                        .map(|tone| tone.swatch)
                        .unwrap_or(pal.text_dim);
                    let sx = lead_x + (self.lead_slot - SWATCH).max(0.0) * 0.5;
                    let _swatch = inspection::swatch(
                        root,
                        Rect::new(sx, r.y + (r.h - SWATCH) * 0.5, SWATCH, SWATCH),
                        token,
                    );
                    scene::fill(
                        scene,
                        root,
                        fill,
                        &scene::rrect(
                            sx,
                            r.y + (r.h - SWATCH) * 0.5,
                            SWATCH,
                            SWATCH,
                            SWATCH * 0.25,
                        ),
                    );
                } else if let Some(brand) = item.brand_icon() {
                    let side = row_icon(item);
                    let bx = lead_x + (self.lead_slot - side).max(0.0) * 0.5;
                    let _brand = inspection::brand(
                        root,
                        Rect::new(bx, r.y + (r.h - side) * 0.5, side, side),
                        brand,
                    );
                    scene::draw_brand_icon(
                        scene,
                        root,
                        Rect::new(bx, r.y + (r.h - side) * 0.5, side, side),
                        colour,
                        brand,
                    );
                } else if let Some(glyph) = leading(item) {
                    let icon = if item.filled_icon() {
                        engine.icon_layout_filled(glyph, row_icon(item))
                    } else {
                        engine.icon_layout(glyph, row_icon(item))
                    };
                    let icon_ink = item.icon_accent().and_then(theme::accent_tone).map_or(
                        if on && item.destructive() {
                            pal.close_hover
                        } else {
                            pal.text_dim
                        },
                        |tone| tone.swatch,
                    );
                    let ix = lead_x + (self.lead_slot - icon.width()).max(0.0) * 0.5;
                    scene::draw_layout(
                        scene,
                        root,
                        &icon,
                        ix,
                        scene::centre_y_in(&icon, r),
                        Some(icon_ink),
                    );
                }
                lead_x + self.lead_gutter
            } else {
                lead_x
            };
            // **A label past the menu's ceiling ends in an ellipsis inside
            // its row** — a chat named after its first message, a document's
            // long title — rather than running out of the panel.
            let mut room = p.x + p.w - pad - trailing_width(engine, item) - text_x;
            let control_width = self
                .segmented(viewport, i)
                .map_or_else(|| controls_width(&item.controls()), |s| s.bounds.w);
            if control_width > 0.0 {
                room -= control_width + 8.0;
            }
            if item.unread() {
                room -= SHORTCUT_GAP + UNREAD_DOT;
            }
            let label = if label.width() > room {
                let stack = item.font_stack().unwrap_or_else(theme::ui_stack);
                let cut = engine.elided_in(item.label().as_ref(), theme::role::row(), stack, room);
                engine.simple_layout_in(&cut, theme::role::row(), stack)
            } else {
                label
            };
            let label_y = crate::typography::control_label_y(engine, r);
            crate::typography::line(
                "Menu label",
                scene,
                root,
                &label,
                text_x,
                label_y,
                theme::role::row(),
                "theme::role::row()",
                colour,
            );
            // Underline the letter a plain key chooses, so the mnemonic is
            // visible where the label is. Only for rows short enough that the
            // letter survives — a mnemonic row's label always is.
            if let Some(mnemonic) = item.mnemonic()
                && let Some(needle) = mnemonic.to_lowercase().next()
                && let Some(idx) = item.label().to_lowercase().find(needle)
            {
                let text = item.label();
                let prefix_w = engine
                    .simple_layout(&text[..idx], theme::role::row())
                    .width();
                let letter = text[idx..].chars().next().unwrap_or(' ');
                let letter_w = engine
                    .simple_layout(&letter.to_string(), theme::role::row())
                    .width();
                let baseline = label.lines().next().map_or(0.0, |l| l.metrics().baseline);
                let underline_y = label_y + baseline + 1.5;
                scene::fill(
                    scene,
                    root,
                    colour,
                    &scene::rect(text_x + prefix_w, underline_y, letter_w, 1.0),
                );
            }
            // **A toggle's check, at the far right** — drawn only while set,
            // in a lane reserved either way, so toggling moves nothing. A
            // chord, `›` or trailing glyph the row also has sits just left
            // of the lane.
            let check_w = check_lane(engine, item);
            if item.checked() == Some(true) {
                let check = engine.icon_layout(koru_draw::icons::CHECK, theme::CAPTION_ICON);
                scene::draw_layout(
                    scene,
                    root,
                    &check,
                    p.x + p.w - check.width() - pad,
                    scene::centre_y_in(&check, r),
                    Some(colour),
                );
            }
            let end = p.x + p.w
                - pad
                - check_w
                - if control_width > 0.0 {
                    control_width + 8.0
                } else {
                    0.0
                };
            // A submenu can show the current choice beside its caret.
            let has_submenu = item.has_submenu();
            let end = if has_submenu {
                let caret = engine.icon_layout(koru_draw::icons::CARET_RIGHT, theme::CAPTION_ICON);
                scene::draw_layout(
                    scene,
                    root,
                    &caret,
                    end - caret.width(),
                    scene::centre_y_in(&caret, r),
                    Some(colour),
                );
                end - caret.width() - ROW_PAD_X
            } else {
                end
            };
            if let Some(chord) = item.shortcut() {
                let hint = match item.font_stack() {
                    Some(stack) => engine.simple_layout_in(&chord, theme::role::hint(), stack),
                    None => engine.simple_layout(&chord, theme::role::hint()),
                };
                let hint_y = crate::typography::control_label_y_for(engine, r, theme::role::hint());
                crate::typography::line(
                    "Menu shortcut",
                    scene,
                    root,
                    &hint,
                    end - hint.width(),
                    hint_y,
                    theme::role::hint(),
                    "theme::role::hint()",
                    pal.text_dim,
                );
            } else if !has_submenu && let Some(glyph) = item.trailing_icon() {
                // Where a chord would be, and as quiet as one: the row leaves
                // the app, and the glyph says so without shouting.
                let icon = engine.icon_layout(glyph, theme::CAPTION_ICON);
                scene::draw_layout(
                    scene,
                    root,
                    &icon,
                    end - icon.width(),
                    scene::centre_y_in(&icon, r),
                    Some(pal.text_dim),
                );
            }
            if item.unread() {
                scene::fill(
                    scene,
                    root,
                    pal.accent,
                    &scene::circle(
                        p.x + p.w - pad - UNREAD_DOT * 0.5,
                        r.y + r.h * 0.5,
                        UNREAD_DOT * 0.5,
                    ),
                );
            }
            self.draw_controls(scene, root, engine, viewport, i);
        }
        // This independently clamped explanation is a sibling surface. Its
        // logical owner is the disabled row, not the last painted descendant.
        drop(inspection);
        self.draw_disabled_hint(scene, root, engine, viewport, enabled, &association);
    }
}

#[cfg(test)]
mod tests;
