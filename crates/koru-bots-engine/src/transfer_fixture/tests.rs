// SPDX-License-Identifier: MPL-2.0
use super::*;

fn fixture() -> (Package, Uuid) {
    let release = Uuid::new_v4();
    let thread = Uuid::new_v4();
    let ask = Uuid::new_v4();
    let message = |reply: bool| Message {
        id: if reply { Uuid::new_v4() } else { ask },
        sender: if reply { BOT.to_string() } else { who().sender },
        sequence: if reply { 2 } else { 1 },
        created_at_ms: if reply { 4 } else { 2 },
        kind: "words".into(),
        content: Content {
            body: if reply {
                ACK.into()
            } else {
                format!("{PREFIX}aabbccdd")
            },
            attachments: vec![],
            references: if reply {
                vec![serde_json::json!({"kind":"reply","thread":thread})]
            } else {
                vec![]
            },
            in_reply_to: reply.then_some(ask),
            deadline_ms: None,
            reply_to: ReplyTo::Thread,
        },
    };
    let p = Package {
        version: 1,
        allocation: Uuid::new_v4(),
        release_hash: blake3::hash(release.as_bytes()).to_hex().to_string(),
        bot: BOT,
        name: "News fixture".into(),
        settings: expected_settings(),
        thread,
        history: [message(false), message(true)],
        routine: Routine {
            id: Uuid::new_v4(),
            bot: BOT,
            thread: Uuid::new_v4(),
            created_by: Uuid::new_v5(&BOT, b"routine"),
            revision: 1,
            grant_revision: 1,
            source_policy_revision: 1,
            name: "Briefing".into(),
            objective: "fetch the latest us news today".into(),
            recurrence: RecurrenceRule::zoned("*/5 * * * *".parse().unwrap(), "UTC").unwrap(),
            access: policy(),
            initial_access: policy(),
            enabled: true,
            effective_at_ms: 1,
            observed_through_ms: None,
            next_due_ms: Some(DUE),
            created_at_ms: 1,
            updated_at_ms: 1,
            selection: Default::default(),
        },
    };
    assert!(p.valid(p.allocation));
    (p, release)
}

#[test]
fn refuse_misdirected_extended_or_invalid_exports() {
    let (mut p, _) = fixture();
    let bytes = json(&p);
    assert!(Package::decode(&bytes, p.allocation).is_some());
    assert!(Package::decode(&bytes, Uuid::new_v4()).is_none());
    assert!(Package::decode(&[b' '; LIMIT + 1], p.allocation).is_none());
    let s = String::from_utf8(bytes).unwrap();
    let extended = s.replace("\"version\":1", "\"version\":1,\"credential\":null");
    assert!(Package::decode(extended.as_bytes(), p.allocation).is_none());
    p.settings.working_folder = Some("host".into());
    assert!(Package::decode(&json(&p), p.allocation).is_none());
    p.settings.working_folder = None;
    p.history[1].content.in_reply_to = None;
    assert!(!p.valid(p.allocation));
    p.history[1].content.in_reply_to = Some(p.history[0].id);
    p.routine.bot = Uuid::new_v4();
    assert!(!p.valid(p.allocation));
}

#[test]
fn only_released_destination_can_continue_and_fire_once() {
    let (p, release) = fixture();
    let mut db = Database::in_memory().unwrap();
    p.insert(&mut db, "guest").unwrap();
    assert!(p.insert(&mut db, "guest").is_err());
    assert!(adopt(&mut db, &p, Uuid::new_v4()).is_err());
    tick(&mut db, 0);
    assert_eq!(
        snapshot(&db, p.allocation, p.release_hash.clone(), true).digest(),
        p.digest()
    );
    adopt(&mut db, &p, release).unwrap();
    assert!(adopt(&mut db, &p, release).is_err());
    send(&mut db, p.thread, ASK, 5);
    answer(&mut db, p.thread, Some(&p.history), 6);
    assert!(
        db.read_messages(&who(), p.thread, 0).unwrap()[3]
            .content
            .body
            == "aabbccdd"
    );
    tick(&mut db, 1);
    tick(&mut db, 1);
    answer(&mut db, p.routine.thread, None, DUE + 1);
    assert_eq!(db.status().unwrap().inbox_depth, 0);
}

#[test]
fn a_stale_deadline_rolls_back_both_switches() {
    let (mut p, release) = fixture();
    let mut db = Database::in_memory().unwrap();
    p.insert(&mut db, "guest").unwrap();
    let routine = p.routine.id;
    p.routine.id = Uuid::new_v4();
    assert!(adopt(&mut db, &p, release).is_err());
    p.routine.id = routine;
    assert_eq!(
        snapshot(&db, p.allocation, p.release_hash.clone(), true).digest(),
        p.digest()
    );
    adopt(&mut db, &p, release).unwrap();
    db.connection
        .execute("UPDATE routines SET next_due_ms=42", [])
        .unwrap();
    assert!(switch(&mut db, &p, false).is_err());
    let paused: bool = db
        .connection
        .query_row("SELECT paused FROM bots", [], |r| r.get(0))
        .unwrap();
    assert!(!paused);
}
