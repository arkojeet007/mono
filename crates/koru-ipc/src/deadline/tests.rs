// SPDX-License-Identifier: MPL-2.0

//! The Windows half runs here on every platform; `by_deadline` itself is
//! checked on the platform the suite runs on.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

/// How late past its deadline a give-up may be on a loaded machine.
const SLACK: Duration = Duration::from_millis(500);

#[test]
fn work_that_finishes_in_time_is_answered() {
    let deadline = Instant::now() + Duration::from_secs(5);
    assert_eq!(on_a_thread(deadline, || 7), Some(7));
    assert_eq!(by_deadline(deadline, || 7), Some(7));
}

#[test]
fn work_that_never_finishes_is_given_up_on_by_the_deadline() {
    // A peer that never answers: the work blocks until the test lets it go.
    let (release, held) = mpsc::channel::<()>();
    let (finished, ended) = mpsc::channel::<()>();
    let budget = Duration::from_millis(100);
    let started = Instant::now();
    let answer = on_a_thread(started + budget, move || {
        let _ = held.recv();
        let _ = finished.send(());
        "late"
    });
    let took = started.elapsed();
    assert_eq!(answer, None);
    assert!(took >= budget, "gave up early, after {took:?}");
    assert!(took < budget + SLACK, "gave up after {took:?}");
    // What was given up on still ends once its peer lets it, and its answer
    // is dropped without blocking it.
    release.send(()).expect("the work is still waiting");
    ended
        .recv_timeout(Duration::from_secs(5))
        .expect("the abandoned work ends");
}

#[test]
fn a_deadline_already_passed_waits_for_nothing() {
    let (_release, held) = mpsc::channel::<()>();
    let started = Instant::now();
    let answer = on_a_thread(started, move || held.recv().is_ok());
    assert_eq!(answer, None);
    assert!(started.elapsed() < SLACK);
}

/// Off Windows nothing changes: the work runs on the calling thread, as it did
/// before this existed, whatever the deadline.
#[cfg(not(windows))]
#[test]
fn off_windows_the_work_runs_here() {
    let caller = std::thread::current().id();
    let ran_on = by_deadline(Instant::now(), move || std::thread::current().id());
    assert_eq!(ran_on, Some(caller));
}
