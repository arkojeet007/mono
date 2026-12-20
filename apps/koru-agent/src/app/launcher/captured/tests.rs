// SPDX-License-Identifier: MPL-2.0

//! What somebody sees after ↵, on an Agent with neither a window nor a Store.

use koru_window::WindowApp as _;

use super::*;
use crate::capture_spool::Spool;
use crate::{AgentEvent, Paths};

struct Desk {
    agent: Agent,
    home: Home,
    _root: tempfile::TempDir,
}

impl Desk {
    /// The Launcher is open, and toasts float or do not.
    fn new(toasts: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::for_root(root.path().to_path_buf());
        let mut agent = Agent::new(paths, "device".into(), "instance".into());
        agent.launching.toasts = toasts;
        agent.open_overlay();
        Self {
            agent,
            home: (ProfileId::new(), WorkspaceId::new()),
            _root: root,
        }
    }

    fn capture(&mut self, title: &str, open: bool) -> Uuid {
        self.agent.capture_task(self.home, title.into(), None, open);
        self.agent.launching.made.expected.last().unwrap().id
    }

    fn saved(&mut self, id: Uuid) -> Receipt {
        let receipt = Receipt::for_test(id, self.home.0, self.home.1);
        let event = CaptureEvent::Saved(Box::new(receipt.clone()));
        self.agent.capture_said(event);
        receipt
    }

    fn toast(&self) -> Option<&str> {
        self.agent.toast_window.toast().map(Toast::message)
    }

    fn said(&self) -> Option<&str> {
        match self.agent.overlay.as_ref()?.progress()? {
            Progress::Said { words, .. } => Some(words),
            Progress::Saving { title, .. } => Some(title),
        }
    }

    /// Time passes.
    fn after(&mut self, time: Duration) {
        self.agent.maintain_made(Instant::now() + time);
    }

    /// What is to open, once the overlay is gone.
    fn opening(&self) -> Option<&LauncherIntent> {
        match &self.agent.deferred_open.as_ref()?.chosen {
            Chosen::Start(_, _, intent) => Some(intent),
            _ => None,
        }
    }

    fn files(&self) -> Vec<Record> {
        Spool::beside(&self.agent.paths.store_dir()).open()
    }
}

const SAVED: &str = "Task “Buy oat milk” saved to Inbox";

#[test]
fn a_task_is_on_the_disk_before_the_launcher_closes_and_is_confirmed_once_it_is_saved() {
    let mut desk = Desk::new(true);
    let id = desk.capture("Buy oat milk", false);
    let files = desk.files();
    assert!(matches!(&files[..], [record] if record.id == id));
    assert!(desk.agent.overlay.is_none());
    assert_eq!(desk.toast(), None, "nothing is claimed yet");
    desk.saved(id);
    assert_eq!(desk.toast(), Some(SAVED));
    assert!(desk.agent.wants_window());
    assert_eq!(
        desk.agent.window_activation(),
        koru_window::WindowActivation::Passive
    );
}

/// The words are in the Launcher and nowhere else, so it stays.
#[test]
fn a_disk_that_refuses_keeps_the_launcher_and_says_so() {
    let mut desk = Desk::new(true);
    let local = koru_channel::local_root_beside(&desk.agent.paths.store_dir());
    std::fs::create_dir_all(local.parent().unwrap()).unwrap();
    std::fs::write(&local, "a file where the folder should be").unwrap();
    desk.agent
        .capture_task(desk.home, "Buy oat milk".into(), None, false);
    assert!(desk.agent.overlay.is_some());
    assert!(desk.agent.launching.made.expected.is_empty());
    assert_eq!(
        desk.agent.overlay.as_ref().unwrap().host_warning(),
        Some(word(Word::LchNotKept))
    );
}

/// Text alone: there is nothing to open or to take back yet. What was said is
/// not said again when the Store has it.
#[test]
fn a_task_that_takes_long_is_said_to_be_safe_once() {
    let mut desk = Desk::new(true);
    let id = desk.capture("Buy oat milk", false);
    desk.after(NOTICE_AFTER - Duration::from_millis(100));
    assert_eq!(desk.toast(), None);
    desk.after(NOTICE_AFTER);
    assert_eq!(desk.toast(), Some(word(Word::LchSavedHere)));
    assert!(desk.agent.launching.made.offered.is_none());
    assert_eq!(desk.agent.launching.made.deadline(), None, "once");
    desk.agent.dismiss_toast();
    desk.saved(id);
    assert_eq!(desk.toast(), None);
}

/// The Launcher that was opened again shows it in Recent.
#[test]
fn opening_the_launcher_again_puts_the_toast_away_and_keeps_others_back() {
    let mut desk = Desk::new(true);
    let first = desk.capture("Buy oat milk", false);
    let second = desk.capture("Call Anna", false);
    desk.saved(first);
    assert!(desk.toast().is_some());
    desk.agent.open_overlay();
    assert_eq!(desk.toast(), None);
    desk.saved(second);
    assert_eq!(desk.toast(), None);
    assert!(desk.agent.overlay.is_some());
}

#[test]
fn voice_comes_before_a_toast() {
    let listening = crate::dictation_coordinator::Snapshot {
        phase: crate::dictation_coordinator::Phase::Listening,
        display: Some(crate::global_input::TargetDisplay {
            work_area: (0, 0, 1920, 1080),
            dpi: 96,
        }),
        ..Default::default()
    };

    let mut desk = Desk::new(true);
    let id = desk.capture("Buy oat milk", false);
    desk.agent
        .wake(AgentEvent::GlobalDictationChanged(listening));
    assert!(desk.agent.voice_window.visible());
    desk.saved(id);
    assert_eq!(desk.toast(), None);

    let mut desk = Desk::new(true);
    let id = desk.capture("Buy oat milk", false);
    desk.saved(id);
    desk.agent
        .wake(AgentEvent::GlobalDictationChanged(listening));
    assert!(!desk.agent.shows_a_toast());
    desk.after(Duration::ZERO);
    assert_eq!(desk.toast(), None, "it does not come back after Voice");
}

#[test]
fn a_task_to_open_opens_by_itself_and_one_that_comes_late_is_offered() {
    let mut desk = Desk::new(true);
    let at = desk.home;
    let window = super::super::tests::window(&mut desk.agent, 90, at);
    super::super::tests::pushed(&window);
    let id = desk.capture("Buy oat milk", true);
    let receipt = desk.saved(id);
    assert_eq!(desk.toast(), None);
    let pushed = super::super::tests::pushed(&window);
    assert!(
        matches!(
            &pushed[..],
            [Push::LauncherIntent { intent: LauncherIntent::OpenStandaloneTask { node, .. }, .. }]
                if *node == receipt.node().to_storage()
        ),
        "{pushed:?}"
    );

    let id = desk.capture("Buy oat milk", true);
    desk.after(NOTICE_AFTER);
    desk.saved(id);
    assert_eq!(desk.toast(), Some(SAVED));
    assert!(super::super::tests::pushed(&window).is_empty());
}

#[test]
fn undo_says_what_became_of_the_task() {
    for (outcome, words, open) in [
        (TakenBack::Removed, Word::LchTaskRemoved, false),
        (TakenBack::Changed, Word::LchTaskKept, true),
        (TakenBack::Failed, Word::LchTaskNotRemoved, true),
    ] {
        let mut desk = Desk::new(true);
        let id = desk.capture("Buy oat milk", false);
        desk.saved(id);
        assert!(desk.agent.toast_pressed(Outcome::Secondary));
        assert_eq!(desk.toast(), None);
        desk.agent
            .capture_said(CaptureEvent::TakenBack(id, outcome));
        assert_eq!(desk.toast(), Some(word(words)));
        assert_eq!(desk.agent.launching.made.offered.is_some(), open);
    }
}

/// Without a window that leaves the keyboard alone, the Launcher says it.
#[test]
fn elsewhere_the_launcher_says_it_and_closes() {
    let mut desk = Desk::new(false);
    let id = desk.capture("Buy oat milk", false);
    assert_eq!(desk.said(), Some(word(Word::LchSaving)));
    desk.saved(id);
    assert_eq!(desk.said(), Some("Saved to Inbox"));
    desk.after(SAID_SAVED - Duration::from_millis(100));
    assert!(desk.agent.overlay.is_some());
    desk.after(SAID_SAVED);
    assert!(desk.agent.overlay.is_none());
    assert_eq!(desk.toast(), None);
}

#[test]
fn elsewhere_a_task_that_takes_long_is_said_for_longer() {
    let mut desk = Desk::new(false);
    desk.capture("Buy oat milk", false);
    desk.after(NOTICE_AFTER);
    assert_eq!(desk.said(), Some(word(Word::LchSavedHere)));
    desk.after(SAID_WAITING - Duration::from_millis(100));
    assert!(desk.agent.overlay.is_some());
    desk.after(SAID_WAITING);
    assert!(desk.agent.overlay.is_none());
}

fn a_document() -> Into {
    Into::Document {
        id: DocumentId::new(),
        title: "Plans".into(),
    }
}

fn some_files() -> Into {
    Into::Files { note: None }
}

fn too_large(name: &str) -> ImportWarning {
    ImportWarning {
        source: name.into(),
        subject: None,
        code: Some(ImportWarningCode::FileExceedsSizeLimit),
        arguments: vec![name.into()],
        message: String::new(),
    }
}

impl Desk {
    /// The overlay waits for a save that nobody has answered yet.
    fn waiting_for(&mut self, into: Into, pasted: bool) -> Uuid {
        let id = Uuid::new_v4();
        if pasted {
            let surface = self.agent.overlay.as_mut().unwrap();
            surface.attach(Pasted::Files(vec!["plan.pdf".into()]));
        }
        self.agent.store_running = Some(true);
        self.agent.wait_for(Awaited {
            id,
            home: self.home,
            into,
            name: "Plans".into(),
            pasted,
            open: false,
            display: None,
            save: None,
        });
        id
    }

    fn warning(&self) -> Option<&str> {
        self.agent.overlay.as_ref()?.host_warning()
    }

    /// What was pasted is still in the overlay.
    fn holds_it(&self) -> bool {
        let overlay = self.agent.overlay.as_ref();
        overlay.is_some_and(|surface| !surface.is_saving() && surface.attached().is_some())
    }
}

/// The words are in the Launcher until the Store has them: clicking elsewhere
/// and pressing its shortcut leave it open.
#[test]
fn the_launcher_stays_while_something_is_saved_and_then_opens_it() {
    for pasted in [false, true] {
        let mut desk = Desk::new(true);
        let into = a_document();
        let id = desk.waiting_for(into.clone(), pasted);
        assert!(desk.said().is_some_and(|said| said.contains("“Plans”")));
        desk.agent.ignore_blur_until = None;
        desk.agent.focus_changed(false);
        desk.agent
            .wake(AgentEvent::Hotkey(crate::event::HotkeyPress::Search {
                trigger: winit::keyboard::KeyCode::KeyK,
            }));
        assert!(desk.agent.overlay.is_some());
        let saved = Ok(Saved::default());
        assert!(!desk.agent.launcher_saved(Uuid::new_v4(), &saved));
        assert!(desk.agent.launcher_saved(id, &saved));
        assert!(desk.agent.overlay.is_none());
        let Into::Document { id: document, .. } = into else {
            unreachable!()
        };
        assert!(matches!(
            desk.opening(),
            Some(LauncherIntent::OpenDocument { document: id, .. }) if *id == document.to_storage()
        ));
    }
}

/// Stopping says honestly what it could not undo, and nothing opens later.
#[test]
fn stopping_a_save_leaves_the_launcher_with_the_words() {
    for (pasted, words) in [
        (false, Word::LchSavingStopped),
        (true, Word::LchPastedSavingStopped),
    ] {
        let mut desk = Desk::new(true);
        let id = desk.waiting_for(a_document(), pasted);
        desk.agent.stop_saving();
        assert_eq!(desk.warning(), Some(word(words)));
        assert_eq!(desk.holds_it(), pasted);
        assert!(!desk.agent.launcher_saved(id, &Ok(Saved::default())));
        assert!(desk.agent.overlay.is_some() && desk.opening().is_none());
    }
}

#[test]
fn what_the_store_refuses_is_said_not_to_be_saved() {
    for (pasted, words) in [
        (false, Word::LchDocumentNotSaved),
        (true, Word::LchPastedNotSaved),
    ] {
        let mut desk = Desk::new(true);
        let id = desk.waiting_for(a_document(), pasted);
        let error = koru_store_core::errors::Error::new(
            koru_store_core::errors::Code::WorkspaceNotFound,
            "gone",
        );
        let refused = Err(Failure::Failed(error));
        assert!(desk.agent.launcher_saved(id, &refused));
        assert_eq!(desk.warning(), Some(word(words)));
        assert_eq!(desk.holds_it(), pasted);
    }
}

/// None of the files can be stored: they are named, and nothing is closed.
#[test]
fn files_that_cannot_be_stored_are_named() {
    let mut desk = Desk::new(true);
    let id = desk.waiting_for(some_files(), true);
    let refused = Err(Failure::Refused(vec![too_large("movie.mkv")]));
    desk.agent.launcher_saved(id, &refused);
    assert!(
        desk.warning()
            .is_some_and(|said| said.contains("movie.mkv"))
    );
    assert!(desk.holds_it());
}

/// The Launcher closes, so the one left out is named in what it says last.
#[test]
fn files_are_said_to_be_saved_with_the_one_that_was_not() {
    let named = |name: &str| (koru_core::DocumentId::new(), name.to_owned());
    for (files, refused, says) in [
        (vec![named("plan.pdf")], vec![], "“plan.pdf” is in Files"),
        (
            vec![named("plan.pdf"), named("list.txt")],
            vec![too_large("movie.mkv")],
            "2 files are in Files",
        ),
    ] {
        for toasts in [true, false] {
            let mut desk = Desk::new(toasts);
            let id = desk.waiting_for(some_files(), true);
            let partly = !refused.is_empty();
            let saved = Ok(Saved {
                files: files.clone(),
                refused: refused.clone(),
                ..Saved::default()
            });
            desk.agent.launcher_saved(id, &saved);
            assert_eq!(desk.agent.overlay.is_none(), toasts);
            let said = if toasts { desk.toast() } else { desk.said() };
            let said = said.expect("it is said");
            assert!(said.starts_with(says), "{said}");
            assert_eq!(said.contains("movie.mkv"), partly);
        }
    }
}

#[test]
fn a_long_title_is_cut_where_a_character_ends() {
    assert_eq!(shortened("Buy oat milk"), "Buy oat milk");
    let long = "ü".repeat(80);
    assert_eq!(shortened(&long).chars().count(), TITLE_MOST + 1);
}
