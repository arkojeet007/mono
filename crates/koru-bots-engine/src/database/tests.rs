// SPDX-License-Identifier: MPL-2.0

use super::*;

mod assignments;
mod protection;
mod rooms;

#[test]
fn fresh_database_has_no_work_and_uses_shared_durable_configuration() {
    let db = Database::in_memory().unwrap();
    assert_eq!(db.status().unwrap(), Status::default());
    assert_eq!(
        diagnose(&db.connection).unwrap().schema_version,
        SCHEMA.understood
    );
    for (pragma, expected) in [("synchronous", 2), ("foreign_keys", 1)] {
        let actual: i64 = db
            .connection
            .pragma_query_value(None, pragma, |r| r.get(0))
            .unwrap();
        assert_eq!(actual, expected);
    }
}

#[test]
fn newer_database_is_refused_before_pragmas_but_diagnosis_still_answers() {
    let mut connection = Connection::open_in_memory().unwrap();
    let future = SCHEMA.understood + 1;
    connection
        .pragma_update(None, "user_version", future)
        .unwrap();
    connection
        .execute_batch("PRAGMA synchronous = OFF; CREATE TABLE future (value TEXT);")
        .unwrap();
    assert_eq!(
        Error::from(koru_sqlite::prepare(&SCHEMA, &mut connection).unwrap_err()),
        Error::SchemaTooNew
    );
    let synchronous: i64 = connection
        .pragma_query_value(None, "synchronous", |r| r.get(0))
        .unwrap();
    assert_eq!(synchronous, 0);
    assert_eq!(
        diagnose(&connection).unwrap(),
        Diagnostic {
            schema_version: future,
            supported_version: SCHEMA.understood,
            status: None,
            status_error: Some(Error::SchemaTooNew),
        }
    );
    assert!(connection.prepare("SELECT * FROM bots").is_err());
}

#[test]
fn unsupported_domain_and_orphan_work_are_rejected() {
    let db = Database::in_memory().unwrap();
    assert!(
        db.connection
            .execute("INSERT INTO team(owner,paused) VALUES ('owner', 2)", [])
            .is_err()
    );
    assert!(
        db.connection
            .execute(
                "INSERT INTO workers VALUES ('missing', 'incarnation', 1, 1)",
                []
            )
            .is_err()
    );
}

#[test]
fn diagnostic_never_contains_content() {
    let db = Database::in_memory().unwrap();
    db.connection.execute("INSERT INTO bots(id,owner,name,settings,access,role_page,knowledge_pages,memory_page,visibility,paused,lifecycle) VALUES ('bot', 'owner', 'private name', X'00', X'00', NULL, X'00', NULL, 'private', 0, 'active')", []).unwrap();
    db.connection
        .execute(
            "INSERT INTO workers VALUES ('bot', 'incarnation', 1, 2)",
            [],
        )
        .unwrap();
    let report = diagnose(&db.connection).unwrap();
    assert_eq!(report.status.as_ref().unwrap().awake_bots, 1);
    assert_eq!(
        report.status.as_ref().unwrap().workers[0].last_heard_at_ms,
        2
    );
    assert!(
        !serde_json::to_string(&report)
            .unwrap()
            .contains("private name")
    );
}

#[test]
fn version_two_preserves_v1_data_and_old_build_refuses_it() {
    let old = Schema {
        database: DATABASE_NAME,
        understood: 1,
        migrations: &SCHEMA.migrations[..1],
    };
    let mut connection = koru_sqlite::open_in_memory(&old).unwrap();
    connection.execute("INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility) VALUES ('retained','owner','name',x'7b7d',x'7b7d',x'5b5d','private')",[]).unwrap();
    koru_sqlite::prepare(&SCHEMA, &mut connection).unwrap();
    assert_eq!(
        connection
            .query_row("SELECT name FROM bots WHERE id='retained'", [], |r| r
                .get::<_, String>(0))
            .unwrap(),
        "name"
    );
    assert!(matches!(
        koru_sqlite::prepare(&old, &mut connection),
        Err(koru_sqlite::OpenError::SchemaTooNew { .. })
    ));
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM routines", [], |r| r.get::<_, u64>(0))
            .unwrap(),
        0
    );
}
