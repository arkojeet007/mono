// SPDX-License-Identifier: MPL-2.0
use super::*;

fn create(workspace: Uuid, bots: Vec<Uuid>, lead: Uuid) -> Command {
    Command::Change {
        id: Uuid::new_v4(),
        action: person::Change::CreateRoom {
            workspace,
            title: "مرحبا · 調査".into(),
            bots,
            lead,
        },
    }
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn cloud_room_claims_bind_each_member_to_its_own_main_chat_without_owner_access() {
    use crate::bot_worker::runtime::preview::peers::room_packet;
    use crate::carrier::{owner_conversation, room_conversation};
    let mut f = Fixture::new(0);
    let owner = Uuid::new_v4();
    f.person.owner = owner.to_string();
    f.person.sender = format!("person:{owner}");
    for _ in 0..3 {
        f.add();
    }
    let (a, b) = (f.bots[0], f.bots[1]);
    let created = f
        .action(create(f.workspace.as_uuid(), vec![a.0, b.0], a.0))
        .unwrap();
    let thread: person::Thread = serde_json::from_value(created["answer"].clone()).unwrap();
    assert_eq!(
        room_conversation(&f.db, f.bots[2].0, thread.id).unwrap(),
        None
    );
    for (bot, main) in [a, b] {
        assert_eq!(owner_conversation(&f.db, bot, thread.id).unwrap(), None);
        assert_eq!(
            room_conversation(&f.db, bot, thread.id).unwrap(),
            Some((owner, main))
        );
        f.follow(thread.id, a.0, if bot == a.0 { vec![] } else { vec![bot] })
            .unwrap();
        let delivery = f.claim(bot, thread.id);
        let packet = room_packet(&delivery, bot, owner, thread.id).unwrap();
        assert_eq!(packet["peer"], true);
        assert!(
            packet["text"]
                .as_str()
                .unwrap()
                .ends_with("Another request")
        );
        f.publish(&delivery);
    }
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn cloud_room_handoff_reaches_the_named_member_once_and_stays_in_the_room() {
    exercise_cloud_room_handoff(false);
    exercise_cloud_room_handoff(true);
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
fn exercise_cloud_room_handoff(follow_up: bool) {
    use crate::bot_worker::runtime::preview::peers::{self, SendRequest, room_packet};
    use std::sync::{Arc, Mutex};
    let mut f = Fixture::new(0);
    let owner = Uuid::new_v4();
    f.person.owner = owner.to_string();
    f.person.sender = format!("person:{owner}");
    f.add();
    f.add();
    let (a, b) = (f.bots[0].0, f.bots[1].0);
    let created = f
        .action(create(f.workspace.as_uuid(), vec![a, b], a))
        .unwrap();
    let thread: person::Thread = serde_json::from_value(created["answer"].clone()).unwrap();
    let room = thread.id;
    let body = if follow_up {
        "Can you ask Fixture to tell you a joke and you rank it from 1 to 10 in how funny it is?"
            .to_owned()
    } else {
        format!(
            "[[koru://bot/{a}#Lead]] send a message to Fixture, asking them to introduce themselves."
        )
    };
    f.action(Command::Send {
        workspace: None,
        from_card: None,
        envelope: Envelope {
            id: Uuid::new_v4(),
            thread: Some(room),
            to: a,
            mentions: if follow_up { vec![] } else { vec![a] },
            body,
            in_reply_to: None,
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: ReplyTo::Thread,
        },
    })
    .unwrap();
    let (worker, secret) = f.session(room, a);
    let session = f.db.session_head(worker, room).unwrap().unwrap();
    let d =
        f.db.claim_session_messages(worker, session, Resume::Rebuilt, 65536, 4)
            .unwrap()
            .unwrap();
    f.db.delivery_accepted(d.turn, d.id).unwrap();
    room_packet(&d, a, owner, room).unwrap();
    let request = SendRequest::room(&d, a, owner).unwrap();
    let fixture = Arc::new(Mutex::new(f));
    let door = fixture.clone();
    let call: peers::Call = Arc::new(move |bytes| {
        let cmd: Value = serde_json::from_slice(bytes).unwrap();
        Some(
            door.lock()
                .unwrap()
                .invoke(
                    worker,
                    &secret,
                    cmd["name"].as_str().unwrap(),
                    &cmd["arguments"],
                )
                .unwrap(),
        )
    });
    assert!(request.handoff(&call, a, room).0);
    assert!(request.handoff(&call, a, room).0);
    let mut f = fixture.lock().unwrap();
    f.publish(&d);
    let next = f.claim(b, room);
    assert_eq!(next.work.len(), 1);
    assert_eq!(next.work[0].sender, a.to_string());
    let packet = room_packet(&next, b, owner, room).unwrap();
    assert!(packet["text"].as_str().unwrap().ends_with(if follow_up {
        "@Fixture, tell you a joke"
    } else {
        "@Fixture, introduce themselves."
    }));
    assert!(SendRequest::room(&next, b, owner).is_none());
    f.publish(&next);
    if follow_up {
        let returned = f.claim(a, room);
        let packet = room_packet(&returned, a, owner, room).unwrap();
        let text = packet["text"].as_str().unwrap();
        assert!(
            text.contains("Synthetic answer")
                && text.ends_with("rank it from 1 to 10 in how funny it is")
        );
        assert!(SendRequest::room(&returned, a, owner).is_none());
        f.publish(&returned);
    }
    assert_eq!(f.count("SELECT count(*) FROM inbox"), 0);
}

#[test]
fn mixed_room_inbox_stops_startup_and_claim_even_for_the_ordinary_first_recipient() {
    let mut f = Fixture::new(2);
    let (a, b) = (f.bots[0].0, f.bots[1].0);
    let created = f
        .action(create(f.workspace.as_uuid(), vec![a, b], a))
        .unwrap();
    let thread: person::Thread = serde_json::from_value(created["answer"].clone()).unwrap();
    let message = f.follow(thread.id, a, vec![a, b]).unwrap();
    f.db.connection
        .execute(
            "UPDATE messages SET payload=CAST(json_set(CAST(payload AS TEXT),
        '$.workspace',?2,'$.global_recipients',json_array(?3)) AS BLOB) WHERE id=?1",
            rusqlite::params![
                message.to_string(),
                Uuid::new_v4().to_string(),
                b.to_string()
            ],
        )
        .unwrap();
    for scope in ["profile", "workspace"] {
        f.db.connection
            .execute(
                "UPDATE bots SET scope=?1 WHERE id=?2",
                [scope, &b.to_string()],
            )
            .unwrap();
        assert_eq!(
            Error::from(crate::database::compatibility::preflight(&f.db.connection).unwrap_err()),
            Error::SchemaTooNew
        );
        assert_eq!(
            f.db.claim_messages(
                a,
                thread.id,
                Uuid::new_v4(),
                Uuid::new_v4(),
                Resume::Rebuilt,
                65536,
                6
            )
            .err(),
            Some(Error::SchemaTooNew)
        );
        assert_eq!(f.count("SELECT count(*) FROM turns"), 0);
        assert_eq!(f.count("SELECT count(*) FROM inbox"), 2);
    }
}

#[test]
fn create_room_is_receipted_once_and_routes_to_the_lead_then_the_last_speaker() {
    let mut f = Fixture::new(2);
    let (a, b) = (f.bots[0].0, f.bots[1].0);
    let command = create(f.workspace.as_uuid(), vec![a, b], b);
    let before = f.db.assign_summary_rev();
    let first = f.action(command.clone()).unwrap();
    assert_eq!(first["replayed"], false);
    let thread: person::Thread = serde_json::from_value(first["answer"].clone()).unwrap();
    let room = thread.room.unwrap();
    assert_eq!(room.lead_bot, Some(b));
    assert_eq!(room.last_active_bot, None);
    assert_eq!(room.participants.len(), 2);
    assert_eq!(thread.title, "مرحبا · 調査");
    assert_eq!(f.db.assign_summary_rev(), before + 1);
    assert_eq!(f.count("SELECT count(*) FROM messages"), 0);
    assert_eq!(f.count("SELECT count(*) FROM thread_assignments"), 0);
    assert_eq!(f.count("SELECT count(*) FROM inbox"), 0);

    let replay = f.action(command.clone()).unwrap();
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["answer"], first["answer"]);
    let mut changed = command;
    let Command::Change {
        action: person::Change::CreateRoom { lead, .. },
        ..
    } = &mut changed
    else {
        unreachable!()
    };
    *lead = a;
    assert_eq!(f.action(changed), Err(Error::Conflict));
    assert_eq!(f.count("SELECT count(*) FROM room_floor"), 1);
    assert_eq!(f.db.assign_summary_rev(), before + 1);

    for (mentions, speaker) in [(vec![], b), (vec![a], a), (vec![], a)] {
        let message = f.follow(thread.id, b, mentions).unwrap();
        let delivery = f.claim(speaker, thread.id);
        assert_eq!(delivery.work[0].id, message);
        f.publish(&delivery);
    }
}

#[test]
fn create_room_keeps_the_thread_title_limit_in_unicode_characters() {
    let mut f = Fixture::new(2);
    let (a, b) = (f.bots[0].0, f.bots[1].0);
    let workspace = f.workspace.as_uuid();
    let id = Uuid::new_v4();
    let with_title = |title| Command::Change {
        id,
        action: person::Change::CreateRoom {
            workspace,
            title,
            bots: vec![a, b],
            lead: a,
        },
    };
    for title in ["  ".to_owned(), "部".repeat(257)] {
        assert_eq!(f.action(with_title(title)), Err(Error::InvalidRequest));
    }
    let title = "部".repeat(256);
    let reply = f.action(with_title(title.clone())).unwrap();
    assert_eq!(reply["answer"]["title"], title);
    assert_eq!(f.count("SELECT count(*) FROM room_floor"), 1);
}

#[test]
fn create_room_checks_all_members_and_the_current_owner_even_on_replay() {
    let mut f = Fixture::new(9);
    let (a, b, c) = (f.bots[0].0, f.bots[1].0, f.bots[2].0);
    let workspace = f.workspace.as_uuid();
    for (members, lead) in [
        (vec![], a),
        (vec![a], a),
        (vec![a, b, b], a),
        (vec![a, Uuid::nil()], a),
        (f.bots.iter().map(|bot| bot.0).collect(), a),
        (vec![a, b], c),
    ] {
        assert_eq!(
            f.action(create(workspace, members, lead)),
            Err(Error::InvalidRequest)
        );
    }
    let command = create(
        workspace,
        f.bots.iter().take(8).map(|bot| bot.0).collect(),
        a,
    );
    f.workspace = koru_delegate_core::WorkspaceId::new();
    f.add();
    let other = f.bots.last().unwrap().0;
    assert_eq!(
        f.action(create(workspace, vec![a, other], a)),
        Err(Error::NotAllowed)
    );
    let owner = std::mem::replace(&mut f.person.owner, "other".into());
    assert_eq!(f.action(command.clone()), Err(Error::NotAllowed));
    assert_eq!(f.count("SELECT count(*) FROM room_floor"), 0);
    f.person.owner = owner;
    let reply = f.action(command.clone()).unwrap();
    assert_eq!(
        reply["answer"]["room"]["participants"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    f.action(Command::Change {
        id: Uuid::new_v4(),
        action: person::Change::BotLifecycle {
            bot: b,
            revision: 1,
            lifecycle: person::Lifecycle::Archived,
            source: None,
        },
    })
    .unwrap();
    assert_eq!(f.action(command), Err(Error::NotAllowed));
    assert_eq!(
        f.action(create(workspace, vec![a, b], a)),
        Err(Error::NotAllowed)
    );
    assert_eq!(f.count("SELECT count(*) FROM room_floor"), 1);
}

#[test]
fn create_room_rolls_back_every_step_including_the_receipt() {
    let mut f = Fixture::new(2);
    let (a, b) = (f.bots[0].0, f.bots[1].0);
    let command = create(f.workspace.as_uuid(), vec![a, b], a);
    let counts = |f: &Fixture| {
        [
            f.count("SELECT count(*) FROM threads"),
            f.count("SELECT count(*) FROM participants"),
            f.count("SELECT count(*) FROM conversation_settings"),
            f.count("SELECT count(*) FROM room_floor"),
            f.count("SELECT count(*) FROM receipts"),
        ]
    };
    let before = counts(&f);
    let rev = f.db.assign_summary_rev();
    for (table, condition) in [
        ("threads", String::new()),
        ("participants", "WHEN NEW.kind='person'".into()),
        ("conversation_settings", format!("WHEN NEW.bot='{a}'")),
        ("participants", format!("WHEN NEW.participant='{b}'")),
        ("conversation_settings", format!("WHEN NEW.bot='{b}'")),
        ("room_floor", String::new()),
        ("receipts", String::new()),
    ] {
        f.db.connection
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER fail_create AFTER INSERT ON {table} {condition}
             BEGIN SELECT RAISE(ABORT,'injected failure'); END;"
            ))
            .unwrap();
        assert_eq!(
            f.action(command.clone()),
            Err(Error::StorageUnavailable),
            "{table} {condition}"
        );
        assert_eq!(counts(&f), before, "{table} {condition}");
        assert_eq!(f.db.assign_summary_rev(), rev);
        f.db.connection
            .execute_batch("DROP TRIGGER fail_create")
            .unwrap();
    }
    assert_eq!(f.action(command).unwrap()["replayed"], false);
    assert_eq!(
        counts(&f),
        [
            before[0] + 1,
            before[1] + 3,
            before[2] + 2,
            before[3] + 1,
            before[4] + 1
        ]
    );
}
