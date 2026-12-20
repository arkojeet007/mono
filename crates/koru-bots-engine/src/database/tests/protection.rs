// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_delegate_core::{BotAccess, CapturedBotPolicy, WorkspaceId};

fn previous() -> Schema {
    Schema {
        database: DATABASE_NAME,
        understood: 9,
        migrations: &SCHEMA.migrations[..9],
    }
}

fn populated() -> Connection {
    let mut c = rooms::populated_v7();
    koru_sqlite::prepare(&previous(), &mut c).unwrap();
    let workspace = WorkspaceId::new();
    let policy = |access| {
        serde_json::to_vec(&CapturedBotPolicy {
            workspace,
            destination: workspace,
            access,
            selected_pages: Default::default(),
            connections: Default::default(),
        })
        .unwrap()
    };
    c.execute("UPDATE bots SET access=?1", [policy(BotAccess::Workspace)])
        .unwrap();
    c.execute(
        "UPDATE routines SET access=?1,initial_access=?1",
        [policy(BotAccess::Default)],
    )
    .unwrap();
    c.execute_batch(
        "
        INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms)
            VALUES ('t','r','b',x'7b7d','answered',1,x'7b7d',1);
        INSERT INTO questions(id,turn,prompt,state,answer)
            VALUES ('q','t',x'7b7d','answered',x'7b7d');",
    )
    .unwrap();
    c
}

fn upgrade(c: &mut Connection) {
    koru_sqlite::prepare_with_preflight(&SCHEMA, c, compatibility::preflight).unwrap();
}

#[test]
fn fresh_and_v9_have_the_same_layout_old_answers_stay_undated_and_policy_bytes_survive() {
    let mut c = populated();
    let policies = |c: &Connection| {
        c.query_row(
        "SELECT b.access,r.access,r.initial_access,b.policy_revision,r.grant_revision,r.source_policy_revision
         FROM bots b JOIN routines r ON r.bot=b.id", [],
        |r| Ok((r.get::<_,Vec<u8>>(0)?, r.get::<_,Vec<u8>>(1)?, r.get::<_,Vec<u8>>(2)?,
            r.get::<_,i64>(3)?,r.get::<_,i64>(4)?,r.get::<_,i64>(5)?))).unwrap()
    };
    let before = policies(&c);
    let digest = |bytes: &[u8]| {
        let policy = serde_json::from_slice::<CapturedBotPolicy>(bytes).unwrap();
        assert!(policy.valid());
        blake3::hash(bytes)
    };
    let digests = [digest(&before.0), digest(&before.1), digest(&before.2)];
    upgrade(&mut c);
    let after = policies(&c);
    assert_eq!(before, after);
    assert_eq!(
        digests,
        [digest(&after.0), digest(&after.1), digest(&after.2)]
    );
    assert!(
        c.query_row(
            "SELECT b.scope='workspace' AND r.importance='normal' AND q.answered_at_ms IS NULL
         FROM bots b, routines r, questions q",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    assert!(c.execute("UPDATE bots SET scope='elsewhere'", []).is_err());
    assert!(
        c.execute("UPDATE routines SET importance='urgent'", [])
            .is_err()
    );
    let fresh = Database::in_memory().unwrap();
    for c in [&c, &fresh.connection] {
        assert_eq!(koru_sqlite::user_version(DATABASE_NAME, c).unwrap(), 10);
        compatibility::preflight(c).unwrap();
    }
    assert_eq!(
        Error::from(koru_sqlite::prepare(&previous(), &mut c).unwrap_err()),
        Error::SchemaTooNew
    );
}

// Failure here means there is no Database that could start recovery, a
// worker or message acceptance. Even durability pragmas must be untouched.
fn refused(c: &mut Connection) {
    c.execute_batch("PRAGMA synchronous = OFF").unwrap();
    let changes = c.total_changes();
    let error =
        koru_sqlite::prepare_with_preflight(&SCHEMA, c, compatibility::preflight).unwrap_err();
    assert_eq!(Error::from(error), Error::SchemaTooNew);
    let diagnosis = diagnose(c).unwrap();
    assert_eq!(diagnosis.status_error, Some(Error::SchemaTooNew));
    assert!(diagnosis.status.is_none());
    assert_eq!(changes, c.total_changes());
    assert_eq!(
        c.pragma_query_value(None, "synchronous", |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(koru_sqlite::user_version(DATABASE_NAME, c).unwrap(), 10);
}

#[test]
fn independently_numbered_voice_layout_is_not_this_schema_ten() {
    let mut c = populated();
    // Skyfall adds voice tables alone, no changes to the existing tables.
    c.execute_batch(
        "CREATE TABLE voice_threads(child TEXT PRIMARY KEY);
                     CREATE TABLE voice_messages(message TEXT PRIMARY KEY);
                     PRAGMA user_version=10",
    )
    .unwrap();
    refused(&mut c);
}

#[test]
fn global_work_opens_but_unknown_workspace_or_reach_still_stops_open() {
    let mut c = populated();
    upgrade(&mut c);
    c.execute("UPDATE bots SET scope='profile'", []).unwrap();
    upgrade(&mut c);
    c.execute("UPDATE bots SET scope='workspace'", []).unwrap();
    c.execute_batch(
        "
        UPDATE messages SET payload=CAST('{\"workspace\":\"b\"}' AS BLOB);
        INSERT INTO inbox(id,thread,message,bot,accepted_at_ms) VALUES ('i','main','m','b',1);",
    )
    .unwrap();
    refused(&mut c);
    c.execute("DELETE FROM inbox", []).unwrap();
    for details in [r#"{"workspace":"b"}"#, r#"{"reach":["b"]}"#] {
        c.execute(
            "UPDATE turns SET state='interrupted',details=?1",
            [details.as_bytes()],
        )
        .unwrap();
        refused(&mut c);
        c.execute("UPDATE turns SET state='answered'", []).unwrap();
        upgrade(&mut c);
    }
}

#[test]
fn ordinary_bot_unknown_unfinished_operation_fails_closed_but_completed_history_is_opaque() {
    let (db, _) = crate::operations::tests::leased_fixture(1);
    let mut c = db.connection;
    upgrade(&mut c);
    c.execute_batch(
        "PRAGMA ignore_check_constraints=ON;
        UPDATE operations SET state='new_pending_state';",
    )
    .unwrap();
    refused(&mut c);
    c.execute_batch(
        "UPDATE operations SET state='recorded',
        intent=CAST(json_set(CAST(intent AS TEXT),'$.prepared.kind','future_write') AS BLOB);
        PRAGMA ignore_check_constraints=OFF",
    )
    .unwrap();
    for state in ["recorded", "leased", "unresolved"] {
        c.execute("UPDATE operations SET state=?1", [state])
            .unwrap();
        refused(&mut c);
    }
    for state in ["refused", "applied"] {
        c.execute("UPDATE operations SET state=?1", [state])
            .unwrap();
        upgrade(&mut c);
    }
}
