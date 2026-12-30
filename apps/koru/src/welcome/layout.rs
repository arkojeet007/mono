// SPDX-License-Identifier: MPL-2.0

//! Every rectangle on the page, measured before anything is drawn.
//!
//! **One geometry.** [`measure`] produces a [`Layout`]; the draw pass paints
//! from it and `WelcomeView::target_at` hit-tests against its `hits`. Neither
//! computes a position of its own, so a control cannot be pressable somewhere
//! other than where it is painted. Coordinates are content space: the scroll
//! offset is applied by the caller.

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme;
use koru_ui::card::CardRow;
use koru_ui::swatch::Swatch;
use koru_ui::text_paragraph::KoruTextParagraph;
use vello::peniko::Color;

use super::rows::{RowId, Section};
use super::{Target, WelcomeView};

/// Widest the column ever draws.
pub(super) const COLUMN_W: f32 = 640.0;
pub(super) const TOP: f32 = 64.0;
/// Between the Customize card and each section.
pub(super) const SECTION_GAP: f32 = 32.0;
/// A section's label line and the air under it.
pub(super) const LABEL_H: f32 = 16.0;
const LABEL_GAP: f32 = 10.0;
/// The tick circle.
pub(super) const TICK: f32 = 19.0;
const TICK_GAP: f32 = 12.0;
const SENTENCE_GAP: f32 = 2.0;
const CHIPS_GAP: f32 = 10.0;
const HINTS_GAP: f32 = 8.0;
const CODE_GAP: f32 = 8.0;
pub(super) const HINT_LINE_H: f32 = 24.0;
pub(super) const HINT_CHORD_W: f32 = 112.0;
/// The key / command chip at a row's right end.
pub(super) const KEY_H: f32 = koru_ui::KeyChip::H;
const CARET_W: f32 = 16.0;
/// The pairing square, at most: a pointer to *Link another device*, never
/// the code itself, so it is drawn the row's height or a little less and the
/// card stays one row tall.
pub(super) const QR: f32 = 44.0;
/// The least air above and below the pairing square, inside its row.
const QR_INSET: f32 = 8.0;
const BOTTOM_PAD: f32 = 64.0;

pub(super) fn title_style() -> theme::TextStyle {
    theme::role::ui()
}

pub(super) fn sentence_style() -> theme::TextStyle {
    theme::role::meta()
}

pub(super) struct Layout {
    pub column: Rect,
    pub customize: CustomizeLayout,
    pub sections: Vec<SectionLayout>,
    /// Every pressable rectangle in visual order — which is also the Tab
    /// order. A target may appear more than once (a link that wrapped).
    pub hits: Vec<(Target, Rect)>,
    /// The bottom of the page, padding included: the scroll range.
    pub bottom: f32,
}

pub(super) struct CustomizeLayout {
    pub card: Rect,
    /// The card's heading row: title, hint and *All settings…*.
    pub row: Rect,
    pub text_w: f32,
    pub button: Rect,
    /// Theme, accent, font and size, one line each, under the heading.
    pub quick: Vec<QuickLine>,
}

/// One line of quick choices: its label at the left, its options after it.
pub(super) struct QuickLine {
    pub label: &'static str,
    /// The label's left and the line's top; the options share its height.
    pub label_at: (f32, f32),
    pub options: Vec<QuickOption>,
}

pub(super) struct QuickOption {
    pub target: Target,
    pub rect: Rect,
    pub chosen: bool,
    pub look: QuickLook,
}

pub(super) enum QuickLook {
    Chip(String),
    Swatch(Color),
    CustomSwatch(Option<Color>),
    LogoColorful,
}

/// The quick lines' label column, and the air between lines.
const QUICK_LABEL_W: f32 = 72.0;
const QUICK_LINE_GAP: f32 = 8.0;

pub(super) struct SectionLayout {
    pub section: Section,
    pub label_y: f32,
    pub progress: Option<(String, Rect)>,
    pub card: Rect,
    pub dividers: Vec<f32>,
    pub rows: Vec<RowLayout>,
    /// The pairing square: what is drawn and what is pressed.
    pub qr: Option<Rect>,
}

/// The MCP row's agent chips: one line, scrolled sideways inside `window`
/// when it is wider than the row.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) struct AgentStrip {
    /// What is shown of the line; a chip is clipped to it.
    pub window: Rect,
    /// How far the line is scrolled, clamped to `0..=overflow`.
    pub scroll: f32,
    /// How much wider the line is than `window`.
    pub overflow: f32,
}

impl AgentStrip {
    /// What of `chip` shows through the window — and is pressed. Empty for a
    /// chip scrolled out of it.
    pub fn visible(&self, chip: Rect) -> Rect {
        let left = chip.x.max(self.window.x);
        let right = (chip.x + chip.w).min(self.window.x + self.window.w);
        Rect::new(left, chip.y, (right - left).max(0.0), chip.h)
    }
}

pub(super) struct RowLayout {
    pub id: RowId,
    pub rect: Rect,
    pub tick: Option<Rect>,
    pub title: &'static str,
    pub title_rect: Rect,
    pub sentence: Vec<Run>,
    pub trailing: Trailing,
    /// A line of chips under the sentence: import formats, or assistants.
    pub chips: Vec<(Target, String, Rect)>,
    pub hints: Vec<HintLine>,
    /// A command to copy, in a code chip under the sentence: what is drawn,
    /// shortened in the middle when it does not fit.
    pub code: Option<(String, Rect)>,
    /// The MCP row's agents, one chip each where it is drawn (scrolled), and
    /// whether it is the one chosen.
    pub agents: Vec<(super::mcp::Agent, Rect, bool)>,
    /// The line [`agents`](Self::agents) sit on.
    pub agents_strip: Option<AgentStrip>,
}

/// A stretch of one sentence line in one style.
pub(super) struct Run {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    /// `Some` for a link.
    pub link: Option<Target>,
}

impl Run {
    pub fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.w, sentence_style().metrics.line_height)
    }
}

pub(super) enum Trailing {
    None,
    /// A shortcut, from the registry.
    Key(String, Rect),
    Button(&'static str, Target, Rect),
    /// `›` closed, `⌄` open.
    Caret(bool, Rect),
    /// A command to type, drawn as a code chip.
    Code(&'static str, Rect),
}

pub(super) struct HintLine {
    pub chord: String,
    pub what: &'static str,
    pub y: f32,
}

/// What one row says, before it is measured.
struct RowCopy {
    title: &'static str,
    sentence: Vec<(String, Option<Target>)>,
}

fn copy(row: RowId, workspace: &str) -> RowCopy {
    use super::*;
    let plain = |s: &str| vec![(s.to_owned(), None)];
    let (title, sentence) = match row {
        RowId::FirstDocument => (
            FIRST_DOCUMENT_TITLE,
            vec![
                (FIRST_DOCUMENT_BEFORE.to_owned(), None),
                (FIRST_DOCUMENT_MIC.to_owned(), Some(Target::MicLink)),
                (FIRST_DOCUMENT_AFTER.to_owned(), None),
            ],
        ),
        RowId::Documents => (DOCUMENTS_TITLE, plain(DOCUMENTS_HINT)),
        RowId::Files => (
            FILES_TITLE,
            vec![
                (files_hint(workspace), None),
                (FILES_READ_BEFORE.to_owned(), None),
                (FILES_READ_LINK.to_owned(), Some(Target::ReaderLink)),
                (FILES_READ_AFTER.to_owned(), None),
            ],
        ),
        RowId::Learn => (LEARN_TITLE, plain(LEARN_HINT)),
        RowId::AppMenu => (
            koru_i18n::t(crate::format::lang(), koru_i18n::Key::WelcomeAppMenu),
            plain(koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::SettingsShowInAppMenuHint,
            )),
        ),
        RowId::TaskList => (TASK_LIST_TITLE, Vec::new()),
        RowId::Reminder => (REMINDER_TITLE, plain(REMINDER_HINT)),
        RowId::Feedback => (
            FEEDBACK_TITLE,
            vec![
                (FEEDBACK_BEFORE.to_owned(), None),
                (FEEDBACK_FORM.to_owned(), Some(Target::FeedbackForm)),
                (FEEDBACK_OR.to_owned(), None),
                (FEEDBACK_EMAIL.to_owned(), Some(Target::Email)),
                (FEEDBACK_AFTER.to_owned(), None),
            ],
        ),
        RowId::Phone => (PHONE_TITLE, plain(PHONE_HINT)),
        RowId::Computer => (COMPUTER_TITLE, plain(COMPUTER_HINT)),
        RowId::Watch => (WATCH_TITLE, plain(WATCH_HINT)),
        RowId::Ai => (AI_TITLE, plain(AI_HINT)),
        RowId::Mcp => (MCP_TITLE, plain(MCP_HINT)),
        RowId::TerminalAgent => (AGENT_TITLE, plain(AGENT_HINT)),
        RowId::OwnApps => (APPS_TITLE, plain(APPS_HINT)),
        RowId::Cloud => (CLOUD_TITLE, plain(CLOUD_HINT)),
        RowId::Runtimes => (
            RUNTIMES_TITLE,
            vec![
                (RUNTIMES_BEFORE.to_owned(), None),
                (RUNTIMES_LINK.to_owned(), Some(Target::RuntimesLink)),
            ],
        ),
        RowId::FirstBot => (FIRST_BOT_TITLE, plain(FIRST_BOT_HINT)),
        RowId::Assistants => (
            ASSISTANTS_TITLE,
            vec![
                (ASSISTANTS_BEFORE.to_owned(), None),
                (ASSISTANTS_PLUGIN.to_owned(), Some(Target::PluginLink)),
                (ASSISTANTS_AFTER.to_owned(), None),
            ],
        ),
    };
    RowCopy { title, sentence }
}

/// What a row's copyable field, and the *Copy* beside it, copies.
pub(super) fn code_target(row: RowId) -> Target {
    match row {
        RowId::Assistants => Target::CopyCloudUrl,
        _ => Target::CopyMcp,
    }
}

/// Whether the whole row is the row's action.
pub(super) fn row_is_target(row: RowId) -> bool {
    matches!(
        row,
        RowId::FirstDocument
            | RowId::Learn
            | RowId::AppMenu
            | RowId::Reminder
            | RowId::Phone
            | RowId::Computer
            | RowId::Ai
            | RowId::TerminalAgent
            | RowId::Cloud
            | RowId::FirstBot
    )
}

/// The width of a key or code chip for `text` — the shared [`koru_ui::KeyChip`].
pub(super) fn key_w(engine: &mut TextEngine, text: &str) -> f32 {
    koru_ui::KeyChip::width(engine, text)
}

/// The command field's inset either side of its text.
pub(super) const FIELD_PAD_X: f32 = 10.0;

/// How wide the command field is around `text`: set like the *Copy* button
/// beside it ([`theme::role::row`]), so the two read as one line.
#[cfg(test)]
pub(super) fn field_w(engine: &mut TextEngine, text: &str) -> f32 {
    engine.simple_layout(text, theme::role::row()).width() + FIELD_PAD_X * 2.0
}

/// `text` cut in the middle, with an ellipsis, to fit a command field no
/// wider than `max_w`. A path's end says the most — the bridge's name and its
/// flags — so the end keeps two thirds of what is kept.
pub(super) fn elide_middle(engine: &mut TextEngine, text: &str, max_w: f32) -> String {
    engine.elided_middle(
        text,
        theme::role::row(),
        (max_w - FIELD_PAD_X * 2.0).max(0.0),
    )
}

/// Lay a sentence of styled segments into lines no wider than `width`,
/// wrapping between words. A piece that follows another with no space
/// between (a comma after a link) never starts a line.
fn flow(
    engine: &mut TextEngine,
    segments: &[(String, Option<Target>)],
    x: f32,
    y: f32,
    width: f32,
) -> (Vec<Run>, f32) {
    let style = sentence_style();
    let line_h = style.metrics.line_height;
    let space =
        engine.simple_layout("a b", style).width() - engine.simple_layout("ab", style).width();
    let right = x + width;
    let mut runs: Vec<Run> = Vec::new();
    let mut cx = x;
    let mut line = 0usize;
    let mut glued = false;
    for (text, link) in segments {
        for piece in text.split_inclusive(' ') {
            let word = piece.trim_end_matches(' ');
            let trailing = piece.len() - word.len();
            let w = if word.is_empty() {
                0.0
            } else {
                engine.simple_layout(word, style).width()
            };
            if !glued && cx > x && cx + w > right {
                line += 1;
                cx = x;
            }
            let ry = y + line as f32 * line_h;
            let extends = runs
                .last()
                .is_some_and(|run| run.link == *link && (run.y - ry).abs() < 0.5);
            if extends {
                let run = runs.last_mut().expect("checked above");
                run.text.push_str(piece);
                run.w = cx + w - run.x;
            } else if !word.is_empty() || trailing > 0 {
                runs.push(Run {
                    text: piece.to_owned(),
                    x: cx,
                    y: ry,
                    w,
                    link: *link,
                });
            }
            cx += w + space * trailing as f32;
            glued = trailing == 0;
        }
    }
    // A run's text may end in spaces; its width never includes them.
    for run in &mut runs {
        let trimmed = run.text.trim_end().len();
        run.text.truncate(trimmed);
    }
    runs.retain(|run| !run.text.is_empty());
    let height = if runs.is_empty() {
        0.0
    } else {
        (line + 1) as f32 * line_h
    };
    (runs, height)
}

/// Measure the page as `view` stands now.
pub(super) fn measure(view: &mut WelcomeView) -> Layout {
    // Everything the measure reads from the view, taken before the engine is
    // borrowed for the rest of the function.
    let (vw, _) = view.viewport;
    let identity = view.identity.clone();
    let learn_open = view.learn_open;
    let mcp_command = view.mcp_command.clone();
    let mcp_agent = view.mcp_agent;
    let agents_scroll = view.agents_scroll;
    let progress: Vec<(Section, (usize, usize), Vec<RowId>)> = Section::ALL
        .into_iter()
        .map(|s| (s, view.progress_of(s), view.rows_of(s)))
        .filter(|(_, _, rows)| !rows.is_empty())
        .collect();
    let engine = &mut view.engine;

    let w = COLUMN_W.min((vw - theme::MARGIN_X * 2.0).max(0.0));
    let x = ((vw - w) * 0.5).max(0.0);
    let column = Rect::new(x, TOP, w, 0.0);
    let mut hits: Vec<(Target, Rect)> = Vec::new();

    // No header for now: the page opens on the Customize card.
    let mut y = TOP;

    // ---------------------------------------------------------- customize
    let button_w = koru_ui::button::button_width(engine, super::CUSTOMIZE_BUTTON);
    let customize_text_w = CardRow::text_w(w, button_w);
    let heading_h = CardRow::new(super::CUSTOMIZE_TITLE)
        .hint(super::CUSTOMIZE_HINT)
        .height(engine, customize_text_w, koru_ui::button::H);
    let row = Rect::new(x, y, w, heading_h);
    let button = CardRow::control_slot(row, button_w, koru_ui::button::H);
    hits.push((Target::Customize, button));
    let quick = measure_quick(
        engine,
        x + CardRow::PAD_X,
        y + heading_h,
        x + w - CardRow::PAD_X,
        &mut hits,
    );
    let quick_bottom = quick.last().map_or(y + heading_h, |line| {
        line.options
            .iter()
            .map(|o| o.rect.y + o.rect.h)
            .fold(line.label_at.1 + koru_ui::chip::Chip::H, f32::max)
    }) + CardRow::PAD_Y;
    let card = Rect::new(x, y, w, quick_bottom - y);
    let customize = CustomizeLayout {
        card,
        row,
        text_w: customize_text_w,
        button,
        quick,
    };
    y = quick_bottom + SECTION_GAP;

    // ----------------------------------------------------------- sections
    let mut sections = Vec::new();
    for (section, (n, m), section_rows) in progress {
        let label_y = y;
        let progress = section.counts().then(|| {
            let text = super::progress(n, m);
            let pw = engine.simple_layout(&text, sentence_style()).width();
            (text, Rect::new(x + w - pw, label_y, pw, LABEL_H))
        });
        y += LABEL_H + LABEL_GAP;

        let card_top = y;
        let mut rows = Vec::new();
        let mut dividers = Vec::new();
        let mut qr = None;
        // The pairing square sits beside the device rows only: the Cloud
        // row above them keeps the card's whole width for its button.
        let paired = |id: RowId| {
            section == Section::Devices
                && matches!(id, RowId::Phone | RowId::Computer | RowId::Watch)
        };
        let mut paired_top: Option<f32> = None;
        for (i, &id) in section_rows.iter().enumerate() {
            if i > 0 {
                dividers.push(y);
            }
            let rows_w = if paired(id) {
                paired_top.get_or_insert(y);
                (w - QR - CardRow::PAD_X * 2.0).max(120.0)
            } else {
                w
            };
            let laid = measure_row(
                engine,
                id,
                &identity.workspace,
                Rect::new(x, y, rows_w, 0.0),
                learn_open,
                (&mcp_command, mcp_agent, agents_scroll),
            );
            if row_is_target(id) {
                hits.push((Target::Row(id), laid.rect));
            }
            for run in &laid.sentence {
                if let Some(link) = run.link {
                    hits.push((link, run.rect()));
                }
            }
            for (target, _, rect) in &laid.chips {
                hits.push((*target, *rect));
            }
            if let Some(strip) = laid.agents_strip {
                for (agent, rect, _) in &laid.agents {
                    hits.push((Target::McpAgent(*agent), strip.visible(*rect)));
                }
            }
            if let Some((_, rect)) = &laid.code {
                hits.push((code_target(id), *rect));
            }
            if let Trailing::Button(_, target, rect) = &laid.trailing {
                hits.push((*target, *rect));
            }
            y += laid.rect.h;
            rows.push(laid);
        }
        if let Some(top) = paired_top {
            // Centred on the device rows, never taller than they are: the
            // card is as tall as its rows.
            let rows_h = y - top;
            let size = (rows_h - QR_INSET * 2.0).clamp(0.0, QR);
            let square = Rect::new(
                x + w - CardRow::PAD_X - size,
                top + (rows_h - size) * 0.5,
                size,
                size,
            );
            hits.push((Target::PairQr, square));
            qr = Some(square);
        }
        let card = Rect::new(x, card_top, w, y - card_top);
        sections.push(SectionLayout {
            section,
            label_y,
            progress,
            card,
            dividers,
            rows,
            qr,
        });
        y += SECTION_GAP;
    }

    // The last section ends the page: there is no footer under it.
    let bottom = y - SECTION_GAP + BOTTOM_PAD;

    Layout {
        column: Rect::new(column.x, column.y, column.w, bottom - TOP),
        customize,
        sections,
        hits,
        bottom,
    }
}

/// One row: its rect grows to whatever its text, chips and hints need.
fn measure_row(
    engine: &mut TextEngine,
    id: RowId,
    workspace: &str,
    at: Rect,
    learn_open: bool,
    (mcp_command, mcp_agent, agents_scroll): (&str, super::mcp::Agent, f32),
) -> RowLayout {
    let RowCopy { title, sentence } = copy(id, workspace);
    // The MCP row's *Copy* sits beside its command, under the text, so the
    // row has nothing at its right end.
    let trailing_w = match id {
        RowId::FirstDocument => {
            super::hints::new_document_chord().map(|chord| key_w(engine, &chord))
        }
        RowId::Files => Some(koru_ui::button::button_width(engine, super::FILES_BUTTON)),
        RowId::Learn => Some(CARET_W),
        RowId::TerminalAgent => Some(key_w(engine, super::AGENT_COMMAND)),
        RowId::Cloud => Some(koru_ui::button::button_width(engine, super::CLOUD_BUTTON)),
        RowId::FirstBot => Some(koru_ui::button::button_width(
            engine,
            super::FIRST_BOT_BUTTON,
        )),
        _ => None,
    };
    let text_x = at.x + CardRow::PAD_X + TICK + TICK_GAP;
    let text_w = (at.w
        - CardRow::PAD_X * 2.0
        - TICK
        - TICK_GAP
        - trailing_w.map_or(0.0, |tw| tw + CardRow::GAP))
    .max(40.0);
    let top = at.y + CardRow::PAD_Y;
    let title_h =
        KoruTextParagraph::new(title, title_style(), "", theme::p().text).measure(engine, text_w);
    let title_rect = Rect::new(text_x, top, text_w, title_h);
    let mut bottom = top + title_h;
    let (mut runs, sentence_h) = flow(engine, &sentence, text_x, bottom + SENTENCE_GAP, text_w);
    if sentence_h > 0.0 {
        bottom += SENTENCE_GAP + sentence_h;
    }
    let mut chips = Vec::new();
    if id == RowId::Documents {
        let formats: Vec<(&'static str, String)> =
            koru_workspace_host::formats::import_menu_formats()
                .into_iter()
                .map(|descriptor| {
                    let label = koru_workspace_host::formats::import_menu_name(
                        descriptor.id,
                        crate::format::lang(),
                    )
                    .unwrap_or(descriptor.name);
                    (descriptor.id, label.to_owned())
                })
                .collect();
        let rects = koru_ui::chip::wrap(
            engine,
            text_x,
            bottom + CHIPS_GAP,
            text_x + text_w,
            formats.iter().map(|(_, label)| label.as_str()),
        );
        bottom = koru_ui::chip::bottom(&rects, bottom);
        chips = formats
            .into_iter()
            .zip(rects)
            .map(|((format, label), rect)| (Target::Import(format), label, rect))
            .collect();
    }
    let mut copy_button = None;
    let mut code = None;
    if id == RowId::Assistants {
        // The assistants with a connectors page of their own, then the
        // server's address for every other client: one line of two controls,
        // as the MCP row's command is.
        let rects = koru_ui::chip::wrap(
            engine,
            text_x,
            bottom + CHIPS_GAP,
            text_x + text_w,
            super::Assistant::ALL.iter().map(|a| a.label()),
        );
        bottom = koru_ui::chip::bottom(&rects, bottom);
        chips = super::Assistant::ALL
            .into_iter()
            .zip(rects)
            .map(|(a, rect)| (Target::Assistant(a), a.label().to_owned(), rect))
            .collect();
        let copy_w = koru_ui::button::button_width(engine, super::MCP_COPY);
        let line_h = koru_ui::button::H;
        let y = bottom + CODE_GAP;
        let field_w = (text_w - copy_w - CODE_GAP).max(40.0);
        let shown = elide_middle(engine, super::CLOUD_MCP_SERVER, field_w);
        code = Some((shown, Rect::new(text_x, y, field_w, line_h)));
        copy_button = Some(Rect::new(text_x + field_w + CODE_GAP, y, copy_w, line_h));
        bottom = y + line_h;
    }
    let mut agents = Vec::new();
    let mut agents_strip = None;
    if id == RowId::Mcp {
        // **Every agent on one line**, never wrapped: a line wider than the
        // row scrolls sideways inside it (the wheel, and Tab to a chip).
        let y = bottom + CHIPS_GAP;
        let line = koru_ui::chip::wrap(
            engine,
            text_x,
            y,
            f32::INFINITY,
            super::mcp::Agent::ALL.iter().map(|agent| agent.label()),
        );
        let line_w = line.last().map_or(0.0, |last| last.x + last.w - text_x);
        let overflow = (line_w - text_w).max(0.0);
        let scroll = agents_scroll.clamp(0.0, overflow);
        agents_strip = Some(AgentStrip {
            window: Rect::new(text_x, y, text_w, koru_ui::chip::Chip::H),
            scroll,
            overflow,
        });
        bottom = koru_ui::chip::bottom(&line, bottom);
        agents = super::mcp::Agent::ALL
            .into_iter()
            .zip(line)
            .map(|(agent, rect)| {
                let shifted = Rect::new(rect.x - scroll, rect.y, rect.w, rect.h);
                (agent, shifted, agent == mcp_agent)
            })
            .collect();

        // The command, as wide as the text less *Copy* at its right, and as
        // tall as *Copy*, in its text size: one line of two controls.
        let copy_w = koru_ui::button::button_width(engine, super::MCP_COPY);
        let line_h = koru_ui::button::H;
        let y = bottom + CODE_GAP;
        let field_w = (text_w - copy_w - CODE_GAP).max(40.0);
        let shown = elide_middle(engine, mcp_command, field_w);
        code = Some((shown, Rect::new(text_x, y, field_w, line_h)));
        copy_button = Some(Rect::new(text_x + field_w + CODE_GAP, y, copy_w, line_h));
        bottom = y + line_h;
    }
    let extra = match id {
        RowId::TerminalAgent => vec![(
            "Customize your terminal".to_owned(),
            Some(Target::TerminalSettings),
        )],
        RowId::Mcp => vec![
            (
                format!(
                    "Subscribe to Koru Cloud for Cloud MCP and 100 GB of cloud storage. Endpoint: {}. ",
                    super::CLOUD_MCP_URL
                ),
                None,
            ),
            ("Subscribe".to_owned(), Some(Target::SubscribeCloud)),
        ],
        _ => Vec::new(),
    };
    if !extra.is_empty() {
        let (extra_runs, height) = flow(engine, &extra, text_x, bottom + HINTS_GAP, text_w);
        runs.extend(extra_runs);
        bottom += HINTS_GAP + height;
    }
    let mut hints = Vec::new();
    if id == RowId::Learn && learn_open {
        let lines = super::hints::hint_lines();
        if !lines.is_empty() {
            bottom += HINTS_GAP;
            for (chord, what) in lines {
                hints.push(HintLine {
                    chord,
                    what,
                    y: bottom,
                });
                bottom += HINT_LINE_H;
            }
        }
    }
    let content_h = (bottom - top).max(TICK);
    let trailing_h = match id {
        RowId::Files | RowId::Cloud | RowId::FirstBot => koru_ui::button::H,
        _ => KEY_H,
    };
    let h = (content_h.max(if trailing_w.is_some() {
        trailing_h
    } else {
        0.0
    }) + CardRow::PAD_Y * 2.0)
        .max(CardRow::MIN_H);
    let rect = Rect::new(at.x, at.y, at.w, h);
    let slot = |tw: f32, th: f32| CardRow::control_slot(rect, tw, th);
    let trailing = match (id, trailing_w) {
        (RowId::FirstDocument, Some(tw)) => super::hints::new_document_chord()
            .map_or(Trailing::None, |chord| {
                Trailing::Key(chord, slot(tw, KEY_H))
            }),
        (RowId::Files, Some(tw)) => Trailing::Button(
            super::FILES_BUTTON,
            Target::ChooseFiles,
            slot(tw, koru_ui::button::H),
        ),
        (RowId::Learn, Some(tw)) => Trailing::Caret(learn_open, slot(tw, KEY_H)),
        (RowId::Cloud, Some(tw)) => Trailing::Button(
            super::CLOUD_BUTTON,
            Target::CloudSignup,
            slot(tw, koru_ui::button::H),
        ),
        (RowId::FirstBot, Some(tw)) => Trailing::Button(
            super::FIRST_BOT_BUTTON,
            Target::NewBot,
            slot(tw, koru_ui::button::H),
        ),
        (RowId::TerminalAgent, Some(tw)) => Trailing::Code(super::AGENT_COMMAND, slot(tw, KEY_H)),
        // Not in the row's right-hand slot but beside the command it copies.
        (RowId::Mcp | RowId::Assistants, _) => copy_button.map_or(Trailing::None, |rect| {
            Trailing::Button(super::MCP_COPY, code_target(id), rect)
        }),
        _ => Trailing::None,
    };
    // The circle sits on the title's first line.
    let first_line = title_style().metrics.line_height;
    let tick = id.ticks().then(|| {
        Rect::new(
            at.x + CardRow::PAD_X,
            top + (first_line - TICK) * 0.5,
            TICK,
            TICK,
        )
    });
    RowLayout {
        id,
        rect,
        tick,
        title,
        title_rect,
        sentence: runs,
        trailing,
        chips,
        hints,
        code,
        agents,
        agents_strip,
    }
}

/// The Customize card's quick lines, from `top`: each a label, then its
/// options on one line — chips for words, swatches for the accent. What is
/// chosen is read from the live theme, so the page shows what is in force.
fn measure_quick(
    engine: &mut TextEngine,
    left: f32,
    top: f32,
    right: f32,
    hits: &mut Vec<(Target, Rect)>,
) -> Vec<QuickLine> {
    use super::quick;
    let chip_h = koru_ui::chip::Chip::H;
    let options_x = left + QUICK_LABEL_W;
    let mut lines = Vec::new();
    let mut y = top;
    let chips = |label: &'static str,
                 y: f32,
                 words: Vec<String>,
                 chosen: Option<usize>,
                 target: fn(u8) -> Target,
                 engine: &mut TextEngine| {
        let rects = koru_ui::chip::wrap(
            engine,
            options_x,
            y,
            right,
            words.iter().map(String::as_str),
        );
        let options = words
            .into_iter()
            .zip(rects)
            .enumerate()
            .map(|(i, (word, rect))| QuickOption {
                target: target(i as u8),
                rect,
                chosen: chosen == Some(i),
                look: QuickLook::Chip(word),
            })
            .collect::<Vec<_>>();
        QuickLine {
            label,
            label_at: (left, y),
            options,
        }
    };

    let themes = quick::THEMES.iter().map(|(_, w)| (*w).to_owned()).collect();
    lines.push(chips(
        super::QUICK_THEME,
        y,
        themes,
        Some(quick::theme_now()),
        Target::QuickTheme,
        engine,
    ));
    y += chip_h + QUICK_LINE_GAP;

    let accent_now = quick::accent_now();
    let custom_accent = quick::custom_accent();
    let dots = Swatch::row(
        options_x,
        y + (chip_h - Swatch::SIZE) * 0.5,
        quick::ACCENTS + 1,
    );
    let mut accent_options: Vec<QuickOption> = dots[..quick::ACCENTS]
        .iter()
        .copied()
        .enumerate()
        .map(|(i, rect)| QuickOption {
            target: Target::QuickAccent(i as u8),
            rect,
            chosen: accent_now == Some(i),
            look: QuickLook::Swatch(quick::accent_color(i)),
        })
        .collect();
    accent_options.push(QuickOption {
        target: Target::QuickAccentCustom,
        rect: dots[quick::ACCENTS],
        chosen: accent_now.is_none(),
        look: QuickLook::CustomSwatch(custom_accent),
    });
    lines.push(QuickLine {
        label: super::QUICK_ACCENT,
        label_at: (left, y),
        options: accent_options,
    });
    y += chip_h + QUICK_LINE_GAP;

    let logo_now = quick::logo_now();
    let logo_dots = Swatch::row(options_x, y + (chip_h - Swatch::SIZE) * 0.5, quick::LOGOS);
    let logo_options: Vec<QuickOption> = logo_dots
        .into_iter()
        .enumerate()
        .map(|(i, rect)| QuickOption {
            target: Target::QuickLogo(i as u8),
            rect,
            chosen: logo_now == Some(i),
            look: match quick::logo_color(i) {
                Some(color) => QuickLook::Swatch(color),
                None => QuickLook::LogoColorful,
            },
        })
        .collect();
    lines.push(QuickLine {
        label: super::QUICK_LOGO,
        label_at: (left, y),
        options: logo_options,
    });
    y += chip_h + QUICK_LINE_GAP;

    let fonts = quick::FONTS.iter().map(|f| f.label().to_owned()).collect();
    lines.push(chips(
        super::QUICK_FONT,
        y,
        fonts,
        quick::font_now(),
        Target::QuickFont,
        engine,
    ));
    y += chip_h + QUICK_LINE_GAP;

    let sizes = quick::SIZES.iter().map(|px| px.to_string()).collect();
    let size_line = chips(
        super::QUICK_SIZE,
        y,
        sizes,
        quick::size_now(),
        Target::QuickSize,
        engine,
    );
    y = size_line
        .options
        .iter()
        .map(|o| o.rect.y + o.rect.h)
        .fold(y + chip_h, f32::max)
        + QUICK_LINE_GAP;
    lines.push(size_line);

    let icons = quick::ICONS
        .iter()
        .map(|pack| pack.label().to_owned())
        .collect();
    lines.push(chips(
        super::QUICK_ICONS,
        y,
        icons,
        Some(quick::icons_now()),
        Target::QuickIcon,
        engine,
    ));

    for line in &lines {
        for option in &line.options {
            hits.push((option.target, option.rect));
        }
    }
    lines
}
