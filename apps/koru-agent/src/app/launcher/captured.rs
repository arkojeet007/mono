// SPDX-License-Identifier: MPL-2.0

//! **What is made in the overlay itself**: a task, which is on the disk before
//! the overlay closes and is confirmed when the Store has it; and a document
//! with a name, or whatever was made of something pasted, which the overlay
//! waits for.
//!
//! Where a window can float without taking the keyboard, a task is confirmed
//! in one ([`ToastWindowHost`](crate::toast_window::ToastWindowHost)).
//! Elsewhere the overlay itself says it, and closes.

use std::time::Duration;

use koru_draw::icons;
use koru_i18n::{Key as Word, fill, t};
use koru_search_ui::{Pasted, PastedUse, Progress};
use koru_ui::toast::{Outcome, Toast};
use koru_workspace::pasted::{
    Content, Failure, ImportWarning, ImportWarningCode, Into, Saved, Saving,
};

use super::*;
use crate::capture_spool::{Due, TaskCapture};
use crate::global_input::TargetDisplay;
use crate::task_capture::{Receipt, TakenBack};
use crate::toast_window::display_in_front;

/// How long a task may take before the person is told that it is safe here
/// and will be in Tasks later.
const NOTICE_AFTER: Duration = Duration::from_secs(3);
/// How long the overlay says that a task is saved, and that it is only on the
/// disk yet, before it closes.
const SAID_SAVED: Duration = Duration::from_secs(1);
const SAID_WAITING: Duration = Duration::from_secs(4);
/// The longest part of a title a message repeats.
const TITLE_MOST: usize = 60;

/// What was made here and what is still owed for it.
#[derive(Default)]
pub(in crate::app) struct Made {
    expected: Vec<Expected>,
    /// What the toast's *Open* and *Undo* are about.
    offered: Option<Offered>,
    /// A task being taken back.
    undoing: Option<Offered>,
    /// When the overlay has said what there was to say.
    overlay_until: Option<Instant>,
    /// What the overlay is waiting for.
    saving: Option<Awaited>,
}

/// Something the overlay stays open for until the Store has it.
struct Awaited {
    id: Uuid,
    home: Home,
    into: Into,
    /// What it is called where it is said to be saved.
    name: String,
    /// There is something pasted in it, and not a title alone.
    pasted: bool,
    /// A task to open in a window of its own.
    open: bool,
    display: Option<TargetDisplay>,
    /// Dropping it lets the save go on to its end.
    save: Option<Saving>,
}

/// A task on its way to the Store.
struct Expected {
    id: Uuid,
    title: String,
    /// The name of the list it goes to.
    list: String,
    /// It opens in a window of its own once it is saved.
    open: bool,
    /// When to tell the person that it is safe on this computer, until that
    /// was due.
    notice: Option<Instant>,
    /// They were told.
    told: bool,
    display: Option<TargetDisplay>,
}

#[derive(Clone)]
struct Offered {
    receipt: Receipt,
    display: Option<TargetDisplay>,
}

impl Made {
    /// When the first task has taken too long without a word about it.
    fn overdue(&self) -> Option<Instant> {
        self.expected.iter().filter_map(|task| task.notice).min()
    }

    pub(in crate::app) fn deadline(&self) -> Option<Instant> {
        self.overdue().into_iter().chain(self.overlay_until).min()
    }
}

fn word(key: Word) -> &'static str {
    t(koru_i18n::current(), key)
}

fn shortened(title: &str) -> String {
    let mut short: String = title.chars().take(TITLE_MOST).collect();
    if short.len() < title.len() {
        short.truncate(short.trim_end().len());
        short.push('…');
    }
    short
}

impl Agent {
    /// Make `create` here. The overlay closes, or stays and says why.
    pub(super) fn make(&mut self, home: Home, create: Create, disposition: Disposition) {
        match create {
            Create::Task { title, due } => {
                let open = disposition == Disposition::NewWindow;
                self.capture_task(home, title, due, open);
            }
            Create::Document { title } => {
                let into = Into::Document {
                    id: DocumentId::new(),
                    title: title.clone(),
                };
                self.save_here(home, Content::Text(String::new()), into, title, false);
            }
            // Becomes an intent in `chosen`.
            Create::Ask { .. } => {}
        }
    }

    /// The list a new task goes to, by id and name. No id is the Inbox.
    fn default_list(&self, workspace: WorkspaceId) -> (Option<String>, String) {
        let stored = self.settings.authoritative();
        let id = stored.default_task_lists.get(&workspace.to_storage());
        let defaults = defaults(&self.launching.facts, stored, Some(workspace));
        (id.cloned(), defaults.task_list)
    }

    /// Write the task to the disk and hand it to the one that delivers it.
    /// When the disk refuses it the overlay stays, with the words in it.
    fn capture_task(
        &mut self,
        (profile, workspace): Home,
        title: String,
        due: Option<koru_when::When>,
        open: bool,
    ) {
        let (list_id, list) = self.default_list(workspace);
        let record = Record::new(
            profile,
            workspace,
            Captured::Task(TaskCapture {
                document_id: None,
                node_id: Uuid::new_v4(),
                title: title.clone(),
                due: due.and_then(Due::of),
                list_id,
            }),
        );
        if let Err(error) = self.launching.spool.write(&record) {
            tracing::warn!(error = %error.kind(), "a task could not be kept");
            self.warn_in_overlay(word(Word::LchNotKept));
            return;
        }
        self.launching.made.expected.push(Expected {
            id: record.id,
            title,
            list,
            open,
            notice: Some(Instant::now() + NOTICE_AFTER),
            told: false,
            // The overlay is in front: this is the display it is on.
            display: display_in_front(),
        });
        if let Some(captures) = &self.launching.captures {
            captures.save(record);
        }
        if self.launching.toasts {
            self.close_overlay();
        } else {
            self.say_in_overlay(icons::CLOCK, word(Word::LchSaving).to_owned(), None);
        }
    }

    fn warn_in_overlay(&mut self, words: &str) {
        if let Some(surface) = self.overlay.as_mut() {
            surface.set_progress(None);
            surface.set_host_warning(Some(words.to_owned()));
        }
    }

    /// Say it in the overlay, which closes after `then`, or at any key.
    fn say_in_overlay(&mut self, glyph: char, words: String, then: Option<Duration>) {
        self.launching.made.overlay_until = then.map(|then| Instant::now() + then);
        if let Some(surface) = self.overlay.as_mut() {
            surface.set_host_warning(None);
            surface.set_progress(Some(Progress::Said { glyph, words }));
        }
    }

    /// Whether the overlay is only there to say something.
    fn overlay_is_saying(&self) -> bool {
        self.overlay
            .as_ref()
            .is_some_and(|surface| matches!(surface.progress(), Some(Progress::Said { .. })))
    }

    /// Whether the Agent's one window is the toast now. Voice and the overlay
    /// come before it.
    pub(in crate::app) fn shows_a_toast(&self) -> bool {
        self.toast_window.visible() && self.overlay.is_none() && !self.voice_window.visible()
    }

    /// Float `toast`, unless something of Koru's is on the screen already: the
    /// Launcher shows the task itself, and Voice is listening.
    fn float(
        &mut self,
        toast: Toast,
        offered: Option<Offered>,
        display: Option<TargetDisplay>,
    ) -> bool {
        if !self.launching.toasts || self.overlay.is_some() || self.voice_window.visible() {
            return false;
        }
        self.launching.made.offered = offered;
        self.toast_window.show(toast, display);
        true
    }

    pub(in crate::app) fn dismiss_toast(&mut self) -> bool {
        self.launching.made.offered = None;
        self.toast_window.dismiss()
    }

    pub(in crate::app) fn capture_said(&mut self, event: CaptureEvent) -> bool {
        // Ids only: what was captured is nobody's business but its writer's.
        self.routing_log.event(format_args!("capture {event:?}"));
        match event {
            CaptureEvent::Saved(receipt) => self.task_saved(*receipt),
            // Its file is still here, which is what the person was or will be
            // told.
            CaptureEvent::SetAside(_) => return false,
            CaptureEvent::TakenBack(id, outcome) => self.task_taken_back(id, outcome),
        }
        true
    }

    fn task_saved(&mut self, receipt: Receipt) {
        let expected = &mut self.launching.made.expected;
        let found = expected.iter().position(|task| task.id == receipt.id);
        // Without one it was left by an earlier Agent: it is in Tasks, and
        // nobody is waiting to hear it.
        let Some(task) = found.map(|at| expected.remove(at)) else {
            self.refresh_recent();
            return;
        };
        // Not once they were told it would be in Tasks later: by then they are
        // at something else, and a window would come out of nowhere.
        if task.open && !task.told {
            return self.open_task(&receipt);
        }
        let list = match receipt.list {
            Some(_) => task.list,
            None => word(Word::HomeInbox).to_owned(),
        };
        if self.overlay_is_saying() {
            let words = fill(word(Word::LchSavedTo), &[&list]);
            return self.say_in_overlay(icons::CHECK, words, Some(SAID_SAVED));
        }
        self.refresh_recent();
        if task.told && !task.open {
            return;
        }
        self.offer_task(&task.title, &list, String::new(), receipt, task.display);
    }

    /// Say where the task is, with a way to it and a way back. `more` is what
    /// else there is to know.
    fn offer_task(
        &mut self,
        title: &str,
        list: &str,
        more: String,
        receipt: Receipt,
        display: Option<TargetDisplay>,
    ) {
        let saved = fill(word(Word::LchTaskSaved), &[&shortened(title), list]);
        let open = Some(word(Word::ReminderNotificationOpen));
        let toast = Toast::new(saved + &more, open, Instant::now())
            .with_secondary(word(Word::TrashUndo))
            .with_leading_icon(icons::CHECK);
        self.float(toast, Some(Offered { receipt, display }), display);
    }

    fn refresh_recent(&mut self) {
        if let Some(surface) = self.overlay.as_mut() {
            surface.revisit();
        }
    }

    /// The task in a window of its own, once the overlay is out of the way.
    fn open_task(&mut self, receipt: &Receipt) {
        let home = (receipt.profile, receipt.workspace);
        let intent = LauncherIntent::OpenStandaloneTask {
            place: place(home),
            document: receipt.document.to_storage(),
            node: receipt.node().to_storage(),
        };
        let chosen = Chosen::Start(home, Uuid::new_v4(), intent);
        if self.overlay_is_saying() || self.waits_for_a_save() {
            self.leave_overlay_for(chosen);
        } else {
            self.open_chosen(chosen);
        }
    }

    fn task_taken_back(&mut self, id: Uuid, outcome: TakenBack) {
        let undoing = self.launching.made.undoing.take();
        let Some(undoing) = undoing.filter(|task| task.receipt.id == id) else {
            return;
        };
        self.refresh_recent();
        let now = Instant::now();
        let display = undoing.display;
        let open = Some(word(Word::ReminderNotificationOpen));
        let still_there =
            |words| Toast::new(word(words).to_owned(), open, now).with_leading_icon(icons::WARNING);
        let (toast, offered) = match outcome {
            TakenBack::Removed => (
                Toast::new(word(Word::LchTaskRemoved).to_owned(), None, now)
                    .with_leading_icon(icons::CHECK),
                None,
            ),
            TakenBack::Changed => (still_there(Word::LchTaskKept), Some(undoing)),
            TakenBack::Failed => (still_there(Word::LchTaskNotRemoved), Some(undoing)),
        };
        self.float(toast, offered, display);
    }

    /// A press on the toast.
    pub(in crate::app) fn toast_pressed(&mut self, outcome: Outcome) -> bool {
        if outcome == Outcome::Miss {
            return false;
        }
        let offered = self.launching.made.offered.take();
        self.toast_window.dismiss();
        match (outcome, offered) {
            (Outcome::Action, Some(offered)) => self.open_task(&offered.receipt),
            (Outcome::Secondary, Some(offered)) => {
                if let Some(captures) = &self.launching.captures {
                    captures.take_back(offered.receipt.clone());
                }
                self.launching.made.undoing = Some(offered);
            }
            _ => {}
        }
        true
    }

    /// What is due: a task that is taking long, and an overlay that has said
    /// what it had to say.
    pub(in crate::app) fn maintain_made(&mut self, now: Instant) -> bool {
        let mut changed = self.toast_window.maintain(now);
        if self.voice_window.visible() {
            changed |= self.dismiss_toast();
        }
        let until = self.launching.made.overlay_until;
        if until.is_some_and(|until| now >= until) {
            self.launching.made.overlay_until = None;
            if self.overlay_is_saying() {
                changed |= self.close_overlay();
            }
        }
        let overdue = self.launching.made.overdue();
        if overdue.is_some_and(|due| now >= due) {
            let mut late = Vec::new();
            let mut display = None;
            for task in &mut self.launching.made.expected {
                if task.notice.take_if(|due| now >= *due).is_some() {
                    late.push(task.id);
                    display = task.display;
                }
            }
            let words = word(Word::LchSavedHere).to_owned();
            let told = if self.overlay_is_saying() {
                self.say_in_overlay(icons::CLOCK, words, Some(SAID_WAITING));
                true
            } else {
                let toast = Toast::new(words, None, Instant::now())
                    .with_leading_icon(icons::CLOCK)
                    .without_close();
                self.float(toast, None, display)
            };
            for task in &mut self.launching.made.expected {
                task.told |= told && late.contains(&task.id);
            }
            changed = true;
        }
        changed
    }

    /// Whether the overlay stays whatever else is clicked or pressed.
    pub(in crate::app) fn waits_for_a_save(&self) -> bool {
        self.overlay
            .as_ref()
            .is_some_and(koru_search_ui::LauncherSurface::is_saving)
    }

    /// Make what was pasted into what was chosen. It stays in the overlay
    /// until the Store has it.
    pub(super) fn save_pasted(
        &mut self,
        home: Home,
        pasted: &Pasted,
        into: PastedUse,
        note: String,
        disposition: Disposition,
    ) {
        let content = match pasted {
            Pasted::Picture(picture) => Content::Picture {
                png: picture.bytes.clone(),
                width: picture.width,
                height: picture.height,
                name: Pasted::picture_file_name(),
            },
            Pasted::Files(files) => Content::Files(files.clone()),
            Pasted::Text(text) => Content::Text(text.clone()),
        };
        let (into, name) = match into {
            // Becomes an intent: see `ask_about`.
            PastedUse::Chat => return,
            PastedUse::Files => {
                let note = (!note.is_empty()).then(|| (koru_core::NodeId::new(), note));
                (Into::Files { note }, pasted.name())
            }
            PastedUse::Document { title } => {
                let id = DocumentId::new();
                (
                    Into::Document {
                        id,
                        title: title.clone(),
                    },
                    title,
                )
            }
            PastedUse::Task { title, due } => (
                Into::Task {
                    id: koru_core::NodeId::new(),
                    title: title.clone(),
                    due: due.map(|due| koru_time_zone::to_temporal(due.into())),
                    list: self.default_list(home.1).0,
                    priority: None,
                },
                title,
            ),
        };
        let open = disposition == Disposition::NewWindow;
        self.save_here(home, content, into, name, open);
    }

    /// Save it and keep the overlay until the Store has it.
    fn save_here(&mut self, home: Home, content: Content, into: Into, name: String, open: bool) {
        let Some(waker) = self.event_waker.clone() else {
            return;
        };
        let id = Uuid::new_v4();
        let connect = self.store_factory();
        let pasted = content != Content::Text(String::new());
        let remembered = connect.clone();
        let started = Saving::start(connect, home.1, content, into.clone(), move |ended| {
            if let Some(task) = ended
                .as_ref()
                .ok()
                .and_then(|saved| Receipt::of(id, home, saved))
            {
                crate::task_capture::remember(&remembered, &task);
            }
            let ended = std::sync::Arc::new(ended);
            waker.wake(crate::event::AgentEvent::LauncherSaved { id, ended });
        });
        let waited_for = Awaited {
            id,
            home,
            into,
            name,
            pasted,
            open,
            display: display_in_front(),
            save: None,
        };
        match started {
            Ok(save) => self.wait_for(Awaited {
                save: Some(save),
                ..waited_for
            }),
            Err(error) => {
                tracing::warn!(error = %error.kind(), "the Launcher could not save");
                self.warn_in_overlay(word(waited_for.not_saved()));
            }
        }
    }

    fn wait_for(&mut self, awaited: Awaited) {
        let words = word(match self.store_running {
            Some(true) => Word::LchSavingDocument,
            _ => Word::LchSavingWhileStarting,
        });
        if let Some(surface) = self.overlay.as_mut() {
            let place = surface.workspace_name(awaited.home.1).unwrap_or_default();
            surface.set_host_warning(None);
            surface.set_progress(Some(Progress::Saving {
                title: fill(words, &[&shortened(&awaited.name), &place]),
                detail: word(Word::LchClosesWhenSaved).to_owned(),
            }));
        }
        self.launching.made.saving = Some(awaited);
    }

    /// Stop waiting. What is on its way may still arrive, and that is said.
    pub(super) fn stop_saving(&mut self) {
        if let Some(awaited) = self.launching.made.saving.take() {
            if let Some(save) = awaited.save {
                save.stop();
            }
            self.warn_in_overlay(word(if awaited.pasted {
                Word::LchPastedSavingStopped
            } else {
                Word::LchSavingStopped
            }));
        }
    }

    pub(in crate::app) fn launcher_saved(
        &mut self,
        id: Uuid,
        ended: &Result<Saved, Failure>,
    ) -> bool {
        let saving = &mut self.launching.made.saving;
        let Some(awaited) = saving.take_if(|awaited| awaited.id == id) else {
            return false;
        };
        match ended {
            Ok(saved) => self.show_saved(awaited, saved),
            Err(Failure::Refused(refused)) => self.warn_in_overlay(&refused_words(refused)),
            Err(_) => self.warn_in_overlay(word(awaited.not_saved())),
        }
        true
    }

    /// The Store has it: open it, or say where it is. What could not be stored
    /// of it is named, since the overlay that held it is gone.
    fn show_saved(&mut self, awaited: Awaited, saved: &Saved) {
        let Awaited { home, display, .. } = awaited;
        let refused = refused_words(&saved.refused);
        let more = match refused.as_str() {
            "" => String::new(),
            refused => format!("\n{refused}"),
        };
        let said = match &awaited.into {
            Into::Document { id, .. } => {
                let intent = LauncherIntent::OpenDocument {
                    place: place(home),
                    document: id.to_storage(),
                };
                self.leave_overlay_for(Chosen::Start(home, Uuid::new_v4(), intent));
                if !refused.is_empty() {
                    let toast =
                        Toast::new(refused, None, Instant::now()).with_leading_icon(icons::WARNING);
                    self.float(toast, None, display);
                }
                return;
            }
            Into::Task { .. } => {
                let Some(receipt) = Receipt::of(awaited.id, home, saved) else {
                    return;
                };
                if awaited.open {
                    return self.open_task(&receipt);
                }
                let list = match receipt.list {
                    Some(_) => self.default_list(home.1).1,
                    None => word(Word::HomeInbox).to_owned(),
                };
                if self.launching.toasts {
                    self.close_overlay();
                    return self.offer_task(&awaited.name, &list, more, receipt, display);
                }
                fill(word(Word::LchSavedTo), &[&list])
            }
            Into::Files { .. } => {
                let place = self
                    .overlay
                    .as_ref()
                    .and_then(|surface| surface.workspace_name(home.1))
                    .unwrap_or_default();
                match saved.files.as_slice() {
                    [(_, name)] => fill(word(Word::LchFileSaved), &[&shortened(name), &place]),
                    files => {
                        let count = files.len() as u64;
                        let count = koru_i18n::number::decimal(koru_i18n::current(), count);
                        fill(word(Word::LchFilesSaved), &[&count, &place])
                    }
                }
            }
        };
        let words = said + &more;
        if self.launching.toasts {
            self.close_overlay();
            let toast = Toast::new(words, None, Instant::now()).with_leading_icon(icons::CHECK);
            self.float(toast, None, display);
        } else {
            let long = if more.is_empty() {
                SAID_SAVED
            } else {
                SAID_WAITING
            };
            self.say_in_overlay(icons::CHECK, words, Some(long));
        }
    }
}

impl Awaited {
    fn not_saved(&self) -> Word {
        if self.pasted {
            Word::LchPastedNotSaved
        } else {
            Word::LchDocumentNotSaved
        }
    }
}

/// Why files were not stored, each by name.
fn refused_words(refused: &[ImportWarning]) -> String {
    /// More than this is no longer read.
    const NAMED: usize = 3;
    let words = refused.iter().take(NAMED).map(|warning| {
        let key = match warning.code {
            Some(ImportWarningCode::FileIsNotRegularFile) => Word::ImportWarningFileNotRegular,
            Some(ImportWarningCode::FileExceedsSizeLimit) => Word::ImportWarningFileTooLarge,
            _ => Word::ImportWarningFileUnreadable,
        };
        let names: Vec<_> = warning.arguments.iter().map(String::as_str).collect();
        fill(word(key), &names)
    });
    words.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests;
