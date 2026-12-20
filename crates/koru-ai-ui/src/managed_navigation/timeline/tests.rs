// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::managed_surface::tests::surface;
use koru_ai_core::bots::BotId;

fn routine_card(
    bot: BotId,
    bot_name: &str,
    routine_id: Uuid,
    title: &str,
    sequence: u64,
    thread: ChatId,
) -> (wire::Card, ReferenceSummary) {
    let occurrence = Uuid::new_v4();
    let reply = Uuid::new_v4();
    let card = wire::Card {
        id: Uuid::new_v4(),
        sequence,
        message: Uuid::new_v4(),
        kind: "thread".into(),
        title: title.into(),
        thread: Some(thread),
        bot: Some(bot),
        bot_name: bot_name.into(),
        workspace: None,
        document: None,
        messages: 2,
        outputs: 0,
        state: "active".into(),
        dispatches: Vec::new(),
        routine: Some(wire::RoutineResult {
            routine: routine_id,
            occurrence,
            at_ms: 1_700_000_000_000 + (sequence as i64) * 60_000,
            manual: false,
            reply,
            preview: None,
            run: None,
        }),
    };
    let summary = ReferenceSummary {
        target: ReferenceTarget::RoutineOccurrence { thread, occurrence },
        status: Status::Replied,
        duration_ms: Some(90_000),
        reply: Some(reply),
        artifact_count: 0,
        primary_artifact: None,
        title: title.into(),
        participants: Vec::new(),
        origin: None,
        link_state: None,
        updated_at_ms: 0,
    };
    (card, summary)
}

fn conversation_card(bot: BotId, bot_name: &str, title: &str, sequence: u64) -> wire::Card {
    wire::Card {
        id: Uuid::new_v4(),
        sequence,
        message: Uuid::new_v4(),
        kind: "thread".into(),
        title: title.into(),
        thread: Some(ChatId::new()),
        bot: Some(bot),
        bot_name: bot_name.into(),
        workspace: None,
        document: None,
        messages: 4,
        outputs: 0,
        state: "active".into(),
        dispatches: Vec::new(),
        routine: None,
    }
}

#[test]
fn consecutive_quiet_routine_runs_collapse_while_conversations_and_singles_stay_visible() {
    let (mut view, _, _) = surface();
    let bot = BotId::mint();
    let showcase = Uuid::new_v4();
    let brief = Uuid::new_v4();
    let scout = Uuid::new_v4();
    let showcase_chat = ChatId::new();
    let brief_chat = ChatId::new();
    let scout_chat = ChatId::new();

    let mut items = Vec::new();
    let mut refs = HashMap::new();

    // 1 single run before a non-routine conversation row stays uncollapsed.
    let (first, first_sum) = routine_card(
        bot,
        "Audience Finder",
        showcase,
        "Showcase thread watch",
        1,
        showcase_chat,
    );
    refs.insert(first.id, first_sum);
    items.push(first.clone());

    let conv = conversation_card(bot, "Audience Finder", "Audience Finder, Signals", 2);
    items.push(conv.clone());

    // 10 consecutive quiet routine runs: 1 brief, 8 showcase, 1 scout.
    let sequence_specs = [
        (brief, "Audience brief", brief_chat),
        (showcase, "Showcase thread watch", showcase_chat),
        (showcase, "Showcase thread watch", showcase_chat),
        (showcase, "Showcase thread watch", showcase_chat),
        (showcase, "Showcase thread watch", showcase_chat),
        (showcase, "Showcase thread watch", showcase_chat),
        (scout, "X reply scout", scout_chat),
        (showcase, "Showcase thread watch", showcase_chat),
        (showcase, "Showcase thread watch", showcase_chat),
        (showcase, "Showcase thread watch", showcase_chat),
    ];
    for (idx, (rid, name, chat)) in sequence_specs.into_iter().enumerate() {
        let (card, sum) = routine_card(bot, "Audience Finder", rid, name, 3 + idx as u64, chat);
        refs.insert(card.id, sum);
        items.push(card);
    }

    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items,
        references: Batch {
            items: refs,
            ..Default::default()
        },
        ..Default::default()
    });
    view.rebuild_managed_navigation(680.0);

    let rows = &view.navigation().rows;
    assert_eq!(
        rows.len(),
        3,
        "1 single routine + 1 conversation + 1 collapsed group"
    );
    assert_eq!(rows[0].id, first.id);
    assert!(matches!(rows[0].action, Some(Action::Timeline(..))));
    assert_eq!(rows[1].id, conv.id);
    assert!(matches!(rows[1].action, Some(Action::Timeline(..))));
    let group = rows[2]
        .routine_group
        .as_ref()
        .expect("collapsed routine group");
    assert!(!group.expanded);
    assert_eq!(group.runs.len(), 10);
    let (lead, detail) = group.collapsed_copy();
    assert_eq!(lead, "10 routine runs");
    assert_eq!(
        detail,
        "· Showcase thread watch (8), Audience brief, X reply scout"
    );
}

#[test]
fn attention_live_message_and_bot_boundaries_never_collapse_across() {
    let (mut view, _, _) = surface();
    let bot_a = BotId::mint();
    let bot_b = BotId::mint();
    let r = Uuid::new_v4();
    let chat = ChatId::new();

    let mut msg = crate::managed::tests::message(10, Uuid::new_v4());
    msg.sender = "person:test".into();
    view.managed.as_mut().unwrap().ingest(msg);
    view.transcript = Some(view.managed.as_ref().unwrap().transcript());
    view.rebuild_messages(640.0);

    let mut items = Vec::new();
    let mut refs = HashMap::new();
    let mut add = |bot: BotId, seq: u64, status: Status| -> Uuid {
        let (card, mut sum) = routine_card(bot, "Scout", r, "Showcase thread watch", seq, chat);
        sum.status = status;
        let id = card.id;
        refs.insert(id, sum);
        items.push(card);
        id
    };

    // Before message (seq < 10): 2 done -> NeedsYou -> Failed -> Working -> 2 done (other bot)
    add(bot_a, 1, Status::Replied);
    add(bot_a, 2, Status::Replied);
    let needs = add(bot_a, 3, Status::NeedsYou);
    let failed = add(bot_a, 4, Status::Failed);
    let working = add(bot_a, 5, Status::Working);
    add(bot_b, 6, Status::Replied);
    add(bot_b, 7, Status::Replied);
    // After message (seq > 10): 2 done from bot_a (must not merge with seq 1..2)
    add(bot_a, 11, Status::Replied);
    add(bot_a, 12, Status::Replied);

    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items,
        references: Batch {
            items: refs,
            ..Default::default()
        },
        ..Default::default()
    });
    view.rebuild_managed_navigation(640.0);

    let rows = &view.navigation().rows;
    assert_eq!(rows.len(), 6);
    // Group 1: bot_a seq 1..2 (single routine copy)
    let g1 = rows[0].routine_group.as_ref().unwrap();
    assert_eq!(g1.runs.len(), 2);
    assert_eq!(g1.collapsed_copy().0, "Showcase thread watch");
    assert!(g1.collapsed_copy().1.contains("2 runs done"));
    // Surfaced attention & live rows stay standalone.
    assert_eq!(rows[1].id, needs);
    assert!(rows[1].routine_group.is_none());
    assert_eq!(rows[2].id, failed);
    assert!(rows[2].routine_group.is_none());
    assert_eq!(rows[3].id, working);
    assert!(rows[3].routine_group.is_none());
    // Group 2: bot_b seq 6..7
    let g2 = rows[4].routine_group.as_ref().unwrap();
    assert_eq!(g2.bot, bot_b);
    assert_eq!(g2.runs.len(), 2);
    // Group 3: bot_a after message seq 11..12
    let g3 = rows[5].routine_group.as_ref().unwrap();
    assert_eq!(g3.bot, bot_a);
    assert_eq!(g3.runs.len(), 2);
    assert_ne!(rows[0].before, rows[5].before);
}

#[test]
fn pointer_and_keyboard_expand_paginate_open_run_and_collapse_without_overflow() {
    let (mut view, _, _) = surface();
    let bot = BotId::mint();
    let r1 = Uuid::new_v4();
    let r2 = Uuid::new_v4();
    let mut items = Vec::new();
    let mut refs = HashMap::new();
    let mut chats = Vec::new();

    for i in 0..7u64 {
        let chat = ChatId::new();
        chats.push(chat);
        let (rid, name) = if i == 0 {
            (r1, "Audience brief")
        } else {
            (r2, "Showcase thread watch")
        };
        let (card, sum) = routine_card(bot, "Audience Finder", rid, name, i + 1, chat);
        refs.insert(card.id, sum);
        items.push(card);
    }

    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items,
        references: Batch {
            items: refs,
            ..Default::default()
        },
        ..Default::default()
    });
    let area = Rect::new(0.0, 0.0, 560.0, 600.0);
    view.conversation_hit_rect = area;
    view.message_width = area.w;
    view.rebuild_managed_navigation(area.w);
    view.place_managed_navigation(None, 0.0);

    // Clicking empty margin beside the centered pill does not toggle it.
    let collapsed_rect = view.navigation().rows[0].rect(area, 0.0);
    let collapsed_group = view.navigation().rows[0]
        .routine_group
        .as_ref()
        .unwrap()
        .clone();
    for width in [180.0, 420.0, 1000.0] {
        let tree = group_tree(&collapsed_group, &mut view.engine, &view.bot_faces, width);
        let frame = questions::elements::layout(
            &tree,
            Rect::new(0.0, 0.0, width, f32::from(u16::MAX)),
            FrameCx::root(),
        );
        assert!(
            frame.diagnostics.is_empty(),
            "collapsed group at width {width} had diagnostics: {:?}",
            frame.diagnostics
        );
        assert!(!frame.nodes.iter().any(|n| n.overflow));
    }
    assert!(
        view.managed_navigation_press(
            collapsed_rect.x + 2.0,
            collapsed_rect.y + collapsed_rect.h * 0.5
        )
        .is_none()
    );
    assert!(
        !view.navigation().rows[0]
            .routine_group
            .as_ref()
            .unwrap()
            .expanded
    );

    // Hovering from margin into the pill reports a hover change for repaint.
    let pill_mid = (
        collapsed_rect.x + collapsed_rect.w * 0.5,
        collapsed_rect.y + collapsed_rect.h * 0.5,
    );
    assert!(view.managed_navigation_hover_changed(
        (collapsed_rect.x + 2.0, pill_mid.1),
        pill_mid,
        false
    ));

    // Clicking the pill expands to INITIAL_VISIBLE (5) with "Show 2 more runs".
    assert_eq!(
        view.managed_navigation_press(pill_mid.0, pill_mid.1),
        Some(true)
    );
    let expanded_row = &view.navigation().rows[0];
    let group = expanded_row.routine_group.as_ref().unwrap().clone();
    assert!(group.expanded);
    assert_eq!(group.visible_count(), INITIAL_VISIBLE);
    assert_eq!(group.more_label(), "Show 2 more runs");
    assert!(expanded_row.height > collapsed_rect.h);

    // Every width (narrow, medium, wide) lays out cleanly with zero diagnostics.
    for width in [180.0, 420.0, 1000.0] {
        let tree = group_tree(&group, &mut view.engine, &view.bot_faces, width);
        let frame = questions::elements::layout(
            &tree,
            Rect::new(0.0, 0.0, width, f32::from(u16::MAX)),
            FrameCx::root(),
        );
        assert!(
            frame.diagnostics.is_empty(),
            "expanded group at width {width} had diagnostics: {:?}",
            frame.diagnostics
        );
        assert!(!frame.nodes.iter().any(|n| n.overflow));
    }

    // Click "Show 2 more runs" via its laid-out hit rect.
    let expanded_rect = view.navigation().rows[0].rect(area, 0.0);
    let expanded_group = view.navigation().rows[0]
        .routine_group
        .as_ref()
        .unwrap()
        .clone();
    let tree = group_tree(
        &expanded_group,
        &mut view.engine,
        &view.bot_faces,
        expanded_rect.w,
    );
    let frame = questions::elements::layout(&tree, expanded_rect, FrameCx::root());
    let more_rect = frame
        .node(group_more_key(view.navigation().rows[0].id))
        .unwrap()
        .rect;
    assert_eq!(
        view.managed_navigation_press(
            more_rect.x + more_rect.w * 0.5,
            more_rect.y + more_rect.h * 0.5
        ),
        Some(true)
    );
    assert_eq!(
        view.navigation().rows[0]
            .routine_group
            .as_ref()
            .unwrap()
            .visible_count(),
        7
    );
    assert!(
        !view.navigation().rows[0]
            .routine_group
            .as_ref()
            .unwrap()
            .has_more()
    );

    // Clicking run #6 opens its exact thread.
    let full_rect = view.navigation().rows[0].rect(area, 0.0);
    let full_group = view.navigation().rows[0]
        .routine_group
        .as_ref()
        .unwrap()
        .clone();
    let full_tree = group_tree(&full_group, &mut view.engine, &view.bot_faces, full_rect.w);
    let full_frame = questions::elements::layout(&full_tree, full_rect, FrameCx::root());
    let sixth_rect = full_frame
        .node(run_key(full_group.runs[5].card_id))
        .unwrap()
        .rect;
    assert_eq!(
        view.managed_navigation_press(
            sixth_rect.x + sixth_rect.w * 0.5,
            sixth_rect.y + sixth_rect.h * 0.5
        ),
        Some(true)
    );
    assert_eq!(view.take_open_bot_conversation().unwrap().2, chats[5]);

    // Keyboard: Tab steps through header + runs; Enter on header collapses.
    assert!(view.focus_managed_navigation(false));
    assert_eq!(view.navigation().target_cursor, 0);
    assert_eq!(
        view.managed_navigation_key(
            &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Tab),
            ModifiersState::empty()
        ),
        Some(true)
    );
    assert_eq!(view.navigation().target_cursor, 1);
    assert_eq!(
        view.managed_navigation_key(
            &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
            ModifiersState::empty()
        ),
        Some(true)
    );
    assert_eq!(view.take_open_bot_conversation().unwrap().2, chats[0]);
    assert_eq!(
        view.managed_navigation_key(
            &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Tab),
            ModifiersState::SHIFT
        ),
        Some(true)
    );
    assert_eq!(view.navigation().target_cursor, 0);
    assert_eq!(
        view.managed_navigation_key(
            &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
            ModifiersState::empty()
        ),
        Some(true)
    );
    assert!(
        !view.navigation().rows[0]
            .routine_group
            .as_ref()
            .unwrap()
            .expanded
    );
}

#[test]
fn eight_languages_have_nonempty_routine_timeline_group_copy() {
    let bot = BotId::mint();
    let chat = ChatId::new();
    let r1 = Uuid::new_v4();
    let r2 = Uuid::new_v4();
    for lang in koru_i18n::Lang::ALL {
        let mut runs = Vec::new();
        for i in 0..6u64 {
            let (card, sum) = routine_card(
                bot,
                "Scout",
                if i == 0 { r1 } else { r2 },
                if i == 0 { "Brief" } else { "Watch" },
                i + 1,
                chat,
            );
            runs.push(collapsible_run(&card, Some(&sum), lang, 1_700_000_900_000).unwrap());
        }
        let group = Group {
            id: runs[0].card_id,
            bot,
            bot_name: "Scout".into(),
            runs,
            expanded: true,
            visible_limit: INITIAL_VISIBLE,
            lang,
        };
        let (lead, detail) = group.collapsed_copy();
        assert!(!lead.is_empty(), "{lang:?}");
        assert!(!detail.is_empty(), "{lang:?}");
        assert!(!group.more_label().is_empty(), "{lang:?}");
        assert!(
            !t(lang, Words::BotsRoutineTimelineCollapse).is_empty(),
            "{lang:?}"
        );
    }
}
