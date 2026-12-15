// SPDX-License-Identifier: MPL-2.0
mod providers;
mod routines;
mod tools;
use super::*;
use crate::bots::{faces::FaceLeaf, view::controls::ButtonLeaf};
use Key::*;
use chrono::{Datelike, Timelike};
use koru_draw::{
    el::{El, ElState, Leaf, Role, boxed, col, divider, leaf, row, scroll_y, text},
    scene,
    theme::{Ink, Line, Metric, Radius, Space, Surface, roles},
};
use koru_i18n::{
    Lang,
    number::{compact, decimal, fraction},
    t,
    time::{DateTimeParts, absolute, elapsed},
};
use koru_time_zone::{SystemZone, ZoneRules};
use koru_ui::{button::ActionStyle, chip::Chip, segmented::Segmented};

struct Period {
    labels: [String; 4],
    index: usize,
    width: f32,
}
impl Leaf for Period {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (self.width, Segmented::H)
    }
    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &FrameCx,
        state: ElState,
    ) {
        let words = self.labels.each_ref().map(String::as_str);
        Segmented::layout_in(engine, &words, at).draw_focused(
            scene,
            root,
            engine,
            &words,
            Some(self.index),
            None,
            state.focused,
            1.,
        );
    }
}

const FACE: Metric = Metric::new("METRICS_FACE", 26.);
const CHART: Metric = Metric::new("METRICS_CHART", 128.);
struct FilterChip(String, f32, bool);
impl Leaf for FilterChip {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (self.1, Chip::H)
    }
    fn paint(
        &self,
        s: &mut Scene,
        root: Affine,
        e: &mut TextEngine,
        r: Rect,
        _: &FrameCx,
        state: ElState,
    ) {
        Chip::new(&self.0, self.2).draw(s, root, e, r, state.hovered, state.focused);
    }
}
struct Bar(usize);
impl Leaf for Bar {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (0., 0.)
    }
    fn paint(
        &self,
        s: &mut Scene,
        root: Affine,
        _: &mut TextEngine,
        r: Rect,
        cx: &FrameCx,
        _: ElState,
    ) {
        let p = cx.palette();
        let color = match self.0 {
            8 => p.text,
            9 => p.text_dim,
            10 => p.checkbox_done,
            n => p.chart[n % 8],
        };
        scene::fill(s, root, color, &scene::rect(r.x, r.y, r.w, r.h));
    }
}
fn pct(l: Lang, n: u64, total: u64) -> String {
    if total == 0 {
        return "—".into();
    }
    format!(
        "{}{}",
        fraction(l, ((n as f64 * 1000. / total as f64).round() / 10.) as f32),
        if l.is_rtl() { "٪" } else { "%" }
    )
}
fn date(l: Lang, z: &SystemZone, ms: i64) -> String {
    let d = z.wall_of(ms);
    absolute(
        l,
        DateTimeParts {
            year: d.year(),
            month: d.month() as u8,
            day: d.day() as u8,
            hour: d.hour() as u8,
            minute: d.minute() as u8,
            second: d.second() as u8,
        },
        false,
    )
}
fn note(label: impl Into<String>) -> El {
    text(label).role(roles::META).ink(Ink::Secondary).wrap()
}
fn title(label: impl Into<String>) -> El {
    text(label).role(roles::POPOVER_HEADING).wrap()
}
fn card(name: &'static str) -> El {
    col(name)
        .bg(Surface::Raised)
        .pad(Space::S3)
        .gap(Space::S2)
        .radius(Radius::L)
}
fn across(l: Lang, name: &'static str, mut children: Vec<El>) -> El {
    if l.is_rtl() {
        children.reverse();
    }
    row(name).gap(Space::S2).children(children)
}
fn columns(l: Lang, width: f32, minimum: f32, mut children: Vec<El>) -> El {
    let mut body = col("Metrics panels").gap(Space::S3);
    let count = ((width / minimum) as usize).max(1);
    while !children.is_empty() {
        let cells = children
            .drain(..count.min(children.len()))
            .map(El::fill)
            .collect();
        body = body.child(across(l, "Metrics row", cells));
    }
    body
}
fn target(el: El, a: Action, label: String, actions: &mut Vec<Action>, cx: Interaction) -> El {
    actions.push(a);
    let mut el = el
        .id(a.id())
        .hit()
        .focusable()
        .semantics(Role::Button)
        .name_text(label);
    if cx.focused == Some(a.id()) {
        el = el.bg(Surface::Selected);
    } else if cx.hot == Some(a.id()) {
        el = el.bg(Surface::Hover);
    }
    el
}
fn value(l: Lang, t: &MetricsTotals) -> String {
    if t.usage_reported_turns == 0 && t.turns > 0 {
        "—".into()
    } else {
        compact(l, t.tokens)
    }
}
fn duration(l: Lang, t: &MetricsTotals) -> String {
    if t.measured_turns == 0 {
        "—".into()
    } else {
        elapsed(l, t.active_ms)
    }
}
fn average(l: Lang, t: &MetricsTotals) -> String {
    t.active_ms
        .checked_div(t.measured_turns)
        .map_or_else(|| "—".into(), |v| elapsed(l, v))
}
fn meter(l: Lang, n: u64, total: u64, color: usize) -> El {
    let mut parts = Vec::new();
    if n > 0 {
        parts.push(
            leaf("Metric fill", Bar(color))
                .decorative()
                .fill_weight(n as f32),
        );
    }
    if n < total || total == 0 {
        parts.push(boxed("Remainder").fill_weight(total.saturating_sub(n).max(1) as f32));
    }
    if l.is_rtl() {
        parts.reverse();
    }
    row("Meter")
        .bg(Surface::Chip)
        .h(Space::S1)
        .radius(Radius::Full)
        .children(parts)
}
pub(super) fn tree(
    state: &state::State,
    engine: &mut TextEngine,
    actions: &mut Vec<Action>,
    l: Lang,
    width: f32,
    scroll: f32,
    cx: Interaction,
) -> (El, [String; 4]) {
    let w = |key| t(l, key);
    let n = |v| decimal(l, v);
    let mut labels = [MetricsDay, MetricsWeek, MetricsMonth, MetricsAll].map(|k| w(k).to_owned());
    let mut index = RANGES
        .iter()
        .position(|r| *r == state.range)
        .unwrap_or_default();
    if l.is_rtl() {
        labels.reverse();
        index = 3 - index;
    }
    let clear =
        state.scope != super::MetricsScope::Workspace && state.notice != Some(MetricsForbidden);
    let mut heading = col("Metrics heading")
        .gap(Space::S1)
        .child(text(w(MetricsTitle)).role(roles::PAGE_TITLE))
        .child(note(w(MetricsSubtitle)));
    let filter = if clear {
        let name = state
            .data
            .as_ref()
            .and_then(|d| d.overview.scope_title.as_deref())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(w(Key::MetricsScope));
        let style = koru_draw::theme::role::row();
        let max_width = (width * 0.55).clamp(84., 440.);
        let suffix = Chip::new(" ×", true).width(engine);
        let short = engine.elided(name, style, (max_width - suffix).max(1.));
        let label = format!("{short} ×");
        let chip = FilterChip(label.clone(), Chip::new(&label, true).width(engine), true);
        Some(target(
            leaf("Scope filter", chip).semantic(),
            Action::Clear,
            format!("{name} · {}", w(MetricsAllBots)),
            actions,
            cx,
        ))
    } else {
        state.data.as_ref().map(|data| {
            note(format!(
                "{} ({})",
                w(MetricsAllBots),
                n(data.overview.bot_count)
            ))
        })
    };
    if let Some(filter) = filter {
        heading = heading.child(
            across(l, "Metrics filters", vec![note(w(A11yTaskFilters)), filter]).items_center(),
        );
    }
    let range = target(
        leaf(
            "Reporting period",
            Period {
                labels: labels.clone(),
                index,
                width: Segmented::width(engine, &labels.each_ref().map(String::as_str))
                    .min((width - 32.).max(1.)),
            },
        )
        .semantic(),
        Action::Range,
        labels[index].clone(),
        actions,
        cx,
    );
    let mut controls = vec![range];
    controls.push(target(
        leaf(
            "Refresh metrics",
            ButtonLeaf::new(
                engine,
                w(MetricsRefresh).into(),
                ActionStyle::Secondary,
                false,
                cx.focused == Some(Action::Refresh.id()),
            ),
        )
        .semantic(),
        Action::Refresh,
        w(MetricsRefresh).into(),
        actions,
        cx,
    ));
    let toolbar = if width < 680. {
        col("Reporting controls")
            .items_start()
            .gap(Space::S2)
            .children(controls)
    } else {
        across(l, "Reporting controls", controls).items_center()
    };
    let header = if width < 1100. {
        col("Header").gap(Space::S2).child(heading).child(toolbar)
    } else {
        across(l, "Header", vec![heading.fill(), toolbar]).items_start()
    };
    let mut page = scroll_y("Bots Metrics")
        .id(LIST)
        .offset(scroll)
        .scrollbar()
        .fill()
        .pad(if width < 600. { Space::S2 } else { Space::S5 })
        .gap(Space::S3)
        .child(header);
    let status = state
        .preview
        .as_ref()
        .map(|p| (&p.snapshot, &p.zone, p.updated))
        .or_else(|| state.data.as_ref().map(|d| (&d.live, &d.zone, d.updated)));
    if let Some((live, zone, updated)) = status {
        let summary = |c: &MetricsLiveCounts| {
            format!(
                "{} {}  ·  {} {}  ·  {} {}  ·  {} {}",
                n(c.running.into()),
                w(MetricsRunning),
                n(c.queued.into()),
                w(MetricsQueued),
                n(c.needs_you.into()),
                w(MetricsNeedsYou),
                n(c.failed_start.into()),
                w(MetricsFailedStart)
            )
        };
        let mut strip = card("Live status").child(title(format!(
            "{}   {}   ·   {} {}",
            w(MetricsWorkspace),
            summary(&live.workspace),
            n(live.awake_workers.into()),
            w(MetricsAwake)
        )));
        if clear {
            strip = strip.child(note(format!(
                "{}   {}",
                w(Key::MetricsScope),
                summary(&live.scoped)
            )));
        }
        let next = live
            .next_due_ms
            .map_or_else(|| "—".into(), |v| date(l, zone, v));
        strip = strip.child(note(format!(
            "{}  {} / {}    ·    {}  {}    ·    {}  {}",
            w(MetricsDeviceSlots),
            n(live.occupied.into()),
            n(live.device_slots.into()),
            w(MetricsNextDue),
            next,
            w(MetricsUpdated),
            date(l, zone, updated)
        )));
        page = page.child(strip);
    }
    if let Some(d) = &state.data {
        let o = &d.overview;
        let a = &o.totals;
        if a.turns == 0 {
            page = page.child(note(w(MetricsEmpty)));
        }
        let kpi = |key, v: String, caption: String| {
            card("Summary")
                .id(Id::model(key as u128, "summary"))
                .semantics(Role::Image)
                .name_text(format!("{} · {} · {}", w(key), v, caption))
                .child(note(w(key)))
                .child(text(v).role(roles::PANE_TITLE))
                .child(note(caption))
        };
        let tool_ms = o.tools.iter().map(|t| t.duration_ms).sum();
        let calls = o.tools.iter().map(|t| t.calls).sum();
        page = page.child(columns(
            l,
            width - 40.,
            236.,
            vec![
                kpi(
                    MetricsSettled,
                    n(a.turns),
                    format!(
                        "{} {} · {} {} · {} {}",
                        pct(l, a.answered, a.turns),
                        w(MetricsAnswered),
                        n(a.stopped),
                        w(MetricsStopped),
                        n(a.failed),
                        w(MetricsFailed)
                    ),
                ),
                kpi(
                    MetricsTokens,
                    value(l, a),
                    format!(
                        "{} {} · {} {}",
                        pct(l, o.mix.cache_read, a.tokens),
                        w(MetricsCacheShare),
                        pct(l, a.usage_reported_turns, a.turns),
                        w(MetricsReported)
                    ),
                ),
                kpi(
                    MetricsActiveTime,
                    duration(l, a),
                    format!(
                        "{} {} · {} {} · {} {} · {} {}",
                        average(l, a),
                        w(MetricsAverage),
                        pct(l, a.measured_turns, a.turns),
                        w(MetricsMeasured),
                        elapsed(l, o.api_ms),
                        w(MetricsApiTime),
                        pct(l, o.api_measured_turns, a.turns),
                        w(MetricsReported)
                    ),
                ),
                kpi(
                    MetricsPages,
                    n(a.pages),
                    format!("{} {} · {}", n(calls), w(MetricsTools), elapsed(l, tool_ms)),
                ),
            ],
        ));
        page = page.child(columns(
            l,
            width - 40.,
            405.,
            vec![activity(d, l), mix(o, l)],
        ));
        page = page.child(bots(state, d, l, width, actions, cx));
        if let Some(rows) = &d.routines {
            page = page.child(routines::table(state, d, rows, l, width, actions, cx));
        }
        page = page.child(routines::breakdown(
            o,
            l,
            width,
            &state.expanded,
            actions,
            cx,
        ));
        page = page.child(providers::panels(state, d, engine, l, width, actions, cx));
        page = page.child(note(w(MetricsFooter)));
    } else {
        page = page
            .child(card("Metrics status").child(title(w(state.notice.unwrap_or(MetricsLoading)))));
    }
    (
        col("Metrics viewport").bg(Surface::Ground).child(page),
        labels,
    )
}

fn activity(d: &state::Data, l: Lang) -> El {
    let o = &d.overview;
    let win = &o.snapshot.window;
    let peak = o.activity.iter().enumerate().max_by_key(|(_, v)| v.tokens);
    let top = peak.map_or(0, |(_, v)| v.tokens);
    let mut bars = vec![];
    for (i, v) in o.activity.iter().enumerate() {
        let at = win.edges[i];
        let mut lane = col("Activity bucket")
            .fill()
            .id(Id::model(at as u128, "activity"))
            .semantics(Role::Image)
            .name_text(format!(
                "{} · {} {} · {} {}",
                date(l, &d.zone, at),
                decimal(l, v.turns),
                t(l, MetricsTurns),
                decimal(l, v.tokens),
                t(l, MetricsTokens)
            ))
            .child(boxed("Chart space").fill());
        if v.tokens > 0 {
            lane = lane.child(
                leaf("Activity bar", Bar(if v.tokens == top { 10 } else { 9 }))
                    .decorative()
                    .h(koru_draw::el::Length::Runtime(
                        (CHART.value * v.tokens as f32 / top as f32).max(1.),
                        "Token share of peak",
                    )),
            );
        }
        bars.push(lane);
    }
    if l.is_rtl() {
        bars.reverse();
    }
    let mut panel = card("Activity").child(title(t(l, MetricsActivity)));
    if let Some((i, v)) = peak.filter(|(_, v)| v.tokens > 0) {
        panel = panel.child(note(format!(
            "{}   {} · {}",
            t(l, MetricsPeak),
            date(l, &d.zone, win.edges[i]),
            compact(l, v.tokens)
        )));
    }
    panel
        .child(row("Activity chart").h(CHART).gap(Space::S1).children(bars))
        .child(divider(Line::Divider))
        .child(note(format!(
            "{} / {} {}   ·   {} {}",
            decimal(l, o.active_days.into()),
            decimal(l, win.displayed_days.into()),
            t(l, MetricsActiveDays),
            fraction(l, o.totals.turns as f32 / win.displayed_days.max(1) as f32),
            t(l, MetricsPerDay)
        )))
}

fn mix(o: &MetricsOverview, l: Lang) -> El {
    let m = &o.mix;
    let mut list = card("Token mix").child(title(t(l, MetricsTokenMix)));
    let mut segments = vec![];
    for (i, (key, count)) in [
        (MetricsCacheRead, m.cache_read),
        (MetricsInput, m.uncached_input),
        (MetricsCacheWrite, m.cache_write),
        (MetricsOutput, m.output_non_reasoning),
        (MetricsReasoning, m.reasoning),
        (MetricsUnsplitInput, m.unsplit_input),
        (MetricsUnsplitOutput, m.unsplit_output),
    ]
    .into_iter()
    .enumerate()
    {
        if count > 0 {
            segments.push(
                leaf("Token segment", Bar(i))
                    .decorative()
                    .fill_weight(count as f32),
            );
        }
        list = list.child(
            across(
                l,
                "Token segment label",
                vec![
                    leaf("Legend", Bar(i))
                        .decorative()
                        .h(Space::S2)
                        .w(Space::S2),
                    note(t(l, key)).fill(),
                    note(format!(
                        "{}  ·  {}",
                        compact(l, count),
                        pct(l, count, o.totals.tokens)
                    )),
                ],
            )
            .items_center(),
        );
    }
    if l.is_rtl() {
        segments.reverse();
    }
    list.child(
        row("Reported tokens")
            .bg(Surface::Chip)
            .h(Space::S2)
            .children(segments),
    )
    .child(note(format!(
        "{} {} · {} {} · {}",
        t(l, MetricsInput),
        pct(l, m.cache_split_reported_turns, o.totals.turns),
        t(l, MetricsOutput),
        pct(l, m.reasoning_split_reported_turns, o.totals.turns),
        koru_i18n::fill(t(l, BotsRunModelCalls), &[&decimal(l, o.model_calls)])
    )))
}
fn bots(
    state: &state::State,
    d: &state::Data,
    l: Lang,
    width: f32,
    actions: &mut Vec<Action>,
    cx: Interaction,
) -> El {
    let mut table = card("Bots").child(title(t(l, MetricsByBot)));
    let mut headers = vec![];
    for (sort, key) in [
        (MetricsSort::Name, MetricsByBot),
        (MetricsSort::Turns, MetricsTurns),
        (MetricsSort::Tokens, MetricsTokens),
        (MetricsSort::ActiveTime, MetricsActiveTime),
        (MetricsSort::Pages, MetricsPages),
    ] {
        let label = format!(
            "{}{}",
            t(l, key),
            if state.sort != sort {
                ""
            } else if state.descending {
                " ↓"
            } else {
                " ↑"
            }
        );
        headers.push(target(
            col("Sort bots").pad_y(Space::S1).child(note(&label)).fill(),
            Action::Sort(sort),
            label,
            actions,
            cx,
        ));
    }
    if width >= 640. {
        table = table.child(across(l, "Sort", headers));
    } else {
        actions.retain(|a| !matches!(a, Action::Sort(_)));
    }
    let max = d
        .bots
        .rows
        .iter()
        .map(|b| b.totals.tokens)
        .max()
        .unwrap_or_default();
    for b in &d.bots.rows {
        let name = b.name.as_deref().unwrap_or_else(|| {
            t(
                l,
                if b.subtotal == Some(MetricsSubtotal::Inactive) {
                    MetricsInactive
                } else {
                    MetricsDeletedBots
                },
            )
        });
        let a = &b.totals;
        let mut identity = vec![];
        if let Some(id) = b.bot_id {
            identity.push(
                leaf(
                    "Bot avatar",
                    FaceLeaf::still(b.avatar.unwrap_or_default(), name, FACE),
                )
                .decorative(),
            );
            let live = state
                .preview
                .as_ref()
                .map_or(&d.live, |p| &p.snapshot)
                .visible
                .iter()
                .find(|(bot, _)| *bot == id)
                .map(|(_, v)| v);
            let heading = if state.cloud_bots.contains(&id.as_uuid()) {
                let cloud =
                    koru_draw::el::icon(koru_draw::icons::CLOUD, koru_draw::theme::IconSize::S)
                        .decorative()
                        .ink(Ink::Accent);
                across(l, "Cloud Bot", vec![title(name), cloud])
                    .gap(Space::S1)
                    .items_center()
            } else {
                title(name)
            };
            let mut id = col("Bot name").child(heading);
            if let Some(c) = live {
                let badge = if c.needs_you > 0 {
                    Some((MetricsNeedsYou, c.needs_you))
                } else if c.running > 0 {
                    Some((MetricsRunning, c.running))
                } else if c.failed_start > 0 {
                    Some((MetricsFailedStart, c.failed_start))
                } else if c.queued > 0 {
                    Some((MetricsQueued, c.queued))
                } else {
                    None
                };
                if let Some((k, n)) = badge {
                    id = id.child(
                        note(format!("{} {}", decimal(l, n.into()), t(l, k))).ink(Ink::Accent),
                    );
                }
            }
            identity.push(id.fill());
        } else {
            identity.push(note(name).fill());
        }
        let description = [b.model.as_deref(), b.provider.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        let context = b.last_context.map_or_else(
            || "—".into(),
            |(used, size)| format!("{} / {}", pct(l, used, size), compact(l, size)),
        );
        let label = format!(
            "{} · {} {} · {} {} · {} · {} {}",
            name,
            decimal(l, a.turns),
            t(l, MetricsTurns),
            value(l, a),
            t(l, MetricsTokens),
            duration(l, a),
            decimal(l, a.pages),
            t(l, MetricsPages)
        );
        let heading = col("Bot identity")
            .child(across(l, "Bot", identity).items_center())
            .child(note(description));
        let mut line = if width >= 640. {
            across(
                l,
                "Bot row",
                vec![
                    heading.fill(),
                    title(decimal(l, a.turns)).fill(),
                    col("Tokens")
                        .gap(Space::S1)
                        .fill()
                        .child(title(value(l, a)))
                        .child(meter(l, a.tokens, max, 8)),
                    col("Time")
                        .fill()
                        .child(title(duration(l, a)))
                        .child(note(format!("{} {}", average(l, a), t(l, MetricsAverage)))),
                    col("Pages")
                        .fill()
                        .child(title(decimal(l, a.pages)))
                        .child(note(format!("{}  {}", t(l, MetricsLastContext), context))),
                ],
            )
            .items_center()
        } else {
            col("Bot row")
                .child(heading)
                .child(note(&label))
                .child(note(format!("{}  {}", t(l, MetricsLastContext), context)))
        };
        line = line.pad_y(Space::S2).radius(Radius::M);
        if let Some(id) = b.bot_id {
            let label = if state.cloud_bots.contains(&id.as_uuid()) {
                format!("{label} · {}", t(l, BotsNewBotCloud))
            } else {
                label
            };
            line = target(line, Action::Bot(id), label, actions, cx);
        }
        table = table.child(divider(Line::Divider)).child(line);
    }
    for (show, a, k) in [
        (
            !state.previous.is_empty(),
            Action::Previous,
            MetricsPrevious,
        ),
        (d.bots.next.is_some(), Action::More, MetricsMore),
    ] {
        if show {
            table = table.child(target(
                row("Bot pages")
                    .pad(Space::S2)
                    .child(title(t(l, k)).ink(Ink::Accent)),
                a,
                t(l, k).into(),
                actions,
                cx,
            ));
        }
    }
    table
}
