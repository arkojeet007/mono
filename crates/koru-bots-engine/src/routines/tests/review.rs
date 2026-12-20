// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::routines::review;

fn start(f: &mut Fixture, routine: &Routine) -> (Uuid, messages::Delivery) {
    let occurrence = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: routine.id,
                revision: routine.revision,
            },
            10,
        )
        .occurrence
        .unwrap();
    (occurrence.id, f.claim(routine, 11))
}

#[test]
fn attention_is_explicit_and_skip_preserves_the_exact_result() {
    let mut f = Fixture::new();
    let routine = f.create();
    for declaration in [Some(false), Some(true), None] {
        let (key, delivery) = start(&mut f, &routine);
        if let Some(needs_person) = declaration {
            let command = Uuid::new_v4();
            let a = review::declare(
                &mut f.db,
                delivery.turn,
                f.bot,
                command,
                key,
                needs_person,
                12,
            )
            .unwrap();
            assert_eq!(
                review::declare(
                    &mut f.db,
                    delivery.turn,
                    f.bot,
                    command,
                    key,
                    needs_person,
                    13
                )
                .unwrap(),
                a
            );
            assert!(
                review::declare(
                    &mut f.db,
                    delivery.turn,
                    f.bot,
                    command,
                    key,
                    !needs_person,
                    13
                )
                .is_err()
            );
        }
        let published = f.publish(&delivery, 14);
        assert!(f.db.publish_reply(&published, 15).unwrap().replayed);
        let page = f.db.routine_reviews(&f.who, f.bot, None).unwrap();
        assert_eq!(page.count, u64::from(declaration != Some(false)));
        let before = f.db.routine_review(&f.who, f.bot, key, 0).unwrap();
        assert!(!before.text.is_empty());
        if declaration != Some(false) {
            let command = Uuid::new_v4();
            let skipped =
                f.db.skip_routine_review(&f.who, command, f.bot, key, 16)
                    .unwrap();
            assert_eq!(skipped.answer.review.as_deref(), Some("skipped"));
            assert!(
                f.db.skip_routine_review(&f.who, command, f.bot, key, 17)
                    .unwrap()
                    .replayed
            );
            assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 0);
        }
        let after = f.db.routine_review(&f.who, f.bot, key, 0).unwrap();
        assert_eq!(before.text, after.text);
        assert_eq!(before.item.reply, after.item.reply);
        assert_eq!(before.item.card, after.item.card);
        assert!(f.history(&routine).iter().any(|v| v.id == key));
    }
}

#[test]
fn review_is_owner_and_bot_scoped_and_declarations_are_turn_scoped() {
    let mut f = Fixture::new();
    let routine = f.create();
    let (key, delivery) = start(&mut f, &routine);
    assert!(
        review::declare(
            &mut f.db,
            delivery.turn,
            Uuid::new_v4(),
            Uuid::new_v4(),
            key,
            false,
            12
        )
        .is_err()
    );
    assert!(
        review::declare(
            &mut f.db,
            delivery.turn,
            f.bot,
            Uuid::new_v4(),
            Uuid::new_v4(),
            false,
            12
        )
        .is_err()
    );
    f.publish(&delivery, 13);
    assert!(
        review::declare(
            &mut f.db,
            delivery.turn,
            f.bot,
            Uuid::new_v4(),
            key,
            false,
            14
        )
        .is_err()
    );
    let stranger = Person {
        owner: "other".into(),
        sender: "other".into(),
    };
    assert!(f.db.routine_reviews(&stranger, f.bot, None).is_err());
    assert!(f.db.routine_review(&stranger, f.bot, key, 0).is_err());
    assert!(
        f.db.skip_routine_review(&stranger, Uuid::new_v4(), f.bot, key, 15)
            .is_err()
    );
    assert!(f.db.routine_review(&f.who, Uuid::new_v4(), key, 0).is_err());
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 1);
}

#[test]
fn interrupted_turn_cannot_hide_a_replacement_result() {
    let mut f = Fixture::new();
    let routine = f.create();
    let (key, delivery) = start(&mut f, &routine);
    review::declare(
        &mut f.db,
        delivery.turn,
        f.bot,
        Uuid::new_v4(),
        key,
        false,
        12,
    )
    .unwrap();
    f.db.interrupt_turn(delivery.turn).unwrap();
    let replacement = f.claim(&routine, 14);
    assert_ne!(replacement.turn.id, delivery.turn.id);
    f.publish(&replacement, 15);
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 1);
    assert_eq!(
        f.db.routine_review(&f.who, f.bot, key, 0)
            .unwrap()
            .item
            .review
            .as_deref(),
        Some("pending")
    );
}

#[test]
fn pages_keep_total_count_and_equal_time_cursors_and_chunks_are_exact() {
    let mut f = Fixture::new();
    let routine = f.create();
    let body = "\"\n🦀".repeat(24_000);
    let mut ids = std::collections::HashSet::new();
    for _ in 0..19 {
        let (key, delivery) = start(&mut f, &routine);
        ids.insert(key);
        f.db.publish_reply(
            &messages::Publish {
                command: Uuid::new_v4(),
                turn: delivery.turn,
                body: body.clone(),
                outputs: vec![],
                stats: None,
            },
            20,
        )
        .unwrap();
    }
    let mut cursor = None;
    let mut visited = std::collections::HashSet::new();
    loop {
        let page = f.db.routine_reviews(&f.who, f.bot, cursor).unwrap();
        assert_eq!(page.count, 19);
        assert!(page.items.len() <= crate::limits::MAX_REVIEW_PAGE_ENTRIES);
        assert!(encode(&page).unwrap().len() <= crate::limits::MAX_PAGE_BYTES / 2);
        for item in page.items {
            assert!(visited.insert(item.occurrence));
        }
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(visited, ids);
    let key = *ids.iter().next().unwrap();
    let mut offset = 0;
    let mut full = String::new();
    loop {
        let chunk = f.db.routine_review(&f.who, f.bot, key, offset).unwrap();
        assert!(chunk.text.len() <= crate::limits::MAX_ROUTINE_RESULT_CHUNK_BYTES);
        assert!(encode(&chunk).unwrap().len() < crate::person::MAX_COMMAND_BYTES);
        full.push_str(&chunk.text);
        let Some(next) = chunk.next else {
            break;
        };
        assert!(next > offset);
        offset = next;
    }
    assert_eq!(full, body);
    assert!(f.db.routine_review(&f.who, f.bot, key, 3).is_err());
}

#[test]
fn v2_migration_preserves_history_without_pending_backfill() {
    use crate::database::SCHEMA;
    use koru_sqlite::Schema;
    let old = Schema {
        database: SCHEMA.database,
        understood: 2,
        migrations: &SCHEMA.migrations[..2],
    };
    let mut f = Fixture::with_db(
        Database::from_connection(koru_sqlite::open_in_memory(&old).unwrap()).unwrap(),
    );
    // Today's code reads v4's `deleted_at_ms` (2026-11-24), which its
    // migration adds only when missing: given here, as a database that
    // received it early, so the v2 rows are written by the code that reads them.
    f.db.connection
        .execute("ALTER TABLE routines ADD COLUMN deleted_at_ms INTEGER", [])
        .unwrap();
    // The same applies to v10's importance column.
    f.db.connection
        .execute(
            "ALTER TABLE routines ADD COLUMN importance TEXT NOT NULL DEFAULT 'normal'",
            [],
        )
        .unwrap();
    let routine = f.create();
    let occurrence = Uuid::new_v4();
    let reply = Uuid::new_v4();
    let card = Uuid::new_v4();
    let content = messages::Content {
        body: "Retained v2 result".into(),
        attachments: vec![],
        references: vec![],
        in_reply_to: None,
        deadline_ms: None,
        reply_to: messages::ReplyTo::Thread,
    };
    for (id, thread, kind) in [
        (reply, routine.thread, "words"),
        (card, f.main, "thread_reference"),
    ] {
        f.db.connection.execute("INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms) VALUES (?1,?2,1,?3,?4,?5,'published',10)",params![id.to_string(),thread.to_string(),f.bot.to_string(),kind,encode(&content).unwrap()]).unwrap();
    }
    f.db.connection.execute("INSERT INTO routine_occurrences(id,routine,definition_revision,occurrence_ms,manual,state,reply,card,recorded_at_ms,updated_at_ms) VALUES (?1,?2,1,10,1,'answered',?3,?4,10,10)",params![occurrence.to_string(),routine.id.to_string(),reply.to_string(),card.to_string()]).unwrap();
    let schema = Schema {
        database: SCHEMA.database,
        understood: 3,
        migrations: &SCHEMA.migrations[..3],
    };
    koru_sqlite::prepare(&schema, &mut f.db.connection).unwrap();
    let review: Option<String> =
        f.db.connection
            .query_row(
                "SELECT review FROM routine_occurrences WHERE id=?1",
                [occurrence.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(review, None);
    // Current readers include the assignment join introduced after v3.
    koru_sqlite::prepare(&SCHEMA, &mut f.db.connection).unwrap();
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 0);
    let result = f.db.routine_review(&f.who, f.bot, occurrence, 0).unwrap();
    assert_eq!(result.text, content.body);
    assert_eq!(result.item.review, None);
    assert_eq!(f.history(&routine)[0].reply, Some(reply));
    assert!(koru_sqlite::prepare(&old, &mut f.db.connection).is_err());
}

/// **OK settles a waiting result as handled** (2026-11-23): out of the
/// queue like Skip, but recorded as seen with nothing to do, and an OK
/// resent with the same command replays.
#[test]
fn ok_settles_a_result_as_handled() {
    let mut f = Fixture::new();
    let routine = f.create();
    let (key, delivery) = start(&mut f, &routine);
    let published = f.publish(&delivery, 14);
    assert!(f.db.publish_reply(&published, 15).unwrap().replayed);
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 1);
    let command = Uuid::new_v4();
    let done =
        f.db.settle_routine_review(&f.who, command, f.bot, key, true, 16)
            .unwrap();
    assert_eq!(done.answer.review.as_deref(), Some("handled"));
    assert!(
        f.db.settle_routine_review(&f.who, command, f.bot, key, true, 17)
            .unwrap()
            .replayed
    );
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 0);
}

/// **Clearing many at once** (2026-11-24): the queue counts what each
/// Routine left, shows one Routine's alone, and clears a Routine's — or
/// every Routine's — results through the newest the person counted.
#[test]
fn the_queue_counts_each_routine_and_clears_through_a_time() {
    let mut f = Fixture::new();
    let first = f.create();
    let second = f.create();
    let (older, delivery) = start(&mut f, &first);
    f.publish(&delivery, 14);
    let (newer, delivery) = start(&mut f, &first);
    f.publish(&delivery, 20);
    let (other, delivery) = start(&mut f, &second);
    f.publish(&delivery, 30);

    let page = f.db.routine_reviews(&f.who, f.bot, None).unwrap();
    assert_eq!(page.count, 3);
    let shares: Vec<_> = page
        .routines
        .iter()
        .map(|s| (s.routine, s.results, s.questions, s.newest_ms, s.enabled))
        .collect();
    assert_eq!(
        shares,
        vec![(first.id, 2, 0, 20, true), (second.id, 1, 0, 30, true)],
        "most waiting first"
    );

    // One Routine's alone; the menu still lists every Routine.
    let only =
        f.db.routine_reviews_of(&f.who, f.bot, None, Some(first.id))
            .unwrap();
    assert_eq!(only.count, 2);
    assert_eq!(only.items.len(), 2);
    assert!(only.items.iter().all(|item| item.routine == first.id));
    assert_eq!(only.routines.len(), 2);

    // Through 14: the result that came after stays, as does the other
    // Routine's. The same command again is a replay.
    let command = Uuid::new_v4();
    let cleared =
        f.db.clear_routine_reviews(&f.who, command, f.bot, Some(first.id), 14, 40)
            .unwrap();
    assert_eq!((cleared.answer, cleared.replayed), (1, false));
    let again =
        f.db.clear_routine_reviews(&f.who, command, f.bot, Some(first.id), 14, 41)
            .unwrap();
    assert_eq!((again.answer, again.replayed), (1, true));
    let review = |f: &Fixture, key| {
        f.db.routine_review(&f.who, f.bot, key, 0)
            .unwrap()
            .item
            .review
    };
    assert_eq!(review(&f, older).as_deref(), Some("skipped"));
    assert_eq!(review(&f, newer).as_deref(), Some("pending"));
    assert_eq!(review(&f, other).as_deref(), Some("pending"));
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 2);

    // Not the owner's: refused.
    let stranger = Person {
        owner: "other".into(),
        sender: "other".into(),
    };
    assert!(
        f.db.clear_routine_reviews(&stranger, Uuid::new_v4(), f.bot, None, 99, 42)
            .is_err()
    );

    // Every Routine's.
    let cleared =
        f.db.clear_routine_reviews(&f.who, Uuid::new_v4(), f.bot, None, 30, 43)
            .unwrap();
    assert_eq!(cleared.answer, 2);
    let page = f.db.routine_reviews(&f.who, f.bot, None).unwrap();
    assert_eq!(page.count, 0);
    assert!(page.routines.is_empty());
}

#[test]
fn review_queue_surfaces_between_bots_approvals_and_failed_starts() {
    let mut f = Fixture::new();
    let other_bot = Uuid::new_v4();
    let c = &f.db.connection;
    c.execute(
        "INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility,paused,lifecycle,revision,policy_revision,created_at_ms,updated_at_ms)
         SELECT ?1,owner,'Chief of Staff',settings,access,knowledge_pages,visibility,0,'active',1,1,1,1 FROM bots WHERE id=?2",
        params![other_bot.to_string(), f.bot.to_string()],
    )
    .unwrap();

    // 1. A between_bots thread with an open approval for f.bot.
    let approval_thread = Uuid::new_v4();
    let approval_turn = Uuid::new_v4();
    let question_id = Uuid::new_v4();
    c.execute(
        "INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES (?1,?2,'between_bots','','active')",
        params![approval_thread.to_string(), other_bot.to_string()],
    )
    .unwrap();
    c.execute(
        "INSERT INTO participants(thread,participant,kind) VALUES (?1,?2,'bot'),(?1,?3,'bot')",
        params![
            approval_thread.to_string(),
            other_bot.to_string(),
            f.bot.to_string()
        ],
    )
    .unwrap();
    c.execute(
        "INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms)
         VALUES (?1,?2,?3,x'7b7d','needs_you',1,x'7b7d',100)",
        params![
            approval_turn.to_string(),
            approval_thread.to_string(),
            f.bot.to_string()
        ],
    )
    .unwrap();
    let prompt = serde_json::to_vec(&serde_json::json!({
        "kind": "approval",
        "summary": "mcp__koru_run__message_bot",
        "choices": []
    }))
    .unwrap();
    c.execute(
        "INSERT INTO questions(id,turn,prompt,state) VALUES (?1,?2,?3,'open')",
        params![question_id.to_string(), approval_turn.to_string(), prompt],
    )
    .unwrap();

    // 2. A between_bots thread whose latest turn hit setup_failure="provider".
    let failed_thread = Uuid::new_v4();
    let failed_turn = Uuid::new_v4();
    c.execute(
        "INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES (?1,?2,'between_bots','','active')",
        params![failed_thread.to_string(), other_bot.to_string()],
    )
    .unwrap();
    c.execute(
        "INSERT INTO participants(thread,participant,kind) VALUES (?1,?2,'bot'),(?1,?3,'bot')",
        params![
            failed_thread.to_string(),
            other_bot.to_string(),
            f.bot.to_string()
        ],
    )
    .unwrap();
    c.execute(
        "INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms)
         VALUES (?1,?2,?3,x'7b7d','needs_you',1,?4,200)",
        params![
            failed_turn.to_string(),
            failed_thread.to_string(),
            f.bot.to_string(),
            br#"{"setup_failure":"provider"}"#.as_slice()
        ],
    )
    .unwrap();

    let page = f.db.routine_reviews(&f.who, f.bot, None).unwrap();
    assert_eq!(page.count, 2);
    assert_eq!(page.items.len(), 2);
    let q_item = page
        .items
        .iter()
        .find(|i| i.occurrence == question_id)
        .expect("approval item");
    assert!(q_item.assignment_origin.is_none());
    assert_eq!(q_item.review.as_deref(), Some("question"));
    assert!(q_item.routine.is_nil());
    let q = q_item.question.as_ref().unwrap();
    assert_eq!(q.thread, approval_thread);
    assert_eq!(q.peer.as_deref(), Some("Chief of Staff"));

    let f_item = page
        .items
        .iter()
        .find(|i| i.occurrence == failed_turn)
        .expect("failed start item");
    assert!(f_item.assignment_origin.is_none());
    assert_eq!(f_item.review.as_deref(), Some("failed_start"));
    assert!(f_item.routine.is_nil());
    let fs = f_item.failed_start.as_ref().unwrap();
    assert_eq!(fs.thread, failed_thread);
    assert_eq!(fs.reason, "provider");
    assert_eq!(fs.peer.as_deref(), Some("Chief of Staff"));

    // Filtering by a specific Routine excludes non-routine conversation items.
    let routine = f.create();
    let filtered =
        f.db.routine_reviews_of(&f.who, f.bot, None, Some(routine.id))
            .unwrap();
    assert_eq!(filtered.count, 0);
    assert!(filtered.items.is_empty());

    // Even a newer Routine result follows the blocked conversation items.
    let (key, delivery) = start(&mut f, &routine);
    f.publish(&delivery, 300);
    let combined = f.db.routine_reviews(&f.who, f.bot, None).unwrap();
    assert_eq!(combined.count, 3);
    assert_eq!(combined.items[0].occurrence, question_id);
    assert_eq!(combined.items[1].occurrence, failed_turn);
    assert_eq!(combined.items[2].occurrence, key);
    assert!(combined.items[2].assignment_origin.is_none());
}
