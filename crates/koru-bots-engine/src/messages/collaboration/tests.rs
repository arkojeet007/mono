// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{authority::Binding, person};
mod branches;
mod returns;
mod rooms;

struct Fixture {
    db: Database,
    person: Person,
    workspace: koru_delegate_core::WorkspaceId,
    bots: Vec<(Uuid, Uuid)>,
}
impl Fixture {
    fn new(count: usize) -> Self {
        let mut f = Self {
            db: Database::in_memory().unwrap(),
            person: Person {
                owner: "fixture-owner".into(),
                sender: "fixture-person".into(),
            },
            workspace: koru_delegate_core::WorkspaceId::new(),
            bots: vec![],
        };
        for _ in 0..count {
            f.add();
        }
        f
    }
    fn add(&mut self) {
        let bot = Uuid::new_v4();
        let d = person::Definition {
            name: "Fixture".into(),
            avatar: None,
            configuration: crate::configuration::Configuration {
                fresh_session: false,
                folder_since_ms: None,
                switched_at_ms: None,
                provider: "codex".parse().unwrap(),
                selection: Default::default(),
                working_folder: None,
            },
            access: koru_delegate_core::CapturedBotPolicy {
                workspace: self.workspace,
                destination: self.workspace,
                access: koru_delegate_core::BotAccess::Workspace,
                selected_pages: Default::default(),
                connections: Default::default(),
            },
            role: None,
            knowledge: vec![],
            memory: None,
        };
        let created =
            person::change::create(&self.db.connection, &self.person, bot, &d, 1).unwrap();
        self.bots.push((
            bot,
            serde_json::from_value(created["main_thread"].clone()).unwrap(),
        ));
    }
    fn send(&mut self, body: String) -> Accepted {
        self.db
            .accept_message(
                &self.person,
                &Envelope {
                    mentions: Vec::new(),
                    id: Uuid::new_v4(),
                    to: self.bots[0].0,
                    thread: Some(self.bots[0].1),
                    in_reply_to: None,
                    body,
                    attachments: vec![],
                    references: vec![],
                    deadline_ms: None,
                    reply_to: ReplyTo::Thread,
                },
                2,
            )
            .unwrap()
            .answer
    }
    fn claim(&mut self, bot: Uuid, thread: Uuid) -> Delivery {
        let d = self
            .db
            .claim_messages(
                bot,
                thread,
                Uuid::new_v4(),
                Uuid::new_v4(),
                Resume::Rebuilt,
                65536,
                3,
            )
            .unwrap()
            .unwrap();
        self.db.delivery_accepted(d.turn, d.id).unwrap();
        d
    }
    fn identity(&self, d: &Delivery, bot: Uuid, thread: Uuid) -> Resolution {
        Resolution {
            task: None,
            scope: self.person.owner.clone(),
            bot,
            thread,
            binding: Binding {
                id: Uuid::new_v4(),
                turn: d.turn,
            },
            captured_grant: json!({}),
            current_grant: json!({}),
        }
    }
    fn ask(&mut self, d: &Delivery, from: (Uuid, Uuid), to: Uuid) -> (Ask, Value) {
        let request = Ask {
            id: Uuid::new_v4(),
            to,
            source_message: d.work[0].id,
            body: "Synthetic request".into(),
            thread: None,
            deadline_ms: None,
        };
        let identity = self.identity(d, from.0, from.1);
        let result = ask(&mut self.db, &identity, &request, 4).unwrap();
        (request, result)
    }
    fn publish(&mut self, d: &Delivery) -> Receipt<Published> {
        self.db
            .publish_reply(
                &Publish {
                    command: Uuid::new_v4(),
                    turn: d.turn,
                    body: "Synthetic answer".into(),
                    outputs: vec![],
                    stats: None,
                },
                5,
            )
            .unwrap()
    }
    fn count(&self, sql: &str) -> u64 {
        self.db.connection.query_row(sql, [], |r| r.get(0)).unwrap()
    }
}

#[test]
fn side_answer_continues_origin_without_holding_asking_turn_or_reply_loop() {
    let mut f = Fixture::new(2);
    f.send("begin".into());
    let a = f.bots[0];
    let b = f.bots[1];
    let first = f.claim(a.0, a.1);
    let (request, sent) = f.ask(&first, a, b.0);
    let side: Uuid = serde_json::from_value(sent["thread"].clone()).unwrap();
    assert_ne!(side, a.1);
    assert_eq!(
        f.count("SELECT count(*) FROM turns WHERE state='running'"),
        1
    );
    let identity = f.identity(&first, a.0, a.1);
    assert_eq!(ask(&mut f.db, &identity, &request, 6).unwrap(), sent);
    let mut conflict = request.clone();
    conflict.body.push('!');
    assert_eq!(
        ask(&mut f.db, &identity, &conflict, 6).err(),
        Some(Error::Conflict)
    );
    f.publish(&first);
    let second = f.claim(b.0, side);
    let answer = f.publish(&second).answer.message;
    let continuation = f.claim(a.0, a.1);
    assert_eq!(continuation.work[0].id, answer);
    assert_eq!(continuation.work[0].sender, b.0.to_string());
    assert_eq!(f.count("SELECT count(*) FROM inbox"), 1);
    f.publish(&continuation);
    assert_eq!(f.count("SELECT count(*) FROM inbox"), 0);
    assert_eq!(f.count("SELECT count(*) FROM bot_dispatches"), 1);
}

#[cfg(all(windows, feature = "cloud-bot-preview"))]
#[test]
fn vm_accepts_both_sides_of_real_dispatch_and_subsequent_owner_chat() {
    use crate::bot_worker::runtime::preview::{peers::packet, project};
    let mut f = Fixture::new(0);
    let owner = Uuid::new_v4();
    f.person.sender = format!("person:{owner}");
    f.add();
    f.add();
    let a = f.bots[0];
    let b = f.bots[1];
    f.send("private owner instructions".into());
    let first = f.claim(a.0, a.1);
    assert!(packet(&first, a.0, a.1).is_none());
    let (_, sent) = f.ask(&first, a, b.0);
    let side = serde_json::from_value(sent["thread"].clone()).unwrap();
    f.publish(&first);
    let ask = f.claim(b.0, side);
    let frame = packet(&ask, b.0, side).unwrap();
    assert_eq!(
        frame,
        json!({"peer":true,"turn":ask.turn.id,"text":"Synthetic request","history":[]})
    );
    assert!(project(&ask, b.0, owner, side).is_none());
    f.publish(&ask);
    // The owner types while a reply from the side thread is queued.
    f.send("next".into());
    let answer =
        f.db.claim_bounded(
            a.0,
            a.1,
            Uuid::new_v4(),
            Uuid::new_v4(),
            &Resume::Rebuilt,
            65536,
            6,
            1,
            None,
            Default::default(),
        )
        .unwrap()
        .unwrap();
    f.db.delivery_accepted(answer.turn, answer.id).unwrap();
    assert_eq!(
        packet(&answer, a.0, a.1).unwrap(),
        json!({"peer":true,"turn":answer.turn.id,"text":"Synthetic answer","history":[]})
    );
    f.publish(&answer);
    let next = f.claim(a.0, a.1);
    assert_eq!(project(&next, a.0, owner, a.1).unwrap()["text"], "next");
    assert_eq!(f.count("SELECT count(*) FROM bot_dispatches"), 1);
}

/// **A Bot named in a message is a reference, not a recipient** (Steven,
/// 2026-11-23): only the conversation's own Bot is asked, and the Bots it
/// names do not join the conversation. The words keep the names for the
/// Bot to read; asking them is its own work.
#[test]
fn mentions_are_references_and_only_the_conversations_bot_answers() {
    let mut f = Fixture::new(3);
    let a = f.bots[0];
    let b = f.bots[1];
    let c = f.bots[2];
    let named = f.send(format!(
        "Ask [[koru://bot/{}#Second]] and [[koru://bot/{}#Third]] what they do",
        b.0, c.0
    ));
    assert_eq!(f.count("SELECT count(*) FROM inbox"), 1, "one recipient");
    assert_eq!(
        f.count(&format!(
            "SELECT count(*) FROM obligations WHERE bot='{}'",
            a.0
        )),
        1,
        "the conversation's own Bot"
    );
    for (bot, _) in [b, c] {
        assert_eq!(
            f.count(&format!(
                "SELECT count(*) FROM participants WHERE thread='{}' AND participant='{bot}'",
                a.1
            )),
            0,
            "a named Bot does not join"
        );
    }
    let turn = f.claim(a.0, a.1);
    assert_eq!(turn.work[0].id, named.message);
    assert!(
        turn.work[0].content.body.contains("koru://bot/"),
        "the names stay"
    );
    f.publish(&turn);
    assert_eq!(f.count("SELECT count(*) FROM inbox"), 0);
}

#[test]
fn stopped_trashed_or_expired_origin_keeps_answer_without_wake() {
    for reason in ["stop", "trash", "deadline"] {
        let mut f = Fixture::new(2);
        f.send("begin".into());
        let a = f.bots[0];
        let b = f.bots[1];
        let first = f.claim(a.0, a.1);
        let request = Ask {
            id: Uuid::new_v4(),
            to: b.0,
            source_message: first.work[0].id,
            body: "work".into(),
            thread: None,
            deadline_ms: if reason == "deadline" { Some(4) } else { None },
        };
        let identity = f.identity(&first, a.0, a.1);
        let sent = ask(&mut f.db, &identity, &request, 4).unwrap();
        let side = serde_json::from_value(sent["thread"].clone()).unwrap();
        let second = f.claim(b.0, side);
        match reason {
            "stop" => {
                f.db.stop_turn(&f.person, Uuid::new_v4(), first.turn, 4)
                    .unwrap();
            }
            "trash" => {
                f.db.connection
                    .execute(
                        "UPDATE threads SET lifecycle='trashed' WHERE id=?1",
                        [a.1.to_string()],
                    )
                    .unwrap();
            }
            _ => (),
        }
        f.publish(&second);
        assert_eq!(
            f.count("SELECT count(*) FROM obligations WHERE state='owed'"),
            0
        );
        assert!(
            f.db.read_messages_for_bot(b.0, side, 0)
                .unwrap()
                .iter()
                .any(|m| m.content.body == "Synthetic answer")
        );
    }
}

#[test]
fn asks_check_work_identity_owner_workspace_permission_and_roll_back() {
    let mut f = Fixture::new(2);
    f.send("begin".into());
    let a = f.bots[0];
    let b = f.bots[1];
    let first = f.claim(a.0, a.1);
    let identity = f.identity(&first, a.0, a.1);
    let mut request = Ask {
        id: Uuid::new_v4(),
        to: b.0,
        source_message: Uuid::new_v4(),
        body: "work".into(),
        thread: None,
        deadline_ms: None,
    };
    assert_eq!(
        ask(&mut f.db, &identity, &request, 4).err(),
        Some(Error::NotAllowed)
    );
    request.source_message = first.work[0].id;
    f.db.connection
        .execute("UPDATE bots SET may_ask=0 WHERE id=?1", [a.0.to_string()])
        .unwrap();
    assert_eq!(
        ask(&mut f.db, &identity, &request, 4).err(),
        Some(Error::NotAllowed)
    );
    f.db.connection
        .execute("UPDATE bots SET may_ask=1 WHERE id=?1", [a.0.to_string()])
        .unwrap();
    f.db.connection
        .execute(
            "UPDATE bots SET owner='foreign' WHERE id=?1",
            [b.0.to_string()],
        )
        .unwrap();
    assert_eq!(
        ask(&mut f.db, &identity, &request, 4).err(),
        Some(Error::NotAllowed)
    );
    f.db.connection
        .execute(
            "UPDATE bots SET owner=?1 WHERE id=?2",
            params![f.person.owner, b.0.to_string()],
        )
        .unwrap();
    f.db.connection.execute_batch("CREATE TEMP TRIGGER fail_dispatch BEFORE INSERT ON bot_dispatches BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(ask(&mut f.db, &identity, &request, 4).is_err());
    assert_eq!(f.count("SELECT count(*) FROM threads"), 2);
    assert_eq!(f.count("SELECT count(*) FROM inbox"), 1);
    assert_eq!(f.count("SELECT count(*) FROM turn_recipients"), 0);
}

/// **No cap on how many Bots** (Steven, 2026-11-29: "Are we capping the
/// number of bots? If yes, let's not."): one turn asks eight Bots, and a
/// chain of asks through new threads reaches all of them.
#[test]
fn any_number_of_bots_in_one_turn_and_across_new_threads() {
    let mut f = Fixture::new(10);
    f.send("begin".into());
    let a = f.bots[0];
    let first = f.claim(a.0, a.1);
    for i in 1..=9 {
        let to = f.bots[i].0;
        assert_eq!(f.ask(&first, a, to).1["status"], "accepted", "Bot {i}");
    }
    let mut f = Fixture::new(10);
    f.send("begin".into());
    let mut current = f.bots[0];
    for index in 1..=9 {
        let d = f.claim(current.0, current.1);
        let to = f.bots[index].0;
        let sent = f.ask(&d, current, to).1;
        assert_eq!(sent["status"], "accepted", "Bot {index}");
        current = (to, serde_json::from_value(sent["thread"].clone()).unwrap());
    }
    assert_eq!(f.count("SELECT count(*) FROM bot_chains"), 1);
}

#[test]
fn twenty_bot_messages_survive_new_threads_and_person_intervention_resets() {
    let mut f = Fixture::new(3);
    f.send("begin".into());
    let a = f.bots[0];
    let b = f.bots[1];
    let first = f.claim(a.0, a.1);
    let mut side = None;
    for _ in 0..20 {
        let sent = f.ask(&first, a, b.0).1;
        assert_eq!(sent["status"], "accepted");
        side.get_or_insert_with(|| serde_json::from_value::<Uuid>(sent["thread"].clone()).unwrap());
    }
    let (refused, answer) = f.ask(&first, a, b.0);
    assert_eq!(answer["code"], "bot_chain_limit");
    // The allowance is the sender's: another Bot in the exchange still has
    // all of its own.
    let side = (b.0, side.unwrap());
    let asked = f.claim(side.0, side.1);
    assert_eq!(f.ask(&asked, side, f.bots[2].0).1["status"], "accepted");
    f.send("person intervenes".into());
    let identity = f.identity(&first, a.0, a.1);
    assert_eq!(
        ask(&mut f.db, &identity, &refused, 7).unwrap(),
        answer,
        "refusal receipt stays immutable"
    );
    assert_eq!(f.ask(&first, a, b.0).1["status"], "accepted");
}

/// **Delete forever** (Steven, 2026-11-24): a Bot in Trash goes with every
/// row the engine kept for it. A conversation another Bot still takes part
/// in stays, held by that Bot, with the deleted Bot's messages in it; once
/// no Bot is left in it, it goes too. Nothing dangles.
#[test]
fn delete_forever_keeps_a_shared_conversation_until_its_last_bot_goes() {
    let mut f = Fixture::new(2);
    f.send("begin".into());
    let a = f.bots[0];
    let b = f.bots[1];
    let first = f.claim(a.0, a.1);
    let (_, sent) = f.ask(&first, a, b.0);
    let side: Uuid = serde_json::from_value(sent["thread"].clone()).unwrap();
    f.publish(&first);
    let second = f.claim(b.0, side);
    f.publish(&second);
    let continuation = f.claim(a.0, a.1);
    f.publish(&continuation);
    let dangling = |f: &Fixture| {
        f.db.connection
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .query_map([], |_| Ok(()))
            .unwrap()
            .count()
    };
    let purge = |f: &mut Fixture, bot: Uuid, command: Uuid| {
        person::purge::bot(&mut f.db, &f.person, command, bot, 7)
    };

    // Only from Trash.
    assert_eq!(
        purge(&mut f, a.0, Uuid::new_v4()).err(),
        Some(Error::NotAllowed)
    );
    f.db.connection
        .execute(
            "UPDATE bots SET lifecycle='trashed' WHERE id=?1",
            [a.0.to_string()],
        )
        .unwrap();
    // Not another owner's.
    let stranger = Person {
        owner: "other".into(),
        sender: "other".into(),
    };
    assert_eq!(
        person::purge::bot(&mut f.db, &stranger, Uuid::new_v4(), a.0, 7).err(),
        Some(Error::NotAllowed)
    );

    let command = Uuid::new_v4();
    let purged = purge(&mut f, a.0, command).unwrap();
    assert!(!purged.replayed);
    assert!(purged.answer.whole);
    assert_eq!(purged.answer.threads, vec![a.1], "its own conversation");
    assert_eq!(dangling(&f), 0);
    assert_eq!(
        f.count(&format!("SELECT count(*) FROM bots WHERE id='{}'", a.0)),
        0
    );
    assert_eq!(
        f.count(&format!("SELECT count(*) FROM threads WHERE bot='{}'", a.0)),
        0
    );
    for table in [
        "turns",
        "obligations",
        "inbox",
        "credentials",
        "participants",
    ] {
        let column = if table == "participants" {
            "participant"
        } else {
            "bot"
        };
        assert_eq!(
            f.count(&format!(
                "SELECT count(*) FROM {table} WHERE {column}='{}'",
                a.0
            )),
            0,
            "{table}"
        );
    }
    // The shared conversation stays, now the other Bot's, with what the
    // deleted Bot said in it.
    assert_eq!(
        f.count(&format!(
            "SELECT count(*) FROM threads WHERE id='{side}' AND bot='{}'",
            b.0
        )),
        1
    );
    assert_eq!(
        f.count(&format!(
            "SELECT count(*) FROM messages WHERE thread='{side}' AND sender='{}'",
            a.0
        )),
        1
    );
    // Read, it names the deleted Bot as deleted, beside the Bot in it.
    let reply = person::handle(
        &mut f.db,
        &Default::default(),
        &mut Default::default(),
        person::Request {
            profile: None,
            owner: f.person.owner.clone(),
            sender: f.person.sender.clone(),
            command: person::Command::Read {
                query: person::Query::Thread { thread: side },
            },
        },
        8,
    )
    .unwrap();
    let person::Reply(view) = reply;
    let named: Vec<(String, bool)> = view["participants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["bot"].as_str().unwrap().to_owned(),
                p["deleted"].as_bool().unwrap_or(false),
            )
        })
        .collect();
    assert!(named.contains(&(a.0.to_string(), true)), "{named:?}");
    assert!(named.contains(&(b.0.to_string(), false)), "{named:?}");
    // A replay answers as before, though the Bot is gone.
    let again = purge(&mut f, a.0, command).unwrap();
    assert!(again.replayed);
    assert_eq!(again.answer, purged.answer);

    // The last Bot in it goes: so does the conversation.
    f.db.connection
        .execute(
            "UPDATE bots SET lifecycle='trashed' WHERE id=?1",
            [b.0.to_string()],
        )
        .unwrap();
    let last = purge(&mut f, b.0, Uuid::new_v4()).unwrap().answer;
    let mut expected = vec![b.1, side];
    expected.sort();
    assert_eq!(last.threads, expected);
    assert_eq!(dangling(&f), 0);
    for table in ["bots", "threads", "messages", "turns", "bot_dispatches"] {
        assert_eq!(
            f.count(&format!("SELECT count(*) FROM {table}")),
            0,
            "{table}"
        );
    }
}

/// One conversation in Trash goes on its own; the main conversation never
/// does, and the Bot stays.
#[test]
fn delete_forever_of_one_conversation_leaves_the_bot() {
    let mut f = Fixture::new(2);
    f.send("begin".into());
    let a = f.bots[0];
    let b = f.bots[1];
    let first = f.claim(a.0, a.1);
    let (_, sent) = f.ask(&first, a, b.0);
    let side: Uuid = serde_json::from_value(sent["thread"].clone()).unwrap();
    f.publish(&first);
    let main = person::purge::thread(
        &mut f.db,
        &f.person,
        Uuid::new_v4(),
        Some(a.0),
        a.1,
        None,
        7,
    );
    assert_eq!(main.err(), Some(Error::NotAllowed), "never the main one");
    let active = person::purge::thread(
        &mut f.db,
        &f.person,
        Uuid::new_v4(),
        Some(a.0),
        side,
        None,
        7,
    );
    assert_eq!(active.err(), Some(Error::NotAllowed), "only from Trash");
    f.db.connection
        .execute(
            "UPDATE threads SET lifecycle='trashed' WHERE id=?1",
            [side.to_string()],
        )
        .unwrap();
    let purged = person::purge::thread(
        &mut f.db,
        &f.person,
        Uuid::new_v4(),
        Some(a.0),
        side,
        None,
        7,
    )
    .unwrap()
    .answer;
    assert!(!purged.whole);
    assert_eq!(purged.threads, vec![side]);
    assert_eq!(
        f.count(&format!("SELECT count(*) FROM threads WHERE id='{side}'")),
        0
    );
    assert_eq!(f.count("SELECT count(*) FROM bots"), 2);
    assert_eq!(
        f.count(&format!("SELECT count(*) FROM threads WHERE id='{}'", a.1)),
        1
    );
    assert_eq!(f.count("SELECT count(*) FROM bot_dispatches"), 0);
}
