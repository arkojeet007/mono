// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::routines::{Change, tests::Fixture};
use serde_json::json;

mod actions;
#[cfg(all(windows, feature = "cloud-bot-preview"))]
mod cloud;
mod outcomes;
mod profile;

// Exercise the IPC frame the worker writes as well as the page codec.
// This includes Reply::checked's real one-MiB response bound.
fn framed<T: serde::Serialize + serde::de::DeserializeOwned>(page: &T) -> T {
    let value = serde_json::to_value(page).unwrap();
    let reply = crate::worker::Reply::Person(super::super::Reply::checked(value).unwrap());
    let mut bytes = Vec::new();
    koru_ipc::frame::write_frame(&mut bytes, 1, &reply).unwrap();
    let (_, decoded) =
        koru_ipc::frame::read_frame::<_, crate::worker::Reply>(&mut bytes.as_slice()).unwrap();
    let crate::worker::Reply::Person(data) = decoded else {
        panic!()
    };
    serde_json::from_value(data.0).unwrap()
}

fn workspace(f: &Fixture) -> WorkspaceId {
    super::super::read::bot(&f.db.connection, &f.who, f.bot)
        .unwrap()
        .definition
        .access
        .workspace
}

fn request(f: &Fixture) -> Waiting {
    Waiting {
        include_global: false,
        workspace: workspace(f),
        filter: None,
        cursor: None,
    }
}

fn all(f: &Fixture) -> Rows {
    waiting(&f.db, &f.who, Uuid::nil(), request(f)).unwrap()
}

fn card_page(f: &Fixture) -> WaitingCards {
    WaitingCards {
        include_global: false,
        workspace: workspace(f),
        filter: None,
        cursor: None,
        start: None,
    }
}

fn read_marks(f: &Fixture) -> MarksPage {
    marks(
        &f.db,
        &f.who,
        Uuid::nil(),
        Marks {
            include_global: false,
            workspace: workspace(f),
            groups: vec![Some(f.bot)],
            cursor: None,
        },
    )
    .unwrap()
}

fn turns(f: &Fixture, thread: Uuid, at: i64, failure: bool) -> Uuid {
    let key = Uuid::new_v4();
    let details = if failure {
        json!({"setup_failure":"provider"})
    } else {
        json!({})
    };
    f.db.connection
        .execute(
            "INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms)
        VALUES(?1,?2,?3,x'7b7d','needs_you',1,?4,?5)",
            params![
                key.to_string(),
                thread.to_string(),
                f.bot.to_string(),
                serde_json::to_vec(&details).unwrap(),
                at
            ],
        )
        .unwrap();
    key
}

fn side(f: &Fixture) -> Uuid {
    let id = Uuid::new_v4();
    let c = &f.db.connection;
    c.prepare_cached("INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES(?1,?2,'conversation','Side','active')").unwrap()
        .execute(params![id.to_string(),f.bot.to_string()]).unwrap();
    c.prepare_cached(
        "INSERT INTO participants(thread,participant,kind) VALUES(?1,?2,'bot'),(?1,?3,'person')",
    )
    .unwrap()
    .execute(params![id.to_string(), f.bot.to_string(), f.who.sender])
    .unwrap();
    id
}

fn question(f: &Fixture, turn: Uuid, blocking: bool, text: &str) -> Uuid {
    let key = Uuid::new_v4();
    let prompt = json!({"kind":"questions","blocking":blocking,"questions":[{"question":text}]});
    f.db.connection
        .prepare_cached("INSERT INTO questions(id,turn,prompt,state) VALUES(?1,?2,?3,'open')")
        .unwrap()
        .execute(params![
            key.to_string(),
            turn.to_string(),
            serde_json::to_vec(&prompt).unwrap()
        ])
        .unwrap();
    key
}

fn settle(f: &Fixture, key: Uuid) {
    assert_eq!(
        f.db.connection
            .execute(
                "UPDATE questions SET state='answered' WHERE id=?1 AND state='open'",
                [key.to_string()]
            )
            .unwrap(),
        1
    );
}

#[test]
fn main_questions_and_failures_blocking_latest_owned_and_active_only() {
    let f = Fixture::new();
    let turn = turns(&f, f.main, 7, false);
    let a = question(&f, turn, true, "One");
    let b = question(&f, turn, true, "Two");
    question(&f, turn, false, "Never a card");
    let page = all(&f);
    assert_eq!(
        page.total,
        Count {
            to_answer: 2,
            to_read: 0
        }
    );
    assert_eq!(
        page.groups
            .iter()
            .find(|g| g.bot == Some(f.bot))
            .unwrap()
            .count,
        page.total
    );
    assert_eq!(page.listed.len(), 1);
    assert_eq!(page.listed[0].count, page.total);
    let items = cards(&f.db, &f.who, Uuid::nil(), card_page(&f)).unwrap();
    assert_eq!(items.cards.len(), 2);
    assert!(
        items
            .cards
            .iter()
            .all(|c| c.item.question.as_ref().unwrap().thread == f.main)
    );
    let outsider = Person {
        owner: "another".into(),
        sender: f.who.sender.clone(),
    };
    let foreign = WorkspaceId::new();
    for (who, workspace) in [(&outsider, workspace(&f)), (&f.who, foreign)] {
        assert_eq!(
            waiting(
                &f.db,
                who,
                Uuid::nil(),
                Waiting {
                    include_global: false,
                    workspace,
                    ..request(&f)
                }
            )
            .unwrap()
            .total,
            Count::default()
        );
        assert_eq!(
            waiting(
                &f.db,
                who,
                Uuid::nil(),
                Waiting {
                    include_global: false,
                    workspace,
                    filter: Some(Filter::Bot(f.bot)),
                    cursor: None
                }
            )
            .err(),
            Some(Error::NotAllowed)
        );
        assert_eq!(
            cards(
                &f.db,
                who,
                Uuid::nil(),
                WaitingCards {
                    include_global: false,
                    workspace,
                    start: Some(CardId::Question(a)),
                    ..card_page(&f)
                }
            )
            .err(),
            Some(Error::NotAllowed)
        );
        assert_eq!(
            marks(
                &f.db,
                who,
                Uuid::nil(),
                Marks {
                    include_global: false,
                    workspace,
                    groups: vec![Some(f.bot)],
                    cursor: None
                }
            )
            .err(),
            Some(Error::NotAllowed)
        );
    }
    settle(&f, a);
    let fallback = cards(
        &f.db,
        &f.who,
        Uuid::nil(),
        WaitingCards {
            start: Some(CardId::Question(a)),
            ..card_page(&f)
        },
    )
    .unwrap();
    assert!(fallback.gone);
    assert_eq!(fallback.cards[0].address.order.id, CardId::Question(b));
    let failed = turns(&f, f.main, 8, true);
    f.db.connection
        .execute(
            "UPDATE turns SET generation=2 WHERE id=?1",
            [failed.to_string()],
        )
        .unwrap();
    let items = cards(&f.db, &f.who, Uuid::nil(), card_page(&f)).unwrap();
    assert_eq!(items.cards.len(), 1);
    assert_eq!(
        items.cards[0].address.order.id,
        CardId::FailedStart {
            turn: failed,
            generation: 2
        }
    );
    assert_eq!(
        items.cards[0].item.failed_start.as_ref().unwrap().thread,
        f.main
    );
    f.db.connection
        .execute(
            "UPDATE threads SET lifecycle='trashed' WHERE id=?1",
            [f.main.to_string()],
        )
        .unwrap();
    assert!(all(&f).rows.is_empty());
    assert!(read_marks(&f).marks.is_empty());
}

#[test]
fn tied_marks_compare_on_identity_even_backwards_and_across_boots() {
    let f = Fixture::new();
    let turn = turns(&f, f.main, 7, false);
    let before = |f: &Fixture| {
        read_marks(f)
            .marks
            .into_iter()
            .map(|g| g.mark)
            .collect::<BTreeSet<_>>()
    };
    let mut ids = vec![question(&f, turn, true, "a"), question(&f, turn, true, "b")];
    let old = before(&f);
    settle(&f, ids.pop().unwrap());
    assert_eq!(before(&f).len(), 1);
    assert!(before(&f).is_subset(&old));
    ids.push(question(&f, turn, true, "c"));
    assert_eq!(before(&f).difference(&old).count(), 1);
    ids.extend((0..15).map(|_| question(&f, turn, true, "tied")));
    let old = before(&f);
    assert_eq!(old.len(), 17);
    settle(&f, ids.pop().unwrap());
    assert_eq!(before(&f).len(), 16);
    assert!(before(&f).is_subset(&old));
    let old = before(&f);
    let groups = all(&f).groups;
    settle(&f, ids.pop().unwrap());
    question(&f, turn, true, "replacement");
    assert_eq!(before(&f).difference(&old).count(), 1);
    assert_ne!(groups[1].cards_digest, all(&f).groups[1].cards_digest);
    let groups = all(&f).groups;
    let earlier = turns(&f, side(&f), 1, false);
    let q = question(&f, earlier, true, "earlier");
    assert!(before(&f).contains(&Mark::Card(CardId::Question(q))));
    assert_ne!(groups[1].cards_digest, all(&f).groups[1].cards_digest);
    let after_restart = waiting(&f.db, &f.who, Uuid::new_v4(), request(&f)).unwrap();
    assert_eq!(after_restart.groups, all(&f).groups);
}

#[test]
fn pages_ties_byte_cuts_open_row_150_and_reject_old_boot() {
    let f = Fixture::new();
    let boot = Uuid::new_v4();
    let t = turns(&f, f.main, 1, false);
    for _ in 0..201 {
        question(&f, t, true, "Question");
    }
    let first = waiting(&f.db, &f.who, boot, request(&f)).unwrap();
    let first = framed(&first);
    assert_eq!(first.rows.len(), 200);
    let req = Waiting {
        cursor: first.next,
        ..request(&f)
    };
    let second = waiting(&f.db, &f.who, boot, req).unwrap();
    assert_eq!(second.rows.len(), 1);
    assert!(second.next.is_none());
    assert_eq!(
        waiting(&f.db, &f.who, Uuid::new_v4(), req).err(),
        Some(Error::InvalidRequest)
    );
    let expected = first
        .rows
        .iter()
        .chain(&second.rows)
        .map(|r| r.first.order)
        .collect::<Vec<_>>();
    assert!(expected.windows(2).all(|w| w[0] < w[1]));
    let start = expected[149].id;
    let opened = cards(
        &f.db,
        &f.who,
        boot,
        WaitingCards {
            start: Some(start),
            ..card_page(&f)
        },
    )
    .unwrap();
    assert!(!opened.gone);
    assert_eq!(opened.cards.len(), 16);
    assert_eq!(opened.cards[0].address.order.id, start);
    let mut req = card_page(&f);
    let mut found = vec![];
    loop {
        let page = cards(&f.db, &f.who, boot, req).unwrap();
        found.extend(page.cards.iter().map(|c| c.address.order));
        req.cursor = page.next;
        if page.next.is_none() {
            break;
        }
        assert_eq!(
            cards(&f.db, &f.who, Uuid::new_v4(), req).err(),
            Some(Error::InvalidRequest)
        );
    }
    assert_eq!(found, expected);
    let old = turns(&f, side(&f), 0, false);
    for _ in 0..17 {
        question(&f, old, true, &"界".repeat(5500));
    }
    let page = cards(&f.db, &f.who, boot, card_page(&f)).unwrap();
    let page = framed(&page);
    assert!(page.cards.len() < 16 && !page.cards.is_empty());
    assert!(serde_json::to_vec(&page).unwrap().len() <= 262144);
    let cursor = page.next.unwrap();
    assert_eq!(cursor.after, page.cards.last().unwrap().address.order);
    let next = cards(
        &f.db,
        &f.who,
        boot,
        WaitingCards {
            cursor: Some(cursor),
            ..card_page(&f)
        },
    )
    .unwrap();
    assert!(next.cards[0].address.order > cursor.after);
}

#[test]
fn reply_digest_binds_each_position_to_its_thread() {
    let f = Fixture::new();
    let other = side(&f);
    for (thread, position) in [(f.main, 2), (other, 3)] {
        f.db.connection
            .execute(
                "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms)
            VALUES(?1,?2,?3,?4,'words',x'7b7d','published',11)",
                params![
                    Uuid::new_v4().to_string(),
                    thread.to_string(),
                    position,
                    f.bot.to_string()
                ],
            )
            .unwrap();
    }
    let first = all(&f);
    let marks = read_marks(&f);
    assert_eq!(marks.marks.len(), 2);
    for (thread, position) in [(f.main, 2), (other, 3)] {
        assert!(marks.marks.contains(&GroupMark {
            bot: Some(f.bot),
            mark: Mark::Reply { thread, position }
        }));
    }
    f.db.connection
        .execute("UPDATE messages SET sequence=5-sequence", [])
        .unwrap();
    assert_ne!(
        first.groups[1].replies_digest,
        all(&f).groups[1].replies_digest
    );
}

#[test]
fn marks_4097_have_a_stamp_on_each_page_and_current_change_number() {
    let f = Fixture::new();
    let t = turns(&f, f.main, 1, false);
    for _ in 0..4097 {
        question(&f, t, true, "One");
    }
    let timer = Instant::now();
    let summary = all(&f);
    let elapsed = timer.elapsed();
    assert_eq!(summary.total.to_answer, 4097);
    let timer = Instant::now();
    let page = read_marks(&f);
    let read = timer.elapsed();
    let page = framed(&page);
    assert_eq!(page.marks.len(), 4096);
    let request = Marks {
        include_global: false,
        workspace: workspace(&f),
        groups: vec![Some(f.bot)],
        cursor: page.next,
    };
    let timer = Instant::now();
    let last = marks(&f.db, &f.who, Uuid::nil(), request.clone()).unwrap();
    let more = timer.elapsed();
    assert_eq!(last.stamp, page.stamp);
    assert_eq!(last.marks.len(), 1);
    assert!(last.next.is_none() && !page.marks.contains(&last.marks[0]));
    let bytes = serde_json::to_vec(&page).unwrap().len();
    let last_bytes = serde_json::to_vec(&last).unwrap().len();
    assert!(bytes < limits::MAX_PAYLOAD_BYTES);
    eprintln!(
        "4097 Waiting {elapsed:?}, Marks {read:?} {bytes} bytes, further page {more:?} {last_bytes} bytes"
    );
    assert_eq!(
        marks(&f.db, &f.who, Uuid::new_v4(), request.clone()).err(),
        Some(Error::InvalidRequest)
    );
    question(&f, t, true, "new");
    let changed = marks(&f.db, &f.who, Uuid::nil(), request).unwrap();
    assert_ne!(
        changed.stamp.assign_summary_rev,
        page.stamp.assign_summary_rev
    );
    assert_eq!(changed.stamp.engine_boot, page.stamp.engine_boot);
}

#[test]
fn speed_many_conversations_and_many_results() {
    let f = Fixture::new();
    let c = &f.db.connection;
    c.execute_batch("BEGIN").unwrap();
    for _ in 0..2000 {
        let thread = side(&f);
        crate::configuration::seed(c, f.bot, thread).unwrap();
    }
    c.execute_batch("COMMIT").unwrap();
    let timer = Instant::now();
    let empty = all(&f);
    let threads = timer.elapsed();
    assert!(empty.rows.is_empty());
    eprintln!("one Bot with 2000 conversations Waiting {threads:?}");
    {
        use crate::person::threads;
        use koru_ai_core::bots::threads as model;
        let workspace = workspace(&f);
        let timer = Instant::now();
        let ranked = threads::ranked(
            &f.db,
            &f.who,
            Uuid::nil(),
            f.bot,
            50,
            model::View {
                include_global: false,
                workspace,
                filter: model::Filter::All,
                search: String::new(),
                cursor: None,
            },
        )
        .unwrap();
        let rank_time = timer.elapsed();
        assert_eq!((ranked.view.total, ranked.items.len()), (2001, 50));
        let timer = Instant::now();
        let first = threads::workspace(
            &f.db,
            &f.who,
            Uuid::nil(),
            model::Threads {
                include_global: false,
                workspace,
                tab: model::Tab::All,
                search: String::new(),
                cursor: None,
            },
        )
        .unwrap();
        let all_time = timer.elapsed();
        assert_eq!((first.total, first.items.len()), (2001, 50));
        assert_eq!(first.stamp, ranked.view.stamp);
        eprintln!(
            "one Bot with 2000 conversations ranked {rank_time:?} {} bytes, workspace {all_time:?} {} bytes",
            serde_json::to_vec(&ranked).unwrap().len(),
            serde_json::to_vec(&first).unwrap().len()
        );
    }

    let mut f = Fixture::new();
    let d = super::super::read::bot(&f.db.connection, &f.who, f.bot)
        .unwrap()
        .definition;
    for i in 0..100 {
        if i != 0 {
            f.bot = Uuid::new_v4();
            let created =
                super::super::change::create(&f.db.connection, &f.who, f.bot, &d, 1).unwrap();
            f.main = serde_json::from_value(created["main_thread"].clone()).unwrap();
        }
        let routine = f.create();
        let c = &f.db.connection;
        c.execute_batch("BEGIN").unwrap();
        for n in 1..=20 {
            let reply = Uuid::new_v4();
            let card = Uuid::new_v4();
            for (id, thread, kind) in [
                (reply, routine.thread, "words"),
                (card, f.main, "thread_reference"),
            ] {
                c.prepare_cached("INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms)
                    VALUES(?1,?2,?3,?4,?5,?6,'published',?3)").unwrap().execute(params![
                    id.to_string(),thread.to_string(),n,f.bot.to_string(),kind,
                    serde_json::to_vec(&json!({"body":"A result","references":[],"attachments":[]})).unwrap()]).unwrap();
            }
            c.prepare_cached("INSERT INTO routine_occurrences(id,routine,definition_revision,occurrence_ms,manual,state,reply,card,recorded_at_ms,updated_at_ms,review)
                VALUES(?1,?2,1,?3,0,'answered',?4,?5,?3,?3,'pending')").unwrap().execute(params![
                Uuid::new_v4().to_string(),routine.id.to_string(),n,reply.to_string(),card.to_string()]).unwrap();
        }
        c.execute_batch("COMMIT").unwrap();
    }
    let timer = Instant::now();
    let results = all(&f);
    let elapsed = timer.elapsed();
    assert_eq!(results.total.to_read, 2000);
    assert_eq!(results.rows.len(), 100);
    assert_eq!(results.groups.len(), 101);
    let timer = Instant::now();
    let first = marks(
        &f.db,
        &f.who,
        Uuid::nil(),
        Marks {
            include_global: false,
            workspace: workspace(&f),
            groups: results.groups.iter().map(|g| g.bot).collect(),
            cursor: None,
        },
    )
    .unwrap();
    let first_cost = timer.elapsed();
    assert_eq!(first.marks.len(), 2100);
    let first_bytes = serde_json::to_vec(&first).unwrap().len();
    eprintln!("100 Bots full Marks {first_cost:?} {first_bytes} bytes");
    let timer = Instant::now();
    let changed = read_marks(&f);
    let cost = timer.elapsed();
    assert_eq!(changed.marks.len(), 21);
    eprintln!(
        "100 Bots 2000 results Waiting {elapsed:?}, one changed group Marks {cost:?} {} bytes",
        serde_json::to_vec(&changed).unwrap().len()
    );
}

#[test]
fn routine_metadata_is_scoped_and_charged_to_the_page() {
    let mut f = Fixture::new();
    let mut expected = BTreeSet::new();
    for _ in 0..201 {
        let r = f.create();
        expected.insert(r.id);
        // Stress worst-case JSON escaping with deliberately oversized names.
        f.db.connection
            .execute(
                "UPDATE routines SET name=?1 WHERE id=?2",
                params![String::from_utf8(vec![1; 1024]).unwrap(), r.id.to_string()],
            )
            .unwrap();
        let t = turns(&f, r.thread, 1, false);
        question(&f, t, true, "Read this");
    }
    let mut req = request(&f);
    loop {
        let page = framed(&waiting(&f.db, &f.who, Uuid::nil(), req).unwrap());
        assert_eq!(page.total.to_answer, 201);
        assert!(page.rows.len() < 200);
        assert_eq!(page.routines.len(), page.rows.len());
        for (info, row) in page.routines.iter().zip(page.rows.iter()) {
            assert_eq!(Some(info.share.routine), row.first.routine);
            assert!(expected.remove(&info.share.routine));
            assert_eq!(info.share.questions, 1);
        }
        req.cursor = page.next;
        if req.cursor.is_none() {
            break;
        }
    }
    assert!(expected.is_empty());
}

#[test]
fn result_boundaries_advance_across_tied_or_earlier_times() {
    let mut f = Fixture::new();
    let r = f.create();
    let mut last = 0;
    for (now, time) in [(10, 12), (20, 12), (30, 1)] {
        f.change(
            Change::RunNow {
                bot: f.bot,
                routine: r.id,
                revision: 1,
            },
            now,
        );
        let delivery = f.claim(&r, now + 1);
        f.publish(&delivery, time);
        let rows = all(&f);
        let through = rows
            .groups
            .iter()
            .find(|g| g.bot == Some(f.bot))
            .unwrap()
            .through_sequence
            .unwrap();
        assert!(through > last);
        assert_eq!(rows.routines[0].through_sequence, Some(through));
        assert_eq!(rows.routines[0].share.newest_ms, 12);
        last = through;
    }
}

#[test]
fn deleted_routine_keeps_grouped_results_and_filter_authority() {
    let mut f = Fixture::new();
    let r = f.create();
    for now in [10, 30] {
        f.change(
            Change::RunNow {
                bot: f.bot,
                routine: r.id,
                revision: 1,
            },
            now,
        );
        let d = f.claim(&r, now + 1);
        f.publish(&d, now + 2);
    }
    f.change(
        Change::Delete {
            bot: f.bot,
            routine: r.id,
            revision: 1,
        },
        40,
    );
    let rows = all(&f);
    assert_eq!(rows.total.to_read, 2);
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.rows[0].count, 2);
    assert_eq!(rows.rows[0].first.order.at_ms, 12);
    let info = &rows.routines[0];
    assert_eq!(info.share.newest_ms, 32);
    assert_eq!(info.share.results, 2);
    assert!(info.deleted && !info.share.enabled);
    assert!(info.through_sequence.is_some());
    assert_eq!(info.through_sequence, rows.groups[1].through_sequence);
    {
        use crate::person::threads;
        use koru_ai_core::bots::threads as model;
        let workspace = workspace(&f);
        let all = threads::workspace(
            &f.db,
            &f.who,
            Uuid::nil(),
            model::Threads {
                include_global: false,
                workspace,
                tab: model::Tab::All,
                search: String::new(),
                cursor: None,
            },
        )
        .unwrap();
        let result = all.items.iter().find(|row| row.thread == r.thread).unwrap();
        assert_eq!(result.state, model::State::NeedsYou);
        assert_eq!(result.result_count, rows.total.to_read);
        let bot_name: String =
            f.db.connection
                .query_row(
                    "SELECT name FROM bots WHERE id=?1",
                    [f.bot.to_string()],
                    |row| row.get(0),
                )
                .unwrap();
        let by_name = threads::workspace(
            &f.db,
            &f.who,
            Uuid::nil(),
            model::Threads {
                include_global: false,
                workspace,
                tab: model::Tab::All,
                search: bot_name.to_uppercase(),
                cursor: None,
            },
        )
        .unwrap();
        assert!(by_name.items.iter().any(|row| row.thread == r.thread));
        let routine = threads::ranked(
            &f.db,
            &f.who,
            Uuid::nil(),
            f.bot,
            50,
            model::View {
                include_global: false,
                workspace,
                filter: model::Filter::Routines,
                search: String::new(),
                cursor: None,
            },
        )
        .unwrap();
        assert_eq!(routine.view.total, 1);
        assert_eq!(routine.items[0].1.state, model::State::Quiet);
        assert_eq!(routine.items[0].1.result_count, 2);
        assert!(routine.items[0].1.newest_reply.is_some());
    }
    let filter = Some(Filter::Routine(r.id));
    let page = cards(
        &f.db,
        &f.who,
        Uuid::nil(),
        WaitingCards {
            filter,
            ..card_page(&f)
        },
    )
    .unwrap();
    assert_eq!(page.cards.len(), 2);
    assert_eq!(page.cards[0].address, rows.rows[0].first);
    for item in page.cards {
        let occurrence = item.item.occurrence;
        f.db.skip_routine_review(&f.who, Uuid::new_v4(), f.bot, occurrence, 42)
            .unwrap();
        assert!(
            !read_marks(&f)
                .marks
                .iter()
                .any(|m| m.mark == Mark::Card(CardId::Result(occurrence)))
        );
    }
    assert_eq!(all(&f).total, Count::default());
    assert_eq!(
        waiting(
            &f.db,
            &f.who,
            Uuid::nil(),
            Waiting {
                include_global: false,
                workspace: WorkspaceId::new(),
                filter,
                cursor: None
            }
        )
        .err(),
        Some(Error::NotAllowed)
    );
}
