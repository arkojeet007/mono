// SPDX-License-Identifier: MPL-2.0

use super::*;

fn queued() -> (State, mpsc::Sender<Result<DirectoryRootsSnapshot, String>>) {
    let (send, receive) = mpsc::channel();
    (
        State {
            job: Some(Job {
                source: WindowId::from(99),
                receive,
            }),
        },
        send,
    )
}

/// The host holds the answer: it is delivered whether or not the window
/// that asked is still there, and once.
#[test]
fn the_answer_needs_no_source_window_and_is_taken_once() {
    let (mut state, send) = queued();
    assert!(state.take_completed().is_none());
    assert!(state.running());
    send.send(Ok(DirectoryRootsSnapshot {
        revision: 4,
        roots: vec![],
    }))
    .unwrap();
    let (source, result) = state.take_completed().unwrap();
    assert_eq!(source, WindowId::from(99));
    assert_eq!(result.unwrap().revision, 4);
    assert!(!state.running());
    assert!(state.take_completed().is_none());
}

/// A worker that went away without answering is a failure the person is
/// told about, never a change assumed to have happened.
#[test]
fn a_worker_that_went_away_is_a_failure() {
    let (mut state, send) = queued();
    drop(send);
    let (_, result) = state.take_completed().unwrap();
    assert!(result.is_err());
    assert!(!state.running());
}
