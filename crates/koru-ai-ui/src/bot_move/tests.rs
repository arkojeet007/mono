// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::managed_surface::tests::surface;

#[test]
fn browser_help_is_manual_and_bound_to_the_current_desktop_and_reply() {
    let mut chat = crate::tests::chat_scrolled_to_its_end();
    let last = chat
        .transcript
        .as_mut()
        .unwrap()
        .messages
        .last_mut()
        .unwrap();
    last.markdown =
        "The browser is open on Reddit. Reddit answered with HTTP 403. The tab is still open."
            .into();
    chat.layout_moves(500.);
    assert!(chat.bot_move.help.is_none());
    chat.set_bot_desktop(Some([1; 32]));
    chat.scroll_loaded_chat_to_bottom = true;
    chat.set_viewport(Rect::new(0., 0., 840., 640.));
    chat.draw(&mut Scene::new(), Affine::IDENTITY);
    assert_eq!(chat.bot_move.rows.len(), 1);
    assert!(chat.bot_move.rows[0].top > chat.message_layouts.last().unwrap().top);
    assert!(!chat.take_bot_control());
    let (button, action) = chat.bot_move.hits[0];
    assert_eq!(action, Action::TakeControl);
    assert!(chat.mouse_down(button.x + 3., button.y + 3.));
    assert!(chat.take_bot_control());
    assert!(!chat.take_bot_control());
    chat.bot_move.fire(Action::TakeControl);
    chat.set_bot_desktop(Some([2; 32]));
    assert!(!chat.take_bot_control());
    chat.layout_moves(500.);
    chat.bot_move.fire(Action::TakeControl);
    chat.transcript.as_mut().unwrap().messages.pop();
    assert!(!chat.take_bot_control());
    chat.layout_moves(500.);
    assert!(chat.bot_move.help.is_none());
}

#[test]
fn browser_help_skips_unrelated_errors_and_successes() {
    assert!(!browser_needs_help("The API returned HTTP 403."));
    assert!(!browser_needs_help("The page loaded with no CAPTCHA."));
    assert!(browser_needs_help(
        "The page says you've been blocked by network security."
    ));
    assert!(browser_needs_help("Please sign in using the browser."));
}

fn moving() -> Presentation {
    let started = Instant::now();
    Presentation {
        generation: 7,
        progress: Some(Progress {
            badge: Badge::SignIn,
            label: "Waiting for Claude sign-in".into(),
            name: "Bot Dos".into(),
            avatar: 0,
            started,
        }),
        events: vec![Event {
            at: i64::MAX,
            time: "8:33 PM".into(),
            title: "Sign in to Claude".into(),
            body: "Sign in using your browser and come back here.".into(),
            symbol: icons::KEY,
            provider: Some("claude"),
            card: true,
            success: false,
            primary: Some(Action::Browser),
            expires: Some(started + Duration::from_secs(60)),
        }],
    }
}
#[test]
fn plus_menu_requests_a_routine_once() {
    let (mut chat, _, _) = surface();
    chat.open_plus_menu();
    let index = chat
        .plus_menu
        .as_ref()
        .unwrap()
        .items()
        .iter()
        .position(|item| matches!(item, crate::composer_plus::PlusItem::AddRoutine(_)))
        .unwrap();
    assert!(chat.choose_plus_item(index));
    assert!(chat.plus_menu.is_none());
    assert!(chat.take_add_routine_request());
    assert!(!chat.take_add_routine_request());
}

#[test]
fn move_locks_all_send_paths_and_keeps_the_draft() {
    let (mut chat, commands, _) = surface();
    chat.composer.set_text("my draft");
    chat.set_bot_move(Some(Arc::new(moving())));
    chat.key(&Key::Named(NamedKey::Enter), None, ModifiersState::empty());
    chat.key(
        &Key::Character("z".into()),
        Some("z"),
        ModifiersState::empty(),
    );
    assert!(!chat.send_composer());
    assert!(!chat.queue_composer());
    assert!(!chat.send_to_bot("new input"));
    assert_eq!(chat.composer.text(), "my draft");
    assert!(commands.try_recv().is_err());
    let mut done = moving();
    done.progress = None;
    done.events[0].primary = None;
    done.events[0].body.clear();
    done.events[0].title = "Signed in to Claude".into();
    chat.set_bot_move(Some(Arc::new(done)));
    assert_eq!(chat.composer.text(), "my draft");
    assert!(!chat.bot_move_locked());
    assert!(chat.send_composer());
}
#[test]
fn codex_copy_is_a_separate_target_at_both_widths() {
    for width in [360., 860.] {
        let (mut chat, _, _) = surface();
        let mut next = moving();
        next.events[0].provider = Some("codex");
        chat.set_viewport(Rect::new(0., 0., width, 660.));
        chat.set_bot_move(Some(Arc::new(next)));
        chat.draw(&mut Scene::new(), Affine::IDENTITY);
        assert_eq!(chat.bot_move.hits.len(), 3);
        let (button, kind) = chat.bot_move.hits[1];
        assert_eq!(kind, Action::CopyCode);
        assert!(button.x >= 0. && button.w > 50.);
        assert!(button.x + button.w <= chat.bot_move.hits[2].0.x);
        assert!(chat.mouse_down(button.x + 3., button.y + 3.));
        assert_eq!(chat.take_bot_move_action(), Some((7, Action::CopyCode)));
    }
}
#[test]
fn move_card_alone_docks_the_composer_even_after_failure() {
    for width in [360., 1260.] {
        let (mut chat, _, _) = surface();
        let state = chat.managed.as_mut().unwrap();
        state.snapshot.turns.clear();
        state.messages.clear();
        chat.transcript = Some(state.transcript());
        let viewport = Rect::new(0., 32., width, 1080.);
        chat.set_viewport(viewport);
        let empty = chat.composer_rect();
        let mut ui = moving();
        ui.progress = None;
        let card = &mut ui.events[0];
        card.title = "Move didn’t finish".into();
        card.body = "Your bot stayed on this device.".into();
        card.primary = Some(Action::Retry);
        card.provider = None;
        card.expires = None;
        chat.set_bot_move(Some(Arc::new(ui)));
        chat.draw(&mut Scene::new(), Affine::IDENTITY);
        let composer = chat.composer_box();
        assert_eq!(
            composer.y + composer.h + chat.composer_footer_h(),
            viewport.y + viewport.h - crate::COMPOSER_BOTTOM_MARGIN
        );
        assert!(composer.y > empty.y);
        assert!(chat.greeting().is_none());
        assert_eq!(chat.transcript_is_empty(), Some(true));
        let (button, action) = chat.bot_move.hits[0];
        assert_eq!(action, Action::Retry);
        assert!(button.y + button.h < composer.y);
        chat.set_bot_move(None);
        assert_eq!(chat.composer_rect(), empty);
    }
}

#[test]
fn move_card_uses_its_own_buttons_and_stays_above_progress() {
    for width in [360., 860.] {
        let (mut chat, _, _) = surface();
        chat.set_viewport(Rect::new(0., 0., width, 660.));
        chat.set_bot_move(Some(Arc::new(moving())));
        chat.draw(&mut Scene::new(), Affine::IDENTITY);
        assert_eq!(chat.bot_move.hits.len(), 2);
        let (button, kind) = chat.bot_move.hits[1];
        assert_eq!(kind, Action::Browser);
        assert!(button.y + button.h < chat.composer_box().y - 50.);
        assert!(button.w > 50. && button.x + button.w <= width);
        assert!(chat.mouse_down(button.x + 3., button.y + 3.));
        assert_eq!(chat.take_bot_move_action(), Some((7, Action::Browser)));
        assert_eq!(chat.take_bot_move_action(), None);
        chat.set_bot_move(None);
        assert!(chat.bot_move.hits.is_empty());
    }
}
#[test]
fn move_history_stays_before_later_messages() {
    let mut chat = crate::tests::chat_scrolled_to_its_end();
    let mut ui = moving();
    ui.events[0].at = 10;
    chat.set_bot_move(Some(Arc::new(ui)));
    chat.set_viewport(Rect::new(0., 0., 840., 640.));
    chat.draw(&mut Scene::new(), Affine::IDENTITY);
    assert!(chat.bot_move.rows[0].top > chat.message_layouts[9].top);
    assert!(chat.bot_move.extent() <= chat.message_layouts[10].top);
}
