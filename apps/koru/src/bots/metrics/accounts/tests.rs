// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_agent_accounts::{Account as Local, State, live_usage::WindowKind};

pub(in crate::bots::metrics) fn fixture(now: i64, switched: bool) -> Accounts {
    let mut registry = Registry::default();
    for (k, id) in [
        ("claude", "personal"),
        ("claude", "koru"),
        ("codex", "work"),
        ("codex", "other"),
    ] {
        registry.accounts.push(Local {
            id: id.into(),
            name: Some(format!("Personal workspace {id}")),
            kind: k.into(),
            state: State::Ready,
            identity: Default::default(),
            created_at_ms: 1,
            color: None,
        });
    }
    registry.active.insert(
        "claude".into(),
        if switched { "koru" } else { "personal" }.into(),
    );
    let rows = [
        (Some("claude"), Some("personal"), 720, 662),
        (Some("claude"), Some("koru"), 364, 340),
        (Some("codex"), Some("work"), 402, 248),
        (Some("codex"), Some("other"), 178, 87),
        (Some("grok"), None, 168, 81),
        (None, None, 10, 68),
    ]
    .map(|(provider, id, turns, tokens)| MetricsAccount {
        provider: provider.map(str::to_owned),
        account_id: id.map(str::to_owned),
        active_in_range_bots: 1,
        totals: MetricsTotals {
            turns,
            tokens: tokens * 100_000,
            usage_reported_turns: turns,
            ..Default::default()
        },
    });
    Accounts::join(
        &registry,
        vec![(BotId::mint(), "agent-claude".into())],
        &rows,
        now,
        |_| {
            vec![UsageWindow {
                kind: WindowKind::Session,
                used_percent: 76.,
                resets_at_ms: Some(300),
            }]
        },
    )
}

#[test]
fn switches_preserve_launch_costs_and_expired_readings_vanish_without_writes() {
    let first = fixture(299, false);
    let later = fixture(300, true);
    let totals = sum(first
        .cards
        .iter()
        .flatten()
        .map(|a| &a.totals)
        .chain([&first.unknown]));
    assert_eq!((totals.turns, totals.tokens), (1842, 148_600_000));
    assert_eq!(first.unknown.turns, 10);
    assert_eq!(first.cards[0][0].assigned, 1);
    assert_eq!(later.cards[0][0].assigned, 0);
    assert_eq!(later.cards[0][1].assigned, 1);
    assert_eq!(first.cards[0][0].totals, later.cards[0][0].totals);
    assert_eq!(first.expires, Some(300));
    assert_eq!(later.expires, None);
    assert!(later.cards.iter().flatten().all(|r| r.windows.is_empty()));
    assert!(first.cards[2][0].default_login && first.cards[2][0].windows.is_empty());
}

#[test]
fn removed_login_keeps_its_own_totals_without_borrowing_system_quota() {
    let mut row = MetricsAccount {
        provider: Some("codex".into()),
        account_id: Some("removed".into()),
        active_in_range_bots: 0,
        totals: MetricsTotals {
            turns: 2,
            ..Default::default()
        },
    };
    let historical = row.clone();
    row.account_id = None;
    let joined = Accounts::join(&Registry::default(), vec![], &[historical, row], 0, |who| {
        assert!(who.1.is_none());
        vec![UsageWindow {
            kind: WindowKind::Weekly,
            used_percent: 12.,
            resets_at_ms: None,
        }]
    });
    let codex = &joined.cards[1];
    assert_eq!(codex.len(), 2);
    assert!(codex[0].windows.is_empty());
    assert_eq!(codex[1].windows.len(), 1);
    assert_ne!(codex[0].key, codex[1].key);
    assert_eq!(joined.unknown.turns, 0);
}
