// SPDX-License-Identifier: MPL-2.0

use super::*;
mod queue;
use crate::authority::{Call, Mint, Secret, Worker};
use crate::messages::assignment::Assignment;
use crate::person::Command;
use koru_ai_core::bots::assignment::EntityOrigin;

mod create;
mod directed;

impl Fixture {
    fn action(&mut self, command: Command) -> Result<Value, Error> {
        person::handle(
            &mut self.db,
            &crate::observations::LiveEvents::default(),
            &mut crate::questions::Transient::default(),
            person::Request {
                profile: None,
                owner: self.person.owner.clone(),
                sender: self.person.sender.clone(),
                command,
            },
            5,
        )
        .map(|reply| reply.0)
    }
    fn assignment(&self, n: usize) -> Assignment {
        Assignment {
            id: Uuid::new_v4(),
            thread: None,
            assignees: self.bots.iter().take(n).map(|b| b.0).collect(),
            entity: EntityOrigin {
                workspace_id: self.workspace.as_uuid(),
                document_id: Uuid::new_v4(),
                node_id: Some(Uuid::new_v4()),
                entity_kind: "task".into(),
                title_snapshot: "Draft".into(),
                excerpt_snapshot: "Synthetic input".into(),
            },
            instructions: "Inspect the document".into(),
            mentions: vec![],
            attachments: vec![],
            supplied_context: vec![],
        }
    }
    fn submit(&mut self, request: Assignment) -> Uuid {
        let result = self.action(Command::Assign { request }).unwrap();
        serde_json::from_value(result["answer"]["thread"].clone()).unwrap()
    }
    fn follow(&mut self, thread: Uuid, to: Uuid, mentions: Vec<Uuid>) -> Result<Uuid, Error> {
        let result = self.action(Command::Send {
            workspace: None,
            from_card: None,
            envelope: Envelope {
                id: Uuid::new_v4(),
                thread: Some(thread),
                to,
                mentions,
                body: "Another request".into(),
                in_reply_to: None,
                attachments: vec![],
                references: vec![],
                deadline_ms: None,
                reply_to: ReplyTo::Thread,
            },
        })?;
        Ok(serde_json::from_value(result["answer"]["message"].clone()).unwrap())
    }
    fn session(&mut self, thread: Uuid, bot: Uuid) -> (Worker, Secret) {
        let worker = Worker {
            bot,
            incarnation: Uuid::new_v4(),
        };
        self.db
            .connection
            .execute(
                "INSERT INTO workers VALUES (?1,?2,1,1)",
                params![bot.to_string(), worker.incarnation.to_string()],
            )
            .unwrap();
        let issued = self
            .db
            .mint_session(
                worker,
                Mint {
                    thread,
                    predecessor: None,
                    command: Uuid::new_v4(),
                },
                2,
            )
            .unwrap();
        (worker, issued.secret.unwrap())
    }
    fn invoke(
        &mut self,
        worker: Worker,
        secret: &Secret,
        name: &str,
        args: &Value,
    ) -> Result<Value, Error> {
        let call = Call::parse(
            Uuid::new_v4(),
            name.into(),
            &serde_json::to_vec(args).unwrap(),
        )?;
        let binding = self
            .db
            .bind_call(worker, secret, &call, Uuid::new_v4(), 5)?;
        crate::own_tools::execute(&mut self.db, secret, binding.id, &call, 5)
    }
    fn floor(&self, thread: Uuid, count: u64, paused: bool) {
        let (actual, reason): (u64, Option<String>) = self
            .db
            .connection
            .query_row(
                "SELECT hop_count,paused_reason FROM room_floor WHERE thread=?1",
                [thread.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(actual, count);
        assert_eq!(reason.as_deref(), paused.then_some("hop_limit"));
    }
    fn settle_four(&mut self, thread: Uuid, bot: Uuid, expected: &[Uuid], pause: bool) {
        assert_eq!(expected.len(), 4);
        for (n, id) in expected.iter().enumerate() {
            let d = self.claim(bot, thread);
            assert_eq!(d.work.iter().map(|m| m.id).collect::<Vec<_>>(), [*id]);
            self.floor(thread, n as u64 + 1, false);
            self.publish(&d);
            self.floor(thread, n as u64 + 1, n == 3 && pause);
        }
        assert!(
            self.db
                .claim_messages(
                    bot,
                    thread,
                    Uuid::new_v4(),
                    Uuid::new_v4(),
                    Resume::Rebuilt,
                    65536,
                    6
                )
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn reservation_freezes_membership_and_explicit_initial_mentions_are_ordered() {
    let mut f = Fixture::new(9);
    let (a, b, c) = (f.bots[0].0, f.bots[1].0, f.bots[2].0);
    for invalid in [vec![], vec![a, a], f.assignment(9).assignees] {
        let mut request = f.assignment(1);
        request.assignees = invalid;
        assert_eq!(
            f.action(Command::Assign { request }).err(),
            Some(Error::InvalidRequest)
        );
    }
    let mut request = f.assignment(2);
    let draft = f
        .action(Command::PrepareAssignment {
            id: request.id,
            assignees: request.assignees.clone(),
            entity: request.entity.clone(),
        })
        .unwrap();
    let thread: Uuid = serde_json::from_value(draft).unwrap();
    assert_eq!(
        f.db.assignment_reviews(&f.person, a, thread).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        f.action(Command::AddParticipant {
            id: Uuid::new_v4(),
            thread,
            bot: c
        })
        .err(),
        Some(Error::NotAllowed)
    );
    let file = crate::attachments::tests::record(thread, 13);
    f.db.stage_attachment(&f.person, &file).unwrap();
    request.attachments.push(file.attachment.id.as_uuid());
    request.thread = Some(thread);
    for invalid in [vec![a, c], vec![b, a], vec![a], vec![a, b, c]] {
        let mut changed = request.clone();
        changed.assignees = invalid;
        assert_eq!(
            f.action(Command::Assign { request: changed }).err(),
            Some(Error::NotAllowed)
        );
    }
    request.mentions = vec![c];
    assert_eq!(
        f.action(Command::Assign {
            request: request.clone()
        })
        .err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        f.count("SELECT count(*) FROM attachments WHERE message IS NULL"),
        1
    );
    request.mentions = vec![b, a];
    assert_eq!(f.submit(request), thread);
    assert_eq!(
        f.count("SELECT count(*) FROM attachments WHERE message IS NOT NULL"),
        1
    );
    let first = f.claim(b, thread);
    assert_eq!(first.work.len(), 1);
    f.publish(&first);
    let next = f.claim(a, thread);
    assert_eq!(next.work[0].id, first.work[0].id);
    f.publish(&next);
    for index in 2..8 {
        let bot = f.bots[index].0;
        let add = Command::AddParticipant {
            id: Uuid::new_v4(),
            thread,
            bot,
        };
        assert_eq!(f.action(add.clone()).unwrap()["replayed"], false);
        assert_eq!(f.action(add).unwrap()["replayed"], true);
    }
    assert_eq!(
        f.action(Command::AddParticipant {
            id: Uuid::new_v4(),
            thread,
            bot: f.bots[8].0
        })
        .err(),
        Some(Error::Conflict)
    );
    assert_eq!(
        f.count("SELECT count(*) FROM messages WHERE kind='setup_note'"),
        6
    );
}

#[test]
fn only_live_profile_proof_grants_cross_workspace_room_admission() {
    let mut f = Fixture::new(1);
    let home = f.workspace;
    f.workspace = koru_delegate_core::WorkspaceId::new();
    f.add();
    let other = f.workspace;
    f.workspace = home;
    let (local, global) = (f.bots[0].0, f.bots[1].0);
    f.db.connection
        .execute(
            "UPDATE bots SET scope='profile' WHERE id=?1",
            [global.to_string()],
        )
        .unwrap();
    assert_eq!(
        permitted(&f.db.connection, local, global),
        Err(Error::NotAllowed)
    );
    assert_eq!(
        permitted(&f.db.connection, global, local),
        Err(Error::NotAllowed)
    );
    let thread = f.submit(f.assignment(1));
    let addition = Command::AddParticipant {
        id: Uuid::new_v4(),
        thread,
        bot: global,
    };
    assert_eq!(f.action(addition.clone()).err(), Some(Error::NotAllowed));
    let command = person::Request {
        profile: Some(person::ProfileWorkspaces {
            profile: Uuid::new_v4(),
            workspace: home.as_uuid(),
            homes: vec![home.as_uuid(), other.as_uuid()],
        }),
        owner: f.person.owner.clone(),
        sender: f.person.sender.clone(),
        command: addition,
    };
    assert_eq!(
        person::handle(
            &mut f.db,
            &crate::observations::LiveEvents::default(),
            &mut crate::questions::Transient::default(),
            command,
            5
        )
        .err(),
        None
    );
    let (worker, secret) = f.session(thread, local);
    let session = f.db.session_head(worker, thread).unwrap().unwrap();
    let delivery =
        f.db.claim_session_messages(worker, session, Resume::Rebuilt, 65536, 3)
            .unwrap()
            .unwrap();
    f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    let visible = f.invoke(worker, &secret, "list_bots", &json!({})).unwrap();
    assert!(visible["items"].as_array().unwrap().is_empty());
}

#[test]
fn workspace_membership_limits_peers_room_invitations_and_tool_results() {
    let mut f = Fixture::new(2);
    let home = f.workspace;
    f.workspace = koru_delegate_core::WorkspaceId::new();
    f.add();
    f.workspace = home;
    let (a, b, other) = (f.bots[0].0, f.bots[1].0, f.bots[2].0);
    permitted(&f.db.connection, a, b).unwrap();
    assert_eq!(
        permitted(&f.db.connection, a, other),
        Err(Error::NotAllowed)
    );

    let thread = f.submit(f.assignment(1));
    let (worker, secret) = f.session(thread, a);
    let session = f.db.session_head(worker, thread).unwrap().unwrap();
    let delivery =
        f.db.claim_session_messages(worker, session, Resume::Rebuilt, 65536, 3)
            .unwrap()
            .unwrap();
    f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    let visible = f.invoke(worker, &secret, "list_bots", &json!({})).unwrap();
    let bots = visible["items"].as_array().unwrap();
    assert_eq!(bots.len(), 1);
    assert_eq!(bots[0]["id"], json!(b));
    assert_eq!(
        f.action(Command::AddParticipant {
            id: Uuid::new_v4(),
            thread,
            bot: other,
        })
        .err(),
        Some(Error::NotAllowed)
    );
}

#[test]
fn no_invitation_or_prose_can_delegate_without_person_confirmation() {
    let mut f = Fixture::new(4);
    let (a, b, c) = (f.bots[0].0, f.bots[1].0, f.bots[2].0);
    let mut request = f.assignment(1);
    request.instructions = format!("Review @Other [[koru://bot/{b}#Other]]");
    let thread = f.submit(request);
    let (worker, secret) = f.session(thread, a);
    let session = f.db.session_head(worker, thread).unwrap().unwrap();
    let d =
        f.db.claim_session_messages(worker, session, Resume::Rebuilt, 65536, 3)
            .unwrap()
            .unwrap();
    f.db.delivery_accepted(d.turn, d.id).unwrap();
    let suggestion = json!({"request_id":Uuid::new_v4(),"to":b});
    let receipt = f
        .invoke(worker, &secret, "suggest_participant", &suggestion)
        .unwrap();
    assert_eq!(
        f.invoke(worker, &secret, "suggest_participant", &suggestion)
            .unwrap(),
        receipt
    );
    assert_eq!(f.count("SELECT count(*) FROM inbox"), 1);
    assert_eq!(f.count("SELECT count(*) FROM room_floor"), 0);
    let legacy = json!({"id":Uuid::new_v4(),"to":b,"thread":thread,"body":"ask","source_message":d.work[0].id});
    assert_eq!(
        f.invoke(worker, &secret, "message_bot", &legacy).err(),
        Some(Error::NotAllowed)
    );
    f.action(Command::AddParticipant {
        id: Uuid::new_v4(),
        thread,
        bot: b,
    })
    .unwrap();
    let visible = f.invoke(worker, &secret, "list_bots", &json!({})).unwrap();
    let bots = visible["items"].as_array().unwrap();
    assert!(
        bots.iter()
            .any(|v| v["id"] == json!(b) && v["room_member"] == true)
    );
    assert!(
        bots.iter()
            .any(|v| v["id"] == json!(c) && v.get("room_member").is_none())
    );
    let handoff = json!({"request_id":Uuid::new_v4(),"to":c,"body":"Synthetic request"});
    assert_eq!(
        f.invoke(worker, &secret, "handoff_in_room", &handoff).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(f.follow(thread, a, vec![c]), Err(Error::NotAllowed));
    assert_eq!(f.count("SELECT count(*) FROM inbox"), 1);
    f.publish(&d);
    assert!(
        f.invoke(worker, &secret, "handoff_in_room", &handoff)
            .is_err()
    );
}

#[test]
fn removing_a_member_requires_a_different_lead_and_keeps_history_and_sibling_work() {
    let mut f = Fixture::new(3);
    let (a, b) = (f.bots[0].0, f.bots[1].0);
    let thread = f.submit(f.assignment(2));
    let remove = |id| Command::RemoveRoomMember { id, thread, bot: a };
    assert_eq!(
        f.action(remove(Uuid::new_v4())).err(),
        Some(Error::NeedsLead)
    );
    let d = f.claim(a, thread);
    f.action(Command::SetRoomLead {
        id: Uuid::new_v4(),
        thread,
        bot: b,
    })
    .unwrap();
    assert_eq!(
        f.action(remove(Uuid::new_v4())).err(),
        Some(Error::TurnRunning)
    );
    f.publish(&d);
    let msg = f.follow(thread, a, vec![a, b]).unwrap();
    let request = Uuid::new_v4();
    f.action(remove(request)).unwrap();
    f.action(remove(request)).unwrap();
    assert_eq!(f.follow(thread, b, vec![a]).err(), Some(Error::NotAllowed));
    assert!(f.follow(thread, b, vec![]).is_ok());
    let next = f.claim(b, thread);
    assert!(next.work.iter().any(|m| m.id == msg));
    assert!(next.context.iter().any(|m| m.sender == a.to_string()));
    f.publish(&next);
    f.action(Command::AddParticipant {
        id: Uuid::new_v4(),
        thread,
        bot: a,
    })
    .unwrap();
    assert_eq!(
        f.count(
            "SELECT json_array_length(CAST(removed_participants_json AS TEXT)) FROM room_floor"
        ),
        0
    );
    assert!(f.follow(thread, b, vec![a]).is_ok());
}

#[test]
fn deleted_lead_refuses_unaddressed_followup_even_when_another_member_spoke_last() {
    let mut f = Fixture::new(3);
    let (a, b, c) = (f.bots[0].0, f.bots[1].0, f.bots[2].0);
    let thread = f.submit(f.assignment(2));
    let first = f.claim(a, thread);
    f.publish(&first);
    let id = f.follow(thread, a, vec![b]).unwrap();
    let second = f.claim(b, thread);
    assert_eq!(second.work[0].id, id);
    f.publish(&second);
    let reply = f.follow(thread, a, vec![]).unwrap();
    let third = f.claim(b, thread);
    assert_eq!(third.work[0].id, reply);
    f.publish(&third);
    f.action(Command::Change {
        id: Uuid::new_v4(),
        action: person::Change::BotLifecycle {
            bot: a,
            revision: 1,
            lifecycle: person::Lifecycle::Trashed,
            source: None,
        },
    })
    .unwrap();
    f.action(Command::PurgeBot {
        id: Uuid::new_v4(),
        bot: a,
    })
    .unwrap();
    assert_eq!(f.follow(thread, b, vec![]), Err(Error::NeedsLead));
    let explicit = f.follow(thread, b, vec![b]).unwrap();
    let named = f.claim(b, thread);
    assert_eq!(named.work[0].id, explicit);
    f.publish(&named);
    assert_eq!(f.follow(thread, b, vec![]), Err(Error::NeedsLead));
    assert_eq!(
        f.action(Command::SetRoomLead {
            id: Uuid::new_v4(),
            thread,
            bot: c
        })
        .err(),
        Some(Error::NotAllowed)
    );
    f.action(Command::SetRoomLead {
        id: Uuid::new_v4(),
        thread,
        bot: b,
    })
    .unwrap();
    assert!(f.follow(thread, b, vec![]).is_ok());
}

#[test]
fn an_upgraded_conversation_exposes_only_its_exact_pause_to_authorized_members() {
    let mut f = Fixture::new(3);
    let (a, b, other) = (f.bots[0].0, f.bots[1].0, f.bots[2].0);
    let thread =
        f.db.accept_message(
            &f.person,
            &Envelope {
                id: Uuid::new_v4(),
                to: a,
                thread: None,
                body: "Initial message".into(),
                mentions: vec![],
                attachments: vec![],
                references: vec![],
                in_reply_to: None,
                deadline_ms: None,
                reply_to: ReplyTo::Thread,
            },
            2,
        )
        .unwrap()
        .answer
        .thread;
    assert_eq!(
        f.db.assignment_reviews(&f.person, a, thread).err(),
        Some(Error::NotAllowed)
    );
    f.action(Command::AddParticipant {
        id: Uuid::new_v4(),
        thread,
        bot: b,
    })
    .unwrap();
    let (worker, secret) = f.session(thread, a);
    let session = f.db.session_head(worker, thread).unwrap().unwrap();
    let d =
        f.db.claim_session_messages(worker, session, Resume::Rebuilt, 65536, 3)
            .unwrap()
            .unwrap();
    f.db.delivery_accepted(d.turn, d.id).unwrap();
    let mut messages = vec![];
    for _ in 0..5 {
        let result = f
            .invoke(
                worker,
                &secret,
                "handoff_in_room",
                &json!({"request_id":Uuid::new_v4(),"to":b,"body":"Review"}),
            )
            .unwrap();
        messages.push(serde_json::from_value::<Uuid>(result["message"].clone()).unwrap());
    }
    f.publish(&d);
    f.settle_four(thread, b, &messages[..4], true);
    let page = f.db.assignment_reviews(&f.person, b, thread).unwrap();
    assert_eq!((page.count, page.items.len()), (1, 1));
    let item = &page.items[0];
    assert!(
        item.assignment_origin.is_none() && item.question.is_none() && item.failed_start.is_none()
    );
    let pause = item.room_hop_pause.unwrap();
    assert_eq!(pause.thread, thread);
    assert_eq!(
        f.db.assignment_reviews(&f.person, other, thread).err(),
        Some(Error::NotAllowed)
    );
    for who in [
        Person {
            owner: f.person.owner.clone(),
            sender: "other sender".into(),
        },
        Person {
            owner: "other owner".into(),
            sender: f.person.sender.clone(),
        },
    ] {
        assert_eq!(
            f.db.assignment_reviews(&who, a, thread).err(),
            Some(Error::NotAllowed)
        );
    }
    f.action(Command::StopRoom {
        id: Uuid::new_v4(),
        thread,
        target: pause.target,
    })
    .unwrap();
    assert_eq!(
        f.db.assignment_reviews(&f.person, a, thread).unwrap().count,
        0
    );
    // A non-assignment failure remains in the existing Main queue only.
    f.follow(thread, b, vec![b]).unwrap();
    let turn = f.claim(b, thread).turn;
    f.db.connection.execute(
        "UPDATE turns SET state='needs_you',details=CAST(json_set(CAST(details AS TEXT),'$.setup_failure','provider') AS BLOB) WHERE id=?1",
        [turn.id.to_string()]
    ).unwrap();
    assert!(
        f.db.routine_reviews(&f.person, b, None)
            .unwrap()
            .items
            .iter()
            .any(|item| item.failed_start.is_some())
    );
    let only_pause = f.db.assignment_reviews(&f.person, b, thread).unwrap();
    assert!(only_pause.items.is_empty());
    assert_eq!(only_pause.count, 0);
}

#[test]
fn retained_and_new_handoffs_share_a_four_turn_window_and_exact_pause_receipts() {
    let mut f = Fixture::new(2);
    let (a, b) = (f.bots[0].0, f.bots[1].0);
    let thread = f.submit(f.assignment(2));
    let worker = Worker {
        bot: a,
        incarnation: Uuid::new_v4(),
    };
    f.db.connection
        .execute(
            "INSERT INTO workers VALUES (?1,?2,1,1)",
            params![a.to_string(), worker.incarnation.to_string()],
        )
        .unwrap();
    let mut pending = vec![];
    let window = |f: &mut Fixture, amount: usize, first: bool, full: bool| {
        let request = (!first).then(|| f.follow(thread, a, vec![a]).unwrap());
        let predecessor = f.db.session_head(worker, thread).unwrap();
        let issued =
            f.db.mint_session(
                worker,
                Mint {
                    thread,
                    predecessor,
                    command: Uuid::new_v4(),
                },
                3,
            )
            .unwrap();
        let session = issued.session;
        let secret = issued.secret.unwrap();
        let d =
            f.db.claim_session_messages(worker, session, Resume::Rebuilt, 65536, 4)
                .unwrap()
                .unwrap();
        assert_eq!(d.work.len(), 1);
        if let Some(request) = request {
            assert_eq!(d.work[0].id, request);
        }
        f.db.delivery_accepted(d.turn, d.id).unwrap();
        let mut messages = Vec::new();
        for _ in 0..amount {
            let args = json!({"request_id":Uuid::new_v4(),"to":b,"body":"Review"});
            let receipt = f.invoke(worker, &secret, "handoff_in_room", &args).unwrap();
            assert_eq!(
                f.invoke(worker, &secret, "handoff_in_room", &args).unwrap(),
                receipt
            );
            messages.push(serde_json::from_value::<Uuid>(receipt["message"].clone()).unwrap());
        }
        if full {
            let args = json!({"request_id":Uuid::new_v4(),"to":b,"body":"Beyond the cap"});
            assert_eq!(
                f.invoke(worker, &secret, "handoff_in_room", &args).err(),
                Some(Error::QueueFull)
            );
        }
        f.floor(thread, 0, false);
        f.publish(&d);
        messages
    };
    pending.extend(window(&mut f, 4, true, false));
    pending.extend(window(&mut f, 4, false, false));
    assert_eq!(f.count("SELECT count(*) FROM inbox WHERE priority=1"), 8);
    f.settle_four(thread, b, &pending[..4], true);
    let page = f.db.routine_reviews(&f.person, a, None).unwrap();
    assert_eq!(page.count, 1);
    let pause = page.items[0].room_hop_pause.unwrap();
    assert_eq!(
        (pause.thread, pause.hop_count, pause.hop_limit),
        (thread, 4, 4)
    );
    let exact = f.db.assignment_reviews(&f.person, b, thread).unwrap();
    assert_eq!(exact.items[0].room_hop_pause.unwrap(), pause);
    assert!(exact.items[0].assignment_origin.is_some());
    let resume = Command::ContinueRoom {
        id: Uuid::new_v4(),
        thread,
        target: pause.target,
    };
    assert_eq!(f.action(resume.clone()).unwrap()["replayed"], false);
    assert_eq!(
        f.action(Command::StopRoom {
            id: Uuid::new_v4(),
            thread,
            target: pause.target
        })
        .err(),
        Some(Error::StaleTurn)
    );
    f.floor(thread, 0, false);
    assert_eq!(f.db.routine_reviews(&f.person, a, None).unwrap().count, 0);
    f.settle_four(thread, b, &pending[4..], false);

    // Repeated replies retain the earlier queue. Only the last budget window
    // is spendable, and a retry from the previous window cannot unlock it.
    let mut next = vec![];
    for cycle in 0..4 {
        next.extend(window(&mut f, 4, false, cycle == 3));
    }
    assert_eq!(f.count("SELECT count(*) FROM inbox WHERE priority=1"), 16);
    f.settle_four(thread, b, &next[..4], true);
    assert_eq!(f.action(resume).unwrap()["replayed"], true);
    assert_eq!(
        f.action(Command::ContinueRoom {
            id: Uuid::new_v4(),
            thread,
            target: pause.target
        })
        .err(),
        Some(Error::StaleTurn)
    );
    f.floor(thread, 4, true);
    let current = f.db.assignment_reviews(&f.person, a, thread).unwrap().items[0]
        .room_hop_pause
        .unwrap();
    let stop = Command::StopRoom {
        id: Uuid::new_v4(),
        thread,
        target: current.target,
    };
    assert_eq!(f.action(stop.clone()).unwrap()["replayed"], false);
    assert_eq!(f.count("SELECT count(*) FROM inbox WHERE priority=1"), 0);
    assert_eq!(
        f.db.assignment_reviews(&f.person, b, thread).unwrap().count,
        0
    );
    let new = window(&mut f, 1, false, false);
    assert_eq!(f.action(stop).unwrap()["replayed"], true);
    let d = f.claim(b, thread);
    assert_eq!(d.work[0].id, new[0]);
}
