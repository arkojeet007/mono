// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn a_legacy_status_advertises_no_new_bot_commands() {
    let boot = Uuid::new_v4();
    let reply: Reply = serde_json::from_value(serde_json::json!({
        "AssignmentStatus": {
            "engine_boot": boot,
            "assign_summary_rev": 12,
            "metrics_rev": 5,
            "metrics_live_rev": 9
        }
    }))
    .unwrap();
    assert!(matches!(
        reply,
        Reply::AssignmentStatus { engine_boot, assign_summary_rev: 12, capabilities, .. }
            if engine_boot == boot && capabilities.is_empty()
    ));
}

#[test]
fn an_older_engine_status_cannot_advertise_the_queue() {
    let status = serde_json::json!({"AssignmentStatus":{
        "engine_boot":Uuid::new_v4(),
        "assign_summary_rev":12
    }});
    let Reply::AssignmentStatus {
        capabilities,
        assign_summary_rev,
        ..
    } = serde_json::from_value(status).unwrap()
    else {
        panic!()
    };
    assert!(capabilities.is_empty());
    assert_eq!(assign_summary_rev, 12);
}

#[test]
fn authority_requires_the_whole_secret() {
    assert!(matches_authority("abcd", "abcd"));
    assert!(!matches_authority("abcd", "abce"));
    assert!(!matches_authority("abc", "abcd"));
}

#[test]
fn failed_stop_revocation_does_not_acknowledge_or_dispatch_a_stop() {
    let mut db = Database::in_memory().unwrap();
    db.connection
        .execute_batch("ALTER TABLE credentials RENAME TO temporarily_unavailable;")
        .unwrap();
    assert!(matches!(
        stop_bot(&mut db, Some(Uuid::new_v4()), || panic!(
            "revocation must commit first"
        )),
        Reply::Refused(Error::StorageUnavailable)
    ));
    db.connection
        .execute_batch("ALTER TABLE temporarily_unavailable RENAME TO credentials;")
        .unwrap();
    assert!(matches!(
        stop_bot(&mut db, Some(Uuid::new_v4()), || Ok(())),
        Reply::Queued
    ));
}

#[test]
fn bootstrap_debug_contains_neither_root_nor_authority() {
    let bootstrap = Bootstrap {
        launch_id: Uuid::new_v4(),
        segment: "dev".into(),
        root: "private-root".into(),
        authority: "private-secret".into(),
    };
    let debug = format!("{bootstrap:?}");
    assert!(!debug.contains("private-root"));
    assert!(!debug.contains("private-secret"));
}

#[test]
fn failed_wake_is_a_refusal_and_next_command_can_succeed() {
    let db = Database::in_memory().unwrap();
    let bot = Uuid::new_v4();
    db.connection.execute("INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility) VALUES (?1,'owner','fixture',x'7b7d',x'7b7d',x'5b5d','private')",[bot.to_string()]).unwrap();
    db.connection
        .execute_batch("ALTER TABLE bots RENAME TO temporarily_unavailable;")
        .unwrap();
    assert!(matches!(
        wake_bot(&db, bot, || panic!("must not launch on failed lookup")),
        Reply::Refused(Error::StorageUnavailable)
    ));
    db.connection
        .execute_batch("ALTER TABLE temporarily_unavailable RENAME TO bots;")
        .unwrap();
    assert!(matches!(wake_bot(&db, bot, || Ok(())), Reply::Queued));
    db.connection
        .execute("INSERT INTO team(owner,paused) VALUES ('owner',1)", [])
        .unwrap();
    assert!(matches!(
        wake_bot(&db, bot, || panic!("team paused")),
        Reply::Refused(Error::InvalidRequest)
    ));
}

#[test]
fn failed_worker_report_can_be_retried_without_losing_its_incarnation() {
    let mut db = Database::in_memory().unwrap();
    let bot = Uuid::new_v4();
    let incarnation = Uuid::new_v4();
    db.connection.execute("INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility) VALUES (?1,'owner','fixture',x'7b7d',x'7b7d',x'5b5d','private')",[bot.to_string()]).unwrap();
    let registered = crate::launcher::Event::Registered {
        bot,
        incarnation,
        at_ms: 1,
    };
    db.connection.execute_batch("CREATE TEMP TRIGGER reject_worker BEFORE INSERT ON workers BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(record_worker_event(&mut db, &registered).is_err());
    db.connection
        .execute_batch("DROP TRIGGER reject_worker;")
        .unwrap();
    record_worker_event(&mut db, &registered).unwrap();
    let ended = crate::launcher::Event::Ended { bot, incarnation };
    db.connection.execute_batch("CREATE TEMP TRIGGER reject_end BEFORE DELETE ON workers BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(record_worker_event(&mut db, &ended).is_err());
    assert_eq!(db.status().unwrap().awake_bots, 1);
    db.connection
        .execute_batch("DROP TRIGGER reject_end;")
        .unwrap();
    record_worker_event(&mut db, &ended).unwrap();
    assert_eq!(db.status().unwrap().awake_bots, 0);
}

#[test]
fn old_memory_and_catalog_messages_never_grant_a_profile() {
    let call =
        crate::authority::Call::parse(Uuid::new_v4(), "read_bot_memory".into(), b"{}").unwrap();
    let normal = serde_json::json!({"resolve_bot_memory":{"secret":"ab".repeat(32),"binding":Uuid::new_v4(),"descriptor":call.descriptor()}});
    let command: Command = serde_json::from_value(normal.clone()).unwrap();
    assert!(matches!(
        &command,
        Command::ResolveBotMemory {
            selection: None,
            ..
        }
    ));
    assert_eq!(serde_json::to_value(&command).unwrap(), normal);
    for key in ["Catalog", "GlobalCatalog"] {
        let encoded = serde_json::json!({(key):{"example":true}});
        let reply: Reply = serde_json::from_value(encoded.clone()).unwrap();
        assert_eq!(
            matches!(&reply, Reply::GlobalCatalog(_)),
            key == "GlobalCatalog"
        );
        assert_eq!(serde_json::to_value(reply).unwrap(), encoded);
    }
}
