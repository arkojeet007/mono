// SPDX-License-Identifier: MPL-2.0
use super::*;

fn fixture() -> (Database, Vec<(Uuid, Uuid)>) {
    let mut db = Database::in_memory().unwrap();
    let who = Person {
        owner: "fixture".into(),
        sender: "person:fixture".into(),
    };
    let computer = Uuid::from_u128(42);
    let rows = seed(&mut db, &who, computer, 100, |_| {});
    assert_eq!(seed(&mut db, &who, computer, 101, |_| {}), rows);
    (db, rows)
}

#[test]
fn every_routine_has_its_own_result_on_each_boundary() {
    let (mut db, rows) = fixture();
    let mut clock = Clock::new();
    let origin = Instant::now();
    tick(&mut db, &mut clock, &rows, 100, origin);
    for minute in 1..=2 {
        let at = minute * 60_000;
        let instant = origin + Duration::from_millis(at as u64);
        assert_eq!(evidence(&db, 100, at).incomplete, 1);
        assert!(tick(&mut db, &mut clock, &rows, at, instant));
        assert!(!tick(&mut db, &mut clock, &rows, at, instant));
        clock = Clock::new();
        tick(&mut db, &mut clock, &rows, at, instant);
        assert_eq!(
            evidence(&db, 100, at),
            Evidence {
                rounds: minute,
                answered: 6 * minute,
                latest: at,
                missed: 0,
                pending: 0,
                duplicates: 0,
                incomplete: 0,
            }
        );
    }
    db.connection
        .execute(
            "UPDATE routine_occurrences AS first SET reply=(
        SELECT later.reply FROM routine_occurrences later WHERE first.routine=later.routine
        AND later.occurrence_ms=120000) WHERE first.occurrence_ms=60000",
            [],
        )
        .unwrap();
    let crossed = evidence(&db, 100, 120_000);
    assert_eq!((crossed.rounds, crossed.pending), (1, 6));
    db.connection
        .execute(
            "UPDATE routine_occurrences SET card=NULL WHERE occurrence_ms=120000",
            [],
        )
        .unwrap();
    let result = evidence(&db, 100, 120_000);
    assert_eq!(
        (result.rounds, result.incomplete, result.pending),
        (0, 2, 12)
    );
}

#[test]
fn recovery_after_interrupted_claim_does_not_strand_the_next_deadline() {
    let (mut db, rows) = fixture();
    Clock::new().poll(&mut db, 60_000, Instant::now()).unwrap();
    let (bot, thread) = rows[0];
    let job = db
        .claim_messages(
            bot,
            thread,
            Uuid::new_v4(),
            Uuid::new_v4(),
            Resume::Rebuilt,
            64 * 1024,
            60_001,
        )
        .unwrap()
        .unwrap();
    db.delivery_accepted(job.turn, job.id).unwrap();
    assert_eq!(db.recover_interrupted_turns().unwrap(), 1);
    let mut clock = Clock::new();
    let t = Instant::now();
    tick(&mut db, &mut clock, &rows, 60_002, t);
    tick(
        &mut db,
        &mut clock,
        &rows,
        120_002,
        t + Duration::from_secs(60),
    );
    let result = evidence(&db, 100, 120_002);
    assert_eq!(
        (result.rounds, result.answered, result.duplicates),
        (2, 12, 0)
    );
}
