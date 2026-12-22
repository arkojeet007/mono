// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::configuration::{self, ConversationSettings};

#[test]
fn placed_conversation_requires_matching_owner_main_and_provider() {
    let mut f = Fixture::new();
    let bot = f.bot.id;
    let main = f.bot.main_thread;
    let owner = Uuid::parse_str(&f.who.owner).unwrap();
    f.who.sender = format!("person:{owner}");
    let provider = saved(&f, main).configuration.provider;
    let kind = provider.as_str();
    let mut req = Request {
        profile: None,
        owner: f.who.owner.clone(),
        sender: f.who.sender.clone(),
        command: Command::Change {
            id: Uuid::new_v4(),
            action: Change::Conversation {
                bot,
                title: String::new(),
            },
        },
    };
    req.check_placed_conversation(&f.db, bot, owner, main, kind)
        .unwrap();
    assert!(
        req.check_placed_conversation(&f.db, bot, owner, main, "another")
            .is_err()
    );
    assert!(
        req.check_placed_conversation(&f.db, bot, owner, Uuid::new_v4(), kind)
            .is_err()
    );
    assert!(
        req.check_placed_conversation(&f.db, bot, Uuid::new_v4(), main, kind)
            .is_err()
    );
    assert!(
        req.check_placed_conversation(&f.db, Uuid::new_v4(), owner, main, kind)
            .is_err()
    );
    req.sender = "other".into();
    assert!(
        req.check_placed_conversation(&f.db, bot, owner, main, kind)
            .is_err()
    );
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    {
        use crate::carrier::owner_conversation;
        let thread = side(&mut f).id;
        assert_eq!(
            owner_conversation(&f.db, bot, thread).unwrap(),
            Some((owner, main))
        );
        assert_eq!(owner_conversation(&f.db, bot, main).unwrap(), None);
        assert_eq!(
            owner_conversation(&f.db, Uuid::new_v4(), thread).unwrap(),
            None
        );
        f.db.connection
            .execute(
                "INSERT INTO participants(thread,participant,kind) VALUES (?1,'other','person')",
                [thread.to_string()],
            )
            .unwrap();
        assert_eq!(owner_conversation(&f.db, bot, thread).unwrap(), None);
    }
}

#[test]
fn placed_model_is_scoped_to_the_signed_in_owner_provider_and_main_chat() {
    let f = Fixture::new();
    let bot = f.bot.id;
    let main = f.bot.main_thread;
    let owner = Uuid::parse_str(&f.who.owner).unwrap();
    let current = saved(&f, main).configuration;
    let mut selection = current.selection;
    selection.model = Some("new-model".parse().unwrap());
    let mut req = Request {
        profile: None,
        owner: owner.to_string(),
        sender: format!("person:{owner}"),
        command: Command::Change {
            id: Uuid::new_v4(),
            action: Change::ConversationSettings {
                bot,
                thread: main,
                revision: 1,
                provider: current.provider.clone(),
                selection,
            },
        },
    };
    let kind = current.provider.as_str();
    req.check_placed_model(&f.db, bot, owner, main, kind)
        .unwrap();
    assert!(
        req.check_placed_model(&f.db, bot, owner, main, "another")
            .is_err()
    );
    assert!(
        req.check_placed_model(&f.db, bot, owner, Uuid::new_v4(), kind)
            .is_err()
    );
    assert!(
        req.check_placed_model(&f.db, bot, Uuid::new_v4(), main, kind)
            .is_err()
    );
    req.sender = format!("bot:{bot}");
    assert!(
        req.check_placed_model(&f.db, bot, owner, main, kind)
            .is_err()
    );
}

#[test]
fn placed_rename_preserves_runtime_and_rejects_unrelated_changes() {
    let mut f = Fixture::new();
    let bot = f.bot.id;
    let owner = Uuid::parse_str(&f.who.owner).unwrap();
    let mut req = Request {
        profile: None,
        owner: f.who.owner.clone(),
        sender: format!("person:{owner}"),
        command: Command::Change {
            id: Uuid::new_v4(),
            action: Change::Configure {
                bot,
                revision: f.bot.revision,
                name: "Bot Claude".into(),
                avatar: f.bot.definition.avatar,
                role: f.bot.definition.role,
                configuration: f.bot.definition.configuration.clone(),
            },
        },
    };
    assert_eq!(
        req.check_placed_rename(&f.db, bot, Uuid::new_v4()),
        Err(Error::Unauthenticated)
    );
    assert_eq!(
        req.check_placed_rename(&f.db, Uuid::new_v4(), owner),
        Err(Error::Unauthenticated)
    );
    let mut wrong_sender = req.clone();
    wrong_sender.sender = "other".into();
    assert_eq!(
        wrong_sender.check_placed_rename(&f.db, bot, owner),
        Err(Error::Unauthenticated)
    );
    for field in ["role", "avatar", "folder", "model", "pause"] {
        let mut other = req.clone();
        let Command::Change { action, .. } = &mut other.command else {
            unreachable!()
        };
        let Change::Configure {
            role,
            avatar,
            configuration,
            ..
        } = action
        else {
            unreachable!()
        };
        match field {
            "role" => *role = Some(Uuid::new_v4()),
            "avatar" => *avatar = Some(7),
            "folder" => configuration.working_folder = Some("other".into()),
            "model" => configuration.selection.model = Some("other".parse().unwrap()),
            _ => {
                *action = Change::Pause {
                    bot,
                    revision: 1,
                    paused: true,
                }
            }
        }
        assert_eq!(
            other.check_placed_rename(&f.db, bot, owner),
            Err(Error::NotAllowed),
            "{field}"
        );
    }
    req.check_placed_rename(&f.db, bot, owner).unwrap();
    let who = Person {
        owner: req.owner.clone(),
        sender: req.sender.clone(),
    };
    let Command::Change { id, action } = &mut req.command else {
        unreachable!()
    };
    change::apply(&mut f.db, &who, *id, action, 3).unwrap();
    let saved = read::bot(&f.db.connection, &who, bot).unwrap();
    assert_eq!(saved.definition.name, "Bot Claude");
    assert_eq!(saved.main_thread, f.bot.main_thread);
    assert_eq!(saved.revision, f.bot.revision + 1);
    assert!(saved.definition.configuration == f.bot.definition.configuration);
    assert!(
        change::apply(&mut f.db, &who, *id, action, 4)
            .unwrap()
            .replayed
    );
    assert_eq!(
        change::apply(&mut f.db, &who, Uuid::new_v4(), action, 5).err(),
        Some(Error::RevisionConflict)
    );
}

fn saved(f: &Fixture, thread: Uuid) -> ConversationSettings {
    configuration::conversation(&f.db.connection, f.bot.id, thread).unwrap()
}
fn side(f: &mut Fixture) -> Thread {
    serde_json::from_value(f.change(Change::Conversation {
        bot: f.bot.id,
        title: "Side".into(),
    }))
    .unwrap()
}

#[test]
fn conversation_models_are_independent_and_new_chats_capture_updated_bot_defaults() {
    let mut f = Fixture::new();
    let main = f.bot.main_thread;
    let other = side(&mut f).id;
    let mut selection = saved(&f, main).configuration.selection;
    selection.model = Some("explicit-model".parse().unwrap());
    selection.fast = Some(true);
    let action = Change::ConversationSettings {
        bot: f.bot.id,
        thread: main,
        revision: 1,
        provider: f.bot.definition.configuration.provider.clone(),
        selection,
    };
    let id = Uuid::new_v4();
    let changed = change::apply(&mut f.db, &f.who, id, &action, 10).unwrap();
    assert_eq!(
        saved(&f, main)
            .configuration
            .selection
            .model
            .unwrap()
            .as_str(),
        "explicit-model"
    );
    assert!(saved(&f, other).configuration.selection.model.is_none());
    let bot = read::bot(&f.db.connection, &f.who, f.bot.id).unwrap();
    assert_eq!(bot.revision, 1);
    assert!(bot.definition.configuration.selection.model.is_none());
    let mut defaults = bot.definition.configuration.clone();
    defaults.selection.model = Some("new-default".parse().unwrap());
    f.change(Change::Configure {
        bot: bot.id,
        revision: bot.revision,
        name: bot.definition.name,
        avatar: bot.definition.avatar,
        configuration: defaults,
        role: None,
    });
    assert!(saved(&f, other).configuration.selection.model.is_none());
    let later = side(&mut f).id;
    assert_eq!(
        saved(&f, later)
            .configuration
            .selection
            .model
            .unwrap()
            .as_str(),
        "new-default"
    );
    let replay = change::apply(&mut f.db, &f.who, id, &action, 15).unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.answer, changed.answer);

    // The actual worker configuration path reads that conversation's choice.
    let worker = crate::authority::Worker {
        bot: bot.id,
        incarnation: Uuid::new_v4(),
    };
    f.db.connection.execute("INSERT INTO workers(bot,incarnation,started_at_ms,last_heard_at_ms) VALUES (?1,?2,1,1)", params![worker.bot.to_string(),worker.incarnation.to_string()]).unwrap();
    assert_eq!(
        f.db.configuration(worker, main)
            .unwrap()
            .selection
            .model
            .unwrap()
            .as_str(),
        "explicit-model"
    );
    assert!(
        f.db.configuration(worker, other)
            .unwrap()
            .selection
            .model
            .is_none()
    );
}

#[test]
fn selection_conflicts_and_failed_commits_preserve_the_prior_choice_and_receipt() {
    let mut f = Fixture::new();
    let main = f.bot.main_thread;
    let mut selection = saved(&f, main).configuration.selection;
    selection.fast = Some(true);
    let mut action = Change::ConversationSettings {
        bot: f.bot.id,
        thread: main,
        revision: 2,
        provider: f.bot.definition.configuration.provider.clone(),
        selection,
    };
    let id = Uuid::new_v4();
    assert_eq!(
        change::apply(&mut f.db, &f.who, id, &action, 10).err(),
        Some(Error::RevisionConflict)
    );
    if let Change::ConversationSettings { revision, .. } = &mut action {
        *revision = 1;
    }
    f.db.connection.execute_batch("CREATE TRIGGER fail_selection BEFORE UPDATE ON conversation_settings BEGIN SELECT RAISE(ABORT,'injected'); END;").unwrap();
    assert_eq!(
        change::apply(&mut f.db, &f.who, id, &action, 10).err(),
        Some(Error::StorageUnavailable)
    );
    assert_eq!(saved(&f, main).revision, 1);
    assert_eq!(saved(&f, main).configuration.selection.fast, None);
    f.db.connection
        .execute_batch("DROP TRIGGER fail_selection;")
        .unwrap();
    let answer = change::apply(&mut f.db, &f.who, id, &action, 11).unwrap();
    assert!(!answer.replayed);
    assert_eq!(saved(&f, main).revision, 2);
    if let Change::ConversationSettings { selection, .. } = &mut action {
        selection.fast = Some(false);
    }
    assert_eq!(
        change::apply(&mut f.db, &f.who, id, &action, 12).err(),
        Some(Error::Conflict)
    );
    if let Change::ConversationSettings {
        revision, provider, ..
    } = &mut action
    {
        *revision = 2;
        *provider = "codex".parse().unwrap();
    }
    assert_eq!(
        change::apply(&mut f.db, &f.who, Uuid::new_v4(), &action, 12).err(),
        Some(Error::InvalidRequest)
    );
    let other = Person {
        owner: "other".into(),
        sender: f.who.sender.clone(),
    };
    assert_eq!(
        change::apply(&mut f.db, &other, Uuid::new_v4(), &action, 12).err(),
        Some(Error::NotAllowed)
    );
}
