// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    messages,
    questions::{Answer, Prompt, Question, Transient},
};
use koru_session_protocol::ApprovalDecision;

fn range(f: &Fixture, start_ms: i64, end_ms: i64, section: HistorySection) -> Handled {
    Handled {
        include_global: false,
        workspace: workspace(f),
        start_ms,
        end_ms,
        section,
        cursor: None,
    }
}

fn day(f: &Fixture, request: Handled) -> HistoryPage<Question> {
    framed(&history::handled(&f.db, &f.who, Uuid::nil(), request).unwrap())
}

fn month(f: &Fixture, bounds: &[i64]) -> HistoryMonth {
    framed(
        &history::days(
            &f.db,
            &f.who,
            Uuid::nil(),
            HistoryDays {
                include_global: false,
                workspace: workspace(f),
                boundaries_ms: bounds.to_vec(),
            },
        )
        .unwrap(),
    )
}

fn result(f: &mut Fixture) -> review::Item {
    let routine = f.create();
    let id = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: routine.id,
                revision: routine.revision,
            },
            10,
        )
        .occurrence
        .unwrap()
        .id;
    let delivery = f.claim(&routine, 11);
    f.publish(&delivery, 12);
    f.db.routine_review(&f.who, f.bot, id, 0).unwrap().item
}

#[test]
fn moving_a_waiting_routine_across_the_cursor_keeps_the_marks_and_definition() {
    let mut f = Fixture::new();
    let routine = f.create();
    let id = f
        .change(
            Change::RunNow {
                bot: f.bot,
                routine: routine.id,
                revision: routine.revision,
            },
            10,
        )
        .occurrence
        .unwrap()
        .id;
    let delivery = f.claim(&routine, 11);
    f.publish(&delivery, 12);
    let main = turns(&f, f.main, 10, false);
    for _ in 0..17 {
        question(&f, main, true, "Main question");
    }
    let t = turns(&f, routine.thread, 20, false);
    f.db.connection
        .execute("UPDATE turns SET generation=2 WHERE id=?1", [t.to_string()])
        .unwrap();
    let q = question(&f, t, true, "Routine question");
    let marks = |f: &Fixture| read_marks(f).marks.into_iter().collect::<BTreeSet<_>>();
    let old = marks(&f);
    let digest = all(&f).groups[1].cards_digest.clone();
    let high = Uuid::new_v4();
    let raise = Change::SetImportance {
        bot: f.bot,
        routine: routine.id,
        level: Level::High,
    };
    for (time, level, cmd) in [(30, Level::High, high), (40, Level::Low, Uuid::new_v4())] {
        let mut request = card_page(&f);
        let first = cards(&f.db, &f.who, Uuid::nil(), request).unwrap();
        request.cursor = first.next;
        assert!(request.cursor.is_some());
        let action = Change::SetImportance {
            bot: f.bot,
            routine: routine.id,
            level,
        };
        let changed = crate::routines::change(&mut f.db, &f.who, cmd, &action, time).unwrap();
        assert!(!changed.replayed);
        assert_eq!(changed.answer.routine.revision, routine.revision);
        assert_eq!(changed.answer.routine.importance, level);
        let late = cards(&f.db, &f.who, Uuid::nil(), request).unwrap();
        assert!(late.stamp.assign_summary_rev > first.stamp.assign_summary_rev);
        assert_eq!(old, marks(&f));
        assert_eq!(digest, all(&f).groups[1].cards_digest);
        let mut ids = vec![];
        let mut request = card_page(&f);
        loop {
            let page = cards(&f.db, &f.who, Uuid::nil(), request).unwrap();
            ids.extend(page.cards.iter().map(|c| c.address.order));
            request.cursor = page.next;
            if request.cursor.is_none() {
                break;
            }
        }
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(ids.iter().map(|o| o.id).collect::<BTreeSet<_>>().len(), 19);
        let start = if level == Level::High { 0 } else { 17 };
        assert_eq!(ids[start].id, CardId::Question(q));
        assert_eq!(ids[start + 1].id, CardId::Result(id));
        assert_eq!(ids[start + 1].level, level);
        assert_eq!(
            all(&f).total,
            Count {
                to_answer: 18,
                to_read: 1
            }
        );
    }
    let before = f.db.assign_summary_rev();
    assert!(
        crate::routines::change(&mut f.db, &f.who, high, &raise, 50)
            .unwrap()
            .replayed
    );
    assert_eq!(before, f.db.assign_summary_rev());
    assert_eq!(all(&f).rows.last().unwrap().first.order.level, Level::Low);
}

#[test]
fn one_outcome_moves_days_only_on_a_real_conversation_reply() {
    let mut f = Fixture::new();
    let item = result(&mut f);
    let monday = range(&f, 0, 20, HistorySection::Cleared);
    let tuesday = range(&f, 20, 30, HistorySection::Handled);
    let send = messages::Envelope {
        mentions: vec![],
        id: Uuid::new_v4(),
        to: f.bot,
        thread: Some(f.main),
        in_reply_to: Some(item.card),
        body: "Discuss".into(),
        attachments: vec![],
        references: vec![],
        deadline_ms: None,
        reply_to: messages::ReplyTo::Thread,
    };
    f.db.skip_routine_review(&f.who, Uuid::new_v4(), f.bot, item.occurrence, 15)
        .unwrap();
    let source = CardSource {
        workspace: workspace(&f),
        occurrence: item.occurrence,
    };
    assert_eq!(
        f.db.accept_from(&f.who, &send, Some(source), 20).err(),
        Some(Error::AlreadySettled)
    );
    assert_eq!(day(&f, monday).rows[0].outcome, HistoryOutcome::Cleared);
    assert!(day(&f, tuesday).rows.is_empty());
    assert_eq!(month(&f, &[0, 20, 30]).days, [true, false]);
    for (time, replay) in [(20, false), (31, true)] {
        assert_eq!(
            f.db.accept_message(&f.who, &send, time).unwrap().replayed,
            replay
        );
        assert_eq!(day(&f, monday).counts, HistoryCounts::default());
        let page = day(&f, tuesday);
        assert_eq!(page.rows.len(), 1);
        assert_eq!(page.rows[0].outcome, HistoryOutcome::Replied);
        assert_eq!(page.rows[0].at_ms, 20);
        assert_eq!(page.counts.replied, 1);
        assert_eq!(month(&f, &[0, 20, 30, 40]).days, [false, true, false]);
    }
}

pub(super) fn pending_answer(f: &Fixture, decision: Option<ApprovalDecision>) -> (Uuid, Answer) {
    let t = turns(f, f.main, 1, false);
    f.db.connection
        .execute(
            "UPDATE turns SET worker_incarnation=?1 WHERE id=?2",
            params![Uuid::new_v4().to_string(), t.to_string()],
        )
        .unwrap();
    let (prompt, answer) = match decision {
        Some(decision) => (
            Prompt::Approval {
                summary: "Save".into(),
                choices: vec![],
                detail: None,
            },
            Answer::Approval {
                decision,
                choice: None,
            },
        ),
        None => (
            Prompt::Questions {
                questions: vec![],
                blocking: true,
                delivery: Default::default(),
            },
            Answer::Questions { answers: None },
        ),
    };
    let id = question(f, t, true, "Question");
    f.db.connection
        .execute(
            "UPDATE questions SET prompt=?1 WHERE id=?2",
            params![serde_json::to_vec(&prompt).unwrap(), id.to_string()],
        )
        .unwrap();
    (id, answer)
}

fn answer(f: &mut Fixture, at: i64, decision: Option<ApprovalDecision>) {
    let (id, answer) = pending_answer(f, decision);
    let command = Uuid::new_v4();
    for (time, replay) in [(at, false), (at + 100, true)] {
        assert_eq!(
            f.db.answer_question(
                &f.who,
                command,
                id,
                &answer,
                &mut Transient::default(),
                time
            )
            .unwrap()
            .replayed,
            replay
        );
    }
}

#[test]
fn accepted_answers_and_done_have_one_time_and_cancelled_or_legacy_rows_are_absent() {
    let mut f = Fixture::new();
    let item = result(&mut f);
    let done = Uuid::new_v4();
    for time in [22, 42] {
        f.db.settle_routine_review(&f.who, done, f.bot, item.occurrence, true, time)
            .unwrap();
    }
    answer(&mut f, 21, None);
    answer(&mut f, 22, Some(ApprovalDecision::Approve));
    answer(&mut f, 23, Some(ApprovalDecision::Reject));
    let t = turns(&f, f.main, 1, false);
    let cancelled = question(&f, t, true, "cancelled");
    f.db.connection
        .execute(
            "UPDATE questions SET state='cancelled' WHERE id=?1",
            [cancelled.to_string()],
        )
        .unwrap();
    settle(&f, question(&f, t, true, "old"));
    turns(&f, side(&f), 20, true);
    let page = day(&f, range(&f, 0, 30, HistorySection::Handled));
    assert_eq!(
        page.counts,
        HistoryCounts {
            answered: 1,
            approved: 1,
            declined: 1,
            done: 1,
            ..Default::default()
        }
    );
    assert_eq!(
        page.rows
            .iter()
            .map(|r| (r.at_ms, r.outcome))
            .collect::<Vec<_>>(),
        [
            (23, HistoryOutcome::Declined),
            (22, HistoryOutcome::Done),
            (22, HistoryOutcome::Approved),
            (21, HistoryOutcome::Answered)
        ]
    );
    assert!(page.rows[0].question.as_ref().unwrap().answer.is_some());
    assert!(!page.rows[0].question.as_ref().unwrap().provider_available);
    assert!(
        day(&f, range(&f, 30, 200, HistorySection::Handled))
            .rows
            .is_empty()
    );
    assert_eq!(month(&f, &[0, 20, 30]).days, [false, true]);
}

#[test]
fn variable_midnights_gaps_and_authority_apply_to_counts_and_nearest_times_too() {
    let mut f = Fixture::new();
    let hour = 3_600_000;
    let t = 23 * hour;
    let next = t + 25 * hour;
    let item = result(&mut f);
    assert!(!month(&f, &[0, t, next]).any);
    f.db.skip_routine_review(&f.who, Uuid::new_v4(), f.bot, item.occurrence, t)
        .unwrap();
    answer(&mut f, next + 10, None);
    assert_eq!(
        month(&f, &[0, t, next, next + 1, next + 11]).days,
        [false, true, false, true]
    );
    let empty = month(&f, &[t + 1, t + 2, next]);
    assert!(empty.any);
    assert_eq!(empty.days, [false, false]);
    assert_eq!(
        (empty.before_ms, empty.after_ms),
        (Some(t), Some(next + 10))
    );
    let mut request = range(&f, 0, t, HistorySection::Cleared);
    assert!(day(&f, request).rows.is_empty());
    request.start_ms = t;
    request.end_ms = next;
    assert_eq!(day(&f, request).counts.cleared, 1);
    let days = HistoryDays {
        include_global: false,
        workspace: workspace(&f),
        boundaries_ms: vec![0, t, next],
    };
    let other = Person {
        owner: "other".into(),
        sender: f.who.sender.clone(),
    };
    assert!(
        !history::days(&f.db, &other, Uuid::nil(), days.clone())
            .unwrap()
            .any
    );
    assert_eq!(
        history::handled(&f.db, &other, Uuid::nil(), request)
            .unwrap()
            .counts,
        HistoryCounts::default()
    );
    assert!(
        !history::days(
            &f.db,
            &f.who,
            Uuid::nil(),
            HistoryDays {
                include_global: false,
                workspace: WorkspaceId::new(),
                ..days.clone()
            }
        )
        .unwrap()
        .any
    );
    for boundaries_ms in [vec![], vec![0], vec![0, 0], vec![1, 0], (0..33).collect()] {
        assert_eq!(
            history::days(
                &f.db,
                &f.who,
                Uuid::nil(),
                HistoryDays {
                    boundaries_ms,
                    ..days.clone()
                }
            )
            .err(),
            Some(Error::InvalidRequest)
        );
    }
    assert_eq!(
        history::handled(
            &f.db,
            &f.who,
            Uuid::nil(),
            Handled {
                start_ms: next,
                ..request
            }
        )
        .err(),
        Some(Error::InvalidRequest)
    );
    f.db.connection
        .execute("DELETE FROM participants WHERE kind='person'", [])
        .unwrap();
    assert!(!history::days(&f.db, &f.who, Uuid::nil(), days).unwrap().any);
    assert_eq!(day(&f, request).counts, HistoryCounts::default());
}

#[test]
fn one_thousand_cleared_cannot_crowd_out_six_handled_even_at_the_same_time() {
    let mut f = Fixture::new();
    let routine = f.create();
    let c = &f.db.connection;
    c.execute_batch("BEGIN").unwrap();
    for n in 1..=1006 {
        let reply = Uuid::new_v4();
        let card = Uuid::new_v4();
        for (id, thread, kind) in [
            (reply, routine.thread, "words"),
            (card, f.main, "thread_reference"),
        ] {
            c.prepare_cached(
                "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms)
                VALUES(?1,?2,?3,?4,?5,?6,'published',?3)",
            )
            .unwrap()
            .execute(params![
                id.to_string(),
                thread.to_string(),
                n,
                f.bot.to_string(),
                kind,
                serde_json::to_vec(&json!({"body":"A result","references":[],"attachments":[]}))
                    .unwrap()
            ])
            .unwrap();
        }
        c.prepare_cached("INSERT INTO routine_occurrences(id,routine,definition_revision,occurrence_ms,manual,state,reply,card,recorded_at_ms,updated_at_ms,review,reviewed_at_ms)
            VALUES(?1,?2,1,?3,0,'answered',?4,?5,?3,?3,?6,2000)").unwrap().execute(params![
            Uuid::new_v4().to_string(),routine.id.to_string(),n,reply.to_string(),card.to_string(),
            if n<=6 {"handled"} else {"skipped"}]).unwrap();
    }
    c.execute_batch("COMMIT").unwrap();
    let mut request = range(&f, 0, 2001, HistorySection::Handled);
    let handled = day(&f, request);
    assert_eq!(handled.rows.len(), 6);
    assert!(handled.next.is_none());
    assert_eq!(
        handled.counts,
        HistoryCounts {
            done: 6,
            cleared: 1000,
            ..Default::default()
        }
    );
    request.section = HistorySection::Cleared;
    let mut ids = BTreeSet::new();
    loop {
        let page = day(&f, request);
        assert_eq!(page.counts, handled.counts);
        assert_eq!(page.rows.len(), 50);
        for row in page.rows {
            assert!(ids.insert(row.row.first.order.id));
        }
        request.cursor = page.next;
        if page.next.is_none() {
            break;
        }
        assert_eq!(
            history::handled(&f.db, &f.who, Uuid::new_v4(), request).err(),
            Some(Error::InvalidRequest)
        );
    }
    assert_eq!(ids.len(), 1000);
}
