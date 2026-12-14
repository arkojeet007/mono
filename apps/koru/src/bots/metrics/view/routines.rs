// SPDX-License-Identifier: MPL-2.0
use super::*;

fn outcomes(l: Lang, f: &MetricsFiringCounts) -> String {
    [
        (MetricsRuns, f.total()),
        (MetricsAnswered, f.answered),
        (MetricsFailed, f.failed),
        (MetricsMissed, f.missed),
        (MetricsSkipped, f.skipped),
        (MetricsCancelled, f.cancelled),
        (MetricsManual, f.manual),
    ]
    .map(|(k, n)| format!("{} {}", decimal(l, n), t(l, k)))
    .join(" · ")
}

pub(super) fn table(
    state: &state::State,
    d: &state::Data,
    rows: &MetricsRoutinesPage,
    l: Lang,
    width: f32,
    actions: &mut Vec<Action>,
    cx: Interaction,
) -> El {
    let mut el = card("Routines")
        .child(title(t(l, MetricsByRoutine)))
        .child(note(outcomes(l, &d.overview.firings)));
    let max = rows
        .rows
        .iter()
        .map(|r| r.totals.tokens)
        .max()
        .unwrap_or_default();
    for r in &rows.rows {
        let fallback = match r.subtotal {
            Some(MetricsSubtotal::Deleted) => MetricsDeletedRoutines,
            Some(MetricsSubtotal::Inactive) => MetricsRemovedRoutines,
            None => BotsRoutine,
        };
        let name = r.name.as_deref().unwrap_or(t(l, fallback));
        let mut id = col("Routine identity").child(title(name));
        if let Some(bot) = &r.bot_name {
            id = id.child(note(bot));
        }
        if let Some(rule) = &r.recurrence {
            id = id.child(note(crate::schedule_words::format_parts(
                rule.cron().parts(),
                &koru_i18n::time::LocaleFormat::for_system(Some(l.tag()), None),
            )));
        }
        let a = &r.totals;
        let runs = outcomes(l, &r.firings);
        let usage = format!(
            "{} {} · {} {} · {} {}",
            decimal(l, a.turns),
            t(l, MetricsTurns),
            value(l, a),
            t(l, MetricsTokens),
            decimal(l, a.pages),
            t(l, MetricsPages)
        );
        let time = format!(
            "{} {} · {} {} · {} {}",
            duration(l, a),
            t(l, MetricsActiveTime),
            average(l, a),
            t(l, MetricsAverage),
            pct(l, a.measured_turns, a.turns),
            t(l, MetricsMeasured)
        );
        let mut stats = col("Routine usage")
            .gap(Space::S1)
            .child(title(&usage))
            .child(meter(l, a.tokens, max, 8))
            .child(note(&time));
        if r.routine_id.is_some() {
            let next = if r.enabled {
                r.next_due_ms
                    .map_or_else(|| "—".to_owned(), |at| date(l, &d.zone, at))
            } else {
                t(l, BotsRoutinePausedState).to_owned()
            };
            stats = stats.child(note(format!("{}  {}", t(l, MetricsNextRun), next)));
        }
        let label = format!("{name} · {runs} · {usage} · {time}");
        let mut line = columns(l, width - 64., 246., vec![id, note(runs), stats])
            .pad_y(Space::S2)
            .radius(Radius::M);
        if let (Some(bot), Some(id), Some(chat), None) =
            (r.bot_id, r.routine_id, r.thread_id, r.subtotal.as_ref())
        {
            line = target(line, Action::Routine(bot, id, chat), label, actions, cx);
        }
        el = el.child(divider(Line::Divider)).child(line);
    }
    for (enabled, action, k) in [
        (
            !state.routine_previous.is_empty(),
            Action::PreviousRoutines,
            MetricsPrevious,
        ),
        (rows.next.is_some(), Action::MoreRoutines, MetricsMore),
    ] {
        if enabled {
            el = el.child(target(
                row("Routine pages")
                    .pad(Space::S2)
                    .child(title(t(l, k)).ink(Ink::Accent)),
                action,
                t(l, k).into(),
                actions,
                cx,
            ));
        }
    }
    el
}

pub(super) fn breakdown(
    o: &MetricsOverview,
    l: Lang,
    width: f32,
    expanded: &state::ToolExpansion,
    actions: &mut Vec<Action>,
    cx: Interaction,
) -> El {
    let mut sources = card("Work sources").child(title(t(l, MetricsSources)));
    for (i, key) in [
        MetricsMainChat,
        MetricsSideChat,
        MetricsAssigned,
        MetricsRooms,
        MetricsScheduled,
        MetricsManual,
    ]
    .into_iter()
    .enumerate()
    {
        let n = o.sources[i];
        let label = format!(
            "{}   {} · {}",
            t(l, key),
            decimal(l, n),
            pct(l, n, o.totals.turns)
        );
        sources = sources
            .child(
                note(&label)
                    .id(Id::model(i as u128, "source"))
                    .semantics(Role::Image)
                    .name_text(label),
            )
            .child(meter(l, n, o.totals.turns, i));
    }
    sources = sources
        .child(divider(Line::Divider))
        .child(title(t(l, MetricsOperations)))
        .child(note(format!(
            "{} {} · {} {} · {} {}",
            decimal(l, o.operations_applied),
            t(l, MetricsApplied),
            decimal(l, o.operations_refused),
            t(l, MetricsRefused),
            decimal(l, o.operations_unresolved),
            t(l, MetricsUnresolved)
        )))
        .child(title(t(l, MetricsQuestions)))
        .child(note(format!(
            "{} {} · {} {}",
            decimal(l, o.questions_answered),
            t(l, MetricsAnswered),
            decimal(l, o.questions_cancelled),
            t(l, MetricsCancelled)
        )));
    let mut tools = card("Tool time").child(title(t(l, MetricsToolTime)));
    let total = o.tools.iter().map(|r| r.duration_ms).sum();
    for (i, key) in [
        MetricsCommand,
        MetricsFileChange,
        MetricsMcpTool,
        MetricsDynamicTool,
        MetricsSearch,
        MetricsImage,
        MetricsOther,
    ]
    .into_iter()
    .enumerate()
    {
        let r = &o.tools[i];
        let label = format!(
            "{}   {} · {} · {} / {}",
            t(l, key),
            elapsed(l, r.duration_ms),
            pct(l, r.duration_ms, total),
            decimal(l, r.succeeded),
            decimal(l, r.calls)
        );
        if r.calls == 0 {
            tools = tools.child(note(label)).child(meter(l, 0, total, i));
            continue;
        }
        let open = expanded.category == Some(i);
        let line = col("Tool category")
            .pad_y(Space::S1)
            .gap(Space::S1)
            .child(super::tools::disclosure(l, open, note(&label)))
            .child(meter(l, r.duration_ms, total, i));
        tools = tools.child(target(line, Action::Tools(i), label, actions, cx));
        if open {
            tools = tools.child(super::tools::details(o, i, l, expanded, actions, cx));
        }
    }
    tools = tools.child(note(t(l, MetricsToolNote))).child(note(format!(
        "{} {}",
        decimal(l, o.tools_more),
        t(l, MetricsOmitted)
    )));
    columns(l, width - 40., 395., vec![sources, tools])
}
