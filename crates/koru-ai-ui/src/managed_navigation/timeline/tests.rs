// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::managed_surface::tests::surface;
use koru_ai_core::bots::BotId;
use koru_ai_core::bots::references::ReferenceOrigin;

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
    let at_ms = 1_700_000_000_000 + (sequence as i64) * 60_000;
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
            at_ms,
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
        newest_reply: None,
        artifact_count: 0,
        primary_artifact: None,
        title: title.into(),
        participants: Vec::new(),
        origin: None,
        link_state: None,
        updated_at_ms: at_ms,
    };
    (card, summary)
}

fn message_card(
    bot: BotId,
    bot_name: &str,
    title: &str,
    sequence: u64,
    status: Status,
) -> (wire::Card, ReferenceSummary) {
    let thread = ChatId::new();
    let at_ms = 1_700_000_000_000 + (sequence as i64) * 60_000;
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
        messages: 4,
        outputs: 0,
        state: "active".into(),
        dispatches: Vec::new(),
        routine: None,
    };
    let summary = ReferenceSummary {
        target: ReferenceTarget::Conversation { thread },
        status,
        duration_ms: Some(45_000),
        reply: (status == Status::Replied).then(Uuid::new_v4),
        newest_reply: None,
        artifact_count: 0,
        primary_artifact: None,
        title: title.into(),
        participants: Vec::new(),
        origin: None,
        link_state: None,
        updated_at_ms: at_ms,
    };
    (card, summary)
}

fn assigned_card(
    bot: BotId,
    bot_name: &str,
    origin_title: &str,
    sequence: u64,
    status: Status,
) -> (wire::Card, ReferenceSummary) {
    let (card, mut summary) = message_card(bot, bot_name, origin_title, sequence, status);
    summary.origin = Some(ReferenceOrigin {
        entity_kind: "document".into(),
        workspace_id: Uuid::new_v4(),
        document_id: Some(Uuid::new_v4()),
        node_id: None,
        title_snapshot: origin_title.into(),
    });
    (card, summary)
}

fn document_card(title: &str, sequence: u64) -> wire::Card {
    wire::Card {
        id: Uuid::new_v4(),
        sequence,
        message: Uuid::new_v4(),
        kind: "page".into(),
        title: title.into(),
        thread: None,
        bot: None,
        bot_name: String::new(),
        workspace: None,
        document: Some(DocumentId::new()),
        messages: 0,
        outputs: 0,
        state: String::new(),
        dispatches: Vec::new(),
        routine: None,
    }
}

#[test]
fn opening_a_paged_routine_history_never_paints_an_empty_chat() {
    let (mut view, _, _) = surface();
    view.set_viewport(Rect::new(0., 56., 400., 556.));
    let bot = BotId::mint();
    let routine = Uuid::new_v4();
    let thread = ChatId::new();
    let page = |sequence, after, next| {
        let (card, summary) =
            routine_card(bot, "Claudio", routine, "Random question", sequence, thread);
        let mut page = Page {
            after,
            next,
            ..Default::default()
        };
        page.references.items.insert(card.id, summary);
        page.items.push(card);
        page
    };
    let cursor = Some(Uuid::new_v4());
    view.managed.as_mut().unwrap().navigation = State::new(page(1, None, cursor));
    view.messages_dirty = true;
    view.draw_with_caret_phase(&mut Scene::new(), Affine::IDENTITY, false);
    assert_eq!(view.transcript_is_empty(), None);
    assert!(view.loading_conversation());
    assert_eq!(view.composer_hit_rect.h, 0.);
    assert!(
        view.managed
            .as_mut()
            .unwrap()
            .navigation
            .ingest(page(2, cursor, None))
    );
    view.messages_dirty = true;
    view.draw_with_caret_phase(&mut Scene::new(), Affine::IDENTITY, false);
    assert!(!view.loading_conversation());
    assert_eq!(view.transcript_is_empty(), Some(false));
    assert!(view.navigation().rows[0].timeline_group.is_some());
    assert!(view.composer_hit_rect.h > 0.);
    assert!(
        !view
            .managed
            .as_mut()
            .unwrap()
            .navigation
            .ingest(page(1, None, cursor))
    );
    assert!(!view.loading_conversation());
}

#[test]
fn routine_only_history_uses_the_full_chat_on_the_first_frame() {
    let (mut view, _, _) = surface();
    view.set_viewport(Rect::new(0., 56., 400., 556.));
    let draw = |view: &mut ChatSurface| {
        view.draw_chat(&mut Scene::new(), Affine::IDENTITY, None, false);
    };
    draw(&mut view);
    assert!(view.greeting().is_some());
    let centered = view.composer_hit_rect.y;
    let bot = BotId::mint();
    let routine = Uuid::new_v4();
    let thread = ChatId::new();
    let mut page = Page::default();
    for sequence in 1..=2 {
        let (card, summary) =
            routine_card(bot, "Claudio", routine, "Random question", sequence, thread);
        page.references.items.insert(card.id, summary);
        page.items.push(card);
    }
    view.managed.as_mut().unwrap().navigation = State::new(page);
    view.messages_dirty = true;
    draw(&mut view);
    assert!(view.transcript.as_ref().unwrap().messages.is_empty());
    assert!(view.navigation().rows[0].timeline_group.is_some());
    assert_eq!(view.greeting(), None);
    assert_eq!(view.transcript_is_empty(), Some(false));
    let composer = view.composer_hit_rect;
    assert_eq!(
        composer.y + composer.h,
        view.viewport.y + view.viewport.h - COMPOSER_BOTTOM_MARGIN - view.composer_footer_h()
    );
    assert!(composer.y > centered);
    assert_eq!(
        view.composer_placeholder_key(),
        Words::AiComposerContinuePlaceholder
    );

    // A tall history must scroll to the bottom using the full height on
    // the very frame it replaces the greeting.
    view.managed.as_mut().unwrap().navigation = State::default();
    view.messages_dirty = true;
    draw(&mut view);
    assert!(view.greeting().is_some());
    assert_eq!(view.composer_hit_rect.y, centered);
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: (1..=24)
            .map(|n| message_card(bot, "Claudio", "Review", n, Status::Replied).0)
            .collect(),
        ..Default::default()
    });
    view.scroll_loaded_chat_to_bottom = true;
    view.messages_dirty = true;
    draw(&mut view);
    assert_eq!(view.greeting(), None);
    assert_eq!(view.composer_hit_rect.y, composer.y);
    assert!(view.conversation_scroll > 0.);
    assert_eq!(
        view.conversation_scroll,
        view.conversation_extent - view.conversation_hit_rect.h
    );
}

#[test]
fn routine_groups_reuse_layout_until_their_inputs_change() {
    let (mut view, _, _) = surface();
    let bot = BotId::mint();
    let routine = Uuid::new_v4();
    let thread = ChatId::new();
    let (items, mut summaries): (Vec<_>, Vec<_>) = (1..=12)
        .map(|n| routine_card(bot, "Claudio", routine, "Random question", n, thread))
        .unzip();
    // No observation stamp is available on the very first page.
    let references = read(&items, None, None, |targets| {
        assert_eq!(targets.len(), items.len());
        Some(summaries.clone())
    });
    assert!(!references.unchanged);
    view.managed.as_mut().unwrap().navigation = State::new(Page {
        items: items.clone(),
        references,
        ..Default::default()
    });
    let draw = |view: &mut ChatSurface| {
        view.draw_chat(&mut Scene::new(), Affine::IDENTITY, None, false);
    };
    let group = |view: &ChatSurface| view.navigation().rows[0].timeline_group.clone().unwrap();
    view.set_viewport(Rect::new(14., 56., 500., 500.));
    view.messages_dirty = true;
    draw(&mut view);
    let first = group(&view);
    assert_eq!(first.entries.len(), 12);
    let layout = first.layout.get().unwrap();
    let rect = view.navigation().rows[0].rect(view.conversation_hit_rect, view.conversation_scroll);
    let center = rect.centre();
    assert_eq!(layout.hit(rect, center), Some(group_toggle_key(first.id)));
    let shifted = Rect::new(rect.x, rect.y - 22., rect.w, rect.h);
    assert_eq!(
        layout.hit(shifted, (center.0, center.1 - 22.)),
        Some(group_toggle_key(first.id))
    );
    view.pointer = center;
    draw(&mut view);
    let nodes = layout.frame.borrow().nodes.as_ptr();
    for _ in 0..3 {
        draw(&mut view);
        assert!(std::rc::Rc::ptr_eq(&first, &group(&view)));
        assert_eq!(layout.frame.borrow().nodes.as_ptr(), nodes);
    }
    assert_eq!(
        layout.frame.borrow().cx.interaction.hot,
        Some(group_toggle_key(first.id))
    );
    view.set_viewport(Rect::new(14., 56., 320., 500.));
    draw(&mut view);
    let narrow = group(&view);
    assert!(narrow.layout.get().unwrap().area.w < layout.area.w);
    view.toggle_timeline_group(&narrow);
    let expanded = group(&view);
    assert!(expanded.expanded);
    draw(&mut view);
    assert!(std::rc::Rc::ptr_eq(&expanded, &group(&view)));

    // A newly active occurrence breaks the group even at the same width.
    summaries[6].status = Status::Working;
    let references = read(&items, None, Some((Uuid::new_v4(), 1)), |_| {
        Some(summaries.clone())
    });
    assert!(view.navigation_mut().ingest(Page {
        items,
        references,
        ..Default::default()
    }));
    view.messages_dirty = true;
    draw(&mut view);
    assert_eq!(view.navigation().rows.len(), 3);
    assert_eq!(group(&view).entries.len(), 6);
    assert!(view.navigation().rows[1].timeline_group.is_none());
}

#[test]
fn unified_quiet_gap_collapses_mixed_messages_and_routines_into_one_pill() {
    let (mut view, _, _) = surface();
    let growth = BotId::mint();
    let webdev = BotId::mint();
    let save_routine = Uuid::new_v4();
    let save_chat = ChatId::new();

    let mut items = Vec::new();
    let mut refs = HashMap::new();
    let mut seq = 1u64;

    // 7 Growth messages -> 3 Save WebDev state routine runs -> 8 Growth messages
    for _ in 0..7 {
        let (card, sum) = message_card(growth, "Growth", "Growth, WebDev", seq, Status::Replied);
        refs.insert(card.id, sum);
        items.push(card);
        seq += 1;
    }
    for _ in 0..3 {
        let (card, sum) = routine_card(
            webdev,
            "WebDev",
            save_routine,
            "Save WebDev state",
            seq,
            save_chat,
        );
        refs.insert(card.id, sum);
        items.push(card);
        seq += 1;
    }
    for _ in 0..8 {
        let (card, sum) = message_card(growth, "Growth", "Growth, WebDev", seq, Status::Replied);
        refs.insert(card.id, sum);
        items.push(card);
        seq += 1;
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
        1,
        "all 18 quiet events in one gap fold into a single pill"
    );
    let group = rows[0]
        .timeline_group
        .as_ref()
        .expect("unified timeline group");
    assert_eq!(group.entries.len(), 18);
    assert!(group.is_mixed_kinds());
    assert!(group.has_multiple_bots());
    assert_eq!(
        group.filter_options(),
        vec![
            (GroupFilter::All, 18),
            (GroupFilter::Messages, 15),
            (GroupFilter::Routines, 3),
        ]
    );
    let (lead, detail) = group.collapsed_copy();
    assert_eq!(lead, "15 messages, 3 routine runs");
    assert!(
        detail.starts_with("· Growth, Save WebDev state · "),
        "got: {detail}"
    );
}

#[test]
fn progressive_pill_copy_matches_every_group_composition() {
    let growth = BotId::mint();
    let signals = BotId::mint();
    let webdev = BotId::mint();
    let r1 = Uuid::new_v4();
    let r2 = Uuid::new_v4();
    let chat = ChatId::new();
    let now = 1_700_086_400_000;

    // 1. Single-bot messages only -> "Growth" / "· 15 messages · ..."
    let mut single_bot_msgs = Vec::new();
    for i in 1..=15 {
        let (c, s) = message_card(growth, "Growth", "Growth, WebDev", i, Status::Replied);
        single_bot_msgs.push(collapsible_entry(&c, Some(&s), koru_i18n::Lang::En, now).unwrap());
    }
    let g_single_msg = Group {
        layout: Default::default(),
        id: single_bot_msgs[0].card_id,
        bot: growth,
        bot_name: "Growth".into(),
        entries: single_bot_msgs,
        expanded: false,
        visible_limit: INITIAL_VISIBLE,
        filter: GroupFilter::All,
        lang: koru_i18n::Lang::En,
    };
    let (lead, detail) = g_single_msg.collapsed_copy();
    assert_eq!(lead, "Growth");
    assert!(detail.starts_with("· 15 messages · "), "got: {detail}");
    assert!(!g_single_msg.is_mixed_kinds());
    assert!(!g_single_msg.has_multiple_bots());

    // 2. Multi-bot messages only -> "15 messages" / "· Growth (12), Signals (3) · ..."
    let mut multi_bot_msgs = Vec::new();
    for i in 1..=12 {
        let (c, s) = message_card(growth, "Growth", "Growth, WebDev", i, Status::Replied);
        multi_bot_msgs.push(collapsible_entry(&c, Some(&s), koru_i18n::Lang::En, now).unwrap());
    }
    for i in 13..=15 {
        let (c, s) = message_card(signals, "Signals", "Signals, WebDev", i, Status::Replied);
        multi_bot_msgs.push(collapsible_entry(&c, Some(&s), koru_i18n::Lang::En, now).unwrap());
    }
    let g_multi_msg = Group {
        layout: Default::default(),
        id: multi_bot_msgs[0].card_id,
        bot: growth,
        bot_name: "Growth".into(),
        entries: multi_bot_msgs,
        expanded: false,
        visible_limit: INITIAL_VISIBLE,
        filter: GroupFilter::All,
        lang: koru_i18n::Lang::En,
    };
    let (lead, detail) = g_multi_msg.collapsed_copy();
    assert_eq!(lead, "15 messages");
    assert!(
        detail.starts_with("· Growth (12), Signals (3) · "),
        "got: {detail}"
    );
    assert!(g_multi_msg.has_multiple_bots());
    assert!(!g_multi_msg.is_mixed_kinds());

    // 3. Mixed multi-source -> includes counts and +N overflow
    let mut mixed = Vec::new();
    for i in 1..=12 {
        let (c, s) = message_card(growth, "Growth", "Growth, WebDev", i, Status::Replied);
        mixed.push(collapsible_entry(&c, Some(&s), koru_i18n::Lang::En, now).unwrap());
    }
    for i in 13..=15 {
        let (c, s) = message_card(signals, "Signals", "Signals, WebDev", i, Status::Replied);
        mixed.push(collapsible_entry(&c, Some(&s), koru_i18n::Lang::En, now).unwrap());
    }
    for i in 16..=18 {
        let (c, s) = routine_card(webdev, "WebDev", r1, "Save WebDev state", i, chat);
        mixed.push(collapsible_entry(&c, Some(&s), koru_i18n::Lang::En, now).unwrap());
    }
    let (c, s) = routine_card(webdev, "WebDev", r2, "Health check", 19, chat);
    mixed.push(collapsible_entry(&c, Some(&s), koru_i18n::Lang::En, now).unwrap());
    let g_mixed = Group {
        layout: Default::default(),
        id: mixed[0].card_id,
        bot: growth,
        bot_name: "Growth".into(),
        entries: mixed,
        expanded: false,
        visible_limit: INITIAL_VISIBLE,
        filter: GroupFilter::All,
        lang: koru_i18n::Lang::En,
    };
    let (lead, detail) = g_mixed.collapsed_copy();
    assert_eq!(lead, "15 messages, 4 routine runs");
    assert!(
        detail.starts_with("· Growth (12), Signals (3), Save WebDev state (3) +1 · "),
        "got: {detail}"
    );

    // 4. Assigned threads fold cleanly with routines and on their own.
    let mut assigned = Vec::new();
    for (i, name) in ["Q4 Pricing", "Spec Review"].into_iter().enumerate() {
        let (c, s) = assigned_card(webdev, "WebDev", name, i as u64 + 1, Status::Replied);
        assigned.push(collapsible_entry(&c, Some(&s), koru_i18n::Lang::En, now).unwrap());
    }
    let g_assigned = Group {
        layout: Default::default(),
        id: assigned[0].card_id,
        bot: webdev,
        bot_name: "WebDev".into(),
        entries: assigned,
        expanded: false,
        visible_limit: INITIAL_VISIBLE,
        filter: GroupFilter::All,
        lang: koru_i18n::Lang::En,
    };
    let (lead, detail) = g_assigned.collapsed_copy();
    assert_eq!(lead, "2 assigned");
    assert!(
        detail.starts_with("· Q4 Pricing, Spec Review · "),
        "got: {detail}"
    );
}

#[test]
fn attention_live_message_document_and_unloaded_boundaries_never_collapse_across() {
    let (mut view, _, _) = surface();
    let bot_a = BotId::mint();
    let bot_b = BotId::mint();
    let r = Uuid::new_v4();
    let chat = ChatId::new();

    let mut msg = crate::managed::tests::message(20, Uuid::new_v4());
    msg.sender = "person:test".into();
    view.managed.as_mut().unwrap().ingest(msg);
    view.transcript = Some(view.managed.as_ref().unwrap().transcript());
    view.rebuild_messages(640.0);

    let mut items = Vec::new();
    let mut refs = HashMap::new();
    let push_routine = |items: &mut Vec<wire::Card>,
                        refs: &mut HashMap<Uuid, ReferenceSummary>,
                        bot: BotId,
                        seq: u64,
                        status: Status|
     -> Uuid {
        let (card, mut sum) = routine_card(bot, "Scout", r, "Showcase thread watch", seq, chat);
        sum.status = status;
        let id = card.id;
        refs.insert(id, sum);
        items.push(card);
        id
    };
    let push_msg = |items: &mut Vec<wire::Card>,
                    refs: &mut HashMap<Uuid, ReferenceSummary>,
                    bot: BotId,
                    name: &str,
                    seq: u64,
                    status: Status|
     -> Uuid {
        let (card, sum) = message_card(bot, name, "Growth, WebDev", seq, status);
        let id = card.id;
        refs.insert(id, sum);
        items.push(card);
        id
    };

    // Streak 1 (seq 1..2): 1 routine + 1 Idle message -> folds together into 1 group.
    push_routine(&mut items, &mut refs, bot_a, 1, Status::Replied);
    push_msg(&mut items, &mut refs, bot_b, "Growth", 2, Status::Idle);
    // Attention / live / unloaded rows stay surfaced outside folds.
    let needs = push_msg(&mut items, &mut refs, bot_b, "Growth", 3, Status::NeedsYou);
    let failed = push_routine(&mut items, &mut refs, bot_a, 4, Status::Failed);
    let working = push_msg(&mut items, &mut refs, bot_b, "Growth", 5, Status::Working);
    let (unloaded_card, _) = message_card(bot_b, "Growth", "Growth, WebDev", 6, Status::Replied);
    let unloaded = unloaded_card.id;
    items.push(unloaded_card);
    // Streak 2 (seq 7..8): 2 messages before a Document tile.
    push_msg(&mut items, &mut refs, bot_b, "Growth", 7, Status::Replied);
    push_msg(&mut items, &mut refs, bot_b, "Growth", 8, Status::Replied);
    // Document tile breaks the fold and stays visible.
    let doc = document_card("Q1 Growth Plan", 9);
    let doc_id = doc.id;
    items.push(doc);
    // Single quiet message after doc tile (before person message at seq 20) stays uncollapsed.
    let single_msg = push_msg(&mut items, &mut refs, bot_b, "Growth", 10, Status::Replied);
    // After person message (seq > 20): 2 messages fold into a fresh group.
    push_msg(&mut items, &mut refs, bot_b, "Growth", 21, Status::Replied);
    push_msg(&mut items, &mut refs, bot_b, "Growth", 22, Status::Replied);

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
    assert_eq!(rows.len(), 9);
    // 0: mixed streak (1 message + 1 routine)
    let g1 = rows[0].timeline_group.as_ref().unwrap();
    assert_eq!(g1.entries.len(), 2);
    assert_eq!(g1.collapsed_copy().0, "1 message, 1 routine run");
    // 1..=4: surfaced NeedsYou, Failed, Working, unloaded
    assert_eq!(rows[1].id, needs);
    assert!(rows[1].timeline_group.is_none());
    assert_eq!(rows[2].id, failed);
    assert!(rows[2].timeline_group.is_none());
    assert_eq!(rows[3].id, working);
    assert!(rows[3].timeline_group.is_none());
    assert_eq!(rows[4].id, unloaded);
    assert!(rows[4].timeline_group.is_none());
    // 5: streak before document tile
    let g2 = rows[5].timeline_group.as_ref().unwrap();
    assert_eq!(g2.entries.len(), 2);
    assert_eq!(g2.collapsed_copy().0, "Growth");
    // 6: document tile surfaced
    assert_eq!(rows[6].id, doc_id);
    assert!(rows[6].tile.is_some());
    // 7: single message stays uncollapsed and drops redundant "Growth › " prefix
    assert_eq!(rows[7].id, single_msg);
    assert!(rows[7].timeline_group.is_none());
    assert_eq!(rows[7].heading, "Growth, WebDev");
    // 8: fresh gap after person message
    let g3 = rows[8].timeline_group.as_ref().unwrap();
    assert_eq!(g3.entries.len(), 2);
    assert_ne!(rows[0].before, rows[8].before);
}

#[test]
fn single_row_describe_drops_repeated_bot_name_for_messages_only() {
    let growth = BotId::mint();
    let webdev = BotId::mint();
    let chat = ChatId::new();

    let (msg, msg_sum) = message_card(growth, "Growth", "Growth, WebDev", 1, Status::Replied);
    let (heading, body) = describe(&msg, Some(&msg_sum), koru_i18n::Lang::En);
    assert_eq!(heading, "Growth, WebDev");
    assert!(body.starts_with("done"));

    let (empty_msg, empty_sum) = message_card(growth, "Growth", "", 2, Status::Replied);
    let (heading, _) = describe(&empty_msg, Some(&empty_sum), koru_i18n::Lang::En);
    assert_eq!(heading, "Growth");

    let (routine, routine_sum) = routine_card(
        webdev,
        "WebDev",
        Uuid::new_v4(),
        "Save WebDev state",
        3,
        chat,
    );
    let (heading, _) = describe(&routine, Some(&routine_sum), koru_i18n::Lang::En);
    assert_eq!(heading, "Routine › Save WebDev state");

    let (assigned, assigned_sum) =
        assigned_card(webdev, "WebDev", "Q4 Pricing Spec", 4, Status::Replied);
    let (heading, _) = describe(&assigned, Some(&assigned_sum), koru_i18n::Lang::En);
    assert_eq!(heading, "Assigned › Q4 Pricing Spec");
}

#[test]
fn pointer_and_keyboard_expand_filter_paginate_open_and_collapse_without_overflow() {
    let (mut view, _, _) = surface();
    let growth = BotId::mint();
    let webdev = BotId::mint();
    let save_routine = Uuid::new_v4();

    let mut items = Vec::new();
    let mut refs = HashMap::new();
    let mut msg_chats = Vec::new();
    let mut routine_chats = Vec::new();

    // 7 Growth messages + 3 Save WebDev state routine runs = 10 mixed entries
    for i in 1..=7u64 {
        let (card, sum) = message_card(growth, "Growth", "Growth, WebDev", i, Status::Replied);
        msg_chats.push(card.thread.unwrap());
        refs.insert(card.id, sum);
        items.push(card);
    }
    for i in 8..=10u64 {
        let chat = ChatId::new();
        routine_chats.push(chat);
        let (card, sum) =
            routine_card(webdev, "WebDev", save_routine, "Save WebDev state", i, chat);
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

    // Collapsed group lays out cleanly across narrow, medium, and wide viewports.
    let collapsed_rect = view.navigation().rows[0].rect(area, 0.0);
    let collapsed_group = view.navigation().rows[0]
        .timeline_group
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

    // Margin click does not expand; hover into pill reports change.
    assert!(
        view.managed_navigation_press(
            collapsed_rect.x + 2.0,
            collapsed_rect.y + collapsed_rect.h * 0.5
        )
        .is_none()
    );
    let pill_mid = (
        collapsed_rect.x + collapsed_rect.w * 0.5,
        collapsed_rect.y + collapsed_rect.h * 0.5,
    );
    assert!(view.managed_navigation_hover_changed(
        (collapsed_rect.x + 2.0, pill_mid.1),
        pill_mid,
        false
    ));

    // Clicking the pill expands to All (5 visible + "Show 5 more").
    assert_eq!(
        view.managed_navigation_press(pill_mid.0, pill_mid.1),
        Some(true)
    );
    let expanded_row = &view.navigation().rows[0];
    let group = expanded_row.timeline_group.as_ref().unwrap().clone();
    assert!(group.expanded);
    assert_eq!(group.active_filter(), GroupFilter::All);
    assert_eq!(group.visible_count(), INITIAL_VISIBLE);
    assert_eq!(group.more_label(), "Show 5 more");
    assert!(expanded_row.height > collapsed_rect.h);

    // Expanded mixed group (with wrapping filter bar) lays out with zero overflow at every width.
    for width in [180.0, 420.0, 1000.0] {
        let tree = group_tree(&group, &mut view.engine, &view.bot_faces, width);
        let frame = questions::elements::layout(
            &tree,
            Rect::new(0.0, 0.0, width, f32::from(u16::MAX)),
            FrameCx::root(),
        );
        assert!(
            frame.diagnostics.is_empty(),
            "expanded mixed group at width {width} had diagnostics: {:?}",
            frame.diagnostics
        );
        assert!(!frame.nodes.iter().any(|n| n.overflow));
    }

    // Click the "Routines · 3" filter chip -> shows only the 3 routine runs with no "Show more".
    let expanded_rect = view.navigation().rows[0].rect(area, 0.0);
    let tree = group_tree(&group, &mut view.engine, &view.bot_faces, expanded_rect.w);
    let frame = questions::elements::layout(&tree, expanded_rect, FrameCx::root());
    let routines_chip = frame
        .node(group_filter_key(group.id, GroupFilter::Routines))
        .unwrap()
        .rect;
    assert_eq!(
        view.managed_navigation_press(
            routines_chip.x + routines_chip.w * 0.5,
            routines_chip.y + routines_chip.h * 0.5
        ),
        Some(true)
    );
    let filtered = view.navigation().rows[0]
        .timeline_group
        .as_ref()
        .unwrap()
        .clone();
    assert_eq!(filtered.active_filter(), GroupFilter::Routines);
    assert_eq!(filtered.visible_count(), 3);
    assert!(!filtered.has_more());

    // Clicking the 2nd visible routine opens routine_chats[1].
    let filtered_rect = view.navigation().rows[0].rect(area, 0.0);
    let filtered_tree = group_tree(
        &filtered,
        &mut view.engine,
        &view.bot_faces,
        filtered_rect.w,
    );
    let filtered_frame =
        questions::elements::layout(&filtered_tree, filtered_rect, FrameCx::root());
    let second_routine = filtered_frame
        .node(entry_key(filtered.visible_entries()[1].card_id))
        .unwrap()
        .rect;
    assert_eq!(
        view.managed_navigation_press(
            second_routine.x + second_routine.w * 0.5,
            second_routine.y + second_routine.h * 0.5
        ),
        Some(true)
    );
    assert_eq!(
        view.take_open_bot_conversation().unwrap().2,
        routine_chats[1]
    );

    // Click the "Messages · 7" filter chip -> 5 visible + "Show 2 more messages", then paginate.
    let msgs_chip = filtered_frame
        .node(group_filter_key(filtered.id, GroupFilter::Messages))
        .unwrap()
        .rect;
    assert_eq!(
        view.managed_navigation_press(
            msgs_chip.x + msgs_chip.w * 0.5,
            msgs_chip.y + msgs_chip.h * 0.5
        ),
        Some(true)
    );
    let msg_group = view.navigation().rows[0]
        .timeline_group
        .as_ref()
        .unwrap()
        .clone();
    assert_eq!(msg_group.active_filter(), GroupFilter::Messages);
    assert_eq!(msg_group.visible_count(), 5);
    assert_eq!(msg_group.more_label(), "Show 2 more messages");

    let msg_rect = view.navigation().rows[0].rect(area, 0.0);
    let msg_tree = group_tree(&msg_group, &mut view.engine, &view.bot_faces, msg_rect.w);
    let msg_frame = questions::elements::layout(&msg_tree, msg_rect, FrameCx::root());
    let more_rect = msg_frame.node(group_more_key(msg_group.id)).unwrap().rect;
    assert_eq!(
        view.managed_navigation_press(
            more_rect.x + more_rect.w * 0.5,
            more_rect.y + more_rect.h * 0.5
        ),
        Some(true)
    );
    let full_msgs = view.navigation().rows[0]
        .timeline_group
        .as_ref()
        .unwrap()
        .clone();
    assert_eq!(full_msgs.visible_count(), 7);
    assert!(!full_msgs.has_more());

    // Keyboard: Tab from header (0) -> All filter (1) -> Enter switches back to All;
    // Tab past Messages (2) and Routines (3) to first row (4) -> Enter opens msg_chats[0];
    // Shift+Tab back to header (0) -> Enter collapses.
    assert!(view.focus_managed_navigation(false));
    assert_eq!(view.navigation().target_cursor, 0);
    let tab = winit::keyboard::Key::Named(winit::keyboard::NamedKey::Tab);
    let enter = winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter);
    assert_eq!(
        view.managed_navigation_key(&tab, ModifiersState::empty()),
        Some(true)
    );
    assert_eq!(view.navigation().target_cursor, 1);
    assert_eq!(
        view.managed_navigation_key(&enter, ModifiersState::empty()),
        Some(true)
    );
    assert_eq!(
        view.navigation().rows[0]
            .timeline_group
            .as_ref()
            .unwrap()
            .active_filter(),
        GroupFilter::All
    );
    for _ in 0..3 {
        assert_eq!(
            view.managed_navigation_key(&tab, ModifiersState::empty()),
            Some(true)
        );
    }
    assert_eq!(view.navigation().target_cursor, 4);
    assert_eq!(
        view.managed_navigation_key(&enter, ModifiersState::empty()),
        Some(true)
    );
    assert_eq!(view.take_open_bot_conversation().unwrap().2, msg_chats[0]);

    for _ in 0..4 {
        assert_eq!(
            view.managed_navigation_key(&tab, ModifiersState::SHIFT),
            Some(true)
        );
    }
    assert_eq!(view.navigation().target_cursor, 0);
    assert_eq!(
        view.managed_navigation_key(&enter, ModifiersState::empty()),
        Some(true)
    );
    assert!(
        !view.navigation().rows[0]
            .timeline_group
            .as_ref()
            .unwrap()
            .expanded
    );
}

#[test]
fn eight_languages_have_nonempty_unified_timeline_group_copy() {
    let growth = BotId::mint();
    let webdev = BotId::mint();
    let chat = ChatId::new();
    let r1 = Uuid::new_v4();
    let r2 = Uuid::new_v4();
    let now = 1_700_086_400_000;
    for lang in koru_i18n::Lang::ALL {
        let mut entries = Vec::new();
        for i in 1..=6u64 {
            let (card, sum) = routine_card(
                webdev,
                "WebDev",
                if i == 1 { r1 } else { r2 },
                if i == 1 { "Brief" } else { "Watch" },
                i,
                chat,
            );
            entries.push(collapsible_entry(&card, Some(&sum), lang, now).unwrap());
        }
        for i in 7..=12u64 {
            let (card, sum) = message_card(growth, "Growth", "Growth, WebDev", i, Status::Replied);
            entries.push(collapsible_entry(&card, Some(&sum), lang, now).unwrap());
        }
        let (card, sum) = assigned_card(webdev, "WebDev", "Spec", 13, Status::Replied);
        entries.push(collapsible_entry(&card, Some(&sum), lang, now).unwrap());

        for filter in [
            GroupFilter::All,
            GroupFilter::Messages,
            GroupFilter::Routines,
            GroupFilter::Assigned,
        ] {
            let group = Group {
                layout: Default::default(),
                id: entries[0].card_id,
                bot: webdev,
                bot_name: "WebDev".into(),
                entries: entries.clone(),
                expanded: true,
                visible_limit: INITIAL_VISIBLE,
                filter,
                lang,
            };
            let (lead, detail) = group.collapsed_copy();
            assert!(!lead.is_empty(), "{lang:?} {filter:?}");
            assert!(!detail.is_empty(), "{lang:?} {filter:?}");
            if group.has_more() {
                assert!(!group.more_label().is_empty(), "{lang:?} {filter:?}");
            }
            for (f, count) in group.filter_options() {
                assert!(!f.label(count, lang).is_empty(), "{lang:?} {f:?}");
            }
        }
        assert!(
            !t(lang, Words::BotsRoutineTimelineCollapse).is_empty(),
            "{lang:?}"
        );
    }
}

#[test]
fn collapsed_pill_preserves_amber_missed_badge_without_overflow() {
    let (mut view, _, _) = surface();
    let growth = BotId::mint();
    let webdev = BotId::mint();
    let routine = Uuid::new_v4();
    let chat = ChatId::new();
    let now = 1_700_086_400_000;

    let (m_card, m_sum) = message_card(growth, "Growth", "Growth, WebDev", 1, Status::Replied);
    let (r1_card, mut r1_sum) =
        routine_card(webdev, "WebDev", routine, "Save WebDev state", 2, chat);
    r1_sum.status = Status::Missed;
    let (r2_card, mut r2_sum) =
        routine_card(webdev, "WebDev", routine, "Save WebDev state", 3, chat);
    r2_sum.status = Status::Missed;

    let entries = vec![
        collapsible_entry(&m_card, Some(&m_sum), koru_i18n::Lang::En, now).unwrap(),
        collapsible_entry(&r1_card, Some(&r1_sum), koru_i18n::Lang::En, now).unwrap(),
        collapsible_entry(&r2_card, Some(&r2_sum), koru_i18n::Lang::En, now).unwrap(),
    ];
    let group = Group {
        layout: Default::default(),
        id: entries[0].card_id,
        bot: growth,
        bot_name: "Growth".into(),
        entries,
        expanded: false,
        visible_limit: INITIAL_VISIBLE,
        filter: GroupFilter::All,
        lang: koru_i18n::Lang::En,
    };

    for width in [180.0, 420.0, 1000.0] {
        let tree = group_tree(&group, &mut view.engine, &view.bot_faces, width);
        let frame = questions::elements::layout(
            &tree,
            Rect::new(0.0, 0.0, width, f32::from(u16::MAX)),
            FrameCx::root(),
        );
        assert!(
            frame.diagnostics.is_empty(),
            "missed pill at width {width} had diagnostics: {:?}",
            frame.diagnostics
        );
        assert!(!frame.nodes.iter().any(|n| n.overflow));
        assert!(
            frame
                .nodes
                .iter()
                .any(|n| n.name == "Timeline group missed badge"),
            "expected missed badge at width {width}"
        );
    }
}
