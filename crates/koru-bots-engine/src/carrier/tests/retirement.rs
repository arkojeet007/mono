// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::configuration::SetupFailure;

fn launch() -> LaunchProvenance {
    LaunchProvenance {
        provider: "codex".into(),
        account: LaunchAccount::Managed {
            id: "initial".into(),
        },
    }
}

fn spent(input: u64) -> RunStats {
    RunStats {
        active_ms: 200,
        usage: Some(koru_session_protocol::AgentUsage {
            input_tokens: Some(input),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn claim(f: &mut Fixture) -> Delivery {
    let issued = f.mint(None);
    let Reply::Delivery(Some(delivery)) = f.request(Command::Claim {
        task: None,
        reservation: f.reservation,
        session: issued.session,
        resume: Resume::Rebuilt,
        budget: 65_536,
        provenance: Some(launch()),
    }) else {
        panic!("expected claimed work")
    };
    f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    delivery
}

fn details(f: &Fixture) -> serde_json::Value {
    let bytes: Vec<u8> =
        f.db.connection
            .query_row("SELECT details FROM turns", [], |r| r.get(0))
            .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn retire(f: &mut Fixture, turn: Option<Turn>) {
    assert!(matches!(
        f.request(Command::Retired {
            reservation: f.reservation,
            turn,
            stats: Some(spent(25_000)),
        }),
        Reply::Done
    ));
    assert_eq!(f.admission.occupied(), 0);
    let remaining: usize =
        f.db.connection
            .query_row(
                "SELECT COUNT(*) FROM credentials WHERE revoked=0",
                [],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn a_failed_start_records_the_selected_account_even_without_a_claim() {
    for account in [
        LaunchAccount::Managed { id: "held".into() },
        LaunchAccount::SystemDefault,
        LaunchAccount::Unknown,
    ] {
        let mut f = Fixture::new();
        let provenance = LaunchProvenance {
            provider: "claude".into(),
            account,
        };
        assert!(matches!(
            f.request(Command::SetupFailed {
                reservation: f.reservation,
                code: SetupFailure::Provider,
                provenance: Some(provenance.clone()),
            }),
            Reply::Done
        ));
        retire(&mut f, None);
        let saved = details(&f);
        assert_eq!(saved["provider"], "claude");
        assert_eq!(saved["account"], serde_json::json!(provenance.account));
        assert!(saved["run_stats"].is_null());
    }
}

#[test]
fn failed_turn_keeps_the_launch_account_and_records_usage_while_retry_is_pending() {
    let mut f = Fixture::new();
    let delivery = claim(&mut f);
    assert_eq!(details(&f), serde_json::json!(launch()));
    assert!(matches!(
        f.request(Command::SetupFailed {
            reservation: f.reservation,
            code: SetupFailure::RunEnded,
            provenance: Some(LaunchProvenance {
                provider: "codex".into(),
                account: LaunchAccount::Managed {
                    id: "changed".into()
                },
            }),
        }),
        Reply::Done
    ));
    f.admission.refresh_stops(&f.db).unwrap();
    retire(&mut f, Some(delivery.turn));
    let saved = details(&f);
    assert_eq!(saved["account"]["id"], "initial");
    assert_eq!(saved["run_stats"], serde_json::json!(spent(25_000)));
    assert!(!saved["setup_failure"].is_null());
    let state: String =
        f.db.connection
            .query_row("SELECT state FROM turns", [], |r| r.get(0))
            .unwrap();
    assert_eq!(state, "needs_you");
    crate::person::handle(
        &mut f.db,
        &Default::default(),
        &mut Default::default(),
        crate::person::Request {
            profile: None,
            owner: "owner".into(),
            sender: "person".into(),
            command: crate::person::Command::Change {
                id: Uuid::new_v4(),
                action: crate::person::Change::RetrySetup {
                    expected_generation: None,
                    thread: f.reservation.key.thread,
                    turn: delivery.turn.id,
                    fresh: false,
                },
            },
        },
        4,
    )
    .unwrap();
    assert_eq!(details(&f), saved);
    let rows: usize =
        f.db.connection
            .query_row(
                "SELECT count(*) FROM turns WHERE state='interrupted' AND
         json_extract(CAST(details AS TEXT),'$.run_stats.usage.input_tokens')=25000",
                [],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(rows, 1);
}

#[test]
fn stale_or_missing_turn_drops_usage_without_stranding_the_current_reservation() {
    for change in 0..5 {
        let mut f = Fixture::new();
        let mut turn = claim(&mut f).turn;
        match change {
            0 => turn.id = Uuid::new_v4(),
            1 => turn.session = Uuid::new_v4(),
            2 => turn.worker = Uuid::new_v4(),
            3 => turn.generation += 1,
            _ => {}
        }
        retire(&mut f, (change != 4).then_some(turn));
        assert!(details(&f)["run_stats"].is_null());
        assert_eq!(f.db.status().unwrap().running_turns, 0);
    }
    let mut f = Fixture::new();
    let issued = f.mint(None);
    let missing = Turn {
        id: Uuid::new_v4(),
        session: issued.session,
        worker: f.who.incarnation,
        generation: 1,
    };
    retire(&mut f, Some(missing));
}

#[test]
fn retirement_fills_stopped_turns_and_preserves_the_published_report() {
    for stop in [true, false] {
        let mut f = Fixture::new();
        let turn = claim(&mut f).turn;
        if stop {
            f.db.stop_turn(
                &Person {
                    owner: "owner".into(),
                    sender: "person".into(),
                },
                Uuid::new_v4(),
                turn,
                4,
            )
            .unwrap();
            f.admission.refresh_stops(&f.db).unwrap();
        }
        let result = f.request(Command::Publish {
            reservation: f.reservation,
            request: crate::messages::Publish {
                command: Uuid::new_v4(),
                turn,
                body: "completed".into(),
                outputs: vec![],
                stats: Some(spent(19_000)),
            },
        });
        if stop {
            assert!(matches!(result, Reply::Refused(Error::StaleTurn)));
        } else {
            assert!(matches!(result, Reply::Published(_)));
        }
        retire(&mut f, Some(turn));
        let expected = if stop { 25_000 } else { 19_000 };
        assert_eq!(details(&f)["run_stats"], serde_json::json!(spent(expected)));
    }
}

#[test]
fn failed_stats_write_keeps_the_slot_and_rolls_back_interruption_for_retry() {
    let mut f = Fixture::new();
    let turn = claim(&mut f).turn;
    f.db.connection
        .execute_batch(
            "CREATE TEMP TRIGGER fail_report BEFORE UPDATE OF details ON turns
         BEGIN SELECT RAISE(ABORT,'fixture'); END;",
        )
        .unwrap();
    assert!(matches!(
        f.request(Command::Retired {
            reservation: f.reservation,
            turn: Some(turn),
            stats: Some(spent(25_000)),
        }),
        Reply::Refused(_)
    ));
    assert_eq!(f.admission.occupied(), 1);
    assert_eq!(f.db.status().unwrap().running_turns, 1);
    let live: usize =
        f.db.connection
            .query_row(
                "SELECT count(*) FROM credentials WHERE revoked=0",
                [],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(live, 1);
    f.db.connection
        .execute_batch("DROP TRIGGER fail_report")
        .unwrap();
    retire(&mut f, Some(turn));
    assert_eq!(details(&f)["run_stats"], serde_json::json!(spent(25_000)));
}

#[test]
fn old_worker_payloads_keep_unknown_provenance_and_usage() {
    let f = Fixture::new();
    let reservation = f.reservation;
    let claim: Command = serde_json::from_value(serde_json::json!({
        "Claim":{"reservation":reservation,"session":Uuid::new_v4(),"resume":Resume::Rebuilt,"budget":65536}
    })).unwrap();
    assert!(matches!(
        claim,
        Command::Claim {
            task: None,
            provenance: None,
            ..
        }
    ));
    let fail: Command = serde_json::from_value(serde_json::json!({
        "SetupFailed":{"reservation":reservation,"code":SetupFailure::Provider}
    }))
    .unwrap();
    assert!(matches!(
        fail,
        Command::SetupFailed {
            provenance: None,
            ..
        }
    ));
    let end: Command = serde_json::from_value(serde_json::json!({
        "Retired":{"reservation":reservation,"turn":null}
    }))
    .unwrap();
    assert!(matches!(end, Command::Retired { stats: None, .. }));
    assert_eq!(turn_details(None, None).unwrap(), b"{}");
}
