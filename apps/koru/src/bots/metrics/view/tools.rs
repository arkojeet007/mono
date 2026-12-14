// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::bots::MetricsTools;
use std::collections::BTreeMap;

#[derive(Default)]
struct Group<'a> {
    totals: MetricsTools,
    methods: Vec<(&'a str, &'a MetricsTools)>,
}

fn line(l: Lang, name: &str, stats: &MetricsTools, category_ms: Option<u64>) -> String {
    let calls = if stats.calls == 1 {
        t(l, BotsRunCallOne).to_owned()
    } else {
        koru_i18n::fill(t(l, BotsRunCallMany), &[&decimal(l, stats.calls)])
    };
    let mut text = format!("{name}  ·  {}  ·  {calls}", elapsed(l, stats.duration_ms));
    if stats.succeeded < stats.calls {
        text.push_str("  ·  ");
        text.push_str(&koru_i18n::fill(
            t(l, BotsRunFailedCount),
            &[&decimal(l, stats.calls - stats.succeeded)],
        ));
    }
    if let Some(total) = category_ms {
        text.push_str(&format!("  ·  {}", pct(l, stats.duration_ms, total)));
    }
    let tokens = &stats.estimated_tokens;
    let cache = &stats.estimated_cache_reads;
    for (key, samples) in [
        (MetricsTokensPerCall, tokens),
        (MetricsRequestSize, &stats.request_bytes),
        (MetricsResultSize, &stats.result_bytes),
    ] {
        if samples.calls == 0 {
            continue;
        }
        let average = ((u128::from(samples.total) + u128::from(samples.calls / 2))
            / u128::from(samples.calls)) as u64;
        let value = if key == MetricsTokensPerCall {
            compact(l, average)
        } else {
            koru_i18n::number::bytes(l, average)
        };
        text.push_str("  ·  ");
        text.push_str(&koru_i18n::fill(t(l, key), &[&value]));
        if samples.calls < stats.calls {
            text.push_str(&format!(
                " ({}/{})",
                decimal(l, samples.calls),
                decimal(l, stats.calls)
            ));
        }
        if key == MetricsTokensPerCall && tokens.total > 0 && cache.calls == tokens.calls {
            text.push_str(&format!(
                "  ·  {} ≈{}",
                t(l, MetricsCacheRead),
                pct(l, cache.total, tokens.total)
            ));
        }
    }
    text
}

pub(super) fn disclosure(l: Lang, open: bool, label: El) -> El {
    let arrow = if open {
        "▾"
    } else if l.is_rtl() {
        "◂"
    } else {
        "▸"
    };
    across(
        l,
        "Tool summary",
        vec![title(arrow).ink(Ink::Accent), label.fill()],
    )
}

pub(super) fn details(
    o: &MetricsOverview,
    index: usize,
    l: Lang,
    expanded: &state::ToolExpansion,
    actions: &mut Vec<Action>,
    cx: Interaction,
) -> El {
    let mut groups = BTreeMap::<&str, Group>::new();
    let mut remaining = o.tools[index].clone();
    for (key, stat) in &o.tool_details[index] {
        let (service, method) = key.split_once('/').unwrap_or((key, ""));
        let group = groups.entry(service).or_default();
        group.totals.merge(stat);
        if !method.is_empty() {
            group.methods.push((method, stat));
        }
        remaining.subtract(stat);
    }
    let mut sorted: Vec<_> = groups.into_iter().collect();
    sorted.sort_by_key(|(_, g)| std::cmp::Reverse(g.totals.duration_ms));
    // Purged calls, unrecognized names and overflow are still accounted for.
    if remaining.calls > 0 {
        sorted.push((
            t(l, TerminalWorkspaceUnknown),
            Group {
                totals: remaining,
                methods: vec![],
            },
        ));
    }
    let mut panel = col("Tool breakdown").pad_x(Space::S2).gap(Space::S2);
    for (name, mut group) in sorted {
        let label = line(l, name, &group.totals, Some(o.tools[index].duration_ms));
        // Live updates can reorder services by duration.
        let mut revision = koru_workspace_host::accessibility::Revision::new();
        revision.u64(index as u64).str(name);
        let key = revision.finish();
        let open = expanded.services.contains(&key);
        let heading = if group.methods.is_empty() {
            title(&label)
        } else {
            disclosure(l, open, title(&label))
        };
        let row = col("Tool provider")
            .gap(Space::S1)
            .child(heading)
            .child(meter(
                l,
                group.totals.duration_ms,
                o.tools[index].duration_ms,
                index,
            ));
        if group.methods.is_empty() {
            panel = panel.child(
                row.id(Id::model(key.into(), "tool-summary"))
                    .semantics(Role::Image)
                    .name_text(label),
            );
            continue;
        }
        panel = panel.child(target(row, Action::ToolService(key), label, actions, cx));
        if !open {
            continue;
        }
        let mut methods = col("Tool operations").pad_x(Space::S2).gap(Space::S1);
        let mut accessible = vec![];
        group
            .methods
            .sort_by_key(|(_, m)| std::cmp::Reverse(m.duration_ms));
        for (method, stat) in group.methods {
            let text = line(l, method, stat, None);
            methods = methods.child(note(&text));
            accessible.push(text);
        }
        panel = panel.child(
            methods
                .id(Id::model(key.into(), "tool-operations"))
                .semantics(Role::Image)
                .name_text(accessible.join(" · ")),
        );
    }
    let total = &o.tools[index];
    if total.estimated_tokens.calls + total.request_bytes.calls + total.result_bytes.calls > 0 {
        panel = panel.child(note(t(l, MetricsToolEstimateNote)));
    }
    panel
}
