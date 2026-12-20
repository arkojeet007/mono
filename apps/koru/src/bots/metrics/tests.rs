// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_i18n::Lang;
use koru_time_zone::SystemZone;
use std::sync::Arc;

fn fixture() -> MetricsView {
    let ws = WorkspaceId::new();
    let mut v = MetricsView::new(ws, MetricsScope::Workspace);
    v.visibility(Some(ws), true);
    let range = MetricsRange::Month;
    let scope = MetricsScope::Workspace;
    let time = 1_780_000_000_000;
    let s = MetricsSnapshotIdentity {
        workspace: ws,
        scope,
        range,
        metrics_rev: 2,
        engine_boot: Uuid::new_v4(),
        window: ResolvedTimeWindow {
            edges: (0..=30).map(|i| time + i * 86_400_000).collect(),
            displayed_days: 30,
            sample_ms: time,
        },
    };
    let totals = MetricsTotals {
        turns: 1842,
        tokens: 148600000,
        usage_reported_turns: 1828,
        active_ms: 54080000,
        measured_turns: 1842,
        pages: 61,
        answered: 1776,
        stopped: 41,
        failed: 25,
    };
    let overview = MetricsOverview {
        snapshot: s.clone(),
        scope_title: None,
        bot_count: 16,
        next_window_expiry_ms: None,
        totals: totals.clone(),
        mix: Default::default(),
        activity: vec![MetricsActivity::default(); 30],
        active_days: 0,
        api_ms: 0,
        api_measured_turns: 0,
        model_calls: 0,
        sources: [0; 6],
        tools: Default::default(),
        tool_details: Default::default(),
        tools_more: 0,
        questions_answered: 0,
        questions_cancelled: 0,
        operations_applied: 0,
        operations_refused: 0,
        operations_unresolved: 0,
        firings: Default::default(),
        show_routines: true,
        by_provider_account: vec![],
    };
    let bots = MetricsBotsPage {
        snapshot: s.clone(),
        next: None,
        rows: (0..16)
            .map(|i| MetricsBotRow {
                bot_id: Some(BotId::mint()),
                name: Some(format!("Long test bot {i}")),
                avatar: Some(0),
                provider: Some("claude-acp".into()),
                model: Some("opus".into()),
                subtotal: None,
                totals: totals.clone(),
                last_context: Some((17, 100)),
            })
            .collect(),
    };
    let live = MetricsLiveSnapshot {
        engine_boot: s.engine_boot,
        metrics_live_rev: 3,
        live_seq: 1,
        next_expiry_ms: None,
        workspace: Default::default(),
        scoped: Default::default(),
        device_slots: 5,
        occupied: 4,
        awake_workers: 4,
        next_due_ms: None,
        visible: vec![],
    };
    let page = MetricsPageRequest {
        request: MetricsRequest {
            workspace: ws,
            scope,
            range,
            window: time,
            requester_id: Uuid::new_v4(),
            request_seq: 1,
        },
        sort: MetricsSort::Tokens,
        descending: true,
        cursor: None,
        expected_snapshot: Some(s),
    };
    v.state.data = Some(Arc::new(state::Data {
        accounts: accounts::tests::fixture(299, false),
        routines: Some(MetricsRoutinesPage {
            snapshot: overview.snapshot.clone(),
            next: None,
            rows: vec![MetricsRoutineRow {
                routine_id: Some(ScheduleId::from_uuid(Uuid::new_v4())),
                thread_id: Some(ChatId::new()),
                bot_id: bots.rows[0].bot_id,
                name: Some("Daily summary".into()),
                bot_name: Some("CTO".into()),
                bot_avatar: Some(0),
                recurrence: None,
                enabled: true,
                next_due_ms: None,
                subtotal: None,
                totals,
                firings: Default::default(),
            }],
        }),
        routine_cursor: None,
        overview,
        bots,
        live,
        zone: SystemZone::utc(),
        updated: time,
        page,
    }));
    v
}
#[test]
fn placement_updates_the_cached_row_without_changing_the_report() {
    let mut v = fixture();
    let data = v.state.data.clone().unwrap();
    let bot = data.bots.rows[0].bot_id.unwrap();
    v.set_viewport(1220., 720.);
    for placement in [None, Some(bot), None] {
        let ids = placement.into_iter().map(|id| id.as_uuid());
        v.set_cloud_bots(ids.clone());
        v.paint_report(&mut Scene::new(), Affine::IDENTITY, Lang::En);
        assert_eq!(
            v.frame.as_ref().unwrap().named("Cloud Bot").count(),
            usize::from(placement.is_some())
        );
        let row = v
            .frame
            .as_ref()
            .unwrap()
            .node(Action::Bot(bot).id())
            .unwrap();
        assert_eq!(
            matches!(&row.label, Some(koru_draw::el::Name::Text(s)) if s.contains("Cloud")),
            placement.is_some()
        );
        assert!(!v.set_cloud_bots(ids));
        assert!(Arc::ptr_eq(&data, v.state.data.as_ref().unwrap()));
    }
}

#[test]
fn revisiting_a_period_reuses_the_report_and_layout_but_resume_checks_access() {
    let mut v = fixture();
    let ws = v.state.workspace;
    let mut data = v.state.data.take().unwrap();
    let report = Arc::get_mut(&mut data).unwrap();
    report.accounts.expires = None;
    report.updated = chrono::Utc::now().timestamp_millis() - 60_000;
    assert!(v.state.deliver(Ok(data.clone())));
    v.state.selected[0] = Some(accounts::key("claude", Some("koru")));
    v.scroll = 160.;
    v.set_viewport(1220., 620.);
    let paint = |v: &mut MetricsView| {
        v.paint_report(&mut Scene::new(), Affine::IDENTITY, Lang::ALL[0]);
        v.frame.clone().unwrap()
    };
    let original = paint(&mut v);
    assert!(!v.state.deliver(Ok(data.clone())));
    v.select_period(MetricsRange::Week);
    assert!(v.state.data.is_none());
    assert_eq!(v.scroll, 0.);
    v.select_period(MetricsRange::Month);
    assert_eq!(v.scroll, 160.);
    assert!(v.state.selected[0].is_some());
    assert!(Arc::ptr_eq(&data, v.state.data.as_ref().unwrap()));
    assert!(Rc::ptr_eq(&original, &paint(&mut v)));
    assert_eq!(v.segments.len(), 4);
    v.visibility(Some(ws), false);
    assert!(v.state.has_cache() && v.controls().is_empty());
    v.visibility(Some(ws), true);
    assert!(v.state.data.is_none());
    paint(&mut v);
    assert!(v.state.deliver(Ok(data.clone())));
    assert!(Rc::ptr_eq(&original, &paint(&mut v)));
    v.visibility(Some(ws), false);
    v.visibility(Some(ws), true);
    assert!(v.state.deliver(Err(Key::MetricsForbidden)));
    assert!(!v.state.has_cache());
    assert_eq!(v.state.selected, [None; 3]);
}

#[test]
fn live_counts_precede_history_and_survive_a_write_during_the_read() {
    let mut v = fixture();
    let data = v.state.data.take().unwrap();
    let mut snapshot = data.live.clone();
    snapshot.workspace.running = 1;
    let update = state::Update::Live(Box::new(state::Live {
        snapshot,
        zone: data.zone.clone(),
        updated: data.updated,
    }));
    assert!(v.state.receive(Ok(update)));
    assert!(!v.state.receive(Ok(state::Update::Retry)));
    assert!(v.state.notice.is_none() && v.state.data.is_none());
    assert_eq!(
        v.state.preview.as_ref().unwrap().snapshot.workspace.running,
        1
    );
    v.set_viewport(1220., 620.);
    v.paint_report(&mut Scene::new(), Affine::IDENTITY, Lang::En);
    let frame = v.frame.as_ref().unwrap();
    assert_eq!(frame.named("Live status").count(), 1);
    assert_eq!(frame.named("Summary").count(), 0);
    assert!(v.state.deliver(Ok(data)));
    assert!(v.state.preview.is_none());
    assert_eq!(v.state.data.as_ref().unwrap().live.workspace.running, 0);
}

#[test]
fn a_range_hit_never_bypasses_expiry_or_refresh() {
    let mut v = fixture();
    let mut data = v.state.data.take().unwrap();
    let report = Arc::get_mut(&mut data).unwrap();
    report.accounts.expires = None;
    report.overview.next_window_expiry_ms = Some(0);
    assert!(v.state.deliver(Ok(data)));
    v.select_period(MetricsRange::Week);
    v.select_period(MetricsRange::Month);
    assert!(v.state.data.is_none());
    assert!(v.state.has_cache());
    v.activate(Action::Refresh);
    assert!(!v.state.has_cache());
}

#[test]
fn scope_filter_sits_under_the_heading_and_clears_to_all_bots() {
    let _theme = crate::tests::lock_theme();
    let mut v = fixture();
    v.state.scope = MetricsScope::Bot(BotId::mint());
    Arc::get_mut(v.state.data.as_mut().unwrap())
        .unwrap()
        .overview
        .scope_title = Some("Growth".into());
    for width in [355., 1220., 2500.] {
        v.set_viewport(width, 620.);
        v.paint_report(&mut Scene::new(), Affine::IDENTITY, Lang::En);
        let frame = v.frame.as_ref().unwrap();
        let heading = frame.named("Metrics heading").next().unwrap().rect;
        let filter = frame.node(Action::Clear.id()).unwrap().rect;
        let period = frame.node(RANGE).unwrap().rect;
        assert!(filter.y > heading.y && filter.y + filter.h <= heading.y + heading.h + 0.1);
        assert!(filter.x < width / 2. && filter.x + filter.w <= width);
        if width > 1100. {
            assert!(period.x > width / 2.);
        } else {
            assert!(period.y >= filter.y + filter.h);
        }
        assert_eq!(
            v.hit(filter.x + filter.w / 2., filter.y + filter.h / 2.),
            Some(Action::Clear)
        );
    }
    let id = v.instance(Action::Clear.id());
    assert!(
        v.controls()
            .iter()
            .any(|(k, label, _, _)| *k == id && label.contains("Growth"))
    );
    assert!(v.accessible_action(id, accesskit::Action::Click));
    assert_eq!(v.state.scope, MetricsScope::Workspace);
}

#[test]
fn tools_expand_locally_and_include_the_unnamed_remainder() {
    let mut v = fixture();
    let o = &mut Arc::get_mut(v.state.data.as_mut().unwrap())
        .unwrap()
        .overview;
    o.tools[6] = MetricsTools {
        calls: 4,
        succeeded: 3,
        duration_ms: 8000,
        estimated_tokens: MetricsToolSamples {
            total: 161514,
            calls: 2,
        },
        estimated_cache_reads: MetricsToolSamples {
            total: 149990,
            calls: 2,
        },
        result_bytes: MetricsToolSamples {
            total: 2048,
            calls: 1,
        },
        ..Default::default()
    };
    for (name, tokens, cached) in [("Treg/call", 100000, 90000), ("Treg/balance", 61514, 59990)] {
        o.tool_details[6].insert(
            name.into(),
            MetricsTools {
                calls: 1,
                succeeded: 1,
                duration_ms: 3000,
                estimated_tokens: MetricsToolSamples {
                    total: tokens,
                    calls: 1,
                },
                estimated_cache_reads: MetricsToolSamples {
                    total: cached,
                    calls: 1,
                },
                result_bytes: if name == "Treg/call" {
                    o.tools[6].result_bytes.clone()
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        );
    }
    o.tool_details[6].insert(
        "Koru/message_bot".into(),
        MetricsTools {
            calls: 1,
            succeeded: 1,
            duration_ms: 1000,
            ..Default::default()
        },
    );
    v.set_viewport(900., 620.);
    let paint =
        |v: &mut MetricsView| v.paint_report(&mut Scene::new(), Affine::IDENTITY, Lang::ALL[0]);
    paint(&mut v);
    let id = v.instance(Action::Tools(6).id());
    assert!(v.accessible_action(id, accesskit::Action::Click));
    paint(&mut v);
    assert_eq!(v.frame.as_ref().unwrap().named("Tool provider").count(), 3);
    let service = |v: &MetricsView, name: &str| {
        v.controls()
            .into_iter()
            .find(|(_, label, _, focusable)| *focusable && label.starts_with(name))
            .unwrap()
            .0
    };
    let treg = service(&v, "Treg");
    let koru = service(&v, "Koru");
    let visible = |v: &MetricsView, method: &str| {
        v.controls()
            .iter()
            .any(|(_, label, _, _)| label.contains(method))
    };
    assert!(!visible(&v, "balance") && !visible(&v, "message_bot"));
    assert!(
        v.controls()
            .iter()
            .any(|(_, label, _, _)| label.contains("Treg")
                && label.contains("75%")
                && label.contains("≈80.8k tokens/call")
                && label.contains("Cache reads ≈92.9%")
                && label.contains("Avg result")
                && label.contains("(1/2)"))
    );
    assert!(
        v.controls()
            .iter()
            .any(|(_, label, _, focusable)| label.starts_with("Unknown")
                && !focusable
                && !label.contains("tokens/call"))
    );
    assert!(v.accessible_action(treg, accesskit::Action::Click));
    paint(&mut v);
    assert!(visible(&v, "balance") && visible(&v, "≈100k tokens/call"));
    assert!(!visible(&v, "message_bot"));
    assert!(v.accessible_action(koru, accesskit::Action::Click));
    paint(&mut v);
    assert!(visible(&v, "balance") && visible(&v, "message_bot"));
    assert!(v.accessible_action(treg, accesskit::Action::Click));
    paint(&mut v);
    assert!(!visible(&v, "balance") && visible(&v, "message_bot"));
    assert!(v.accessible_action(id, accesskit::Action::Click));
    paint(&mut v);
    assert_eq!(v.frame.as_ref().unwrap().named("Tool provider").count(), 0);
    assert!(v.accessible_action(id, accesskit::Action::Click));
    paint(&mut v);
    assert!(!visible(&v, "balance") && !visible(&v, "message_bot"));
}

#[test]
fn hidden_and_workspace_switches_retire_results_and_deadlines() {
    let mut v = fixture();
    let ws = v.state.workspace;
    v.visibility(Some(ws), false);
    assert!(v.state.data.is_none() && v.maintenance_deadline().is_none());
    assert!(!v.state.tick(Instant::now()));
    v.visibility(Some(ws), true);
    assert!(v.maintenance_deadline().is_some());
    v.open(ws, MetricsScope::Bot(BotId::mint()));
    v.visibility(Some(WorkspaceId::new()), true);
    assert_eq!(v.state.scope, MetricsScope::Workspace);
    assert!(v.state.data.is_none());
}
#[test]
fn zero_buckets_and_final_bot_have_reachable_measured_bounds() {
    // Hold THEME_LOCK so concurrent tests that switch the process-global UI
    // font (e.g. Segoe UI <-> Inter) cannot change wrapped text heights
    // between `build(0.)` (`reveal`) and `build(offset)`.
    let _theme = crate::tests::lock_theme();
    let mut v = fixture();
    for lang in Lang::ALL {
        for width in [355., 1220.] {
            let mut build = |scroll| {
                let mut controls = vec![];
                let (tree, _) = view::tree(
                    &v.state,
                    &mut v.engine,
                    &mut controls,
                    lang,
                    width,
                    scroll,
                    Interaction::default(),
                );
                let f = tree.layout(
                    &mut v.engine,
                    &mut v.cache,
                    Rect::new(0., 0., width, 620.),
                    FrameCx::root(),
                );
                (f, controls)
            };
            let (f, controls) = build(0.);
            let bars: Vec<_> = f.named("Activity bucket").collect();
            assert_eq!(bars.len(), 30);
            assert!(
                bars.iter()
                    .all(|b| b.rect.w > 0. && b.rect.h > 0. && b.label.is_some()),
                "{lang:?} {width}"
            );
            assert_eq!(f.named("Unknown account").count(), 1);
            assert_eq!(f.named("Account choice").count(), 10);
            assert_eq!(
                controls
                    .iter()
                    .filter(|a| matches!(a, Action::Routine(..)))
                    .count(),
                1
            );
            for a in &controls {
                assert!(f.node(a.id()).is_some(), "{a:?}");
            }
            for last in [
                controls
                    .iter()
                    .rfind(|a| matches!(a, Action::Bot(_)))
                    .unwrap()
                    .id(),
                controls
                    .iter()
                    .rfind(|a| matches!(a, Action::Routine(..)))
                    .unwrap()
                    .id(),
                controls.last().unwrap().id(),
            ] {
                let (_, offset) = f.reveal(last).unwrap();
                let (frame, _) = build(offset);
                let rect = frame.node(last).unwrap().rect;
                assert_eq!(
                    frame.hit_at(rect.x + rect.w / 2., rect.y + rect.h / 2.),
                    Some(last),
                    "{lang:?} {width} {rect:?}"
                );
            }
        }
    }
}

#[test]
fn account_filters_remain_local_and_independent_and_clear_on_workspace_change() {
    let mut v = fixture();
    let key = accounts::key("claude", Some("koru"));
    let other = accounts::key("codex", None);
    assert!(v.activate(Action::Account(0, Some(key))));
    assert!(v.activate(Action::Account(1, Some(other))));
    assert_eq!(v.state.selected, [Some(key), Some(other), None]);
    assert!(v.activate(Action::Account(1, None)));
    assert_eq!(v.state.selected, [Some(key), None, None]);
    assert_eq!(v.state.data.as_ref().unwrap().overview.totals.turns, 1842);
    v.visibility(Some(WorkspaceId::new()), true);
    assert_eq!(v.state.selected, [None; 3]);
    assert!(v.state.data.is_none());
}
