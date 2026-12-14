// SPDX-License-Identifier: MPL-2.0
//! Review reads the same question and turn identities as the assigned thread.
use super::*;
use crate::routines::review::{Cursor, Item, Page};

impl Job {
    fn exact_queue(&self, who: &Person, thread: Uuid) -> Result<Page, Error> {
        let value = read::query(
            &self.f.db,
            who,
            Query::RoutineReviews {
                bot: self.worker.bot,
                before: None,
                routine: None,
                thread: Some(thread),
            },
        )?;
        Ok(serde_json::from_value(value).unwrap())
    }

    fn another_thread(&mut self, now: i64) -> Uuid {
        let mut request = self.request.clone();
        request.id = Uuid::new_v4();
        request.thread = None;
        request.entity.node_id = Some(Uuid::new_v4());
        request.attachments.clear();
        assignment::assign(&mut self.f.db, &self.f.who, &request, now)
            .unwrap()
            .answer
            .thread
    }

    fn queue(&self, count: usize) -> Vec<Item> {
        let page = self
            .f
            .db
            .routine_reviews(&self.f.who, self.worker.bot, None)
            .unwrap();
        assert_eq!(page.count, count as u64);
        assert_eq!(page.items.len(), count);
        assert!(page.routines.is_empty());
        if count != 0 {
            let source = self.summary(ReferenceStatus::NeedsYou).origin;
            for item in &page.items {
                assert_eq!(item.assignment_origin, source);
                assert!(item.routine.is_nil());
                assert!(!json!(item).to_string().contains("excerpt_snapshot"));
            }
        }
        page.items
    }

    fn ask(&mut self, d: &Delivery) -> Uuid {
        let request_id = protocol::QuestionRequestId::mint();
        self.f
            .db
            .question_event(
                d.turn,
                &protocol::AgentEvent::QuestionsRequired {
                    turn_id: d.turn.id.to_string().parse().unwrap(),
                    request_id,
                    questions: vec![protocol::AgentQuestion {
                        id: "scope".into(),
                        header: String::new(),
                        question: "Which pages?".into(),
                        options: vec![],
                        allow_other: true,
                        secret: false,
                    }],
                    blocking: true,
                    delivery: protocol::QuestionsDelivery::InTurn,
                },
                6,
            )
            .unwrap();
        request_id.as_uuid()
    }

    fn answer(&mut self, id: Uuid, question: Uuid) -> Result<bool, Error> {
        let answer = Answer::Questions {
            answers: Some(vec![protocol::QuestionAnswer {
                question_id: "scope".into(),
                value: protocol::QuestionAnswerValue::Text {
                    text: "Both".into(),
                },
            }]),
        };
        self.f
            .db
            .answer_question(
                &self.f.who,
                id,
                question,
                &answer,
                &mut Transient::default(),
                7,
            )
            .map(|receipt| receipt.replayed)
    }
}

#[test]
fn two_assignment_questions_share_one_origin_but_settle_independently_across_surfaces() {
    let mut job = Job::new();
    let (d, _) = job.claim_session();
    job.f.db.delivery_accepted(d.turn, d.id).unwrap();
    let first = job.ask(&d);
    let second = job.ask(&d);
    let page = job.queue(2);
    let other_surface = job.f.db.read_questions(&job.f.who, job.thread).unwrap();
    assert_eq!(other_surface.len(), 2);
    for key in [first, second] {
        assert!(
            other_surface
                .iter()
                .any(|q| q.id == key && q.turn == d.turn.id)
        );
        let item = page.iter().find(|row| row.occurrence == key).unwrap();
        assert_eq!(item.review.as_deref(), Some("question"));
        let q = item.question.as_ref().unwrap();
        assert_eq!(q.thread, job.thread);
        assert_eq!(q.id, key);
        assert_eq!(q.thread_kind.as_deref(), Some("conversation"));
        assert!(q.provider_available);
    }
    // Both surfaces saw the open question before either actor command ran.
    // Only a replay of the winning command may succeed a second time.
    let command = Uuid::new_v4();
    assert_eq!(job.answer(command, first), Ok(false));
    assert_eq!(job.answer(Uuid::new_v4(), first), Err(Error::StaleTurn));
    assert_eq!(job.answer(command, first), Ok(true));
    assert_eq!(job.queue(1)[0].occurrence, second);
    job.f
        .db
        .question_answer_sent(d.turn, first, command)
        .unwrap();
    let command = Uuid::new_v4();
    assert_eq!(job.answer(command, second), Ok(false));
    job.f
        .db
        .question_answer_sent(d.turn, second, command)
        .unwrap();
    job.queue(0);
    job.publish(&d);
    job.summary(ReferenceStatus::Replied);
    job.queue(0);
}

#[test]
fn expired_assignment_approval_and_stop_remove_only_the_settled_entries() {
    let mut job = Job::new();
    let (d, _) = job.claim_session();
    job.f.db.delivery_accepted(d.turn, d.id).unwrap();
    let question = job.ask(&d);
    let approval_id = protocol::ApprovalId::mint();
    let turn_id = d.turn.id.to_string().parse().unwrap();
    let choices = protocol::one_time_approval_choices();
    let grant = choices.iter().find(|c| c.intent.grants()).unwrap().id;
    job.f
        .db
        .question_event(
            d.turn,
            &protocol::AgentEvent::ApprovalRequired {
                turn_id,
                approval_id,
                summary: "Save the page".into(),
                choices,
                detail: None,
            },
            8,
        )
        .unwrap();
    assert!(
        job.queue(2)
            .iter()
            .any(|row| row.occurrence == approval_id.as_uuid())
    );
    job.f
        .db
        .question_event(
            d.turn,
            &protocol::AgentEvent::ApprovalExpired {
                turn_id,
                approval_id,
            },
            9,
        )
        .unwrap();
    assert_eq!(job.queue(1)[0].occurrence, question);
    let answer = Answer::Approval {
        decision: protocol::ApprovalDecision::Approve,
        choice: Some(grant),
    };
    assert_eq!(
        job.f
            .db
            .answer_question(
                &job.f.who,
                Uuid::new_v4(),
                approval_id.as_uuid(),
                &answer,
                &mut Transient::default(),
                10
            )
            .err(),
        Some(Error::StaleTurn)
    );
    job.f
        .db
        .stop_turn(&job.f.who, Uuid::new_v4(), d.turn, 11)
        .unwrap();
    job.summary(ReferenceStatus::Stopped);
    job.queue(0);
    assert_eq!(job.answer(Uuid::new_v4(), question), Err(Error::StaleTurn));
}

#[test]
fn assignment_review_reopens_only_outstanding_work_and_never_recounts_an_answer() {
    let mut job = Job::new();
    let (d, _) = job.claim_session();
    job.f.db.delivery_accepted(d.turn, d.id).unwrap();
    let question = job.ask(&d);
    job.queue(1);
    job.f.db = Database::from_connection(job.f.db.connection).unwrap();
    job.f.db.recover_interrupted_turns().unwrap();
    let page = job.queue(1);
    assert_eq!(page[0].occurrence, question);
    assert!(!page[0].question.as_ref().unwrap().provider_available);
    assert_eq!(job.answer(Uuid::new_v4(), question), Ok(false));
    job.queue(0);
    job.f.db = Database::from_connection(job.f.db.connection).unwrap();
    job.f.db.recover_interrupted_turns().unwrap();
    job.queue(0);
}

#[test]
fn assignment_failed_start_keeps_the_turn_identity_until_retry() {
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
    let turn = job.snapshot().turns.remove(0);
    let page = job.queue(1);
    let entry = &page[0];
    assert_eq!(entry.occurrence, turn.id);
    assert_eq!(entry.review.as_deref(), Some("failed_start"));
    let start = entry.failed_start.as_ref().unwrap();
    assert_eq!((start.turn, start.generation), (turn.id, turn.generation));
    assert_eq!(start.thread, job.thread);
    assert_eq!(start.thread_kind.as_deref(), Some("conversation"));
    assert_eq!(start.reason, "provider");
    let action = job.retry(turn.id);
    job.f.change(action);
    job.queue(0);
}

#[test]
fn submitted_assignment_is_required_to_enrich_a_visible_conversation() {
    let mut job = Job::new();
    let (d, _) = job.claim_session();
    job.f.db.delivery_accepted(d.turn, d.id).unwrap();
    let key = job.ask(&d);
    job.queue(1);
    let other = Person {
        owner: "another".into(),
        sender: job.f.who.sender.clone(),
    };
    assert_eq!(
        job.f.db.routine_reviews(&other, job.worker.bot, None).err(),
        Some(Error::NotAllowed)
    );
    let absent = Person {
        owner: job.f.who.owner.clone(),
        sender: "not a participant".into(),
    };
    for caller in [&other, &absent] {
        assert_eq!(
            job.exact_queue(caller, job.thread).err(),
            Some(Error::NotAllowed)
        );
    }
    assert_eq!(
        job.exact_queue(&job.f.who, job.f.bot.main_thread).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        job.f
            .db
            .routine_reviews(&absent, job.worker.bot, None)
            .unwrap()
            .count,
        0
    );
    // A draft normally can't run. Fault-inject it beside an otherwise visible
    // conversation to verify the join cannot project its private snapshot.
    for sql in [
        "UPDATE thread_assignments SET draft=1",
        "DELETE FROM thread_assignments",
    ] {
        job.f.db.connection.execute(sql, []).unwrap();
        assert_eq!(
            job.exact_queue(&job.f.who, job.thread).err(),
            Some(Error::NotAllowed)
        );
        let page = job
            .f
            .db
            .routine_reviews(&job.f.who, job.worker.bot, None)
            .unwrap();
        assert_eq!(page.count, 1);
        assert_eq!(page.items[0].occurrence, key);
        assert!(page.items[0].assignment_origin.is_none());
        assert!(json!(&page.items[0]).get("assignment_origin").is_none());
    }
}

#[test]
fn assignment_filter_precedes_both_global_limits_and_survives_settlement() {
    let mut job = Job::new();
    let (first, _) = job.claim_session();
    job.f.db.delivery_accepted(first.turn, first.id).unwrap();
    let original_question = job.ask(&first);
    let mut failures = Vec::new();
    for i in 0..=16 {
        let now = 20 + i;
        let failed = job.another_thread(now);
        job.f
            .db
            .setup_failure(
                job.worker,
                Uuid::new_v4(),
                failed,
                None,
                crate::configuration::SetupFailure::Provider,
                now,
            )
            .unwrap();
        failures.push(failed);
        if i != 0 {
            let thread = job.another_thread(now);
            let d = job
                .f
                .db
                .claim_messages(
                    job.worker.bot,
                    thread,
                    job.worker.incarnation,
                    Uuid::new_v4(),
                    Resume::Rebuilt,
                    256 * 1024,
                    now,
                )
                .unwrap()
                .unwrap();
            job.f.db.delivery_accepted(d.turn, d.id).unwrap();
            job.ask(&d);
        }
    }
    let global = job
        .f
        .db
        .routine_reviews(&job.f.who, job.worker.bot, None)
        .unwrap();
    assert_eq!(global.count, 34);
    assert_eq!(global.items.len(), 32);
    assert!(global.items[..16].iter().all(|row| {
        row.question
            .as_ref()
            .is_some_and(|q| q.thread != job.thread)
    }));
    assert!(global.items[16..].iter().all(|row| {
        row.failed_start
            .as_ref()
            .is_some_and(|s| s.thread != failures[0])
    }));

    let questions = job.exact_queue(&job.f.who, job.thread).unwrap();
    let starts = job.exact_queue(&job.f.who, failures[0]).unwrap();
    for page in [&questions, &starts] {
        assert_eq!((page.count, page.items.len()), (1, 1));
        assert!(page.routines.is_empty() && page.next.is_none());
        assert!(page.items[0].assignment_origin.is_some());
    }
    assert_eq!(questions.items[0].occurrence, original_question);
    assert_eq!(
        starts.items[0].failed_start.as_ref().unwrap().thread,
        failures[0]
    );
    assert_eq!(job.answer(Uuid::new_v4(), original_question), Ok(false));
    let settled = job.exact_queue(&job.f.who, job.thread).unwrap();
    assert_eq!((settled.count, settled.items.len()), (0, 0));
    assert_eq!(
        job.f
            .db
            .routine_reviews(&job.f.who, job.worker.bot, None)
            .unwrap()
            .count,
        33
    );
}

#[test]
fn assignment_filter_rejects_combined_filters_and_inactive_threads() {
    let job = Job::new();
    for (routine, before) in [
        (Some(Uuid::new_v4()), None),
        (
            None,
            Some(Cursor {
                at_ms: 1,
                id: Uuid::new_v4(),
            }),
        ),
    ] {
        let result = read::query(
            &job.f.db,
            &job.f.who,
            Query::RoutineReviews {
                bot: job.worker.bot,
                before,
                routine,
                thread: Some(job.thread),
            },
        );
        assert_eq!(result.err(), Some(Error::InvalidRequest));
    }
    job.f
        .db
        .connection
        .execute(
            "UPDATE threads SET lifecycle='archived' WHERE id=?1",
            [job.thread.to_string()],
        )
        .unwrap();
    assert_eq!(
        job.exact_queue(&job.f.who, job.thread).err(),
        Some(Error::NotAllowed)
    );
}
