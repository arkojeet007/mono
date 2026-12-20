// SPDX-License-Identifier: MPL-2.0
//! In-memory arrival bindings and the real task admission path. No public
//! request is allowed to supply a list of workspaces or the caller's scope.
use super::*;
use crate::{own_tools, routines, worker};
use std::collections::BTreeSet;

struct Session {
    worker: Worker,
    secret: Secret,
    turn: crate::messages::Turn,
}
impl Session {
    fn start(
        f: &mut Fixture,
        pair: (Uuid, Uuid),
        p: &ProfileWorkspaces,
        task: Option<Task>,
    ) -> Self {
        f.direct(&envelope(pair), p).unwrap();
        let (bot, thread) = pair;
        let (worker, secret) = f.session(thread, bot);
        let session = f.db.session_head(worker, thread).unwrap().unwrap();
        let delivery =
            f.db.claim_with_provenance(
                bot,
                thread,
                worker.incarnation,
                session,
                Resume::Rebuilt,
                65536,
                10,
                None,
                Access {
                    proof: Some(p),
                    expected: task,
                },
            )
            .unwrap()
            .unwrap();
        f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
        Self {
            worker,
            secret,
            turn: delivery.turn,
        }
    }
    fn bind(&self, f: &mut Fixture, name: &str, args: Value) -> Result<(Call, Uuid), Error> {
        let call = Call::parse(Uuid::new_v4(), name.into(), &encode(&args)?)?;
        let binding =
            f.db.bind_call(self.worker, &self.secret, &call, Uuid::new_v4(), 11)?;
        Ok((call, binding.id))
    }
    fn invoke(
        &self,
        f: &mut Fixture,
        p: &ProfileWorkspaces,
        name: &str,
        args: Value,
    ) -> Result<Value, Error> {
        let (call, binding) = self.bind(f, name, args)?;
        own_tools::execute_scoped(&mut f.db, &self.secret, binding, &call, 12, Some(p))
    }
    fn cards(
        &self,
        f: &mut Fixture,
        p: &ProfileWorkspaces,
        cursor: Option<&str>,
    ) -> Result<Value, Error> {
        self.invoke(
            f,
            p,
            "list_waiting_cards",
            cursor.map_or_else(|| json!({}), |cursor| json!({"cursor":cursor})),
        )
    }
}

fn question(f: &mut Fixture, pair: (Uuid, Uuid), p: &ProfileWorkspaces, task: Option<Task>) {
    f.direct(&envelope(pair), p).unwrap();
    let d = f.take_at(pair, p, task);
    let c = &f.db.connection;
    c.execute(
        "UPDATE turns SET state='needs_you' WHERE id=?1",
        [d.turn.id.to_string()],
    )
    .unwrap();
    c.execute(
        "INSERT INTO questions(id,turn,prompt,state) VALUES(?1,?2,?3,'open')",
        params![
            Uuid::new_v4().to_string(),
            d.turn.id.to_string(),
            encode(&json!({"kind":"approval","summary":"Proceed?", "choices":[]})).unwrap()
        ],
    )
    .unwrap();
}

#[test]
fn waiting_cards_from_b_page_each_home_once_and_never_adopt_the_callers_list() {
    let mut f = Fixture::new(3);
    let a = f.workspace.as_uuid();
    let chief = f.bots[0];
    let local = f.bots[1];
    let shared = f.bots[2];
    f.scope(chief.0, true);
    f.scope(shared.0, true);
    f.workspace = koru_delegate_core::WorkspaceId::new();
    let b = f.workspace.as_uuid();
    f.add();
    let other = f.bots[3];
    let p = profile(a, b);
    let from_b = ProfileWorkspaces {
        workspace: b,
        ..p.clone()
    };
    question(&mut f, local, &p, None);
    question(&mut f, other, &from_b, None);
    question(&mut f, shared, &from_b, limits(b, Reach::Profile));
    // Same owner, separate profile. Its cards and Bot ids must not leak.
    f.workspace = koru_delegate_core::WorkspaceId::new();
    let c = f.workspace.as_uuid();
    f.add();
    let outside = f.bots[4];
    question(
        &mut f,
        outside,
        &ProfileWorkspaces {
            workspace: c,
            profile: Uuid::new_v4(),
            homes: vec![c],
        },
        None,
    );
    let session = Session::start(&mut f, chief, &from_b, limits(b, Reach::Profile));
    let first = session.cards(&mut f, &p, None).unwrap();
    let mut expected = BTreeSet::from([local.0, shared.0, other.0]);
    let bots = |page: &Value| {
        page["cards"]
            .as_array()
            .unwrap()
            .iter()
            .map(|card| serde_json::from_value::<Uuid>(card["address"]["bot"].clone()).unwrap())
            .collect::<Vec<_>>()
    };
    let ids = bots(&first);
    assert_eq!(ids.len(), 3);
    assert_eq!(ids.into_iter().collect::<BTreeSet<_>>(), expected);
    assert!(first["next"].is_null());
    assert_eq!(
        session
            .invoke(&mut f, &p, "list_waiting_cards", json!({"homes":[c]}))
            .err(),
        Some(Error::InvalidRequest)
    );
    assert_eq!(
        session.cards(&mut f, &p, Some("garbage")).err(),
        Some(Error::InvalidRequest)
    );
    let lost = ProfileWorkspaces {
        homes: vec![a],
        ..p.clone()
    };
    assert_eq!(
        session.cards(&mut f, &lost, None).err(),
        Some(Error::NotAllowed)
    );
    let (call, binding) = session
        .bind(&mut f, "list_waiting_cards", json!({}))
        .unwrap();
    assert_eq!(
        own_tools::execute_scoped(&mut f.db, &session.secret, binding, &call, 12, None).err(),
        Some(Error::NotAllowed)
    );
    f.workspace = koru_delegate_core::WorkspaceId::from_uuid(a);
    for _ in 0..crate::limits::MAX_REVIEW_PAGE_ENTRIES {
        f.add();
        let pair = *f.bots.last().unwrap();
        expected.insert(pair.0);
        question(&mut f, pair, &p, None);
    }
    let page = session.cards(&mut f, &p, None).unwrap();
    let next = page["next"].as_str().unwrap();
    let mut ids = bots(&page);
    let end = session.cards(&mut f, &p, Some(next)).unwrap();
    assert!(end["next"].is_null());
    ids.extend(bots(&end));
    assert_eq!(ids.len(), expected.len());
    assert_eq!(ids.into_iter().collect::<BTreeSet<_>>(), expected);
    let changed = ProfileWorkspaces {
        profile: Uuid::new_v4(),
        ..p.clone()
    };
    assert_eq!(
        session.cards(&mut f, &changed, Some(next)).err(),
        Some(Error::InvalidRequest)
    );
    let cursor: Value = serde_json::from_str(next).unwrap();
    assert_eq!(cursor["stamp"]["engine_boot"], json!(session.turn.id));
    for key in ["engine_boot", "assign_summary_rev"] {
        let mut bad = cursor.clone();
        bad["stamp"][key] = if key == "engine_boot" {
            json!(Uuid::new_v4())
        } else {
            json!(u64::MAX)
        };
        assert_eq!(
            session.cards(&mut f, &p, Some(&bad.to_string())).err(),
            Some(Error::InvalidRequest)
        );
    }
    assert_eq!(session.cards(&mut f, &p, None).unwrap(), page);
}

#[test]
fn pre_turn_catalog_cannot_keep_a_revoked_task_alive() {
    let mut f = Fixture::new(3);
    let a = f.workspace.as_uuid();
    let p = profile(a, Uuid::new_v4());
    let [caller, ordinary, peer] = [f.bots[0], f.bots[1], f.bots[2]];
    let plain = Session::start(&mut f, ordinary, &p, None);
    assert!(!f.db.boundary_catalog_grant(&plain.secret).unwrap().1);
    assert_eq!(plain.cards(&mut f, &p, None).err(), Some(Error::NotAllowed));
    for name in ["list_seen", "list_routines", "list_conversations"] {
        assert_eq!(
            plain
                .invoke(&mut f, &p, name, json!({"bot_id":peer.0}))
                .err(),
            Some(Error::NotAllowed)
        );
    }
    f.scope(caller.0, true);
    let wide = Session::start(&mut f, caller, &p, limits(a, Reach::Profile));
    let original = f.db.boundary_catalog_grant(&wide.secret).unwrap();
    assert!(original.1);
    assert_eq!(wide.cards(&mut f, &p, None).unwrap()["cards"], json!([]));
    let (call, binding) = wide.bind(&mut f, "list_waiting_cards", json!({})).unwrap();
    f.scope(caller.0, false);
    assert_eq!(
        own_tools::execute_scoped(&mut f.db, &wide.secret, binding, &call, 13, Some(&p)).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(wide.cards(&mut f, &p, None).err(), Some(Error::NotAllowed));
    let next = f.db.boundary_catalog_grant(&wide.secret).unwrap();
    assert!(!next.1);
    assert_eq!(original.0, next.0);
    f.db.interrupt_turn(wide.turn).unwrap();
    let fresh =
        f.db.mint_session(
            wide.worker,
            Mint {
                thread: caller.1,
                predecessor: Some(wide.turn.session),
                command: Uuid::new_v4(),
            },
            15,
        )
        .unwrap();
    assert_eq!(
        f.db.boundary_catalog_grant(&fresh.secret.unwrap()).unwrap(),
        next
    );
    assert_eq!(
        f.db.boundary_catalog_grant(&wide.secret).err(),
        Some(Error::CredentialRevoked)
    );
}

#[test]
fn named_reads_choose_an_active_resource_and_keep_the_turn_owner() {
    let mut f = Fixture::new(1);
    let a = f.workspace.as_uuid();
    let caller = f.bots[0];
    f.scope(caller.0, true);
    f.workspace = koru_delegate_core::WorkspaceId::new();
    let b = f.workspace.as_uuid();
    f.add();
    let target = f.bots[1];
    let p = profile(a, b);
    let session = Session::start(&mut f, caller, &p, limits(a, Reach::Profile));
    let page = Uuid::new_v4();
    let routine = routines::change(
        &mut f.db,
        &f.person,
        Uuid::new_v4(),
        &routines::Change::Create {
            importance: Default::default(),
            bot: target.0,
            expected_bot_revision: 1,
            name: "Synthetic".into(),
            objective: "Check".into(),
            recurrence: routines::RecurrenceRule::zoned("* * * * *".parse().unwrap(), "UTC")
                .unwrap(),
            documents: vec![],
            selection: None,
        },
        20,
    )
    .unwrap()
    .answer
    .routine;
    f.db.connection
        .execute(
            "UPDATE bots SET memory_page=?2 WHERE id=?1",
            params![target.0.to_string(), page.to_string()],
        )
        .unwrap();
    crate::seen::mark(&f.db.connection, target.0, "daily", &["one".into()], 21).unwrap();
    let named = json!({"bot_id":target.0});
    let bots = session
        .invoke(&mut f, &p, "list_bots", json!({"workspace_id":b}))
        .unwrap();
    assert_eq!(bots["items"].as_array().unwrap().len(), 1);
    assert_eq!(bots["items"][0]["id"], json!(target.0));
    assert_eq!(bots["items"][0]["workspace_id"], json!(b));
    assert_eq!(
        session
            .invoke(&mut f, &p, "list_seen", named.clone())
            .unwrap()["lists"][0]["list"],
        "daily"
    );
    assert_eq!(
        session
            .invoke(&mut f, &p, "list_routines", named.clone())
            .unwrap()["items"][0]["id"],
        json!(routine.id)
    );
    let threads = session
        .invoke(&mut f, &p, "list_conversations", named.clone())
        .unwrap();
    assert!(
        threads["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["id"] == json!(target.1))
    );
    let read = json!({"bot_id":target.0,"conversation":target.1});
    assert!(
        session
            .invoke(&mut f, &p, "read_conversation", read.clone())
            .is_ok()
    );
    assert_eq!(
        session
            .invoke(
                &mut f,
                &p,
                "read_conversation",
                json!({"bot_id":target.0,"conversation":caller.1})
            )
            .err(),
        Some(Error::NotAllowed)
    );
    let (call, binding) = session
        .bind(&mut f, "read_bot_memory", named.clone())
        .unwrap();
    let memory = |f: &mut Fixture, args: Value, proof: &ProfileWorkspaces| {
        let selection = worker::MemoryRead {
            arguments: args,
            profile: Some(proof.clone()),
        };
        own_tools::memory(
            &mut f.db,
            &session.secret,
            binding,
            call.descriptor(),
            Some(selection),
        )
    };
    let worker::Reply::BotMemory {
        resolution,
        target_home,
        memory_page,
        seen_lists,
    } = memory(&mut f, named.clone(), &p).unwrap()
    else {
        panic!()
    };
    assert_eq!(resolution.bot, caller.0);
    assert_eq!(target_home, Some(b));
    assert_eq!(memory_page, Some(page));
    assert_eq!(seen_lists[0].name, "daily");
    assert_eq!(
        memory(&mut f, json!({"bot_id":caller.0}), &p).err(),
        Some(Error::NotAllowed)
    );
    let other = ProfileWorkspaces {
        homes: vec![a],
        ..p.clone()
    };
    for proof in [&other, &p, &p] {
        if proof.homes.contains(&b) {
            let n =
                f.db.connection
                    .execute(
                        "UPDATE bots SET owner='other' WHERE id=?1 AND owner<>'other'",
                        [target.0.to_string()],
                    )
                    .unwrap();
            if n == 0 {
                f.db.connection
                    .execute(
                        "UPDATE bots SET owner=?2,lifecycle='trashed' WHERE id=?1",
                        params![target.0.to_string(), f.person.owner],
                    )
                    .unwrap();
            }
        }
        for (name, args) in [
            ("list_seen", named.clone()),
            ("list_routines", named.clone()),
            ("list_conversations", named.clone()),
            ("read_conversation", read.clone()),
        ] {
            assert_eq!(
                session.invoke(&mut f, proof, name, args).err(),
                Some(Error::NotAllowed),
                "{name}"
            );
        }
        assert_eq!(
            memory(&mut f, named.clone(), proof).err(),
            Some(Error::NotAllowed)
        );
        assert!(
            session
                .invoke(&mut f, proof, "list_bots", json!({}))
                .unwrap()["items"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn room_and_assignment_must_both_stay_accessible_for_list_and_direct_read() {
    let mut f = Fixture::new(3);
    let a = f.workspace.as_uuid();
    let p = profile(a, Uuid::new_v4());
    let target = f.bots[0];
    let caller = f.bots[2];
    let room = f.submit(f.assignment(2));
    f.scope(caller.0, true);
    let session = Session::start(&mut f, caller, &p, limits(a, Reach::Profile));
    for (assignment, floor, visible) in [
        (a, a, true),
        (Uuid::new_v4(), a, false),
        (a, Uuid::new_v4(), false),
    ] {
        f.db.connection
            .execute(
                "UPDATE thread_assignments SET workspace_id=?1 WHERE thread=?2",
                params![assignment.to_string(), room.to_string()],
            )
            .unwrap();
        f.db.connection
            .execute(
                "UPDATE room_floor SET workspace_id=?1 WHERE thread=?2",
                params![floor.to_string(), room.to_string()],
            )
            .unwrap();
        let list = session
            .invoke(&mut f, &p, "list_conversations", json!({"bot_id":target.0}))
            .unwrap();
        assert_eq!(
            list["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == json!(room)),
            visible
        );
        let reply = session.invoke(
            &mut f,
            &p,
            "read_conversation",
            json!({"bot_id":target.0,"conversation":room}),
        );
        assert_eq!(reply.err(), (!visible).then_some(Error::NotAllowed));
    }
}
