// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::authority::{Call, Secret};
use serde_json::{Value, json};

fn session(f: &mut Fixture) -> (Worker, Secret, messages::Turn) {
    f.db.accept_message(
        &f.who,
        &messages::Envelope {
            mentions: Vec::new(),
            id: Uuid::new_v4(),
            to: f.bot,
            thread: Some(f.main),
            in_reply_to: None,
            body: "Prepare a daily briefing".into(),
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: messages::ReplyTo::Thread,
        },
        1,
    )
    .unwrap();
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
                thread: f.main,
                predecessor: None,
            },
            2,
        )
        .unwrap();
    let turn =
        f.db.claim_session_messages(
            worker,
            issued.session,
            messages::Resume::Rebuilt,
            128 * 1024,
            3,
        )
        .unwrap()
        .unwrap()
        .turn;
    (worker, issued.secret.unwrap(), turn)
}
fn call(
    f: &mut Fixture,
    worker: Worker,
    secret: &Secret,
    name: &str,
    args: Value,
) -> Result<Value, Error> {
    let call = Call::parse(
        Uuid::new_v4(),
        name.into(),
        &serde_json::to_vec(&args).unwrap(),
    )?;
    let binding = f.db.bind_call(worker, secret, &call, Uuid::new_v4(), 4)?;
    crate::own_tools::execute(&mut f.db, secret, binding.id, &call, 5)
}
fn create() -> Value {
    json!({"id":Uuid::new_v4(),"expected_bot_revision":1,"name":"Briefing","objective":"Prepare a briefing","recurrence":{"type":"zoned","cron":"0 9 * * *","zone":"UTC"}})
}

#[test]
fn attention_tool_uses_the_bound_routine_turn_and_never_prose() {
    let mut f = Fixture::new();
    let routine = f.create();
    let occurrence = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: routine.id,
                revision: routine.revision,
            },
            1,
        )
        .occurrence
        .unwrap();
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
                thread: routine.thread,
                predecessor: None,
            },
            2,
        )
        .unwrap();
    let delivery =
        f.db.claim_session_messages(
            worker,
            issued.session,
            messages::Resume::Rebuilt,
            128 * 1024,
            3,
        )
        .unwrap()
        .unwrap();
    f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    let secret = issued.secret.unwrap();
    let arguments = json!({"id":Uuid::new_v4(),"occurrence":occurrence.id,"needs_person":false});
    assert_eq!(
        call(
            &mut f,
            worker,
            &secret,
            "set_routine_attention",
            arguments.clone()
        )
        .unwrap()["needs_person"],
        false
    );
    let mut forged = arguments.clone();
    forged["bot"] = json!(Uuid::new_v4());
    assert!(call(&mut f, worker, &secret, "set_routine_attention", forged).is_err());
    assert!(
        call(
            &mut f,
            worker,
            &secret,
            "set_routine_attention",
            json!({"id":Uuid::new_v4(),"occurrence":occurrence.id,"needs_person":"false"})
        )
        .is_err()
    );
    f.db.publish_reply(
        &messages::Publish {
            command: Uuid::new_v4(),
            turn: delivery.turn,
            body: "Attention required according to these arbitrary words".into(),
            outputs: vec![],
            stats: None,
        },
        6,
    )
    .unwrap();
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 0);
}

#[test]
fn bound_bot_creation_is_enabled_atomic_and_replayable_and_edit_keeps_human_controls() {
    let mut f = Fixture::new();
    let (worker, secret, turn) = session(&mut f);
    let request = create();
    let created = call(&mut f, worker, &secret, "create_routine", request.clone()).unwrap();
    let routine: Routine = serde_json::from_value(created["routine"].clone()).unwrap();
    assert_eq!(routine.importance, Level::Normal);
    assert!(routine.enabled);
    assert_eq!(routine.access.access, BotAccess::Default);
    assert!(routine.access.selected_pages.is_empty());
    assert_eq!(
        created,
        call(&mut f, worker, &secret, "create_routine", request.clone()).unwrap()
    );
    let mut changed = request;
    changed["objective"] = json!("A different task");
    assert_eq!(
        call(&mut f, worker, &secret, "create_routine", changed).err(),
        Some(Error::Conflict)
    );
    let enabled = f.enable(&routine);
    f.change(
        Change::SetImportance {
            bot: f.bot,
            routine: routine.id,
            level: Level::High,
        },
        4,
    );
    let edit = json!({"id":Uuid::new_v4(),"routine":routine.id,"revision":enabled.revision,"name":"Evening briefing","objective":"Review the day","recurrence":{"type":"zoned","cron":"0 18 * * *","zone":"UTC"}});
    let edited = call(&mut f, worker, &secret, "edit_routine", edit.clone()).unwrap();
    let updated: Routine = serde_json::from_value(edited["routine"].clone()).unwrap();
    assert_eq!(updated.importance, Level::High);
    assert!(updated.enabled);
    assert_eq!(updated.access, enabled.access);
    assert_eq!(updated.grant_revision, enabled.grant_revision);
    assert_eq!(
        edited,
        call(&mut f, worker, &secret, "edit_routine", edit).unwrap()
    );
    let list = call(&mut f, worker, &secret, "list_routines", json!({})).unwrap();
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert_eq!(list["bot_revision"], 1);
    f.db.stop_turn(&f.who, Uuid::new_v4(), turn, 8).unwrap();
    assert!(call(&mut f, worker, &secret, "create_routine", create()).is_err());
}

#[test]
fn bot_tools_reject_nominated_identity_access_enable_and_foreign_routine() {
    let mut f = Fixture::new();
    let (worker, secret, _) = session(&mut f);
    for (field, value) in [
        ("bot", json!(Uuid::new_v4())),
        ("enabled", json!(true)),
        ("importance", json!("high")),
        ("documents", json!([Uuid::new_v4()])),
        ("access", json!({})),
    ] {
        let mut request = create();
        request[field] = value;
        assert_eq!(
            call(&mut f, worker, &secret, "create_routine", request).err(),
            Some(Error::InvalidRequest)
        );
    }
    let unknown = json!({"id":Uuid::new_v4(),"routine":Uuid::new_v4(),"revision":1,"name":"Other","objective":"Other task","recurrence":{"type":"zoned","cron":"0 9 * * *","zone":"UTC"}});
    assert_eq!(
        call(&mut f, worker, &secret, "edit_routine", unknown).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        f.db.routines(&f.who, f.bot, None, 16).unwrap().items.len(),
        0
    );
}

#[test]
fn failure_before_receipt_commit_leaves_no_definition_or_thread() {
    let mut f = Fixture::new();
    let (worker, secret, _) = session(&mut f);
    let before: u64 =
        f.db.connection
            .query_row("SELECT count(*) FROM threads", [], |r| r.get(0))
            .unwrap();
    let request = create();
    f.db.connection.execute_batch("CREATE TEMP TRIGGER fail_routine_receipt BEFORE INSERT ON receipts WHEN NEW.sender LIKE 'bot:%' BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(call(&mut f, worker, &secret, "create_routine", request.clone()).is_err());
    let after: u64 =
        f.db.connection
            .query_row("SELECT count(*) FROM threads", [], |r| r.get(0))
            .unwrap();
    assert_eq!(before, after);
    assert!(
        f.db.routines(&f.who, f.bot, None, 16)
            .unwrap()
            .items
            .is_empty()
    );
    f.db.connection
        .execute_batch("DROP TRIGGER fail_routine_receipt;")
        .unwrap();
    assert!(call(&mut f, worker, &secret, "create_routine", request).is_ok());
}

#[test]
fn main_bot_triggers_existing_routine_with_exact_receipt_and_independent_access() {
    let mut f = Fixture::new();
    let row = f.create();
    let paused = f
        .change(
            Change::Enable {
                bot: f.bot,
                routine: row.id,
                revision: row.revision,
                enabled: false,
            },
            2,
        )
        .routine;
    let (worker, secret, _) = session(&mut f);
    let request = json!({"id":Uuid::new_v4(),"routine":row.id,"revision":paused.revision});
    let result = call(&mut f, worker, &secret, "run_routine", request.clone()).unwrap();
    let changed: Changed = serde_json::from_value(result.clone()).unwrap();
    let occurrence = changed.occurrence.unwrap();
    assert_eq!(occurrence.state, "queued");
    assert_eq!(changed.routine.thread, row.thread);
    assert!(!changed.routine.enabled);
    assert_eq!(changed.routine.access, row.access);
    assert_eq!(
        result,
        call(&mut f, worker, &secret, "run_routine", request.clone()).unwrap()
    );
    let mut wrong = request;
    wrong["revision"] = json!(paused.revision + 1);
    assert_eq!(
        call(&mut f, worker, &secret, "run_routine", wrong).err(),
        Some(Error::Conflict)
    );
    let busy = call(
        &mut f,
        worker,
        &secret,
        "run_routine",
        json!({"id":Uuid::new_v4(),"routine":row.id,"revision":paused.revision}),
    )
    .unwrap();
    assert_eq!(busy["occurrence"]["state"], "skipped");
    assert_eq!(busy["occurrence"]["reason"], "busy");
    assert_ne!(busy["occurrence"]["id"], result["occurrence"]["id"]);
    assert_eq!(
        f.history(&row)
            .iter()
            .filter(|o| o.state == "queued")
            .count(),
        1
    );
}

#[test]
fn routine_trigger_never_bypasses_target_owner_pause_or_thread_busy() {
    let mut f = Fixture::new();
    let row = f.create();
    let (worker, secret, _) = session(&mut f);
    assert_eq!(
        call(
            &mut f,
            worker,
            &secret,
            "run_routine",
            json!({"id":Uuid::new_v4(),"routine":Uuid::new_v4(),"revision":1})
        )
        .err(),
        Some(Error::NotAllowed)
    );
    let arguments = || json!({"id":Uuid::new_v4(),"routine":row.id,"revision":1});
    f.db.connection
        .execute("UPDATE bots SET paused=1 WHERE id=?1", [f.bot.to_string()])
        .unwrap();
    assert!(call(&mut f, worker, &secret, "run_routine", arguments()).is_err());
    f.db.connection
        .execute("UPDATE bots SET paused=0 WHERE id=?1", [f.bot.to_string()])
        .unwrap();
    // The Routine's own live turn is busy even when nothing is queued.
    f.change(
        Change::RunNow {
            bot: f.bot,
            routine: row.id,
            revision: 1,
        },
        8,
    );
    let issued =
        f.db.mint_session(
            worker,
            Mint {
                command: Uuid::new_v4(),
                thread: row.thread,
                predecessor: None,
            },
            10,
        )
        .unwrap();
    let delivery =
        f.db.claim_session_messages(
            worker,
            issued.session,
            messages::Resume::Rebuilt,
            128 * 1024,
            11,
        )
        .unwrap()
        .unwrap();
    f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    let own = call(
        &mut f,
        worker,
        &issued.secret.unwrap(),
        "run_routine",
        arguments(),
    )
    .unwrap();
    assert_eq!(own["occurrence"]["state"], "skipped");
    assert_eq!(own["occurrence"]["reason"], "busy");
    assert_eq!(
        f.history(&row)
            .iter()
            .filter(|o| o.state == "running")
            .count(),
        1
    );
}

/// **A Bot's schedule mistakes are said as such, and standard weekday
/// numbers work** (2026-11-23). A Bot asked `0 9 * * 1-5` three times and
/// was told only `invalid_request`: now `1-5` is Monday to Friday, a cron
/// or zone outside the dialect is `invalid_schedule`, and the tool's own
/// description spells the dialect out.
#[test]
fn weekday_numbers_create_and_a_bad_schedule_is_invalid_schedule() {
    let mut f = Fixture::new();
    let (worker, secret, _) = session(&mut f);
    let mut weekdays = create();
    weekdays["recurrence"] = json!({"type":"zoned","cron":"0 9 * * 1-5","zone":"Europe/London"});
    let created = call(&mut f, worker, &secret, "create_routine", weekdays).unwrap();
    let routine: Routine = serde_json::from_value(created["routine"].clone()).unwrap();
    assert_eq!(
        routine.recurrence.cron().as_str(),
        koru_recurrence::CronExpression::parse("0 9 * * MON-FRI")
            .unwrap()
            .as_str()
    );
    for recurrence in [
        json!({"type":"floating","cron":"0 9 * JAN 1-5"}),
        json!({"type":"floating","cron":"@daily"}),
        json!({"type":"zoned","cron":"0 9 * * *","zone":"Mars/Olympus"}),
    ] {
        let mut request = create();
        request["recurrence"] = recurrence.clone();
        assert_eq!(
            call(&mut f, worker, &secret, "create_routine", request).err(),
            Some(Error::InvalidSchedule),
            "{recurrence}"
        );
    }
}

/// **A Routine result's card** (Steven, 2026-11-24: "explain to the bot how
/// to generate the card so we can display it"). `show_card` checks the card
/// against its bounds, keeps it on the live turn, and the published result
/// comes back for review with the card and the Routine's revision — and
/// needing the person, since a card always does.
#[test]
fn show_card_keeps_the_card_with_the_result_and_needs_the_person() {
    let mut f = Fixture::new();
    let routine = f.create();
    let occurrence = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: routine.id,
                revision: routine.revision,
            },
            1,
        )
        .occurrence
        .unwrap();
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
                thread: routine.thread,
                predecessor: None,
            },
            2,
        )
        .unwrap();
    let delivery =
        f.db.claim_session_messages(
            worker,
            issued.session,
            messages::Resume::Rebuilt,
            128 * 1024,
            3,
        )
        .unwrap()
        .unwrap();
    f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    let secret = issued.secret.unwrap();
    let card = json!({
        "title": "Pay the hosting invoice, $84.20?",
        "body": "Matches last month's amount.",
        "actions": [{"id":"pay","label":"Pay it","primary":true},{"id":"hold","label":"Hold"}]
    });
    let mut two = card.clone();
    two["actions"][1]["primary"] = json!(true);
    assert_eq!(
        call(
            &mut f,
            worker,
            &secret,
            "show_card",
            json!({"id":Uuid::new_v4(),"occurrence":occurrence.id,"card":two})
        )
        .err(),
        Some(Error::InvalidCard)
    );
    let mut unknown = card.clone();
    unknown["buttons"] = json!([]);
    assert_eq!(
        call(
            &mut f,
            worker,
            &secret,
            "show_card",
            json!({"id":Uuid::new_v4(),"occurrence":occurrence.id,"card":unknown})
        )
        .err(),
        Some(Error::InvalidCard)
    );
    // Said not to need the person first: the card overrides it.
    call(
        &mut f,
        worker,
        &secret,
        "set_routine_attention",
        json!({"id":Uuid::new_v4(),"occurrence":occurrence.id,"needs_person":false}),
    )
    .unwrap();
    let shown = json!({"id":Uuid::new_v4(),"occurrence":occurrence.id,"card":card});
    assert_eq!(
        call(&mut f, worker, &secret, "show_card", shown.clone()).unwrap()["shown"],
        true
    );
    assert_eq!(
        call(&mut f, worker, &secret, "show_card", shown).unwrap()["shown"],
        true,
        "a repeat with the same id replays"
    );
    f.db.publish_reply(
        &messages::Publish {
            command: Uuid::new_v4(),
            turn: delivery.turn,
            body: "The invoice matches last month's.".into(),
            outputs: vec![],
            stats: None,
        },
        6,
    )
    .unwrap();
    let page = f.db.routine_reviews(&f.who, f.bot, None).unwrap();
    assert_eq!(page.count, 1, "a card needs the person");
    let item = &page.items[0];
    assert_eq!(item.revision, routine.revision);
    let shown: koru_ai_core::bots::ResultCard = serde_json::from_value(card).unwrap();
    assert_eq!(item.shown_card.as_ref(), Some(&shown));
}

/// **A question asked during a Routine run is in the queue** (Steven,
/// 2026-11-24: the dot stayed after every result was seen, because the
/// question waited in a conversation nothing opens). It leads the review
/// page and its count, and leaves once it is no longer open.
#[test]
fn a_routine_run_question_waits_in_the_review_queue() {
    let mut f = Fixture::new();
    let routine = f.create();
    let occurrence = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: routine.id,
                revision: routine.revision,
            },
            1,
        )
        .occurrence
        .unwrap();
    let _ = occurrence;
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
                thread: routine.thread,
                predecessor: None,
            },
            2,
        )
        .unwrap();
    let delivery =
        f.db.claim_session_messages(
            worker,
            issued.session,
            messages::Resume::Rebuilt,
            128 * 1024,
            3,
        )
        .unwrap()
        .unwrap();
    f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 0);
    let question = Uuid::new_v4();
    let prompt = json!({"kind":"questions","questions":[{"id":"q1","question":"Pay the hosting invoice, $84.20?","options":[{"label":"Pay it"},{"label":"Hold"}]}],"blocking":true,"delivery":"in_turn"});
    f.db.connection
        .execute(
            "INSERT INTO questions(id,turn,prompt,state) VALUES (?1,?2,?3,'open')",
            params![
                question.to_string(),
                delivery.turn.id.to_string(),
                serde_json::to_vec(&prompt).unwrap()
            ],
        )
        .unwrap();
    f.db.connection
        .execute(
            "UPDATE turns SET state='needs_you' WHERE id=?1",
            [delivery.turn.id.to_string()],
        )
        .unwrap();
    let page = f.db.routine_reviews(&f.who, f.bot, None).unwrap();
    assert_eq!(page.count, 1);
    let item = &page.items[0];
    assert_eq!(item.review.as_deref(), Some("question"));
    assert_eq!(item.occurrence, question);
    assert_eq!(item.preview, "Pay the hosting invoice, $84.20?");
    let waiting = item.question.as_ref().unwrap();
    assert_eq!((waiting.id, waiting.thread), (question, routine.thread));
    assert_eq!(waiting.prompt, prompt);
    f.db.connection
        .execute(
            "UPDATE questions SET state='answered' WHERE id=?1",
            [question.to_string()],
        )
        .unwrap();
    let page = f.db.routine_reviews(&f.who, f.bot, None).unwrap();
    assert_eq!((page.count, page.items.len()), (0, 0));
}

/// **A Routine's document sits where it happened** (Steven, 2026-11-24:
/// "That artifact is stuck at the bottom of the chat, it should be time
/// based"). Saved in the Routine's conversation, it has no message in the
/// main one; it takes the place of the last main message before it was
/// saved, so later messages follow it.
#[test]
fn a_routine_output_in_main_is_placed_by_when_it_was_saved() {
    let mut f = Fixture::new();
    let routine = f.create();
    let occurrence = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: routine.id,
                revision: routine.revision,
            },
            1,
        )
        .occurrence
        .unwrap();
    let source: String =
        f.db.connection
            .query_row(
                "SELECT message FROM routine_occurrences WHERE id=?1",
                [occurrence.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    let insert = |f: &mut Fixture, sequence: i64, at: i64| {
        f.db.connection
            .execute(
                "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms) VALUES (?1,?2,?3,'person:0','words',CAST('{\"body\":\"x\",\"attachments\":[],\"references\":[],\"in_reply_to\":null,\"deadline_ms\":null}' AS BLOB),'accepted',?4)",
                params![Uuid::new_v4().to_string(), f.main.to_string(), sequence, at],
            )
            .unwrap();
    };
    let base: i64 =
        f.db.connection
            .query_row(
                "SELECT COALESCE(MAX(sequence),0) FROM messages WHERE thread=?1",
                [f.main.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    let saved_at: i64 =
        f.db.connection
            .query_row(
                "SELECT accepted_at_ms FROM messages WHERE id=?1",
                [source.clone()],
                |r| r.get(0),
            )
            .unwrap();
    insert(&mut f, base + 100, saved_at - 1);
    insert(&mut f, base + 101, saved_at + 1_000);
    f.db.connection
        .execute_batch("PRAGMA foreign_keys=OFF")
        .unwrap();
    f.db.connection
        .execute(
            "INSERT INTO outputs(id,message,operation,scope,bot,thread,kind,reference) VALUES (?1,?2,?3,'own',?4,?5,'page',CAST('{\"document\":\"00000000-0000-0000-0000-000000000009\"}' AS BLOB))",
            params![
                Uuid::new_v4().to_string(),
                source,
                Uuid::new_v4().to_string(),
                f.bot.to_string(),
                routine.thread.to_string()
            ],
        )
        .unwrap();
    f.db.connection
        .execute_batch("PRAGMA foreign_keys=ON")
        .unwrap();
    let cards = person::handle(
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
        20,
    )
    .unwrap()
    .0;
    let output = cards["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["kind"] == "output")
        .expect("the Routine's document is listed in main");
    assert_eq!(
        output["sequence"],
        json!(base + 100),
        "after the message before it was saved, before the one after"
    );
}

/// **What a Bot made, and what the person replied** (Steven's design,
/// 2026-11-24). The Artifacts list holds every output of the Bot's
/// conversations outside Trash, newest first, with the Routine that made
/// it; a Routine result read again carries the person's reply to it.
#[test]
fn artifacts_list_newest_first_and_a_result_carries_its_reply() {
    let mut f = Fixture::new();
    let routine = f.create();
    let occurrence = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: routine.id,
                revision: routine.revision,
            },
            1,
        )
        .occurrence
        .unwrap();
    let delivery = f.claim(&routine, 2);
    f.publish(&delivery, 3);
    let (source, card): (String, String) =
        f.db.connection
            .query_row(
                "SELECT message,card FROM routine_occurrences WHERE id=?1",
                [occurrence.id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
    f.db.connection
        .execute_batch("PRAGMA foreign_keys=OFF")
        .unwrap();
    let save = |f: &mut Fixture, document: Uuid, title: &str, at: i64, thread: Uuid| {
        f.db.connection
            .execute(
                "INSERT INTO outputs(id,message,operation,scope,bot,thread,kind,reference) VALUES (?1,?2,?3,'own',?4,?5,'page',CAST(?6 AS BLOB))",
                params![
                    Uuid::new_v4().to_string(),
                    source,
                    Uuid::new_v4().to_string(),
                    f.bot.to_string(),
                    thread.to_string(),
                    json!({"document":document,"workspace":Uuid::new_v4(),"title":title,"confirmed_at_ms":at}).to_string()
                ],
            )
            .unwrap();
    };
    let output = |f: &mut Fixture, title: &str, at: i64, thread: Uuid| {
        save(f, Uuid::new_v4(), title, at, thread);
    };
    output(&mut f, "Older digest", 10, routine.thread);
    output(&mut f, "Market digest", 20, routine.thread);
    let main = f.main;
    output(&mut f, "Chat notes", 15, main);
    // A page of the Bot's own notes, made in a conversation and saved
    // again by later runs: listed once, at its latest save, under the
    // Routine that saved it last and the title it left.
    let notes = Uuid::new_v4();
    save(&mut f, notes, "Scout State", 5, main);
    save(&mut f, notes, "Scout State", 6, routine.thread);
    save(&mut f, notes, "Scout notes", 7, routine.thread);
    // **The Bot's own pages are not its artifacts** (2026-11-25): its
    // Memory and Knowledge pages, saved by a run, are never listed.
    let (memory, knowledge) = (Uuid::new_v4(), Uuid::new_v4());
    f.db.connection
        .execute(
            "UPDATE bots SET memory_page=?2,knowledge_pages=CAST(?3 AS BLOB) WHERE id=?1",
            params![
                f.bot.to_string(),
                memory.to_string(),
                json!([knowledge]).to_string()
            ],
        )
        .unwrap();
    save(&mut f, memory, "Memory", 25, routine.thread);
    save(&mut f, knowledge, "Product facts", 26, main);
    f.db.connection
        .execute_batch("PRAGMA foreign_keys=ON")
        .unwrap();
    let read = |f: &mut Fixture| -> Value {
        person::handle(
            &mut f.db,
            &Default::default(),
            &mut Default::default(),
            person::Request {
                profile: None,
                owner: f.who.owner.clone(),
                sender: f.who.sender.clone(),
                command: person::Command::Read {
                    query: person::Query::Artifacts {
                        bot: f.bot,
                        before: None,
                        limit: 2,
                    },
                },
            },
            30,
        )
        .unwrap()
        .0
    };
    let page = read(&mut f);
    let items = page["items"].as_array().unwrap();
    assert_eq!(
        items
            .iter()
            .map(|i| i["title"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Market digest", "Chat notes"],
        "newest first, a page at a time"
    );
    assert_eq!(items[0]["routine"], json!(routine.name));
    assert!(items[1]["routine"].is_null(), "made in a conversation");
    assert!(!page["next"].is_null(), "an older one remains");
    let everything = person::handle(
        &mut f.db,
        &Default::default(),
        &mut Default::default(),
        person::Request {
            profile: None,
            owner: f.who.owner.clone(),
            sender: f.who.sender.clone(),
            command: person::Command::Read {
                query: person::Query::Artifacts {
                    bot: f.bot,
                    before: None,
                    limit: 100,
                },
            },
        },
        30,
    )
    .unwrap()
    .0;
    let rows = everything["items"].as_array().unwrap();
    let titles: Vec<_> = rows.iter().map(|i| i["title"].as_str().unwrap()).collect();
    assert_eq!(
        titles,
        ["Market digest", "Chat notes", "Older digest", "Scout notes"],
        "the notes page once, at its latest save"
    );
    assert_eq!(rows[3]["document"], json!(notes));
    assert_eq!(
        rows[3]["routine"],
        json!(routine.name),
        "saved last by the Routine"
    );
    // Paging past a page listed once does not bring an older save of it back.
    let second = person::handle(
        &mut f.db,
        &Default::default(),
        &mut Default::default(),
        person::Request {
            profile: None,
            owner: f.who.owner.clone(),
            sender: f.who.sender.clone(),
            command: person::Command::Read {
                query: person::Query::Artifacts {
                    bot: f.bot,
                    before: serde_json::from_value(page["next"].clone()).unwrap(),
                    limit: 100,
                },
            },
        },
        30,
    )
    .unwrap()
    .0;
    let later: Vec<_> = second["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["title"].as_str().unwrap())
        .collect();
    assert_eq!(later, ["Older digest", "Scout notes"]);

    // The person's reply to the result, anchored on its card.
    assert!(
        f.db.routine_review(&f.who, f.bot, occurrence.id, 0)
            .unwrap()
            .replied
            .is_none()
    );
    f.db.connection
        .execute(
            "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms) VALUES (?1,?2,(SELECT MAX(sequence)+1 FROM messages WHERE thread=?2),'person:0','words',CAST(?3 AS BLOB),'accepted',40)",
            params![
                Uuid::new_v4().to_string(),
                f.main.to_string(),
                json!({"body":"Share it with CFO","attachments":[],"references":[],"in_reply_to":card,"deadline_ms":null}).to_string()
            ],
        )
        .unwrap();
    assert_eq!(
        f.db.routine_review(&f.who, f.bot, occurrence.id, 0)
            .unwrap()
            .replied
            .as_deref(),
        Some("Share it with CFO")
    );
}

/// **Seen lists** (2026-11-25): `mark_seen` answers only what is new, in one
/// step; told again after an uncertain answer, its first answer stands. The
/// lists are the Bot's, by name, and `forget_seen` makes items new again.
#[test]
fn mark_seen_answers_only_the_new_items_once() {
    let mut f = Fixture::new();
    let (worker, secret, _) = session(&mut f);
    let first = json!({"id":Uuid::new_v4(),"list":"reported-handles","items":["@a","@b","@a"]});
    let answer = call(&mut f, worker, &secret, "mark_seen", first.clone()).unwrap();
    assert_eq!(answer["new"], json!(["@a", "@b"]));
    assert_eq!(answer["already_seen"], 0);
    assert_eq!(
        call(&mut f, worker, &secret, "mark_seen", first).unwrap()["new"],
        json!(["@a", "@b"]),
        "a retry answers as the first call did"
    );
    let later = json!({"id":Uuid::new_v4(),"list":"reported-handles","items":["@b"," @c "]});
    let answer = call(&mut f, worker, &secret, "mark_seen", later).unwrap();
    assert_eq!(answer["new"], json!(["@c"]), "trimmed, and @b was seen");
    assert_eq!(answer["already_seen"], 1);

    let lists = call(&mut f, worker, &secret, "list_seen", json!({})).unwrap();
    assert_eq!(
        lists["lists"],
        json!([{"list":"reported-handles","count":3}])
    );
    let items = call(
        &mut f,
        worker,
        &secret,
        "list_seen",
        json!({"list":"reported-handles","prefix":"@b"}),
    )
    .unwrap();
    assert_eq!(items["items"], json!(["@b"]));

    let forget = json!({"id":Uuid::new_v4(),"list":"reported-handles","items":["@a","@z"]});
    assert_eq!(
        call(&mut f, worker, &secret, "forget_seen", forget).unwrap()["removed"],
        1
    );
    let again = json!({"id":Uuid::new_v4(),"list":"reported-handles","items":["@a"]});
    assert_eq!(
        call(&mut f, worker, &secret, "mark_seen", again).unwrap()["new"],
        json!(["@a"])
    );

    for bad in [
        json!({"id":Uuid::new_v4(),"list":" ","items":["x"]}),
        json!({"id":Uuid::new_v4(),"list":"l","items":[""]}),
        json!({"id":Uuid::new_v4(),"list":"l","items":["x".repeat(crate::seen::ITEM_MAX + 1)]}),
        json!({"id":Uuid::new_v4(),"list":"l","items":vec!["x"; crate::seen::ITEMS_PER_CALL + 1]}),
    ] {
        assert!(call(&mut f, worker, &secret, "mark_seen", bad).is_err());
    }
}

/// A list keeps its newest items; a Bot keeps a bounded number of lists.
#[test]
fn a_seen_list_keeps_its_newest_items_and_a_bot_its_most_lists() {
    let f = Fixture::new();
    let bot = f.bot;
    let items = |from: usize, to: usize| {
        (from..to)
            .map(|n| format!("item-{n:05}"))
            .collect::<Vec<_>>()
    };
    let mut at = 10;
    for chunk in items(0, crate::seen::LIST_CAP + 50).chunks(500) {
        crate::seen::mark(&f.db.connection, bot, "posts", chunk, at).unwrap();
        at += 1;
    }
    let kept = f.db.seen_items(&f.who, bot, "posts").unwrap().items;
    assert_eq!(kept.len(), crate::seen::LIST_CAP);
    assert!(!kept.contains(&"item-00000".to_owned()), "the oldest went");
    assert!(kept.contains(&format!("item-{:05}", crate::seen::LIST_CAP + 49)));
    for n in 1..crate::seen::LISTS_PER_BOT {
        crate::seen::mark(
            &f.db.connection,
            bot,
            &format!("list-{n}"),
            &["x".into()],
            1,
        )
        .unwrap();
    }
    assert!(crate::seen::mark(&f.db.connection, bot, "one-too-many", &["x".into()], 1).is_err());
    assert!(crate::seen::mark(&f.db.connection, bot, "list-1", &["y".into()], 1).is_ok());
}

/// **The person reads and edits a list** (2026-11-25): only their own Bot's;
/// the edit names what changed, so what the Bot added meanwhile stays.
#[test]
fn the_person_edits_a_seen_list_without_losing_the_bots_additions() {
    let mut f = Fixture::new();
    let bot = f.bot;
    crate::seen::mark(&f.db.connection, bot, "links", &["a".into(), "b".into()], 1).unwrap();
    let held = f.db.seen_items(&f.who, bot, "links").unwrap();
    assert_eq!(held.items, ["a", "b"]);
    // The Bot adds one while the person edits.
    crate::seen::mark(&f.db.connection, bot, "links", &["c".into()], 2).unwrap();
    let command = Uuid::new_v4();
    let edited =
        f.db.edit_seen(
            &f.who,
            command,
            bot,
            "links",
            &["d".into()],
            &["a".into()],
            3,
        )
        .unwrap();
    assert_eq!((edited.answer.added, edited.answer.removed), (1, 1));
    assert!(
        f.db.edit_seen(
            &f.who,
            command,
            bot,
            "links",
            &["d".into()],
            &["a".into()],
            4
        )
        .unwrap()
        .replayed
    );
    assert_eq!(
        f.db.seen_items(&f.who, bot, "links").unwrap().items,
        ["b", "c", "d"]
    );
    let lists = f.db.seen_lists(&f.who, bot).unwrap();
    assert_eq!((lists[0].name.as_str(), lists[0].count), ("links", 3));
    let other = Person {
        owner: "other".into(),
        sender: "person".into(),
    };
    assert!(f.db.seen_lists(&other, bot).is_err());
    assert!(f.db.seen_items(&other, bot, "links").is_err());
    assert!(
        f.db.edit_seen(&other, Uuid::new_v4(), bot, "links", &[], &["b".into()], 5)
            .is_err()
    );
}

/// **A Bot chooses what its Routine runs as** (Steven, 2026-11-26: "The
/// user and the bot should be able to select the model and the effort the
/// routine runs as"): given at creation, its runs start with them; an edit
/// without them leaves them; `default` is the agent's own again; an effort
/// Koru does not know is refused.
#[test]
fn a_bot_chooses_the_model_and_effort_its_routine_runs_as() {
    let mut f = Fixture::new();
    let (worker, secret, _turn) = session(&mut f);
    let mut request = create();
    request["model"] = json!("claude-sonnet-4-5");
    request["effort"] = json!("High");
    let created = call(&mut f, worker, &secret, "create_routine", request).unwrap();
    let routine: Routine = serde_json::from_value(created["routine"].clone()).unwrap();
    assert_eq!(
        routine.selection.model.as_ref().map(|m| m.as_str()),
        Some("claude-sonnet-4-5")
    );
    assert_eq!(
        routine.selection.effort,
        Some(koru_session_protocol::LaunchReasoning::High)
    );
    // What a run of it starts with: its conversation's settings.
    let runs_with =
        crate::configuration::conversation(&f.db.connection, f.bot, routine.thread).unwrap();
    assert_eq!(
        runs_with
            .configuration
            .selection
            .model
            .as_ref()
            .map(|m| m.as_str()),
        Some("claude-sonnet-4-5")
    );
    assert_eq!(
        runs_with.configuration.selection.reasoning,
        Some(koru_session_protocol::LaunchReasoning::High)
    );

    let edit = |revision: u32, extra: Value| {
        let mut edit = json!({"id":Uuid::new_v4(),"routine":routine.id,"revision":revision,"name":"Briefing","objective":"Review the day","recurrence":{"type":"zoned","cron":"0 18 * * *","zone":"UTC"}});
        for (key, value) in extra.as_object().unwrap() {
            edit[key] = value.clone();
        }
        edit
    };
    let kept = call(
        &mut f,
        worker,
        &secret,
        "edit_routine",
        edit(routine.revision, json!({})),
    )
    .unwrap();
    let kept: Routine = serde_json::from_value(kept["routine"].clone()).unwrap();
    assert_eq!(
        kept.selection, routine.selection,
        "an edit without them keeps them"
    );

    let back = call(
        &mut f,
        worker,
        &secret,
        "edit_routine",
        edit(kept.revision, json!({"model":"default","effort":"default"})),
    )
    .unwrap();
    let back: Routine = serde_json::from_value(back["routine"].clone()).unwrap();
    assert_eq!(back.selection, crate::routines::RunSelection::default());

    assert_eq!(
        call(
            &mut f,
            worker,
            &secret,
            "edit_routine",
            edit(back.revision, json!({"effort":"enormous"})),
        )
        .err(),
        Some(Error::InvalidRequest)
    );
}

/// **The main conversation reaches the Bot's others** (Steven, 2026-11-26:
/// "The main thread should have access to all threads so it can pick up any
/// conversation"): `list_conversations` names a Routine's conversation with
/// its Routine, `read_conversation` reads it with who said what, and a
/// conversation the Bot is not in stays closed.
#[test]
fn the_main_conversation_lists_and_reads_the_bots_other_conversations() {
    let mut f = Fixture::new();
    let routine = f.create();
    f.change(
        Change::RunNow {
            bot: f.bot,
            routine: routine.id,
            revision: routine.revision,
        },
        1,
    );
    let delivery = f.claim(&routine, 2);
    f.publish(&delivery, 3);
    let (worker, secret, _turn) = session(&mut f);
    let listed = call(&mut f, worker, &secret, "list_conversations", json!({})).unwrap();
    let items = listed["items"].as_array().unwrap();
    let found = items
        .iter()
        .find(|item| item["id"] == json!(routine.thread))
        .expect("the Routine's conversation is listed");
    assert_eq!(found["kind"], "routine");
    assert_eq!(found["routine"], json!(routine.name));
    assert!(
        !items.iter().any(|item| item["id"] == json!(f.main)),
        "not the one it is in"
    );
    let read = call(
        &mut f,
        worker,
        &secret,
        "read_conversation",
        json!({"conversation": routine.thread}),
    )
    .unwrap();
    let messages = read["messages"].as_array().unwrap();
    assert!(
        messages
            .iter()
            .any(|m| m["from"] == "you" && m["content"]["body"] == "Result"),
        "{read}"
    );
    assert_eq!(
        call(
            &mut f,
            worker,
            &secret,
            "read_conversation",
            json!({"conversation": Uuid::new_v4()}),
        )
        .err(),
        Some(Error::NotAllowed)
    );
}

#[test]
fn bot_self_selectors_accept_self_and_refuse_foreign_ids() {
    let mut f = Fixture::new();
    let routine = f.create();
    let (worker, secret, _turn) = session(&mut f);
    let foreign_bot = Uuid::new_v4();
    let foreign_ws = Uuid::new_v4();

    // Matching self bot_id succeeds; foreign bot_id yields NotAllowed.
    for (tool, ok_args, bad_args) in [
        (
            "list_routines",
            json!({"bot_id": f.bot}),
            json!({"bot_id": foreign_bot}),
        ),
        (
            "list_seen",
            json!({"bot_id": f.bot}),
            json!({"bot_id": foreign_bot}),
        ),
        (
            "list_conversations",
            json!({"bot_id": f.bot}),
            json!({"bot_id": foreign_bot}),
        ),
        (
            "read_conversation",
            json!({"bot_id": f.bot, "conversation": routine.thread}),
            json!({"bot_id": foreign_bot, "conversation": routine.thread}),
        ),
    ] {
        assert!(
            call(&mut f, worker, &secret, tool, ok_args).is_ok(),
            "{tool} with own bot_id should succeed"
        );
        assert_eq!(
            call(&mut f, worker, &secret, tool, bad_args).err(),
            Some(Error::NotAllowed),
            "{tool} with foreign bot_id must refuse NotAllowed"
        );
    }

    // list_bots accepts home workspace_id (and omitted) and refuses foreign workspace_id.
    let home_ws: String =
        f.db.connection
            .query_row(
                "SELECT json_extract(CAST(access AS TEXT),'$.workspace') FROM bots WHERE id=?1",
                [f.bot.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert!(
        call(&mut f, worker, &secret, "list_bots", json!({})).is_ok(),
        "list_bots with omitted workspace_id should succeed"
    );
    assert!(
        call(
            &mut f,
            worker,
            &secret,
            "list_bots",
            json!({"workspace_id": home_ws})
        )
        .is_ok(),
        "list_bots with home workspace_id should succeed"
    );
    assert_eq!(
        call(
            &mut f,
            worker,
            &secret,
            "list_bots",
            json!({"workspace_id": foreign_ws})
        )
        .err(),
        Some(Error::NotAllowed),
        "list_bots with foreign workspace_id must refuse NotAllowed"
    );
}

#[test]
fn clear_routine_reviews_tool_clears_one_or_all_and_replays_idempotently() {
    let mut f = Fixture::new();
    let first = f.create();
    let second = f.create();

    for (routine, at) in [(&first, 10), (&first, 15), (&second, 20)] {
        let _ = f
            .change(
                Change::RunNow {
                    bot: f.bot,
                    routine: routine.id,
                    revision: routine.revision,
                },
                at,
            )
            .occurrence
            .unwrap();
        let delivery = f.claim(routine, at + 1);
        f.publish(&delivery, at + 2);
    }
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 3);

    let (worker, secret, _) = session(&mut f);
    let invoke = |f: &mut Fixture, args: Value, now: i64| -> Result<Value, Error> {
        let c = Call::parse(
            Uuid::new_v4(),
            "clear_routine_reviews".into(),
            &serde_json::to_vec(&args).unwrap(),
        )?;
        let binding = f.db.bind_call(worker, &secret, &c, Uuid::new_v4(), now)?;
        crate::own_tools::execute(&mut f.db, &secret, binding.id, &c, now)
    };

    // Foreign or unknown routine id is refused before modifying anything.
    assert_eq!(
        invoke(
            &mut f,
            json!({"id": Uuid::new_v4(), "routine": Uuid::new_v4()}),
            30
        )
        .err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 3);

    // Scoped clear removes only `first`'s pending cards and replays cleanly at a later `now`.
    let one_id = Uuid::new_v4();
    let one = invoke(&mut f, json!({"id": one_id, "routine": first.id}), 40).unwrap();
    assert_eq!(one, json!({"cleared": 2, "routine": first.id}));
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 1);

    let replayed = invoke(&mut f, json!({"id": one_id, "routine": first.id}), 45).unwrap();
    assert_eq!(
        replayed, one,
        "retry at a later timestamp replays exact count"
    );

    // Unscoped clear removes every remaining pending routine review for this Bot.
    let all_id = Uuid::new_v4();
    let all = invoke(&mut f, json!({"id": all_id}), 50).unwrap();
    assert_eq!(all, json!({"cleared": 1, "routine": null}));
    assert_eq!(f.db.routine_reviews(&f.who, f.bot, None).unwrap().count, 0);

    // Replaying the unscoped clear at a later timestamp still reports 1.
    let all_replayed = invoke(&mut f, json!({"id": all_id}), 60).unwrap();
    assert_eq!(all_replayed, json!({"cleared": 1, "routine": null}));
}
