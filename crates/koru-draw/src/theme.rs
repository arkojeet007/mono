// SPDX-License-Identifier: MPL-2.0

//! Palettes, metrics, and the static data the pickers offer.
//!
//! Colours live behind [`p()`] rather than in consts, so light and dark are one
//! code path. The active mode is a process-wide atomic: a single-window
//! prototype gains nothing from threading a `&Palette` through every draw call,
//! and this keeps call sites reading as `p().text`.
//!
//! Switching mode has to invalidate every task layout, because
//! `layout::build_task` bakes brushes into the parley layout.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, Ordering};

use parley::BoundingBox;
use peniko::Color;
use vello::kurbo::Rect;

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb8(r, g, b)
}

/// Authored chat bubbles keep their black/white contrast in every app theme.
pub fn chat_user_colors() -> (Color, Color) {
    (rgb(0, 0, 0), rgb(255, 255, 255))
}

/// Fixed colors for the acquisition-style welcome split and its external
/// Google mark. These are chrome, never document data, and deliberately do not
/// become palette fields: the dark introduction panel and provider trademark
/// keep their identity in either application theme.
pub fn welcome_sidebar_colors() -> (Color, Color, Color, Color) {
    (
        rgb(0x29, 0x28, 0x25),
        rgb(0xFA, 0xFA, 0xF9),
        rgb(0xBC, 0xBB, 0xB7),
        rgb(0x20, 0x92, 0x9E),
    )
}

/// Google's four fixed brand colors, in blue/red/yellow/green order.
pub fn google_brand_colors() -> [Color; 4] {
    [
        rgb(0x42, 0x85, 0xF4),
        rgb(0xEA, 0x43, 0x35),
        rgb(0xFB, 0xBC, 0x05),
        rgb(0x34, 0xA8, 0x53),
    ]
}

/// parley's `Brush` is a blanket marker trait over `Clone + PartialEq + Default
/// + Debug`, and `peniko::Color` is not `Default` — so the brush parley carries
/// through layouts is this newtype, unwrapped again at draw time.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct Brush(pub Color);

impl Default for Brush {
    fn default() -> Self {
        Self(p().text)
    }
}

impl From<Color> for Brush {
    fn from(c: Color) -> Self {
        Self(c)
    }
}

// ---------------------------------------------------------------- palettes

/// Fill, border, and label colour for one pill kind.
#[derive(Clone)]
pub struct PillPalette {
    pub bg: Color,
    pub border: Color,
    pub fg: Color,
}

/// One accent tone: what a `koru.color` token looks like **in this theme**.
///
/// `fill` tints a chip's background, `ink` is legible text on that fill, and
/// `swatch` is the saturated dot the color picker and the color chip draw.
/// Nine per theme, tuned by hand — never a mechanical inversion of the other
/// theme's set, which is how a legible light accent becomes an unreadable
/// dark one.
#[derive(Clone)]
pub struct AccentTone {
    pub fill: Color,
    pub ink: Color,
    pub swatch: Color,
}

/// The stable `AccentColor` storage tokens, in the order
/// [`Palette::accents`] holds their tones. `koru-draw` names no node model,
/// so the token strings are repeated here; `accent_tone` is the one lookup.
pub const ACCENT_TOKENS: [&str; 9] = [
    "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink", "gray",
];

/// The tone behind an `AccentColor` storage token, in the current theme.
/// `None` for a token from a newer build's palette — the caller draws the
/// untinted default rather than guessing.
pub fn accent_tone(token: &str) -> Option<&'static AccentTone> {
    let i = ACCENT_TOKENS.iter().position(|t| *t == token)?;
    Some(&p().accents[i])
}

#[derive(Clone)]
pub struct Palette {
    /// The reading surface: the page in Page mode, and the whole viewport in
    /// the pageless modes. User-settable per document — see `ViewState::canvas_bg`.
    pub bg: Color,
    /// The viewport behind the page sheet in Page mode. Unused by the pageless
    /// modes, which fill with [`bg`](Self::bg). A canvas colour rather than a
    /// second use of `status_bg` because the page needs to read as sitting *on*
    /// it, not as a continuation of the status bar.
    pub canvas: Color,
    pub text: Color,
    pub text_dim: Color,
    pub placeholder: Color,
    /// Fallback selection wash when a call site has no caret preference context.
    /// Live text selection uses [`selection_color`], which tracks the caret hue.
    pub selection: Color,
    pub caret: Color,
    pub checkbox: Color,
    pub checkbox_done: Color,
    /// The notch inside a ticked checkbox — must read against `checkbox_done`.
    pub checkbox_mark: Color,

    pub panel_bg: Color,
    pub panel_border: Color,
    /// The outline of a control you press or type into — a secondary
    /// button, a form field. A step stronger than [`panel_border`](Self::panel_border):
    /// a control has to read as a target, where a panel only has to end.
    ///
    /// Darker than the design's `#D9D9D9` on purpose: it is stroked at
    /// [`CONTROL_BORDER_W`] (0.5), which covers only part of a device pixel,
    /// and antialiasing lightens it toward the background. `#BFBFBF` at half
    /// width lands near the design's 1px `#D9D9D9`.
    pub control_border: Color,
    pub panel_shadow: Color,
    /// Whole-block selection, tuned to about 80% of the old contrast against `bg`.
    pub row_selected: Color,
    pub row_hint: Color,
    pub focus_ring: Color,
    /// A chart's categorical fills, in order: a pie's slices wear them round
    /// the circle and in its legend. Eight, cycled past that. Light enough
    /// under `text` in the light theme and deep enough under it in the dark,
    /// so a label placed on a slice reads in either.
    pub chart: [Color; 8],

    /// Status bar band along the bottom edge.
    pub status_bg: Color,
    /// The side panes' own fill: the explore column and the context pane.
    /// White in the light theme, a sheet on the lighter `ground`, so what is
    /// chosen or hovered in it is a grey of its own ink (`row_chosen`,
    /// `hover_tint`) rather than a card.
    pub pane_bg: Color,
    /// Backing for the level-name chip on a group row.
    pub chip_bg: Color,
    /// The window's ground — the title bar, the lane, the rail and the
    /// edge lanes the cards sit on (E57). The default base colour: a user's
    /// chosen one replaces it (`base_fill`), and every hover and active grey
    /// on it is a translucent ink, so they follow either. Barely off white,
    /// so the white panes and pages lift off it on their hairlines alone.
    pub ground: Color,
    /// The tint behind a code block and an inline-code span — one colour so the
    /// two read as the same feature. Chrome only; not a name a document stores.
    pub code_bg: Color,
    pub hover_tint: Color,
    /// The fill a **chosen** sidebar row wears: the open document, a picked
    /// row, the Tasks rail's queue. The text colour at a low alpha, like
    /// `hover_tint` but about half again as strong, so the chosen row stays a
    /// step darker than the one under the pointer on any rail colour.
    pub row_chosen: Color,
    /// The fill the **active tab** wears: the strip's own colour, darkened
    /// by a twentieth in the light themes (black at 5% multiplies whatever is
    /// under it by 0.95), so the tab is a shade of the strip rather than a grey
    /// of its own. Lighter than `hover_tint` on the strip, so a hovered tab
    /// reads darker than the active one.
    pub tab_chosen: Color,
    /// The selection bubble's surface, and the two colours that go on it.
    ///
    /// **The one inverted surface in the app**, and the reason it needed
    /// `Palette` fields of its own when the container and the explore pane each
    /// added none. Every other floating thing is a `panel_bg` sheet the same
    /// shade as the page; the bubble sits *over* the words it is about, a
    /// couple of millimetres from the caret, and a white card there reads as
    /// part of the document. Dark, it reads as an instrument.
    ///
    /// It is dark in **both** themes rather than flipping with them — a light
    /// bubble in dark mode would be the brightest thing on the screen. In dark
    /// mode it is therefore *lighter* than `bg`, which is what separates it
    /// from the page; in light mode it is near-black. `bubble_hover` is the
    /// bubble's own hover tint, because `hover_tint` is the text colour at low
    /// alpha and would vanish against this.
    pub bubble_bg: Color,
    pub bubble_fg: Color,
    /// A second line on a bubble-coloured surface — the link tooltip's "Ctrl+
    /// click to open" under the URL it explains.
    ///
    /// `row_hint` is tuned against `panel_bg` and disappears on this chip, and
    /// `bubble_fg` at low alpha is not the same colour: alpha composites toward
    /// the *surface*, which differs between the two themes, so the two would
    /// drift apart. This is a colour, so it is written down here like the rest.
    pub bubble_dim: Color,
    /// The accent on a bubble-coloured surface: the icon a toast leads with.
    /// `accent` is tuned against the page and is too dark here.
    pub bubble_accent: Color,
    pub bubble_hover: Color,
    pub grip: Color,
    pub grip_active: Color,
    pub drop_indicator: Color,
    /// The overlay scrollbar thumb. A track is deliberately not drawn; the thumb
    /// alone is the affordance. Not a name a document stores — chrome only.
    pub scrollbar_thumb: Color,
    /// Highlight swatches, in the order a picker offers them. Looked up by
    /// *name* — a document stores "yellow", not an RGB value, so the same
    /// highlight stays legible when the theme flips.
    pub highlights: [(&'static str, Color); 4],

    /// Workspace swatches, in the order the picker offers them.
    ///
    /// Named for the same reason [`Palette::highlights`] is, and the reason
    /// matters more here: a workspace's colour is stored in the *profile
    /// document*, which syncs between machines that may not be on the same
    /// theme. A stored `"teal"` is legible on both; a stored `#2F7D75` is a
    /// colour that was chosen against one background and will be seen against
    /// the other.
    ///
    /// Ten rather than four because this is an identity, not an emphasis — the
    /// point is telling one workspace from another at a glance, so the set has
    /// to be large enough that two workspaces rarely collide.
    pub workspace_colors: [(&'static str, Color); 10],

    /// The close button's hover fill and glyph.
    ///
    /// **The same in both palettes, deliberately.** The convention that closing
    /// a window goes red is stronger than any theme, and a tastefully
    /// desaturated dark-mode version of it would only be less recognisable. It
    /// is a field rather than a pair of loose constants so that every colour in
    /// the app has one home and one shape.
    pub close_hover: Color,
    pub close_hover_fg: Color,

    /// The band behind a **notice**: something happened to your work that you
    /// need to know about and can still act on.
    ///
    /// A third register, and it earns a field rather than borrowing one. Red is
    /// *this failed* — the wrong thing to say about a document somebody else
    /// moved while you were typing in it, which is not a failure and not your
    /// mistake. The neutral panel the update banner uses is the other extreme:
    /// it says *when you get a minute*, which is also wrong when the sentence
    /// underneath is "your unsynced changes are still here".
    ///
    /// Warm rather than red, and pale enough that the text on it is ordinary
    /// `text` — a notice you have to squint at is a notice you will dismiss
    /// without reading.
    pub notice_bg: Color,
    /// The hairline under a notice band, and its icon.
    pub notice_fg: Color,

    /// The spelling squiggle — the wavy underline beneath a misspelled word.
    ///
    /// A muted red (spell-check plan D10): red because every editor has taught
    /// readers that shape-plus-colour, muted because a page of prose with three
    /// typos must still read as a page of prose and not as an error report.
    /// Chrome only; nothing a document stores — the underline is derived UI
    /// state that never enters Loro.
    pub spell: Color,

    /// The colour a primary action wears — the one button in a dialog that
    /// means "go ahead". Chrome only; nothing a document stores.
    pub accent: Color,
    /// An agent approval mode that accepts edits or approves safe actions.
    /// This is UI state, never a stored document colour.
    pub success: Color,
    /// Text on top of [`accent`](Self::accent).
    pub on_accent: Color,
    /// A translucent overlay that dims whatever sits behind a modal dialog.
    pub scrim: Color,

    pub document: PillPalette,
    pub contact: PillPalette,
    pub date: PillPalette,
    pub link: PillPalette,
    /// A delegated run. Violet: the fifth hue, chosen because none of the
    /// four already means "work happening somewhere else".
    pub run: PillPalette,

    /// The nine accent tones, in [`ACCENT_TOKENS`] order. Reached through
    /// [`accent_tone`], which is what keeps the index private.
    pub accents: [AccentTone; 9],
}

/// Theme-owned terminal colours. The terminal view resolves semantic and ANSI
/// colours through this type so it never constructs a product colour itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalPalette {
    pub background: Color,
    pub foreground: Color,
    pub cursor: Color,
    pub selection: Color,
    pub ansi: [Color; 16],
}

static LIGHT_TERMINAL: TerminalPalette = TerminalPalette {
    background: rgb(0xFF, 0xFF, 0xFF),
    foreground: rgb(0x00, 0x00, 0x00),
    cursor: rgb(0x00, 0x00, 0x00),
    selection: rgb(0xCF, 0xDD, 0xEE),
    ansi: [
        rgb(0x00, 0x00, 0x00),
        rgb(0x9F, 0x31, 0x2B),
        rgb(0x2F, 0x6B, 0x38),
        rgb(0x6B, 0x60, 0x1F),
        rgb(0x24, 0x5F, 0x9E),
        rgb(0x87, 0x30, 0x5F),
        rgb(0x17, 0x6A, 0x64),
        rgb(0x73, 0x73, 0x73),
        rgb(0x56, 0x56, 0x56),
        rgb(0xB3, 0x3D, 0x35),
        rgb(0x3B, 0x7D, 0x44),
        rgb(0x74, 0x6A, 0x2C),
        rgb(0x2F, 0x6F, 0xB5),
        rgb(0xA8, 0x3C, 0x77),
        rgb(0x1F, 0x7D, 0x75),
        rgb(0x00, 0x00, 0x00),
    ],
};

static DARK_TERMINAL: TerminalPalette = TerminalPalette {
    background: rgb(0x0C, 0x0C, 0x0C),
    foreground: rgb(0xF5, 0xF5, 0xF5),
    cursor: rgb(0xF5, 0xF5, 0xF5),
    selection: rgb(0x2E, 0x44, 0x5C),
    ansi: [
        rgb(0x0C, 0x0C, 0x0C),
        rgb(0xD4, 0x5C, 0x54),
        rgb(0x66, 0xAE, 0x70),
        rgb(0xA6, 0x9B, 0x4F),
        rgb(0x5E, 0x9C, 0xE0),
        rgb(0xD4, 0x6E, 0xA6),
        rgb(0x45, 0xAD, 0xA2),
        rgb(0xC9, 0xC9, 0xC9),
        rgb(0x9E, 0x9E, 0x9E),
        rgb(0xE0, 0x6C, 0x63),
        rgb(0x7F, 0xC4, 0x88),
        rgb(0xC0, 0xB4, 0x5D),
        rgb(0x75, 0xB1, 0xEF),
        rgb(0xE4, 0x85, 0xBA),
        rgb(0x63, 0xC3, 0xB9),
        rgb(0xF5, 0xF5, 0xF5),
    ],
};

/// Neutral greys on a white page.
///
/// They were warm once, tuned against a cream `bg`. With the page white and the
/// text a neutral near-black, a warm grey beside it reads as a yellow cast
/// rather than as warmth, so the whole set moved together.
/// The light table as a constant, so the fixture theme can be derived from
/// it at compile time; [`LIGHT`] is the one the program reads.
const LIGHT_TABLE: Palette = Palette {
    bg: rgb(0xFF, 0xFF, 0xFF),
    canvas: rgb(0xED, 0xEE, 0xF0),
    text: rgb(0x00, 0x00, 0x00),
    // 4.9:1 on a #F6F6F6 pane, past WCAG AA's 4.5:1 for 13 px text. The
    // #8A8A8A it replaces was 3.2:1, and vello's greyscale coverage (no gamma,
    // no contrast boost, stems at fractional x) made that pale grey read as blur.
    text_dim: rgb(0x6B, 0x6B, 0x6B),
    placeholder: rgb(0xAB, 0xAB, 0xAB),
    selection: rgb(0xCF, 0xDD, 0xEE),
    // A separate field that happens to match `text`. It will not follow it —
    // moving one without the other leaves the caret a different colour from the
    // line it sits in.
    caret: rgb(0x00, 0x00, 0x00),
    checkbox: rgb(0x8A, 0x8A, 0x8A),
    checkbox_done: rgb(0x45, 0x45, 0x45),
    // The notch punched out of a ticked box. It exists to match `bg`, so it
    // follows it rather than being a colour of its own.
    checkbox_mark: rgb(0xFF, 0xFF, 0xFF),

    panel_bg: rgb(0xFF, 0xFF, 0xFF),
    panel_border: rgb(0xE0, 0xE0, 0xE0),
    control_border: rgb(0xBF, 0xBF, 0xBF),
    panel_shadow: Color::from_rgba8(0x19, 0x19, 0x19, 0x38),
    row_selected: rgb(0xF2, 0xF2, 0xF2),
    row_hint: rgb(0x9E, 0x9E, 0x9E),
    focus_ring: rgb(0xC7, 0xC7, 0xC7),

    status_bg: rgb(0xF6, 0xF6, 0xF6),
    pane_bg: rgb(0xFF, 0xFF, 0xFF),
    chip_bg: rgb(0xEA, 0xEA, 0xEA),
    ground: rgb(0xF7, 0xF7, 0xF7),
    code_bg: rgb(0xF1, 0xF1, 0xF3),
    highlights: [
        ("yellow", Color::from_rgba8(0xFF, 0xE0, 0x66, 0x8C)),
        ("green", Color::from_rgba8(0x9B, 0xE0, 0x9B, 0x8C)),
        ("blue", Color::from_rgba8(0x9C, 0xC9, 0xF5, 0x8C)),
        ("pink", Color::from_rgba8(0xF7, 0xAF, 0xC8, 0x8C)),
    ],
    // Fully opaque, unlike the highlights: these sit on the panel as a chip of
    // their own rather than behind text, so there is nothing to see through.
    workspace_colors: [
        ("blue", rgb(0x2F, 0x6F, 0xB5)),
        ("purple", rgb(0x6B, 0x4F, 0xC4)),
        ("teal", rgb(0x1F, 0x7D, 0x75)),
        ("green", rgb(0x3B, 0x7D, 0x44)),
        ("olive", rgb(0x74, 0x6A, 0x2C)),
        ("orange", rgb(0xC0, 0x6A, 0x1E)),
        ("red", rgb(0xB3, 0x3D, 0x35)),
        ("magenta", rgb(0xA8, 0x3C, 0x77)),
        ("slate", rgb(0x55, 0x5F, 0x6B)),
        ("stone", rgb(0x6E, 0x66, 0x60)),
    ],
    hover_tint: Color::from_rgba8(0x19, 0x19, 0x19, 0x14),
    // #D9D9D9 on a #F6F6F6 column, where hover is #E5E5E5.
    row_chosen: Color::from_rgba8(0x19, 0x19, 0x19, 0x21),
    // #E2E2E2 on the #EEEEEE strip, where a hovered tab is about #DDDDDD.
    tab_chosen: Color::from_rgba8(0x00, 0x00, 0x00, 0x0D),
    bubble_bg: rgb(0x23, 0x23, 0x23),
    bubble_fg: rgb(0xF5, 0xF5, 0xF5),
    bubble_dim: rgb(0xA3, 0xA3, 0xA3),
    bubble_accent: rgb(0x7A, 0xAE, 0xE6),
    bubble_hover: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0x1F),
    grip: rgb(0xC0, 0xC0, 0xC0),
    grip_active: rgb(0x8A, 0x8A, 0x8A),
    drop_indicator: rgb(0x5B, 0x8F, 0xC7),
    // The text colour at low alpha: a soft grey thumb over the page.
    scrollbar_thumb: Color::from_rgba8(0x19, 0x19, 0x19, 0x55),

    close_hover: rgb(0xC4, 0x2B, 0x1C),
    close_hover_fg: rgb(0xFF, 0xFF, 0xFF),

    notice_bg: rgb(0xFD, 0xF3, 0xE3),
    notice_fg: rgb(0x8A, 0x5A, 0x1E),

    spell: rgb(0xC7, 0x4E, 0x47),

    accent: rgb(0x3B, 0x6B, 0xB5),
    success: rgb(0x2D, 0x7A, 0x48),
    on_accent: rgb(0xFF, 0xFF, 0xFF),
    chart: [
        rgb(0x9E, 0xC1, 0xF2),
        rgb(0xF7, 0xC5, 0x9F),
        rgb(0xA8, 0xDB, 0xA8),
        rgb(0xF4, 0xA3, 0xA3),
        rgb(0xC9, 0xB6, 0xE4),
        rgb(0xF7, 0xE2, 0x9A),
        rgb(0x9E, 0xDA, 0xD8),
        rgb(0xD9, 0xC2, 0xA7),
    ],
    scrim: Color::from_rgba8(0x12, 0x12, 0x12, 0x66),

    document: PillPalette {
        bg: rgb(0xF2, 0xF2, 0xF2),
        border: rgb(0xD8, 0xD8, 0xD8),
        fg: rgb(0x56, 0x56, 0x56),
    },
    contact: PillPalette {
        bg: rgb(0xE7, 0xEF, 0xF8),
        border: rgb(0xB6, 0xCF, 0xE7),
        fg: rgb(0x2C, 0x59, 0x83),
    },
    date: PillPalette {
        bg: rgb(0xFB, 0xF0, 0xDB),
        border: rgb(0xE6, 0xD1, 0xA3),
        fg: rgb(0x86, 0x60, 0x1D),
    },
    run: PillPalette {
        bg: rgb(0xEF, 0xEB, 0xF9),
        border: rgb(0xCE, 0xC3, 0xEB),
        fg: rgb(0x5B, 0x46, 0xA0),
    },
    link: PillPalette {
        bg: rgb(0xE8, 0xF2, 0xEC),
        border: rgb(0xB5, 0xD8, 0xC4),
        fg: rgb(0x2F, 0x6B, 0x4A),
    },
    // Pastel fills with dark ink, sitting on a white page — same register as
    // the pill palettes above. Order is `ACCENT_TOKENS`.
    accents: [
        AccentTone {
            fill: rgb(0xF9, 0xE4, 0xE4),
            ink: rgb(0x8C, 0x30, 0x30),
            swatch: rgb(0xC3, 0x4F, 0x4F),
        },
        AccentTone {
            fill: rgb(0xFB, 0xED, 0xDC),
            ink: rgb(0x8A, 0x52, 0x17),
            swatch: rgb(0xD0, 0x7A, 0x2A),
        },
        AccentTone {
            fill: rgb(0xFA, 0xF3, 0xD4),
            ink: rgb(0x7A, 0x64, 0x14),
            swatch: rgb(0xC9, 0xA2, 0x27),
        },
        AccentTone {
            fill: rgb(0xE4, 0xF2, 0xE4),
            ink: rgb(0x2F, 0x6B, 0x39),
            swatch: rgb(0x4C, 0x9B, 0x5C),
        },
        AccentTone {
            fill: rgb(0xDE, 0xF1, 0xF0),
            ink: rgb(0x1D, 0x66, 0x63),
            swatch: rgb(0x3D, 0x9E, 0x9A),
        },
        AccentTone {
            fill: rgb(0xE7, 0xEF, 0xF8),
            ink: rgb(0x2C, 0x59, 0x83),
            swatch: rgb(0x4A, 0x82, 0xB8),
        },
        AccentTone {
            fill: rgb(0xEF, 0xE7, 0xF8),
            ink: rgb(0x5C, 0x3A, 0x8C),
            swatch: rgb(0x83, 0x60, 0xBD),
        },
        AccentTone {
            fill: rgb(0xF9, 0xE4, 0xF0),
            ink: rgb(0x8C, 0x2F, 0x66),
            swatch: rgb(0xC0, 0x54, 0x93),
        },
        AccentTone {
            fill: rgb(0xF2, 0xF2, 0xF2),
            ink: rgb(0x56, 0x56, 0x56),
            swatch: rgb(0x8A, 0x8A, 0x8A),
        },
    ],
};

/// The same design at a lower luminance — neutral greys, like `LIGHT`.
///
/// **The greys mirror; the hues do not.** Each pill's fill is darkened and its
/// text lightened independently, so the four kinds stay distinguishable instead
/// of collapsing into greys, and the highlight swatches are tuned separately
/// because a highlight has to sit behind pale text without drowning it. A
/// mechanical inversion would lose both.
pub static LIGHT: Palette = LIGHT_TABLE;

pub static DARK: Palette = Palette {
    // The light theme's text, inverted into a page.
    bg: rgb(0x19, 0x19, 0x19),
    canvas: rgb(0x10, 0x10, 0x12),
    text: rgb(0xF5, 0xF5, 0xF5),
    text_dim: rgb(0x8A, 0x8A, 0x8A),
    placeholder: rgb(0x6B, 0x6B, 0x6B),
    selection: rgb(0x2E, 0x44, 0x5C),
    caret: rgb(0xF5, 0xF5, 0xF5),
    checkbox: rgb(0x6E, 0x6E, 0x6E),
    checkbox_done: rgb(0xA8, 0xA8, 0xA8),
    checkbox_mark: rgb(0x19, 0x19, 0x19),

    panel_bg: rgb(0x1E, 0x1E, 0x1E),
    panel_border: rgb(0x33, 0x33, 0x33),
    control_border: rgb(0x50, 0x50, 0x50),
    panel_shadow: Color::from_rgba8(0x00, 0x00, 0x00, 0x70),
    row_selected: rgb(0x27, 0x27, 0x27),
    row_hint: rgb(0x7E, 0x7E, 0x7E),
    focus_ring: rgb(0x55, 0x55, 0x55),

    status_bg: rgb(0x1A, 0x1A, 0x1A),
    pane_bg: rgb(0x1A, 0x1A, 0x1A),
    chip_bg: rgb(0x33, 0x33, 0x33),
    ground: rgb(0x2E, 0x2E, 0x2E),
    code_bg: rgb(0x23, 0x23, 0x23),
    // Dimmer and more transparent than the light set: a highlight has to sit
    // behind pale text without drowning it.
    highlights: [
        ("yellow", Color::from_rgba8(0x8A, 0x77, 0x1E, 0x9E)),
        ("green", Color::from_rgba8(0x2F, 0x6B, 0x38, 0x9E)),
        ("blue", Color::from_rgba8(0x2C, 0x53, 0x7A, 0x9E)),
        ("pink", Color::from_rgba8(0x7C, 0x3C, 0x55, 0x9E)),
    ],
    // Lifted, not dimmed, against #191919 — the light set at these values would
    // read as dirt. Same ten names, so a workspace keeps its colour across a
    // theme flip and across two machines that disagree about the theme.
    workspace_colors: [
        ("blue", rgb(0x5E, 0x9C, 0xE0)),
        ("purple", rgb(0x9B, 0x86, 0xEA)),
        ("teal", rgb(0x45, 0xAD, 0xA2)),
        ("green", rgb(0x66, 0xAE, 0x70)),
        ("olive", rgb(0xA6, 0x9B, 0x4F)),
        ("orange", rgb(0xE0, 0x96, 0x4A)),
        ("red", rgb(0xE0, 0x6C, 0x63)),
        ("magenta", rgb(0xD4, 0x6E, 0xA6)),
        ("slate", rgb(0x8B, 0x96, 0xA4)),
        ("stone", rgb(0x9E, 0x94, 0x8C)),
    ],
    hover_tint: Color::from_rgba8(0xF5, 0xF5, 0xF5, 0x16),
    row_chosen: Color::from_rgba8(0xF5, 0xF5, 0xF5, 0x24),
    // Lightened, not darkened: there is little below a dark strip to use.
    tab_chosen: Color::from_rgba8(0xF5, 0xF5, 0xF5, 0x1F),
    // Lighter than the dark `bg` (#191919), not darker: the bubble has to lift
    // off the page in this theme, and there is nothing below #191919 to use.
    bubble_bg: rgb(0x33, 0x33, 0x33),
    bubble_fg: rgb(0xF5, 0xF5, 0xF5),
    // A shade lighter than the light theme's, because the chip under it is
    // lighter too — the contrast is what has to match, not the value.
    bubble_dim: rgb(0xAD, 0xAD, 0xAD),
    bubble_accent: rgb(0x82, 0xB5, 0xEC),
    bubble_hover: Color::from_rgba8(0xFF, 0xFF, 0xFF, 0x1F),
    grip: rgb(0x4E, 0x4E, 0x4E),
    grip_active: rgb(0x8E, 0x8E, 0x8E),
    drop_indicator: rgb(0x6F, 0xA3, 0xD8),
    // The text colour at low alpha again, mirroring the light thumb.
    scrollbar_thumb: Color::from_rgba8(0xF5, 0xF5, 0xF5, 0x55),

    // Identical to the light set — see the field's doc.
    close_hover: rgb(0xC4, 0x2B, 0x1C),
    close_hover_fg: rgb(0xFF, 0xFF, 0xFF),

    // Dark enough to sit under body text, warm enough to still read as a
    // notice rather than as another panel.
    notice_bg: rgb(0x3A, 0x30, 0x21),
    notice_fg: rgb(0xE0, 0xB6, 0x71),

    spell: rgb(0xD8, 0x73, 0x6B),

    accent: rgb(0x6F, 0xA3, 0xD8),
    success: rgb(0x78, 0xCC, 0x91),
    on_accent: rgb(0x12, 0x12, 0x12),
    chart: [
        rgb(0x2F, 0x5D, 0x9E),
        rgb(0x9A, 0x5A, 0x1E),
        rgb(0x2E, 0x6B, 0x3A),
        rgb(0x8C, 0x2F, 0x2F),
        rgb(0x5B, 0x3F, 0x8C),
        rgb(0x8A, 0x7A, 0x1F),
        rgb(0x1F, 0x6B, 0x69),
        rgb(0x6B, 0x4E, 0x2E),
    ],
    scrim: Color::from_rgba8(0x00, 0x00, 0x00, 0x99),

    document: PillPalette {
        bg: rgb(0x2C, 0x2C, 0x2C),
        border: rgb(0x45, 0x45, 0x45),
        fg: rgb(0xC9, 0xC9, 0xC9),
    },
    contact: PillPalette {
        bg: rgb(0x1E, 0x2E, 0x3E),
        border: rgb(0x36, 0x51, 0x6D),
        fg: rgb(0x9F, 0xC6, 0xE8),
    },
    date: PillPalette {
        bg: rgb(0x38, 0x2C, 0x18),
        border: rgb(0x5E, 0x49, 0x25),
        fg: rgb(0xE3, 0xBE, 0x77),
    },
    link: PillPalette {
        bg: rgb(0x1D, 0x30, 0x26),
        border: rgb(0x33, 0x55, 0x42),
        fg: rgb(0x8F, 0xCB, 0xA8),
    },
    // Lightened for the dark page on its own, not inverted from the light
    // violet, which reads as near-black ink here.
    run: PillPalette {
        bg: rgb(0x27, 0x24, 0x36),
        border: rgb(0x43, 0x3D, 0x60),
        fg: rgb(0xB6, 0xAB, 0xE6),
    },
    // Deep fills with light ink — tuned for the dark page, not inverted from
    // the light set. Order is `ACCENT_TOKENS`.
    accents: [
        AccentTone {
            fill: rgb(0x3A, 0x22, 0x22),
            ink: rgb(0xE0, 0xA0, 0xA0),
            swatch: rgb(0xD9, 0x7C, 0x7C),
        },
        AccentTone {
            fill: rgb(0x3A, 0x2C, 0x1A),
            ink: rgb(0xE3, 0xB8, 0x77),
            swatch: rgb(0xDB, 0xA0, 0x5B),
        },
        AccentTone {
            fill: rgb(0x38, 0x33, 0x18),
            ink: rgb(0xDF, 0xCE, 0x7E),
            swatch: rgb(0xD3, 0xB8, 0x55),
        },
        AccentTone {
            fill: rgb(0x1D, 0x30, 0x22),
            ink: rgb(0x8F, 0xCB, 0x9C),
            swatch: rgb(0x74, 0xB9, 0x83),
        },
        AccentTone {
            fill: rgb(0x1A, 0x30, 0x2F),
            ink: rgb(0x7E, 0xC8, 0xC4),
            swatch: rgb(0x66, 0xB7, 0xB2),
        },
        AccentTone {
            fill: rgb(0x1E, 0x2E, 0x3E),
            ink: rgb(0x9F, 0xC6, 0xE8),
            swatch: rgb(0x7A, 0xA8, 0xD6),
        },
        AccentTone {
            fill: rgb(0x2A, 0x22, 0x38),
            ink: rgb(0xC2, 0xA7, 0xE8),
            swatch: rgb(0xA8, 0x8B, 0xD6),
        },
        AccentTone {
            fill: rgb(0x38, 0x1E, 0x2D),
            ink: rgb(0xE3, 0x9F, 0xC6),
            swatch: rgb(0xD6, 0x83, 0xB2),
        },
        AccentTone {
            fill: rgb(0x2C, 0x2C, 0x2C),
            ink: rgb(0xC9, 0xC9, 0xC9),
            swatch: rgb(0x9A, 0x9A, 0x9A),
        },
    ],
};

/// The active palette: the host's root theme at its root contrast. An
/// element reads its frame context instead (`el::FrameCx`).
pub fn p() -> &'static Palette {
    themes::active().palette(themes::contrast())
}

pub fn terminal_palette() -> &'static TerminalPalette {
    themes::active().terminal
}

/// Resolve a terminal's own theme without mutating the application's palette.
pub fn terminal_palette_for(dark: bool) -> &'static TerminalPalette {
    if dark {
        &DARK_TERMINAL
    } else {
        &LIGHT_TERMINAL
    }
}

/// Resolve an xterm indexed colour through the active semantic palette.
pub fn terminal_indexed(index: u8) -> Color {
    terminal_indexed_for(index, is_dark())
}

pub fn terminal_indexed_for(index: u8, dark: bool) -> Color {
    if index < 16 {
        return terminal_palette_for(dark).ansi[usize::from(index)];
    }
    if index < 232 {
        const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
        let value = index - 16;
        let red = LEVELS[usize::from(value / 36)];
        let green = LEVELS[usize::from((value / 6) % 6)];
        let blue = LEVELS[usize::from(value % 6)];
        return rgb(red, green, blue);
    }
    let level = 8 + 10 * (index - 232);
    rgb(level, level, level)
}

/// Exact RGB terminal data still enters the scene through the theme boundary.
pub fn terminal_rgb(red: u8, green: u8, blue: u8) -> Color {
    rgb(red, green, blue)
}

/// SGR dim blends the effective foreground toward its resolved background.
pub fn terminal_dim(foreground: Color, background: Color) -> Color {
    let [fr, fg, fb, fa] = foreground.components;
    let [br, bg, bb, _] = background.components;
    const KEEP: f32 = 0.62;
    Color::new([
        br + (fr - br) * KEEP,
        bg + (fg - bg) * KEEP,
        bb + (fb - bb) * KEEP,
        fa,
    ])
}

// ------------------------------------------------------- the logo tone
//
// The Koru mark's tone per theme, never derived from the other: a dark ink
// logo reads on light and disappears on dark, and a white one does the
// reverse. `None` draws the colorful mark; `Some(rgb)` tints the mark's alpha
// to that color. Saved as `logo_color_light=` / `logo_color_dark=` in
// `preferences.conf`.

/// `0` draws the colorful mark; otherwise `0xFF00_0000 | rgb`. Light, then dark.
static LOGO_COLOR: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// The monochrome and accent tones Settings offers for the Koru logo after
/// Colorful: theme ink first, then the accent hues (blue, teal, green, violet,
/// rose, amber), tuned per theme.
pub const LOGO_TONES_LIGHT: [u32; 7] = [
    0x191919, 0x3B6BB5, 0x1F7A7A, 0x2D7A48, 0x6B4FB3, 0xB3416E, 0xA65A12,
];
pub const LOGO_TONES_DARK: [u32; 7] = [
    0xF5F5F5, 0x6FA3D8, 0x5CB8B2, 0x78CC91, 0xA88BD6, 0xD683B2, 0xE0A060,
];

/// Set the Koru logo tone for the light or the dark theme, or `None` for the
/// colorful mark.
pub fn set_logo_color(dark: bool, rgb: Option<u32>) {
    LOGO_COLOR[usize::from(dark)].store(
        rgb.map_or(0, |rgb| 0xFF00_0000 | (rgb & 0xFF_FFFF)),
        Ordering::Relaxed,
    );
}

/// The Koru logo tone chosen for the light or the dark theme, if any.
pub fn logo_color(dark: bool) -> Option<u32> {
    match LOGO_COLOR[usize::from(dark)].load(Ordering::Relaxed) {
        0 => None,
        value => Some(value & 0xFF_FFFF),
    }
}

// ------------------------------------------------------- the base color
//
// One color per theme, never derived from the other: a tint that sits well
// on light is wrong on dark. Chosen from a list in Settings for now, and
// saved: `base_color_light=` / `base_color_dark=` in `preferences.conf`, as
// `#rrggbb`. The host applies both at startup and whenever the authority
// answers, and saves a swatch click like any other appearance choice. The
// file takes any `#rrggbb`, so a free-form picker needs no format change.

/// `0` follows the theme; otherwise `0xFF00_0000 | rgb`. Light, then dark.
static BASE_COLOR: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// The tints Settings offers for the base, per theme: soft ones on light,
/// deep ones on dark, so the rail's icons stay readable on every one.
pub const BASE_TINTS_LIGHT: [u32; 6] = [0xE4E9F0, 0xDDE7F6, 0xDCEFE4, 0xF2E9DA, 0xEAE2F4, 0xF6E0E3];
pub const BASE_TINTS_DARK: [u32; 6] = [0x232832, 0x293750, 0x294435, 0x3F2F50, 0x444444, 0x493235];

/// Encode an optional `0xRRGGBB` color for storage or preview slots: `0` means
/// the theme default (`None`), otherwise `0xFF00_0000 | rgb`.
pub fn encode_optional_rgb(rgb: Option<u32>) -> u32 {
    rgb.map_or(0, |rgb| 0xFF00_0000 | (rgb & 0xFF_FFFF))
}

/// Decode a value produced by [`encode_optional_rgb`].
pub fn decode_optional_rgb(raw: u32) -> Option<u32> {
    match raw {
        0 => None,
        value => Some(value & 0xFF_FFFF),
    }
}

/// Set the base colour for the light or the dark theme, or `None` for the
/// theme's own.
pub fn set_base_color(dark: bool, rgb: Option<u32>) {
    preview::clear(preview::PreviewSlot::BaseColor(dark));
    BASE_COLOR[usize::from(dark)].store(encode_optional_rgb(rgb), Ordering::Relaxed);
}

/// The base colour chosen for the light or the dark theme, if any.
pub fn base_color(dark: bool) -> Option<u32> {
    decode_optional_rgb(BASE_COLOR[usize::from(dark)].load(Ordering::Relaxed))
}

/// The base color drawn for the light or the dark theme: an open color
/// picker's live preview if present, otherwise the saved [`base_color`].
pub fn rendered_base_color(dark: bool) -> Option<u32> {
    match preview::previewed(preview::PreviewSlot::BaseColor(dark)) {
        Some(raw) => decode_optional_rgb(raw),
        None => base_color(dark),
    }
}

// ------------------------------------------------------ the accent color
//
// The colour a primary action wears, replaced per theme (the user,
// 2026-11-10): `accent_color_light=` / `accent_color_dark=` in
// `preferences.conf`, as `#rrggbb`, kept like the base colour. It replaces
// the palette's `accent` wherever a palette is read — `Theme::palette`, which
// both `p()` and an element's frame go through — and keeps the theme's
// `on_accent`: the offered swatches are deep on light (white text reads on
// them) and light on dark (dark text does).

/// `0` follows the theme; otherwise `0xFF00_0000 | rgb`. Light, then dark.
static ACCENT_COLOR: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// The accents Settings offers per theme, after the theme's own blue: teal,
/// green, violet, rose, amber and graphite.
pub const ACCENT_CHOICES_LIGHT: [u32; 6] =
    [0x1F7A7A, 0x2D7A48, 0x6B4FB3, 0xB3416E, 0xA65A12, 0x4A4F57];
pub const ACCENT_CHOICES_DARK: [u32; 6] =
    [0x5CB8B2, 0x78CC91, 0xA88BD6, 0xD683B2, 0xE0A060, 0xA7ADB7];

/// Set the accent for the light or the dark theme, or `None` for the
/// theme's own. Text drawn in it is laid out again by the host.
pub fn set_accent_color(dark: bool, rgb: Option<u32>) {
    preview::clear(preview::PreviewSlot::AccentColor(dark));
    ACCENT_COLOR[usize::from(dark)].store(encode_optional_rgb(rgb), Ordering::Relaxed);
}

/// The accent chosen for the light or the dark theme, if any.
pub fn accent_color(dark: bool) -> Option<u32> {
    decode_optional_rgb(ACCENT_COLOR[usize::from(dark)].load(Ordering::Relaxed))
}

/// The accent drawn for the light or the dark theme: an open color picker's
/// live preview if present, otherwise the saved [`accent_color`].
pub fn rendered_accent_color(dark: bool) -> Option<u32> {
    match preview::previewed(preview::PreviewSlot::AccentColor(dark)) {
        Some(raw) => decode_optional_rgb(raw),
        None => accent_color(dark),
    }
}

/// `base` with its accent replaced by `rgb`. Each palette and colour pair
/// is made once and kept for the life of the process so `palette()` can stay
/// `&'static` and every caller of it keeps working unchanged. The most
/// recently returned entry stays at the end so repeated lookups within a frame
/// (and across live color-picker drags) resolve in O(1).
pub(crate) fn accented(base: &'static Palette, rgb: u32) -> &'static Palette {
    use std::sync::Mutex;
    static MADE: Mutex<Vec<(usize, u32, &'static Palette)>> = Mutex::new(Vec::new());
    let key = std::ptr::from_ref(base) as usize;
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&(last_key, last_rgb, palette)) = made.last()
        && last_key == key
        && last_rgb == rgb
    {
        return palette;
    }
    if let Some(pos) = made.iter().position(|(p, c, _)| *p == key && *c == rgb) {
        let last = made.len() - 1;
        made.swap(pos, last);
        return made[last].2;
    }
    let mut palette = base.clone();
    palette.accent = rgb_hex(rgb);
    palette.bubble_accent = readable_on(palette.bubble_bg, palette.accent);
    let palette: &'static Palette = Box::leak(Box::new(palette));
    made.push((key, rgb, palette));
    palette
}

/// `color`, as little lighter as it takes for small text in it to be read on
/// `ground`. For a dark ground: the way is toward white.
fn readable_on(ground: Color, color: Color) -> Color {
    const AA: f32 = 4.5;
    let [r, g, b, a] = color.components;
    (0..=100u8)
        .map(|step| f32::from(step) / 100.0)
        .map(|t| [r, g, b].map(|c| c + (1.0 - c) * t))
        // Rounded first, as it is drawn: the ratio has to hold for that color.
        .map(|[r, g, b]| Color::new([r, g, b, a]).to_rgba8())
        .map(|c| Color::from_rgba8(c.r, c.g, c.b, c.a))
        .find(|lighter| crate::inspect::contrast(*lighter, ground).is_some_and(|ratio| ratio >= AA))
        .unwrap_or(color)
}

/// An `0xRRGGBB` value as a colour.
pub fn rgb_hex(value: u32) -> Color {
    Color::from_rgb8((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

/// The window's ground now — the rail, the header, the side lanes, the foot
/// and the masks behind the cards' corners, one tint: the colour chosen (or
/// being previewed) for the theme on screen, or the theme's own ground.
pub fn base_fill() -> Color {
    rendered_base_color(is_dark()).map_or(p().ground, rgb_hex)
}

/// Whether the host's root theme is a dark one: derived from the theme's
/// appearance, never its identity (D3). Migrated code reads its frame
/// context and never branches on this.
pub fn is_dark() -> bool {
    themes::active().is_dark()
}

// The host updates this from its existing OS appearance observation. Terminal
// System is independent of the application's explicitly selected theme; draw
// paths must never probe native settings or temporarily change global paint.
static SYSTEM_DARK: AtomicBool = AtomicBool::new(false);

pub fn system_is_dark() -> bool {
    SYSTEM_DARK.load(Ordering::Relaxed)
}

pub fn set_system_dark(dark: bool) -> bool {
    SYSTEM_DARK.swap(dark, Ordering::Relaxed) != dark
}

/// Make the built-in light or dark theme the root one: what the preference
/// and the OS signal resolve to. Ignored while the fixture preview has pinned
/// a theme.
pub fn set_dark(on: bool) {
    themes::set_active(if on {
        &themes::DARK_THEME
    } else {
        &themes::LIGHT_THEME
    });
}

// --------------------------------------------------------------- theme preference
//
// Intent (System / Light / Dark), separate from the resolved paint flag above.
// System follows the OS; Light/Dark are sticky. Chosen on the welcome page and
// persisted in preferences.conf. Process-global so welcome and shell share it
// the same way density does.

/// How light/dark is chosen. Default is follow the OS.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    /// Written to `preferences.conf`. Stable.
    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// Unknown names become System rather than an error.
    pub fn parse(s: &str) -> Self {
        match s {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }
}

/// Discriminants: System=0 (static default), Light=1, Dark=2.
static THEME_PREF: AtomicU8 = AtomicU8::new(0);

// --------------------------------------------------------------- caret colour
//
// Named swatches on the welcome page. Each token resolves to a different RGB
// in light and dark so the caret stays legible; documents never store this.

/// User-chosen caret colour. Default follows the theme's high-contrast neutral.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum CaretColor {
    #[default]
    Default,
    Blue,
    Amber,
    Violet,
}

impl CaretColor {
    pub const ALL: [Self; 4] = [Self::Default, Self::Blue, Self::Amber, Self::Violet];

    pub fn key(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Blue => "blue",
            Self::Amber => "amber",
            Self::Violet => "violet",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "blue" => Self::Blue,
            "amber" => Self::Amber,
            "violet" => Self::Violet,
            _ => Self::Default,
        }
    }

    /// Where this colour sits in a [`themes::CaretSet`].
    fn index(self) -> usize {
        match self {
            Self::Default => 0,
            Self::Blue => 1,
            Self::Amber => 2,
            Self::Violet => 3,
        }
    }

    /// Concrete paint for the current theme.
    pub fn color(self) -> Color {
        themes::active().carets.colors[self.index()]
    }

    /// A surface with its own palette must not borrow the app's dark/light
    /// choice when resolving the same semantic caret color.
    pub fn color_for(self, dark: bool) -> Color {
        let set = if dark {
            &themes::DARK_CARETS
        } else {
            &themes::LIGHT_CARETS
        };
        set.colors[self.index()]
    }

    /// Text selection fill for the current theme — same hue as [`Self::color`],
    /// not a fixed blue wash.
    ///
    /// **Light:** caret RGB at ~25% opacity over the page.  
    /// **Dark:** solid tint at ~30–40% accent strength (stronger than light so
    /// the highlight still reads on a dark ground while text stays #F4F4F5).
    pub fn selection(self) -> Color {
        themes::active().carets.selections[self.index()]
    }
}

static CARET_COLOR: AtomicU8 = AtomicU8::new(0);
static CARET_COLOR_DARK: AtomicU8 = AtomicU8::new(0);

pub fn caret_color() -> CaretColor {
    caret_color_for(is_dark())
}

pub fn caret_color_for(dark: bool) -> CaretColor {
    let color = if dark {
        &CARET_COLOR_DARK
    } else {
        &CARET_COLOR
    };
    match color.load(Ordering::Relaxed) {
        1 => CaretColor::Blue,
        2 => CaretColor::Amber,
        3 => CaretColor::Violet,
        _ => CaretColor::Default,
    }
}

pub fn set_caret_color(c: CaretColor) {
    set_caret_color_for(is_dark(), c);
}

pub fn set_caret_color_for(dark: bool, c: CaretColor) {
    let v = match c {
        CaretColor::Default => 0u8,
        CaretColor::Blue => 1,
        CaretColor::Amber => 2,
        CaretColor::Violet => 3,
    };
    let color = if dark {
        &CARET_COLOR_DARK
    } else {
        &CARET_COLOR
    };
    color.store(v, Ordering::Relaxed);
}

/// Live text-selection fill — tracks [`caret_color`], not a fixed palette blue.
pub fn selection_color() -> Color {
    caret_color().selection()
}

// ---------------------------------------------------------------- caret width
//
// Multiplier of [`CARET_W`]. Medium is today's bar; Thin is half; Thick / 4× /
// 8× are progressively heavier. Preference only — never stored on a document.

/// User-chosen caret width relative to [`CARET_W`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum CaretWidth {
    Thin,
    #[default]
    Medium,
    Thick,
    X4,
    X8,
}

impl CaretWidth {
    pub const ALL: [Self; 5] = [Self::Thin, Self::Medium, Self::Thick, Self::X4, Self::X8];

    pub fn key(self) -> &'static str {
        match self {
            Self::Thin => "thin",
            Self::Medium => "medium",
            Self::Thick => "thick",
            Self::X4 => "4x",
            Self::X8 => "8x",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "thin" => Self::Thin,
            "thick" => Self::Thick,
            "4x" | "x4" => Self::X4,
            "8x" | "x8" => Self::X8,
            _ => Self::Medium,
        }
    }

    pub fn scale(self) -> f32 {
        match self {
            Self::Thin => 0.5,
            Self::Medium => 1.0,
            Self::Thick => 2.0,
            Self::X4 => 4.0,
            Self::X8 => 8.0,
        }
    }

    pub fn px(self) -> f32 {
        CARET_W * self.scale()
    }

    /// Short label for the Welcome segment control.
    pub fn label(self) -> &'static str {
        match self {
            Self::Thin => "Thin",
            Self::Medium => "Med",
            Self::Thick => "Thick",
            Self::X4 => "4×",
            Self::X8 => "8×",
        }
    }
}

static CARET_WIDTH: AtomicU8 = AtomicU8::new(1); // Medium

pub fn caret_width() -> CaretWidth {
    match CARET_WIDTH.load(Ordering::Relaxed) {
        0 => CaretWidth::Thin,
        2 => CaretWidth::Thick,
        3 => CaretWidth::X4,
        4 => CaretWidth::X8,
        _ => CaretWidth::Medium,
    }
}

pub fn set_caret_width(w: CaretWidth) {
    let v = match w {
        CaretWidth::Thin => 0u8,
        CaretWidth::Medium => 1,
        CaretWidth::Thick => 2,
        CaretWidth::X4 => 3,
        CaretWidth::X8 => 4,
    };
    CARET_WIDTH.store(v, Ordering::Relaxed);
}

/// Live caret stroke width in CSS pixels (preference × [`CARET_W`]).
pub fn caret_w() -> f32 {
    caret_width().px()
}

// --------------------------------------------------------------- caret height
//
// Scales the baseline-anchored rise/foot. Medium is today's bar; Short is
// tighter; Tall is a fuller letter height without climbing the strut line box.
// Preference only — never stored on a document.

/// User-chosen caret height relative to the typographic ink.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum CaretHeight {
    Short,
    #[default]
    Medium,
    Tall,
}

impl CaretHeight {
    pub const ALL: [Self; 3] = [Self::Short, Self::Medium, Self::Tall];

    pub fn key(self) -> &'static str {
        match self {
            Self::Short => "short",
            Self::Medium => "medium",
            Self::Tall => "tall",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "short" => Self::Short,
            "tall" => Self::Tall,
            _ => Self::Medium,
        }
    }

    /// Fraction of **Tall** caret height (`capHeight + 2×descent`).
    ///
    /// Short 0.70 · Medium 0.85 (default) · Tall 1.00 — Medium/Short shrink
    /// about Tall’s vertical center, not about the baseline.
    pub fn scale(self) -> f64 {
        match self {
            Self::Short => 0.70,
            Self::Medium => 0.85,
            Self::Tall => 1.00,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Short => "Short",
            Self::Medium => "Med",
            Self::Tall => "Tall",
        }
    }
}

/// Default italic caret slant in degrees (CSS / faux-italic family).
pub const CARET_ITALIC_SLANT_DEG: f64 = 12.0;

static CARET_HEIGHT: AtomicU8 = AtomicU8::new(1); // Medium

pub fn caret_height() -> CaretHeight {
    match CARET_HEIGHT.load(Ordering::Relaxed) {
        0 => CaretHeight::Short,
        2 => CaretHeight::Tall,
        _ => CaretHeight::Medium,
    }
}

pub fn set_caret_height(h: CaretHeight) {
    let v = match h {
        CaretHeight::Short => 0u8,
        CaretHeight::Medium => 1,
        CaretHeight::Tall => 2,
    };
    CARET_HEIGHT.store(v, Ordering::Relaxed);
}

pub fn theme_preference() -> ThemePreference {
    match THEME_PREF.load(Ordering::Relaxed) {
        1 => ThemePreference::Light,
        2 => ThemePreference::Dark,
        _ => ThemePreference::System,
    }
}

/// Does not resolve or paint — the shell applies [`set_dark`] from the OS or
/// the fixed choice after this moves.
pub fn set_theme_preference(pref: ThemePreference) {
    let v = match pref {
        ThemePreference::System => 0u8,
        ThemePreference::Light => 1,
        ThemePreference::Dark => 2,
    };
    THEME_PREF.store(v, Ordering::Relaxed);
}

/// Whether the caption offers **one ⋮ button** instead of the four window
/// buttons — the experimental menu, on by default and turned off from the
/// welcome page.
///
/// This is a process global rather than a parameter, which is a knowing
/// exception to the doctrine in `koru_shell_chrome::caption`: which furniture a
/// window offers is normally the container's decision, passed in. Threading a
/// bool would have reached `window_buttons`, `buttons_w`, `context_toggle`,
/// `tab_strip`, `regions::hit` and every test that drives them, to carry a value
/// no caller ever varies — while every *other* user preference that deep drawing
/// code reads (the theme, the fonts, the density) is already an atomic here. It
/// is the same kind of setting, so it is held the same way.
/// The app font, held exactly the way the theme is and for the same reason: it
/// is read by a dozen leaf drawing calls that have no setting to be handed.
///
/// Starts at [`ROLE_DEFAULT`] so untouched roles resolve live through
/// [`default_ui_font`] — `System` (SF Pro) on macOS, installed `Segoe UI` on
/// Windows (falling back to `Inter`), and `Inter` elsewhere.
static UI_FONT: AtomicU16 = AtomicU16::new(ROLE_DEFAULT);

/// The typeface the **chrome** is set in. Not what a document row is set in —
/// that is `Paragraph::font`. A [preview](set_font_preview) stands in for the
/// choice while it lasts.
pub fn ui_font() -> FontChoice {
    previewed(FontSlot::Ui).unwrap_or_else(|| chosen_font(FontSlot::Ui))
}

// ------------------------------------------------------------- font previews
//
// Settings' font lists show each face on the whole app while the pointer or
// the keyboard rests on it. A preview is not a choice: layout reads it, and
// what is saved does not ([`chosen_font`]), so a preview that is never chosen
// leaves nothing behind, even if the app closes mid-preview.

/// The five font globals, as a preview names one.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FontSlot {
    Ui,
    Body,
    Headings,
    Code,
    /// The AI chat's messages and composer ([`chat_font`]). Its default is
    /// the app font, followed live rather than copied.
    Chat,
}

/// The value a font preview, or a role global, carries for `font`: a bundled
/// face is its index in [`FontChoice::ALL`]; an installed family is past
/// them, by its interned id. A [`preview::Preview`] of
/// `PreviewSlot::Font(slot)` owns a preview; callers must invalidate laid-out
/// text afterwards, as for a choice.
pub fn font_preview_value(font: FontChoice) -> u16 {
    match font {
        FontChoice::Installed(id) => FontChoice::ALL.len() as u16 + id.index(),
        bundled => FontChoice::ALL
            .iter()
            .position(|c| *c == bundled)
            .unwrap_or(0) as u16,
    }
}

/// The face a value from [`font_preview_value`] stands for.
fn font_of_value(value: u16) -> Option<FontChoice> {
    let bundled = FontChoice::ALL.len() as u16;
    if value < bundled {
        FontChoice::ALL.get(usize::from(value)).copied()
    } else {
        crate::installed_fonts::InstalledId::from_index(value - bundled).map(FontChoice::Installed)
    }
}

fn previewed(slot: FontSlot) -> Option<FontChoice> {
    preview::previewed(preview::PreviewSlot::Font(slot))
        .and_then(|value| u16::try_from(value).ok())
        .and_then(font_of_value)
}

/// What `slot` is set to, without any preview: what Settings saves and
/// what its lists tick.
pub fn chosen_font(slot: FontSlot) -> FontChoice {
    match role_global(slot).load(Ordering::Relaxed) {
        FOLLOWS_BODY => chosen_font(FontSlot::Body),
        FOLLOWS_APP => chosen_font(FontSlot::Ui),
        ROLE_DEFAULT => role_default(slot),
        value => font_of_value(value).unwrap_or_else(|| role_default(slot)),
    }
}

/// Callers must invalidate laid-out text afterwards — the font, like the
/// brushes, is baked into every parley layout.
pub fn set_ui_font(font: FontChoice) {
    set_font_setting(FontSlot::Ui, setting_of(font));
}

// ------------------------------------------- what each role is set to
//
// **The selection is kept apart from the face.** A role set to an installed
// family that is missing on this computer draws its default face and keeps
// the family's name, so the choice survives to a computer that has it; and a
// role following the default draws the same face as one that chose it, yet
// saves differently. So the setting is held here beside the face it resolves
// to, and what Settings saves and ticks is the setting, never read back from
// the face (DOCFONTSIZE D12, D14).

static FONT_SETTINGS: Mutex<[koru_settings::FontSetting; 5]> = Mutex::new([
    koru_settings::FontSetting::FollowDefault,
    koru_settings::FontSetting::FollowDefault,
    koru_settings::FontSetting::FollowDefault,
    koru_settings::FontSetting::FollowDefault,
    koru_settings::FontSetting::FollowDefault,
]);

/// The face a role draws when its setting does not name one here. The
/// chat's is **the app font's choice**, not a face of its own.
fn role_default(slot: FontSlot) -> FontChoice {
    match slot {
        FontSlot::Ui => default_ui_font(),
        FontSlot::Body => default_body_font(),
        FontSlot::Headings => default_headings_font(),
        FontSlot::Code => default_code_font(),
        FontSlot::Chat => chosen_font(FontSlot::Ui),
    }
}

fn role_global(slot: FontSlot) -> &'static AtomicU16 {
    match slot {
        FontSlot::Ui => &UI_FONT,
        FontSlot::Body => &BODY_FONT,
        FontSlot::Headings => &HEADINGS_FONT,
        FontSlot::Code => &CODE_FONT,
        FontSlot::Chat => &CHAT_FONT,
    }
}

/// The setting a face chosen from a list stands for.
fn setting_of(font: FontChoice) -> koru_settings::FontSetting {
    match font {
        FontChoice::Installed(id) => {
            koru_settings::FamilyName::new(crate::installed_fonts::interned(id).name)
                .map_or(koru_settings::FontSetting::FollowDefault, |name| {
                    koru_settings::FontSetting::Installed(name)
                })
        }
        bundled => {
            koru_settings::FontSetting::Chosen(koru_settings::FontFamily::parse(bundled.key()))
        }
    }
}

/// The face `setting` draws `slot` in on this computer: an installed family
/// if it is installed here, otherwise the role's default.
pub fn resolve_font(slot: FontSlot, setting: &koru_settings::FontSetting) -> FontChoice {
    use koru_settings::FontSetting;
    match setting {
        FontSetting::FollowDefault => role_default(slot),
        FontSetting::FollowApp if slot == FontSlot::Ui => role_default(slot),
        FontSetting::FollowApp => chosen_font(FontSlot::Ui),
        FontSetting::Chosen(family) => FontChoice::parse(family.token()),
        FontSetting::Installed(name) => match crate::installed_fonts::resolve(name.as_str()) {
            Some(id) => FontChoice::Installed(id),
            None => {
                note_missing(slot, name.as_str());
                role_default(slot)
            }
        },
    }
}

/// Say once per process that a chosen family is not installed here: the one
/// fact a person comparing two computers needs, and never again per frame.
fn note_missing(slot: FontSlot, name: &str) {
    static NOTED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut noted = NOTED.lock().unwrap_or_else(|held| held.into_inner());
    if noted.iter().any(|seen| seen == name) {
        return;
    }
    noted.push(name.to_owned());
    tracing::info!(
        target: "koru::fonts",
        family = name,
        role = ?slot,
        default = role_default(slot).label(),
        "a chosen font is not installed here; drawing the role's default"
    );
}

/// Set what `slot` is set to, and draw it in the face that resolves to.
/// Callers must invalidate laid-out text afterwards.
pub fn set_font_setting(slot: FontSlot, setting: koru_settings::FontSetting) {
    let face = resolve_font(slot, &setting);
    // A chat that draws its default draws the documents' body font as it
    // is *now*, so it holds the mark rather than a copy that the next Body
    // font change would leave behind.
    let follows_body = slot == FontSlot::Chat
        && match &setting {
            koru_settings::FontSetting::FollowDefault => true,
            koru_settings::FontSetting::Installed(_) => !matches!(face, FontChoice::Installed(_)),
            koru_settings::FontSetting::Chosen(_) | koru_settings::FontSetting::FollowApp => false,
        };
    let follows_app = slot != FontSlot::Ui && setting == koru_settings::FontSetting::FollowApp;
    let value = if follows_body {
        FOLLOWS_BODY
    } else if follows_app {
        FOLLOWS_APP
    } else if setting == koru_settings::FontSetting::FollowDefault
        || setting == koru_settings::FontSetting::FollowApp
    {
        ROLE_DEFAULT
    } else {
        font_preview_value(face)
    };
    role_global(slot).store(value, Ordering::Relaxed);
    FONT_SETTINGS
        .lock()
        .unwrap_or_else(|held| held.into_inner())[slot as usize] = setting;
}

/// What `slot` is set to: what Settings saves and ticks.
pub fn font_setting(slot: FontSlot) -> koru_settings::FontSetting {
    FONT_SETTINGS
        .lock()
        .unwrap_or_else(|held| held.into_inner())[slot as usize]
        .clone()
}

/// The installed family `slot` is set to when it is not installed here: the
/// list shows it as *Name (not installed)* while the default face draws.
pub fn missing_font(slot: FontSlot) -> Option<String> {
    let setting = font_setting(slot);
    let name = setting.installed()?;
    crate::installed_fonts::resolve(name.as_str())
        .is_none()
        .then(|| name.as_str().to_owned())
}

// ----------------------------------------------- the document font roles
//
// Three independent globals beside the app font, each a `FontChoice`, held as
// process globals for the same reason the app font is: `rowlayout` reads them
// from leaf draw calls that have no setting to be handed, and a change (from
// the welcome tab or the page menu) must reflow every window. Persisted by the
// shell from `Settings` on save; loaded here at startup.

/// Sentinel for an un-overridden role global that resolves through
/// [`role_default`], allowing runtime-resolved defaults such as installed
/// `Segoe UI` on Windows without duplicating index tables.
const ROLE_DEFAULT: u16 = u16::MAX - 1;

/// A role global that follows the app font ([`FontSetting::FollowApp`]):
/// resolved through the app font each time it is read, so an App font change
/// carries the role with it.
///
/// [`FontSetting::FollowApp`]: koru_settings::FontSetting::FollowApp
const FOLLOWS_APP: u16 = u16::MAX - 2;

/// Whether `slot` follows the app font now.
fn follows_app(slot: FontSlot) -> bool {
    role_global(slot).load(Ordering::Relaxed) == FOLLOWS_APP
}

/// The face a document role draws: its own preview, else — while it follows
/// the app font — the app font as drawn, preview included, else its choice.
fn document_font(slot: FontSlot) -> FontChoice {
    previewed(slot).unwrap_or_else(|| {
        if follows_app(slot) {
            ui_font()
        } else {
            chosen_font(slot)
        }
    })
}

static BODY_FONT: AtomicU16 = AtomicU16::new(ROLE_DEFAULT);
static HEADINGS_FONT: AtomicU16 = AtomicU16::new(ROLE_DEFAULT);
static CODE_FONT: AtomicU16 = AtomicU16::new(ROLE_DEFAULT);

/// Windows' default proportional face: installed `Segoe UI`, falling back to
/// bundled `Inter` if the family is absent. Cached once per process.
#[cfg(target_os = "windows")]
fn windows_default_font() -> FontChoice {
    static SEGOE_UI: std::sync::OnceLock<FontChoice> = std::sync::OnceLock::new();
    *SEGOE_UI.get_or_init(|| {
        crate::installed_fonts::resolve("Segoe UI")
            .map(FontChoice::Installed)
            .unwrap_or(FontChoice::Inter)
    })
}

/// The shipped default per role, as a value. Untouched role globals start at
/// [`ROLE_DEFAULT`] and read these directly so defaults cannot drift.
pub fn default_ui_font() -> FontChoice {
    #[cfg(target_os = "macos")]
    {
        FontChoice::System
    }
    #[cfg(target_os = "windows")]
    {
        windows_default_font()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        FontChoice::Inter
    }
}
pub fn default_body_font() -> FontChoice {
    #[cfg(target_os = "windows")]
    {
        windows_default_font()
    }
    #[cfg(not(target_os = "windows"))]
    {
        FontChoice::Inter
    }
}
pub fn default_headings_font() -> FontChoice {
    #[cfg(target_os = "windows")]
    {
        windows_default_font()
    }
    #[cfg(not(target_os = "windows"))]
    {
        FontChoice::Manrope
    }
}
pub fn default_code_font() -> FontChoice {
    FontChoice::JetBrainsMono
}

pub fn body_font() -> FontChoice {
    document_font(FontSlot::Body)
}
pub fn headings_font() -> FontChoice {
    document_font(FontSlot::Headings)
}
pub fn code_font() -> FontChoice {
    document_font(FontSlot::Code)
}

/// Callers must invalidate laid-out text afterwards.
pub fn set_body_font(font: FontChoice) {
    set_font_setting(FontSlot::Body, setting_of(font));
}
pub fn set_headings_font(font: FontChoice) {
    set_font_setting(FontSlot::Headings, setting_of(font));
}
pub fn set_code_font(font: FontChoice) {
    set_font_setting(FontSlot::Code, setting_of(font));
}

// ------------------------------------------------------------ the chat font
//
// The AI chat's messages and composer (koru-ai D79). Not the chrome: a person
// may want to read answers in a serif and keep the menus in a sans. **Until
// chosen it is the documents' body font, followed rather than copied**
// (Steven, 2026-12-01: "the font rendering sizes, etc should be consistent
// across chats and documents"; it followed the app font before) — so a reply
// and the page it becomes read alike, and a Body font change, or a preview of
// one, carries the chat with it.

/// The chat's role global while it follows the body font: a mark past every
/// face [`font_preview_value`] can produce, not a face of its own.
const FOLLOWS_BODY: u16 = u16::MAX;

static CHAT_FONT: AtomicU16 = AtomicU16::new(FOLLOWS_BODY);

/// The typeface the AI chat's messages and composer are set in: a preview
/// of it, the person's choice, or — while it follows — [`body_font`],
/// preview included. A code block or inline code keeps the code font.
pub fn chat_font() -> FontChoice {
    previewed(FontSlot::Chat).unwrap_or_else(|| {
        if CHAT_FONT.load(Ordering::Relaxed) == FOLLOWS_BODY {
            body_font()
        } else {
            chosen_font(FontSlot::Chat)
        }
    })
}

/// The stack the AI chat's text is set in now.
pub fn chat_stack() -> &'static str {
    chat_font().stack()
}

/// Callers must invalidate laid-out text afterwards.
pub fn set_chat_font(font: FontChoice) {
    set_font_setting(FontSlot::Chat, setting_of(font));
}

pub fn body_stack() -> &'static str {
    body_font().stack()
}
pub fn headings_stack() -> &'static str {
    headings_font().stack()
}
pub fn code_stack() -> &'static str {
    code_font().stack()
}

/// The terminal requires fixed-cell geometry. A proportional code preference
/// is valid for document blocks but cannot become the terminal's primary face.
pub fn terminal_code_font() -> FontChoice {
    let selected = code_font();
    if selected.class() == FontClass::Mono {
        selected
    } else {
        FontChoice::JetBrainsMono
    }
}

pub fn terminal_code_stack() -> &'static str {
    terminal_code_font().stack()
}

/// Display zoom (1.0 = 100%), held as a process global for the same reason the
/// theme and UI font are: the shell applies it as a multiplier on the root
/// transform, and the one reader outside the shell — the transient zoom
/// indicator — has no setting to be handed. The shell's `App::zoom` is the
/// source of truth; this mirrors it for the draw side. Stored as `f32::to_bits`
/// in a `u32` because there is no atomic `f32`.
static UI_ZOOM: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

/// The current display zoom. `App::zoom` in the shell is the source of truth;
/// this is the read side for drawing code (the zoom indicator).
pub fn zoom() -> f32 {
    f32::from_bits(UI_ZOOM.load(Ordering::Relaxed))
}

pub fn set_zoom(zoom: f32) {
    UI_ZOOM.store(zoom.to_bits(), Ordering::Relaxed);
}

/// The bounds and step every display zoom obeys, **beside the global they are
/// about**.
///
/// They were written out three times before this — `koru_app_shell::state`,
/// `koru_workspace_host::app`, and a fourth reader was about to be the window
/// menu's zoom row, which has to know when `−` has nothing left to take away.
/// Three copies of a number that must agree is three chances for them not to;
/// the shell's own note already said "`koru_workspace_host`'s hold exactly
/// these", which is a comment doing a constant's job. Both crates now name
/// these, and the row asks the same question the chords do.
///
/// The whole window scales, so 0.5–2.0 keeps chrome and content both usable,
/// and a step of 0.1 reads as 10% on the indicator.
pub const ZOOM_MIN: f32 = 0.5;
pub const ZOOM_MAX: f32 = 2.0;
pub const ZOOM_STEP: f32 = 0.1;

/// Snap a zoom factor to the [`ZOOM_STEP`] grid and clamp it into
/// [`ZOOM_MIN`]..=[`ZOOM_MAX`].
///
/// Snapping stops a wheel gesture — or repeated `1.0 + 0.1` arithmetic — from
/// landing on `1.2000001`, which the indicator would round anyway and which no
/// two paths would ever agree on.
pub fn clamp_zoom(zoom: f32) -> f32 {
    if !zoom.is_finite() {
        return 1.0;
    }
    ((zoom / ZOOM_STEP).round() * ZOOM_STEP).clamp(ZOOM_MIN, ZOOM_MAX)
}

/// Whether zoom can still step **out**: `−` at 50% has nothing to take away,
/// and a control that would do nothing is dimmed rather than hidden.
///
/// Asked against the snapped grid rather than with a bare `>`, because the
/// value is a repeated float sum and `0.5000001 > 0.5` is not the question.
pub fn can_zoom_out(zoom: f32) -> bool {
    clamp_zoom(zoom) > ZOOM_MIN
}

/// Whether zoom can still step **in**. [`can_zoom_out`]'s mirror.
pub fn can_zoom_in(zoom: f32) -> bool {
    clamp_zoom(zoom) < ZOOM_MAX
}

/// The percentage a zoom factor reads as, everywhere it is shown to a person.
///
/// Integer, no decimals: the step grid is 10%, and a `112.00000001%` would be a
/// rounding artefact on screen. Written out in three places before this — the
/// shell's flash, Koru's own, and the window menu's readout — which is three
/// chances for one of them to grow a decimal point the others do not have.
pub fn zoom_percent(zoom: f32) -> String {
    format!("{}%", (zoom * 100.0).round() as u32)
}

// --------------------------------------------------------------- density
//
// A user-facing display density, held as a process global for the same reason
// the theme, UI font and zoom are: `role::ui()`, `role::terminal()`,
// `role::body()`, and document layout read it at layout time from leaf calls
// that have no setting to be handed, and a toggle must reflow like a font
// change. Density controls spacing and leading only — never font size, which
// stays at the person's configured App text size or Document text size.

/// The display density a user can pick. `Normal` is the default.
///
/// `Compact` tightens vertical leading and spacing across app UI, terminals,
/// and documents while preserving configured font sizes. `Comfortable` is
/// retired from Settings and behaves identically to `Normal`, kept here so an
/// existing stored preference still parses and round-trips without changing
/// the settings format.
///
/// Variant order fixes the discriminants: `Normal` is 0 (the static's initial
/// value), `Compact` 1, `Comfortable` 2 — `density()`'s match relies on this.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Density {
    #[default]
    Normal,
    Compact,
    Comfortable,
}

impl Density {
    /// The name written to `preferences.conf`. Stable.
    pub fn key(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Normal => "normal",
            Self::Comfortable => "comfortable",
        }
    }

    /// An unknown name is the default rather than an error.
    pub fn parse(s: &str) -> Self {
        match s {
            "compact" => Self::Compact,
            "comfortable" => Self::Comfortable,
            _ => Self::Normal,
        }
    }

    /// Whether compact vertical spacing is active.
    pub const fn is_compact(self) -> bool {
        matches!(self, Self::Compact)
    }

    /// Document line-height multiplier for this density.
    ///
    /// Keeps the font size unchanged; `Compact` removes 40% of the extra
    /// leading above `1.0` (1.50 body → 1.30, 1.25 H1 → 1.15), packing more
    /// lines on screen without risking glyph overlap.
    pub const fn doc_leading(self, leading: f32) -> f32 {
        match self {
            Self::Compact => 1.0 + (leading - 1.0) * 0.6,
            Self::Normal | Self::Comfortable => leading,
        }
    }

    /// Heading `space_above` multiplier for this density.
    pub const fn doc_space_above_scale(self) -> f32 {
        match self {
            Self::Compact => 0.70,
            Self::Normal | Self::Comfortable => 1.0,
        }
    }

    /// Title-to-first-paragraph gap multiplier for this density.
    pub const fn doc_title_gap_scale(self) -> f32 {
        match self {
            Self::Compact => 0.65,
            Self::Normal | Self::Comfortable => 1.0,
        }
    }

    /// Vertical block-padding (`CODE_PAD`) multiplier for this density.
    pub const fn doc_block_pad_scale(self) -> f32 {
        match self {
            Self::Compact => 0.75,
            Self::Normal | Self::Comfortable => 1.0,
        }
    }

    /// Vertical gap between document rows (`TASK_GAP`) for this density.
    pub const fn doc_row_gap(self) -> f32 {
        match self {
            Self::Compact => TASK_GAP * 0.5,
            Self::Normal | Self::Comfortable => TASK_GAP,
        }
    }
}

static DENSITY: AtomicU8 = AtomicU8::new(Density::Normal as u8);

pub fn density() -> Density {
    match DENSITY.load(Ordering::Relaxed) {
        1 => Density::Compact,
        2 => Density::Comfortable,
        _ => Density::Normal,
    }
}

/// Callers must invalidate laid-out text afterwards — the roles read this at
/// layout time, so a change reflows every window.
pub fn set_density(d: Density) {
    DENSITY.store(d as u8, Ordering::Relaxed);
}

// ------------------------------------------------------------ wheel speed
//
// How many steps one mouse-wheel notch moves a pane: 1 is the step every
// view had before the setting existed, 2 the default (the user, 2026-11-10:
// "too slow, speed it 2x"). A process global for the reason density is one:
// the Settings row sets it live, and the window's wheel handler reads it.

static WHEEL_SPEED: AtomicU8 = AtomicU8::new(2);

/// The wheel speed: 1, 2, 3, 4, 8 or 16.
pub fn wheel_speed() -> u8 {
    WHEEL_SPEED.load(Ordering::Relaxed)
}

/// Normalize to an offered speed, using the settings authority's choices.
pub fn set_wheel_speed(speed: u8) {
    WHEEL_SPEED.store(
        koru_settings::ScrollSpeedChoice::from_factor(speed).factor(),
        Ordering::Relaxed,
    );
}

// ------------------------------------------------------ workspace tabs
//
// **Settings → Appearance → Workspace tabs** (the user, 2026-11-10): `false`,
// *Shared*, keeps the open tabs as you switch workspace, which is what Koru
// does by default; `true`, *Per workspace*, gives each workspace its own tabs,
// put aside on the way out and back on the way in. Pinned tabs stay in every
// workspace either way. A process global for density's reason: the Settings
// row sets it live, and the shell reads it back into `Settings`.

static TABS_PER_WORKSPACE: AtomicBool = AtomicBool::new(false);

/// Whether each workspace keeps its own tabs.
pub fn tabs_per_workspace() -> bool {
    TABS_PER_WORKSPACE.load(Ordering::Relaxed)
}

pub fn set_tabs_per_workspace(on: bool) {
    TABS_PER_WORKSPACE.store(on, Ordering::Relaxed);
}

// ----------------------------------------------------- default document view mode
//
// The global default a new document opens in, and the canvas colour it opens
// with. Process-globals for the same reason the theme is: a new document is
// built far from any `Settings` (the container's `open_node`), and the Settings
// layout row sets them live. Persisted by the shell from `Settings` on the
// click that chose them; loaded here at startup.

// Narrow until the settings say otherwise, matching `ViewModeChoice`'s
// default, so a document opened before they load is not set wide.
static DEFAULT_VIEW_MODE: AtomicU8 = AtomicU8::new(2); // 0=Full, 1=Page, 2=Narrow
/// Packed RGBA, or `0` for "Auto" (follow the theme canvas). Real colours are
/// opaque, so the low byte is `0xFF` and `0` is unambiguous.
static DEFAULT_CANVAS_BG: AtomicU32 = AtomicU32::new(0);

pub fn default_view_mode() -> ViewMode {
    match DEFAULT_VIEW_MODE.load(Ordering::Relaxed) {
        1 => ViewMode::Page,
        2 => ViewMode::Narrow,
        _ => ViewMode::Full,
    }
}

pub fn set_default_view_mode(mode: ViewMode) {
    let i = match mode {
        ViewMode::Page => 1,
        ViewMode::Narrow => 2,
        ViewMode::Full => 0,
    };
    DEFAULT_VIEW_MODE.store(i, Ordering::Relaxed);
}

pub fn default_canvas_bg() -> Option<[u8; 4]> {
    let v = DEFAULT_CANVAS_BG.load(Ordering::Relaxed);
    if v == 0 {
        None
    } else {
        Some([(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8])
    }
}

pub fn set_default_canvas_bg(c: Option<[u8; 4]>) {
    let packed = c.map(|[r, g, b, a]| {
        (u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | u32::from(a)
    });
    DEFAULT_CANVAS_BG.store(packed.unwrap_or(0), Ordering::Relaxed);
}

// ---------------------------------------------------------------- metrics

/// The stack the chrome is currently set in — tabs, the tree, pills, panels,
/// the status bar, the toolbars.
///
/// A function rather than a constant because the family is now the user's to
/// pick, and a **process-global** rather than a parameter for the same reason
/// the theme is one: it is read from a dozen leaf drawing calls that have no
/// business being handed a setting.
///
/// This is deliberately **not** what a document row is set in — see
/// [`FontChoice`]. `Paragraph::font` picks that, per row.
pub fn ui_stack() -> &'static str {
    ui_font().stack()
}

/// The weight the chrome asks for. See [`FontChoice::weight`] for why it is not
/// simply 500.
pub fn ui_weight() -> f32 {
    ui_font().weight()
}

/// Bundled variable fonts, registered into the font collection at startup so
/// they resolve identically on every platform rather than depending on what
/// happens to be installed.
///
/// Loaded from `assets/fonts/` rather than `include_bytes!`, so the fonts stay
/// out of git history (see `scripts/setup/fetch-fonts.*`). A missing file is not fatal: the
/// family simply does not register and the stacks in [`FontChoice::stack`] fall
/// through to whatever the OS provides.
///
/// **Each family is a pair.** None of them carries an `ital`/`slnt` axis, so
/// without the italic file `Ctrl+I` gets fontique's 14° faux skew — a slanted
/// roman rather than real italic letterforms. Registering both under one family
/// name is what lets it pick the right face instead.
pub const NOTO_KR_FILE: &str = "NotoSansKR-Regular.ttf";
pub const PHOSPHOR_FILE: &str = "Phosphor.ttf";
/// Phosphor's Fill weight. **A separate family, not a weight of the one above**
/// — it is a separate file at the *same* codepoints, which is how Phosphor
/// ships it, so asking the regular family for a heavier weight would only get
/// fontique's faux bold.
pub const PHOSPHOR_FILL_FILE: &str = "Phosphor-Fill.ttf";
pub const NOTO_KR_FAMILY: &str = "Noto Sans KR";

pub const INTER_FAMILY: &str = "Inter";
pub const SOURCE_SANS_FAMILY: &str = "Source Sans 3";
pub const JAKARTA_FAMILY: &str = "Plus Jakarta Sans";
pub const PLEX_FAMILY: &str = "IBM Plex Sans";
pub const POPPINS_FAMILY: &str = "Poppins";
pub const MANROPE_FAMILY: &str = "Manrope";
pub const SOURCE_SERIF_FAMILY: &str = "Source Serif 4";
pub const LORA_FAMILY: &str = "Lora";
pub const NUNITO_FAMILY: &str = "Nunito";
pub const JETBRAINS_MONO_FAMILY: &str = "JetBrains Mono";
pub const SOURCE_CODE_FAMILY: &str = "Source Code Pro";

/// A bundled family and the shape of its delivery.
///
/// Replaces a flat `(roman, italic, family)` tuple because not every family
/// ships that shape:
/// - **Variable** families ship one variable-roman file and one variable-italic
///   file. Both register under one family name with `style: None`, so fontique
///   picks the italic member for `Ctrl+I`.
/// - **Static** families ship a per-weight static instance set (Poppins); the
///   italic members are separate files. fontique matches the nearest weight.
/// - **RomanOnly** families ship a variable roman with no italic face at all
///   (Manrope). `Ctrl+I` then faux-skews — accepted and documented per family.
pub enum BundledFamily {
    Variable {
        roman: &'static str,
        italic: &'static str,
        family: &'static str,
    },
    Static {
        files: &'static [&'static str],
        family: &'static str,
    },
    RomanOnly {
        roman: &'static str,
        family: &'static str,
    },
}

impl BundledFamily {
    pub fn family(self) -> &'static str {
        match self {
            BundledFamily::Variable { family, .. }
            | BundledFamily::Static { family, .. }
            | BundledFamily::RomanOnly { family, .. } => family,
        }
    }
}

/// Every bundled text family.
///
/// One list, so registration and [`FontChoice`] cannot disagree about what is
/// available. Order is sans → serif → rounded → mono, matching the order
/// [`FontChoice::ALL`] groups them for a picker.
pub const BUNDLED_FAMILIES: &[BundledFamily] = &[
    // sans
    BundledFamily::Variable {
        roman: "Inter.ttf",
        italic: "Inter-Italic.ttf",
        family: INTER_FAMILY,
    },
    BundledFamily::Variable {
        roman: "SourceSans3.ttf",
        italic: "SourceSans3-Italic.ttf",
        family: SOURCE_SANS_FAMILY,
    },
    BundledFamily::Variable {
        roman: "PlusJakartaSans.ttf",
        italic: "PlusJakartaSans-Italic.ttf",
        family: JAKARTA_FAMILY,
    },
    BundledFamily::Variable {
        roman: "IBMPlexSans.ttf",
        italic: "IBMPlexSans-Italic.ttf",
        family: PLEX_FAMILY,
    },
    // Poppins ships only static instances per weight (no variable font); the
    // italic members are separate files, so Ctrl+I gets real italic letterforms.
    BundledFamily::Static {
        files: &[
            "Poppins-Regular.ttf",
            "Poppins-Italic.ttf",
            "Poppins-Medium.ttf",
            "Poppins-MediumItalic.ttf",
            "Poppins-SemiBold.ttf",
            "Poppins-SemiBoldItalic.ttf",
            "Poppins-Bold.ttf",
            "Poppins-BoldItalic.ttf",
        ],
        family: POPPINS_FAMILY,
    },
    // Manrope ships a variable roman but no italic face at all — Ctrl+I
    // faux-skews here. Documented in TYPOGRAPHY.md.
    BundledFamily::RomanOnly {
        roman: "Manrope.ttf",
        family: MANROPE_FAMILY,
    },
    // serif
    BundledFamily::Variable {
        roman: "SourceSerif4.ttf",
        italic: "SourceSerif4-Italic.ttf",
        family: SOURCE_SERIF_FAMILY,
    },
    BundledFamily::Variable {
        roman: "Lora.ttf",
        italic: "Lora-Italic.ttf",
        family: LORA_FAMILY,
    },
    // rounded
    BundledFamily::Variable {
        roman: "Nunito.ttf",
        italic: "Nunito-Italic.ttf",
        family: NUNITO_FAMILY,
    },
    // mono
    BundledFamily::Variable {
        roman: "JetBrainsMono.ttf",
        italic: "JetBrainsMono-Italic.ttf",
        family: JETBRAINS_MONO_FAMILY,
    },
    BundledFamily::Variable {
        roman: "SourceCodePro.ttf",
        italic: "SourceCodePro-Italic.ttf",
        family: SOURCE_CODE_FAMILY,
    },
];

/// Icon size in the document toolbar, where an icon *is* the control.
/// The caption row has its own [`CAPTION_ICON`] size.
#[allow(dead_code)]
pub const ICON_SIZE: f32 = 17.0;

/// A typeface the user can pick.
///
/// **Five independent things choose from this list**, and they are deliberately
/// not the same setting:
///
/// - the **app font** — the chrome, via [`ui_font`] / [`set_ui_font`], persisted
///   in `Settings`;
/// - the **body** font of a document — `theme::body_font()`;
/// - the **headings** font of a document — `theme::headings_font()`;
/// - the **code** font (code blocks and inline code) — `theme::code_font()`.
///
/// - the **chat** font — the AI chat's messages and composer, via
///   [`chat_font`], which follows the app font until chosen.
///
/// Sharing the list is the point: whatever role a face can fill, any role can.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug, Default)]
pub enum FontChoice {
    // sans
    #[default]
    Inter,
    SourceSans3,
    PlusJakartaSans,
    IbmPlexSans,
    Poppins,
    Manrope,
    // serif
    SourceSerif4,
    Lora,
    // rounded
    Nunito,
    // mono
    JetBrainsMono,
    SourceCodePro,
    Mono,
    // The platform's own UI face — SF Pro on macOS, Segoe UI on Windows —
    // resolved through the `system-ui` generic every sans stack already
    // carries as its fallback. Appended, not inserted: the role globals store
    // an *index* into [`Self::ALL`], so a mid-list insertion silently reseats
    // every persisted choice.
    System,
    /// A family installed on this computer, picked by name. Not in
    /// [`Self::ALL`]: its name, stack and class are the interner's
    /// ([`installed_fonts::resolve`](crate::installed_fonts::resolve)).
    Installed(crate::installed_fonts::InstalledId),
}

/// The class a family belongs to, so a picker can group families and a role can
/// filter them (the code role offers the mono class by default).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FontClass {
    Sans,
    Serif,
    Rounded,
    Mono,
}

impl FontChoice {
    pub const ALL: [FontChoice; 13] = [
        Self::Inter,
        Self::SourceSans3,
        Self::PlusJakartaSans,
        Self::IbmPlexSans,
        Self::Poppins,
        Self::Manrope,
        Self::SourceSerif4,
        Self::Lora,
        Self::Nunito,
        Self::JetBrainsMono,
        Self::SourceCodePro,
        Self::Mono,
        Self::System,
    ];

    /// Which class a family belongs to — sans, serif, rounded, or mono. A picker
    /// groups by this; the code role offers the mono class by default.
    pub fn class(self) -> FontClass {
        match self {
            Self::Inter
            | Self::SourceSans3
            | Self::PlusJakartaSans
            | Self::IbmPlexSans
            | Self::Poppins
            | Self::Manrope => FontClass::Sans,
            Self::System => FontClass::Sans,
            Self::SourceSerif4 | Self::Lora => FontClass::Serif,
            Self::Nunito => FontClass::Rounded,
            Self::JetBrainsMono | Self::SourceCodePro | Self::Mono => FontClass::Mono,
            // A serif face is not detected; it only affects grouping.
            Self::Installed(id) => {
                if crate::installed_fonts::interned(id).monospace {
                    FontClass::Mono
                } else {
                    FontClass::Sans
                }
            }
        }
    }

    /// A CSS-style family list. parley resolves it **per character**, so the
    /// tail below adds script coverage the Latin faces do not have without
    /// touching a single Latin glyph: a family that is not installed simply
    /// does not match, and the next one is tried.
    ///
    /// **The Simplified Chinese faces come before Noto Sans KR**, and that
    /// order is the whole point. Noto Sans KR carries most Han and *not* the
    /// Simplified-only forms — 简 among them — so with KR first the word
    /// 简体中文 reached the screen as a tofu box followed by three correct
    /// characters, in the language picker, as the name of a language.
    ///
    /// What this cannot fix is **Han unification**: a static list has to choose
    /// one regional face for characters Chinese and Japanese share, so a long
    /// Japanese passage may take Simplified forms from the Chinese face. Doing
    /// that properly means ordering the stack by the language being drawn, and
    /// that is on the roadmap rather than here.
    pub fn stack(self) -> &'static str {
        /// Everything after the chosen family. Written once, appended by
        /// `concat!` so each arm below stays a single literal.
        macro_rules! with_scripts {
            ($head:literal) => {
                concat!(
                    $head,
                    ", Microsoft YaHei UI, Microsoft YaHei, PingFang SC, Noto Sans CJK SC",
                    ", Noto Sans SC, Yu Gothic UI, Hiragino Sans, Noto Sans KR",
                    ", Noto Sans Arabic, Segoe UI, Geeza Pro"
                )
            };
        }
        match self {
            Self::Inter => with_scripts!("Inter, system-ui, sans-serif"),
            Self::SourceSans3 => with_scripts!("Source Sans 3, system-ui, sans-serif"),
            Self::PlusJakartaSans => with_scripts!("Plus Jakarta Sans, system-ui, sans-serif"),
            Self::IbmPlexSans => with_scripts!("IBM Plex Sans, system-ui, sans-serif"),
            Self::Poppins => with_scripts!("Poppins, system-ui, sans-serif"),
            Self::Manrope => with_scripts!("Manrope, system-ui, sans-serif"),
            Self::SourceSerif4 => with_scripts!("Source Serif 4, Georgia, serif"),
            Self::Lora => with_scripts!("Lora, Georgia, serif"),
            Self::Nunito => with_scripts!("Nunito, system-ui, sans-serif"),
            Self::JetBrainsMono => with_scripts!(
                "JetBrains Mono, ui-monospace, Cascadia Mono, Menlo, Consolas, Segoe UI Symbol, Apple Symbols, Noto Sans Symbols 2, monospace"
            ),
            Self::SourceCodePro => with_scripts!(
                "Source Code Pro, ui-monospace, Cascadia Mono, Menlo, Consolas, Segoe UI Symbol, Apple Symbols, Noto Sans Symbols 2, monospace"
            ),
            Self::Mono => {
                with_scripts!(
                    "ui-monospace, Cascadia Mono, Menlo, Consolas, Segoe UI Symbol, Apple Symbols, Noto Sans Symbols 2, monospace"
                )
            }
            // The generic alone: fontique maps it to "System Font"/".SF NS" on
            // macOS and "Segoe UI" on Windows, so the arm needs no platform
            // names of its own.
            Self::System => with_scripts!("system-ui, sans-serif"),
            Self::Installed(id) => crate::installed_fonts::interned(id).role_stack,
        }
    }

    /// The weight to render this family at by default.
    ///
    /// **500, except for the mono class** — and the exception is not taste.
    /// vello does no gamma correction or stem darkening, so every face renders
    /// lighter here than the same face does in a native control; a real Medium
    /// is the main way back. The sans/serif/rounded families are variable, so
    /// fontique turns a request for 500 into a genuine `wght` axis position.
    ///
    /// The mono families ask for **400** even when bundled and variable:
    /// monospaced glyphs read heavy fast, and code is the thing rendered in
    /// them. `Mono` itself resolves to *system* faces with no `wght` axis, where
    /// 500 would instead set `embolden` and stroke a second pass — faux bold.
    /// See [`Self::weight_for`] for the heading case.
    ///
    /// **And the 500 is the dark appearance's.** The sans, serif and rounded
    /// families take their weight from the theme on screen
    /// ([`themes::Appearance::body_weight`]): a light ground gets a real
    /// Regular, because the same missing correction that thins light text
    /// thickens dark text. A theme change lays every row out again, so the
    /// weight follows it.
    pub fn weight(self) -> f32 {
        self.weight_in(themes::active().appearance)
    }

    /// [`weight`](Self::weight) under a named appearance, for a caller that
    /// is not asking about the theme on screen.
    pub fn weight_in(self, appearance: themes::Appearance) -> f32 {
        // **`System` asks for 400, not the sans 500**, for the `Mono` reason
        // in the paragraph above seen from the sans side: Segoe UI is a static
        // family, so 500 would set `embolden` and stroke a faux-bold second
        // pass — and 400 is what both platforms set their own chrome in, which
        // is the whole point of choosing the system face.
        // An installed family is the same case: most are static, and 500 on
        // a static face is faux bold.
        if matches!(self, Self::System | Self::Installed(_)) {
            return 400.0;
        }
        match self.class() {
            FontClass::Mono => 400.0,
            _ => appearance.body_weight(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Inter => "Inter",
            Self::SourceSans3 => "Source Sans",
            Self::PlusJakartaSans => "Jakarta",
            Self::IbmPlexSans => "Plex",
            Self::Poppins => "Poppins",
            Self::Manrope => "Manrope",
            Self::SourceSerif4 => "Source Serif",
            Self::Lora => "Lora",
            Self::Nunito => "Nunito",
            Self::JetBrainsMono => "JetBrains Mono",
            Self::SourceCodePro => "Source Code",
            Self::Mono => "System Mono",
            Self::System => "System",
            Self::Installed(id) => crate::installed_fonts::interned(id).name,
        }
    }

    /// The name this is written as in the settings file. Stable — it survives a
    /// restart, so renaming one silently resets whoever had it chosen.
    pub fn key(self) -> &'static str {
        match self {
            Self::Inter => "inter",
            Self::SourceSans3 => "sourcesans3",
            Self::PlusJakartaSans => "plusjakartasans",
            Self::IbmPlexSans => "ibmplexsans",
            Self::Poppins => "poppins",
            Self::Manrope => "manrope",
            Self::SourceSerif4 => "sourceserif4",
            Self::Lora => "lora",
            Self::Nunito => "nunito",
            Self::JetBrainsMono => "jetbrainsmono",
            Self::SourceCodePro => "sourcecodepro",
            Self::Mono => "mono",
            Self::System => "system",
            // Not a bundled key: an installed family is saved by its name,
            // through the role's `FontSetting`, never through this.
            Self::Installed(_) => "installed",
        }
    }

    /// An unknown name is the default rather than an error: the settings file is
    /// hand-editable and best-effort by design.
    pub fn parse(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|c| c.key() == s)
            .unwrap_or_default()
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|c| *c == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    /// The weight a block is drawn at: heavier for a heading, and the family's
    /// own default for body text.
    ///
    /// Headings use the person's weight preference at every level. A static
    /// family without that weight uses the font system's nearest available face.
    pub fn weight_for(self, heading: Option<u8>) -> f32 {
        match (self, heading) {
            (_, None) => self.weight(),
            (_, Some(_)) => heading_weight() as f32,
        }
    }
}
/// A highlight colour by the name a document stores. Unknown names fall back to
/// the first swatch rather than vanishing — a colour this build does not know
/// about was still a deliberate highlight, and hiding it would lose the mark.
pub fn highlight(name: &str) -> Color {
    let set = p().highlights;
    set.iter()
        .find(|(n, _)| *n == name)
        .map(|(_, c)| *c)
        .unwrap_or(set[0].1)
}

/// The swatch names a picker offers, in order.
pub fn highlight_names() -> [&'static str; 4] {
    p().highlights.map(|(n, _)| n)
}

/// A workspace or profile color stored as a preset name or a custom `#RRGGBB`.
///
/// `None` for a name this build does not know — the opposite of
/// [`highlight`], and deliberately. A highlight falls back to the first swatch
/// because the alternative is losing a mark the user made in their text. A
/// workspace chip is an identity: showing the *wrong* colour would say this is a
/// different workspace than it is, which is worse than showing none. The caller
/// draws a neutral dot instead, and a build that knows the name draws it right.
pub fn workspace_color(name: &str) -> Option<Color> {
    workspace_color_in(name, p())
}

pub fn workspace_color_in(name: &str, palette: &Palette) -> Option<Color> {
    if let Some(hex) = name.strip_prefix('#') {
        return (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| u32::from_str_radix(hex, 16).ok().map(rgb_hex))
            .flatten();
    }
    palette
        .workspace_colors
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, c)| *c)
}

/// Pick a readable letter color on an arbitrary tile background.
pub fn tile_ink(background: Color) -> Color {
    let black = rgb_hex(0);
    let white = rgb_hex(0xffffff);
    if crate::inspect::contrast(black, background) >= crate::inspect::contrast(white, background) {
        black
    } else {
        white
    }
}

/// The workspace swatch names, in the order the picker offers them.
pub fn workspace_color_names() -> [&'static str; 10] {
    p().workspace_colors.map(|(n, _)| n)
}

pub const FONT_SIZE: f32 = 16.0;
pub const LINE_HEIGHT: f32 = 1.5;

/// One step on the type scale: how big, how much leading, and how much space
/// opens above the block.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct TypeStep {
    pub size: f32,
    /// A multiple of [`size`](Self::size), the way [`LINE_HEIGHT`] is of
    /// [`FONT_SIZE`] — parley wants `LineHeight::FontSizeRelative`.
    pub line_height: f32,
    pub space_above: f32,
}

/// The heading ramp, H1 first.
///
/// Three numbers rather than one, because they do not move together. **Size**
/// steps by roughly a major third off the 16px body — 20, 24, 30 — and then
/// stops: H4 is one small notch above body and is carried by weight instead,
/// because a fifth size between 16 and 20 is a difference nobody sees. H5 is
/// body size and H6 is *below* it, which is what those levels are for.
/// **Leading tightens as size grows**: 30px at the body's 1.5 is a 45px line box
/// and reads double-spaced. **Space above is about the heading's own size** —
/// the classical rule — and there is none below, since the following
/// paragraph's own line box is already the gap.
const HEADINGS: [TypeStep; 6] = [
    TypeStep {
        size: 30.0,
        line_height: 1.25,
        space_above: 28.0,
    },
    TypeStep {
        size: 24.0,
        line_height: 1.30,
        space_above: 24.0,
    },
    TypeStep {
        size: 20.0,
        line_height: 1.35,
        space_above: 20.0,
    },
    TypeStep {
        size: 17.0,
        line_height: 1.45,
        space_above: 16.0,
    },
    TypeStep {
        size: 16.0,
        line_height: 1.50,
        space_above: 14.0,
    },
    TypeStep {
        size: 14.0,
        line_height: 1.50,
        space_above: 12.0,
    },
];

static HEADING_WEIGHT: AtomicU16 =
    AtomicU16::new(koru_settings::text_rendering::DEFAULT_HEADING_WEIGHT);

/// Requested weight of document headings and titles; body and UI are independent.
pub fn heading_weight() -> u16 {
    preview::previewed(preview::PreviewSlot::HeadingWeight)
        .and_then(|value| u16::try_from(value).ok())
        .unwrap_or_else(chosen_heading_weight)
}

pub fn chosen_heading_weight() -> u16 {
    HEADING_WEIGHT.load(Ordering::Relaxed)
}

pub fn set_heading_weight(weight: u16) {
    if matches!(weight, 500 | 600) {
        HEADING_WEIGHT.store(weight, Ordering::Relaxed);
        preview::clear(preview::PreviewSlot::HeadingWeight);
    }
}

/// The step a document's title row is drawn at.
///
/// A level on the ramp above rather than a size of its own, so the title sits
/// *on* the type scale instead of beside it. It is deliberately not H1: a
/// document that opens with an H1 heading of its own should not be competing
/// with its own name for the largest thing on the page. One constant, because
/// "H2 for now" is a decision somebody will want to revisit.
pub const TITLE_LEVEL: u8 = 2;

/// The air a document's title keeps between itself and the first paragraph.
///
/// Prose does not nest, so there is no depth to separate the name from what
/// follows it — this gap is the separation, and it belongs to the title the
/// way a heading's `space_above` belongs to the heading: the row after it
/// claims nothing.
pub const TITLE_GAP_BELOW: f32 = 40.0;

/// The step a block is set at: a heading level 1–6, or `None` for body text.
///
/// Keyed by the **level** rather than by a `Heading`, because this crate names
/// no nodes — `koru-core` is not a dependency and must not become one. An
/// out-of-range level cannot arrive (`Heading::from_level` clamps at the schema
/// boundary), but it clamps here too rather than panicking in a draw path.
pub fn type_step(heading: Option<u8>) -> TypeStep {
    match heading {
        Some(level) => HEADINGS[(level.clamp(1, 6) - 1) as usize],
        None => TypeStep {
            size: FONT_SIZE,
            line_height: LINE_HEIGHT,
            space_above: 0.0,
        },
    }
}

/// [`type_step`] at a document's text scale: the body size over
/// [`FONT_SIZE`], at [`Density::Normal`].
///
/// **One factor for the whole ramp.** Size and the space above scale; leading
/// is a ratio and does not, so H1 stays 1.875 × the body at every size and the
/// rhythm between blocks holds. Not rounded: parley sets fractional sizes, and
/// rounding would bend the ramp at the odd sizes.
pub fn type_step_at(heading: Option<u8>, scale: f32) -> TypeStep {
    type_step_for(heading, scale, Density::Normal)
}

/// [`type_step_at`] with `density` applied to vertical spacing and leading.
///
/// Font `size` is never changed by `density`; `Compact` tightens only
/// `line_height` and `space_above`.
pub fn type_step_for(heading: Option<u8>, scale: f32, density: Density) -> TypeStep {
    let step = type_step(heading);
    TypeStep {
        size: step.size * scale,
        line_height: density.doc_leading(step.line_height),
        space_above: step.space_above * scale * density.doc_space_above_scale(),
    }
}

// --------------------------------------------------- the document text size
//
// The person's body size for documents, a process global for the same reason
// the font roles are: layout reads it in leaf calls that have no settings to
// be handed. A document's `Body` decides whether to follow it — the chat
// composer is an editor too, and is pinned at the base size.

/// The size the person chose, in px; `0` while it follows the default.
static DOC_TEXT_SIZE: AtomicU8 = AtomicU8::new(0);

/// Set the chosen size, or `None` to follow the default. Clears any preview.
pub fn set_doc_text_size(px: Option<u8>) {
    DOC_TEXT_SIZE.store(px.unwrap_or(0), Ordering::Relaxed);
    preview::clear(preview::PreviewSlot::DocTextSize);
}

/// The person's choice, or `None` while the default applies. What Settings
/// saves and ticks; never the preview.
pub fn chosen_doc_text_size() -> Option<u8> {
    match DOC_TEXT_SIZE.load(Ordering::Relaxed) {
        0 => None,
        px => Some(px),
    }
}

/// The body size documents are laid out at now: a preview, the choice, or
/// the default.
pub fn doc_text_size() -> f32 {
    preview::previewed(preview::PreviewSlot::DocTextSize)
        .and_then(|px| u8::try_from(px).ok())
        .or_else(chosen_doc_text_size)
        .map_or(koru_settings::DocTextSize::DEFAULT.px() as f32, f32::from)
}

/// [`doc_text_size`] as a factor of the base ramp.
pub fn doc_scale() -> f32 {
    doc_text_size() / FONT_SIZE
}

// -------------------------------------------------------- the app text size
//
// The person's size for the app's own text — menus, the sidebar, controls,
// chats — a process global for the reason the document's is. Every chrome
// role steps from it, each to a whole pixel size, so larger text stays on the
// pixel grid where zooming to 110 % set every size between pixels (Steven,
// 2026-12-01). Documents keep their own size; the window's layout does not
// move. It is not previewed: a list that grows its own rows under the
// pointer as the light moves cannot be read.

/// The size the person chose, in px; `0` while it follows the default.
static APP_TEXT_SIZE: AtomicU8 = AtomicU8::new(0);

/// Set the chosen size, or `None` to follow the default.
pub fn set_app_text_size(px: Option<u8>) {
    APP_TEXT_SIZE.store(px.unwrap_or(0), Ordering::Relaxed);
}

/// The person's choice, or `None` while the default applies.
pub fn chosen_app_text_size() -> Option<u8> {
    match APP_TEXT_SIZE.load(Ordering::Relaxed) {
        0 => None,
        px => Some(px),
    }
}

/// The app's text size now: the choice, or the default.
pub fn app_text_size() -> f32 {
    chosen_app_text_size().map_or(koru_settings::AppTextSize::DEFAULT.px() as f32, f32::from)
}

/// `metrics`, a chrome step drawn for the default 14 px, at the app's text
/// size: size and leading grow by the same factor, each rounded to a whole
/// pixel. At the default it is `metrics` exactly.
pub fn app_metrics(metrics: TextMetrics) -> TextMetrics {
    app_metrics_at(metrics, app_text_size())
}

/// [`app_metrics`] at an app text size of `px`.
pub fn app_metrics_at(metrics: TextMetrics, px: f32) -> TextMetrics {
    let base = koru_settings::AppTextSize::DEFAULT.px() as f32;
    if px == base {
        return metrics;
    }
    let factor = px / base;
    TextMetrics::new(
        (metrics.size * factor).round(),
        (metrics.line_height * factor).round(),
    )
}

/// Application UI and terminal metrics at `density` and `app_px` (before any
/// per-terminal zoom).
///
/// Font size always matches the configured app text size (`app_px`); `Compact`
/// tightens line height only (`14/18` vs `14/20` at the 14 px base, scaled to
/// whole pixels).
pub fn ui_metrics_at(density: Density, app_px: f32) -> TextMetrics {
    let base = match density {
        Density::Compact => {
            TextMetrics::new(text_metrics::UI_BODY.size, text_metrics::SM.line_height)
        }
        Density::Normal | Density::Comfortable => text_metrics::UI_BODY,
    };
    app_metrics_at(base, app_px)
}

/// The document measurements that grow with its text.
///
/// Whose font an editor's text is set in.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum TextFace {
    /// The document font roles: body, headings, code.
    #[default]
    Document,
    /// The chat font ([`chat_font`]), which is the body font until chosen; a
    /// code block keeps the code font.
    Chat,
}

/// The checkbox and its column, a bullet, the gap after a list marker, a code
/// block's padding, the `+` affordance's glyph and a body line: what the eye
/// reads as part of the text. The page's own geometry — the margins, the
/// indent per level, the page width, the affordance lane — stays put, so a
/// larger size gets fewer words per line, as a larger font does anywhere.
///
/// `density` tightens vertical rhythm (`line`, `title_gap`, `code_pad`,
/// `row_gap`, and heading `space_above`) without changing font sizes or
/// glyph-scaled horizontal geometry.
///
/// Paint, hit-testing and accessibility bounds all read one of these, so a
/// checkbox cannot be drawn at one size and answer clicks at another.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct DocMetrics {
    /// The body size over [`FONT_SIZE`].
    pub scale: f32,
    /// Display density applied to vertical leading and block spacing.
    pub density: Density,
    /// Whose font the text is set in: the document's, or the app's.
    pub face: TextFace,
    pub checkbox: f32,
    /// Checkbox column to text column, [`GUTTER`] at the base size.
    pub gutter: f32,
    pub bullet_r: f32,
    pub marker_gap: f32,
    pub code_pad: f32,
    pub code_pad_x: f32,
    /// The `+` affordance's glyph size.
    pub glyph: f32,
    /// One line of body text.
    pub line: f32,
    pub title_gap: f32,
    /// Vertical gap between consecutive document rows.
    pub row_gap: f32,
}

impl DocMetrics {
    /// The measurements at the base size — every document before this
    /// setting existed, and `TextScale::Fixed(1.0)`.
    pub const BASE: Self = Self::at(1.0);

    pub const fn at(scale: f32) -> Self {
        Self::at_density(scale, Density::Normal)
    }

    pub const fn at_density(scale: f32, density: Density) -> Self {
        Self {
            scale,
            density,
            face: TextFace::Document,
            checkbox: CHECKBOX_SIZE * scale,
            gutter: GUTTER * scale,
            bullet_r: BULLET_R * scale,
            marker_gap: MARKER_GAP * scale,
            code_pad: CODE_PAD * scale * density.doc_block_pad_scale(),
            code_pad_x: CODE_PAD_X * scale,
            glyph: FONT_SIZE * scale,
            line: FONT_SIZE * density.doc_leading(LINE_HEIGHT) * scale,
            title_gap: TITLE_GAP_BELOW * scale * density.doc_title_gap_scale(),
            row_gap: density.doc_row_gap(),
        }
    }

    /// **The chat's own text**, for the chat composer: the chat font, at
    /// the app's text size and density ([`role::ui`]), so what is typed reads
    /// like the messages above it. The face follows the document body font;
    /// the size stays the app's (Steven, 2026-12-01: "it should be 14px like
    /// the app does"), and Compact tightens leading only.
    pub fn chat() -> Self {
        Self {
            face: TextFace::Chat,
            ..Self::at_density(role::ui().metrics.size / FONT_SIZE, density())
        }
    }

    /// The step a block is set at, at these metrics' scale and density.
    pub fn step(&self, heading: Option<u8>) -> TypeStep {
        type_step_for(heading, self.scale, self.density)
    }
}

// ------------------------------------------------------------- the type system
//
// A two-layer system, the way Tailwind pairs a size scale with semantic names.
//
// Layer 1 is `text_metrics` — a `TextMetrics { size, line_height }` per tier,
// with absolute leading (not multipliers), so a tier carries its intended
// rhythm. Layer 2 is `role` — semantic names for *what a label is* (a hint, a
// row, the default UI, the document body), which is what call sites use. Roles
// return a `TextStyle` (metrics + a typed `FontWeight`), so a layout call never
// receives a bare `f32` size or a `weight_bold: bool`.
//
// `role::ui()`, `role::terminal()` and `role::body()` are density-aware (they
// read `density()` for leading only, never font size); every chrome role — all
// but `body` and `page_title` — is set from the app text size
// ([`app_metrics`] / [`ui_metrics_at`]); the rest are stable. See
// `docs/features/design/TYPOGRAPHY.md` for the full reference.

/// A size and an absolute line height, the way Tailwind pairs `text-sm` with
/// `leading`. A tier is a value of this type, not a bare `f32`.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct TextMetrics {
    pub size: f32,
    pub line_height: f32,
}

impl TextMetrics {
    pub const fn new(size: f32, line_height: f32) -> Self {
        Self { size, line_height }
    }
}

/// A typed font weight. Used in place of a bare `f32` so a call site reads
/// `FontWeight::SemiBold` rather than `600.0`. The numeric value is what
/// `push_axes` hands to parley at the one low-level seam.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum FontWeight {
    Regular,
    #[default]
    Medium,
    SemiBold,
    Bold,
}

impl FontWeight {
    pub const fn value(self) -> f32 {
        match self {
            Self::Regular => 400.0,
            Self::Medium => 500.0,
            Self::SemiBold => 600.0,
            Self::Bold => 700.0,
        }
    }
}

/// A complete chrome text style: metrics and a typed weight. Every role
/// returns one; `simple_layout` takes one.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct TextStyle {
    pub metrics: TextMetrics,
    pub weight: FontWeight,
}

impl TextStyle {
    pub const fn new(metrics: TextMetrics, weight: FontWeight) -> Self {
        Self { metrics, weight }
    }
    /// Override the weight, keeping the metrics (e.g. a Semibold title at the
    /// UI metrics).
    pub const fn with_weight(self, weight: FontWeight) -> Self {
        Self {
            metrics: self.metrics,
            weight,
        }
    }
}

/// Layer 1 — the size/leading scale.
///
/// Named by domain so the two "bases" cannot be confused: `UI_BODY` (the
/// default application UI, 14/20) and `DOC_BODY` (the body-sized chrome role,
/// 16/24). Density adjusts leading and spacing without altering font size.
pub mod text_metrics {
    use super::TextMetrics;

    pub const MICRO: TextMetrics = TextMetrics::new(11.0, 14.0);
    pub const XS: TextMetrics = TextMetrics::new(12.0, 16.0);
    pub const SM: TextMetrics = TextMetrics::new(13.0, 18.0);
    pub const UI_BODY: TextMetrics = TextMetrics::new(14.0, 20.0);
    /// A chrome heading — a popover page's *WORKSPACES · n*. Chrome leading,
    /// tighter than the document's at the same size (E74).
    pub const UI_HEADING: TextMetrics = TextMetrics::new(16.0, 22.0);
    /// A chrome title — the explore pane's app name, level with the rail's
    /// Home square (E74; 18 after 22 read too large on screen, E77).
    pub const UI_TITLE: TextMetrics = TextMetrics::new(18.0, 24.0);
    pub const DOC_BODY: TextMetrics = TextMetrics::new(16.0, 24.0);
    pub const LG: TextMetrics = TextMetrics::new(18.0, 26.0);
    pub const XL: TextMetrics = TextMetrics::new(20.0, 28.0);
    pub const _2XL: TextMetrics = TextMetrics::new(24.0, 32.0);
    pub const _3XL: TextMetrics = TextMetrics::new(30.0, 38.0);
}

/// Layer 2 — semantic roles. Call sites name *what a label is*; the tier (and
/// thus the tuning knob) lives here.
///
/// `ui()` and `body()` are density-aware; the rest are stable. Chrome and body
/// both default to [`FontWeight::Medium`] (today's 500); `section_heading` is
/// [`FontWeight::SemiBold`].
pub mod role {
    use super::*;

    const MEDIUM: FontWeight = FontWeight::Medium;

    /// Keyboard hints, counts, timestamps, status indicators. 11/14.
    pub fn hint() -> TextStyle {
        TextStyle::new(app_metrics(text_metrics::MICRO), MEDIUM)
    }
    /// Metadata, breadcrumbs, secondary labels. 12/16.
    pub fn meta() -> TextStyle {
        TextStyle::new(app_metrics(text_metrics::XS), MEDIUM)
    }
    /// Sidebar rows, menus, buttons, tabs, compact inputs. 13/18.
    pub fn row() -> TextStyle {
        TextStyle::new(app_metrics(text_metrics::SM), MEDIUM)
    }
    /// **A row of somebody's own words, shown in a list**: a task's title on
    /// the Tasks page. The row's size (13/18) at the *document body's*
    /// weight — 400 on a light ground, 500 on a dark one
    /// ([`Appearance::body_weight`]).
    ///
    /// [`row`](row) is chrome and is always 500. A task's title is content:
    /// set at 500 on a light theme it read as bolder than the same words in
    /// the document beside it, which is the fault the body's weight was
    /// corrected for.
    pub fn content_row() -> TextStyle {
        let weight = match themes::active().appearance {
            Appearance::Light => FontWeight::Regular,
            Appearance::Dark => FontWeight::Medium,
        };
        TextStyle::new(app_metrics(text_metrics::SM), weight)
    }
    /// Large body, document subtitle. 18/26.
    pub fn subtitle() -> TextStyle {
        TextStyle::new(app_metrics(text_metrics::LG), MEDIUM)
    }
    /// **A page's own name, at the size a document's title is**: 24/31, bold
    /// — the type ramp's second step ([`TITLE_LEVEL`]), which is what a
    /// document's title row is set at. A list's page and a document open side
    /// by side are two pages of one app, and their names are one size
    /// (owner, 2026-11-16); the Tasks page's was the subtitle's 18.
    pub const fn page_title() -> TextStyle {
        TextStyle::new(TextMetrics::new(24.0, 31.0), FontWeight::Bold)
    }
    /// A screen's title — *Welcome to Koru*. 24/32. Drawn through
    /// `koru_ui::KoruTextTitle`, so every title is this one size.
    pub fn title() -> TextStyle {
        TextStyle::new(app_metrics(text_metrics::_2XL), MEDIUM)
    }
    /// A section heading: 14/20 at [`FontWeight::SemiBold`]. Defined so the
    /// hierarchy is explicit (meta → row → section heading → subtitle); the
    /// welcome-tab headers are pointed at it in a follow-up, not by the
    /// migration.
    pub fn section_heading() -> TextStyle {
        TextStyle::new(app_metrics(text_metrics::UI_BODY), FontWeight::SemiBold)
    }
    /// The explore pane's title — the app's name over its nav, level with
    /// the rail's Home square: `UI_TITLE` 18/24, Medium (the review's notes,
    /// E72, E74 and E77, after ChatGPT's sidebar title). Drawn in the rows'
    /// ink, `text_dim`, so the name and its rows read as one column.
    pub fn pane_title() -> TextStyle {
        TextStyle::new(app_metrics(text_metrics::UI_TITLE), MEDIUM)
    }
    /// A popover page's heading — *WORKSPACES · n*, *SWITCH TO · n*:
    /// `UI_HEADING` 16/22, Medium (the review's notes, E73 and E74; it was
    /// `hint`, 11 px).
    pub fn popover_heading() -> TextStyle {
        TextStyle::new(app_metrics(text_metrics::UI_HEADING), MEDIUM)
    }
    /// The default application UI — dialogs, settings, prominent controls.
    /// Keeps the configured app text size across densities; Compact tightens
    /// line height (`14/18` vs `14/20` at the 14 px default).
    pub fn ui() -> TextStyle {
        TextStyle::new(ui_metrics_at(density(), app_text_size()), MEDIUM)
    }
    /// Fixed-grid terminal cells. Follows the configured app text size across
    /// densities (regular weight; SGR owns bold/italic); Compact tightens cell
    /// line height (`14/18` vs `14/20` at the 14 px default).
    pub fn terminal() -> TextStyle {
        TextStyle::new(
            ui_metrics_at(density(), app_text_size()),
            FontWeight::Regular,
        )
    }
    /// Body-sized chrome fields and document previews (diff view, prompt
    /// inputs). Font size stays fixed at `DOC_BODY.size` (16 px); Compact
    /// tightens leading only (`16/21` vs `16/24`). Document editor rows use
    /// [`DocMetrics`] and [`doc_text_size`] instead.
    pub fn body() -> TextStyle {
        let m = match density() {
            Density::Compact => TextMetrics::new(text_metrics::DOC_BODY.size, 21.0),
            Density::Normal | Density::Comfortable => text_metrics::DOC_BODY,
        };
        TextStyle::new(m, MEDIUM)
    }
}

/// How a document lays out its content column. Documents only — the task
/// outline is always [`ViewMode::Full`], so the shared editor never enters a
/// page mode on the outline's behalf.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ViewMode {
    /// Content on a centred page sheet over a grey canvas — the Google
    /// Docs/Word look.
    Page,
    /// Pageless: content clamped to the page width and centred, but no sheet
    /// and a uniform background.
    Narrow,
    /// Pageless and unrestricted: content fills the viewport. Today's
    /// behaviour, and the outline's only mode.
    #[default]
    Full,
}

/// The width of the page sheet in Page mode and the content column in Narrow.
/// A constant for now — paper sizes (A4, A3, Letter, custom) live in
/// `BACKLOG.md`.
pub const PAGE_W: f32 = 820.0;
/// Grey canvas between the toolbar and the page sheet (and between the sheet
/// and the status bar) in Page mode. The rows' `MARGIN_TOP` is then the
/// inside-page top padding, so the first line sits below it.
pub const PAGE_GAP: f32 = 16.0;
/// The page sheet's corner radius. Matches the compositor's window radius
/// (`DWMWCP_ROUND`, 8px on Windows 11) so the page rounds the same as the
/// window that holds it — see `crates/koru-window/src/frame.rs`.
pub const PAGE_RADIUS: f32 = 8.0;

/// The canvas-colour presets the swatch cycles, per theme. The canvas is the
/// area *around* the page, so every preset is darker than the page surface
/// (`bg`) by a visible margin — the page reads as sitting on it. The dark set
/// mirrors the light set's contrast: light presets sit ~20-30 below white, dark
/// presets ~10-15 below the dark `bg` (`0x19`), so neither theme has a canvas
/// that disappears into the page (which is what happened when a dark preset
/// landed lighter than the page).
pub const CANVAS_PRESETS_LIGHT: [[u8; 4]; 3] = [
    [0xE8, 0xE9, 0xED, 0xFF], // cool grey
    [0xE9, 0xE2, 0xD3, 0xFF], // warm cream
    [0xE0, 0xE7, 0xE5, 0xFF], // soft slate
];
pub const CANVAS_PRESETS_DARK: [[u8; 4]; 3] = [
    [0x0C, 0x0C, 0x0E, 0xFF], // cool dark
    [0x10, 0x0C, 0x09, 0xFF], // warm dark
    [0x0A, 0x0E, 0x12, 0xFF], // slate dark
];

/// The canvas-colour presets for the active theme.
pub fn canvas_presets() -> &'static [[u8; 4]; 3] {
    themes::active().canvas_presets
}

impl ViewMode {
    /// The width rows lay out against: the page width in Page/Narrow, the whole
    /// viewport in Full. Rows are laid out in this width starting at `x = 0`;
    /// [`content_x`](Self::content_x) is what centres the column at draw time.
    pub fn effective_w(self, vw: f32) -> f32 {
        match self {
            Self::Full => vw,
            Self::Page | Self::Narrow => vw.min(PAGE_W),
        }
    }

    /// How far the centred content column is inset from the viewport's left
    /// edge. Zero in Full.
    pub fn content_x(self, vw: f32) -> f32 {
        match self {
            Self::Full => 0.0,
            Self::Page | Self::Narrow => ((vw - self.effective_w(vw)) * 0.5).max(0.0),
        }
    }
}

/// Left edge of the page margin — where the affordance lane begins.
pub const MARGIN_X: f32 = 28.0;
/// The lane between the page margin and the checkbox column, reserved for a
/// row's affordances: the insert `+` and the drag grip, in that order.
///
/// It exists because those two do not fit in `MARGIN_X` alone. The grip sits at
/// `checkbox_x - GRIP_W - 6`, which is x ∈ [10, 22] without this — leaving the
/// `+` nowhere to go but negative x, which is off the viewport in Full mode
/// rather than merely in the margin. Folded into [`geometry::text_x`] and
/// [`geometry::checkbox_x`] so there is still one arithmetic, and subtracted
/// from the right in `rowlayout::build_row` so the column stays symmetric.
///
/// [`geometry::text_x`]: crate::geometry::text_x
/// [`geometry::checkbox_x`]: crate::geometry::checkbox_x
pub const AFFORDANCE_W: f32 = 28.0;
/// How far the block-selection chip extends past the text column, on both sides.
///
/// Named because drawing the chip and placing the title's trailing action both
/// need this edge; a local `6.0` in one of them is how the icon sat past the
/// highlight.
pub const ROW_SELECTED_PAD: f32 = 6.0;
/// A square affordance in that lane — the insert `+`, and the title row's
/// page-settings `…`.
pub const AFFORDANCE_BTN: f32 = 20.0;
/// Distance from the checkbox column to the text column.
pub const GUTTER: f32 = 24.0;
/// Horizontal offset added per indent level.
pub const INDENT_W: f32 = 24.0;
pub const MARGIN_TOP: f32 = 24.0;
/// Extra vertical breathing room between tasks.
pub const TASK_GAP: f32 = 2.0;

pub const CHECKBOX_SIZE: f32 = 13.0;
/// Radius of a list bullet, centred on the line's body height.
pub const BULLET_R: f32 = 2.4;
/// Gap between the right edge of a list marker (a number, letter or roman) and
/// the text column. A bullet ignores it — it is centred, not right-aligned.
pub const MARKER_GAP: f32 = 6.0;
/// Drag handle sits in the margin, left of the checkbox column.
/// Every border chrome draws: a panel, a menu, a text field, a page sheet, a
/// swatch, a chip.
///
/// **One number, because a border is one idea.** The panels were at 1.0 and the
/// fields inside them at 1.2, which is not a distinction anybody reads as
/// deliberate — it reads as a heavy box inside a light one. What separates a
/// field from a panel edge is its *colour* (`focus_ring` against
/// `panel_border`), not its weight.
///
/// The strokes that are deliberately *not* borders stay where they are: a
/// selected image's outline is a 2px indicator, and the link glyph's 1.1 is
/// part of an icon rather than a frame around one.
pub const BORDER_W: f64 = 1.0;

/// The outline of a control — a secondary button, a text input's box — at
/// half of [`BORDER_W`].
///
/// At 1.0 a control's outline read heavier on a scaled Windows desktop than
/// in the design it follows: at 150% a logical pixel is a pixel and a half,
/// and a stroke on a half-pixel lands across two device pixels. Half lands on
/// about one, which is the design's hairline. Panels keep `BORDER_W`; what
/// tells a control from a panel edge is still its colour, `control_border`.
pub const CONTROL_BORDER_W: f64 = 0.5;

/// The air between a code block's tint and the code inside it.
///
/// Applied on all four sides — the panel is drawn `CODE_PAD` beyond the glyphs
/// each way, and `reflow` adds the same above and below so the paragraphs
/// around it do not end up inside it.
pub const CODE_PAD: f32 = 8.0;
/// How far a code block's panel reaches past its glyphs sideways.
///
/// Less than [`CODE_PAD`]: the drag grip ends six pixels before the text,
/// and a panel reaching the full pad to the left sat two pixels over it.
/// Four puts the edge between the grip and the first glyph, with air on
/// both sides; the right edge keeps the same reach so the panel is
/// symmetric. Above and below, nothing sits that close, so the vertical pad
/// stays `CODE_PAD`.
pub const CODE_PAD_X: f32 = 4.0;
/// Vertical air above and below an image block.
///
/// An image is opaque, so without this it paints over anything that hangs past
/// the previous row's line box — a link pill's descent, its selection ring.
/// `reflow` adds it the same way as [`CODE_PAD`]: once above the row and once
/// after it, so neighbours never sit flush against the picture.
pub const IMAGE_PAD: f32 = 8.0;
/// Air between a diagram block's panel and the rows around it, outside the
/// `CODE_PAD` the panel keeps inside its border.
///
/// A code block's neighbours sit `TASK_GAP` from its border, and its text
/// starts another `CODE_PAD` in, so the border reads as part of the block.
/// A drawn diagram is a figure, the way an image is: a bordered picture two
/// pixels under a paragraph's descenders reads as pressed against it.
/// `reflow` adds this the way it adds [`IMAGE_PAD`], once above and once
/// below, so the block keeps the same distance from both neighbours.
pub const DIAGRAM_AIR: f32 = 8.0;
/// Quiet air on each vertical side of a rendered table.
///
/// Four pixels per side keeps a table attached to the surrounding prose while
/// ensuring two adjacent tables have an eight-pixel boundary. This is outside
/// the row's measured height, so selection and hit-testing still end at the
/// table border rather than including invisible padding.
pub const TABLE_PAD: f32 = 4.0;
pub const GRIP_W: f32 = 12.0;
pub const GRIP_H: f32 = 14.0;
pub const CARET_W: f32 = 0.8;
/// Fraction of the typographic ink height the caret uses.
///
/// Kept because a test still measures against it, and because it names the
/// height the caret ends up near. The rect itself is now built from the two
/// constants below, each anchored to the **baseline** rather than one of them
/// being anchored to the descender — see [`caret_rect`].
pub const CARET_H_SCALE: f64 = 0.72;

/// How much of the (font) ascent the caret rises above the baseline.
///
/// Ascent fed into [`caret_rect`] is already typographic (cap height + a
/// touch, not the strut-inflated line box), so this stays near 1.0.
pub const CARET_ASCENT_SCALE: f64 = 1.0;

/// How far below the baseline it drops, as a fraction of font descent.
///
/// A small foot under the baseline (OneNote-shaped), not the full `g`/`p`
/// descender — the bar should read as "a bit taller than a capital", not the
/// full typographic ink box.
pub const CARET_DESCENT_SCALE: f64 = 0.30;

/// Caret geometry from a parley cursor box and active-run metrics.
///
/// `rise` is capHeight (preferred) or ascent. Tall bar:
///
/// ```text
/// tallTop    = baseline - rise - descent
/// tallBottom = baseline + descent
/// tallHeight = rise + 2 × descent
/// ```
///
/// Medium/Short = that height × 0.85 / 0.70, scaled about **Tall’s center**
/// (not the baseline). Never includes line gap. Selection height is independent
/// (parley line boxes). Optional `slant_deg` makes a parallelogram.
pub fn caret_rect(
    bb: BoundingBox,
    baseline: f32,
    rise: f32,
    descent: f32,
    dx: f32,
    dy: f32,
) -> Rect {
    caret_bounds(bb, baseline, rise, descent, dx, dy, 0.0)
}

/// Axis-aligned bounds of the caret (useful for hit/scroll); same as
/// [`caret_rect`] when upright.
pub fn caret_bounds(
    bb: BoundingBox,
    baseline: f32,
    rise: f32,
    descent: f32,
    dx: f32,
    dy: f32,
    slant_deg: f64,
) -> Rect {
    let (y0, y1, x_bot, _x_top, w) = caret_metrics(bb, baseline, rise, descent, dx, dy, slant_deg);
    let shift = (y1 - y0) * slant_tan(slant_deg);
    let x_top = x_bot + shift;
    let x0 = x_bot.min(x_top);
    let x1 = (x_bot + w).max(x_top + w);
    Rect::new(x0, y0, x1, y1)
}

fn slant_tan(deg: f64) -> f64 {
    if deg.abs() < 0.01 {
        0.0
    } else {
        deg.to_radians().tan()
    }
}

fn caret_metrics(
    bb: BoundingBox,
    baseline: f32,
    rise: f32,
    descent: f32,
    dx: f32,
    dy: f32,
    _slant_deg: f64,
) -> (f64, f64, f64, f64, f64) {
    let x = bb.x0 + dx as f64;
    let w = caret_w() as f64;
    let base = baseline as f64 + dy as f64;
    let rise = rise as f64;
    let descent = descent as f64;
    // Tall: one full descent above the cap (or ascent) and one below baseline.
    let tall_top = base - rise - descent;
    let tall_bot = base + descent;
    let (y0, y1) = if tall_bot > tall_top + 0.5 {
        let tall_h = tall_bot - tall_top;
        let tall_c = (tall_top + tall_bot) * 0.5;
        let h = tall_h * caret_height().scale();
        let top = tall_c - h * 0.5;
        let bot = tall_c + h * 0.5;
        (top.round(), bot.round().max(top.round() + 1.0))
    } else {
        (
            (bb.y0 + dy as f64).round(),
            (bb.y1 + dy as f64)
                .round()
                .max((bb.y0 + dy as f64).round() + 1.0),
        )
    };
    let line_top = (bb.y0 + dy as f64).min(y0);
    let line_bot = (bb.y1 + dy as f64).max(y1);
    let y0 = y0.clamp(line_top, line_bot);
    let y1 = y1.clamp(y0 + 1.0, line_bot.max(y0 + 1.0));
    (y0, y1, x, x, w)
}

/// Four corners of the caret bar as a parallelogram (TL, TR, BR, BL), for
/// slanted italic carets. Upright when `slant_deg ≈ 0`.
pub fn caret_quad(
    bb: BoundingBox,
    baseline: f32,
    ascent: f32,
    descent: f32,
    dx: f32,
    dy: f32,
    slant_deg: f64,
) -> [(f64, f64); 4] {
    let (y0, y1, x_bot, _, w) = caret_metrics(bb, baseline, ascent, descent, dx, dy, slant_deg);
    // CSS-style: top shifts right for positive italic angle (letters lean right).
    let shift = (y1 - y0) * slant_tan(slant_deg);
    let x_top = x_bot + shift;
    [(x_top, y0), (x_top + w, y0), (x_bot + w, y1), (x_bot, y1)]
}

pub const PILL_FONT_SIZE: f32 = 13.0;
pub const PILL_PAD_X: f32 = 7.0;
/// Vertical inset inside a pill: above the **ascent line** and below the
/// **descent line** (not the line box). Height is
/// `2 × pad + ascent + descent`.
pub const PILL_PAD_Y: f32 = 2.0;
/// Icon slot beside a pill label. Sized to the label's body, not the pill
/// chrome — at the label's 13 px it is a mark next to the word, not a badge
/// competing with it.
pub const PILL_ICON_W: f32 = 8.0;
pub const PILL_ICON_GAP: f32 = 4.0;
/// Widest a link pill may draw. A URL is an opaque string that an inline box
/// cannot wrap, so an unbounded one overflows the line; longer than this and
/// the pill shows the host (scheme and path dropped) instead. The full URL
/// stays one hover away.
pub const LINK_PILL_MAX_W: f32 = 300.0;

/// Height of the bottom status bar.
pub const STATUS_H: f32 = 26.0;

/// Drawn width of the overlay scrollbar thumb. Fixed — hover darkens the tone
/// ([`scrollbar_thumb_color`]), it does not fatten the bar. Hit testing uses the
/// wider [`SCROLLBAR_GUTTER_W`] lane.
pub const SCROLLBAR_W: f32 = 4.0;
/// Clickable column for the scrollbar. Wider than the drawn thumb so it is
/// easy to grab without a fat bar on the page. Opens *inward* from the thumb.
pub const SCROLLBAR_GUTTER_W: f32 = 10.0;
/// Gap between the drawn thumb and the viewport's right edge. Small on purpose
/// so the bar sits close to the window frame; the hit gutter still opens
/// *inward*. The shell's resize band is 6px and wins only the outermost pixels.
/// Halved from 2px (Steven, 2026-12-03: "move the scroll a bit to the right,
/// between current position and edge").
pub const SCROLLBAR_EDGE_CLEAR: f32 = 1.0;
pub const SCROLLBAR_MIN_THUMB: f32 = 28.0;

/// Scrollbar thumb colour: at rest, or clearly stronger while hovered/dragged.
///
/// Rest thumbs are low-alpha greys; multiplying RGB alone is nearly invisible.
/// Hover raises opacity and darkens RGB so the change reads as "active" without
/// a grab cursor or a wider bar.
pub fn scrollbar_thumb_color(active: bool) -> Color {
    scrollbar_thumb_color_in(p(), active)
}

/// [`scrollbar_thumb_color`] from `palette`: an element's own theme rather
/// than the root's.
pub fn scrollbar_thumb_color_in(palette: &Palette, active: bool) -> Color {
    let c = palette.scrollbar_thumb;
    if !active {
        return c;
    }
    let [r, g, b, a] = c.components;
    Color::new([r * 0.7, g * 0.7, b * 0.7, (a * 2.0).min(0.95)])
}

pub const PANEL_W: f32 = 258.0;
pub const PANEL_PAD: f32 = 6.0;

/// Vertical breathing room above + below a row label inside a menu/list row.
/// Named, not a magic residue, so the row height reads as "label + padding".
const ROW_PAD_V: f32 = 8.0;
/// A menu/list row = the row label's line height + breathing room. Tracks
/// `role::row()` (`text_metrics::SM`, 13/18), so it stays in lockstep with the
/// row tier; `role::row()` is density-independent, so this does not move with
/// density. A pinned test fails loudly if `SM` ever moves.
pub const ROW_H: f32 = text_metrics::SM.line_height + ROW_PAD_V; // 18 + 8 = 26

// ------------------------------------------------------------- view container
//
// The window is cut into four regions: a caption row carrying the tabs and the
// window buttons, a collapsible navigation column on the left, the active tab's
// view, and a collapsible context column on the right. Per-site constants rather
// than a scale, the same as the toolbar above.

/// The caption row: tabs and the window buttons share its 38 px height.
///
/// A literal, **not** derived from a text tier: it is sized by the window
/// buttons, the drag area, and the tab shape, not by the label inside it. Do
/// not rewrite it as label-metrics + pad — the exemption is on purpose.
pub const CAPTION_H: f32 = 38.0;
/// Width of a caption icon control. Independent of the lane height so a
/// taller tab lane keeps Search and the other controls visible in the sidebar.
pub const CAPTION_CONTROL_W: f32 = 42.0;
/// A window button (minimise, maximise, close). Square, and full caption height
/// so the pointer can slam into the top-right corner and still hit close.
pub const CAPTION_BTN: f32 = 44.0;

/// Width of each side column when open. Zero when collapsed — a collapsed panel
/// is a zero-width rect rather than an absent one, so every caller does the same
/// arithmetic either way.
///
/// **256 is the sidebar's resting width on the workspace-foundation canvas**
/// (`docs/features/workspace-foundation/TECHNICAL.final.md` §5.11), and also
/// its floor: the apps row wraps rather than clips below it, so a narrower
/// column would only be a narrower nav. It was 240 while the explore heading
/// held seven mode icons and a search button in one 24 px band.
pub const SIDEBAR_W: f32 = 256.0;
/// How far the sidebar may be dragged, both ends. **One owner.** These were
/// written twice — once in `koru-app-shell`'s panel and once in the
/// workspace window's layout, both 190/500 — and a clamp applied in two
/// places is two clamps. The range is 256–450 (2026-11-24: the explore
/// pane and the context pane both widen to 450; it was 600): past that the
/// pane competes with the document rather than serving it.
pub const SIDEBAR_MIN_W: f32 = 256.0;
pub const SIDEBAR_MAX_W: f32 = 450.0;
/// The rail at the sidebar's left edge — the apps, and at its foot Settings,
/// Help and the profile (the review's artboard 11). The pane and its widths
/// above are what sits after it; the sidebar as a whole is the two together.
/// A 36 px square keeps six pixels of air either side.
pub const RAIL_W: f32 = 48.0;
pub const CONTEXT_W: f32 = 268.0;
/// The widest the context column may be dragged (2026-11-24: "Allow the
/// user to expand the context pane up to 450px"); [`CONTEXT_W`] is both its
/// starting width and its narrowest.
pub const CONTEXT_MAX_W: f32 = 450.0;
/// The narrowest the active view may become before a side column is dropped.
/// Content is what the window is for; the panels give way first.
pub const CONTENT_MIN_W: f32 = 320.0;
/// Ground visible along the right and bottom edges of the workspace cards.
pub const EDGE_LANE_W: f32 = 8.0;
/// Ground visible on the left when the explorer is collapsed.
pub const LEFT_EDGE_LANE_W: f32 = 4.0;
/// How long a side column takes to slide in or out.
pub const PANEL_SLIDE_MS: f32 = 140.0;

/// Icons in the caption row — the tab close box, the `+`, the two panel
/// toggles and the window buttons.
pub const CAPTION_ICON: f32 = 14.0;

/// The optical inset either side of a caption's contents.
///
/// A caption button is [`CAPTION_BTN`] wide with a [`CAPTION_ICON`] mark
/// centred in it, so the mark floats this far from the button's edge — and the
/// rightmost button's edge *is* the window's. A title set flush at `MARGIN_X`
/// therefore sat at a different distance from its edge than the icon did from
/// the other, which reads as a lopsided bar however carefully each side was
/// chosen on its own. Derived rather than typed, so it follows if either
/// constant moves.
pub const CAPTION_PAD_X: f32 = (CAPTION_BTN - CAPTION_ICON) * 0.5;

/// How long the caption's window-menu button takes to turn into an ✕, and back.
///
/// Shorter than [`PANEL_SLIDE_MS`] for the reason [`TAB_SLIDE_MS`] is: a glyph
/// turning about its own centre travels no distance, so the same duration reads
/// as hesitation rather than motion.
pub const GLYPH_MORPH_MS: f32 = 110.0;

/// Cadence shared by indicators that breathe while work is pending.
pub const PULSE_LOOP_MS: f32 = 1200.0;

/// Preferred tab width clamps. Each tab is measured from its label in the
/// current UI font, then clamped here. Below the minimum the strip scrolls
/// rather than shrinking further; above the maximum the label truncates.
pub const TAB_MIN_W: f32 = 96.0;
pub const TAB_MAX_W: f32 = 150.0;
pub const TAB_PINNED_W: f32 = 36.0;
pub const TAB_PIN_GAP: f32 = 6.0;
/// Gap between adjacent tabs: 2 px margin on each side of the 1 px separator.
pub const TAB_GAP: f32 = 5.0;
/// The close box inside a tab, and the `+` that follows the last one.
pub const TAB_CLOSE: f32 = 16.0;
pub const TAB_NEW_W: f32 = 28.0;
/// Horizontal overflow thumb under the tab strip. Same hairline as
/// [`SCROLLBAR_W`]. Drawn only while the pointer is over the strip.
pub const TAB_SCROLLBAR_H: f32 = SCROLLBAR_W;

/// How far the tab *pill* is inset inside the caption row, top and bottom.
///
/// The pill is what is drawn and what the label centres in; the tab's hit area
/// stays the full row, so the pointer never has to find the pill. Keeping the
/// two apart is what makes the label's padding even — centring it in the row
/// while drawing the pill lower is what made the text look like it was sitting
/// on the floor of its tab.
/// Matches the 28 px height of the `+` button beside the tabs inside the
/// 38 px lane (`4.5` above, `5.5` below).
pub const TAB_INSET_TOP: f32 = 4.5;
/// One extra pixel below keeps the pill clear of the caption hairline.
pub const TAB_INSET_BOTTOM: f32 = 5.5;
/// Horizontal padding inside a non-pinned tab pill, each side.
pub const TAB_PAD_X: f32 = 10.0;

/// The caption's icon controls and identity chips keep their existing padding.
pub const CAPTION_INSET_TOP: f32 = 4.0;
pub const CAPTION_INSET_BOTTOM: f32 = 5.0;

/// How long a tab takes to slide into a new slot after a reorder.
///
/// Shorter than [`PANEL_SLIDE_MS`]: a column crossing 232 px reads as travel,
/// while a tab moving one slot is a nudge — the same duration over that
/// distance would feel like treacle.
pub const TAB_SLIDE_MS: f32 = 110.0;

/// How long an explore row takes to slide into a new slot during a drag.
///
/// The same duration as [`TAB_SLIDE_MS`]: a row moving one slot is the same
/// nudge a tab is, and two motions in one window should not move to different
/// rhythms.
pub const ROW_SLIDE_MS: f32 = 110.0;

/// How close to the top or bottom of the explore column the pointer may sit
/// before a drag in flight auto-scrolls the list, and the fastest it scrolls
/// when it does. Scaled by closeness, so a pointer on the very edge runs at the
/// max and one near the inner edge barely moves.
pub const AUTO_SCROLL_BAND: f32 = 40.0;
pub const AUTO_SCROLL_MAX_SPEED: f32 = 600.0;

/// How long a popover takes to appear or go, and how far it rises into place.
///
/// **Shorter than everything else that moves**, and deliberately so: a menu is
/// answering a click, and anything you can perceive as travel between clicking
/// and reading is a menu that feels slow. The rise is small for the same reason
/// — it is there to say "this came from the button", not to be watched.
///
/// The chevron's turn shares the duration, because it is the same event seen
/// from the other end.
pub const POPOVER_FADE_MS: f32 = 90.0;

#[cfg(test)]
mod doc_size_tests;
pub mod motion;
pub mod overlay;
pub mod preview;
pub mod themes;
pub mod tokens;

pub use themes::{Appearance, Contrast, Theme};
pub use tokens::{
    Accent, IconSize, Ink, Line, Metric, Profile, Radius, Space, Surface, Tagged, TextRole, alias,
    metrics, roles,
};

#[cfg(test)]
mod token_guards;
#[cfg(test)]
mod ui_scan;

pub const POPOVER_RISE: f32 = 5.0;

/// One row of the explore tree or a context list, and the width one level of
/// nesting adds.
///
/// `NAV_ROW_H` is derived: the row label's line height plus a tighter vertical
/// pad than a menu row. Tracks `role::row()` (`text_metrics::SM`); like
/// [`ROW_H`] it does not move with density.
const NAV_PAD_V: f32 = 6.0;
pub const NAV_ROW_H: f32 = text_metrics::SM.line_height + NAV_PAD_V; // 18 + 6 = 24
pub const NAV_INDENT: f32 = 14.0;
/// Padding inside a side column.
pub const NAV_PAD: f32 = 8.0;

// ---------------------------------------------------------------- picker data

pub struct Contact {
    pub name: &'static str,
    pub role: &'static str,
}

pub const CONTACTS: &[Contact] = &[
    Contact {
        name: "Ben",
        role: "Growth",
    },
    Contact {
        name: "Mia",
        role: "Design",
    },
    Contact {
        name: "Raj",
        role: "Engineering",
    },
    Contact {
        name: "Kim",
        role: "Marketing",
    },
    Contact {
        name: "Sam",
        role: "Legal",
    },
    Contact {
        name: "Ava",
        role: "Data",
    },
    Contact {
        name: "Noah",
        role: "Support",
    },
];

pub const WEEKDAYS: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];

#[cfg(test)]
mod tests {
    use super::*;

    /// Each role's shipped default resolves cleanly on this platform and stays
    /// distinct from the sentinel values stored in the role atomics.
    #[test]
    fn defaults_and_indices_agree() {
        assert!(
            (FontChoice::ALL.len() as u16) < ROLE_DEFAULT && ROLE_DEFAULT < FOLLOWS_BODY,
            "sentinel values sit past bundled indices"
        );
        assert_eq!(default_code_font(), FontChoice::JetBrainsMono);
        #[cfg(target_os = "windows")]
        {
            let expected = crate::installed_fonts::resolve("Segoe UI")
                .map(FontChoice::Installed)
                .unwrap_or(FontChoice::Inter);
            assert_eq!(default_ui_font(), expected);
            assert_eq!(default_body_font(), expected);
            assert_eq!(default_headings_font(), expected);
            if crate::installed_fonts::resolve("Segoe UI").is_some() {
                assert_eq!(default_ui_font().label(), "Segoe UI");
                assert_eq!(default_body_font().label(), "Segoe UI");
                assert_eq!(default_headings_font().label(), "Segoe UI");
            }
        }
        #[cfg(target_os = "macos")]
        {
            assert_eq!(default_ui_font(), FontChoice::System);
            assert_eq!(default_body_font(), FontChoice::Inter);
            assert_eq!(default_headings_font(), FontChoice::Manrope);
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            assert_eq!(default_ui_font(), FontChoice::Inter);
            assert_eq!(default_body_font(), FontChoice::Inter);
            assert_eq!(default_headings_font(), FontChoice::Manrope);
        }
        assert_eq!(
            resolve_font(FontSlot::Ui, &koru_settings::FontSetting::FollowDefault),
            default_ui_font()
        );
        assert_eq!(
            resolve_font(FontSlot::Body, &koru_settings::FontSetting::FollowDefault),
            default_body_font()
        );
        assert_eq!(
            resolve_font(
                FontSlot::Headings,
                &koru_settings::FontSetting::FollowDefault
            ),
            default_headings_font()
        );
        assert_eq!(
            resolve_font(FontSlot::Code, &koru_settings::FontSetting::FollowDefault),
            default_code_font()
        );
    }

    /// Every choice keeps a stable settings key and a drawable stack, and the
    /// keys stay unique — `parse` answers the wrong family the day two collide.
    #[test]
    fn every_font_choice_round_trips_its_key() {
        let mut seen = std::collections::HashSet::new();
        for choice in FontChoice::ALL {
            assert_eq!(FontChoice::parse(choice.key()), choice);
            assert!(
                seen.insert(choice.key()),
                "{} is two families",
                choice.key()
            );
            assert!(!choice.stack().is_empty());
            assert!(!choice.label().is_empty());
        }
    }

    /// `density()` is a process global, so tests that flip it take this lock to
    /// avoid racing each other under cargo's parallel runner — the same shape
    /// the shell's theme tests use (`THEME_LOCK`).
    static DENSITY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock_density() -> std::sync::MutexGuard<'static, ()> {
        DENSITY_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The size scale is monotonic: each tier's size and line height step up.
    /// Two ladders, because the chrome and the document tiers are named by
    /// domain and keep their own leading — `UI_HEADING` is 16/22 beside
    /// `DOC_BODY`'s 16/24 (E74).
    #[test]
    fn text_metrics_form_a_monotonic_scale() {
        use text_metrics::*;
        let document = [MICRO, XS, SM, UI_BODY, DOC_BODY, LG, XL, _2XL, _3XL];
        let chrome = [MICRO, XS, SM, UI_BODY, UI_HEADING, UI_TITLE, _2XL];
        for ladder in [&document[..], &chrome[..]] {
            for w in ladder.windows(2) {
                assert!(w[0].size < w[1].size, "size must increase across the scale");
                assert!(
                    w[0].line_height < w[1].line_height,
                    "line height must increase across the scale"
                );
            }
        }
        assert!(
            UI_HEADING.line_height < DOC_BODY.line_height,
            "chrome leading is tighter than the document's at the same size"
        );
    }

    /// The four named weights map to the numbers `push_axes` hands to parley.
    #[test]
    fn fontweight_values() {
        assert_eq!(FontWeight::Regular.value(), 400.0);
        assert_eq!(FontWeight::Medium.value(), 500.0);
        assert_eq!(FontWeight::SemiBold.value(), 600.0);
        assert_eq!(FontWeight::Bold.value(), 700.0);
    }

    /// **Body text is a real Regular on a light ground and a real Medium on a
    /// dark one**, for the variable sans, serif and rounded families; the
    /// faces that have no axis to move, and the mono class, are 400 under
    /// both. A heading is heavier than body text under either.
    #[test]
    fn body_weight_follows_the_appearance() {
        use themes::Appearance::{Dark, Light};
        assert_eq!(FontChoice::Inter.weight_in(Light), 400.0);
        assert_eq!(FontChoice::Inter.weight_in(Dark), 500.0);
        for fixed in [FontChoice::Mono, FontChoice::System] {
            assert_eq!(fixed.weight_in(Light), 400.0, "{fixed:?}");
            assert_eq!(fixed.weight_in(Dark), 400.0, "{fixed:?}");
        }
        for choice in FontChoice::ALL {
            for appearance in [Light, Dark] {
                assert!(
                    choice.weight_for(Some(6)) > choice.weight_in(appearance),
                    "{choice:?} under {appearance:?}"
                );
            }
        }
    }

    /// `with_weight` overrides only the weight, leaving the metrics intact.
    #[test]
    fn with_weight_keeps_the_metrics() {
        let s = role::ui().with_weight(FontWeight::Bold);
        assert_eq!(s.metrics, role::ui().metrics);
        assert_eq!(s.weight, FontWeight::Bold);
    }

    /// The density-aware roles preserve configured font size across densities
    /// and tighten only leading under Compact; stored Comfortable matches
    /// Normal, and the stable roles never move.
    #[test]
    fn roles_match_their_documented_tiers() {
        let _g = lock_density();
        // Stable roles.
        assert_eq!(role::hint().metrics, text_metrics::MICRO);
        assert_eq!(role::meta().metrics, text_metrics::XS);
        assert_eq!(role::row().metrics, text_metrics::SM);
        assert_eq!(role::subtitle().metrics, text_metrics::LG);
        assert_eq!(role::section_heading().metrics, text_metrics::UI_BODY);
        assert_eq!(role::section_heading().weight, FontWeight::SemiBold);

        for d in [Density::Compact, Density::Normal, Density::Comfortable] {
            set_density(d);
            match d {
                Density::Compact => {
                    assert_eq!(role::ui().metrics, TextMetrics::new(14.0, 18.0));
                    assert_eq!(role::terminal().metrics, TextMetrics::new(14.0, 18.0));
                    assert_eq!(role::body().metrics, TextMetrics::new(16.0, 21.0));
                }
                Density::Normal | Density::Comfortable => {
                    assert_eq!(role::ui().metrics, text_metrics::UI_BODY);
                    assert_eq!(role::terminal().metrics, text_metrics::UI_BODY);
                    assert_eq!(role::body().metrics, text_metrics::DOC_BODY);
                }
            }
        }
        // Restore the default so this test does not leak density into others.
        set_density(Density::Normal);
    }

    /// Density tightens leading only (never font size) on `ui()`, `terminal()`,
    /// and `body()` between Compact and Normal; stored Comfortable matches
    /// Normal, and the stable roles never move.
    #[test]
    fn density_switch_moves_leading_only_and_never_font_size() {
        let _g = lock_density();
        let stable = [
            role::hint().metrics,
            role::meta().metrics,
            role::row().metrics,
            role::subtitle().metrics,
            role::section_heading().metrics,
        ];

        set_density(Density::Compact);
        let ui_c = role::ui().metrics;
        let term_c = role::terminal().metrics;
        let body_c = role::body().metrics;

        set_density(Density::Normal);
        let ui_n = role::ui().metrics;
        let term_n = role::terminal().metrics;
        let body_n = role::body().metrics;

        set_density(Density::Comfortable);
        let ui_f = role::ui().metrics;
        let term_f = role::terminal().metrics;
        let body_f = role::body().metrics;

        // Font size never moves with density.
        assert_eq!(ui_c.size, ui_n.size);
        assert_eq!(term_c.size, term_n.size);
        assert_eq!(body_c.size, body_n.size);
        // Compact tightens leading relative to Normal.
        assert!(ui_c.line_height < ui_n.line_height);
        assert!(term_c.line_height < term_n.line_height);
        assert!(body_c.line_height < body_n.line_height);
        // Stored Comfortable behaves identically to Normal.
        assert_eq!(ui_n, ui_f);
        assert_eq!(term_n, term_f);
        assert_eq!(body_n, body_f);
        // Stable roles never moved (re-read after cycling).
        assert_eq!(
            [
                role::hint().metrics,
                role::meta().metrics,
                role::row().metrics,
                role::subtitle().metrics,
                role::section_heading().metrics,
            ],
            stable
        );
        set_density(Density::Normal);
    }

    /// Row heights are derived from the row-label tier plus named padding, and
    /// they pin to today's values. If `text_metrics::SM` ever moves, this fails
    /// loudly so the new geometry is re-accepted deliberately rather than
    /// silently shifting scroll math, culling, and hit targets.
    #[test]
    fn row_heights_pinned() {
        assert_eq!(ROW_H, 26.0, "ROW_H must stay 26 until SM is re-tuned");
        assert_eq!(
            NAV_ROW_H, 24.0,
            "NAV_ROW_H must stay 24 until SM is re-tuned"
        );
        // And the derivation is honest: SM's line height (18) + the named pads.
        assert_eq!(ROW_H, text_metrics::SM.line_height + 8.0);
        assert_eq!(NAV_ROW_H, text_metrics::SM.line_height + 6.0);
    }

    #[test]
    fn terminal_palette_resolves_xterm_cube_and_greyscale() {
        assert_eq!(terminal_indexed(16), rgb(0, 0, 0));
        assert_eq!(terminal_indexed(21), rgb(0, 0, 255));
        assert_eq!(terminal_indexed(196), rgb(255, 0, 0));
        assert_eq!(terminal_indexed(231), rgb(255, 255, 255));
        assert_eq!(terminal_indexed(232), rgb(8, 8, 8));
        assert_eq!(terminal_indexed(255), rgb(238, 238, 238));
    }

    /// The grid and the bounds, which four call sites used to each write out
    /// for themselves. Pure arithmetic — no global is touched, so this cannot
    /// race a test running beside it.
    #[test]
    fn a_zoom_factor_snaps_to_the_step_grid_and_stops_at_the_bounds() {
        assert_eq!((ZOOM_MIN, ZOOM_MAX, ZOOM_STEP), (0.5, 2.0, 0.1));
        assert_eq!(clamp_zoom(3.0), ZOOM_MAX, "above the ceiling");
        assert_eq!(clamp_zoom(0.1), ZOOM_MIN, "below the floor");
        assert_eq!(clamp_zoom(1.0), 1.0);
        // The drift a repeated `+ 0.1` accumulates, snapped back onto the grid.
        assert_eq!(zoom_percent(clamp_zoom(1.1999999)), "120%");
        assert_eq!(
            clamp_zoom(f32::NAN),
            1.0,
            "a factor that is not a number is not a zoom"
        );
    }

    /// A control at the end of its range is dim, and "the end" is asked on the
    /// grid rather than with a bare comparison against a repeated float sum.
    #[test]
    fn the_ends_of_the_zoom_range_are_answered_on_the_grid() {
        assert!(!can_zoom_out(ZOOM_MIN));
        assert!(can_zoom_in(ZOOM_MIN));
        assert!(can_zoom_out(ZOOM_MAX));
        assert!(!can_zoom_in(ZOOM_MAX));
        assert!(!can_zoom_out(0.4), "already past the floor");
        assert!(!can_zoom_in(2.4), "already past the ceiling");
        assert!(can_zoom_out(1.0) && can_zoom_in(1.0));
    }

    /// One percentage, three readers — the shell's flash, Koru's own, and the
    /// window menu's readout. Integer, because the grid is 10%.
    #[test]
    fn a_zoom_reads_as_a_whole_percentage() {
        assert_eq!(zoom_percent(0.5), "50%");
        assert_eq!(zoom_percent(1.0), "100%");
        assert_eq!(zoom_percent(1.25), "125%");
        assert_eq!(zoom_percent(2.0), "200%");
        assert_eq!(zoom_percent(1.12000001), "112%", "no rounding artefact");
    }

    #[test]
    fn terminal_rejects_a_proportional_code_preference() {
        let original = code_font();
        set_code_font(FontChoice::Inter);
        assert_eq!(terminal_code_font(), FontChoice::JetBrainsMono);
        set_code_font(FontChoice::SourceCodePro);
        assert_eq!(terminal_code_font(), FontChoice::SourceCodePro);
        set_code_font(original);
    }
}

/// **The accent swap** (2026-11-10), on the pure function: nothing global
/// moves, so no other test can see it.
#[cfg(test)]
mod accent_tests {
    use super::*;

    #[test]
    fn an_accented_palette_changes_the_accents_alone_and_is_made_once() {
        let made = accented(&LIGHT, 0x1F7A7A);
        assert_eq!(made.accent.to_rgba8(), rgb_hex(0x1F7A7A).to_rgba8());
        assert_eq!(made.on_accent.to_rgba8(), LIGHT.on_accent.to_rgba8());
        assert_eq!(made.bg.to_rgba8(), LIGHT.bg.to_rgba8());
        assert!(
            std::ptr::eq(made, accented(&LIGHT, 0x1F7A7A)),
            "kept, not remade"
        );
        assert!(
            !std::ptr::eq(made, accented(&DARK, 0x1F7A7A)),
            "per palette"
        );
    }

    /// A toast leads with an icon in it, in every theme and in whatever accent
    /// a person chose.
    #[test]
    fn the_accent_on_a_bubble_can_be_read() {
        let readable = |palette: &Palette, what: &str| {
            let ratio = crate::inspect::contrast(palette.bubble_accent, palette.bubble_bg)
                .expect("both are opaque");
            assert!(ratio >= 4.5, "{what}: {ratio}");
        };
        let bases = [
            ("light", &LIGHT),
            ("dark", &DARK),
            (
                "sepia",
                themes::FIXTURE_THEME.palette(themes::Contrast::Standard),
            ),
            (
                "slate",
                themes::FIXTURE_THEME.palette(themes::Contrast::High),
            ),
        ];
        for (name, base) in bases {
            readable(base, name);
            for rgb in ACCENT_CHOICES_LIGHT
                .into_iter()
                .chain(ACCENT_CHOICES_DARK)
                .chain([0xB0306A, 0x000000, 0xFFFFFF])
            {
                readable(accented(base, rgb), &format!("{name} with {rgb:06X}"));
            }
        }
        // One that can be read already is left as it was chosen.
        let pale = accented(&LIGHT, 0xEB7EAE);
        assert_eq!(pale.bubble_accent.to_rgba8(), rgb_hex(0xEB7EAE).to_rgba8());
    }

    #[test]
    fn every_offered_accent_is_a_distinct_choice_from_the_themes_own() {
        for (own, choices) in [(&LIGHT, ACCENT_CHOICES_LIGHT), (&DARK, ACCENT_CHOICES_DARK)] {
            let own = own.accent.to_rgba8();
            for rgb in choices {
                assert_ne!(rgb_hex(rgb).to_rgba8(), own, "{rgb:06X}");
            }
        }
    }
}
