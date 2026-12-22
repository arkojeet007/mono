// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::membership::local_workspace;
use crate::person::lists;
mod ranked;

fn conversation(f: &mut Fixture, at: i64) -> Thread {
    let bot = f.bot.id;
    serde_json::from_value(
        change::apply(
            &mut f.db,
            &f.who,
            Uuid::new_v4(),
            &Change::Conversation {
                bot,
                title: "Side".into(),
            },
            at,
        )
        .unwrap()
        .answer,
    )
    .unwrap()
}
#[test]
fn untitled_threads_show_the_opening_request_without_changing_saved_titles() {
    let mut f = Fixture::new();
    let side = conversation(&mut f, 10);
    f.db.accept_message(
        &f.who,
        &messages::Envelope {
            mentions: Vec::new(),
            id: Uuid::new_v4(),
            to: f.bot.id,
            thread: Some(side.id),
            in_reply_to: None,
            body: "# Review the audience brief\nDetails".into(),
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: messages::ReplyTo::Thread,
        },
        20,
    )
    .unwrap();
    let c = &f.db.connection;
    let title = || {
        lists::conversations(c, &f.who, f.bot.id, None, 10).unwrap()["items"][1]["title"].clone()
    };
    assert_eq!(title(), "Side");
    for placeholder in ["", koru_ai_core::NEW_CHAT_TITLE] {
        c.execute(
            "UPDATE threads SET title=?1 WHERE id=?2",
            rusqlite::params![placeholder, side.id.to_string()],
        )
        .unwrap();
        assert_eq!(title(), "Review the audience brief");
        assert_eq!(read::thread(c, &f.who, side.id).unwrap().title, placeholder);
    }
}

#[test]
fn conversations_keep_main_first_then_recency_and_cursors_skip_no_ties() {
    let mut f = Fixture::new();
    let older = conversation(&mut f, 10);
    let newer = conversation(&mut f, 20);
    let tied = conversation(&mut f, 20);
    let mut expected = vec![newer.id, tied.id];
    expected.sort();
    expected.insert(0, f.bot.main_thread);
    expected.push(older.id);
    let mut after = None;
    let mut actual = vec![];
    loop {
        let value = lists::conversations(&f.db.connection, &f.who, f.bot.id, after, 1).unwrap();
        actual.push(
            serde_json::from_value::<Thread>(value["items"][0].clone())
                .unwrap()
                .id,
        );
        after = serde_json::from_value(value["next"].clone()).unwrap();
        if after.is_none() {
            break;
        }
    }
    assert_eq!(actual, expected);
    let accepted =
        f.db.accept_message(
            &f.who,
            &messages::Envelope {
                mentions: Vec::new(),
                id: Uuid::new_v4(),
                to: f.bot.id,
                thread: Some(older.id),
                in_reply_to: None,
                body: "new activity".into(),
                attachments: vec![],
                references: vec![],
                deadline_ms: None,
                reply_to: messages::ReplyTo::Thread,
            },
            30,
        )
        .unwrap();
    let updated = read::thread(&f.db.connection, &f.who, older.id).unwrap();
    assert_eq!(updated.created_at_ms, 10);
    assert_eq!(updated.updated_at_ms, 30);
    let page = lists::conversations(&f.db.connection, &f.who, f.bot.id, None, 100).unwrap();
    assert_eq!(page["items"][1]["id"], older.id.to_string());
    f.db.connection.execute_batch("CREATE TRIGGER fail_new_message AFTER INSERT ON messages BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert!(
        f.db.accept_message(
            &f.who,
            &messages::Envelope {
                mentions: Vec::new(),
                id: Uuid::new_v4(),
                to: f.bot.id,
                thread: Some(older.id),
                in_reply_to: Some(accepted.answer.message),
                body: "fails".into(),
                attachments: vec![],
                references: vec![],
                deadline_ms: None,
                reply_to: messages::ReplyTo::Thread,
            },
            50
        )
        .is_err()
    );
    assert_eq!(
        read::thread(&f.db.connection, &f.who, older.id)
            .unwrap()
            .updated_at_ms,
        30
    );
}

#[test]
fn tab_list_keeps_between_bot_requests_reachable_without_person_membership() {
    let mut f = Fixture::new();
    let side = conversation(&mut f, 10);
    f.db.connection
        .execute(
            "DELETE FROM participants WHERE thread=?1 AND kind='person'",
            [side.id.to_string()],
        )
        .unwrap();
    let page = lists::conversations(&f.db.connection, &f.who, f.bot.id, None, 1).unwrap();
    assert!(page["next"].is_null());
    f.db.connection
        .execute(
            "UPDATE threads SET kind='between_bots' WHERE id=?1",
            [side.id.to_string()],
        )
        .unwrap();
    let first = lists::conversations(&f.db.connection, &f.who, f.bot.id, None, 1).unwrap();
    let after = serde_json::from_value(first["next"].clone()).unwrap();
    let second = lists::conversations(&f.db.connection, &f.who, f.bot.id, after, 1).unwrap();
    assert_eq!(second["items"][0]["id"], side.id.to_string());
    assert!(second["next"].is_null());
    assert!(read::thread(&f.db.connection, &f.who, side.id).is_ok());
}

#[test]
fn direct_activity_counts_an_unanswered_message_and_ignores_room_updates() {
    let mut f = Fixture::new();
    let home = f.bot.definition.access.workspace.as_uuid();
    f.send(f.bot.main_thread);
    let room = conversation(&mut f, 10).id;
    let c = &f.db.connection;
    c.execute(
        "INSERT INTO room_floor(thread,owner,workspace_id,updated_at_ms) VALUES(?1,?2,?3,10)",
        rusqlite::params![room.to_string(), f.who.owner, home.to_string()],
    )
    .unwrap();
    // Room changes also invalidate each member's main thread.
    c.execute(
        "UPDATE threads SET updated_at_ms=20 WHERE id=?1",
        [f.bot.main_thread.to_string()],
    )
    .unwrap();
    let summaries =
        crate::person::summary::page(c, &f.who, &local_workspace(home), &[f.bot.id.to_string()])
            .unwrap();
    assert_eq!(summaries[&f.bot.id].active_at_ms, 3);
}

#[test]
fn workspace_membership_limits_roster_summaries_activity_and_trash() {
    let mut f = Fixture::new();
    let home = f.bot.definition.access.workspace.as_uuid();
    let trash = conversation(&mut f, 5).id;
    f.db.connection
        .execute(
            "UPDATE threads SET lifecycle='trashed' WHERE id=?1",
            [trash.to_string()],
        )
        .unwrap();
    f.send(f.bot.main_thread);
    let c = &f.db.connection;
    for (workspace, expected) in [(home, 1), (Uuid::new_v4(), 0)] {
        let bots = read::query(
            &f.db,
            &f.who,
            Query::Bots {
                workspace,
                after: None,
                lifecycle: Lifecycle::Active,
            },
        )
        .unwrap();
        let summaries = crate::person::summary::page(
            c,
            &f.who,
            &local_workspace(workspace),
            &[f.bot.id.to_string()],
        )
        .unwrap();
        assert_eq!(summaries.len(), expected);
        for page in [
            bots,
            lists::activity(c, &f.who, workspace).unwrap(),
            lists::trashed(c, &f.who, &local_workspace(workspace), None, 10).unwrap(),
        ] {
            assert_eq!(page["items"].as_array().unwrap().len(), expected);
        }
    }
}

#[test]
fn activity_is_owner_scoped_includes_paused_queue_and_ignores_old_attention() {
    let mut f = Fixture::new();
    let home = f.bot.definition.access.workspace.as_uuid();
    f.change(Change::Pause {
        bot: f.bot.id,
        revision: 1,
        paused: true,
    });
    f.send(f.bot.main_thread);
    let activity = lists::activity(&f.db.connection, &f.who, home).unwrap();
    assert_eq!(activity["items"].as_array().unwrap().len(), 1);
    assert_eq!(activity["items"][0]["needs_you"], false);
    f.db.connection.execute("INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms) VALUES (?1,?2,?3,x'7b7d','needs_you',1,x'7b7d',1)",params![Uuid::new_v4().to_string(),f.bot.main_thread.to_string(),f.bot.id.to_string()]).unwrap();
    assert_eq!(
        lists::activity(&f.db.connection, &f.who, home).unwrap()["items"][0]["needs_you"],
        true
    );
    f.db.connection.execute("INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms) VALUES (?1,?2,?3,x'7b7d','answered',2,x'7b7d',2)",params![Uuid::new_v4().to_string(),f.bot.main_thread.to_string(),f.bot.id.to_string()]).unwrap();
    assert_eq!(
        lists::activity(&f.db.connection, &f.who, home).unwrap()["items"][0]["needs_you"],
        false
    );
    let other = Person {
        owner: "other".into(),
        sender: f.who.sender.clone(),
    };
    assert!(
        lists::activity(&f.db.connection, &other, home).unwrap()["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    f.change(Change::BotLifecycle {
        bot: f.bot.id,
        revision: 2,
        lifecycle: Lifecycle::Trashed,
        source: None,
    });
    assert!(
        lists::activity(&f.db.connection, &f.who, home).unwrap()["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        lists::trashed(&f.db.connection, &f.who, &local_workspace(home), None, 100).unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn activity_excludes_interrupted_and_parked_turns_without_queued_inbox_work() {
    let f = Fixture::new();
    let home = f.bot.definition.access.workspace.as_uuid();
    for (generation, state, details) in [
        (
            1,
            "interrupted",
            br#"{"setup_failure":"run_ended"}"#.as_slice(),
        ),
        (2, "parked", br#"{}"#.as_slice()),
    ] {
        f.db.connection
            .execute(
                "INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms)
                 VALUES (?1,?2,?3,x'7b7d',?4,?5,?6,?5)",
                params![
                    Uuid::new_v4().to_string(),
                    f.bot.main_thread.to_string(),
                    f.bot.id.to_string(),
                    state,
                    generation,
                    details,
                ],
            )
            .unwrap();
        let activity = lists::activity(&f.db.connection, &f.who, home).unwrap();
        assert!(
            activity["items"].as_array().unwrap().is_empty(),
            "stale {state} turn without inbox work must not report as running activity"
        );
    }
}
