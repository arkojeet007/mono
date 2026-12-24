// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    authority::{Mint, Worker},
    person,
};
use koru_time_zone::SystemZone;
mod conversation;
mod review;
mod startup;
mod tools;

#[test]
fn history_projects_needs_you_only_for_the_exact_current_delivered_occurrence() {
    let mut f = Fixture::new();
    let row = f.create();
    let old = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: row.id,
                revision: 1,
            },
            10,
        )
        .occurrence
        .unwrap();
    let delivery = f.claim(&row, 11);
    f.publish(&delivery, 12);
    let current = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: row.id,
                revision: 1,
            },
            20,
        )
        .occurrence
        .unwrap();
    let delivery = f.claim(&row, 21);
    f.db.connection
        .execute(
            "UPDATE turns SET state='needs_you' WHERE id=?1",
            [delivery.turn.id.to_string()],
        )
        .unwrap();
    let history = f.history(&row);
    assert_eq!(
        history.iter().find(|o| o.id == old.id).unwrap().state,
        "answered"
    );
    assert_eq!(
        history.iter().find(|o| o.id == current.id).unwrap().state,
        "needs_you"
    );
    let stored: String =
        f.db.connection
            .query_row(
                "SELECT state FROM routine_occurrences WHERE id=?1",
                [current.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(stored, "running");
    f.db.connection
        .execute(
            "UPDATE turns SET state='running' WHERE id=?1",
            [delivery.turn.id.to_string()],
        )
        .unwrap();
    assert_eq!(
        f.history(&row)
            .iter()
            .find(|o| o.id == current.id)
            .unwrap()
            .state,
        "running"
    );
}

#[test]
fn deep_routine_history_retains_each_exact_reply_and_equal_time_cursor() {
    let mut f = Fixture::new();
    let row = f.create();
    let mut expected = std::collections::HashMap::new();
    for index in 0..19 {
        let result = f.change(
            Change::RunNow {
                bot: f.bot,
                routine: row.id,
                revision: 1,
            },
            10,
        );
        let occurrence = result.occurrence.unwrap();
        let delivery = f.claim(&row, 11);
        let body = format!("Historical reply {index}");
        f.db.publish_reply(
            &messages::Publish {
                command: Uuid::new_v4(),
                turn: delivery.turn,
                body: body.clone(),
                outputs: vec![],
                stats: None,
            },
            12,
        )
        .unwrap();
        expected.insert(occurrence.id, body);
    }
    let first = f.db.routine(&f.who, f.bot, row.id, None, 16).unwrap();
    assert_eq!(first.occurrences.len(), 16);
    let older = f.db.routine(&f.who, f.bot, row.id, first.next, 16).unwrap();
    assert_eq!(older.occurrences.len(), 3);
    let mut seen = std::collections::HashSet::new();
    for occurrence in first.occurrences.into_iter().chain(older.occurrences) {
        assert!(seen.insert(occurrence.id));
        let preview = occurrence.preview.unwrap();
        assert_eq!(Some(preview.message.as_uuid()), occurrence.reply);
        assert_eq!(preview.markdown, expected[&occurrence.id]);
    }
}

#[test]
fn human_message_in_routine_thread_precedes_an_older_scheduled_message() {
    let mut f = Fixture::new();
    let automatic = f.create();
    let human = f.create();
    f.change(
        Change::RunNow {
            bot: f.bot,
            routine: automatic.id,
            revision: 1,
        },
        10,
    );
    f.db.accept_message(
        &f.who,
        &messages::Envelope {
            mentions: Vec::new(),
            id: Uuid::new_v4(),
            to: f.bot,
            thread: Some(human.thread),
            body: "Please explain this Routine".into(),
            in_reply_to: None,
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: messages::ReplyTo::Thread,
        },
        11,
    )
    .unwrap();
    let mut admission = crate::capacity::Admission::new(1);
    let Some(crate::capacity::Decision::Start { reservation, .. }) =
        admission.next(&f.db, 12).unwrap()
    else {
        panic!("human work must admit")
    };
    assert_eq!(reservation.key.thread, human.thread);
}

#[test]
fn expired_queue_outside_settlement_page_does_not_skip_a_current_firing() {
    let mut f = Fixture::new();
    let mut rows = (0..33)
        .map(|_| {
            let row = f.create();
            f.enable(&row)
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|row| row.id);
    for _ in 0..3 {
        f.tick(60_000);
    }
    // Reverse the durable occurrence ordering relative to definition ordering.
    // The first settlement page cannot include the first due definitions.
    for (index, row) in rows.iter().enumerate() {
        let changed = f.db.connection
            .execute(
                "UPDATE routine_occurrences SET id=?1 WHERE routine=?2 AND occurrence_ms=60000 AND manual=0",
                params![
                    Uuid::from_u128((100 - index) as u128).to_string(),
                    row.id.to_string()
                ],
            )
            .unwrap();
        assert_eq!(
            changed, 1,
            "only the exact queued minute gets the synthetic ID"
        );
    }
    for _ in 0..3 {
        f.tick(180_000);
    }
    for row in rows {
        assert!(
            f.history(&row)
                .iter()
                .any(|entry| entry.occurrence_ms == 180_000 && entry.state == "queued")
        );
    }
}

pub(crate) struct Fixture {
    pub(crate) db: Database,
    pub(crate) who: Person,
    pub(crate) bot: Uuid,
    pub(crate) main: Uuid,
}
impl Fixture {
    pub(crate) fn new() -> Self {
        Self::with_db(Database::in_memory().unwrap())
    }
    fn with_db(db: Database) -> Self {
        let who = Person {
            owner: "owner".into(),
            sender: "person".into(),
        };
        Self::with_person(db, who)
    }
    pub(crate) fn with_person(mut db: Database, who: Person) -> Self {
        let bot = Uuid::new_v4();
        let home = koru_delegate_core::WorkspaceId::new();
        let definition = person::Definition {
            name: "Scout".into(),
            avatar: None,
            configuration: crate::configuration::Configuration {
                fresh_session: false,
                folder_since_ms: None,
                switched_at_ms: None,
                provider: "claude-acp".parse().unwrap(),
                selection: Default::default(),
                working_folder: None,
            },
            access: CapturedBotPolicy {
                workspace: home,
                destination: home,
                access: BotAccess::Workspace,
                selected_pages: Default::default(),
                connections: Default::default(),
            },
            role: None,
            knowledge: vec![],
            memory: None,
        };
        let reply = person::handle(
            &mut db,
            &Default::default(),
            &mut Default::default(),
            person::Request {
                profile: None,
                owner: who.owner.clone(),
                sender: who.sender.clone(),
                command: person::Command::Change {
                    id: Uuid::new_v4(),
                    action: person::Change::Create { bot, definition },
                },
            },
            0,
        )
        .unwrap();
        let created: Receipt<person::Bot> = serde_json::from_value(reply.0).unwrap();
        Self {
            db,
            who,
            bot,
            main: created.answer.main_thread,
        }
    }
    pub(crate) fn create(&mut self) -> Routine {
        // Most cases begin before their first due minute, not exactly on a
        // boundary. Creation is now enabled, so an inclusive boundary matters.
        self.create_at(1)
    }
    fn create_at(&mut self, now: i64) -> Routine {
        self.change(
            Change::Create {
                importance: Default::default(),
                bot: self.bot,
                expected_bot_revision: 1,
                name: "Briefing".into(),
                objective: "Summarize useful information".into(),
                recurrence: RecurrenceRule::zoned("* * * * *".parse().unwrap(), "UTC").unwrap(),
                documents: vec![],
                selection: None,
            },
            now,
        )
        .routine
    }
    pub(crate) fn change(&mut self, action: Change, now: i64) -> Changed {
        change(&mut self.db, &self.who, Uuid::new_v4(), &action, now)
            .unwrap()
            .answer
    }
    fn enable(&mut self, row: &Routine) -> Routine {
        self.change(
            Change::Enable {
                bot: self.bot,
                routine: row.id,
                revision: row.revision,
                enabled: true,
            },
            1,
        )
        .routine
    }
    fn tick(&mut self, now: i64) {
        self.db
            .evaluate_routines(now, &SystemZone::utc(), None)
            .unwrap();
    }
    fn history(&self, row: &Routine) -> Vec<Occurrence> {
        self.db
            .routine(&self.who, self.bot, row.id, None, 16)
            .unwrap()
            .occurrences
    }
    pub(crate) fn claim(&mut self, row: &Routine, now: i64) -> messages::Delivery {
        let delivery = self
            .db
            .claim_messages(
                self.bot,
                row.thread,
                Uuid::new_v4(),
                Uuid::new_v4(),
                messages::Resume::Rebuilt,
                128 * 1024,
                now,
            )
            .unwrap()
            .unwrap();
        self.db
            .delivery_accepted(delivery.turn, delivery.id)
            .unwrap();
        delivery
    }
    pub(crate) fn publish(&mut self, delivery: &messages::Delivery, now: i64) -> messages::Publish {
        let request = messages::Publish {
            command: Uuid::new_v4(),
            turn: delivery.turn,
            body: "Result".into(),
            outputs: vec![],
            stats: None,
        };
        self.db.publish_reply(&request, now).unwrap();
        request
    }
}

#[test]
fn created_on_separate_access_and_receipt_replay() {
    let mut f = Fixture::new();
    let row = f.create();
    assert!(row.enabled);
    assert_eq!(row.access.access, BotAccess::Default);
    f.tick(60_000);
    assert_eq!(f.history(&row).len(), 1);
    let command = Uuid::new_v4();
    let action = Change::Enable {
        bot: f.bot,
        routine: row.id,
        revision: 1,
        enabled: true,
    };
    let first = change(&mut f.db, &f.who, command, &action, 1).unwrap();
    assert!(
        !first.answer.first_enabled,
        "creation offers startup separately"
    );
    assert!(
        change(&mut f.db, &f.who, command, &action, 2)
            .unwrap()
            .replayed
    );
    let other = Person {
        owner: "other".into(),
        sender: "person".into(),
    };
    assert!(f.db.routines(&other, f.bot, None, 16).is_err());
    assert!(f.db.routine(&other, f.bot, row.id, None, 16).is_err());
}

#[test]
fn created_on_at_due_boundary_retains_the_miss_without_running_it_late() {
    let mut f = Fixture::new();
    let row = f.create_at(0);
    assert_eq!(row.next_due_ms, Some(0));
    f.tick(60_000);
    let history = f.history(&row);
    assert_eq!(history.len(), 2);
    assert!(history.iter().any(|entry| entry.occurrence_ms == 0
        && entry.state == "missed"
        && entry.message.is_none()));
    assert!(history.iter().any(|entry| entry.occurrence_ms == 60_000
        && entry.state == "queued"
        && entry.message.is_some()));
    f.tick(60_001);
    assert_eq!(
        f.history(&row).len(),
        2,
        "the boundary cannot duplicate either occurrence"
    );
}
#[test]
fn five_minute_restart_and_pause_preserve_the_two_claimed_occurrences() {
    // New York's 2026 changes. Recurrence resolves a wall time to its first
    // occurrence. After 01:55 EDT the next distinct minute is 02:00 EST.
    const STEP: i64 = 300_000;
    for (zone, boundary, repeated) in [
        ("UTC", STEP * 2, 0),
        ("America/New_York", 1_772_953_200_000, 0),
        ("America/New_York", 1_793_512_800_000, 3_600_000),
    ] {
        let mut f = Fixture::new();
        let setup = Uuid::new_v4();
        let create = Change::Create {
            bot: f.bot,
            expected_bot_revision: 1,
            name: "Briefing".into(),
            objective: "fetch the latest us news today".into(),
            importance: Default::default(),
            recurrence: RecurrenceRule::zoned("*/5 * * * *".parse().unwrap(), zone).unwrap(),
            documents: vec![],
            selection: None,
        };
        let first = boundary - STEP;
        let second = boundary + repeated;
        let row = change(&mut f.db, &f.who, setup, &create, first - STEP + 1)
            .unwrap()
            .answer
            .routine;
        assert_eq!(row.next_due_ms, Some(first));
        f.tick(first);
        let a = f.claim(&row, first + 1);
        f.publish(&a, first + 2);
        assert_eq!(f.db.routine_deadline().unwrap(), Some(second));
        if repeated > 0 {
            f.tick(boundary);
            assert_eq!(f.history(&row).len(), 1);
        }
        // Repeated startup scans at exactly the due minute.
        for _ in 0..2 {
            f.db.evaluate_routines(second, &SystemZone::utc(), Some(None))
                .unwrap();
        }
        let b = f.claim(&row, second + 1);
        assert_ne!(a.turn, b.turn);
        let pause = Change::Enable {
            bot: f.bot,
            routine: row.id,
            revision: row.revision,
            enabled: false,
        };
        let command = Uuid::new_v4();
        let paused = change(&mut f.db, &f.who, command, &pause, second + 2).unwrap();
        assert!(!paused.answer.routine.enabled);
        f.publish(&b, second + 3);
        assert!(
            change(&mut f.db, &f.who, command, &pause, second + 4)
                .unwrap()
                .replayed
        );
        assert!(
            change(&mut f.db, &f.who, setup, &create, second + 5)
                .unwrap()
                .replayed
        );
        f.tick(second + STEP);
        let history = f.history(&row);
        assert_eq!(history.len(), 2);
        assert!(
            history
                .iter()
                .all(|run| run.state == "answered" && run.reply.is_some())
        );
        assert_ne!(history[0].reply, history[1].reply);
        for at in [first, second] {
            assert!(history.iter().any(|run| run.occurrence_ms == at));
        }
        assert_eq!(f.db.routine_deadline().unwrap(), None);
    }
}

#[test]
fn three_due_routines_create_three_messages_and_cards_atomically() {
    let mut f = Fixture::new();
    let rows = (0..3)
        .map(|_| {
            let r = f.create();
            f.enable(&r)
        })
        .collect::<Vec<_>>();
    f.tick(60_000);
    for row in &rows {
        let delivery = f.claim(row, 60_001);
        let published = f.publish(&delivery, 60_002);
        assert!(f.db.publish_reply(&published, 60_003).unwrap().replayed);
        let history = f.history(row);
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].state, "answered");
        assert!(history[0].reply.is_some() && history[0].card.is_some());
    }
    assert_eq!(
        f.db.connection
            .query_row(
                "SELECT count(*) FROM messages WHERE thread=?1 AND kind='thread_reference'",
                [f.main.to_string()],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
        3
    );
}
/// **Each run is told when the previous one ran** (2026-11-25): none
/// before the first; the second names when the first started and answered.
#[test]
fn a_run_names_when_the_previous_run_started_and_finished() {
    let mut f = Fixture::new();
    let row = f.create();
    let row = f.enable(&row);
    let previous = |d: &messages::Delivery| {
        d.work
            .iter()
            .find_map(|m| {
                m.content
                    .references
                    .iter()
                    .find(|r| r.get("routine").is_some())
                    .cloned()
            })
            .expect("the run's own reference")["previous_run"]
            .clone()
    };
    f.tick(60_000);
    let first = f.claim(&row, 60_001);
    assert!(previous(&first).is_null(), "nothing ran before the first");
    f.publish(&first, 95_000);
    f.tick(120_000);
    let second = f.claim(&row, 120_001);
    assert_eq!(
        previous(&second),
        serde_json::json!({"started_at":"1970-01-01T00:01:00Z","finished_at":"1970-01-01T00:01:35Z"})
    );
}

#[test]
fn every_firing_gets_a_card_in_same_routine_thread() {
    let mut f = Fixture::new();
    let row = f.create();
    let row = f.enable(&row);
    for now in [60_000, 120_000] {
        f.tick(now);
        let d = f.claim(&row, now + 1);
        f.publish(&d, now + 2);
    }
    let history = f.history(&row);
    assert_eq!(history.len(), 2);
    assert_ne!(history[0].card, history[1].card);
}
#[test]
fn capacity_deadline_is_exclusive_and_never_catches_up() {
    let mut f = Fixture::new();
    let row = f.create();
    let row = f.enable(&row);
    f.tick(60_000);
    assert!(
        f.db.claim_messages(
            f.bot,
            row.thread,
            Uuid::new_v4(),
            Uuid::new_v4(),
            messages::Resume::Rebuilt,
            128 * 1024,
            120_000
        )
        .unwrap()
        .is_none()
    );
    f.tick(180_001);
    let history = f.history(&row);
    assert_eq!(
        history
            .iter()
            .filter(|r| r.occurrence_ms == 60_000 && r.state == "missed")
            .count(),
        1
    );
    // Only the currently due minute may be queued, never the old occurrence.
    assert!(
        history
            .iter()
            .all(|r| r.state != "queued" || r.occurrence_ms == 180_000)
    );
}
#[test]
fn restart_sleep_and_clock_rollback_do_not_duplicate_occurrences() {
    let mut f = Fixture::new();
    let row = f.create();
    let row = f.enable(&row);
    f.tick(60_000);
    f.db.evaluate_routines(60_002, &SystemZone::utc(), Some(None))
        .unwrap();
    assert_eq!(f.history(&row).len(), 1);
    f.db.evaluate_routines(1, &SystemZone::utc(), Some(None))
        .unwrap();
    f.tick(60_000);
    assert_eq!(f.history(&row).len(), 1);
    f.db.evaluate_routines(31 * 24 * 60 * 60_000 + 1, &SystemZone::utc(), Some(None))
        .unwrap();
    assert!(f.history(&row).len() <= 3);
}
#[test]
fn busy_routine_is_skipped_but_other_routine_is_admitted() {
    let mut f = Fixture::new();
    let a = f.create();
    let a = f.enable(&a);
    let b = f.create();
    let b = f.enable(&b);
    f.tick(60_000);
    let running = f.claim(&a, 60_001);
    let other = f.claim(&b, 60_001);
    f.publish(&other, 60_002);
    f.tick(120_000);
    assert!(
        f.history(&a)
            .iter()
            .any(|r| r.occurrence_ms == 120_000 && r.state == "skipped")
    );
    assert!(
        f.history(&b)
            .iter()
            .any(|r| r.occurrence_ms == 120_000 && r.state == "queued")
    );
    f.publish(&running, 120_002);
}
#[test]
fn run_now_does_not_enable_or_share_scheduled_deadline() {
    let mut f = Fixture::new();
    let row = f.create();
    let row = f
        .change(
            Change::Enable {
                bot: f.bot,
                routine: row.id,
                revision: row.revision,
                enabled: false,
            },
            1,
        )
        .routine;
    let command = Uuid::new_v4();
    let action = Change::RunNow {
        bot: f.bot,
        routine: row.id,
        revision: row.revision,
    };
    let first = change(&mut f.db, &f.who, command, &action, 12).unwrap();
    assert!(!first.answer.routine.enabled);
    assert!(first.answer.occurrence.as_ref().unwrap().manual);
    assert!(
        change(&mut f.db, &f.who, command, &action, 13)
            .unwrap()
            .replayed
    );
    f.tick(600_000);
    assert_eq!(f.history(&row)[0].state, "queued");
    let d = f.claim(&row, 600_001);
    f.publish(&d, 600_002);
    assert_eq!(f.history(&row).len(), 1);
}
#[test]
fn pause_cancels_only_unclaimed_work_and_preserves_running_reply() {
    let mut f = Fixture::new();
    let a = f.create();
    let a = f.enable(&a);
    let b = f.create();
    let b = f.enable(&b);
    f.tick(60_000);
    let d = f.claim(&a, 60_001);
    for row in [&a, &b] {
        f.change(
            Change::Enable {
                bot: f.bot,
                routine: row.id,
                revision: row.revision,
                enabled: false,
            },
            60_002,
        );
    }
    assert_eq!(f.history(&b)[0].state, "cancelled");
    assert_eq!(f.history(&a)[0].state, "running");
    f.publish(&d, 60_003);
    assert_eq!(f.history(&a)[0].state, "answered");
}
#[test]
fn routine_policy_captures_session_and_turn_and_narrows_next_call() {
    let mut f = Fixture::new();
    let row = f.create();
    let mut initial = row.access.clone();
    initial
        .selected_pages
        .insert(koru_delegate_core::DocumentId::new());
    let row = f
        .change(
            Change::Access {
                bot: f.bot,
                routine: row.id,
                revision: 1,
                access: initial,
            },
            1,
        )
        .routine;
    f.change(
        Change::RunNow {
            bot: f.bot,
            routine: row.id,
            revision: 1,
        },
        10,
    );
    let worker = Worker {
        bot: f.bot,
        incarnation: Uuid::new_v4(),
    };
    f.db.connection
        .execute(
            "INSERT INTO workers VALUES (?1,?2,0,0)",
            params![f.bot.to_string(), worker.incarnation.to_string()],
        )
        .unwrap();
    let issued =
        f.db.mint_session(
            worker,
            Mint {
                command: Uuid::new_v4(),
                thread: row.thread,
                predecessor: None,
            },
            11,
        )
        .unwrap();
    let secret = issued.secret.unwrap();
    let captured: CapturedBotPolicy =
        serde_json::from_value(f.db.session_catalog_grant(worker, &secret).unwrap()).unwrap();
    assert_eq!(captured, row.access);
    let delivery =
        f.db.claim_session_messages(
            worker,
            issued.session,
            messages::Resume::Rebuilt,
            128 * 1024,
            12,
        )
        .unwrap()
        .unwrap();
    let call =
        crate::authority::Call::parse(Uuid::new_v4(), "read_document".into(), b"{}").unwrap();
    let binding =
        f.db.bind_call(worker, &secret, &call, Uuid::new_v4(), 13)
            .unwrap();
    let resolved =
        f.db.resolve_descriptor(&secret, binding.id, call.descriptor())
            .unwrap();
    assert_eq!(
        resolved.captured_grant,
        serde_json::to_value(&row.access).unwrap()
    );
    let mut access = row.access.clone();
    access.selected_pages.clear();
    f.change(
        Change::Access {
            bot: f.bot,
            routine: row.id,
            revision: row.grant_revision,
            access: access.clone(),
        },
        14,
    );
    let resolved =
        f.db.resolve_descriptor(&secret, binding.id, call.descriptor())
            .unwrap();
    assert_eq!(
        resolved.current_grant,
        serde_json::to_value(&access).unwrap()
    );
    assert_ne!(resolved.current_grant, resolved.captured_grant);
    assert_eq!(resolved.binding.turn, delivery.turn);
}
#[test]
fn invited_bot_uses_its_policy_and_missing_owner_routine_is_refused() {
    let mut f = Fixture::new();
    let row = f.create();
    let guest = Uuid::new_v4();
    f.db.connection.execute("INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility) SELECT ?1,owner,'guest',settings,access,knowledge_pages,visibility FROM bots WHERE id=?2",params![guest.to_string(),f.bot.to_string()]).unwrap();
    f.db.connection
        .execute(
            "INSERT INTO participants(thread,participant,kind) VALUES (?1,?2,'bot')",
            params![row.thread.to_string(), guest.to_string()],
        )
        .unwrap();
    let guest_grant: CapturedBotPolicy =
        decode(&grant(&f.db.connection, guest, row.thread).unwrap()).unwrap();
    assert_eq!(guest_grant.access, BotAccess::Workspace);
    f.db.connection
        .execute("DELETE FROM routines WHERE id=?1", [row.id.to_string()])
        .unwrap();
    assert!(grant(&f.db.connection, f.bot, row.thread).is_err());
}
#[test]
fn failed_publication_rolls_back_card_and_occurrence() {
    let mut f = Fixture::new();
    let row = f.create();
    f.change(
        Change::RunNow {
            bot: f.bot,
            routine: row.id,
            revision: 1,
        },
        10,
    );
    let delivery = f.claim(&row, 11);
    f.db.connection.execute_batch("CREATE TEMP TRIGGER refuse_card BEFORE INSERT ON messages WHEN NEW.kind='thread_reference' BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    let request = messages::Publish {
        command: Uuid::new_v4(),
        turn: delivery.turn,
        body: "Result".into(),
        outputs: vec![],
        stats: None,
    };
    assert!(f.db.publish_reply(&request, 12).is_err());
    assert!(f.history(&row)[0].card.is_none());
    assert_eq!(f.history(&row)[0].state, "running");
    f.db.connection
        .execute_batch("DROP TRIGGER refuse_card;")
        .unwrap();
    f.db.publish_reply(&request, 13).unwrap();
    assert!(f.history(&row)[0].card.is_some());
}

#[test]
fn routine_access_cannot_change_output_workspace_or_home() {
    let mut f = Fixture::new();
    let row = f.create();
    let mut access = row.access.clone();
    access.destination = koru_delegate_core::WorkspaceId::new();
    assert!(
        change(
            &mut f.db,
            &f.who,
            Uuid::new_v4(),
            &Change::Access {
                bot: f.bot,
                routine: row.id,
                revision: 1,
                access: access.clone()
            },
            10
        )
        .is_err()
    );
    access.workspace = access.destination;
    assert!(
        change(
            &mut f.db,
            &f.who,
            Uuid::new_v4(),
            &Change::Access {
                bot: f.bot,
                routine: row.id,
                revision: 1,
                access
            },
            10
        )
        .is_err()
    );
}

#[test]
fn normal_admission_starts_three_routines_and_prioritizes_human_work() {
    use crate::capacity::{Admission, Decision};
    let mut f = Fixture::new();
    let rows = (0..3)
        .map(|_| {
            let row = f.create();
            f.enable(&row)
        })
        .collect::<Vec<_>>();
    f.tick(60_000);
    let mut admission = Admission::new(3);
    let mut threads = std::collections::BTreeSet::new();
    for _ in 0..3 {
        let Some(Decision::Start { reservation, .. }) = admission.next(&f.db, 60_001).unwrap()
        else {
            panic!("three independent routine threads must admit together")
        };
        threads.insert(reservation.key.thread);
    }
    assert_eq!(threads, rows.iter().map(|row| row.thread).collect());
    let mut admission = Admission::new(1);
    f.db.accept_message(
        &f.who,
        &messages::Envelope {
            mentions: Vec::new(),
            id: Uuid::new_v4(),
            to: f.bot,
            thread: Some(f.main),
            in_reply_to: None,
            body: "Person first".into(),
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: Default::default(),
        },
        60_002,
    )
    .unwrap();
    let Some(Decision::Start { reservation, .. }) = admission.next(&f.db, 60_003).unwrap() else {
        panic!()
    };
    assert_eq!(reservation.key.thread, f.main);
    assert!(admission.next(&f.db, 60_003).unwrap().is_none());
}

#[test]
fn cards_name_the_exact_occurrence_and_its_own_reply() {
    let mut f = Fixture::new();
    let row = f.create();
    let row = f.enable(&row);
    for now in [60_000, 120_000] {
        f.tick(now);
        let d = f.claim(&row, now + 1);
        f.publish(&d, now + 2);
    }
    let response = person::handle(
        &mut f.db,
        &Default::default(),
        &mut Default::default(),
        person::Request {
            profile: None,
            owner: f.who.owner.clone(),
            sender: f.who.sender.clone(),
            command: person::Command::Read {
                query: person::Query::Cards {
                    thread: f.main,
                    after: None,
                },
            },
        },
        120_003,
    )
    .unwrap();
    let items = response.0["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for item in items {
        let fact = &item["routine"];
        assert_eq!(fact["routine"], row.id.to_string());
        assert_eq!(fact["preview"]["markdown"], "Result");
        let found = f
            .history(&row)
            .into_iter()
            .find(|entry| serde_json::json!(entry.id) == fact["occurrence"])
            .unwrap();
        assert_eq!(serde_json::json!(found.reply), fact["reply"]);
    }
}

fn turn_state(f: &Fixture, turn: Uuid) -> String {
    f.db.connection
        .query_row(
            "SELECT state FROM turns WHERE id=?1",
            [turn.to_string()],
            |r| r.get(0),
        )
        .unwrap()
}

fn park_for_retry(f: &Fixture, turn: Uuid) {
    // What a build before `fail_setup` left: the run parked for a Retry.
    f.db.connection
        .execute(
            "UPDATE turns SET state='needs_you',details=CAST(json_set(CAST(details AS TEXT),'$.setup_failure','provider') AS BLOB) WHERE id=?1",
            [turn.to_string()],
        )
        .unwrap();
}

#[test]
fn a_run_that_could_not_start_fails_and_the_next_firing_runs() {
    let mut f = Fixture::new();
    let a = f.create();
    let a = f.enable(&a);
    f.tick(60_000);
    let parked = f.claim(&a, 60_001);
    park_for_retry(&f, parked.turn.id);
    f.tick(120_000);
    let history = f.history(&a);
    assert!(
        history.iter().any(|r| r.occurrence_ms == 60_000
            && r.state == "failed"
            && r.reason.as_deref() == Some("provider")),
        "the run that could not start is a failed run"
    );
    assert!(
        history
            .iter()
            .any(|r| r.occurrence_ms == 120_000 && r.state == "queued"),
        "the next firing is not skipped behind it"
    );
    assert_eq!(turn_state(&f, parked.turn.id), "stopped");
    let next = f.claim(&a, 120_001);
    f.publish(&next, 120_002);
    assert!(
        f.history(&a)
            .iter()
            .any(|r| r.occurrence_ms == 120_000 && r.state == "answered")
    );
}

#[test]
fn three_scheduled_firings_can_fail_in_a_single_startup_attempt() {
    let mut f = Fixture::new();
    let row = f.create();
    // The scheduler's bounded settlement pass has yet to visit the two
    // previous scheduled minutes. Both still have outstanding obligations.
    for minute in [60_000, 120_000, 180_000] {
        schedule::enqueue(&f.db.connection, &row, minute, false, minute, None).unwrap();
    }
    let worker = Worker {
        bot: f.bot,
        incarnation: Uuid::new_v4(),
    };
    f.db.connection
        .execute(
            "INSERT INTO workers VALUES (?1,?2,0,0)",
            params![f.bot.to_string(), worker.incarnation.to_string()],
        )
        .unwrap();
    let assignment = Uuid::new_v4();
    for _ in 0..2 {
        f.db.setup_failure_at_launch(
            worker,
            assignment,
            row.thread,
            None,
            crate::configuration::SetupFailure::Provider,
            180_001,
            Some(&crate::carrier::LaunchProvenance {
                provider: "codex".into(),
                account: crate::carrier::LaunchAccount::SystemDefault,
            }),
        )
        .unwrap();
    }
    let history = f.history(&row);
    assert_eq!(history.len(), 3);
    assert!(
        history
            .iter()
            .all(|r| r.state == "failed" && r.reason.as_deref() == Some("provider"))
    );
    let (count, details): (u64, Vec<u8>) =
        f.db.connection
            .query_row(
                "SELECT COUNT(*),details FROM turns WHERE thread=?1 AND state='stopped'",
                [row.thread.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
    assert_eq!(count, 1);
    let saved = serde_json::from_slice::<serde_json::Value>(&details).unwrap();
    assert_eq!(saved["routine"], row.id.to_string());
    assert_eq!(saved["routine_manual"], false);
    assert_eq!(saved["account"]["kind"], "system_default");
    assert!(saved["run_stats"].is_null());

    // Legacy history only has a generic reason. Recover the matching
    // launch failure without borrowing a different firing's cause.
    f.db.connection
        .execute(
            "UPDATE routine_occurrences SET reason='setup',
         updated_at_ms=CASE WHEN occurrence_ms=60000 THEN 60001 ELSE updated_at_ms END",
            [],
        )
        .unwrap();
    for run in f.history(&row) {
        let expected = if run.occurrence_ms == 60_000 {
            "setup"
        } else {
            "provider"
        };
        assert_eq!(run.reason.as_deref(), Some(expected));
    }
}

#[test]
fn only_an_actual_failed_firing_stamps_a_setup_failure_with_its_routine() {
    for manual in [false, true] {
        let mut f = Fixture::new();
        let row = f.create();
        schedule::enqueue(&f.db.connection, &row, 60_000, manual, 60_000, None).unwrap();
        let turn = f.claim(&row, 60_001).turn.id;
        park_for_retry(&f, turn);
        let settle = || {
            schedule::fail_setup(&f.db.connection, row.thread, &turn.to_string(), 60_002).unwrap();
            let details: Vec<u8> =
                f.db.connection
                    .query_row(
                        "SELECT details FROM turns WHERE id=?1",
                        [turn.to_string()],
                        |r| r.get(0),
                    )
                    .unwrap();
            serde_json::from_slice::<serde_json::Value>(&details).unwrap()
        };
        let details = settle();
        assert_eq!(details["routine"], row.id.to_string());
        assert_eq!(details["routine_manual"], manual);
        assert_eq!(details["setup_failure"], "provider");
        // The same thread and failure with no eligible occurrence must
        // remain unlinked instead of manufacturing another Routine attempt.
        park_for_retry(&f, turn);
        f.db.connection.execute(
            "UPDATE turns SET details=CAST(json_remove(CAST(details AS TEXT),'$.routine','$.routine_manual') AS BLOB)",
            [],
        ).unwrap();
        let unlinked = settle();
        assert!(unlinked["routine"].is_null());
        assert!(unlinked["routine_manual"].is_null());
    }
}

#[test]
fn a_person_waiting_in_the_routine_thread_keeps_the_retry() {
    let mut f = Fixture::new();
    let a = f.create();
    let a = f.enable(&a);
    f.tick(60_000);
    let parked = f.claim(&a, 60_001);
    f.db.accept_message(
        &f.who,
        &messages::Envelope {
            mentions: Vec::new(),
            id: Uuid::new_v4(),
            to: f.bot,
            thread: Some(a.thread),
            body: "Why did this fail?".into(),
            in_reply_to: None,
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: messages::ReplyTo::Thread,
        },
        60_002,
    )
    .unwrap();
    park_for_retry(&f, parked.turn.id);
    assert!(
        !schedule::fail_setup(
            &f.db.connection,
            a.thread,
            &parked.turn.id.to_string(),
            60_003
        )
        .unwrap()
    );
    assert_eq!(turn_state(&f, parked.turn.id), "needs_you");
}

/// **A deleted Routine is gone** (2026-11-24: "Add support for deleting
/// routines"): out of the list, refused by every change and by its detail,
/// never due again; what waited to start is cancelled, a run under way
/// still finishes, and a retry of the delete answers as it did.
#[test]
fn a_deleted_routine_leaves_the_list_and_never_runs_again() {
    let mut f = Fixture::new();
    let a = f.create();
    let b = f.create();
    f.tick(60_000);
    let running = f.claim(&a, 60_001);
    let delete = |row: &Routine| Change::Delete {
        bot: f.bot,
        routine: row.id,
        revision: row.revision,
    };
    let command = Uuid::new_v4();
    let gone = change(&mut f.db, &f.who, command, &delete(&a), 60_002).unwrap();
    assert!(!gone.replayed);
    assert!(!gone.answer.routine.enabled);
    assert_eq!(gone.answer.routine.next_due_ms, None);
    let again = change(&mut f.db, &f.who, command, &delete(&a), 60_003).unwrap();
    assert!(again.replayed, "a retry finds its first answer");

    let listed: Vec<Uuid> =
        f.db.routines(&f.who, f.bot, None, 16)
            .unwrap()
            .items
            .into_iter()
            .map(|row| row.id)
            .collect();
    assert_eq!(listed, vec![b.id], "out of the list");
    assert!(
        f.db.routine(&f.who, f.bot, a.id, None, 16).is_err(),
        "no detail"
    );
    for refused in [
        Change::Enable {
            bot: f.bot,
            routine: a.id,
            revision: gone.answer.routine.revision,
            enabled: true,
        },
        Change::RunNow {
            bot: f.bot,
            routine: a.id,
            revision: gone.answer.routine.revision,
        },
        delete(&gone.answer.routine),
    ] {
        assert!(
            change(&mut f.db, &f.who, Uuid::new_v4(), &refused, 60_004).is_err(),
            "a deleted Routine takes no change"
        );
    }

    // The run under way finishes, and keeps its reply.
    f.publish(&running, 60_005);
    let state: String = f
        .db
        .connection
        .query_row(
            "SELECT state FROM routine_occurrences WHERE routine=?1 ORDER BY occurrence_ms DESC LIMIT 1",
            [a.id.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "answered");
    // Never due again; the other Routine still is.
    f.tick(10 * 60_000);
    let later: i64 =
        f.db.connection
            .query_row(
                "SELECT COUNT(*) FROM routine_occurrences WHERE routine=?1",
                [a.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(later, 1, "no run after the delete");
    assert!(f.history(&b).len() > 1);
}

/// **A run's history says what it took and spent** (2026-11-26): from its
/// turn starting to its answer, and what its worker measured, every
/// counter as the agent gave it.
#[test]
fn a_runs_history_says_what_it_took_and_spent() {
    let mut f = Fixture::new();
    let row = f.create();
    let occurrence = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: row.id,
                revision: row.revision,
            },
            1_000,
        )
        .occurrence
        .unwrap();
    let delivery = f.claim(&row, 2_000);
    let request = messages::Publish {
        command: Uuid::new_v4(),
        turn: delivery.turn,
        body: "Result".into(),
        outputs: vec![],
        stats: Some(messages::RunStats {
            active_ms: 61_000,
            usage: Some(koru_session_protocol::AgentUsage {
                input_tokens: Some(1_200),
                output_tokens: Some(340),
                cached_input_tokens: Some(9_000),
                cached_input: koru_session_protocol::CachedInputRelationship::Separate,
                cache_write_tokens: Some(500),
                ..Default::default()
            }),
            tools: vec![messages::ToolTime {
                label: "Read the sheet".into(),
                kind: "mcp_tool".into(),
                ms: 4_000,
                succeeded: true,
                ..Default::default()
            }],
            tools_more: 0,
            requested_model: Some("model-asked".into()),
            context_usage: None,
        }),
    };
    f.db.publish_reply(&request, 65_000).unwrap();
    let run = f
        .history(&row)
        .into_iter()
        .find(|item| item.id == occurrence.id)
        .and_then(|item| item.run)
        .expect("a report");
    assert!(run.took_ms.is_some());
    assert_eq!(run.active_ms, Some(61_000));
    let tokens = run.tokens.clone().unwrap();
    assert_eq!(tokens.input, Some(1_200));
    assert_eq!(tokens.cache_read, Some(9_000));
    assert_eq!(tokens.cache_read_in_input, Some(false));
    assert_eq!(tokens.cache_write, Some(500));
    assert_eq!(tokens.reasoning, None);
    assert_eq!(run.tools.len(), 1);
    // **The run's details** (2026-12-03): when it ran and what it asked for,
    // and the review's first chunk carries all of it.
    assert_eq!(run.requested_model.as_deref(), Some("model-asked"));
    assert!(run.started_at_ms.is_some_and(|at| at <= 65_000));
    assert_eq!(run.answered_at_ms, Some(65_000));
    let detail =
        crate::routines::review::detail(&f.db.connection, f.bot, occurrence.id, 0).unwrap();
    assert_eq!(detail.run.as_ref(), Some(&run));
}

#[test]
fn daily_routine_survives_four_minute_queue_wait_and_expires_at_fifteen_minutes() {
    let mut f = Fixture::new();
    // 2026-01-01 08:59:00 UTC -> 09:00:00 UTC is 1767258000_000 ms.
    let nine_am: i64 = chrono::DateTime::parse_from_rfc3339("2026-01-01T09:00:00Z")
        .unwrap()
        .timestamp_millis();
    let row = f
        .change(
            Change::Create {
                importance: Default::default(),
                bot: f.bot,
                expected_bot_revision: 1,
                name: "Daily briefing".into(),
                objective: "Summarize morning metrics".into(),
                recurrence: RecurrenceRule::zoned("0 9 * * *".parse().unwrap(), "UTC").unwrap(),
                documents: vec![],
                selection: None,
            },
            nine_am - 60_000,
        )
        .routine;
    let row = f.enable(&row);
    f.tick(nine_am);

    // Waiting 4 minutes behind work slots must NOT expire a daily routine.
    f.tick(nine_am + 4 * 60_000);
    let history = f.history(&row);
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].state, "queued");

    let delivery = f.claim(&row, nine_am + 4 * 60_000 + 500);
    f.publish(&delivery, nine_am + 4 * 60_000 + 2_000);
    assert_eq!(f.history(&row)[0].state, "answered");

    // Next day's firing waiting unclaimed for 15 minutes expires as capacity miss.
    let next_day = nine_am + 24 * 60 * 60 * 1_000;
    f.tick(next_day);
    f.tick(next_day + 14 * 60_000);
    assert_eq!(f.history(&row)[0].state, "queued");
    f.tick(next_day + 15 * 60_000);
    assert_eq!(f.history(&row)[0].state, "missed");
    assert_eq!(f.history(&row)[0].reason.as_deref(), Some("capacity"));
}

#[test]
fn five_minute_routine_expires_before_next_firing_instead_of_fifteen_minutes() {
    let mut f = Fixture::new();
    let nine_am: i64 = chrono::DateTime::parse_from_rfc3339("2026-01-01T09:00:00Z")
        .unwrap()
        .timestamp_millis();
    let row = f
        .change(
            Change::Create {
                importance: Default::default(),
                bot: f.bot,
                expected_bot_revision: 1,
                name: "Pulse check".into(),
                objective: "Check queue depth".into(),
                recurrence: RecurrenceRule::zoned("*/5 * * * *".parse().unwrap(), "UTC").unwrap(),
                documents: vec![],
                selection: None,
            },
            nine_am - 60_000,
        )
        .routine;
    let row = f.enable(&row);
    f.tick(nine_am);

    // Still alive at +4 minutes.
    f.tick(nine_am + 4 * 60_000);
    assert_eq!(f.history(&row)[0].state, "queued");

    // At +5 minutes (the next firing), the 09:00 firing expires so 09:05 can enqueue.
    f.tick(nine_am + 5 * 60_000);
    let history = f.history(&row);
    let first = history
        .iter()
        .find(|o| o.occurrence_ms == nine_am)
        .expect("09:00 occurrence");
    let second = history
        .iter()
        .find(|o| o.occurrence_ms == nine_am + 5 * 60_000)
        .expect("09:05 occurrence");
    assert_eq!(first.state, "missed");
    assert_eq!(first.reason.as_deref(), Some("capacity"));
    assert_eq!(second.state, "queued");
}
