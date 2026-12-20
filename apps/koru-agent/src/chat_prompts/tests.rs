// SPDX-License-Identifier: MPL-2.0

use koru_store_core::ids::{ProfileId, WorkspaceId};

use super::*;
use crate::capture_spool::ChatPrompt;

const WINDOW: ConnectionId = ConnectionId(7);

fn words(prompt: &str) -> Record {
    Record::new(
        ProfileId::new(),
        WorkspaceId::new(),
        Captured::ChatPrompt(ChatPrompt {
            prompt: prompt.into(),
            auto_send: true,
            agent_key: None,
            picture: false,
            files: Vec::new(),
            text: None,
            state: PromptState::WaitingInLauncher,
        }),
    )
}

struct Desk {
    _root: tempfile::TempDir,
    spool: Spool,
    now: Instant,
}

impl Desk {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        Self {
            spool: Spool::beside(&root.path().join("store")),
            _root: root,
            now: Instant::now(),
        }
    }

    /// The Agent starts and finds what is on the disk.
    fn agent(&self) -> Prompts {
        Prompts::new(self.spool.clone(), self.spool.open(), self.now)
    }

    fn states(&self) -> Vec<PromptState> {
        self.spool
            .open()
            .iter()
            .filter_map(|record| match &record.what {
                Captured::ChatPrompt(prompt) => Some(prompt.state),
                Captured::Task(_) => None,
            })
            .collect()
    }
}

fn not_sent(prompts: &Prompts) -> Vec<String> {
    prompts
        .not_sent()
        .map(|record| match &record.what {
            Captured::ChatPrompt(prompt) => prompt.prompt.clone(),
            Captured::Task(_) => unreachable!(),
        })
        .collect()
}

#[test]
fn words_that_were_sent_are_gone() {
    let desk = Desk::new();
    let mut prompts = desk.agent();
    let record = words("hello");
    let id = record.id.to_string();
    prompts.send(record, desk.now).unwrap();
    assert_eq!(desk.states(), [PromptState::PendingDelivery]);
    prompts.received(&id, WINDOW);
    assert_eq!(desk.states(), [PromptState::DeliveredToWindow]);
    assert!(not_sent(&prompts).is_empty());
    assert!(prompts.done(&id));
    assert!(desk.states().is_empty());
    assert!(!prompts.window_gone(WINDOW), "nothing was lost with it");
}

/// A chat may stay open for hours with its words unsent: the clock that gives
/// up on a launch no longer runs for it.
#[test]
fn words_on_a_screen_are_not_also_in_the_launcher() {
    let desk = Desk::new();
    let mut prompts = desk.agent();
    let record = words("hello");
    let id = record.id.to_string();
    prompts.send(record, desk.now).unwrap();
    prompts.received(&id, WINDOW);
    assert!(!prompts.maintain(desk.now + Duration::from_secs(3_600)));
    assert!(!prompts.undelivered(&id));
    assert!(not_sent(&prompts).is_empty());
    // And then Koru crashes.
    assert!(prompts.window_gone(WINDOW));
    assert_eq!(not_sent(&prompts), ["hello"]);
}

/// Nobody came: the words wait, and a window that was only slow takes them
/// back out.
#[test]
fn a_late_window_takes_its_words_out_of_the_launcher() {
    let desk = Desk::new();
    let mut prompts = desk.agent();
    let record = words("hello");
    let id = record.id.to_string();
    prompts.send(record, desk.now).unwrap();
    assert!(!prompts.maintain(desk.now + Duration::from_secs(29)));
    assert_eq!(prompts.next_deadline(), Some(desk.now + LAUNCH_DEADLINE));
    assert!(prompts.maintain(desk.now + LAUNCH_DEADLINE));
    assert_eq!(not_sent(&prompts), ["hello"]);
    assert!(prompts.received(&id, WINDOW));
    assert!(not_sent(&prompts).is_empty());
    assert!(prompts.done(&id));
}

/// After the Agent starts again, an open chat says it has its words before
/// anybody is told they were not sent.
#[test]
fn windows_get_a_moment_to_come_back() {
    let desk = Desk::new();
    let (open, lost) = (words("in an open chat"), words("lost"));
    let id = open.id.to_string();
    let mut before = desk.agent();
    for record in [open, lost] {
        let id = record.id.to_string();
        before.send(record, desk.now).unwrap();
        before.received(&id, WINDOW);
    }
    drop(before);

    let mut prompts = desk.agent();
    assert!(not_sent(&prompts).is_empty());
    assert!(!prompts.maintain(desk.now + Duration::from_millis(1_900)));
    prompts.received(&id, ConnectionId(1));
    // Started in the meantime: on its way, not lost.
    prompts.send(words("new"), desk.now).unwrap();
    assert!(prompts.maintain(desk.now + RECONNECT_GRACE));
    assert_eq!(not_sent(&prompts), ["lost"]);
    assert_eq!(prompts.next_deadline(), Some(desk.now + LAUNCH_DEADLINE));
}

/// Trying again keeps the same record, so a window that has it already knows.
#[test]
fn trying_again_is_the_same_words_under_the_same_id() {
    let desk = Desk::new();
    let mut prompts = desk.agent();
    let record = words("hello");
    let id = record.id;
    prompts.send(record, desk.now).unwrap();
    prompts.undelivered(&id.to_string());
    let again = prompts.get(id).unwrap().clone();
    prompts.send(again, desk.now).unwrap();
    assert!(not_sent(&prompts).is_empty());
    assert_eq!(desk.states(), [PromptState::PendingDelivery]);
    // Thrown away by hand.
    prompts.undelivered(&id.to_string());
    assert!(prompts.done(&id.to_string()));
    assert!(desk.states().is_empty());
}

#[test]
fn words_the_disk_refuses_are_not_taken() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("local"), b"in the way").unwrap();
    let spool = Spool::beside(&root.path().join("store"));
    let mut prompts = Prompts::new(spool, Vec::new(), Instant::now());
    assert!(prompts.send(words("hello"), Instant::now()).is_err());
    assert!(not_sent(&prompts).is_empty());
}
