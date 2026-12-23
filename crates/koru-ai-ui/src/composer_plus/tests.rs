// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn starting_a_thread_is_scoped_to_the_offering_host_and_consumed_once() {
    let mut surface = ChatSurface::new();
    surface.offer_new_thread(true);
    surface.open_plus_menu();
    let items = surface.plus_menu.as_ref().unwrap().items();
    assert!(matches!(items[0], PlusItem::NewThread(_)));
    assert_eq!(items[0].icon(), Some(icons::PLUS));
    assert!(items[1].divider() && !items[1].selectable());
    assert!(matches!(items[2], PlusItem::Recent(_)));
    assert!(surface.choose_plus_item(0));
    assert!(surface.plus_menu.is_none());
    assert!(surface.take_new_thread_request());
    assert!(!surface.take_new_thread_request());
    surface.open_plus_menu();
    surface.offer_new_thread(false);
    surface.choose_plus_item(0);
    assert!(!surface.take_new_thread_request());
}

#[test]
fn a_recent_document_becomes_a_sendable_pill_at_the_caret() {
    let mut surface = ChatSurface::new();
    let document = DocumentId::new();
    surface.set_recent_documents(vec![(document, "Plan".into())]);
    surface.open_plus_menu();
    assert!(matches!(
        surface.plus_menu.as_ref().unwrap().items()[0],
        PlusItem::Recent(_)
    ));
    assert!(surface.choose_plus_item(0));
    assert!(matches!(
        surface.plus_menu.as_ref().unwrap().items()[1],
        PlusItem::Document(_, _)
    ));
    assert!(surface.choose_plus_item(1));
    assert!(surface.plus_menu.is_none());
    assert_eq!(
        surface.composer.message().documents,
        vec![(document, "Plan".into())]
    );
    assert!(surface.composer.message().markdown.contains("koru://doc/"));
}

#[test]
fn an_open_recent_menu_keeps_its_snapshot_when_the_window_changes() {
    let mut surface = ChatSurface::new();
    let first = DocumentId::new();
    let second = DocumentId::new();
    surface.set_recent_documents(vec![(first, "First".into())]);
    surface.open_recent_plus_menu();
    surface.set_recent_documents(vec![(second, "Second".into())]);
    assert!(
        matches!(surface.plus_menu.as_ref().unwrap().items()[1], PlusItem::Document(id, _) if id == first)
    );
    surface.open_recent_plus_menu();
    assert!(
        matches!(surface.plus_menu.as_ref().unwrap().items()[1], PlusItem::Document(id, _) if id == second)
    );
}

#[test]
fn koru_context_door_opens_the_existing_entity_picker() {
    let mut surface = ChatSurface::new();
    surface.open_plus_menu();
    assert!(surface.choose_plus_item(1));
    assert!(surface.plus_menu.is_none());
    assert!(surface.composer.picker_open());
}

#[test]
fn plus_menu_shows_trigger_hints_on_the_matching_rows() {
    let mut surface = ChatSurface::new();
    surface.open_plus_menu();
    let items = surface.plus_menu.as_ref().unwrap().items();
    assert_eq!(
        items.len(),
        4,
        "file and folder actions sit beside the trigger doors"
    );
    assert_eq!(items[1].shortcut().as_deref(), Some("@"));
    assert!(matches!(items[2], PlusItem::UploadFiles(_)));
    assert!(matches!(items[3], PlusItem::AddFolder(_)));
    assert!(!items[3].has_submenu());
    assert_eq!(
        PlusItem::Commands("Commands").shortcut().as_deref(),
        Some("/")
    );
    assert_eq!(PlusItem::Skills("Skills").shortcut().as_deref(), Some("$"));
    assert_eq!(PlusItem::Back("Back").icon(), Some(icons::ARROW_LEFT));
}
