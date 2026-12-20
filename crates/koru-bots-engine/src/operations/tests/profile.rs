// SPDX-License-Identifier: MPL-2.0
use super::*;
use serde_json::json;

#[test]
fn preparation_formats_and_marks_are_disjoint() {
    let mut f = Fixture::new();
    let original = f.leased();
    let mut intent = Immutable {
        prepared: original.prepared.clone(),
        recorded_call: original.recorded_call,
        store: original.store,
        output: original.output,
    };
    let old = encode(&intent).unwrap();
    assert!(!std::str::from_utf8(&old).unwrap().contains("directed"));
    assert!(understands_intent(&old));
    let key = original.key;
    let mark = key.mark(PageEdit::Restore);
    for other in [
        Key {
            scope: Uuid::new_v4().to_string(),
            ..key.clone()
        },
        Key {
            operation: Uuid::new_v4(),
            ..key.clone()
        },
        Key {
            bot: Uuid::new_v4(),
            ..key.clone()
        },
        Key {
            thread: Uuid::new_v4(),
            ..key.clone()
        },
    ] {
        assert_ne!(other.mark(PageEdit::Restore), mark);
    }
    assert_ne!(key.mark(PageEdit::AddImage), mark);
    assert_eq!(mark, key.mark(PageEdit::Restore));
    intent.store.kind = NativeEffectKind::EditDocument;
    intent.prepared.kind = NativeEffectKind::EditDocument;
    intent.prepared.document = Some(intent.store.document);
    intent.prepared.expected_revision = Some(vec![2, 1, 2, 2, 4]);
    intent.prepared.directed = Some(DirectedEdit {
        edit: PageEdit::Restore,
        profile: koru_store_core::ProfileId::new(),
        home: intent.prepared.workspace,
        request: intent.prepared.workspace,
    });
    assert!(understands_intent(&encode(&intent).unwrap()));
    let mut unknown = json!(intent);
    unknown["prepared"]["directed"]["edit"] = json!("future_write");
    assert!(!understands_intent(&encode(&unknown).unwrap()));
}

#[test]
fn a_replacement_turn_finished_the_original_task_without_dispatch() {
    let mut f = Fixture::new();
    let record = f.record();
    f.db.interrupt_turn(f.binding.turn).unwrap();
    let delivery =
        f.db.claim_messages(
            f.worker.bot,
            f.thread,
            f.worker.incarnation,
            Uuid::new_v4(),
            messages::Resume::Rebuilt,
            65536,
            8,
        )
        .unwrap()
        .unwrap();
    f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    f.db.publish_reply(
        &messages::Publish {
            command: Uuid::new_v4(),
            turn: delivery.turn,
            body: "No edits required".into(),
            outputs: vec![],
            stats: None,
        },
        9,
    )
    .unwrap();
    f.db.recover_interrupted_turns().unwrap();
    let saved = ledger::load(&f.db.connection, &record.key)
        .unwrap()
        .unwrap();
    assert!(saved.lease.is_none());
    assert_eq!(saved.state, State::Refused);
}

#[test]
fn only_finished_unleased_intents_are_closed_at_start() {
    for state in ["answered", "stopped", "running", "interrupted"] {
        let mut f = Fixture::new();
        let record = f.record();
        f.db.connection
            .execute("UPDATE turns SET state=?1", [state])
            .unwrap();
        f.db.recover_interrupted_turns().unwrap();
        let saved = ledger::load(&f.db.connection, &record.key)
            .unwrap()
            .unwrap();
        assert!(saved.lease.is_none());
        if matches!(state, "answered" | "stopped") {
            assert_eq!(saved.state, State::Refused);
            assert!(
                matches!(saved.outcome,Some(Outcome::Refused{stable_code}) if stable_code=="task_ended")
            );
        } else {
            assert_eq!(saved.state, State::Recorded);
        }
    }
}

fn edit_fixture() -> Fixture {
    let mut f = Fixture::new();
    f.call = Call::parse(Uuid::new_v4(), "edit_document".into(), b"{}").unwrap();
    f.binding =
        f.db.bind_call(f.worker, &f.secret, &f.call, Uuid::new_v4(), 4)
            .unwrap();
    f.prepared.kind = NativeEffectKind::EditDocument;
    f.prepared.document = Some(DocumentId::new());
    f.prepared.expected_revision = Some(vec![2, 1, 2, 2, 4]);
    f
}

fn confirm(f: &mut Fixture, record: &Record, outcome: Outcome) {
    f.db.report_operation(
        f.boundary,
        Uuid::new_v4(),
        &record.key,
        record.lease.as_ref().unwrap(),
        outcome,
        8,
    )
    .unwrap();
}

#[test]
fn one_disposition_for_immediate_and_recovered_notes_and_replies() {
    for recovered in [true, false] {
        for (changed, kind) in [(false, "page"), (true, "task-list"), (true, "koru-system")] {
            let mut f = edit_fixture();
            let first = f.leased();
            confirm(&mut f, &first, Fixture::applied(&first));
            let other = f.leased();
            let mut answer = Fixture::applied(&other);
            if let Outcome::Applied { result, .. } = &mut answer {
                result["disposition"] = json!({"changed":changed,"document_kind":kind});
            }
            if recovered {
                f.drain(&other);
                f.db.reconcile_operation(&other.key, Some(answer)).unwrap();
            } else {
                confirm(&mut f, &other, answer);
            }
            let published =
                f.db.publish_reply(
                    &messages::Publish {
                        command: Uuid::new_v4(),
                        turn: f.binding.turn,
                        body: "Done".into(),
                        outputs: vec![],
                        stats: None,
                    },
                    9,
                )
                .unwrap()
                .answer;
            let (operation, outputs, notes): (String, u32, u32) =
                f.db.connection
                    .query_row(
                        "SELECT operation_id,(SELECT COUNT(*) FROM outputs WHERE message=?1),
                    (SELECT COUNT(*) FROM messages WHERE kind='setup_note') FROM thread_artifacts",
                        [published.message.to_string()],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .unwrap();
            assert_eq!(operation, first.key.operation.to_string());
            assert_eq!((outputs, notes), (1, 2));
            let messages = f.db.read_messages(&f.person, f.thread, 0).unwrap();
            assert!(messages.iter().any(|m| m.kind == "setup_note"
                && m.content.references[0]["notice"] == "operation_no_page"
                && m.content.references[0]["changed"] == changed));
        }
    }
}

#[test]
fn late_reconciliation_cannot_move_a_room_page_or_take_credit_from_a_later_bot() {
    let mut f = edit_fixture();
    let earlier = f.leased();
    f.db.interrupt_turn(f.binding.turn).unwrap();
    f.drain(&earlier);
    // Today's live floor blocks new work during recovery. Seed the later
    // admitted turn to test the persistence invariant independent of scheduling.
    let c = &f.db.connection;
    let bot = Uuid::new_v4();
    c.execute(
        "INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility)
        SELECT ?1,owner,'Second',settings,access,knowledge_pages,visibility FROM bots WHERE id=?2",
        params![bot.to_string(), f.worker.bot.to_string()],
    )
    .unwrap();
    c.execute(
        "UPDATE threads SET kind='conversation' WHERE id=?1",
        [f.thread.to_string()],
    )
    .unwrap();
    c.execute(
        "INSERT INTO participants(thread,participant,kind) VALUES (?1,?2,'bot')",
        params![f.thread.to_string(), bot.to_string()],
    )
    .unwrap();
    c.execute("INSERT INTO room_floor(thread,owner,workspace_id,lead_bot,updated_at_ms) VALUES (?1,?2,?3,?4,1)",
        params![f.thread.to_string(),f.person.owner,earlier.store.workspace.to_string(),bot.to_string()]).unwrap();
    let binding = Binding {
        id: Uuid::new_v4(),
        turn: messages::Turn {
            id: Uuid::new_v4(),
            generation: 1,
            worker: Uuid::new_v4(),
            session: Uuid::new_v4(),
        },
    };
    c.execute("INSERT INTO turns(id,thread,bot,session,grant,state,generation,worker_incarnation,details,created_at_ms,reply_message)
         SELECT ?1,thread,?2,?3,grant,'running',1,?4,x'7b7d',0,?5 FROM turns WHERE id=?6",
         params![binding.turn.id.to_string(),bot.to_string(),binding.turn.session.to_string(),binding.turn.worker.to_string(),
         Uuid::new_v4().to_string(),f.binding.turn.id.to_string()]).unwrap();
    c.execute("INSERT INTO tool_calls(binding,door_call,session,turn,generation,tool,argument_digest,details)
        VALUES(?1,?2,?3,?4,1,'edit_document',?5,?6)",params![binding.id.to_string(),Uuid::new_v4().to_string(),binding.turn.session.to_string(),
        binding.turn.id.to_string(),f.prepared.fingerprint.as_slice(),encode(&binding.turn.worker).unwrap()]).unwrap();
    let mut later = earlier.clone();
    later.key.bot = bot;
    later.key.operation = Uuid::new_v4();
    later.output = Uuid::new_v4();
    later.recorded_call = binding;
    later.store.request_key = Uuid::new_v4();
    later.store.scope = format!("bots:{bot}:{}", f.thread);
    later.lease = Some(Lease {
        id: Uuid::new_v4(),
        boundary: f.boundary,
        acquire_command: Uuid::new_v4(),
        binding,
    });
    let intent = Immutable {
        store: later.store.clone(),
        output: later.output,
        prepared: later.prepared.clone(),
        recorded_call: binding,
    };
    c.execute("INSERT INTO operations(scope,bot,thread,id,argument_digest,recorded_call,intent,state,lease)
        VALUES (?1,?2,?3,?4,?5,?6,?7,'leased',?8)",
        params![f.person.owner,bot.to_string(),f.thread.to_string(),later.key.operation.to_string(),later.prepared.fingerprint.as_slice(),
            binding.id.to_string(),encode(&intent).unwrap(),encode(later.lease.as_ref().unwrap()).unwrap()]).unwrap();
    confirm(&mut f, &later, Fixture::applied(&later));
    let snapshot = |f: &Fixture| -> (String, String, String, i64, i64) {
        f.db.connection.query_row(
        "SELECT id,bot_name_snapshot,operation_id,created_at_ms,updated_at_ms FROM thread_artifacts",
        [],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).unwrap()
    };
    let expected = snapshot(&f);
    assert_eq!(expected.1, "Second");
    let mut late = Fixture::applied(&earlier);
    if let Outcome::Applied { evidence, .. } = &mut late {
        evidence.confirmed_at_ms = 1000;
    }
    f.db.reconcile_operation(&earlier.key, Some(late)).unwrap();
    assert_eq!(snapshot(&f), expected);
    let counts: (u32, u32, u32) =
        f.db.connection
            .query_row(
                "SELECT
       (SELECT COUNT(*) FROM thread_artifacts),(SELECT COUNT(*) FROM outputs),
       (SELECT COUNT(*) FROM messages WHERE kind='setup_note')",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
    assert_eq!(counts, (1, 2, 2));
}
