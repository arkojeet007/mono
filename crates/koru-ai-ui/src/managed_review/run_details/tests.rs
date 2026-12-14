// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::managed_surface::tests::surface;
use koru_ai_core::bots::routines::RunTokens;

fn tool(label: &str, kind: &str, ms: u64, succeeded: bool) -> RunToolTime {
    RunToolTime {
        label: label.into(),
        kind: kind.into(),
        ms,
        succeeded,
    }
}

/// A run as the canvas draws it: seven calls, one failed.
fn report() -> RoutineRunReport {
    let mut tools = vec![
        tool("git status", "command_execution", 2_100, true),
        tool("src/pricing.rs", "file_change", 300, true),
        tool("search the docs", "web_search", 4_800, false),
    ];
    for i in 0..4 {
        tools.push(tool(
            &format!("cargo test {i}"),
            "command_execution",
            30_000,
            true,
        ));
    }
    RoutineRunReport {
        took_ms: Some(252_000),
        active_ms: Some(180_000),
        tokens: Some(RunTokens {
            input: Some(40_000),
            output: Some(1_200),
            cache_read: Some(5_000),
            cache_read_in_input: Some(false),
            cache_write: Some(900),
            reasoning: Some(600),
            model_calls: Some(14),
            api_ms: Some(120_000),
            model: Some("model-answered-full-name".into()),
        }),
        tools,
        tools_more: 0,
        started_at_ms: Some(1_764_667_620_000),
        answered_at_ms: Some(1_764_667_872_000),
        requested_model: Some("model-asked".into()),
    }
}

#[test]
fn the_total_counts_the_cache_only_where_the_agent_counts_it_beside_input() {
    let mut run = report();
    assert_eq!(total_tokens(&run), Some(40_000 + 1_200 + 5_000 + 900));
    run.tokens.as_mut().unwrap().cache_read_in_input = Some(true);
    assert_eq!(total_tokens(&run), Some(41_200), "already inside input");
    run.tokens.as_mut().unwrap().cache_read_in_input = None;
    assert_eq!(total_tokens(&run), Some(41_200), "unknown is not added");
    let tokens = run.tokens.as_mut().unwrap();
    tokens.input = None;
    tokens.output = None;
    assert_eq!(total_tokens(&run), None, "no count, no total");
}

#[test]
fn the_header_says_what_the_run_took_and_its_tokens() {
    let line = facts(Lang::En, &report());
    assert_eq!(line, "4m 12s \u{b7} 47.1k tokens");
    let quiet = RoutineRunReport {
        took_ms: Some(2_000),
        ..RoutineRunReport::default()
    };
    assert_eq!(facts(Lang::En, &quiet), "2s");
    assert!(
        !measured(&RoutineRunReport::default()),
        "nothing measured, no line"
    );
}

fn shown(view: &mut ChatSurface, run: Option<RoutineRunReport>) -> Uuid {
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    let occurrence = Uuid::new_v4();
    let item = wire::ReviewItem {
        occurrence,
        routine: Uuid::new_v4(),
        name: "Pricing".into(),
        card: Uuid::new_v4(),
        reply: Uuid::new_v4(),
        published_at_ms: 1,
        review: Some("pending".into()),
        preview: "A price changed".into(),
        truncated: false,
        revision: 3,
        shown_card: None,
        question: None,
        failed_start: None,
        assignment_origin: None,
        room_hop_pause: None,
    };
    view.review.selected = Some(wire::ReviewDetail {
        replied: None,
        bot: bot.as_uuid(),
        text: item.preview.clone(),
        item,
        offset: 0,
        next: None,
        run,
    });
    occurrence
}

fn draw(view: &mut ChatSurface) {
    view.viewport = Rect::new(0.0, 0.0, 1000.0, 1400.0);
    view.composer_hit_rect = Rect::new(160.0, 1300.0, 680.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
}

fn target(view: &ChatSurface, part: Part) -> Option<Rect> {
    view.review
        .targets
        .iter()
        .find(|(p, _, _)| *p == part)
        .map(|(_, at, _)| *at)
}

fn press(view: &mut ChatSurface, part: Part) {
    let at = target(view, part).unwrap_or_else(|| panic!("{part:?} drawn"));
    assert_eq!(
        view.review_press(at.x + at.w / 2.0, at.y + at.h / 2.0),
        Some(true),
        "{part:?} takes the press"
    );
    draw(view);
}

#[test]
fn sparse_guest_run_has_real_times_and_a_single_scoped_link() {
    let run = RoutineRunReport {
        took_ms: Some(37_000),
        started_at_ms: Some(86_380_000),
        answered_at_ms: Some(86_417_000),
        ..Default::default()
    };
    assert_eq!(
        summary(Lang::En, &run),
        vec![
            (Words::BotsRunTookLabel, "37s".into()),
            (Words::RunStartedLabel, "23:59:40 UTC".into()),
            (Words::DelegateRunFinished, "00:00:17 UTC".into()),
        ]
    );
    let (mut view, _, _) = surface();
    shown(&mut view, Some(run));
    let routine = view.review.selected.as_ref().unwrap().item.routine;
    draw(&mut view);
    press(&mut view, Part::RunDetails);
    assert_eq!(
        view.review
            .targets
            .iter()
            .filter(|(p, _, _)| *p == Part::RoutineMetrics)
            .count(),
        1
    );
    assert!(view.review_parts().contains(&Part::RoutineMetrics));
    assert!(target(&view, Part::RoutineMetrics).unwrap().y >= view.review.body.unwrap().y);
    press(&mut view, Part::RoutineMetrics);
    assert_eq!(view.take_routine_metrics_request(), Some(routine));
    assert_eq!(view.take_routine_metrics_request(), None);
}

#[test]
fn the_header_s_facts_open_the_details_above_the_result() {
    let (mut view, _, _) = surface();
    shown(&mut view, Some(report()));
    draw(&mut view);
    let header = view.review.header.expect("the header is drawn");
    let words = view.review.words_at.expect("the words are drawn");
    let toggle = target(&view, Part::RunDetails).expect("the facts are drawn");
    assert!(
        toggle.y > header.y && toggle.y + toggle.h <= header.y + header.h,
        "the facts are in the header's line"
    );
    assert!(
        target(&view, Part::RunFailedOnly).is_none(),
        "shut, no list"
    );
    assert!(
        view.run_chevron.progress() < 0.01,
        "the chevron points down"
    );
    let shut_words = words.y;

    press(&mut view, Part::RunDetails);
    assert!(view.review.run_open);
    assert!(view.run_chevron.is_on(), "the chevron turns up");
    let words = view.review.words_at.unwrap();
    let panel_bottom = target(&view, Part::RunShowAll).unwrap();
    assert!(
        words.y > shut_words + 200.0 && words.y > panel_bottom.y,
        "the details push the result down"
    );
    assert!(target(&view, Part::RunFailedOnly).is_some());
    assert_eq!(view.review.cursor, Part::RunDetails);
    assert_eq!(
        view.focus,
        Focus::Composer,
        "a click leaves Enter to Done, not to the facts"
    );
    let enter = winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter);
    assert_eq!(
        view.review_key(&enter, None, winit::keyboard::ModifiersState::empty()),
        Some(true),
        "Enter answers the result"
    );
    assert!(view.review.run_open, "and leaves the details as they were");
    draw(&mut view);
    assert!(
        view.review_parts().contains(&Part::RunShowAll),
        "Tab reaches it"
    );
    assert!(
        view.review_tooltip_at(toggle.x + 4.0, toggle.y + 4.0)
            .is_none()
    );

    press(&mut view, Part::RunShowAll);
    assert!(
        target(&view, Part::RunShowAll).is_none(),
        "every call is shown"
    );

    press(&mut view, Part::RunDetails);
    assert!(!view.review.run_open, "the facts shut it again");
    assert!(!view.run_chevron.is_on());
    assert!((view.review.words_at.unwrap().y - shut_words).abs() < 0.5);
}

#[test]
fn failed_only_keeps_the_failures_and_goes_with_the_result() {
    let (mut view, _, _) = surface();
    let first = shown(&mut view, Some(report()));
    view.review.run_open = true;
    draw(&mut view);
    press(&mut view, Part::RunFailedOnly);
    assert_eq!(view.review.run_list, Some((first, true, false)));
    assert!(
        target(&view, Part::RunShowAll).is_none(),
        "one failure needs no Show all"
    );
    let spec = view.run_details_spec().unwrap();
    assert!(spec.failed_only);

    // Another result: still open, its list whole again.
    shown(&mut view, Some(report()));
    draw(&mut view);
    let spec = view.run_details_spec().unwrap();
    assert!(
        view.review.run_open,
        "the details stay open from result to result"
    );
    assert!(!spec.failed_only && !spec.all);
    assert!(target(&view, Part::RunShowAll).is_some());

    assert!(view.close_review());
    assert!(!view.review.run_open, "closing the page shuts them");
}

#[test]
fn a_run_that_measured_nothing_offers_no_details() {
    let (mut view, _, _) = surface();
    shown(&mut view, Some(RoutineRunReport::default()));
    draw(&mut view);
    assert!(target(&view, Part::RunDetails).is_none());
    shown(&mut view, None);
    draw(&mut view);
    assert!(target(&view, Part::RunDetails).is_none());
    assert!(!view.review_parts().contains(&Part::RunDetails));
}

#[test]
fn the_open_panel_is_spaced_as_the_canvas_draws_it() {
    let mut engine = TextEngine::new();
    let spec = Spec {
        id: Uuid::new_v4(),
        lang: Lang::En,
        report: report(),
        metrics: true,
        failed_only: false,
        all: false,
        provider: None,
    };
    let mut keys = vec![];
    let tree = tree(&mut engine, &spec, 680.0, &mut keys).unwrap();
    let frame = questions::elements::layout(
        &tree,
        Rect::new(0.0, 0.0, 680.0, 2000.0),
        koru_draw::el::FrameCx::root(),
    );
    let panel = frame.rect_of(PANEL).expect("the panel");
    let time = frame.rect_of("Routine run time").expect("the time section");
    let tools = frame.rect_of("Routine run tools").expect("the tools");
    assert_eq!(panel.w, 680.0);
    assert_eq!(time.w, 680.0, "sections run the panel's width");
    let first_tool = frame.rect_of("Routine run tool").expect("a call");
    assert!(
        (first_tool.x - Space::S4.px(Profile::Desktop)).abs() < 0.5,
        "sections sit 16 in"
    );
    assert_eq!(time.y, 0.0, "no header over the sections");
    let label = frame.rect_of("Routine run time stats").unwrap();
    assert!(
        label.y > Space::S3.px(Profile::Desktop),
        "12 over the section's label"
    );
    assert!(tools.y > time.y);
    let calls = keys.iter().map(|(part, _, _)| *part).collect::<Vec<_>>();
    assert_eq!(
        calls,
        vec![Part::RoutineMetrics, Part::RunFailedOnly, Part::RunShowAll]
    );
}

/// **One line each, the columns aligned** (Steven, 2026-12-03: "make sure
/// the description doesn't grow multiple lines and the right columns are
/// nicely aligned"): a two-line command and a long path run on one line,
/// cut short, and every row's kind and time start where the others' do.
#[test]
fn every_call_is_one_line_and_its_columns_line_up() {
    let mut run = report();
    run.tools = vec![
        tool(
            "cd C:/Users/Public; date -u +%Y-%m-%dT%H:%M:%SZ\necho \"== HN\"; curl -s \"https://hn.algolia.com/api/v1/search_by_date?tags\"",
            "command_execution",
            22_300,
            true,
        ),
        tool("mcp__treg__call", "mcp_tool", 41_200, true),
        tool(
            &format!("F=\"D:/work/{}/agent\"", "deep/".repeat(40)),
            "command_execution",
            1_600,
            true,
        ),
        tool("mcp__koru_run__edit_document", "mcp_tool", 38_800, false),
    ];
    let mut engine = TextEngine::new();
    let spec = Spec {
        id: Uuid::new_v4(),
        lang: Lang::En,
        report: run,
        metrics: true,
        failed_only: false,
        all: true,
        provider: None,
    };
    let tree = tree(&mut engine, &spec, 680.0, &mut vec![]).unwrap();
    let frame = questions::elements::layout(
        &tree,
        Rect::new(0.0, 0.0, 680.0, 2000.0),
        koru_draw::el::FrameCx::root(),
    );
    let rows: Vec<Rect> = frame.named("Routine run tool").map(|n| n.rect).collect();
    assert_eq!(rows.len(), 4);
    assert!(
        rows.iter().all(|r| (r.h - rows[1].h).abs() < 0.5),
        "every row one line high: {rows:?}"
    );
    let column = |name: &str| -> Vec<(f32, f32)> {
        frame
            .named(name)
            .map(|n| (n.rect.x, n.rect.x + n.rect.w))
            .collect()
    };
    for (name, at) in [
        ("Routine run tool time", column("Routine run tool time")),
        ("Routine run tool name", column("Routine run tool name")),
    ] {
        assert_eq!(at.len(), 4, "{name}");
        assert!(
            at.iter()
                .all(|(x, end)| (x - at[0].0).abs() < 0.5 && (end - at[0].1).abs() < 0.5),
            "{name} lines up: {at:?}"
        );
    }
    let right = rows[0].x + rows[0].w;
    let time_end = column("Routine run tool time")[0].1;
    assert!(time_end < right, "the times stay inside the row");
    assert_eq!(one_line("a\n  b\tc"), "a b c");
}
