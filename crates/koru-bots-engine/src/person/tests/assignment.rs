// SPDX-License-Identifier: MPL-2.0

//! Exercise the person-facing ledger and worker authority together. The only
//! synthetic boundary is the provider and its confirmed native page effect.
use super::*;
use crate::{
    authority::{Call, Mint, Worker},
    messages::{
        Delivery, Publish, Resume,
        assignment::{self, Assignment},
    },
    operations::{self, Outcome},
    questions::{Answer, Transient},
    references::{ReferenceStatus, ReferenceSummary, ReferenceTarget},
};
use koru_ai_core::{ChatId, bots::assignment::EntityOrigin};
use koru_delegate_core::{NativeResultKind, NativeResultReference};
use koru_session_protocol as protocol;
use koru_store_core::NativeEffectKind;
use serde_json::json;

mod artifacts;
mod review;

struct Job {
    f: Fixture,
    thread: Uuid,
    worker: Worker,
    request: Assignment,
    first: Uuid,
}

impl Job {
    fn new() -> Self {
        let mut f = Fixture::new();
        let bot = f.bot.id;
        let worker = Worker {
            bot,
            incarnation: Uuid::new_v4(),
        };
        f.db.connection
            .execute(
                "INSERT INTO workers VALUES (?1,?2,1,1)",
                params![bot.to_string(), worker.incarnation.to_string()],
            )
            .unwrap();
        let mut policy = f.bot.definition.access.clone();
        policy.access = koru_delegate_core::BotAccess::Workspace;
        f.db.connection
            .execute(
                "UPDATE bots SET access=?1",
                [serde_json::to_vec(&policy).unwrap()],
            )
            .unwrap();
        let entity = EntityOrigin {
            workspace_id: policy.workspace.as_uuid(),
            document_id: Uuid::new_v4(),
            node_id: Some(Uuid::new_v4()),
            entity_kind: "task".into(),
            title_snapshot: "Source".into(),
            excerpt_snapshot: "Summarize".into(),
        };
        let id = Uuid::new_v4();
        let thread = assignment::prepare(&mut f.db, &f.who, id, &[bot], &entity, 1).unwrap();
        let mut attachments = vec![];
        for (kind, bytes) in [
            (
                koru_ai_core::AttachmentKind::File,
                b"synthetic file".as_slice(),
            ),
            (
                koru_ai_core::AttachmentKind::Image,
                b"synthetic image".as_slice(),
            ),
        ] {
            let mut file = crate::attachments::tests::record(thread, 1);
            file.attachment.kind = kind;
            file.attachment.source = koru_ai_core::AttachmentSource::Drop;
            file.attachment.reference_path = None;
            file.attachment.byte_count = bytes.len() as u64;
            if kind == koru_ai_core::AttachmentKind::Image {
                file.attachment.media_type = "image/png".into();
                file.attachment.file_name = "fixture.png".into();
            }
            file.content_blake3 = blake3::hash(bytes).to_hex().to_string();
            f.db.stage_attachment(&f.who, &file).unwrap();
            attachments.push(file.attachment.id.as_uuid());
        }
        let request = Assignment {
            id,
            thread: Some(thread),
            assignees: vec![bot],
            mentions: Vec::new(),
            entity,
            instructions: "Compare both sources".into(),
            supplied_context: vec![],
            attachments,
        };
        let accepted = assignment::assign(&mut f.db, &f.who, &request, 2).unwrap();
        let recovered = assignment::assign(&mut f.db, &f.who, &request, 3).unwrap();
        assert!(recovered.replayed);
        assert_eq!(accepted.answer, recovered.answer);
        Self {
            f,
            thread,
            worker,
            request,
            first: accepted.answer.message,
        }
    }
    fn snapshot(&self) -> ThreadView {
        serde_json::from_value(
            read::query(
                &self.f.db,
                &self.f.who,
                Query::Thread {
                    thread: self.thread,
                },
            )
            .unwrap(),
        )
        .unwrap()
    }
    fn summary(&self, status: ReferenceStatus) -> ReferenceSummary {
        let mut result = self
            .f
            .db
            .reference_summaries(
                &self.f.who,
                &[ReferenceTarget::Conversation {
                    thread: ChatId::from_uuid(self.thread),
                }],
            )
            .unwrap();
        assert_eq!(result.len(), 1);
        let row = result.remove(0);
        assert_eq!(row.status, status);
        assert_eq!(
            row.origin.as_ref().unwrap().node_id,
            self.request.entity.node_id
        );
        row
    }
    fn claim(&mut self, resume: Resume) -> Delivery {
        self.f
            .db
            .claim_messages(
                self.worker.bot,
                self.thread,
                self.worker.incarnation,
                Uuid::new_v4(),
                resume,
                256 * 1024,
                5,
            )
            .unwrap()
            .unwrap()
    }
    fn claim_session(&mut self) -> (Delivery, crate::authority::Secret) {
        self.claim_after(None)
    }
    fn claim_after(&mut self, predecessor: Option<Uuid>) -> (Delivery, crate::authority::Secret) {
        let issued = self
            .f
            .db
            .mint_session(
                self.worker,
                Mint {
                    command: Uuid::new_v4(),
                    thread: self.thread,
                    predecessor,
                },
                3,
            )
            .unwrap();
        let delivery = self
            .f
            .db
            .claim_session_messages(self.worker, issued.session, Resume::Rebuilt, 256 * 1024, 4)
            .unwrap()
            .unwrap();
        (delivery, issued.secret.unwrap())
    }
    fn retry(&self, turn: Uuid) -> Change {
        Change::RetrySetup {
            expected_generation: None,
            thread: self.thread,
            turn,
            fresh: false,
        }
    }
    fn publish(&mut self, d: &Delivery) -> Uuid {
        let answer = Publish {
            command: Uuid::new_v4(),
            turn: d.turn,
            body: "Completed".into(),
            outputs: vec![],
            stats: None,
        };
        let result = self.f.db.publish_reply(&answer, 18).unwrap();
        assert_eq!(result.answer.answered, 1);
        assert!(self.f.db.publish_reply(&answer, 19).unwrap().replayed);
        result.answer.message
    }
}

#[test]
fn assignment_worker_delivery_native_page_and_main_reference_are_one_chain() {
    let mut job = Job::new();
    job.summary(ReferenceStatus::Working);
    let (d, secret) = job.claim_session();
    let db = &mut job.f.db;
    let grant = db.resolve_input(&secret, d.turn, d.id).unwrap();
    assert_eq!(grant.delivery.work.len(), 1);
    assert_eq!(grant.delivery.work[0].id, job.first);
    assert_eq!(
        grant.delivery.work[0].content.references[0]["entity"],
        json!(job.request.entity)
    );
    assert_eq!(grant.files.len(), 2);
    for (i, bytes) in [b"synthetic file".as_slice(), b"synthetic image".as_slice()]
        .into_iter()
        .enumerate()
    {
        let file = &grant.files[i];
        assert_eq!(file.attachment.id.as_uuid(), job.request.attachments[i]);
        assert_eq!(file.attachment.message_id.unwrap().as_uuid(), job.first);
        assert_eq!(
            file.content_blake3,
            blake3::hash(bytes).to_hex().to_string()
        );
    }
    db.delivery_accepted(d.turn, d.id).unwrap();
    let document = save_page(&mut job, &secret);
    let rev = job.f.db.assign_summary_rev();
    let message = job.publish(&d);
    assert!(job.f.db.assign_summary_rev() > rev);
    let summary = job.summary(ReferenceStatus::Replied);
    assert_eq!(summary.reply, Some(message));
    assert_eq!(summary.artifact_count, 1);
    let artifact = summary.primary_artifact.unwrap();
    assert_eq!(artifact.document_id, Some(document));
    assert_eq!(artifact.title, "Research");
    let pointers: u64 = job
        .f
        .db
        .connection
        .query_row(
            "SELECT count(*) FROM messages WHERE thread=?1 AND kind='thread_reference'
        AND json_extract(CAST(payload AS TEXT),'$.references[0].thread')=?2
        AND json_extract(CAST(payload AS TEXT),'$.references[0].ref_kind')='assignment'",
            params![job.f.bot.main_thread.to_string(), job.thread.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(pointers, 1);
    assert_eq!(job.snapshot().waiting_messages, 0);
    let page = job
        .f
        .db
        .routine_reviews(&job.f.who, job.worker.bot, None)
        .unwrap();
    assert_eq!(page.count, 0);
    assert!(
        page.items.is_empty(),
        "ordinary completion stays out of review"
    );
}

fn save_page(job: &mut Job, secret: &crate::authority::Secret) -> Uuid {
    let db = &mut job.f.db;
    let call = Call::parse(
        Uuid::new_v4(),
        "create_document".into(),
        br#"{"title":"Research"}"#,
    )
    .unwrap();
    let binding = db
        .bind_call(job.worker, secret, &call, Uuid::new_v4(), 5)
        .unwrap();
    let boundary = Uuid::new_v4();
    let prepared = operations::Prepared {
        tags: Vec::new(),
        directed: None,
        kind: NativeEffectKind::CreateDocument,
        workspace: job.f.bot.definition.access.workspace,
        document: None,
        fingerprint: [1; 32],
        expected_revision: None,
        title: "Research".into(),
    };
    let intent = db
        .record_operation(
            boundary,
            Uuid::new_v4(),
            secret,
            binding.id,
            call.descriptor(),
            Uuid::new_v4(),
            prepared,
            6,
        )
        .unwrap();
    let operations::Admission::Execute(record) = db
        .acquire_operation(
            boundary,
            Uuid::new_v4(),
            secret,
            binding.id,
            call.descriptor(),
            &intent.key,
            [1; 32],
            7,
        )
        .unwrap()
    else {
        panic!("no execution lease")
    };
    let evidence = NativeResultReference {
        operation_id: record.key.operation,
        workspace: record.store.workspace,
        document: record.store.document,
        version: vec![2, 1, 2, 2, 4],
        title: "Research".into(),
        confirmed_at_ms: 8,
        kind: NativeResultKind::CreatedPage,
        version_id: None,
    };
    db.report_operation(
        boundary,
        Uuid::new_v4(),
        &record.key,
        record.lease.as_ref().unwrap(),
        Outcome::Applied {
            evidence,
            result: json!({"document":record.store.document}),
        },
        9,
    )
    .unwrap();
    record.store.document.as_uuid()
}

#[test]
fn assignment_question_and_approval_resolve_on_the_exact_turn_then_allow_follow_up() {
    let mut job = Job::new();
    let (d, _secret) = job.claim_session();
    job.f.db.delivery_accepted(d.turn, d.id).unwrap();
    let mut transient = Transient::default();
    let question = protocol::QuestionRequestId::mint();
    let approval = protocol::ApprovalId::mint();
    let choices = protocol::one_time_approval_choices();
    let approved = choices.iter().find(|c| c.intent.grants()).unwrap().id;
    let turn_id = d.turn.id.to_string().parse().unwrap();
    for (key, event, answer) in [
        (
            question.as_uuid(),
            protocol::AgentEvent::QuestionsRequired {
                turn_id,
                request_id: question,
                questions: vec![protocol::AgentQuestion {
                    id: "source".into(),
                    header: String::new(),
                    question: "Which source?".into(),
                    options: vec![],
                    allow_other: true,
                    secret: false,
                }],
                blocking: true,
                delivery: protocol::QuestionsDelivery::InTurn,
            },
            Answer::Questions {
                answers: Some(vec![protocol::QuestionAnswer {
                    question_id: "source".into(),
                    value: protocol::QuestionAnswerValue::Text {
                        text: "Both".into(),
                    },
                }]),
            },
        ),
        (
            approval.as_uuid(),
            protocol::AgentEvent::ApprovalRequired {
                turn_id,
                approval_id: approval,
                summary: "Save the page".into(),
                choices,
                detail: None,
            },
            Answer::Approval {
                decision: protocol::ApprovalDecision::Approve,
                choice: Some(approved),
            },
        ),
    ] {
        job.f.db.question_event(d.turn, &event, 6).unwrap();
        job.summary(ReferenceStatus::NeedsYou);
        assert_eq!(job.snapshot().turns[0].id, d.turn.id);
        let id = Uuid::new_v4();
        for replay in [false, true] {
            let result = job
                .f
                .db
                .answer_question(&job.f.who, id, key, &answer, &mut transient, 7)
                .unwrap();
            assert_eq!(result.replayed, replay);
        }
        let pending = job
            .f
            .db
            .pending_question_answers(d.turn, &transient)
            .unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].command, id);
        job.f.db.question_answer_sent(d.turn, key, id).unwrap();
        job.summary(ReferenceStatus::Working);
    }
    job.publish(&d);
    job.summary(ReferenceStatus::Replied);
    let follow_up = job.f.send(job.thread);
    let next = job.claim(Resume::Rebuilt);
    assert_eq!(next.work.len(), 1);
    assert_eq!(next.work[0].id, follow_up.message);
    job.f.db.delivery_accepted(next.turn, next.id).unwrap();
    job.publish(&next);
    job.summary(ReferenceStatus::Replied);
}

#[test]
fn retry_of_a_stopped_foreign_message_or_turn_cannot_make_it_runnable() {
    for sql in [
        "UPDATE messages SET payload=CAST(json_set(CAST(payload AS TEXT),'$.workspace','b') AS BLOB)",
        "UPDATE turns SET details=CAST(json_set(CAST(details AS TEXT),'$.reach',json_array('b')) AS BLOB)",
    ] {
        let mut job = Job::new();
        let delivery = job.claim(Resume::Rebuilt);
        job.f
            .db
            .delivery_accepted(delivery.turn, delivery.id)
            .unwrap();
        job.f
            .db
            .stop_turn(&job.f.who, Uuid::new_v4(), delivery.turn, 6)
            .unwrap();
        let snapshot = job.snapshot();
        let action = job.retry(snapshot.turns[0].id);
        job.f.db.connection.execute(sql, []).unwrap();
        crate::database::compatibility::preflight(&job.f.db.connection).unwrap();
        assert_eq!(
            change::apply(&mut job.f.db, &job.f.who, Uuid::new_v4(), &action, 7).err(),
            Some(Error::SchemaTooNew)
        );
        assert_eq!(job.snapshot().waiting_messages, 0);
        assert_eq!(job.snapshot().turns[0].state, "stopped");
        job.summary(ReferenceStatus::Stopped);
    }
}

#[test]
fn assignment_stop_then_explicit_retry_restores_exact_work_once_and_fences_stale_commands() {
    let mut job = Job::new();
    let d = job.claim(Resume::Rebuilt);
    job.f.db.delivery_accepted(d.turn, d.id).unwrap();
    let stop = Uuid::new_v4();
    job.f.db.stop_turn(&job.f.who, stop, d.turn, 6).unwrap();
    job.summary(ReferenceStatus::Stopped);
    let snapshot = job.snapshot();
    assert_eq!(snapshot.waiting_messages, 0);
    assert_eq!(snapshot.turns[0].state, "stopped");
    let action = job.retry(snapshot.turns[0].id);
    let id = Uuid::new_v4();
    let wrong = Person {
        owner: "someone else".into(),
        sender: job.f.who.sender.clone(),
    };
    assert_eq!(
        change::apply(&mut job.f.db, &wrong, id, &action, 7).err(),
        Some(Error::NotAllowed)
    );
    job.f.db.connection.execute_batch("CREATE TEMP TRIGGER no_retry BEFORE INSERT ON inbox BEGIN SELECT RAISE(ABORT,'full'); END;").unwrap();
    assert!(change::apply(&mut job.f.db, &job.f.who, id, &action, 7).is_err());
    job.summary(ReferenceStatus::Stopped);
    job.f
        .db
        .connection
        .execute_batch("DROP TRIGGER no_retry")
        .unwrap();
    for replay in [false, true] {
        assert_eq!(
            change::apply(&mut job.f.db, &job.f.who, id, &action, 8)
                .unwrap()
                .replayed,
            replay
        );
    }
    assert!(
        job.f
            .db
            .configuration(job.worker, job.thread)
            .unwrap()
            .fresh_session
    );
    assert_eq!(job.snapshot().waiting_messages, 1);
    assert_eq!(
        change::apply(&mut job.f.db, &job.f.who, Uuid::new_v4(), &action, 9).err(),
        Some(Error::StaleTurn)
    );
    assert_eq!(
        job.f
            .db
            .stop_turn(&job.f.who, Uuid::new_v4(), d.turn, 10)
            .err(),
        Some(Error::StaleTurn)
    );
    assert!(
        job.f
            .db
            .stop_turn(&job.f.who, stop, d.turn, 10)
            .unwrap()
            .replayed
    );
    job.summary(ReferenceStatus::Working);
    let next = job.claim(Resume::Resumed {
        found_deliveries: vec![d.id],
    });
    assert_eq!(next.work.len(), 1);
    assert_eq!(next.work[0].id, job.first);
    assert_eq!(
        next.work[0].content.attachments,
        d.work[0].content.attachments
    );
    assert!(next.turn.generation > d.turn.generation);
    job.f.db.delivery_accepted(next.turn, next.id).unwrap();
    job.publish(&next);
    job.summary(ReferenceStatus::Replied);
    assert_eq!(
        change::apply(&mut job.f.db, &job.f.who, Uuid::new_v4(), &action, 19).err(),
        Some(Error::StaleTurn)
    );
}

#[test]
fn assignment_new_follow_up_excludes_retry_of_previous_stopped_turn() {
    let mut job = Job::new();
    let d = job.claim(Resume::Rebuilt);
    job.f
        .db
        .stop_turn(&job.f.who, Uuid::new_v4(), d.turn, 6)
        .unwrap();
    let action = job.retry(d.turn.id);
    let follow_up = job.f.send(job.thread);
    job.summary(ReferenceStatus::Working);
    assert_eq!(
        change::apply(&mut job.f.db, &job.f.who, Uuid::new_v4(), &action, 7).err(),
        Some(Error::StaleTurn)
    );
    let next = job.claim(Resume::Rebuilt);
    assert_eq!(next.work.len(), 1);
    assert_eq!(next.work[0].id, follow_up.message);
    job.f.db.delivery_accepted(next.turn, next.id).unwrap();
    job.publish(&next);
    job.summary(ReferenceStatus::Replied);
}

#[test]
fn assignment_failed_retry_restores_the_same_refused_input() {
    let mut job = Job::new();
    let d = job.claim(Resume::Rebuilt);
    job.f.db.interrupt_turn(d.turn).unwrap();
    assert_eq!(
        job.f
            .db
            .claim_messages(
                job.worker.bot,
                job.thread,
                job.worker.incarnation,
                Uuid::new_v4(),
                Resume::Rebuilt,
                1024,
                6
            )
            .err(),
        Some(Error::InputTooSmall)
    );
    job.summary(ReferenceStatus::Failed);
    let snapshot = job.snapshot();
    assert_eq!(snapshot.waiting_messages, 0);
    assert_eq!(snapshot.turns[0].state, "interrupted");
    let action = job.retry(snapshot.turns[0].id);
    job.f.change(action);
    job.summary(ReferenceStatus::Working);
    let next = job.claim(Resume::Rebuilt);
    assert_eq!(next.work[0].id, job.first);
    assert_eq!(
        next.work[0].content.attachments,
        d.work[0].content.attachments
    );
    job.f.db.delivery_accepted(next.turn, next.id).unwrap();
    job.publish(&next);
    job.summary(ReferenceStatus::Replied);
}

#[test]
fn assignment_interruption_recovers_only_owed_work_and_setup_retry_can_start() {
    for stop_first in [false, true] {
        let mut job = Job::new();
        job.f
            .db
            .setup_failure(
                job.worker,
                Uuid::new_v4(),
                job.thread,
                None,
                crate::configuration::SetupFailure::Provider,
                3,
            )
            .unwrap();
        job.summary(ReferenceStatus::NeedsYou);
        let failed = job.snapshot().turns.remove(0);
        if stop_first {
            // A nil worker must never match an actual incarnation, even on a failed start.
            assert_eq!(
                job.f
                    .db
                    .stop_turn(
                        &job.f.who,
                        Uuid::new_v4(),
                        messages::Turn {
                            id: failed.id,
                            generation: failed.generation,
                            worker: Uuid::nil(),
                            session: Uuid::nil(),
                        },
                        4
                    )
                    .err(),
                Some(Error::StaleTurn)
            );
            job.f
                .db
                .stop_turn(
                    &job.f.who,
                    Uuid::new_v4(),
                    messages::Turn {
                        id: failed.id,
                        generation: failed.generation,
                        session: Uuid::nil(),
                        worker: job.worker.incarnation,
                    },
                    4,
                )
                .unwrap();
            job.summary(ReferenceStatus::Stopped);
            let card = Change::RetrySetup {
                expected_generation: Some(failed.generation),
                thread: job.thread,
                turn: failed.id,
                fresh: false,
            };
            assert_eq!(
                change::apply(&mut job.f.db, &job.f.who, Uuid::new_v4(), &card, 5).err(),
                Some(Error::StaleTurn)
            );
            job.summary(ReferenceStatus::Stopped);
        }
        let action = job.retry(failed.id);
        job.f.change(action);
        job.summary(ReferenceStatus::Working);
        let interrupted = job.claim(Resume::Rebuilt);
        assert_eq!(job.f.db.recover_interrupted_turns().unwrap(), 1);
        let resumed = job.claim(Resume::Resumed {
            found_deliveries: vec![interrupted.id],
        });
        assert!(resumed.work.is_empty());
        assert!(resumed.resume_accepted.contains(&interrupted.id));
        job.publish(&resumed);
        job.summary(ReferenceStatus::Replied);
    }
}
