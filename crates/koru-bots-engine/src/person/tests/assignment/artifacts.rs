// SPDX-License-Identifier: MPL-2.0
use super::*;
mod retention;
use crate::{
    attachments::{self, ArtifactPublication, Command as Control, Reply, Request},
    authority::Secret,
    references::ArtifactKind,
};

fn control(job: &mut Job, command: Control) -> Result<Reply, Error> {
    attachments::handle(
        &mut job.f.db,
        Request {
            owner: job.f.who.owner.clone(),
            sender: job.f.who.sender.clone(),
            command,
        },
    )
}

fn output(job: &mut Job, secret: &Secret, request_id: Uuid) -> ArtifactPublication {
    let call = Call::parse(
        Uuid::new_v4(),
        "publish_artifact".into(),
        &serde_json::to_vec(&json!({"request_id":request_id,"file_name":"answer.csv",
            "mime_type":"text/csv","bytes":"YW5zd2VyCjQyCg=="}))
        .unwrap(),
    )
    .unwrap();
    let binding = job
        .f
        .db
        .bind_call(job.worker, secret, &call, Uuid::new_v4(), 10)
        .unwrap();
    let mut record = attachments::tests::record(job.thread, 1);
    record.attachment.file_name = "answer.csv".into();
    record.attachment.media_type = "text/csv".into();
    record.attachment.source = koru_ai_core::AttachmentSource::Drop;
    record.attachment.reference_path = None;
    record.attachment.created_at = koru_ai_core::Timestamp::from_millis(11);
    let bytes = b"answer\n42\n";
    record.attachment.byte_count = bytes.len() as u64;
    record.content_blake3 = blake3::hash(bytes).to_hex().to_string();
    ArtifactPublication {
        secret: secret.clone(),
        descriptor: call.descriptor().clone(),
        request_id,
        binding,
        record,
    }
}

#[test]
fn page_and_published_file_survive_stop_sweep_restart_and_next_provider_delivery() {
    let mut job = Job::new();
    let thread = job.thread;
    assert!(
        job.f
            .db
            .connection
            .query_row("PRAGMA foreign_keys", [], |r| r.get::<_, bool>(0))
            .unwrap()
    );
    let (d, secret) = job.claim_session();
    job.f.db.delivery_accepted(d.turn, d.id).unwrap();
    let page = save_page(&mut job, &secret);
    let request_id = Uuid::new_v4();
    let publish = output(&mut job, &secret, request_id);
    let id = publish.record.attachment.id.as_uuid();
    let before = job.f.db.assign_summary_rev();
    assert!(matches!(
        control(&mut job, Control::ProbeArtifact(publish.clone())),
        Ok(Reply::Artifact(None))
    ));
    let Reply::Artifact(Some(receipt)) =
        control(&mut job, Control::PublishArtifact(publish.clone())).unwrap()
    else {
        panic!("missing receipt")
    };
    assert_eq!(receipt.attachment_id, id);
    assert!(job.f.db.assign_summary_rev() > before);
    // A second MCP delivery has its own binding and candidate folder.
    let again = output(&mut job, &secret, request_id);
    for command in [
        Control::ProbeArtifact(again.clone()),
        Control::PublishArtifact(again.clone()),
    ] {
        let Reply::Artifact(Some(replayed)) = control(&mut job, command).unwrap() else {
            panic!("missing replay")
        };
        assert_eq!(receipt, replayed);
    }
    let mut conflict = again;
    conflict.record.content_blake3 = blake3::hash(b"changed").to_hex().to_string();
    assert_eq!(
        control(&mut job, Control::PublishArtifact(conflict)).err(),
        Some(Error::Conflict)
    );
    job.f
        .db
        .stop_turn(&job.f.who, Uuid::new_v4(), d.turn, 12)
        .unwrap();
    assert!(control(&mut job, Control::PublishArtifact(publish)).is_err());
    let Reply::Sweep(sweep) = control(
        &mut job,
        Control::Expire {
            after: None,
            cutoff_ms: 100,
        },
    )
    .unwrap() else {
        panic!("missing sweep")
    };
    assert!(sweep.garbage.is_empty());
    assert!(matches!(
        control(
            &mut job,
            Control::Collect {
                thread,
                id,
                cutoff_ms: 100
            }
        ),
        Ok(Reply::Collect(false))
    ));

    job.f.db = crate::Database::from_connection(job.f.db.connection).unwrap();
    assert_eq!(job.f.db.recover_interrupted_turns().unwrap(), 0);
    let summary = job.summary(ReferenceStatus::Stopped);
    assert_eq!(summary.artifact_count, 2);
    assert_eq!(summary.primary_artifact.unwrap().document_id, Some(page));
    let first = job
        .f
        .db
        .thread_artifacts(&job.f.who, thread, None, 1)
        .unwrap();
    assert_eq!(first["items"][0]["document_id"], json!(page));
    let next = serde_json::from_value(first["next"].clone()).unwrap();
    let second = job
        .f
        .db
        .thread_artifacts(&job.f.who, thread, Some(next), 1)
        .unwrap();
    assert_eq!(second["items"][0]["id"], json!(receipt.artifact_id));
    assert_eq!(second["items"][0]["kind"], json!(ArtifactKind::File));
    assert_eq!(second["items"][0]["attachment_id"], json!(id));
    assert!(second["next"].is_null());
    for limit in [0, 33] {
        assert_eq!(
            job.f
                .db
                .thread_artifacts(&job.f.who, thread, None, limit)
                .err(),
            Some(Error::InvalidRequest)
        );
    }
    let Reply::Record(Some(bound)) =
        control(&mut job, Control::ReadArtifact { thread, id }).unwrap()
    else {
        panic!("missing file")
    };
    assert_eq!(bound.attachment.ordinal, Some(0));
    let evidence = bound.attachment.message_id.unwrap().as_uuid();
    let rows = job.f.db.read_messages(&job.f.who, thread, 0).unwrap();
    let notices: Vec<_> = rows
        .iter()
        .filter(|m| {
            m.content
                .references
                .first()
                .is_some_and(|r| r["notice"] == "artifact_published")
        })
        .collect();
    assert_eq!(notices.len(), 1);
    let notice = notices[0];
    assert_eq!(notice.id, evidence);
    assert_eq!(notice.kind, "setup_note");
    assert_eq!(notice.sender, job.worker.bot.to_string());
    assert!(notice.content.body.is_empty());
    assert_eq!(notice.content.references[0]["turn"], json!(d.turn.id));
    assert_eq!(notice.content.attachments, vec![json!(bound.attachment)]);
    let follow_up = job.f.send(thread);
    let (next, new_secret) = job.claim_after(Some(d.turn.session));
    assert_eq!(next.work[0].id, follow_up.message);
    assert!(
        next.context
            .iter()
            .any(|m| m.id == evidence && m.content == notice.content)
    );
    let grant = job
        .f
        .db
        .resolve_input(&new_secret, next.turn, next.id)
        .unwrap();
    assert!(grant.files.contains(&bound));
    job.f.db.delivery_accepted(next.turn, next.id).unwrap();
    let replay = output(&mut job, &new_secret, request_id);
    let Reply::Artifact(Some(original)) =
        control(&mut job, Control::ProbeArtifact(replay)).unwrap()
    else {
        panic!("restart lost the receipt")
    };
    assert_eq!(original, receipt);
}

#[test]
fn tied_artifacts_page_once_and_only_whole_thread_purge_removes_their_bindings() {
    let mut job = Job::new();
    let thread = job.thread;
    let (d, secret) = job.claim_session();
    job.f.db.delivery_accepted(d.turn, d.id).unwrap();
    let mut expected = vec![];
    for _ in 0..33 {
        let publish = output(&mut job, &secret, Uuid::new_v4());
        let Reply::Artifact(Some(receipt)) =
            control(&mut job, Control::PublishArtifact(publish)).unwrap()
        else {
            panic!("missing receipt")
        };
        expected.push(receipt.artifact_id);
    }
    expected.sort_unstable_by(|a, b| b.cmp(a));
    let mut seen = vec![];
    let mut before = None;
    for count in [32, 1] {
        let page = job
            .f
            .db
            .thread_artifacts(&job.f.who, thread, before, 32)
            .unwrap();
        let items: Vec<crate::references::ThreadArtifact> =
            serde_json::from_value(page["items"].clone()).unwrap();
        assert_eq!(items.len(), count);
        seen.extend(items.into_iter().map(|i| i.id));
        before = serde_json::from_value(page["next"].clone()).unwrap();
    }
    assert_eq!(seen, expected);
    assert!(before.is_none());
    job.publish(&d);
    let request = Uuid::new_v4();
    let purge = |job: &mut Job| {
        crate::person::purge::thread(
            &mut job.f.db,
            &job.f.who,
            request,
            Some(job.worker.bot),
            thread,
            None,
            20,
        )
    };
    assert_eq!(purge(&mut job).err(), Some(Error::NotAllowed));
    job.f
        .db
        .connection
        .execute(
            "UPDATE threads SET lifecycle='trashed' WHERE id=?1",
            [thread.to_string()],
        )
        .unwrap();
    assert_eq!(purge(&mut job).unwrap().answer.threads, vec![thread]);
    assert!(purge(&mut job).unwrap().replayed);
    let removed: bool = job
        .f
        .db
        .connection
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM thread_artifacts WHERE thread=?1)
          AND NOT EXISTS(SELECT 1 FROM attachments WHERE thread=?1)
          AND NOT EXISTS(SELECT 1 FROM messages WHERE thread=?1)",
            [thread.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert!(removed);
}

#[test]
fn publication_rollback_tombstone_and_denied_open_never_expose_person_uploads() {
    let mut job = Job::new();
    let thread = job.thread;
    let (d, secret) = job.claim_session();
    job.f.db.delivery_accepted(d.turn, d.id).unwrap();
    let request_id = Uuid::new_v4();
    let publish = output(&mut job, &secret, request_id);
    let id = publish.record.attachment.id.as_uuid();
    let mut invalid = publish.clone();
    invalid.binding.turn.generation += 1;
    assert_eq!(
        control(&mut job, Control::PublishArtifact(invalid)).err(),
        Some(Error::NotAllowed)
    );
    let mut invalid = publish.clone();
    invalid.record.attachment.file_name = "../answer.csv".into();
    assert_eq!(
        control(&mut job, Control::PublishArtifact(invalid)).err(),
        Some(Error::InvalidRequest)
    );
    let mut invalid = publish.clone();
    invalid.record.attachment.ordinal = Some(0);
    assert_eq!(
        control(&mut job, Control::PublishArtifact(invalid)).err(),
        Some(Error::InvalidRequest)
    );
    let rev = job.f.db.assign_summary_rev();
    job.f.db.connection.execute_batch("CREATE TEMP TRIGGER fail_artifact BEFORE INSERT ON thread_artifacts BEGIN SELECT RAISE(ABORT,'full'); END;").unwrap();
    assert!(control(&mut job, Control::PublishArtifact(publish.clone())).is_err());
    job.f
        .db
        .connection
        .execute_batch("DROP TRIGGER fail_artifact")
        .unwrap();
    assert_eq!(job.f.db.assign_summary_rev(), rev);
    assert_eq!(
        job.f.db.read_messages(&job.f.who, thread, 0).unwrap().len(),
        1
    );
    assert!(
        job.f
            .db
            .read_attachment(&job.f.who, thread, id)
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        control(
            &mut job,
            Control::Collect {
                thread,
                id,
                cutoff_ms: 100
            }
        ),
        Ok(Reply::Collect(true))
    ));
    assert!(control(&mut job, Control::PublishArtifact(publish)).is_err());
    let retry = output(&mut job, &secret, request_id);
    let id = retry.record.attachment.id.as_uuid();
    control(&mut job, Control::PublishArtifact(retry)).unwrap();
    assert_eq!(job.summary(ReferenceStatus::Working).artifact_count, 1);
    let wrong = Person {
        owner: "someone else".into(),
        sender: "wrong".into(),
    };
    assert_eq!(
        job.f.db.thread_artifacts(&wrong, thread, None, 32).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        attachments::handle(
            &mut job.f.db,
            Request {
                owner: wrong.owner,
                sender: wrong.sender,
                command: Control::ReadArtifact { thread, id }
            }
        )
        .err(),
        Some(Error::NotAllowed)
    );
    let source = job.request.attachments[0];
    assert!(matches!(
        control(&mut job, Control::Read { thread, id: source }),
        Ok(Reply::Record(Some(_)))
    ));
    assert_eq!(
        control(&mut job, Control::ReadArtifact { thread, id: source }).err(),
        Some(Error::NotAllowed)
    );
}
