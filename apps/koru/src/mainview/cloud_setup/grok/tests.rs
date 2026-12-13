// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::{
    AiProviderId, Chat, ProfileId, Timestamp,
    bots::{BotChatLabel, BotConversation, BotId},
};
use koru_store_core::ids::WorkspaceId;

fn fixture() -> (Bot, Uuid, thread::Snapshot) {
    let mut bot = crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "secret-name", false);
    bot.config.model.provider = AiProviderId::parse("agent-grok").unwrap();
    let profile = ProfileId::new();
    let mut current_model = bot.config.model.clone();
    current_model.requested_model = "default".into();
    let conversation = BotConversation {
        label: BotChatLabel {
            bot_id: bot.id,
            bot_name: bot.config.name.clone(),
            purpose: BotChatPurpose::Main,
        },
        chat: Chat {
            id: bot.main_chat,
            title: "private title".into(),
            private: true,
            current_model,
            branched_from: None,
            agent_working_folder: Some("private path".into()),
            agent_mode: None,
            agent_fast: None,
            pinned_at: None,
            profile_id: Some(profile),
            bot: None,
            created_at: Timestamp::from_millis(1),
            updated_at: Timestamp::from_millis(2),
        },
    };
    (
        bot,
        profile.as_uuid(),
        thread::Snapshot {
            conversation,
            revision: 1,
            settings_revision: 2,
            paused: false,
            team_paused: false,
            waiting_messages: 0,
            head_sequence: 2,
            turns: vec![],
            joined: true,
            participants: vec![],
            origin: None,
            context_usage: None,
        },
    )
}

#[test]
fn prepare_uses_the_effective_main_model_and_sends_no_free_text() {
    let (bot, profile, mut s) = fixture();
    let before = selector(&bot, profile, &s, 0).unwrap();
    assert!(
        before.starts_with("g1.")
            && before.contains(".grok.64656661756c74.")
            && before.ends_with(".2.0")
    );
    assert!(
        !before.contains("private") && !before.contains("secret") && !before.contains("fixture")
    );
    s.settings_revision += 1;
    assert_ne!(before, selector(&bot, profile, &s, 0).unwrap());
    s.conversation.chat.current_model.requested_model = "grok-4.7".into();
    assert!(
        selector(&bot, profile, &s, 1)
            .unwrap()
            .contains(".grok.67726f6b2d342e37.")
    );
}

#[test]
fn refuse_unrelated_or_busy_conversations() {
    let (bot, profile, mut s) = fixture();
    assert!(selector(&bot, Uuid::new_v4(), &s, 0).is_err());
    assert!(selector(&bot, profile, &s, 17).is_err());
    s.waiting_messages = 1;
    assert!(selector(&bot, profile, &s, 0).is_err());
    s.waiting_messages = 0;
    s.conversation.label.bot_id = BotId::mint();
    assert!(selector(&bot, profile, &s, 0).is_err());
    s.conversation.label.bot_id = bot.id;
    s.conversation.chat.current_model.provider = AiProviderId::parse("agent-codex").unwrap();
    assert!(selector(&bot, profile, &s, 0).is_err());
}
