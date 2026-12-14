// SPDX-License-Identifier: MPL-2.0
//! **A run's details on the review page** (Steven, 2026-12-03, the canvas's
//! *Full Page Card · Run Details*): the header's line says what the run took
//! and its tokens, after the Bot and when; pressed, they turn the accent,
//! their chevron turns up, and the details open at the top of the page's
//! content, pushing the result down: the run's time, as numbers and a bar;
//! every token count its agent reported and the model that answered, with
//! the one asked for when that differed; and its tool calls, each with its
//! kind, time and whether it worked.
//!
//! Omit unreported counters. The summary links to the same Routine in Metrics.
use super::*;
use koru_ai_core::bots::routines::{RoutineRunReport, RunToolTime};
use koru_draw::el::{El, Key, Length, Role, col, divider, icon, leaf, row, spacer, text};
use koru_draw::theme::{IconSize, Ink, Line, Metric, Radius, Surface, roles};
use koru_i18n::number::{compact, decimal, seconds_tenths};
use koru_i18n::time::elapsed;
use koru_i18n::{Lang, fill};

/// The panel the open details are drawn in: its outline is stroked where
/// it was laid out.
pub(super) const PANEL: &str = "Routine run details";
/// The header's toggle: the run's facts and their chevron.
pub(super) const TOGGLE: &str = "Routine run details toggle";

/// How many tool calls show before *Show all*.
const FIRST_TOOLS: usize = 5;
/// The tool list's time column, its numbers' right edge aligned.
const DURATION_W: Metric = Metric::new("RUN_TOOL_DURATION", 48.0);
/// The time bar's thickness.
const BAR_H: f32 = 6.0;
/// The toggle's chevron, the canvas's 12.
const CHEVRON: f32 = 12.0;

/// A measured value: 16 on 22 at the chrome's weight — the canvas's 16/500.
fn value() -> theme::TextStyle {
    theme::TextStyle::new(
        theme::app_metrics(theme::text_metrics::UI_HEADING),
        theme::FontWeight::Medium,
    )
}
const VALUE: koru_draw::theme::tokens::TextRole =
    koru_draw::theme::tokens::TextRole::new("run_details_value", value);

/// What the open details are drawn from, and how the person left them.
pub(super) struct Spec {
    pub id: Uuid,
    pub lang: Lang,
    pub report: RoutineRunReport,
    pub metrics: bool,
    pub failed_only: bool,
    pub all: bool,
    /// The Bot's agent, for the model's mark: the provider and whether it
    /// is an agent.
    pub provider: Option<(koru_ai_core::AiProviderId, bool)>,
}

/// Whether the run measured anything worth its details.
pub(super) fn measured(report: &RoutineRunReport) -> bool {
    report.took_ms.is_some() || report.tokens.is_some() || !report.tools.is_empty()
}

/// **The run's tokens, in one number** (Steven, 2026-12-03): input and
/// output, and the cache's reads and writes when the agent counts them
/// beside its input, so two agents' totals mean the same. Reasoning is not
/// added: agents count it inside their output.
pub(super) fn total_tokens(report: &RoutineRunReport) -> Option<u64> {
    koru_ai_core::bots::canonical_token_accounting(report.tokens.as_ref()?).map(|n| n.total)
}

fn failed(report: &RoutineRunReport) -> usize {
    report.tools.iter().filter(|tool| !tool.succeeded).count()
}

fn calls(report: &RoutineRunReport) -> u64 {
    report.tools.len() as u64 + u64::from(report.tools_more)
}

/// The header's facts: *4m 12s · 47.1k tokens*. Empty when the run
/// measured neither; its tool calls and model are the details' to say.
pub(super) fn facts(lang: Lang, report: &RoutineRunReport) -> String {
    let mut parts = vec![];
    if let Some(ms) = report.took_ms {
        parts.push(elapsed(lang, ms));
    }
    if let Some(total) = total_tokens(report) {
        parts.push(fill(
            t(lang, Words::BotsRunTokensTotal),
            &[&compact(lang, total)],
        ));
    }
    parts.join(" \u{b7} ")
}

fn key(id: Uuid, part: Part) -> Key {
    Key::model(id.as_u128(), part.name())
}

/// **The header's toggle** (2026-12-03): the run's facts and a chevron that
/// turns up as the details open (`turn`, 0 shut to 1 open) — both in the
/// accent while they are open. With its width.
pub(super) fn toggle(
    engine: &mut TextEngine,
    id: Uuid,
    lang: Lang,
    report: &RoutineRunReport,
    open: bool,
    turn: f32,
    keys: &mut Vec<(Part, Key, bool)>,
) -> Option<(El, f32)> {
    if !measured(report) {
        return None;
    }
    let mut facts = facts(lang, report);
    if facts.is_empty() {
        facts = t(lang, Words::BotsRunDetails).to_owned();
    }
    let toggle = key(id, Part::RunDetails);
    keys.push((Part::RunDetails, toggle, true));
    let facts_w = engine.simple_layout(&facts, crate::role::meta()).width();
    let gap = 5.0;
    let pad = Space::S1.px(Profile::Desktop);
    let el = row(TOGGLE)
        .pad_x(Space::S1)
        .radius(Radius::S)
        .gap(Space::Px(gap))
        .items_center()
        .child(
            text(facts)
                .role(roles::META)
                .ink(if open { Ink::Accent } else { Ink::Secondary })
                .w(Length::Runtime(facts_w, "measured run facts")),
        )
        .child(
            leaf("Routine run details chevron", Chevron { turn, open })
                .decorative()
                .w(Length::Runtime(CHEVRON, "run details chevron"))
                .h(Length::Runtime(CHEVRON, "run details chevron")),
        )
        .states(&controls::LINK_STATES)
        .id(toggle)
        .hit()
        .focusable()
        .semantics(Role::Button)
        .name_text(t(lang, Words::BotsRunDetails));
    Some((el, facts_w + gap + CHEVRON + 2.0 * pad))
}

/// The toggle's chevron, turning as the model picker's does.
struct Chevron {
    turn: f32,
    open: bool,
}

impl koru_draw::el::Leaf for Chevron {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (CHEVRON, CHEVRON)
    }
    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &koru_draw::el::FrameCx,
        _: koru_draw::el::ElState,
    ) {
        let p = theme::p();
        crate::paint_turning_caret(
            canvas,
            root,
            engine,
            at,
            CHEVRON,
            self.turn,
            if self.open { p.accent } else { p.text_dim },
        );
    }
}

/// The open details, with their controls' keys in `keys`.
pub(super) fn tree(
    engine: &mut TextEngine,
    spec: &Spec,
    width: f32,
    keys: &mut Vec<(Part, Key, bool)>,
) -> Option<El> {
    if !measured(&spec.report) {
        return None;
    }
    let inner = (width - 2.0 * Space::S4.px(Profile::Desktop)).max(1.0);
    let sections = [
        time_section(spec, inner, keys),
        tokens_section(engine, spec, inner),
        tools_section(engine, spec, inner, keys),
    ];
    let mut panel = col(PANEL).bg(Surface::Raised).radius(Radius::XL);
    for (at, section) in sections.into_iter().flatten().enumerate() {
        if at > 0 {
            panel = panel.child(divider(Line::Divider));
        }
        panel = panel.child(section);
    }
    Some(panel)
}

/// A section's heading: small capitals in the hint's ink.
fn label(words: &str) -> El {
    text(words.to_uppercase())
        .role(roles::HINT)
        .ink(Ink::Hint)
        .emphasis(true)
}

/// A section: 16 in from the panel's sides, 12 from its rules.
fn section(name: &'static str) -> El {
    col(name).pad_x(Space::S4).pad_y(Space::S3).gap(Space::S3)
}

/// One measured figure: its name, its value and an optional note under it.
fn stat(name: &str, value: &str, note: Option<&str>) -> El {
    let mut el = col("Routine run stat")
        .fill()
        .gap(Space::S0_5)
        .child(text(name).role(roles::HINT).ink(Ink::Hint))
        .child(text(value).role(VALUE).ink(Ink::Primary));
    if let Some(note) = note {
        el = el.child(text(note).role(roles::HINT).ink(Ink::Hint));
    }
    el
}

fn stats(name: &'static str, cells: Vec<El>, columns: usize) -> El {
    let mut el = row(name).gap(Space::S4).items_start();
    let count = cells.len();
    for cell in cells {
        el = el.child(cell);
    }
    // Empty cells keep the columns where the row above has them.
    for _ in count..columns {
        el = el.child(col("Routine run stat").fill());
    }
    el
}

fn summary(lang: Lang, report: &RoutineRunReport) -> Vec<(Words, String)> {
    let mut values = Vec::new();
    for (key, ms) in [
        (Words::BotsRunTookLabel, report.took_ms),
        (Words::BotsRunActive, report.active_ms),
        (
            Words::BotsRunModelTime,
            report.tokens.as_ref().and_then(|t| t.api_ms),
        ),
    ] {
        if let Some(ms) = ms {
            values.push((key, elapsed(lang, ms)));
        }
    }
    if let Some(tokens) = total_tokens(report) {
        values.push((Words::MetricsTokens, compact(lang, tokens)));
    }
    if calls(report) > 0 {
        values.push((Words::MetricsTools, decimal(lang, calls(report))));
    }
    // A guest may only have publication timestamps. Keep second precision
    // for short runs and make the time zone explicit.
    if values.len() <= 2
        && let (Some(start), Some(end)) = (report.started_at_ms, report.answered_at_ms)
        && end >= start
    {
        for (key, ms) in [
            (Words::RunStartedLabel, start),
            (Words::DelegateRunFinished, end),
        ] {
            let s = ms.div_euclid(1000).rem_euclid(86400);
            values.push((
                key,
                format!("{:02}:{:02}:{:02} UTC", s / 3600, s / 60 % 60, s % 60),
            ));
        }
    }
    values
}

fn columns(inner: f32, count: usize) -> usize {
    const MIN_COLUMN: Metric = Metric::new("RUN_STAT_WIDTH", 144.);
    let capacity = ((inner / MIN_COLUMN.value).floor() as usize).max(1);
    let count = count.max(1);
    count.div_ceil(count.div_ceil(capacity))
}

fn time_section(spec: &Spec, inner: f32, keys: &mut Vec<(Part, Key, bool)>) -> Option<El> {
    let lang = spec.lang;
    let report = &spec.report;
    let took = report.took_ms.unwrap_or_default();
    let active = report.active_ms;
    let model = report.tokens.as_ref().and_then(|t| t.api_ms);
    let mut heading = row("Run summary heading")
        .items_center()
        .child(label(t(lang, Words::BotsRunDetails)).truncate())
        .child(spacer());
    if spec.metrics {
        let id = key(spec.id, Part::RoutineMetrics);
        keys.push((Part::RoutineMetrics, id, true));
        let words = t(lang, Words::MetricsViewMoreDetails);
        heading = heading.child(
            row("Routine metrics link")
                .pad_x(Space::S1)
                .pad_y(Space::S1)
                .radius(Radius::S)
                .child(text(words).role(roles::META).ink(Ink::Accent))
                .states(&controls::LINK_STATES)
                .id(id)
                .hit()
                .focusable()
                .semantics(Role::Button)
                .name_text(words),
        );
    }
    let mut el = section("Routine run time").child(heading);
    let values = summary(lang, report);
    let columns = columns(inner, values.len());
    for group in values.chunks(columns) {
        let cells = group
            .iter()
            .map(|(key, value)| stat(t(lang, *key), value, None))
            .collect();
        el = el.child(stats("Routine run time stats", cells, columns));
    }
    // The bar: the model's share, the rest of the agent's work, and the
    // wait — only from what was measured, so it never invents a share.
    if let Some(active) = active.filter(|_| took > 0) {
        let model = model.unwrap_or(0).min(active);
        el = el.child(
            leaf(
                "Routine run time bar",
                TimeBar {
                    model: model as f32 / took as f32,
                    active: active.min(took) as f32 / took as f32,
                },
            )
            .decorative()
            .h(Length::Runtime(BAR_H, "run time bar")),
        );
    }
    Some(el)
}

fn tokens_section(engine: &mut TextEngine, spec: &Spec, inner: f32) -> Option<El> {
    let lang = spec.lang;
    let tokens = spec.report.tokens.as_ref()?;
    let cache_note = match tokens.cache_read_in_input {
        Some(true) => Some(t(lang, Words::BotsRunCacheIncluded)),
        Some(false) => Some(t(lang, Words::BotsRunCacheSeparate)),
        None => None,
    };
    let figures = [
        (Words::BotsRunInput, tokens.input, None),
        (Words::BotsRunOutput, tokens.output, None),
        (Words::BotsRunReasoning, tokens.reasoning, None),
        (Words::BotsRunModelCallsLabel, tokens.model_calls, None),
        (Words::BotsRunCacheRead, tokens.cache_read, cache_note),
        (Words::BotsRunCacheWrite, tokens.cache_write, None),
    ]
    .into_iter()
    .filter_map(|(key, count, note)| Some((key, count?, note)))
    .collect::<Vec<_>>();
    if figures.is_empty() && tokens.model.is_none() {
        return None;
    }
    let mut el = section("Routine run tokens").child(label(t(lang, Words::BotsRunSectionTokens)));
    let columns = columns(inner, figures.len().min(4));
    for group in figures.chunks(columns) {
        let cells = group
            .iter()
            .map(|&(key, count, note)| {
                let value = if key == Words::BotsRunModelCallsLabel {
                    decimal(lang, count)
                } else {
                    compact(lang, count)
                };
                stat(t(lang, key), &value, note)
            })
            .collect();
        el = el.child(stats("Routine run token stats", cells, columns));
    }
    if let Some(model) = tokens.model.as_deref() {
        el = el.child(model_row(engine, spec, model, inner));
    }
    Some(el)
}

/// The model that answered, in its provider's mark, and the one asked for
/// when that was another.
fn model_row(engine: &mut TextEngine, spec: &Spec, model: &str, inner: f32) -> El {
    let lang = spec.lang;
    let mut note = t(lang, Words::BotsRunAnswered).to_owned();
    if let Some(asked) = spec
        .report
        .requested_model
        .as_deref()
        .filter(|a| *a != model)
    {
        note = format!(
            "{note} \u{b7} {}",
            fill(t(lang, Words::BotsRunAskedFor), &[asked])
        );
    }
    let mark = IconSize::S.px(Profile::Desktop);
    let model_w = engine
        .simple_layout(
            model,
            crate::role::meta().with_weight(theme::FontWeight::SemiBold),
        )
        .width()
        .min((inner - mark - 4.0 * Space::S2.px(Profile::Desktop)).max(0.0));
    let mut el = row("Routine run model")
        .bg(Surface::Chip)
        .radius(Radius::M)
        .pad_x(Space::S2_5)
        .pad_y(Space::S2)
        .gap(Space::S2)
        .items_center();
    if let Some((provider, agent)) = &spec.provider {
        el = el.child(
            leaf(
                "Routine run model mark",
                Mark {
                    provider: provider.clone(),
                    agent: *agent,
                },
            )
            .decorative()
            .w(Length::Runtime(mark, "model mark"))
            .h(Length::Runtime(mark, "model mark")),
        );
    }
    el.child(
        text(model)
            .role(roles::META)
            .ink(Ink::Primary)
            .emphasis(true)
            .truncate()
            .w(Length::Runtime(model_w, "bounded model name")),
    )
    .child(text(note).role(roles::META).ink(Ink::Hint).truncate())
}

fn tools_section(
    engine: &mut TextEngine,
    spec: &Spec,
    inner: f32,
    keys: &mut Vec<(Part, Key, bool)>,
) -> Option<El> {
    let lang = spec.lang;
    let report = &spec.report;
    if report.tools.is_empty() {
        return None;
    }
    let calls = calls(report);
    let failed = failed(report);
    let mut count = if calls == 1 {
        t(lang, Words::BotsRunCallOne).to_owned()
    } else {
        fill(t(lang, Words::BotsRunCallMany), &[&decimal(lang, calls)])
    };
    if failed > 0 {
        count = format!(
            "{count} \u{b7} {}",
            fill(
                t(lang, Words::BotsRunFailedCount),
                &[&decimal(lang, failed as u64)]
            )
        );
    }
    let mut head = row("Routine run tools head")
        .gap(Space::S2)
        .items_center()
        .child(label(t(lang, Words::BotsRunSectionTools)))
        .child(text(count).role(roles::HINT).ink(Ink::Hint))
        .child(spacer());
    if failed > 0 {
        let filter = key(spec.id, Part::RunFailedOnly);
        keys.push((Part::RunFailedOnly, filter, true));
        let words = if spec.failed_only {
            t(lang, Words::BotsRunAllCalls)
        } else {
            t(lang, Words::BotsRunFailedOnly)
        };
        head = head.child(
            row("Routine run failed only")
                .pad_x(Space::S1)
                .radius(Radius::S)
                .items_center()
                .child(text(words).role(roles::HINT).ink(Ink::Secondary))
                .states(&controls::LINK_STATES)
                .id(filter)
                .hit()
                .focusable()
                .semantics(Role::Button)
                .name_text(words),
        );
    }
    let shown: Vec<&RunToolTime> = report
        .tools
        .iter()
        .filter(|tool| !spec.failed_only || !tool.succeeded)
        .collect();
    let limit = if spec.all || spec.failed_only {
        shown.len()
    } else {
        FIRST_TOOLS.min(shown.len())
    };
    // **One kind column for every row** (Steven, 2026-12-03: "the right
    // columns are nicely aligned"): as wide as the widest kind the run
    // used, filtered out or not, so the times line up and stay put.
    let kind_w = report
        .tools
        .iter()
        .map(|tool| {
            engine
                .simple_layout(t(lang, kind(&tool.kind).1), crate::role::hint())
                .width()
        })
        .fold(0.0, f32::max);
    let mut list = col("Routine run tool list");
    for (at, tool) in shown.iter().take(limit).enumerate() {
        if at > 0 {
            list = list.child(divider(Line::Divider));
        }
        list = list.child(tool_row(engine, lang, tool, inner, kind_w));
    }
    let mut el = section("Routine run tools").child(head).child(list);
    if limit < shown.len() {
        let all = key(spec.id, Part::RunShowAll);
        keys.push((Part::RunShowAll, all, true));
        let words = fill(t(lang, Words::BotsRunShowAll), &[&decimal(lang, calls)]);
        el = el.child(
            row("Routine run show all")
                .pad_x(Space::S1)
                .radius(Radius::S)
                .items_center()
                .align_self(koru_draw::el::Align::Start)
                .child(text(words.clone()).role(roles::META).ink(Ink::Secondary))
                .states(&controls::LINK_STATES)
                .id(all)
                .hit()
                .focusable()
                .semantics(Role::Button)
                .name_text(&words),
        );
    } else if report.tools_more > 0 && (spec.all || spec.failed_only) {
        el = el.child(
            text(fill(
                t(lang, Words::BotsRunMoreNotListed),
                &[&decimal(lang, u64::from(report.tools_more))],
            ))
            .role(roles::META)
            .ink(Ink::Hint),
        );
    }
    Some(el)
}

/// A tool kind's glyph and its name, in the words the agent's session view
/// already gives it.
fn kind(kind: &str) -> (char, Words) {
    match kind {
        "command_execution" => (icons::TERMINAL, Words::TerminalManagedToolCommand),
        "file_change" => (icons::NOTE_PENCIL, Words::TerminalManagedToolFileChange),
        "web_search" => (icons::GLOBE, Words::TerminalManagedToolWebSearch),
        "mcp_tool" => (icons::WRENCH, Words::TerminalManagedToolMcp),
        "image_generation" => (icons::IMAGE, Words::TerminalManagedToolImageGeneration),
        _ => (icons::WRENCH, Words::TerminalManagedToolDynamic),
    }
}

/// One call: its kind's glyph, its words, then three columns every row
/// shares — its kind (`kind_w` wide), its time and its mark.
fn tool_row(
    engine: &mut TextEngine,
    lang: Lang,
    tool: &RunToolTime,
    inner: f32,
    kind_w: f32,
) -> El {
    let (glyph, words) = kind(&tool.kind);
    let kind_words = t(lang, words);
    let icon_w = IconSize::S.px(Profile::Desktop);
    let gap = Space::S2_5.px(Profile::Desktop);
    // The call's words take what the columns leave, the same in every row,
    // on one line (Steven, 2026-12-03: "make sure the description doesn't
    // grow multiple lines"): a command's lines run together, cut with an
    // ellipsis.
    let room = (inner - 2.0 * icon_w - kind_w - DURATION_W.value - 4.0 * gap).max(0.0);
    let (label, _) = mono_fit(engine, &one_line(&tool.label), room);
    row("Routine run tool")
        .pad_y(Space::S2)
        .gap(Space::S2_5)
        .items_center()
        .child(icon(glyph, IconSize::S).decorative().ink(Ink::Hint))
        .child(
            leaf(
                "Routine run tool name",
                Mono {
                    words: label,
                    failed: !tool.succeeded,
                },
            )
            .semantic()
            .name_text(&tool.label)
            .w(Length::Runtime(room, "tool name column"))
            .h(Length::Runtime(
                crate::role::meta().metrics.line_height,
                "tool name line",
            )),
        )
        .child(
            text(kind_words)
                .role(roles::HINT)
                .ink(Ink::Hint)
                .w(Length::Runtime(kind_w, "tool kind column")),
        )
        .child(
            row("Routine run tool time")
                .w(DURATION_W)
                .items_center()
                .child(spacer())
                .child(
                    text(seconds_tenths(lang, tool.ms))
                        .role(roles::HINT)
                        .ink(Ink::Secondary),
                ),
        )
        .child(if tool.succeeded {
            icon(icons::CHECK, IconSize::S)
                .decorative()
                .ink(Ink::Success)
        } else {
            // A failure in the destructive red, which no ink names.
            let s = IconSize::S.px(Profile::Desktop);
            leaf("Routine run tool failed", Failed)
                .decorative()
                .w(Length::Runtime(s, "status mark"))
                .h(Length::Runtime(s, "status mark"))
        })
}

/// A failed call's mark: the close glyph in the destructive red.
struct Failed;

impl koru_draw::el::Leaf for Failed {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        let s = IconSize::S.px(Profile::Desktop);
        (s, s)
    }
    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &koru_draw::el::FrameCx,
        _: koru_draw::el::ElState,
    ) {
        let layout = engine.icon_layout(icons::WINDOW_CLOSE, at.h);
        let x = at.x + (at.w - layout.width()) * 0.5;
        let y = at.y + (at.h - layout.height()) * 0.5;
        scene::draw_layout(canvas, root, &layout, x, y, Some(theme::p().close_hover));
    }
}

/// A call's words on one line: every run of spaces and line breaks one
/// space.
fn one_line(words: &str) -> String {
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A tool call's words in the code face, cut to `room` with an ellipsis.
fn mono_fit(engine: &mut TextEngine, words: &str, room: f32) -> (String, f32) {
    let style = crate::role::meta();
    let measure = |engine: &mut TextEngine, s: &str| {
        engine
            .simple_layout_in(s, style, theme::code_stack())
            .width()
    };
    let full = measure(engine, words);
    if full <= room {
        return (words.to_owned(), full);
    }
    let mut chars: Vec<char> = words.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let cut: String = chars.iter().collect::<String>() + "\u{2026}";
        let w = measure(engine, &cut);
        if w <= room {
            return (cut, w);
        }
    }
    (String::new(), 0.0)
}

struct Mono {
    words: String,
    failed: bool,
}

impl koru_draw::el::Leaf for Mono {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        (
            width.unwrap_or(0.0),
            crate::role::meta().metrics.line_height,
        )
    }
    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &koru_draw::el::FrameCx,
        _: koru_draw::el::ElState,
    ) {
        let layout = engine.simple_layout_in(&self.words, crate::role::meta(), theme::code_stack());
        let color = if self.failed {
            theme::p().close_hover
        } else {
            theme::p().text
        };
        let y = at.y + (at.h - layout.height()) * 0.5;
        scene::draw_layout(canvas, root, &layout, at.x, y, Some(color));
    }
}

#[derive(Clone, Copy)]
enum Tone {
    Model,
    Active,
    Waiting,
}

fn tone(tone: Tone) -> vello::peniko::Color {
    let p = theme::p();
    match tone {
        Tone::Model => p.accent,
        Tone::Active => p.accent.with_alpha(0.4),
        Tone::Waiting => p.panel_border,
    }
}

/// The run's time as one bar: the model's share, the rest of the agent's
/// work after it, and the wait on the track.
struct TimeBar {
    model: f32,
    active: f32,
}

impl koru_draw::el::Leaf for TimeBar {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        (width.unwrap_or(0.0), BAR_H)
    }
    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        _: &mut TextEngine,
        at: Rect,
        _: &koru_draw::el::FrameCx,
        _: koru_draw::el::ElState,
    ) {
        let r = at.h * 0.5;
        let track = scene::rrect(at.x, at.y, at.w, at.h, r);
        scene::fill(canvas, root, tone(Tone::Waiting), &track);
        canvas.push_clip_layer(vello::peniko::Fill::NonZero, root, &track);
        let model_w = at.w * self.model.clamp(0.0, 1.0);
        let active_w = at.w * self.active.clamp(0.0, 1.0);
        scene::fill(
            canvas,
            root,
            tone(Tone::Active),
            &scene::rect(at.x, at.y, active_w, at.h),
        );
        scene::fill(
            canvas,
            root,
            tone(Tone::Model),
            &scene::rect(at.x, at.y, model_w, at.h),
        );
        canvas.pop_layer();
    }
}

/// The provider's mark, as the model picker draws it.
struct Mark {
    provider: koru_ai_core::AiProviderId,
    agent: bool,
}

impl koru_draw::el::Leaf for Mark {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        let s = IconSize::S.px(Profile::Desktop);
        (s, s)
    }
    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &koru_draw::el::FrameCx,
        _: koru_draw::el::ElState,
    ) {
        crate::model_picker::draw_provider_mark(
            canvas,
            root,
            engine,
            &self.provider,
            self.agent,
            at,
            theme::p().text_dim,
        );
    }
}

/// Stroke the open panel's outline where it was laid out.
pub(super) fn outline(canvas: &mut Scene, root: Affine, at: Rect) {
    let r = Radius::XL.px(Profile::Desktop, at.w, at.h);
    let half = koru_draw::theme::BORDER_W as f32 * 0.5;
    scene::stroke(
        canvas,
        root,
        theme::p().panel_border,
        koru_draw::theme::BORDER_W,
        &scene::rrect(
            at.x + half,
            at.y + half,
            at.w - 2.0 * half,
            at.h - 2.0 * half,
            r,
        ),
    );
}

#[cfg(test)]
mod tests;
