// SPDX-License-Identifier: MPL-2.0
//! Synthetic profile and already-authorized placement. Exercise the real
//! acceptance, lifecycle, preview, delivery, publication and recovery paths.
use super::*;
use crate::reach::{Access, Launch, Reach, Task};
use person::ProfileWorkspaces;
mod reads;

fn profile(a: Uuid, b: Uuid) -> ProfileWorkspaces {
    ProfileWorkspaces {
        workspace: a,
        profile: Uuid::new_v4(),
        homes: vec![a, b],
    }
}

#[test]
fn interrupted_wide_ask_loses_its_session_when_sender_or_recipient_evidence_disappears() {
    for lost_sender in [true, false] {
        let mut f = Fixture::new(1);
        let a = f.workspace.as_uuid();
        let chief = f.bots[0].0;
        f.scope(chief, true);
        f.workspace = koru_delegate_core::WorkspaceId::new();
        let b = f.workspace.as_uuid();
        f.add();
        let sender = f.bots[1];
        f.scope(sender.0, true);
        let p = profile(b, a);
        f.direct(&envelope(sender), &p).unwrap();
        let d = f.take_at(sender, &p, limits(b, Reach::Profile));
        let room = f.ask_at(&d, sender, chief, &p).unwrap();
        f.publish(&d);
        let pair = (chief, room);
        let wide = f.take_at(pair, &p, limits(b, Reach::Profile));
        f.db.interrupt_turn(wide.turn).unwrap();
        if lost_sender {
            f.db.connection
                .execute(
                    "UPDATE bots SET lifecycle='trashed' WHERE id=?1",
                    [sender.0.to_string()],
                )
                .unwrap();
            person::purge::bot(&mut f.db, &f.person, Uuid::new_v4(), sender.0, 10).unwrap();
        } else {
            f.db.connection.execute("UPDATE messages SET payload=CAST(json_remove(CAST(payload AS TEXT),'$.global_recipients') AS BLOB) WHERE id=?1",[wide.work[0].id.to_string()]).unwrap();
        }
        f.restart();
        let task = limits(b, Reach::Workspace);
        assert_eq!(
            f.preview_at(pair, &p),
            Some(Launch::Start { task, resume: None })
        );
        let again = f.take_at(pair, &p, task);
        assert_eq!(Task::authorize(task, a, a), Err(Error::NotAllowed));
        f.publish(&again);
    }
}

#[test]
fn assignment_and_conversation_reads_obey_the_live_task() {
    let mut f = Fixture::new(2);
    let a = f.workspace.as_uuid();
    f.workspace = koru_delegate_core::WorkspaceId::new();
    let b = f.workspace.as_uuid();
    f.add();
    let (chief, main) = f.bots[2];
    f.scope(chief, true);
    let scout = f.bots[0].0;
    let p = profile(a, b);
    let other = ProfileWorkspaces {
        workspace: b,
        ..p.clone()
    };
    f.scope(scout, true);
    let foreign = f.directed_room(vec![chief, scout], &other);
    f.scope(scout, false);
    let room = f.directed_room(vec![scout, chief], &p);
    let same = f.directed_room(vec![chief, scout], &p);
    let mut request = f.assignment(1);
    request.assignees = vec![chief];
    request.entity.workspace_id = a;
    let response = f.scoped(Command::Assign { request }, &p).unwrap();
    let assigned: Uuid = serde_json::from_value(response["answer"]["thread"].clone()).unwrap();
    let assigned_turn = f.take_at((chief, assigned), &p, limits(a, Reach::Profile));
    f.publish(&assigned_turn);
    f.direct(&envelope((scout, room)), &p).unwrap();
    let d = f.take_at((scout, room), &p, None);
    f.pass(&d, (scout, room), chief, &p);
    f.publish(&d);
    let (worker, secret) = f.session(room, chief);
    let session = f.db.session_head(worker, room).unwrap().unwrap();
    let sources = f.db.launch_sources(worker, room, 9, Some(&p)).unwrap();
    assert_eq!(sources.limit.as_deref(), Some("Fixture"));
    let delivery =
        f.db.claim_with_provenance(
            chief,
            room,
            worker.incarnation,
            session,
            Resume::Rebuilt,
            65536,
            10,
            None,
            Access {
                proof: Some(&p),
                expected: limits(a, Reach::Workspace),
            },
        )
        .unwrap()
        .unwrap();
    f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    let mut invoke = |name: &str, args: Value, proof: &ProfileWorkspaces| {
        let call = Call::parse(Uuid::new_v4(), name.to_owned(), &encode(&args).unwrap()).unwrap();
        let binding =
            f.db.bind_call(worker, &secret, &call, Uuid::new_v4(), 11)
                .unwrap();
        crate::own_tools::execute_scoped(&mut f.db, &secret, binding.id, &call, 12, Some(proof))
    };
    for (name, args) in [
        ("list_waiting_cards", json!({})),
        ("list_seen", json!({"bot_id":scout})),
        ("list_routines", json!({"bot_id":scout})),
        ("list_conversations", json!({"bot_id":scout})),
        (
            "read_conversation",
            json!({"bot_id":scout,"conversation":room}),
        ),
        ("list_bots", json!({"workspace_id":b})),
    ] {
        assert_eq!(
            invoke(name, args, &p).err(),
            Some(Error::NotAllowed),
            "{name}"
        );
    }
    let list = invoke("list_conversations", json!({}), &p).unwrap();
    let list = list["items"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    for visible in [assigned, same] {
        assert!(list.iter().any(|v| v["id"] == json!(visible)));
    }
    for visible in [assigned, same, room] {
        assert!(invoke("read_conversation", json!({"conversation":visible}), &p).is_ok());
    }
    for hidden in [main, foreign] {
        assert_eq!(
            invoke("read_conversation", json!({"conversation":hidden}), &p).err(),
            Some(Error::NotAllowed)
        );
    }
    let lost = ProfileWorkspaces {
        homes: vec![b],
        ..other
    };
    assert_eq!(
        invoke("read_older_messages", json!({}), &lost).err(),
        Some(Error::NotAllowed)
    );
}

fn limits(workspace: Uuid, reach: Reach) -> Option<Task> {
    Some(Task { workspace, reach })
}

fn envelope((to, thread): (Uuid, Uuid)) -> Envelope {
    Envelope {
        id: Uuid::new_v4(),
        to,
        thread: Some(thread),
        mentions: vec![],
        body: "Synthetic".into(),
        in_reply_to: None,
        attachments: vec![],
        references: vec![],
        deadline_ms: None,
        reply_to: ReplyTo::Thread,
    }
}

impl Fixture {
    fn scope(&mut self, bot: Uuid, global: bool) {
        person::tests::switch(&mut self.db, bot, global);
    }
    fn restart(&mut self) {
        crate::database::compatibility::preflight(&self.db.connection).unwrap();
        self.db.recover_interrupted_turns().unwrap();
    }
    fn payload(&self, message: Uuid) -> Vec<u8> {
        self.db
            .connection
            .query_row(
                "SELECT payload FROM messages WHERE id=?1",
                [message.to_string()],
                |r| r.get(0),
            )
            .unwrap()
    }
    fn scoped(&mut self, command: Command, proof: &ProfileWorkspaces) -> Result<Value, Error> {
        person::handle(
            &mut self.db,
            &crate::observations::LiveEvents::default(),
            &mut crate::questions::Transient::default(),
            person::Request {
                profile: Some(proof.clone()),
                owner: self.person.owner.clone(),
                sender: self.person.sender.clone(),
                command,
            },
            5,
        )
        .map(|reply| reply.0)
    }
    fn direct(&mut self, env: &Envelope, proof: &ProfileWorkspaces) -> Result<Uuid, Error> {
        let response = self.scoped(
            Command::Send {
                workspace: Some(proof.workspace),
                from_card: None,
                envelope: env.clone(),
            },
            proof,
        )?;
        Ok(serde_json::from_value(response["answer"]["message"].clone()).unwrap())
    }
    fn directed_room(&mut self, bots: Vec<Uuid>, proof: &ProfileWorkspaces) -> Uuid {
        let lead = bots[0];
        let value = self
            .scoped(
                Command::Change {
                    id: Uuid::new_v4(),
                    action: person::Change::CreateRoom {
                        workspace: proof.workspace,
                        bots,
                        lead,
                        title: "Synthetic room".into(),
                    },
                },
                proof,
            )
            .unwrap();
        let thread: person::Thread = serde_json::from_value(value["answer"].clone()).unwrap();
        thread.id
    }
    fn preview_at(
        &mut self,
        (bot, thread): (Uuid, Uuid),
        proof: &ProfileWorkspaces,
    ) -> Option<Launch> {
        self.db.preview(bot, thread, 6, Some(proof)).unwrap()
    }
    fn take_at(
        &mut self,
        (bot, thread): (Uuid, Uuid),
        proof: &ProfileWorkspaces,
        expected: Option<Task>,
    ) -> Delivery {
        match self.preview_at((bot, thread), proof) {
            None => assert!(expected.is_none()),
            Some(Launch::Start { task, .. }) => assert_eq!(task, expected),
            Some(Launch::Skip) => panic!("request unexpectedly skipped"),
        }
        let d = self
            .db
            .claim_with_provenance(
                bot,
                thread,
                Uuid::new_v4(),
                Uuid::new_v4(),
                Resume::Rebuilt,
                65536,
                7,
                None,
                Access {
                    proof: Some(proof),
                    expected,
                },
            )
            .unwrap()
            .unwrap();
        self.db.delivery_accepted(d.turn, d.id).unwrap();
        assert_eq!(
            crate::reach::running(&self.db.connection, bot, d.turn.id).unwrap(),
            expected
        );
        d
    }
    fn ask_at(
        &mut self,
        d: &Delivery,
        (bot, thread): (Uuid, Uuid),
        to: Uuid,
        proof: &ProfileWorkspaces,
    ) -> Result<Uuid, Error> {
        let mut who = self.identity(d, bot, thread);
        who.task = crate::reach::running(&self.db.connection, bot, d.turn.id)?;
        let sent = ask_scoped(
            &mut self.db,
            &who,
            &Ask {
                id: Uuid::new_v4(),
                to,
                source_message: d.work[0].id,
                body: "Synthetic request".into(),
                thread: None,
                deadline_ms: None,
            },
            8,
            Some(proof),
        )?;
        Ok(serde_json::from_value(sent["thread"].clone()).unwrap())
    }
    fn pass(
        &mut self,
        d: &Delivery,
        (bot, thread): (Uuid, Uuid),
        to: Uuid,
        proof: &ProfileWorkspaces,
    ) {
        let mut who = self.identity(d, bot, thread);
        who.task = crate::reach::running(&self.db.connection, bot, d.turn.id).unwrap();
        crate::messages::room::tool_scoped(
            &mut self.db,
            &who,
            "handoff_in_room",
            &json!({"request_id":Uuid::new_v4(),"to":to,"body":"Continue"}),
            8,
            Some(proof),
        )
        .unwrap();
    }
}
fn last_notice(f: &Fixture) -> Value {
    let bytes: Vec<u8> =
        f.db.connection
            .query_row(
                "SELECT payload FROM messages WHERE kind='setup_note' ORDER BY rowid DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
    decode::<Value>(&bytes).unwrap()["references"][0].clone()
}

#[test]
fn source_gone_confirmed_removed_or_access_lost_after_restart() {
    for state in ["confirmed", "removed", "revoked"] {
        for interrupt in [false, true] {
            let mut f = Fixture::new(1);
            let a = f.workspace.as_uuid();
            let global = f.bots[0].0;
            f.scope(global, true);
            f.workspace = koru_delegate_core::WorkspaceId::new();
            let b = f.workspace.as_uuid();
            f.add();
            let source = f.bots[1];
            let mut p = profile(b, a);
            f.direct(&envelope(source), &p).unwrap();
            let d = f.take_at(source, &p, None);
            let side = f.ask_at(&d, source, global, &p).unwrap();
            f.publish(&d);
            let pair = (global, side);
            let limited = limits(b, Reach::Workspace);
            if interrupt {
                f.take_at(pair, &p, limited);
            }
            f.db.connection
                .execute(
                    "UPDATE bots SET lifecycle='trashed' WHERE id=?1",
                    [source.0.to_string()],
                )
                .unwrap();
            person::purge::bot(&mut f.db, &f.person, Uuid::new_v4(), source.0, 9).unwrap();
            assert_eq!(f.count("SELECT count(*) FROM bot_dispatches"), 0);
            f.restart();
            p.workspace = a;
            match state {
                "removed" => p.homes = vec![a],
                "revoked" => {
                    p.profile = Uuid::nil();
                    p.homes.clear();
                }
                _ => {
                    let d = f.take_at(pair, &p, limited);
                    assert_eq!(Task::authorize(limited, a, a), Err(Error::NotAllowed));
                    assert!(Task::authorize(limited, a, b).is_ok());
                    f.publish(&d);
                    continue;
                }
            }
            assert_eq!(f.preview_at(pair, &p), Some(Launch::Skip));
            assert_eq!(f.count("SELECT count(*) FROM inbox"), 0);
            assert_eq!(
                f.count("SELECT count(*) FROM turns WHERE state='running'"),
                0
            );
            let notice = last_notice(&f);
            if state == "removed" {
                assert_eq!(notice["notice"], "workspace_untraced");
            } else {
                assert_eq!(notice["notice"], "workspace_unavailable");
                assert_eq!(notice["workspace"], json!(b));
            }
        }
    }
}

#[test]
fn revoked_recipient_cannot_be_reached_by_replaying_an_ask_or_handover() {
    for room in [false, true] {
        let mut f = Fixture::new(1);
        let a = f.workspace.as_uuid();
        f.workspace = koru_delegate_core::WorkspaceId::new();
        let b = f.workspace.as_uuid();
        f.add();
        let (sender, main) = f.bots[0];
        let to = f.bots[1].0;
        f.scope(sender, true);
        f.scope(to, true);
        let p = profile(a, b);
        let lost = ProfileWorkspaces {
            homes: vec![a],
            ..p.clone()
        };
        let thread = if room {
            f.directed_room(vec![sender, to], &p)
        } else {
            main
        };
        f.direct(&envelope((sender, thread)), &p).unwrap();
        let d = f.take_at((sender, thread), &p, limits(a, Reach::Profile));
        let mut who = f.identity(&d, sender, thread);
        who.task = crate::reach::running(&f.db.connection, sender, d.turn.id).unwrap();
        let request = Uuid::new_v4();
        let mut call = |proof: &ProfileWorkspaces| {
            if room {
                crate::messages::room::tool_scoped(
                    &mut f.db,
                    &who,
                    "handoff_in_room",
                    &json!({"request_id":request,"to":to,"body":"Continue"}),
                    8,
                    Some(proof),
                )
            } else {
                ask_scoped(
                    &mut f.db,
                    &who,
                    &Ask {
                        id: request,
                        to,
                        source_message: d.work[0].id,
                        body: "Synthetic request".into(),
                        thread: None,
                        deadline_ms: None,
                    },
                    8,
                    Some(proof),
                )
            }
        };
        let first = call(&p).unwrap();
        assert_eq!(call(&p).unwrap(), first);
        assert_eq!(call(&lost), Err(Error::NotAllowed));
        assert_eq!(f.count("SELECT count(*) FROM bot_dispatches"), 1);
        let cards = f
            .action(Command::Read {
                query: person::Query::Cards {
                    thread,
                    after: None,
                },
            })
            .unwrap();
        let asks: usize = cards["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|card| card["dispatches"].as_array())
            .map(Vec::len)
            .sum();
        assert_eq!(asks, usize::from(!room));
    }
}

#[test]
fn downgraded_asker_keeps_the_answer_but_never_wakes_at_home() {
    let mut f = Fixture::new(2);
    let home = f.workspace.as_uuid();
    let a = Uuid::new_v4();
    let p = profile(a, home);
    let chief = f.bots[0];
    f.scope(chief.0, true);
    let ordinary = f.bots[1].0;
    f.direct(&envelope(chief), &p).unwrap();
    let d = f.take_at(chief, &p, limits(a, Reach::Profile));
    let side = f.ask_at(&d, chief, ordinary, &p).unwrap();
    f.publish(&d);
    f.scope(chief.0, false);
    f.restart();
    let d = f.take_at((ordinary, side), &p, None);
    f.publish(&d);
    f.restart();
    assert_eq!(f.count("SELECT count(*) FROM inbox"), 0);
    let notice = last_notice(&f);
    assert_eq!(notice["notice"], "workspace_unavailable");
    assert_eq!(notice["workspace"], json!(a));
}

#[test]
fn send_workspace_hint_distinguishes_main_and_room_and_is_absent_for_ordinary() {
    let mut f = Fixture::new(2);
    let query = |thread| Command::Read {
        query: person::Query::Thread { thread },
    };
    let a = f.workspace.as_uuid();
    let p = profile(a, Uuid::new_v4());
    let chief = f.bots[0];
    let scout = f.bots[1];
    assert!(
        f.action(query(chief.1))
            .unwrap()
            .get("send_workspace")
            .is_none()
    );
    f.scope(chief.0, true);
    assert_eq!(
        f.action(query(chief.1)).unwrap()["send_workspace"],
        "window"
    );
    let room = f.directed_room(vec![scout.0, chief.0], &p);
    assert_eq!(
        f.action(query(room)).unwrap()["send_workspace"],
        json!({"fixed":a})
    );
}

#[test]
fn made_ordinary_at_home_and_elsewhere_never_redirects() {
    for interrupt in [false, true] {
        for at_home in [true, false] {
            let mut f = Fixture::new(1);
            let pair = f.bots[0];
            let a = f.workspace.as_uuid();
            let b = Uuid::new_v4();
            let w = if at_home { a } else { b };
            let p = ProfileWorkspaces {
                workspace: w,
                ..profile(a, b)
            };
            f.scope(pair.0, true);
            f.direct(&envelope(pair), &p).unwrap();
            if interrupt {
                f.take_at(pair, &p, limits(w, Reach::Profile));
            }
            f.scope(pair.0, false);
            f.restart();
            if at_home {
                let d = f.take_at(pair, &p, None);
                f.publish(&d);
            } else {
                assert_eq!(f.preview_at(pair, &p), Some(Launch::Skip));
                let notice = last_notice(&f);
                assert_eq!(notice["notice"], "workspace_unavailable");
                assert_eq!(notice["workspace"], json!(b));
            }
            assert_eq!(f.count("SELECT count(*) FROM inbox"), 0);
        }
    }
}

#[test]
fn ordinary_bytes_retry_after_switch_same_id_other_workspace_and_three_in_order() {
    let mut f = Fixture::new(1);
    let pair = f.bots[0];
    let a = f.workspace.as_uuid();
    let b = Uuid::new_v4();
    let p = profile(a, b);
    let other = ProfileWorkspaces {
        workspace: b,
        ..p.clone()
    };
    let e = envelope(pair);
    let first = f.direct(&e, &p).unwrap();
    assert_eq!(f.payload(first),br#"{"body":"Synthetic","attachments":[],"references":[],"in_reply_to":null,"deadline_ms":null,"reply_to":"thread"}"#);
    let digest: Vec<u8> =
        f.db.connection
            .query_row(
                "SELECT digest FROM receipts WHERE id=?1",
                [e.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(digest, receipts::digest("accept", &e).unwrap());
    let d = f.claim(pair.0, pair.1);
    f.publish(&d);

    f.scope(pair.0, true);
    f.db.connection
        .execute("UPDATE bots SET paused=1", [])
        .unwrap();
    let e = envelope(pair);
    let one = f.direct(&e, &p).unwrap();
    assert_eq!(f.direct(&e, &other), Err(Error::Conflict));
    let two = f.direct(&envelope(pair), &other).unwrap();
    assert_eq!(f.direct(&e, &p).unwrap(), one);
    let three = f.direct(&envelope(pair), &p).unwrap();
    f.restart();
    assert_eq!(f.count("SELECT count(*) FROM inbox"), 3);
    // Person history, in either direction, projects the recorded request
    // workspace. The legacy message preceding the switch remains unmarked.
    for query in [
        person::Query::History {
            thread: pair.1,
            after: 0,
        },
        person::Query::RecentHistory {
            thread: pair.1,
            before: None,
        },
    ] {
        let history = f.action(Command::Read { query }).unwrap();
        let rows = history.as_array().unwrap();
        for (id, workspace) in [
            (first, None),
            (one, Some(a)),
            (two, Some(b)),
            (three, Some(a)),
        ] {
            let m = rows.iter().find(|row| row["id"] == json!(id)).unwrap();
            assert_eq!(m["workspace"], json!(workspace));
        }
    }
    f.db.connection
        .execute("UPDATE bots SET paused=0", [])
        .unwrap();
    for (message, w) in [(one, a), (two, b), (three, a)] {
        assert!(matches!(
            f.preview_at(pair, &p),
            Some(Launch::Start { resume: None, .. })
        ));
        let d = f.take_at(pair, &p, limits(w, Reach::Profile));
        assert_eq!(d.work.len(), 1);
        assert_eq!(d.work[0].id, message);
        f.publish(&d);
    }
}

#[test]
fn waits_its_turn_and_rechecks_on_take() {
    let mut f = Fixture::new(1);
    let pair = f.bots[0];
    let a = f.workspace.as_uuid();
    let b = Uuid::new_v4();
    let p = profile(a, b);
    let other = ProfileWorkspaces {
        workspace: b,
        ..p.clone()
    };
    f.scope(pair.0, true);
    f.direct(&envelope(pair), &p).unwrap();
    let d = f.take_at(pair, &p, limits(a, Reach::Profile));
    for _ in 0..30 {
        assert!(
            !f.db
                .steer_needs_placement(pair.0, pair.1, d.turn, 7)
                .unwrap()
        );
    }
    f.direct(&envelope(pair), &other).unwrap();
    assert!(
        !f.db
            .steer_needs_placement(pair.0, pair.1, d.turn, 7)
            .unwrap()
    );
    assert!(
        f.db.offer_steer_scoped(d.turn, 65536, 7, Some(&p))
            .unwrap()
            .is_none()
    );
    f.publish(&d);
    let expected = limits(b, Reach::Profile);
    assert_eq!(
        f.preview_at(pair, &p),
        Some(Launch::Start {
            task: expected,
            resume: None
        })
    );
    let revoked = ProfileWorkspaces {
        homes: vec![a],
        ..p.clone()
    };
    let none =
        f.db.claim_with_provenance(
            pair.0,
            pair.1,
            Uuid::new_v4(),
            Uuid::new_v4(),
            Resume::Rebuilt,
            65536,
            7,
            None,
            Access {
                proof: Some(&revoked),
                expected,
            },
        )
        .unwrap();
    assert!(none.is_none());
    let d = f.take_at(pair, &p, expected);
    f.direct(&envelope(pair), &other).unwrap();
    assert!(
        f.db.steer_needs_placement(pair.0, pair.1, d.turn, 7)
            .unwrap()
    );
    assert!(f.db.offer_steer(d.turn, 65536, 7).unwrap().is_none());
    assert!(
        f.db.offer_steer_scoped(d.turn, 65536, 7, Some(&revoked))
            .unwrap()
            .is_none()
    );
    let offered =
        f.db.offer_steer_scoped(d.turn, 65536, 7, Some(&p))
            .unwrap()
            .unwrap();
    f.db.delivery_accepted(d.turn, offered.id).unwrap();
    f.publish(&d);
    f.direct(&envelope(pair), &other).unwrap();
    assert_eq!(
        f.preview_at(pair, &p),
        Some(Launch::Start {
            task: expected,
            resume: Some(d.turn.session)
        })
    );
}

#[test]
fn one_message_for_two_kinds_of_bot_even_with_no_readable_list() {
    for global_named_first in [true, false] {
        // Explicit mentions fix the speaking order. Vary the Room lead
        // independently, never bypass the engine's ordered recipient queue.
        for global_leads in [true, false] {
            for variant in ["intact", "missing", "malformed"] {
                for interrupt in [false, true] {
                    let mut f = Fixture::new(2);
                    let a = f.workspace.as_uuid();
                    let b = Uuid::new_v4();
                    let p = profile(a, b);
                    let (local, global) = (f.bots[0].0, f.bots[1].0);
                    f.scope(global, true);
                    let room = f.directed_room(
                        if global_leads {
                            vec![global, local]
                        } else {
                            vec![local, global]
                        },
                        &p,
                    );
                    let mut e = envelope((if global_named_first { global } else { local }, room));
                    e.mentions = if global_named_first {
                        vec![global, local]
                    } else {
                        vec![local, global]
                    };
                    let message = f.direct(&e, &p).unwrap();
                    let mut value: Value = decode(&f.payload(message)).unwrap();
                    assert_eq!(value["workspace"], json!(a));
                    assert_eq!(value["global_recipients"], json!([global]));
                    if variant == "missing" {
                        value.as_object_mut().unwrap().remove("global_recipients");
                    }
                    if variant == "malformed" {
                        value["global_recipients"] = json!([global, "?"]);
                    }
                    f.db.connection
                        .execute(
                            "UPDATE messages SET payload=?2 WHERE id=?1",
                            params![message.to_string(), encode(&value).unwrap()],
                        )
                        .unwrap();
                    if interrupt && !global_named_first {
                        f.take_at((local, room), &p, None);
                    }
                    f.scope(local, true);
                    f.restart();
                    let mut turns = [
                        (local, Reach::Workspace),
                        (
                            global,
                            if variant == "intact" {
                                Reach::Profile
                            } else {
                                Reach::Workspace
                            },
                        ),
                    ];
                    if global_named_first {
                        turns.reverse();
                    }
                    assert_eq!(turns.map(|(id, _)| id).as_slice(), e.mentions.as_slice());
                    for (bot, reach) in turns {
                        let task = limits(a, reach);
                        let mut d = f.take_at((bot, room), &p, task);
                        if interrupt && (bot == global || global_named_first) {
                            f.restart();
                            d = f.take_at((bot, room), &p, task);
                        }
                        assert_eq!(d.work[0].id, message);
                        assert_eq!(Task::authorize(task, a, b).is_ok(), reach == Reach::Profile);
                        f.publish(&d);
                    }
                    f.floor(room, 0, false);
                }
            }
        }
    }
}

#[test]
fn made_global_with_work_waiting_and_room_batch_across_the_change() {
    for in_room in [true, false] {
        for interrupt in [true, false] {
            let mut f = Fixture::new(2);
            let a = f.workspace.as_uuid();
            let p = profile(a, Uuid::new_v4());
            let (bot, main) = f.bots[0];
            let thread = if in_room {
                f.directed_room(vec![bot, f.bots[1].0], &p)
            } else {
                main
            };
            let pair = (bot, thread);
            let first = f.direct(&envelope(pair), &p).unwrap();
            if interrupt {
                f.take_at(pair, &p, None);
            }
            f.scope(bot, true);
            let second = f.direct(&envelope(pair), &p).unwrap();
            f.restart();
            for (message, reach) in [(first, Reach::Workspace), (second, Reach::Profile)] {
                let task = limits(a, reach);
                assert_eq!(
                    f.preview_at(pair, &p),
                    Some(Launch::Start { task, resume: None })
                );
                let d = f.take_at(pair, &p, task);
                assert_eq!(d.work.iter().map(|m| m.id).collect::<Vec<_>>(), [message]);
                f.publish(&d);
            }
            if in_room {
                f.floor(thread, 0, false);
            }
        }
    }
}

#[test]
fn two_in_one_room_in_both_orders_and_limits_through_two_hops() {
    for wide_first in [true, false] {
        let mut f = Fixture::new(3);
        let a = f.workspace.as_uuid();
        let b = Uuid::new_v4();
        let p = profile(a, b);
        let (local, chief, next) = (f.bots[0].0, f.bots[1].0, f.bots[2].0);
        for bot in [chief, next] {
            f.scope(bot, true);
        }
        let room = f.directed_room(vec![local, chief, next], &p);
        let wide = limits(a, Reach::Profile);
        let limited = limits(a, Reach::Workspace);
        f.direct(&envelope((local, room)), &p).unwrap();
        let d = f.take_at((local, room), &p, None);
        f.pass(&d, (local, room), chief, &p);
        f.publish(&d);
        if wide_first {
            let mut request = envelope((chief, room));
            request.mentions = vec![chief];
            f.direct(&request, &p).unwrap();
        }
        for task in if wide_first {
            [wide, limited]
        } else {
            [limited, wide]
        } {
            if !wide_first && task == wide {
                let mut request = envelope((chief, room));
                request.mentions = vec![chief];
                f.direct(&request, &p).unwrap();
            }
            let d = f.take_at((chief, room), &p, task);
            assert_eq!(d.work.len(), 1);
            f.pass(&d, (chief, room), next, &p);
            f.publish(&d);
            f.restart();
            // Handovers are FIFO behind any earlier autonomous work.
            if !wide_first {
                let d = f.take_at((next, room), &p, task);
                assert_eq!(Task::authorize(task, a, b).is_ok(), task == wide);
                f.publish(&d);
            }
        }
        if wide_first {
            for task in [wide, limited] {
                let d = f.take_at((next, room), &p, task);
                assert_eq!(Task::authorize(task, a, b).is_ok(), task == wide);
                f.publish(&d);
            }
        }
        assert_eq!(f.count("SELECT count(*) FROM bot_dispatches"), 3);
        assert_eq!(f.count("SELECT count(*) FROM inbox"), 0);
    }
}

#[test]
fn wide_asks_ordinary_elsewhere_and_limited_cannot() {
    for wide in [true, false] {
        for interrupt in [true, false] {
            let mut f = Fixture::new(1);
            let a = f.workspace.as_uuid();
            let chief = f.bots[0];
            f.workspace = koru_delegate_core::WorkspaceId::new();
            let b = f.workspace.as_uuid();
            f.add();
            let ordinary = f.bots[1].0;
            let p = profile(a, b);
            f.scope(chief.0, wide);
            f.direct(&envelope(chief), &p).unwrap();
            f.scope(chief.0, true);
            let task = limits(
                a,
                if wide {
                    Reach::Profile
                } else {
                    Reach::Workspace
                },
            );
            if interrupt {
                f.take_at(chief, &p, task);
            }
            f.restart();
            let d = f.take_at(chief, &p, task);
            let result = f.ask_at(&d, chief, ordinary, &p);
            if !wide {
                assert_eq!(result, Err(Error::NotAllowed));
                assert_eq!(f.count("SELECT count(*) FROM bot_dispatches"), 0);
                continue;
            }
            let side = result.unwrap();
            f.publish(&d);
            if interrupt {
                f.take_at((ordinary, side), &p, None);
            }
            f.restart();
            let d = f.take_at((ordinary, side), &p, None);
            let bytes = f.payload(d.work[0].id);
            assert!(decode::<Value>(&bytes).unwrap().get("workspace").is_none());
            assert_eq!(Task::authorize(None, b, a), Err(Error::NotAllowed));
            f.publish(&d);
            if interrupt {
                f.take_at(chief, &p, task);
            }
            f.restart();
            let d = f.take_at(chief, &p, task);
            let value: Value = decode(&f.payload(d.work[0].id)).unwrap();
            assert_eq!(value["workspace"], json!(a));
            assert_eq!(value["global_recipients"], json!([chief.0]));
            f.publish(&d);
            assert_eq!(f.count("SELECT count(*) FROM inbox"), 0);
        }
    }
}
