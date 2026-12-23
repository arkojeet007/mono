// SPDX-License-Identifier: MPL-2.0
use super::super::{Check, MainView};
use super::*;

#[test]
fn device_connection_requires_one_active_deepseek_key() {
    use serde_json::json;
    let key = |provider: &str, active: bool, value: &str| json!({"integrationID":provider, "active":active, "value":{"type":"key", "key":value}});
    let selected = key("deepseek", true, "selected-fixture");
    let inactive = key("deepseek", false, "unused-fixture");
    let read = |rows: serde_json::Value| active_deepseek_key(&serde_json::to_vec(&rows).unwrap());
    assert_eq!(
        read(json!([inactive, selected])).as_deref(),
        Some("selected-fixture")
    );
    for rows in [
        json!([]),
        json!([inactive]),
        json!([selected, selected]),
        json!([selected, key("other", false, "unrelated-fixture")]),
        json!([key("deepseek", true, "short")]),
        json!([{"integrationID":"deepseek","active":true,"value":{"type":"oauth"}}]),
    ] {
        assert!(read(rows).is_none());
    }
}

#[test]
fn concurrent_cloud_moves_offer_independent_cards_and_cancel_only_the_selected_bot() {
    use crate::mainview::{MenuAction, cloud_setup::SharedMove};
    use uuid::Uuid;
    let mut view = MainView::new();
    let live = Uuid::new_v4();
    let a = Uuid::from_u128(1);
    let b = Uuid::from_u128(2);
    let third = Uuid::from_u128(3);
    view.cloud_watch.routes = crate::cloud_desktop::routes::Routes::shared_fixture(
        Uuid::new_v4(),
        &[live, Uuid::new_v4(), Uuid::new_v4()],
    );
    let mut launch = |id, name: &str| {
        let (send, receiver) = mpsc::channel();
        let (answers, input) = mpsc::channel();
        assert!(view.chat_move_enabled(id, MenuAction::RouteGrokChat));
        view.cloud_watch.timeline.bots.entry(id).or_default().begin(
            false,
            Some(Uuid::new_v4()),
            0,
            name,
        );
        view.cloud_watch.moves.insert(
            id,
            SharedMove {
                approved: Box::new(crate::bots::tests::bot(
                    koru_ai_core::bots::BotId::from_uuid(id),
                    koru_store_core::ids::WorkspaceId::new(),
                    name,
                    false,
                )),
                tab: 4,
                selector: String::new(),
                stage: Stage::Allocate,
                receiver,
                signin: None,
            },
        );
        assert!(!view.chat_move_enabled(id, MenuAction::RouteGrokChat));
        send.send(Progress::Stage(Stage::SigningIn)).unwrap();
        send.send(Progress::Challenge(SignIn {
            provider: "claude".into(),
            url: format!("https://claude.ai/oauth/authorize?bot={name}"),
            device: None,
            key_for: None,
            device_key_failed: false,
            answers,
            opened: false,
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(60),
        }))
        .unwrap();
        (send, input)
    };
    let (one, first) = launch(a, "One");
    let (two, second) = launch(b, "Two");
    assert!(!view.chat_move_enabled(third, MenuAction::RouteGrokChat));
    assert!(view.chat_move_enabled(live, MenuAction::ControlCloud));
    assert!(view.maintain_cloud_check());
    assert!(view.confirm.is_none());
    let gen_a = view.cloud_watch.timeline.bots[&a].ui.generation;
    let gen_b = view.cloud_watch.timeline.bots[&b].ui.generation;
    assert!(view.move_action(a, gen_a, koru_ai_ui::bot_move::Action::Cancel));
    assert!(!view.move_action(a, gen_a, koru_ai_ui::bot_move::Action::Browser));
    assert!(matches!(
        first.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    assert!(matches!(second.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert!(!view.maintain_cloud_check());
    assert!(view.cloud_watch.moves[&b].signin.is_some());
    one.send(Progress::Stage(Stage::Cancelled)).unwrap();
    assert!(view.maintain_cloud_check());
    assert!(view.chat_move_enabled(third, MenuAction::RouteGrokChat));
    assert!(view.confirm.is_none());
    assert_eq!(view.cloud_watch.timeline.bots[&b].ui.generation, gen_b);
    two.send(Progress::Stage(Stage::ChatReady)).unwrap();
    assert!(view.maintain_cloud_check());
    assert!(view.confirm.is_none() && view.cloud_watch.moves.is_empty());
    assert!(view.chat_connected(live) && view.chat_connected(b) && !view.chat_connected(a));
}

#[test]
fn challenge_opens_only_on_click_and_cancel_never_marks_the_bot_connected() {
    let mut view = MainView::new();
    let bot = uuid::Uuid::new_v4();
    let (send, receiver) = mpsc::channel();
    let (answers, input) = mpsc::channel();
    view.cloud_watch
        .timeline
        .bots
        .entry(bot)
        .or_default()
        .begin(false, Some(uuid::Uuid::new_v4()), 0, "Grok");
    view.cloud_check = Some(Check::Startup {
        receiver,
        bot: Some(bot),
        signin: None,
        resume: None,
    });
    let url = "https://cursor.com/api/auth/login?state=fixture";
    koru_editor::browser::clear_last_launch();
    send.send(Progress::Challenge(SignIn {
        provider: "grok".into(),
        url: url.into(),
        device: None,
        key_for: None,
        device_key_failed: false,
        answers,
        opened: false,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(60),
    }))
    .unwrap();
    assert!(view.maintain_cloud_check());
    assert_eq!(koru_editor::browser::last_launch(), None);
    let generation = view.cloud_watch.timeline.bots[&bot].ui.generation;
    assert!(view.move_action(bot, generation, koru_ai_ui::bot_move::Action::Browser));
    assert_eq!(
        koru_editor::browser::last_launch(),
        Some((url.into(), true))
    );
    koru_editor::browser::clear_last_launch();
    let generation = view.cloud_watch.timeline.bots[&bot].ui.generation;
    assert!(view.move_action(bot, generation, koru_ai_ui::bot_move::Action::Cancel));
    assert!(matches!(
        input.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    send.send(Progress::Stage(Stage::Cancelled)).unwrap();
    assert!(view.maintain_cloud_check());
    assert!(view.confirm.is_none() && view.cloud_check.is_none());
    assert!(!view.chat_connected(bot));
}

#[test]
fn browser_challenges_are_bound_to_the_selected_provider() {
    let url = "https://cursor.com/api/auth/login?state=example";
    assert!(allowed("grok", url));
    assert!(!allowed("claude", url));
    assert!(allowed(
        "claude",
        "https://claude.ai/cai/oauth/authorize?state=test"
    ));
    assert!(allowed(
        "claude",
        "https://claude.ai/oauth/authorize?state=test"
    ));
    for bad in [
        "https://cursor.com.evil.test/api/auth/login?x",
        "https://cursor.com@evil.test/api/auth/login?x",
        "http://cursor.com/api/auth/login?x",
        "https://cursor.com:8123/api/auth/login?x",
        "https://cursor.com/api/auth/login?x\n",
    ] {
        assert!(!allowed("grok", bad));
    }
    assert!(device("XY12-ABCD"));
    assert!(!device("abcd-1234"));
    assert!(!valid_code("claude", "do not paste a password here"));
    assert!(valid_code("antigravity", "4/abcdefghijklmnopqr"));
    assert!(!valid_code("claude", "4/abcdefghijklmnopqr"));
}
