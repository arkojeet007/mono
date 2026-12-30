// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn strategies_match_each_coding_agents_local_auth_flow() {
    assert_eq!(
        strategy("grok"),
        Some(Strategy::BrowserOAuth(&["grok", "login", "--oauth"]))
    );
    assert_eq!(
        strategy("antigravity"),
        Some(Strategy::BrowserOAuth(&["agy", "login"]))
    );
    assert_eq!(
        strategy("opencode"),
        Some(Strategy::Terminal("opencode auth login"))
    );
    assert_eq!(strategy("kimi"), Some(Strategy::Terminal("kimi login")));
    assert_eq!(
        strategy("copilot"),
        Some(Strategy::Terminal("copilot login"))
    );
    assert_eq!(
        strategy("devin"),
        Some(Strategy::Terminal("devin auth login"))
    );
    assert_eq!(strategy("muse"), Some(Strategy::Terminal("muse login")));
    assert_eq!(strategy("qwen"), None);
    // Claude and Codex use ManagedAccount when available, otherwise BrowserOAuth.
    assert!(matches!(
        strategy("claude"),
        Some(Strategy::ManagedAccount | Strategy::BrowserOAuth(_))
    ));
    assert!(matches!(
        strategy("codex"),
        Some(Strategy::ManagedAccount | Strategy::BrowserOAuth(_))
    ));
}

#[test]
fn test_sign_in_lifecycle_tracks_browser_url_open_cancel_and_refresh() {
    let key = "grok";
    set_test_state(key, None);
    let initial = view(key);
    assert!(initial.can_sign_in);
    assert!(!initial.uses_terminal);
    assert!(!initial.signing_in);
    assert!(initial.terminal_fallback);

    assert_eq!(start(key), StartResult::StartedInBackground);
    let running = view(key);
    assert!(running.signing_in);
    assert!(!running.url_ready);
    assert!(!open_page(key));

    set_test_state(
        key,
        Some(TestState {
            signing_in: true,
            url: Some("https://cursor.com/api/auth/login?id=1".into()),
            ..TestState::default()
        }),
    );
    assert!(view(key).url_ready);
    assert!(open_page(key));
    assert_eq!(test_state(key).unwrap().opened, 1);

    assert!(cancel(key));
    assert!(!view(key).signing_in);
    assert_eq!(test_state(key).unwrap().cancelled, 1);

    // Terminal agents report NeedsTerminal without mutating background state.
    assert_eq!(start("opencode"), StartResult::NeedsTerminal);
    assert_eq!(start("qwen"), StartResult::Unavailable);

    queue_test_refresh(key);
    assert!(take_provider_refreshes().iter().any(|k| k == key));
    set_test_state(key, None);
}
