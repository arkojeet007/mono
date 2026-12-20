// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{attachments, messages::tests::Fixture};

fn fixture() -> (Fixture, Assignment) {
    let f = Fixture::new();
    let workspace = Uuid::new_v4();
    let bot = f.envelope("").to;
    f.db.connection
        .execute(
            "UPDATE bots SET access=?1",
            [encode(&json!({"workspace":workspace})).unwrap()],
        )
        .unwrap();
    let request = Assignment {
        id: Uuid::new_v4(),
        thread: None,
        assignees: vec![bot],
        mentions: Vec::new(),
        entity: EntityOrigin {
            entity_kind: "paragraph".into(),
            workspace_id: workspace,
            document_id: Uuid::new_v4(),
            node_id: Some(Uuid::new_v4()),
            title_snapshot: "A proposal".into(),
            excerpt_snapshot: "Review this proposal".into(),
        },
        instructions: String::new(),
        supplied_context: vec![],
        attachments: vec![],
    };
    (f, request)
}

fn reserve_file(f: &mut Fixture, request: &mut Assignment) -> Uuid {
    let mut prepare = || {
        prepare(
            &mut f.db,
            &f.person,
            request.id,
            &request.assignees,
            &request.entity,
            1,
        )
        .unwrap()
    };
    let thread = prepare();
    assert_eq!(prepare(), thread);
    let file = attachments::tests::record(thread, 3);
    f.db.stage_attachment(&f.person, &file).unwrap();
    request.thread = Some(thread);
    request.attachments = vec![file.attachment.id.as_uuid()];
    thread
}

fn claim(f: &mut Fixture, request: &Assignment, thread: Uuid) -> Option<Delivery> {
    f.db.claim_messages(
        request.assignees[0],
        thread,
        Uuid::new_v4(),
        Uuid::new_v4(),
        Resume::Rebuilt,
        64 * 1024,
        4,
    )
    .unwrap()
}

fn discover(f: &Fixture, request: &Assignment, after: Option<OriginCursor>) -> serde_json::Value {
    origins(
        &f.db.connection,
        &f.person,
        request.entity.workspace_id,
        request.entity.document_id,
        after,
    )
    .unwrap()
}

#[test]
fn assignment_document_is_the_only_origin_without_a_node() {
    let (mut f, mut request) = fixture();
    for (kind, node) in [
        ("document", Some(Uuid::new_v4())),
        ("paragraph", None),
        ("task", None),
        ("task", Some(Uuid::nil())),
        ("unknown", None),
    ] {
        request.entity.entity_kind = kind.into();
        request.entity.node_id = node;
        assert!(matches!(
            assign(&mut f.db, &f.person, &request, 1),
            Err(Error::InvalidRequest)
        ));
    }
    assert_eq!(f.count("thread_assignments"), 0);
    request.entity.entity_kind = "document".into();
    request.entity.node_id = None;
    let thread = assign(&mut f.db, &f.person, &request, 2)
        .unwrap()
        .answer
        .thread;
    let origins = discover(&f, &request, None);
    assert_eq!(origins["items"][0]["thread"], json!(thread));
    assert!(origins["items"][0]["node_id"].is_null());
}

#[test]
fn reserving_an_attachment_does_not_publish_or_start_and_cancel_reclaims_the_draft() {
    let (mut f, mut request) = fixture();
    let thread = reserve_file(&mut f, &mut request);
    assert!(claim(&mut f, &request, thread).is_none());
    assert_eq!(discover(&f, &request, None)["items"], json!([]));
    let mut send = f.envelope("ordinary Send cannot bypass Assign");
    send.thread = Some(thread);
    assert_eq!(
        f.db.accept_message(&f.person, &send, 2).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(f.count("messages"), 0);
    assert_eq!(f.count("obligations"), 0);
    assert_eq!(f.count("inbox"), 0);
    assert_eq!(
        cancel(&mut f.db, &f.person, thread).unwrap(),
        request.attachments
    );
    assert_eq!(f.count("threads"), 1);
    assert_eq!(f.count("attachments"), 0);
    assert_eq!(f.count("conversation_settings"), 0);
    assert_eq!(f.count("thread_assignments"), 0);
    assert_eq!(
        prepare(
            &mut f.db,
            &f.person,
            request.id,
            &request.assignees,
            &request.entity,
            2
        )
        .err(),
        Some(Error::Expired)
    );
}

#[test]
fn interrupted_draft_cleanup_retains_only_owner_authority_even_after_pruning() {
    use attachments::{Command, Reply};
    for expired in [false, true] {
        let (mut f, mut request) = fixture();
        let thread = reserve_file(&mut f, &mut request);
        let file = request.attachments[0];
        if expired {
            attachments::handle(
                &mut f.db,
                attachments::Request {
                    owner: f.person.owner.clone(),
                    sender: f.person.sender.clone(),
                    command: Command::Expire {
                        after: None,
                        cutoff_ms: 2,
                    },
                },
            )
            .unwrap();
        } else {
            cancel(&mut f.db, &f.person, thread).unwrap();
            assert!(cancel(&mut f.db, &f.person, thread).unwrap().is_empty());
        }
        // Simulate losing the cleanup response before any bytes were removed.
        f.db.prune_receipt_answers(RETENTION_MS + 100).unwrap();
        let call = |db: &mut Database, owner: &str, command| {
            attachments::handle(
                db,
                attachments::Request {
                    owner: owner.into(),
                    sender: f.person.sender.clone(),
                    command,
                },
            )
        };
        let collect = Command::Collect {
            thread,
            id: file,
            cutoff_ms: 3,
        };
        for command in [collect.clone(), Command::CollectStaging { thread }] {
            assert!(matches!(
                call(&mut f.db, &f.person.owner, command.clone()),
                Ok(Reply::Collect(true))
            ));
            assert!(matches!(
                call(&mut f.db, "other", command),
                Err(Error::NotAllowed)
            ));
        }
        assert!(matches!(
            call(&mut f.db, &f.person.owner, Command::Probe { thread }),
            Ok(Reply::Thread(false))
        ));
        assert!(matches!(
            call(
                &mut f.db,
                &f.person.owner,
                Command::Stage(attachments::tests::record(thread, 5))
            ),
            Err(Error::NotAllowed)
        ));
        assert_eq!(f.count("attachments"), 0);
        assert_eq!(f.count("threads"), 1);
        // A live thread overrides stale cleanup proof, even with the same id.
        f.db.connection.execute("INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES (?1,?2,'conversation','','active')",
            params![thread.to_string(),request.assignees[0].to_string()]).unwrap();
        assert!(!retired_draft(&f.db.connection, &f.person, thread).unwrap());
        assert!(matches!(
            call(&mut f.db, &f.person.owner, collect),
            Err(Error::NotAllowed)
        ));
    }
}

#[test]
fn expanded_attachment_metadata_cannot_commit_an_undeliverable_first_message() {
    use crate::person;
    let (mut f, mut request) = fixture();
    request.entity.excerpt_snapshot = "\u{0001}".repeat(4096);
    let thread = prepare(
        &mut f.db,
        &f.person,
        request.id,
        &request.assignees,
        &request.entity,
        1,
    )
    .unwrap();
    let file = attachments::tests::record(thread, 3200);
    f.db.stage_attachment(&f.person, &file).unwrap();
    request.thread = Some(thread);
    request.attachments = vec![file.attachment.id.as_uuid()];
    request.supplied_context.push(SuppliedContextRef {
        workspace_id: request.entity.workspace_id,
        document_id: request.entity.document_id,
        title: "quoted \"title\"".into(),
    });
    let wire_len = |request: &Assignment| {
        encode(&person::Request {
            profile: None,
            owner: f.person.owner.clone(),
            sender: f.person.sender.clone(),
            command: person::Command::Assign {
                request: request.clone(),
            },
        })
        .unwrap()
        .len()
    };
    // This request fits the IPC cap. The path only appears in the expanded
    // attachment metadata the engine binds, after the draft update.
    request.instructions = "a".repeat(person::MAX_COMMAND_BYTES - wire_len(&request) - 1024);
    assert!(wire_len(&request) < person::MAX_COMMAND_BYTES);
    assert_eq!(
        assign(&mut f.db, &f.person, &request, 2).err(),
        Some(Error::InvalidRequest)
    );
    assert_eq!(f.count("messages"), 0);
    assert_eq!(f.count("obligations"), 0);
    assert_eq!(f.count("inbox"), 0);
    assert_eq!(discover(&f, &request, None)["items"], json!([]));
    request.instructions.clear();
    assert_eq!(
        assign(&mut f.db, &f.person, &request, 3)
            .unwrap()
            .answer
            .thread,
        thread
    );
    assert_eq!(claim(&mut f, &request, thread).unwrap().work.len(), 1);
}

#[test]
fn main_pointers_are_immutable_and_deduplicate_by_occurrence() {
    use collaboration::Pointer;
    let (mut f, request) = fixture();
    let child = assign(&mut f.db, &f.person, &request, 1)
        .unwrap()
        .answer
        .thread;
    let pointer = |kind| {
        collaboration::pointer(
            &f.db.connection,
            f.thread,
            child,
            request.assignees[0],
            kind,
            2,
        )
        .unwrap()
    };
    let assignment = pointer(Pointer::Assignment);
    assert_eq!(f.count("messages"), 2);
    assert_eq!(assignment, pointer(Pointer::Assignment));
    let occurrence = Uuid::new_v4();
    let reply = Uuid::new_v4();
    let first = pointer(Pointer::Routine { occurrence, reply });
    assert_ne!(first, assignment);
    assert_eq!(first, pointer(Pointer::Routine { occurrence, reply }));
    assert_ne!(
        first,
        pointer(Pointer::Routine {
            occurrence: Uuid::new_v4(),
            reply
        })
    );
    assert_eq!(f.count("messages"), 4);
}

#[test]
fn expiration_only_reclaims_idle_drafts_without_live_attachments() {
    let (mut f, mut request) = fixture();
    let thread = reserve_file(&mut f, &mut request);
    let mut expire = |cutoff_ms| {
        let attachments::Reply::Sweep(page) = attachments::handle(
            &mut f.db,
            attachments::Request {
                owner: f.person.owner.clone(),
                sender: f.person.sender.clone(),
                command: attachments::Command::Expire {
                    after: None,
                    cutoff_ms,
                },
            },
        )
        .unwrap() else {
            panic!()
        };
        page.garbage
    };
    assert!(expire(1).is_empty());
    assert_eq!(expire(2), vec![(thread, request.attachments[0])]);
    assert_eq!(f.count("thread_assignments"), 0);
    assert_eq!(f.count("threads"), 1);
    assert_eq!(f.count("attachments"), 0);
}

#[test]
fn assign_atomically_binds_the_first_delivery_and_lost_reply_replays_exactly_once() {
    let (mut f, mut request) = fixture();
    let thread = reserve_file(&mut f, &mut request);
    let mut changed = request.clone();
    changed.entity.node_id = Some(Uuid::new_v4());
    assert_eq!(
        assign(&mut f.db, &f.person, &changed, 2).err(),
        Some(Error::NotAllowed)
    );
    f.db.connection.execute_batch("CREATE TEMP TRIGGER fail_pointer BEFORE INSERT ON messages WHEN NEW.kind='thread_reference' BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(assign(&mut f.db, &f.person, &request, 2).is_err());
    assert_eq!(f.count("messages"), 0);
    assert_eq!(f.count("inbox"), 0);
    assert!(
        f.db.read_attachment(&f.person, thread, request.attachments[0])
            .unwrap()
            .unwrap()
            .attachment
            .message_id
            .is_none()
    );
    f.db.connection
        .execute_batch("DROP TRIGGER fail_pointer")
        .unwrap();
    let first = assign(&mut f.db, &f.person, &request, 2).unwrap();
    let replay = assign(&mut f.db, &f.person, &request, 3).unwrap();
    assert!(!first.replayed && replay.replayed);
    assert_eq!(first.answer, replay.answer);
    assert_eq!(first.answer.thread, thread);
    assert_eq!(f.count("messages"), 2);
    assert_eq!(f.count("obligations"), 1);
    assert_eq!(f.count("inbox"), 1);
    assert_eq!(
        cancel(&mut f.db, &f.person, thread).err(),
        Some(Error::NotAllowed)
    );
    changed = request.clone();
    changed.attachments.clear();
    assert_eq!(
        assign(&mut f.db, &f.person, &changed, 3).err(),
        Some(Error::Conflict)
    );
    let delivery = claim(&mut f, &request, thread).unwrap();
    assert_eq!(delivery.work.len(), 1);
    assert_eq!(delivery.work[0].id, first.answer.message);
    let content = &delivery.work[0].content;
    assert_eq!(content.references[0]["entity"], json!(request.entity));
    assert_eq!(content.attachments.len(), 1);
    let file: koru_ai_core::ChatAttachment =
        serde_json::from_value(content.attachments[0].clone()).unwrap();
    assert_eq!(file.id.as_uuid(), request.attachments[0]);
    assert_eq!(file.message_id.unwrap().as_uuid(), first.answer.message);
    let pointer: Vec<u8> =
        f.db.connection
            .query_row(
                "SELECT payload FROM messages WHERE kind='thread_reference' AND thread=?1",
                [f.thread.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(
        decode::<Content>(&pointer).unwrap().references[0],
        json!({"thread":thread,"ref_kind":"assignment"})
    );
}

#[test]
fn wrong_workspace_and_other_owners_never_acquire_an_assignment() {
    let (mut f, mut request) = fixture();
    request.supplied_context.push(SuppliedContextRef {
        workspace_id: Uuid::new_v4(),
        document_id: Uuid::new_v4(),
        title: String::new(),
    });
    assert_eq!(
        assign(&mut f.db, &f.person, &request, 1).err(),
        Some(Error::NotAllowed)
    );
    request.supplied_context.clear();
    let other = Person {
        owner: "elsewhere".into(),
        sender: f.person.sender.clone(),
    };
    assert_eq!(
        assign(&mut f.db, &other, &request, 1).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(f.count("thread_assignments"), 0);
    assert_eq!(f.count("threads"), 1);
}

#[test]
fn every_newer_observation_advances_the_watermark_even_without_a_transition() {
    let (mut f, request) = fixture();
    let thread = assign(&mut f.db, &f.person, &request, 1)
        .unwrap()
        .answer
        .thread;
    let mut observe = |present, rev| {
        reconcile(&mut f.db, &f.person, thread, present, rev, 2)
            .map(|v| (v.link_state, v.link_seq, v.link_doc_rev))
    };
    use LinkState::*;
    assert_eq!(observe(true, 0), Err(Error::InvalidRequest));
    assert_eq!(observe(false, 11), Ok((Pending, 0, 11)));
    assert_eq!(observe(true, 10), Ok((Pending, 0, 11)));
    assert_eq!(observe(true, 11), Err(Error::Conflict));
    assert_eq!(observe(false, 11), Ok((Pending, 0, 11)));
    assert_eq!(observe(true, 12), Ok((Linked, 1, 12)));
    assert_eq!(observe(true, 13), Ok((Linked, 1, 13)));
    assert_eq!(observe(false, 14), Ok((Unlinked, 2, 14)));
    assert_eq!(observe(false, 16), Ok((Unlinked, 2, 16)));
    assert_eq!(observe(true, 15), Ok((Unlinked, 2, 16)));
    assert_eq!(observe(true, 17), Ok((Linked, 3, 17)));
    assert_eq!(
        discover(&f, &request, None)["items"][0]["thread"],
        json!(thread)
    );
}

#[test]
fn assignment_crash_recovery_discovers_missing_origins_and_watermarks_each_durable_edit() {
    use LinkState::*;
    for initially_saved in [false, true] {
        let (mut f, request) = fixture();
        let accepted = assign(&mut f.db, &f.person, &request, 1).unwrap().answer;
        let thread = accepted.thread;
        if initially_saved {
            let first = reconcile(&mut f.db, &f.person, thread, true, 10, 2).unwrap();
            assert_eq!(first.link_state, Linked);
        }
        // Lose the process before the initial pill is saved, or after
        // deletion is durable but before the engine hears about it.
        f.db = Database::from_connection(f.db.connection).unwrap();
        f.db.recover_interrupted_turns().unwrap();
        assert_eq!(
            discover(&f, &request, None)["items"][0]["thread"],
            json!(thread)
        );
        let state = if initially_saved { Unlinked } else { Pending };
        let mut see = |present, rev| {
            reconcile(&mut f.db, &f.person, thread, present, rev, 4)
                .map(|r| (r.link_state, r.link_doc_rev))
        };
        assert_eq!(see(false, 11), Ok((state, 11)));
        assert_eq!(see(true, 10), Ok((state, 11)));
        assert_eq!(see(false, 11), Ok((state, 11)));
        assert_eq!(see(true, 11), Err(Error::Conflict));
        // An undo and a redo coalesced at 13 overtake the delayed restore.
        assert_eq!(see(false, 13), Ok((state, 13)));
        assert_eq!(see(true, 12), Ok((state, 13)));
        // Only an explicit repair, observed at a newer sequence, links it.
        assert_eq!(see(true, 14), Ok((Linked, 14)));
        f.db = Database::from_connection(f.db.connection).unwrap();
        assert_eq!(
            reconcile(&mut f.db, &f.person, thread, false, 13, 5)
                .unwrap()
                .link_state,
            Linked
        );
        assert_eq!(
            assign(&mut f.db, &f.person, &request, 6).unwrap().answer,
            accepted
        );
        assert_eq!(f.count("messages"), 2);
        assert_eq!(f.count("inbox"), 1);
        assert_eq!(f.count("turns"), 0);
    }
}

#[test]
fn discovery_pages_every_origin_even_on_one_node_after_a_missing_link() {
    let (mut f, mut request) = fixture();
    let mut expected = vec![];
    for _ in 0..65 {
        request.id = Uuid::new_v4();
        expected.push(
            assign(&mut f.db, &f.person, &request, 1)
                .unwrap()
                .answer
                .thread,
        );
    }
    expected.sort();
    let first = discover(&f, &request, None);
    let after: OriginCursor = serde_json::from_value(first["next"].clone()).unwrap();
    assert_eq!(after.thread, expected[63]);
    let second = discover(&f, &request, Some(after));
    assert_eq!(second["items"][0]["thread"], json!(expected[64]));
    assert!(second["next"].is_null());
}
