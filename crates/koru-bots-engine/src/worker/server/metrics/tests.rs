// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::WorkspaceId;

fn request() -> MetricsRequest {
    MetricsRequest {
        workspace: WorkspaceId::new(),
        scope: MetricsScope::Workspace,
        range: MetricsRange::Day,
        window: 1_800_000_000_000,
        requester_id: Uuid::new_v4(),
        request_seq: 1,
    }
}

fn job(q: Query) -> Job {
    Job {
        id: 1,
        who: Person {
            owner: "owner".into(),
            sender: "person".into(),
        },
        query: q,
        boot: Uuid::new_v4(),
        rev: 0,
        slots: (5, 2),
        cancel: AtomicBool::new(false),
    }
}
fn person(q: Query) -> person::Request {
    person::Request {
        profile: None,
        owner: "owner".into(),
        sender: "person".into(),
        command: person::Command::Read { query: q },
    }
}
#[test]
fn shared_cache_is_scoped_and_pages_must_match_the_exact_window() {
    let mut db = Database::in_memory().unwrap();
    let mut cache = Cache::default();
    let r = request();
    let mut j = job(Query::MetricsOverview(r.clone()));
    cache.answer(&mut db.connection, &j).unwrap();
    let s = cache.history.front().unwrap().1.overview.snapshot.clone();
    let mut page = MetricsPageRequest {
        request: r,
        sort: MetricsSort::Tokens,
        descending: true,
        cursor: None,
        expected_snapshot: Some(s.clone()),
    };
    j.query = Query::MetricsBotsPage(page.clone());
    cache.answer(&mut db.connection, &j).unwrap();
    assert_eq!(cache.history.len(), 1);
    j.boot = Uuid::new_v4();
    assert!(!j.validate().unwrap());
    j.boot = s.engine_boot;
    j.rev = 1;
    assert!(!j.validate().unwrap());
    j.rev = 0;
    page.expected_snapshot.as_mut().unwrap().window.edges[1] += 1;
    j.query = Query::MetricsRoutinesPage(page);
    assert_eq!(
        cache.answer(&mut db.connection, &j).unwrap_err(),
        Error::InvalidRequest
    );
    j.who.sender = "different".into();
    j.query = Query::MetricsOverview(j.request().clone());
    cache.answer(&mut db.connection, &j).unwrap();
    assert_eq!(cache.history.len(), 2);
}

#[test]
fn live_expiry_rejects_quiet_cache_and_bounded_views_stay_small() {
    let mut db = Database::in_memory().unwrap();
    let mut cache = Cache::default();
    let mut req = MetricsLiveRequest {
        workspace: WorkspaceId::new(),
        scope: MetricsScope::Workspace,
        visible_bots: (0..64).map(|_| BotId::mint()).collect(),
        requester_id: Uuid::new_v4(),
        live_seq: 1,
    };
    let mut j = job(Query::MetricsLive(req.clone()));
    let res = cache.answer(&mut db.connection, &j).unwrap();
    assert!(serde_json::to_vec(&res).unwrap().len() < 8192);
    cache.live.front_mut().unwrap().2.next_expiry_ms = Some(now_ms());
    req.live_seq += 1;
    j.query = Query::MetricsLive(req.clone());
    cache.answer(&mut db.connection, &j).unwrap();
    assert_eq!(cache.live.len(), 2);
    req.visible_bots.push(BotId::mint());
    j.query = Query::MetricsLive(req);
    assert_eq!(j.validate(), Err(Error::InvalidRequest));
}

#[test]
fn actor_discards_racing_siblings_retries_only_unpinned_and_cancels_older_jobs() {
    let db = Database::in_memory().unwrap();
    let (tx, jobs) = mpsc::sync_channel(8);
    let (done, rx) = mpsc::channel();
    let boot = Uuid::new_v4();
    let mut reader = Reader {
        rev: 0,
        live_rev: 0,
        boot,
        slots: (5, 2),
        next: 0,
        tx,
        rx,
        pending: BTreeMap::new(),
        active: Arc::new(Mutex::new(Active {
            id: None,
            handle: db.connection.get_interrupt_handle(),
        })),
    };
    let mut r = request();
    let snap = data::history(
        &db.connection,
        &Person {
            owner: "owner".into(),
            sender: "person".into(),
        },
        &r,
        boot,
        0,
        &SystemZone::utc(),
    )
    .unwrap()
    .overview
    .snapshot;
    let p = MetricsPageRequest {
        request: r.clone(),
        sort: MetricsSort::Name,
        descending: false,
        cursor: None,
        expected_snapshot: Some(snap),
    };
    let (a, overview) = mpsc::sync_channel(1);
    let (b, page) = mpsc::sync_channel(1);
    reader.request(person(Query::MetricsOverview(r.clone())), a);
    reader.request(person(Query::MetricsBotsPage(p)), b);
    assert_eq!(reader.pending.len(), 2);
    db.connection
        .execute_batch("BEGIN; INSERT INTO team VALUES('owner',0,1); ROLLBACK;")
        .unwrap();
    reader.poll(&db, (5, 2));
    assert_eq!((reader.rev, reader.live_rev), (0, 0));
    db.connection
        .execute_batch(
            "INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility)
        VALUES('b','another','Name',x'7b7d',x'7b7d',x'5b5d','private');",
        )
        .unwrap();
    for j in jobs.try_iter() {
        done.send((j.id, data::value(0))).unwrap();
    }
    reader.poll(&db, (5, 2));
    assert_eq!((reader.rev, reader.live_rev), (1, 1));
    let Reply::Person(value) = page.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(value.0["outcome"], "stale_snapshot");
    let retry = jobs.try_recv().unwrap();
    assert_eq!(retry.rev, 1);
    r.request_seq += 1;
    let (c, _) = mpsc::sync_channel(1);
    reader.request(person(Query::MetricsOverview(r)), c);
    let Reply::Person(value) = overview.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(value.0["outcome"], "superseded");
    assert!(retry.cancel.load(Ordering::Acquire));
}
