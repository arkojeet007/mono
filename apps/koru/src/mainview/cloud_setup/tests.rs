// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::bots::{BotId, BotRequestId, DeviceId};
use koru_store_core::ids::WorkspaceId;

#[test]
fn check_selection_is_scoped_to_home_and_hashes_model_and_revision() {
    let mut bot = crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "private", false);
    let profile = uuid::Uuid::new_v4();
    let home = bot.home_workspace.as_uuid();
    let before = check_request(&bot, profile, home).unwrap();
    let fields = before.split('.').collect::<Vec<_>>();
    assert_eq!(fields.len(), 4);
    assert_eq!(fields[0], "p1");
    assert_eq!(fields[1].len(), 160);
    assert!(fields[1].ends_with(&format!(
        "{}{}",
        bot.id.as_uuid().simple(),
        profile.simple()
    )));
    assert_eq!(fields[2], "codex");
    assert_eq!(fields[3].len(), 64);
    assert!(!before.contains("fixture"));
    assert!(check_request(&bot, uuid::Uuid::nil(), home).is_err());
    assert!(check_request(&bot, profile, uuid::Uuid::new_v4()).is_err());
    bot.revision += 1;
    let revised = check_request(&bot, profile, home).unwrap();
    assert_ne!(before, revised);
    bot.config.model.requested_model = "other".into();
    assert_ne!(revised, check_request(&bot, profile, home).unwrap());
}

#[test]
fn an_unknown_grok_result_does_not_claim_no_prompt_was_sent() {
    assert!(!Stage::NoReply.running());
    assert!(!Stage::NoSend.running());
    assert!(Stage::NoReply.text().contains("may have been sent"));
    assert!(Stage::NoSend.text().contains("No prompt sent"));
}

#[test]
fn grok_requires_the_requested_timestamp_and_shutdown_before_success() {
    let stamp = 1797191111;
    let run = |log: &str| progress(log.as_bytes(), Some(stamp), &mut |_| {}).unwrap();
    assert_eq!(
        run("boot\nverified 1797191111\nshutdown\npassed\n"),
        Stage::Reply(stamp)
    );
    assert_eq!(run("boot\nunsent\n"), Stage::NoSend);
    for log in [
        "boot\nruntime\nshutdown\npassed\n",
        "boot\nverified 1797191112\nshutdown\npassed\n",
        "boot\nverified 1797191111\npassed\n",
        "boot\nverified 1797191111\nshutdown\npassed\nextra\n",
        "boot\nverified 1797191111\nshutdown\n",
    ] {
        assert!(!matches!(run(log), Stage::Passed | Stage::Reply(_)));
    }
}

#[test]
fn a_complete_ordered_sequence_is_required_to_pass() {
    let mut stages = Vec::new();
    let result = progress(
        &b"boot\r\nruntime\r\nshutdown\r\npassed\r\n"[..],
        None,
        &mut |s| stages.push(s),
    );
    assert_eq!(result.unwrap(), Stage::Passed);
    assert_eq!(stages, [Stage::Boot, Stage::Runtime, Stage::Shutdown]);
    assert_eq!(
        progress(&b"busy\n"[..], None, &mut |_| {}).unwrap(),
        Stage::Busy
    );
    for log in [
        "",
        "boot\n",
        "boot\nruntime\npassed\n",
        "passed\n",
        "busy\npassed\n",
        "boot\nruntime\nshutdown\npassed\nother\n",
    ] {
        assert_ne!(
            progress(log.as_bytes(), None, &mut |_| {}).unwrap(),
            Stage::Passed
        );
    }
}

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
fn first_message_keeps_setup_available_but_a_pending_folder_lock_blocks_it() {
    let mut bot = crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "private", false);
    let before = request(&bot).unwrap();
    bot.folder_frozen_at_ms = Some(123);
    assert_eq!(request(&bot).unwrap(), before);
    bot.folder_lock_request = Some(BotRequestId::mint());
    assert!(request(&bot).is_err());
    bot.folder_lock_request = None;
    assert_eq!(request(&bot).unwrap(), before);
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

#[test]
fn vm_chat_progress_requires_ready_and_clean_return() {
    let run = |raw: &str, returning| chat_progress(raw.as_bytes(), returning, &mut |_| {}).unwrap();
    assert_eq!(run("starting\nready\nlocal\n", false), Stage::ChatStopped);
    assert_eq!(run("starting\nready\nheld\n", false), Stage::ChatHeld);
    assert_eq!(run("starting\nlocal\n", false), Stage::Failed);
    assert_eq!(run("local\n", true), Stage::ChatStopped);
    assert_eq!(run("starting\nready\n", true), Stage::Failed);
    assert_eq!(run("ready\nlocal\n", false), Stage::Failed);
}
