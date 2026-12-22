// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::mainview::harness::container;

#[test]
fn back_from_edit_routine_restores_the_open_card_then_the_inbox() {
    use crate::bots::routine_note::NoteSource;
    use koru_ai_core::bots::BotId;
    let (mut view, workspace) = container();
    view.open_reader_settings();
    let settings = view.here().unwrap();
    assert!(view.open_queue(Open::default()));
    let TabView::BotQueue(page) = view.active_view() else {
        panic!()
    };
    page.open_inbox_result_fixture(true);
    let card = page.inbox_place().unwrap();
    let bot = BotId::from_uuid(uuid::Uuid::from_u128(2));
    let routine = ScheduleId::from_uuid(uuid::Uuid::from_u128(35));
    // Cover both the first editor tab and bringing the same note forward.
    for _ in 0..2 {
        assert!(view.open_routine_note(bot, NoteSource::Instructions(routine), "Reply scout"));
        assert!(matches!(
            view.tabs().active_tab().view,
            TabView::RoutineNote(_)
        ));
        assert!(view.step_history(&workspace.ws, -1));
        let TabView::BotQueue(page) = view.active_view() else {
            panic!("expected the card")
        };
        assert_eq!(page.inbox_place(), Some(card));
    }
    assert!(view.step_history(&workspace.ws, -1));
    let TabView::BotQueue(page) = view.active_view() else {
        panic!()
    };
    assert!(page.at_inbox_root());
    assert!(view.step_history(&workspace.ws, -1));
    assert_eq!(view.here(), Some(settings));
}

#[test]
fn workspace_back_returns_to_inbox_before_leaving_the_tab() {
    for from_row in [false, true] {
        let (mut view, workspace) = container();
        view.open_reader_settings();
        let previous = view.here().unwrap();
        assert!(view.open_queue(Open::default()));
        let TabView::BotQueue(page) = view.active_view() else {
            panic!()
        };
        page.open_inbox_result_fixture(from_row);
        assert!(!page.at_inbox_root());
        assert!(view.step_history(&workspace.ws, -1));
        let TabView::BotQueue(page) = view.active_view() else {
            panic!()
        };
        assert!(page.at_inbox_root());
        assert!(view.step_history(&workspace.ws, -1));
        assert_eq!(view.here(), Some(previous));
    }
}

#[test]
fn inbox_is_a_history_destination_and_back_reuses_its_tab() {
    let (mut view, workspace) = container();
    assert!(view.open_queue(Open::default()));
    let inbox = view.here().unwrap();
    view.open_reader_settings();
    assert!(view.step_history(&workspace.ws, -1));
    assert_eq!(view.here(), Some(inbox));
    assert!(matches!(
        view.tabs().active_tab().view,
        TabView::BotQueue(_)
    ));
}

#[test]
fn front_queue_keeps_updating_without_keyboard_focus_and_suspends_when_hidden() {
    let (mut v, _w) = container();
    assert!(v.open_queue(Open::default()));
    assert_eq!(
        v.tabs().active_tab().view.icon(),
        Some(koru_draw::icons::TRAY)
    );
    assert_eq!(
        v.tabs().active_tab().label,
        koru_i18n::t(crate::format::lang(), koru_i18n::Key::QueueInbox)
    );
    v.window_focused = false;
    v.sync_queue();
    let TabView::BotQueue(page) = &v.tabs().active_tab().view else {
        panic!("queue should be visible")
    };
    assert!(koru_workspace_host::View::maintenance_deadline(page.as_ref()).is_some());
    assert!(v.open_metrics(MetricsScope::Workspace));
    v.sync_queue();
    let page = v
        .tabs()
        .iter()
        .find_map(|tab| match &tab.view {
            TabView::BotQueue(page) => Some(page),
            _ => None,
        })
        .unwrap();
    assert!(koru_workspace_host::View::maintenance_deadline(page.as_ref()).is_none());
}
