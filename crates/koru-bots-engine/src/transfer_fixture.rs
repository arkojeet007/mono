// SPDX-License-Identifier: MPL-2.0

//! Disposable two-machine qualification only. The host is trusted and serializes
//! both boots. No production reader, authority, or provider credentials here.
use crate::{
    Database,
    configuration::{self, Configuration},
    messages::{Content, Envelope, Message, Person, Publish, ReplyTo, Resume},
    routines::{RecurrenceRule, Routine},
};
use koru_delegate_core::{BotAccess, CapturedBotPolicy, WorkspaceId};
use koru_time_zone::SystemZone;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, BufRead, Read, Write},
    path::Path,
};
use uuid::Uuid;

const BOT: Uuid = Uuid::from_u128(11);
const DUE: i64 = 300_000;
const LIMIT: usize = 8192;
const ACK: &str = "I will remember it.";
const ASK: &str = "What was the word?";
const PREFIX: &str = "Remember this word ";

fn word(text: &str) -> Option<&str> {
    text.strip_prefix(PREFIX)
        .filter(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn who() -> Person {
    Person {
        owner: "fixture".into(),
        sender: "person:fixture".into(),
    }
}

fn policy() -> CapturedBotPolicy {
    let workspace = WorkspaceId::from_uuid(Uuid::from_u128(4));
    CapturedBotPolicy {
        workspace,
        destination: workspace,
        access: BotAccess::Default,
        selected_pages: Default::default(),
        connections: Default::default(),
    }
}

fn json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

// Only a known fixture can cross this bridge. A round trip must also match
// canonical bytes, so unknown nested fields cannot be silently dropped.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    version: u8,
    allocation: Uuid,
    release_hash: String,
    bot: Uuid,
    name: String,
    settings: Configuration,
    thread: Uuid,
    history: [Message; 2],
    routine: Routine,
}

fn expected_settings() -> Configuration {
    let mut c = Configuration {
        provider: "codex".parse().unwrap(),
        selection: Default::default(),
        working_folder: None,
        folder_since_ms: None,
        switched_at_ms: None,
        fresh_session: false,
    };
    c.selection.mode = Some("auto-review".parse().unwrap());
    c
}

impl Package {
    fn digest(&self) -> String {
        blake3::hash(&json(self)).to_hex().to_string()
    }

    fn valid(&self, allocation: Uuid) -> bool {
        let r = &self.routine;
        let [ask, reply] = &self.history;
        let ids = [
            self.bot,
            self.thread,
            r.id,
            r.thread,
            ask.id,
            reply.id,
            allocation,
        ];
        let expected_rule = RecurrenceRule::zoned("*/5 * * * *".parse().unwrap(), "UTC").unwrap();
        let content = |body: &str, responding: bool| Content {
            body: body.into(),
            attachments: vec![],
            deadline_ms: None,
            references: if responding {
                vec![serde_json::json!({"kind":"reply","thread":self.thread})]
            } else {
                vec![]
            },
            in_reply_to: responding.then_some(ask.id),
            reply_to: ReplyTo::Thread,
        };
        self.version == 1
            && self.allocation == allocation
            && self.bot == BOT
            && ids
                .iter()
                .enumerate()
                .all(|(i, id)| !id.is_nil() && !ids[..i].contains(id))
            && blake3::Hash::from_hex(&self.release_hash).is_ok()
            && self.name == "News fixture"
            && json(&self.settings) == json(&expected_settings())
            && ask.sequence == 1
            && ask.created_at_ms == 2
            && ask.sender == who().sender
            && reply.sequence == 2
            && reply.created_at_ms == 4
            && reply.sender == BOT.to_string()
            && ask.kind == "words"
            && reply.kind == "words"
            && word(&ask.content.body).is_some()
            && ask.content == content(&ask.content.body, false)
            && reply.content == content(ACK, true)
            && r.bot == BOT
            && r.name == "Briefing"
            && r.objective == "fetch the latest us news today"
            && r.created_by == Uuid::new_v5(&BOT, b"routine")
            && r.enabled
            && r.next_due_ms == Some(DUE)
            && r.observed_through_ms.is_none()
            && r.revision == 1
            && r.grant_revision == 1
            && r.source_policy_revision == 1
            && r.effective_at_ms == 1
            && r.created_at_ms == 1
            && r.updated_at_ms == 1
            && json(&r.recurrence) == json(&expected_rule)
            && json(&r.access) == json(&policy())
            && json(&r.initial_access) == json(&policy())
            && r.selection.model.is_none()
            && r.selection.effort.is_none()
    }

    fn decode(bytes: &[u8], allocation: Uuid) -> Option<Self> {
        if bytes.len() > LIMIT {
            return None;
        }
        let p: Self = serde_json::from_slice(bytes).ok()?;
        (p.valid(allocation) && json(&p) == bytes).then_some(p)
    }

    fn insert(&self, db: &mut Database, local_folder: &str) -> rusqlite::Result<()> {
        let tx = db.connection.transaction()?;
        let bot = BOT.to_string();
        let mut settings = self.settings.clone();
        settings.working_folder = Some(local_folder.into());
        let access = json(&policy());
        tx.execute(
            "INSERT INTO bots(id,owner,name,settings,access,knowledge_pages,visibility,paused,
            created_at_ms,updated_at_ms,folder_frozen_at_ms)
            VALUES (?1,'fixture',?2,?3,?4,x'5b5d','private',1,1,1,2)",
            params![bot, self.name, json(&settings), access],
        )?;
        let r = &self.routine;
        for (id, kind, title) in [
            (self.thread, "main", ""),
            (r.thread, "routine", r.name.as_str()),
        ] {
            tx.execute(
                "INSERT INTO threads(id,bot,kind,title,lifecycle,created_at_ms,updated_at_ms)
                VALUES (?1,?2,?3,?4,'active',1,1)",
                params![id.to_string(), bot, kind, title],
            )?;
            tx.execute(
                "INSERT INTO participants(thread,participant,kind) VALUES
                (?1,?2,'bot'),(?1,?3,'person')",
                params![id.to_string(), bot, who().sender],
            )?;
            configuration::seed(&tx, BOT, id).expect("seed local choices");
        }
        // Never replay Send. Imported history must not create fresh work.
        for (m, state) in self.history.iter().zip(["accepted", "published"]) {
            tx.execute(
                "INSERT INTO messages(id,thread,sequence,sender,kind,payload,state,accepted_at_ms)
                VALUES (?1,?2,?3,?4,'words',?5,?6,?7)",
                params![
                    m.id.to_string(),
                    self.thread.to_string(),
                    m.sequence,
                    m.sender,
                    json(&m.content),
                    state,
                    m.created_at_ms
                ],
            )?;
        }
        tx.execute("INSERT INTO routines(id,bot,thread,created_by,revision,grant_revision,source_policy_revision,
            name,objective,recurrence,access,initial_access,enabled,effective_at_ms,created_at_ms,
            updated_at_ms,next_due_ms,first_enabled_at_ms)
            VALUES (?1,?2,?3,?4,1,1,1,?5,?6,?7,?8,?8,0,1,1,1,?9,1)",
            params![r.id.to_string(),bot,r.thread.to_string(),r.created_by.to_string(),r.name,r.objective,json(&r.recurrence),access,r.next_due_ms])?;
        tx.commit()
    }
}

fn main_thread(db: &Database) -> Uuid {
    db.connection
        .query_row(
            "SELECT id FROM threads WHERE bot=?1 AND kind='main'",
            [BOT.to_string()],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
        .parse()
        .unwrap()
}

fn snapshot(db: &Database, allocation: Uuid, release_hash: String, held: bool) -> Package {
    let status = db.status().unwrap();
    assert_eq!(
        (
            status.inbox_depth,
            status.running_turns,
            status.queued_turns,
            status.awake_bots
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(status.next_routine_at_ms, (!held).then_some(DUE));
    let thread = main_thread(db);
    let (name,raw,paused): (String,Vec<u8>,bool) = db.connection.query_row(
        "SELECT name,settings,paused FROM bots WHERE id=?1 AND owner='fixture' AND visibility='private'",
        [BOT.to_string()], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
    assert_eq!(paused, held);
    let mut settings: Configuration = serde_json::from_slice(&raw).unwrap();
    let mut page = db.routines(&who(), BOT, None, 2).unwrap();
    assert_eq!(page.items.len(), 1);
    let mut routine = page.items.pop().unwrap();
    for id in [thread, routine.thread] {
        assert!(
            json(
                &configuration::conversation(&db.connection, BOT, id)
                    .unwrap()
                    .configuration
            ) == json(&settings)
        );
    }
    settings.working_folder = None;
    assert_ne!(routine.enabled, held);
    routine.enabled = true; // compare intent independently of the staging hold
    let history = db
        .read_messages(&who(), thread, 0)
        .unwrap()
        .try_into()
        .ok()
        .expect("one exchange");
    let package = Package {
        version: 1,
        allocation,
        release_hash,
        bot: BOT,
        name,
        settings,
        thread,
        history,
        routine,
    };
    assert!(package.valid(allocation), "unexpected fixture projection");
    package
}

fn send(db: &mut Database, thread: Uuid, body: &str, now: i64) {
    db.accept_message(
        &who(),
        &Envelope {
            mentions: vec![],
            id: Uuid::new_v4(),
            to: BOT,
            thread: Some(thread),
            in_reply_to: None,
            body: body.into(),
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: ReplyTo::Thread,
        },
        now,
    )
    .unwrap();
}

fn answer(db: &mut Database, thread: Uuid, previous: Option<&[Message; 2]>, now: i64) {
    let delivery = db
        .claim_messages(
            BOT,
            thread,
            Uuid::new_v4(),
            Uuid::new_v4(),
            Resume::Rebuilt,
            64 * 1024,
            now,
        )
        .unwrap()
        .expect("one runnable message");
    assert_eq!(delivery.work.len(), 1);
    let body = if let Some(history) = previous {
        assert_eq!(delivery.context.len(), 2);
        for (actual, expected) in delivery.context.iter().zip(history) {
            assert!(actual.id == expected.id && actual.content == expected.content);
        }
        assert!(delivery.work[0].content.body == ASK);
        word(&delivery.context[0].content.body).unwrap().into()
    } else if thread == main_thread(db) {
        ACK.into()
    } else {
        "Offline Routine check complete.".into()
    };
    db.delivery_accepted(delivery.turn, delivery.id).unwrap();
    let reply = db
        .publish_reply(
            &Publish {
                command: Uuid::new_v4(),
                turn: delivery.turn,
                body,
                outputs: vec![],
                stats: None,
            },
            now + 1,
        )
        .unwrap();
    assert_eq!(reply.answer.answered, 1);
}

fn switch(db: &mut Database, p: &Package, activate: bool) -> rusqlite::Result<()> {
    let tx = db.connection.transaction()?;
    let bots = tx.execute(
        "UPDATE bots SET paused=?1 WHERE id=?2 AND paused=?3 AND owner='fixture'",
        params![!activate, BOT.to_string(), activate],
    )?;
    let routines = tx.execute(
        "UPDATE routines SET enabled=?1 WHERE id=?2 AND bot=?3 AND enabled=?4 AND next_due_ms=?5",
        params![
            activate,
            p.routine.id.to_string(),
            BOT.to_string(),
            !activate,
            DUE
        ],
    )?;
    if (bots, routines) != (1, 1) {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    tx.commit()
}

fn tick(db: &mut Database, expected: i64) {
    db.evaluate_routines(DUE, &SystemZone::utc(), None).unwrap();
    let count: i64 = db
        .connection
        .query_row("SELECT count(*) FROM routine_occurrences", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, expected);
}

fn line() -> String {
    let mut s = String::new();
    io::stdin().lock().take(128).read_line(&mut s).unwrap();
    assert!(s.len() < 128);
    s.trim_end().into()
}

/// Called only by the new-root synthetic creation example.
pub fn source(mut db: Database, root: &Path, bot: Uuid) {
    assert_eq!(bot, BOT);
    let allocation = line().parse().unwrap();
    let release = Uuid::new_v4();
    let hash = blake3::hash(release.as_bytes()).to_hex().to_string();
    let thread = main_thread(&db);
    let challenge = format!("{PREFIX}{:.8}", Uuid::new_v4().simple().to_string());
    send(&mut db, thread, &challenge, 2);
    answer(&mut db, thread, None, 3);
    let p = snapshot(&db, allocation, hash.clone(), false);
    assert!(json(&p).len() <= LIMIT);
    println!("{}", serde_json::to_string(&p).unwrap());
    io::stdout().flush().unwrap();
    assert!(
        line() == p.digest(),
        "destination did not confirm this package"
    );
    assert_eq!(
        snapshot(&db, allocation, hash.clone(), false).digest(),
        p.digest()
    );
    // Preserve the synthetic challenge before pausing. The file alone cannot
    // authorize a release. The launcher deliberately ends this process here,
    // dropping the first response and exercising recovery from a new process.
    let mut pending = fs::File::create_new(root.join("fixture-intent")).unwrap();
    pending
        .write_all(&json(&(allocation, release, p.digest())))
        .unwrap();
    pending.sync_all().unwrap();
    switch(&mut db, &p, false).unwrap();
}

/// Replay only the exact staged response from a paused synthetic root.
pub fn recover(root: &Path, bot: Uuid) {
    assert_eq!(bot, BOT);
    assert_eq!(
        fs::read_to_string(root.join("routine-recovery-fixture")).unwrap(),
        BOT.to_string()
    );
    assert!(root.join("bots/engine.db").is_file());
    let mut intent = Vec::new();
    fs::File::open(root.join("fixture-intent"))
        .unwrap()
        .take(257)
        .read_to_end(&mut intent)
        .unwrap();
    assert!(intent.len() <= 256);
    let (allocation, release, digest): (Uuid, Uuid, String) =
        serde_json::from_slice(&intent).unwrap();
    assert!(digest == line(), "different staging response");
    let hash = blake3::hash(release.as_bytes()).to_hex().to_string();
    let mut db = Database::open(root).unwrap();
    assert_eq!(snapshot(&db, allocation, hash, true).digest(), digest);
    // The source cannot queue the same due time even after restart. Check
    // the paused state above before the first simulated clock evaluation.
    tick(&mut db, 0);
    println!("{release}");
}

pub fn guest(stage: &str, root: &Path, bot: Uuid) {
    assert_eq!(bot, BOT);
    assert_eq!(root, Path::new("/data/proof"));
    let allocation = fs::read_to_string("/etc/allocation")
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let bytes = fs::read("/etc/offer").unwrap();
    let p = Package::decode(&bytes, allocation).expect("invalid fixture");
    let marker = root.join("transfer-digest");
    if stage == "stage" {
        fs::create_dir(root).unwrap();
        fs::create_dir(root.join("work")).unwrap();
        fs::write(root.join("routine-recovery-fixture"), bot.to_string()).unwrap();
        p.insert(&mut Database::open(root).unwrap(), "/data/proof/work")
            .unwrap();
        fs::write(&marker, p.digest()).unwrap();
    }
    assert_eq!(fs::read_to_string(marker).unwrap(), p.digest());
    let mut db = Database::open(root).unwrap();
    tick(&mut db, 0);
    assert_eq!(
        snapshot(&db, allocation, p.release_hash.clone(), true).digest(),
        p.digest()
    );
    if stage == "stage" {
        println!("KORU_STAGED {}", p.digest());
        return;
    }
    assert_eq!(stage, "adopt");
    let release: Uuid = fs::read_to_string("/etc/release")
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    adopt(&mut db, &p, release).unwrap();
    drop(db);
    let mut db = Database::open(root).unwrap();
    assert!(adopt(&mut db, &p, release).is_err());
    assert_eq!(
        snapshot(&db, allocation, p.release_hash.clone(), false).digest(),
        p.digest()
    );
    send(&mut db, p.thread, ASK, 5);
    answer(&mut db, p.thread, Some(&p.history), 6);
    let history = db.read_messages(&who(), p.thread, 0).unwrap();
    assert_eq!(history.len(), 4);
    assert!(Some(history[3].content.body.as_str()) == word(&history[0].content.body));
    tick(&mut db, 1);
    drop(db);
    let mut db = Database::open(root).unwrap();
    tick(&mut db, 1);
    assert_eq!(db.status().unwrap().inbox_depth, 1);
    answer(&mut db, p.routine.thread, None, DUE + 1);
    assert_eq!(db.status().unwrap().inbox_depth, 0);
    let answered:i64 = db.connection.query_row(
        "SELECT count(*) FROM routine_occurrences WHERE state='answered' AND routine=?1 AND occurrence_ms=?2",
        params![p.routine.id.to_string(),DUE],|r|r.get(0)).unwrap();
    assert_eq!(answered, 1);
    println!("KORU_ADOPTED {}", p.digest());
}

pub fn verify(root: &Path, bot: Uuid) {
    assert_eq!(bot, BOT);
    assert_eq!(root, Path::new("/data/proof"));
    let allocation = fs::read_to_string("/etc/allocation")
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let p = Package::decode(&fs::read("/etc/offer").unwrap(), allocation).unwrap();
    let db = Database::open(root).unwrap();
    assert_eq!(main_thread(&db), p.thread);
    let history = db.read_messages(&who(), p.thread, 0).unwrap();
    assert_eq!(history.len(), 5);
    assert_eq!(history[4].kind, "thread_reference");
    assert!(history[..2] == p.history && history[2].content.body == ASK);
    let response = &history[3];
    assert_eq!(response.sender, BOT.to_string());
    assert_eq!(response.content.in_reply_to, Some(history[2].id));
    assert!(Some(response.content.body.as_str()) == word(&history[0].content.body));
    let status = db.status().unwrap();
    assert_eq!(
        (
            status.inbox_depth,
            status.awake_bots,
            status.next_routine_at_ms
        ),
        (0, 0, Some(2 * DUE))
    );
    let runs = db
        .routine(&who(), BOT, p.routine.id, None, 2)
        .unwrap()
        .occurrences;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].state, "answered");
    assert_eq!(runs[0].occurrence_ms, DUE);
    assert_eq!(runs[0].card, Some(history[4].id));
    println!(
        "KORU_CONTINUED {} messages=4 routine_answers=1 word={}",
        p.digest(),
        response.content.body
    );
}

fn adopt(db: &mut Database, p: &Package, release: Uuid) -> rusqlite::Result<()> {
    if blake3::hash(release.as_bytes()).to_hex().as_str() != p.release_hash {
        return Err(rusqlite::Error::InvalidQuery);
    }
    switch(db, p, true)
}

#[cfg(test)]
mod tests;
