// SPDX-License-Identifier: MPL-2.0

//! **What the element layer has no form for**, each a leaf drawn in the place
//! the tree gives it and in the frame's own palette: a line with its matches
//! marked, an excerpt led by the page it was read from, a row's mark, and the
//! shared button.

use std::time::Instant;

use koru_draw::el::{ElState, FrameCx, Leaf};
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme::{self, FontWeight, IconSize, Ink, Profile, TextRole, roles};
use koru_draw::{icons, inspect, scene};
use koru_ui::highlighted_text::{Span, draw_highlighted_line};
use vello::Scene;
use vello::kurbo::Affine;
use vello::peniko::Color;

use crate::row_text::SEPARATOR;

const PROGRESS_GAP: f32 = 4.0;
const PROGRESS_H: f32 = 3.0;
/// The picture mark in an excerpt: the line's own size, and the air after it.
const PICTURE_MARK: f32 = 13.0;
const PICTURE_GAP: f32 = 4.0;
/// A list's color square, the tasks rail's own swatch.
const SWATCH: f32 = 9.0;

/// A line set in type.
type Run = parley::Layout<theme::Brush>;

/// Words, and which of them the query matched.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Words {
    pub text: String,
    pub spans: Vec<Span>,
}

impl Words {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            spans: Vec::new(),
        }
    }

    /// How wide they are on one line, the matches in their heavier face.
    pub fn width(&self, engine: &mut TextEngine, role: TextRole) -> f32 {
        let style = role.style();
        let bold = style.with_weight(FontWeight::Bold);
        let mut at = 0;
        let mut width = 0.0;
        for span in &self.spans {
            width += measure(engine, &self.text[at..span.start], style);
            width += measure(engine, &self.text[span.start..span.end], bold);
            at = span.end;
        }
        (width + measure(engine, &self.text[at..], style)).ceil()
    }
}

/// `full_width`, not `width`: a run ends where the next begins, and `width`
/// drops the space between them.
fn measure(engine: &mut TextEngine, text: &str, style: theme::TextStyle) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    engine.simple_layout(text, style).full_width()
}

pub(crate) struct LineLeaf {
    pub words: Words,
    pub width: f32,
    pub role: TextRole,
    pub ink: Ink,
}

impl Leaf for LineLeaf {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (self.width, self.role.style().metrics.line_height)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _state: ElState,
    ) {
        let palette = cx.palette();
        draw_highlighted_line(
            scene,
            root,
            engine,
            &self.words.text,
            self.words.spans.iter().copied(),
            at.x,
            at.y,
            at.w,
            self.role.style(),
            self.ink.of(palette),
            palette.text,
            palette.highlights[0].1,
        );
    }
}

/// What an excerpt says of itself before its words: the page they were read
/// from, or the picture. Never text glued to the excerpt, whose matches are
/// the Store's and index into it as it came.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Lead {
    None,
    Page(String),
    /// A picture, with its name only when a person gave it one.
    Picture(Option<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Excerpt {
    pub lead: Lead,
    pub words: Words,
}

impl Excerpt {
    /// The runs before the excerpt's own words, each with where it starts, and
    /// where the words begin: at most `width`.
    pub fn lead(&self, engine: &mut TextEngine, width: f32) -> (Vec<(f32, Run)>, f32) {
        let style = roles::META.style();
        let mut runs: Vec<(f32, Run)> = Vec::new();
        let mut x = 0.0;
        let name = match &self.lead {
            Lead::None => return (runs, 0.0),
            Lead::Page(label) => Some(engine.elided(label, style, width)),
            Lead::Picture(name) => {
                let mark = engine.icon_layout(icons::IMAGE, PICTURE_MARK);
                x = mark.width() + PICTURE_GAP;
                runs.push((0.0, mark));
                name.as_deref()
                    .map(|name| engine.elided(name, style, (width - x).max(1.0) * 0.5))
            }
        };
        if let Some(name) = name {
            for words in [&*name, SEPARATOR] {
                let run = engine.simple_layout(words, style);
                let start = x;
                x += run.full_width();
                runs.push((start, run));
            }
        }
        (runs, x.min(width))
    }
}

pub(crate) struct ExcerptLeaf(pub Excerpt);

impl Leaf for ExcerptLeaf {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        (
            width.unwrap_or(0.0),
            roles::META.style().metrics.line_height,
        )
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _state: ElState,
    ) {
        let palette = cx.palette();
        let (runs, lead) = self.0.lead(engine, at.w);
        if !runs.is_empty() {
            let name = match self.0.lead {
                Lead::Picture(_) => "Picture mark",
                _ => "Page prefix",
            };
            let _lead = inspect::scope(
                name,
                "part",
                root,
                scene::rect(at.x, at.y, lead, at.h),
                |record| record.property("text role", "meta", "theme::roles::META"),
            );
            for (x, run) in &runs {
                let ink = Some(palette.text_dim);
                scene::draw_layout_first_line(scene, root, run, at.x + x, at.y, ink);
            }
        }
        draw_highlighted_line(
            scene,
            root,
            engine,
            &self.0.words.text,
            self.0.words.spans.iter().copied(),
            at.x + lead,
            at.y,
            (at.w - lead).max(0.0),
            roles::META.style(),
            palette.text_dim,
            palette.text,
            palette.highlights[0].1,
        );
    }
}

/// What stands before a row's words.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Mark {
    Glyph(char),
    /// A title's own emoji, in its own colors.
    Emoji(String),
    /// A Bot's face, the initial its name gives it.
    Face(u8, String),
    /// A task list's color.
    Swatch(Option<Color>),
}

pub(crate) struct MarkLeaf {
    pub mark: Mark,
    pub ink: Ink,
}

impl MarkLeaf {
    const SIZE: f32 = IconSize::M.px(Profile::Desktop);
}

impl Leaf for MarkLeaf {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (Self::SIZE, Self::SIZE)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _state: ElState,
    ) {
        let palette = cx.palette();
        match &self.mark {
            Mark::Glyph(glyph) => {
                let glyph = engine.icon_layout(*glyph, at.w);
                let ink = Some(self.ink.of(palette));
                scene::draw_layout_first_line(scene, root, &glyph, at.x, at.y, ink);
            }
            Mark::Emoji(emoji) => {
                let glyph = engine.simple_layout(emoji, roles::META.style());
                scene::draw_layout(
                    scene,
                    root,
                    &glyph,
                    at.x + (at.w - glyph.width()) * 0.5,
                    at.y + (at.h - glyph.height()) * 0.5,
                    None,
                );
            }
            Mark::Face(face, name) => {
                koru_draw::face::Face::new(*face, name).draw(scene, root, engine, at);
            }
            Mark::Swatch(color) => {
                let _mark = inspect::scope(
                    "SearchListSwatch",
                    "part",
                    root,
                    scene::rect(at.x, at.y, at.w, at.h),
                    |record| record.property("side", "SWATCH", "koru-search-ui"),
                );
                scene::fill(
                    scene,
                    root,
                    color.unwrap_or(palette.text_dim),
                    &scene::rrect(
                        at.x + (at.w - SWATCH) * 0.5,
                        at.y + (at.h - SWATCH) * 0.5,
                        SWATCH,
                        SWATCH,
                        SWATCH * 0.25,
                    ),
                );
            }
        }
    }
}

/// A service that does not answer, said across the whole width under the
/// search bar.
pub(crate) struct WarningLeaf(pub String);

impl Leaf for WarningLeaf {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        (width.unwrap_or(0.0), super::WARNING_HEIGHT.value)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _state: ElState,
    ) {
        const PAD: f32 = 16.0;
        const GAP: f32 = 9.0;
        let palette = cx.palette();
        let ink = Some(palette.notice_fg);
        scene::fill(
            scene,
            root,
            palette.notice_bg,
            &scene::rect(at.x, at.y, at.w, at.h),
        );
        let icon = engine.icon_layout(icons::LINK_SIMPLE_BREAK, 15.0);
        let y = scene::centre_y_in(&icon, at);
        scene::draw_layout_first_line(scene, root, &icon, at.x + PAD, y, ink);
        let x = at.x + PAD + icon.width() + GAP;
        let style = roles::META.style();
        let words = engine.elided(&self.0, style, (at.x + at.w - PAD - x).max(1.0));
        let words = engine.simple_layout(&words, style);
        let y = scene::centre_y_in(&words, at);
        scene::draw_layout_first_line(scene, root, &words, x, y, ink);
    }
}

/// The offer's sentence, on as many lines as it needs, over a download's
/// progress when there is one.
pub(crate) struct OfferWords {
    pub sentence: String,
    pub fraction: Option<f32>,
}

impl Leaf for OfferWords {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        (width.unwrap_or(0.0), super::OFFER_HEIGHT.value)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _state: ElState,
    ) {
        let words = engine.simple_layout_wrapped(&self.sentence, roles::META.style(), at.w);
        let bar = if self.fraction.is_some() {
            PROGRESS_GAP + PROGRESS_H
        } else {
            0.0
        };
        let height = words.height().min(at.h - bar);
        let y = at.y + ((at.h - height - bar) * 0.5).max(0.0);
        scene.push_clip_layer(
            vello::peniko::Fill::NonZero,
            root,
            &scene::rect(at.x, at.y, at.w, at.h),
        );
        let ink = Some(cx.palette().text_dim);
        scene::draw_layout(scene, root, &words, at.x, y, ink);
        scene.pop_layer();
        if let Some(fraction) = self.fraction {
            let now = Instant::now();
            koru_ui::ProgressBar::new(koru_ui::ProgressMode::Determinate(fraction), now).draw(
                scene,
                root,
                Rect::new(at.x, y + height + PROGRESS_GAP, at.w, PROGRESS_H),
                now,
                1.0,
            );
        }
    }
}

/// The shared button, at the width its label needs.
pub(crate) struct ButtonLeaf {
    pub label: &'static str,
    pub style: koru_ui::ActionStyle,
    pub width: f32,
}

impl Leaf for ButtonLeaf {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (self.width, koru_ui::ActionButton::H)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _cx: &FrameCx,
        state: ElState,
    ) {
        koru_ui::ActionButton::new(self.label, self.style, None).draw_focused(
            scene,
            root,
            engine,
            at,
            state.hovered,
            state.focused,
        );
    }
}
