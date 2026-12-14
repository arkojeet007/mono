// SPDX-License-Identifier: MPL-2.0

//! Offline clock qualification on a dedicated Firecracker disk. No provider,
//! desktop data, management API or launch policy is available on this path.
use crate::{
    Database,
    configuration::Configuration,
    creation::{self, Command, Phase, Step},
    messages::{Person, Publish, Resume},
    person::Definition,
    routines::{self, Change, RecurrenceRule, clock::Clock},
};
use koru_delegate_core::{BotAccess, CapturedBotPolicy, WorkspaceId};
use std::{
    fs,
    io::{self, BufRead, Write},
    path::Path,
    sync::mpsc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

#[cfg(test)]
mod tests;

const ROOT: &str = "/data/resident";
const BOTS: usize = 3;
const PER_BOT: usize = 2;

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
        .try_into()
        .unwrap()
}

fn seed(
    db: &mut Database,
    who: &Person,
    computer: Uuid,
    at: i64,
    prepare: impl Fn(&Path),
) -> Vec<(Uuid, Uuid)> {
    let workspace = WorkspaceId::from_uuid(Uuid::new_v5(&computer, b"workspace"));
    let mut threads = Vec::new();
    for i in 1..=BOTS {
        let name = format!("Offline Bot {i}");
        let bot = Uuid::new_v5(&computer, name.as_bytes());
        let folder = Path::new(ROOT).join(bot.simple().to_string());
        prepare(&folder);
        let request = Uuid::new_v5(&bot, b"create");
        let mut call = |command| {
            let creation::Reply::Record(Some(record)) = creation::handle(
                db,
                creation::Request {
                    owner: who.owner.clone(),
                    sender: who.sender.clone(),
                    command,
                },
                at,
            )
            .unwrap() else {
                panic!("missing creation receipt")
            };
            record
        };
        let mut record = call(Command::Begin {
            request,
            bot,
            source_hash: blake3::hash(name.as_bytes()).to_hex().to_string(),
            authored: None,
            seed: None,
            definition: Definition {
                name,
                avatar: None,
                role: None,
                knowledge: vec![],
                memory: None,
                configuration: Configuration {
                    provider: "codex".parse().unwrap(),
                    selection: Default::default(),
                    working_folder: None,
                    folder_since_ms: None,
                    switched_at_ms: None,
                    fresh_session: false,
                },
                access: CapturedBotPolicy {
                    workspace,
                    destination: workspace,
                    access: BotAccess::Default,
                    selected_pages: Default::default(),
                    connections: Default::default(),
                },
            },
        });
        while record.phase != Phase::Completed {
            let step = match record.phase {
                Phase::Intent => Step::StartFolder,
                Phase::FolderPending => Step::FolderReady {
                    binding: folder.to_str().unwrap().into(),
                },
                Phase::Ready => Step::Complete,
                _ => panic!("unexpected offline Bot creation phase"),
            };
            record = call(Command::Advance {
                request,
                revision: record.revision,
                step,
            });
        }
        assert_eq!(record.phase, Phase::Completed);
        assert_eq!(record.bot, bot);
        for j in 1..=PER_BOT {
            let name = format!("Clock check {i}.{j}");
            let command = Uuid::new_v5(&bot, name.as_bytes());
            let receipt = routines::change(
                db,
                who,
                command,
                &Change::Create {
                    bot,
                    expected_bot_revision: 1,
                    name,
                    objective: "Record an offline clock check".into(),
                    recurrence: RecurrenceRule::zoned("* * * * *".parse().unwrap(), "UTC").unwrap(),
                    documents: vec![],
                    selection: None,
                },
                at,
            )
            .unwrap();
            threads.push((bot, receipt.answer.routine.thread));
        }
        let page = db.routines(who, bot, None, 3).unwrap();
        assert_eq!(page.items.len(), PER_BOT);
        assert!(
            page.items
                .iter()
                .all(|row| row.enabled && threads.contains(&(bot, row.thread)))
        );
    }
    threads
}

fn answer(db: &mut Database, threads: &[(Uuid, Uuid)], at: i64) {
    for &(bot, thread) in threads {
        let Some(job) = db
            .claim_messages(
                bot,
                thread,
                Uuid::new_v4(),
                Uuid::new_v4(),
                Resume::Rebuilt,
                64 * 1024,
                at,
            )
            .unwrap()
        else {
            continue;
        };
        assert_eq!(job.work.len(), 1);
        db.delivery_accepted(job.turn, job.id).unwrap();
        let receipt = db
            .publish_reply(
                &Publish {
                    command: Uuid::new_v5(&job.work[0].id, b"offline answer"),
                    turn: job.turn,
                    body: format!("Offline clock check completed at {at} UTC ms."),
                    outputs: vec![],
                    stats: None,
                },
                at,
            )
            .unwrap();
        assert_eq!(receipt.answer.answered, 1);
    }
}

#[derive(Debug, PartialEq)]
struct Evidence {
    answered: i64,
    missed: i64,
    pending: i64,
    duplicates: i64,
    latest: i64,
    rounds: i64,
    incomplete: i64,
}

fn evidence(db: &Database, started: i64, at: i64) -> Evidence {
    // A completed occurrence needs both its own reply and a published card
    // in that Bot's main conversation. Count even entirely absent minutes.
    let expected = at / 60_000 - started / 60_000;
    db.connection.query_row(
        "WITH verified AS (
           SELECT o.occurrence_ms AS due,o.routine,r.bot,o.state,
             o.state='answered' AND a.id IS NOT NULL AND c.id IS NOT NULL AS ok
           FROM routine_occurrences o JOIN routines r ON r.id=o.routine
           JOIN threads t ON t.bot=r.bot AND t.kind='main'
           LEFT JOIN messages a ON a.id=o.reply AND a.thread=r.thread AND a.state='published'
                AND a.sender=r.bot AND json_extract(CAST(a.payload AS TEXT),'$.in_reply_to')=o.message
           LEFT JOIN messages c ON c.id=o.card AND c.thread=t.id AND c.kind='thread_reference'
                AND c.state='published' AND c.sender=r.bot
                AND json_extract(CAST(c.payload AS TEXT),'$.references[0].occurrence')=o.id
                AND json_extract(CAST(c.payload AS TEXT),'$.references[0].reply')=o.reply
                AND json_extract(CAST(c.payload AS TEXT),'$.references[0].thread')=r.thread
           WHERE o.manual=0
         ), complete AS (
           SELECT due FROM verified WHERE due>?1 AND due<=?2 AND due%60000=0 GROUP BY due
           HAVING count(*)=?3 AND sum(ok)=?3 AND count(DISTINCT routine)=?3 AND count(DISTINCT bot)=?4
         )
         SELECT count(*) FILTER(WHERE ok), count(*) FILTER(WHERE state='missed'),
                count(*) FILTER(WHERE NOT ok AND state<>'missed'),
                count(*)-count(DISTINCT routine || ':' || due),coalesce(max(due),0),
                (SELECT count(*) FROM complete) FROM verified",
        rusqlite::params![started,at,BOTS*PER_BOT,BOTS],|row|{
            let rounds=row.get::<_,i64>(5)?;
            Ok(Evidence{answered:row.get(0)?,missed:row.get(1)?,pending:row.get(2)?,
                duplicates:row.get(3)?,latest:row.get(4)?,rounds,incomplete:expected-rounds})
        }).unwrap()
}

fn report(db: &Database, boot: Uuid, computer: Uuid, started: i64, at: i64) {
    let Evidence {
        answered,
        missed,
        pending,
        duplicates,
        latest,
        rounds,
        incomplete,
    } = evidence(db, started, at);
    let next = db.status().unwrap().next_routine_at_ms.unwrap();
    println!(
        "M1_STATUS computer={computer} boot={boot} started={started} now={at} bots={BOTS} routines={} answered={answered} missed={missed} pending={pending} duplicates={duplicates} rounds={rounds} incomplete={incomplete} latest={latest} next={next}",
        BOTS * PER_BOT
    );
    io::stdout().flush().unwrap();
}

fn tick(
    db: &mut Database,
    clock: &mut Clock,
    threads: &[(Uuid, Uuid)],
    at: i64,
    instant: Instant,
) -> bool {
    if !clock.poll(db, at, instant).unwrap() {
        return false;
    }
    answer(db, threads, at);
    // A second wall-clock read could enqueue a new minute without claiming
    // its work. Reconcile this exact tick and let the next poll advance.
    clock.changed();
    clock.poll(db, at, instant).unwrap();
    true
}

/// Accessible only to the opt-in Linux example. The ordinary guest remains held.
pub fn run() {
    assert_eq!(
        fs::read_to_string("/etc/koru-retirement-fixture").unwrap(),
        "offline\n"
    );
    assert_eq!(
        fs::read_to_string("/proc/self/cgroup").unwrap(),
        "0::/fixture/trusted\n"
    );
    assert!(
        fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .any(|l| l.starts_with("Uid:") && l.split_whitespace().skip(1).all(|id| id == "10001"))
    );
    let computer: Uuid = fs::read_to_string("/etc/koru-resident")
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let boot: Uuid = fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(!computer.is_nil());
    let root = Path::new(ROOT);
    let lock = fs::File::open("/data").unwrap();
    lock.try_lock().unwrap();
    if !root.exists() {
        fs::create_dir(root).unwrap();
        fs::write(root.join("offline-computer"), computer.to_string()).unwrap();
    }
    assert_eq!(
        fs::read_to_string(root.join("offline-computer")).unwrap(),
        computer.to_string()
    );
    let mut db = Database::open(root).unwrap();
    db.recover_interrupted_turns().unwrap();
    let started = now();
    let who = Person {
        owner: "fixture".into(),
        sender: "person:fixture".into(),
    };
    let threads = seed(&mut db, &who, computer, started, |folder| {
        fs::create_dir_all(folder).unwrap()
    });
    let mut clock = Clock::new();
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if matches!(line.as_str(), "status" | "stop") && sender.send(line).is_err() {
                break;
            }
        }
    });
    let mut show = true;
    loop {
        let at = now();
        if tick(&mut db, &mut clock, &threads, at, Instant::now()) || show {
            report(&db, boot, computer, started, at);
        }
        show = match receiver.recv_timeout(Duration::from_millis(250)) {
            Ok(cmd) if cmd == "stop" => break,
            Ok(_) => true,
            Err(mpsc::RecvTimeoutError::Timeout) => false,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
    }
    drop(db);
    println!("M1_ENGINE_STOPPED");
}
