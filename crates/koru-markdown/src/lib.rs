// SPDX-License-Identifier: MPL-2.0

//! Read-only Markdown layout and drawing using Koru design tokens.
//!
//! This crate knows no nodes, workspaces, chats, or editing. Product surfaces
//! retain their own behavior and consume the shared presentation result.

use std::borrow::Cow;
use std::ops::Range;

use koru_draw::text::TextEngine;
use koru_draw::theme::{self, Brush};
use parley::Layout;
use parley::layout::{Alignment, AlignmentOptions};
use parley::style::{FontFamily, FontStyle, FontWeight, LineHeight, OverflowWrap, StyleProperty};

pub mod table;

/// Default underline alpha for chat links, relative to the link color:
/// visible at rest, full contrast on hover.
pub const CHAT_LINK_UNDERLINE_ALPHA: f32 = 0.45;

/// Scale applied to unordered-list bullet markers (`•`) in chat replies.
const CHAT_BULLET_SCALE: f32 = 1.3;

#[derive(Copy, Clone, PartialEq, Eq)]
enum StyleRole {
    Ui,
    /// The app's text size in the chat font (`theme::chat_font`), which is
    /// the app font until a person chooses another.
    Chat,
    Document,
}

#[derive(Copy, Clone)]
pub struct Styles {
    role: StyleRole,
    bare_links: bool,
}

impl Styles {
    pub const fn ui() -> Self {
        Self {
            role: StyleRole::Ui,
            bare_links: false,
        }
    }
    /// The AI chat's: the app's size, in the chat font.
    pub const fn chat() -> Self {
        Self {
            role: StyleRole::Chat,
            bare_links: false,
        }
    }
    pub const fn document() -> Self {
        Self {
            role: StyleRole::Document,
            bare_links: false,
        }
    }
    /// A web address written out bare — `https://…` with no `[…](…)` or
    /// `<…>` round it — is drawn and reported as a link too, in a paragraph
    /// and in a table's cell alike ([`bare_links`]). Off by default: a
    /// surface turns it on only when it also follows what it draws as a
    /// link, or the text would look clickable and not be.
    pub const fn with_bare_links(mut self) -> Self {
        self.bare_links = true;
        self
    }
    fn metrics(self) -> theme::TextMetrics {
        match self.role {
            // **A chat is set in the document's face at the app's size**
            // (Steven, 2026-12-01: "the chat and bot are using 16px and it
            // should be 14px like the app does").
            StyleRole::Ui | StyleRole::Chat => theme::role::ui().metrics,
            StyleRole::Document => theme::role::body().metrics,
        }
    }
    fn stack(self) -> &'static str {
        match self.role {
            StyleRole::Ui => theme::ui_stack(),
            StyleRole::Chat => theme::chat_stack(),
            StyleRole::Document => theme::body_font().stack(),
        }
    }
    fn weight(self) -> f32 {
        match self.role {
            StyleRole::Ui => theme::ui_font().weight_for(None),
            StyleRole::Chat => theme::chat_font().weight_for(None),
            StyleRole::Document => theme::body_font().weight(),
        }
    }
    pub(crate) fn link_underline_color(self) -> vello::peniko::Color {
        let base = theme::p().accent;
        match self.role {
            StyleRole::Chat => base.with_alpha(base.components[3] * CHAT_LINK_UNDERLINE_ALPHA),
            StyleRole::Ui | StyleRole::Document => base,
        }
    }
    fn bullet_scale(self) -> f32 {
        match self.role {
            StyleRole::Chat => CHAT_BULLET_SCALE,
            StyleRole::Ui | StyleRole::Document => 1.0,
        }
    }
}

#[derive(Clone)]
pub struct LinkSpan {
    pub range: Range<usize>,
    pub url: String,
}

impl LinkSpan {
    /// Keep the favicon padding clickable. Resting and hover underlines
    /// both follow the decorated text runs, starting at the label.
    fn underline_range(&self, text: &str) -> Range<usize> {
        let label = text[self.range.clone()].trim_start_matches('\u{a0}');
        self.range.end - label.len()..self.range.end
    }
}

/// **The link under a point**, in whichever block drew it — a paragraph's
/// text ([`link_at`]) or one of a table's cells ([`table::link_at`]). Every
/// block answers with this one shape, so a surface follows, lights and
/// describes a link in a cell exactly as it does one in a sentence.
pub struct LinkHit<'a> {
    pub url: &'a str,
    /// Where the link is in `layout`'s text.
    pub range: Range<usize>,
    /// What the link reads as on screen.
    pub title: &'a str,
    /// The layout the link is drawn in, and that layout's top-left in the
    /// space the point was given in.
    pub layout: &'a Layout<Brush>,
    pub origin: (f32, f32),
    /// The table cell, `(row, column)` with the header as row 0, when the
    /// link is in one.
    pub cell: Option<(usize, usize)>,
}

/// The byte of `layout`'s text under `(x, y)`, measured from its top-left,
/// when a character is there. parley's exact hit-test still snaps a point
/// above or below the layout to its first or last line, so a pointer
/// anywhere in a column of text would land on every other layout's edge
/// lines at that `x`; the layout's own height is checked first.
pub fn byte_at(layout: &Layout<Brush>, x: f32, y: f32) -> Option<usize> {
    if x < 0.0 || y < 0.0 || y >= layout.height() {
        return None;
    }
    parley::layout::Cluster::from_point_exact(layout, x, y)
        .map(|(cluster, _)| cluster.text_range().start)
}

/// The link in a block's laid-out `text` under `(x, y)`, measured from the
/// layout's top-left.
pub fn link_at<'a>(
    text: &'a str,
    layout: &'a Layout<Brush>,
    links: &'a [LinkSpan],
    x: f32,
    y: f32,
) -> Option<LinkHit<'a>> {
    let byte = byte_at(layout, x, y)?;
    let link = links.iter().find(|link| link.range.contains(&byte))?;
    Some(LinkHit {
        url: &link.url,
        range: link.range.clone(),
        title: text.get(link.range.clone()).unwrap_or(&link.url),
        layout,
        origin: (0.0, 0.0),
        cell: None,
    })
}

/// **Every web address written out bare in `text`** — `http://` or
/// `https://` and what follows it up to a space — that does not overlap
/// `taken` (the links the Markdown already made, and code). A sentence's
/// closing punctuation and a bracket the address did not open stay text,
/// so `(see https://koru.test/a).` links `https://koru.test/a`.
pub fn bare_links(text: &str, taken: &[Range<usize>]) -> Vec<LinkSpan> {
    let mut found = Vec::new();
    let mut word_start = None;
    for (index, ch) in text
        .char_indices()
        .chain(std::iter::once((text.len(), ' ')))
    {
        if !ch.is_whitespace() {
            word_start.get_or_insert(index);
            continue;
        }
        let Some(start) = word_start.take() else {
            continue;
        };
        if let Some(range) = bare_link_in(text, start..index)
            && !taken
                .iter()
                .any(|other| other.start < range.end && range.start < other.end)
        {
            found.push(LinkSpan {
                url: text[range.clone()].to_owned(),
                range,
            });
        }
    }
    found
}

/// The address in one whitespace-free `word` of `text`, if it holds one.
fn bare_link_in(text: &str, word: Range<usize>) -> Option<Range<usize>> {
    let slice = &text[word.clone()];
    let lower = slice.to_ascii_lowercase();
    let at = ["https://", "http://"]
        .iter()
        .filter_map(|scheme| lower.find(scheme))
        .min()?;
    // `xhttps://` is not an address; `(https://` and `<https://` are.
    if slice[..at]
        .chars()
        .next_back()
        .is_some_and(char::is_alphanumeric)
    {
        return None;
    }
    let start = word.start + at;
    let mut end = word.end;
    loop {
        let candidate = &text[start..end];
        let Some(last) = candidate.chars().next_back() else {
            return None;
        };
        let unopened = |open: char, close: char| {
            last == close && candidate.matches(close).count() > candidate.matches(open).count()
        };
        if matches!(
            last,
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '*' | '_' | '~' | '>' | '`'
        ) || unopened('(', ')')
            || unopened('[', ']')
        {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    let host = text[start..end].split_once("://")?.1;
    host.chars()
        .next()
        .is_some_and(char::is_alphanumeric)
        .then_some(start..end)
}

/// How far a quote's text sits in from its block's edge: the room for its
/// bar ([`draw_quote_bar`]) and the air after it. Every line of the quote is
/// set in by it, the wrapped ones too, so the bar runs beside the text and
/// never through it. The chat's size of the document's `QUOTE_INSET_X`.
pub const QUOTE_INSET_X: f32 = 20.0;
/// The bar's width.
pub const QUOTE_BAR_W: f32 = 3.0;
/// The bar's distance from the block's edge.
const QUOTE_BAR_X: f32 = 3.0;

/// **A quote's bar**, `h` tall, beside a quote block whose left edge is
/// `x` — the rounded rule a document's quote wears, in its colour. A surface
/// drawing several quote blocks in a row draws one bar over all of them,
/// through the gaps between them, so a quote of many paragraphs reads as
/// one passage (Steven, 2026-11-25: "show the quote … continuous").
pub fn draw_quote_bar(
    scene: &mut vello::Scene,
    root: vello::kurbo::Affine,
    x: f32,
    y: f32,
    h: f32,
) {
    koru_draw::scene::fill(
        scene,
        root,
        theme::p().panel_border,
        &koru_draw::scene::rrect(
            x + QUOTE_BAR_X,
            y,
            QUOTE_BAR_W,
            h.max(QUOTE_BAR_W),
            QUOTE_BAR_W * 0.5,
        ),
    );
}

pub enum Rendered {
    Text {
        text: String,
        layout: Layout<Brush>,
        links: Vec<LinkSpan>,
        /// A quote: its text is set in by [`QUOTE_INSET_X`] and in the dim
        /// ink, and the surface draws its bar ([`draw_quote_bar`]).
        quote: bool,
        /// A heading block (`#` .. `######`), so surfaces can give it extra
        /// breathing room below.
        heading: bool,
        /// A fenced or indented code block, laid out in the code face with
        /// syntax colors so surfaces can draw its container panel.
        code: bool,
    },
    Table(table::TableGrid),
    Image {
        url: String,
        alt: String,
    },
    Rule,
}

pub fn render_block(
    engine: &mut TextEngine,
    markdown: &str,
    max_w: f32,
    styles: &Styles,
) -> Rendered {
    let Some(block) = koru_import_markdown::parse(markdown).into_iter().next() else {
        return text_layout(engine, String::new(), max_w, styles, Vec::new(), None);
    };
    render_parsed(engine, block, max_w, styles)
}

/// The same drawing, for a caller that has already parsed.
///
/// A surface showing a whole Markdown document parses it once and lays out
/// only the blocks that are on screen; parsing each block again here would
/// make one document's layout cost a parse per block per resize. The split
/// is where it is so that this and [`render_block`] stay **one** renderer:
/// there is no second place deciding what a heading, a bullet or a quote
/// looks like.
pub fn render_parsed(
    engine: &mut TextEngine,
    block: koru_import_markdown::Block,
    max_w: f32,
    styles: &Styles,
) -> Rendered {
    use koru_import_markdown::{Block, CalloutLine, TextKind};

    let Block::Text(block) = block else {
        return match block {
            Block::Table(source) => {
                table::layout(engine, &source, max_w, table::Sizing::Fit, styles)
                    .map(Rendered::Table)
                    .unwrap_or_else(|_| {
                        text_layout(engine, source, max_w, styles, Vec::new(), None)
                    })
            }
            Block::Image(image) => Rendered::Image {
                url: image.destination,
                alt: image.alt,
            },
            Block::Rule => Rendered::Rule,
            // A box's edges draw as empty lines, which is what sets the box
            // off to the eye; the lines inside carry their place in it, and
            // the first its icon.
            Block::CalloutStart { .. } | Block::CalloutEnd => {
                text_layout(engine, String::new(), max_w, styles, Vec::new(), None)
            }
            Block::Text(_) => unreachable!(),
        };
    };

    let mut prefix = String::new();
    // The first line of a callout box leads with its icon; the lines after
    // it sit in under that.
    match &block.callout {
        Some(CalloutLine::First { icon }) => {
            prefix.push_str(koru_core::callout::icon_of(icon.as_deref()));
            prefix.push(' ');
        }
        Some(CalloutLine::Inside) => prefix.push_str("   "),
        None => {}
    }
    // **A list as a document draws it** (2026-12-01): the item's marker —
    // its number in a numbered list — where the item begins, set in by its
    // depth, the lines after the first hanging under its text
    // ([`ListLead`]); an item's later paragraphs sit under that text too.
    let mut list = block.list.map(|list| {
        let mut unordered_bullet = false;
        let marker = block.item.map(|number| match (block.task, list.style) {
            (Some(true), _) => "\u{2611}".to_owned(),
            (Some(false), _) => "\u{2610}".to_owned(),
            (None, koru_core::ListStyle::Numbered) => format!("{}.", number.max(1)),
            _ => {
                unordered_bullet = true;
                "\u{2022}".to_owned()
            }
        });
        ListLead {
            depth: list.depth,
            marker,
            unordered_bullet,
            bullet_range: None,
        }
    });
    if let Some(list) = list.as_mut()
        && let Some(marker) = list.marker.as_ref()
    {
        let start = prefix.len();
        prefix.push_str(marker);
        if list.unordered_bullet {
            list.bullet_range = Some(start..prefix.len());
        }
        prefix.push(' ');
    }
    // A quote has no `│` in its text any more: the bar is drawn, beside
    // every line, and the text is set in to make room for it.
    let prefix_len = prefix.len();
    let text = prefix + &block.text;
    let mut links = block
        .links
        .iter()
        .map(|link| LinkSpan {
            range: prefix_len + link.start..prefix_len + link.end,
            url: link.url.clone(),
        })
        .collect::<Vec<_>>();
    if styles.bare_links && !matches!(block.kind, TextKind::Code { .. }) {
        let taken = links
            .iter()
            .map(|link| link.range.clone())
            .chain(
                block
                    .runs
                    .iter()
                    .filter(|run| run.marks.code)
                    .map(|run| prefix_len + run.start..prefix_len + run.end),
            )
            .collect::<Vec<_>>();
        links.extend(bare_links(&text, &taken));
        links.sort_by_key(|link| link.range.start);
    }
    text_layout_listed(
        engine,
        text,
        max_w,
        styles,
        links,
        Some((block, prefix_len)),
        list,
    )
}

/// **Where a list item's lines start**: set in by its depth, its marker in
/// a column of its own, every line of its text — the first after the
/// marker, the rest hanging — at the same place.
struct ListLead {
    depth: u16,
    /// The marker the text starts with, a space after it, where an item
    /// begins.
    marker: Option<String>,
    /// True when `marker` is an unordered-list bullet (`•`).
    unordered_bullet: bool,
    /// Byte range of `•` inside `text` once the prefix has been assembled.
    bullet_range: Option<Range<usize>>,
}

/// A nested list's step in, and the marker's column, in ems of the text.
const LIST_STEP_EM: f32 = 1.5;

fn text_layout(
    engine: &mut TextEngine,
    text: String,
    max_w: f32,
    styles: &Styles,
    links: Vec<LinkSpan>,
    parsed: Option<(koru_import_markdown::TextBlock, usize)>,
) -> Rendered {
    text_layout_listed(engine, text, max_w, styles, links, parsed, None)
}

fn text_layout_listed(
    engine: &mut TextEngine,
    text: String,
    max_w: f32,
    styles: &Styles,
    links: Vec<LinkSpan>,
    parsed: Option<(koru_import_markdown::TextBlock, usize)>,
    list: Option<ListLead>,
) -> Rendered {
    use koru_import_markdown::TextKind;
    let (size, line_height, stack, weight) = if let Some((block, _)) = parsed.as_ref() {
        if matches!(block.kind, TextKind::Code { .. }) {
            let style = theme::role::ui();
            (
                style.metrics.size,
                style.metrics.line_height,
                theme::code_stack(),
                theme::code_font().weight_for(None),
            )
        } else if let Some(level) = block.heading.map(|heading| heading.level()) {
            // **A heading is set on the document's ramp** (Steven,
            // 2026-11-25: "header 2 should be a bit larger ... the card or
            // reply should use the same font sizes"): the step a document
            // gives its level, scaled to this surface's body the way a
            // document scales it to the person's text size. It was one
            // section-heading size for every level — the body's own size,
            // only heavier — and a reply's titles did not stand out.
            let step = theme::type_step_at(Some(level), styles.metrics().size / theme::FONT_SIZE);
            (
                step.size,
                step.size * step.line_height,
                theme::headings_stack(),
                theme::headings_font().weight_for(Some(level)),
            )
        } else {
            let metrics = styles.metrics();
            (
                metrics.size,
                metrics.line_height,
                styles.stack(),
                styles.weight(),
            )
        }
    } else {
        let metrics = styles.metrics();
        (
            metrics.size,
            metrics.line_height,
            styles.stack(),
            styles.weight(),
        )
    };
    let quote = parsed
        .as_ref()
        .is_some_and(|(block, _)| matches!(block.kind, TextKind::Quote));
    let heading = parsed
        .as_ref()
        .is_some_and(|(block, _)| block.heading.is_some());
    let code = parsed
        .as_ref()
        .is_some_and(|(block, _)| matches!(block.kind, TextKind::Code { .. }));
    // The list's lead: the first line in by the depth and what the marker
    // leaves of its column, the rest by the depth and the whole column.
    let bullet_size = size * styles.bullet_scale();
    let (list_first, list_rest) = match &list {
        Some(list) => {
            let column = (size * LIST_STEP_EM).round();
            let depth = f32::from(list.depth) * column;
            match &list.marker {
                Some(marker) => {
                    let marker_size = if list.unordered_bullet {
                        bullet_size
                    } else {
                        size
                    };
                    let marker_w = {
                        let mut builder =
                            engine
                                .layout_cx
                                .ranged_builder(&mut engine.font_cx, marker, 1.0, true);
                        builder.push_default(StyleProperty::FontFamily(FontFamily::Source(
                            Cow::Borrowed(stack),
                        )));
                        builder.push_default(StyleProperty::FontSize(marker_size));
                        koru_draw::text::push_axes(&mut builder, marker_size, weight);
                        let mut layout = builder.build(marker);
                        layout.break_all_lines(None);
                        layout.width()
                    };
                    // The marker ends a space short of the column's end.
                    let space = size * 0.3;
                    (depth + (column - marker_w - space).max(0.0), depth + column)
                }
                None => (depth + column, depth + column),
            }
        }
        None => (0.0, 0.0),
    };
    let quote_inset = if quote { QUOTE_INSET_X } else { 0.0 };
    let mut builder = engine
        .layout_cx
        .ranged_builder(&mut engine.font_cx, &text, 1.0, true);
    builder.push_default(StyleProperty::FontFamily(FontFamily::Source(
        Cow::Borrowed(stack),
    )));
    builder.push_default(StyleProperty::FontSize(size));
    builder.push_default(StyleProperty::LineHeight(LineHeight::Absolute(line_height)));
    builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::Anywhere));
    koru_draw::text::push_axes(&mut builder, size, weight);
    builder.push_default(StyleProperty::Brush(Brush(if quote {
        theme::p().text_dim
    } else {
        theme::p().text
    })));
    if quote || list.is_some() {
        // Every line set in by the inset: the first by a box of its width
        // ahead of the text, the ones after it by a hanging indent, so a
        // wrapped line lines up under the first rather than under the bar.
        builder.push_inline_box(parley::InlineBox {
            id: QUOTE_INDENT_BOX,
            kind: parley::InlineBoxKind::InFlow,
            index: 0,
            width: quote_inset + list_first,
            height: 0.0,
        });
    }
    if let Some(range) = list.as_ref().and_then(|list| list.bullet_range.clone())
        && (styles.bullet_scale() - 1.0).abs() > f32::EPSILON
    {
        builder.push(StyleProperty::FontSize(bullet_size), range);
    }
    if let Some((block, prefix_len)) = parsed {
        for run in block.runs {
            let range = prefix_len + run.start..prefix_len + run.end;
            if run.marks.bold {
                builder.push(StyleProperty::FontWeight(FontWeight::BOLD), range.clone());
            }
            if run.marks.italic {
                builder.push(StyleProperty::FontStyle(FontStyle::Italic), range.clone());
            }
            if run.marks.underline {
                builder.push(StyleProperty::Underline(true), range.clone());
            }
            if run.marks.strike {
                builder.push(StyleProperty::Strikethrough(true), range.clone());
            }
            if run.marks.code {
                builder.push(
                    StyleProperty::FontFamily(FontFamily::Source(Cow::Borrowed(
                        theme::code_stack(),
                    ))),
                    range,
                );
            }
        }
        for span in &block.footnote_refs {
            builder.push(
                StyleProperty::FontSize(size * 0.8),
                prefix_len + span.start..prefix_len + span.end,
            );
        }
        if let TextKind::Code { language } = &block.kind {
            for (range, color) in
                koru_blocks::highlight(&block.text, language.as_deref(), theme::is_dark())
            {
                builder.push(
                    StyleProperty::Brush(Brush(color)),
                    prefix_len + range.start..prefix_len + range.end,
                );
            }
        }
    }
    let underline = styles.link_underline_color();
    for link in &links {
        builder.push(StyleProperty::Underline(true), link.underline_range(&text));
        builder.push(
            StyleProperty::UnderlineBrush(Some(Brush(underline))),
            link.range.clone(),
        );
        builder.push(
            StyleProperty::Brush(Brush(theme::p().accent)),
            link.range.clone(),
        );
    }
    let mut layout = builder.build(&text);
    if quote || list.is_some() {
        layout.set_text_indent(
            quote_inset + list_rest,
            parley::IndentOptions {
                each_line: false,
                hanging: true,
            },
        );
    }
    layout.break_all_lines(Some(max_w));
    layout.align(Alignment::Start, AlignmentOptions::default());
    Rendered::Text {
        text,
        layout,
        links,
        quote,
        heading,
        code,
    }
}

/// The id of the box that sets a quote's first line in. Not an icon's
/// packed id (`koru_draw::icons::unpack_box_id`), so nothing is drawn in it.
const QUOTE_INDENT_BOX: u64 = 0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_and_link_offsets_follow_display_text() {
        let mut engine = TextEngine::new();
        let Rendered::Text { text, links, .. } = render_block(
            &mut engine,
            "> [Koru](https://koru.test)",
            300.0,
            &Styles::ui(),
        ) else {
            panic!("text")
        };
        assert_eq!(text, "Koru", "a quote's bar is drawn, not written");
        assert_eq!(&text[links[0].range.clone()], "Koru");
    }

    /// **A list as a document draws it** (2026-12-01): a numbered item
    /// shows its number; every line of its text starts at one place, the
    /// wrapped ones hanging under the first.
    #[test]
    fn a_list_item_is_numbered_and_its_lines_hang_under_its_text() {
        let mut engine = TextEngine::new();
        let start = |layout: &parley::Layout<Brush>, line: usize| {
            layout
                .lines()
                .nth(line)
                .and_then(|line| {
                    line.items().find_map(|item| match item {
                        parley::PositionedLayoutItem::GlyphRun(run) => Some(run.offset()),
                        _ => None,
                    })
                })
                .unwrap()
        };
        let Rendered::Text { text, layout, .. } = render_block(
            &mut engine,
            "7. one two three four five six seven eight nine ten eleven twelve",
            160.0,
            &Styles::chat(),
        ) else {
            panic!("text")
        };
        assert!(text.starts_with("7. one"), "{text}");
        assert!(layout.lines().count() > 2, "it wraps");
        // The second line starts where the text after the number does.
        let words = start(&layout, 1);
        let line_one: Vec<f32> = layout
            .lines()
            .next()
            .unwrap()
            .items()
            .filter_map(|item| match item {
                parley::PositionedLayoutItem::GlyphRun(run) => Some(run.offset()),
                _ => None,
            })
            .collect();
        assert!(line_one[0] < words, "the number stands out to the left");
        assert!(
            (start(&layout, 2) - words).abs() < 0.5,
            "every wrapped line hangs alike"
        );
    }

    /// A quote is set in by its inset on every line — the first, and a
    /// wrapped one under it — so its bar runs beside the text, not
    /// through it; it is marked a quote and set in the dim ink.
    #[test]
    fn a_quote_is_set_in_on_every_line_and_dim() {
        let mut engine = TextEngine::new();
        let Rendered::Text { layout, quote, .. } = render_block(
            &mut engine,
            "> one two three four five six seven eight nine ten eleven twelve",
            120.0,
            &Styles::chat(),
        ) else {
            panic!("text")
        };
        assert!(quote);
        let lines: Vec<_> = layout.lines().collect();
        assert!(lines.len() > 2, "it wraps");
        for line in &lines {
            let first_glyph = line.items().find_map(|item| match item {
                parley::PositionedLayoutItem::GlyphRun(run) => Some(run.offset()),
                _ => None,
            });
            assert!(
                first_glyph.unwrap() >= QUOTE_INSET_X - 0.5,
                "every line starts past the bar: {first_glyph:?}"
            );
            // What is drawn fits; a line's trailing space may hang past it.
            let metrics = line.metrics();
            assert!(metrics.advance - metrics.trailing_whitespace + metrics.offset <= 120.5);
        }
        let brush = lines[0]
            .items()
            .find_map(|item| match item {
                parley::PositionedLayoutItem::GlyphRun(run) => Some(run.style().brush.0),
                _ => None,
            })
            .unwrap();
        assert_eq!(brush, theme::p().text_dim);

        let Rendered::Text { quote, .. } =
            render_block(&mut engine, "plain", 120.0, &Styles::chat())
        else {
            panic!("text")
        };
        assert!(!quote);
    }

    /// A box's first line leads with its icon, the lines inside it sit in
    /// under that, and the box's edges are empty lines.
    #[test]
    fn a_callout_box_reads_as_its_icon_led_first_line_with_its_lines_inside() {
        use koru_import_markdown::{Block, parse};
        let mut engine = TextEngine::new();
        let blocks = parse("> 💡 Keep [this](https://koru.test)\n>\n> inside\n>\n> - item");
        let texts: Vec<_> = blocks
            .into_iter()
            .map(
                |block| match render_parsed(&mut engine, block, 300.0, &Styles::ui()) {
                    Rendered::Text { text, links, .. } => {
                        let linked = links
                            .first()
                            .map(|link| text[link.range.clone()].to_owned());
                        (text, linked)
                    }
                    _ => panic!("text"),
                },
            )
            .collect();
        assert_eq!(
            texts,
            vec![
                (String::new(), None),
                ("💡 Keep this".to_owned(), Some("this".to_owned())),
                ("   inside".to_owned(), None),
                ("   \u{2022} item".to_owned(), None),
                (String::new(), None),
            ]
        );
        assert!(matches!(
            render_parsed(&mut engine, Block::CalloutEnd, 300.0, &Styles::ui()),
            Rendered::Text { text, .. } if text.is_empty()
        ));
    }

    fn links_of(markdown: &str, styles: &Styles) -> Vec<(String, String)> {
        let mut engine = TextEngine::new();
        let Rendered::Text { text, links, .. } = render_block(&mut engine, markdown, 400.0, styles)
        else {
            panic!("text")
        };
        links
            .into_iter()
            .map(|link| (text[link.range].to_owned(), link.url))
            .collect()
    }

    /// A link is a link in every kind of text block, and inside bold or
    /// italic; an autolink is one too.
    #[test]
    fn every_text_block_reports_its_links() {
        let link = |text: &str| ("Koru".to_owned(), text.to_owned());
        for markdown in [
            "See [Koru](https://koru.test) here",
            "- an item with [Koru](https://koru.test)",
            "1. a step with [Koru](https://koru.test)",
            "> quoted [Koru](https://koru.test)",
            "## A heading with [Koru](https://koru.test)",
            "**bold [Koru](https://koru.test)**",
            "*[Koru](https://koru.test)*",
        ] {
            assert_eq!(
                links_of(markdown, &Styles::ui()),
                vec![link("https://koru.test")],
                "{markdown}"
            );
        }
        assert_eq!(
            links_of("<https://koru.test/a>", &Styles::ui()),
            vec![(
                "https://koru.test/a".to_owned(),
                "https://koru.test/a".to_owned()
            )]
        );
    }

    /// A bare address is a link only where the surface asked, never in
    /// code, and never a second time inside a link already made.
    #[test]
    fn a_bare_address_is_a_link_when_asked_and_not_in_code() {
        let bare = Styles::ui().with_bare_links();
        let url = "https://koru.test/a?b=1";
        assert!(links_of(&format!("Go to {url}."), &Styles::ui()).is_empty());
        assert_eq!(
            links_of(&format!("Go to {url}."), &bare),
            vec![(url.to_owned(), url.to_owned())]
        );
        assert!(links_of(&format!("Run `curl {url}`"), &bare).is_empty());
        assert_eq!(
            links_of(&format!("[{url}]({url})"), &bare),
            vec![(url.to_owned(), url.to_owned())]
        );
        let mut engine = TextEngine::new();
        let Rendered::Text { links, .. } =
            render_block(&mut engine, &format!("```\n{url}\n```"), 400.0, &bare)
        else {
            panic!("text")
        };
        assert!(links.is_empty());
    }

    #[test]
    fn bare_addresses_leave_punctuation_and_unopened_brackets_as_text() {
        let found = |text: &str| {
            bare_links(text, &[])
                .into_iter()
                .map(|link| link.url)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            found("(see https://koru.test/a). And http://x.test, too!"),
            vec!["https://koru.test/a", "http://x.test"]
        );
        assert_eq!(
            found("https://en.wikipedia.test/wiki/Rust_(language)"),
            vec!["https://en.wikipedia.test/wiki/Rust_(language)"]
        );
        assert!(found("xhttps://koru.test https:// ftp://koru.test").is_empty());
        assert!(bare_links("at https://koru.test", &[3..10]).is_empty());
    }

    #[test]
    fn tables_images_rules_and_invalid_tables_keep_their_meaning() {
        let mut engine = TextEngine::new();
        assert!(matches!(
            render_block(&mut engine, "| A |\n| --- |", 200.0, &Styles::ui()),
            Rendered::Table(_)
        ));
        assert!(matches!(
            render_block(&mut engine, "| A | B |\n| --- |", 200.0, &Styles::ui()),
            Rendered::Text { .. }
        ));
        assert!(matches!(
            render_block(
                &mut engine,
                "![alt](https://example.test/a.png)",
                200.0,
                &Styles::ui()
            ),
            Rendered::Image { .. }
        ));
        assert!(matches!(
            render_block(&mut engine, "---", 200.0, &Styles::ui()),
            Rendered::Rule
        ));
    }

    #[test]
    fn favicon_padding_is_part_of_the_link_but_has_no_underline() {
        let mut engine = TextEngine::new();
        let label = "\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}Koru";
        let Rendered::Text {
            layout,
            links,
            text,
            ..
        } = render_block(
            &mut engine,
            &format!("[{label}](https://koru.do)"),
            400.0,
            &Styles::chat(),
        )
        else {
            panic!("text")
        };
        assert_eq!(&text[links[0].range.clone()], label);
        let runs: Vec<_> = layout
            .lines()
            .flat_map(|line| line.items())
            .filter_map(|item| match item {
                parley::PositionedLayoutItem::GlyphRun(run) => {
                    Some((run.style().underline.is_some(), run.advance()))
                }
                _ => None,
            })
            .collect();
        assert!(!runs[0].0);
        assert!(runs.last().unwrap().0);
        let padding: f32 = runs.iter().take_while(|r| !r.0).map(|r| r.1).sum();
        assert!((16.0..23.0).contains(&padding), "icon slot {padding}");
    }

    #[test]
    fn chat_link_underlines_use_muted_contrast_while_ui_keeps_full() {
        let mut engine = TextEngine::new();
        let mut underline_alpha = |styles: &Styles| -> f32 {
            let Rendered::Text { layout, .. } = render_block(
                &mut engine,
                "See [Koru](https://www.koru.do).",
                400.0,
                styles,
            ) else {
                panic!("text")
            };
            layout
                .lines()
                .flat_map(|line| line.items())
                .find_map(|item| match item {
                    parley::PositionedLayoutItem::GlyphRun(run) => run
                        .style()
                        .underline
                        .as_ref()
                        .map(|u| u.brush.0.components[3]),
                    _ => None,
                })
                .expect("underlined link run")
        };
        let chat = underline_alpha(&Styles::chat());
        let ui = underline_alpha(&Styles::ui());
        assert!((ui - 1.0).abs() < 0.01, "ui underline alpha: {ui}");
        assert!(
            (chat - CHAT_LINK_UNDERLINE_ALPHA).abs() < 0.01,
            "chat underline alpha: {chat}"
        );
    }

    #[test]
    fn chat_unordered_bullets_are_30_percent_larger_without_changing_line_height() {
        let mut engine = TextEngine::new();
        let body = Styles::chat().metrics();
        let Rendered::Text { layout, .. } =
            render_block(&mut engine, "- First item", 300.0, &Styles::chat())
        else {
            panic!("text")
        };
        let line = layout.lines().next().expect("first line");
        assert!(
            (line.metrics().line_height - body.line_height).abs() < 0.01,
            "line height stayed fixed: {}",
            line.metrics().line_height
        );
        let sizes: Vec<(std::ops::Range<usize>, f32)> = line
            .items()
            .filter_map(|item| match item {
                parley::PositionedLayoutItem::GlyphRun(run) => {
                    Some((run.run().text_range(), run.run().font_size()))
                }
                _ => None,
            })
            .collect();
        let bullet_size = sizes
            .iter()
            .find(|(range, _)| range.start == 0)
            .map(|(_, size)| *size)
            .expect("bullet run");
        assert!(
            (bullet_size - body.size * CHAT_BULLET_SCALE).abs() < 0.05,
            "bullet size {bullet_size} != {}",
            body.size * CHAT_BULLET_SCALE
        );
        // Ordered list markers stay at body size.
        let Rendered::Text { layout, .. } =
            render_block(&mut engine, "1. One", 300.0, &Styles::chat())
        else {
            panic!("text")
        };
        let numbered_size = layout
            .lines()
            .next()
            .unwrap()
            .items()
            .find_map(|item| match item {
                parley::PositionedLayoutItem::GlyphRun(run) => Some(run.run().font_size()),
                _ => None,
            })
            .unwrap();
        assert!((numbered_size - body.size).abs() < 0.05);
    }

    #[test]
    fn headings_and_fenced_code_blocks_report_their_kind_and_highlight_typescript() {
        let mut engine = TextEngine::new();
        let Rendered::Text { heading, code, .. } =
            render_block(&mut engine, "## Heading 2", 300.0, &Styles::chat())
        else {
            panic!("text")
        };
        assert!(heading && !code);

        let ts = "```ts\nexport function greet(name: string): string {\n  return `Hello, ${name}!`;\n}\n```";
        let Rendered::Text {
            text,
            layout,
            heading,
            code,
            ..
        } = render_block(&mut engine, ts, 400.0, &Styles::chat())
        else {
            panic!("text")
        };
        assert!(!heading && code);
        assert!(text.contains("export function greet"));
        let mut colors: Vec<_> = layout
            .lines()
            .flat_map(|line| line.items())
            .filter_map(|item| match item {
                parley::PositionedLayoutItem::GlyphRun(run) => Some(run.style().brush.0.to_rgba8()),
                _ => None,
            })
            .collect();
        colors.dedup();
        assert!(
            colors.len() > 1,
            "TypeScript code block should carry syntax colors, got {colors:?}"
        );

        let ps = "```powershell\ngit fetch; git status\n```";
        let Rendered::Text {
            text,
            heading,
            code,
            ..
        } = render_block(&mut engine, ps, 400.0, &Styles::chat())
        else {
            panic!("text")
        };
        assert!(!heading && code);
        assert_eq!(text, "git fetch; git status");
    }

    #[test]
    fn footnotes_render_as_compact_reference_and_labeled_definition() {
        let mut engine = TextEngine::new();
        let body = Styles::chat().metrics();
        let Rendered::Text { text, layout, .. } = render_block(
            &mut engine,
            "Footnote-style reference[^1].",
            400.0,
            &Styles::chat(),
        ) else {
            panic!("text")
        };
        assert_eq!(text, "Footnote-style reference[1].");
        let ref_start = text.find("[1]").unwrap();
        let ref_size = layout
            .lines()
            .flat_map(|line| line.items())
            .find_map(|item| match item {
                parley::PositionedLayoutItem::GlyphRun(run)
                    if run.run().text_range().contains(&ref_start) =>
                {
                    Some(run.run().font_size())
                }
                _ => None,
            })
            .expect("footnote ref run");
        assert!(
            (ref_size - body.size * 0.8).abs() < 0.05,
            "footnote ref size {ref_size}"
        );

        let Rendered::Text { text, .. } = render_block(
            &mut engine,
            "[^1]: This is the footnote text.",
            400.0,
            &Styles::chat(),
        ) else {
            panic!("text")
        };
        assert_eq!(text, "[1] This is the footnote text.");
    }
}
