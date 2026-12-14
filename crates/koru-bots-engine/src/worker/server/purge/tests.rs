// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    authority::Worker,
    capacity::{Decision, Reservation},
    carrier,
    messages::{self, Resume, RunStats, Turn},
    person::{Command, Lifecycle, LifecycleHolder, RoomConfirmation},
    worker::{self, WIRE_VERSION},
};
use rusqlite::params;
use std::{
    cell::{Cell, RefCell},
    io::Cursor,
};

#[derive(Clone, Copy)]
enum Target {
    Bot,
    Chat,
    Room,
}
const TARGETS: [Target; 3] = [Target::Bot, Target::Chat, Target::Room];

struct Case {
    db: Database,
    worker: Worker,
    registered: crate::launcher::RegisteredWorker,
    admission: Admission,
    reservation: Reservation,
    turn: Turn,
    request: person::Request,
    start: Instant,
    pending: Pending,
    stops: Cell<usize>,
}

impl Case {
    fn new(target: Target) -> Self {
        let mut f = messages::tests::Fixture::new();
        let envelope = f.envelope("work");
        let bot = envelope.to;
        let thread = f.thread;
        let workspace = Uuid::new_v4().to_string();
        f.db.connection
            .execute(
                "UPDATE bots SET access=CAST(json_object('workspace', ?1) AS BLOB)",
                [&workspace],
            )
            .unwrap();
        f.db.connection
            .execute("UPDATE threads SET kind='conversation'", [])
            .unwrap();
        f.db.accept_message(&f.person, &envelope, 1).unwrap();
        let worker = Worker {
            bot,
            incarnation: Uuid::new_v4(),
        };
        let (registered, event) = crate::launcher::RegisteredWorker::new(worker);
        super::super::record_worker_event(&mut f.db, &event).unwrap();
        let mut admission = Admission::new(1);
        let Some(Decision::Start { reservation, .. }) = admission.next(&f.db, 2).unwrap() else {
            panic!("expected reservation")
        };
        admission.bind_worker(bot, worker.incarnation);
        admission.started(reservation, worker.incarnation).unwrap();
        admission
            .bind_provider(reservation, worker.incarnation, reservation.session)
            .unwrap();
        let delivery =
            f.db.claim_messages(
                bot,
                thread,
                worker.incarnation,
                reservation.session,
                Resume::Rebuilt,
                65536,
                3,
            )
            .unwrap()
            .unwrap();
        f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
        // Trash settles the durable work before physical retirement.
        f.db.stop_turn(&f.person, Uuid::new_v4(), delivery.turn, 4)
            .unwrap();
        let id = Uuid::new_v4();
        let command = match target {
            Target::Bot => {
                f.db.connection
                    .execute("UPDATE bots SET lifecycle='trashed'", [])
                    .unwrap();
                Command::PurgeBot { id, bot }
            }
            Target::Chat | Target::Room => {
                let source = Uuid::new_v4();
                let holder = LifecycleHolder {
                    request: source,
                    lifecycle: Lifecycle::Trashed,
                    completed_at_ms: 4,
                };
                let room = if matches!(target, Target::Room) {
                    f.db.connection.execute(
                        "INSERT INTO room_floor(thread,owner,workspace_id,updated_at_ms) VALUES (?1, 'owner', ?2, 3)",
                        params![thread.to_string(),workspace]
                    ).unwrap();
                    Some(RoomConfirmation {
                        revision: 2,
                        source,
                    })
                } else {
                    None
                };
                f.db.connection
                    .execute(
                        "UPDATE threads SET lifecycle='trashed',revision=2,lifecycle_holder=?1",
                        [serde_json::to_vec(&holder).unwrap()],
                    )
                    .unwrap();
                Command::PurgeThread {
                    id,
                    bot: room.is_none().then_some(bot),
                    thread,
                    room,
                }
            }
        };
        Self {
            db: f.db,
            worker,
            registered,
            admission,
            reservation,
            turn: delivery.turn,
            request: person::Request {
                owner: f.person.owner,
                sender: f.person.sender,
                command,
            },
            start: Instant::now(),
            pending: Pending::default(),
            stops: Cell::new(0),
        }
    }

    // Run the actual authenticated frame handler with a controlled clock.
    // Pump the actor at the first reply wait, without any sleeps or sockets.
    fn exchange(&mut self, pump: impl FnOnce(&mut Self)) -> Reply {
        let identity = worker::Bootstrap {
            launch_id: Uuid::new_v4(),
            root: Default::default(),
            segment: "test".into(),
            authority: "test".into(),
        };
        let mut wire = Cursor::new(vec![]);
        koru_ipc::frame::write_frame(
            &mut wire,
            WIRE_VERSION,
            &worker::Request {
                authority: identity.authority.clone(),
                command: worker::Command::Person(self.request.clone()),
            },
        )
        .unwrap();
        let reply_offset = wire.position();
        wire.set_position(0);
        let (actor, queue) = mpsc::sync_channel(1);
        let start = self.start;
        let pump = RefCell::new(Some(move |job| {
            self.pending.push(job);
            pump(self);
        }));
        super::super::exchange(
            &mut wire,
            &identity,
            actor,
            crate::launcher::Host::Local,
            || match queue.try_recv() {
                Ok(ActorCommand::Purge(job)) => {
                    pump.borrow_mut().take().unwrap()(job);
                    start + WAIT
                }
                Err(_) if pump.borrow().is_some() => start,
                Err(_) => start + WAIT,
                _ => panic!("purge bypassed retirement guard"),
            },
        );
        wire.set_position(reply_offset);
        let (version, reply) = koru_ipc::frame::read_frame(&mut wire).unwrap();
        assert_eq!(version, WIRE_VERSION);
        reply
    }

    fn poll(&mut self, elapsed: Duration) -> bool {
        self.pending.poll(
            &mut self.db,
            &self.admission,
            |bot| {
                assert_eq!(bot, self.worker.bot);
                self.registered.stop();
                self.stops.set(self.stops.get() + 1);
                Ok(())
            },
            || self.start + elapsed,
        )
    }

    fn park(&mut self) {
        assert!(self.poll(Duration::ZERO));
        assert!(self.pending.0[0].parked);
        assert!(self.db.connection.is_autocommit());
        self.admission.refresh_stops(&self.db).unwrap();
        let carrier::Reply::Work { starts, stops } = self.worker_call(carrier::Command::Poll)
        else {
            panic!("worker connection must remain open")
        };
        assert!(starts.is_empty());
        assert_eq!(stops, vec![self.reservation]);
        assert_eq!(self.stops.get(), 0);
    }

    fn worker_call(&mut self, command: carrier::Command) -> carrier::Reply {
        self.registered.call(command, |worker, command| {
            assert_eq!(worker, self.worker);
            carrier::handle(
                &mut self.db,
                &mut self.admission,
                &mut Default::default(),
                worker,
                command,
                5,
            )
        })
    }

    fn retire(&mut self) {
        let report = carrier::Command::Retired {
            reservation: self.reservation,
            turn: Some(self.turn),
            stats: Some(RunStats {
                usage: Some(koru_session_protocol::AgentUsage {
                    input_tokens: Some(25_000),
                    ..Default::default()
                }),
                active_ms: 12_000,
                ..Default::default()
            }),
        };
        assert!(matches!(self.worker_call(report), carrier::Reply::Done));
        assert_eq!(self.admission.occupied(), 0);
        assert_eq!(self.scalar("SELECT json_extract(CAST(details AS TEXT),'$.run_stats.usage.input_tokens') FROM turns"), 25_000);
    }

    fn scalar(&self, sql: &str) -> u64 {
        self.db.connection.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn receipt(&mut self) -> Result<serde_json::Value, Error> {
        let mut request = self.request.clone();
        request.command = Command::Read {
            query: person::Query::PurgeReceipt {
                purge: request.command.purge().unwrap(),
            },
        };
        person::handle(
            &mut self.db,
            &Default::default(),
            &mut Default::default(),
            request,
            6,
        )
        .map(|r| r.0)
    }
}

#[test]
fn expiry_in_queue_while_parked_or_on_final_wake_cannot_delete_later() {
    for target in TARGETS {
        for phase in 0..3 {
            let mut c = Case::new(target);
            let reply = c.exchange(|c| {
                if phase > 0 {
                    c.park();
                    assert!(!c.poll(WAIT - Duration::from_millis(1)));
                }
                if phase == 2 {
                    c.retire();
                    assert!(!c.poll(WAIT));
                }
            });
            assert!(matches!(reply, Reply::Refused(Error::TurnRunning)));
            if phase < 2 {
                c.retire();
            }
            // Even a late wake supplied with an earlier clock cannot win
            // once the connection handler has claimed expiry.
            assert!(!c.poll(Duration::ZERO));
            assert!(c.pending.0.is_empty());
            assert_eq!(
                c.scalar("SELECT count(*) FROM turns WHERE state='stopped'"),
                1
            );
            assert_eq!(c.scalar("SELECT count(*) FROM metrics_retained_turns"), 0);
            assert!(c.receipt().unwrap().is_null());
            assert_eq!(c.stops.get(), 0);
        }
    }
}

#[test]
fn retiring_before_deadline_commits_one_report_and_replays_without_a_stop() {
    for target in TARGETS {
        let mut c = Case::new(target);
        assert!(c.receipt().unwrap().is_null());
        let reply = c.exchange(|c| {
            c.park();
            c.retire();
            assert!(c.poll(WAIT - Duration::from_millis(1)));
        });
        let Reply::Person(result) = reply else {
            panic!("unexpected {reply:?}")
        };
        assert_eq!(result.0["replayed"], false);
        assert_eq!(c.scalar("SELECT count(*) FROM turns"), 0);
        assert_eq!(c.scalar("SELECT count(*) FROM metrics_retained_turns WHERE total_tokens=25000 AND surviving_thread IS NULL"), 1);
        let recovered = c.receipt().unwrap();
        assert_eq!(recovered["replayed"], true);
        assert_eq!(recovered["answer"], result.0["answer"]);
        let repeated = c.exchange(|c| assert!(!c.poll(Duration::ZERO)));
        assert!(matches!(repeated, Reply::Person(r) if r.0 == recovered));
        assert_eq!(c.scalar("SELECT count(*) FROM metrics_retained_turns"), 1);
        assert_eq!(c.stops.get(), usize::from(matches!(target, Target::Bot)));
        c.request.sender = "other".into();
        assert!(c.receipt().unwrap().is_null());
        c.request.sender = "person".into();
        match &mut c.request.command {
            Command::PurgeBot { bot, .. } => *bot = Uuid::new_v4(),
            Command::PurgeThread {
                room: Some(room), ..
            } => room.source = Uuid::new_v4(),
            Command::PurgeThread { thread, .. } => *thread = Uuid::new_v4(),
            _ => unreachable!(),
        }
        assert_eq!(c.receipt(), Err(Error::Conflict));
    }
}

#[test]
fn worker_death_unblocks_without_fabricating_usage() {
    for target in TARGETS {
        let mut c = Case::new(target);
        let reply = c.exchange(|c| {
            c.park();
            let Worker { bot, incarnation } = c.worker;
            super::super::record_worker_event(
                &mut c.db,
                &crate::launcher::Event::Ended { bot, incarnation },
            )
            .unwrap();
            c.admission.worker_ended(incarnation);
            assert!(c.poll(Duration::from_millis(1)));
        });
        assert!(matches!(reply, Reply::Person(_)));
        assert_eq!(
            c.scalar("SELECT count(*) FROM metrics_retained_turns WHERE total_tokens IS NULL"),
            1
        );
    }
}

#[test]
fn authority_and_trash_are_checked_before_parking_and_again_after_retirement() {
    for target in TARGETS {
        let mut c = Case::new(target);
        c.request.owner = "different".into();
        let denied = c.exchange(|c| assert!(!c.poll(Duration::ZERO)));
        assert!(matches!(denied, Reply::Refused(Error::NotAllowed)));
        c.request.owner = "owner".into();
        let reply = c.exchange(|c| {
            c.park();
            c.retire();
            let sql = match target {
                Target::Bot => "UPDATE bots SET lifecycle='active'",
                Target::Chat => "UPDATE threads SET lifecycle='active'",
                Target::Room => "UPDATE threads SET revision=revision+1",
            };
            c.db.connection.execute(sql, []).unwrap();
            assert!(!c.poll(Duration::from_millis(1)));
        });
        let error = if matches!(target, Target::Room) {
            Error::Conflict
        } else {
            Error::NotAllowed
        };
        assert!(matches!(reply, Reply::Refused(e) if e == error));
        assert_eq!(c.stops.get(), 0);
        assert_eq!(c.scalar("SELECT count(*) FROM turns"), 1);
        assert!(c.receipt().unwrap().is_null());
    }
}

#[test]
fn executing_is_never_reported_as_a_cancelled_wait() {
    let start = Instant::now();
    let budget = Budget {
        deadline: start + WAIT,
        phase: Mutex::new(Phase::Pending),
    };
    assert!(budget.check(&|| start, true) == Phase::Executing);
    let (_sender, answer) = mpsc::sync_channel(1);
    let reply = budget.wait(answer, &|| start + TIMEOUT);
    assert!(matches!(reply, Reply::Refused(Error::EngineUnavailable)));
}

#[test]
fn expiry_during_revalidation_wins_before_any_stop_or_delete() {
    for target in TARGETS {
        let mut c = Case::new(target);
        let result = c.exchange(|c| {
            c.park();
            c.retire();
            let checked = Cell::new(false);
            assert!(!c.pending.poll(
                &mut c.db,
                &c.admission,
                |_| panic!("deadline passed"),
                || if checked.replace(true) {
                    c.start + WAIT
                } else {
                    c.start
                },
            ));
        });
        assert!(matches!(result, Reply::Refused(Error::TurnRunning)));
        assert!(c.receipt().unwrap().is_null());
        assert_eq!(c.scalar("SELECT count(*) FROM turns"), 1);
        assert_eq!(c.scalar("SELECT count(*) FROM metrics_retained_turns"), 0);
    }
}

#[test]
fn failure_after_archiving_rolls_back_the_archive_and_receipt_with_the_delete() {
    for target in TARGETS {
        let mut c = Case::new(target);
        c.db.connection.execute_batch(
            "CREATE TEMP TRIGGER reject_delete BEFORE DELETE ON turns BEGIN SELECT RAISE(ABORT,'test'); END;"
        ).unwrap();
        let failed = c.exchange(|c| {
            c.park();
            c.retire();
            assert!(c.poll(Duration::from_millis(5)));
        });
        assert!(matches!(failed, Reply::Refused(Error::StorageUnavailable)));
        assert!(c.receipt().unwrap().is_null());
        assert_eq!(c.scalar("SELECT count(*) FROM turns"), 1);
        assert_eq!(c.scalar("SELECT count(*) FROM metrics_retained_turns"), 0);
        c.db.connection
            .execute_batch("DROP TRIGGER reject_delete")
            .unwrap();
        let retried = c.exchange(|c| assert!(c.poll(Duration::ZERO)));
        assert!(matches!(retried, Reply::Person(r) if r.0["replayed"] == false));
        assert_eq!(c.scalar("SELECT count(*) FROM turns"), 0);
        assert_eq!(
            c.scalar("SELECT count(*) FROM metrics_retained_turns WHERE total_tokens=25000"),
            1
        );
        c.db.prune_receipt_answers(i64::MAX).unwrap();
        assert_eq!(c.receipt(), Err(Error::Expired));
    }
}
