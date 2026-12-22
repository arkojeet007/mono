// SPDX-License-Identifier: MPL-2.0
use super::*;

fn fields(name: &str) -> Fields {
    let wire::Command::Create {
        recurrence,
        objective,
        run,
        ..
    } = command(Uuid::new_v4(), name)
    else {
        unreachable!()
    };
    Fields {
        name: koru_delegate_schedule::ScheduleName::new(name.to_string()).unwrap(),
        recurrence,
        objective: Some(objective),
        run: Some(run),
    }
}

#[test]
fn title_only_edit_does_not_echo_an_old_level_or_repeat_a_confirmed_half() {
    let mut save = Edit {
        saved: Some(fields("Old")),
        ..Default::default()
    };
    // Another window set High after the form opened at Normal.
    let (definition, choice) = save.begin(fields("New"), Importance::Normal, true);
    assert!(definition && choice.is_none());
    assert_eq!(
        save.finish(Some(TimingAnswer::Applied), false, None),
        Some(Ok(()))
    );

    let (definition, choice) = save.begin(fields("Third"), Importance::Low, true);
    let id = choice.unwrap().id;
    assert!(!definition);
    assert_eq!(save.finish(None, false, Some((id, Ok(())))), Some(Ok(())));
    assert!(save.next_fields().is_some());
    assert_eq!(
        save.finish(
            Some(TimingAnswer::Problem(Words::BotsRoutineErrPending)),
            false,
            None
        ),
        Some(Err(Words::RoutineFieldsFailed))
    );
    let (definition, choice) = save.begin(fields("Third"), Importance::Low, true);
    assert!(definition && choice.is_none());
    assert_eq!(
        save.finish(Some(TimingAnswer::Applied), false, None),
        Some(Ok(()))
    );
}

#[test]
fn failed_level_holds_definition_until_its_original_receipt_is_confirmed() {
    let mut save = Edit::default();
    let (definition, choice) = save.begin(fields("New"), Importance::High, true);
    assert!(!definition);
    let id = choice.unwrap().id;
    assert_eq!(
        save.finish(
            Some(TimingAnswer::Applied),
            false,
            Some((Uuid::new_v4(), Ok(())))
        ),
        None
    );
    assert_eq!(
        save.finish(None, false, Some((id, Err(Words::ImportanceFailed)))),
        Some(Err(Words::ImportanceFailed))
    );
    let (definition, retry) = save.begin(fields("New"), Importance::High, true);
    assert!(!definition);
    assert_eq!(retry.unwrap().id, id);
    assert_eq!(save.finish(None, false, Some((id, Ok(())))), Some(Ok(())));
    assert!(save.next_fields().is_some());
    assert_eq!(
        save.finish(Some(TimingAnswer::Applied), false, None),
        Some(Ok(()))
    );
    assert_eq!(save.baseline, Importance::High);
    let (definition, choice) = save.begin(fields("Changed timing"), Importance::Low, false);
    assert!(!definition && choice.is_none());
    assert_eq!(
        save.finish(None, false, None),
        Some(Err(Words::ImportanceRejected))
    );
}

#[test]
fn priority_picker_waits_for_the_runtime_that_owns_the_routine() {
    let mut host = form::Host::new(BotId::from_uuid(Uuid::new_v4()), 1, "Scout".into(), false);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    host.importance_check = Some(rx);
    assert!(!host.poll_importance_support());
    assert!(!host.supported);
    tx.send(false).unwrap();
    assert!(!host.poll_importance_support());
    assert!(!host.supported);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    host.importance_check = Some(rx);
    tx.send(true).unwrap();
    assert!(host.poll_importance_support());
    assert!(host.supported);
}

#[test]
fn older_gateway_hides_choices_and_a_refusal_never_drops_the_selected_level() {
    use crate::mainview::delegate::modal::Hit;
    let mut host = form::Host::new(BotId::from_uuid(Uuid::new_v4()), 1, "Scout".into(), false);
    assert!(host.run_controls().is_empty());
    assert!(host.set_support(true));
    assert_eq!(
        host.run_controls(),
        koru_ai_ui::importance::LEVELS.map(Hit::Importance)
    );
    let id = Uuid::new_v4();
    let mut request = command(id, "Report");
    host.importance = Importance::High;
    if let wire::Command::Create { importance, .. } = &mut request {
        *importance = host.importance;
    }
    let mut create = Creation::default();
    create.begin(request).unwrap();
    assert!(create.received(id, Err(Refusal::code("invalid_request"))));
    assert_eq!(create.answer, Some(Err(Words::ImportanceRejected)));
    assert!(create.pending.is_none());
    let previous = host.instance;
    assert!(host.set_support(false));
    assert_ne!(previous, host.instance);
    assert!(host.run_controls().is_empty());
    assert_eq!(host.importance, Importance::High);
}

fn command(id: Uuid, name: &str) -> wire::Command {
    wire::Command::Create {
        importance: Default::default(),
        id,
        bot: BotId::from_uuid(Uuid::new_v4()),
        expected_bot_revision: 1,
        name: name.into(),
        objective: "Summarize changes".into(),
        recurrence: koru_recurrence::RecurrenceRule::floating(
            koru_recurrence::CronExpression::parse("0 9 * * *").unwrap(),
        ),
        run: Default::default(),
    }
}
#[test]
fn uncertainty_retries_the_exact_body_and_rejects_late_answers() {
    let mut creation = Creation::default();
    let id = Uuid::new_v4();
    let first = creation.begin(command(id, "Original")).unwrap();
    assert!(creation.begin(command(Uuid::new_v4(), "Other")).is_none());
    assert!(!creation.received(Uuid::new_v4(), Err(Refusal::unanswered())));
    assert!(creation.busy);
    assert!(creation.received(id, Err(Refusal::unanswered())));
    let retry = creation
        .begin(command(Uuid::new_v4(), "Changed draft"))
        .unwrap();
    assert_eq!(retry.0, id);
    assert_eq!(
        serde_json::to_value(first.1).unwrap(),
        serde_json::to_value(retry.1).unwrap()
    );
}
#[test]
fn definite_refusal_allows_a_corrected_new_request() {
    let mut creation = Creation::default();
    let id = Uuid::new_v4();
    creation.begin(command(id, "Original")).unwrap();
    creation.received(id, Err(Refusal::code("revision_conflict")));
    assert!(creation.draft().is_none());
    assert!(matches!(creation.answer, Some(Err(_))));
    let next = Uuid::new_v4();
    assert_eq!(creation.begin(command(next, "Corrected")).unwrap().0, next);
}

#[test]
fn expired_receipt_cannot_silently_mint_a_duplicate_creation() {
    let mut creation = Creation::default();
    let id = Uuid::new_v4();
    creation.begin(command(id, "Original")).unwrap();
    creation.received(id, Err(Refusal::code("expired")));
    assert_eq!(
        creation.begin(command(Uuid::new_v4(), "Other")).unwrap().0,
        id
    );
}

/// **The form's model and effort** (2026-11-26): *Default* first; a model's
/// own efforts once it is chosen; an effort the next model does not take
/// goes back to *Default*; a Routine's model the agent no longer lists is
/// kept as it is.
#[test]
fn editing_before_the_catalog_arrives_keeps_the_saved_effort_until_validation() {
    use form::{Effort, Host, Level, RunModel};
    let mut host = Host::new(BotId::from_uuid(Uuid::new_v4()), 1, "Scout".into(), false);
    let saved = koru_ai_core::bots::routines::RoutineRun {
        model: Some("opus".into()),
        effort: Some("max".into()),
    };
    host.set_run(&saved);
    assert_eq!(host.run(), saved);
    host.models = vec![RunModel {
        id: "opus".into(),
        label: "Opus".into(),
        efforts: vec![Effort::Level(Level::Low)],
    }];
    host.set_run(&saved);
    assert_eq!(host.run().effort, None);
}

#[test]
fn the_form_chooses_a_model_then_one_of_its_efforts() {
    use form::{Effort, Host, Level, RunModel};
    let mut host = Host::new(BotId::from_uuid(Uuid::new_v4()), 1, "Scout".into(), false);
    host.models = vec![
        RunModel {
            id: "opus".into(),
            label: "Opus".into(),
            efforts: vec![Effort::Level(Level::Low), Effort::Level(Level::Max)],
        },
        RunModel {
            id: "haiku".into(),
            label: "Haiku".into(),
            efforts: vec![],
        },
    ];
    assert!(host.run().is_default());
    assert!(
        host.efforts().is_empty(),
        "the default model offers no level"
    );
    assert!(host.choose_model(1));
    assert!(host.choose_effort(2));
    let run = host.run();
    assert_eq!(run.model.as_deref(), Some("opus"));
    assert_eq!(run.effort.as_deref(), Some("max"));
    assert!(host.choose_model(2));
    assert_eq!(host.run().effort, None, "Haiku takes no level");
    assert!(!host.choose_effort(1));
    assert!(host.choose_model(0));
    assert!(host.run().is_default());

    host.set_run(&koru_ai_core::bots::routines::RoutineRun {
        model: Some("retired-model".into()),
        effort: Some("high".into()),
    });
    assert_eq!(host.run().model.as_deref(), Some("retired-model"));
    assert_eq!(
        host.run().effort,
        None,
        "a level it cannot be checked against"
    );
}
