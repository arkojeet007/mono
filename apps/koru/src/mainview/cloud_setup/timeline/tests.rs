// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn mode_switch_badge_tracks_the_destination_while_waiting_and_restarting() {
    for (light, badge) in [
        (true, Badge::DowngradeToLight),
        (false, Badge::UpgradeToDesktop),
    ] {
        let mut history = History::default();
        history.begin_switch(light, Uuid::new_v4(), 0, "Test");
        assert_eq!(history.ui.progress.as_ref().unwrap().badge, badge);
        history.stage(Stage::SwitchingMode);
        assert_eq!(history.ui.progress.as_ref().unwrap().badge, badge);
    }
}

#[test]
fn cloud_mode_change_keeps_the_timeline_in_cloud() {
    let mut history = History::default();
    for (stage, success) in [(Stage::ModeChanged, true), (Stage::ModeRestored, false)] {
        history.begin_switch(false, Uuid::new_v4(), 0, "Test");
        history.stage(Stage::SwitchingMode);
        assert!(history.ui.progress.is_some());
        history.stage(stage);
        assert!(history.ui.progress.is_none());
        let event = history.ui.events.last().unwrap();
        assert_eq!(event.success, success);
        assert!(event.title.contains("Desktop"));
        assert!(event.primary.is_none());
    }
}
use std::sync::mpsc;
fn device() -> SignIn {
    SignIn {
        provider: "codex".into(),
        url: "https://auth.openai.com/codex/device".into(),
        device: Some("TEST-1234".into()),
        answers: mpsc::channel().0,
        opened: false,
        deadline: Instant::now() + Duration::from_secs(300),
    }
}
#[test]
fn cloud_card_replaces_secrets_then_local_return_appends_to_history() {
    let mut h = History::default();
    let chat = Uuid::new_v4();
    h.begin(false, Some(chat), 1, "Test");
    h.challenge(&device(), None);
    assert!(h.ui.events[1].body.contains("TEST-1234"));
    h.stage(Stage::SignedIn);
    h.stage(Stage::Allocate);
    h.stage(Stage::ChatReady);
    assert_eq!(h.ui.events.len(), 3);
    assert!(h.ui.progress.is_none());
    let saved = &h.ui.events[1];
    assert_eq!(saved.title, "Signed in to Codex");
    assert!(saved.primary.is_none() && saved.body.is_empty() && saved.expires.is_none());
    h.begin(true, Some(chat), 1, "Test");
    assert_eq!(h.ui.progress.as_ref().unwrap().badge, Badge::Local);
    h.stage(Stage::ChatClosing);
    assert!(h.ui.progress.is_some());
    h.stage(Stage::ChatStopped);
    assert!(h.ui.progress.is_none());
    assert_eq!(h.ui.events.len(), 5);
    assert_eq!(h.ui.events[4].title, "Test moved to this device");
}
#[test]
fn sibling_chat_can_refresh_the_move_but_only_main_gets_the_sign_in_card() {
    let mut view = MainView::new();
    let bot = Uuid::new_v4();
    let main = Uuid::new_v4();
    let sibling = Uuid::new_v4();
    let h = view.cloud_watch.timeline.bots.entry(bot).or_default();
    h.begin(false, Some(main), 1, "Test");
    let secondary = h.for_chat(sibling).unwrap();
    assert!(secondary.progress.is_some() && secondary.events.is_empty());
    let (tx, rx) = mpsc::sync_channel(1);
    view.cloud_watch.refresh = Some(tx);
    assert!(view.move_action(bot, secondary.generation, Action::Check));
    assert_eq!(rx.try_recv(), Ok(()));
    assert!(!view.move_action(bot, secondary.generation, Action::Check));
    let h = view.cloud_watch.timeline.bots.get_mut(&bot).unwrap();
    h.challenge(&device(), None);
    assert!(h.for_chat(sibling).unwrap().events.is_empty());
    assert_eq!(
        h.for_chat(main).unwrap().events[1].primary,
        Some(Action::Browser)
    );
    h.stage(Stage::Cancelled);
    assert!(h.for_chat(sibling).is_none());
}
#[test]
fn expired_card_cannot_repeat_a_challenge_or_open_the_browser() {
    let mut h = History::default();
    h.begin(false, None, 1, "Test");
    h.challenge(&device(), None);
    h.stage(Stage::Expired);
    assert_eq!(h.ui.events[1].primary, Some(Action::Retry));
    assert!(!h.ui.events[1].body.contains("TEST-1234"));
    assert!(h.ui.events[1].expires.is_none() && h.ui.progress.is_none());
    h.begin(false, None, 1, "Test");
    assert!(h.ui.events[1].primary.is_none());
}
