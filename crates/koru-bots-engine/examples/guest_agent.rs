// SPDX-License-Identifier: MPL-2.0
//! Linux shell qualification with synthetic workspace authority. Only the
//! isolated --resident mode runs a Routine clock. Other modes hold it.
#[cfg(target_os = "linux")]
#[path = "guest_agent/chat.rs"]
mod chat;
#[cfg(target_os = "linux")]
#[path = "guest_agent/connected.rs"]
mod connected;
#[cfg(not(target_os = "linux"))]
fn main() {
    panic!("requires the isolated Linux qualification guest")
}
#[cfg(target_os = "linux")]
fn main() {
    if std::env::args().skip(1).collect::<Vec<_>>() == ["--resident"] {
        koru_bots_engine::resident_fixture::run();
        return;
    }
    if std::env::args().skip(1).collect::<Vec<_>>() == ["--computer"] {
        koru_bots_engine::cloud_clock::run();
        return;
    }
    guest::run()
}

#[cfg(target_os = "linux")]
mod guest {
    use koru_agent_worker::{
        Role,
        machine::RestartBudget,
        supervisor::{self, LaunchPlan, WorkerSpec},
    };
    use koru_bots_engine::{
        bot_worker,
        worker::{self, Bootstrap, Command, Reply},
    };
    use koru_session_protocol::{DelegationLaunch, LaunchSelection, McpToolAllowlist};
    use koru_session_runtime::providers::{
        ManagedProviderFactory, ManagedProviderRequest, ProviderDiagnostic, RestrictedCodex,
    };
    use std::{
        env, fs,
        path::{Path, PathBuf},
        process, thread,
        time::{Duration, Instant},
    };
    use uuid::Uuid;

    const RUN: &str = "/run/qualification";
    const ROOT: &str = "/data/proof";
    fn group(id: Uuid) -> PathBuf {
        PathBuf::from(format!("/sys/fs/cgroup/fixture/providers-{}", id.simple()))
    }
    fn wait(stage: &str, mut check: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(12);
        while !check() {
            assert!(Instant::now() < end, "guest timeout at {stage}");
            thread::sleep(Duration::from_millis(20));
        }
    }
    fn request() -> ManagedProviderRequest {
        ManagedProviderRequest {
            provider: "codex".parse().unwrap(),
            executable: RestrictedCodex::EXECUTABLE.into(),
            working_directory: RestrictedCodex::WORKING_DIRECTORY.into(),
            delegation: Some(DelegationLaunch {
                model: None,
                mcp_endpoint: "http://127.0.0.1:4000/mcp".parse().unwrap(),
                credential: Some("fake-credential".parse().unwrap()),
                tools: McpToolAllowlist::new(
                    ["create_document", "read_document"]
                        .into_iter()
                        .map(|s| s.parse().unwrap()),
                )
                .unwrap(),
                resume: None,
                children_allowed: false,
            }),
            selection: Some(LaunchSelection {
                mode: Some("auto-review".parse().unwrap()),
                ..Default::default()
            }),
            mcp_servers: vec![],
            questions: false,
            account: None,
        }
    }

    fn probe(id: Uuid) {
        let run = Path::new(RUN);
        // A held worker registers and heartbeats without launching Codex.
        // The selected ACP binary is probed separately in the same guest.
        if run.join("held").exists() {
            fs::write(run.join(id.to_string()), "held").unwrap();
            return;
        }
        let factory = RestrictedCodex::new(*id.as_bytes(), "0.166.0".parse().unwrap()).unwrap();
        if run.join("chat").exists() {
            let outcome = super::chat::run(factory, request());
            assert!(empty(id));
            fs::write(run.join(id.to_string()), outcome).unwrap();
            return;
        }
        let factory = factory.with_deadline(Instant::now() + Duration::from_secs(10));
        if run.join("pinned").exists() {
            let result = factory.verify_startup(request());
            if let Err(e) = &result {
                assert!(e.ended_by_force() && e.diagnostic == ProviderDiagnostic::Timeout);
            }
            assert!(empty(id));
            fs::write(
                run.join(id.to_string()),
                if result.is_ok() { "graceful" } else { "forced" },
            )
            .unwrap();
        } else if run.join("crash").exists() {
            drop(factory.create(request()).unwrap());
            assert!(empty(id));
            fs::write(run.join(id.to_string()), "replacement").unwrap();
        } else {
            // Exit without destructors while the provider handshake is blocked.
            thread::spawn(move || {
                wait("crash signal", || Path::new(RUN).join("crash").exists());
                assert!(!empty(id));
                fs::write(Path::new(RUN).join(id.to_string()), "crashing").unwrap();
                process::exit(91);
            });
            let _ = factory.verify_startup(request());
            process::exit(92);
        }
    }

    fn empty(id: Uuid) -> bool {
        let events = fs::read_to_string(group(id).join("cgroup.events")).unwrap();
        match events.lines().find_map(|s| s.strip_prefix("populated ")) {
            Some("0") => true,
            Some("1") => false,
            _ => panic!("missing occupancy"),
        }
    }

    fn signal(pid: u32, action: &str) {
        assert!(pid > 1);
        assert!(
            process::Command::new("/bin/kill")
                .arg(action)
                .arg(pid.to_string())
                .status()
                .unwrap()
                .success()
        );
    }

    fn engine(args: Vec<String>) -> ! {
        assert!(args.is_empty());
        worker::run_offline_guest().unwrap();
        process::exit(0)
    }
    fn bot(args: Vec<String>) -> ! {
        let [flag, id] = args.as_slice() else {
            process::exit(2)
        };
        assert_eq!(flag, "--bot");
        bot_worker::run_offline_probe(id.parse().unwrap(), probe).unwrap();
        process::exit(0)
    }

    pub fn run() {
        assert_eq!(
            fs::read_to_string("/etc/koru-retirement-fixture").unwrap(),
            "offline\n"
        );
        assert_eq!(
            fs::read_to_string("/proc/self/cgroup").unwrap(),
            "0::/fixture/trusted\n"
        );
        #[cfg(feature = "provider-runtime")]
        if Path::new("/etc/koru-acp-probe").is_file() {
            use koru_session_profiles::{MANAGED_PROVIDER_REGISTRATIONS, coding_agents};
            let args: Vec<_> = env::args().skip(1).collect();
            match args.as_slice() {
                [flag] if flag == "--providers" => {
                    for (_, profile) in coding_agents() {
                        let kind = profile.label.agent_key().unwrap();
                        let status = if kind == "codex" {
                            "connect-check-separate"
                        } else if !MANAGED_PROVIDER_REGISTRATIONS
                            .iter()
                            .any(|p| p.kind == kind)
                        {
                            "terminal-only"
                        } else if koru_session_runtime::providers::guest_acp_version(kind).is_some()
                        {
                            "probe-pending"
                        } else {
                            "missing-qualified-image"
                        };
                        println!("KORU_PROVIDER kind={kind} status={status}");
                    }
                }
                [flag, kind]
                    if flag == "--session-acp"
                        && matches!(kind.as_str(), "opencode" | "grok" | "antigravity") =>
                {
                    use koru_session_runtime::providers::{GuestSession, probe_guest_session};
                    let id = Uuid::new_v4();
                    let result = probe_guest_session(kind, *id.as_bytes());
                    assert!(!group(id).try_exists().unwrap());
                    match result {
                        Ok((peak, state)) => {
                            let outcome = match state {
                                GuestSession::Created => "created",
                                GuestSession::SignInRequired => "sign-in-required",
                                GuestSession::Refused => "refused",
                            };
                            let peak = peak
                                .map(|n| n.to_string())
                                .unwrap_or_else(|| "unavailable".into());
                            println!(
                                "KORU_SESSION kind={kind} outcome={outcome} empty=yes prompts=0 peak_bytes={peak}"
                            );
                        }
                        Err(error) => println!(
                            "KORU_SESSION kind={kind} outcome=failed empty=yes prompts=0 stage={:?} diagnostic={:?}",
                            error.stage, error.diagnostic
                        ),
                    }
                }
                [flag, kind]
                    if flag == "--probe-acp"
                        && koru_session_runtime::providers::guest_acp_version(kind).is_some() =>
                {
                    let id = Uuid::new_v4();
                    let probe =
                        koru_session_runtime::providers::probe_guest_acp(kind, *id.as_bytes());
                    assert!(!group(id).try_exists().unwrap());
                    if let Err(error) = probe {
                        println!(
                            "KORU_ACP kind={kind} initialize=refused empty=yes prompts=0 stage={:?} diagnostic={:?}",
                            error.stage, error.diagnostic
                        );
                        return;
                    }
                    let peak = probe
                        .unwrap()
                        .map(|n| n.to_string())
                        .unwrap_or_else(|| "unavailable".into());
                    println!(
                        "KORU_ACP kind={kind} initialize=ok empty=yes prompts=0 peak_bytes={peak}"
                    );
                }
                _ => panic!("invalid offline provider probe"),
            }
            return;
        }
        koru_agent_worker::dispatch(
            env::args(),
            &[
                Role {
                    name: "bots",
                    run: engine,
                },
                Role {
                    name: "bot-probe",
                    run: bot,
                },
            ],
        );
        let run = Path::new(RUN);
        let held = run.join("held").exists();
        let pinned = run.join("pinned").exists();
        let chat = run.join("chat").exists();
        assert_eq!(
            env::args().skip(1).collect::<Vec<_>>(),
            [if held {
                assert!(!chat && !pinned);
                "--held"
            } else if chat {
                "--chat"
            } else if pinned {
                "--pinned"
            } else {
                "--crash"
            }]
        );
        let bot: Uuid = fs::read_to_string("/bot-id")
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut identity = Bootstrap {
            launch_id: Uuid::new_v4(),
            root: ROOT.into(),
            segment: koru_channel::segment().into(),
            authority: format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
        };
        let link = Path::new("/etc/koru-connected")
            .try_exists()
            .expect("guest image")
            .then(|| {
                assert!(chat);
                super::connected::Link::enroll(bot, &mut identity).expect("guest enrollment")
            });
        let endpoint = worker::endpoint(&identity.root, &identity.segment).unwrap();
        let child = identity.clone();
        let mut spec = WorkerSpec::new(
            "bots",
            move |_| {
                Ok(LaunchPlan {
                    args: vec![],
                    bootstrap: serde_json::to_vec(&child).unwrap(),
                    payload: child.clone(),
                })
            },
            |b: &Bootstrap| {
                let ep = worker::endpoint(&b.root, &b.segment).unwrap();
                match worker::request(&ep, &b.authority, Command::Hello) {
                    Ok(Reply::Hello { launch_id }) if launch_id == b.launch_id => Ok(()),
                    _ => Err("engine unavailable".into()),
                }
            },
        );
        spec.restart_budget = RestartBudget {
            max_restarts: 0,
            window: Duration::from_secs(30),
        };
        spec.graceful_stop = Some(Box::new(|b| {
            let ep = worker::endpoint(&b.root, &b.segment).unwrap();
            match worker::request(&ep, &b.authority, Command::Stop) {
                Ok(Reply::Stopping) => Ok(()),
                _ => Err("stop refused".into()),
            }
        }));
        let stale = group(Uuid::new_v4());
        fs::create_dir(&stale).unwrap();
        let handle = supervisor::start(spec);
        wait("engine startup", || {
            matches!(
                worker::request(&endpoint, &identity.authority, Command::Hello),
                Ok(Reply::Hello { launch_id }) if launch_id == identity.launch_id
            )
        });
        assert!(!stale.try_exists().unwrap());
        let call = |cmd| worker::request(&endpoint, &identity.authority, cmd).unwrap();
        assert!(matches!(
            call(Command::Capacity),
            Reply::Capacity { sessions: 1 }
        ));
        assert!(matches!(call(Command::RefreshCapacity), Reply::Refused(_)));
        println!(
            "KORU_ENGINE_READY pid={} stale=cleared slots=1 scheduler=held",
            handle.current().unwrap().pid
        );
        let current = || {
            let Reply::Status(status) = call(Command::Status) else {
                panic!("status")
            };
            assert!(status.workers.len() <= 1);
            status.workers.first().map(|w| {
                assert_eq!(w.bot, bot.to_string());
                w.incarnation.parse::<Uuid>().unwrap()
            })
        };
        let wake = || assert!(matches!(call(Command::WakeBot { bot }), Reply::Queued));
        wake();
        wait("registration", || current().is_some());
        let first = current().unwrap();
        println!(
            "KORU_BOT_REGISTERED worker={:.8}",
            first.simple().to_string()
        );
        let last = if let Some(link) = link {
            let outcome = link.run(call);
            println!("KORU_CHAT_ENDED outcome={outcome}");
            first
        } else if chat {
            let marker = run.join(first.to_string());
            let start = Instant::now();
            while !marker.metadata().is_ok_and(|m| m.len() > 0) {
                if start.elapsed() >= Duration::from_secs(124) || current() != Some(first) {
                    break;
                }
                thread::sleep(Duration::from_millis(200));
            }
            let outcome = fs::read_to_string(marker).unwrap_or_else(|_| "timeout".into());
            println!("KORU_CHAT_ENDED outcome={outcome}");
            first
        } else if held {
            wait("held registration", || {
                fs::read_to_string(run.join(first.to_string()))
                    .as_deref()
                    .ok()
                    == Some("held")
            });
            // Held registration must not create any provider group.
            assert!(!group(first).try_exists().unwrap());
            println!("KORU_WORKER_HELD");
            first
        } else if pinned {
            let file = run.join(first.to_string());
            let mut sample = Instant::now();
            let mut previous = None;
            wait("pinned initialization", || {
                if sample.elapsed() >= Duration::from_secs(1) {
                    let Reply::Status(status) = call(Command::Status) else {
                        panic!("status")
                    };
                    let [active] = status.workers.as_slice() else {
                        panic!("missing worker")
                    };
                    assert_eq!(active.incarnation, first.to_string());
                    assert!(previous.is_none_or(|last| active.last_heard_at_ms > last));
                    previous = Some(active.last_heard_at_ms);
                    println!(
                        "KORU_HEARTBEAT worker={:.8} last_heard_ms={}",
                        active.incarnation, active.last_heard_at_ms
                    );
                    sample = Instant::now();
                }
                file.metadata().is_ok_and(|m| m.len() > 0)
            });
            assert!(empty(first));
            println!(
                "KORU_WORKER_CODEX_INITIALIZED version=0.166.0 shutdown={} empty=yes",
                fs::read_to_string(file).unwrap()
            );
            first
        } else {
            wait("detached descendant", || {
                Path::new("/tmp/fixture-worker").exists()
            });
            assert!(!empty(first));
            // A nested directory deliberately makes final rmdir fail. The
            // engine must keep this incarnation registered until it succeeds.
            let hold = group(first).join("hold/inner");
            fs::create_dir_all(&hold).unwrap();
            // Freeze only our own engine. Observe the worker's lock released
            // and the provider still alive before the engine can clean up.
            let pid = handle.current().unwrap().pid;
            signal(pid, "-STOP");
            wait("engine stopped", || {
                fs::read_to_string(format!("/proc/{pid}/status"))
                    .unwrap()
                    .lines()
                    .any(|s| s.starts_with("State:\tT"))
            });
            fs::write(run.join("crash"), "exit").unwrap();
            let worker = fs::File::open(run.join("worker.lock")).unwrap();
            wait("worker death", || worker.try_lock().is_ok());
            assert_eq!(
                fs::read_to_string(run.join(first.to_string())).unwrap(),
                "crashing"
            );
            assert!(!empty(first));
            println!("KORU_ORPHAN_CONFIRMED worker=gone provider_group=populated");
            drop(worker);
            signal(pid, "-CONT");
            wait("orphan cleanup", || empty(first));
            wake();
            thread::sleep(Duration::from_millis(350));
            assert_eq!(current(), Some(first));
            println!("KORU_WORKER_CRASH cleanup=blocked replacement=held");
            fs::remove_dir(hold).unwrap();
            wait("replacement", || current().is_some_and(|id| id != first));
            let next = current().unwrap();
            wait("fresh provider group", || {
                run.join(next.to_string()).exists()
            });
            assert!(!group(first).try_exists().unwrap());
            println!(
                "KORU_WORKER_REPLACED worker={:.8} version_probe=ok old_group=removed",
                next.simple().to_string()
            );
            next
        };
        assert!(matches!(call(Command::StopBot { bot }), Reply::Queued));
        wait("normal stop", || current().is_none());
        assert!(!group(last).try_exists().unwrap());
        assert!(handle.stop().child_is_gone());
        println!("KORU_AGENT_STOPPED workers=0");
    }
}
