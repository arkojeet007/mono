// SPDX-License-Identifier: MPL-2.0
use super::super::accounts::{self, Account};
use super::*;
use crate::agent_accounts::WindowKind;

fn summary(l: Lang, a: &MetricsTotals) -> String {
    format!(
        "{} {}  ·  {} {}  ·  {} {}",
        value(l, a),
        t(l, MetricsTokens),
        decimal(l, a.turns),
        t(l, MetricsTurns),
        pct(l, a.usage_reported_turns, a.turns),
        t(l, MetricsReported)
    )
}

fn label(l: Lang, a: &Account, index: usize) -> String {
    if a.default_login {
        t(l, MetricsSystemDefault).into()
    } else {
        a.name.clone().unwrap_or_else(|| {
            format!(
                "{} {}",
                t(l, AgentAccountPickerHeading),
                decimal(l, index as u64 + 1)
            )
        })
    }
}

fn quota(l: Lang, a: &Account, zone: &SystemZone, index: usize) -> El {
    let mut item = col("Account usage")
        .gap(Space::S1)
        .child(title(label(l, a, index)))
        .child(note(format!(
            "{} {} · {} {}",
            decimal(l, a.assigned),
            t(l, MetricsAssignedNow),
            decimal(l, a.active),
            t(l, MetricsActiveBots)
        )))
        .child(note(summary(l, &a.totals)))
        .child(note(t(l, MetricsAccountWide)));
    if a.windows.is_empty() {
        return item.child(note(t(l, MetricsNoQuota)));
    }
    for (i, window) in a.windows.iter().enumerate() {
        let left = window.left_percent().round() as u64;
        let percent = decimal(l, left);
        let mut line = match &window.kind {
            WindowKind::Session => koru_i18n::fill(t(l, AgentAccountSessionLeft), &[&percent]),
            WindowKind::Weekly => koru_i18n::fill(t(l, AgentAccountWeekLeft), &[&percent]),
            WindowKind::WeeklyModel(model) => {
                koru_i18n::fill(t(l, AgentAccountWeekModelLeft), &[model, &percent])
            }
        };
        if let Some(at) = window.resets_at_ms {
            line.push_str(&format!(" · {} {}", t(l, MetricsResets), date(l, zone, at)));
        }
        item = item
            .child(
                note(&line)
                    .id(Id::model(((a.key as u128) << 64) | i as u128, "quota"))
                    .semantics(Role::Image)
                    .name_text(line),
            )
            .child(meter(l, left, 100, 10));
    }
    item
}

pub(super) fn panels(
    state: &state::State,
    d: &state::Data,
    engine: &mut TextEngine,
    l: Lang,
    width: f32,
    actions: &mut Vec<Action>,
    cx: Interaction,
) -> El {
    let mut cards = vec![];
    let width = width - 40.;
    let count = ((width / 310.) as usize).clamp(1, 3);
    let available = (width / count as f32 - 48.).max(90.);
    for (i, rows) in d.accounts.cards.iter().enumerate() {
        let mut panel = card("Provider").child(title(accounts::NAMES[i]));
        let selected = state.selected[i].filter(|key| rows.iter().any(|r| r.key == *key));
        let mut chips = vec![];
        let mut used = 0.;
        let labels = std::iter::once((None, t(l, MetricsAll).to_owned())).chain(
            rows.iter()
                .enumerate()
                .map(|(j, row)| (Some(row.key), label(l, row, j))),
        );
        for (key, name) in labels {
            let active = selected == key;
            let w = Chip::new(&name, active).width(engine).min(available);
            if !chips.is_empty() && used + w > available {
                panel = panel.child(across(l, "Account choices", std::mem::take(&mut chips)));
                used = 0.;
            }
            let chip = FilterChip(name.clone(), w, active);
            chips.push(target(
                leaf("Account choice", chip).semantic(),
                Action::Account(i, key),
                format!("{} · {}", accounts::NAMES[i], name),
                actions,
                cx,
            ));
            used += w + 8.;
        }
        panel = panel.child(across(l, "Account choices", chips));
        if selected.is_none() {
            let total = accounts::sum(rows.iter().map(|a| &a.totals));
            panel = panel.child(title(summary(l, &total)));
        }
        for (j, a) in rows.iter().enumerate() {
            if selected.is_none_or(|k| k == a.key) {
                panel = panel
                    .child(divider(Line::Divider))
                    .child(quota(l, a, &d.zone, j));
            }
        }
        cards.push(panel);
    }
    let mut section = col("Providers and quotas")
        .gap(Space::S3)
        .child(title(t(l, MetricsProviders)))
        .child(columns(l, width, 310., cards));
    if d.accounts.unknown.turns > 0 {
        let label = format!(
            "{} · {}",
            t(l, MetricsUnknownAccount),
            summary(l, &d.accounts.unknown)
        );
        section = section.child(
            card("Unknown account")
                .id(Id::surface("metrics", "unknown"))
                .semantics(Role::Image)
                .name_text(&label)
                .child(title(label))
                .child(note(t(l, MetricsUnknownNote))),
        );
    }
    section
}
