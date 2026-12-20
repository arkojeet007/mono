// SPDX-License-Identifier: MPL-2.0

use super::header::Control;
use super::*;
use crate::mainview::harness::container;
use koru_ai_core::bots::references::{ReferenceOrigin, ReferenceParticipant};
use koru_draw::geometry::Rect;
use koru_i18n::Lang;
use vello::{Scene, kurbo::Affine};
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

pub(super) fn fixture() -> (RosterBot, ReferenceSummary) {
    let bot = RosterBot::from(crate::bots::tests::bot(
        BotId::mint(),
        koru_store_core::ids::WorkspaceId::new(),
        "Scout",
        false,
    ));
    let summary = ReferenceSummary {
        newest_reply: None,
        target: ReferenceTarget::Conversation {
            thread: ChatId::new(),
        },
        participants: vec![ReferenceParticipant {
            bot_id: bot.id.as_uuid(),
            name: bot.name.clone(),
            avatar: Some(bot.avatar),
            active: true,
            deleted: false,
        }],
        status: ReferenceStatus::Working,
        title: "Proposal".into(),
        duration_ms: None,
        reply: None,
        artifact_count: 0,
        primary_artifact: None,
        origin: Some(ReferenceOrigin {
            workspace_id: bot.home.as_uuid(),
            entity_kind: "task".into(),
            document_id: Some(Uuid::new_v4()),
            node_id: Some(Uuid::new_v4()),
            title_snapshot: "Source task".into(),
        }),
        updated_at_ms: 0,
        link_state: None,
    };
    (bot, summary)
}

fn resolve_with(v: &mut MainView, reply: Result<(RosterBot, ReferenceSummary), Key>) {
    let (send, recv) = std::sync::mpsc::channel();
    assert!(
        send.send(reply.map(|(bot, summary)| Resolved {
            names: Default::default(),
            bot: Some(bot),
            room: None,
            held: None,
            revision: 1,
            summary,
            accounts: vec![]
        }))
        .is_ok()
    );
    v.assignment_slot.current.as_mut().unwrap().job = Some(recv);
    assert!(v.maintain_assignment_chat());
}
pub(super) fn mount(v: &mut MainView, bot: &RosterBot, summary: &ReferenceSummary) {
    assert!(v.open_assignment_chat(summary.target.thread()));
    assert!(v.assignment_slot.pending());
    resolve_with(v, Ok((bot.clone(), summary.clone())));
    assert!(v.assignment_slot.mounted());
}
fn type_in(chat: &mut ChatSurface, text: &str) {
    assert!(chat.key(
        &Input::Character(text.into()),
        Some(text),
        ModifiersState::empty()
    ));
    assert!(chat.has_unsent_draft());
}
fn key(v: &mut MainView, key: NamedKey) -> bool {
    v.page_controls_key(&Input::Named(key), None, ModifiersState::empty())
}

#[test]
fn assignment_follow_up_focuses_the_composer_while_loading_and_on_reopen() {
    let (mut v, _) = container();
    let (bot, mut summary) = fixture();
    summary.status = ReferenceStatus::NeedsYou;
    let thread = summary.target.thread();
    assert!(v.page_thread_follow_up(thread));
    resolve_with(&mut v, Ok((bot, summary)));
    assert!(v.page_has_focus());
    type_in(v.page_surface_mut().unwrap(), "One");
    assert!(v.open_assignment_chat(thread));
    assert!(v.page_thread_follow_up(thread));
    assert!(v.page_has_focus());
    type_in(v.page_surface_mut().unwrap(), " more");
    assert_eq!(
        v.page_surface().unwrap().composer_text_for_host_test(),
        "One more"
    );
}

#[test]
fn page_close_preserves_independent_ai_width_and_both_drafts() {
    let (mut v, _) = container();
    let (bot, summary) = fixture();
    let ordinary = std::ptr::from_ref(v.ai_chat.as_ref());
    v.ai_panel = Panel::new(570., true);
    v.ai_focused = true;
    type_in(&mut v.ai_chat, "ordinary");
    mount(&mut v, &bot, &summary);
    assert_eq!(v.ai_panel.full(), 570.);
    assert_eq!(v.page_surface().unwrap().composer_text_for_host_test(), "");
    type_in(v.page_surface_mut().unwrap(), "assignment");
    assert!(v.set_ai_width(632.));
    v.commit_ai_width();
    assert!(key(&mut v, NamedKey::Escape));
    assert!(v.ai_panel.is_open());
    assert_eq!(v.ai_panel.full(), 632.);
    assert_eq!(std::ptr::from_ref(v.ai_chat.as_ref()), ordinary);
    assert_eq!(v.ai_chat.composer_text_for_host_test(), "ordinary");
    mount(&mut v, &bot, &summary);
    assert_eq!(
        v.page_surface().unwrap().composer_text_for_host_test(),
        "assignment"
    );
    assert!(v.close_assignment_chat());
    assert!(!v.assignment_slot.pending());
}

#[test]
fn promoting_moves_the_live_session_and_borrowing_an_existing_tab_returns_its_draft() {
    let (mut v, _) = container();
    let (bot, summary) = fixture();
    let source = v.tabs().active();
    mount(&mut v, &bot, &summary);
    type_in(v.page_surface_mut().unwrap(), "saved");
    let live = std::ptr::from_ref(v.page_surface().unwrap());
    assert!(v.run_assignment_control(Control::Open));
    assert!(!v.assignment_slot.open());
    let full = v.tabs().active();
    let count = v.tabs().len();
    assert_ne!(source, full);
    let chat = v
        .active_view()
        .chat_view_mut()
        .unwrap()
        .dictation_surface_mut();
    assert_eq!(std::ptr::from_ref(&*chat), live);
    assert_eq!(chat.composer_text_for_host_test(), "saved");
    assert!(v.select(source));
    mount(&mut v, &bot, &summary);
    assert_eq!(std::ptr::from_ref(v.page_surface().unwrap()), live);
    type_in(v.page_surface_mut().unwrap(), "!");
    assert!(v.select(full));
    v.maintain_assignment_chat();
    assert!(!v.assignment_slot.open());
    assert_eq!(v.tabs().len(), count);
    let chat = v.active_view().chat_view_mut().unwrap().dictation_surface();
    assert_eq!(std::ptr::from_ref(chat), live);
    assert_eq!(chat.composer_text_for_host_test(), "saved!");
}

#[test]
fn attention_targets_exactly_one_thread_and_later_summaries_cannot_steal_focus() {
    let (mut v, _) = container();
    let (bot, mut summary) = fixture();
    summary.status = ReferenceStatus::NeedsYou;
    mount(&mut v, &bot, &summary);
    assert!(v.page_has_focus());
    // A reference status alone never binds to an arbitrary card.
    assert!(!v.assignment_slot.page.live().unwrap().showing_card());
    assert!(v.assignment_slot.mounted());
    assert!(!v.refresh_assignment_chat(&[fixture().1]));
    summary.status = ReferenceStatus::Replied;
    assert!(v.refresh_assignment_chat(&[summary.clone()]));
    assert!(!v.refresh_assignment_chat(&[summary.clone()]));
    assert_eq!(
        v.assignment_slot
            .current
            .as_ref()
            .unwrap()
            .session
            .as_ref()
            .unwrap()
            .summary
            .status,
        ReferenceStatus::Replied
    );
    assert!(!v.assignment_slot.page.live().unwrap().showing_card());
    assert!(key(&mut v, NamedKey::Escape));
    assert!(!v.ai_focused && !v.ai_panel.is_open());
}

#[test]
fn a_pinned_document_uses_the_authorized_origin_outside_the_window_workspace() {
    let (mut v, _) = crate::mainview::harness::on_document();
    let (bot, mut summary) = fixture();
    let current = WorkspaceId::new();
    v.pane_context = Some((vec![], koru_core::ProfileId::new(), vec![], Some(current)));
    let home = WorkspaceId::from_uuid(bot.home.as_uuid());
    v.tabs_mut().active_mut().home = Some(home);
    let origin = summary.origin.as_ref().unwrap();
    let document = DocumentId::from_uuid(origin.document_id.unwrap());
    let node = origin.node_id.map(NodeId::from_uuid);
    v.tabs_mut().active_mut().document = Some(document);
    mount(&mut v, &bot, &summary);
    assert_ne!(v.current_workspace(), Some(home));
    let target = v.assignment_origin().unwrap();
    assert_eq!((target.document, target.node), (document, node));
    summary.origin.as_mut().unwrap().workspace_id = current.as_uuid();
    assert!(v.refresh_assignment_chat(&[summary]));
    assert!(v.assignment_origin().is_none());
}

#[test]
fn a_stale_workspace_or_permission_failure_never_exposes_the_previous_chat() {
    let (mut v, _) = container();
    let (bot, summary) = fixture();
    let thread = summary.target.thread();
    assert!(v.open_assignment_chat(thread));
    resolve_with(&mut v, Err(Key::AssignDenied));
    assert_eq!(
        v.assignment_slot.current.as_ref().unwrap().error,
        Some(Key::AssignmentPaneDenied)
    );
    assert!(v.assignment_slot.covers_chat() && !v.assignment_slot.pending());
    assert!(v.run_assignment_control(Control::Retry));
    resolve_with(&mut v, Err(Key::AssignOffline));
    assert_eq!(
        v.assignment_slot.current.as_ref().unwrap().error,
        Some(Key::AssignOffline)
    );
    assert!(v.run_assignment_control(Control::Retry));
    v.assignment_slot.current.as_mut().unwrap().workspace =
        Some(WorkspaceId::from_uuid(Uuid::new_v4()));
    resolve_with(&mut v, Ok((bot, summary)));
    assert!(!v.assignment_slot.open());
    assert!(!v.ai_visible());
}

#[test]
fn measured_controls_share_pointer_keyboard_and_accessible_bounds_at_narrow_and_rtl_widths() {
    use crate::mainview::accessibility::Shell;
    use accesskit::Action;
    use koru_workspace_host::accessibility::{ViewSlot, WindowSlot};
    let (mut v, _) = container();
    let cx = Shell {
        window: WindowSlot::from_raw(19),
        view: ViewSlot::from_raw(11),
        viewport: v.viewport,
        lang: crate::format::lang(),
    };
    v.seat_accessibility(cx.window);
    let (bot, summary) = fixture();
    mount(&mut v, &bot, &summary);
    let p = v.assignment_slot.current.as_mut().unwrap();
    for lang in Lang::ALL {
        for width in [320., 380., 580., 900.] {
            let area = Rect::new(12., 32., width, 610.);
            p.measure(&mut v.engine, lang, area, true, true);
            let controls: Vec<_> = p.header.controls().collect();
            assert_eq!(controls.len(), 3);
            for &(c, r) in &controls {
                assert!(
                    r.x >= area.x - 0.1 && r.x + r.w <= area.x + width + 0.1,
                    "{lang:?} {c:?} {r:?} {area:?}"
                );
            }
            let x = |control| controls.iter().find(|(c, _)| *c == control).unwrap().1.x;
            assert_eq!(x(Control::Add) > x(Control::ChatMenu), lang.is_rtl());
        }
    }
    let area = Rect::new(300., 28., 380., 580.);
    let capture = koru_draw::inspect::Frame::begin(
        1,
        Affine::IDENTITY,
        koru_draw::scene::rect(0., 0., 900., 700.),
    );
    v.draw_page_controls(&mut Scene::new(), Affine::IDENTITY, area);
    let records = capture.finish().records;
    let idx = records
        .iter()
        .position(|r| r.name == "Page thread controls")
        .unwrap();
    assert!(records.iter().any(|r| r.parent == Some(idx)));
    assert!(v.page_controls_key(&Input::Named(NamedKey::Tab), None, ModifiersState::SHIFT));
    let p = v.assignment_slot.current.as_ref().unwrap();
    assert_eq!(p.header.focus, Some(Control::Stop));
    let (_, close) = p
        .header
        .controls()
        .find(|(c, _)| *c == Control::ChatMenu)
        .unwrap();
    let tree = v.page_controls_semantics(&cx).unwrap();
    let target = tree
        .children
        .iter()
        .find(|node| node.bounds == Some(close))
        .unwrap()
        .occurrence;
    assert!(v.page_controls_action(target, Action::Focus));
    assert_eq!(v.page_controls_focus(&cx), Some(target));
    assert!(v.page_controls_press(close.x + close.w / 2., close.y + close.h / 2.));
    assert!(v.assignment_slot.covers_chat());
    assert!(v.close_assignment_chat());
    mount(&mut v, &bot, &summary);
    v.draw_page_controls(&mut Scene::new(), Affine::IDENTITY, area);
    assert!(!v.page_controls_action(target, Action::Click));
}
