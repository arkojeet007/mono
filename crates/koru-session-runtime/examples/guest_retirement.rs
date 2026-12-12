// SPDX-License-Identifier: MPL-2.0

//! Opt-in Linux guest probe. Only run in an isolated test image containing
//! the deliberately stalled, synthetic provider and a delegated test cgroup.
#[cfg(target_os = "linux")]
fn main() {
    use koru_session_protocol::{DelegationLaunch, LaunchSelection, McpToolAllowlist, SessionId};
    use koru_session_runtime::providers::{
        AgentStart, ManagedProviderFactory, ManagedProviderRequest, RestrictedCodex,
    };
    use std::{
        env, fs,
        path::Path,
        process::Command,
        thread,
        time::{Duration, Instant},
    };
    const ID: [u8; 16] = [1; 16];
    let marker = Path::new("/tmp/fixture-detached");
    assert_eq!(
        fs::read_to_string("/etc/koru-retirement-fixture")
            .unwrap()
            .trim(),
        "offline"
    );
    assert_eq!(
        fs::read_to_string("/proc/self/cgroup").unwrap().trim(),
        "0::/fixture/trusted"
    );
    let worker = Path::new("/sys/fs/cgroup/fixture/providers-01010101010101010101010101010101");
    let factory = || RestrictedCodex::new(ID, "0.166.0".parse().unwrap());
    let request = || ManagedProviderRequest {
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
    };
    let stage = env::args().nth(1).unwrap();
    if stage == "--pinned" {
        let cli = factory()
            .unwrap()
            .with_deadline(Instant::now() + Duration::from_secs(10));
        if let Err(failure) = cli.verify_startup(request()) {
            // A successful handshake can be followed by a server that stays
            // alive after stdin EOF. Only the transport's confirmed forced
            // shutdown qualifies, and the guest must observe an empty tree.
            assert!(
                failure.ended_by_force()
                    && failure.diagnostic
                        == koru_session_runtime::providers::ProviderDiagnostic::Timeout,
                "{failure:?}"
            );
            println!("KORU_PINNED_CLI_FORCED_SHUTDOWN");
        }
        assert!(
            fs::read_to_string(worker.join("cgroup.events"))
                .unwrap()
                .lines()
                .any(|s| s == "populated 0")
        );
        RestrictedCodex::retire(ID).unwrap();
        assert!(!worker.try_exists().unwrap());
        println!("KORU_PINNED_CLI_INITIALIZED");
        return;
    }
    if stage == "--worker" {
        let mut provider = factory().unwrap().create(request()).unwrap();
        let _ = provider
            .control
            .start(AgentStart::fresh(SessionId::mint(), None));
        panic!("expected a blocked handshake")
    }
    assert_eq!(stage, "--probe");
    assert!(!worker.try_exists().unwrap() && !marker.try_exists().unwrap());
    let mut child = Command::new(env::current_exe().unwrap())
        .arg("--worker")
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker.try_exists().unwrap() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "fixture worker exited early"
        );
        assert!(Instant::now() < deadline, "fixture timed out");
        thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(
        fs::read_to_string(worker.join("cgroup.events"))
            .unwrap()
            .lines()
            .any(|s| s == "populated 1")
    );
    assert!(factory().is_err(), "reused occupied incarnation");
    RestrictedCodex::reap_stale().unwrap();
    assert!(!worker.try_exists().unwrap());
    println!("KORU_PROVIDER_ORPHANS_REAPED");
    // Prove that a fresh probe and normal retirement work after the crash.
    let next = factory().unwrap();
    drop(next.create(request()).unwrap());
    RestrictedCodex::retire(ID).unwrap();
    assert!(!worker.try_exists().unwrap());
    println!("KORU_PROVIDER_RESTART_OK");
    assert_eq!(RestrictedCodex::MAX_RUN, Duration::from_secs(120));
    let start = Instant::now();
    let limit = start + Duration::from_secs(1);
    let timed = factory()
        .unwrap()
        .with_deadline(limit)
        .with_deadline(start + RestrictedCodex::MAX_RUN);
    let mut provider = timed.create(request()).unwrap();
    assert!(
        provider
            .control
            .start(AgentStart::fresh(SessionId::mint(), None))
            .is_err()
    );
    assert!(Path::new("/tmp/fixture-second").exists());
    assert!(Instant::now() >= limit && start.elapsed() < Duration::from_secs(4));
    drop(provider);
    assert!(
        fs::read_to_string(worker.join("cgroup.events"))
            .unwrap()
            .lines()
            .any(|s| s == "populated 0")
    );
    assert!(timed.create(request()).is_err());
    RestrictedCodex::retire(ID).unwrap();
    println!("KORU_PROVIDER_DEADLINE_OK");
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("requires an isolated Linux test guest");
    std::process::exit(2);
}
