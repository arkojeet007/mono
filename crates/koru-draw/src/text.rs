// SPDX-License-Identifier: MPL-2.0

//! Fonts and text geometry shared by every view.
//!
//! Laying a *row* out lives in `rowlayout`, which needs the engine here but
//! nothing else — the split is what lets a calendar or kanban reuse the font
//! stack and the pill cache without inheriting the outline's geometry.
//!
//! Everything here works in *logical* pixels. DPI is applied once, as a root
//! `Affine::scale` on every vello draw call in `render`, so no metric in this
//! crate ever needs to know the scale factor.

use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use parley::BoundingBox;
use parley::fontique::FontInfoOverride;
use parley::layout::{Alignment, AlignmentOptions};
use parley::setting::Tag;
use parley::style::{
    FontFamily, FontVariation, FontVariations, FontWeight, LineHeight, OverflowWrap, StyleProperty,
};
use parley::{FontContext, InlineBox, InlineBoxKind, Layout, LayoutContext, RangedBuilder};
use peniko::Blob;

use crate::pill::{PillCache, PillKind, PillTextStyle, PillVisual};
use crate::theme::{self, Brush};

const ELIDED_LAYOUT_CACHE_CAP: usize = 512;
const ICON_LAYOUT_CACHE_CAP: usize = 256;

#[derive(Copy, Clone, PartialEq, Eq)]
struct ElidedCacheEpoch {
    ui_font: theme::FontChoice,
    text_rgba: [u8; 4],
}

impl ElidedCacheEpoch {
    fn now() -> Self {
        Self {
            ui_font: theme::ui_font(),
            text_rgba: theme::p().text.to_rgba8().to_u8_array(),
        }
    }
}

struct ElidedCacheKey {
    text: String,
    size_bits: u32,
    line_height_bits: u32,
    weight_bits: u32,
    max_w_bits: u32,
}

impl ElidedCacheKey {
    fn hash_parts(
        text: &str,
        size_bits: u32,
        line_height_bits: u32,
        weight_bits: u32,
        max_w_bits: u32,
    ) -> u64 {
        let mut h = DefaultHasher::new();
        text.hash(&mut h);
        size_bits.hash(&mut h);
        line_height_bits.hash(&mut h);
        weight_bits.hash(&mut h);
        max_w_bits.hash(&mut h);
        h.finish()
    }

    fn matches(
        &self,
        text: &str,
        size_bits: u32,
        line_height_bits: u32,
        weight_bits: u32,
        max_w_bits: u32,
    ) -> bool {
        self.size_bits == size_bits
            && self.line_height_bits == line_height_bits
            && self.weight_bits == weight_bits
            && self.max_w_bits == max_w_bits
            && self.text == text
    }
}

pub struct TextEngine {
    pub font_cx: FontContext,
    pub layout_cx: LayoutContext<Brush>,
    pub pills: PillCache,
    /// Shaped attribute chips (tag chip, color swatch) — the same
    /// cache-per-view contract as `pills`, so drawing a frame never shapes
    /// chip text.
    pub attr_chips: crate::chip::ChipCache,
    /// Bounded cache of single-line elided UI layouts so hovering over large
    /// sidebars and tab strips does not re-run Parley shaping every frame.
    elided_epoch: Option<ElidedCacheEpoch>,
    elided_layouts: HashMap<u64, (ElidedCacheKey, Arc<Layout<Brush>>)>,
    icon_epoch: Option<[u8; 4]>,
    icon_layouts: HashMap<(char, u32, bool), Arc<Layout<Brush>>>,
}

impl TextEngine {
    /// A engine for one view, cloned from the process-wide [`prototype`].
    ///
    /// **Never `FontContext::new()` here.** That call discovers the system's
    /// fonts, and there is a `TextEngine` per *view* — so it is paid on every
    /// tab open, not once. See [`prototype`] for the measurement.
    pub fn new() -> Self {
        Self::from_font_cx(prototype().clone())
    }

    /// An engine over a font context of the caller's — a test's that skips
    /// system font discovery, say. Views use [`new`](Self::new).
    pub fn from_font_cx(font_cx: FontContext) -> Self {
        Self {
            font_cx,
            layout_cx: LayoutContext::new(),
            pills: PillCache::default(),
            attr_chips: crate::chip::ChipCache::default(),
            elided_epoch: None,
            elided_layouts: HashMap::new(),
            icon_epoch: None,
            icon_layouts: HashMap::new(),
        }
    }

    /// Lay out a standalone string — used for UI chrome (overlay rows, the
    /// placeholder line). Cheap enough to call per frame for short strings.
    ///
    /// Takes a [`theme::TextStyle`] (a role: `role::hint()`, `role::row()`, …)
    /// so size, leading and weight arrive together and no call site passes a
    /// bare `f32` or a `weight_bold: bool`.
    pub fn simple_layout(&mut self, text: &str, style: theme::TextStyle) -> Layout<Brush> {
        self.simple_layout_in(text, style, theme::ui_stack())
    }

    /// Chrome with changing numeric counters. Keep words in the UI font and
    /// shape digits in the code font, in one layout so wrapping and bidi agree.
    pub fn numeric_layout(
        &mut self,
        text: &str,
        style: theme::TextStyle,
        max_width: Option<f32>,
    ) -> Layout<Brush> {
        self.shaped_with_digits(
            text,
            theme::ui_stack(),
            Setting {
                size: style.metrics.size,
                line_height: LineHeight::Absolute(style.metrics.line_height),
                weight: style.weight.value(),
                wrap: max_width.map(|width| (width, OverflowWrap::Anywhere)),
                brush: theme::p().text,
            },
            true,
        )
    }

    /// Like [`simple_layout`](Self::simple_layout) but in an explicit family
    /// stack rather than the chrome's — so a font picker can render each
    /// family's name set in that family's own face.
    pub fn simple_layout_in(
        &mut self,
        text: &str,
        style: theme::TextStyle,
        stack: &str,
    ) -> Layout<Brush> {
        self.simple_layout_at_weight(text, style.metrics, stack, style.weight.value())
    }

    /// Like [`simple_layout_in`](Self::simple_layout_in) but at a **raw** wght
    /// position. A document row's weight is not a chrome role's: the heading
    /// ramp's 650s are no `FontWeight` variant, and the title's placeholder has
    /// to be set exactly the way the row it stands in for is set — family,
    /// size and weight — or the hint reads as smaller than the text it
    /// advertises.
    pub fn simple_layout_at_weight(
        &mut self,
        text: &str,
        metrics: theme::TextMetrics,
        stack: &str,
        weight: f32,
    ) -> Layout<Brush> {
        self.shaped(
            text,
            stack,
            Setting {
                size: metrics.size,
                line_height: LineHeight::Absolute(metrics.line_height),
                weight,
                wrap: None,
                brush: theme::p().text,
            },
        )
    }

    /// Lay `text` out in an explicit family `stack` at `size` px and a raw
    /// `weight`, at the font's own line height, wrapped at word boundaries
    /// when `max_width` is given.
    ///
    /// The one entry point that takes every input raw — no role, no chrome
    /// stack, no theme-chosen family — for text whose geometry has to come
    /// out the same on every machine: a diagram's labels are measured with
    /// this and then drawn from the very same call, so nothing in their
    /// width, height or line breaks depends on a setting. The line height is
    /// the face's own (`LineHeight::MetricsRelative(1.0)`: ascent, descent
    /// and line gap) rather than a type-scale step, which is what a diagram
    /// engine assumes when it stacks the lines of a label.
    ///
    /// **Word boundaries first.** `OverflowWrap::Anywhere` is CSS's
    /// `overflow-wrap: anywhere`: a line breaks at a word boundary whenever
    /// one fits, and inside a word only when a single word is wider than
    /// `max_width` — where the alternative is a line that overflows the box
    /// it was measured for.
    pub fn layout_in_stack(
        &mut self,
        text: &str,
        stack: &str,
        size: f32,
        weight: f32,
        max_width: Option<f32>,
    ) -> Layout<Brush> {
        self.shaped(
            text,
            stack,
            Setting {
                size,
                line_height: LineHeight::MetricsRelative(1.0),
                weight,
                wrap: max_width.map(|w| (w, OverflowWrap::Anywhere)),
                brush: theme::p().text,
            },
        )
    }

    /// The builder sequence every standalone layout in this file performs,
    /// written once: family stack, size, line height, the `wght` and `opsz`
    /// axes, one brush, an optional wrap, then line breaking and start
    /// alignment. The public entry points differ only in which of these
    /// they take from a role and which from the caller.
    fn shaped(&mut self, text: &str, stack: &str, setting: Setting) -> Layout<Brush> {
        self.shaped_with_digits(text, stack, setting, false)
    }

    fn shaped_with_digits(
        &mut self,
        text: &str,
        stack: &str,
        setting: Setting,
        monospace_digits: bool,
    ) -> Layout<Brush> {
        let mut b = self
            .layout_cx
            .ranged_builder(&mut self.font_cx, text, 1.0, true);
        b.push_default(StyleProperty::FontFamily(FontFamily::Source(
            Cow::Borrowed(stack),
        )));
        b.push_default(StyleProperty::FontSize(setting.size));
        b.push_default(StyleProperty::LineHeight(setting.line_height));
        if let Some((_, overflow)) = setting.wrap {
            b.push_default(StyleProperty::OverflowWrap(overflow));
        }
        push_axes(&mut b, setting.size, setting.weight);
        b.push_default(StyleProperty::Brush(Brush(setting.brush)));
        if monospace_digits {
            for (start, character) in text.char_indices() {
                if character.is_numeric() {
                    b.push(
                        StyleProperty::FontFamily(FontFamily::Source(Cow::Borrowed(
                            theme::code_stack(),
                        ))),
                        start..start + character.len_utf8(),
                    );
                }
            }
        }
        let mut layout = b.build(text);
        layout.break_all_lines(setting.wrap.map(|(max_width, _)| max_width));
        layout.align(Alignment::Start, AlignmentOptions::default());
        layout
    }

    // Used by the icon test and, next, by the document toolbar.

    /// The inline-box id of a placeholder's strut. It stands alone in its
    /// layout and never maps back to a document attribute, so any unique value
    /// does — but it must not collide with `rowlayout`'s own ids.
    const PLACEHOLDER_STRUT_BOX_ID: u64 = 0x5354_5255_5400_0001;

    /// Lay out a placeholder hint **as the row it stands in for would set the
    /// text**: that row's family, type step and weight, and the zero-width
    /// strut inline box `rowlayout` hangs on every row.
    ///
    /// The strut is the easy half to miss. parley gives a bare string the
    /// font's own ascent; a line carrying the strut gets the full line box as
    /// its ascent instead, so the row's text sits a couple of pixels lower
    /// than a strut-less hint — the hint floated above the glyphs the first
    /// keystroke produced, and the switch was visible.
    pub fn placeholder_layout(
        &mut self,
        text: &str,
        step: theme::TypeStep,
        stack: &str,
        weight: f32,
    ) -> Layout<Brush> {
        let size = step.size;
        let line_box = step.size * step.line_height;
        let mut b = self
            .layout_cx
            .ranged_builder(&mut self.font_cx, text, 1.0, true);
        b.push_default(StyleProperty::FontFamily(FontFamily::Source(
            Cow::Borrowed(stack),
        )));
        b.push_default(StyleProperty::FontSize(size));
        b.push_default(StyleProperty::LineHeight(LineHeight::Absolute(line_box)));
        push_axes(&mut b, size, weight);
        b.push_default(StyleProperty::Brush(Brush(theme::p().text)));
        b.push_inline_box(InlineBox {
            id: Self::PLACEHOLDER_STRUT_BOX_ID,
            kind: InlineBoxKind::InFlow,
            index: 0,
            width: 0.0,
            height: line_box,
        });
        let mut layout = b.build(text);
        layout.break_all_lines(None);
        layout.align(Alignment::Start, AlignmentOptions::default());
        layout
    }
    /// Lay out a compiled vector icon in a square slot, with no font dependency.
    /// Unknown identities retain the legacy font fallback.
    pub fn icon_layout(&mut self, icon: char, size: f32) -> Layout<Brush> {
        if crate::icons::has_vector_icon(icon) {
            return self.vector_icon_layout(icon, size, false);
        }
        self.icon_layout_in(crate::icons::FAMILY, icon, size)
    }

    /// Cached icon layout, keyed by `(icon, size, filled)` and invalidated
    /// automatically when the palette's text ink changes. Keeps the exact same
    /// Parley layout (and inspector record) without re-running `ranged_builder`
    /// for every visible sidebar row and tab icon each frame.
    pub fn icon_layout_cached(
        &mut self,
        icon: char,
        size: f32,
        filled: bool,
    ) -> Arc<Layout<Brush>> {
        let epoch = theme::p().text.to_rgba8().to_u8_array();
        if self.icon_epoch != Some(epoch) {
            self.icon_layouts.clear();
            self.icon_epoch = Some(epoch);
        }
        let key = (icon, size.to_bits(), filled);
        if let Some(layout) = self.icon_layouts.get(&key) {
            return Arc::clone(layout);
        }
        let layout = Arc::new(if filled {
            self.icon_layout_filled(icon, size)
        } else {
            self.icon_layout(icon, size)
        });
        if self.icon_layouts.len() >= ICON_LAYOUT_CACHE_CAP {
            self.icon_layouts.clear();
        }
        self.icon_layouts.insert(key, Arc::clone(&layout));
        layout
    }

    /// Use the pack's filled variant, or a heavier outline when none exists.
    pub fn icon_layout_filled(&mut self, icon: char, size: f32) -> Layout<Brush> {
        if crate::icons::has_vector_icon(icon) {
            return self.vector_icon_layout(icon, size, true);
        }
        let family = if fill_is_bundled() {
            crate::icons::FAMILY_FILL
        } else {
            crate::icons::FAMILY
        };
        self.icon_layout_in(family, icon, size)
    }

    fn vector_icon_layout(&mut self, icon: char, size: f32, filled: bool) -> Layout<Brush> {
        let mut b = self
            .layout_cx
            .ranged_builder(&mut self.font_cx, "", 1.0, true);
        b.push_default(StyleProperty::FontSize(size));
        b.push_default(StyleProperty::LineHeight(LineHeight::Absolute(size)));
        b.push_default(StyleProperty::Brush(Brush(theme::p().text)));
        b.push_inline_box(InlineBox {
            id: crate::icons::pack_box_id(icon, filled),
            kind: InlineBoxKind::InFlow,
            index: 0,
            width: size,
            height: size,
        });
        let mut layout = b.build("");
        layout.break_all_lines(None);
        layout.align(Alignment::Start, AlignmentOptions::default());
        layout
    }

    fn icon_layout_in(&mut self, family: &str, icon: char, size: f32) -> Layout<Brush> {
        let mut buf = [0u8; 4];
        let text: &str = icon.encode_utf8(&mut buf);
        let mut b = self
            .layout_cx
            .ranged_builder(&mut self.font_cx, text, 1.0, true);
        b.push_default(StyleProperty::FontFamily(FontFamily::Source(Cow::Owned(
            family.to_owned(),
        ))));
        b.push_default(StyleProperty::FontSize(size));
        b.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(1.0)));
        b.push_default(StyleProperty::Brush(Brush(theme::p().text)));
        let mut layout = b.build(text);
        layout.break_all_lines(None);
        layout.align(Alignment::Start, AlignmentOptions::default());
        layout
    }

    /// Measure a short run in a document font. Used for whitespace whose
    /// advance the shaper does not provide itself, such as a four-space tab.
    pub fn measure_advance(
        &mut self,
        text: &str,
        stack: &'static str,
        size: f32,
        weight: f32,
    ) -> f32 {
        // A tab is measured from spaces, which are all trailing in this tiny
        // layout; `width()` deliberately excludes them.
        self.shaped(
            text,
            stack,
            Setting {
                size,
                line_height: LineHeight::FontSizeRelative(1.0),
                weight,
                wrap: None,
                brush: theme::p().text,
            },
        )
        .full_width()
    }

    /// Metrics for the caret at a cursor box: `(baseline, rise, descent)`.
    ///
    /// **Baseline** from the line. **Rise** prefers the active run's
    /// `cap_height`, else that run's ascent. **Descent** from the same run.
    /// Never strut line-box ascent/leading — that would tower over the letters.
    ///
    /// The active run is the one under the cursor (cluster at box mid); not the
    /// max of neighbouring glyphs on the line.
    pub fn line_ink(layout: &Layout<Brush>, bb: BoundingBox) -> (f32, f32, f32) {
        use parley::layout::Cluster;

        let mid_x = ((bb.x0 + bb.x1) * 0.5) as f32;
        let mid_y = ((bb.y0 + bb.y1) * 0.5) as f32;
        let line = layout.lines().find(|line| {
            let m = line.metrics();
            mid_y >= m.block_min_coord - 0.5 && mid_y <= m.block_max_coord + 0.5
        });
        let line = match line.or_else(|| layout.get(0)) {
            Some(l) => l,
            None => return (0.0, 0.0, 0.0),
        };
        let m = line.metrics();
        let baseline = m.baseline;

        // Prefer the run under the caret.
        if let Some((cluster, _)) = Cluster::from_point(layout, mid_x, mid_y) {
            let run = cluster.run();
            let rm = run.metrics();
            let rise = rm
                .cap_height
                .filter(|c| *c > 0.5)
                .unwrap_or(rm.ascent)
                .max(0.5);
            let descent = if rm.descent > 0.1 {
                rm.descent
            } else {
                (m.descent * 0.5).max(0.1)
            };
            return (baseline, rise, descent);
        }

        // Empty / no cluster: primary run on the line, then line fallbacks.
        if let Some(run) = line.runs().next() {
            let rm = run.metrics();
            let ascent = rm.ascent;
            let run_descent = rm.descent;
            let cap = rm.cap_height;
            let rise = cap.filter(|c| *c > 0.5).unwrap_or(if ascent > 0.5 {
                ascent
            } else {
                (m.ascent * 0.7).max(m.line_height * 0.55)
            });
            let descent = if run_descent > 0.1 {
                run_descent
            } else {
                (m.descent * 0.5).max(0.1)
            };
            return (baseline, rise, descent);
        }

        let rise = (m.ascent * 0.7).max(m.line_height * 0.55);
        let descent = (m.descent * 0.5).max(0.1);
        (baseline, rise, descent)
    }

    /// Baseline of the document font at a fixed line height. Used as a
    /// zero-width layout strut so a fallback-only run (notably colour emoji)
    /// cannot choose different vertical metrics from ordinary text.
    pub fn measure_baseline(
        &mut self,
        stack: &'static str,
        size: f32,
        weight: f32,
        line_height: f32,
    ) -> f32 {
        self.shaped(
            "M",
            stack,
            Setting {
                size,
                line_height: LineHeight::Absolute(line_height),
                weight,
                wrap: None,
                brush: theme::p().text,
            },
        )
        .get(0)
        .map(|line| line.metrics().baseline)
        .unwrap_or(line_height)
    }

    /// Measure a pill, caching the result. Returns `(width, ascent)` for the
    /// inline layout box; the cached visual retains the full painted height.
    /// Pill labels bake a brush in at measure time, so a theme change has to
    /// drop them all.
    pub fn clear_pill_cache(&mut self) {
        self.pills.clear();
        // Chip labels bake their ink at measure time exactly the way pill
        // labels do, so a theme change has to drop both together — one call,
        // because the site that remembers one and forgets the other draws
        // last theme's ink on this theme's fill.
        self.attr_chips.clear();
    }

    /// Measure an attribute chip, caching the shaped visual. Returns its
    /// width; [`crate::chip::CHIP_H`] is every chip's height.
    ///
    /// `accent` is the `AccentColor` storage token behind the chip's tint, or
    /// `None` for the quiet default — part of the key because the label's ink
    /// is baked here.
    pub fn measure_attr_chip(
        &mut self,
        kind: crate::chip::ChipKind,
        label: &str,
        accent: Option<&str>,
        lead: Option<char>,
        struck: bool,
    ) -> f32 {
        use crate::chip::{
            CHIP_ICON_GAP, CHIP_PAD_X, ChipCache, ChipKind, ChipVisual, SWATCH_D, chip_colors,
        };
        let key = ChipCache::key(kind, label, accent, lead);
        if let Some(v) = self.attr_chips.0.get(&key) {
            return v.width;
        }
        // Shaped here beside the label so a frame that has drawn this chip
        // lays out nothing, and **measured into the width**: the glyph adds a
        // lane, and `chip_boxes` hit-tests the rectangle it measured.
        let lead_layout =
            lead.map(|glyph| self.icon_layout(glyph, theme::role::meta().metrics.size));
        let lead_w = lead_layout
            .as_ref()
            .map(|l| l.width() + CHIP_ICON_GAP)
            .unwrap_or(0.0);
        let visual = match kind {
            // **The swatch takes neither.** It has no label to strike and no
            // text lane to put a glyph in; a dot with an icon beside it would
            // be two chips wearing one lozenge.
            ChipKind::Swatch => ChipVisual {
                kind,
                width: SWATCH_D,
                label: None,
                lead: None,
                struck: false,
            },
            ChipKind::Tag | ChipKind::Due | ChipKind::Priority => {
                let (_, ink) = chip_colors(accent);
                let style = theme::role::meta();
                // `simple_layout` bakes the theme's text color; a chip label
                // wants its tone's ink.
                let label_layout = self.shaped(
                    label,
                    theme::ui_stack(),
                    Setting {
                        size: style.metrics.size,
                        line_height: LineHeight::Absolute(style.metrics.line_height),
                        weight: style.weight.value(),
                        wrap: None,
                        brush: ink,
                    },
                );
                ChipVisual {
                    kind,
                    // **The strike is paint, not width.** A struck chip is
                    // exactly as wide as an unstruck one with the same label:
                    // the line is drawn across an advance that is already
                    // there.
                    width: label_layout.width() + CHIP_PAD_X * 2.0 + lead_w,
                    label: Some(label_layout),
                    lead: lead_layout,
                    struck,
                }
            }
        };
        let width = visual.width;
        self.attr_chips.0.insert(key, visual);
        width
    }

    pub fn measure_pill(&mut self, kind: PillKind, label: &str, url: Option<&str>) -> (f32, f32) {
        self.measure_pill_with_style(kind, label, url, PillTextStyle::body())
    }

    pub fn measure_pill_with_style(
        &mut self,
        kind: PillKind,
        label: &str,
        url: Option<&str>,
        style: PillTextStyle,
    ) -> (f32, f32) {
        let key = PillCache::key(kind, label, url, style);
        if let Some(v) = self.pills.0.get(&key) {
            return (v.width, v.inline_ascent);
        }

        let fg = Brush(kind.palette().fg);
        let horizontal_padding = match kind {
            // No inset for the pills that sit inside a sentence: the space
            // around them belongs to the document's own text.
            PillKind::Document
            | PillKind::Folder(_)
            | PillKind::Link
            | PillKind::Run
            | PillKind::Schedule
            | PillKind::SchedulePaused
            | PillKind::Quote
            | PillKind::Skill
            | PillKind::Mention
            | PillKind::Object(_) => 0.0,
            PillKind::File
            | PillKind::Contact
            | PillKind::Date
            | PillKind::Bot(_)
            | PillKind::Assignment(..) => theme::PILL_PAD_X,
        };
        // Document titles: peel a leading emoji into the icon slot (Explore/tabs
        // rule) so spacing matches a kind glyph and the emoji is not drawn twice.
        let (page_emoji, display_label) = if kind == PillKind::Document {
            let (e, rest) = crate::emoji::split_leading_emoji(label);
            (e, if e.is_some() { rest } else { label })
        } else {
            (None, label)
        };
        let (display_label, artifact_text) = if let PillKind::Assignment(
            _,
            crate::pill::AssignmentMark::Artifact { title_bytes, .. },
        ) = kind
            && let Some(offset) = label.len().checked_sub(title_bytes)
            && let Some(bot) = label.get(..offset).and_then(|s| s.strip_suffix(" | "))
            && let Some(title) = label.get(offset..)
            && !title.is_empty()
        {
            (bot, Some(title))
        } else {
            (display_label, None)
        };
        let mut artifact = artifact_text.map(|title| self.pill_label(title, fg, style));
        let mut label_layout = if kind == PillKind::Link {
            // A URL is an opaque token an inline box cannot wrap, so cap it: past
            // the cap, drop the scheme and path and show the host (with an
            // ellipsis if even the host is too long). The full URL stays on
            // hover/click — this is presentation, not the stored value.
            let icon_guess = style.size;
            let max_w = theme::LINK_PILL_MAX_W
                - horizontal_padding * 2.0
                - icon_guess
                - theme::PILL_ICON_GAP;
            // A data-URI or other enormous token (a base64 image left behind as
            // a link) costs seconds to shape before the truncation below can even
            // run. Anything this long cannot possibly fit, so it is never shaped
            // in full — the full value is still what hover and click see.
            //
            // **The host is still preferred.** A very long *URL* is exactly the
            // case the truncation below was written for, so it takes the same
            // path a merely-too-wide one does; only a token with no host at all
            // (a `data:` URI has no `://`) falls back to a shaped prefix, which
            // is a string nobody can read but is honest about there being one.
            // Cutting on `chars` rather than bytes because `len` is only the
            // trigger — a byte cut can land inside a character.
            const SHAPE_CAP: usize = 512;
            if label.len() > SHAPE_CAP {
                let display = host_of(label).unwrap_or_else(|| {
                    let mut short: String = label.chars().take(SHAPE_CAP).collect();
                    short.push('…');
                    short
                });
                self.fitted_pill_label(&display, fg, max_w, style)
            } else {
                let full = self.pill_label(label, fg, style);
                if full.width() <= max_w {
                    full
                } else {
                    let display = host_of(label).unwrap_or_else(|| label.to_owned());
                    self.fitted_pill_label(&display, fg, max_w, style)
                }
            }
        } else {
            // Empty remainder (emoji-only title) still needs a layout for metrics.
            self.pill_label(
                if display_label.is_empty() {
                    "\u{200B}"
                } else {
                    display_label
                },
                fg,
                style,
            )
        };

        let (label_baseline, label_descent) = label_layout
            .get(0)
            .map(|l| {
                let m = l.metrics();
                (m.baseline, m.descent.max(0.0))
            })
            .unwrap_or_default();
        // Icon fills the capital band (baseline ←→ top of M). A mention has
        // no icon and so no slot: its caption's own `@` leads it.
        let max_width = f32::from(style.width_for(kind));
        let icon_slot = if kind == PillKind::Mention {
            0.0
        } else if matches!(kind, PillKind::Bot(_) | PillKind::Assignment(..)) {
            style.size.min(label_baseline).min(max_width / 6.)
        } else {
            cap_height_of(&label_layout)
        };
        let icon = if let Some(emoji) = page_emoji {
            Some(self.emoji_layout(emoji, icon_slot))
        } else if kind == PillKind::Link {
            Some(self.icon_layout(crate::icons::for_scheme(url), icon_slot.max(1.0)))
        } else if kind == PillKind::File {
            Some(self.icon_layout(crate::icons::FILE, icon_slot.max(1.0)))
        } else if matches!(kind, PillKind::Folder(_)) {
            Some(self.icon_layout(crate::icons::FOLDER, icon_slot.max(1.0)))
        } else if let PillKind::Assignment(
            _,
            crate::pill::AssignmentMark::Glyph(glyph)
            | crate::pill::AssignmentMark::Artifact { glyph, .. },
        ) = kind
        {
            Some(self.icon_layout(glyph, icon_slot.max(1.0)))
        } else if kind == PillKind::Run {
            // An agent is doing this somewhere. One glyph for every state —
            // the caption is what changes as the run runs.
            Some(self.icon_layout(crate::icons::ROBOT, icon_slot.max(1.0)))
        } else if kind == PillKind::Schedule {
            Some(self.icon_layout(crate::icons::CLOCK_COUNTDOWN, icon_slot.max(1.0)))
        } else if kind == PillKind::SchedulePaused {
            Some(self.icon_layout(crate::icons::PAUSE, icon_slot.max(1.0)))
        } else if kind == PillKind::Quote {
            Some(self.icon_layout(crate::icons::QUOTES, icon_slot.max(1.0)))
        } else if kind == PillKind::Skill {
            // A skill is something the agent knows how to do: the tool glyph.
            Some(self.icon_layout(crate::icons::WRENCH, icon_slot.max(1.0)))
        } else if let PillKind::Object(object) = kind {
            Some(self.icon_layout(object.glyph(), icon_slot.max(1.0)))
        } else {
            None
        };
        // Hit box: ascent line + pad above, descent line + pad below.
        let gap = if icon_slot > 0.0 {
            theme::PILL_ICON_GAP
        } else {
            0.0
        };
        let mut leading_width = icon_slot;
        let mut avatar_diameter = icon_slot;
        let avatar = if let Some(stack) = kind.faces() {
            let mut scene = vello::Scene::new();
            let diameter = stack
                .diameter(icon_slot, style.line_height)
                .min(max_width / 6.);
            avatar_diameter = diameter;
            for (i, (face, initial)) in stack.members().enumerate() {
                // One third overlap: three 18px faces occupy 42px. Heights
                // continue to inherit the enclosing paragraph's metrics.
                let x = i as f32 * diameter * (2. / 3.);
                leading_width = x + diameter;
                let at = crate::geometry::Rect::new(x, 0., diameter, diameter);
                let root = vello::kurbo::Affine::IDENTITY;
                let mut buffer = [0; 4];
                let name: &str = if initial == '\0' {
                    label.trim_start_matches('@')
                } else {
                    initial.encode_utf8(&mut buffer)
                };
                crate::face::Face::new(face, name).draw_in(&mut scene, root, self, at, theme::p());
                crate::pill::draw_bot_avatar_border(&mut scene, root, face, at);
            }
            Some(scene)
        } else {
            None
        };
        // Inline references share the surrounding line's height and baseline.
        // Adding the label's leading and another pair of pads made a compact
        // composer grow when a page/file, skill or Bot mention was inserted.
        let height = style.line_height;
        let inline_ascent = (style.line_height + cap_height_of(&label_layout)) * 0.5;
        let fixed = horizontal_padding * 2.0
            + leading_width
            + gap
            + if artifact.is_some() { 2. * gap } else { 0. }
            + if avatar.is_some() && icon.is_some() {
                icon_slot + gap
            } else {
                0.0
            };
        // Parley can wrap an oversized box away from its leading zero-width
        // strut, leaving a blank first line. Fit just the displayed captions,
        // keeping both actions, the full accessible label and the anchor.
        // An inline object is fitted the same way: its caption can be the
        // opening sentence of a chat, wider than a narrow column.
        if matches!(kind, PillKind::Assignment(..) | PillKind::Object(_)) {
            let budget = (max_width - fixed).max(0.);
            let title_width = artifact.as_ref().map_or(0., Layout::width);
            if label_layout.width() + title_width > budget {
                let label_budget = budget - title_width.min(budget * 0.5);
                if label_layout.width() > label_budget {
                    let text = elide_measured(display_label, label_budget - ELIDE_SLACK, |s| {
                        self.pill_label(s, fg, style).width()
                    });
                    label_layout = self.pill_label(&text, fg, style);
                    if label_layout.width() > label_budget {
                        label_layout = self.pill_label("", fg, style);
                    }
                }
                let remaining = budget - label_layout.width();
                if let Some(title) = artifact_text
                    && title_width > remaining
                {
                    let text = elide_middle_measured(title, remaining - ELIDE_SLACK, |s| {
                        self.pill_label(s, fg, style).width()
                    });
                    artifact = Some(self.pill_label(&text, fg, style));
                }
            }
        }
        let visual = PillVisual {
            width: fixed + label_layout.width() + artifact.as_ref().map_or(0., Layout::width),
            height,
            horizontal_padding,
            inline_ascent,
            label_baseline,
            label_descent,
            icon_slot,
            leading_width,
            avatar_diameter,
            label: label_layout,
            icon,
            avatar,
            artifact,
        };
        let size = (visual.width, visual.inline_ascent);
        self.pills.0.insert(key, visual);
        size
    }

    /// A color emoji sized into a square icon `slot` — a page emoji in a
    /// pill's icon band, a callout's icon in its box.
    pub fn emoji_layout(&mut self, emoji: &str, slot: f32) -> Layout<Brush> {
        // Colour emoji fill their em box more than outline icons — a touch
        // under the slot keeps them from reading larger than a document mark.
        let size = (slot * 0.95).max(8.0);
        let style = theme::TextStyle::new(
            theme::TextMetrics::new(size, size * 1.25),
            theme::FontWeight::Medium,
        );
        self.simple_layout(emoji, style)
    }

    /// Pill label: document body size, semibold — same face as the paragraph.
    fn pill_label(&mut self, text: &str, fg: Brush, style: PillTextStyle) -> Layout<Brush> {
        self.shaped(
            text,
            style.stack,
            Setting {
                size: style.size,
                line_height: LineHeight::Absolute(style.line_height),
                weight: theme::FontWeight::SemiBold.value(),
                wrap: None,
                brush: fg.0,
            },
        )
    }

    /// A pill label truncated with `…` to fit `max_w`, keeping the full label
    /// when it already fits. Oversized labels are rare (a very long host), so a
    /// binary search over the prefix length is plenty.
    fn fitted_pill_label(
        &mut self,
        text: &str,
        fg: Brush,
        max_w: f32,
        style: PillTextStyle,
    ) -> Layout<Brush> {
        let full = self.pill_label(text, fg, style);
        if full.width() <= max_w || text.is_empty() {
            return full;
        }
        let chars: Vec<char> = text.chars().collect();
        let mut lo = 1;
        let mut hi = chars.len();
        let mut best = 1;
        while lo <= hi {
            let mid = (lo + hi) / 2;
            let mut s: String = chars[..mid].iter().collect();
            s.push('…');
            if self.pill_label(&s, fg, style).width() <= max_w {
                best = mid;
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        }
        let mut s: String = chars[..best].iter().collect();
        s.push('…');
        self.pill_label(&s, fg, style)
    }

    /// A standalone string laid out wrapping at `max_w` — for chrome that may
    /// be long, like a link tooltip's URL or a toast path with no spaces.
    ///
    /// **`OverflowWrap::Anywhere`**, so a continuous token (path, URL) still
    /// breaks at the width rather than overflowing the box.
    pub fn simple_layout_wrapped(
        &mut self,
        text: &str,
        style: theme::TextStyle,
        max_w: f32,
    ) -> Layout<Brush> {
        self.simple_layout_wrapped_in(text, style, theme::ui_stack(), max_w)
    }

    /// Like [`simple_layout_wrapped`](Self::simple_layout_wrapped), with each
    /// wrapped line centered horizontally within `max_w`.
    pub fn simple_layout_wrapped_centered(
        &mut self,
        text: &str,
        style: theme::TextStyle,
        max_w: f32,
    ) -> Layout<Brush> {
        let mut layout = self.simple_layout_wrapped(text, style, max_w);
        layout.align(Alignment::Center, AlignmentOptions::default());
        layout
    }

    /// Wrapped chrome text using an explicit font stack, including diagnostic numbers.
    pub fn simple_layout_wrapped_in(
        &mut self,
        text: &str,
        style: theme::TextStyle,
        stack: &str,
        max_w: f32,
    ) -> Layout<Brush> {
        self.shaped(
            text,
            stack,
            Setting {
                size: style.metrics.size,
                line_height: LineHeight::Absolute(style.metrics.line_height),
                weight: style.weight.value(),
                wrap: Some((max_w, OverflowWrap::Anywhere)),
                brush: theme::p().text,
            },
        )
    }

    /// Wrapped text in an explicit font stack at a **raw** wght position: a
    /// document's body weight is its family's own, and no chrome role's (see
    /// [`simple_layout_at_weight`](Self::simple_layout_at_weight)). What a
    /// plain editor needs to set a file's text the way a page sets prose.
    pub fn wrapped_layout_at_weight(
        &mut self,
        text: &str,
        metrics: theme::TextMetrics,
        stack: &str,
        weight: f32,
        max_w: f32,
    ) -> Layout<Brush> {
        self.shaped(
            text,
            stack,
            Setting {
                size: metrics.size,
                line_height: LineHeight::Absolute(metrics.line_height),
                weight,
                wrap: Some((max_w, OverflowWrap::Anywhere)),
                brush: theme::p().text,
            },
        )
    }

    /// Like [`simple_layout_wrapped`](Self::simple_layout_wrapped) with
    /// per-range ink and strikethrough on top — what a surface needs to mark
    /// words inside a wrapped paragraph (a diff's insertions and deletions, a
    /// linted phrase) without owning parley's style vocabulary itself.
    ///
    /// `base` recolours the whole string before the ranges apply; `None` keeps
    /// the theme's text colour. `weight` is a raw wght position, for the same
    /// reason [`simple_layout_at_weight`](Self::simple_layout_at_weight) takes
    /// one.
    pub fn styled_layout(
        &mut self,
        text: &str,
        metrics: theme::TextMetrics,
        weight: f32,
        max_w: f32,
        base: Option<peniko::Color>,
        ranges: &[RangeStyle],
    ) -> Layout<Brush> {
        self.styled_layout_in(
            text,
            metrics,
            theme::ui_stack(),
            weight,
            max_w,
            base,
            ranges,
        )
    }

    /// [`styled_layout`](Self::styled_layout) in an explicit font stack —
    /// the chat's messages, set in the chat font.
    #[allow(clippy::too_many_arguments)]
    pub fn styled_layout_in(
        &mut self,
        text: &str,
        metrics: theme::TextMetrics,
        stack: &str,
        weight: f32,
        max_w: f32,
        base: Option<peniko::Color>,
        ranges: &[RangeStyle],
    ) -> Layout<Brush> {
        let size = metrics.size;
        let mut b = self
            .layout_cx
            .ranged_builder(&mut self.font_cx, text, 1.0, true);
        b.push_default(StyleProperty::FontFamily(FontFamily::Source(
            Cow::Borrowed(stack),
        )));
        b.push_default(StyleProperty::FontSize(size));
        b.push_default(StyleProperty::LineHeight(LineHeight::Absolute(
            metrics.line_height,
        )));
        b.push_default(StyleProperty::OverflowWrap(OverflowWrap::Anywhere));
        push_axes(&mut b, size, weight);
        b.push_default(StyleProperty::Brush(Brush(base.unwrap_or(theme::p().text))));
        for styled in ranges {
            if styled.range.is_empty() {
                continue;
            }
            if let Some(color) = styled.color {
                b.push(StyleProperty::Brush(Brush(color)), styled.range.clone());
            }
            if styled.strikethrough {
                b.push(StyleProperty::Strikethrough(true), styled.range.clone());
            }
            if styled.hidden {
                b.push(StyleProperty::FontSize(HIDDEN_SIZE), styled.range.clone());
                b.push(
                    StyleProperty::Brush(Brush(peniko::Color::TRANSPARENT)),
                    styled.range.clone(),
                );
            }
        }
        let mut layout = b.build(text);
        layout.break_all_lines(Some(max_w));
        layout.align(Alignment::Start, AlignmentOptions::default());
        layout
    }

    /// `text`, cut with an ellipsis if it will not fit in `max_w`.
    ///
    /// **What wrapping cannot do.** Laying a label out wrapped and drawing one
    /// line deep breaks at a *word boundary* for free, which is why chrome does
    /// that — but a name with no boundary in it (`Screenshot_20260728-2310…`,
    /// a URL, a German compound) has nowhere to break, so the line simply
    /// overflows and the label runs out of its column. Everything reads as
    /// `Screenshot_2026072` with no sign that there was more.
    ///
    /// **Measured, not counted.** Cutting at a character count is wrong at any
    /// proportional size — `WWW` and `iii` are not the same width — so this
    /// measures, estimates a cut from the overshoot, and corrects. Bounded at
    /// [`ELIDE_TRIES`] layouts, and only for a label that actually overflows: a
    /// row that fits costs the one layout it already cost.
    ///
    /// Cuts on a **character** boundary, never a byte, so a multi-byte glyph is
    /// never sliced in half.
    pub fn elided(&mut self, text: &str, style: theme::TextStyle, max_w: f32) -> String {
        self.elided_in(text, style, theme::ui_stack(), max_w)
    }

    /// Elide `text` to `max_w` and shape it as a single UI-stack line, caching
    /// the resulting [`Layout`] on this engine. Hits allocate nothing and skip
    /// all Parley shaping; font or palette changes invalidate automatically.
    pub fn elided_layout(
        &mut self,
        text: &str,
        style: theme::TextStyle,
        max_w: f32,
    ) -> Arc<Layout<Brush>> {
        let epoch = ElidedCacheEpoch::now();
        if self.elided_epoch != Some(epoch) {
            self.elided_layouts.clear();
            self.elided_epoch = Some(epoch);
        }
        let size_bits = style.metrics.size.to_bits();
        let line_height_bits = style.metrics.line_height.to_bits();
        let weight_bits = style.weight.value().to_bits();
        let max_w_bits = max_w.to_bits();
        let hash =
            ElidedCacheKey::hash_parts(text, size_bits, line_height_bits, weight_bits, max_w_bits);
        if let Some((key, layout)) = self.elided_layouts.get(&hash)
            && key.matches(text, size_bits, line_height_bits, weight_bits, max_w_bits)
        {
            return Arc::clone(layout);
        }
        let fitted = self.elided(text, style, max_w);
        let layout = Arc::new(self.simple_layout(&fitted, style));
        if self.elided_layouts.len() >= ELIDED_LAYOUT_CACHE_CAP {
            self.elided_layouts.clear();
        }
        self.elided_layouts.insert(
            hash,
            (
                ElidedCacheKey {
                    text: text.to_owned(),
                    size_bits,
                    line_height_bits,
                    weight_bits,
                    max_w_bits,
                },
                Arc::clone(&layout),
            ),
        );
        layout
    }

    /// One measured line retaining both ends. Paths and commands keep more
    /// of their ending, where the final folder or arguments identify them.
    pub fn elided_middle(&mut self, text: &str, style: theme::TextStyle, max_w: f32) -> String {
        elide_middle_measured(text, max_w, |value| {
            self.simple_layout(value, style).width()
        })
    }

    /// Measure and elide in the same explicit stack used to paint the result.
    pub fn elided_in(
        &mut self,
        text: &str,
        style: theme::TextStyle,
        stack: &str,
        max_w: f32,
    ) -> String {
        elide_measured(text, max_w, |text| {
            self.simple_layout_in(text, style, stack).width()
        })
    }

    /// Elide using the same mixed-font metrics as [`Self::numeric_layout`].
    pub fn numeric_elided(&mut self, text: &str, style: theme::TextStyle, max_w: f32) -> String {
        elide_measured(text, max_w, |text| {
            self.numeric_layout(text, style, None).width()
        })
    }
}

/// **How far a text may overrun its room and still be shown whole.** A
/// control measured to fit its label gives it exactly that room again, and
/// float rounding then found "Close" two millionths of a pixel too wide, so
/// a review card's button read "Clo…" (Steven, 2026-11-25: "Still not
/// showing the full string"). Half a pixel of overrun into padding cannot
/// be seen; an ellipsis can.
const ELIDE_SLACK: f32 = 0.5;

fn elide_middle_measured(text: &str, max_w: f32, mut width: impl FnMut(&str) -> f32) -> String {
    if max_w <= 0.0 {
        return String::new();
    }
    if width(text) <= max_w + ELIDE_SLACK {
        return text.to_owned();
    }
    if width(ELLIPSIS) > max_w {
        return String::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let cut = |keep: usize| {
        let head = keep / 3;
        let tail = keep - head;
        let mut result: String = chars[..head].iter().collect();
        result.push_str(ELLIPSIS);
        result.extend(&chars[chars.len() - tail..]);
        result
    };
    let (mut fits, mut overflows) = (0, chars.len());
    for _ in 0..ELIDE_TRIES {
        if overflows - fits <= 1 {
            break;
        }
        let keep = (fits + overflows) / 2;
        if width(&cut(keep)) <= max_w {
            fits = keep;
        } else {
            overflows = keep;
        }
    }
    cut(fits)
}

#[cfg(test)]
mod elision_tests;

fn elide_measured(text: &str, max_w: f32, mut width: impl FnMut(&str) -> f32) -> String {
    if max_w <= 0.0 {
        return String::new();
    }
    let full = width(text);
    if full <= max_w + ELIDE_SLACK {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    // The proportion that fits, less room for the ellipsis. A first guess
    // from the ratio lands within a character or two on almost any string,
    // and the loop below only has to walk the remainder.
    let room = (max_w / full).clamp(0.0, 1.0);
    let mut keep = ((chars.len() as f32 * room).floor() as usize).min(chars.len());
    for _ in 0..ELIDE_TRIES {
        if keep == 0 {
            return ELLIPSIS.to_string();
        }
        let candidate: String = chars[..keep].iter().collect::<String>() + ELLIPSIS;
        if width(&candidate) <= max_w {
            return candidate;
        }
        // Shrink by the overshoot rather than by one: a wildly wrong guess
        // converges in the same handful of steps as a nearly-right one.
        let over = 1.max(keep / 8);
        keep = keep.saturating_sub(over);
    }
    chars[..keep].iter().collect::<String>() + ELLIPSIS
}

/// What a standalone layout is set in, beyond its text and family stack:
/// the inputs of [`TextEngine::shaped`] that the public entry points take
/// from a role, a step or the caller.
struct Setting {
    size: f32,
    line_height: LineHeight,
    weight: f32,
    /// The width to break lines at and how a too-long word breaks; `None`
    /// lays the text out as one line.
    wrap: Option<(f32, OverflowWrap)>,
    brush: peniko::Color,
}

/// One character, not three dots: it kerns, and it is what every other list in
/// the app would use.
const ELLIPSIS: &str = "…";

/// How many corrections [`TextEngine::elided`] will pay for. Each is one parley
/// layout of a short string, and only an overflowing label gets here at all —
/// but this is per row per frame in the worst case, so it is bounded rather
/// than looped to convergence.
const ELIDE_TRIES: usize = 6;

/// The recognisable part of a URL for display: the host (or mailto address),
/// dropping scheme, path and query. `None` when `label` is not a URL — a
/// hand-written caption like "Terms page" — so those render verbatim.
fn host_of(label: &str) -> Option<String> {
    let t = label.trim();
    if let Some(rest) = t.strip_prefix("mailto:") {
        let addr = rest.split('?').next().unwrap_or(rest);
        return (!addr.is_empty()).then(|| addr.to_owned());
    }
    let rest = t.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    (!host.is_empty()).then(|| host.to_owned())
}

/// Cap height of the first run, else ~0.72× ascent — the capital-M band icons use.
fn cap_height_of(layout: &Layout<Brush>) -> f32 {
    layout
        .lines()
        .next()
        .and_then(|line| line.runs().next())
        .map(|run| {
            let m = run.metrics();
            m.cap_height
                .filter(|c| *c > 0.5)
                .unwrap_or(m.ascent * 0.72)
                .max(1.0)
        })
        .unwrap_or_else(|| theme::role::body().metrics.size * 0.72)
}

/// The two axis settings every text layout in the app wants: how heavy, and at
/// what optical size.
///
/// **Weight**, because vello does no gamma correction or stem darkening — every
/// face renders lighter here than the same face does in a native control, and a
/// real Medium is the way back. On the bundled variable families fontique turns
/// this into a genuine `wght` axis position; on a static family it would
/// instead switch on faux-bold stroking, which is why the number comes from
/// [`FontChoice::weight`](theme::FontChoice::weight) rather than being a
/// constant.
///
/// **Optical size**, because fontique's synthesis only ever touches
/// `wght`/`wdth`/`ital` — nothing sets `opsz`, so a face that has the axis
/// would draw 30px display text with the letterfit meant for 14px. Setting it
/// to the font size is what CSS calls automatic optical sizing. A face without
/// the axis ignores it and out-of-range values are clamped by the shaper, so
/// this is safe for every family, bundled or not.
/// The size a [hidden](RangeStyle::hidden) range is set at: small enough
/// to take no room a person could see, never zero, which a shaper may
/// refuse.
const HIDDEN_SIZE: f32 = 0.01;

/// One styled byte range in a [`TextEngine::styled_layout`] build.
#[derive(Clone, Debug)]
pub struct RangeStyle {
    pub range: std::ops::Range<usize>,
    /// Ink for the range; `None` keeps the layout's base colour.
    pub color: Option<peniko::Color>,
    pub strikethrough: bool,
    /// **Kept in the text, not seen**: no width and no ink. For a marker
    /// the text has to carry — so what is selected and copied, and every
    /// byte offset into it, stay what they were — that the surface draws
    /// another way (the person's quoted lines: their `│` became a bar).
    pub hidden: bool,
}

pub fn push_axes(b: &mut RangedBuilder<'_, Brush>, size: f32, weight: f32) {
    b.push_default(StyleProperty::FontWeight(FontWeight::new(weight)));
    b.push_default(StyleProperty::FontVariations(FontVariations::List(
        Cow::Owned(vec![FontVariation::new(Tag::new(b"opsz"), size)]),
    )));
}

/// Every bundled face, read from disk **once per process**.
///
/// This is a cache because [`TextEngine::new`] is not called once — there is an
/// engine per *view*: one per open tab, one for the container's chrome, one per
/// welcome tab. Reading the files per engine meant opening a tab cost a fresh
/// ~15 MB of `std::fs::read` and its own copy of every byte, which is the sort
/// of thing the performance rules in `AGENTS.md` exist to catch.
///
/// `Blob` is `Arc`-backed, so handing each `FontContext` a clone shares the
/// bytes instead of duplicating them, and every engine after the first touches
/// no disk at all.
static BUNDLED: OnceLock<Vec<(Blob<u8>, &'static str)>> = OnceLock::new();

/// Whether `family` is one of the faces Koru ships.
pub(crate) fn is_bundled_family(family: &str) -> bool {
    bundled().iter().any(|(_, name)| *name == family)
}

fn bundled() -> &'static [(Blob<u8>, &'static str)] {
    BUNDLED.get_or_init(|| {
        let mut out = Vec::new();
        let mut load = |file: &'static str, family: &'static str| {
            let Some(mut bytes) = read_asset(file) else {
                // Not fatal by design: the font stacks fall through to the OS,
                // so text still renders, just not identically across platforms.
                eprintln!(
                    "note: {file} not found; run scripts/setup/fetch-fonts.sh (or .ps1) \
                     to bundle it. Falling back to system fonts for {family}"
                );
                return;
            };
            strip_unhinted_prep_stub(&mut bytes);
            let blob = Blob::new(Arc::new(bytes) as Arc<dyn AsRef<[u8]> + Send + Sync>);
            out.push((blob, family));
        };

        // Each family registers all of its files (a variable pair, a static
        // instance set, or a lone variable roman) under one family name with
        // `style: None`. That is what lets the italic member join its family
        // for Ctrl+I — and for a `RomanOnly` family (Manrope), it is what
        // leaves fontique no italic to find, so Ctrl+I faux-skews by design.
        for family in theme::BUNDLED_FAMILIES {
            match *family {
                theme::BundledFamily::Variable {
                    roman,
                    italic,
                    family,
                } => {
                    load(roman, family);
                    load(italic, family);
                }
                theme::BundledFamily::Static { files, family } => {
                    for file in files {
                        load(file, family);
                    }
                }
                theme::BundledFamily::RomanOnly { roman, family } => {
                    load(roman, family);
                }
            }
        }
        load(theme::NOTO_KR_FILE, theme::NOTO_KR_FAMILY);
        // Icons are glyphs, so they register exactly like a text face and
        // parley shapes them with everything else.
        load(theme::PHOSPHOR_FILE, crate::icons::FAMILY);
        // Its Fill weight, under its own family — same codepoints, solid
        // shapes. Optional in practice: a tree that has not re-run
        // `fetch-fonts` simply has no such family, and `icon_layout_filled`
        // notices and draws the regular face.
        load(theme::PHOSPHOR_FILL_FILE, crate::icons::FAMILY_FILL);
        out
    })
}

/// Whether Phosphor's Fill face was found beside the exe.
///
/// Read off the same one-shot cache the registration uses, so it costs a slice
/// scan and never a second file read.
fn fill_is_bundled() -> bool {
    bundled()
        .iter()
        .any(|(_, family)| *family == crate::icons::FAMILY_FILL)
}

/// Register the bundled fonts under stable family names, so the stacks in
/// [`FontChoice::stack`](theme::FontChoice::stack) resolve the same way on
/// Windows, macOS, and Linux.
///
/// Most text faces are variable: parley drives their `wght` axis through
/// `Run::normalized_coords`, so one file covers every weight. Poppins is the
/// exception — it ships a static instance per weight, so fontique matches the
/// nearest weight from the registered set. See `theme::BundledFamily` for the
/// three delivery shapes (Variable / Static / RomanOnly).
/// A `FontContext` with every bundled face already registered, built **once per
/// process** and cloned into each [`TextEngine`].
///
/// ## Why this exists — measured, because the numbers are not guessable
///
/// `FontContext::new()` "discovers system fonts", which on macOS means
/// enumerating the Core Text collection. On this machine, debug build:
///
/// | | |
/// | --- | --- |
/// | `FontContext::new()` | **30–258 ms** |
/// | `register_bundled_fonts` | 44 µs |
/// | `FontContext::clone()` | **375 ns** (23 µs for the first) |
///
/// There is a `TextEngine` per view — one per open tab, one for the container's
/// chrome, one per welcome tab — so before this, **opening a tab paid a fresh
/// system-font enumeration**. `apps/koru/src/perf.rs` measured 48 ms per tab on
/// macOS against 384 µs on Windows, and the same test's own comment had already
/// recorded the Windows figure without anyone being able to see the gap. That is
/// squarely what the performance rules in `AGENTS.md` call a bug rather than a
/// trade: switching tabs has to feel instant.
///
/// The blob cache below ([`bundled`]) was doing its job perfectly — 44 µs — and
/// was not the problem. The cost sat one level up, in the call the cache could
/// not see.
///
/// **Cloning shares the discovery.** parley's own documentation calls
/// `FontContext` "a global resource with only one per-application", which is the
/// shape this restores without giving up the per-view engine that
/// `AGENTS.md` describes: each view still owns its `LayoutContext` and its pill
/// cache, and only the font database is shared.
static PROTOTYPE: OnceLock<FontContext> = OnceLock::new();

pub(crate) fn prototype() -> &'static FontContext {
    PROTOTYPE.get_or_init(|| {
        let mut font_cx = FontContext::new();
        register_bundled_fonts(&mut font_cx);
        register_symbol_fallbacks(&mut font_cx);
        font_cx
    })
}

/// Append platform symbol, math, historic, and last-resort emoji faces to
/// `fontique`'s universal fallback tail.
///
/// ## Why here and not in [`FontChoice::stack`](theme::FontChoice::stack)
///
/// `parley` resolves `Script::Common` characters (Mathematical Alphanumeric
/// Symbols `U+1D400..U+1D7FF`, Braille, musical symbols, dingbats, technical
/// symbols, supplemental math/arrows) under the surrounding run's script
/// (usually `Latn`), so `fontique`'s per-script OS fallback only supplies a
/// Latin face (`Segoe UI` / `.SF NS`) and never reaches symbol or math fonts.
///
/// Putting `Segoe UI Symbol` into `FontChoice::stack` would fix those symbols
/// at the cost of breaking color emoji: `parley` appends `GenericFamily::Emoji`
/// *after* the explicit family stack, and `Segoe UI Symbol` contains monochrome
/// outlines for over a thousand emoji (`🚀`, `🔬`, `🔥`, `👍`, `✅`, …).
///
/// Registering these families in `fontique`'s fallback list instead places them
/// *after* both the explicit stack and `GenericFamily::Emoji`: color emoji
/// still hit `Segoe UI Emoji` / `Apple Color Emoji` first, while every missing
/// `Script::Common` symbol/math glyph resolves cleanly instead of `.notdef`.
fn register_symbol_fallbacks(font_cx: &mut FontContext) {
    use parley::fontique::{FallbackKey, GenericFamily, Script};

    let mut extras = Vec::new();
    let mut push_unique = |id| {
        if !extras.contains(&id) {
            extras.push(id);
        }
    };

    for name in [
        "Segoe UI Symbol",
        "Apple Symbols",
        "Noto Sans Symbols 2",
        "Noto Sans Symbols",
    ] {
        if let Some(id) = font_cx.collection.family_id(name) {
            push_unique(id);
        }
    }
    let math_ids: Vec<_> = font_cx
        .collection
        .generic_families(GenericFamily::Math)
        .collect();
    for id in math_ids {
        push_unique(id);
    }
    for name in [
        "Cambria Math",
        "STIX Two Math",
        "Noto Sans Math",
        "Segoe UI Historic",
        "DejaVu Sans",
    ] {
        if let Some(id) = font_cx.collection.family_id(name) {
            push_unique(id);
        }
    }
    // Catch newer Unicode emoji that parley's `is_emoji_or_pictograph` does not
    // yet tag for `GenericFamily::Emoji`, without overriding monochrome symbols
    // that the symbol faces above already cover.
    let emoji_ids: Vec<_> = font_cx
        .collection
        .generic_families(GenericFamily::Emoji)
        .collect();
    for id in emoji_ids {
        push_unique(id);
    }

    if extras.is_empty() {
        return;
    }

    // `fontique::Query::set_fallbacks` unconditionally appends the default
    // `Hani` fallback list after every run's own script fallback (parley#597),
    // so appending here covers every script (`Latn`, `Cyrl`, `Hang`, `Arab`,
    // `Hani`, …) once with no duplicate queries. Resolve the OS `Hani` face
    // first so it stays ahead of the symbol/math tail.
    let hani = FallbackKey::new(Script::from_bytes(*b"Hani"), None);
    let mut combined: Vec<_> = font_cx.collection.fallback_families(hani).collect();
    for id in extras {
        if !combined.contains(&id) {
            combined.push(id);
        }
    }
    font_cx.collection.set_fallbacks(hani, combined.into_iter());
    // Sync the prototype's cache before clones inherit it.
    let _ = font_cx.collection.fallback_families(hani);
}

fn register_bundled_fonts(font_cx: &mut FontContext) {
    for (blob, family) in bundled() {
        let registered = font_cx.collection.register_fonts(
            blob.clone(),
            Some(FontInfoOverride {
                family_name: Some(family),
                width: None,
                // Left to the face. This is what lets the italic file join its
                // family as the italic member rather than overwriting the roman.
                style: None,
                weight: None,
                axes: None,
            }),
        );
        if registered.is_empty() {
            eprintln!("warning: a bundled face for {family} could not be parsed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **What wrapping could not do.** A screenshot's name has no word boundary
    /// in it, so laying it out wrapped and drawing one line deep left it
    /// overflowing its column with nothing to say it had been cut.
    #[test]
    fn a_name_with_nowhere_to_break_is_cut_with_an_ellipsis() {
        let mut e = TextEngine::new();
        let long = "Screenshot_20260728-231045_Chrome_and_then_some_more";
        let full = e.simple_layout(long, theme::role::row()).width();
        let room = full * 0.4;

        let cut = e.elided(long, theme::role::row(), room);
        assert!(cut.ends_with('…'), "{cut:?}");
        assert!(cut.len() < long.len());
        assert!(
            e.simple_layout(&cut, theme::role::row()).width() <= room,
            "and it actually fits: {cut:?}"
        );
    }

    /// A label that fits is returned untouched — no ellipsis, and no second
    /// layout paid for it.
    #[test]
    fn a_name_that_fits_is_left_alone() {
        let mut e = TextEngine::new();
        let name = "Brief";
        let room = e.simple_layout(name, theme::role::row()).width() + 10.0;
        assert_eq!(e.elided(name, theme::role::row(), room), name);
    }

    /// Measured rather than counted: `WWW` and `iii` are not the same width, so
    /// a character count would cut one of them in the wrong place.
    #[test]
    fn the_cut_is_by_width_and_not_by_character_count() {
        let mut e = TextEngine::new();
        let room = 60.0;
        let wide = e.elided(&"W".repeat(40), theme::role::row(), room);
        let narrow = e.elided(&"i".repeat(40), theme::role::row(), room);
        assert!(
            narrow.chars().count() > wide.chars().count(),
            "more narrow glyphs fit in the same room: {narrow:?} vs {wide:?}"
        );
    }

    /// Cuts on a character boundary, never a byte — slicing a multi-byte glyph
    /// in half would panic.
    #[test]
    fn a_multi_byte_name_is_never_sliced_in_half() {
        let mut e = TextEngine::new();
        for room in [1.0, 5.0, 20.0, 60.0] {
            let cut = e.elided("한국어문서제목입니다아주깁니다", theme::role::row(), room);
            assert!(cut.is_char_boundary(cut.len()));
        }
    }

    /// No room at all is no text, rather than an ellipsis floating in a column
    /// that has been squeezed shut.
    #[test]
    fn no_room_is_no_label() {
        let mut e = TextEngine::new();
        assert_eq!(e.elided("Brief", theme::role::row(), 0.0), "");
    }

    /// A link pill carries a scheme icon — a Phosphor glyph chosen by the URL —
    /// while other pill kinds have none (they still draw vectors). Two links
    /// with the same caption but different schemes are distinct cache entries,
    /// so neither steals the other's icon.
    ///
    /// Skipped when the font is absent, like the test above.
    #[test]
    fn a_link_pill_carries_the_scheme_icon() {
        if read_asset(theme::PHOSPHOR_FILE).is_none() {
            eprintln!("skipping: run ./koru.sh fonts to exercise this");
            return;
        }
        let mut engine = TextEngine::new();
        // Measure first (mutable), then read back (immutable) — the two cannot
        // overlap, since each borrow of the cache lives until the assertions.
        let _ = engine.measure_pill(PillKind::Link, "example.com", Some("https://example.com"));
        let _ = engine.measure_pill(PillKind::Link, "example.com", Some("mailto:a@b.com"));
        let _ = engine.measure_pill(PillKind::Date, "Aug 2", None);

        let https = engine
            .pills
            .get(PillKind::Link, "example.com", Some("https://example.com"))
            .expect("cached");
        let https_icon = https.icon.as_ref().expect("a link has a scheme glyph");
        assert!(https_icon.width() > 0.0, "the glyph has advance");

        // Same caption, different scheme -> a distinct entry with its own icon.
        let mailto = engine
            .pills
            .get(PillKind::Link, "example.com", Some("mailto:a@b.com"))
            .expect("cached");
        let mailto_icon = mailto.icon.as_ref().expect("mailto link has a glyph");
        assert!(
            !std::ptr::eq(https_icon, mailto_icon),
            "different schemes are different visuals"
        );

        // A non-link pill has no glyph icon; it keeps its vector icon.
        let date = engine
            .pills
            .get(PillKind::Date, "Aug 2", None)
            .expect("cached");
        assert!(date.icon.is_none(), "non-link pills keep their vector icon");
    }

    /// Leading emoji is peeled into the icon slot and off the label — same
    /// spacing as a document mark (Explore/tabs rule).
    #[test]
    fn a_document_pill_uses_leading_emoji_as_its_icon() {
        let mut engine = TextEngine::new();
        let _ = engine.measure_pill(PillKind::Document, "🚀 Ship it", None);
        let (emoji_slot, emoji_label_w, has_icon) = {
            let with = engine
                .pills
                .get(PillKind::Document, "🚀 Ship it", None)
                .expect("cached");
            (with.icon_slot, with.label.width(), with.icon.is_some())
        };
        assert!(emoji_slot > 1.0, "emoji occupies the icon slot");
        assert!(has_icon, "emoji is laid out as the icon");
        let _ = engine.measure_pill(PillKind::Document, "Ship it", None);
        let plain = engine
            .pills
            .get(PillKind::Document, "Ship it", None)
            .expect("cached");
        assert!(
            (emoji_label_w - plain.label.width()).abs() < 2.0,
            "peeled label matches a plain title of the remainder"
        );
        assert!(
            (emoji_slot - plain.icon_slot).abs() < 0.5,
            "emoji slot matches document-mark slot"
        );
    }

    /// A reference occupies one surrounding line, with its label on that
    /// line's baseline; descenders remain inside its visual bounds.
    #[test]
    fn inline_references_fit_the_surrounding_line() {
        let mut engine = TextEngine::new();
        for kind in [
            PillKind::Document,
            PillKind::File,
            PillKind::Bot(2),
            PillKind::Skill,
            PillKind::Object(crate::pill::ObjectGlyph::Chat),
            PillKind::Object(crate::pill::ObjectGlyph::Project),
            PillKind::Object(crate::pill::ObjectGlyph::Terminal),
        ] {
            let _ = engine.measure_pill(kind, "Catalog", None);
            let v = engine.pills.get(kind, "Catalog", None).expect("cached");
            assert!((v.height - PillTextStyle::body().line_height).abs() < 0.01);
            assert!((v.inline_ascent - (v.height + cap_height_of(&v.label)) * 0.5).abs() < 0.01);
            assert!(v.label_descent > 0.5, "Catalog has a descender");
            assert!(v.inline_ascent < v.height);
            assert!(v.icon_slot <= v.height);
        }
    }

    /// **A folder pill sits in a sentence as a page's does**, with the folder
    /// mark where the page's is, and its color is the tree's: an accent the
    /// person chose, or none for the quiet default — never a guess for a
    /// token this build does not know.
    #[test]
    fn a_folder_pill_is_a_document_pill_with_the_folder_mark() {
        use crate::pill::FolderTint;
        let mut engine = TextEngine::new();
        let blue = FolderTint::of(Some("blue"));
        let kind = PillKind::Folder(blue);
        let _ = engine.measure_pill(kind, "Files", None);
        let visual = engine.pills.get(kind, "Files", None).expect("cached");
        assert_eq!(visual.horizontal_padding, 0.0);
        assert!(visual.icon.is_some(), "it leads with a mark");
        assert!(visual.icon_slot > 1.0);

        assert_eq!(blue.color(), theme::accent_tone("blue").map(|t| t.swatch));
        assert_eq!(FolderTint::of(None), FolderTint::PLAIN);
        assert_eq!(FolderTint::of(Some("chartreuse")), FolderTint::PLAIN);
        assert_eq!(FolderTint::PLAIN.color(), None);
        assert_ne!(
            PillKind::Folder(blue),
            PillKind::Folder(FolderTint::of(Some("red"))),
            "a color change is a new pill to measure and draw"
        );
    }

    #[test]
    fn document_and_link_pills_have_no_horizontal_padding() {
        let mut engine = TextEngine::new();
        for (kind, url) in [
            (PillKind::Document, None),
            (PillKind::Link, Some("https://example.com")),
        ] {
            let _ = engine.measure_pill(kind, "Example", url);
            let visual = engine.pills.get(kind, "Example", url).expect("cached");
            assert_eq!(visual.horizontal_padding, 0.0);
        }

        let _ = engine.measure_pill(PillKind::Date, "Aug 2", None);
        let date = engine
            .pills
            .get(PillKind::Date, "Aug 2", None)
            .expect("cached");
        assert_eq!(date.horizontal_padding, theme::PILL_PAD_X);
    }

    /// **An object pill sits in the sentence like a page link**: no inset of
    /// its own, its kind's glyph measured into the icon slot, and a positive
    /// width that is the slot, the gap and the name — in every script a name
    /// can be written in.
    #[test]
    fn an_object_pill_leads_with_its_glyph_and_takes_no_inset() {
        use crate::pill::ObjectGlyph;
        let mut engine = TextEngine::new();
        for object in ObjectGlyph::ALL {
            let kind = PillKind::Object(object);
            for name in ["Pricing objections", "定价异议的讨论", "اعتراضات التسعير"]
            {
                let (width, ascent) = engine.measure_pill(kind, name, None);
                let visual = engine.pills.get(kind, name, None).expect("cached");
                assert_eq!(visual.horizontal_padding, 0.0, "{object:?}");
                assert!(visual.icon.is_some(), "{object:?} measures its glyph");
                assert!(visual.avatar.is_none(), "{object:?} wears no face");
                assert!(visual.icon_slot > 0.0);
                assert!(visual.label.width() > 0.0, "{name}");
                assert!(width > visual.label.width(), "{name}: the glyph has room");
                assert!(ascent > 0.0 && ascent < visual.height);
            }
        }
        let glyphs: std::collections::HashSet<char> = ObjectGlyph::ALL
            .into_iter()
            .map(ObjectGlyph::glyph)
            .collect();
        assert_eq!(glyphs.len(), 3, "each kind is told apart by its glyph");
        assert_eq!(
            ObjectGlyph::Chat.glyph(),
            crate::icons::for_scheme(Some("koru://chat/0b8f6f0e-3c5e-4d0a-9a51-7d5b7c1f2a11")),
            "a chat object and a chat link wear the same glyph"
        );
        assert_eq!(
            crate::icons::for_scheme(Some("koru://bot/0b8f6f0e-3c5e-4d0a-9a51-7d5b7c1f2a11#CFO")),
            crate::icons::ROBOT,
            "a link to a Bot wears the Bot's mark"
        );
        assert_eq!(
            crate::icons::for_scheme(Some("koru://doc/0b8f6f0e-3c5e-4d0a-9a51-7d5b7c1f2a11")),
            crate::icons::LINK,
            "and no other Koru link does"
        );
    }

    /// **A dimmed Bot dims whole**: its face is faded with its name. Nothing
    /// else's avatar is — an assignment in a finished row keeps its face.
    #[test]
    fn only_a_dimmed_bot_fades_its_face() {
        use crate::pill::{AssignmentMark, PillKind, fades_avatar};
        assert!(fades_avatar(PillKind::Bot(3), true));
        assert!(!fades_avatar(PillKind::Bot(3), false));
        assert!(!fades_avatar(
            PillKind::Assignment(3.into(), AssignmentMark::None),
            true
        ));
        assert!(!fades_avatar(PillKind::Document, true));
    }

    /// **An object's caption is fitted to the line it is in.** A chat is
    /// named by the start of its first message, which can be a sentence; left
    /// whole it is a box wider than a narrow column, and a leading one is
    /// pushed off the first line. The drawn caption is cut with an ellipsis;
    /// the label the pill was asked for is still its key, so the full name is
    /// what a screen reader and a hover are given.
    #[test]
    fn an_object_pill_is_fitted_to_the_line_it_is_in() {
        use crate::pill::{ObjectGlyph, PillTextStyle};
        let mut engine = TextEngine::new();
        let label = "Compare the three vendor quotes and tell me which is cheapest over two years";
        for object in ObjectGlyph::ALL {
            let kind = PillKind::Object(object);
            let (whole, ascent) =
                engine.measure_pill_with_style(kind, label, None, PillTextStyle::body());
            assert!(whole > 240.0, "the fixture is a long caption: {whole}");
            for room in [240.0, 160.0, 80.0] {
                let style = PillTextStyle::body().with_assignment_width(room);
                let (fitted, fitted_ascent) =
                    engine.measure_pill_with_style(kind, label, None, style);
                assert!(fitted <= room + 0.01, "{object:?}: {fitted} in {room}");
                assert!(fitted > 0.0);
                assert!(
                    (fitted_ascent - ascent).abs() < 0.01,
                    "the line is unchanged"
                );
            }
            // A caption that already fits is not touched.
            let roomy = PillTextStyle::body().with_assignment_width(whole + 40.0);
            let (kept, _) = engine.measure_pill_with_style(kind, label, None, roomy);
            assert!((kept - whole).abs() < 0.01);
        }
    }

    /// A line of Latin and Hangul must resolve **more than one face**: the Latin
    /// stack has no Hangul coverage, so parley falls through the family list per
    /// character. The old demo seed carried Hangul and Cyrillic lines to make
    /// this visible by eye; nothing asserted it. This does.
    ///
    /// It deliberately does not name the face. Hangul resolves to the bundled
    /// Noto Sans KR when `assets/` is present and to an OS font otherwise, and
    /// the property worth pinning — that fallback happens at all — holds either
    /// way. Faces are compared by the blob they came from, which is the only
    /// identity `FontData` exposes.
    #[test]
    fn a_mixed_script_line_resolves_more_than_one_face() {
        let mut engine = TextEngine::new();
        let layout = engine.simple_layout("reward 보상 terms", theme::role::body());

        let faces: std::collections::HashSet<u64> = layout
            .lines()
            .flat_map(|l| l.items())
            .filter_map(|item| match item {
                parley::layout::PositionedLayoutItem::GlyphRun(gr) => {
                    Some(gr.run().font().data.id())
                }
                _ => None,
            })
            .collect();

        assert!(
            faces.len() >= 2,
            "Latin and Hangul came from one face ({} resolved) — either fallback \
             broke or this machine has no Hangul coverage at all",
            faces.len()
        );
    }

    /// `host_of` keeps the recognisable part of a URL — the host, or the mailto
    /// address — and returns `None` for anything that is not a URL, so a caption
    /// renders verbatim.
    #[test]
    fn host_of_keeps_only_the_host() {
        assert_eq!(
            host_of("https://edgetrade-my.sharepoint.com/:x:/g/personal/p").as_deref(),
            Some("edgetrade-my.sharepoint.com")
        );
        assert_eq!(
            host_of("http://example.com/path?q=1").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            host_of("mailto:a@b.com?subject=x").as_deref(),
            Some("a@b.com")
        );
        assert_eq!(host_of("Terms page"), None, "a caption is not a URL");
        assert_eq!(host_of("example.com"), None, "no scheme");
    }

    /// A link pill wider than the cap drops to the host (so it never overflows
    /// the line); a short URL is shown in full.
    #[test]
    fn a_long_url_pill_caps_to_the_host() {
        let mut engine = TextEngine::new();
        let url =
            "https://edgetrade-my.sharepoint.com/:x:/g/personal/someone_example_com/long/path?q=1";
        let (w, _) = engine.measure_pill(PillKind::Link, url, Some(url));
        assert!(
            w <= theme::LINK_PILL_MAX_W,
            "long pill is capped: {w} > {}",
            theme::LINK_PILL_MAX_W
        );
        // The host measured on its own produces the same label width — the cap
        // showed the host rather than truncating the full URL mid-string.
        let host = "edgetrade-my.sharepoint.com";
        let (hw, _) = engine.measure_pill(PillKind::Link, host, Some(url));
        assert!(
            (w - hw).abs() < 0.5,
            "capped pill shows the host: {w} vs {hw}"
        );
    }

    #[test]
    fn a_short_url_pill_keeps_the_full_label() {
        let mut engine = TextEngine::new();
        let url = "https://x.com";
        let (w, _) = engine.measure_pill(PillKind::Link, url, Some(url));
        // Not capped. A non-link pill with the same label is wider only by its
        // two retained horizontal insets, so nothing was truncated.
        let (plain, _) = engine.measure_pill(PillKind::Date, url, None);
        assert!(w < theme::LINK_PILL_MAX_W);
        assert!(
            ((plain - w) - theme::PILL_PAD_X * 2.0).abs() < 0.5,
            "short URL shown in full: {w} vs {plain}"
        );
    }
}

/// Where the `assets/` directory is looked for, in order — covering `cargo
/// run`, a packaged bundle, and `cargo test`. Fonts are read from its `fonts/`
/// subdirectory (see [`read_asset`]), as reminder sounds are from `reminders/`.
///
/// **The exe-relative root comes before the source-tree one**, and the order
/// matters more than it looks. `CARGO_MANIFEST_DIR` is an absolute path baked
/// in at compile time, so on the machine that built it a packaged copy would
/// happily read the source tree's fonts — and a bundle missing a face would
/// look perfect right up until somebody else ran it. Shipping layout first;
/// the build tree is the fallback, which is what `cargo run` needs.
fn asset_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("KORU_ASSETS") {
        roots.push(PathBuf::from(dir));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.join("assets"));
            // A mac release is a bundle, and codesign's seal refuses data
            // inside Contents/MacOS — so the fonts live in the sibling
            // Resources/. After the exe-relative root, so a flat layout
            // still wins where both exist.
            if let Some(contents) = dir.parent() {
                roots.push(contents.join("Resources/assets"));
            }
        }
    }
    // This crate lives at crates/koru-draw; assets/ is at the workspace root,
    // where the fetch scripts write the fonts.
    if let Some(workspace_root) = workspace_root() {
        roots.push(workspace_root.join("assets"));
    }
    roots.push(PathBuf::from("assets"));
    roots
}

/// The source tree this crate was built from, two levels above its manifest.
fn workspace_root() -> Option<PathBuf> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(|p| p.parent())
        .map(PathBuf::from)
}

/// The subdirectory of each asset root that holds the fonts:
/// `<root>/fonts/<file>`, where `fetch-fonts` writes them and the package
/// carries them.
const FONTS_DIR: &str = "fonts";

/// A bundled font's bytes, from the first root that has it.
fn read_asset(file: &str) -> Option<Vec<u8>> {
    asset_roots()
        .iter()
        .find_map(|root| std::fs::read(root.join(FONTS_DIR).join(file)).ok())
}

/// Clear `fontmake`'s 7-byte boilerplate `prep` table entry when a TrueType
/// font carries no glyph instructions (`maxp.maxSizeOfInstructions == 0`) and
/// no `fpgm` table.
///
/// `skrifa`'s [`Engine::AutoFallback`](skrifa::outline::Engine::AutoFallback)
/// chooses the TrueType bytecode interpreter over its built-in FreeType
/// auto-hinter whenever `!(max_instructions == 0 && fpgm.is_empty() &&
/// prep.is_empty())`. Unhinted Google Fonts variable TTFs (`JetBrainsMono.ttf`,
/// `Inter.ttf`, `SourceCodePro.ttf`, …) have `max_instructions == 0` and no
/// `fpgm`, yet `fontmake` writes a 7-byte `SCANCTRL`/`SCANTYPE` stub into
/// `prep` (`b8 01 ff 85 b0 04 8d`). Leaving that stub visible makes `.hint(true)`
/// run the bytecode interpreter on zero-instruction glyphs — a complete no-op —
/// instead of grid-fitting horizontal stems through the auto-hinter.
fn strip_unhinted_prep_stub(bytes: &mut [u8]) {
    if bytes.len() < 12 {
        return;
    }
    let num_tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let Some(dir_end) = 12usize.checked_add(num_tables.saturating_mul(16)) else {
        return;
    };
    if bytes.len() < dir_end {
        return;
    }
    let mut fpgm_len = 0u32;
    let mut max_instructions = None;
    let mut prep_record = None;
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        let tag = &bytes[rec..rec + 4];
        let offset = u32::from_be_bytes([
            bytes[rec + 8],
            bytes[rec + 9],
            bytes[rec + 10],
            bytes[rec + 11],
        ]) as usize;
        let length = u32::from_be_bytes([
            bytes[rec + 12],
            bytes[rec + 13],
            bytes[rec + 14],
            bytes[rec + 15],
        ]);
        match tag {
            b"fpgm" => fpgm_len = length,
            b"prep" => prep_record = Some(rec),
            b"maxp" => {
                if length >= 28
                    && let Some(end) = offset.checked_add(28)
                    && end <= bytes.len()
                {
                    max_instructions =
                        Some(u16::from_be_bytes([bytes[offset + 26], bytes[offset + 27]]));
                }
            }
            _ => {}
        }
    }
    if fpgm_len == 0
        && max_instructions == Some(0)
        && let Some(rec) = prep_record
    {
        bytes[rec + 12..rec + 16].copy_from_slice(&0u32.to_be_bytes());
    }
}

#[cfg(test)]
mod asset_tests {
    use super::*;

    /// What makes a packaged bundle self-contained. `assets/` beside the exe
    /// has to win over the build tree, or a bundle short of a font renders
    /// perfectly on the machine that built it and wrongly everywhere else —
    /// which is the kind of bug that ships.
    #[test]
    fn the_directory_beside_the_binary_beats_the_build_tree() {
        let roots = asset_roots();
        let source_tree = workspace_root().expect("workspace root").join("assets");
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join("assets")))
            .expect("a test binary has a path");

        let at = |p: &PathBuf| roots.iter().position(|r| r == p);
        let (Some(exe_at), Some(source_at)) = (at(&exe_dir), at(&source_tree)) else {
            panic!("both roots are searched: {roots:#?}");
        };
        assert!(
            exe_at < source_at,
            "exe-relative must come first: {roots:#?}"
        );
    }

    /// The override is the override. Anything that displaces it makes
    /// `KORU_ASSETS` advisory, which is not what it is for.
    #[test]
    fn the_env_override_outranks_everything() {
        // Read rather than set: the variable is process-global and this suite
        // runs in parallel, so setting it here would race the other tests.
        if let Some(dir) = std::env::var_os("KORU_ASSETS") {
            assert_eq!(asset_roots().first(), Some(&PathBuf::from(dir)));
        }
        // The relative fallback stays last, so it can never shadow a real one.
        assert_eq!(asset_roots().last(), Some(&PathBuf::from("assets")));
    }

    /// Every face the registry names is a file that exists.
    ///
    /// **Half of a drift guard**, and it is worth saying which half. The list of
    /// fonts to ship is written down three times — here in `BUNDLED_FAMILIES`,
    /// in `scripts/setup/fetch-fonts.{ps1,sh}`, and in `koru-release`'s `FONTS` — and
    /// nothing used to compare them. It could not be one test, because
    /// `koru-release` must not link this crate: a program that writes a ZIP has
    /// no business pulling vello and parley into its build graph. So this end
    /// asserts the registry against `assets/fonts/`, `koru-release`'s
    /// `fonts_are_the_whole_set` asserts its own list against `assets/fonts/`
    /// and against a count, and the two meet at the directory.
    ///
    /// This is the end that catches the shipping bug, which is not a missing
    /// file: `read_asset` treats a miss as non-fatal *by design*, so a face that
    /// was never fetched falls silently through to a system font and the picker
    /// goes on offering it. Nothing fails; the letters are simply not the ones
    /// that were chosen.
    ///
    /// Skipped on a tree that has not run `fonts`, like the icon tests above.
    #[test]
    fn every_registered_face_is_a_file_that_exists() {
        let fonts = workspace_root()
            .expect("workspace root")
            .join("assets")
            .join(FONTS_DIR);
        if !fonts.join(theme::PHOSPHOR_FILE).is_file() {
            eprintln!("skipping: run ./koru.sh fonts to exercise this");
            return;
        }

        let mut files: Vec<&'static str> = Vec::new();
        for family in theme::BUNDLED_FAMILIES {
            match *family {
                theme::BundledFamily::Variable { roman, italic, .. } => {
                    files.push(roman);
                    files.push(italic);
                }
                // Bound under another name: `files` is the accumulator here.
                theme::BundledFamily::Static { files: set, .. } => files.extend_from_slice(set),
                theme::BundledFamily::RomanOnly { roman, .. } => files.push(roman),
            }
        }
        files.push(theme::NOTO_KR_FILE);
        files.push(theme::PHOSPHOR_FILE);
        files.push(theme::PHOSPHOR_FILL_FILE);

        for file in &files {
            assert!(
                fonts.join(file).is_file(),
                "{file} is registered but missing from {}",
                fonts.display()
            );
        }
        // The count `koru-release`'s half is pinned against. Changing it here
        // without changing it there is what this pair exists to make loud.
        assert_eq!(files.len(), 30, "the packaged set is thirty faces");
    }

    #[test]
    fn unhinted_bundled_faces_use_the_autohinter_while_instructed_faces_keep_the_interpreter() {
        use skrifa::MetadataProvider;
        let faces = bundled();
        if faces.is_empty() {
            return;
        }
        let prefers_interpreter = |family: &str| {
            let (blob, _) = faces
                .iter()
                .find(|(_, name)| *name == family)
                .expect("bundled family");
            let font = skrifa::FontRef::from_index(blob.as_ref(), 0).expect("valid font");
            font.outline_glyphs().prefer_interpreter()
        };
        assert!(
            !prefers_interpreter("JetBrains Mono"),
            "JetBrains Mono has no glyph instructions and must use skrifa's auto-hinter"
        );
        assert!(
            !prefers_interpreter("Inter"),
            "Inter has no glyph instructions and must use skrifa's auto-hinter"
        );
        assert!(
            prefers_interpreter("IBM Plex Sans"),
            "IBM Plex Sans carries real TrueType bytecode and must keep the interpreter"
        );
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn math_alphanumeric_and_unicode_symbols_resolve_without_notdef_or_breaking_color_emoji() {
        use parley::PositionedLayoutItem;

        let mut engine = TextEngine::new();
        let assert_no_notdef = |engine: &mut TextEngine, text: &str, stack: &str| {
            let layout = engine.simple_layout_in(text, theme::role::row(), stack);
            let mut total_glyphs = 0usize;
            for line in layout.lines() {
                for item in line.items() {
                    if let PositionedLayoutItem::GlyphRun(gr) = item {
                        for glyph in gr.positioned_glyphs() {
                            total_glyphs += 1;
                            assert_ne!(
                                glyph.id, 0,
                                "missing glyph (.notdef) while shaping {text:?} in stack {stack:?}"
                            );
                        }
                    }
                }
            }
            assert!(total_glyphs > 0, "expected glyphs for {text:?}");
        };

        // Mathematical Alphanumeric Symbols (U+1D400..U+1D7FF) — all 7 X
        // variants from the reported screenshot, plus surrounding Latin text.
        let math_x =
            "Options: \u{1D54F} \u{1D417} \u{1D5EB} \u{1D653} \u{1D687} \u{1D51B} \u{1D4E7}";
        assert_no_notdef(&mut engine, math_x, theme::FontChoice::Inter.stack());
        assert_no_notdef(&mut engine, math_x, theme::FontChoice::System.stack());

        // Broader `Script::Common` symbol blocks across mixed scripts:
        // math ops/arrows, letterlike, technical, dingbats, enclosed, Braille,
        // musical, chess.
        let symbols = "\u{222B}\u{27F6}\u{2980}\u{2A00}\u{2102}\u{2318}\u{2714}\u{2460}\u{28FF}\u{1D11E}\u{2654}";
        assert_no_notdef(&mut engine, symbols, theme::FontChoice::Inter.stack());
        assert_no_notdef(
            &mut engine,
            "Привет \u{1D54F} \u{28FF}",
            theme::FontChoice::Inter.stack(),
        );
        assert_no_notdef(
            &mut engine,
            "한글 \u{1D54F}",
            theme::FontChoice::Inter.stack(),
        );

        // Color emoji must still resolve to a color emoji face (COLR/sbix/CBDT),
        // never intercepted by monochrome `Segoe UI Symbol` / `Apple Symbols`.
        for emoji in [
            "\u{1F680}",
            "\u{1F52C}",
            "\u{1F525}",
            "\u{1F44D}",
            "\u{2705}",
            "\u{1F7E2}",
        ] {
            let layout = engine.simple_layout_in(
                emoji,
                theme::role::row(),
                theme::FontChoice::Inter.stack(),
            );
            let mut saw_color_font = false;
            for line in layout.lines() {
                for item in line.items() {
                    if let PositionedLayoutItem::GlyphRun(gr) = item {
                        let font_data = gr.run().font();
                        let font =
                            skrifa::FontRef::from_index(font_data.data.as_ref(), font_data.index)
                                .expect("valid font");
                        use skrifa::raw::TableProvider;
                        let has_color =
                            font.colr().is_ok() || font.sbix().is_ok() || font.cbdt().is_ok();
                        for glyph in gr.positioned_glyphs() {
                            assert_ne!(glyph.id, 0, "emoji {emoji:?} must not render as .notdef");
                        }
                        if has_color {
                            saw_color_font = true;
                        }
                    }
                }
            }
            assert!(
                saw_color_font,
                "emoji {emoji:?} must resolve to a color emoji font, not a monochrome symbol face"
            );
        }
    }
}
