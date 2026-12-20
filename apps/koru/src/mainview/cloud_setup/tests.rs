// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn helper_failure_matches_the_operation_that_started_it() {
    assert_eq!(Stage::Opening.failure_for_start(), Stage::ViewerFailed);
    assert_eq!(Stage::WaitingIdle.failure_for_start(), Stage::ModeFailed);
    assert_eq!(Stage::ChatClosing.failure_for_start(), Stage::ChatWorking);
    assert_eq!(Stage::ChatStarting.failure_for_start(), Stage::ChatFailed);
}

#[test]
fn new_move_of_unchanged_chat_has_a_distinct_pool_binding() {
    let original = format!(
        "s1.{}.{}.grok.64656661756c74.{}.1.0.light.tools-treg",
        "1".repeat(32),
        "2".repeat(160),
        "3".repeat(64)
    );
    let attempt = uuid::Uuid::new_v4();
    let bound = pool_selection(&original, attempt).unwrap();
    assert_eq!(pool_selection(&original, attempt).unwrap(), bound);
    assert_ne!(
        pool_selection(&original, uuid::Uuid::new_v4()).unwrap(),
        bound
    );
    let (_, request) = MoveSelection::parse(&bound).unwrap().signin();
    assert_eq!(format!("s1.{}.light.tools-treg", &request[3..]), bound);
    assert_ne!(bound, original);
}

#[test]
fn pool_rejoin_is_per_bot_and_bounded_across_rescans() {
    let mut retries = Rejoins::default();
    let a = uuid::Uuid::from_u128(1);
    let b = uuid::Uuid::from_u128(2);
    let now = Instant::now();
    assert!(retries.due(a, now));
    assert!(!retries.due(a, now));
    assert!(retries.due(b, now));
    for seconds in [5, 25, 85, 205] {
        assert!(retries.due(a, now + std::time::Duration::from_secs(seconds)));
    }
    let later = |seconds| now + std::time::Duration::from_secs(seconds);
    assert!(!retries.due(a, later(445)));
    assert!(retries.due(a, later(446)));
    assert!(!retries.due(a, later(447)));
    // Sleeping overnight earns one attempt, never a burst of missed retries.
    assert!(retries.due(a, later(86400)));
    assert!(!retries.due(a, later(86400)));
    assert!(retries.due(a, later(86700)));
    retries.0.remove(&a);
    assert!(retries.due(a, now));
}
use koru_ai_core::bots::{BotId, BotRequestId, DeviceId};
use koru_store_core::ids::WorkspaceId;

#[test]
fn transient_scan_errors_retry_without_polling_healthy_or_forgetting_unreadable_routes() {
    let mut attempts = 0;
    let recovered = rescan(
        || {
            attempts += 1;
            if attempts == 1 {
                Err(std::io::ErrorKind::PermissionDenied.into())
            } else {
                Ok(Routes::default())
            }
        },
        |_| {},
    );
    assert!(recovered.is_some_and(|r| r.is_empty()));
    assert_eq!(attempts, 2);
    let failed = rescan(|| Err(std::io::ErrorKind::PermissionDenied.into()), |_| {});
    assert!(failed.is_none());
}

#[test]
fn setup_return_and_viewer_retain_their_selected_bot() {
    let bot = uuid::Uuid::new_v4();
    let scope = format!("{}{}{}", "1".repeat(96), bot.simple(), "2".repeat(32));
    let selector = format!("m1.{}.{scope}.grok.default", "3".repeat(32));
    assert_eq!(selected_bot(&selector), Some(bot));
    let hosted = selector.replacen("m1.", "a1.", 1);
    assert!(is_chat(&hosted));
    assert_eq!(selected_bot(&hosted), Some(bot));
    let shared = selector.replacen("m1.", "s1.", 1);
    assert!(is_chat(&shared));
    assert_eq!(selected_bot(&shared), Some(bot));
    assert_eq!(selected_bot(&format!("r1.{}", bot.simple())), Some(bot));
    assert_eq!(selected_bot(&format!("c1.{}", bot.simple())), Some(bot));
    assert_eq!(selected_bot("c1."), None);
    assert_eq!(selected_bot("r1.invalid"), None);
    for prefix in ["l1", "d1"] {
        let request = format!("{prefix}.{}", bot.simple());
        assert!(is_chat(&request));
        assert_eq!(selected_bot(&request), Some(bot));
    }
}

#[test]
fn mode_changes_need_ordered_receipts() {
    let parse = |s: &str| chat_progress(s.as_bytes(), false, &mut |_| {}).unwrap();
    assert_eq!(parse("waiting\nswitching\nswitched"), Stage::ModeChanged);
    assert_eq!(parse("waiting\nswitching\nrestored"), Stage::ModeRestored);
    assert_eq!(parse("switched"), Stage::Failed);
}

#[test]
fn shared_signin_keeps_the_whole_move_identity_without_tools_or_a_legacy_retry() {
    let scope = "1".repeat(160);
    let rest = format!(
        "{}.{scope}.grok.64656661756c74.{}.2.0",
        "6".repeat(32),
        "a".repeat(64)
    );
    let routes = Routes::default();
    for (target, command) in [
        ("s1", "signin-shared"),
        ("a1", "signin-host"),
        ("m1", "signin"),
    ] {
        let input = format!("{target}.{rest}.tools-koru");
        let selected = MoveSelection::parse(&input).unwrap();
        let expected = if target == "s1" {
            format!("m1.{rest}")
        } else {
            format!("v1.{}.grok.64656661756c74", &scope[..128])
        };
        assert_eq!(selected.signin(), (command, expected));
        assert_eq!(selected.admitted(&routes), target == "m1");
    }
    assert!(MoveSelection::parse(&format!("x1.{rest}")).is_none());
    let light = format!("s1.{rest}.light.tools-koru");
    assert_eq!(
        MoveSelection::parse(&light).unwrap().signin(),
        ("signin-shared", format!("m1.{rest}"))
    );
    assert!(MoveSelection::parse(&format!("m1.{rest}.light")).is_none());
    assert!(MoveSelection::parse(&format!("s1.{rest}.light.light")).is_none());
    assert!(MoveSelection::parse(&format!("s1.{rest}.extra")).is_none());
    assert!(MoveSelection::parse(&format!("s1.{}", rest.replace(&scope, "bad"))).is_none());
}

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
    assert_eq!(run("starting\nready\n", false), Stage::ChatReady);
    assert_eq!(
        run("starting\nprovider-start\n", false),
        Stage::ProviderStartFailed
    );
    assert_eq!(run("provider-start\n", true), Stage::Failed);
    assert_eq!(run("starting\nmodel-failed\n", false), Stage::ModelFailed);
    assert_eq!(run("starting\nmodel-timeout\n", false), Stage::ModelTimeout);
    assert_eq!(run("starting\nmodel-failed\n", true), Stage::Failed);
    assert_eq!(run("starting\nmodel-failed extra\n", false), Stage::Failed);
    assert_eq!(run("starting\nready\nmodel-failed\n", false), Stage::Failed);
    assert_eq!(
        run("starting\nintegration\n", false),
        Stage::IntegrationUnavailable
    );
    assert_eq!(run("opened\n", false), Stage::Opened);
    assert_eq!(run("opened\n", true), Stage::Failed);
    assert_eq!(run("starting\nready\nlocal\n", false), Stage::ChatStopped);
    assert_eq!(run("starting\nready\nheld\n", false), Stage::ChatHeld);
    assert_eq!(run("starting\nlocal\n", false), Stage::Failed);
    assert_eq!(run("local\n", true), Stage::ChatStopped);
    assert_eq!(run("starting\nready\n", true), Stage::Failed);
    assert_eq!(run("ready\nlocal\n", false), Stage::Failed);
}
