// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    Database,
    database::SCHEMA,
    person::{self, purge},
};
use koru_ai_core::{ChatId, WorkspaceId};
use koru_time_zone::SystemZone;
use serde_json::json;
mod reconciliation;
mod windows;

struct Fixture {
    db: Database,
    who: Person,
    ws: WorkspaceId,
    room: Uuid,
    cto: Uuid,
}
impl Fixture {
    fn v8() -> Self {
        let old = koru_sqlite::Schema {
            database: crate::DATABASE_NAME,
            understood: 8,
            migrations: &SCHEMA.migrations[..8],
        };
        let c = koru_sqlite::open_in_memory(&old).unwrap();
        let who = Person {
            sender: "person".into(),
            owner: Uuid::new_v4().to_string(),
        };
        let ws = WorkspaceId::new();
        let room = Uuid::new_v4();
        c.execute("INSERT INTO threads(id,kind,title,lifecycle) VALUES(?1,'conversation','Room','active')",[room.to_string()]).unwrap();
        c.execute(
            "INSERT INTO room_floor(thread,owner,workspace_id,updated_at_ms) VALUES(?1,?2,?3,1)",
            params![room.to_string(), who.owner, ws.as_uuid().to_string()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO participants(thread,participant,kind) VALUES(?1,'person','person')",
            [room.to_string()],
        )
        .unwrap();
        let cto = Uuid::new_v4();
        for (i, k) in [40, 25, 20, 10, 5].into_iter().enumerate() {
            let bot = if i == 1 { cto } else { Uuid::new_v4() }.to_string();
            c.execute("INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility)
                VALUES(?1,?2,?3,x'7b7d',CAST(json_object('workspace',?4) AS BLOB),x'5b5d','private')",
                params![bot,who.owner,format!("Member {i}"),ws.as_uuid().to_string()]).unwrap();
            c.execute(
                "INSERT INTO participants(thread,participant,kind) VALUES(?1,?2,'bot')",
                params![room.to_string(), bot],
            )
            .unwrap();
            turn(&c, &bot, room, k * 1000);
        }
        let main = Uuid::new_v4();
        c.execute(
            "INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES(?1,?2,'main','Main','active')",
            params![main.to_string(), cto.to_string()],
        )
        .unwrap();
        turn(&c, &cto.to_string(), main, 60000);
        Self {
            db: Database::from_connection(c).unwrap(),
            who,
            ws,
            room,
            cto,
        }
    }
    fn upgrade(&mut self) {
        koru_sqlite::prepare(&SCHEMA, &mut self.db.connection).unwrap();
    }
    fn read(&self, scope: MetricsScope) -> Snapshot {
        history(
            &self.db.connection,
            &self.who,
            &MetricsRequest {
                workspace: self.ws,
                scope,
                range: MetricsRange::Month,
                window: 10000,
                requester_id: Uuid::new_v4(),
                request_seq: 1,
            },
            Uuid::nil(),
            1,
            &SystemZone::utc(),
        )
        .unwrap()
    }
    fn purge_bot(&mut self) {
        self.db
            .connection
            .execute(
                "UPDATE bots SET lifecycle='trashed' WHERE id=?1",
                [self.cto.to_string()],
            )
            .unwrap();
        purge::bot(&mut self.db, &self.who, Uuid::new_v4(), self.cto, 200).unwrap();
    }
    fn purge_room(&mut self) {
        let source = Uuid::new_v4();
        let holder = person::LifecycleHolder {
            request: source,
            lifecycle: person::Lifecycle::Trashed,
            completed_at_ms: 201,
        };
        self.db
            .connection
            .execute(
                "UPDATE threads SET lifecycle='trashed',revision=7,lifecycle_holder=?1 WHERE id=?2",
                params![serde_json::to_vec(&holder).unwrap(), self.room.to_string()],
            )
            .unwrap();
        purge::thread(
            &mut self.db,
            &self.who,
            Uuid::new_v4(),
            None,
            self.room,
            Some(person::RoomConfirmation {
                revision: 7,
                source,
            }),
            202,
        )
        .unwrap();
    }
}
fn turn(c: &Connection, bot: &str, thread: Uuid, tokens: u64) {
    let details = json!({"run_stats":{"active_ms":271,"usage":{"input_tokens":tokens},"context_usage":[17,100],
        "tools":[{"kind":"web_search","label":"secret","ms":12,"succeeded":true}]}});
    c.execute(
        "INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms)
        VALUES(?1,?2,?3,x'7b7d','answered',1,?4,100)",
        params![
            Uuid::new_v4().to_string(),
            thread.to_string(),
            bot,
            serde_json::to_vec(&details).unwrap()
        ],
    )
    .unwrap();
}
#[test]
fn workspace_membership_limits_metrics_before_and_after_purge() {
    let mut f = Fixture::v8();
    f.upgrade();
    let home = f.ws;
    let other = WorkspaceId::new();
    let cto = BotId::from_uuid(f.cto);
    let c = &f.db.connection;
    c.execute(
        "UPDATE turns SET state='running' WHERE bot=?1 AND thread=?2",
        params![f.cto.to_string(), f.room.to_string()],
    )
    .unwrap();
    for scope in [
        MetricsScope::Bot(cto),
        MetricsScope::Thread(ChatId::from_uuid(f.room)),
    ] {
        query::authorize(c, &f.who, &home.as_uuid().to_string(), scope).unwrap();
        assert!(matches!(
            query::authorize(c, &f.who, &other.as_uuid().to_string(), scope),
            Err(Error::NotAllowed)
        ));
    }
    for (workspace, expected) in [(home, 1), (other, 0)] {
        let request = MetricsLiveRequest {
            workspace,
            scope: MetricsScope::Workspace,
            visible_bots: vec![cto],
            requester_id: Uuid::new_v4(),
            live_seq: 1,
        };
        let status = live(c, &f.who, &request, Uuid::nil(), 1, (10, 1), 10000).unwrap();
        assert_eq!(status.workspace.running, expected);
        assert_eq!(status.visible[0].1.running, expected);
    }
    c.execute(
        "UPDATE turns SET state='answered' WHERE state='running'",
        [],
    )
    .unwrap();
    for purged in [false, true] {
        if purged {
            f.purge_bot();
        }
        f.ws = other;
        assert_eq!(f.read(MetricsScope::Workspace).overview.totals.turns, 0);
        f.ws = home;
        assert_eq!(f.read(MetricsScope::Workspace).overview.totals.turns, 6);
    }
}

#[test]
fn a_running_cto_is_live_before_the_turn_settles() {
    let mut f = Fixture::v8();
    f.upgrade();
    let cto = BotId::from_uuid(f.cto);
    let request = MetricsLiveRequest {
        workspace: f.ws,
        scope: MetricsScope::Bot(cto),
        visible_bots: vec![cto],
        requester_id: Uuid::new_v4(),
        live_seq: 1,
    };
    let c = &f.db.connection;
    for (state, running) in [("answered", 0), ("running", 1), ("answered", 0)] {
        c.execute(
            "UPDATE turns SET state=?1 WHERE bot=?2 AND thread=?3",
            params![state, f.cto.to_string(), f.room.to_string()],
        )
        .unwrap();
        let status = live(c, &f.who, &request, Uuid::nil(), 1, (10, running), 10000).unwrap();
        assert_eq!(status.workspace.running, running);
        assert_eq!(status.scoped.running, running);
        assert_eq!(status.visible[0].1.running, running);
        let report = f.read(request.scope);
        assert_eq!(report.overview.totals.turns, 2 - u64::from(running));
    }
}

#[test]
fn tool_estimates_split_across_categories_and_count_only_reported_samples() {
    let mut f = Fixture::v8();
    f.upgrade();
    let details = json!({"run_stats":{"active_ms":100,"tools_more":1,
    "usage":{"input_tokens":100,"output_tokens":103,"cached_input_tokens":800,"cached_input":"separate"},
    "tools":[
        {"kind":"other","label":"mcp__treg__call","ms":100,"succeeded":true,"request_bytes":100,"result_bytes":50000},
        {"kind":"other","label":"mcp__treg__call","ms":0,"succeeded":false,"request_bytes":20},
        {"kind":"web_search","label":"WebSearch","ms":10,"succeeded":true}
    ]}});
    let unreported = json!({"run_stats":{"active_ms":1,"tools":[
        {"kind":"other","label":"mcp__treg__call","ms":1,"succeeded":true,"result_bytes":0}
    ]}});
    for (room, stats) in [(true, details), (false, unreported)] {
        f.db.connection
            .execute(
                "UPDATE turns SET details=?1 WHERE bot=?2 AND (thread=?3)=?4",
                params![
                    serde_json::to_vec(&stats).unwrap(),
                    f.cto.to_string(),
                    f.room.to_string(),
                    room
                ],
            )
            .unwrap();
    }
    let before = f.read(MetricsScope::Workspace).overview;
    let tool = &before.tool_details[6]["Treg/call"];
    assert_eq!(tool.calls, 3);
    assert_eq!(
        tool.estimated_tokens,
        MetricsToolSamples {
            total: 502,
            calls: 2
        }
    );
    assert_eq!(tool.estimated_cache_reads.total, 400);
    assert_eq!(
        tool.request_bytes,
        MetricsToolSamples {
            total: 120,
            calls: 2
        }
    );
    assert_eq!(
        tool.result_bytes,
        MetricsToolSamples {
            total: 50000,
            calls: 2
        }
    );
    assert_eq!(
        before.tool_details[4]["WebSearch"].estimated_tokens.total,
        251
    );
    f.purge_bot();
    let after = f.read(MetricsScope::Workspace).overview;
    assert_eq!(
        before.tools[6].estimated_tokens,
        after.tools[6].estimated_tokens
    );
    assert_eq!(after.tools[6].result_bytes.calls, 0);
    assert!(after.tool_details[6].is_empty());
}

#[test]
fn tool_breakdown_is_scoped_and_never_archives_labels() {
    let mut f = Fixture::v8();
    f.upgrade();
    let details = json!({"run_stats":{"active_ms":1234,"tools":[
        {"kind":"other","label":"mcp__treg__call","ms":1100,"succeeded":true},
        {"kind":"other","label":"mcp__treg__call","ms":20,"succeeded":true},
        {"kind":"other","label":"mcp__koru_run__message_bot","ms":35,"succeeded":false},
        {"kind":"other","label":"Read /private/data","ms":14,"succeeded":true},
        {"kind":"other","label":"mcp__private__call?secret","ms":31,"succeeded":true},
        {"kind":"other","label":"secret","ms":31,"succeeded":true}
    ]}});
    f.db.connection
        .execute(
            "UPDATE turns SET details=?1 WHERE bot=?2 AND thread=?3",
            params![
                serde_json::to_vec(&details).unwrap(),
                f.cto.to_string(),
                f.room.to_string()
            ],
        )
        .unwrap();
    let scope = MetricsScope::Thread(ChatId::from_uuid(f.room));
    let before = f.read(scope).overview;
    let groups = &before.tool_details[6];
    assert_eq!(groups.len(), 3);
    assert_eq!(
        groups["Treg/call"],
        MetricsTools {
            calls: 2,
            succeeded: 2,
            duration_ms: 1120,
            ..Default::default()
        }
    );
    assert_eq!(groups["Koru/message_bot"].succeeded, 0);
    assert_eq!(groups["Read"].calls, 1);
    let wire = serde_json::to_string(&before).unwrap();
    assert!(!wire.contains("secret") && !wire.contains("private") && !wire.contains("mcp__"));
    assert_eq!(before.tools[6].calls, 6);
    f.purge_bot();
    let after = f.read(scope).overview;
    assert!(after.tool_details[6].is_empty());
    assert_eq!(before.tools[6], after.tools[6]);
}

#[test]
fn populated_v8_room_no_backfill_and_older_reader_refuses() {
    let mut f = Fixture::v8();
    let before = |c: &Connection| {
        c.query_row("SELECT t.id,t.bot,t.thread,json_extract(CAST(t.details AS TEXT),'$.run_stats.usage.input_tokens')
        FROM turns t JOIN threads h ON h.id=t.thread WHERE t.bot=?1 AND h.bot IS NULL",[f.cto.to_string()],
        |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,u64>(3)?))).unwrap()
    };
    let saved = before(&f.db.connection);
    assert_eq!(saved.3, 25000);
    assert_eq!(
        koru_sqlite::user_version(crate::DATABASE_NAME, &f.db.connection).unwrap(),
        8
    );
    assert!(
        !f.db
            .connection
            .prepare("SELECT name FROM sqlite_master WHERE name LIKE 'metrics_retained_%'")
            .unwrap()
            .exists([])
            .unwrap()
    );
    koru_sqlite::prepare(&SCHEMA, &mut f.db.connection).unwrap();
    assert_eq!(saved, before(&f.db.connection));
    for suffix in ["turns", "turn_tools", "routine_runs"] {
        assert!(
            !f.db
                .connection
                .prepare(&format!("SELECT 1 FROM metrics_retained_{suffix}"))
                .unwrap()
                .exists([])
                .unwrap()
        );
    }
    assert!(
        !f.db
            .connection
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap()
    );
    let old = koru_sqlite::Schema {
        database: crate::DATABASE_NAME,
        understood: 8,
        migrations: &SCHEMA.migrations[..8],
    };
    assert!(matches!(
        koru_sqlite::prepare(&old, &mut f.db.connection),
        Err(koru_sqlite::OpenError::SchemaTooNew { .. })
    ));
    assert_eq!(
        f.read(MetricsScope::Workspace).overview.totals.tokens,
        160000
    );
}
#[test]
fn shared_room_reconciles_in_both_purge_orders() {
    for room_first in [false, true] {
        let mut f = Fixture::v8();
        f.upgrade();
        let scope = MetricsScope::Thread(ChatId::from_uuid(f.room));
        let s = f.read(scope);
        assert_eq!(s.overview.totals.tokens, 100000);
        assert_eq!(
            s.bots
                .iter()
                .find(|b| b.bot_id == Some(BotId::from_uuid(f.cto)))
                .unwrap()
                .totals
                .tokens,
            25000
        );
        if room_first {
            f.purge_room();
        }
        f.purge_bot();
        if !room_first {
            let s = f.read(scope);
            assert_eq!(s.overview.totals.tokens, 100000);
            assert_eq!(
                s.bots.last().unwrap().subtotal,
                Some(MetricsSubtotal::Deleted)
            );
            assert_eq!(s.bots.last().unwrap().totals.tokens, 25000);
            f.purge_room();
        }
        let s = f.read(MetricsScope::Workspace);
        assert_eq!(s.overview.totals.tokens, 160000);
        assert_eq!(s.overview.tools[4].calls, 6);
        assert_eq!(s.overview.by_provider_account[0].totals.turns, 6);
        assert!(!f.db.connection.prepare("SELECT 1 FROM metrics_retained_turns WHERE surviving_thread IS NOT NULL OR surviving_bot=?1").unwrap().exists([f.cto.to_string()]).unwrap());
    }
}
#[test]
fn failed_before_retry_and_mixed_token_coverage() {
    let mut f = Fixture::v8();
    f.upgrade();
    let scope = MetricsScope::Thread(ChatId::from_uuid(f.room));
    let c = &f.db.connection;
    c.execute(
        "UPDATE turns SET state='needs_you' WHERE bot=?1",
        [f.cto.to_string()],
    )
    .unwrap();
    assert_eq!(f.read(scope).overview.totals.tokens, 75000);
    for state in ["needs_you", "interrupted", "stopped"] {
        c.execute("UPDATE turns SET state=?1,details=CAST(json_set(CAST(details AS TEXT),'$.setup_failure','failed') AS BLOB) WHERE bot=?2",params![state,f.cto.to_string()]).unwrap();
        let totals = f.read(scope).overview.totals;
        assert_eq!((totals.failed, totals.tokens), (1, 100000));
    }
    let n = canonical_token_accounting(&RunTokens {
        input: Some(12),
        output: Some(3400),
        cache_write: Some(6400),
        cache_read_in_input: Some(false),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        (n.total, n.unsplit_input, n.unsplit_output),
        (9812, 6412, 3400)
    );
    assert!(
        canonical_token_accounting(&RunTokens {
            cache_read: Some(64),
            ..Default::default()
        })
        .is_none()
    );
    for raw in [
        "",
        "https://model",
        "../model",
        "a@b",
        "C:/Users",
        "a/b/c",
        "/tmp/model",
    ] {
        assert_eq!(sanitize_metrics_model(raw), None);
    }
}
