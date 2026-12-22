// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    cloud_inbox::{Update, collect},
    person::Query,
};
use koru_agent_accounts::cloud_routes::Route;

fn fixture() -> (Fixture, Route) {
    let owner = Uuid::new_v4();
    let f = Fixture::with_person(
        Database::in_memory().unwrap(),
        Person {
            owner: owner.to_string(),
            sender: format!("person:{owner}"),
        },
    );
    let route = Route {
        owner,
        bot: f.bot,
        thread: f.main,
        listener: [1; 32],
        port: 1,
        remote: true,
        paired: false,
    };
    (f, route)
}

#[test]
fn pod_priority_receipt_reorders_waiting_results_before_the_next_poll() {
    let (mut f, route) = fixture();
    let r = f.create();
    actions::publish(&mut f, &r, 10, 12);
    let page = f.db.routine_reviews(&f.who, f.bot, None).unwrap();
    let load = || {
        collect(route.bot, page.clone(), |_| {
            Ok(json!({
                "routine": { "bot": route.bot, "id": r.id, "thread": r.thread }
            }))
        })
        .unwrap()
    };
    f.db.apply_reviews(route, 1, Update::Refresh(load()));
    assert_eq!(all(&f).rows[0].first.order.level, Level::Normal);
    f.db.apply_reviews(
        route,
        3,
        Update::Importance {
            routine: r.id,
            thread: r.thread,
            level: Level::High,
        },
    );
    f.db.apply_reviews(route, 2, Update::Refresh(load()));
    assert_eq!(all(&f).rows[0].first.order.level, Level::High);
    assert_eq!(
        cards(&f.db, &f.who, Uuid::nil(), card_page(&f))
            .unwrap()
            .cards[0]
            .address
            .order
            .level,
        Level::High
    );
}

#[test]
fn saved_pod_title_survives_an_older_poll_and_clearing_the_last_result() {
    use koru_ai_core::bots::threads::{Tab, Threads};
    let (mut f, route) = fixture();
    let r = f.create();
    let occurrence = actions::publish(&mut f, &r, 10, 12);
    let page = f.db.routine_reviews(&f.who, f.bot, None).unwrap();
    let load = || {
        collect(route.bot, page.clone(), |_| {
            Ok(json!({"routine":{"bot":route.bot,"id":r.id,"thread":r.thread}}))
        })
        .unwrap()
    };
    f.db.apply_reviews(route, 1, Update::Refresh(load()));
    let before = all(&f);
    let edited = |revision, name: &str| Update::Edited {
        routine: r.id,
        thread: r.thread,
        revision,
        name: name.into(),
        next_due_ms: Some(100),
    };
    f.db.apply_reviews(route, 3, edited(r.revision + 2, "Fetch News"));
    f.db.apply_reviews(route, 2, Update::Refresh(load()));
    f.db.apply_reviews(route, 4, edited(r.revision + 1, "Old name"));
    let after = all(&f);
    assert_ne!(before.stamp, after.stamp);
    assert_eq!(after.total, before.total);
    assert_eq!(after.rows[0].title, "Fetch News");
    assert_eq!(after.routines[0].share.name, "Fetch News");
    let cards = cards(&f.db, &f.who, Uuid::nil(), card_page(&f)).unwrap();
    assert_eq!(cards.cards[0].item.occurrence, occurrence);
    assert_eq!(cards.cards[0].item.name, "Fetch News");
    assert_eq!(cards.cards[0].item.revision, r.revision + 2);
    f.db.apply_reviews(route, 5, Update::Settled(occurrence));
    f.db.apply_reviews(route, 6, Update::Refresh(Default::default()));
    assert_eq!(all(&f).total.to_read, 0);
    let threads = crate::person::threads::workspace(
        &f.db,
        &f.who,
        Uuid::nil(),
        Threads {
            include_global: false,
            workspace: workspace(&f),
            tab: Tab::All,
            search: "fetch news".into(),
            cursor: None,
        },
    )
    .unwrap();
    assert_eq!(threads.items[0].title, "Fetch News");
    assert_eq!(threads.items[0].thread, r.thread);
}

#[test]
fn pod_results_replace_frozen_copy_across_pages_filters_marks_and_done() {
    let (mut f, route) = fixture();
    let routine = f.create();
    let frozen = actions::publish(&mut f, &routine, 10, 12);
    let mut first = f.db.routine_reviews(&f.who, f.bot, None).unwrap();
    let sample = first.items.pop().unwrap();
    let remote = Uuid::new_v4();
    let thread = Uuid::new_v4();
    let n = 19;
    first.count = n;
    first.routines[0].routine = remote;
    first.routines[0].results = n;
    let mut items: Vec<_> = (1..=n)
        .rev()
        .map(|i| review::Item {
            routine: remote,
            occurrence: Uuid::from_u128(i as u128),
            published_at_ms: i as i64,
            ..sample.clone()
        })
        .collect();
    let last = items.split_off(16);
    first.items = items;
    first.next = Some(review::Cursor {
        at_ms: 4,
        id: Uuid::from_u128(4),
    });
    let load = || {
        collect(route.bot, first.clone(), |query| match query {
            Query::RoutineReviews {
                bot,
                before: Some(cursor),
                ..
            } => {
                assert_eq!(cursor.id, Uuid::from_u128(4));
                Ok(json!(review::Page {
                    bot,
                    count: n,
                    items: last.clone(),
                    next: None,
                    routines: vec![]
                }))
            }
            Query::Routine { bot, routine, .. } => {
                Ok(json!({"routine": { "bot": bot, "id": routine, "thread": thread }}))
            }
            _ => panic!(),
        })
        .unwrap()
    };
    assert!(collect(route.bot, first.clone(), |_| Err(Error::EngineUnavailable)).is_err());
    assert_eq!(all(&f).total.to_read, 1);
    f.db.apply_reviews(route, 1, Update::Refresh(load()));
    let page = framed(&all(&f));
    assert_eq!(page.total.to_read, n);
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].count, n);
    assert_eq!(page.rows[0].first.thread, thread);
    assert_eq!(page.routines[0].share.results, n);
    assert_eq!(
        page.groups
            .iter()
            .find(|g| g.bot == Some(f.bot))
            .unwrap()
            .count,
        page.total
    );
    assert_eq!(
        read_marks(&f)
            .marks
            .iter()
            .filter(|m| matches!(m.mark, Mark::Card(_)))
            .count(),
        n as usize
    );
    assert_eq!(
        waiting(
            &f.db,
            &f.who,
            Uuid::nil(),
            Waiting {
                workspace: WorkspaceId::new(),
                ..request(&f)
            }
        )
        .unwrap()
        .total,
        Count::default()
    );
    for filter in [
        Filter::Bot(f.bot),
        Filter::ListedBot(f.bot),
        Filter::Routine(remote),
    ] {
        let mut req = card_page(&f);
        req.filter = Some(filter);
        let mut ids = BTreeSet::new();
        loop {
            let cards = framed(&cards(&f.db, &f.who, Uuid::nil(), req).unwrap());
            for c in cards.cards {
                assert_ne!(c.item.occurrence, frozen);
                assert!(ids.insert(c.item.occurrence));
            }
            req.cursor = cards.next;
            if req.cursor.is_none() {
                break;
            }
        }
        assert_eq!(ids.len(), n as usize);
    }
    for i in 1..=n {
        f.db.apply_reviews(route, 3 + i, Update::Settled(Uuid::from_u128(i as u128)));
        assert_eq!(all(&f).total.to_read, n - i);
    }
    f.db.apply_reviews(route, 2, Update::Refresh(load()));
    assert_eq!(all(&f).total.to_read, 0);
    assert_ne!(all(&f).stamp, page.stamp);
    f.db.apply_reviews(route, 100, Update::Refresh(Default::default()));
    let mut anchor = card_page(&f);
    anchor.filter = Some(Filter::Routine(remote));
    anchor.start = Some(page.rows[0].first.order.id);
    assert!(cards(&f.db, &f.who, Uuid::nil(), anchor).unwrap().gone);
    anchor.filter = Some(Filter::Routine(Uuid::new_v4()));
    assert!(matches!(
        cards(&f.db, &f.who, Uuid::nil(), anchor),
        Err(Error::NotAllowed)
    ));
    f.db.cloud_inbox.clear();
    assert_eq!(all(&f).rows[0].first.order.id, CardId::Result(frozen));
}
