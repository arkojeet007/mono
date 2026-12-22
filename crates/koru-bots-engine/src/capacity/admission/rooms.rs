// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::{
    authority::{Mint, Worker},
    carrier::{self, Command, Reply},
    configuration::SetupFailure,
    messages::{Content, Delivery, Envelope, Person, Publish, ReplyTo, Resume, Turn},
    person,
};

const A: Uuid = Uuid::from_u128(1);
const B: Uuid = Uuid::from_u128(2);
const ROOM: Uuid = Uuid::from_u128(3);
const NOW: i64 = 100;

struct Room {
    db: Database,
    admission: Admission,
    who: Person,
    workers: [Uuid; 2],
}

impl Room {
    fn new() -> Self {
        let db = Database::in_memory().unwrap();
        let c = &db.connection;
        let who = Person {
            owner: Uuid::new_v4().to_string(),
            sender: "person".into(),
        };
        let workers = [Uuid::new_v4(), Uuid::new_v4()];
        let workspace = Uuid::new_v4();
        for (bot, worker) in [A, B].into_iter().zip(workers) {
            c.execute(
                "INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility)
                VALUES (?1,?2,'fixture',x'7b7d',?3,x'5b5d','private')",
                params![
                    bot.to_string(),
                    who.owner,
                    serde_json::to_vec(&serde_json::json!({"workspace":workspace})).unwrap()
                ],
            )
            .unwrap();
            let main = Uuid::new_v4();
            c.execute("INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES (?1,?2,'main','','active')",params![main.to_string(),bot.to_string()]).unwrap();
            c.execute(
                "INSERT INTO workers VALUES (?1,?2,1,1)",
                params![bot.to_string(), worker.to_string()],
            )
            .unwrap();
        }
        c.execute("INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES (?1,?2,'conversation','','active')",
            params![ROOM.to_string(), A.to_string()]).unwrap();
        c.execute("INSERT INTO participants(thread,participant,kind) VALUES (?1,'person','person'),(?1,?2,'bot'),(?1,?3,'bot')",
            params![ROOM.to_string(),A.to_string(),B.to_string()]).unwrap();
        c.execute("INSERT INTO room_floor(thread,owner,workspace_id,lead_bot,updated_at_ms) VALUES (?1,?2,?3,?4,1)",
            params![ROOM.to_string(),who.owner,workspace.to_string(),A.to_string()]).unwrap();
        Self {
            db,
            admission: Admission::new(4),
            who,
            workers,
        }
    }
    fn speaker(&self, bot: Uuid) -> Worker {
        Worker {
            bot,
            incarnation: self.workers[usize::from(bot == B)],
        }
    }
    fn worker_command(&mut self, bot: Uuid, command: Command) -> Reply {
        let who = self.speaker(bot);
        carrier::handle(
            &mut self.db,
            &mut self.admission,
            &mut Default::default(),
            who,
            command,
            NOW,
        )
    }
    fn mint(&mut self, reservation: Reservation) -> Uuid {
        let bot = reservation.key.bot;
        assert!(matches!(
            self.worker_command(bot, Command::Started { reservation }),
            Reply::Done
        ));
        let Reply::Issued(issued) = self.worker_command(
            bot,
            Command::Mint {
                reservation,
                request: Mint {
                    command: Uuid::new_v4(),
                    thread: ROOM,
                    predecessor: None,
                },
            },
        ) else {
            panic!("expected session")
        };
        issued.session
    }
    fn start_claim(&mut self, reservation: Reservation) -> Delivery {
        let session = self.mint(reservation);
        let Reply::Delivery(Some(d)) = self.worker_command(
            reservation.key.bot,
            Command::Claim {
                task: None,
                provenance: None,
                reservation,
                session,
                resume: Resume::Rebuilt,
                budget: 65536,
            },
        ) else {
            panic!("expected claimed work")
        };
        d
    }
    fn send(&mut self, mentions: &[Uuid]) -> Uuid {
        let envelope = Envelope {
            id: Uuid::new_v4(),
            to: mentions[0],
            mentions: mentions.to_vec(),
            thread: Some(ROOM),
            in_reply_to: None,
            body: "person work".into(),
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: ReplyTo::Thread,
        };
        self.db
            .accept_message(&self.who, &envelope, NOW)
            .unwrap()
            .answer
            .message
    }
    // Isolate the scheduler from the worker tool path. These are ordinary
    // committed messages with the same obligation and inbox identities.
    fn handoff(&self, bot: Uuid) -> Uuid {
        let message = Uuid::new_v4();
        let c = &self.db.connection;
        let ordinal = crate::messages::next_sequence(c, ROOM).unwrap();
        let content = Content {
            body: format!("handoff {ordinal}"),
            attachments: vec![],
            references: vec![],
            in_reply_to: None,
            deadline_ms: None,
            reply_to: ReplyTo::Thread,
        };
        c.execute(
            "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms)
              VALUES (?1,?2,?3,?4,'words',?5,'accepted',1)",
            params![
                message.to_string(),
                ROOM.to_string(),
                ordinal,
                if bot == A { B } else { A }.to_string(),
                serde_json::to_vec(&content).unwrap()
            ],
        )
        .unwrap();
        let obligation = Uuid::new_v4();
        let args = params![
            obligation.to_string(),
            ROOM.to_string(),
            message.to_string(),
            bot.to_string()
        ];
        c.execute("INSERT INTO obligations(id,thread,message,bot,state,accepted_at_ms) VALUES(?1,?2,?3,?4,'owed',1)",args).unwrap();
        c.execute("INSERT INTO inbox(id,thread,message,bot,accepted_at_ms,priority) VALUES(?1,?2,?3,?4,1,1)",args).unwrap();
        message
    }
    fn check(&self, count: u64, paused: bool) {
        let floor: (u64, Option<String>) = self
            .db
            .connection
            .query_row(
                "SELECT hop_count,paused_reason FROM room_floor WHERE thread=?1",
                [ROOM.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(floor, (count, paused.then(|| "hop_limit".into())));
        let fks: bool = self
            .db
            .connection
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert!(fks);
        assert!(
            !self
                .db
                .connection
                .prepare("PRAGMA foreign_key_check")
                .unwrap()
                .exists([])
                .unwrap()
        );
    }
    fn state(&self, message: Uuid, bot: Uuid) -> String {
        self.db
            .connection
            .query_row(
                "SELECT state FROM obligations WHERE message=?1 AND bot=?2",
                params![message.to_string(), bot.to_string()],
                |r| r.get(0),
            )
            .unwrap()
    }
    fn turn_state(&self, turn: Turn) -> String {
        self.db
            .connection
            .query_row(
                "SELECT state FROM turns WHERE id=?1",
                [turn.id.to_string()],
                |r| r.get(0),
            )
            .unwrap()
    }
    fn head(&self) -> Option<Uuid> {
        self.admission
            .candidate(&self.db, NOW as u64, false, false)
            .unwrap()
            .map(|key| {
                assert_eq!(key.thread, ROOM);
                key.bot
            })
    }
    fn claim(&mut self, bot: Uuid) -> Option<Delivery> {
        self.db
            .claim_messages(
                bot,
                ROOM,
                self.speaker(bot).incarnation,
                Uuid::new_v4(),
                Resume::Rebuilt,
                65536,
                NOW,
            )
            .unwrap()
    }
    fn deliver(&mut self, bot: Uuid, messages: &[Uuid]) -> Delivery {
        assert_eq!(self.head(), Some(bot));
        let d = self.claim(bot).expect("the head may claim");
        assert_eq!(d.work.iter().map(|m| m.id).collect::<Vec<_>>(), messages);
        for &m in messages {
            assert_eq!(self.state(m, bot), "delivered");
        }
        self.db.delivery_accepted(d.turn, d.id).unwrap();
        d
    }
    fn request(d: &Delivery) -> Publish {
        Publish {
            command: Uuid::new_v4(),
            turn: d.turn,
            body: "reply".into(),
            outputs: vec![],
            stats: None,
        }
    }
    fn publish(&mut self, d: &Delivery) {
        let answer = self.db.publish_reply(&Self::request(d), NOW + 1).unwrap();
        assert_eq!(answer.answer.answered, d.work.len() as u64);
        assert_eq!(self.turn_state(d.turn), "answered");
        let active: String = self
            .db
            .connection
            .query_row(
                "SELECT last_active_bot FROM room_floor WHERE thread=?1",
                [ROOM.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            active,
            self.speaker(if d.turn.worker == self.workers[0] {
                A
            } else {
                B
            })
            .bot
            .to_string()
        );
    }
    fn run(&mut self, bot: Uuid, expected: &[Uuid]) {
        let d = self.deliver(bot, expected);
        self.publish(&d);
    }
    fn pause(&self, bot: Uuid, value: bool) {
        self.db
            .connection
            .execute(
                "UPDATE bots SET paused=?2 WHERE id=?1",
                params![bot.to_string(), value],
            )
            .unwrap();
    }
    fn fail(&mut self, bot: Uuid, d: &Delivery) {
        self.db
            .setup_failure(
                self.speaker(bot),
                Uuid::new_v4(),
                ROOM,
                Some(d.turn.session),
                SetupFailure::Provider,
                NOW + 1,
            )
            .unwrap();
        assert_eq!(self.turn_state(d.turn), "needs_you");
        let notice:bool=self.db.connection.query_row("SELECT json_extract(CAST(details AS TEXT),'$.setup_failure') IS NOT NULL FROM turns WHERE id=?1",[d.turn.id.to_string()],|r|r.get(0)).unwrap();
        assert!(notice);
    }
    fn retry(&mut self, d: &Delivery) {
        person::handle(
            &mut self.db,
            &Default::default(),
            &mut Default::default(),
            person::Request {
                profile: None,
                owner: self.who.owner.clone(),
                sender: self.who.sender.clone(),
                command: person::Command::Change {
                    id: Uuid::new_v4(),
                    action: person::Change::RetrySetup {
                        expected_generation: None,
                        thread: ROOM,
                        turn: d.turn.id,
                        fresh: false,
                    },
                },
            },
            NOW + 2,
        )
        .unwrap();
        assert_eq!(self.turn_state(d.turn), "interrupted");
    }
}

#[test]
fn separate_mentions_and_everyone_can_fill_available_slots() {
    for together in [false, true] {
        for limit in [1, 2] {
            let mut r = Room::new();
            r.admission = Admission::new(limit);
            let first = r.send(if together { &[B, A] } else { &[B] });
            let second = if together { first } else { r.send(&[A]) };
            let Some(Decision::Start { reservation: b, .. }) =
                r.admission.next(&r.db, NOW as u64).unwrap()
            else {
                panic!()
            };
            assert_eq!(b.key.bot, B);
            r.admission.bind_worker(B, r.speaker(B).incarnation);
            let next = r.admission.next(&r.db, NOW as u64).unwrap();
            let d = r.start_claim(b);
            r.db.delivery_accepted(d.turn, d.id).unwrap();
            assert_eq!(d.work[0].id, first);
            if limit == 1 {
                assert!(next.is_none());
                assert_eq!(r.state(second, A), "owed");
                assert!(r.admission.next(&r.db, NOW as u64).unwrap().is_none());
                continue;
            }
            let Some(Decision::Start { reservation: a, .. }) = next else {
                panic!()
            };
            assert_eq!(a.key.bot, A);
            r.admission.bind_worker(A, r.speaker(A).incarnation);
            let other = r.start_claim(a);
            r.db.delivery_accepted(other.turn, other.id).unwrap();
            assert_eq!(other.work[0].id, second);
            assert_eq!(r.turn_state(d.turn), "running");
            assert_eq!(r.turn_state(other.turn), "running");
            assert!(r.admission.next(&r.db, NOW as u64).unwrap().is_none());
            r.db.stop_room(&r.who, Uuid::new_v4(), ROOM, other.turn.id, NOW + 1)
                .unwrap();
            assert_eq!(r.state(second, A), "cancelled");
            assert_eq!(r.state(first, B), "delivered");
            r.publish(&d);
        }
    }
}

#[test]
fn member_failure_is_visible_once_and_does_not_consume_other_work() {
    for claimed in [false, true] {
        let mut r = Room::new();
        let message = r.send(&[A, B]);
        let d = claimed.then(|| r.deliver(A, &[message]));
        let later = r.send(&[A]);
        let assignment = Uuid::new_v4();
        for _ in 0..2 {
            r.db.setup_failure(
                r.speaker(A),
                assignment,
                ROOM,
                d.as_ref().map(|d| d.turn.session),
                SetupFailure::Provider,
                NOW + 1,
            )
            .unwrap();
        }
        assert_eq!(r.state(message, A), "cancelled");
        assert_eq!(r.state(later, A), "owed");
        assert_eq!(r.state(message, B), "owed");
        let count: i64 =
            r.db.connection
                .query_row(
                    "SELECT COUNT(*) FROM messages WHERE kind='setup_note' AND sender=?1
             AND json_extract(CAST(payload AS TEXT),'$.references[0].reason')='provider'",
                    [A.to_string()],
                    |row| row.get(0),
                )
                .unwrap();
        assert_eq!(count, 1);
        if let Some(d) = d {
            assert_eq!(r.turn_state(d.turn), "stopped");
            assert_eq!(
                r.db.publish_reply(&Room::request(&d), NOW + 2).err(),
                Some(Error::StaleTurn)
            );
        }
        r.run(B, &[message]);
        r.run(A, &[later]);
    }
}

#[test]
fn restart_releases_a_previous_builds_failed_delivery_without_retrying_it() {
    let mut r = Room::new();
    let m = r.send(&[A, B]);
    let d = r.deliver(A, &[m]);
    r.db.connection
        .execute(
            "UPDATE turns SET state='needs_you',
        details=CAST(json_set(CAST(details AS TEXT),'$.setup_failure','provider') AS BLOB)
        WHERE id=?1",
            [d.turn.id.to_string()],
        )
        .unwrap();
    r.db.recover_interrupted_turns().unwrap();
    assert_eq!(r.state(m, A), "cancelled");
    assert_eq!(r.turn_state(d.turn), "stopped");
    r.run(B, &[m]);
}

#[test]
fn mentioned_order_beats_id_and_cross_thread_fairness() {
    let mut r = Room::new();
    let other = Uuid::new_v4();
    r.admission.sessions.insert(
        SessionKey {
            bot: B,
            thread: other,
        },
        Slot {
            session: Uuid::new_v4(),
            provider: None,
            assignment: Uuid::new_v4(),
            worker: Some(r.speaker(B).incarnation),
            phase: Phase::Running,
        },
    );
    let m = r.send(&[B, A]);
    assert!(A < B);
    let first = r.deliver(B, &[m]);
    let second = r.deliver(A, &[m]);
    assert!(r.claim(B).is_none());
    assert!(r.claim(A).is_none());
    r.publish(&second);
    assert_eq!(r.state(m, B), "delivered");
    r.publish(&first);
    r.check(0, false);
}

#[test]
fn each_member_keeps_its_own_order_and_never_steers_an_active_room_turn() {
    for paused in [false, true] {
        let mut r = Room::new();
        let m1 = r.send(&[A, B]);
        r.pause(B, paused);
        let d = r.deliver(A, &[m1]);
        let m2 = r.send(&[A]);
        assert_eq!(r.head(), (!paused).then_some(B));
        assert!(r.claim(A).is_none());
        assert!(r.db.offer_steer(d.turn, 65536, NOW).unwrap().is_none());
        assert_eq!(r.state(m2, A), "owed");
        r.publish(&d);
        if paused {
            assert_eq!(r.head(), Some(A));
            assert!(r.claim(B).is_none());
            r.pause(B, false);
        }
        r.run(B, &[m1]);
        r.run(A, &[m2]);
        r.check(0, false);
    }
}

#[test]
fn revalidates_pauses_recipient_and_priority_after_candidate() {
    let mut r = Room::new();
    let h = r.handoff(A);
    assert_eq!(r.head(), Some(A));
    let m = r.send(&[B]);
    assert!(r.claim(A).is_none());
    assert_eq!(r.head(), Some(B));
    r.pause(B, true);
    assert!(r.claim(B).is_none());
    assert!(r.head().is_none());
    assert!(r.claim(A).is_none());
    r.pause(B, false);
    assert_eq!(r.head(), Some(B));
    r.db.connection
        .execute(
            "INSERT INTO team(owner,paused) VALUES(?1,1)",
            [&r.who.owner],
        )
        .unwrap();
    assert!(r.claim(B).is_none());
    assert!(r.head().is_none());
    r.db.connection
        .execute("UPDATE team SET paused=0", [])
        .unwrap();
    assert!(
        !r.db
            .connection
            .prepare("SELECT 1 FROM turns")
            .unwrap()
            .exists([])
            .unwrap()
    );
    r.run(B, &[m]);
    let m2 = r.send(&[A]);
    r.run(A, &[m2]);
    r.check(0, false);
    r.run(A, &[h]);
    r.check(1, false);
}

#[test]
fn paused_member_keeps_no_lock_on_other_recipients() {
    for change in ["UPDATE obligations SET state='cancelled' WHERE bot=?1",
                   "UPDATE obligations SET state='answered' WHERE bot=?1",
                   "UPDATE bots SET lifecycle='trashed' WHERE id=?1",
                   "DELETE FROM participants WHERE participant=?1",
                   "UPDATE messages SET payload=CAST(json_set(CAST(payload AS TEXT),'$.deadline_ms',99) AS BLOB)
                    WHERE id IN (SELECT message FROM obligations WHERE bot=?1)"] {
        let mut r=Room::new();
        r.send(&[B]);
        let a=r.send(&[A]);
        r.pause(B,true);
        assert_eq!(r.head(),Some(A));
        r.db.connection.execute(change,[B.to_string()]).unwrap();
        r.pause(B,false);
        r.run(A,&[a]);
        assert!(r.head().is_none());
        r.check(0,false);
    }
    let mut r = Room::new();
    r.send(&[A]);
    r.db.connection
        .execute(
            "UPDATE threads SET lifecycle='archived' WHERE id=?1",
            [ROOM.to_string()],
        )
        .unwrap();
    assert!(r.head().is_none());
    assert!(r.claim(A).is_none());
}

#[test]
fn fourth_charge_survives_actual_failed_start_retry_and_engine_restart() {
    for setup in [true, false] {
        let mut r = Room::new();
        let batch: Vec<_> = (0..5).map(|_| r.handoff(B)).collect();
        for (i, &m) in batch[..3].iter().enumerate() {
            r.run(B, &[m]);
            r.check(i as u64 + 1, false);
        }
        let d = r.deliver(B, &batch[3..4]);
        r.check(4, false);
        if setup {
            r.fail(B, &d);
            assert!(r.head().is_none());
            assert!(r.claim(A).is_none());
            assert!(r.claim(B).is_none());
            assert_eq!(r.state(batch[3], B), "delivered");
            r.retry(&d);
        } else {
            assert_eq!(r.db.recover_interrupted_turns().unwrap(), 1);
            r.admission = Admission::new(4);
        }
        assert_eq!(
            r.db.publish_reply(&Room::request(&d), NOW + 3).err(),
            Some(Error::StaleTurn)
        );
        r.check(4, false);
        let recovery = r.deliver(B, &batch[3..4]);
        assert!(recovery.continuation);
        assert!(recovery.turn.generation > d.turn.generation);
        assert_eq!(r.state(batch[4], B), "owed");
        r.check(4, false);
        r.publish(&recovery);
        assert_eq!(r.state(batch[3], B), "answered");
        r.check(4, true);
        assert!(r.head().is_none());
        assert!(r.claim(B).is_none());
        r.check(4, true);
        let stop = Uuid::new_v4();
        let target = crate::messages::room::queue_target(&r.db.connection, ROOM)
            .unwrap()
            .unwrap();
        assert_eq!(
            r.db.stop_room(&r.who, stop, ROOM, target, NOW + 4)
                .unwrap()
                .answer
                .cancelled,
            1
        );
        assert!(
            r.db.stop_room(&r.who, stop, ROOM, target, NOW + 5)
                .unwrap()
                .replayed
        );
        r.check(4, false);
        assert_eq!(r.state(batch[4], B), "cancelled");
    }
}

#[test]
fn parked_and_failed_speakers_hold_the_floor_across_other_member_person_input() {
    for parked in [true, false] {
        let mut r = Room::new();
        let handoff = r.handoff(A);
        let d = r.deliver(A, &[handoff]);
        if parked {
            r.db.connection
                .execute(
                    "UPDATE turns SET state='parked' WHERE id=?1",
                    [d.turn.id.to_string()],
                )
                .unwrap();
        } else {
            r.fail(A, &d);
        }
        let m = r.send(&[B]);
        assert!(r.head().is_none());
        assert!(r.claim(B).is_none());
        assert_eq!(
            r.db.stop_room(&r.who, Uuid::new_v4(), ROOM, d.turn.id, NOW + 1)
                .unwrap()
                .answer
                .cancelled,
            1
        );
        assert_eq!(r.turn_state(d.turn), "stopped");
        assert_eq!(r.state(m, B), "owed");
        r.run(B, &[m]);
        r.check(0, false);
    }
}

#[test]
fn failed_start_without_credentials_still_requires_retirement() {
    let mut r = Room::new();
    let h = r.handoff(A);
    let Some(Decision::Start { reservation, .. }) = r.admission.next(&r.db, NOW as u64).unwrap()
    else {
        panic!("expected reservation")
    };
    let worker = r.speaker(A).incarnation;
    r.admission.bind_worker(A, worker);
    assert!(matches!(
        r.worker_command(
            A,
            Command::SetupFailed {
                provenance: None,
                reservation,
                code: SetupFailure::Configuration
            }
        ),
        Reply::Done
    ));
    let failed: String =
        r.db.connection
            .query_row(
                "SELECT id FROM turns WHERE state='needs_you' AND session IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
    let m = r.send(&[B]);
    r.db.stop_room(
        &r.who,
        Uuid::new_v4(),
        ROOM,
        failed.parse().unwrap(),
        NOW + 1,
    )
    .unwrap();
    r.admission.refresh_stops(&r.db).unwrap();
    assert_eq!(r.admission.retiring(A, worker), vec![reservation]);
    assert_eq!(r.state(h, A), "cancelled");
    assert!(r.head().is_none());
    assert!(matches!(
        r.worker_command(
            A,
            Command::Retired {
                stats: None,
                reservation,
                turn: None
            }
        ),
        Reply::Done
    ));
    r.run(B, &[m]);
    r.check(0, false);
}

#[test]
fn idle_reservation_cannot_claim_outside_admission_or_move_its_credentials() {
    let mut r = Room::new();
    let m = r.send(&[A, B]);
    let Some(Decision::Start { reservation, .. }) = r.admission.next(&r.db, NOW as u64).unwrap()
    else {
        panic!("expected first slot")
    };
    let w = r.speaker(A);
    r.admission.bind_worker(A, w.incarnation);
    let session = r.mint(reservation);
    r.admission
        .idle(reservation, w.incarnation, NOW as u64, true, true)
        .unwrap();
    assert!(matches!(
        r.worker_command(
            A,
            Command::Claim {
                task: None,
                provenance: None,
                reservation,
                session,
                resume: Resume::Rebuilt,
                budget: 65536
            }
        ),
        Reply::Delivery(None)
    ));
    assert!(matches!(
        r.worker_command(
            A,
            Command::Mint {
                reservation,
                request: Mint {
                    thread: ROOM,
                    predecessor: Some(session),
                    command: Uuid::new_v4()
                }
            }
        ),
        Reply::Refused(Error::StaleTurn)
    ));
    assert_eq!(r.state(m, A), "owed");
    assert_eq!(r.state(m, B), "owed");
    assert_eq!(r.head(), Some(A));
    assert_eq!(r.admission.occupied(), 1);
}

#[test]
fn stopping_speaker_remains_exclusive_until_confirmed_retirement() {
    let mut r = Room::new();
    let h = r.handoff(A);
    let tail = r.handoff(B);
    let Some(Decision::Start { reservation, .. }) = r.admission.next(&r.db, NOW as u64).unwrap()
    else {
        panic!("missing first reservation")
    };
    assert_eq!(reservation.key.bot, A);
    let w = r.speaker(A);
    r.admission.bind_worker(A, w.incarnation);
    assert!(r.admission.next(&r.db, NOW as u64).unwrap().is_none());
    assert_eq!(r.admission.occupied(), 1);
    assert!(r.admission.may_claim(&r.db, reservation).unwrap());
    let d = r.start_claim(reservation);
    assert_eq!(d.work.iter().map(|m| m.id).collect::<Vec<_>>(), [h]);
    let m = r.send(&[B]);
    assert!(r.claim(B).is_none());
    assert_eq!(
        r.db.mint_session(
            r.speaker(B),
            Mint {
                thread: ROOM,
                predecessor: None,
                command: Uuid::new_v4()
            },
            NOW
        )
        .err(),
        Some(Error::TurnRunning)
    );
    assert!(r.admission.next(&r.db, NOW as u64).unwrap().is_none());
    let command = Uuid::new_v4();
    let answer =
        r.db.stop_room(&r.who, command, ROOM, d.turn.id, NOW + 1)
            .unwrap();
    assert_eq!(answer.answer.cancelled, 2);
    assert!(
        r.db.stop_room(&r.who, command, ROOM, d.turn.id, NOW + 2)
            .unwrap()
            .replayed
    );
    assert_eq!(r.state(h, A), "cancelled");
    assert_eq!(r.state(tail, B), "cancelled");
    assert_eq!(r.state(m, B), "owed");
    assert_eq!(
        r.db.publish_reply(&Room::request(&d), NOW + 1).err(),
        Some(Error::StaleTurn)
    );
    r.admission.refresh_stops(&r.db).unwrap();
    assert_eq!(r.admission.retiring(A, w.incarnation), vec![reservation]);
    assert!(!r.admission.may_claim(&r.db, reservation).unwrap());
    assert!(r.admission.next(&r.db, NOW as u64).unwrap().is_none());
    assert_eq!(r.admission.occupied(), 1);
    assert!(r.admission.retired(reservation, Uuid::new_v4()).is_err());
    assert!(r.head().is_none());
    assert!(matches!(
        r.worker_command(
            A,
            Command::Claim {
                task: None,
                provenance: None,
                reservation,
                session: d.turn.session,
                resume: Resume::Rebuilt,
                budget: 65536
            }
        ),
        Reply::Refused(Error::StaleTurn)
    ));
    assert!(matches!(
        r.worker_command(
            A,
            Command::Retired {
                stats: None,
                reservation,
                turn: Some(d.turn)
            }
        ),
        Reply::Done
    ));
    assert_eq!(r.admission.occupied(), 0);
    let Some(Decision::Start {
        reservation: next, ..
    }) = r.admission.next(&r.db, NOW as u64).unwrap()
    else {
        panic!("waiting person work")
    };
    assert_eq!(next.key.bot, B);
    assert_eq!(r.admission.occupied(), 1);
    r.admission.bind_worker(B, r.speaker(B).incarnation);
    let next_turn = r.start_claim(next);
    assert_eq!(next_turn.work.iter().map(|m| m.id).collect::<Vec<_>>(), [m]);
    assert_eq!(
        r.db.stop_room(&r.who, Uuid::new_v4(), ROOM, d.turn.id, NOW + 3)
            .err(),
        Some(Error::StaleTurn)
    );
    assert_eq!(r.turn_state(next_turn.turn), "running");
    r.check(0, false);
}

#[test]
fn stop_only_cancels_served_person_work_and_autonomous_recoveries() {
    let mut r = Room::new();
    let served = r.send(&[A]);
    let d = r.deliver(A, &[served]);
    let pending = r.send(&[A]);
    let waiting = r.handoff(B);
    assert_eq!(
        r.db.stop_turn(&r.who, Uuid::new_v4(), d.turn, NOW + 1)
            .unwrap()
            .answer
            .cancelled,
        2
    );
    assert_eq!(r.state(served, A), "cancelled");
    assert_eq!(r.state(waiting, B), "cancelled");
    assert_eq!(r.state(pending, A), "owed");
    r.run(A, &[pending]);
    let interrupted = r.handoff(B);
    let old = r.deliver(B, &[interrupted]);
    r.db.recover_interrupted_turns().unwrap();
    let queued = r.handoff(A);
    let follow = r.send(&[A]);
    let command = Uuid::new_v4();
    let target = crate::messages::room::queue_target(&r.db.connection, ROOM)
        .unwrap()
        .unwrap();
    assert_eq!(
        r.db.stop_room(&r.who, command, ROOM, old.turn.id, NOW + 2)
            .err(),
        Some(Error::StaleTurn)
    );
    assert_eq!(r.state(interrupted, B), "delivered");
    assert_eq!(
        r.db.stop_room(&r.who, command, ROOM, target, NOW + 3)
            .unwrap()
            .answer
            .cancelled,
        2
    );
    assert_eq!(r.state(interrupted, B), "cancelled");
    assert_eq!(r.state(queued, A), "cancelled");
    assert_eq!(r.state(follow, A), "owed");
    r.run(A, &[follow]);
    assert_eq!(r.head(), None);
    r.check(0, false);
}

#[test]
fn restart_with_an_unsettled_effect_blocks_every_speaker_until_continued() {
    let mut r = Room::new();
    let original = r.handoff(A);
    let d = r.deliver(A, &[original]);
    let m = r.send(&[B]);
    let binding = Uuid::new_v4();
    let op = Uuid::new_v4();
    r.db.connection.execute("INSERT INTO tool_calls(binding,door_call,session,turn,generation,tool,argument_digest,details)
        VALUES(?1,'door',?2,?3,?4,'test',zeroblob(32),x'7b7d')",
        params![binding.to_string(),d.turn.session.to_string(),d.turn.id.to_string(),d.turn.generation]).unwrap();
    r.db.connection.execute("INSERT INTO operations(scope,bot,thread,id,argument_digest,recorded_call,intent,state,recovery)
        VALUES(?1,?2,?3,?4,zeroblob(32),?5,x'7b7d','leased',x'7b7d')",
        params![r.who.owner,A.to_string(),ROOM.to_string(),op.to_string(),binding.to_string()]).unwrap();
    r.db.recover_interrupted_turns().unwrap();
    assert!(r.head().is_none());
    assert!(r.claim(B).is_none());
    r.db.connection
        .execute("UPDATE operations SET state='unresolved'", [])
        .unwrap();
    assert_eq!(r.db.recover_interrupted_turns().unwrap(), 0);
    assert!(r.head().is_none());
    assert!(r.claim(B).is_none());
    r.db.connection
        .execute(
            "UPDATE operations SET recovery=CAST(json_object('continued_by',?1) AS BLOB)",
            [Uuid::new_v4().to_string()],
        )
        .unwrap();
    r.run(B, &[m]);
    r.run(A, &[original]);
    r.check(0, false);
}

#[test]
fn delayed_setup_failure_and_stale_pause_stop_cannot_steal_new_work() {
    let mut r = Room::new();
    let queued = r.handoff(A);
    assert_eq!(r.head(), Some(A));
    let newer = r.send(&[B]);
    let a = r.speaker(A);
    assert_eq!(
        r.db.setup_failure(a, Uuid::new_v4(), ROOM, None, SetupFailure::Provider, NOW)
            .err(),
        Some(Error::StaleTurn)
    );
    r.run(B, &[newer]);
    r.db.setup_failure(a, Uuid::new_v4(), ROOM, None, SetupFailure::Provider, NOW)
        .unwrap();
    let key: String =
        r.db.connection
            .query_row("SELECT id FROM turns WHERE state='needs_you'", [], |r| {
                r.get(0)
            })
            .unwrap();
    assert!(r.claim(A).is_none());
    assert_eq!(
        r.db.stop_room(&r.who, Uuid::new_v4(), ROOM, key.parse().unwrap(), NOW)
            .unwrap()
            .answer
            .cancelled,
        1
    );
    assert_eq!(r.state(queued, A), "cancelled");
    let m = r.handoff(A);
    r.db.connection
        .execute("UPDATE room_floor SET hop_count=4", [])
        .unwrap();
    assert!(r.claim(B).is_none());
    r.check(4, true);
    let target = crate::messages::room::queue_target(&r.db.connection, ROOM)
        .unwrap()
        .unwrap();
    r.db.continue_room(&r.who, Uuid::new_v4(), ROOM, target, NOW)
        .unwrap();
    assert_eq!(
        r.db.stop_room(&r.who, Uuid::new_v4(), ROOM, target, NOW)
            .err(),
        Some(Error::StaleTurn)
    );
    r.run(A, &[m]);
    r.check(1, false);
}

#[test]
fn failed_claim_rolls_back_the_tentative_charge_and_publication_waits_for_recovery() {
    let mut r = Room::new();
    let next = r.handoff(B);
    let last = r.handoff(A);
    r.db.connection
        .execute("UPDATE room_floor SET hop_count=3", [])
        .unwrap();
    r.db.connection
        .execute_batch(
            "CREATE TRIGGER reject_delivery BEFORE INSERT ON deliveries
        BEGIN SELECT RAISE(ABORT,'fault'); END;",
        )
        .unwrap();
    let w = r.speaker(B);
    assert!(
        r.db.claim_messages(
            B,
            ROOM,
            w.incarnation,
            Uuid::new_v4(),
            Resume::Rebuilt,
            65536,
            NOW
        )
        .is_err()
    );
    r.check(3, false);
    assert_eq!(r.state(next, B), "owed");
    r.db.connection
        .execute_batch("DROP TRIGGER reject_delivery")
        .unwrap();
    let d = r.claim(B).unwrap();
    assert_eq!(d.work.iter().map(|m| m.id).collect::<Vec<_>>(), [next]);
    r.check(4, false);
    // The reply arrived before acceptance. Publishing it cannot answer the
    // pending delivery or pause the Room with recovery outstanding.
    assert_eq!(
        r.db.publish_reply(&Room::request(&d), NOW)
            .unwrap()
            .answer
            .answered,
        0
    );
    assert_eq!(r.state(next, B), "delivered");
    assert_eq!(r.state(last, A), "owed");
    r.check(4, false);
    r.run(B, &[next]);
    r.check(4, true);
}

#[test]
fn exhausted_empty_claim_only_pauses_unexpired_fresh_work() {
    let mut r = Room::new();
    let handoff = r.handoff(A);
    r.db.connection
        .execute("UPDATE room_floor SET hop_count=4", [])
        .unwrap();
    r.db.connection.execute("UPDATE messages SET payload=CAST(json_set(CAST(payload AS TEXT),'$.deadline_ms',99) AS BLOB) WHERE id=?1",[handoff.to_string()]).unwrap();
    assert!(r.claim(A).is_none());
    r.check(4, false);
    assert_eq!(r.state(handoff, A), "expired");
    r.handoff(B);
    assert!(r.claim(B).is_none());
    r.check(4, true);
}
