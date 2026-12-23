// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::managed_surface::tests::surface;

#[test]
fn assignment_retry_addresses_only_the_visible_terminal_turn_and_keeps_partial_output() {
    use koru_ai_core::bots::references::ReferenceStatus;
    for (status, state) in [
        (ReferenceStatus::Failed, "interrupted"),
        (ReferenceStatus::Stopped, "stopped"),
    ] {
        let (mut view, commands, _) = surface();
        let turn = fail(&mut view, state);
        let thread = view.managed.as_ref().unwrap().thread();
        assert_eq!(
            view.assignment_retry(thread, status),
            None,
            "a follow-up is waiting"
        );
        let snapshot = &mut view.managed.as_mut().unwrap().snapshot;
        snapshot.waiting_messages = 0;
        snapshot.turns[0].details = serde_json::json!({});
        let partial = uuid::Uuid::new_v4();
        snapshot.turns[0].reply_message = Some(partial);
        assert_eq!(view.assignment_retry(thread, status), Some(turn.id));
        assert_eq!(
            view.assignment_retry(thread, ReferenceStatus::NeedsYou),
            None
        );
        assert!(!view.retry_assignment(ChatId::new(), status, turn.id));
        assert!(!view.retry_assignment(thread, status, uuid::Uuid::new_v4()));
        assert!(view.retry_assignment(thread, status, turn.id));
        assert!(matches!(commands.try_iter().last(), Some(Command::Engine {
            thread: outer, command: C::Retry { thread: inner, turn: id, fresh: false, .. }
        }) if outer == thread && inner == thread && id == turn.id));
        let snapshot = &mut view.managed.as_mut().unwrap().snapshot;
        assert_eq!(snapshot.turns[0].reply_message, Some(partial));
        snapshot.turns[0].state = "running".into();
        assert!(!view.retry_assignment(thread, status, turn.id));
    }
}

fn fail(view: &mut ChatSurface, state: &str) -> wire::ActiveTurn {
    let managed = view.managed.as_mut().unwrap();
    let turn = wire::ActiveTurn {
        id: uuid::Uuid::new_v4(),
        bot: managed.snapshot.conversation.label.bot_id.as_uuid(),
        state: state.into(),
        generation: 9,
        session: Some(uuid::Uuid::new_v4()),
        worker: Some(uuid::Uuid::new_v4()),
        reply_message: None,
        created_at_ms: 1,
        details: serde_json::json!({"setup_failure": "provider"}),
    };
    managed.snapshot.turns = vec![turn.clone()];
    managed.snapshot.waiting_messages = 1;
    turn
}

/// **A turn that could not start says so above the composer, with Retry
/// and Stop** — not *Waiting to start…* with no way on — and Retry keeps the
/// session when possible (the engine automatically falls back to a fresh
/// provider session if resume fails), without asking the person to choose.
#[test]
fn a_room_exposes_the_failed_speaker_even_when_the_lead_succeeded() {
    let (mut view, jobs, _) = surface();
    let turn = fail(&mut view, "needs_you");
    let other = uuid::Uuid::new_v4();
    let state = view.managed.as_mut().unwrap();
    state.snapshot.room = Some(crate::managed_surface::tests::fixture_room(&[
        turn.bot, other,
    ]));
    state.snapshot.turns[0].bot = other;
    assert_eq!(view.room_failure_name(), Some("Specialist 1"));
    assert_eq!(
        view.footer_link_kinds(),
        FailureAction::ALL.map(FooterLink::Failure).to_vec()
    );
    assert!(view.run_failure_action(FailureAction::Retry));
    assert!(
        matches!(jobs.try_recv().unwrap(),Command::Engine{command:C::Retry{turn:id,..},..} if id == turn.id)
    );
    assert!(view.run_failure_action(FailureAction::Stop));
    assert!(
        matches!(jobs.try_recv().unwrap(),Command::Engine{command:C::StopRoom{target,..},..} if target == turn.id)
    );
}

#[test]
fn a_failed_start_offers_retry_and_stop() {
    let (mut view, commands, _) = surface();
    assert!(view.failed_start().is_none());
    let turn = fail(&mut view, "needs_you");
    // Over a live gap too: the gap line would hide the only way on.
    view.managed.as_mut().unwrap().gap = true;
    assert_eq!(
        view.footer_line(),
        Some(koru_i18n::t(
            view.lang,
            koru_i18n::Key::BotsEngineCouldNotStart
        ))
    );
    assert_eq!(
        view.footer_link_kinds(),
        FailureAction::ALL.map(FooterLink::Failure).to_vec()
    );
    while commands.try_recv().is_ok() {}
    for action in FailureAction::ALL {
        assert!(view.run_failure_action(action));
        let sent = commands.try_iter().last().expect("a command");
        match (action, sent) {
            (
                FailureAction::Retry,
                Command::Engine {
                    command:
                        C::Retry {
                            turn: retried,
                            fresh,
                            ..
                        },
                    ..
                },
            ) => {
                assert_eq!(retried, turn.id);
                assert!(!fresh);
            }
            (
                FailureAction::Stop,
                Command::Engine {
                    command: C::Stop { turn: stopped, .. },
                    ..
                },
            ) => {
                assert_eq!(stopped.id, turn.id);
            }
            (action, _) => panic!("{action:?} sent something else"),
        }
    }

    // A turn that is running, or a setup that went fine, offers nothing.
    let (mut running, _, _) = surface();
    let mut turn = fail(&mut running, "running");
    assert!(running.failed_start().is_none());
    turn.state = "needs_you".into();
    turn.details = serde_json::json!({});
    running.managed.as_mut().unwrap().snapshot.turns = vec![turn];
    assert!(running.failed_start().is_none());
    assert!(!running.run_failure_action(FailureAction::Retry));
}

/// **An agent that cannot run as a Bot says so, with Stop alone**
/// (2026-11-24: "Couldn't start agy … tried many times"). Antigravity's
/// sub-agents cannot be switched off, so Koru refuses it a Bot's
/// credentials before anything starts; Retry and Start new could never
/// work, so they are not offered.
#[test]
fn an_unsupported_agent_offers_stop_alone() {
    let (mut view, commands, _) = surface();
    let turn = fail(&mut view, "needs_you");
    view.managed.as_mut().unwrap().snapshot.turns[0].details =
        serde_json::json!({"setup_failure": "unsupported"});
    assert!(view.failed_start().is_none());
    assert_eq!(
        view.footer_line(),
        Some(koru_i18n::t(
            view.lang,
            koru_i18n::Key::BotsEngineAgentUnsupported
        ))
    );
    assert_eq!(
        view.footer_link_kinds(),
        vec![FooterLink::Failure(FailureAction::Stop)]
    );
    while commands.try_recv().is_ok() {}
    assert!(!view.run_failure_action(FailureAction::Retry));
    assert!(view.run_failure_action(FailureAction::Stop));
    assert!(matches!(
        commands.try_iter().last(),
        Some(Command::Engine { command: C::Stop { turn: stopped, .. }, .. }) if stopped.id == turn.id
    ));
}

/// **A start that failed before it had a session says so too**
/// (2026-11-25: "CFO is blocked"). CFO's pages could not be read while the
/// workspace was starting, so no session was granted; the line never
/// showed, and what the person sent after waited behind it unseen. Its
/// Stop names the turn by the nil session.
#[test]
fn a_start_that_failed_before_its_session_offers_the_same_ways_on() {
    let (mut view, commands, _) = surface();
    let turn = fail(&mut view, "needs_you");
    let managed = view.managed.as_mut().unwrap();
    managed.snapshot.turns[0].session = None;
    managed.snapshot.turns[0].details = serde_json::json!({"setup_failure": "context"});
    assert_eq!(
        view.footer_line(),
        Some(koru_i18n::t(
            view.lang,
            koru_i18n::Key::BotsEngineCouldNotStart
        ))
    );
    while commands.try_recv().is_ok() {}
    assert!(view.run_failure_action(FailureAction::Stop));
    assert!(matches!(
        commands.try_iter().last(),
        Some(Command::Engine { command: C::Stop { turn: stopped, .. }, .. })
            if stopped.id == turn.id && stopped.session.is_nil()
    ));
}

/// **The line closes with its ×** (2026-11-25: "I can't close the message
/// by pressing X"), and a later turn that could not start says so again.
#[test]
fn a_failed_starts_line_closes_and_the_next_failure_shows_again() {
    let (mut view, _, _) = surface();
    fail(&mut view, "needs_you");
    let could_not_start = koru_i18n::t(view.lang, koru_i18n::Key::BotsEngineCouldNotStart);
    assert_eq!(view.footer_line(), Some(could_not_start));
    assert!(view.dismiss_footer());
    assert_ne!(view.footer_line(), Some(could_not_start));
    assert!(view.footer_link_kinds().is_empty());
    // The same words for another turn are news.
    fail(&mut view, "needs_you");
    assert_eq!(view.footer_line(), Some(could_not_start));
}

#[test]
fn trashed_memory_page_explains_why_and_offers_restore_and_choose_another() {
    let (mut view, commands, _) = surface();
    let turn = fail(&mut view, "needs_you");
    let managed = view.managed.as_mut().unwrap();
    managed.snapshot.turns[0].session = None;
    managed.snapshot.turns[0].details = serde_json::json!({"setup_failure": "memory_in_trash"});

    assert_eq!(
        view.footer_line(),
        Some(koru_i18n::t(
            view.lang,
            koru_i18n::Key::BotsEngineMemoryInTrash
        ))
    );
    assert_eq!(
        view.footer_link_kinds(),
        vec![
            FooterLink::Failure(FailureAction::RestoreMemory),
            FooterLink::Failure(FailureAction::ChooseMemory),
        ]
    );
    while commands.try_recv().is_ok() {}
    assert!(view.run_failure_action(FailureAction::RestoreMemory));
    assert_eq!(
        view.take_memory_trash_action(),
        Some(MemoryTrashAction::Restore)
    );
    assert!(view.run_failure_action(FailureAction::ChooseMemory));
    assert_eq!(
        view.take_memory_trash_action(),
        Some(MemoryTrashAction::ChooseAnother)
    );
    assert!(view.retry_memory_in_trash());
    assert!(matches!(
        commands.try_iter().last(),
        Some(Command::Engine { command: C::Retry { turn: retried, fresh: false, .. }, .. })
            if retried == turn.id
    ));
}

#[test]
fn auth_required_failure_shows_needs_sign_in_banner_and_opens_settings() {
    let (mut view, commands, _) = surface();
    let turn = fail(&mut view, "needs_you");
    let managed = view.managed.as_mut().unwrap();
    managed.snapshot.turns[0].session = None;
    managed.snapshot.turns[0].details =
        serde_json::json!({"setup_failure": "authentication_required"});

    assert!(view.failed_start().is_none());
    assert!(view.auth_required_start().is_some());
    assert_eq!(
        view.footer_line(),
        Some(koru_i18n::t(
            view.lang,
            koru_i18n::Key::BotsEngineAuthRequired
        ))
    );
    assert_eq!(
        view.footer_link_kinds(),
        vec![
            FooterLink::Failure(FailureAction::SignIn),
            FooterLink::Failure(FailureAction::Retry),
            FooterLink::Failure(FailureAction::Stop),
        ]
    );
    while commands.try_recv().is_ok() {}
    assert!(view.run_failure_action(FailureAction::SignIn));
    assert!(view.take_agent_settings_request());
    assert!(view.run_failure_action(FailureAction::Retry));
    assert!(matches!(
        commands.try_iter().last(),
        Some(Command::Engine { command: C::Retry { turn: retried, fresh: false, .. }, .. })
            if retried == turn.id
    ));
    assert!(view.run_failure_action(FailureAction::Stop));
    assert!(matches!(
        commands.try_iter().last(),
        Some(Command::Engine { command: C::Stop { turn: stopped, .. }, .. })
            if stopped.id == turn.id
    ));
}

#[test]
fn run_ended_mid_turn_shows_stopped_unexpectedly_and_offers_retry_and_stop() {
    let (mut view, commands, _) = surface();
    let turn = fail(&mut view, "needs_you");
    let managed = view.managed.as_mut().unwrap();
    managed.snapshot.turns[0].details = serde_json::json!({"setup_failure": "run_ended"});

    assert!(view.failed_start().is_some());
    assert_eq!(
        view.footer_line(),
        Some(koru_i18n::t(view.lang, koru_i18n::Key::BotsEngineRunEnded))
    );
    assert_eq!(
        view.footer_link_kinds(),
        vec![
            FooterLink::Failure(FailureAction::Retry),
            FooterLink::Failure(FailureAction::Stop),
        ]
    );
    while commands.try_recv().is_ok() {}
    assert!(view.run_failure_action(FailureAction::Retry));
    assert!(matches!(
        commands.try_iter().last(),
        Some(Command::Engine { command: C::Retry { turn: retried, fresh: false, .. }, .. })
            if retried == turn.id
    ));
    assert!(view.run_failure_action(FailureAction::Stop));
    assert!(matches!(
        commands.try_iter().last(),
        Some(Command::Engine { command: C::Stop { turn: stopped, .. }, .. })
            if stopped.id == turn.id
    ));
}

#[test]
fn classified_provider_failures_show_specific_localized_copy_with_retry_and_stop() {
    for (reason, expected_key) in [
        ("rate_limited", koru_i18n::Key::BotsFailureRateLimited),
        ("quota_exceeded", koru_i18n::Key::BotsFailureQuotaExceeded),
        ("provider_overloaded", koru_i18n::Key::BotsFailureOverloaded),
        ("provider_timeout", koru_i18n::Key::RunFailureTimedOut),
        (
            "model_unavailable",
            koru_i18n::Key::AiFailureModelUnavailable,
        ),
        (
            "reasoning_rejected",
            koru_i18n::Key::AiAgentReasoningRejected,
        ),
        (
            "missing_executable",
            koru_i18n::Key::TerminalManagedInstallRequired,
        ),
        (
            "provider_version",
            koru_i18n::Key::TerminalManagedProviderIncompatible,
        ),
        (
            "provider_handshake",
            koru_i18n::Key::BotsRoutineFailureHandshake,
        ),
        ("configuration", koru_i18n::Key::AiFailureConfiguration),
        ("provider_exited", koru_i18n::Key::BotsEngineRunEnded),
    ] {
        let (mut view, _, _) = surface();
        fail(&mut view, "needs_you");
        view.managed.as_mut().unwrap().snapshot.turns[0].details =
            serde_json::json!({"setup_failure": reason});
        assert!(view.failed_start().is_some(), "{reason}");
        assert_eq!(
            view.footer_line(),
            Some(koru_i18n::t(view.lang, expected_key)),
            "unexpected footer copy for {reason}"
        );
        assert_eq!(
            view.footer_link_kinds(),
            FailureAction::ALL.map(FooterLink::Failure).to_vec(),
            "unexpected actions for {reason}"
        );
    }
}
