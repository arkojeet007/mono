// SPDX-License-Identifier: MPL-2.0
//! **Handing a conversation to another agent** (2026-12-01).
use super::*;
use crate::handoff::{Sender, State};

fn state(f: &Fixture, thread: Uuid) -> State {
    crate::handoff::state(&f.db.connection, f.bot.id, thread).unwrap()
}

fn revision(f: &Fixture, thread: Uuid) -> u64 {
    crate::configuration::conversation(&f.db.connection, f.bot.id, thread)
        .unwrap()
        .revision
}

/// The conversation's notices of `kind`, as their references.
fn notices(f: &Fixture, thread: Uuid, kind: &str) -> Vec<Value> {
    f.db.connection
        .prepare("SELECT CAST(payload AS TEXT) FROM messages WHERE thread=?1 AND kind='setup_note' ORDER BY sequence")
        .unwrap()
        .query_map([thread.to_string()], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|payload| serde_json::from_str::<Value>(&payload.unwrap()).unwrap()["references"][0].clone())
        .filter(|reference| reference["notice"] == kind)
        .collect()
}

/// What the Bot owed is answered: its reply published by a turn.
fn reply(f: &mut Fixture, thread: Uuid, body: &str) -> Uuid {
    let turn = Uuid::new_v4();
    let message = Uuid::new_v4();
    let content = messages::Content {
        body: body.into(),
        attachments: vec![],
        references: vec![],
        in_reply_to: None,
        deadline_ms: None,
        reply_to: messages::ReplyTo::Thread,
    };
    let sequence = messages::next_sequence(&f.db.connection, thread).unwrap();
    f.db.connection.execute("INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms) VALUES (?1,?2,?3,?4,'words',?5,'published',4)",params![message.to_string(),thread.to_string(),sequence,f.bot.id.to_string(),serde_json::to_vec(&content).unwrap()]).unwrap();
    let generation: u64 =
        f.db.connection
            .query_row(
                "SELECT COALESCE(MAX(generation),0)+1 FROM turns WHERE thread=?1",
                [thread.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    f.db.connection.execute("INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms,reply_message) VALUES (?1,?2,?3,x'7b7d','answered',?4,x'7b7d',4,?5)",params![turn.to_string(),thread.to_string(),f.bot.id.to_string(),generation,message.to_string()]).unwrap();
    f.db.connection
        .execute(
            "UPDATE obligations SET state='answered' WHERE thread=?1 AND state IN ('owed','delivered')",
            [thread.to_string()],
        )
        .unwrap();
    turn
}

fn refused(f: &mut Fixture, action: Change) -> Option<Error> {
    change::apply(&mut f.db, &f.who, Uuid::new_v4(), &action, 5).err()
}

fn codex() -> koru_session_protocol::ProviderKind {
    "codex-acp".parse().unwrap()
}

fn switch(f: &Fixture, thread: Uuid, revision: u64, note: bool) -> Change {
    Change::SwitchAgent {
        bot: f.bot.id,
        thread,
        revision,
        provider: codex(),
        selection: Default::default(),
        from: "Claude · Opus 5.5".into(),
        to: "Codex · GPT-5.5".into(),
        handoff: Some(".koru/handoffs/handoff.md".into()),
        note,
        account_switch: false,
    }
}

/// The agent writes its note as one more turn's reply, then the
/// conversation takes the new agent, says so, and resumes no saved session
/// from before.
#[test]
fn a_conversation_moves_to_another_agent_after_its_note() {
    let mut f = Fixture::new();
    let main = f.bot.main_thread;
    f.send(main);
    // Work owed and not yet taken: the note waits.
    assert!(state(&f, main).working);
    let ask = |f: &Fixture, revision: u64| Change::HandoffNote {
        bot: f.bot.id,
        thread: main,
        revision,
        from: "Claude · Opus 5.5".into(),
        to: "Codex · GPT-5.5".into(),
    };
    let first = ask(&f, revision(&f, main));
    assert_eq!(
        change::apply(&mut f.db, &f.who, Uuid::new_v4(), &first, 5).err(),
        Some(Error::TurnRunning)
    );
    reply(&mut f, main, "Done.");
    assert_eq!(state(&f, main), State::default());
    let asked: Uuid = serde_json::from_value(f.change(first)).unwrap();
    let note = notices(&f, main, "handoff_note");
    assert_eq!(note.len(), 1);
    assert!(
        note[0]["instruction"]
            .as_str()
            .unwrap()
            .contains("Codex · GPT-5.5")
    );
    // The notice owes the agent its turn; asking again asks nothing.
    let now = state(&f, main);
    assert!(now.working);
    assert_eq!(now.note.as_ref().map(|note| note.message), Some(asked));
    assert_eq!(now.note.as_ref().and_then(|note| note.reply.clone()), None);
    reply(&mut f, main, "## Handoff\nThe goal is X.");
    let now = state(&f, main);
    assert!(!now.working);
    assert_eq!(
        now.note.and_then(|note| note.reply).as_deref(),
        Some("## Handoff\nThe goal is X.")
    );
    assert_eq!(
        {
            let again = ask(&f, revision(&f, main));
            refused(&mut f, again)
        },
        Some(Error::Conflict),
        "one note per handoff"
    );
    // The switch.
    let before = revision(&f, main);
    let switched = f.change(switch(&f, main, before, true));
    assert_eq!(switched["revision"], before + 1);
    let settings = crate::configuration::conversation(&f.db.connection, f.bot.id, main).unwrap();
    assert_eq!(settings.configuration.provider, codex());
    assert_eq!(settings.configuration.switched_at_ms, Some(5));
    let done = notices(&f, main, "agent_switched");
    assert_eq!(done.len(), 1);
    assert_eq!(done[0]["note"], true);
    // The agents' kinds, for their marks in the chat.
    assert_eq!(done[0]["from_provider"], "claude-acp");
    assert_eq!(done[0]["to_provider"], "codex-acp");
    assert_eq!(done[0]["path"], ".koru/handoffs/handoff.md");
    let instruction = done[0]["instruction"].as_str().unwrap();
    assert!(instruction.contains(".koru/handoffs/handoff.md"));
    assert!(instruction.contains("handoff note"));
    // A new handoff starts with no note asked.
    assert_eq!(state(&f, main).note, None);
    // Switching provider on the main chat updates the Bot's default provider too.
    let updated_bot = super::super::read::bot(&f.db.connection, &f.who, f.bot.id).unwrap();
    assert_eq!(updated_bot.definition.configuration.provider, codex());
    // Moving to the agent it is on is no handoff.
    assert_eq!(
        {
            let same = switch(&f, main, before + 1, false);
            refused(&mut f, same)
        },
        Some(Error::InvalidRequest)
    );
}

/// An agent that cannot start its turns is asked for nothing: the switch
/// hands what it owed to the new agent.
#[test]
fn a_stuck_agent_hands_its_owed_work_to_the_new_one() {
    let mut f = Fixture::new();
    let main = f.bot.main_thread;
    f.send(main);
    let turn = Uuid::new_v4();
    f.db.connection.execute("INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms) VALUES (?1,?2,?3,x'7b7d','needs_you',1,?4,1)",params![turn.to_string(),main.to_string(),f.bot.id.to_string(),br#"{"setup_failure":"provider"}"#.as_slice()]).unwrap();
    let now = state(&f, main);
    assert!(now.stuck);
    assert!(!now.working, "owed work behind a stuck turn is not work");
    let ask = Change::HandoffNote {
        bot: f.bot.id,
        thread: main,
        revision: revision(&f, main),
        from: "a".into(),
        to: "b".into(),
    };
    assert_eq!(
        change::apply(&mut f.db, &f.who, Uuid::new_v4(), &ask, 5).err(),
        Some(Error::Conflict)
    );
    f.change(switch(&f, main, revision(&f, main), false));
    let state: String =
        f.db.connection
            .query_row(
                "SELECT state FROM turns WHERE id=?1",
                [turn.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(state, "interrupted", "its owed work is delivered again");
    let done = notices(&f, main, "agent_switched");
    assert_eq!(done[0]["note"], false);
    assert!(
        !done[0]["instruction"]
            .as_str()
            .unwrap()
            .contains("handoff note")
    );
}

/// A running turn keeps the conversation on its agent.
#[test]
fn a_working_conversation_does_not_switch() {
    let mut f = Fixture::new();
    let main = f.bot.main_thread;
    f.db.connection.execute("INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms) VALUES (?1,?2,?3,x'7b7d','running',1,x'7b7d',1)",params![Uuid::new_v4().to_string(),main.to_string(),f.bot.id.to_string()]).unwrap();
    assert_eq!(
        {
            let action = switch(&f, main, revision(&f, main), false);
            refused(&mut f, action)
        },
        Some(Error::TurnRunning)
    );
}

/// Another model of the same agent is recorded in the chat too.
#[test]
fn a_model_change_within_the_agent_is_recorded() {
    let mut f = Fixture::new();
    let main = f.bot.main_thread;
    let mut selection = crate::configuration::conversation(&f.db.connection, f.bot.id, main)
        .unwrap()
        .configuration
        .selection;
    selection.model = Some("claude-sonnet-5-5".parse().unwrap());
    f.change(Change::ConversationSettings {
        bot: f.bot.id,
        thread: main,
        revision: revision(&f, main),
        provider: f.bot.definition.configuration.provider.clone(),
        selection: selection.clone(),
    });
    let changed = notices(&f, main, "model_switched");
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0]["from"], "default");
    assert_eq!(changed[0]["to"], "claude-sonnet-5-5");
    // Fast alone changes no model and says nothing.
    selection.fast = Some(true);
    f.change(Change::ConversationSettings {
        bot: f.bot.id,
        thread: main,
        revision: revision(&f, main),
        provider: f.bot.definition.configuration.provider.clone(),
        selection,
    });
    assert_eq!(notices(&f, main, "model_switched").len(), 1);
}

/// The transcript: who said what, oldest first, each reply with its turn.
#[test]
fn the_transcript_lists_the_conversation_with_each_replys_turn() {
    let mut f = Fixture::new();
    let main = f.bot.main_thread;
    f.send(main);
    let turn = reply(&mut f, main, "Here it is.");
    let lines = crate::handoff::transcript(&f.db.connection, main).unwrap();
    let words: Vec<_> = lines
        .iter()
        .map(|line| (line.sender.clone(), line.body.as_str(), line.turn))
        .collect();
    assert_eq!(
        words,
        vec![
            (Sender::Person, "work", None),
            (
                Sender::Bot {
                    name: "Scout".into()
                },
                "Here it is.",
                Some(turn)
            ),
        ]
    );
}

/// The file: the note, the conversation with each reply's tools, in a
/// folder git ignores; only the most recent are kept.
#[test]
fn the_handoff_file_holds_the_note_and_the_conversation_and_keeps_the_last_twenty() {
    let folder = tempfile::tempdir().unwrap();
    let turn = Uuid::new_v4();
    let lines = vec![
        crate::handoff::Line {
            sequence: 1,
            at_ms: 1_000,
            sender: Sender::Person,
            body: "Fix the login page".into(),
            turn: None,
            notice: None,
        },
        crate::handoff::Line {
            sequence: 2,
            at_ms: 2_000,
            sender: Sender::Bot {
                name: "Scout".into(),
            },
            body: "Fixed it.".into(),
            turn: Some(turn),
            notice: None,
        },
    ];
    let tools = std::collections::BTreeMap::from([(turn, vec!["Read: src/login.rs".to_owned()])]);
    let file = |now_ms| crate::handoff::File {
        from: "Claude · Opus 5.5",
        to: "Codex · GPT-5.5",
        note: Some("## Goal\nLogin works."),
        lines: &lines,
        tools: &tools,
        now_ms,
    };
    let path = crate::handoff::write(folder.path(), &file(1_000_000)).unwrap();
    assert!(path.starts_with(".koru/handoffs/"), "{path}");
    assert!(
        path.ends_with("-claude-opus-5-5-to-codex-gpt-5-5.md"),
        "{path}"
    );
    let text = std::fs::read_to_string(folder.path().join(&path)).unwrap();
    for part in [
        "# Handoff: Claude · Opus 5.5 → Codex · GPT-5.5",
        "## Note from Claude · Opus 5.5\n\n## Goal\nLogin works.",
        "Fix the login page",
        "### Scout ·",
        "Tools used:\n- Read: src/login.rs",
    ] {
        assert!(text.contains(part), "{part:?} in {text}");
    }
    let dir = folder.path().join(".koru").join("handoffs");
    assert!(
        std::fs::read_to_string(dir.join(".gitignore"))
            .unwrap()
            .contains('*')
    );
    // A person's own file there is never Koru's to remove.
    std::fs::write(dir.join("mine.md"), "kept").unwrap();
    for n in 1..=25 {
        crate::handoff::write(folder.path(), &file(1_000_000 + n * 1_000)).unwrap();
    }
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".md"))
        .collect();
    assert_eq!(names.len(), crate::handoff::KEPT + 1, "{names:?}");
    assert!(names.contains(&"mine.md".to_owned()));
    // No note: it says so.
    let none = crate::handoff::render(&crate::handoff::File {
        note: None,
        ..file(5)
    });
    assert!(none.contains("_Claude · Opus 5.5 wrote no note._"));
}

/// **A paused Bot switches without a note** (2026-12-01: "Why did it
/// pause?"): no turn runs to write one, so none is asked, owed work holds
/// nothing up, and a note asked before the pause is not left to the new
/// agent.
#[test]
fn a_paused_bot_switches_without_a_note() {
    let mut f = Fixture::new();
    let main = f.bot.main_thread;
    let asked: Uuid = serde_json::from_value(f.change(Change::HandoffNote {
        bot: f.bot.id,
        thread: main,
        revision: revision(&f, main),
        from: "Codex · GPT-6.2-Astra".into(),
        to: "OpenCode · Deepseek".into(),
    }))
    .unwrap();
    f.db.connection
        .execute(
            "UPDATE bots SET paused=1 WHERE id=?1",
            [f.bot.id.to_string()],
        )
        .unwrap();
    let now = state(&f, main);
    assert!(now.paused);
    assert!(!now.working, "owed work waits for no turn while paused");
    f.change(switch(&f, main, revision(&f, main), false));
    let owed: String =
        f.db.connection
            .query_row(
                "SELECT state FROM obligations WHERE message=?1",
                [asked.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(
        owed, "cancelled",
        "the new agent is never asked for the old one's note"
    );
    // Asking a paused Bot for a note asks nothing.
    let ask = Change::HandoffNote {
        bot: f.bot.id,
        thread: main,
        revision: revision(&f, main),
        from: "a".into(),
        to: "b".into(),
    };
    assert_eq!(refused(&mut f, ask), Some(Error::Conflict));
}

/// **A same-provider account switch hands off on the same provider**:
/// `account_switch: true` lets the conversation move between accounts of the
/// same provider (e.g. Claude Personal → Claude Koru team), resetting
/// `switched_at_ms` and interrupting a stuck turn so the new account picks up
/// cleanly.
#[test]
fn same_provider_account_switch_hands_off_and_interrupts_stuck_turn() {
    let mut f = Fixture::new();
    let main = f.bot.main_thread;
    f.send(main);
    let current = crate::configuration::conversation(&f.db.connection, f.bot.id, main).unwrap();
    let turn = Uuid::new_v4();
    f.db.connection
        .execute(
            "INSERT INTO turns(id,thread,bot,grant,state,generation,details,created_at_ms) VALUES (?1,?2,?3,x'7b7d','needs_you',1,?4,1)",
            params![
                turn.to_string(),
                main.to_string(),
                f.bot.id.to_string(),
                br#"{"setup_failure":"provider"}"#.as_slice()
            ],
        )
        .unwrap();
    let rev = revision(&f, main);
    f.change(Change::SwitchAgent {
        bot: f.bot.id,
        thread: main,
        revision: rev,
        provider: current.configuration.provider.clone(),
        selection: current.configuration.selection.clone(),
        handoff: None,
        account_switch: true,
        from: "Personal".into(),
        to: "Koru team".into(),
        note: false,
    });
    let after = crate::configuration::conversation(&f.db.connection, f.bot.id, main).unwrap();
    assert_eq!(after.configuration.provider, current.configuration.provider);
    assert!(after.configuration.switched_at_ms.is_some());
    let turn_state: String =
        f.db.connection
            .query_row(
                "SELECT state FROM turns WHERE id=?1",
                [turn.to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(turn_state, "interrupted");
    let done = notices(&f, main, "agent_switched");
    assert_eq!(done.len(), 1);
    assert_eq!(done[0]["from"], "Personal");
    assert_eq!(done[0]["to"], "Koru team");
}

#[test]
fn main_chat_provider_switch_updates_bot_default_and_active_routines_without_affecting_side_chats()
{
    let mut f = Fixture::new();
    let main = f.bot.main_thread;
    let initial_provider = f.bot.definition.configuration.provider.clone();

    // Create an active Routine (with an old-provider model override) and a side chat.
    let routine = crate::routines::change(
        &mut f.db,
        &f.who,
        Uuid::new_v4(),
        &crate::routines::Change::Create {
            importance: Default::default(),
            bot: f.bot.id,
            expected_bot_revision: 1,
            name: "Daily summary".into(),
            objective: "## Goal\n\nSummarize updates.".into(),
            recurrence: koru_recurrence::RecurrenceRule::floating("0 9 * * *".parse().unwrap()),
            documents: vec![],
            selection: Some(crate::routines::RunSelection {
                model: Some("claude-sonnet-4-6".parse().unwrap()),
                effort: Some(koru_session_protocol::LaunchReasoning::Medium),
            }),
        },
        2,
    )
    .unwrap()
    .answer
    .routine;
    let side_val = f.change(Change::Conversation {
        bot: f.bot.id,
        title: "Side chat".into(),
    });
    let side: Uuid = serde_json::from_value(side_val["id"].clone()).unwrap();

    // Switch provider on the main chat to Codex with a Codex model.
    let mut new_selection = koru_session_protocol::LaunchSelection::default();
    new_selection.model = Some("gpt-5.4".parse().unwrap());
    let before_rev = revision(&f, main);
    f.change(Change::SwitchAgent {
        bot: f.bot.id,
        thread: main,
        revision: before_rev,
        provider: codex(),
        selection: new_selection.clone(),
        from: "Claude".into(),
        to: "Codex".into(),
        handoff: None,
        note: false,
        account_switch: false,
    });

    // 1. Bot's default settings now use Codex and bumped revision.
    let bot_after = super::super::read::bot(&f.db.connection, &f.who, f.bot.id).unwrap();
    assert_eq!(bot_after.definition.configuration.provider, codex());
    assert_eq!(
        bot_after.definition.configuration.selection.model,
        new_selection.model
    );
    assert_eq!(
        bot_after.definition.configuration.working_folder,
        f.bot.definition.configuration.working_folder
    );

    // 2. Existing active Routine moved to Codex with switched_at_ms set and
    //    old Claude model replaced so its next run succeeds on Codex.
    let routine_cfg =
        crate::configuration::conversation(&f.db.connection, f.bot.id, routine.thread).unwrap();
    assert_eq!(routine_cfg.configuration.provider, codex());
    assert_eq!(
        routine_cfg.configuration.selection.model,
        new_selection.model
    );
    assert!(routine_cfg.configuration.switched_at_ms.is_some());

    // 3. New Routines created afterwards also inherit Codex from bots.settings.
    let routine2 = crate::routines::change(
        &mut f.db,
        &f.who,
        Uuid::new_v4(),
        &crate::routines::Change::Create {
            importance: Default::default(),
            bot: f.bot.id,
            expected_bot_revision: bot_after.revision,
            name: "Weekly review".into(),
            objective: "## Goal\n\nReview the week.".into(),
            recurrence: koru_recurrence::RecurrenceRule::floating("0 10 * * MON".parse().unwrap()),
            documents: vec![],
            selection: None,
        },
        10,
    )
    .unwrap()
    .answer
    .routine;
    let routine2_cfg =
        crate::configuration::conversation(&f.db.connection, f.bot.id, routine2.thread).unwrap();
    assert_eq!(routine2_cfg.configuration.provider, codex());

    // 4. Existing side chat keeps its own provider untouched.
    let side_cfg = crate::configuration::conversation(&f.db.connection, f.bot.id, side).unwrap();
    assert_eq!(side_cfg.configuration.provider, initial_provider);

    // 5. Switching provider on a side chat does NOT alter bots.settings or Routines.
    let side_rev = revision(&f, side);
    f.change(Change::SwitchAgent {
        bot: f.bot.id,
        thread: side,
        revision: side_rev,
        provider: "gemini-acp".parse().unwrap(),
        selection: Default::default(),
        from: "Claude".into(),
        to: "Gemini".into(),
        handoff: None,
        note: false,
        account_switch: false,
    });
    let bot_final = super::super::read::bot(&f.db.connection, &f.who, f.bot.id).unwrap();
    assert_eq!(bot_final.definition.configuration.provider, codex());
    let routine_final =
        crate::configuration::conversation(&f.db.connection, f.bot.id, routine.thread).unwrap();
    assert_eq!(routine_final.configuration.provider, codex());
}
