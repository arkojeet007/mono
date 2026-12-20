// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::{
    messages::Person,
    observations::LiveEvents,
    person::{self, Command, Query},
    references::*,
};
use koru_ai_core::ChatId;
use rusqlite::params;
use uuid::Uuid;

fn owner() -> Person {
    Person {
        owner: "owner".into(),
        sender: "sender".into(),
    }
}

fn command(db: &mut Database, command: Command) -> serde_json::Value {
    let person = owner();
    person::handle(
        db,
        &Default::default(),
        &mut Default::default(),
        person::Request {
            profile: None,
            owner: person.owner,
            sender: person.sender,
            command,
        },
        40,
    )
    .unwrap()
    .0
}

// Seed actual pre-upgrade rows. The first two occurrences save the same
// document. One output only has its published reply as a historical anchor,
// the second saved before stopping and was answered by a subsequent retry.
struct History {
    db: Database,
    thread: Uuid,
    bot: Uuid,
    doc: Uuid,
    workspace: Uuid,
    occurrences: [Uuid; 3],
    replies: [Uuid; 3],
}

impl History {
    fn new(kind: &str) -> Self {
        Self::before_upgrade(kind, 3)
    }

    fn before_upgrade(kind: &str, attempts: usize) -> Self {
        let old = Schema {
            database: DATABASE_NAME,
            understood: 6,
            migrations: &SCHEMA.migrations[..6],
        };
        let mut c = koru_sqlite::open_in_memory(&old).unwrap();
        let [bot, thread, doc, workspace, routine] = std::array::from_fn(|_| Uuid::new_v4());
        let occurrences = std::array::from_fn(|_| Uuid::new_v4());
        let replies = std::array::from_fn(|_| Uuid::new_v4());
        c.execute_batch(&format!(
            "
            INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility)
                VALUES ('{bot}','owner','Analyst',x'7b7d',CAST(json_object('workspace','{workspace}') AS BLOB),x'5b5d','private');
            INSERT INTO threads(id,bot,kind,title,lifecycle)
                VALUES ('{thread}','{bot}','{kind}','Report','active');
            INSERT INTO participants(thread,participant,kind)
                VALUES ('{thread}','{bot}','bot'),('{thread}','sender','person');
        "
        ))
        .unwrap();
        if kind == "routine" {
            c.execute_batch(&format!("INSERT INTO routines(id,bot,thread,created_by,revision,
                grant_revision,source_policy_revision,name,objective,recurrence,access,initial_access,
                effective_at_ms,created_at_ms,updated_at_ms) VALUES
                ('{routine}','{bot}','{thread}','person',1,1,1,'Daily','Report',x'00',x'00',x'00',0,0,0)")).unwrap();
        }
        if kind == "conversation" {
            let settings = crate::configuration::Configuration {
                provider: "claude-acp".parse().unwrap(),
                selection: Default::default(),
                working_folder: None,
                folder_since_ms: None,
                switched_at_ms: None,
                fresh_session: false,
            };
            c.execute(
                "UPDATE bots SET settings=?1",
                [serde_json::to_vec(&settings).unwrap()],
            )
            .unwrap();
            crate::configuration::seed(&c, bot, thread).unwrap();
        }
        for (index, occurrence) in occurrences.iter().take(attempts).enumerate() {
            let [request, turn, delivery, owed, operation, output] =
                std::array::from_fn(|_| Uuid::new_v4());
            let reply = replies[index];
            let seq = 1 + index * 3;
            let state = ["answered", "stopped", "running"][index];
            let start = 10 + index * 10;
            let end = start + index + 1;
            c.execute_batch(&format!("
                INSERT INTO messages VALUES ('{request}','{thread}',{seq},'sender','words',x'7b7d','accepted',{start});
                INSERT INTO turns(id,reply_message,thread,bot,grant,state,generation,details,created_at_ms)
                    VALUES ('{turn}','{reply}','{thread}','{bot}',x'00','{state}',{seq},x'7b7d',{start});
                INSERT INTO obligations VALUES ('{owed}','{thread}','{request}','{bot}','delivered',{start},NULL);
                INSERT INTO deliveries VALUES ('{delivery}','{turn}','session',0,'accepted',x'7b7d');
                INSERT INTO delivery_obligations VALUES ('{delivery}','{owed}');
            ")).unwrap();
            if index < 2 {
                let title = ["First", ""][index];
                let lease = if index == 0 {
                    None
                } else {
                    Some(
                        serde_json::to_vec(&serde_json::json!({"binding":{"turn":{"id":turn}}}))
                            .unwrap(),
                    )
                };
                let reference = serde_json::to_vec(
                    &serde_json::json!({"document":doc,"workspace":workspace,"title":title}),
                )
                .unwrap();
                let message = if index == 0 { reply } else { Uuid::new_v4() };
                c.execute_batch(&format!("
                    INSERT INTO messages VALUES ('{message}','{thread}',{seq}+1,'{bot}','setup_note',x'7b7d','published',{end});
                    INSERT INTO tool_calls(binding,door_call,session,turn,generation,tool,argument_digest,details)
                        VALUES ('{operation}','{operation}','session','{turn}',1,'write',zeroblob(32),x'7b7d');
                ")).unwrap();
                c.execute("INSERT INTO operations(scope,bot,thread,id,argument_digest,recorded_call,intent,lease,state)
                    VALUES ('owner',?1,?2,?3,zeroblob(32),?3,x'00',?4,'applied')",
                    params![bot.to_string(),thread.to_string(),operation.to_string(),lease]).unwrap();
                c.execute(
                    "INSERT INTO outputs VALUES (?1,?2,?3,'owner',?4,?5,'page',?6)",
                    params![
                        output.to_string(),
                        message.to_string(),
                        operation.to_string(),
                        bot.to_string(),
                        thread.to_string(),
                        reference
                    ],
                )
                .unwrap();
                if index == 1 {
                    let retry = Uuid::new_v4();
                    let redelivery = Uuid::new_v4();
                    c.execute_batch(&format!("
                        UPDATE turns SET reply_message=NULL WHERE id='{turn}';
                        INSERT INTO turns(id,reply_message,thread,bot,grant,state,generation,details,created_at_ms)
                            VALUES ('{retry}','{reply}','{thread}','{bot}',x'00','answered',{seq}+1,x'7b7d',{end});
                        INSERT INTO messages VALUES ('{reply}','{thread}',{seq}+2,'{bot}','words',x'7b7d','published',{end});
                        INSERT INTO deliveries VALUES ('{redelivery}','{retry}','session',0,'accepted',x'7b7d');
                        INSERT INTO delivery_obligations VALUES ('{redelivery}','{owed}');
                    ")).unwrap();
                }
                c.execute_batch(&format!("UPDATE obligations SET state='answered',answered_by='{reply}' WHERE id='{owed}'")).unwrap();
            }
            if kind == "routine" {
                let reply = (index < 2).then(|| reply.to_string());
                c.execute("INSERT INTO routine_occurrences(id,routine,definition_revision,occurrence_ms,manual,state,
                    message,reply,recorded_at_ms,updated_at_ms)
                    VALUES (?1,?2,1,?3,0,?4,?5,?6,?3,?7)",params![occurrence.to_string(),routine.to_string(),start,
                    if index<2{"answered"}else{"running"},request.to_string(),reply,end]).unwrap();
            }
        }
        assert!(diagnose(&c).unwrap().status.is_some());
        koru_sqlite::prepare(&SCHEMA, &mut c).unwrap();
        let db = Database::from_connection(c).unwrap();
        Self {
            db,
            thread,
            bot,
            doc,
            workspace,
            occurrences,
            replies,
        }
    }

    fn target(&self) -> ReferenceTarget {
        ReferenceTarget::Conversation {
            thread: ChatId::from_uuid(self.thread),
        }
    }
}

#[test]
fn assignment_picker_can_link_a_pre_seven_conversation_and_its_page_without_any_new_work() {
    let mut h = History::before_upgrade("conversation", 1);
    let counts = |db: &Database| -> (u64, u64, u64, u64) {
        db.connection
            .query_row(
                "SELECT (SELECT count(*) FROM turns),(SELECT count(*) FROM messages),
            (SELECT count(*) FROM inbox),(SELECT count(*) FROM thread_assignments)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap()
    };
    let before = counts(&h.db);
    assert_eq!(before, (1, 2, 0, 0));
    let list = command(
        &mut h.db,
        Command::Read {
            query: Query::Conversations {
                bot: h.bot,
                after: None,
                limit: 32,
            },
        },
    );
    let thread = serde_json::from_value(list["items"][0]["id"].clone()).unwrap();
    let target = ReferenceTarget::Conversation { thread };
    assert_eq!(target, h.target());
    for _ in 0..2 {
        let summary =
            h.db.reference_summaries(&owner(), &[target])
                .unwrap()
                .remove(0);
        assert_eq!(summary.status, ReferenceStatus::Replied);
        assert!(summary.origin.is_none() && summary.link_state.is_none());
        let page = summary.primary_artifact.unwrap();
        assert_eq!(page.document_id, Some(h.doc));
        assert_eq!(page.title, "First");
        assert_eq!(counts(&h.db), before);
        assert_eq!(h.db.assign_summary_rev(), 0);
    }
}

#[test]
fn upgrade_and_repeat_firings_keep_their_own_evidence() {
    let mut h = History::new("routine");
    let mut targets = vec![h.target()];
    targets.extend(
        h.occurrences
            .map(|occurrence| ReferenceTarget::RoutineOccurrence {
                thread: ChatId::from_uuid(h.thread),
                occurrence,
            }),
    );
    let rows: Vec<ReferenceSummary> = serde_json::from_value(command(
        &mut h.db,
        Command::Read {
            query: Query::ReferenceSummaries {
                targets: targets.clone(),
            },
        },
    ))
    .unwrap();
    assert_eq!(rows.len(), 4);
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.target, targets[index]);
        assert_eq!(row.origin, None);
        assert_eq!(row.link_state, None);
        if index == 3 {
            assert!(row.primary_artifact.is_none());
            assert_eq!(row.artifact_count, 0);
            assert_eq!(row.status, ReferenceStatus::Working);
            continue;
        }
        assert_eq!(row.artifact_count, 1);
        let a = row.primary_artifact.as_ref().unwrap();
        assert_eq!(a.workspace_id, Some(h.workspace));
        assert_eq!(a.document_id, Some(h.doc));
        assert_eq!(a.title, if index == 1 { "First" } else { "" });
        if index > 0 {
            assert_eq!(row.status, ReferenceStatus::Replied);
            assert_eq!(row.reply, Some(h.replies[index - 1]));
            assert_eq!(row.duration_ms, Some(index as u64));
        }
    }
    assert_eq!(h.db.assign_summary_rev(), 0);
    let mut other = owner();
    other.owner = "elsewhere".into();
    assert_eq!(
        h.db.reference_summaries(&other, &targets),
        Err(Error::NotAllowed)
    );
}

#[test]
fn purge_preserves_shared_artifacts_and_removes_the_others() {
    let mut h = History::new("between_bots");
    let (bot, thread, other) = (h.bot, h.thread, Uuid::new_v4());
    h.db.connection
        .execute_batch(&format!(
            "
        UPDATE bots SET lifecycle='trashed' WHERE id='{bot}';
        INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility)
            VALUES ('{other}','owner','Partner',x'7b7d',x'7b7d',x'5b5d','private');
        INSERT INTO participants(thread,participant,kind) VALUES ('{thread}','{other}','bot');
    "
        ))
        .unwrap();
    command(
        &mut h.db,
        Command::PurgeBot {
            id: Uuid::new_v4(),
            bot,
        },
    );
    let c = &h.db.connection;
    let retained: (Option<String>, String) = c
        .query_row(
            "SELECT bot,bot_name_snapshot FROM thread_artifacts",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(retained, (None, "Analyst".into()));
    assert_eq!(
        h.db.reference_summaries(&owner(), &[h.target()]).unwrap()[0].artifact_count,
        1
    );
    assert!(
        c.query_row("PRAGMA foreign_keys", [], |r| r.get::<_, bool>(0))
            .unwrap()
    );

    let mut h = History::new("conversation");
    h.db.connection.execute_batch(&format!("
        INSERT INTO thread_assignments(thread,owner,entity_kind,workspace_id,title_snapshot,excerpt_snapshot,supplied_context_json,created_at_ms,updated_at_ms)
            VALUES ('{}','owner','document','{}','Assigned','excerpt',x'5b5d',1,1);
        UPDATE threads SET lifecycle='trashed';",h.thread,h.workspace)).unwrap();
    let (bot, thread) = (h.bot, h.thread);
    command(
        &mut h.db,
        Command::PurgeThread {
            id: Uuid::new_v4(),
            bot: Some(bot),
            thread,
            room: None,
        },
    );
    for table in ["thread_artifacts", "thread_assignments", "threads"] {
        let count: i64 =
            h.db.connection
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
        assert_eq!(count, 0);
    }
}

#[test]
fn bounded_rollbacks_drafts_and_observations() {
    let h = History::new("conversation");
    let c = &h.db.connection;
    let events = LiveEvents::default();
    let observe = || events.read(&h.db, &owner(), h.thread, None, 0).unwrap();
    assert_eq!(observe().assign_summary_rev, 0);
    c.execute_batch("BEGIN; UPDATE threads SET title='discard'; ROLLBACK;")
        .unwrap();
    assert_eq!(observe().assign_summary_rev, 0);
    c.execute_batch(&format!("
        INSERT INTO thread_assignments(thread,owner,entity_kind,workspace_id,title_snapshot,excerpt_snapshot,supplied_context_json,draft,created_at_ms,updated_at_ms)
            VALUES ('{}','owner','document','{}','Assigned','excerpt',x'5b5d',1,1,1);",h.thread,h.workspace)).unwrap();
    assert!(
        h.db.reference_summaries(&owner(), &[h.target()])
            .unwrap()
            .is_empty()
    );
    assert_eq!(h.db.status().unwrap().draft_assignments, 1);
    assert_eq!(h.db.assign_summary_rev(), 1);
    assert!(matches!(
        events.read(&h.db, &owner(), h.thread, None, 0),
        Err(Error::NotAllowed)
    ));
    c.execute_batch("BEGIN; UPDATE thread_assignments SET draft=0; UPDATE threads SET title='Assigned'; COMMIT;").unwrap();
    assert_eq!(observe().assign_summary_rev, 2);
    let status = h.db.status().unwrap();
    assert_eq!(
        (
            status.active_assignments,
            status.draft_assignments,
            status.pending_origin_links
        ),
        (1, 0, 1)
    );
    let row =
        h.db.reference_summaries(&owner(), &[h.target()])
            .unwrap()
            .pop()
            .unwrap();
    assert_eq!(row.link_state, Some(LinkState::Pending));
    assert_eq!(row.origin.unwrap().workspace_id, h.workspace);
    assert_eq!(
        h.db.reference_summaries(&owner(), &[h.target(); 65]),
        Err(Error::InvalidRequest)
    );
    assert_eq!(observe().assign_summary_rev, 2);
}
