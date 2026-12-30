// SPDX-License-Identifier: MPL-2.0
use super::*;
#[test]
fn peer_is_not_a_second_container() {
    let view = Chats::new(Open {
        scope: Scope {
            owner: 1,
            profile: uuid::Uuid::new_v4(),
            workspace: koru_store_core::ids::WorkspaceId::new(),
        },
        selected: None,
    });
    assert_eq!(view.window_family(), Some("chats"));
    assert_eq!(view.preferred_window_size().unwrap().0, (1280., 760.));
    assert!(!view.is_container());
}

use crate::mainview::{harness::container, tab::TabView};
use crate::manager_view::ManagerView;
use koru_ai_core::bots::references::{ReferenceParticipant, RoomInfo, RoomThread};
use koru_dictation::DictationAction;
use koru_workspace::Workspace;
use koru_workspace_host::accessibility::{Scope as Publication, ViewSlot, WindowSlot};
use winit::keyboard::{Key, ModifiersState, NamedKey};

pub(super) fn launch() -> (MainView, Workspace, Chats, RosterBot) {
    let (mut main, workspace) = container();
    let id = workspace.ws.id().unwrap();
    let home = koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid());
    let bot = crate::bots::tests::bot(BotId::mint(), home, "Atlas", false);
    let row = RosterBot::from(bot.clone());
    main.explore.bots_mut().listed_for_test(vec![row.clone()]);
    assert!(main.choose_bot_roster_action(None, MenuAction::ChatsWindow));
    let open = *main
        .take_wants_new_window()
        .unwrap()
        .downcast::<Open>()
        .ok()
        .unwrap();
    assert!(main.take_wants_new_window().is_none());
    let mut view = Chats::new(open);
    view.set_window_focused(true);
    view.roster
        .inbox_fixture(home, vec![], vec![], vec![bot], 4);
    (main, workspace, view, row)
}
pub(super) fn type_words(view: &mut impl View, w: &mut Workspace, words: &str) {
    for c in words.chars() {
        let s = c.to_string();
        assert!(view.key(
            &mut w.ws,
            &Key::Character(s.clone().into()),
            Some(&s),
            ModifiersState::empty()
        ));
    }
}
pub(super) fn text(view: &mut Chats) -> String {
    view.active_bot()
        .unwrap()
        .conversation_mut()
        .unwrap()
        .composer_text()
}
pub(super) fn render(view: &mut Chats, w: &Workspace) {
    view.draw(
        &mut vello::Scene::new(),
        w,
        &koru_draw::ImageCache::new(),
        vello::kurbo::Affine::IDENTITY,
        true,
        (-1., -1.),
    );
}

#[test]
fn detached_chats_publishes_the_loading_notice_after_the_first_snapshot() {
    let _theme = crate::tests::lock_theme();
    let (_, w, mut chats, row) = launch();
    let (link, _commands, _answers) = crate::bots::link::BotsLink::test_pair();
    chats.roster = BotsRoster::with_link(link);
    chats.roster.set_workspace(Some(row.home));
    chats.roster.set_shown(true);
    render(&mut chats, &w);
    let mut window = crate::mainview::accessibility::TestWindow::attach(
        chats,
        WindowSlot::from_raw(3),
        ViewSlot::from_raw(3),
    );
    let notice = "koru:w3/v3/s:explore-bots#notice";
    assert!(!window.holds(notice));
    assert!(window.v.roster.maintain());
    render(&mut window.v, &w);
    assert_eq!(window.service(), Some(Publication::Delta));
    assert!(window.holds(notice));
    window.v.roster.listed_for_test(Vec::new());
    render(&mut window.v, &w);
    assert_eq!(window.service(), Some(Publication::Delta));
    assert!(!window.holds(notice));
    window.assert_current();
    // The platform prunes disconnected nodes. The same id needs a parent
    // again if the next workspace starts loading.
    window
        .v
        .roster
        .set_workspace(Some(koru_store_core::ids::WorkspaceId::new()));
    assert!(window.v.roster.maintain());
    render(&mut window.v, &w);
    assert_eq!(window.service(), Some(Publication::Delta));
    assert!(window.holds(notice));
    window.assert_current();
}

#[test]
fn peer_thread_list_opens_here_or_passes_the_exact_conversation_to_main() {
    let _theme = crate::tests::lock_theme();
    let (mut main, w, mut view, row) = launch();
    let mut bot = crate::bots::tests::bot(row.id, row.home, &row.name, false);
    let assigned = ChatId::new();
    bot.main_chat = row.main_chat;
    assert!(view.open(row.clone(), row.main_chat));
    let Visit::Bot(active) = view.visits.get_mut(&row.main_chat).unwrap() else {
        panic!()
    };
    view.roster.thread_fixture(active, &bot, assigned);
    view.set_section(Some(Section::BotActivity));
    assert_eq!(view.section, Some(Section::BotActivity));
    view.set_section(None);
    view.layout();
    render(&mut view, &w);
    let key = |v: &Chats, name: &str| {
        v.roster
            .thread_keys()
            .into_iter()
            .filter(|key| key.part == name)
            .last()
            .unwrap()
    };
    let press = |v: &mut Chats, name: &str| assert!(v.roster.press_key(key(v, name)));
    press(&mut view, "thread-toggle");
    press(&mut view, "thread-menu");
    assert!(view.requests());
    let popup = &view.menu.as_ref().unwrap().popup;
    let tab = popup
        .items()
        .iter()
        .position(|a| matches!(a, MenuAction::ThreadCommand(k, _) if k.part == "thread-tab"))
        .unwrap();
    assert!(view.choose(Some(tab)));
    assert!(view.menu.is_none());
    assert!(view.requests());
    assert_eq!(view.active, Some(row.main_chat));
    assert!(main.receive_chat_window(view.take_container_request().unwrap().payload));
    assert_eq!(main.tabs().active_tab().view.chat_id(), Some(assigned));
    press(&mut view, "thread-open");
    assert!(view.requests());
    assert_eq!(view.active, Some(assigned));
}

#[test]
fn same_thread_two_composers_then_main_disappears_and_returns() {
    let _theme = crate::tests::lock_theme();
    let (mut main, mut w, mut view, row) = launch();
    let chat = row.main_chat;
    assert!(main.open_bot_tab(row.clone()));
    assert!(view.open(row.clone(), chat));
    let TabView::Bot(bot) = main.active_view() else {
        panic!()
    };
    type_words(bot, &mut w, "main draft");
    type_words(&mut view, &mut w, "peer draft");
    assert_eq!(text(&mut view), "peer draft");
    assert!(view.current_menu((24., 45.)));
    assert!(view.choose(Some(1)));
    let ask = view.take_container_request().unwrap();
    assert!(!ask.close_on_success);
    assert!(main.receive_chat_window(ask.payload));
    let TabView::Bot(bot) = main.active_view() else {
        panic!()
    };
    let original = bot.conversation_mut().unwrap();
    assert_eq!(original.owned_conversation().unwrap().chat, chat);
    assert_eq!(original.composer_text(), "main draft");
    assert_eq!(
        view.active_bot()
            .unwrap()
            .conversation()
            .unwrap()
            .owned_conversation()
            .unwrap()
            .chat,
        chat
    );
    drop(main);
    type_words(&mut view, &mut w, " continues");
    assert_eq!(text(&mut view), "peer draft continues");
    view.active_bot().unwrap().shown_pass(None);
    assert!(view.active_bot().unwrap().conversation_started());
    assert!(view.show_queue(Default::default()));
    let Visit::Bot(parked) = &view.visits[&chat] else {
        panic!()
    };
    assert!(!parked.conversation_started());
    assert!(view.open(row, chat));
    view.active_bot().unwrap().shown_pass(None);
    assert!(view.active_bot().unwrap().conversation_started());
    assert_eq!(text(&mut view), "peer draft continues");
    assert_eq!(view.visits.len(), 1);
    assert!(view.handle_chat_request(ChatRequest::AgentSettings));
    let (mut another, _) = container();
    assert!(
        !another.receive_chat_window(view.take_container_request().unwrap().payload),
        "a new scope cannot receive earlier requests"
    );
}

#[test]
fn reselecting_a_workspace_restores_only_its_own_drafts_and_sign_out_retires_them() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, row) = launch();
    let scope = view.scope.unwrap();
    assert!(view.open(row.clone(), row.main_chat));
    type_words(&mut view, &mut w, "a");
    view.current_menu((40., 50.));
    view.handle_chat_request(ChatRequest::AgentSettings);
    assert!(view.roster.press_key(roster::inbox::UNREAD));
    let other = Scope {
        workspace: koru_store_core::ids::WorkspaceId::new(),
        ..scope
    };
    assert!(view.bind(Some(other)));
    assert!(view.menu.is_none() && view.active.is_none() && view.active_chat().is_none());
    assert!(!view.roster.is_filtered());
    assert!(view.take_container_request().is_none());
    assert!(view.visits.is_empty());
    assert!(view.bind(Some(scope)));
    assert!(view.open(row.clone(), row.main_chat));
    assert_eq!(text(&mut view), "a");
    assert!(view.set_account_state(koru_agent_wire::AccountState {
        active_scope: scope.owner + 1,
        ..Default::default()
    }));
    assert!(view.active.is_none() && view.visits.is_empty() && view.parked.is_empty());
}

#[test]
fn dictation_belongs_to_the_origin_even_after_switching_and_rejects_old_generations() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, row) = launch();
    let first = row.main_chat;
    let next = ChatId::new();
    view.open(row.clone(), first);
    let mut manager = ManagerView::Chats(Box::new(view));
    assert!(manager.dictate(&mut w.ws, &DictationAction::Begin { generation: 8 }));
    assert!(manager.dictation_records());
    let ManagerView::Chats(view) = &mut manager else {
        unreachable!()
    };
    assert!(view.open(row.clone(), next));
    assert!(!manager.dictate(
        &mut w.ws,
        &DictationAction::Commit {
            generation: 7,
            text: "stale".into()
        }
    ));
    assert!(manager.dictate(
        &mut w.ws,
        &DictationAction::Commit {
            generation: 8,
            text: "original".into()
        }
    ));
    assert!(!manager.dictation_records());
    let ManagerView::Chats(view) = &mut manager else {
        unreachable!()
    };
    assert_eq!(text(view), "");
    assert!(view.open(row, first));
    assert_eq!(text(view), "original");
}

#[test]
fn standalone_header_skips_status_and_keeps_creation_available() {
    let _theme = crate::tests::lock_theme();
    let (_, w, mut view, _) = launch();
    view.set_viewport(980., 540.);
    render(&mut view, &w);
    view.focus_on(Focus::List);
    assert!(!view.roster.focus_chat_control(roster::inbox::FILTER));
    assert!(!view.list_menu(roster::inbox::FILTER));
    assert!(view.menu.is_none() && !view.roster.only_unread());
    assert!(view.roster.focus_chat_control(roster::inbox::ADD));
    assert!(view.list_menu(roster::inbox::ADD));
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn cloud_preview_uses_the_workspace_dialog_and_keeps_the_chat_open() {
    let _theme = crate::tests::lock_theme();
    let (mut main, w, mut view, row) = launch();
    view.set_viewport(720., 440.);
    assert!(view.open(row.clone(), row.main_chat));
    render(&mut view, &w);
    assert!(view.list_menu(roster::inbox::ADD));
    assert!(view.choose(Some(0)));
    assert!(!view.creation.visible());
    let request = view.take_container_request().unwrap();
    assert!(!request.close_on_success);
    assert!(main.receive_chat_window(request.payload));
    assert_eq!(
        main.first_bot.dialog.as_ref().unwrap().home(),
        Some(row.home)
    );
    assert_eq!(view.active, Some(row.main_chat));
    assert!(view.outbox.is_empty());
}

#[cfg(not(all(windows, feature = "cloud-bot-preview")))]
#[test]
fn standalone_creates_locally_and_cancel_keeps_the_current_conversation() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, row) = launch();
    let slot = ViewSlot::from_raw(2);
    view.seat_accessibility(WindowSlot::from_raw(7), slot);
    view.set_viewport(720., 440.);
    assert!(view.open(row.clone(), row.main_chat));
    render(&mut view, &w);
    assert!(view.list_menu(roster::inbox::ADD));
    assert!(view.choose(Some(0)));
    assert!(view.creation.visible());
    assert!(view.outbox.is_empty());
    render(&mut view, &w);
    type_words(&mut view, &mut w, "Deepy");
    let dialog = view.creation.dialog().unwrap();
    assert_eq!(dialog.name(), "Deepy");
    assert_eq!(dialog.home(), Some(row.home));
    assert_eq!(
        view.accessibility_focus(slot).unwrap().part.name(),
        crate::bots::view::new_bot::NAME.part
    );
    assert_eq!(
        view.semantics(slot, Publication::Whole)[0].children.len(),
        1
    );
    assert!(view.key(
        &mut w.ws,
        &Key::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(!view.creation.visible());
    assert_eq!(view.active, Some(row.main_chat));
    assert!(view.outbox.is_empty());
}

#[cfg(not(all(windows, feature = "cloud-bot-preview")))]
#[test]
fn completed_creation_opens_the_new_conversation_in_standalone_chats() {
    use crate::bots::link::{Answer, BotsLink, Command};
    use crate::bots::view::new_bot::NewBotDialog;
    use koru_ai_core::bots::{BotCreation, BotCreationPhase, BotCreationStage, BotResponse};

    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, row) = launch();
    assert!(view.start_creation());
    let (link, commands, answers) = BotsLink::test_pair();
    let mut host = BotView::creating_with_link(row.home, link);
    host.create_form_mut()
        .unwrap()
        .edit_model(crate::bots::settings::ModelDraft {
            model: koru_ai_core::ModelSelection {
                provider: koru_ai_core::AiProviderId::parse("agent-codex").unwrap(),
                requested_model: "default".into(),
                default_reasoning: koru_ai_core::ReasoningChoice::Default,
            },
            mode: None,
            fast: None,
        });
    *view.creation.dialog_mut().unwrap() = NewBotDialog::over(host, None, view.viewport);
    type_words(&mut view, &mut w, "Scout");
    assert!(view.key(
        &mut w.ws,
        &Key::Named(NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    let Command::Write { bot, request, .. } = commands.try_recv().unwrap() else {
        panic!("expected a creation command")
    };
    let made = crate::bots::tests::bot(bot, row.home, "Scout", false);
    let chat = made.main_chat;
    answers
        .send(Answer::Wrote {
            bot,
            request,
            result: Ok(BotResponse::Creation {
                creation: BotCreation {
                    request_id: request,
                    bot_id: bot,
                    home_workspace: row.home,
                    name: "Scout".into(),
                    stage: BotCreationStage::Completed,
                    phase: BotCreationPhase::RolePending,
                    reason: None,
                    retryable: false,
                    role_page: None,
                    role_page_unconfirmed: false,
                    folder_binding: None,
                    left_behind: None,
                    bot: Some(made),
                },
            }),
        })
        .unwrap();
    assert!(view.advance_creation(Instant::now()));
    assert!(view.creation.dialog().is_none());
    assert_eq!(view.active, Some(chat));
    assert_eq!(view.active_bot().unwrap().bot(), Some(bot));
    assert!(view.outbox.is_empty());
}

#[test]
fn new_room_owns_keyboard_ime_and_accessibility_until_dismissed() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, row) = launch();
    let slot = ViewSlot::from_raw(2);
    view.seat_accessibility(WindowSlot::from_raw(7), slot);
    view.set_viewport(720., 440.);
    view.roster.offer_room_for_test(row.home);
    render(&mut view, &w);
    view.focus_on(Focus::List);
    assert!(view.roster.focus_chat_control(roster::inbox::ADD));
    let before = view.accessibility_focus(slot).unwrap();
    let key = |view: &mut Chats, w: &mut Workspace, k| {
        view.key(&mut w.ws, &Key::Named(k), None, ModifiersState::empty())
    };
    assert!(key(&mut view, &mut w, NamedKey::Enter));
    assert_eq!(
        view.menu.as_ref().unwrap().popup.items(),
        &[
            MenuAction::ChatList(Words::BotsNewBot),
            MenuAction::ChatList(Words::RoomNew)
        ]
    );
    assert!(key(&mut view, &mut w, NamedKey::ArrowDown));
    assert!(key(&mut view, &mut w, NamedKey::Enter));
    render(&mut view, &w);
    let field = view.accessibility_focus(slot).unwrap();
    assert_ne!(field, before);
    assert!(view.ime_target().is_some());
    assert_eq!(
        view.semantics(slot, Publication::Whole)[0].children.len(),
        1
    );
    assert!(!view.accessibility_action(&mut w.ws, before, accesskit::Action::Click, None));
    type_words(&mut view, &mut w, "Topic");
    render(&mut view, &w);
    // Edits retire the old publication. Neither a Focus nor a delayed
    // submit can reach the new text through the previous occurrence.
    assert!(!view.accessibility_action(&mut w.ws, field, accesskit::Action::Focus, None));
    let current = view.accessibility_focus(slot).unwrap();
    assert_ne!(field, current);
    assert!(view.accessibility_action(&mut w.ws, current, accesskit::Action::Focus, None));
    assert!(key(&mut view, &mut w, NamedKey::Escape));
    render(&mut view, &w);
    assert!(view.roster.room_form().is_none());
    assert_eq!(view.accessibility_focus(slot), Some(before));
    assert!(!view.accessibility_action(&mut w.ws, field, accesskit::Action::Click, None));
}

fn room_fixture(row: &RosterBot, id: ChatId) -> RoomThread {
    RoomThread {
        thread: id.as_uuid(),
        bot: Some(row.id.as_uuid()),
        settings_revision: Some(1),
        title: "Launch planning".into(),
        revision: 7,
        lifecycle: "active".into(),
        held_by: None,
        updated_at_ms: 1,
        room: RoomInfo {
            workspace_id: row.home.as_uuid(),
            lead_bot: None,
            last_active_bot: None,
            hop_count: 1,
            hop_limit: 4,
            paused_reason: None,
            pause_target: None,
            queue_target: None,
            participants: vec![ReferenceParticipant {
                bot_id: row.id.as_uuid(),
                name: row.name.clone(),
                avatar: Some(2),
                active: true,
                deleted: false,
            }],
        },
    }
}

#[test]
fn keyboard_menu_can_route_exact_room_and_stale_actions_cannot_move_a_new_window() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, row) = launch();
    let id = ChatId::new();
    // A successful creation may arrive before its directory row.
    view.opening_room = Some(id);
    assert!(!view.requests());
    assert_eq!(view.opening_room, Some(id));
    let mut room = room_fixture(&row, id);
    view.roster.inbox_fixture(
        row.home,
        vec![room.clone()],
        vec![(id, 1)],
        vec![crate::bots::tests::bot(row.id, row.home, &row.name, false)],
        4,
    );
    let window = WindowSlot::from_raw(9);
    let slot = ViewSlot::from_raw(3);
    view.seat_accessibility(window, slot);
    view.set_viewport(720., 440.);
    render(&mut view, &w);
    assert!(view.list.w >= 224. && view.body.w > 400.);
    let nodes = view.semantics(slot, Publication::Whole);
    let target = nodes
        .iter()
        .flat_map(|root| &root.children)
        .flat_map(|list| &list.children)
        .find(|n| {
            n.label
                .as_deref()
                .is_some_and(|s| s.contains("Launch planning"))
        })
        .unwrap()
        .occurrence;
    let before = view.semantics_revision();
    assert!(view.requests());
    assert_eq!(view.opening_room, None);
    assert_eq!(view.active, Some(id));
    assert!(view.accessibility_action(&mut w.ws, target, accesskit::Action::Click, None));
    assert_eq!(view.active, Some(id));
    assert_ne!(view.semantics_revision(), before);
    assert_eq!(view.roster.waiting_count(), Some(4));
    assert!(
        view.active_bot().is_none(),
        "Rooms have no Bot settings pane"
    );
    let next = BotId::mint().as_uuid();
    room.room.lead_bot = Some(next);
    room.room.last_active_bot = Some(row.id.as_uuid());
    room.room.participants.push(ReferenceParticipant {
        bot_id: next,
        name: "Beacon".into(),
        avatar: Some(3),
        active: true,
        deleted: false,
    });
    room.revision += 1;
    view.roster.inbox_fixture(
        row.home,
        vec![room.clone()],
        vec![(id, 1)],
        vec![crate::bots::tests::bot(row.id, row.home, &row.name, false)],
        4,
    );
    assert!(view.refresh_room());
    view.sync_selection();
    assert!(view.roster.press_key(roster::inbox::UNREAD));
    assert!(view.roster.visible_room(id), "the open Room stays pinned");
    assert_eq!(view.roster.selected(), None);
    let (_, members) = view.room_label().unwrap();
    assert!(members.contains("Atlas") && members.contains("Beacon ("));
    assert_eq!(view.active, Some(id));
    render(&mut view, &w);
    assert!(view.key(
        &mut w.ws,
        &Key::Named(NamedKey::ContextMenu),
        None,
        ModifiersState::empty()
    ));
    let menu = view.semantics(slot, Publication::Delta);
    let menu = &menu[0].children;
    let supported = koru_window::non_activating::is_supported();
    assert_eq!(menu.len(), 4 + usize::from(supported));
    use roster::inbox::RoomAction;
    let mut expected = vec![
        MenuAction::Inbox(koru_chats_ui::inbox::ChatCommand::Find),
        MenuAction::Inbox(koru_chats_ui::inbox::ChatCommand::OpenMain),
    ];
    if supported {
        expected.push(MenuAction::FloatChat(Words::SmallChatFloat));
    }
    expected.extend([
        MenuAction::Divider,
        MenuAction::Room(RoomAction::Archive(8)),
        MenuAction::Room(RoomAction::Trash(8)),
    ]);
    assert_eq!(view.menu.as_ref().unwrap().popup.items(), expected);
    assert!(view.choose(Some(expected.len() - 1)));
    assert!(
        view.menu.is_none(),
        "moving a room to trash must not open a confirmation menu"
    );
    assert!(view.current_menu((22., 32.)));
    assert!(!view.accessibility_action(
        &mut w.ws,
        menu[1].occurrence,
        accesskit::Action::Click,
        None
    ));
    assert!(view.choose(Some(1)));
    let (_, forward) = *view
        .take_container_request()
        .unwrap()
        .payload
        .downcast::<(Scope, Forward)>()
        .ok()
        .unwrap();
    assert!(matches!(forward,Forward::Room(chat) if chat==id));
    assert!(view.key(
        &mut w.ws,
        &Key::Named(NamedKey::F6),
        None,
        ModifiersState::empty()
    ));
    assert_eq!(view.focus, Focus::List);
    assert!(view.roster.press_key(roster::ALL_THREADS));
    assert!(view.requests());
    assert!(view.active.is_none());
    assert!(
        !view.roster.visible_room(id),
        "a read Room is hidden upon leaving"
    );
    assert!(view.open_room(id));
    assert_eq!(view.active, Some(id));
    if supported {
        use koru_workspace_host::{FloatCommand, ItemAction};
        assert!(view.current_menu((22., 32.)));
        assert!(view.choose(Some(2)));
        assert!(matches!(view.take_float_command(),
            Some(FloatCommand::Item { id: target, action: ItemAction::Pin(None), .. })
            if target == id.as_uuid()));
        assert!(view.roster.request_float_room(id));
        view.sync_floating_items(&[id.as_uuid()]);
        assert!(view.take_float_command().is_none());
        assert!(!view.roster.can_float_room(id));

        let mut own = Chats::compact(view.scope.unwrap());
        own.attach_item(id.as_uuid());
        assert!(!own.open_selected());
        own.roster.inbox_fixture(
            row.home,
            vec![room],
            vec![(id, 1)],
            vec![crate::bots::tests::bot(row.id, row.home, &row.name, false)],
            0,
        );
        assert!(own.open_selected());
        assert_eq!(own.active, Some(id));
        assert!(own.small().unwrap().room);
        assert!(own.active_bot().is_none());
        render(&mut own, &w);
        assert!(own.close_compact());
        assert!(matches!(own.take_float_command(),
            Some(FloatCommand::Item { id: target, action: ItemAction::Close, .. })
            if target == id.as_uuid()));
    }
}

#[test]
#[cfg(not(target_os = "macos"))]
fn standalone_title_row_is_shared_by_the_roster_and_conversation() {
    let _theme = crate::tests::lock_theme();
    let (_, mut workspace, mut view, row) = launch();
    assert!(view.open(row.clone(), row.main_chat));
    for width in [720., 1280.] {
        view.set_viewport(width, 560.);
        render(&mut view, &workspace);
        assert_eq!((view.list.y, view.body.y), (0., 0.));
        let frame = &view.chrome.as_ref().unwrap().1;
        assert!(frame.rect_of("Chats caption").is_none());
        let controls = view.window_command_bounds().minimize.unwrap();
        let chip = view
            .active_bot()
            .unwrap()
            .with_frame(|_, frame| frame.rect_of("Chat name chip").unwrap());
        let context = view.context_button().unwrap();
        assert!(view.body.x + chip.x + chip.w <= context.x);
        assert!(context.x + context.w <= controls.x);
        let (x, y) = chip.centre();
        assert!(!view.caption_at(view.body.x + x, y));
        let x = view.body.x + 10.;
        assert!(view.mouse_down(&mut workspace.ws, x, 18., false));
        assert_eq!(view.take_window_request(), Some(WindowRequest::Drag));
        assert!(view.mouse_double_click(&workspace.ws, x, 18.));
        assert_eq!(
            view.take_window_request(),
            Some(WindowRequest::ToggleMaximise)
        );
        let (x, y) = view
            .roster
            .with_input_frame(view.list, view.list.y, |_, frame| {
                frame.node(roster::inbox::ADD).unwrap().rect.centre()
            });
        assert!(!view.caption_at(x, y));
        let (x, y) = context.centre();
        assert!(!view.caption_at(x, y));
        assert!(view.mouse_down(&mut workspace.ws, x, y, false));
        assert!(view.take_window_request().is_none());
        assert!(view.section.is_some());
        assert!(view.panel.area.y >= controls.y + controls.h);
        render(&mut view, &workspace);
        let toggle = view
            .nodes(view.slot)
            .into_iter()
            .find(|node| node.label.as_deref() == Some(MenuAction::ThreadDetails.label().as_ref()))
            .unwrap();
        assert!(view.perform(toggle.occurrence, accesskit::Action::Click, None));
        assert!(view.section.is_none());
    }
}

#[test]
fn standalone_switch_keeps_open_context_bound_to_the_new_bot() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, row) = launch();
    let first = crate::bots::tests::bot(row.id, row.home, "Atlas", false);
    let second = crate::bots::tests::bot(BotId::mint(), row.home, "Dos", false);
    view.roster.inbox_fixture(
        row.home,
        vec![],
        vec![],
        vec![first.clone(), second.clone()],
        0,
    );
    for bot in [&second, &first] {
        assert!(view.open(RosterBot::from(bot.clone()), bot.main_chat));
        view.active_bot().unwrap().know_bot_for_test(bot.clone());
    }
    for (width, section, bot) in [
        (1280., Section::Routines, &second),
        (800., Section::Artifacts, &first),
    ] {
        view.set_viewport(width, 614.);
        view.set_section(Some(section));
        view.layout();
        render(&mut view, &w);
        let old = view.panel.data.as_ref().unwrap().bot;
        assert_ne!(old, bot.id);
        let (x, y) = view
            .roster
            .with_input_frame(view.list, view.list.y, |_, frame| {
                frame.node(roster::row_key(bot.id)).unwrap().rect.centre()
            });
        view.mouse_move(x, y);
        assert!(view.mouse_down(&mut w.ws, x, y, false));
        view.mouse_up(&mut w.ws);
        view.requests();
        assert_eq!(view.active, Some(bot.main_chat));
        assert_eq!(view.section, Some(section));
        let panel = view.panel.data.as_ref().unwrap();
        assert_eq!(panel.section, section);
        assert_eq!(panel.bot, bot.id);
        assert_eq!(panel.current, bot.main_chat);
    }
    view.set_section(None);
    view.open(RosterBot::from(second.clone()), second.main_chat);
    assert!(view.section.is_none());
    view.set_section(Some(Section::Routines));
    view.show_queue(Default::default());
    assert!(view.section.is_none() && view.panel.data.is_none());
}

#[test]
fn standalone_dividers_resize_independently_and_toggle_the_avatar_rail() {
    use winit::window::CursorIcon;
    let _theme = crate::tests::lock_theme();
    let (_, mut workspace, mut view, row) = launch();
    assert!(view.open(row.clone(), row.main_chat));
    view.set_viewport(1280., 600.);
    view.set_section(Some(Section::BotActivity));
    view.layout();
    render(&mut view, &workspace);
    let original = (view.list.w, view.panel.area.w);
    let revision = view.revision();
    let x = view.list.x + view.list.w - 2.;
    view.mouse_move(x, 100.);
    assert_eq!(view.cursor_icon(), CursorIcon::ColResize);
    assert!(view.mouse_down(&mut workspace.ws, x, 100., false));
    assert!(view.mouse_move(x + 55., 100.));
    assert!(view.mouse_up(&mut workspace.ws));
    assert_eq!(
        (view.list.w, view.panel.area.w),
        (original.0 + 55., original.1)
    );
    assert_ne!(revision, view.revision());
    let right = view.panel.area.x;
    view.mouse_move(right, 12.);
    assert_eq!(view.cursor_icon(), CursorIcon::ColResize);
    view.mouse_move(right, 100.);
    assert_eq!(view.cursor_icon(), CursorIcon::ColResize);
    assert!(view.mouse_down(&mut workspace.ws, right, 100., false));
    assert!(view.mouse_move(right - 500., 100.));
    assert!(view.mouse_up(&mut workspace.ws));
    assert_eq!(view.panel.area.w, theme::CONTEXT_MAX_W);
    assert_eq!(view.list.w, original.0 + 55.);
    view.set_viewport(1040., 600.);
    assert!(view.body.w >= theme::CONTENT_MIN_W);
    view.set_viewport(800., 600.);
    assert!(view.panel.floating);
    view.mouse_move(view.panel.area.x, 100.);
    assert_ne!(view.cursor_icon(), CursorIcon::ColResize);
    view.set_viewport(1280., 600.);
    assert_eq!(view.panel.area.w, theme::CONTEXT_MAX_W);
    assert!(view.mouse_double_click(&workspace.ws, view.panel.area.x, 100.));
    assert!(view.mouse_double_click(&workspace.ws, view.list.w, 100.));
    assert!(BotsRoster::is_rail(view.list));
    assert_eq!(view.panel.area.w, original.1);
    assert!(view.mouse_double_click(&workspace.ws, view.list.w, 100.));
    assert_eq!((view.list.w, view.panel.area.w), original);
    assert!(view.take_window_request().is_none());
}

#[test]
fn standalone_rail_keeps_inbox_clickable_and_show_all_expands_beside_the_draft() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, row) = launch();
    view.set_viewport(900., 614.);
    render(&mut view, &w);
    let title = t(crate::format::lang(), Words::BotsTitle);
    assert!(
        view.nodes(view.slot)
            .iter()
            .any(|node| node.role == accesskit::Role::Heading
                && node.label.as_deref() == Some(title))
    );
    assert!(view.mouse_down(&mut w.ws, view.list.w, 100., false));
    assert!(view.mouse_move(60., 100.));
    assert!(view.mouse_up(&mut w.ws));
    render(&mut view, &w);
    assert!(BotsRoster::is_rail(view.list));
    assert_eq!(view.body.x, view.list.w);
    let click = |view: &mut Chats, w: &mut Workspace, key| {
        let (x, y) = view
            .roster
            .with_input_frame(view.list, view.list.y, |_, frame| {
                frame.node(key).unwrap().rect.centre()
            });
        assert!(!view.caption_at(x, y));
        view.mouse_move(x, y);
        assert!(view.mouse_down(&mut w.ws, x, y, false));
        view.mouse_up(&mut w.ws);
        assert!(view.take_window_request().is_none());
        render(view, w);
        assert!(BotsRoster::is_rail(view.list));
    };
    click(&mut view, &mut w, roster::row_key(row.id));
    assert_eq!(view.active, Some(row.main_chat));
    type_words(&mut view, &mut w, "keep my draft");
    click(&mut view, &mut w, roster::ALL_THREADS);
    assert!(view.active.is_none() && view.body_view().is_some());
    click(&mut view, &mut w, roster::row_key(row.id));
    let mut bot = crate::bots::tests::bot(row.id, row.home, &row.name, false);
    bot.main_chat = row.main_chat;
    let Visit::Bot(active) = view.visits.get_mut(&row.main_chat).unwrap() else {
        panic!()
    };
    let ids = [
        bot.main_chat,
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
    ];
    view.roster.compact_threads_fixture(active, &bot, &ids, 2);
    render(&mut view, &w);
    assert!(view.thread_menu(row.id, (view.body.x + 20., 48.)));
    let all = view.menu.as_ref().unwrap().popup.items().iter().position(|item| {
        matches!(item, MenuAction::ThreadPick(pick) if pick.key.part == roster::threads::ALL)
    }).unwrap();
    assert!(view.choose(Some(all)));
    render(&mut view, &w);
    assert!(!BotsRoster::is_rail(view.list) && view.roster.lane_expanded());
    assert_eq!(view.active, Some(row.main_chat));
    assert_eq!(text(&mut view), "keep my draft");
}

#[test]
fn peer_caption_buttons_and_own_size_survive_manager_dispatch() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, view, _) = launch();
    let mut manager = ManagerView::Chats(Box::new(view));
    assert_eq!(manager.window_family(), Some("chats"));
    assert!(!manager.is_auxiliary() && !manager.is_container() && !manager.is_global_search());
    assert_eq!(manager.preferred_window_size().unwrap().0, (1280., 760.));
    manager.set_viewport(1090., 680.);
    let close = manager.window_command_bounds().close.unwrap();
    let (x, y) = close.centre();
    assert!(manager.mouse_down(&mut w.ws, x, y, false));
    assert_eq!(manager.take_window_request(), Some(WindowRequest::Close));
    assert!(manager.take_window_request().is_none());
    assert!(manager.key(
        &mut w.ws,
        &Key::Character("\u{17}".into()),
        Some("\u{17}"),
        koru_keys::PRIMARY,
    ));
    assert_eq!(manager.take_window_request(), Some(WindowRequest::Close));
}

#[test]
fn voice_consent_blocks_input_and_rejects_a_click_from_an_earlier_offer() {
    let _theme = crate::tests::lock_theme();
    let (_, mut w, mut view, row) = launch();
    let id = row.main_chat;
    view.open(row, id);
    let slot = ViewSlot::from_raw(3);
    view.seat_accessibility(WindowSlot::from_raw(9), slot);
    let offer = || koru_workspace_host::voice_install::VoiceOffer { terms: vec![] };
    assert!(view.show_voice_consent(offer()));
    let nodes = view.semantics(slot, Publication::Whole);
    let nodes = &nodes[0].children;
    assert_eq!(nodes.len(), 1);
    let old = nodes[0]
        .children
        .iter()
        .find(|n| {
            n.occurrence.part == accessibility::consent_part(koru_ui::confirm::Outcome::Confirm)
        })
        .unwrap()
        .occurrence;
    assert!(view.key(
        &mut w.ws,
        &Key::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(matches!(
        view.take_pane_request(),
        Some(koru_workspace_host::PaneRequest::VoiceConsent(false))
    ));
    assert!(view.show_voice_consent(offer()));
    assert!(!view.accessibility_action(&mut w.ws, old, accesskit::Action::Click, None));
    assert!(view.voice.consent.is_some());
    assert!(view.take_pane_request().is_none());
    assert!(view.ime_target().is_none());
    assert_eq!(view.active, Some(id));
}

#[test]
fn a_picker_and_the_import_receipt_stay_with_the_original_composer() {
    use koru_ai_ui::ComputerPickerKind;
    use koru_workspace_host::PaneRequest;
    let _theme = crate::tests::lock_theme();
    let (_, _, mut view, row) = launch();
    let scope = view.scope.unwrap();
    let first = row.main_chat;
    let second = ChatId::new();
    let path = std::path::PathBuf::from(if cfg!(windows) {
        "C:/sample.txt"
    } else {
        "/sample.txt"
    });
    assert!(view.open(row.clone(), first));
    view.picker = Some((first, ComputerPickerKind::WorkspaceFile));
    assert!(view.ai_computer_path_chosen(path.clone()));
    let Some(PaneRequest::ImportAiWorkspaceFile {
        op,
        workspace,
        path: asked,
    }) = view.take_pane_request()
    else {
        panic!("a request only, no file opened")
    };
    assert_eq!(workspace.as_uuid(), scope.workspace.as_uuid());
    assert_eq!(asked, path);
    assert!(!view.ai_computer_path_chosen(path.clone()));
    assert!(view.open(row, second));
    assert!(view.ai_workspace_file_imported(op, Err("fixture".into())));
    assert!(!view.ai_workspace_file_imported(op, Ok(koru_core::DocumentId::new())));
    assert_eq!(view.active, Some(second));
    assert!(!view.active_chat().unwrap().has_unsent_draft());
    view.picker = Some((second, ComputerPickerKind::WorkspaceFile));
    assert!(view.ai_computer_path_chosen(path.clone()));
    let Some(PaneRequest::ImportAiWorkspaceFile { op, .. }) = view.take_pane_request() else {
        panic!()
    };
    view.picker = Some((second, ComputerPickerKind::File));
    view.bind(Some(Scope {
        workspace: koru_store_core::ids::WorkspaceId::new(),
        ..scope
    }));
    assert!(!view.ai_computer_path_chosen(path));
    assert!(!view.ai_workspace_file_imported(op, Ok(koru_core::DocumentId::new())));
}

fn compact_fixture() -> (Workspace, Chats, RosterBot) {
    let (_, w, peer, row) = launch();
    let mut view = Chats::compact(peer.scope.unwrap());
    view.roster = peer.roster;
    view.set_window_focused(true);
    view.seat_accessibility(WindowSlot::from_raw(17), ViewSlot::from_raw(8));
    (w, view, row)
}

#[test]
fn floating_context_toggles_over_the_chat_and_keeps_the_draft() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut chat, row) = compact_fixture();
    assert!(chat.open(row.clone(), row.main_chat));
    let mut bot = crate::bots::tests::bot(row.id, row.home, &row.name, false);
    bot.main_chat = row.main_chat;
    chat.roster
        .thread_fixture(chat.lane.as_mut().unwrap(), &bot, ChatId::new());
    chat.set_viewport(799., 650.);
    render(&mut chat, &w);
    type_words(&mut chat, &mut w, "keep this");
    let body = chat.body;
    let (_, _, button, _) = chat
        .small()
        .unwrap()
        .view
        .controls()
        .into_iter()
        .find(|(_, label, _, _)| label == t(crate::format::lang(), Words::AiContextDetails))
        .unwrap();
    let (x, y) = button.centre();
    assert!(chat.mouse_down(&mut w.ws, body.x + x, body.y + y, false));
    assert!(chat.requests());
    render(&mut chat, &w);
    assert!(chat.panel.floating);
    assert_eq!(chat.body, body);
    assert_eq!(chat.panel.data.as_ref().unwrap().bot, row.id);
    assert_eq!(chat.section, Some(Section::BotActivity));
    assert!(chat.panel.keys().contains(&library::ACTIVITY_SECTION));
    assert!(chat.pane_action(library::Action::Section(Section::Routines)));
    assert_eq!(chat.panel.data.as_ref().unwrap().section, Section::Routines);
    assert!(chat.panel.area.y >= body.y + button.y + button.h);
    assert!(chat.panel.area.x > body.x);
    assert!(chat.panel.area.x + chat.panel.area.w <= body.x + body.w);
    assert!(chat.pane_action(library::Action::Section(Section::Artifacts)));
    assert!(chat.navigate_history(&w.ws, -1));
    assert!(!chat.panel.floating);
    assert!(chat.navigate_history(&w.ws, 1));
    assert!(chat.panel.floating);
    assert_eq!(
        chat.panel.data.as_ref().unwrap().section,
        Section::Artifacts
    );
    for width in [800., 1100., 599., 600., 799.] {
        chat.set_viewport(width, 650.);
        render(&mut chat, &w);
        assert_eq!(chat.list.w > 0., width >= 600.);
        assert_eq!(chat.panel.floating, width < 800.);
        assert_eq!(chat.section, Some(Section::Artifacts));
        assert_eq!(chat.body.x, chat.list.w);
        assert!(chat.body.w >= 300.);
        if width >= 800. {
            assert_eq!(chat.panel.area.x, chat.body.x + chat.body.w);
            assert_eq!(chat.panel.area.x + chat.panel.area.w, width);
            assert_eq!(chat.panel.area.y, 0.);
        }
        assert_eq!(chat.active, Some(row.main_chat));
    }
    for open in [false, true] {
        assert!(chat.key(
            &mut w.ws,
            &Key::Character("j".into()),
            Some("j"),
            ModifiersState::CONTROL
        ));
        assert_eq!(chat.panel.floating, open);
    }
    chat.set_viewport(360., 520.);
    assert!(chat.panel.floating);
    assert!(chat.panel.area.x >= chat.body.x);
    assert!(chat.panel.area.x + chat.panel.area.w <= chat.body.x + chat.body.w);
    assert!(chat.key(
        &mut w.ws,
        &Key::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(chat.section.is_none());
    assert_eq!(
        chat.active_chat().unwrap().composer_text_for_host_test(),
        "keep this"
    );
}

#[test]
fn floating_split_can_snap_to_the_avatar_rail_and_expand_again() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut chat, row) = compact_fixture();
    chat.set_viewport(900., 614.);
    render(&mut chat, &w);
    let expanded = chat.list.w;
    assert!(chat.mouse_double_click(&w.ws, expanded, 100.));
    render(&mut chat, &w);
    assert!(roster::BotsRoster::is_rail(chat.list));
    assert_eq!(chat.active, Some(row.main_chat));
    assert_eq!(chat.body.x, chat.list.w);
    assert!(chat.mouse_double_click(&w.ws, chat.list.w, 100.));
    assert_eq!(chat.list.w, expanded);
    assert!(chat.mouse_down(&mut w.ws, expanded, 100., false));
    assert!(chat.mouse_move(60., 100.));
    assert!(chat.mouse_up(&mut w.ws));
    assert!(roster::BotsRoster::is_rail(chat.list));
    assert!(chat.show_queue(Default::default()));
    render(&mut chat, &w);
    assert!(roster::BotsRoster::is_rail(chat.list));
    assert_eq!(chat.body.x, chat.list.w);
    let heading = chat
        .chrome
        .as_ref()
        .unwrap()
        .1
        .rect_of("Inbox icon")
        .unwrap();
    chat.roster
        .with_input_frame(chat.list, chat.list.y, |_, frame| {
            let inbox = frame.node(roster::ALL_THREADS).unwrap().rect;
            let bot = frame.node(roster::row_key(row.id)).unwrap().rect;
            assert_eq!((inbox.x, inbox.w, inbox.h), (bot.x, bot.w, bot.h));
            assert_eq!(inbox.w, inbox.h);
            assert_eq!(inbox.x - chat.list.x, 4.);
            assert_eq!(chat.list.x + chat.list.w - inbox.x - inbox.w, 4.);
            assert_eq!(bot.y - (inbox.y + inbox.h), 4.);
            assert_eq!(inbox.centre().1, heading.centre().1);
            assert_eq!(
                frame.hit_at(inbox.x + 2., inbox.y + 2.),
                Some(roster::ALL_THREADS)
            );
            assert!(frame.hit_at(chat.list.x + 2., inbox.centre().1).is_none());
        });
}

#[test]
fn rail_header_picks_a_thread_in_place_and_expands_only_for_show_all() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut chat, row) = compact_fixture();
    let mut bot = crate::bots::tests::bot(row.id, row.home, &row.name, false);
    bot.main_chat = row.main_chat;
    chat.roster
        .inbox_fixture(row.home, vec![], vec![], vec![bot.clone()], 0);
    chat.set_viewport(600., 614.);
    let ids = [
        row.main_chat,
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
    ];
    chat.roster
        .compact_threads_fixture(chat.lane.as_mut().unwrap(), &bot, &ids, 2);
    assert!(chat.mouse_double_click(&w.ws, chat.list.w, 100.));
    for show_all in [false, true] {
        render(&mut chat, &w);
        assert!(roster::BotsRoster::is_rail(chat.list));
        assert!(chat.roster.thread_keys().is_empty());
        let (_, _, chevron, _) = chat
            .small()
            .unwrap()
            .view
            .controls()
            .into_iter()
            .find(|(_, label, _, _)| label == t(crate::format::lang(), Words::BotThreads))
            .unwrap();
        let (x, y) = chevron.centre();
        let (x, y) = (chat.body.x + x, chat.body.y + y);
        chat.roster
            .with_input_frame(chat.list, chat.list.y, |_, frame| {
                let inbox = frame.node(roster::ALL_THREADS).unwrap().rect;
                assert_eq!(inbox.centre().1, y);
            });
        chat.mouse_move(x, y);
        assert!(chat.mouse_down(&mut w.ws, x, y, false));
        chat.mouse_up(&mut w.ws);
        chat.requests();
        let items = chat
            .menu
            .as_ref()
            .expect("header thread picker")
            .popup
            .items();
        let index = items
            .iter()
            .position(|item| match item {
                MenuAction::ThreadPick(pick) if show_all => pick.key.part == roster::threads::ALL,
                MenuAction::ThreadPick(pick) => pick.selected == Some(false),
                _ => false,
            })
            .unwrap();
        assert!(chat.choose(Some(index)));
        chat.requests();
        render(&mut chat, &w);
        assert!(ids[1..].contains(&chat.active.unwrap()));
        assert_eq!(roster::BotsRoster::is_rail(chat.list), !show_all);
        assert_eq!(chat.roster.lane_expanded(), show_all);
    }
}

#[test]
fn shared_bubble_reopens_inbox_before_wide_chat_selection_and_only_in_its_scope() {
    let _theme = crate::tests::lock_theme();
    let (w, mut v, row) = compact_fixture();
    let scope = v.scope.unwrap();
    let memory = InboxMemory::default();
    v.attach_inbox_memory(memory.clone());
    v.set_viewport(900., 614.);
    assert_eq!(v.active, Some(row.main_chat));
    assert!(v.show_queue(Default::default()));
    assert!(!v.request_close());

    let mut reopened = Chats::compact(scope);
    reopened.roster = v.roster;
    reopened.attach_inbox_memory(memory.clone());
    reopened.set_viewport(900., 614.);
    render(&mut reopened, &w);
    assert!(reopened.in_queue && reopened.split_chat() && reopened.active.is_none());
    assert!(!reopened.request_close());

    let mut other = Chats::compact(Scope {
        owner: scope.owner.wrapping_add(1),
        ..scope
    });
    other.attach_inbox_memory(memory);
    assert!(other.on_list());
}

#[test]
fn widening_the_list_opens_a_chat_and_preserves_the_split_in_inbox() {
    assert!(interaction::fits_columns(480., 1.25));
    assert!(!interaction::fits_columns(479., 1.25));
    assert!(!interaction::fits_columns(400., 1.5));
    let _theme = crate::tests::lock_theme();
    let (mut w, mut v, row) = compact_fixture();
    v.set_viewport(599., 614.);
    assert!(v.on_list());
    v.set_viewport(600., 614.);
    render(&mut v, &w);
    assert_eq!(v.active, Some(row.main_chat));
    assert!(v.list.w > 0. && v.body.x >= v.list.w);
    type_words(&mut v, &mut w, "right pane draft");
    assert!(v.navigate_history(&w.ws, -1));
    assert_eq!(v.active, Some(row.main_chat));
    assert!(v.focus == Focus::List);
    assert!(v.roster.press_key(roster::ALL_THREADS));
    assert!(v.requests());
    render(&mut v, &w);
    assert!(v.in_queue && v.list.w > 0. && v.body.x >= v.list.w);
    assert!(v.button_bounds(compact::Button::Back).is_none());
    let (x, y) = v
        .chrome
        .as_ref()
        .unwrap()
        .1
        .rect_of("Inbox icon")
        .unwrap()
        .centre();
    assert!(v.mouse_down(&mut w.ws, x, y, false));
    v.mouse_up(&mut w.ws);
    assert_eq!(v.take_window_request(), Some(WindowRequest::Drag));
    assert!(v.in_queue && v.split_chat());
    assert!(!v.compact_action(compact::Button::Back));
    assert!(v.navigate_history(&w.ws, -1));
    v.set_viewport(650., 614.);
    assert!(v.in_queue && v.split_chat() && v.body.w > 0.);
    assert!(!v.navigate_history(&w.ws, 1));
    assert!(v.queue_target(Some(queue::Target::Return)));
    assert_eq!(v.active, Some(row.main_chat));
    assert_eq!(
        v.active_chat().unwrap().composer_text_for_host_test(),
        "right pane draft"
    );
    v.show_queue(Default::default());
    v.set_viewport(400., 614.);
    assert!(v.button_bounds(compact::Button::Back).is_some());
    assert!(v.navigate_history(&w.ws, -1));
    assert!(v.on_list());
    assert!(v.navigate_history(&w.ws, 1));
    assert!(v.in_queue && !v.split_chat());
    assert!(!v.navigate_history(&w.ws, 1));
}

#[test]
fn wide_inbox_filter_keeps_the_split_and_adds_no_history_step() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut v, row) = compact_fixture();
    assert!(v.show_queue(queue::Open {
        filter: Some(koru_ai_core::bots::queue::Filter::Chats(row.id.as_uuid())),
        ..Default::default()
    }));
    v.set_viewport(950., 614.);
    render(&mut v, &w);
    assert!(v.in_queue && v.body.w > 0. && v.list.w > 0.);
    assert!(v.button_bounds(compact::Button::Back).is_none());
    assert!(!v.navigate_history(&w.ws, 1));
    assert!(v.key(
        &mut w.ws,
        &Key::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    v.requests();
    assert!(v.in_queue && v.body.w > 0. && v.list.w > 0.);
}

#[test]
fn wide_lists_have_an_inbox_while_waiting_for_a_chat_or_when_filtered() {
    let _theme = crate::tests::lock_theme();
    let (_, mut loaded, row) = compact_fixture();
    let mut v = Chats::compact(loaded.scope.unwrap());
    v.set_viewport(900., 614.);
    assert!(v.in_queue && v.body.w > 0. && v.list.w > 0.);
    std::mem::swap(&mut v.roster, &mut loaded.roster);
    assert!(v.select_wide_chat());
    assert_eq!(v.active, Some(row.main_chat));
    v.set_viewport(400., 614.);
    assert!(v.back_to_list());
    assert!(v.roster.press_key(roster::inbox::UNREAD));
    v.set_viewport(900., 614.);
    assert!(v.in_queue && v.body.w > 0. && v.list.w > 0.);
    assert!(v.roster.only_unread());
    let scope = v.scope.unwrap();
    v.bind(Some(Scope {
        owner: scope.owner.wrapping_add(1),
        ..scope
    }));
    assert!(v.in_queue && v.body.w > 0. && v.list.w > 0.);
    assert!(v.active.is_none() && !v.select_wide_chat());
}

#[test]
fn forward_retraces_chat_and_card_but_never_crosses_a_new_visit() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut v, row) = compact_fixture();
    assert!(v.open(row.clone(), row.main_chat));
    render(&mut v, &w);
    type_words(&mut v, &mut w, "keep me");
    let id = koru_ai_core::bots::queue::CardId::Question(uuid::Uuid::new_v4());
    assert!(v.small_mut().unwrap().view.attach(row.main_chat, id));
    assert!(v.navigate_history(&w.ws, -1));
    assert!(v.navigate_history(&w.ws, -1));
    assert!(v.on_list());
    assert!(v.navigate_history(&w.ws, 1));
    assert_eq!(v.active, Some(row.main_chat));
    assert_eq!(
        v.active_chat().unwrap().composer_text_for_host_test(),
        "keep me"
    );
    assert!(v.navigate_history(&w.ws, 1));
    assert!(v.small().unwrap().view.showing_card());
    assert!(!v.navigate_history(&w.ws, 1));
    assert!(v.navigate_history(&w.ws, -1));
    assert!(v.navigate_history(&w.ws, -1));
    assert!(v.open(row.clone(), ChatId::new()));
    assert!(!v.navigate_history(&w.ws, 1));
    assert!(v.navigate_history(&w.ws, -1));
    assert!(v.bind(None));
    assert!(!v.navigate_history(&w.ws, 1));
}

#[test]
fn wide_bubble_selects_threads_in_place_and_returns_to_the_same_draft() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut chat, row) = compact_fixture();
    let mut bot = crate::bots::tests::bot(row.id, row.home, &row.name, false);
    bot.main_chat = row.main_chat;
    chat.roster
        .inbox_fixture(row.home, vec![], vec![], vec![bot.clone()], 0);
    chat.set_viewport(600., 614.);
    assert!(chat.open(row.clone(), row.main_chat));
    let ids = [row.main_chat, ChatId::new(), ChatId::new()];
    chat.roster
        .compact_threads_fixture(chat.lane.as_mut().unwrap(), &bot, &ids, 2);
    render(&mut chat, &w);
    type_words(&mut chat, &mut w, "original draft");
    let (x, y) = chat
        .roster
        .with_input_frame(chat.list, chat.list.y, |_, frame| {
            frame.node(roster::row_key(row.id)).unwrap().rect.centre()
        });
    chat.mouse_move(x, y);
    for part in ["thread-toggle", "thread-open"] {
        let key = chat
            .roster
            .thread_keys()
            .into_iter()
            .find(|k| k.part == part)
            .unwrap();
        let (x, y) = chat
            .roster
            .with_input_frame(chat.list, chat.list.y, |_, frame| {
                frame.node(key).unwrap().rect.centre()
            });
        chat.mouse_move(x, y);
        assert!(chat.mouse_down(&mut w.ws, x, y, false));
        chat.mouse_up(&mut w.ws);
        chat.requests();
        render(&mut chat, &w);
        assert!(chat.list.w > 0. && chat.body.w > 0.);
    }
    assert!(ids[1..].contains(&chat.active.unwrap()));
    assert!(chat.roster.press_key(roster::row_key(row.id)));
    chat.requests();
    assert_eq!(chat.active, Some(row.main_chat));
    assert_eq!(
        chat.active_chat().unwrap().composer_text_for_host_test(),
        "original draft"
    );
}

#[test]
fn split_floating_chats_heading_drags_beside_a_chat_or_inbox_and_keeps_buttons_live() {
    use roster::inbox::{ADD, FILTER, OPTIONS, TITLE};
    let _theme = crate::tests::lock_theme();
    let (mut w, mut chat, row) = compact_fixture();
    chat.set_viewport(1100., 614.);
    assert_eq!(chat.active, Some(row.main_chat));
    for inbox in [false, true] {
        if inbox {
            assert!(chat.show_queue(Default::default()));
        }
        render(&mut chat, &w);
        assert!(chat.split_chat());
        let [title, add, more] =
            chat.roster
                .with_input_frame(chat.list, chat.list.y, |_, frame| {
                    assert!(frame.node(FILTER).is_none());
                    [TITLE, ADD, OPTIONS].map(|key| frame.node(key).unwrap().rect)
                });
        let (_, y) = title.centre();
        for x in [title.x + 4., title.x + title.w - 4.] {
            assert!(chat.mouse_down(&mut w.ws, x, y, false));
            assert_eq!(chat.take_window_request(), Some(WindowRequest::Drag));
            assert!(chat.capture.is_none());
            chat.mouse_up(&mut w.ws);
            assert!(chat.menu.is_none());
        }
        for button in [add, more] {
            let (x, y) = button.centre();
            assert!(chat.mouse_down(&mut w.ws, x, y, false));
            assert!(chat.take_window_request().is_none());
            chat.mouse_up(&mut w.ws);
            chat.requests();
            assert!(chat.menu.is_some());
            chat.choose(None);
        }
        assert_eq!(chat.in_queue, inbox);
    }
}

#[test]
fn floating_chat_back_follows_the_list_without_losing_the_draft() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut chat, row) = compact_fixture();
    assert!(chat.open(row.clone(), row.main_chat));
    render(&mut chat, &w);
    type_words(&mut chat, &mut w, "still here");
    for width in [420., 1000., 420.] {
        chat.set_viewport(width, 614.);
        render(&mut chat, &w);
        let controls = chat.small().unwrap().view.controls();
        let back = controls
            .iter()
            .any(|(_, label, _, _)| label == t(crate::format::lang(), Words::Back));
        assert_eq!(back, !chat.split_chat());
        assert_eq!(chat.active, Some(row.main_chat));
        assert_eq!(
            chat.active_chat().unwrap().composer_text_for_host_test(),
            "still here"
        );
    }
}

#[test]
fn floating_header_drags_from_the_name_without_opening_the_picker() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut chat, row) = compact_fixture();
    assert!(chat.open(row.clone(), row.main_chat));
    assert!(chat.context_button().is_none());
    render(&mut chat, &w);
    let (x, y) = chat.small().unwrap().view.thread_anchor();
    let (x, y) = (x + 8. + chat.body.x, y - 8. + chat.body.y);
    assert!(chat.mouse_down(&mut w.ws, x, y, false));
    assert!(chat.mouse_move(x + 2., y));
    assert!(chat.take_window_request().is_none());
    assert!(chat.mouse_move(x + 12., y));
    assert!(matches!(
        chat.take_window_request(),
        Some(WindowRequest::Drag)
    ));
    chat.mouse_up(&mut w.ws);
    assert!(chat.menu.is_none());
    assert_eq!(chat.active, Some(row.main_chat));
    let (_, _, close, _) = chat
        .small()
        .unwrap()
        .view
        .controls()
        .into_iter()
        .find(|(_, label, _, _)| label == t(crate::format::lang(), Words::ViewerClose))
        .unwrap();
    assert!(chat.mouse_down(&mut w.ws, close.x + 5., close.y + 5., false));
    assert!(chat.header_press.is_none());
    assert!(chat.requests());
    assert_eq!(
        chat.take_float_command(),
        Some(koru_workspace_host::FloatCommand::CloseCompanion)
    );
}

#[test]
fn compact_open_in_main_targets_this_chat_and_only_requests_close_on_acceptance() {
    let _theme = crate::tests::lock_theme();
    let (mut main, w, peer, row) = launch();
    let (mut other, _) = container();
    for personal in [false, true] {
        let mut chat = Chats::compact(peer.scope.unwrap());
        if personal {
            chat.attach_item(row.id.as_uuid());
        }
        chat.roster.listed_for_test(vec![row.clone()]);
        chat.set_window_focused(true);
        assert!(chat.open(row.clone(), row.main_chat));
        render(&mut chat, &w);
        let open = |chat: &mut Chats| {
            let small = &mut chat.small_mut().unwrap().view;
            let key = small
                .controls()
                .into_iter()
                .find(|(_, label, _, _)| label == t(crate::format::lang(), Words::SmallChatOpen))
                .unwrap()
                .0;
            assert!(small.accessible_action(key, accesskit::Action::Click));
            assert!(chat.requests());
            assert!(chat.take_float_command().is_none(), "no premature close");
            let request = chat.take_container_request().unwrap();
            assert!(request.close_on_success);
            request.payload
        };
        assert!(!other.receive_chat_window(open(&mut chat)));
        assert_eq!(chat.active, Some(row.main_chat));
        assert!(main.receive_chat_window(open(&mut chat)));
        assert_eq!(main.tabs().active_tab().view.chat_id(), Some(row.main_chat));
        assert!(chat.handle_chat_request(ChatRequest::AgentSettings));
        assert!(!chat.take_container_request().unwrap().close_on_success);
    }
}

#[test]
fn compact_new_room_owns_focus_waits_for_its_row_and_keeps_drafts_separate() {
    use accesskit::Action;

    let _theme = crate::tests::lock_theme();
    let (mut w, mut v, row) = compact_fixture();
    v.set_viewport(320., 360.);
    v.roster.offer_room_for_test(row.home);
    v.focus_on(Focus::List);
    render(&mut v, &w);
    let press = |v: &mut Chats, w: &mut Workspace, k| {
        assert!(v.key(&mut w.ws, &Key::Named(k), None, ModifiersState::empty()));
        render(v, w);
    };
    press(&mut v, &mut w, NamedKey::F6);
    assert_eq!(v.compact_focus, Some(compact::Button::Create));
    let new_room = v.accessibility_focus(v.slot).unwrap();
    press(&mut v, &mut w, NamedKey::Enter);
    press(&mut v, &mut w, NamedKey::ArrowDown);
    press(&mut v, &mut w, NamedKey::Enter);
    assert!(v.ime_target().is_some());
    assert_eq!(v.nodes(v.slot).len(), 1);
    assert!(!v.perform(new_room, Action::Click, None));
    type_words(&mut v, &mut w, "discard");
    render(&mut v, &w);
    let discarded = v.accessibility_focus(v.slot).unwrap();
    press(&mut v, &mut w, NamedKey::Escape);
    assert!(v.on_list() && v.roster.room_form().is_none());
    assert_eq!(v.accessibility_focus(v.slot), Some(new_room));
    assert!(v.take_float_command().is_none());
    assert!(v.perform(new_room, Action::Click, None));
    assert!(v.choose(Some(1)));
    render(&mut v, &w);
    assert!(!v.perform(discarded, Action::Focus, None));
    type_words(&mut v, &mut w, "Planning");
    // Enter the filter and first choice, select both, then pick the second lead.
    for k in [
        NamedKey::Enter,
        NamedKey::Enter,
        NamedKey::Space,
        NamedKey::Tab,
        NamedKey::Space,
        NamedKey::Tab,
        NamedKey::Enter,
        NamedKey::Tab,
        NamedKey::Enter,
    ] {
        press(&mut v, &mut w, k);
    }
    let dialog = v.nodes(v.slot).pop().unwrap();
    let create = dialog
        .children
        .iter()
        .find(|n| n.label.as_deref() == Some(t(crate::format::lang(), Words::RoomCreate)))
        .unwrap();
    let (x, y) = create.bounds.unwrap().centre();
    assert!(x > 0. && y > 0. && x < 320. && y < 360.);
    assert!(v.perform(create.occurrence, Action::Click, None));
    let id = ChatId::new();
    let room = v.roster.accept_room_for_test(id);
    assert_eq!(room.title, "Planning");
    assert!(!v.requests());
    assert_eq!(v.opening_room, Some(id));
    let lead = &room.room.participants[1];
    let expected = format!(
        "{} ({})",
        lead.name,
        t(crate::format::lang(), Words::RoomPaneLead)
    );
    let bots = room
        .room
        .participants
        .iter()
        .map(|p| crate::bots::tests::bot(BotId::from_uuid(p.bot_id), row.home, &p.name, false))
        .collect();
    v.roster
        .inbox_fixture(row.home, vec![room], vec![], bots, 0);
    assert!(v.requests());
    render(&mut v, &w);
    assert_eq!(v.opening_room, None);
    assert_eq!(v.active, Some(id));
    assert!(v.small().unwrap().room);
    assert!(
        v.nodes(v.slot)
            .iter()
            .any(|n| n.label.as_deref().is_some_and(|s| s.contains(&expected)))
    );
    assert!(!v.perform(create.occurrence, Action::Click, None));
    type_words(&mut v, &mut w, "private draft");
    assert!(v.back_to_list());
    let bot = v.roster.bots()[0].clone();
    assert!(v.open(bot.clone(), bot.main_chat));
    render(&mut v, &w);
    assert!(!v.active_chat().unwrap().has_unsent_draft());
    type_words(&mut v, &mut w, "other draft");
    assert!(v.back_to_list());
    assert!(v.roster.press_key(roster::inbox::room_key(id.as_uuid())));
    assert!(v.requests());
    assert_eq!(
        v.active_chat().unwrap().composer_text_for_host_test(),
        "private draft"
    );
    assert!(v.back_to_list());
    assert!(v.open(bot.clone(), bot.main_chat));
    assert_eq!(
        v.active_chat().unwrap().composer_text_for_host_test(),
        "other draft"
    );
}

#[test]
fn compact_list_stays_pinned_opens_needs_you_and_retires_the_toolbar() {
    let _theme = crate::tests::lock_theme();
    use compact::Button;
    use koru_workspace_host::FloatCommand;
    let (mut w, mut v, _) = compact_fixture();
    assert!(v.floating_companion());
    assert!(v.on_list());
    assert_eq!(v.window_family(), None);
    for (width, height) in [(320., 360.), (400., 614.)] {
        v.set_viewport(width, height);
        render(&mut v, &w);
        assert_eq!(v.list.w, width);
        assert!(v.body_view().is_none());
        assert_eq!(v.body.w, 0.);
        assert!(v.chrome.as_ref().unwrap().1.diagnostics.is_empty());
        for &b in v.buttons() {
            let rect = v.button_bounds(b).unwrap();
            assert!(rect.x >= 0. && rect.x + rect.w <= width && rect.y + rect.h <= v.list.y);
        }
    }
    assert_eq!(v.roster.waiting_count(), Some(4));
    assert!(v.roster.press_key(roster::inbox::UNREAD));
    render(&mut v, &w);
    assert!(v.roster.keyboard_stops().contains(&roster::ALL_THREADS));
    assert!(v.key(
        &mut w.ws,
        &Key::Named(NamedKey::F6),
        None,
        ModifiersState::empty()
    ));
    assert!(!v.buttons().contains(&Button::Unread));
    assert_eq!(v.compact_focus, Some(Button::Create));
    let former = v.accessibility_focus(v.slot).unwrap();
    assert!(v.nodes(v.slot).iter().any(|n| n.occurrence == former));
    assert!(v.roster.press_key(roster::ALL_THREADS));
    assert!(v.requests());
    render(&mut v, &w);
    assert!(v.in_queue && v.active.is_none() && v.body_view().is_some());
    assert!(v.compact_action(Button::Pin));
    assert_eq!(v.take_window_request(), Some(WindowRequest::TogglePin));
    v.set_pinned(true);
    v.set_window_focused(false);
    assert_eq!(v.compact_label(Button::Pin), Words::FloatUnpinWindow);
    assert_eq!(v.take_float_command(), None);
    v.set_pinned(false);
    assert_eq!(v.compact_label(Button::Pin), Words::FloatKeepOnTop);
    assert_eq!(v.list.w, 0.);
    assert!(!v.perform(former, accesskit::Action::Click, None));
    assert!(v.key(
        &mut w.ws,
        &Key::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(v.on_list());
    assert!(!v.perform(former, accesskit::Action::Click, None));
    assert!(v.compact_action(Button::Open));
    assert!(v.take_wants_new_window().unwrap().is::<Open>());
    assert!(v.compact_action(Button::Dock));
    assert_eq!(v.take_float_command(), Some(FloatCommand::Dock));
    assert!(v.compact_action(Button::Close));
    assert_eq!(v.take_float_command(), Some(FloatCommand::CloseCompanion));
}

#[test]
fn compact_back_shows_three_and_surfaces_a_reply_beyond_the_three() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut v, row) = compact_fixture();
    let mut bot = crate::bots::tests::bot(row.id, row.home, &row.name, false);
    bot.main_chat = row.main_chat;
    assert!(v.open(row.clone(), row.main_chat));
    render(&mut v, &w);
    type_words(&mut v, &mut w, "retained");
    let back = v
        .small()
        .unwrap()
        .view
        .controls()
        .into_iter()
        .find(|(_, label, _, _)| label == t(crate::format::lang(), Words::Back))
        .unwrap()
        .0;
    assert!(
        v.small_mut()
            .unwrap()
            .view
            .accessible_action(back, accesskit::Action::Click)
    );
    assert!(v.requests() && v.on_list());
    let ids = [
        row.main_chat,
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
    ];
    let assigned = ids[4];
    let rows = |v: &Chats| {
        v.roster
            .thread_keys()
            .into_iter()
            .filter(|k| k.part == "thread-open")
            .collect::<Vec<_>>()
    };
    let action = |v: &mut Chats, part: &str| {
        let k = v
            .roster
            .thread_keys()
            .into_iter()
            .find(|k| k.part == part)
            .unwrap();
        assert!(v.roster.press_key(k));
    };
    for position in [1, 2] {
        let lane = v.lane.as_mut().unwrap();
        v.roster.compact_threads_fixture(lane, &bot, &ids, position);
        assert_eq!(
            crate::mainview::thread_unread(&lane.thread_list().activity[&assigned], false),
            position == 2
        );
        render(&mut v, &w);
        if position == 1 {
            assert!(rows(&v).is_empty());
            action(&mut v, "thread-toggle");
        }
        assert_eq!(rows(&v).len(), 3);
    }
    action(&mut v, "thread-all");
    v.requests();
    assert_eq!(rows(&v).len(), 4);
    render(&mut v, &w);
    assert!(v.buttons().is_empty());
    assert_eq!(v.list.y, 0.);
    action(&mut v, "thread-options");
    assert!(v.requests());
    let menu = v.menu.as_ref().unwrap().popup.items();
    assert!(menu.contains(&MenuAction::BotSettings));
    assert!(!menu.contains(&MenuAction::BotNewConversation));
    if koru_window::non_activating::is_supported() {
        assert!(matches!(menu[0], MenuAction::ShowBotBubble(_)));
        assert!(menu[0].label().contains(&row.name));
        assert_eq!(menu[0].icon(), Some(koru_draw::icons::PICTURE_IN_PICTURE));
    }
    v.menu = None;
    for part in [
        "thread-search",
        "thread-filter-all",
        "thread-assigned",
        "thread-routines",
        "thread-back",
    ] {
        assert!(
            v.roster.thread_keys().iter().any(|k| k.part == part),
            "{part}"
        );
    }
    let last = rows(&v)[3];
    assert!(v.roster.press_key(last));
    assert!(v.requests());
    assert_eq!(v.active, Some(assigned));
    render(&mut v, &w);
    assert!(
        v.small()
            .unwrap()
            .view
            .controls()
            .iter()
            .any(|(_, s, _, _)| s.contains("Current page title"))
    );
    assert!(v.back_to_list());
    action(&mut v, "thread-back");
    assert_eq!(rows(&v).len(), 3);
    assert!(v.open(row.clone(), row.main_chat));
    render(&mut v, &w);
    let (x, y) = v.small().unwrap().view.thread_anchor();
    assert!(v.mouse_down(&mut w.ws, x + 8., y - 8., false));
    assert!(v.menu.is_none());
    assert!(v.mouse_up(&mut w.ws));
    assert!(v.menu.take().is_some(), "a click still opens the picker");
    let picker = v
        .small()
        .unwrap()
        .view
        .controls()
        .into_iter()
        .find(|(_, label, _, _)| label == t(crate::format::lang(), Words::BotThreads))
        .unwrap()
        .0;
    assert!(
        v.small_mut()
            .unwrap()
            .view
            .accessible_action(picker, accesskit::Action::Click)
    );
    assert!(v.requests());
    let items = v.menu.as_ref().unwrap().popup.items();
    assert!(
        matches!(items[0], MenuAction::ThreadPick(pick) if pick.key.part == roster::threads::NEW)
    );
    assert_eq!(items[1], MenuAction::Divider);
    assert!(matches!(items[2], MenuAction::ThreadPick(pick) if pick.selected == Some(true)));
    assert_eq!(items.last(), Some(&MenuAction::ThreadDetails));
    assert_eq!(
        items
            .iter()
            .filter(|item| matches!(item, MenuAction::ThreadPick(pick) if pick.selected.is_some()))
            .count(),
        4
    );
    assert!(v.choose(Some(3)));
    assert!(v.requests());
    assert_eq!(v.active, Some(ids[1]));
    assert!(v.thread_menu(row.id, (40., 46.)));
    let all = v.menu.as_ref().unwrap().popup.items().iter().position(|item| matches!(item, MenuAction::ThreadPick(pick) if pick.key.part == roster::threads::ALL)).unwrap();
    assert!(v.choose(Some(all)));
    assert!(v.on_list() && v.roster.lane_expanded());
    assert_eq!(v.roster.current_thread(row.id), Some(ids[1]));
    v.set_viewport(960., 614.);
    render(&mut v, &w);
    assert!(v.split_chat() && v.roster.lane_expanded());
    assert_eq!(v.active, Some(ids[1]));
    assert!(v.thread_menu(row.id, (v.body.x + 40., 46.)));
    assert!(v.choose(Some(all)));
    assert_eq!(v.active, Some(ids[1]));
    assert!(v.roster.lane_expanded() && v.list.w > 0. && v.body.w > 0.);
    v.set_viewport(400., 614.);
    assert!(v.open(row.clone(), row.main_chat));
    assert_eq!(
        v.small()
            .unwrap()
            .view
            .surface()
            .composer_text_for_host_test(),
        "retained"
    );
    assert!(v.bind(Some(Scope {
        workspace: koru_store_core::ids::WorkspaceId::new(),
        ..v.scope.unwrap()
    })));
    assert!(v.on_list() && v.lane.is_none() && v.roster.thread_keys().is_empty());
}

#[test]
fn compact_nested_room_keeps_the_members_own_sidebar() {
    let _theme = crate::tests::lock_theme();
    let (workspace, mut view, row) = compact_fixture();
    let mut member = crate::bots::tests::bot(row.id, row.home, &row.name, false);
    member.main_chat = row.main_chat;
    let lead = crate::bots::tests::bot(BotId::mint(), row.home, "Lead", false);
    let chat = ChatId::new();
    let mut room = room_fixture(&RosterBot::from(lead.clone()), chat);
    room.room.participants.push(ReferenceParticipant {
        bot_id: member.id.as_uuid(),
        name: row.name.clone(),
        avatar: Some(row.avatar),
        active: true,
        deleted: false,
    });
    view.roster.inbox_fixture(
        row.home,
        vec![room],
        vec![],
        vec![member.clone(), lead.clone()],
        0,
    );
    view.set_viewport(960., 614.);
    assert!(view.open(row.clone(), row.main_chat));
    render(&mut view, &workspace);
    view.roster.compact_threads_fixture(
        view.lane.as_mut().unwrap(),
        &member,
        &[row.main_chat, chat],
        1,
    );
    assert!(view.roster.view_all_threads(row.id));
    let target = view
        .roster
        .thread_keys()
        .into_iter()
        .find(|key| key.part == roster::threads::ROW)
        .unwrap();
    assert!(view.roster.press_key(target));
    assert!(view.thread_requests());
    assert_eq!(view.active, Some(chat));
    assert!(
        view.small()
            .is_some_and(|open| open.room && open.bot.id == lead.id)
    );
    assert_eq!(
        view.lane.as_ref().and_then(|lane| lane.bot()),
        Some(member.id)
    );
    assert_eq!(view.roster.current_thread(member.id), Some(chat));
    assert!(view.roster.lane_expanded());
    assert!(view.roster.thread_keys().contains(&target));
}

#[test]
fn view_all_threads_reveals_the_bots_sidebar_from_another_navigator() {
    let _theme = crate::tests::lock_theme();
    let (mut main, _, _, row) = launch();
    main.explore.show_library();
    assert!(main.choose_bot_roster_action(Some(row.id), MenuAction::BotViewAllThreads));
    assert!(main.explore.showing_bots());
    assert!(
        matches!(&main.tabs().active_tab().view, TabView::Bot(view) if view.bot() == Some(row.id))
    );
}

#[test]
fn compact_row_menu_opens_the_bot_sidebar() {
    let _theme = crate::tests::lock_theme();
    let (w, mut view, row) = compact_fixture();
    view.set_viewport(400., 614.);
    render(&mut view, &w);
    assert!(view.roster.press_key(roster::more_key(row.id)));
    assert!(view.requests());
    let index = view
        .menu
        .as_ref()
        .unwrap()
        .popup
        .items()
        .iter()
        .position(|action| *action == MenuAction::BotViewAllThreads)
        .unwrap();
    assert!(view.choose(Some(index)));
    view.requests();
    assert!(view.on_list());
    assert!(view.roster.lane_expanded());
    assert_eq!(view.lane.as_ref().and_then(|v| v.bot()), Some(row.id));
}

#[test]
fn compact_all_threads_finds_the_same_assignment_after_it_leaves_in_progress() {
    use accesskit::{Action, ActionData};
    use koru_ai_core::bots::threads::State;
    let _theme = crate::tests::lock_theme();
    let (w, mut v, row) = compact_fixture();
    v.set_viewport(380., 614.);
    let mut bot = crate::bots::tests::bot(row.id, row.home, &row.name, false);
    bot.main_chat = row.main_chat;
    v.roster
        .inbox_fixture(row.home, vec![], vec![], vec![bot.clone()], 0);
    assert!(v.open(row.clone(), row.main_chat));
    assert!(v.back_to_list());
    let assigned = ChatId::new();
    let ids = [
        row.main_chat,
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
        assigned,
    ];
    let lane = v.lane.as_mut().unwrap();
    v.roster.compact_threads_fixture(lane, &bot, &ids, 2);
    let mut thread = lane.thread_list().activity[&assigned].clone();
    render(&mut v, &w);
    let chevron = v
        .roster
        .thread_keys()
        .into_iter()
        .find(|k| k.part == "thread-toggle")
        .unwrap();
    assert!(v.roster.press_key(chevron));
    assert_eq!(
        v.roster
            .thread_keys()
            .iter()
            .filter(|k| k.part == "thread-open")
            .count(),
        3
    );
    assert_eq!(v.roster.waiting_count(), Some(0));
    assert!(v.roster.press_key(roster::ALL_THREADS));
    assert!(v.requests() && v.in_queue);
    thread.state = State::Working;
    v.queue
        .as_mut()
        .unwrap()
        .compact_progress_fixture(&bot, &thread);
    render(&mut v, &w);
    let lang = crate::format::lang();
    let named = |v: &Chats, text: &str| {
        v.nodes(v.slot)
            .into_iter()
            .filter(|n| n.label.as_deref().is_some_and(|s| s.contains(text)))
            .map(|n| n.occurrence)
            .collect::<Vec<_>>()
    };
    let tab = |v: &Chats, word| {
        let label = t(lang, word);
        v.nodes(v.slot)
            .into_iter()
            .find(|n| {
                n.label
                    .as_deref()
                    .is_some_and(|s| s == label || s.starts_with(&format!("{label} · ")))
            })
            .unwrap()
            .occurrence
    };
    let old = named(&v, &thread.title);
    assert_eq!(old.len(), 1);
    thread.state = State::Quiet;
    v.queue
        .as_mut()
        .unwrap()
        .compact_progress_fixture(&bot, &thread);
    render(&mut v, &w);
    assert!(named(&v, &thread.title).is_empty());
    assert!(!v.perform(old[0], Action::Click, None));
    v.queue.as_mut().unwrap().compact_all_fixture(&thread, "");
    render(&mut v, &w);
    assert_eq!(named(&v, "Planning room").len(), 1, "one Room");
    let room = named(&v, "Planning room")[0];
    let search = tab(&v, Words::QueueSearch);
    assert!(v.perform(
        search,
        Action::SetValue,
        Some(&ActionData::Value("research".into()))
    ));
    v.queue
        .as_mut()
        .unwrap()
        .compact_all_fixture(&thread, "research");
    render(&mut v, &w);
    let hits = named(&v, "Weekly research");
    assert!(named(&v, "Planning room").is_empty());
    assert_eq!(hits.len(), 1);
    assert!(v.perform(hits[0], Action::Click, None));
    assert!(v.requests());
    assert_eq!(v.active, Some(assigned));
    render(&mut v, &w);
    assert!(
        v.small()
            .unwrap()
            .view
            .controls()
            .iter()
            .any(|(_, label, _, _)| label.contains("Current page title"))
    );
    assert!(!v.perform(room, Action::Click, None));
    assert!(v.navigate_history(&w.ws, -1));
    render(&mut v, &w);
    assert!(v.in_queue && v.active.is_none());
    assert_eq!(named(&v, "Weekly research").len(), 1);
    assert!(named(&v, "Planning room").is_empty());
    assert!(v.navigate_history(&w.ws, 1));
    assert_eq!(v.active, Some(assigned));
}

#[test]
fn floating_headers_explain_their_buttons_and_mouse_back_preserves_the_draft() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut v, row) = compact_fixture();
    assert!(v.open(row.clone(), row.main_chat));
    render(&mut v, &w);
    type_words(&mut v, &mut w, "retained");
    let controls = v.small().unwrap().view.controls();
    let mut buttons = vec![
        Words::Back,
        Words::BotThreads,
        Words::AiContextDetails,
        Words::SmallChatOpen,
        Words::ViewerClose,
    ];
    if koru_window::non_activating::is_supported() {
        buttons.push(Words::SmallChatFloat);
    }
    for word in buttons {
        let label = t(crate::format::lang(), word);
        let (_, _, rect, _) = controls
            .iter()
            .find(|(_, name, _, _)| name == label)
            .unwrap();
        let (x, y) = rect.centre();
        v.mouse_move(x + v.body.x, y + v.body.y);
        assert_eq!(v.list_tip.label(), Some(label));
    }
    assert!(!v.navigate_history(&w.ws, 1));
    let id = koru_ai_core::bots::queue::CardId::Question(uuid::Uuid::new_v4());
    assert!(v.small_mut().unwrap().view.attach(row.main_chat, id));
    render(&mut v, &w);
    assert!(v.navigate_history(&w.ws, -1));
    assert!(v.active_chat().is_some());
    assert!(v.navigate_history(&w.ws, -1));
    assert!(v.on_list());
    assert!(v.list_tip.label().is_none());
    render(&mut v, &w);
    for &b in v.buttons() {
        let (x, y) = v.button_bounds(b).unwrap().centre();
        v.mouse_move(x, y);
        assert_eq!(
            v.list_tip.label(),
            Some(t(crate::format::lang(), v.compact_label(b)))
        );
    }
    assert!(v.open(row.clone(), row.main_chat));
    assert_eq!(
        v.active_chat().unwrap().composer_text_for_host_test(),
        "retained"
    );
}

#[test]
fn compact_card_and_chat_escape_separately_with_a_draft_and_old_controls_retire() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut v, row) = compact_fixture();
    assert!(v.open(row.clone(), row.main_chat));
    render(&mut v, &w);
    type_words(&mut v, &mut w, "remain");
    let id = koru_ai_core::bots::queue::CardId::Question(uuid::Uuid::new_v4());
    let s = v.small_mut().unwrap();
    assert_eq!(s.view.surface().shown_chat_id(), Some(row.main_chat));
    assert!(s.view.attach(row.main_chat, id));
    render(&mut v, &w);
    assert!(v.active_chat().is_none());
    let retired = v
        .nodes(v.slot)
        .into_iter()
        .find(|n| n.label.as_deref() == Some(t(crate::format::lang(), Words::Back)))
        .unwrap()
        .occurrence;
    assert!(v.key(
        &mut w.ws,
        &Key::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    render(&mut v, &w);
    assert!(!v.perform(retired, accesskit::Action::Click, None));
    assert_eq!(
        v.active_chat().unwrap().composer_text_for_host_test(),
        "remain"
    );
    assert!(v.take_float_command().is_none());
    assert!(v.key(
        &mut w.ws,
        &Key::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert_eq!(
        v.take_float_command(),
        Some(koru_workspace_host::FloatCommand::CloseCompanion)
    );
}

#[test]
fn standalone_keeps_the_bots_rail_slot_shortcut_and_sidebar_selection() {
    use crate::panes::explore::NavigatorMode;
    let _theme = crate::tests::lock_theme();
    let (mut main, _, mut peer, _) = launch();
    let before = main.explore.rail_modes();
    assert!(before.contains(&NavigatorMode::Bots));
    main.explore.show_bots();
    let shortcut = main.explore.rail_shortcut(NavigatorMode::Bots);
    assert!(!main.sync_standalone_chats(true));
    assert!(main.explore.showing_bots());
    assert_eq!(main.explore.rail_modes(), before);
    assert_eq!(main.explore.rail_shortcut(NavigatorMode::Bots), shortcut);
    peer.set_viewport(1100., 700.);
    assert!(peer.list_menu(roster::inbox::OPTIONS));
    let dock = peer
        .menu
        .as_ref()
        .unwrap()
        .popup
        .items()
        .iter()
        .position(|a| *a == MenuAction::ChatList(Words::FloatChatDock))
        .unwrap();
    assert!(peer.choose(Some(dock)));
    let request = peer.take_container_request().unwrap();
    assert!(request.close_on_success);
    assert!(main.receive_chat_window(request.payload));
    assert!(main.explore.showing_bots());
    assert_eq!(main.explore.rail_modes(), before);
    assert!(!main.sync_standalone_chats(true));
    assert_eq!(main.explore.rail_shortcut(NavigatorMode::Bots), shortcut);
    let rail = koru_draw::geometry::Rect::new(0., 0., 48., 1800.);
    assert_eq!(main.explore.nudge_rail_view(rail, 1, true), Some(0));
    assert!(!main.sync_standalone_chats(false));
    let mut reordered = before;
    reordered.swap(0, 1);
    assert_eq!(main.explore.rail_modes(), reordered);
}

#[test]
fn rail_exposes_float_only_on_passive_hosts_and_refuses_stale_actions() {
    let (mut main, _) = container();
    use koru_workspace_host::FloatCommand;
    let open = MenuAction::FloatChat(Words::FloatChatOpen);
    let focus = MenuAction::FloatChat(Words::FloatChatFocus);
    let dock = MenuAction::FloatChat(Words::FloatChatOn);
    let supported = koru_window::non_activating::is_supported();
    assert_eq!(main.window_commands().contains(&open), supported);
    assert_eq!(main.choose_bot_roster_action(None, open), supported);
    assert_eq!(
        main.take_float_command(),
        supported.then_some(FloatCommand::Show)
    );
    assert!(main.sync_workspace_float(true, false, false));
    assert!(!main.choose_bot_roster_action(None, open));
    assert_eq!(main.choose_bot_roster_action(None, focus), supported);
    assert_eq!(
        main.take_float_command(),
        supported.then_some(FloatCommand::Focus)
    );
    assert_eq!(main.choose_bot_roster_action(None, dock), supported);
    assert_eq!(
        main.take_float_command(),
        supported.then_some(FloatCommand::Dock)
    );
    assert!(main.sync_workspace_float(false, false, false));
    assert!(!main.choose_bot_roster_action(None, dock));
}

#[test]
fn personal_window_keeps_drafts_independent_and_its_close_addresses_one_bot() {
    use koru_workspace_host::{FloatCommand, ItemAction};
    let _theme = crate::tests::lock_theme();
    let (mut w, mut shared, row) = compact_fixture();
    let home = shared.scope.unwrap();
    let mut own = Chats::compact(home);
    own.attach_item(row.id.as_uuid());
    own.set_window_focused(true);
    assert_eq!(own.selected, Some(row.id.as_uuid()));
    assert_ne!(own.companion_item(), shared.companion_item());
    own.roster.listed_for_test(vec![row.clone()]);
    for (chat, text) in [(&mut own, "single"), (&mut shared, "shared")] {
        assert!(chat.open(row.clone(), row.main_chat));
        render(chat, &w);
        type_words(chat, &mut w, text);
    }
    assert!(!own.is_auxiliary());
    assert!(own.bind(None));
    assert!(own.is_auxiliary());
    assert!(!own.visible_after_restore());
    assert!(own.active.is_none() && own.small().is_none());
    assert!(!own.sync_workspace_float(true, true, false));
    assert!(own.bind(Some(home)));
    // Even an immediate tray restore waits for the icon's fresh roster.
    assert!(own.is_auxiliary());
    assert!(!own.visible_after_restore());
    assert!(own.sync_workspace_float(true, true, false));
    assert!(own.visible_after_restore());
    assert!(!own.is_auxiliary());
    assert!(own.sync_workspace_float(false, true, false));
    assert!(!own.visible_after_restore());
    assert!(own.is_auxiliary());
    assert!(own.sync_workspace_float(true, true, false));
    own.roster.listed_for_test(vec![row.clone()]);
    assert_eq!(own.selected, Some(row.id.as_uuid()));
    assert!(own.open(row.clone(), row.main_chat));
    render(&mut own, &w);
    for (chat, text) in [(&own, "single"), (&shared, "shared")] {
        assert_eq!(
            chat.small()
                .unwrap()
                .view
                .surface()
                .composer_text_for_host_test(),
            text
        );
    }
    assert!(own.close_compact());
    assert!(
        matches!(own.take_float_command(),Some(FloatCommand::Item{id,action:ItemAction::Close,..}) if id==row.id.as_uuid())
    );
    assert_eq!(shared.active, Some(row.main_chat));
}

#[test]
fn diagnostics_download_from_the_companion_menu_forwards_the_selected_bot() {
    let _theme = crate::tests::lock_theme();
    let (workspace, mut view, row) = compact_fixture();
    view.set_viewport(400., 614.);
    render(&mut view, &workspace);
    // Local bots do not show Download diagnostics until they are in the cloud.
    assert!(view.roster.press_key(roster::more_key(row.id)));
    assert!(view.requests());
    assert!(
        !view
            .menu
            .as_ref()
            .unwrap()
            .popup
            .items()
            .contains(&MenuAction::BotDownloadDiagnostics)
    );
    view.menu = None;
    view.roster.set_bot_cloud_statuses(
        [(
            row.id,
            roster::BotCloudStatus {
                pod_name: "Koru Pod".into(),
                queued: None,
            },
        )]
        .into_iter()
        .collect(),
    );
    assert!(view.roster.press_key(roster::more_key(row.id)));
    assert!(view.requests());
    let action = view
        .menu
        .as_ref()
        .unwrap()
        .popup
        .items()
        .iter()
        .position(|item| *item == MenuAction::BotDownloadDiagnostics)
        .unwrap();
    assert!(view.choose(Some(action)));
    let request = view.take_container_request().unwrap();
    let (_, forwarded) = *request.payload.downcast::<(Scope, Forward)>().unwrap();
    assert!(
        matches!(forwarded, Forward::BotAction(bot, MenuAction::BotDownloadDiagnostics) if bot == row.id)
    );
}

#[test]
fn personal_menu_floats_from_chat_and_the_list_starts_a_thread_without_a_dock() {
    use koru_workspace_host::{FloatCommand, ItemAction};
    let _theme = crate::tests::lock_theme();
    let (w, mut v, row) = compact_fixture();
    assert!(v.open(row.clone(), row.main_chat));
    render(&mut v, &w);
    assert!(v.current_menu((24., 45.)));
    assert!(
        v.menu
            .as_ref()
            .unwrap()
            .popup
            .items()
            .contains(&MenuAction::BotSettings)
    );
    let action = |v: &Chats, word| {
        v.menu
            .as_ref()
            .unwrap()
            .popup
            .items()
            .iter()
            .position(|item| *item == MenuAction::FloatChat(word))
    };
    let pin = action(&v, Words::SmallChatFloat);
    if !koru_window::non_activating::is_supported() {
        assert!(pin.is_none());
        return;
    }
    assert!(pin.is_some());
    assert!(v.choose(pin));
    assert!(
        matches!(v.take_float_command(),Some(FloatCommand::Item{id,action:ItemAction::Pin(None),..}) if id==row.id.as_uuid())
    );
    assert!(v.sync_floating_items(&[row.id.as_uuid()]));
    assert!(v.back_to_list());
    render(&mut v, &w);
    assert!(v.roster.press_key(roster::more_key(row.id)));
    assert!(v.requests());
    assert!(action(&v, Words::FloatBotBack).is_none());
    assert!(action(&v, Words::SmallChatFloat).is_none());
    let items = v.menu.as_ref().unwrap().popup.items();
    assert_eq!(items[0], MenuAction::ChatList(Words::ChatsPin));
    assert_eq!(items[1], MenuAction::Divider);
    assert_eq!(items[2], MenuAction::BotNewConversation);
    assert!(items.contains(&MenuAction::BotViewAllThreads));
    assert!(!items.contains(&MenuAction::BotDownloadDiagnostics));
    assert!(!items.contains(&MenuAction::Inbox(koru_chats_ui::inbox::ChatCommand::Find)));
    assert!(v.choose(Some(2)));
    assert_eq!(v.active, Some(row.main_chat));
    assert_eq!(v.pending_thread, Some(row.id));
    assert!(v.back_to_list());
    assert_eq!(v.pending_thread, None);
    assert!(v.take_float_command().is_none());
    assert!(v.sync_floating_items(&[]));
    render(&mut v, &w);
    assert!(v.roster.press_key(roster::more_key(row.id)));
    assert!(v.requests());
    let items = v.menu.as_ref().unwrap().popup.items();
    assert_eq!(items[0], MenuAction::ChatList(Words::ChatsPin));
    assert_eq!(items[2], MenuAction::BotNewConversation);
    assert_eq!(items[3], MenuAction::FloatChat(Words::SmallChatFloat));
    assert_eq!(
        items[3].label(),
        MenuAction::FloatChat(Words::FloatChatOpen).label()
    );
    assert!(v.choose(Some(3)));
    assert!(
        matches!(v.take_float_command(),Some(FloatCommand::Item{id,action:ItemAction::Pin(None),..}) if id==row.id.as_uuid())
    );
}

#[test]
fn profile_companion_rechecks_access_returns_to_list_and_keeps_drafts_in_their_visit() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut own, row) = compact_fixture();
    let home = own.scope.unwrap();
    let profile = koru_core::ProfileId::from_uuid(home.profile);
    let a = koru_core::WorkspaceId::from_uuid(home.workspace.as_uuid());
    let b = koru_core::WorkspaceId::new();
    own.attach_item(row.id.as_uuid());
    own.set_profile_item(Some(a));
    let key = own.companion_item();
    assert!(matches!(
        key,
        Some(koru_workspace_host::FloatingWindow::Item {
            workspace: None,
            ..
        })
    ));
    assert!(own.open(row.clone(), row.main_chat));
    render(&mut own, &w);
    type_words(&mut own, &mut w, "in A");
    let old = own.accessibility_focus(own.slot).unwrap();
    assert!(own.set_pane_context(vec![], profile, vec![], Some(b)));
    assert!(own.is_auxiliary() && own.scope.is_none() && !own.visible_after_restore());
    assert!(!own.perform(old, accesskit::Action::Focus, None));
    assert!(own.sync_workspace_float(true, true, false));
    assert!(own.on_list() && own.selected.is_none());
    assert_eq!(own.scope.unwrap().workspace.as_uuid(), b.as_uuid());
    assert_eq!(own.companion_item(), key);
    assert!(own.open(row.clone(), row.main_chat));
    render(&mut own, &w);
    assert!(!own.active_chat().unwrap().has_unsent_draft());
    type_words(&mut own, &mut w, "in B");
    // Revoking in B must retire the old editor before tray restore.
    assert!(own.sync_workspace_float(false, true, false));
    assert!(own.scope.is_none() && own.is_auxiliary() && own.active.is_none());
    own.set_pane_context(vec![], koru_core::ProfileId::new(), vec![], Some(b));
    assert!(!own.sync_workspace_float(true, true, false));
    assert!(!own.visible_after_restore());
    own.set_pane_context(vec![], profile, vec![], Some(a));
    assert!(own.sync_workspace_float(true, true, false));
    assert!(own.on_list() && own.selected.is_none());
    assert!(own.open(row.clone(), row.main_chat));
    render(&mut own, &w);
    assert_eq!(
        own.active_chat().unwrap().composer_text_for_host_test(),
        "in A"
    );
    own.set_profile_item(None);
    assert!(own.set_pane_context(vec![], profile, vec![], Some(b)));
    assert!(!own.sync_workspace_float(true, true, false));
    assert!(!own.visible_after_restore());
}

#[test]
fn floating_rail_hides_from_menu_or_drag_and_restores_prior_state_only_when_floating() {
    let _theme = crate::tests::lock_theme();
    let (_, mut sw, mut standalone, _) = launch();
    standalone.set_viewport(1100., 650.);
    render(&mut standalone, &sw);
    // Standalone Chats window never offers Hide rail and stops dragging at Compact.
    assert!(standalone.list_menu(roster::inbox::OPTIONS));
    assert!(
        !standalone
            .menu
            .as_ref()
            .unwrap()
            .popup
            .items()
            .contains(&MenuAction::ChatList(Words::FloatChatHideRail))
    );
    standalone.menu = None;
    assert!(standalone.mouse_down(&mut sw.ws, standalone.list.w, 100., false));
    assert!(standalone.mouse_move(0., 100.));
    assert!(standalone.mouse_up(&mut sw.ws));
    assert!(roster::BotsRoster::is_rail(standalone.list));
    assert!(!standalone.rail_hidden());

    // Floating split chat supports Expanded <-> Compact <-> Hidden.
    let (mut w, mut chat, row) = compact_fixture();
    chat.set_viewport(900., 614.);
    render(&mut chat, &w);
    let expanded = chat.list.w;
    assert!(expanded >= 224. && !chat.rail_hidden());

    // 1. Hide rail from the Bots `...` menu, verify hidden layout & accessibility,
    //    then restore via the leading Show rail button in the chat header.
    assert!(chat.list_menu(roster::inbox::OPTIONS));
    let hide_index = chat
        .menu
        .as_ref()
        .unwrap()
        .popup
        .items()
        .iter()
        .position(|item| *item == MenuAction::ChatList(Words::FloatChatHideRail))
        .expect("Hide rail in floating Bots menu");
    assert!(chat.choose(Some(hide_index)));
    render(&mut chat, &w);
    assert!(chat.rail_hidden());
    assert_eq!(chat.list.w, 0.);
    assert_eq!(chat.body.x, 0.);
    assert_eq!(chat.body.w, 900.);
    assert_eq!(chat.focus, Focus::Chat);
    assert!(
        !chat
            .nodes(chat.slot)
            .iter()
            .any(|node| node.label.as_deref() == Some(t(crate::format::lang(), Words::BotsTitle)))
    );
    let show_label = t(crate::format::lang(), Words::FloatChatShowRail);
    let (_, _, show_rect, _) = chat
        .small()
        .unwrap()
        .view
        .controls()
        .into_iter()
        .find(|(_, label, _, _)| label == show_label)
        .expect("Show rail header button while hidden");
    let (sx, sy) = (
        chat.body.x + show_rect.centre().0,
        chat.body.y + show_rect.centre().1,
    );
    assert!(chat.compact_tooltip(sx, sy).is_some());
    assert!(chat.mouse_down(&mut w.ws, sx, sy, false));
    assert!(chat.mouse_up(&mut w.ws));
    render(&mut chat, &w);
    assert!(!chat.rail_hidden());
    assert_eq!(chat.list.w, expanded);
    assert!(
        !chat
            .small()
            .unwrap()
            .view
            .controls()
            .iter()
            .any(|(_, label, _, _)| label == show_label)
    );

    // 2. Resize expanded to custom width, drag through Compact to Hidden and back
    //    within one drag, then release in Hidden; Show rail restores custom Expanded.
    assert!(chat.mouse_down(&mut w.ws, chat.list.w, 100., false));
    assert!(chat.mouse_move(280., 100.));
    assert!(chat.mouse_up(&mut w.ws));
    assert_eq!(chat.list.w, 280.);

    assert!(chat.mouse_down(&mut w.ws, chat.list.w, 100., false));
    assert!(chat.mouse_move(50., 100.));
    assert!(roster::BotsRoster::is_rail(chat.list));
    assert!(chat.mouse_move(10., 100.));
    assert!(chat.rail_hidden() && chat.list.w == 0.);
    // Still holding pointer: dragging right brings Compact back cleanly.
    assert!(chat.mouse_move(50., 100.));
    assert!(roster::BotsRoster::is_rail(chat.list));
    // Drag back to Hidden and release.
    assert!(chat.mouse_move(10., 100.));
    assert!(chat.mouse_up(&mut w.ws));
    render(&mut chat, &w);
    assert!(chat.rail_hidden() && chat.list.w == 0.);

    // Ctrl+Shift+E restores the pre-drag custom expanded width (280.).
    assert!(chat.key(
        &mut w.ws,
        &Key::Character("e".into()),
        Some("e"),
        ModifiersState::CONTROL | ModifiersState::SHIFT,
    ));
    render(&mut chat, &w);
    assert!(!chat.rail_hidden() && chat.list.w == 280.);

    // 3. Snap to Compact, then drag from Compact to Hidden; Show rail restores Compact.
    assert!(chat.mouse_double_click(&w.ws, chat.list.w, 100.));
    assert!(roster::BotsRoster::is_rail(chat.list));
    assert!(chat.mouse_down(&mut w.ws, chat.list.w, 100., false));
    assert!(chat.mouse_move(10., 100.));
    assert!(chat.mouse_up(&mut w.ws));
    render(&mut chat, &w);
    assert!(chat.rail_hidden() && chat.list.w == 0.);

    // F6 reaches Show rail in the chat header and Enter restores Compact.
    assert!(chat.key(
        &mut w.ws,
        &Key::Named(NamedKey::F6),
        None,
        ModifiersState::empty()
    ));
    assert!(chat.key(
        &mut w.ws,
        &Key::Named(NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    render(&mut chat, &w);
    assert!(!chat.rail_hidden() && roster::BotsRoster::is_rail(chat.list));

    // 4. Floating Inbox shows leading Show rail button when hidden and restores on click.
    assert!(chat.show_queue(Default::default()));
    assert!(chat.hide_rail());
    render(&mut chat, &w);
    assert!(chat.rail_hidden() && chat.in_queue);
    let inbox_show = chat
        .button_bounds(compact::Button::ShowRail)
        .expect("Show rail button in floating Inbox toolbar");
    let (ix, iy) = inbox_show.centre();
    assert!(chat.mouse_down(&mut w.ws, ix, iy, false));
    chat.mouse_up(&mut w.ws);
    render(&mut chat, &w);
    assert!(!chat.rail_hidden() && roster::BotsRoster::is_rail(chat.list));
    assert!(chat.button_bounds(compact::Button::ShowRail).is_none());

    // 5. "Show all" threads from the header picker expands a hidden rail.
    let mut bot = crate::bots::tests::bot(row.id, row.home, &row.name, false);
    bot.main_chat = row.main_chat;
    chat.roster
        .inbox_fixture(row.home, vec![], vec![], vec![bot.clone()], 0);
    assert!(chat.open(row.clone(), row.main_chat));
    let ids = [
        row.main_chat,
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
        ChatId::new(),
    ];
    chat.roster
        .compact_threads_fixture(chat.lane.as_mut().unwrap(), &bot, &ids, 2);
    assert!(chat.hide_rail());
    render(&mut chat, &w);
    assert!(chat.rail_hidden());
    assert!(chat.thread_menu(row.id, (40., 40.)));
    let all = chat
        .menu
        .as_ref()
        .unwrap()
        .popup
        .items()
        .iter()
        .position(|item| {
            matches!(item, MenuAction::ThreadPick(pick) if pick.key.part == roster::threads::ALL)
        })
        .unwrap();
    assert!(chat.choose(Some(all)));
    render(&mut chat, &w);
    assert!(!chat.rail_hidden() && !roster::BotsRoster::is_rail(chat.list));
}

#[test]
fn floating_rail_state_is_remembered_per_bubble_across_reopen_restart_and_workspace_switch() {
    let _theme = crate::tests::lock_theme();
    let (mut w, mut shared, row) = compact_fixture();
    let scope_a = shared.scope.unwrap();
    let scope_b = Scope {
        workspace: koru_store_core::ids::WorkspaceId::new(),
        ..scope_a
    };
    let bot_a = row.id.as_uuid();
    let bot_b = uuid::Uuid::new_v4();

    // Shared bubble in workspace A: custom expanded 290 -> Hidden.
    shared.set_viewport(900., 614.);
    render(&mut shared, &w);
    assert!(shared.mouse_down(&mut w.ws, shared.list.w, 100., false));
    assert!(shared.mouse_move(290., 100.));
    assert!(shared.mouse_up(&mut w.ws));
    assert!(shared.hide_rail());

    // Individual bubble A: Compact.
    let mut item_a = Chats::compact(scope_a);
    item_a.attach_item(bot_a);
    item_a.set_viewport(900., 614.);
    assert!(item_a.mouse_double_click(&w.ws, item_a.list.w, 100.));
    assert!(roster::BotsRoster::is_rail(item_a.list));

    // Individual profile-wide bubble B: Compact -> Hidden.
    let mut item_b = Chats::compact(scope_a);
    item_b.attach_item(bot_b);
    item_b.set_profile_item(Some(koru_core::WorkspaceId::from_uuid(
        scope_a.workspace.as_uuid(),
    )));
    item_b.set_viewport(900., 614.);
    assert!(item_b.mouse_double_click(&w.ws, item_b.list.w, 100.));
    assert!(item_b.hide_rail());

    // Capture all three into Settings (disk round-trip is covered in settings::floating::tests).
    let mut settings = koru_workspace_host::Settings::default();
    shared.capture(&mut settings);
    item_a.capture(&mut settings);
    item_b.capture(&mut settings);
    let reloaded = settings.clone();

    // Reopen fresh companions from reloaded settings.
    let mut reopened_shared = Chats::compact(scope_a);
    reopened_shared.roster = shared.roster;
    reopened_shared.adopt_preferences(&reloaded);
    reopened_shared.set_viewport(900., 614.);
    render(&mut reopened_shared, &w);
    assert!(reopened_shared.rail_hidden() && reopened_shared.list.w == 0.);
    // Auto-selecting the most recent Bot on wide open still works when hidden.
    assert_eq!(reopened_shared.active, Some(row.main_chat));
    // Unrelated preference broadcast must not clobber live rail state.
    assert!(reopened_shared.show_rail());
    assert_eq!(reopened_shared.list.w, 290.);
    reopened_shared.adopt_preferences(&reloaded);
    assert!(!reopened_shared.rail_hidden() && reopened_shared.list.w == 290.);

    // Reopen individual bubble A: stays Compact.
    let mut reopened_a = Chats::compact(scope_a);
    reopened_a.attach_item(bot_a);
    reopened_a.adopt_preferences(&reloaded);
    reopened_a.set_viewport(900., 614.);
    assert!(!reopened_a.rail_hidden() && roster::BotsRoster::is_rail(reopened_a.list));

    // Reopen individual profile-wide bubble B: stays Hidden, restores Compact.
    let mut reopened_b = Chats::compact(scope_a);
    reopened_b.attach_item(bot_b);
    reopened_b.set_profile_item(Some(koru_core::WorkspaceId::from_uuid(
        scope_a.workspace.as_uuid(),
    )));
    reopened_b.adopt_preferences(&reloaded);
    reopened_b.set_viewport(900., 614.);
    assert!(reopened_b.rail_hidden() && reopened_b.list.w == 0.);
    assert!(reopened_b.show_rail());
    assert!(roster::BotsRoster::is_rail(reopened_b.list));

    // Workspace switch on shared bubble preserves A's state and loads B's default.
    let profile = koru_core::ProfileId::from_uuid(scope_a.profile);
    let ws_a = koru_core::WorkspaceId::from_uuid(scope_a.workspace.as_uuid());
    let ws_b = koru_core::WorkspaceId::from_uuid(scope_b.workspace.as_uuid());
    let mut live_settings = reloaded;
    assert!(reopened_shared.hide_rail());
    reopened_shared.capture(&mut live_settings);
    assert!(reopened_shared.set_pane_context(vec![], profile, vec![], Some(ws_b)));
    reopened_shared.adopt_preferences(&live_settings);
    assert!(!reopened_shared.rail_hidden() && reopened_shared.list.w >= 224.);
    reopened_shared.capture(&mut live_settings);
    assert!(reopened_shared.set_pane_context(vec![], profile, vec![], Some(ws_a)));
    reopened_shared.adopt_preferences(&live_settings);
    assert!(reopened_shared.rail_hidden() && reopened_shared.list.w == 0.);
}
