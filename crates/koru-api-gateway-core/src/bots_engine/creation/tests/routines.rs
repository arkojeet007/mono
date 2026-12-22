// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::bots::*;
use koru_bots_engine::routines as native;

#[test]
fn clear_forwards_one_bound_and_checks_authority_before_every_call() {
    use koru_ai_wire::bot_routines::{Command as C, Response as R};
    let mut f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap()
        .id;
    let owner = crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![koru_ai_api::AiScope::ManageBots.as_str().into()],
    };
    let routine = Uuid::new_v4();
    let inner = f.gateway.call.clone();
    f.gateway.call = Arc::new(move |request: person::Request| {
        if let Command::ClearRoutineReviews {
            bot: asked,
            routine: filter,
            through_ms,
            through_sequence,
            ..
        } = &request.command
        {
            assert_eq!(*asked, bot.as_uuid());
            assert_eq!(*filter, Some(routine));
            let count = match (*through_ms, *through_sequence) {
                (Some(13), None) => 1,
                (None, Some(7)) => 2,
                _ => panic!("invalid clear forwarded"),
            };
            return Ok(person::Reply(
                serde_json::json!({"answer":count,"replayed":false}),
            ));
        }
        inner(request)
    });
    let clear = |through_ms, through_sequence| C::ClearReviews {
        id: Uuid::new_v4(),
        bot,
        routine: Some(routine),
        through_ms,
        through_sequence,
    };
    for command in [clear(None, None), clear(Some(13), Some(7))] {
        assert!(matches!(
            f.gateway.routine_command(&owner, command),
            Err(Error::InvalidRequest)
        ));
    }
    let card = clear(None, Some(7));
    let denied = crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![],
    };
    assert!(matches!(
        f.gateway.routine_command(&denied, card.clone()),
        Err(Error::NotAllowed)
    ));
    for (command, expected) in [(clear(Some(13), None), 1), (card.clone(), 2)] {
        assert!(matches!(f.gateway.routine_command(&owner,command),
            Ok(R::ClearedReviews{cleared,replayed:false,..}) if cleared==expected));
    }
    f.store.moved.store(true, Ordering::Relaxed);
    assert!(matches!(
        f.gateway.routine_command(&owner, card),
        Err(Error::NotAllowed)
    ));
}

#[test]
fn importance_and_history_share_workspace_checks_including_replays() {
    use koru_ai_core::bots::queue::{Handled, HistoryDays, HistorySection, Level};
    use koru_ai_wire::bot_routines::{Command as C, Response as R};
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let owner = crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![koru_ai_api::AiScope::ManageBots.as_str().into()],
    };
    let command = C::Create {
        importance: Level::High,
        id: Uuid::new_v4(),
        bot: bot.id,
        expected_bot_revision: bot.revision,
        name: "Watch changes".into(),
        objective: "Report changes".into(),
        recurrence: RoutineRecurrenceRule::zoned("0 9 * * *".parse().unwrap(), "UTC").unwrap(),
        run: Default::default(),
    };
    assert!(matches!(
        f.gateway
            .routine_command(&owner, C::ImportanceSupport { bot: bot.id }),
        Ok(R::ImportanceSupport { supported: true })
    ));
    let R::Created { item, .. } = f.gateway.routine_command(&owner, command.clone()).unwrap()
    else {
        panic!()
    };
    assert_eq!(item.importance, Level::High);
    let set = C::SetImportance {
        id: Uuid::new_v4(),
        bot: bot.id,
        routine: item.schedule_id.as_uuid(),
        level: Level::Low,
    };
    for expected in [false, true] {
        let R::ImportanceSet { item, replayed, .. } =
            f.gateway.routine_command(&owner, set.clone()).unwrap()
        else {
            panic!()
        };
        assert_eq!(item.importance, Level::Low);
        assert_eq!(replayed, expected);
    }
    let workspace = f.store.home;
    let handled = C::Handled(Handled {
        include_global: false,
        workspace,
        start_ms: 0,
        end_ms: 1,
        section: HistorySection::Handled,
        cursor: None,
    });
    let days = C::HistoryDays(HistoryDays {
        include_global: false,
        workspace,
        boundaries_ms: vec![0, 1],
    });
    assert!(
        matches!(f.gateway.routine_command(&owner,handled.clone()),Ok(R::Handled{page}) if page.rows.is_empty())
    );
    assert!(
        matches!(f.gateway.routine_command(&owner,days.clone()),Ok(R::HistoryDays{month}) if !month.any)
    );
    f.store.moved.store(true, Ordering::Relaxed);
    for command in [
        command,
        set,
        handled,
        days,
        C::ImportanceSupport { bot: bot.id },
    ] {
        assert!(matches!(
            f.gateway.routine_command(&owner, command),
            Err(Error::NotAllowed)
        ));
    }
}

#[test]
fn modal_creation_is_owner_scoped_narrow_and_retries_one_enabled_routine() {
    use koru_ai_wire::bot_routines::{Command as C, Response as R};
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let principal = crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![koru_ai_api::AiScope::ManageBots.as_str().into()],
    };
    let command = C::Create {
        importance: Default::default(),
        id: Uuid::new_v4(),
        bot: bot.id,
        expected_bot_revision: bot.revision,
        name: "Watch changes".into(),
        objective: "Report meaningful changes".into(),
        recurrence: RoutineRecurrenceRule::zoned("0 9 * * *".parse().unwrap(), "UTC").unwrap(),
        run: Default::default(),
    };
    let encoded = serde_json::to_value(&command).unwrap();
    assert!(encoded.get("importance").is_none());
    let command = serde_json::from_value::<C>(encoded).unwrap();
    let denied = crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![],
    };
    assert!(matches!(
        f.gateway.routine_command(&denied, command.clone()),
        Err(Error::NotAllowed)
    ));
    let mut stale = command.clone();
    if let C::Create {
        expected_bot_revision,
        ..
    } = &mut stale
    {
        *expected_bot_revision += 1;
    }
    assert!(f.gateway.routine_command(&principal, stale).is_err());
    let R::Created { item, replayed, .. } = f
        .gateway
        .routine_command(&principal, command.clone())
        .unwrap()
    else {
        panic!()
    };
    assert!(!replayed);
    assert_eq!(item.grant.access, BotAccess::Default);
    assert_eq!(item.grant.selected_page_count, 0);
    assert!(matches!(
        item.live,
        BotRoutineLiveObservation::Current {
            state: RoutineScheduleState::Active { .. },
            ..
        }
    ));
    let R::Created {
        item: again,
        replayed,
        ..
    } = f.gateway.routine_command(&principal, command).unwrap()
    else {
        panic!()
    };
    assert!(replayed);
    assert_eq!(item.schedule_id, again.schedule_id);
    let R::Startup { first_enabled, .. } = f
        .gateway
        .routine_command(
            &principal,
            C::ClaimStartup {
                id: Uuid::new_v4(),
                bot: bot.id,
            },
        )
        .unwrap()
    else {
        panic!()
    };
    assert!(first_enabled);
    let R::Started { occurrence, .. } = f
        .gateway
        .routine_command(
            &principal,
            C::RunNow {
                id: Uuid::new_v4(),
                bot: bot.id,
                routine: item.schedule_id.as_uuid(),
                revision: 1,
            },
        )
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(occurrence.state, "queued");
    let R::History { snapshot } = f
        .gateway
        .routine_command(
            &principal,
            C::History {
                bot: bot.id,
                routine: item.schedule_id.as_uuid(),
                before: None,
            },
        )
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(snapshot.occurrences.len(), 1);
    assert_eq!(snapshot.occurrences[0].id, occurrence.id);
}

#[test]
fn native_carrier_preserves_enable_marker_and_manual_occurrence_identity() {
    use koru_ai_wire::bot_routines::{Command as C, Response as R};
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let BotResponse::RoutineCreated { receipt } = f.gateway.window_command(create(&bot)).unwrap()
    else {
        panic!()
    };
    let principal = crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![koru_ai_api::AiScope::ManageBots.as_str().into()],
    };
    let enable = C::Enable {
        id: Uuid::new_v4(),
        bot: bot.id,
        routine: receipt.schedule_id.as_uuid(),
        revision: 1,
        enabled: true,
    };
    let R::Enabled {
        first_enabled,
        control,
        ..
    } = f
        .gateway
        .routine_command(&principal, enable.clone())
        .unwrap()
    else {
        panic!()
    };
    assert!(!first_enabled);
    assert_eq!(control.definition_revision, 1);
    let R::Enabled {
        first_enabled,
        replayed,
        ..
    } = f.gateway.routine_command(&principal, enable).unwrap()
    else {
        panic!()
    };
    assert!(!first_enabled && replayed);
    let claim = C::ClaimStartup {
        id: Uuid::new_v4(),
        bot: bot.id,
    };
    assert!(matches!(
        f.gateway
            .routine_command(&principal, claim.clone())
            .unwrap(),
        R::Startup {
            first_enabled: true,
            replayed: false,
            ..
        }
    ));
    assert!(matches!(
        f.gateway.routine_command(&principal, claim).unwrap(),
        R::Startup {
            first_enabled: true,
            replayed: true,
            ..
        }
    ));
    assert!(matches!(
        f.gateway
            .routine_command(
                &principal,
                C::ClaimStartup {
                    id: Uuid::new_v4(),
                    bot: bot.id
                }
            )
            .unwrap(),
        R::Startup {
            first_enabled: false,
            ..
        }
    ));
    let run = C::RunNow {
        id: Uuid::new_v4(),
        bot: bot.id,
        routine: receipt.schedule_id.as_uuid(),
        revision: 1,
    };
    let R::Started { occurrence, .. } = f.gateway.routine_command(&principal, run.clone()).unwrap()
    else {
        panic!()
    };
    let R::Started {
        occurrence: again,
        replayed,
        ..
    } = f.gateway.routine_command(&principal, run).unwrap()
    else {
        panic!()
    };
    assert_eq!(occurrence.id, again.id);
    assert!(replayed);
    let R::History { snapshot } = f
        .gateway
        .routine_command(
            &principal,
            C::History {
                bot: bot.id,
                routine: receipt.schedule_id.as_uuid(),
                before: None,
            },
        )
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(snapshot.occurrences[0].id, occurrence.id);
    assert!(snapshot.occurrences[0].manual);
    assert!(!snapshot.thread.as_uuid().is_nil());
    let denied = crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![],
    };
    assert!(matches!(
        f.gateway.routine_command(
            &denied,
            C::History {
                bot: bot.id,
                routine: receipt.schedule_id.as_uuid(),
                before: None
            }
        ),
        Err(Error::NotAllowed)
    ));
}

fn create(bot: &Bot) -> BotCommand {
    BotCommand::CreateRoutine {
        request_id: BotRequestId::from_uuid(Uuid::new_v4()),
        bot_id: bot.id,
        expected_bot_revision: bot.revision,
        name: RoutineScheduleName::new("Daily briefing").unwrap(),
        objective: koru_delegate_core::Objective::new("Summarize this page").unwrap(),
        documents: vec![bot.config.role.document],
        recurrence: RoutineRecurrenceRule::zoned("0 9 * * *".parse().unwrap(), "America/New_York")
            .unwrap(),
    }
}
#[test]
fn existing_routine_screens_read_the_engine_and_retry_creation_exactly() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let command = create(&bot);
    let BotResponse::RoutineCreated { receipt } =
        f.gateway.window_command(command.clone()).unwrap()
    else {
        panic!("routine receipt")
    };
    f.store.deleted.store(true, Ordering::Relaxed);
    let BotResponse::RoutineCreated { receipt: again } = f.gateway.window_command(command).unwrap()
    else {
        panic!("routine retry")
    };
    assert_eq!(receipt, again);
    let BotResponse::Routines { page } = f
        .gateway
        .window_command(BotCommand::ReadRoutines {
            bot_id: bot.id,
            after_schedule: None,
            limit: 16,
        })
        .unwrap()
    else {
        panic!("list")
    };
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].schedule_id, receipt.schedule_id);
    assert_eq!(page.items[0].grant.access, BotAccess::Default);
    let BotResponse::RoutineDetail { reply } = f
        .gateway
        .window_command(BotCommand::ReadRoutineDetail {
            bot_id: bot.id,
            schedule_id: receipt.schedule_id,
            before_occurrence_ms: None,
            history_limit: 16,
        })
        .unwrap()
    else {
        panic!("detail")
    };
    assert!(matches!(
        reply.detail.live,
        RoutineDetailLive::Current {
            state: RoutineScheduleState::Active { .. },
            ..
        }
    ));
    assert_eq!(
        f.store.writes.load(Ordering::Relaxed),
        1,
        "only the original Bot role was written, never a Schedule or Run page"
    );
}
#[test]
fn native_run_now_has_a_stable_request_and_real_thread_history() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let BotResponse::RoutineCreated { receipt } = f.gateway.window_command(create(&bot)).unwrap()
    else {
        panic!()
    };
    let command = Command::Routine {
        id: Uuid::new_v4(),
        action: native::Change::RunNow {
            bot: bot.id.as_uuid(),
            routine: receipt.schedule_id.as_uuid(),
            revision: 1,
        },
    };
    let first = f
        .gateway
        .execute_owner(f.store.owner, command.clone())
        .unwrap();
    let again = f.gateway.execute_owner(f.store.owner, command).unwrap();
    assert_eq!(first["answer"], again["answer"]);
    assert_eq!(again["replayed"], true);
    let detail = f
        .gateway
        .execute_owner(
            f.store.owner,
            Command::Read {
                query: Query::Routine {
                    bot: bot.id.as_uuid(),
                    routine: receipt.schedule_id.as_uuid(),
                    before: None,
                    limit: 16,
                },
            },
        )
        .unwrap();
    assert_eq!(detail["routine"]["enabled"], true);
    assert_eq!(detail["occurrences"].as_array().unwrap().len(), 1);
    assert_eq!(detail["occurrences"][0]["state"], "queued");
    assert!(
        detail["routine"]["thread"]
            .as_str()
            .unwrap()
            .parse::<Uuid>()
            .is_ok()
    );
    let json = detail.to_string();
    assert!(!json.contains("run_id"));
    assert!(!json.contains("attempt_id"));
}
#[test]
fn routine_creation_checks_selected_pages_before_mutation() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    f.store.deleted.store(true, Ordering::Relaxed);
    assert!(f.gateway.window_command(create(&bot)).is_err());
    let BotResponse::Routines { page } = f
        .gateway
        .window_command(BotCommand::ReadRoutines {
            bot_id: bot.id,
            after_schedule: None,
            limit: 16,
        })
        .unwrap()
    else {
        panic!()
    };
    assert!(page.items.is_empty());
}
#[test]
fn enable_retries_use_one_definition_revision() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let BotResponse::RoutineCreated { receipt } = f.gateway.window_command(create(&bot)).unwrap()
    else {
        panic!()
    };
    let BotResponse::RoutineControl { control: paused } = f
        .gateway
        .window_command(BotCommand::SetRoutineLifecycle {
            bot_id: bot.id,
            schedule_id: receipt.schedule_id,
            expected_definition_revision: 1,
            action: BotRoutineLifecycleAction::Pause,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(paused.definition_revision, 2);
    let command = BotCommand::SetRoutineLifecycle {
        bot_id: bot.id,
        schedule_id: receipt.schedule_id,
        expected_definition_revision: paused.definition_revision,
        action: BotRoutineLifecycleAction::Enable,
    };
    let BotResponse::RoutineControl { control } =
        f.gateway.window_command(command.clone()).unwrap()
    else {
        panic!()
    };
    let BotResponse::RoutineControl { control: again } = f.gateway.window_command(command).unwrap()
    else {
        panic!()
    };
    assert_eq!(control.definition_revision, 3);
    assert_eq!(again.definition_revision, 3);
    assert_eq!(
        again.outcome,
        koru_delegate_core::RoutineControlOutcome::AlreadyApplied
    );
}

#[test]
fn timing_retry_uses_original_intent_after_another_edit_changes_objective() {
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let BotResponse::RoutineCreated { receipt } = f.gateway.window_command(create(&bot)).unwrap()
    else {
        panic!()
    };
    let rule = RoutineRecurrenceRule::zoned("0 18 * * *".parse().unwrap(), "UTC").unwrap();
    let command = BotCommand::EditRoutine {
        run: None,
        objective: None,
        bot_id: bot.id,
        schedule_id: receipt.schedule_id,
        expected_definition_revision: 1,
        expected_name: RoutineScheduleName::new("Daily briefing").unwrap(),
        name: RoutineScheduleName::new("Evening briefing").unwrap(),
        recurrence: rule.clone(),
    };
    let first = f.gateway.window_command(command.clone()).unwrap();
    f.gateway
        .execute_owner(
            f.store.owner,
            Command::Routine {
                id: Uuid::new_v4(),
                action: native::Change::Edit {
                    bot: bot.id.as_uuid(),
                    routine: receipt.schedule_id.as_uuid(),
                    revision: 2,
                    name: "Evening briefing".into(),
                    objective: "New task requested later".into(),
                    recurrence: rule,
                    selection: None,
                },
            },
        )
        .unwrap();
    let again = f.gateway.window_command(command).unwrap();
    let (
        BotResponse::RoutineControl { control: first },
        BotResponse::RoutineControl { control: again },
    ) = (first, again)
    else {
        panic!()
    };
    assert_eq!(first.definition_revision, again.definition_revision);
    assert_eq!(
        again.outcome,
        koru_delegate_core::RoutineControlOutcome::AlreadyApplied
    );
    let detail = f
        .gateway
        .execute_owner(
            f.store.owner,
            Command::Read {
                query: Query::Routine {
                    bot: bot.id.as_uuid(),
                    routine: receipt.schedule_id.as_uuid(),
                    before: None,
                    limit: 1,
                },
            },
        )
        .unwrap();
    assert_eq!(detail["routine"]["objective"], "New task requested later");
    assert_eq!(detail["routine"]["revision"], 3);
}

#[test]
fn a_routine_result_saves_whole_once_per_request_into_the_bots_workspace() {
    use koru_ai_wire::bot_routines::{Command as C, Response as R};
    let mut f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let occurrence = Uuid::new_v4();
    // The engine's retained result, in two parts.
    let cleared = Arc::new(AtomicBool::new(false));
    let during_read = cleared.clone();
    let inner = f.gateway.call.clone();
    f.gateway.call = Arc::new(move |request: person::Request| {
        if let Command::Read {
            query:
                Query::RoutineReview {
                    bot,
                    occurrence: asked,
                    offset,
                    ..
                },
        } = &request.command
            && *asked == occurrence
        {
            let (text, next) = if *offset == 0 {
                ("Rates held. ", Some(12))
            } else {
                ("Markets rose.", None)
            };
            return Ok(person::Reply(serde_json::json!({
                "bot": bot,
                "item": {
                    "occurrence": occurrence,
                    "routine": Uuid::nil(),
                    "name": "Morning news",
                    "card": Uuid::nil(),
                    "reply": Uuid::nil(),
                    "published_at_ms": 1,
                    "review": if *offset!=0 && during_read.load(Ordering::Relaxed) {"skipped"} else {"pending"},
                    "preview": "Rates held.",
                    "truncated": true,
                },
                "text": text,
                "offset": offset,
                "next": next,
            })));
        }
        inner(request)
    });
    let principal = crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![koru_ai_api::AiScope::ManageBots.as_str().into()],
    };
    let writes = f.store.writes.load(Ordering::Relaxed);
    let save = C::SaveReview {
        id: Uuid::new_v4(),
        bot: bot.id,
        occurrence,
        from_card: true,
        title: "Morning news".into(),
        document: Uuid::new_v4(),
    };
    cleared.store(true, Ordering::Relaxed);
    assert!(matches!(
        f.gateway.routine_command(&principal, save.clone()),
        Err(Error::AlreadySettled)
    ));
    assert_eq!(f.store.writes.load(Ordering::Relaxed), writes);
    cleared.store(false, Ordering::Relaxed);
    let Ok(R::SavedReview {
        workspace, title, ..
    }) = f.gateway.routine_command(&principal, save.clone())
    else {
        panic!("saved")
    };
    assert_eq!(workspace, f.store.home.as_uuid());
    assert_eq!(title, "Morning news");
    assert_eq!(f.store.writes.load(Ordering::Relaxed), writes + 1);
    assert!(matches!(
        f.gateway.routine_command(&principal, save.clone()),
        Ok(R::SavedReview { .. })
    ));
    assert_eq!(
        f.store.writes.load(Ordering::Relaxed),
        writes + 1,
        "a retry finds its page"
    );
    // A later clearance cannot undo a write already admitted by the last
    // read. A fresh save from history retains its legacy semantics.
    cleared.store(true, Ordering::Relaxed);
    assert!(matches!(
        f.gateway.routine_command(&principal, save.clone()),
        Err(Error::AlreadySettled)
    ));
    assert_eq!(f.store.writes.load(Ordering::Relaxed), writes + 1);
    let mut legacy = save;
    if let C::SaveReview {
        from_card,
        id,
        document,
        ..
    } = &mut legacy
    {
        *from_card = false;
        *id = Uuid::new_v4();
        *document = Uuid::new_v4();
    }
    assert!(matches!(
        f.gateway.routine_command(&principal, legacy),
        Ok(R::SavedReview { .. })
    ));
    assert_eq!(f.store.writes.load(Ordering::Relaxed), writes + 2);
}

/// **The person chooses what a Routine runs as** (Steven, 2026-11-26): at
/// creation and later on its own, and the list and the page say it. A
/// model name Koru cannot hold, or an effort it does not know, is refused.
#[test]
fn a_routine_runs_as_the_model_and_effort_the_person_chose() {
    use koru_ai_core::bots::routines::RoutineRun;
    use koru_ai_wire::bot_routines::{Command as C, Response as R};
    let f = Fixture::new();
    let bot = creation(f.gateway.window_command(form(&f)).unwrap())
        .bot
        .unwrap();
    let principal = crate::GatewayPrincipal {
        label: "synthetic".into(),
        scopes: vec![koru_ai_api::AiScope::ManageBots.as_str().into()],
    };
    let chosen = RoutineRun {
        model: Some("claude-opus-4-5".into()),
        effort: Some("max".into()),
    };
    let R::Created { item, .. } = f
        .gateway
        .routine_command(
            &principal,
            C::Create {
                importance: Default::default(),
                id: Uuid::new_v4(),
                bot: bot.id,
                expected_bot_revision: bot.revision,
                name: "Careful review".into(),
                objective: "Review the week".into(),
                recurrence: RoutineRecurrenceRule::zoned("0 9 * * *".parse().unwrap(), "UTC")
                    .unwrap(),
                run: chosen.clone(),
            },
        )
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(item.run, chosen);
    let BotResponse::Routines { page } = f
        .gateway
        .window_command(BotCommand::ReadRoutines {
            bot_id: bot.id,
            after_schedule: None,
            limit: 16,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(page.items[0].run, chosen, "the list says it");

    let lighter = RoutineRun {
        model: Some("claude-haiku-4-5".into()),
        effort: None,
    };
    let R::RunSet { item: set, .. } = f
        .gateway
        .routine_command(
            &principal,
            C::SetRun {
                id: Uuid::new_v4(),
                bot: bot.id,
                routine: item.schedule_id.as_uuid(),
                revision: 1,
                run: lighter.clone(),
            },
        )
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(set.run, lighter);
    // The Edit dialog's Save: its model and effort with the name and time,
    // the task as it was.
    let back = RoutineRun::default();
    f.gateway
        .window_command(BotCommand::EditRoutine {
            run: Some(back.clone()),
            objective: None,
            bot_id: bot.id,
            schedule_id: item.schedule_id,
            expected_definition_revision: 2,
            expected_name: RoutineScheduleName::new("Careful review").unwrap(),
            name: RoutineScheduleName::new("Careful review").unwrap(),
            recurrence: RoutineRecurrenceRule::zoned("0 10 * * *".parse().unwrap(), "UTC").unwrap(),
        })
        .unwrap();
    let BotResponse::RoutineDetail { reply } = f
        .gateway
        .window_command(BotCommand::ReadRoutineDetail {
            bot_id: bot.id,
            schedule_id: item.schedule_id,
            before_occurrence_ms: None,
            history_limit: 1,
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(reply.detail.run, back, "the page says the edit's");
    assert_eq!(
        reply.detail.objective.as_deref(),
        Some("Review the week"),
        "the task stays"
    );
    assert!(
        f.gateway
            .routine_command(
                &principal,
                C::SetRun {
                    id: Uuid::new_v4(),
                    bot: bot.id,
                    routine: item.schedule_id.as_uuid(),
                    revision: 2,
                    run: RoutineRun {
                        model: None,
                        effort: Some("enormous".into()),
                    },
                },
            )
            .is_err()
    );
}
