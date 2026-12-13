// SPDX-License-Identifier: MPL-2.0

//! Opt-in two-boot proof of native Bot creation and Routine receipt recovery.
//! No network, provider, scheduler or real identity. Only synthetic roots.
use koru_bots_engine::{
    Database,
    configuration::Configuration,
    creation::{self, Command, Phase, Step},
    messages::Person,
    person::Definition,
    routines::{self, Change},
};
use koru_delegate_core::{BotAccess, CapturedBotPolicy, WorkspaceId};
use koru_recurrence::RecurrenceRule;
use std::{fs, path::Path};
use uuid::Uuid;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [stage, path, id] = args.as_slice() else {
        panic!("expected create|resume <absolute-test-root> <bot-uuid>");
    };
    let bot: Uuid = id.parse().unwrap();
    assert!(!bot.is_nil());
    let root = Path::new(path);
    assert!(root.is_absolute());
    #[cfg(feature = "guest-qualification")]
    if stage == "recover" {
        koru_bots_engine::transfer_fixture::recover(root, bot);
        return;
    }
    #[cfg(feature = "guest-qualification")]
    if stage == "verify" {
        koru_bots_engine::transfer_fixture::verify(root, bot);
        return;
    }
    #[cfg(feature = "guest-qualification")]
    if matches!(stage.as_str(), "stage" | "adopt") {
        koru_bots_engine::transfer_fixture::guest(stage, root, bot);
        return;
    }
    let marker = root.join("routine-recovery-fixture");
    let resume = match stage.as_str() {
        "create" | "offer" if stage == "create" || cfg!(feature = "guest-qualification") => {
            fs::create_dir(root).expect("new isolated root");
            fs::write(&marker, bot.to_string()).unwrap();
            fs::create_dir(root.join("work")).unwrap();
            false
        }
        "resume" => {
            assert_eq!(fs::read_to_string(&marker).unwrap(), bot.to_string());
            assert!(root.join("bots/engine.db").is_file());
            true
        }
        _ => panic!("expected create or resume"),
    };
    let who = Person {
        owner: "fixture".into(),
        sender: "person:fixture".into(),
    };
    let mut db = Database::open(root).unwrap();
    let request = Uuid::new_v5(&bot, b"create");
    let workspace = if stage == "offer" {
        WorkspaceId::from_uuid(Uuid::from_u128(4))
    } else {
        WorkspaceId::from_uuid(Uuid::new_v5(&bot, b"workspace"))
    };
    let mut configuration = Configuration {
        provider: "codex".parse().unwrap(),
        selection: Default::default(),
        working_folder: None,
        folder_since_ms: None,
        switched_at_ms: None,
        fresh_session: false,
    };
    configuration.selection.mode = Some("auto-review".parse().unwrap());
    let definition = Definition {
        name: "News fixture".into(),
        avatar: None,
        configuration,
        access: CapturedBotPolicy {
            workspace,
            destination: workspace,
            access: BotAccess::Default,
            selected_pages: Default::default(),
            connections: Default::default(),
        },
        role: None,
        knowledge: vec![],
        memory: None,
    };
    let mut call = |command| {
        let creation::Reply::Record(Some(record)) = creation::handle(
            &mut db,
            creation::Request {
                owner: who.owner.clone(),
                sender: who.sender.clone(),
                command,
            },
            1,
        )
        .unwrap() else {
            panic!("missing creation record")
        };
        record
    };
    let mut record = call(Command::Begin {
        request,
        bot,
        definition,
        authored: None,
        seed: None,
        source_hash: blake3::hash(b"news-recovery-fixture").to_hex().to_string(),
    });
    if !resume {
        for step in [
            Step::StartFolder,
            Step::FolderReady {
                binding: root.join("work").to_str().unwrap().into(),
            },
            Step::Complete,
        ] {
            record = call(Command::Advance {
                request,
                revision: record.revision,
                step,
            });
        }
    }
    assert_eq!(record.phase, Phase::Completed);
    assert_eq!(record.bot, bot);
    let action = Change::Create {
        bot,
        expected_bot_revision: 1,
        name: "Briefing".into(),
        objective: "fetch the latest us news today".into(),
        recurrence: RecurrenceRule::zoned("*/5 * * * *".parse().unwrap(), "UTC").unwrap(),
        documents: vec![],
        selection: None,
    };
    let receipt =
        routines::change(&mut db, &who, Uuid::new_v5(&bot, b"routine"), &action, 1).unwrap();
    assert_eq!(receipt.replayed, resume);
    let page = db.routines(&who, bot, None, 2).unwrap();
    assert_eq!(page.items.len(), 1);
    let row = &page.items[0];
    assert_eq!(row.id, receipt.answer.routine.id);
    assert!(row.enabled);
    assert_eq!(row.next_due_ms, Some(300_000));
    assert_eq!(db.status().unwrap().next_routine_at_ms, Some(300_000));
    #[cfg(feature = "guest-qualification")]
    if stage == "offer" {
        koru_bots_engine::transfer_fixture::source(db, root, bot);
        return;
    }
    if resume {
        let pause = Change::Enable {
            bot,
            routine: row.id,
            revision: row.revision,
            enabled: false,
        };
        let command = Uuid::new_v5(&bot, b"pause");
        let paused = routines::change(&mut db, &who, command, &pause, 2).unwrap();
        assert!(!paused.answer.routine.enabled);
        assert!(
            routines::change(&mut db, &who, command, &pause, 3)
                .unwrap()
                .replayed
        );
        drop(db);
        let mut db = Database::open(root).unwrap();
        // A late retry of setup after pause must return its original receipt
        // without recreating the Routine or setting another deadline.
        let replay =
            routines::change(&mut db, &who, Uuid::new_v5(&bot, b"routine"), &action, 4).unwrap();
        assert!(replay.replayed);
        let after = db.routines(&who, bot, None, 2).unwrap();
        assert_eq!(after.items.len(), 1);
        assert_eq!(after.items[0].id, row.id);
        assert!(!after.items[0].enabled);
        assert!(db.status().unwrap().next_routine_at_ms.is_none());
        println!("KORU_ROUTINE_RECOVERED_AND_PAUSED");
    } else {
        println!("KORU_ROUTINE_CREATED");
    }
}
