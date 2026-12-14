// SPDX-License-Identifier: MPL-2.0
//! One unprivileged guest clock and one durable Bot database. The viewer and
//! the Windows app can both be absent. Provider work never blocks owner RPC.
use crate::{
    Database,
    configuration::Configuration,
    creation::{self, Command, Phase, Step},
    messages::{Person, Publish, Resume},
    person::Definition,
    routines::{Change, clock::Clock},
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

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
        .try_into()
        .unwrap()
}

use crate::{Error, messages::Delivery, person};
use std::process::{Command as Process, Stdio};

fn seed(db: &mut Database, who: &Person, bot: Uuid, workspace: WorkspaceId, at: i64) {
    let folder = std::env::current_dir().unwrap();
    let name = String::from("Cloud Bot");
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
                provider: "grok".parse().unwrap(),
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
}

fn execute(id: Uuid, objective: &str, at: i64) -> io::Result<String> {
    let dir = Path::new("Routines");
    fs::create_dir_all(dir)?;
    let name = format!("{at}-{id}.txt");
    // Persist intent before dispatch. Recovery cannot repeat a charged prompt.
    let mut marker = fs::File::create_new(dir.join(format!(".{id}.started")))?;
    writeln!(marker, "{at}")?;
    marker.sync_all()?;
    let mut child = Process::new("/usr/bin/python3")
        .args(["-IBu", "/run/trial.py", "--routine"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(objective.as_bytes())?;
    let result = child.wait_with_output()?;
    let text = String::from_utf8(result.stdout).map_err(io::Error::other)?;
    if !result.status.success() || text.trim().is_empty() || text.len() > 16384 {
        return Err(io::Error::other("no confirmed reply"));
    }
    let mut file = fs::File::create_new(dir.join(&name))?;
    writeln!(file, "{}", text.trim())?;
    file.sync_all()?;
    fs::File::open(dir)?.sync_all()?;
    Ok(format!("{}\n\nSaved in Routines/{name}", text.trim()))
}

fn call(
    db: &mut Database,
    who: &Person,
    bot: Uuid,
    line: &str,
    metrics: &mut crate::worker::GuestMetrics,
) -> Result<person::Reply, Error> {
    let req: person::Request = serde_json::from_str(line).map_err(|_| Error::InvalidRequest)?;
    if req.owner != who.owner || req.sender != who.sender {
        return Err(Error::Unauthenticated);
    }
    if crate::cloud_requests::metrics_routine(&req.command).is_some() {
        return metrics.answer(db, req, bot);
    }
    if crate::cloud_requests::routine_bot(&req.command) != Some(bot) {
        return Err(Error::Unauthenticated);
    }
    match &req.command {
        person::Command::ClaimRoutineStartup { .. } => {
            return Ok(person::Reply(
                serde_json::json!({"answer":false,"replayed":false}),
            ));
        }
        person::Command::Routine {
            action:
                Change::Create {
                    selection: Some(sel),
                    ..
                }
                | Change::Edit {
                    selection: Some(sel),
                    ..
                },
            ..
        } if sel.effort.is_some()
            || sel.model.as_ref().is_some_and(|model| {
                model.as_str() != "default"
                    && fs::read_to_string("/run/model").ok().as_deref() != Some(model.as_str())
            }) =>
        {
            return Err(Error::InvalidRequest);
        }
        person::Command::Routine {
            action: Change::Access { .. },
            ..
        } => return Err(Error::InvalidRequest),
        person::Command::Routine {
            action: Change::Create { documents, .. },
            ..
        } if !documents.is_empty() => return Err(Error::InvalidRequest),
        _ => {}
    }
    let mut answer = person::handle(db, &Default::default(), &mut Default::default(), req, now())?;
    if let Some(first) = answer.0.pointer_mut("/answer/first_enabled") {
        *first = false.into();
    }
    Ok(answer)
}

fn next(db: &mut Database, who: &Person, bot: Uuid, at: i64) -> Option<Delivery> {
    let mut after = None;
    loop {
        let page = db.routines(who, bot, after, 16).ok()?;
        for row in page.items {
            if let Ok(Some(job)) = db.claim_messages(
                bot,
                row.thread,
                Uuid::new_v4(),
                Uuid::new_v4(),
                Resume::Rebuilt,
                65536,
                at,
            ) {
                return Some(job);
            }
        }
        after = Some(page.next?);
    }
}

pub fn run() {
    let identity = fs::read_to_string("/run/resident").unwrap();
    assert_eq!(identity.len(), 128);
    let id = |i: usize| Uuid::parse_str(&identity[i..i + 32]).unwrap();
    let owner = id(0).to_string();
    let who = Person {
        sender: format!("person:{owner}"),
        owner,
    };
    let bot = id(96);
    let root = std::env::home_dir().unwrap().join(".koru-clock");
    fs::create_dir_all(&root).unwrap();
    let guard = fs::File::open(&root).unwrap();
    guard.try_lock().unwrap();
    let (tx, rx) = mpsc::sync_channel(2);
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if line.len() > 65536 || tx.send(line).is_err() {
                break;
            }
        }
    });
    let revision: u64 = rx.recv().unwrap().parse().unwrap();
    assert!(revision > 0);
    let mut db = Database::open(&root).unwrap();
    db.recover_interrupted_turns().unwrap();
    seed(&mut db, &who, bot, WorkspaceId::from_uuid(id(64)), now());
    assert_eq!(
        db.connection
            .execute(
                "UPDATE bots SET revision=?1 WHERE id=?2 AND owner=?3",
                rusqlite::params![revision, bot.to_string(), who.owner]
            )
            .unwrap(),
        1
    );
    let mut clock = Clock::new();
    let mut metrics = crate::worker::GuestMetrics::new();
    let (done, completed) = mpsc::sync_channel::<(Delivery, Option<String>, u64)>(1);
    let mut running = false;
    let mut stopping = false;
    println!("ready");
    loop {
        if let Ok((job, body, active_ms)) = completed.try_recv() {
            if let Some(body) = body {
                db.publish_reply(
                    &Publish {
                        command: Uuid::new_v5(&job.work[0].id, b"clock answer"),
                        turn: job.turn,
                        body,
                        outputs: vec![],
                        stats: Some(crate::messages::RunStats {
                            active_ms,
                            ..Default::default()
                        }),
                    },
                    now(),
                )
                .unwrap();
            } else {
                db.stop_turn(
                    &who,
                    Uuid::new_v5(&job.turn.id, b"clock failed"),
                    job.turn,
                    now(),
                )
                .unwrap();
            }
            running = false;
            clock.changed();
        }
        let at = now();
        if !stopping
            && clock.poll(&mut db, at, Instant::now()).unwrap()
            && !running
            && let Some(job) = next(&mut db, &who, bot, at)
        {
            db.delivery_accepted(job.turn, job.id).unwrap();
            running = true;
            let sender = done.clone();
            std::thread::spawn(move || {
                let started = Instant::now();
                let mut answers = Vec::new();
                for msg in &job.work {
                    let reply = if job.uncertain || msg.truncated {
                        None
                    } else {
                        execute(msg.id, &msg.content.body, at).ok()
                    };
                    answers.push(reply);
                }
                let result = answers
                    .into_iter()
                    .collect::<Option<Vec<_>>>()
                    .map(|items| items.join("\n"))
                    .filter(|body| body.len() <= 16384);
                let _ = sender.send((job, result, started.elapsed().as_millis() as u64));
            });
        }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(line) if line == "stop?" => {
                stopping = !running;
                println!("{}", if stopping { "idle" } else { "busy" });
            }
            Ok(_) if stopping => println!("busy"),
            Ok(line) => {
                let reply = call(&mut db, &who, bot, &line, &mut metrics);
                if reply.is_ok() {
                    clock.changed();
                }
                println!("{}", serde_json::to_string(&reply).unwrap());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
    }
}
