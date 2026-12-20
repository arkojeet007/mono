// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::capacity::{Admission, Decision};
use rusqlite::params;
mod assignment;
mod cards;
mod handoff;
mod lifecycle;
mod lists;
mod permissions;
mod presentation;
mod settings;

/// Exercise the real command with an authenticated disposable home. The
/// fixture chooses only the intended scope. SQL supplies the displayed
/// identity and revision, and never writes the setting.
pub(crate) fn switch(db: &mut Database, bot: Uuid, global: bool) {
    use koru_ai_core::bots::BotScope;
    let (owner,home,revision):(String,String,u64)=db.connection.query_row(
        "SELECT owner,json_extract(CAST(access AS TEXT),'$.workspace'),revision FROM bots WHERE id=?1",
        [bot.to_string()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
    let workspace = Uuid::parse_str(&home).unwrap();
    let profile = Uuid::new_v4();
    let action = Change::SetScope {
        bot,
        workspace,
        profile,
        revision,
        scope: if global {
            BotScope::Profile
        } else {
            BotScope::Workspace
        },
    };
    let request = Request {
        sender: format!("person:{owner}"),
        owner,
        profile: Some(ProfileWorkspaces {
            workspace,
            profile,
            homes: vec![workspace],
        }),
        command: Command::Change {
            id: Uuid::new_v4(),
            action,
        },
    };
    let rev = db.assign_summary_rev();
    let reply = handle(
        db,
        &crate::observations::LiveEvents::default(),
        &mut crate::questions::Transient::default(),
        request,
        5,
    )
    .unwrap();
    assert_eq!(reply.0["replayed"], false);
    assert_eq!(db.assign_summary_rev(), rev + 1);
}

struct Fixture {
    db: Database,
    who: Person,
    bot: Bot,
}
impl Fixture {
    fn new() -> Self {
        let mut db = Database::in_memory().unwrap();
        let who = Person {
            owner: Uuid::new_v4().to_string(),
            sender: "person".into(),
        };
        let workspace = koru_delegate_core::WorkspaceId::new();
        let definition = Definition {
            name: "Scout".into(),
            avatar: None,
            configuration: Configuration {
                fresh_session: false,
                folder_since_ms: None,
                switched_at_ms: None,
                provider: "claude-acp".parse().unwrap(),
                selection: Default::default(),
                working_folder: None,
            },
            access: CapturedBotPolicy {
                workspace,
                destination: workspace,
                access: koru_delegate_core::BotAccess::Default,
                selected_pages: Default::default(),
                connections: Default::default(),
            },
            role: None,
            knowledge: vec![],
            memory: None,
        };
        let action = Change::Create {
            bot: Uuid::new_v4(),
            definition,
        };
        let bot = serde_json::from_value(
            change::apply(&mut db, &who, Uuid::new_v4(), &action, 1)
                .unwrap()
                .answer,
        )
        .unwrap();
        Self { db, who, bot }
    }
    fn change(&mut self, action: Change) -> Value {
        change::apply(&mut self.db, &self.who, Uuid::new_v4(), &action, 5)
            .unwrap()
            .answer
    }
    fn send(&mut self, thread: Uuid) -> messages::Accepted {
        self.db
            .accept_message(
                &self.who,
                &messages::Envelope {
                    mentions: Vec::new(),
                    id: Uuid::new_v4(),
                    to: self.bot.id,
                    thread: Some(thread),
                    in_reply_to: None,
                    body: "work".into(),
                    attachments: vec![],
                    references: vec![],
                    deadline_ms: None,
                    reply_to: messages::ReplyTo::Thread,
                },
                3,
            )
            .unwrap()
            .answer
    }
}

#[test]
fn create_and_change_retries_are_immutable_and_cross_owner_requests_fail() {
    let mut f = Fixture::new();
    let command = Uuid::new_v4();
    let action = Change::Pause {
        bot: f.bot.id,
        revision: 1,
        paused: true,
    };
    let first = change::apply(&mut f.db, &f.who, command, &action, 2).unwrap();
    let second = change::apply(&mut f.db, &f.who, command, &action, 3).unwrap();
    assert!(second.replayed);
    assert_eq!(first.answer, second.answer);
    assert_eq!(first.answer["revision"], 2);
    assert_eq!(
        change::apply(&mut f.db, &f.who, Uuid::new_v4(), &action, 3).err(),
        Some(Error::RevisionConflict)
    );
    let other = Person {
        owner: "another-owner".into(),
        sender: f.who.sender.clone(),
    };
    assert_eq!(
        read::bot(&f.db.connection, &other, f.bot.id).err(),
        Some(Error::NotAllowed)
    );
    assert_eq!(
        change::apply(&mut f.db, &other, command, &action, 3).err(),
        Some(Error::NotAllowed)
    );
    let mut changed = action.clone();
    if let Change::Pause { paused, .. } = &mut changed {
        *paused = false;
    }
    assert_eq!(
        change::apply(&mut f.db, &f.who, command, &changed, 3).err(),
        Some(Error::Conflict)
    );
}

#[test]
fn pause_accepts_work_and_team_resume_obeys_each_bots_own_pause() {
    let mut f = Fixture::new();
    let thread = f.bot.main_thread;
    f.change(Change::Pause {
        bot: f.bot.id,
        revision: 1,
        paused: true,
    });
    f.send(thread);
    let mut admission = Admission::new(1);
    assert!(admission.next(&f.db, 4).unwrap().is_none());
    f.change(Change::Team {
        revision: 0,
        paused: true,
    });
    f.change(Change::Team {
        revision: 1,
        paused: false,
    });
    assert!(admission.next(&f.db, 6).unwrap().is_none());
    f.change(Change::Pause {
        bot: f.bot.id,
        revision: 2,
        paused: false,
    });
    assert!(matches!(
        admission.next(&f.db, 6).unwrap(),
        Some(Decision::Start { .. })
    ));
}

#[test]
fn trash_stops_reserved_work_restore_preserves_content_without_restart() {
    let mut f = Fixture::new();
    let thread = f.bot.main_thread;
    f.send(thread);
    let mut admission = Admission::new(1);
    let Some(Decision::Start { reservation, .. }) = admission.next(&f.db, 4).unwrap() else {
        panic!("start")
    };
    let worker = Uuid::new_v4();
    admission.bind_worker(f.bot.id, worker);
    let trashed = f.change(Change::BotLifecycle {
        bot: f.bot.id,
        revision: 1,
        lifecycle: Lifecycle::Trashed,
        source: None,
    });
    admission.refresh_stops(&f.db).unwrap();
    assert_eq!(admission.retiring(f.bot.id, worker), vec![reservation]);
    assert_eq!(admission.occupied(), 1);
    f.change(Change::BotLifecycle {
        bot: f.bot.id,
        revision: 2,
        lifecycle: Lifecycle::Active,
        source: Some(serde_json::from_value(trashed["held_by"]["request"].clone()).unwrap()),
    });
    admission.retired(reservation, worker).unwrap();
    assert!(admission.next(&f.db, 9).unwrap().is_none());
    assert_eq!(f.db.read_messages(&f.who, thread, 0).unwrap().len(), 1);
    assert_eq!(
        f.db.connection
            .query_row(
                "SELECT count(*) FROM obligations WHERE state='cancelled'",
                [],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
        1
    );
}

#[test]
fn conversation_card_commits_once_and_thread_trash_does_not_stop_a_sibling() {
    let mut f = Fixture::new();
    let command = Uuid::new_v4();
    let action = Change::Conversation {
        bot: f.bot.id,
        title: "Side conversation".into(),
    };
    let response = change::apply(&mut f.db, &f.who, command, &action, 3).unwrap();
    let thread: Thread = serde_json::from_value(response.answer.clone()).unwrap();
    assert!(
        change::apply(&mut f.db, &f.who, command, &action, 4)
            .unwrap()
            .replayed
    );
    assert_eq!(
        f.db.read_messages(&f.who, f.bot.main_thread, 0)
            .unwrap()
            .len(),
        1
    );
    f.send(thread.id);
    f.send(f.bot.main_thread);
    let trashed = f.change(Change::ThreadLifecycle {
        thread: thread.id,
        revision: 1,
        lifecycle: Lifecycle::Trashed,
        source: None,
    });
    assert_eq!(
        f.db.connection
            .query_row(
                "SELECT count(*) FROM inbox WHERE thread=?1",
                [f.bot.main_thread.to_string()],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
        1
    );
    assert_eq!(
        f.db.connection
            .query_row(
                "SELECT count(*) FROM inbox WHERE thread=?1",
                [thread.id.to_string()],
                |r| r.get::<_, u64>(0)
            )
            .unwrap(),
        0
    );
    f.change(Change::ThreadLifecycle {
        thread: thread.id,
        revision: 2,
        lifecycle: Lifecycle::Active,
        source: Some(serde_json::from_value(trashed["held_by"]["request"].clone()).unwrap()),
    });
    assert_eq!(f.db.read_messages(&f.who, thread.id, 0).unwrap().len(), 1);
}

#[test]
fn failed_configuration_transaction_rolls_back_and_setup_retry_is_exact() {
    let mut f = Fixture::new();
    f.db.connection.execute_batch("CREATE TRIGGER fail_configuration BEFORE UPDATE OF settings ON bots BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    let action = Change::Configure {
        bot: f.bot.id,
        revision: 1,
        name: "new".into(),
        avatar: None,
        role: Some(Uuid::new_v4()),
        configuration: f.bot.definition.configuration.clone(),
    };
    assert_eq!(
        change::apply(&mut f.db, &f.who, Uuid::new_v4(), &action, 3).err(),
        Some(Error::StorageUnavailable)
    );
    let current = read::bot(&f.db.connection, &f.who, f.bot.id).unwrap();
    assert_eq!(current.definition.name, "Scout");
    assert_eq!(current.definition.role, f.bot.definition.role);
    assert_eq!(current.revision, 1);
    let turn = Uuid::new_v4();
    f.db.connection.execute("INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms) VALUES (?1,?2,?3,x'7b7d','needs_you',1,?4,1)",params![turn.to_string(),f.bot.main_thread.to_string(),f.bot.id.to_string(),br#"{"setup_failure":"configuration"}"#.as_slice()]).unwrap();
    f.change(Change::RetrySetup {
        expected_generation: None,
        fresh: false,
        thread: f.bot.main_thread,
        turn,
    });
    assert_eq!(
        change::apply(
            &mut f.db,
            &f.who,
            Uuid::new_v4(),
            &Change::RetrySetup {
                expected_generation: None,
                fresh: false,
                thread: f.bot.main_thread,
                turn
            },
            4
        )
        .err(),
        Some(Error::StaleTurn)
    );
}

#[test]
fn selected_folder_freezes_on_accepted_input_but_model_and_face_stay_editable() {
    let mut f = Fixture::new();
    let mut config = f.bot.definition.configuration.clone();
    let path = if cfg!(windows) {
        r"C:\synthetic\project"
    } else {
        "/synthetic/project"
    };
    config.working_folder = Some(path.into());
    let action = Change::Configure {
        bot: f.bot.id,
        revision: 1,
        name: "Scout".into(),
        avatar: Some(7),
        role: None,
        configuration: config.clone(),
    };
    let value = f.change(action);
    assert_eq!(value["definition"]["avatar"], 7);
    assert_eq!(value["definition"]["configuration"]["working_folder"], path);
    f.send(f.bot.main_thread);
    config.working_folder = None;
    let action = Change::Configure {
        bot: f.bot.id,
        revision: 2,
        name: "Scout".into(),
        avatar: Some(8),
        role: None,
        configuration: config.clone(),
    };
    assert_eq!(
        change::apply(&mut f.db, &f.who, Uuid::new_v4(), &action, 8).err(),
        Some(Error::FolderFrozen)
    );
    config.working_folder = Some(path.into());
    let action = Change::Configure {
        bot: f.bot.id,
        revision: 2,
        name: "Scout".into(),
        avatar: Some(8),
        role: None,
        configuration: config,
    };
    assert_eq!(f.change(action)["definition"]["avatar"], 8);
}

#[test]
fn window_policy_revision_changes_only_with_access_and_freeze_time_is_durable() {
    let mut f = Fixture::new();
    let changed = f.change(Change::Configure {
        bot: f.bot.id,
        revision: 1,
        name: "renamed".into(),
        avatar: Some(5),
        role: None,
        configuration: f.bot.definition.configuration.clone(),
    });
    assert_eq!(changed["revision"], 2);
    assert_eq!(changed["policy_revision"], 1);
    let mut access = f.bot.definition.access.clone();
    access
        .selected_pages
        .insert(koru_delegate_core::DocumentId::new());
    let changed = f.change(Change::Access {
        bot: f.bot.id,
        revision: 2,
        access,
    });
    assert_eq!(changed["revision"], 3);
    assert_eq!(changed["policy_revision"], 2);
    assert!(
        read::bot(&f.db.connection, &f.who, f.bot.id)
            .unwrap()
            .folder_frozen_at_ms
            .is_none()
    );
    f.send(f.bot.main_thread);
    assert_eq!(
        read::bot(&f.db.connection, &f.who, f.bot.id)
            .unwrap()
            .folder_frozen_at_ms,
        Some(3)
    );
}

#[test]
fn list_is_owner_scoped_and_paged_without_dropping_entries() {
    let mut f = Fixture::new();
    for _ in 0..65 {
        f.change(Change::Create {
            bot: Uuid::new_v4(),
            definition: f.bot.definition.clone(),
        });
    }
    let workspace = f.bot.definition.access.workspace.as_uuid();
    let first = read::query(
        &f.db,
        &f.who,
        Query::Bots {
            workspace,
            after: None,
            lifecycle: Lifecycle::Active,
        },
    )
    .unwrap();
    assert_eq!(first["items"].as_array().unwrap().len(), 64);
    let second = read::query(
        &f.db,
        &f.who,
        Query::Bots {
            workspace,
            after: Some(first["next"].as_str().unwrap().parse().unwrap()),
            lifecycle: Lifecycle::Active,
        },
    )
    .unwrap();
    assert_eq!(second["items"].as_array().unwrap().len(), 2);
    assert!(second["next"].is_null());
    let other = Person {
        owner: "stranger".into(),
        sender: f.who.sender.clone(),
    };
    let empty = read::query(
        &f.db,
        &other,
        Query::Bots {
            workspace,
            after: None,
            lifecycle: Lifecycle::Active,
        },
    )
    .unwrap();
    assert!(empty["items"].as_array().unwrap().is_empty());
}

/// **A turn that could not start offers Retry, Start new and Stop**
/// (2026-11-23). *Start new* is a Retry that marks the turn for a fresh
/// agent session; *Stop* ends it and cancels what was waiting behind it,
/// so nothing starts again on its own — even for a turn that reserved no
/// reply.
#[test]
fn a_failed_start_can_start_new_or_stop_with_what_waits_behind_it() {
    let mut f = Fixture::new();
    let thread = f.bot.main_thread;
    let waiting = f.send(thread);
    let failed = |f: &mut Fixture| {
        let turn = Uuid::new_v4();
        f.db.connection.execute("INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms,worker_incarnation,session) VALUES (?1,?2,?3,x'7b7d','needs_you',(SELECT COALESCE(MAX(generation),0)+1 FROM turns WHERE thread=?2),?4,1,?5,?5)",params![turn.to_string(),thread.to_string(),f.bot.id.to_string(),br#"{"setup_failure":"provider"}"#.as_slice(),Uuid::nil().to_string()]).unwrap();
        turn
    };
    let details = |f: &Fixture, turn: Uuid| -> (String, String) {
        f.db.connection
            .query_row(
                "SELECT state,CAST(details AS TEXT) FROM turns WHERE id=?1",
                [turn.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    };

    let turn = failed(&mut f);
    f.change(Change::RetrySetup {
        expected_generation: None,
        thread,
        turn,
        fresh: true,
    });
    let (state, json) = details(&f, turn);
    assert_eq!(state, "interrupted");
    assert!(json.contains("\"fresh_session\":true"), "{json}");

    let plain = failed(&mut f);
    f.change(Change::RetrySetup {
        expected_generation: None,
        thread,
        turn: plain,
        fresh: false,
    });
    assert!(!details(&f, plain).1.contains("fresh_session"));

    let stopped = failed(&mut f);
    let generation: u64 =
        f.db.connection
            .query_row(
                "SELECT generation FROM turns WHERE id=?1",
                [stopped.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    let answer =
        f.db.stop_turn(
            &f.who,
            Uuid::new_v4(),
            messages::Turn {
                id: stopped,
                generation,
                worker: Uuid::nil(),
                session: Uuid::nil(),
            },
            6,
        )
        .unwrap()
        .answer;
    assert!(answer.cancelled >= 1, "the waiting message is cancelled");
    assert_eq!(details(&f, stopped).0, "stopped");
    let owed: i64 =
        f.db.connection
            .query_row(
                "SELECT COUNT(*) FROM obligations WHERE thread=?1 AND bot=?2 AND state='owed'",
                params![thread.to_string(), f.bot.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(owed, 0, "nothing is left to start on its own");
    let _ = waiting;
}

#[test]
fn failed_start_cards_bind_the_generation_and_only_the_winning_command_replays() {
    for retry_first in [false, true] {
        let mut f = Fixture::new();
        let thread = f.bot.main_thread;
        f.send(thread);
        let turn = messages::Turn {
            id: Uuid::new_v4(),
            generation: 1,
            worker: Uuid::nil(),
            session: Uuid::nil(),
        };
        f.db.connection
            .execute(
                "INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms)
             VALUES (?1,?2,?3,x'7b7d','needs_you',1,x'7b7d',1)",
                params![
                    turn.id.to_string(),
                    thread.to_string(),
                    f.bot.id.to_string()
                ],
            )
            .unwrap();
        let retry = |generation| Change::RetrySetup {
            expected_generation: Some(generation),
            thread,
            turn: turn.id,
            fresh: false,
        };
        let stop_id = Uuid::new_v4();
        let retry_id = Uuid::new_v4();
        // No worker or session does not suffice without a failed setup.
        assert_eq!(
            f.db.stop_turn(&f.who, stop_id, turn, 2).err(),
            Some(Error::StaleTurn)
        );
        f.db.connection
            .execute(
                "UPDATE turns SET details=?1 WHERE id=?2",
                params![
                    br#"{"setup_failure":"provider"}"#.as_slice(),
                    turn.id.to_string()
                ],
            )
            .unwrap();
        assert_eq!(
            f.db.stop_turn(
                &f.who,
                stop_id,
                messages::Turn {
                    generation: 2,
                    ..turn
                },
                3
            )
            .err(),
            Some(Error::StaleTurn)
        );
        assert_eq!(
            change::apply(&mut f.db, &f.who, retry_id, &retry(2), 3).err(),
            Some(Error::StaleTurn)
        );
        for replay in [false, true] {
            if retry_first {
                assert_eq!(
                    change::apply(&mut f.db, &f.who, retry_id, &retry(1), 4)
                        .unwrap()
                        .replayed,
                    replay
                );
            } else {
                assert_eq!(
                    f.db.stop_turn(&f.who, stop_id, turn, 4).unwrap().replayed,
                    replay
                );
            }
        }
        // This also covers the gap between a Retry and the worker's claim.
        assert_eq!(
            f.db.stop_turn(&f.who, Uuid::new_v4(), turn, 5).err(),
            Some(Error::StaleTurn)
        );
        assert_eq!(
            change::apply(&mut f.db, &f.who, Uuid::new_v4(), &retry(1), 5).err(),
            Some(Error::StaleTurn)
        );
    }
}

/// **A Bot moves to another folder only while it is not working**
/// (2026-12-01), even once its folder is fixed: the folder and the time of
/// the move are recorded, and each of its conversations says so.
#[test]
fn folder_move_skips_an_unpublished_assignment_and_leaves_it_cancellable() {
    let mut f = Fixture::new();
    let bot = f.bot.id;
    let draft = messages::assignment::prepare(
        &mut f.db,
        &f.who,
        Uuid::new_v4(),
        &[bot],
        &koru_ai_core::bots::assignment::EntityOrigin {
            workspace_id: f.bot.definition.access.workspace.as_uuid(),
            document_id: Uuid::new_v4(),
            node_id: Some(Uuid::new_v4()),
            entity_kind: "task".into(),
            title_snapshot: "Draft".into(),
            excerpt_snapshot: String::new(),
        },
        1,
    )
    .unwrap();
    f.change(Change::MoveFolder {
        bot,
        revision: 1,
        folder: Some(
            if cfg!(windows) {
                "C:/synthetic/moved"
            } else {
                "/synthetic/moved"
            }
            .into(),
        ),
    });
    let page = super::lists::conversations(&f.db.connection, &f.who, bot, None, 10).unwrap();
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["id"], serde_json::json!(f.bot.main_thread));
    assert_eq!(
        f.db.read_messages_for_bot(bot, draft, 0).err(),
        Some(Error::NotAllowed)
    );
    messages::assignment::cancel(&mut f.db, &f.who, draft).unwrap();
}

#[test]
fn a_fixed_folder_moves_while_the_bot_is_not_working() {
    let mut f = Fixture::new();
    f.send(f.bot.main_thread);
    let path = if cfg!(windows) {
        r"C:\synthetic\moved"
    } else {
        "/synthetic/moved"
    };
    let bot = f.bot.id;
    let action = |revision: u64| Change::MoveFolder {
        bot,
        revision,
        folder: Some(path.into()),
    };
    // Working: a running turn keeps it where it is.
    let turn = Uuid::new_v4();
    f.db.connection.execute("INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms) VALUES (?1,?2,?3,x'7b7d','running',1,x'7b7d',1)",params![turn.to_string(),f.bot.main_thread.to_string(),f.bot.id.to_string()]).unwrap();
    assert_eq!(
        change::apply(&mut f.db, &f.who, Uuid::new_v4(), &action(1), 6).err(),
        Some(Error::TurnRunning)
    );
    // A turn that could not start holds nothing up.
    f.db.connection
        .execute(
            "UPDATE turns SET state='needs_you',details=?2 WHERE id=?1",
            params![
                turn.to_string(),
                br#"{"setup_failure":"provider"}"#.as_slice()
            ],
        )
        .unwrap();
    let value = f.change(action(1));
    assert_eq!(value["definition"]["configuration"]["working_folder"], path);
    assert_eq!(value["definition"]["configuration"]["folder_since_ms"], 5);
    let notes: Vec<String> = f
        .db
        .connection
        .prepare("SELECT CAST(payload AS TEXT) FROM messages WHERE thread=?1 AND kind='setup_note'")
        .unwrap()
        .query_map([f.bot.main_thread.to_string()], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(notes.len(), 1);
    let note: serde_json::Value = serde_json::from_str(&notes[0]).unwrap();
    assert_eq!(note["references"][0]["notice"], "folder_moved");
    assert_eq!(note["references"][0]["to"], path);
    assert!(
        note["references"][0]["from"].is_null(),
        "it left Koru's folder"
    );
    // The conversation's next turn reads the move from the Bot.
    let settings =
        crate::configuration::conversation(&f.db.connection, f.bot.id, f.bot.main_thread).unwrap();
    assert_eq!(settings.configuration.folder_since_ms, Some(5));
    assert_eq!(settings.configuration.working_folder.as_deref(), Some(path));
    // Moving to the folder it is in is no move.
    assert_eq!(
        change::apply(&mut f.db, &f.who, Uuid::new_v4(), &action(2), 7).err(),
        Some(Error::InvalidRequest)
    );
}
