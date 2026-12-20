// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::person::{queue, threads};
use koru_ai_core::{ChatId, WorkspaceId, bots::threads as model};
use model::{Filter, State, Tab, Threads, View};
use std::collections::BTreeSet;

fn view(f: &Fixture) -> View {
    View {
        include_global: false,
        workspace: f.bot.definition.access.workspace,
        filter: Filter::All,
        search: String::new(),
        cursor: None,
    }
}
fn request(f: &Fixture) -> Threads {
    Threads {
        include_global: false,
        workspace: f.bot.definition.access.workspace,
        tab: Tab::All,
        search: String::new(),
        cursor: None,
    }
}

fn message(f: &Fixture, thread: Uuid, sequence: u64, at: i64, kind: &str, state: &str) -> Uuid {
    let id = Uuid::new_v4();
    f.db.connection
        .execute(
            "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms)
         VALUES(?1,?2,?3,?4,?5,?8,?6,?7)",
            params![
                id.to_string(),
                thread.to_string(),
                sequence,
                f.bot.id.to_string(),
                kind,
                state,
                at,
                serde_json::to_vec(
                    &serde_json::json!({"body":"A publication","references":[],"attachments":[]})
                )
                .unwrap()
            ],
        )
        .unwrap();
    id
}

#[test]
fn display_title_search_checks_membership_before_falling_back_to_the_first_message() {
    let mut f = Fixture::new();
    let side = conversation(&mut f, 10);
    f.send(side.id);
    message(&f, side.id, 2, 11, "words", "published");
    let boot = Uuid::new_v4();
    let visible = |search: &str, count: u64| {
        let page = threads::ranked(
            &f.db,
            &f.who,
            boot,
            f.bot.id,
            8,
            View {
                search: search.to_owned(),
                ..view(&f)
            },
        )
        .unwrap();
        assert_eq!(page.view.total, count);
        let ws = threads::workspace(
            &f.db,
            &f.who,
            boot,
            Threads {
                search: search.to_owned(),
                ..request(&f)
            },
        )
        .unwrap();
        assert_eq!(ws.total, count);
        if count > 0 {
            assert_eq!(page.items[0].0.title, "work");
            assert_eq!(page.items[0].1, ws.items[0]);
            assert_eq!(ws.items[0].thread, side.id);
        }
    };
    visible("work", 0);
    let c = &f.db.connection;
    c.execute(
        "UPDATE threads SET title='' WHERE id=?1",
        [side.id.to_string()],
    )
    .unwrap();
    visible("WoR", 1);
    visible("publication", 0);
    c.execute(
        "DELETE FROM participants WHERE thread=?1 AND kind='person'",
        [side.id.to_string()],
    )
    .unwrap();
    visible("work", 0);
    c.execute(
        "UPDATE threads SET kind='between_bots' WHERE id=?1",
        [side.id.to_string()],
    )
    .unwrap();
    visible("work", 1);
    c.execute(
        "UPDATE threads SET lifecycle='trashed' WHERE id=?1",
        [side.id.to_string()],
    )
    .unwrap();
    visible("work", 0);
}

#[test]
fn main_needs_working_quiet_and_the_workspace_counts_the_same_cards() {
    let mut f = Fixture::new();
    let old = conversation(&mut f, 1).id;
    let recent = conversation(&mut f, 20).id;
    let work = conversation(&mut f, 2).id;
    f.send(work);
    let turn = Uuid::new_v4();
    let c = &f.db.connection;
    c.execute(
        "INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms)
         VALUES(?1,?2,?3,x'7b7d','needs_you',1,x'7b7d',1)",
        params![turn.to_string(), old.to_string(), f.bot.id.to_string()],
    )
    .unwrap();
    for _ in 0..2 {
        c.execute(
            "INSERT INTO questions(id,turn,prompt,state) VALUES(?1,?2,?3,'open')",
            params![
                Uuid::new_v4().to_string(),
                turn.to_string(),
                serde_json::to_vec(
                    &serde_json::json!({"kind":"approval","summary":"Go?","choices":[]})
                )
                .unwrap()
            ],
        )
        .unwrap();
    }
    let boot = Uuid::new_v4();
    let mut v = view(&f);
    let mut ids = vec![];
    loop {
        let page = threads::ranked(&f.db, &f.who, boot, f.bot.id, 2, v.clone()).unwrap();
        assert_eq!(page.view.total, 4);
        assert_eq!(page.view.stamp.engine_boot, boot);
        ids.extend(page.items.into_iter().map(|(t, _)| t.id));
        v.cursor = page.view.next;
        if v.cursor.is_some() {
            let mut searched = v.clone();
            searched.search = "side".into();
            let selected = threads::ranked(&f.db, &f.who, boot, f.bot.id, 2, searched).unwrap();
            assert_eq!(selected.view.total, 3);
            assert_eq!(selected.items[0].1.thread, old);
        }
        if v.cursor.is_none() {
            break;
        }
        assert_eq!(
            threads::ranked(&f.db, &f.who, Uuid::new_v4(), f.bot.id, 2, v.clone()).err(),
            Some(Error::InvalidRequest)
        );
    }
    assert_eq!(ids, [f.bot.main_thread, old, work, recent]);
    let query = request(&f);
    let page = threads::workspace(&f.db, &f.who, boot, query.clone()).unwrap();
    assert_eq!(page.total, 4);
    assert_eq!(page.in_progress, 1);
    assert_eq!(page.items[0].thread, recent);
    let waiting = queue::waiting(
        &f.db,
        &f.who,
        boot,
        koru_ai_core::bots::queue::Waiting {
            include_global: false,
            workspace: query.workspace,
            filter: None,
            cursor: None,
        },
    )
    .unwrap();
    assert_eq!(waiting.total.to_answer, 2);
    assert_eq!(page.stamp, waiting.stamp);
    for row in page.items {
        assert_eq!(
            row.state == State::NeedsYou,
            waiting.rows.iter().any(|r| r.first.thread == row.thread)
        );
    }
    let mut running = query.clone();
    running.tab = Tab::InProgress;
    running.search = " SID ".into();
    let one = threads::workspace(&f.db, &f.who, boot, running.clone()).unwrap();
    assert_eq!(one.total, 1);
    assert_eq!(one.items[0].thread, work);
    running.search = "missing".into();
    assert_eq!(
        threads::workspace(&f.db, &f.who, boot, running)
            .unwrap()
            .total,
        0
    );
    c.execute(
        "UPDATE threads SET title='Renamed',updated_at_ms=200 WHERE id=?1",
        [work.to_string()],
    )
    .unwrap();
    message(
        &f,
        f.bot.main_thread,
        10,
        300,
        "thread_reference",
        "published",
    );
    assert_eq!(
        threads::workspace(&f.db, &f.who, boot, query.clone())
            .unwrap()
            .items[0]
            .thread,
        recent
    );
    let delivery =
        f.db.claim_messages(
            f.bot.id,
            work,
            Uuid::new_v4(),
            Uuid::new_v4(),
            messages::Resume::Rebuilt,
            65536,
            21,
        )
        .unwrap()
        .unwrap();
    f.db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    f.db.publish_reply(
        &messages::Publish {
            command: Uuid::new_v4(),
            turn: delivery.turn,
            body: "Done".into(),
            outputs: vec![],
            stats: None,
        },
        40,
    )
    .unwrap();
    let page = threads::workspace(&f.db, &f.who, boot, query).unwrap();
    assert_eq!(page.in_progress, 0);
    assert_eq!(page.items[0].thread, work);
}

#[test]
fn fifty_plus_equal_times_cursor_reset_and_scope() {
    let mut f = Fixture::new();
    for _ in 0..51 {
        conversation(&mut f, 12);
    }
    let boot = Uuid::new_v4();
    let req = Threads {
        search: "siDE".into(),
        ..request(&f)
    };
    let first = threads::workspace(&f.db, &f.who, boot, req.clone()).unwrap();
    assert_eq!((first.total, first.items.len()), (51, 50));
    let mut req = Threads {
        cursor: first.next,
        ..req
    };
    let next = threads::workspace(&f.db, &f.who, boot, req.clone()).unwrap();
    assert_eq!(next.stamp, first.stamp);
    assert_eq!(next.items.len(), 1);
    assert_eq!(
        first
            .items
            .iter()
            .chain(&next.items)
            .map(|r| r.thread)
            .collect::<BTreeSet<_>>()
            .len(),
        51
    );
    assert!(first.items.last().unwrap().thread < next.items[0].thread);
    assert_eq!(
        threads::workspace(&f.db, &f.who, Uuid::new_v4(), req.clone()).err(),
        Some(Error::InvalidRequest)
    );
    req.search.clear();
    let all = threads::workspace(&f.db, &f.who, boot, req.clone()).unwrap();
    assert_eq!(all.total, 52);
    assert_eq!(all.items[0].thread, first.items[0].thread);
    let last = next.items[0].thread;
    message(&f, last, 1, 30, "words", "published");
    let late = threads::workspace(
        &f.db,
        &f.who,
        boot,
        Threads {
            search: "side".into(),
            ..req.clone()
        },
    )
    .unwrap();
    assert_ne!(
        late.stamp.assign_summary_rev,
        first.stamp.assign_summary_rev
    );
    let fresh = threads::workspace(&f.db, &f.who, boot, request(&f)).unwrap();
    assert_eq!(fresh.stamp, late.stamp);
    assert_eq!(fresh.items[0].thread, last);
    let mut wrong = view(&f);
    wrong.workspace = WorkspaceId::new();
    assert_eq!(
        threads::ranked(&f.db, &f.who, boot, f.bot.id, 50, wrong).err(),
        Some(Error::NotAllowed)
    );
    let outsider = messages::Person {
        owner: "foreign".into(),
        sender: f.who.sender.clone(),
    };
    assert_eq!(
        threads::workspace(&f.db, &outsider, boot, req)
            .unwrap()
            .total,
        0
    );
    assert_eq!(
        threads::ranked(&f.db, &outsider, boot, f.bot.id, 1, view(&f)).err(),
        Some(Error::NotAllowed)
    );
}

#[test]
fn both_lists_cut_by_encoded_bytes_and_resume_after_the_last_equal_time() {
    let mut f = Fixture::new();
    let mut expected = BTreeSet::from([f.bot.main_thread]);
    for _ in 0..8 {
        expected.insert(conversation(&mut f, 12).id);
    }
    // Exercise the byte cutoff independently of title limits on new writes.
    f.db.connection
        .execute(
            "UPDATE threads SET title=?1 WHERE kind='conversation'",
            ["\u{1}".repeat(16_000)],
        )
        .unwrap();
    let boot = Uuid::new_v4();
    let mut req = request(&f);
    let mut ids = BTreeSet::new();
    loop {
        let page = threads::workspace(&f.db, &f.who, boot, req.clone()).unwrap();
        assert_eq!(page.total, expected.len() as u64);
        assert!(serde_json::to_vec(&page).unwrap().len() <= crate::person::MAX_COMMAND_BYTES);
        assert!(page.items.len() < expected.len());
        for item in &page.items {
            assert!(ids.insert(item.thread));
        }
        let Some(cursor) = page.next else { break };
        assert_eq!(cursor.thread, page.items.last().unwrap().thread);
        req.cursor = Some(cursor);
    }
    assert_eq!(ids, expected);
    ids.clear();
    let mut v = view(&f);
    loop {
        let page = threads::ranked(&f.db, &f.who, boot, f.bot.id, 50, v.clone()).unwrap();
        assert_eq!(page.view.total, expected.len() as u64);
        assert!(serde_json::to_vec(&page).unwrap().len() <= crate::person::MAX_COMMAND_BYTES);
        assert!(page.items.len() < expected.len());
        for (thread, item) in &page.items {
            assert_eq!(item.thread, thread.id);
            assert!(ids.insert(thread.id));
        }
        let Some(cursor) = page.view.next else { break };
        assert_eq!(cursor.after, page.items.last().unwrap().1.rank());
        v.cursor = Some(cursor);
    }
    assert_eq!(ids, expected);
}

#[test]
fn reply_position_ignores_person_handover_setup_and_stopped_during_new_work() {
    let mut f = Fixture::new();
    let thread = conversation(&mut f, 1).id;
    let target = crate::references::ReferenceTarget::Conversation {
        thread: ChatId::from_uuid(thread),
    };
    let newest = |f: &Fixture| f.db.reference_summaries(&f.who, &[target]).unwrap()[0].newest_reply;
    assert!(newest(&f).is_none());
    let a = message(&f, thread, 1, 8, "words", "published");
    assert_eq!(
        newest(&f),
        Some(model::ReplyPosition { id: a, position: 1 })
    );
    let b = message(&f, thread, 2, 8, "words", "published");
    message(&f, thread, 3, 20, "words", "accepted");
    message(&f, thread, 4, 21, "setup_note", "published");
    message(&f, thread, 5, 22, "words", "stopped");
    f.send(thread);
    let _delivery =
        f.db.claim_messages(
            f.bot.id,
            thread,
            Uuid::new_v4(),
            Uuid::new_v4(),
            messages::Resume::Rebuilt,
            65536,
            23,
        )
        .unwrap()
        .unwrap();
    for messages in [
        f.db.read_recent_messages(&f.who, thread, None).unwrap(),
        f.db.read_messages(&f.who, thread, 0).unwrap(),
    ] {
        assert_eq!(messages.len(), 6);
        assert_eq!(
            messages
                .iter()
                .filter(|m| m.published_reply)
                .map(|m| m.id)
                .collect::<Vec<_>>(),
            [a, b]
        );
        assert_eq!(
            serde_json::to_value(&messages[1]).unwrap()["published_reply"],
            true
        );
        assert!(
            serde_json::to_value(&messages[2])
                .unwrap()
                .get("published_reply")
                .is_none()
        );
    }
    let expected = Some(model::ReplyPosition { id: b, position: 2 });
    assert_eq!(newest(&f), expected);
    let boot = Uuid::new_v4();
    let page = threads::workspace(&f.db, &f.who, boot, request(&f)).unwrap();
    let row = page.items.iter().find(|r| r.thread == thread).unwrap();
    assert_eq!(row.newest_reply, expected);
    assert_eq!(row.state, State::Working);
    let batch = threads::references(&f.db, &f.who, boot, request(&f).workspace, &[target]).unwrap();
    assert_eq!(batch["stamp"], serde_json::to_value(page.stamp).unwrap());
    assert_eq!(batch["items"][0]["newest_reply"]["id"], b.to_string());
    assert_eq!(
        threads::references(&f.db, &f.who, boot, WorkspaceId::new(), &[target]).err(),
        Some(Error::NotAllowed)
    );
}
