// SPDX-License-Identifier: MPL-2.0

//! [`Client::ensure_by`]'s one deadline (web clipper PLAN, Increment 7;
//! TECHNICAL R11): a fake Agent that starts late, and one that accepts and
//! never greets, are each given up on within the deadline and a small
//! margin. No real Agent is started or dialled: every root is a temporary
//! folder, and `start` is a fake.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

/// The helper's whole budget for reaching Koru (`koru-clip`'s
/// `REACH_KORU`, `koru-mcp`'s `MAX_INIT_WAIT`).
const BUDGET: Duration = Duration::from_secs(15);
/// What the deadline may be overrun by: one poll, one timer's lateness.
const MARGIN: Duration = Duration::from_millis(500);

const SEGMENT: &str = "internal-debug";

fn agent_endpoint(root: &Path) -> koru_ipc::Endpoint {
    koru_ipc::Endpoint::for_service_channel_root(koru_ipc::AGENT, SEGMENT, root).unwrap()
}

/// An Agent that binds `root`'s endpoint after `after`, accepts one
/// connection and never says anything, until told to stop.
fn late_silent_agent(
    root: &Path,
    after: Duration,
) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let endpoint = agent_endpoint(root);
    let (stop, stopped) = mpsc::channel::<()>();
    let agent = std::thread::spawn(move || {
        if stopped.recv_timeout(after).is_ok() {
            return;
        }
        let Ok(listener) = koru_ipc::Listener::bind(endpoint) else {
            return;
        };
        let held = listener.accept();
        let _ = stopped.recv();
        drop(held);
    });
    (stop, agent)
}

fn within_the_budget(started: Instant) {
    let took = started.elapsed();
    assert!(took <= BUDGET + MARGIN, "took {took:?}");
}

#[test]
fn an_agent_that_starts_too_late_is_given_up_on_by_the_deadline() {
    let root = tempfile::tempdir().unwrap();
    let starts = Arc::new(AtomicUsize::new(0));
    let mut agent = None;
    let started = Instant::now();
    let answer = Client::ensure_by_starting(SEGMENT, Some(root.path()), started + BUDGET, || {
        starts.fetch_add(1, Ordering::SeqCst);
        agent = Some(late_silent_agent(
            root.path(),
            BUDGET + Duration::from_secs(5),
        ));
        Ok(())
    });
    within_the_budget(started);
    assert!(started.elapsed() >= BUDGET, "it waited for the Agent");
    assert!(answer.is_err());
    assert_eq!(starts.load(Ordering::SeqCst), 1, "started once");
    let (stop, agent) = agent.unwrap();
    let _ = stop.send(());
    agent.join().unwrap();
}

#[test]
fn an_agent_that_starts_late_and_then_stalls_its_greeting_is_given_up_on_by_the_deadline() {
    let root = tempfile::tempdir().unwrap();
    let mut agent = None;
    let started = Instant::now();
    let answer = Client::ensure_by_starting(SEGMENT, Some(root.path()), started + BUDGET, || {
        agent = Some(late_silent_agent(
            root.path(),
            BUDGET - Duration::from_secs(1),
        ));
        Ok(())
    });
    within_the_budget(started);
    assert!(answer.is_err());
    let (stop, agent) = agent.unwrap();
    let _ = stop.send(());
    agent.join().unwrap();
}

#[test]
fn a_running_agent_that_never_greets_is_given_up_on_by_the_deadline_and_nothing_is_started() {
    let root = tempfile::tempdir().unwrap();
    let (stop, agent) = late_silent_agent(root.path(), Duration::ZERO);
    // Bound before the call, so the first connect finds it.
    let endpoint = agent_endpoint(root.path());
    let bound = Instant::now() + Duration::from_secs(5);
    while !koru_ipc::probe(&endpoint) {
        assert!(Instant::now() < bound, "the fake Agent never bound");
        std::thread::sleep(Duration::from_millis(10));
    }
    let started = Instant::now();
    let answer = Client::ensure_by_starting(SEGMENT, Some(root.path()), started + BUDGET, || {
        panic!("an Agent that answered the connect is not started again")
    });
    within_the_budget(started);
    assert!(answer.is_err());
    let _ = stop.send(());
    agent.join().unwrap();
}

#[test]
fn a_start_that_fails_answers_at_once() {
    let root = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let answer = Client::ensure_by_starting(SEGMENT, Some(root.path()), started + BUDGET, || {
        Err(boundary_error("no Agent beside this build"))
    });
    assert!(answer.is_err());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_deadline_already_passed_starts_nothing() {
    let root = tempfile::tempdir().unwrap();
    let answer = Client::ensure_by_starting(SEGMENT, Some(root.path()), Instant::now(), || {
        panic!("nothing is started once the deadline has passed")
    });
    assert!(answer.is_err());
}

// --- Starting the Agent out of the caller's job (web clipper PLAN, Increment
// 12; TECHNICAL §10). The rule runs here on any platform with a fake start;
// the real `CreateProcess` call is Windows-only and has never run.

#[test]
fn on_windows_the_agent_is_started_out_of_the_callers_job() {
    let mut tried = Vec::new();
    let started = spawn_with_breakaway(true, |flags| {
        tried.push(flags);
        Ok(())
    });
    assert!(started.is_ok());
    assert_eq!(
        tried,
        [DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB]
    );
}

#[test]
fn a_job_that_refuses_breakaway_gets_the_start_it_had_before() {
    let mut tried = Vec::new();
    let started = spawn_with_breakaway(true, |flags| {
        tried.push(flags);
        if flags & CREATE_BREAKAWAY_FROM_JOB != 0 {
            Err(std::io::Error::from_raw_os_error(ERROR_ACCESS_DENIED))
        } else {
            Ok(())
        }
    });
    assert!(started.is_ok());
    assert_eq!(
        tried,
        [
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
        ]
    );
}

#[test]
fn any_other_failure_is_not_tried_again() {
    let mut tried = 0;
    let started: std::io::Result<()> = spawn_with_breakaway(true, |_| {
        tried += 1;
        Err(std::io::ErrorKind::NotFound.into())
    });
    assert_eq!(started.unwrap_err().kind(), std::io::ErrorKind::NotFound);
    assert_eq!(tried, 1);
}

#[test]
fn elsewhere_the_agent_is_started_once_with_no_flags() {
    let mut tried = Vec::new();
    let _ = spawn_with_breakaway(false, |flags| {
        tried.push(flags);
        Ok(())
    });
    assert_eq!(tried, [0]);
}
