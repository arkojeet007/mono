// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn challenge_opens_only_on_click_and_cancel_never_marks_the_bot_connected() {
    let mut view = MainView::new();
    let bot = uuid::Uuid::new_v4();
    let (send, receiver) = mpsc::channel();
    let (answers, input) = mpsc::channel();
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
        answers,
        opened: false,
    }))
    .unwrap();
    assert!(view.maintain_cloud_check());
    assert_eq!(koru_editor::browser::last_launch(), None);
    assert!(view.settle_confirm(true));
    assert_eq!(
        koru_editor::browser::last_launch(),
        Some((url.into(), true))
    );
    koru_editor::browser::clear_last_launch();
    assert!(view.settle_confirm(false));
    assert_eq!(input.try_recv(), Err(mpsc::TryRecvError::Disconnected));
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
    assert!(!valid_code("do not paste a password here"));
}
