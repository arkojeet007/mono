// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::{
    capacity::Decision,
    carrier,
    launcher::RegisteredWorker,
    messages::{Envelope, Person},
    worker::server::record_worker_event,
};

fn fixture() -> (Database, Worker) {
    let db = Database::in_memory().unwrap();
    let who = Worker {
        bot: Uuid::new_v4(),
        incarnation: Uuid::new_v4(),
    };
    let workspace = WorkspaceId::from_uuid(Uuid::new_v5(&who.bot, b"workspace"));
    let access = CapturedBotPolicy {
        workspace,
        destination: workspace,
        access: BotAccess::Default,
        selected_pages: Default::default(),
        connections: Default::default(),
    };
    db.connection
        .execute(
            "INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility)
         VALUES (?1,'fixture','fixture',x'7b7d',?2,x'5b5d','private')",
            params![who.bot.to_string(), serde_json::to_vec(&access).unwrap()],
        )
        .unwrap();
    (db, who)
}

fn send(db: &mut Database, binding: &Binding, thread: Option<Uuid>) -> Uuid {
    let envelope = Envelope {
        id: Uuid::new_v4(),
        to: binding.bot,
        thread,
        mentions: vec![],
        in_reply_to: None,
        body: "synthetic".into(),
        attachments: vec![],
        references: vec![],
        deadline_ms: None,
        reply_to: Default::default(),
    };
    let person = Person {
        owner: OWNER.into(),
        sender: SENDER.into(),
    };
    let request = Request {
        owner: person.owner.clone(),
        sender: person.sender.clone(),
        command: Command::Send {
            envelope: envelope.clone(),
        },
    };
    binding.person(db, &request).unwrap();
    db.accept_message(&person, &envelope, 1)
        .unwrap()
        .answer
        .thread
}

fn history(thread: Uuid) -> Request {
    Request {
        owner: OWNER.into(),
        sender: SENDER.into(),
        command: Command::Read {
            query: Query::History { thread, after: 0 },
        },
    }
}

#[test]
fn reconnect_rechecks_owner_workspace_destination_and_only_bot() {
    let (mut db, who) = fixture();
    let binding = Binding::attach(&db, who.bot).unwrap();
    let thread = send(&mut db, &binding, None);
    let reconnect = Binding::attach(&db, who.bot).unwrap();
    reconnect.person(&db, &history(thread)).unwrap();
    assert_eq!(send(&mut db, &reconnect, Some(thread)), thread);
    assert!(reconnect.person(&db, &history(Uuid::new_v4())).is_err());
    assert!(Binding::attach(&db, Uuid::new_v4()).is_err());
    for change in [
        "UPDATE bots SET owner='other'",
        "UPDATE bots SET access=CAST(json_set(CAST(access AS TEXT),'$.workspace','00000000-0000-0000-0000-000000000004') AS BLOB)",
        "UPDATE bots SET access=CAST(json_set(CAST(access AS TEXT),'$.destination','00000000-0000-0000-0000-000000000004') AS BLOB)",
        "INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility)
         SELECT '00000000-0000-0000-0000-000000000004',owner,'extra',settings,access,knowledge_pages,visibility FROM bots",
    ] {
        db.connection.execute_batch("SAVEPOINT fixture").unwrap();
        db.connection.execute(change, []).unwrap();
        assert!(matches!(Binding::attach(&db, who.bot), Err(Error::NotAllowed)));
        assert!(matches!(reconnect.person(&db, &history(thread)), Err(Error::NotAllowed)));
        let mut admission = Admission::new(1);
        assert!(matches!(admission.next_checked(&db, 2, |key| reconnect.start(&db, key)), Err(Error::NotAllowed)));
        assert_eq!(admission.occupied(), 0);
        db.connection.execute_batch("ROLLBACK TO fixture; RELEASE fixture").unwrap();
    }
}

#[test]
fn unrelated_thread_is_neither_read_nor_reserved() {
    let (mut db, who) = fixture();
    let binding = Binding::attach(&db, who.bot).unwrap();
    let thread = send(&mut db, &binding, None);
    let mut admission = Admission::new(1);
    for change in [
        "UPDATE threads SET kind='routine'",
        "UPDATE participants SET participant='person:other' WHERE kind='person'",
    ] {
        db.connection.execute_batch("SAVEPOINT fixture").unwrap();
        db.connection.execute(change, []).unwrap();
        assert!(binding.person(&db, &history(thread)).is_err());
        assert!(matches!(
            admission.next_checked(&db, 2, |key| binding.start(&db, key)),
            Err(Error::NotAllowed)
        ));
        assert_eq!(admission.occupied(), 0);
        db.connection
            .execute_batch("ROLLBACK TO fixture; RELEASE fixture")
            .unwrap();
    }
    assert!(matches!(
        admission.next_checked(&db, 2, |key| binding.start(&db, key)),
        Ok(Some(Decision::Start { .. }))
    ));
}

#[test]
fn wait_notices_cannot_write_to_unrelated_threads() {
    let (mut db, who) = fixture();
    let binding = Binding::attach(&db, who.bot).unwrap();
    send(&mut db, &binding, None);
    let mut admission = Admission::new(1);
    assert!(matches!(
        admission.next_checked(&db, 2, |key| binding.start(&db, key)),
        Ok(Some(Decision::Start { .. }))
    ));
    let mut waiting = [send(&mut db, &binding, None), send(&mut db, &binding, None)];
    // Both have the same acceptance time. Break the tie in queue order.
    waiting.sort();
    db.connection
        .execute(
            "UPDATE threads SET kind='routine' WHERE id=?1",
            [waiting[1].to_string()],
        )
        .unwrap();
    assert!(matches!(
        admission.next_checked(&db, 3, |key| binding.start(&db, key)),
        Err(Error::NotAllowed)
    ));
    let notified = waiting.map(|id| {
        db.connection
            .query_row(
                "SELECT capacity_wait_notified FROM threads WHERE id=?1",
                [id.to_string()],
                |r| r.get::<_, bool>(0),
            )
            .unwrap()
    });
    assert_eq!(notified, [true, false]);
}

#[test]
fn revoked_link_blocks_a_pending_start_but_allows_retirement() {
    let (mut db, who) = fixture();
    let binding = Binding::attach(&db, who.bot).unwrap();
    send(&mut db, &binding, None);
    let mut admission = Admission::new(1);
    let Some(Decision::Start { reservation, .. }) = admission
        .next_checked(&db, 2, |key| binding.start(&db, key))
        .unwrap()
    else {
        panic!("expected queued conversation")
    };
    admission.bind_worker(who.bot, who.incarnation);
    let revoked = || Err(Error::Unauthenticated);
    for command in [
        carrier::Command::Poll,
        carrier::Command::Started { reservation },
        carrier::Command::Configuration { reservation },
        carrier::Command::Head { reservation },
    ] {
        assert!(matches!(
            admit_command(&command, &admission, who, revoked),
            Err(Error::Unauthenticated)
        ));
        admit_command(&command, &admission, who, || Ok(())).unwrap();
    }
    let retired = carrier::Command::Retired {
        reservation,
        turn: None,
        stats: None,
    };
    admit_command(&retired, &admission, who, revoked).unwrap();
}

#[test]
fn poll_requires_current_registration_and_committed_worker_after_replacement() {
    let (mut db, who) = fixture();
    let binding = Binding::attach(&db, who.bot).unwrap();
    let thread = send(&mut db, &binding, None);
    let mut admission = Admission::new(1);
    let Some(Decision::Start { reservation, .. }) = admission
        .next_checked(&db, 2, |key| binding.start(&db, key))
        .unwrap()
    else {
        panic!("expected queued conversation")
    };
    assert_eq!(reservation.key.thread, thread);
    let (mut peer, event) = RegisteredWorker::new(who);
    record_worker_event(&mut db, &event).unwrap();
    admission.bind_worker(who.bot, who.incarnation);
    let poll =
        |db: &mut Database, admission: &mut Admission, peer: &mut RegisteredWorker, active| {
            peer.call(carrier::Command::Poll, |worker, command| {
                if let Err(reason) = binding.worker(db, admission, worker, active) {
                    return carrier::Reply::Refused(reason);
                }
                carrier::handle(
                    db,
                    admission,
                    &mut crate::questions::Transient::default(),
                    worker,
                    command,
                    3,
                )
            })
        };
    assert!(
        matches!(poll(&mut db, &mut admission, &mut peer, Some(who.incarnation)),
        carrier::Reply::Work { starts, .. } if starts == [reservation])
    );
    db.connection
        .execute_batch("SAVEPOINT guest; UPDATE bots SET owner='other'")
        .unwrap();
    assert!(matches!(
        poll(&mut db, &mut admission, &mut peer, Some(who.incarnation)),
        carrier::Reply::Refused(Error::NotAllowed)
    ));
    db.connection
        .execute_batch("ROLLBACK TO guest; RELEASE guest")
        .unwrap();
    let other = Worker {
        bot: Uuid::new_v4(),
        ..who
    };
    assert!(matches!(
        binding.worker(&db, &admission, other, Some(other.incarnation)),
        Err(Error::NotAllowed)
    ));
    let replacement = Worker {
        incarnation: Uuid::new_v4(),
        ..who
    };
    for active in [None, Some(replacement.incarnation)] {
        assert!(matches!(
            poll(&mut db, &mut admission, &mut peer, active),
            carrier::Reply::Refused(Error::WorkerReplaced)
        ));
    }
    let (mut next, event) = RegisteredWorker::new(replacement);
    record_worker_event(&mut db, &event).unwrap();
    assert!(matches!(
        poll(&mut db, &mut admission, &mut peer, Some(who.incarnation)),
        carrier::Reply::Refused(Error::WorkerReplaced)
    ));
    assert!(
        matches!(poll(&mut db, &mut admission, &mut next, Some(replacement.incarnation)),
        carrier::Reply::Work { starts, .. } if starts.is_empty())
    );
}
