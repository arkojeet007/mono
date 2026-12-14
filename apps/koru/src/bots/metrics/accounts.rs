// SPDX-License-Identifier: MPL-2.0
//! Local account names and usage never cross the gateway. Only the captured
//! launch identity joins these readings to historical consumption.
use super::*;
use crate::agent_accounts as local;
use koru_agent_accounts::{Holder, Registry, live_usage::UsageWindow};
use std::time::SystemTime;

pub(super) const KINDS: [&str; 3] = ["claude", "codex", "grok"];
pub(super) const NAMES: [&str; 3] = ["Claude", "Codex", "Grok"];
type Stamp = (u64, Option<SystemTime>, Option<SystemTime>);

#[derive(Clone, Default)]
pub(super) struct Accounts {
    pub cards: [Vec<Account>; 3],
    pub unknown: MetricsTotals,
    pub roster: Vec<(BotId, String)>,
    stamp: Stamp,
    pub expires: Option<i64>,
}
#[derive(Default, Clone)]
pub(super) struct Account {
    pub key: u64,
    pub name: Option<String>,
    pub default_login: bool,
    pub assigned: u64,
    pub active: u64,
    pub totals: MetricsTotals,
    pub windows: Vec<UsageWindow>,
}
fn kind(provider: &str) -> &str {
    match provider.strip_prefix("agent-").unwrap_or(provider) {
        "claude-acp" => "claude",
        other => other,
    }
}
fn stamp() -> Stamp {
    (
        local::generation(),
        local::registry_stamp(),
        local::usage_cache_stamp(),
    )
}
pub(super) fn key(kind: &str, id: Option<&str>) -> u64 {
    let mut rev = koru_workspace_host::accessibility::Revision::new();
    rev.str(kind).str(id.unwrap_or(""));
    rev.finish().max(1)
}
pub(super) fn sum<'a>(items: impl Iterator<Item = &'a MetricsTotals>) -> MetricsTotals {
    let mut out = MetricsTotals::default();
    for t in items {
        out.turns += t.turns;
        out.answered += t.answered;
        out.stopped += t.stopped;
        out.failed += t.failed;
        out.tokens += t.tokens;
        out.pages += t.pages;
        out.active_ms += t.active_ms;
        out.usage_reported_turns += t.usage_reported_turns;
        out.measured_turns += t.measured_turns;
    }
    out
}
impl Accounts {
    // Only the background reader may inspect the registry and cache stamps.
    pub fn current(&self, now: i64) -> bool {
        self.expires.is_none_or(|at| at > now) && self.stamp == stamp()
    }
    pub fn same_source(&self, other: &Self) -> bool {
        self.stamp == other.stamp
    }
    pub fn refresh(
        prior: Option<&Self>,
        roster: Vec<(BotId, String)>,
        history: &[MetricsAccount],
        now: i64,
    ) -> Self {
        let current = stamp();
        if let Some(old) =
            prior.filter(|old| old.stamp == current && old.expires.is_none_or(|at| at > now))
        {
            return old.clone();
        }
        local::sync_cached_usage();
        let registry = local::registry();
        for k in koru_agent_accounts::KINDS {
            local::want_kind_usage(k, false);
        }
        let mut result = Self::join(&registry, roster, history, now, |who| {
            local::usage(who)
                .and_then(|u| u.reading().cloned())
                .map(|r| r.windows)
                .unwrap_or_default()
        });
        result.stamp = current;
        result
    }

    fn join(
        reg: &Registry,
        roster: Vec<(BotId, String)>,
        history: &[MetricsAccount],
        now: i64,
        usage: impl Fn(&local::Who) -> Vec<UsageWindow>,
    ) -> Self {
        let mut result = Self::default();
        for (i, k) in KINDS.into_iter().enumerate() {
            let matches = |r: &&MetricsAccount| r.provider.as_deref().map(kind) == Some(k);
            let mut ids: Vec<_> = reg.of_kind(k).map(|a| Some(a.id.as_str())).collect();
            for row in history.iter().filter(matches) {
                let id = row.account_id.as_deref();
                if id.is_some() && !ids.contains(&id) {
                    ids.push(id)
                }
            }
            ids.push(None);
            for id in ids {
                let account = reg.of_kind(k).find(|a| Some(a.id.as_str()) == id);
                let mut windows = if koru_agent_accounts::supported(k)
                    && (account.is_some() || id.is_none() && !reg.own_hidden(k))
                {
                    usage(&(k.into(), id.map(str::to_owned)))
                } else {
                    Vec::new()
                };
                windows.retain(|w| {
                    w.used_percent.is_finite() && w.resets_at_ms.is_none_or(|at| at > now)
                });
                for at in windows.iter().filter_map(|w| w.resets_at_ms) {
                    result.expires = Some(at.min(result.expires.unwrap_or(at)));
                }
                let mut rows = history
                    .iter()
                    .filter(matches)
                    .filter(|r| r.account_id.as_deref() == id);
                let active = rows.clone().map(|r| r.active_in_range_bots).sum();
                result.cards[i].push(Account {
                    key: key(k, id),
                    name: account.and_then(|a| a.display_name()),
                    default_login: id.is_none(),
                    assigned: roster
                        .iter()
                        .filter(|(bot, p)| {
                            kind(p) == k
                                && reg.chosen(
                                    k,
                                    Some(Holder::Bot(&bot.as_uuid().hyphenated().to_string())),
                                ) == id
                        })
                        .count() as u64,
                    active,
                    totals: sum(rows.by_ref().map(|r| &r.totals)),
                    windows,
                });
            }
        }
        result.unknown = sum(history
            .iter()
            .filter(|r| {
                r.provider
                    .as_deref()
                    .is_none_or(|p| !KINDS.contains(&kind(p)))
            })
            .map(|r| &r.totals));
        result.roster = roster;
        result
    }
}
#[cfg(test)]
pub(super) mod tests;
