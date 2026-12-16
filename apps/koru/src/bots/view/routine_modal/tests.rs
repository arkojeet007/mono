// SPDX-License-Identifier: MPL-2.0
use super::*;

fn command(id: Uuid, name: &str) -> wire::Command {
    wire::Command::Create {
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
