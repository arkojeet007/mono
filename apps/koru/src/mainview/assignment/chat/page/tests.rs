// SPDX-License-Identifier: MPL-2.0

use super::super::tests::fixture;
use super::*;
use koru_ai_core::bots::threads::ReplyPosition;

#[test]
fn page_frame_tracks_the_page_not_the_window() {
    for rtl in [false, true] {
        let area = Rect::new(100., 20., 940., 724.);
        let reader = paint::layout(area, rtl, true, true).unwrap().chat.unwrap();
        assert_eq!(
            (reader.x, reader.y, reader.w, reader.h),
            (area.x, area.y, area.w, area.h)
        );
        let b = paint::layout(area, rtl, true, false).unwrap();
        let c = b.chat.unwrap();
        assert_eq!((c.w, c.h, b.bubble.w, b.bubble.h), (380., 580., 56., 56.));
        assert_eq!((c.x, c.y), (if rtl { 116. } else { 644. }, 72.));
        assert_eq!(
            (b.bubble.x, b.bubble.y),
            (if rtl { 116. } else { 968. }, 664.)
        );
        let narrow = Rect::new(86., 150., 719., 600.);
        let c = paint::layout(narrow, rtl, true, false)
            .unwrap()
            .chat
            .unwrap();
        assert_eq!((c.x, c.y, c.w, c.h), (86., 150., 719., 600.));
    }
}

use crate::mainview::{accessibility::Shell, harness::on_document};
use koru_dictation::{DictationAction, Transcript};
use koru_workspace::Workspace;
use koru_workspace_host::accessibility::{ViewSlot, WindowSlot};
use vello::{Scene, kurbo::Affine};
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

fn document() -> (
    MainView,
    Workspace,
    RosterBot,
    ReferenceSummary,
    Scope,
    DocumentId,
) {
    let (mut v, mut w) = on_document();
    let (bot, mut s) = fixture();
    let home = WorkspaceId::from_uuid(bot.home.as_uuid());
    let doc = DocumentId::new();
    v.pane_context = Some((vec![], koru_core::ProfileId::new(), vec![], Some(home)));
    let tab = v.tabs_mut().active_mut();
    tab.home = Some(home);
    tab.document = Some(doc);
    let origin = s.origin.as_mut().unwrap();
    origin.document_id = Some(doc.as_uuid());
    origin.node_id = None;
    origin.entity_kind = "document".into();
    let root = v.assignment_document_root(doc).unwrap();
    w.ws.insert_pill(
        root,
        0,
        &koru_core::attributes::bot_assignment(s.target.thread().as_uuid(), "Scout"),
    )
    .unwrap();
    let leaf = v.active_editing_leaf().unwrap();
    leaf.body_mut().rebuild(&w.ws);
    leaf.reflow();
    let scope = v.bots_scope(home).unwrap();
    (v, w, bot, s, scope, doc)
}

fn mount(
    v: &mut MainView,
    w: &mut Workspace,
    bot: &RosterBot,
    s: &ReferenceSummary,
    scope: Scope,
    doc: Option<DocumentId>,
) {
    v.sync_page_chat(Some(scope), doc, Some(std::slice::from_ref(s)));
    assert!(v.start_page_chat());
    assert!(!v.page_live(), "no private content before authorization");
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(
        tx.send(Ok(Resolved {
            summary: s.clone(),
            bot: Some(bot.clone()),
            room: None,
            held: None,
            names: Default::default(),
            accounts: vec![],
            revision: 1
        }))
        .is_ok()
    );
    v.assignment_slot.current.as_mut().unwrap().job = Some(rx);
    assert!(v.maintain_page_chat(&mut w.ws, Instant::now()));
    assert!(v.page_live());
}
fn type_page(v: &mut MainView, w: &mut Workspace, text: &str) {
    assert_eq!(
        v.page_key(
            &mut w.ws,
            &Input::Character(text.into()),
            Some(text),
            ModifiersState::empty()
        ),
        Some(true)
    );
}
fn paint(v: &mut MainView, w: &Workspace) -> Shell {
    v.draw_page_chat(
        &mut Scene::new(),
        w,
        &koru_draw::ImageCache::new(),
        Affine::IDENTITY,
        true,
        (0., 0.),
    );
    Shell {
        window: WindowSlot::from_raw(17),
        view: ViewSlot::from_raw(27),
        lang: Lang::En,
        viewport: v.viewport,
    }
}

#[test]
fn page_draft_is_independent_of_ai_and_follows_the_authorized_tab_loan() {
    let (mut v, mut w, bot, s, scope, doc) = document();
    let source = v.tabs().active();
    v.ai_panel = Panel::new(570., true);
    v.ai_focused = true;
    assert!(v.ai_chat.key(
        &Input::Character("ordinary".into()),
        Some("ordinary"),
        ModifiersState::empty()
    ));
    let ordinary = std::ptr::from_ref(v.ai_chat.as_ref());
    mount(&mut v, &mut w, &bot, &s, scope, Some(doc));
    let live = std::ptr::from_ref(v.page_surface().unwrap());
    type_page(&mut v, &mut w, "kept");
    let other = WorkspaceId::new();
    v.pane_context.as_mut().unwrap().3 = Some(other);
    assert!(!v.dismiss_stale_page_chat());
    assert_eq!(v.assignment_slot.page.owner.unwrap().scope, scope);
    assert!(v.page_has_focus());
    assert!(!v.open_assignment_here(&w.ws));
    assert_eq!(
        v.page_key(
            &mut w.ws,
            &Input::Named(NamedKey::Escape),
            None,
            ModifiersState::empty()
        ),
        Some(true)
    );
    assert!(!v.page_live());
    assert!(v.assignment_slot.gallery.split_focus.is_some());
    mount(&mut v, &mut w, &bot, &s, scope, Some(doc));
    assert_eq!(std::ptr::from_ref(v.page_surface().unwrap()), live);
    assert_eq!(
        v.page_surface().unwrap().composer_text_for_host_test(),
        "kept"
    );
    assert!(v.finish_page_chat(true, false));
    let full = v.tabs().active();
    let count = v.tabs().len();
    assert_eq!(
        std::ptr::from_ref(v.active_view().chat_view_mut().unwrap().dictation_surface()),
        live
    );
    assert!(v.select(source));
    mount(&mut v, &mut w, &bot, &s, scope, Some(doc));
    assert_eq!(std::ptr::from_ref(v.page_surface().unwrap()), live);
    type_page(&mut v, &mut w, "!");
    assert!(v.select(full));
    v.maintain_page_chat(&mut w.ws, Instant::now());
    assert!(!v.page_live());
    assert_eq!(v.tabs().len(), count);
    let chat = v.active_view().chat_view_mut().unwrap().dictation_surface();
    assert_eq!(std::ptr::from_ref(chat), live);
    assert_eq!(chat.composer_text_for_host_test(), "kept!");
    assert_eq!(std::ptr::from_ref(v.ai_chat.as_ref()), ordinary);
    assert_eq!(v.ai_chat.composer_text_for_host_test(), "ordinary");
    assert_eq!(v.ai_panel.full(), 570.);
}

#[test]
fn dictation_binds_to_one_page_visit_even_when_a_draft_survives() {
    let (mut v, mut w, bot, s, scope, doc) = document();
    mount(&mut v, &mut w, &bot, &s, scope, Some(doc));
    let visit = v.page_visit();
    assert!(v.dictate(&mut w.ws, &DictationAction::Begin { generation: 10 }));
    assert!(v.dictate(
        &mut w.ws,
        &DictationAction::Commit {
            generation: 10,
            text: Transcript::new("saved")
        }
    ));
    assert!(v.dictate(&mut w.ws, &DictationAction::Begin { generation: 11 }));
    assert!(v.dictate(
        &mut w.ws,
        &DictationAction::Update {
            generation: 11,
            text: Transcript::new("tentative")
        }
    ));
    assert!(v.poll_assignments(&w, Instant::now(), false, false));
    assert!(v.page_visible_reply().is_none() && !v.page_live() && !v.page_bubble_visible());
    mount(&mut v, &mut w, &bot, &s, scope, Some(doc));
    assert_ne!(v.page_visit(), visit);
    assert!(!v.dictate(
        &mut w.ws,
        &DictationAction::Commit {
            generation: 11,
            text: Transcript::new("late")
        }
    ));
    assert_eq!(
        v.page_surface().unwrap().composer_text_for_host_test(),
        "saved"
    );
    assert_eq!(v.ai_chat.composer_text_for_host_test(), "");
}

#[test]
fn origin_and_active_pill_both_required_even_after_rename_and_delayed_access() {
    let (mut v, mut w, _, mut s, scope, doc) = document();
    let mut copy = s.clone();
    copy.origin.as_mut().unwrap().document_id = Some(Uuid::new_v4());
    v.sync_page_chat(Some(scope), Some(doc), Some(&[copy]));
    assert!(!v.page_bubble_visible());
    s.link_state = Some(LinkState::Unlinked);
    v.sync_page_chat(Some(scope), Some(doc), Some(&[s.clone()]));
    assert!(!v.page_bubble_visible());
    s.link_state = Some(LinkState::Linked);
    s.origin.as_mut().unwrap().title_snapshot = "Old name".into();
    v.active_editing_leaf().unwrap().view_mut().scroll = 5000.;
    assert!(v.assignment_halves().is_empty());
    v.sync_page_chat(Some(scope), Some(doc), Some(&[s.clone(), s.clone()]));
    assert_eq!(v.assignment_slot.page.rows.len(), 1);
    assert!(v.start_page_chat());
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(tx.send(Err(Key::AssignDenied)).is_ok());
    v.assignment_slot.current.as_mut().unwrap().job = Some(rx);
    v.maintain_page_chat(&mut w.ws, Instant::now());
    assert!(!v.page_live());
    assert_eq!(
        v.assignment_slot.current.as_ref().unwrap().error,
        Some(Key::AssignmentPaneDenied)
    );
    assert!(v.finish_page_chat(false, true));
    assert!(v.start_page_chat());
    v.sync_page_chat(Some(scope), Some(doc), Some(&[]));
    assert!(!v.page_bubble_visible());
    assert!(v.page_visit().is_none());
    assert!(!v.start_page_chat());
}

#[test]
fn page_controls_follow_the_pill_then_bubble_and_reject_replaced_visits() {
    use accesskit::{Action, Role};
    let (mut v, mut w, bot, mut s, scope, doc) = document();
    s.title = "رحلة طويلة".repeat(100);
    v.set_viewport(1600., 900.);
    v.sync_page_chat(Some(scope), Some(doc), Some(&[s.clone()]));
    let cx = paint(&mut v, &w);
    assert_eq!(v.assignment_half_semantics(&cx).len(), 1);
    let before = v.page_semantics(&cx);
    assert_eq!(before.len(), 1);
    let bubble = before[0].occurrence;
    assert_eq!(v.page_action(bubble, Action::Focus), Some(true));
    assert_eq!(v.page_focus_node(&cx), Some(bubble));
    mount(&mut v, &mut w, &bot, &s, scope, Some(doc));
    paint(&mut v, &w);
    let open = v.page_semantics(&cx);
    assert_eq!(open.len(), 2);
    assert_eq!((open[0].role, open[1].role), (Role::Button, Role::Group));
    let composer = open[1].children.last().unwrap().occurrence;
    assert_eq!(v.page_focus_node(&cx), Some(composer));
    assert_eq!(v.page_action(bubble, Action::Click), Some(false));
    let button = open[1]
        .children
        .iter()
        .find(|n| n.actions.contains(&Action::Click))
        .unwrap()
        .occurrence;
    assert_eq!(v.page_action(button, Action::Focus), Some(true));
    assert_eq!(v.page_focus_node(&cx), Some(button));
    assert_eq!(v.page_action(composer, Action::Focus), Some(true));
    assert_eq!(v.page_focus_node(&cx), Some(composer));
    assert!(v.finish_page_chat(false, true));
    mount(&mut v, &mut w, &bot, &s, scope, Some(doc));
    paint(&mut v, &w);
    assert_eq!(v.page_action(button, Action::Click), Some(false));
    assert!(v.page_live());
}

#[test]
fn task_list_uses_each_projected_row_document_and_home_without_an_open_note() {
    use crate::panes::explore::rail::{Bucket, RailTarget};
    let (mut v, mut w, bot, mut s, scope, _) = document();
    assert!(v.open_tasks_tab(RailTarget::Bucket(Bucket::Today), false));
    v.pane_context.as_mut().unwrap().3 = Some(WorkspaceId::new());
    let thread = s.target.thread();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
    let node = NodeId::new();
    let document = koru_store_core::ids::DocumentId::new();
    let row = crate::tasks_view::TaskEntry::of(
        &koru_store_wire::tasks::TaskRow {
            workspace: bot.home,
            document,
            node: node.to_storage(),
            task: "task".into(),
            node_kind: "paragraph".into(),
            lifecycle: "open".into(),
            document_trashed: false,
            in_trash: false,
            breadcrumb: String::new(),
            title: "Ship".into(),
            attributes: vec![koru_store_wire::attributes::AttributeRowValue {
                id: koru_core::AttrId::new().to_storage(),
                role: koru_core::attributes::ROLE_BOT_ASSIGNMENT.to_owned(),
                kind: "text".into(),
                value: thread.as_uuid().to_string(),
                zone: None,
                label: Some("Scout".into()),
            }],
            bucket: None,
        },
        today,
        0,
    )
    .unwrap();
    let home = row.workspace;
    v.tabs_mut().active_mut().home = Some(home);
    let TabView::Tasks(page) = v.active_view() else {
        panic!()
    };
    page.seed_for_test(vec![row], today);
    let origin = s.origin.as_mut().unwrap();
    origin.node_id = Some(node.as_uuid());
    origin.entity_kind = "task".into();
    origin.document_id = Some(document.as_uuid());
    let mut copy = s.clone();
    copy.origin.as_mut().unwrap().workspace_id = Uuid::new_v4();
    v.sync_page_chat(Some(scope), None, Some(&[copy]));
    assert!(!v.page_bubble_visible());
    mount(&mut v, &mut w, &bot, &s, scope, None);
    assert_ne!(v.current_workspace(), Some(home));
    type_page(&mut v, &mut w, "task reply");
    let TabView::Tasks(page) = v.active_view() else {
        panic!()
    };
    page.seed_for_test(vec![], today);
    v.sync_page_chat(Some(scope), None, Some(&[s]));
    assert!(!v.page_bubble_visible());
    assert!(!v.page_live());
    assert_eq!(
        v.assignment_slot.drafts[&thread].composer_text_for_host_test(),
        "task reply"
    );
}

#[test]
fn removing_a_pill_retires_its_actions_while_a_summary_is_in_flight() {
    let (mut v, mut w, bot, s, scope, doc) = document();
    let thread = s.target.thread().as_uuid();
    let source = v.assignment_document_root(doc).unwrap();
    mount(&mut v, &mut w, &bot, &s, scope, Some(doc));
    let attr = v.assignment_halves()[0].attr;
    w.ws.remove_assignment(source, attr, thread).unwrap();
    v.active_editing_leaf().unwrap().body_mut().rebuild(&w.ws);
    assert!(v.recheck_page_sources());
    assert!(v.page_visible_reply().is_none());
    assert!(!v.page_live());
    v.sync_page_chat(Some(scope), Some(doc), Some(&[s]));
    assert!(!v.page_bubble_visible());
    assert!(!v.start_page_chat());
}

#[test]
fn an_external_open_uses_the_existing_page_editor() {
    let (mut v, mut w, bot, s, scope, doc) = document();
    mount(&mut v, &mut w, &bot, &s, scope, Some(doc));
    let live = std::ptr::from_ref(v.page_surface().unwrap());
    type_page(&mut v, &mut w, "via another entry");
    assert!(v.open_bot_conversation(bot, s.target.thread()));
    let current = v.active_view().chat_view_mut().unwrap().dictation_surface();
    assert_eq!(std::ptr::from_ref(current), live);
    assert_eq!(current.composer_text_for_host_test(), "via another entry");
}

#[test]
fn stale_save_order_restart_first_reply_and_room_publication_position() {
    use koru_chats_ui::ReplyBook;
    let (_, mut s) = fixture();
    let thread = s.target.thread();
    let mut first = ReplyBook::default();
    first.seen(thread, 0);
    let first = ReplyBook::parse(&first.to_storage());
    assert!(first.unread(thread, 1));
    let mut a = first.clone();
    a.seen(thread, 3);
    let mut b = first;
    b.seen(thread, 9);
    for (mut saved, last) in [(a.clone(), b.clone()), (b, a)] {
        saved.merge(ReplyBook::parse(&last.to_storage()));
        let restored = ReplyBook::parse(&saved.to_storage());
        assert!(!restored.unread(thread, 9));
        assert!(restored.unread(thread, 10));
    }
    let mut older = ReplyBook::parse("");
    older.observe(thread, 9);
    assert!(!older.unread(thread, 9));
    assert!(older.unread(thread, 10));

    // Neither ordered participant list, timestamps nor assigned task decides
    // which answer was published last. The engine's published position does.
    let mut other = s.participants[0].clone();
    other.bot_id = Uuid::new_v4();
    s.participants.push(other);
    s.status = ReferenceStatus::Replied;
    s.newest_reply = Some(ReplyPosition {
        id: Uuid::new_v4(),
        position: 9,
    });
    chat_status::reply_unread(thread, 9, true);
    let mut p = Page {
        rows: vec![s],
        ..Default::default()
    };
    p.project(true);
    assert!(p.bubble.is_none());
    p.rows[0].participants.reverse();
    p.rows[0].updated_at_ms -= 1;
    p.rows[0].newest_reply = Some(ReplyPosition {
        id: Uuid::new_v4(),
        position: 10,
    });
    p.project(true);
    assert!(p.bubble.unwrap().unread);
}

#[test]
fn two_windows_rank_by_published_position_independent_of_waiting_or_activity() {
    let (_, mut summary) = fixture();
    let thread = summary.target.thread();
    chat_status::reply_unread(thread, 0, false);
    summary.status = ReferenceStatus::NeedsYou;
    let mut windows = [Page::default(), Page::default()];
    for page in &mut windows {
        page.rows = vec![summary.clone()];
        page.project(true);
        let b = page.bubble.as_ref().unwrap();
        assert_eq!((b.waiting, b.unread), (1, false));
    }
    for position in [3, 4] {
        summary.newest_reply = Some(ReplyPosition {
            id: Uuid::new_v4(),
            position,
        });
        summary.status = ReferenceStatus::Working;
        for page in &mut windows {
            page.rows[0] = summary.clone();
            page.project(true);
            let b = page.bubble.as_ref().unwrap();
            assert!(b.working && b.unread);
            assert_eq!(b.waiting, 0);
        }
    }
    chat_status::reply_unread(thread, 3, true);
    for page in &mut windows {
        page.project(false);
        assert!(page.bubble.as_ref().unwrap().unread);
    }
    chat_status::reply_unread(thread, 4, true);
    chat_status::reply_unread(thread, 3, true);
    for page in &mut windows {
        page.project(false);
        assert!(!page.bubble.as_ref().unwrap().unread);
        page.rows[0].status = ReferenceStatus::Replied;
        page.rows[0].updated_at_ms += 1;
        page.project(true);
        assert!(page.bubble.is_none());
    }
}

#[test]
fn multiple_threads_have_a_local_picker_and_a_pill_bypasses_it() {
    use super::super::header::Control as Entry;
    use accesskit::Action;
    let (mut v, mut w, _, s, scope, doc) = document();
    let mut other = s.clone();
    let second = ChatId::new();
    other.target = ReferenceTarget::Conversation { thread: second };
    other.status = ReferenceStatus::NeedsYou;
    other.title = "Second".into();
    let root = v.assignment_document_root(doc).unwrap();
    w.ws.insert_pill(
        root,
        0,
        &koru_core::attributes::bot_assignment(second.as_uuid(), "Second"),
    )
    .unwrap();
    let leaf = v.active_editing_leaf().unwrap();
    leaf.body_mut().rebuild(&w.ws);
    leaf.reflow();
    v.sync_page_chat(
        Some(scope),
        Some(doc),
        Some(&[s.clone(), other.clone(), other.clone()]),
    );
    assert_eq!(v.assignment_slot.page.rows.len(), 2);
    assert_eq!(v.assignment_slot.page.bubble.as_ref().unwrap().waiting, 1);
    assert!(v.start_page_chat());
    let cx = paint(&mut v, &w);
    assert!(v.page_visit().is_none());
    let details = v.assignment_slot.current.as_ref().unwrap();
    assert_eq!(details.rooms.heading(), Key::PageThreads);
    assert_eq!(details.rooms.entry(0).unwrap().id, second.as_uuid());
    let pick = details
        .header
        .controls()
        .find(|(c, _)| *c == Entry::Pick(0))
        .unwrap()
        .1;
    let target = v
        .page_controls_semantics(&cx)
        .unwrap()
        .children
        .into_iter()
        .find(|n| n.bounds == Some(pick))
        .unwrap()
        .occurrence;
    other.status = ReferenceStatus::Replied;
    v.sync_page_chat(Some(scope), Some(doc), Some(&[s.clone(), other]));
    paint(&mut v, &w);
    assert!(
        !v.page_controls_action(target, Action::Click),
        "old row retired"
    );
    assert!(v.pick_page_thread(second));
    assert_eq!(v.assignment_slot.opening_thread(), Some(second));
    assert!(v.open_assignment_chat(s.target.thread()));
    assert_eq!(v.assignment_slot.opening_thread(), Some(s.target.thread()));
    assert!(v.close_assignment_chat());
}

#[test]
fn page_answer_removes_one_wait_from_the_page_and_the_right_desktop_bubble() {
    let _theme = crate::tests::lock_theme();
    for split in [false, true] {
        let (mut v, mut w, _, mut summary, scope, doc) = document();
        let thread = summary.target.thread();
        let (listener, snapshot, settle) =
            Listener::page_question_fixture(scope, thread.as_uuid(), split);
        let bot = RosterBot::from(snapshot.bots[0].clone());
        summary.participants[0].bot_id = bot.id.as_uuid();
        summary.status = ReferenceStatus::NeedsYou;
        mount(&mut v, &mut w, &bot, &summary, scope, Some(doc));
        type_page(&mut v, &mut w, "unsent reply");
        let page = &mut v.assignment_slot.page;
        assert_eq!(page.bubble.as_ref().unwrap().waiting, 1);
        let live = page.visit.as_mut().unwrap().live.as_mut().unwrap();
        live.cards.listener = Some(listener);
        assert!(live.cards.maintain(thread, &mut live.view, false));
        live.view.answer_page_fixture(snapshot, settle);
        assert!(!live.cards.maintain(thread, &mut live.view, false));
        assert!(live.cards.next.is_none());
        assert_eq!(
            live.view.surface().composer_text_for_host_test(),
            "unsent reply"
        );
        // The page projects its badge from reference summaries. Deliver
        // that update separately, just as the observer does after a write.
        summary.status = ReferenceStatus::Working;
        summary.updated_at_ms += 1;
        assert!(v.sync_page_chat(Some(scope), Some(doc), Some(&[summary])));
        assert_eq!(v.assignment_slot.page.bubble.as_ref().unwrap().waiting, 0);
    }
}

#[test]
fn live_page_matches_only_its_own_card_and_preserves_a_draft_through_back() {
    let (_, _, bot, s, scope, _) = document();
    let mut chat = Box::new(ChatSurface::new());
    chat.show_reply_for_host_test("Question");
    let thread = chat.shown_chat_id().unwrap();
    let mut view = SmallChatView::new(header(&s, &bot, Lang::En), chat, scope, Default::default());
    view.visibility(Some(scope), true);
    let mut cards = Cards::default();
    let row = |id: CardId, thread: ChatId| queue::Row {
        first: queue::Address {
            order: queue::Order {
                level: queue::Level::Normal,
                to_read: matches!(id, CardId::Result(_)),
                at_ms: 10,
                id,
            },
            thread: thread.as_uuid(),
            bot: Some(bot.id.as_uuid()),
            routine: None,
            room: matches!(id, CardId::Pause { .. }),
            result_sequence: None,
        },
        title: String::new(),
        preview: String::new(),
        count: 1,
    };
    let mut rows = queue::Rows {
        stamp: queue::Stamp {
            membership: None,
            engine_boot: Uuid::new_v4(),
            assign_summary_rev: 2,
        },
        total: queue::Count {
            to_answer: 1,
            to_read: 1,
        },
        groups: vec![],
        listed: vec![],
        routines: vec![],
        next: None,
        rows: vec![
            row(CardId::Question(Uuid::new_v4()), ChatId::new()),
            row(CardId::Result(Uuid::new_v4()), thread),
        ],
    };
    cards.refresh(scope, thread, &rows);
    assert!(!cards.maintain(thread, &mut view, false));
    assert!(view.surface_mut().key(
        &Input::Character("keep".into()),
        Some("keep"),
        ModifiersState::empty()
    ));
    // Approval and a plain question are different engine questions.
    for id in [
        CardId::Question(Uuid::new_v4()),
        CardId::Question(Uuid::new_v4()),
        CardId::FailedStart {
            turn: Uuid::new_v4(),
            generation: 2,
        },
        CardId::Pause {
            thread: thread.as_uuid(),
            target: Uuid::new_v4(),
        },
    ] {
        rows.stamp.assign_summary_rev += 1;
        rows.rows.truncate(2);
        rows.rows.push(row(id, thread));
        cards.refresh(scope, thread, &rows);
        assert!(
            !cards.maintain(thread, &mut view, true),
            "picker covers the chat"
        );
        assert!(cards.maintain(thread, &mut view, false));
        assert!(view.showing_card());
        assert_eq!(cards.seen, Some(id));
        view.return_to_chat();
        assert!(!cards.maintain(thread, &mut view, false), "Back must stick");
        assert_eq!(view.surface().composer_text_for_host_test(), "keep");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    cards.more = Some(rx);
    rows.stamp.assign_summary_rev += 1;
    rows.rows.clear();
    cards.refresh(scope, thread, &rows);
    assert!(tx.send(Ok(Some(CardId::Question(Uuid::new_v4())))).is_err());
    assert!(!cards.maintain(thread, &mut view, false));
}
