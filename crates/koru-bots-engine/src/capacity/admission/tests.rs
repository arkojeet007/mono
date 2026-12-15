// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::messages::{Delivery, Envelope, Person, Publish, ReplyTo, Resume};

#[test]
fn every_waiting_thread_gets_one_notice_per_wait_with_only_its_owners_names() {
    let mut f = Fixture::new(1);
    let active = f.key(1, 11);
    let first = f.key(2, 22);
    let second = f.key(3, 33);
    f.send(active, 1);
    let reservation = f.start(active, 2);
    f.db.connection
        .execute(
            "UPDATE bots SET name='Working bot' WHERE id=?1",
            [active.bot.to_string()],
        )
        .unwrap();
    f.send(first, 3);
    f.send(second, 4);
    assert!(f.next(5).is_none());
    let count = |db: &Database, thread: Uuid| {
        db.connection
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE thread=?1 AND kind='setup_note'",
                [thread.to_string()],
                |r| r.get::<_, u64>(0),
            )
            .unwrap()
    };
    assert_eq!(count(&f.db, first.thread), 1);
    assert_eq!(count(&f.db, second.thread), 1);
    f.send(first, 6);
    assert!(f.next(7).is_none());
    assert_eq!(
        count(&f.db, first.thread),
        1,
        "additional input is still the same wait"
    );
    let note: Vec<u8> =
        f.db.connection
            .query_row(
                "SELECT payload FROM messages WHERE thread=?1 AND kind='setup_note'",
                [first.thread.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    let note: crate::messages::Content = serde_json::from_slice(&note).unwrap();
    assert_eq!(note.references[0]["running_bots"][0]["name"], "Working bot");
    assert_eq!(note.references[0]["limit"], 1);
    // Reconstruct admission while retaining the registered live session. The
    // once flag lives in the database, not this in-memory owner.
    let sessions = std::mem::take(&mut f.admission.sessions);
    f.admission = Admission::new(1);
    f.admission.sessions = sessions;
    assert!(f.next(7).is_none());
    assert_eq!(count(&f.db, first.thread), 1);
    f.finish(reservation, 7);
    f.admission.sessions.remove(&active);
    let start = f.start(first, 8);
    f.finish(start, 9);
    f.admission.retired(start, f.worker).unwrap();
    f.send(first, 10);
    f.admission.sessions.insert(
        active,
        Slot {
            session: reservation.session,
            provider: None,
            assignment: reservation.assignment,
            worker: Some(f.worker),
            phase: Phase::Running,
        },
    );
    f.db.connection
        .execute(
            "UPDATE bots SET owner='another-owner' WHERE id=?1",
            [active.bot.to_string()],
        )
        .unwrap();
    assert!(f.next(11).is_none());
    assert_eq!(count(&f.db, first.thread), 2);
    let note: Vec<u8> = f.db.connection.query_row("SELECT payload FROM messages WHERE thread=?1 AND kind='setup_note' ORDER BY sequence DESC LIMIT 1", [first.thread.to_string()], |r|r.get(0)).unwrap();
    let note: crate::messages::Content = serde_json::from_slice(&note).unwrap();
    assert_eq!(note.references[0]["running_bots"], serde_json::json!([]));
}

#[test]
fn a_failed_waiting_notice_rolls_back_its_once_flag() {
    let mut f = Fixture::new(1);
    let active = f.key(1, 11);
    let waiting = f.key(2, 22);
    f.send(active, 1);
    f.start(active, 2);
    f.send(waiting, 3);
    f.db.connection.execute_batch("CREATE TRIGGER reject_notice BEFORE INSERT ON messages WHEN NEW.kind='setup_note' BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(f.admission.next(&f.db, 4).is_err());
    let flagged: bool =
        f.db.connection
            .query_row(
                "SELECT capacity_wait_notified FROM threads WHERE id=?1",
                [waiting.thread.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert!(!flagged);
    f.db.connection
        .execute_batch("DROP TRIGGER reject_notice")
        .unwrap();
    assert!(f.next(5).is_none());
    let flagged: bool =
        f.db.connection
            .query_row(
                "SELECT capacity_wait_notified FROM threads WHERE id=?1",
                [waiting.thread.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert!(flagged);
}

struct Fixture {
    db: Database,
    admission: Admission,
    worker: Uuid,
}
impl Fixture {
    fn new(limit: u32) -> Self {
        Self {
            db: Database::in_memory().unwrap(),
            admission: Admission::new(limit),
            worker: Uuid::new_v4(),
        }
    }
    fn key(&self, bot: u128, thread: u128) -> SessionKey {
        SessionKey {
            bot: Uuid::from_u128(bot),
            thread: Uuid::from_u128(thread),
        }
    }
    fn send(&mut self, key: SessionKey, at: i64) {
        self.db.connection.execute("INSERT OR IGNORE INTO bots(id,owner,name,settings,access,knowledge_pages,visibility) VALUES (?1,'owner','fixture',x'7b7d',x'7b7d',x'5b5d','private')",[key.bot.to_string()]).unwrap();
        self.db.connection.execute("INSERT OR IGNORE INTO threads(id,bot,kind,title,lifecycle) VALUES (?1,?2,'conversation','','active')",params![key.thread.to_string(),key.bot.to_string()]).unwrap();
        self.db.connection.execute("INSERT OR IGNORE INTO participants(thread,participant,kind) VALUES (?1,'person','person'),(?1,?2,'bot')",params![key.thread.to_string(),key.bot.to_string()]).unwrap();
        self.db
            .accept_message(
                &Person {
                    sender: "person".into(),
                    owner: "owner".into(),
                },
                &Envelope {
                    mentions: Vec::new(),
                    id: Uuid::new_v4(),
                    to: key.bot,
                    thread: Some(key.thread),
                    in_reply_to: None,
                    body: "work".into(),
                    attachments: vec![],
                    references: vec![],
                    deadline_ms: None,
                    reply_to: ReplyTo::Thread,
                },
                at,
            )
            .unwrap();
    }
    fn next(&mut self, at: u64) -> Option<Decision> {
        self.admission.next(&self.db, at).unwrap()
    }
    fn start(&mut self, key: SessionKey, at: u64) -> Reservation {
        let Some(Decision::Start {
            reservation,
            reuse: false,
        }) = self.next(at)
        else {
            panic!("new session expected")
        };
        assert_eq!(reservation.key, key);
        self.admission.bind_worker(key.bot, self.worker);
        self.admission.started(reservation, self.worker).unwrap();
        reservation
    }
    fn finish(&mut self, reservation: Reservation, at: i64) -> Delivery {
        self.admission
            .bind_provider(reservation, self.worker, reservation.session)
            .unwrap();
        let key = reservation.key;
        // The publication path requires the Bot's main conversation for cards.
        self.db
            .connection
            .execute(
                "UPDATE threads SET kind='main' WHERE id=?1",
                [key.thread.to_string()],
            )
            .unwrap();
        let delivery = self
            .db
            .claim_messages(
                key.bot,
                key.thread,
                self.worker,
                reservation.session,
                Resume::Rebuilt,
                65536,
                at,
            )
            .unwrap()
            .unwrap();
        self.db
            .delivery_accepted(delivery.turn, delivery.id)
            .unwrap();
        self.db
            .publish_reply(
                &Publish {
                    command: Uuid::new_v4(),
                    turn: delivery.turn,
                    body: "reply".into(),
                    outputs: vec![],
                    stats: None,
                },
                at,
            )
            .unwrap();
        delivery
    }
}

#[test]
fn one_record_counts_reservations_and_retains_stops_until_confirmed_death() {
    let mut f = Fixture::new(1);
    let a = f.key(1, 11);
    let b = f.key(2, 22);
    f.send(a, 1);
    let Some(Decision::Start {
        reservation,
        reuse: false,
    }) = f.next(1)
    else {
        panic!()
    };
    f.send(b, 2);
    assert_eq!(f.admission.occupied(), 1);
    assert_eq!(
        f.next(2),
        None,
        "reserved startup already consumes capacity"
    );
    f.admission.bind_worker(a.bot, f.worker);
    assert_eq!(f.admission.occupied_by(a.bot, f.worker), 1);
    f.admission.started(reservation, f.worker).unwrap();
    f.finish(reservation, 3);
    f.admission
        .idle(reservation, f.worker, 3, true, true)
        .unwrap();
    assert_eq!(f.next(4), Some(Decision::End(reservation)));
    assert_eq!(f.admission.occupied(), 1);
    assert_eq!(f.next(5), None);
    assert_eq!(
        f.admission.retired(reservation, Uuid::new_v4()),
        Err(Error::StaleTurn)
    );
    f.admission.retired(reservation, f.worker).unwrap();
    assert_eq!(f.start(b, 6).key, b);
}

#[test]
fn guest_rotates_a_saveable_slot_under_continuous_chat_and_routine_backlog() {
    for guest in [false, true] {
        let mut f = Fixture::new(1);
        if guest {
            f.admission = Admission::for_guest(1);
        }
        let a = f.key(1, 11);
        let b = f.key(2, 22);
        let c = f.key(3, 33);
        f.send(a, 1);
        let held = f.start(a, 1);
        f.finish(held, 2);
        f.admission.idle(held, f.worker, 2, true, true).unwrap();
        f.send(a, 3);
        f.send(b, 4);
        f.send(c, 5);
        f.db.connection
            .execute(
                "UPDATE messages SET sender='routine' WHERE thread=?1",
                [b.thread.to_string()],
            )
            .unwrap();
        if !guest {
            assert!(
                matches!(f.next(6), Some(Decision::Start {reservation, reuse:true}) if reservation.key == a)
            );
            continue;
        }
        // A refused Bot cannot consume its place in rotation or displace
        // an existing provider.
        let denied = f.admission.next_checked(&f.db, 6, |key| {
            assert_eq!(key, b);
            Err(Error::NotAllowed)
        });
        assert_eq!(denied, Err(Error::NotAllowed));
        assert!(f.admission.owns(held, f.worker));
        let mut last = held;
        for (i, key) in [b, c, a, b, c, a].into_iter().enumerate() {
            let now = 10 + i as u64 * 10;
            assert_eq!(f.next(now), Some(Decision::End(last)));
            assert_eq!(f.next(now + 1), None);
            assert_eq!(f.admission.occupied(), 1);
            f.admission.retired(last, f.worker).unwrap();
            f.worker = Uuid::new_v4();
            last = f.start(key, now + 2);
            f.finish(last, now as i64 + 3);
            f.admission
                .idle(last, f.worker, now + 3, true, true)
                .unwrap();
            f.send(key, now as i64 + 4);
        }
    }
}

#[test]
fn guest_pressure_waits_for_one_retirement_and_preserves_unsaved_context() {
    let mut f = Fixture::new(2);
    f.admission = Admission::for_guest(2);
    let a = f.key(1, 11);
    let b = f.key(2, 22);
    let c = f.key(3, 33);
    f.send(a, 1);
    f.send(b, 2);
    let one = f.start(a, 2);
    let two = f.start(b, 2);
    f.finish(one, 3);
    f.finish(two, 3);
    f.admission.idle(one, f.worker, 3, true, true).unwrap();
    f.admission.idle(two, f.worker, 4, true, true).unwrap();
    f.send(c, 5);
    assert_eq!(f.next(6), Some(Decision::End(one)));
    assert_eq!(f.next(7), None);
    assert!(f.admission.owns(two, f.worker));
    f.admission.retired(one, f.worker).unwrap();
    let three = f.start(c, 8);
    f.finish(three, 9);
    f.admission.idle(three, f.worker, 9, false, false).unwrap();
    f.admission.retired(two, f.worker).unwrap();
    f.admission.set_capacity(1);
    f.send(a, 10);
    assert_eq!(f.next(11), None);
    assert!(f.admission.owns(three, f.worker));
}

#[test]
fn blocked_head_does_not_hide_a_turn_reusing_its_own_idle_session() {
    let mut f = Fixture::new(1);
    let a = f.key(1, 11);
    let b = f.key(2, 22);
    f.send(a, 1);
    let held = f.start(a, 1);
    f.finish(held, 2);
    f.admission.idle(held, f.worker, 2, false, false).unwrap();
    f.send(b, 3);
    f.send(a, 4);
    let Some(Decision::Start {
        reservation,
        reuse: true,
    }) = f.next(4)
    else {
        panic!("reuse expected")
    };
    assert_eq!(reservation.session, held.session);
    assert_ne!(reservation.assignment, held.assignment);
    assert_eq!(
        f.admission.idle(held, f.worker, 5, true, true),
        Err(Error::StaleTurn)
    );
    assert_eq!(f.admission.occupied(), 1);
}

#[test]
fn idle_blockers_are_read_again_after_the_delivery_settles() {
    let mut f = Fixture::new(1);
    let a = f.key(1, 11);
    f.send(a, 1);
    let held = f.start(a, 1);
    let delivered = f.finish(held, 2);
    f.db.connection
        .execute(
            "UPDATE deliveries SET state='unknown' WHERE id=?1",
            [delivered.id.to_string()],
        )
        .unwrap();
    f.admission.idle(held, f.worker, 2, true, true).unwrap();
    let b = f.key(2, 22);
    f.send(b, 3);
    assert_eq!(f.next(4), None);
    f.db.delivery_accepted(delivered.turn, delivered.id)
        .unwrap();
    assert_eq!(
        f.next(5),
        Some(Decision::End(held)),
        "no new idle snapshot is necessary"
    );
}

#[test]
fn fairness_and_pause_use_durable_work_and_capacity_reduction_preserves_live_work() {
    let mut f = Fixture::new(2);
    let a = f.key(1, 11);
    let a2 = f.key(1, 12);
    let b = f.key(2, 22);
    f.send(a, 1);
    let first = f.start(a, 1);
    f.send(a2, 2);
    f.send(b, 3);
    let second = f.start(b, 3);
    f.admission.set_capacity(1);
    assert_eq!(f.next(4), None);
    assert_eq!(f.admission.occupied(), 2);
    f.admission.worker_ended(f.worker);
    assert_eq!(f.admission.occupied(), 0);
    assert!(!f.admission.owns(first, f.worker));
    assert!(!f.admission.owns(second, f.worker));
    f.db.connection
        .execute("INSERT INTO team(owner,paused) VALUES ('owner',1)", [])
        .unwrap();
    assert_eq!(f.next(5), None);
    f.db.connection
        .execute("UPDATE team SET paused=0", [])
        .unwrap();
    assert!(f.next(6).is_some());
}

#[test]
fn a_late_retirement_cannot_release_a_replacement_session() {
    let mut f = Fixture::new(1);
    let a = f.key(1, 11);
    f.send(a, 1);
    let old = f.start(a, 1);
    f.admission.retired(old, f.worker).unwrap();
    let new = f.start(a, 2);
    assert_ne!(old.session, new.session);
    assert_eq!(f.admission.retired(old, f.worker), Err(Error::StaleTurn));
    assert_eq!(f.admission.occupied(), 1);
    assert!(f.admission.owns(new, f.worker));
}

#[test]
fn people_precede_routines_and_only_resumable_side_sessions_yield_early() {
    let mut f = Fixture::new(1);
    let routine = f.key(1, 11);
    let person = f.key(2, 22);
    f.send(routine, 1);
    f.db.connection
        .execute(
            "UPDATE messages SET sender='routine' WHERE thread=?1",
            [routine.thread.to_string()],
        )
        .unwrap();
    f.db.connection
        .execute(
            "UPDATE threads SET kind='routine' WHERE id=?1",
            [routine.thread.to_string()],
        )
        .unwrap();
    f.send(person, 2);
    let held = f.start(person, 3);
    f.finish(held, 4);
    f.admission.idle(held, f.worker, 4, false, false).unwrap();
    assert_eq!(
        f.next(5),
        None,
        "pressure cannot discard unresumable context early"
    );
    assert_eq!(f.next(4 + IDLE_WINDOW_MS), Some(Decision::End(held)));
    f.admission.retired(held, f.worker).unwrap();
    let held = f.start(routine, 5 + IDLE_WINDOW_MS);
    f.finish(held, 6 + IDLE_WINDOW_MS as i64);
    f.db.connection
        .execute(
            "UPDATE threads SET kind='routine' WHERE id=?1",
            [routine.thread.to_string()],
        )
        .unwrap();
    f.admission
        .idle(held, f.worker, 6 + IDLE_WINDOW_MS, true, true)
        .unwrap();
    assert_eq!(f.next(7 + IDLE_WINDOW_MS), Some(Decision::End(held)));
}
