// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::bots::{BotId, DeviceId};
use koru_store_core::ids::WorkspaceId;

#[test]
fn scoped_setup_excludes_names_and_folders() {
    let mut bot = crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "private", false);
    let first = request(&bot).unwrap();
    assert!(first.ends_with(".codex.66697874757265"));
    assert!(
        first
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.')
    );
    bot.config.name = "different".into();
    bot.config.working_folder = "D:\\do-not-send".into();
    assert_eq!(request(&bot).unwrap(), first);
    bot.owner_device = DeviceId::new();
    assert_ne!(request(&bot).unwrap(), first);
    bot.config.model.requested_model = "opus[1m]".into();
    assert!(request(&bot).is_err());
    bot.config.model.provider = koru_ai_core::AiProviderId::parse("agent-claude").unwrap();
    assert!(request(&bot).unwrap().ends_with(".claude.6f7075735b316d5d"));
}

#[test]
fn pending_changes_unsupported_agents_and_shell_input_are_refused() {
    let mut bot = crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "private", false);
    assert_eq!(runtime("agent-opencode"), Some("opencode"));
    assert_eq!(runtime("openai"), None);
    assert_eq!(runtime("agent-unavailable"), None);
    bot.lifecycle = BotLifecycle::Archived;
    assert!(request(&bot).is_err());
    bot.lifecycle = BotLifecycle::Active;
    for invalid in ["", "model;wt", "bad\nvalue", "$(bad)"] {
        bot.config.model.requested_model = invalid.into();
        assert!(request(&bot).is_err());
    }
}
