// SPDX-License-Identifier: MPL-2.0

use super::*;
mod controls;
mod rooms;
mod routines;
use crate::bots::view::context_library::{ARTIFACTS_SECTION, BODY, SURFACE};
use crate::bots::{
    BotView,
    link::{Answer, BotsLink, Command},
};
use crate::mainview::{harness::on_document, tab::Tab};
use koru_ai_core::bots::{Bot, BotId, BotPage};
use koru_store_core::ids::WorkspaceId;
use koru_workspace_host::View;
use koru_workspace_host::accessibility::{ControlPart, Occurrence, ViewSlot, WindowSlot};
use std::sync::mpsc::{Receiver, SyncSender};
use winit::keyboard::NamedKey;

fn bot() -> Bot {
    crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "Scout", false)
}
fn page(bot: &Bot) -> BotPage {
    BotPage {
        workspace: bot.home_workspace,
        document: koru_ai_core::DocumentId::new(),
    }
}

fn loaded(
    bot: &Bot,
    pages: Vec<BotPage>,
    memory: Option<BotPage>,
) -> (BotView, Receiver<Command>, SyncSender<Answer>) {
    let (link, commands, answers) = BotsLink::test_pair();
    let mut view = BotView::with_link(bot.id, bot.main_chat, link);
    view.shown_pass(None);
    let seq = commands
        .try_iter()
        .find_map(|cmd| match cmd {
            Command::Read { seq, .. } => Some(seq),
            _ => None,
        })
        .unwrap();
    answers
        .send(Answer::Read {
            seq,
            bot: bot.id,
            result: Ok(bot.clone()),
        })
        .unwrap();
    view.shown_pass(None);
    view.show_context_library(true);
    view.shown_pass(None);
    let seq = commands
        .try_iter()
        .find_map(|cmd| match cmd {
            Command::Artifacts { seq, .. } => Some(seq),
            _ => None,
        })
        .unwrap();
    answers
        .send(Answer::Artifacts {
            seq,
            bot: bot.id,
            result: Ok(artifacts(pages.into_iter().chain(memory))),
        })
        .unwrap();
    view.shown_pass(None);
    (view, commands, answers)
}
/// What the Bot made, one artifact per page, newest first.
fn artifacts(pages: impl IntoIterator<Item = BotPage>) -> koru_ai_core::bots::BotArtifactPage {
    koru_ai_core::bots::BotArtifactPage {
        artifacts: pages
            .into_iter()
            .enumerate()
            .map(|(index, page)| koru_ai_core::bots::BotArtifact {
                id: uuid::Uuid::new_v4(),
                kind: koru_ai_core::bots::BotArtifactKind::Page,
                document: Some(page.document),
                workspace: Some(page.workspace),
                title: format!("Made {index}"),
                saved_at_ms: 1_000 - index as i64,
                routine: Some("Weekly market digest".into()),
            })
            .collect(),
        next_cursor: None,
    }
}
fn install(
    v: &mut MainView,
    bot: &Bot,
    pages: Vec<BotPage>,
    memory: Option<BotPage>,
) -> (Receiver<Command>, SyncSender<Answer>) {
    let (view, commands, answers) = loaded(bot, pages, memory);
    v.tabs_mut().push(Tab::bot(view));
    v.context.set_immediately(true);
    v.relayout();
    v.sync_bot_context();
    (commands, answers)
}
fn rect(v: &MainView, key: Key) -> Rect {
    v.bot_context
        .with_frame(|frame| frame.node(key).unwrap().rect)
        .unwrap()
}
fn click(v: &mut MainView, ws: &mut koru_core::schema::WorkspaceDoc, key: Key) {
    let r = rect(v, key);
    assert!(v.mouse_down(ws, r.x + r.w / 2.0, r.y + r.h / 2.0, false));
    assert!(v.mouse_up(ws));
}
fn press(v: &mut MainView, ws: &mut koru_core::schema::WorkspaceDoc, key: NamedKey) -> bool {
    v.key(ws, &InputKey::Named(key), None, ModifiersState::empty())
}

#[test]
#[cfg(all(windows, feature = "cloud-bot-preview"))]
fn profile_uses_the_saved_role_and_opens_the_bound_memory_page() {
    use crate::bots::view::context_library::{PROFILE_SECTION, profile};
    let (mut v, mut w) = on_document();
    let saved = bot();
    let memory = page(&saved);
    let (commands, _answers) = install(&mut v, &saved, vec![], None);
    click(&mut v, &mut w.ws, PROFILE_SECTION);
    let TabView::Bot(view) = v.active_view() else {
        panic!()
    };
    view.shown_pass(None);
    let reply = commands
        .try_iter()
        .find_map(|cmd| match cmd {
            Command::Profile { bot, reply } if bot == saved.id => Some(reply),
            _ => None,
        })
        .expect("Profile reads the selected Bot");
    let mut details = crate::bots::link::profile::Details::from_bot(&saved);
    details.memory = Some(memory.clone());
    details.knowledge = Some(3);
    details.instructions = Some("Review my specs and ask before posting.".into());
    assert!(reply.send(Some(details)).is_ok());
    view.shown_pass(None);
    v.sync_bot_context();
    let info = v
        .bot_context
        .data
        .as_ref()
        .unwrap()
        .profile
        .as_ref()
        .unwrap();
    assert_eq!(info.knowledge, Some(3));
    assert_eq!(
        info.instructions.as_deref(),
        Some("Review my specs and ask before posting.")
    );
    assert_eq!(
        v.bot_context.action(profile::MEMORY),
        Some(Action::Open(memory.clone()))
    );
    let TabView::Bot(view) = v.active_view() else {
        panic!()
    };
    assert!(view.perform_context_library(Action::Open(memory.clone())));
    assert_eq!(view.take_role_request(), Some(memory));
}

#[test]
#[cfg(all(windows, feature = "cloud-bot-preview"))]
fn profile_is_restored_when_returning_from_another_page() {
    use crate::bots::view::context_library::PROFILE_SECTION;
    let (mut v, mut w) = on_document();
    let document = v.tabs().active();
    let document_section = v.context_view.section();
    let _link = install(&mut v, &bot(), vec![], None);
    let chat = v.tabs().active();
    click(&mut v, &mut w.ws, PROFILE_SECTION);
    v.tabs_mut().select(document);
    v.sync_bot_context();
    assert_eq!(v.context_view.section(), document_section);
    v.tabs_mut().select(chat);
    v.sync_bot_context();
    assert_eq!(
        v.bot_context.data.as_ref().unwrap().section,
        Section::BotProfile
    );
}

#[test]
#[cfg(all(windows, feature = "cloud-bot-preview"))]
fn cloud_profile_tracks_only_this_bot_and_rejects_stale_actions() {
    use crate::bots::view::context_library::{MOVE, PROFILE_SECTION};
    use crate::cloud_desktop::routes::Routes;
    let (mut v, mut w) = on_document();
    let first = bot();
    let _link = install(&mut v, &first, vec![], None);
    v.cloud_watch.routes = Routes::account_pod_fixture();
    click(&mut v, &mut w.ws, PROFILE_SECTION);
    assert_eq!(v.context_view.section(), Section::BotProfile);
    assert_eq!(
        v.bot_context.action(MOVE),
        Some(Action::Move(first.id, false))
    );
    let area = v.bot_context.area;
    let action = rect(&v, MOVE);
    use crate::bots::view::{context_library::profile, region::Page};
    let place = rect(&v, profile::PLACE);
    assert!(
        action.y >= place.y + place.h && action.y - (place.y + place.h) <= 4.,
        "{area:?} {place:?} {action:?}"
    );
    assert_eq!(
        v.bot_context.action(profile::EDIT),
        Some(Action::EditRole(first.id))
    );
    for (key, page) in [
        (profile::MODEL, Page::General),
        (profile::KNOWLEDGE, Page::Library),
        (profile::MEMORY, Page::Library),
        (profile::ACCESS, Page::Access),
    ] {
        assert_eq!(
            v.bot_context.action(key),
            Some(Action::Settings(first.id, page))
        );
        let row = rect(&v, key);
        assert!(row.h >= 30. && row.y + row.h < place.y, "{row:?}");
    }
    let old = v.bot_context.occurrence(MOVE).unwrap();
    v.cloud_watch.routes = Routes::shared_fixture(uuid::Uuid::new_v4(), &[first.id.as_uuid()]);
    assert!(!v.apply_bot_context_action(Action::Move(first.id, false)));
    v.sync_bot_context();
    assert_ne!(v.bot_context.occurrence(MOVE), Some(old));
    assert_eq!(
        v.bot_context.action(MOVE),
        Some(Action::Move(first.id, true))
    );
    let second = bot();
    let _second = install(&mut v, &second, vec![], None);
    assert!(!v.apply_bot_context_action(Action::Move(first.id, true)));
    assert!(
        !v.bot_context
            .data
            .as_ref()
            .unwrap()
            .profile
            .as_ref()
            .unwrap()
            .placed
    );
}

fn check_header(v: &MainView) {
    use crate::bots::view::context_library::{ACTIVITY_SECTION, BOT_NAME, BOT_STATUS, CHAT_MENU};
    let title = rect(v, BOT_NAME);
    let status = rect(v, BOT_STATUS);
    let tabs = rect(v, ACTIVITY_SECTION);
    assert!(
        title.h >= 14. && status.h >= 10. && title.y + title.h + 2. <= status.y,
        "{title:?} {status:?}"
    );
    assert!(status.y + status.h < tabs.y && status.x + status.w <= rect(v, CHAT_MENU).x + 0.5);
}

#[test]
#[cfg(all(windows, feature = "cloud-bot-preview"))]
fn compact_desktop_opens_from_the_shared_header() {
    use crate::bots::view::context_library::{ACTIVITY_SECTION, PREVIEW};
    use crate::cloud_desktop::routes::Routes;
    let (mut v, _w) = on_document();
    let bot = bot();
    let _link = install(&mut v, &bot, vec![], None);
    assert!(v.bot_context.preview.revision().is_none());
    let owner = uuid::Uuid::new_v4();
    v.account_state.stage = koru_agent_wire::AccountStage::SignedIn;
    v.account_state.active_account_id = Some(owner.to_string());
    v.cloud_watch.routes = Routes::placed_fixture(bot.user_scope.as_uuid(), &[bot.id.as_uuid()]);
    v.cloud_watch.routes.set_pod_names(
        Some((v.account_state.active_scope, owner)),
        [(bot.id.as_uuid(), "Pod A".into())].into(),
    );
    v.sync_bot_context();
    assert_eq!(
        v.bot_context.data.as_ref().unwrap().pod_name.as_deref(),
        Some("Pod A")
    );
    let at = rect(&v, PREVIEW);
    check_header(&v);
    assert!(
        at.w <= 64.1 && at.h <= 40.1 && at.y + at.h <= rect(&v, ACTIVITY_SECTION).y,
        "{at:?}"
    );
    let key = v.bot_context.keys()[0];
    assert_eq!(v.bot_context.action(key), Some(Action::Control(bot.id)));
    let control = rect(&v, key);
    assert!(control.w >= 48. && control.h >= 30., "{control:?}");
    assert_eq!(control, at);
    assert!(control.y + control.h <= rect(&v, ACTIVITY_SECTION).y);
    let mut data = v.bot_context.data.clone().unwrap();
    data.name = "A long Bot name that needs to fit beside the desktop".into();
    data.status = Some("Needs you · Pod A · Running · Desktop mode".into());
    for width in [268., 400.] {
        v.bot_context
            .update(Some(data.clone()), Rect::new(0., 0., width, 600.), false);
        check_header(&v);
        let thumbnail = rect(&v, PREVIEW);
        assert_eq!(thumbnail.w, if width < 320. { 48. } else { 64. });
        for key in [
            crate::bots::view::context_library::BOT_NAME,
            crate::bots::view::context_library::BOT_STATUS,
        ] {
            let text = rect(&v, key);
            assert!(
                text.w >= 80. && text.x + text.w <= thumbnail.x,
                "{text:?} {thumbnail:?}"
            );
        }
    }
    v.cloud_watch.routes = Routes::default();
    v.sync_bot_context();
    assert!(v.bot_context.preview.revision().is_none());
    assert!(v.bot_context.action(key).is_none());
    assert!(!v.apply_bot_context_action(Action::Control(bot.id)));
    check_header(&v);
    assert!(v.bot_context_action(room::CLOSE));
    assert!(!v.context.is_open());
}

#[test]
fn chat_chip_uses_the_shared_pane_and_a_menu_bound_to_the_tab() {
    use crate::bots::view::{
        context_library::{ACTIVITY_SECTION, CHAT_MENU},
        list::CONVERSATIONS_BUTTON,
    };
    use crate::mainview::{MenuAction, MenuSubject};
    let (mut v, _) = on_document();
    let bot = bot();
    let _link = install(&mut v, &bot, vec![], None);
    v.context.set_immediately(false);
    v.relayout();
    v.sync_bot_context();
    let TabView::Bot(view) = v.active_view() else {
        unreachable!()
    };
    assert!(view.accessibility_action(CONVERSATIONS_BUTTON, true));
    assert!(v.drain_bot_lifecycle_asks());
    assert!(v.context.is_open());
    assert_eq!(v.context_view.section(), Section::BotActivity);
    assert_eq!(v.bot_context.focus, Some(ACTIVITY_SECTION));
    assert!(rect(&v, CHAT_MENU).w > 0.);
    assert!(v.bot_context_action(CHAT_MENU));
    assert!(v.menu.take().is_some());
    let tab = v.tabs().active_tab().id;
    let action = MenuAction::Inbox(koru_chats_ui::inbox::ChatCommand::Find);
    assert!(!v.run_menu_action(
        MenuSubject::BotChat {
            bot: bot.id,
            chat: koru_ai_core::ChatId::new(),
            tab
        },
        action
    ));
    assert!(v.run_menu_action(
        MenuSubject::BotChat {
            bot: bot.id,
            chat: bot.main_chat,
            tab
        },
        action
    ));
    assert!(v.bot_context.focus.is_none());
}

#[test]
fn activity_tab_uses_its_own_segment_and_keeps_bot_main_open() {
    use crate::bots::view::context_library::{ACTIVITY_SECTION, ROUTINES_SECTION};
    let (mut v, mut w) = on_document();
    let bot = bot();
    let _link = install(&mut v, &bot, vec![], None);
    let tab = v.tabs().active_tab().id;
    let threads = rect(&v, ACTIVITY_SECTION);
    let routines = rect(&v, ROUTINES_SECTION);
    assert!(threads.w > 0. && threads.x + threads.w <= routines.x + 0.1);
    click(&mut v, &mut w.ws, ACTIVITY_SECTION);
    assert_eq!(v.context_view.section(), Section::BotActivity);
    assert_eq!(v.tabs().active_tab().id, tab);
    let recent = v
        .bot_context
        .with_frame(|f| f.rect_of("Recent heading").unwrap())
        .unwrap();
    click(&mut v, &mut w.ws, ARTIFACTS_SECTION);
    assert_eq!(v.context_view.section(), Section::Artifacts);
    assert_eq!(v.bot_context.focus, Some(ARTIFACTS_SECTION));
    click(&mut v, &mut w.ws, ROUTINES_SECTION);
    assert_eq!(v.bot_context.focus, Some(ROUTINES_SECTION));
    let count = v
        .bot_context
        .with_frame(|f| f.rect_of("Routines count").unwrap())
        .unwrap();
    assert!(
        (recent.y - count.y).abs() < 0.5 && (recent.h - count.h).abs() < 0.5,
        "Recent {recent:?}, Routines {count:?}"
    );
}

#[test]
fn activity_stays_selected_while_another_conversation_loads() {
    use crate::bots::view::context_library::ACTIVITY_SECTION;
    let (mut v, mut w) = on_document();
    let initial = v.context_view.section();
    let bot = bot();
    let _main = install(&mut v, &bot, vec![], None);
    click(&mut v, &mut w.ws, ACTIVITY_SECTION);
    let (link, commands, answers) = BotsLink::test_pair();
    let chat = koru_ai_core::ChatId::new();
    v.tabs_mut()
        .push(Tab::bot(BotView::with_link(bot.id, chat, link)));
    v.sync_bot_context();
    assert!(v.bot_context.data.is_none(), "old rows are retired");
    assert_eq!(v.context_view.section(), Section::BotActivity);
    let TabView::Bot(view) = v.active_view() else {
        panic!()
    };
    view.shown_pass(None);
    let seq = commands
        .try_iter()
        .find_map(|cmd| match cmd {
            Command::Read { seq, .. } => Some(seq),
            _ => None,
        })
        .unwrap();
    v.sync_bot_context();
    answers
        .send(Answer::Read {
            seq,
            bot: bot.id,
            result: Ok(bot),
        })
        .unwrap();
    let TabView::Bot(view) = v.active_view() else {
        panic!()
    };
    view.shown_pass(None);
    v.sync_bot_context();
    assert_eq!(
        v.bot_context.data.as_ref().unwrap().section,
        Section::BotActivity
    );
    v.tabs_mut().select(1);
    v.sync_bot_context();
    assert_eq!(v.context_view.section(), initial);
}

#[test]
fn context_library_subject_excludes_creation_trash_and_stale_document() {
    let (mut v, mut w) = on_document();
    let document = koru_core::DocumentId::new();
    v.tabs_mut().active_mut().document = Some(document);
    v.active_document = Some(document);
    assert!(v.history_target().is_some());
    let first = bot();
    let _first_link = install(&mut v, &first, vec![page(&first)], None);
    assert_eq!(
        v.context_sections(),
        [
            Section::BotActivity,
            Section::Routines,
            Section::Artifacts,
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Section::BotProfile
        ]
    );
    assert!(
        v.history_target().is_none(),
        "last document is not Bot authority"
    );
    assert!(v.bot_context_current());
    assert!(v.empty_context_rect().is_none());
    let old = v.bot_context.occurrence(ARTIFACTS_SECTION).unwrap();
    let second = bot();
    let _second_link = install(&mut v, &second, vec![], None);
    assert_ne!(v.bot_context.occurrence(ARTIFACTS_SECTION), Some(old));
    let target = Occurrence::instance(
        WindowSlot::from_raw(1),
        ViewSlot::from_raw(1),
        SURFACE,
        old,
        ControlPart::ROOT,
    );
    assert!(!v.accessibility_action(&mut w.ws, target, accesskit::Action::Click, None));
    v.tabs_mut().select(1);
    v.sync_bot_context();
    assert!(v.history_target().is_some());
    assert!(!v.context_sections().contains(&Section::Artifacts));
    assert_eq!(v.context_view.section(), Section::History);
    let (link, _, _) = BotsLink::test_pair();
    v.tabs_mut().push(Tab::bot(BotView::creating_with_link(
        first.home_workspace,
        link,
    )));
    v.sync_bot_context();
    assert!(!v.context_has_sections());
    assert!(!v.bot_context_current());
}

#[test]
fn context_library_identifies_the_bot_above_both_sections() {
    use crate::bots::view::context_library::{AVATAR, BOT_NAME};
    let (mut v, _w) = on_document();
    let selected = bot();
    let _link = install(&mut v, &selected, vec![page(&selected)], None);
    let data = v.bot_context.data.as_ref().unwrap();
    assert_eq!(data.name, selected.config.name);
    assert_eq!(data.avatar, selected.avatar());
    let face = rect(&v, AVATAR);
    let name = rect(&v, BOT_NAME);
    let tabs = rect(&v, ARTIFACTS_SECTION);
    assert!(face.h > 0.0 && face.x + face.w <= name.x && face.y + face.h <= tabs.y);
    assert!(name.h > 0.0 && name.y + name.h <= tabs.y);
    let face = v.bot_context.live_face.as_ref().unwrap();
    assert_eq!(face.bot, selected.id);
    use koru_draw::face::{FaceClock, FacePose};
    assert_eq!(face.pose(data.avatar), FacePose::STILL);
    let mut clock = FaceClock::new();
    clock.set_working(
        true,
        std::time::Instant::now() - std::time::Duration::from_secs(1),
    );
    v.explore.bots_mut().set_faces(&clock, &[selected.id]);
    assert_ne!(face.pose(data.avatar), FacePose::STILL);
    clock.set_reduced_motion(true);
    v.explore.bots_mut().set_faces(&clock, &[selected.id]);
    assert_eq!(face.pose(data.avatar), FacePose::STILL);
}

#[test]
fn artifact_hover_keeps_the_highlight_without_repeating_the_row_in_a_tooltip() {
    let (mut v, _) = on_document();
    let bot = bot();
    let _link = install(&mut v, &bot, vec![page(&bot)], None);
    let key = v.bot_context.data.as_ref().unwrap().pages[0].key;
    let r = rect(&v, key);
    v.bot_context_hover(r.x + r.w / 2., r.y + r.h / 2.);
    assert_eq!(v.bot_context.hot, Some(key));
    assert!(v.tooltip.maintenance_deadline().is_none());
    assert!(!v.tooltip.is_present());
}

#[test]
fn context_library_actions_revalidate_subject() {
    let (mut v, mut w) = on_document();
    let first = bot();
    let _link = install(&mut v, &first, vec![page(&first)], None);
    let first_row = v.bot_context.data.as_ref().unwrap().pages[0].key;
    let r = rect(&v, first_row);
    assert!(v.mouse_down(&mut w.ws, r.x + 2.0, r.y + 2.0, false));
    // Another Bot's panel replaced it before the release: nothing opens.
    let second = bot();
    let _other = install(&mut v, &second, vec![page(&second)], None);
    assert!(v.mouse_up(&mut w.ws));
    let opened = match v.active_view() {
        TabView::Bot(view) => view.take_role_request(),
        _ => None,
    };
    assert!(opened.is_none());
    let role = v.bot_context.data.as_ref().unwrap().pages[0].clone();
    v.context.set_immediately(true);
    v.sync_bot_context();
    v.bot_context.focus = Some(role.key);
    v.bot_context.reveal();
    click(&mut v, &mut w.ws, role.key);
    let opened = match v.active_view() {
        TabView::Bot(view) => view.take_role_request(),
        _ => None,
    };
    assert_eq!(opened, role.page);
}

#[test]
fn context_library_keyboard_and_narrow_disclosure() {
    let (mut v, mut w) = on_document();
    let bot = bot();
    let pages = (0..16).map(|_| page(&bot)).collect();
    let _link = install(&mut v, &bot, pages, None);
    View::set_viewport(&mut v, 420.0, 400.0);
    v.context.set_immediately(true);
    v.relayout();
    v.sync_bot_context();
    assert!(v.bot_context.floating);
    for _ in 0..10 {
        press(&mut v, &mut w.ws, NamedKey::F6);
        if v.bot_context.focus.is_some() {
            break;
        }
    }
    assert!(v.bot_context.focus.is_some());
    for _ in 0..5 {
        press(&mut v, &mut w.ws, NamedKey::F6);
        assert!(v.bot_context.focus.is_some());
    }
    let outside = (1.0, 200.0);
    v.pointer = outside;
    let scroll = v.bot_context.scroll;
    View::scroll_by(&mut v, winit::event::MouseScrollDelta::LineDelta(0.0, -3.0));
    assert_eq!(v.bot_context.scroll, scroll, "outside wheel is consumed");
    assert!(View::context_menu(&mut v, &mut w.ws, outside.0, outside.1));
    assert!(
        v.menu.is_none(),
        "no chat/sidebar context menu beneath disclosure"
    );
    assert!(v.key(
        &mut w.ws,
        &InputKey::Character("x".into()),
        Some("x"),
        ModifiersState::empty()
    ));
    let before = v.bot_context.focus;
    v.key(
        &mut w.ws,
        &InputKey::Named(NamedKey::Tab),
        None,
        ModifiersState::CONTROL,
    );
    assert_eq!(
        v.bot_context.focus, before,
        "Ctrl+I-as-Tab must not traverse or activate"
    );
    for _ in 0..18 {
        press(&mut v, &mut w.ws, NamedKey::Tab);
    }
    assert!(v.bot_context.scroll > 0.0);
    let focused = rect(&v, v.bot_context.focus.unwrap());
    assert!(
        focused.y >= v.bot_context.area.y
            && focused.y + focused.h <= v.bot_context.area.y + v.bot_context.area.h + 1.0
    );
    assert!(press(&mut v, &mut w.ws, NamedKey::Escape));
    assert!(!v.context.is_open());
    v.next_context_section();
    assert!(v.context.is_open());
    assert!(v.mouse_down(&mut w.ws, 1.0, 200.0, false));
    assert!(!v.context.is_open());
    assert!(
        v.mouse_up(&mut w.ws),
        "outside dismissal consumes release too"
    );
}

#[test]
fn context_library_same_tab_replacement_retires_actions_and_focus_return() {
    let (mut v, mut w) = on_document();
    let bot = bot();
    let _old = install(&mut v, &bot, vec![page(&bot)], None);
    v.focus_bot_context();
    let old_instance = v.bot_context.data.as_ref().unwrap().instance;
    let row = v.bot_context.data.as_ref().unwrap().pages[0].key;
    let old_occurrence = v.bot_context.occurrence(row).unwrap();
    let r = rect(&v, row);
    v.mouse_down(&mut w.ws, r.x + 2.0, r.y + 2.0, false);
    let (replacement, _commands, _answers) = loaded(&bot, vec![], None);
    v.tabs_mut().active_mut().view = TabView::Bot(replacement);
    assert!(v.mouse_up(&mut w.ws));
    assert_ne!(v.bot_context.data.as_ref().unwrap().instance, old_instance);
    assert!(v.context_return_tab.is_none());
    let target = Occurrence::instance(
        WindowSlot::from_raw(1),
        ViewSlot::from_raw(1),
        SURFACE,
        old_occurrence,
        ControlPart::ROOT,
    );
    assert!(!v.accessibility_action(&mut w.ws, target, accesskit::Action::Click, None));
    let opened = match v.active_view() {
        TabView::Bot(view) => view.take_role_request(),
        _ => None,
    };
    assert!(opened.is_none(), "the replaced panel's press opens nothing");
}

#[test]
fn context_library_resize_and_normal_toggle_restore_the_same_view_focus() {
    let (mut v, mut w) = on_document();
    let bot = bot();
    let _link = install(&mut v, &bot, vec![], None);
    let prior = match v.active_view() {
        TabView::Bot(view) => {
            // The plain chat has no header. Retain a real Settings control
            // while the floating context panel temporarily takes its keyboard.
            view.set_settings_open(true);
            view.focus_header();
            view.focus()
        }
        _ => None,
    };
    assert!(prior.is_some());
    View::set_viewport(&mut v, 420.0, 400.0);
    assert!(
        v.bot_context.floating && v.bot_context.focus.is_some(),
        "resize acquires disclosure focus"
    );
    assert!(matches!(v.active_view(),TabView::Bot(view) if view.focus().is_none()));
    assert!(v.key(
        &mut w.ws,
        &InputKey::Character("j".into()),
        Some("j"),
        koru_keys::PRIMARY
    ));
    assert!(!v.context.is_open());
    assert!(matches!(v.active_view(),TabView::Bot(view) if view.focus() == prior));
}

#[test]
fn context_library_new_canonical_revision_retires_old_press_and_action() {
    let (mut v, mut w) = on_document();
    let bot = bot();
    let selected = page(&bot);
    let (commands, answers) = install(&mut v, &bot, vec![selected.clone()], None);
    let page_key = v.bot_context.data.as_ref().unwrap().pages[0].key;
    let old_occurrence = v.bot_context.occurrence(page_key).unwrap();
    let r = rect(&v, page_key);
    v.mouse_down(&mut w.ws, r.x + 2.0, r.y + 2.0, false);
    // The artifacts are read again: their rows may not be the same rows.
    commands.try_iter().for_each(drop);
    if let TabView::Bot(view) = v.active_view() {
        view.perform_context_library(Action::Reload);
        view.shown_pass(None);
    }
    let listed = commands
        .try_iter()
        .find_map(|cmd| match cmd {
            Command::Artifacts { seq, .. } => Some(seq),
            _ => None,
        })
        .unwrap();
    answers
        .send(Answer::Artifacts {
            seq: listed,
            bot: bot.id,
            result: Ok(artifacts([selected])),
        })
        .unwrap();
    if let TabView::Bot(view) = v.active_view() {
        view.shown_pass(None);
    }
    v.sync_bot_context();
    assert!(v.mouse_up(&mut w.ws));
    let opened = match v.active_view() {
        TabView::Bot(view) => view.take_role_request(),
        _ => None,
    };
    assert!(opened.is_none());
    let target = Occurrence::instance(
        WindowSlot::from_raw(1),
        ViewSlot::from_raw(1),
        SURFACE,
        old_occurrence,
        ControlPart::ROOT,
    );
    assert!(!v.accessibility_action(&mut w.ws, target, accesskit::Action::Click, None));
}

#[test]
fn context_library_reload_uses_the_existing_reader() {
    let (mut v, _w) = on_document();
    let bot = bot();
    let (commands, _answers) = install(&mut v, &bot, vec![], None);
    commands.try_iter().for_each(drop);
    if let TabView::Bot(view) = v.active_view() {
        assert!(view.perform_context_library(Action::Reload));
        view.shown_pass(None);
    }
    assert_eq!(
        commands
            .try_iter()
            .filter(|cmd| matches!(cmd, Command::Artifacts { .. }))
            .count(),
        1
    );
    v.context.set_immediately(false);
    v.sync_bot_context();
    assert!(!v.bot_context_current());
}

#[test]
fn context_library_bound_memory_and_geometry_are_host_fed() {
    let (mut v, mut w) = on_document();
    let bot = bot();
    let memory = page(&bot);
    let _link = install(
        &mut v,
        &bot,
        vec![bot.config.role.clone()],
        Some(memory.clone()),
    );
    let data = v.bot_context.data.as_ref().unwrap();
    assert_eq!(data.pages.len(), 2);
    assert_ne!(data.pages[0].key, data.pages[1].key);
    assert_eq!(data.pages[1].page, Some(memory));
    let last = data.pages[1].key;
    let window = WindowSlot::from_raw(7);
    v.seat_accessibility(window);
    let cx = super::super::accessibility::Shell {
        window,
        view: ViewSlot::from_raw(3),
        viewport: v.viewport,
        lang: koru_i18n::Lang::En,
    };
    let semantic = v.bot_context_semantics(&cx).unwrap();
    assert_eq!(
        semantic.children.len(),
        sections_order().len() + 4,
        "one selector per section, the chat menu, close and one row per artifact"
    );
    assert!(
        semantic
            .children
            .iter()
            .any(|node| node.occurrence == v.context_occurrence(&cx, room::CLOSE).unwrap())
    );
    for (index, key, selected) in [
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        (
            3,
            crate::bots::view::context_library::PROFILE_SECTION,
            false,
        ),
        (
            2,
            crate::bots::view::context_library::ARTIFACTS_SECTION,
            true,
        ),
        (
            1,
            crate::bots::view::context_library::ROUTINES_SECTION,
            false,
        ),
        (
            0,
            crate::bots::view::context_library::ACTIVITY_SECTION,
            false,
        ),
    ] {
        assert_eq!(
            semantic.children[index].occurrence,
            v.context_occurrence(&cx, key).unwrap()
        );
        assert_eq!(semantic.children[index].selected, Some(selected));
    }
    let row = semantic.children.last().unwrap().occurrence;
    assert!(v.accessibility_action(&mut w.ws, row, accesskit::Action::Focus, None));
    assert_eq!(v.bot_context.focus, Some(last));
    assert!(
        v.bot_context
            .with_frame(|frame| frame.node(BODY).unwrap().viewport.is_some())
            .unwrap()
    );
}

#[test]
fn context_library_yields_focus_and_actions_to_a_higher_modal() {
    let (mut v, mut w) = on_document();
    let bot = bot();
    let _link = install(&mut v, &bot, vec![], None);
    View::set_viewport(&mut v, 420.0, 400.0);
    let occurrence = v.bot_context.occurrence(ARTIFACTS_SECTION).unwrap();
    assert!(View::report_error(
        &mut v,
        koru_workspace_host::ErrorReport::new("Test refusal", "Nothing changed.")
    ));
    v.blur_bot_context();
    View::set_viewport(&mut v, 419.0, 400.0);
    assert!(
        v.bot_context.focus.is_none(),
        "geometry maintenance cannot take modal focus"
    );
    let target = Occurrence::instance(
        WindowSlot::from_raw(1),
        ViewSlot::from_raw(1),
        SURFACE,
        occurrence,
        ControlPart::ROOT,
    );
    assert!(!v.accessibility_action(&mut w.ws, target, accesskit::Action::Click, None));
    assert!(press(&mut v, &mut w.ws, NamedKey::Escape));
    assert!(v.error.is_none());
    assert!(
        v.context.is_open(),
        "Escape answered the error, not the Library underneath"
    );
}

#[test]
fn context_library_accessible_bounds_follow_clipping_and_focus_reveals() {
    let (mut v, mut w) = on_document();
    let bot = bot();
    let _link = install(&mut v, &bot, (0..16).map(|_| page(&bot)).collect(), None);
    View::set_viewport(&mut v, 420.0, 350.0);
    let window = WindowSlot::from_raw(7);
    v.seat_accessibility(window);
    let cx = super::super::accessibility::Shell {
        window,
        view: ViewSlot::from_raw(3),
        viewport: v.viewport,
        lang: koru_i18n::Lang::En,
    };
    let first_key = v.bot_context.data.as_ref().unwrap().pages[0].key;
    let first_rect = rect(&v, first_key);
    let offset = first_rect.y - v.bot_context.area.y + first_rect.h / 2.0;
    v.bot_context.scroll_by(offset);
    let semantic = v.bot_context_semantics(&cx).unwrap();
    let first_occurrence = v.context_occurrence(&cx, first_key).unwrap();
    assert!(
        semantic
            .children
            .iter()
            .find(|child| child.occurrence == first_occurrence)
            .unwrap()
            .bounds
            .unwrap()
            .h
            < first_rect.h,
        "partially clipped action uses visible bounds"
    );
    assert!(
        semantic.children.iter().any(|child| child.bounds.is_none()),
        "fully clipped rows retain identity without false bounds"
    );
    for child in &semantic.children {
        if let Some(bounds) = child.bounds {
            let panel = v.bot_context.area;
            assert!(bounds.x >= panel.x && bounds.y >= panel.y);
            assert!(
                bounds.x + bounds.w <= panel.x + panel.w + 0.1
                    && bounds.y + bounds.h <= panel.y + panel.h + 0.1
            );
        }
    }
    let target = semantic.children.last().unwrap().occurrence;
    assert!(v.accessibility_action(&mut w.ws, target, accesskit::Action::Focus, None));
    let revealed = v.bot_context_semantics(&cx).unwrap();
    let bounds = revealed.children.last().unwrap().bounds.unwrap();
    assert!(bounds.h > 0.0);
    assert!(v.bot_context.scroll > offset);
}

#[test]
fn context_library_reuses_cached_layout_across_hits_semantics_and_paint() {
    let (mut v, _w) = on_document();
    let b = bot();
    let _link = install(&mut v, &b, vec![page(&b), page(&b)], None);
    let area = v.bot_context.area;
    let x = area.x + area.w / 2.0;
    let y = area.y + 40.0;

    let before = v.bot_context.layout_builds();
    let _ = v.bot_context.hit(x, y);
    let _ = v.bot_context.hit(x + 1.0, y);
    let _ = v.bot_context.with_frame(|frame| frame.nodes.len());
    let mut scene = vello::Scene::new();
    v.bot_context
        .paint(&mut v.engine, &mut scene, vello::kurbo::Affine::IDENTITY);
    assert_eq!(
        v.bot_context.layout_builds(),
        before + 1,
        "repeated hits, frame reads and paints share one layout while unchanged"
    );

    v.bot_context.hot = Some(ARTIFACTS_SECTION);
    let _ = v.bot_context.hit(x, y);
    assert_eq!(
        v.bot_context.layout_builds(),
        before + 2,
        "changing hover state invalidates the cached layout"
    );
}
