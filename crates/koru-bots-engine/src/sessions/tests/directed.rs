// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::membership::ProfileWorkspaces;
use rusqlite::params;
use std::path::PathBuf;

pub(super) fn root() -> PathBuf {
    if cfg!(windows) {
        r"C:\synthetic".into()
    } else {
        "/synthetic".into()
    }
}

impl Fixture {
    fn room_in(&self, a: Uuid, b: Uuid) {
        let bot = self.port.bot;
        *self.port.profile.lock().unwrap() = Some(ProfileWorkspaces {
            workspace: b,
            profile: Uuid::new_v4(),
            homes: vec![a, b],
        });
        let mut db = self.port.db.lock().unwrap();
        let c = &db.connection;
        let policy = serde_json::json!({"workspace":b,"destination":b});
        c.execute(
            "UPDATE bots SET access=?1,memory_page=?2",
            params![
                serde_json::to_vec(&policy).unwrap(),
                Uuid::new_v4().to_string()
            ],
        )
        .unwrap();
        c.execute("UPDATE threads SET kind='conversation'", [])
            .unwrap();
        let main = Uuid::new_v4();
        c.execute(
            "INSERT INTO threads(id,bot,kind,title,lifecycle) VALUES (?1,?2,'main','','active')",
            params![main.to_string(), bot.to_string()],
        )
        .unwrap();
        c.execute("INSERT INTO participants(thread,participant,kind) VALUES (?1,'person','person'),(?1,?2,'bot')",params![main.to_string(),bot.to_string()]).unwrap();
        c.execute("INSERT INTO room_floor(thread,owner,workspace_id,lead_bot,updated_at_ms) VALUES (?1,'owner',?2,?3,1)",params![self.thread.to_string(),a.to_string(),bot.to_string()]).unwrap();
        c.execute(
            "INSERT INTO workers VALUES (?1,?2,1,1)",
            params![bot.to_string(), self.port.worker.to_string()],
        )
        .unwrap();
        c.execute("UPDATE messages SET payload=CAST(json_set(CAST(payload AS TEXT),'$.workspace',?1,'$.global_recipients',json_array(?2)) AS BLOB)",params![a.to_string(),bot.to_string()]).unwrap();
        crate::person::tests::switch(&mut db, bot, true);
    }
    fn limited_request(&self, a: Uuid) {
        let mut db = self.port.db.lock().unwrap();
        let proof = self.port.profile.lock().unwrap().clone().unwrap();
        let message = db
            .accept_at(
                &Person {
                    owner: "owner".into(),
                    sender: "person".into(),
                },
                &Envelope {
                    id: Uuid::new_v4(),
                    to: self.port.bot,
                    thread: Some(self.thread),
                    body: "Same room, next request".into(),
                    mentions: vec![],
                    in_reply_to: None,
                    attachments: vec![],
                    references: vec![],
                    deadline_ms: None,
                    reply_to: ReplyTo::Thread,
                },
                None,
                12,
                Some(a),
                Some(&proof),
            )
            .unwrap()
            .answer
            .message;
        // A retained message after its author was removed. No dispatch
        // evidence remains that could grant profile-wide authority.
        db.connection
            .execute(
                "UPDATE messages SET sender=?1 WHERE id=?2",
                params![Uuid::new_v4().to_string(), message.to_string()],
            )
            .unwrap();
    }
    fn run_from(&self, folder: &std::path::Path) {
        let mut start = self.start();
        start.request.working_directory = folder.to_owned();
        let (_, commands) = mpsc::sync_channel(1);
        run::run(
            start,
            self.database.clone(),
            Arc::new(AtomicBool::new(false)),
            commands,
        )
        .unwrap();
    }
}

#[test]
fn nothing_given_with_managed_and_selected_folders_before_and_after_restart() {
    for restart in [true, false] {
        for selected in [true, false] {
            let f = Fixture::new();
            let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
            let wide = if selected {
                root().with_file_name("synthetic-selected")
            } else {
                crate::folders::managed_path(&root(), f.port.bot)
            };
            let limited = crate::folders::limited_path(&root(), f.port.bot, a);
            f.room_in(a, b);
            let private = "only-on-page-in-b";
            f.records.lock().unwrap().page = Some((b, private.to_owned()));
            f.run_from(&wide);
            assert!(f.input(0).to_string().contains("private-home-memory"));
            f.limited_request(a);
            if restart {
                let mut db = f.port.db.lock().unwrap();
                crate::database::compatibility::preflight(&db.connection).unwrap();
                db.recover_interrupted_turns().unwrap();
            }
            f.run_from(&wide);
            f.limited_request(a);
            f.run_from(&wide);
            let records = f.records.lock().unwrap();
            assert_eq!(records.starts, [false, false, true]);
            assert_eq!(
                records.folders,
                [wide.clone(), limited.clone(), limited.clone()]
            );
            assert_eq!(records.files.get(&wide).map(String::as_str), Some(private));
            assert!(!records.files.contains_key(&limited));
            assert!(records.observed.iter().all(Option::is_none));
            for input in &records.inputs[1..] {
                assert!(!input.contains(private));
                assert!(!input.contains("private-home-memory"));
            }
            assert!(records.inputs[1].contains("current role"));
        }
    }
}
