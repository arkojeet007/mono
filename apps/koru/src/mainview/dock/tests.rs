// SPDX-License-Identifier: MPL-2.0

//! *Dock in Koru*: which windows offer it, what each kind hands over, and what
//! the main window does with it.

use koru_ai_ui::ChatId;
use koru_core::DocumentId;

use super::*;
use crate::mainview::harness::*;

const WIDE: (f32, f32) = (1100.0, 760.0);

/// A window of its own holding one chat.
fn chat_window(chat: ChatId) -> MainView {
    let (mut v, _w) = container();
    assert!(v.open_ai_chat_tab_for(chat));
    keep_only_the_front(&mut v);
    View::set_viewport(&mut v, WIDE.0, WIDE.1);
    v.set_dockable(true);
    v
}

fn keep_only_the_front(v: &mut MainView) {
    while v.tabs().len() > 1 {
        let other = usize::from(v.tabs().active() == 0);
        v.close(other);
    }
}

fn type_in(v: &mut MainView, words: &str) {
    let (_, mut w) = container();
    let chat = v
        .tabs_mut()
        .active_mut()
        .view
        .chat_view_mut()
        .expect("a chat in front");
    for letter in words.chars() {
        let letter = letter.to_string();
        View::key(
            chat,
            &mut w.ws,
            &ch(&letter),
            Some(&letter),
            winit::keyboard::ModifiersState::empty(),
        );
    }
    assert_eq!(chat.unsent().as_deref(), Some(words), "it was typed");
}

/// What is typed into `chat`, wherever it is open in this window.
fn typed(v: &mut MainView, chat: ChatId) -> Option<String> {
    let (path, index) = v.chat_tab_showing(chat).expect("the chat is open");
    let tab = v.panes.group_mut(&path)?.tabs_mut().get_mut(index)?;
    unsent(tab)
}

#[test]
fn only_a_window_with_one_tab_that_is_a_thing_offers_it() {
    let chat = ChatId::new();
    let mut v = chat_window(chat);
    assert!(v.dock_rect().is_some());

    v.set_dockable(false);
    assert!(v.dock_rect().is_none(), "there is no main window to go to");
    v.set_dockable(true);

    assert!(v.open_ai_chat_tab_for(ChatId::new()));
    assert!(
        v.dock_rect().is_none(),
        "two tabs are a window of their own"
    );
    keep_only_the_front(&mut v);
    assert!(v.dock_rect().is_some(), "and back to one offers it again");

    let (mut v, _w) = container();
    v.tabs_mut().push(Tab::welcome());
    keep_only_the_front(&mut v);
    View::set_viewport(&mut v, WIDE.0, WIDE.1);
    v.set_dockable(true);
    assert!(v.dock_rect().is_none(), "nothing to move");
}

/// The tabs stop where the button starts, and the button where the window's
/// own buttons do.
#[test]
fn the_button_has_the_caption_to_itself() {
    let mut v = chat_window(ChatId::new());
    let at = v.dock_rect().unwrap();
    let cap = v.regions.caption;
    assert!(at.y >= cap.y && at.y + at.h <= cap.y + cap.h);
    let lane = v.caption_lane();
    assert!(lane.x + lane.w < at.x, "{lane:?} against {at:?}");
    let [first, ..] = koru_ui::caption::controls(cap);
    assert!(at.x + at.w < first.rect.x);

    View::set_viewport(&mut v, 260.0, 400.0);
    assert!(
        v.dock_rect().is_none_or(|at| at.x > 0.0),
        "a window with no room for it goes without"
    );
}

#[test]
fn pressing_it_asks_once_and_lights_up_under_the_pointer() {
    let mut v = chat_window(ChatId::new());
    let (x, y) = v.dock_rect().unwrap().centre();
    assert!(View::mouse_move(&mut v, x, y));
    assert!(v.dock.hovered);
    assert!(View::mouse_move(&mut v, x, 400.0));
    assert!(!v.dock.hovered);

    let (_, mut w) = container();
    assert!(View::mouse_down(&mut v, &mut w.ws, x, y, false));
    assert!(v.take_wants_dock());
    assert!(!v.take_wants_dock());
}

#[test]
fn a_screen_reader_can_dock_the_window() {
    let mut v = chat_window(ChatId::new());
    let cx = Shell {
        window: koru_workspace_host::accessibility::WindowSlot::from_raw(1),
        view: koru_workspace_host::accessibility::ViewSlot::from_raw(1),
        viewport: WIDE,
        lang: koru_i18n::Lang::En,
    };
    let node = v.dock_semantics(&cx).expect("offered");
    assert_eq!(node.label.as_deref(), Some("Dock in Koru"));
    assert!(v.dock_action(node.occurrence, Action::Click));
    assert!(v.take_wants_dock());
    v.set_dockable(false);
    assert!(v.dock_semantics(&cx).is_none());
    assert!(!v.dock_action(node.occurrence, Action::Click));
}

#[test]
fn a_chat_moves_with_what_is_typed_into_it() {
    let chat = ChatId::new();
    let mut from = chat_window(chat);
    type_in(&mut from, "half a thought");
    let item = from.docked().expect("a chat to hand over");

    let (mut main, w) = container();
    let before = main.tabs().len();
    assert!(main.dock_item(&w.ws, item, false).is_none());
    assert_eq!(main.tabs().len(), before + 1, "the other tabs stay");
    assert_eq!(main.tabs().active_tab().view.chat_id(), Some(chat));
    assert_eq!(typed(&mut main, chat).as_deref(), Some("half a thought"));
}

/// Open in both windows there is one view of it in the end, and nothing that
/// was typed is lost without being asked about.
#[test]
fn a_chat_open_in_both_keeps_the_text_there_is() {
    let chat = ChatId::new();

    // Typed in the main window only: the other view has nothing to add.
    let (mut main, w) = container();
    assert!(main.open_ai_chat_tab_for(chat));
    type_in(&mut main, "mine");
    let open = main.tabs().len();
    let item = chat_window(chat).docked().unwrap();
    assert!(main.dock_item(&w.ws, item, false).is_none());
    assert_eq!(typed(&mut main, chat).as_deref(), Some("mine"));

    // Different text in both: given back, and nothing has changed.
    let mut from = chat_window(chat);
    type_in(&mut from, "theirs");
    let item = from.docked().unwrap();
    let back = main
        .dock_item(&w.ws, item, false)
        .expect("a question first");
    assert_eq!(typed(&mut main, chat).as_deref(), Some("mine"));
    from.keep_docked(back);
    assert_eq!(typed(&mut from, chat).as_deref(), Some("theirs"));

    // Answered: the window's text takes its place.
    let item = from.docked().unwrap();
    assert!(main.dock_item(&w.ws, item, true).is_none());
    assert_eq!(typed(&mut main, chat).as_deref(), Some("theirs"));
    assert_eq!(main.tabs().len(), open, "still the one tab of it");
}

#[test]
fn a_page_is_handed_over_by_its_root_and_opened_as_a_tab() {
    let (mut v, mut w) = container();
    let notes = a_document(&mut w.ws, "Notes");
    v.open_node(&w.ws, notes);
    let front = v.tabs().active();
    v.tabs_mut().get_mut(front).unwrap().document = Some(DocumentId::from_uuid(notes.as_uuid()));
    keep_only_the_front(&mut v);
    let Some(Docked::Page { page, at }) = v.docked() else {
        panic!("a page is handed over as one");
    };
    assert_eq!(page, notes);

    let (mut main, _) = container();
    let before = main.tabs().len();
    assert!(
        main.dock_item(&w.ws, Docked::Page { page, at }, false)
            .is_none(),
        "a page is saved as it is typed: there is nothing to ask"
    );
    assert!(main.tabs().len() >= before);
    assert_eq!(main.document_root(), Some(notes));
}

/// One document as the Store has it: in a `ws` of its own that says which.
fn stored(title: &str) -> (koru_workspace::Workspace, NodeId, DocumentId) {
    let (_, mut w) = container();
    let root = a_document(&mut w.ws, title);
    let id = DocumentId::new();
    w.ws.stamp_document_id(id).unwrap();
    (w, root, id)
}

fn type_on_the_page(v: &mut MainView, ws: &mut WorkspaceDoc, words: &str) {
    for letter in words.chars().map(String::from) {
        View::key(v, ws, &ch(&letter), Some(&letter), NONE);
    }
}

fn words_of(v: &MainView) -> Vec<String> {
    let TabView::Leaf(leaf) = &v.tabs().active_tab().view else {
        panic!("a page in front");
    };
    let rows = leaf.body().rows.iter();
    rows.map(|row| row.text.to_string()).collect()
}

/// **The window it comes from told nobody which document is the active one**,
/// so the main window still thinks it is its own. The page is typed into where
/// it was left, and the tab that was open stays.
#[test]
fn a_docked_page_goes_on_being_typed_into() {
    let (mut main, _) = container();
    let (first, _, first_id) = stored("First");
    assert!(View::show_active_document(
        &mut main,
        &first.ws,
        Some(first_id)
    ));

    let (mut second, root, second_id) = stored("Second");
    let (mut own, _) = container();
    assert!(View::show_active_document(
        &mut own,
        &second.ws,
        Some(second_id)
    ));
    keep_only_the_front(&mut own);
    type_on_the_page(&mut own, &mut second.ws, "one");
    let written = words_of(&own);
    let item = own.docked().expect("a page");
    let Docked::Page { page, at } = &item else {
        panic!("a page is handed over as one");
    };
    assert_eq!(*page, root);
    assert_eq!(at.expect("the caret is in it").caret, 3);

    // Typing there refreshed this window from that document.
    View::adopt(&mut main, &second.ws);
    assert!(main.tabs().showing_document(first_id).is_some());

    main.ai_focused = true;
    assert!(main.dock_item(&second.ws, item, false).is_none());
    assert_eq!(main.tabs().active_tab().document, Some(second_id));
    assert!(main.tabs().showing_document(first_id).is_some());
    assert_eq!(words_of(&main), written);

    type_on_the_page(&mut main, &mut second.ws, " two");
    let expected: Vec<_> = written
        .iter()
        .map(|row| row.replace("one", "one two"))
        .collect();
    assert_eq!(words_of(&main), expected);
}

/// Another window had its document open meanwhile. Back here, the tab over
/// that document still has to ask for it.
#[test]
fn a_window_that_gets_the_keyboard_back_knows_its_document() {
    let (mut main, _) = container();
    let (second, _, second_id) = stored("Second");
    assert!(View::show_active_document(
        &mut main,
        &second.ws,
        Some(second_id)
    ));
    let (first, _, first_id) = stored("First");
    assert!(View::show_active_document(
        &mut main,
        &first.ws,
        Some(first_id)
    ));

    View::set_entries(&mut main, Vec::new(), Some(second_id));
    View::document_is_back(&mut main, first_id);
    let other = main.tabs().showing_document(second_id).unwrap();
    while View::take_pane_request(&mut main).is_some() {}
    assert!(main.select(other));
    assert!(matches!(
        View::take_pane_request(&mut main),
        Some(koru_workspace_host::PaneRequest::ActivateDocument { document, .. })
            if document == second_id
    ));
}

/// The shell goes on running: the window lets go of it, and the main window
/// attaches to it by its id.
#[test]
fn a_shell_is_handed_over_by_its_session() {
    let session = SessionId::mint();
    let (mut v, _w) = container();
    assert!(v.open_session_tab_for_profile(0, None));
    keep_only_the_front(&mut v);
    View::set_viewport(&mut v, WIDE.0, WIDE.1);
    v.set_dockable(true);
    assert!(
        v.dock_rect().is_none(),
        "still starting: nothing to attach to"
    );
    let TabView::Session(view) = &mut v.tabs_mut().active_mut().view else {
        panic!("a session in front");
    };
    view.session = Some(session);
    assert!(v.dock_rect().is_some());
    let Some(Docked::Session(handed)) = v.docked() else {
        panic!("a session is handed over as one");
    };
    assert_eq!(handed, session);
    assert!(
        !v.tabs()
            .iter()
            .any(|tab| matches!(tab.view, TabView::Session(_))),
        "the window no longer holds it"
    );
}

/// The task is read as it is now, and opens on the page that places it on.
#[test]
fn a_task_lands_where_a_search_for_it_would() {
    let (mut main, w) = container();
    assert!(!main.search_landing.pending());
    let item = Docked::Task {
        document: DocumentId::new(),
        node: NodeId::new(),
    };
    assert!(main.dock_item(&w.ws, item, false).is_none());
    assert!(main.search_landing.pending());
}

/// The shell tells every window which document is the active one. A chat in a
/// window of its own got that document as a second tab, in front of the chat.
#[test]
fn a_document_opened_in_koru_is_no_tab_in_a_window_of_its_own() {
    let (_, mut w) = container();
    let root = a_document(&mut w.ws, "Elsewhere");
    let id = koru_core::DocumentId::new();
    w.ws.stamp_document_id(id).unwrap();

    let chat = ChatId::new();
    let mut v = chat_window(chat);
    View::show_active_document(&mut v, &w.ws, Some(id));
    assert_eq!(v.tabs().len(), 1);
    assert_eq!(v.tabs().active_tab().view.chat_id(), Some(chat));
    assert!(v.dock_rect().is_some(), "still one thing, still dockable");

    // Asked for from this window, it does open here.
    assert!(View::open_search_target(
        &mut v,
        &w.ws,
        Some(NodeId::from_uuid(id.as_uuid())),
        None,
        None,
        None,
    ));
    assert_eq!(v.document_root(), Some(root));
    assert_eq!(v.tabs().len(), 2);
}

#[test]
fn the_tab_that_was_docked_is_in_view_in_a_full_strip() {
    let (mut main, w) = container();
    View::set_viewport(&mut main, WIDE.0, WIDE.1);
    for _ in 0..12 {
        assert!(main.open_ai_chat_tab_for(ChatId::new()));
    }
    main.select(0);
    let before = main.tab_scroll();
    let item = chat_window(ChatId::new()).docked().expect("a chat");
    assert!(main.dock_item(&w.ws, item, false).is_none());
    assert!(main.tab_scroll() > before, "scrolled to the last tab");
}
