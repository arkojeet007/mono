// SPDX-License-Identifier: MPL-2.0
//! Synthetic workers exercise the server side of registration, admission and
//! publication. The connected qualification guest still admits one Bot only.
use super::record_worker_event;
use crate::{
    Database, Error,
    authority::Worker,
    capacity::{Admission, Decision, Reservation},
    carrier::{self, Command, Reply},
    launcher::{Event, RegisteredWorker},
    messages::{Envelope, Publish, Resume},
    routines::tests::Fixture,
};
use koru_time_zone::SystemZone;
use uuid::Uuid;

fn call(
    db: &mut Database,
    slots: &mut Admission,
    peer: &mut RegisteredWorker,
    command: Command,
) -> Reply {
    peer.call(command, |who, command| {
        carrier::handle(db, slots, &mut Default::default(), who, command, 60_005)
    })
}

fn register(db: &mut Database, bot: Uuid) -> (Worker, RegisteredWorker) {
    let worker = Worker {
        bot,
        incarnation: Uuid::new_v4(),
    };
    let (peer, event) = RegisteredWorker::new(worker);
    record_worker_event(db, &event).unwrap();
    (worker, peer)
}

fn start(
    db: &mut Database,
    slots: &mut Admission,
    who: Worker,
    peer: &mut RegisteredWorker,
) -> (Reservation, Publish) {
    let Some(Decision::Start {
        reservation,
        reuse: false,
    }) = slots
        .next_checked(db, 60_001, |key| {
            if key.bot == who.bot {
                Ok(())
            } else {
                Err(Error::NotAllowed)
            }
        })
        .unwrap()
    else {
        panic!("expected one start")
    };
    slots.bind_worker(who.bot, who.incarnation);
    let poll = call(db, slots, peer, Command::Poll);
    assert!(matches!(poll, Reply::Work { starts, .. } if starts == [reservation]));
    assert!(matches!(
        call(db, slots, peer, Command::Started { reservation }),
        Reply::Done
    ));
    // No CLI is started. Bind a synthetic provider ID to the real inbox turn.
    let session = Uuid::new_v4();
    slots
        .bind_provider(reservation, who.incarnation, session)
        .unwrap();
    let delivery = db
        .claim_messages(
            who.bot,
            reservation.key.thread,
            who.incarnation,
            session,
            Resume::Rebuilt,
            65536,
            60_002,
        )
        .unwrap()
        .unwrap();
    db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    (
        reservation,
        Publish {
            command: Uuid::new_v4(),
            turn: delivery.turn,
            body: "synthetic result".into(),
            outputs: vec![],
            stats: None,
        },
    )
}

#[test]
fn a_worker_crash_fences_its_reply_and_leaves_another_bots_routine_running() {
    exercise_exit(false);
}

#[test]
fn stopping_one_worker_retains_its_slot_through_exit_and_preserves_the_other_bot() {
    exercise_exit(true);
}

fn exercise_exit(stopping: bool) {
    let mut f = Fixture::new();
    let row = f.create();
    let alpha = Uuid::new_v4();
    let thread = Uuid::new_v4();
    f.db.connection
        .execute(
            "INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility)
         VALUES (?1,'owner','alpha',x'7b7d',x'7b7d',x'5b5d','private')",
            [alpha.to_string()],
        )
        .unwrap();
    f.db.connection
        .execute(
            "INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES (?1,?2,'main','','active')",
            rusqlite::params![thread.to_string(), alpha.to_string()],
        )
        .unwrap();
    f.db.connection
        .execute(
            "INSERT INTO participants(thread,participant,kind)
         VALUES (?1,'person','person'),(?1,?2,'bot')",
            rusqlite::params![thread.to_string(), alpha.to_string()],
        )
        .unwrap();
    f.db.accept_message(
        &f.who,
        &Envelope {
            id: Uuid::new_v4(),
            to: alpha,
            thread: Some(thread),
            mentions: vec![],
            in_reply_to: None,
            body: "synthetic chat".into(),
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: Default::default(),
        },
        59_999,
    )
    .unwrap();
    f.db.evaluate_routines(60_000, &SystemZone::utc(), None)
        .unwrap();
    let (a, mut first) = register(&mut f.db, alpha);
    let (b, mut other) = register(&mut f.db, f.bot);
    let mut slots = Admission::for_guest(1);
    let (chat, late_reply) = start(&mut f.db, &mut slots, a, &mut first);
    assert_eq!(slots.next(&f.db, 60_001).unwrap(), None);
    let poll = call(&mut f.db, &mut slots, &mut other, Command::Poll);
    assert!(matches!(poll, Reply::Work{ starts, .. } if starts.is_empty()));
    slots.set_capacity(2);
    let (routine, reply) = start(&mut f.db, &mut slots, b, &mut other);
    assert_eq!(routine.key.thread, row.thread);
    assert_eq!(slots.occupied(), 2);
    assert!(matches!(
        call(
            &mut f.db,
            &mut slots,
            &mut first,
            Command::Started {
                reservation: routine
            }
        ),
        Reply::Refused(Error::Unauthenticated)
    ));

    // Release A only on confirmed exit. B keeps the same assignment.
    if stopping {
        slots.stopping(chat, a.incarnation).unwrap();
        let poll = call(&mut f.db, &mut slots, &mut first, Command::Poll);
        assert!(matches!(poll, Reply::Work{ stops, .. } if stops == [chat]));
    }
    assert_eq!(slots.occupied(), 2);
    let ended = Event::Ended {
        bot: alpha,
        incarnation: a.incarnation,
    };
    record_worker_event(&mut f.db, &ended).unwrap();
    slots.worker_ended(a.incarnation);
    assert_eq!(slots.occupied(), 1);
    assert!(slots.owns(routine, b.incarnation));
    let (_replacement, mut next) = register(&mut f.db, alpha);
    assert!(matches!(
        call(
            &mut f.db,
            &mut slots,
            &mut first,
            Command::Publish {
                reservation: chat,
                request: late_reply
            }
        ),
        Reply::Refused(Error::WorkerReplaced)
    ));
    assert!(matches!(
        call(
            &mut f.db,
            &mut slots,
            &mut next,
            Command::Started { reservation: chat }
        ),
        Reply::Refused(Error::StaleTurn)
    ));
    assert!(matches!(
        call(
            &mut f.db,
            &mut slots,
            &mut other,
            Command::Publish {
                reservation: routine,
                request: reply
            }
        ),
        Reply::Published(_)
    ));
    f.db.evaluate_routines(120_000, &SystemZone::utc(), None)
        .unwrap();
    f.db.evaluate_routines(120_001, &SystemZone::utc(), None)
        .unwrap();
    let history =
        f.db.routine(&f.who, f.bot, row.id, None, 16)
            .unwrap()
            .occurrences;
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].state, "queued");
    assert_eq!(history[1].state, "answered");
}
