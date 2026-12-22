// SPDX-License-Identifier: MPL-2.0

//! **A Routine's instructions, as a note** (2026-11-24: "Don't display the
//! context of the routine in the context pane. Add a link to a note that
//! opens the tab and the user can edit it").
//!
//! The instructions live where the Routine lives, in the Bot's own
//! database: there is one copy, the Routine's objective, and the Bot edits
//! the same text with `edit_routine`. This tab opens it as a document —
//! the page a result opens as ([`ResultDocument`]): a private, in-memory
//! workspace nobody owns, built from the Markdown and exported back to it
//! — so it reads and types like a workspace document; only where it is
//! kept differs.
//!
//! **Saved by itself** (the person's choice, 2026-11-24): a moment after
//! the typing stops, and when the tab closes, at the revision it was read
//! at. A Bot's edit in between is not overwritten: the save is refused,
//! the tab reads the Routine again and shows the Bot's version, and says
//! so.
//!
//! Its link is its own: the Bot's tab may be closed while this one is open.
//!
//! **A seen list opens the same way** (2026-11-25): what the Bot's Routines
//! have already reported, one item per line. Its save names only what
//! changed — the lines removed and the lines added — so items the Bot adds
//! while the person edits are kept, and read in at the next quiet moment.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use koru_ai_core::bots::routines::RoutineDetailLive;
use koru_ai_core::bots::{BotCommand, BotId, BotResponse};
use koru_core::schema::WorkspaceDoc;
use koru_delegate_core::ScheduleId;
use koru_delegate_schedule::ScheduleName;
use koru_draw::ImageCache;
use koru_draw::geometry::Rect;
use koru_draw::scene;
use koru_draw::text::TextEngine;
use koru_draw::theme;
use koru_i18n::{Key as Words, Lang, t};
use koru_ui::text_field::{PAD, Typed};
use koru_ui::text_input::{InputStyle, TextInput};
use koru_workspace_host::{ImeTarget, ImeTargetId, Settings, View, WorkspaceStat};
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::CursorIcon;

use super::link::{Answer, BotsLink, Command, Failure};
use crate::result_document::ResultDocument;

/// How long the typing has to stop before the note is saved.
const QUIET: Duration = Duration::from_millis(800);
/// How long after a save that got no answer the next one goes.
const RETRY: Duration = Duration::from_secs(5);
/// How often a note with nothing unsaved is read again, for a Bot's edit.
const RECHECK: Duration = Duration::from_secs(15);
/// The header above the page: the Routine's name and the note's state.
const HEADER_H: f32 = 86.0;

/// What the note's line under the name says.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoteState {
    Loading,
    Saved,
    Saving,
    /// A save got no answer; it goes again by itself.
    Unsaved,
    /// The Bot changed the instructions first: this is its version.
    ChangedByBot,
    /// The Routine is gone, or cannot be read.
    Gone,
}

/// What the note holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoteSource {
    /// A Routine's instructions.
    Instructions(ScheduleId),
    /// One of the Bot's seen lists, by name: one item per line.
    Seen(String),
}

/// The Routine's definition an edit of its instructions is sent against.
#[derive(Clone)]
struct Definition {
    name: ScheduleName,
    recurrence: koru_recurrence::RecurrenceRule,
    revision: u32,
}

/// What the owner holds, as last read or saved.
#[derive(Clone)]
struct Held {
    /// Instructions only.
    definition: Option<Definition>,
    /// The instructions, or the list's items one per line.
    text: String,
}

/// A list's items as the page has them: one per line, trimmed, each once.
fn items(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if !out.iter().any(|seen| seen == line) {
            out.push(line.to_owned());
        }
    }
    out
}

pub(crate) struct RoutineNoteView {
    pub bot: BotId,
    pub source: NoteSource,
    /// A rename becomes part of the note on Enter or blur.
    title: String,
    rename: Option<TextInput>,
    title_hot: bool,
    ime_owner: u64,
    root: Option<PathBuf>,
    link: Option<BotsLink>,
    started: bool,
    held: Option<Held>,
    document: Option<ResultDocument>,
    seq: u64,
    reading: Option<u64>,
    /// Keep the exact submission separate from edits made while it travels.
    saving: Option<(u64, Held)>,
    typed_at: Option<Instant>,
    retry_at: Option<Instant>,
    read_at: Option<Instant>,
    state: NoteState,
    viewport: (f32, f32),
    engine: TextEngine,
    lang: Lang,
}

impl RoutineNoteView {
    pub(crate) fn new(bot: BotId, source: NoteSource, title: &str, root: Option<PathBuf>) -> Self {
        Self {
            bot,
            source,
            title: title.to_owned(),
            rename: None,
            title_hot: false,
            ime_owner: uuid::Uuid::new_v4().as_u128() as u64,
            root,
            link: None,
            started: false,
            held: None,
            document: None,
            seq: 0,
            reading: None,
            saving: None,
            typed_at: None,
            retry_at: None,
            read_at: None,
            state: NoteState::Loading,
            viewport: (0.0, 0.0),
            engine: TextEngine::new(),
            lang: crate::format::lang(),
        }
    }

    /// A note over a link a test holds the other end of.
    #[cfg(test)]
    pub(crate) fn with_link(bot: BotId, source: NoteSource, title: &str, link: BotsLink) -> Self {
        let mut view = Self::new(bot, source, title, None);
        view.started = true;
        view.link = Some(link);
        view
    }

    /// A selection being drawn in the page follows the pointer out of it.
    pub(crate) fn is_dragging(&self) -> bool {
        self.rename.as_ref().is_some_and(TextInput::is_dragging)
            || self
                .document
                .as_ref()
                .is_some_and(ResultDocument::is_dragging)
    }

    #[cfg(test)]
    pub(crate) fn state(&self) -> NoteState {
        self.state
    }

    /// The text on the page now, as it would be saved: the instructions'
    /// Markdown, or a list's lines as they are typed.
    pub(crate) fn text(&self) -> Option<String> {
        let document = self.document.as_ref()?;
        match self.source {
            NoteSource::Instructions(_) => document.markdown(),
            NoteSource::Seen(_) => document.plain_text(),
        }
    }

    /// The same text, as two copies are compared.
    fn normal(&self, text: &str) -> String {
        match self.source {
            NoteSource::Instructions(_) => text.trim().to_owned(),
            NoteSource::Seen(_) => items(text).join("\n"),
        }
    }

    fn link(&mut self) -> Option<&BotsLink> {
        if !self.started {
            self.started = true;
            self.link = BotsLink::start(self.root.clone());
        }
        self.link.as_ref()
    }

    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    /// Read the Routine: its instructions, name, timing and revision.
    fn read(&mut self, now: Instant) -> bool {
        if self.reading.is_some() {
            return false;
        }
        let seq = self.next_seq();
        let bot = self.bot;
        let command = match &self.source {
            NoteSource::Instructions(schedule) => Command::ReadRoutineDetail {
                seq,
                bot,
                schedule: *schedule,
                native_before: None,
            },
            NoteSource::Seen(list) => Command::Seen {
                seq,
                bot,
                command: Box::new(koru_api_client::bot_routines::Command::SeenItems {
                    bot,
                    list: list.clone(),
                }),
            },
        };
        let sent = self.link().is_some_and(|link| link.send(command));
        self.read_at = Some(now);
        if sent {
            self.reading = Some(seq);
        }
        sent
    }

    pub(crate) fn title(&self) -> &str {
        &self.title
    }

    fn title_rect(&self) -> Rect {
        let (x, width) = ResultDocument::text_column(self.viewport.0);
        Rect::new(x - PAD, 16., width + PAD * 2., 30.)
    }

    fn over_title(&self, x: f32, y: f32) -> bool {
        self.state != NoteState::Gone
            && self.held.as_ref().is_some_and(|h| h.definition.is_some())
            && self.title_rect().contains(x, y)
    }

    pub(crate) fn finish_title(&mut self) -> bool {
        let Some(field) = self.rename.take() else {
            return false;
        };
        if let Ok(name) = ScheduleName::new(field.value())
            && name.as_str() != self.title
        {
            self.title = name.as_str().to_owned();
            self.typed();
            self.flush();
        }
        true
    }

    fn dirty(&self) -> bool {
        self.held
            .as_ref()
            .and_then(|h| h.definition.as_ref())
            .is_some_and(|d| d.name.as_str() != self.title)
            || self.body_dirty()
    }

    fn body_dirty(&self) -> bool {
        let Some(document) = self.document.as_ref() else {
            return false;
        };
        if !document.is_edited() {
            return false;
        }
        match (&self.held, self.text()) {
            (Some(held), Some(text)) => self.normal(&text) != self.normal(&held.text),
            _ => false,
        }
    }

    /// Build the page over `text`, editable: the instructions as Markdown,
    /// a list as plain lines, so nothing in an item reads as formatting.
    fn rebuild(&mut self, text: &str) {
        let snapshot = match self.source {
            NoteSource::Instructions(_) => {
                let source = if text.trim().is_empty() { "\n" } else { text };
                koru_artifacts_ui::MarkdownDocument::of(source)
                    .ok()
                    .map(|document| document.snapshot().to_vec())
            }
            NoteSource::Seen(_) => koru_workspace_host::reading_details::plain_snapshot(text).ok(),
        };
        self.document = snapshot.and_then(|snapshot| ResultDocument::of(&snapshot, true));
        let (w, h) = self.viewport;
        if let Some(document) = self.document.as_mut() {
            document.set_viewport(w, (h - HEADER_H).max(0.0));
        }
    }

    /// Send the page as the Routine's instructions, at the revision read.
    fn save(&mut self, now: Instant) -> bool {
        let Some(mut held) = self.held.clone() else {
            return false;
        };
        let body_dirty = self.body_dirty();
        let renamed = held
            .definition
            .as_ref()
            .is_some_and(|d| d.name.as_str() != self.title);
        if !body_dirty && !renamed {
            self.typed_at = None;
            if self.state == NoteState::Saving {
                self.state = NoteState::Saved;
            }
            return false;
        }
        // A rename alone leaves the original Markdown untouched.
        let text = if body_dirty {
            let Some(text) = self.text() else {
                return false;
            };
            text
        } else {
            held.text.clone()
        };
        let seq = self.next_seq();
        let bot = self.bot;
        let command = match (&self.source, held.definition.as_mut()) {
            (NoteSource::Instructions(schedule), Some(definition)) => {
                let Ok(name) = ScheduleName::new(&self.title) else {
                    return false;
                };
                let expected_name = std::mem::replace(&mut definition.name, name);
                Command::RoutineControl {
                    seq,
                    bot,
                    schedule: *schedule,
                    command: Box::new(BotCommand::EditRoutine {
                        run: None,
                        bot_id: bot,
                        schedule_id: *schedule,
                        expected_definition_revision: definition.revision,
                        expected_name,
                        name: definition.name.clone(),
                        recurrence: definition.recurrence.clone(),
                        objective: body_dirty.then(|| text.clone()),
                    }),
                }
            }
            // Only what changed: a line gone is removed, a new line added.
            (NoteSource::Seen(list), _) => {
                let (now_items, held_items) = (items(&text), items(&held.text));
                Command::Seen {
                    seq,
                    bot,
                    command: Box::new(koru_api_client::bot_routines::Command::EditSeen {
                        id: uuid::Uuid::new_v4(),
                        bot,
                        list: list.clone(),
                        add: now_items
                            .iter()
                            .filter(|item| !held_items.contains(item))
                            .cloned()
                            .collect(),
                        remove: held_items
                            .iter()
                            .filter(|item| !now_items.contains(item))
                            .cloned()
                            .collect(),
                    }),
                }
            }
            (NoteSource::Instructions(_), None) => return false,
        };
        let sent = self.link().is_some_and(|link| link.send(command));
        self.typed_at = None;
        if sent {
            held.text = text;
            self.saving = Some((seq, held));
            self.state = NoteState::Saving;
        } else {
            self.state = NoteState::Unsaved;
            self.retry_at = Some(now + RETRY);
        }
        true
    }

    /// **Answers, and what is due**: a save once the typing has stopped, a
    /// retry after a lost answer, a fresh read while nothing is unsaved.
    /// Run for every open note, in front or not, so a note left right after
    /// typing is still saved. `true` when what the tab shows changed.
    pub(crate) fn background(&mut self, now: Instant) -> bool {
        let mut changed = self.fold_answers();
        if self.held.is_none() && self.reading.is_none() && self.state == NoteState::Loading {
            changed |= self.read(now);
        }
        if self.saving.is_none() && self.reading.is_none() && self.held.is_some() {
            let quiet = self.typed_at.is_some_and(|at| now >= at + QUIET);
            let retry = self.retry_at.is_some_and(|at| now >= at);
            if quiet || retry {
                self.retry_at = None;
                changed |= self.save(now);
            } else if self.rename.is_none()
                && self.typed_at.is_none()
                && self.retry_at.is_none()
                && self.state != NoteState::Gone
                && self.read_at.is_none_or(|at| now >= at + RECHECK)
                && !self.dirty()
            {
                self.read(now);
            }
        }
        changed
    }

    /// When [`Self::background`] has something to do next.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        if self.reading.is_some() || self.saving.is_some() {
            // An answer is on its way: soon, to collect it.
            return Some(Instant::now() + Duration::from_millis(100));
        }
        [
            self.typed_at.map(|at| at + QUIET),
            self.retry_at,
            (self.state != NoteState::Gone
                && self.rename.is_none()
                && self.typed_at.is_none()
                && self.retry_at.is_none())
            .then(|| self.read_at.map(|at| at + RECHECK))
            .flatten(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn fold_answers(&mut self) -> bool {
        let Some(link) = &self.link else {
            return false;
        };
        let mut changed = false;
        for answer in link.drain() {
            match answer {
                Answer::NativeRoutineDetail { seq, result, .. } if Some(seq) == self.reading => {
                    self.reading = None;
                    changed |= self.read_answer(result);
                }
                Answer::RoutineControl { seq, result, .. }
                    if self.saving.as_ref().is_some_and(|(asked, _)| *asked == seq) =>
                {
                    let (_, submitted) = self.saving.take().expect("checked just above");
                    changed |= self.save_answer(submitted, result);
                }
                Answer::Seen { seq, result, .. } if Some(seq) == self.reading => {
                    self.reading = None;
                    changed |= self.seen_read_answer(result);
                }
                Answer::Seen { seq, result, .. }
                    if self.saving.as_ref().is_some_and(|(asked, _)| *asked == seq) =>
                {
                    let (_, submitted) = self.saving.take().expect("checked just above");
                    changed |= self.seen_save_answer(submitted.text, result);
                }
                _ => {}
            }
        }
        changed
    }

    fn read_answer(
        &mut self,
        result: Result<koru_api_client::bot_routines::Snapshot, super::routines::ReadFailure>,
    ) -> bool {
        let Ok(snapshot) = result else {
            if self.held.is_none() {
                self.state = NoteState::Gone;
            }
            return true;
        };
        let detail = snapshot.detail;
        let RoutineDetailLive::Current {
            name,
            definition_revision,
            recurrence,
            ..
        } = detail.live
        else {
            self.state = NoteState::Gone;
            return true;
        };
        let text = detail.objective.unwrap_or_default();
        let first = self.held.is_none();
        let theirs = self
            .held
            .as_ref()
            .is_some_and(|held| held.text.trim() != text.trim());
        // Typing that has not been saved is never replaced by a read: its
        // save is what finds out whether the Bot came first.
        if self.rename.is_some() || self.dirty() || self.typed_at.is_some() {
            return false;
        }
        let renamed = name.as_str() != self.title;
        self.title = name.as_str().to_owned();
        self.held = Some(Held {
            definition: Some(Definition {
                name,
                recurrence,
                revision: definition_revision,
            }),
            text: text.clone(),
        });
        if first || theirs {
            self.rebuild(&text);
        }
        // Read again after a refused save, it is the Bot's version: the
        // line says so rather than *Saved*.
        if first && self.state != NoteState::ChangedByBot {
            self.state = NoteState::Saved;
        } else if theirs || renamed {
            self.state = NoteState::ChangedByBot;
        }
        true
    }

    fn save_answer(
        &mut self,
        mut submitted: Held,
        result: Result<BotResponse, super::routines::control::Refusal>,
    ) -> bool {
        match result {
            Ok(BotResponse::RoutineControl { control }) => {
                if let Some(definition) = submitted.definition.as_mut() {
                    definition.revision = control.definition_revision;
                }
                self.held = Some(submitted);
                self.state = if self.dirty() {
                    self.typed_at = Some(Instant::now() - QUIET);
                    NoteState::Saving
                } else {
                    NoteState::Saved
                };
            }
            Ok(_) => {
                self.state = NoteState::Unsaved;
                self.retry_at = Some(Instant::now() + RETRY);
            }
            Err(refusal) if refusal.failure == Failure::Unanswered => {
                self.state = NoteState::Unsaved;
                self.retry_at = Some(Instant::now() + RETRY);
            }
            Err(_) => {
                // Refused: the Routine moved on (the Bot edited it, or it
                // was deleted). Read it again and show what it is now.
                self.held = None;
                self.rename = None;
                self.typed_at = None;
                self.state = NoteState::Loading;
                self.document = None;
                self.reading = None;
                self.read(Instant::now());
                self.state = NoteState::ChangedByBot;
            }
        }
        true
    }

    /// A seen list as read: the Bot's additions come in at a quiet moment
    /// and are no news, so the line still says *Saved*.
    fn seen_read_answer(
        &mut self,
        result: Result<koru_api_client::bot_routines::Response, super::routines::control::Refusal>,
    ) -> bool {
        let Ok(koru_api_client::bot_routines::Response::SeenItems { items, .. }) = result else {
            if self.held.is_none() {
                self.state = NoteState::Gone;
            }
            return true;
        };
        if self.dirty() || self.typed_at.is_some() {
            return false;
        }
        let text = items.join("\n");
        let first = self.held.is_none();
        let moved = self
            .held
            .as_ref()
            .is_some_and(|held| self.normal(&held.text) != self.normal(&text));
        self.held = Some(Held {
            definition: None,
            text: text.clone(),
        });
        if first || moved {
            self.rebuild(&text);
        }
        if first {
            self.state = NoteState::Saved;
        }
        true
    }

    fn seen_save_answer(
        &mut self,
        text: String,
        result: Result<koru_api_client::bot_routines::Response, super::routines::control::Refusal>,
    ) -> bool {
        match result {
            Ok(koru_api_client::bot_routines::Response::EditedSeen { .. }) => {
                if let Some(held) = self.held.as_mut() {
                    held.text = text;
                }
                self.state = if self.dirty() {
                    self.typed_at = Some(Instant::now() - QUIET);
                    NoteState::Saving
                } else {
                    NoteState::Saved
                };
                // What the Bot added meanwhile comes in at the next read.
                self.read_at = None;
            }
            Err(refusal) if refusal.failure != Failure::Unanswered => {
                // Refused (a line too long, say): it stays on the page,
                // unsaved, and is not sent again until it is typed again.
                self.state = NoteState::Unsaved;
            }
            _ => {
                self.state = NoteState::Unsaved;
                self.retry_at = Some(Instant::now() + RETRY);
            }
        }
        true
    }

    /// The line under the name.
    fn state_words(&self) -> &'static str {
        t(
            self.lang,
            match self.state {
                NoteState::Loading => Words::BotsRoutineNoteLoading,
                NoteState::Saved => Words::BotsRoutineNoteSaved,
                NoteState::Saving => Words::BotsRoutineNoteSaving,
                NoteState::Unsaved => Words::BotsRoutineNoteUnsaved,
                NoteState::ChangedByBot => Words::BotsRoutineNoteChangedByBot,
                NoteState::Gone => match self.source {
                    NoteSource::Instructions(_) => Words::BotsRoutineNoteGone,
                    NoteSource::Seen(_) => Words::BotsSeenListGone,
                },
            },
        )
    }

    /// Whatever was typed and not yet saved goes now: the tab is closing.
    fn flush(&mut self) {
        if self.saving.is_none() && self.dirty() {
            self.save(Instant::now());
        }
    }

    fn typed(&mut self) {
        self.typed_at = Some(Instant::now());
        if matches!(self.state, NoteState::Saved | NoteState::ChangedByBot) {
            self.state = NoteState::Saving;
        }
    }
}

impl Drop for RoutineNoteView {
    /// The link's thread still answers what was queued before it was let
    /// go, so the last edit is sent rather than dropped with the tab.
    fn drop(&mut self) {
        self.finish_title();
        self.flush();
    }
}

impl View for RoutineNoteView {
    fn ime_target(&self) -> Option<ImeTarget> {
        let field = self.rename.as_ref()?;
        Some(ImeTarget {
            id: ImeTargetId {
                owner: self.ime_owner,
                control: 1,
            },
            cursor_area: field.ime_cursor_area(self.title_rect()),
        })
    }

    fn ime(
        &mut self,
        _: &mut WorkspaceDoc,
        target: ImeTargetId,
        event: &winit::event::Ime,
    ) -> bool {
        if self.ime_target().is_none_or(|t| t.id != target) {
            return false;
        }
        self.rename
            .as_mut()
            .is_some_and(|field| field.ime(&mut self.engine, event))
    }

    fn key(
        &mut self,
        _ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if let Some(field) = &mut self.rename {
            match key {
                Key::Named(NamedKey::Escape) => self.rename = None,
                Key::Named(NamedKey::Enter | NamedKey::Tab) => {
                    if ScheduleName::new(field.value()).is_ok() {
                        self.finish_title();
                    } else {
                        field.select_all(&mut self.engine);
                    }
                }
                _ => return matches!(field.key(&mut self.engine, key, text, mods), Typed::Handled),
            }
            return true;
        }
        let Some(document) = self.document.as_mut() else {
            return false;
        };
        let handled = document.key(key, text, mods);
        if handled && document.is_edited() {
            self.typed();
        }
        handled
    }

    fn mouse_down(&mut self, _ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        if self.over_title(x, y) {
            let rect = self.title_rect();
            let field = self.rename.get_or_insert_with(|| {
                TextInput::with_text(&mut self.engine, theme::role::title(), &self.title)
            });
            return field.click(&mut self.engine, rect, x, y);
        }
        let blurred = self.finish_title();
        match self.document.as_mut() {
            Some(document) if y >= HEADER_H => {
                document.mouse_down(x, y - HEADER_H, ctrl) || blurred
            }
            _ => blurred,
        }
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        self.title_hot = self.over_title(x, y);
        let rect = self.title_rect();
        if let Some(field) = &mut self.rename
            && field.is_dragging()
        {
            return field.drag(&mut self.engine, rect, x);
        }
        match self.document.as_mut() {
            Some(document) if y >= HEADER_H || document.is_dragging() => {
                document.mouse_move(x, y - HEADER_H)
            }
            _ => false,
        }
    }

    fn mouse_up(&mut self, _ws: &mut WorkspaceDoc) -> bool {
        if let Some(field) = &mut self.rename
            && field.is_dragging()
        {
            field.release();
            return true;
        }
        self.document.as_mut().is_some_and(ResultDocument::mouse_up)
    }

    fn mouse_double_click(&mut self, _ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        let rect = self.title_rect();
        if let Some(field) = &mut self.rename {
            return field.double_click(&mut self.engine, rect, x, y);
        }
        match self.document.as_mut() {
            Some(document) if y >= HEADER_H => document.mouse_double_click(x, y - HEADER_H),
            _ => false,
        }
    }

    fn set_mods(&mut self, mods: ModifiersState) {
        if let Some(document) = self.document.as_mut() {
            document.set_mods(mods);
        }
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        if let Some(document) = self.document.as_mut() {
            document.scroll_by(delta);
        }
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = (w, h);
        if let Some(document) = self.document.as_mut() {
            document.set_viewport(w, (h - HEADER_H).max(0.0));
        }
    }

    fn cursor_icon(&self) -> CursorIcon {
        if self.title_hot {
            return CursorIcon::Text;
        }
        self.document
            .as_ref()
            .map_or(CursorIcon::Default, ResultDocument::cursor_icon)
    }

    /// Not the window's document: nothing there changes this note.
    fn adopt(&mut self, _ws: &WorkspaceDoc) {}

    fn reseat(&mut self, _ws: &WorkspaceDoc) {}

    fn invalidate(&mut self) {
        if let Some(document) = self.document.as_mut() {
            document.invalidate();
        }
    }

    fn set_workspace_stats(&mut self, _stats: Vec<WorkspaceStat>) -> bool {
        false
    }

    fn animating(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(ResultDocument::is_animating)
    }

    fn maintenance_deadline(&self) -> Option<Instant> {
        self.deadline()
    }

    fn maintain(&mut self, _ws: &mut WorkspaceDoc, now: Instant) -> bool {
        self.background(now)
    }

    fn draw(
        &mut self,
        scene_out: &mut Scene,
        _ws: &koru_workspace::Workspace,
        images: &ImageCache,
        root: Affine,
        caret_on: bool,
        pointer: (f32, f32),
    ) {
        let (w, h) = self.viewport;
        let p = theme::p();
        scene::fill(scene_out, root, p.pane_bg, &scene::rect(0.0, 0.0, w, h));
        // The header sits over the page's own column, so the name lines up
        // with the text under it.
        let (x, column) = ResultDocument::text_column(w);
        let rect = self.title_rect();
        if let Some(field) = &mut self.rename {
            let style = InputStyle::bare(theme::role::title()).caret_shown(caret_on);
            let valid = ScheduleName::new(field.value()).is_ok();
            field.draw(
                scene_out,
                root,
                &mut self.engine,
                rect,
                if valid { style } else { style.invalid() },
                None,
                true,
            );
        } else {
            let title = self.engine.simple_layout_wrapped(
                &self.title,
                theme::role::title(),
                column.max(1.0),
            );
            let y = koru_ui::text_field::baseline_centred_y(&title, rect.y, rect.h);
            scene::draw_layout_first_line(scene_out, root, &title, x, y, Some(p.text));
        }
        let kind = match self.source {
            NoteSource::Instructions(_) => Words::BotsRoutineInstructions,
            NoteSource::Seen(_) => Words::BotsSeenList,
        };
        let caption = format!("{} · {}", t(self.lang, kind), self.state_words());
        let caption = self.engine.simple_layout(&caption, theme::role::meta());
        scene::draw_layout(
            scene_out,
            root,
            &caption,
            x,
            rect.y + rect.h + 8.0,
            Some(p.text_dim),
        );
        if let Some(document) = self.document.as_mut() {
            document.set_viewport(w, (h - HEADER_H).max(0.0));
            scene_out.push_clip_layer(
                vello::peniko::Fill::NonZero,
                root,
                &vello::kurbo::Rect::new(0.0, HEADER_H as f64, w as f64, h as f64),
            );
            document.draw(
                scene_out,
                images,
                root * Affine::translate((0.0, HEADER_H as f64)),
                caret_on && self.rename.is_none(),
                (pointer.0, pointer.1 - HEADER_H),
            );
            scene_out.pop_layer();
        }
    }

    fn restore(&mut self, _ws: &koru_workspace::Workspace, _settings: &Settings) {}

    fn capture(&self, _settings: &mut Settings) {}
}
