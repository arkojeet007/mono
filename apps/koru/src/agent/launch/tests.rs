// SPDX-License-Identifier: MPL-2.0

use std::sync::mpsc::Receiver;

use koru_agent_wire::Place;

use super::*;

fn chat() -> LauncherIntent {
    LauncherIntent::NewChat {
        place: Place {
            profile: ProfileId::new().to_storage(),
            workspace: WorkspaceId::new().to_storage(),
        },
        prompt: Some("what did the vet say?".into()),
        auto_send: false,
        attached: Default::default(),
    }
}

fn said(heard: &Receiver<FromShell>) -> Vec<(String, AckState)> {
    heard
        .try_iter()
        .filter_map(|message| match message {
            FromShell::Request {
                body: Request::AckLauncherIntent { id, state },
                ..
            } => Some((id, state)),
            _ => None,
        })
        .collect()
}

fn one(state: AckState) -> Vec<(String, AckState)> {
    vec![("1".into(), state)]
}

#[test]
fn it_is_received_when_shown_and_done_when_nothing_is_left_to_lose() {
    let (link, heard) = AgentLink::for_test();
    assert!(link.intent_arrived("1".into(), chat()).is_some());
    let mut arrival = link.arrival("1".into());
    assert!(said(&heard).is_empty(), "nothing shows it yet");
    arrival.shown();
    assert_eq!(said(&heard), one(AckState::Received));
    drop(arrival);
    assert_eq!(said(&heard), one(AckState::Done));
}

#[test]
fn a_repeat_opens_nothing_and_is_told_how_far_the_first_one_got() {
    let (link, heard) = AgentLink::for_test();
    assert!(link.intent_arrived("1".into(), chat()).is_some());
    assert!(link.intent_arrived("1".into(), chat()).is_none());
    assert!(said(&heard).is_empty());
    let mut arrival = link.arrival("1".into());
    arrival.shown();
    said(&heard);
    assert!(link.intent_arrived("1".into(), chat()).is_none());
    assert_eq!(said(&heard), one(AckState::Received));
    drop(arrival);
    said(&heard);
    assert!(link.intent_arrived("1".into(), chat()).is_none());
    assert_eq!(said(&heard), one(AckState::Done));
}

/// Nothing opened, so nothing is claimed, and the same one may come again.
#[test]
fn one_that_could_not_open_is_forgotten() {
    let (link, heard) = AgentLink::for_test();
    assert!(link.intent_arrived("1".into(), chat()).is_some());
    drop(link.arrival("1".into()));
    assert!(said(&heard).is_empty());
    assert!(link.intent_arrived("1".into(), chat()).is_some());
}

/// An Agent that restarted is told what is still open here, and what is
/// finished, whose answer may have gone with the old connection.
#[test]
fn a_new_connection_hears_every_answer_again() {
    let (link, heard) = AgentLink::for_test();
    for id in ["1", "2", "3"] {
        assert!(link.intent_arrived(id.into(), chat()).is_some());
    }
    let mut open = link.arrival("1".into());
    open.shown();
    link.arrival("2".into()).done();
    said(&heard);
    link.replay_intents();
    assert_eq!(
        said(&heard),
        [
            ("1".to_owned(), AckState::Received),
            ("2".to_owned(), AckState::Done)
        ]
    );
}

/// Closing for an update closes no chat: its words are kept for after it.
#[test]
fn a_process_that_is_leaving_does_not_say_done() {
    let (link, heard) = AgentLink::for_test();
    for quit in [false, true] {
        let id = quit.to_string();
        assert!(link.intent_arrived(id.clone(), chat()).is_some());
        let mut arrival = link.arrival(id);
        arrival.shown();
        said(&heard);
        if quit {
            link.quit_announced.store(true, Ordering::Release);
        } else {
            link.leaving(true);
        }
        drop(arrival);
        assert!(said(&heard).is_empty());
        link.leaving(false);
    }
}

#[test]
fn what_is_remembered_is_bounded() {
    let (link, _heard) = AgentLink::for_test();
    for id in 0..REMEMBERED * 2 {
        assert!(link.intent_arrived(id.to_string(), chat()).is_some());
    }
    assert_eq!(link.intents.held().len(), REMEMBERED);
}
