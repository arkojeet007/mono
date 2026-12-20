// SPDX-License-Identifier: MPL-2.0
use super::*;

pub(super) fn populated_v7() -> Connection {
    let c = koru_sqlite::open_in_memory(&Schema {
        database: DATABASE_NAME,
        understood: 7,
        migrations: &SCHEMA.migrations[..7],
    })
    .unwrap();
    c.execute_batch("
        INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility)
            VALUES ('b','o','Name',x'7b7d',x'7b7d',x'5b5d','private');
        INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES
            ('main','b','main','Main','active'),('r','b','routine','Daily','active');
        INSERT INTO messages VALUES ('m','main',1,'b','words',x'7b7d','published',1);
        INSERT INTO threads(id,bot,kind,title,lifecycle,origin_thread,origin_message,revision,capacity_wait_notified)
            VALUES ('c','b','conversation','Room','active','main','m',7,1);
        INSERT INTO participants(thread,participant,kind) VALUES ('c','b','bot'),('c','person','person');
        INSERT INTO conversation_settings(thread,bot,settings) VALUES ('c','b',x'7b7d');
        INSERT INTO routines(id,bot,thread,created_by,revision,grant_revision,source_policy_revision,
            name,objective,recurrence,access,initial_access,effective_at_ms,created_at_ms,updated_at_ms)
            VALUES ('routine','b','r','person',1,1,1,'Daily','Save',x'7b7d',x'7b7d',x'7b7d',1,1,1);
        INSERT INTO thread_assignments(thread,owner,entity_kind,workspace_id,title_snapshot,excerpt_snapshot,
            supplied_context_json,created_at_ms,updated_at_ms) VALUES ('c','o','document','w','Title','Text',x'5b5d',2,2);
        INSERT INTO thread_artifacts(id,thread,owner,bot,bot_name_snapshot,kind,stable_key,title_snapshot,created_at_ms,updated_at_ms)
            VALUES ('a','c','o','b','Name','document','doc:w:d','Result',3,3);").unwrap();
    c
}

fn intact(c: &Connection, version: i64) {
    assert_eq!(
        koru_sqlite::user_version(DATABASE_NAME, c).unwrap(),
        version
    );
    assert_eq!(
        c.query_row("PRAGMA foreign_keys", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert!(
        !c.prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
    assert!(
        c.query_row(
            "SELECT
        (SELECT count(*) FROM participants WHERE thread='c')=2 AND
        EXISTS(SELECT 1 FROM conversation_settings WHERE thread='c' AND bot='b') AND
        EXISTS(SELECT 1 FROM threads WHERE id='c' AND origin_thread='main' AND origin_message='m'
            AND revision=7 AND capacity_wait_notified=1) AND
        EXISTS(SELECT 1 FROM messages WHERE id='m' AND thread='main') AND
        EXISTS(SELECT 1 FROM routines WHERE thread='r' AND name='Daily') AND
        EXISTS(SELECT 1 FROM thread_assignments WHERE thread='c' AND title_snapshot='Title') AND
        EXISTS(SELECT 1 FROM thread_artifacts WHERE thread='c' AND title_snapshot='Result') AND
        (SELECT count(*) FROM sqlite_master WHERE type='index' AND tbl_name='threads'
            AND name IN ('one_main_thread','threads_roster','threads_conversations'))=3",
            [],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    c.execute(
        "INSERT INTO messages VALUES ('new','c',1,'person','words',x'7b7d','accepted',99)",
        [],
    )
    .unwrap();
    assert_eq!(
        c.query_row("SELECT updated_at_ms FROM threads WHERE id='c'", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap(),
        99
    );
}
#[test]
fn populated_thread_rebuild_preserves_history_and_room_updates_invalidate_summaries() {
    let mut c = populated_v7();
    koru_sqlite::migrate(DATABASE_NAME, 8, &SCHEMA.migrations[..8], &mut c).unwrap();
    intact(&c, 8);
    for column in ["priority", "recipient_ordinal"] {
        assert!(koru_sqlite::has_column(DATABASE_NAME, &c, "inbox", column).unwrap());
    }
    let db = Database::from_connection(c).unwrap();
    db.connection.execute("INSERT INTO room_floor(thread,owner,workspace_id,updated_at_ms) VALUES ('c','o','w',100)",[]).unwrap();
    let rev = db.assign_summary_rev();
    db.connection
        .execute("UPDATE room_floor SET hop_count=1 WHERE thread='c'", [])
        .unwrap();
    assert_eq!(db.assign_summary_rev(), rev + 1);
    db.connection
        .execute("UPDATE threads SET bot=NULL WHERE id='c'", [])
        .unwrap();
    for kind in ["main", "routine", "between_bots", "branch"] {
        assert!(db.connection.execute("INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES ('bad',NULL,?1,'','active')",[kind]).is_err());
    }
}

#[test]
fn broken_thread_rebuild_rolls_back_the_schema_and_restores_foreign_keys() {
    let mut c = populated_v7();
    let failure = Migration {
        to: 8,
        rebuild_tables: true,
        name: "injected foreign key violation",
        sql: concat!(
            include_str!("../../../migrations/008_room_floor.sql"),
            "\nUPDATE threads SET origin_thread='missing' WHERE id='c';"
        ),
        columns: &[],
    };
    assert!(matches!(
        koru_sqlite::migrate(DATABASE_NAME, 8, &[failure], &mut c),
        Err(koru_sqlite::OpenError::Storage {
            operation: "verify foreign keys after migrating",
            ..
        })
    ));
    intact(&c, 7);
    assert!(!koru_sqlite::has_column(DATABASE_NAME, &c, "inbox", "priority").unwrap());
    assert!(c.prepare("SELECT * FROM room_floor").is_err());
    assert!(
        c.execute("UPDATE threads SET bot=NULL WHERE id='c'", [])
            .is_err()
    );
}
