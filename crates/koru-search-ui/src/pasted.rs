// SPDX-License-Identifier: MPL-2.0

//! **Something pasted that is no word to search for**: a picture, copied
//! files, or a text too long for one line. It stands as a chip before the
//! words, which are a note about it, and the list is what it can become.
//!
//! Taking it out again writes nothing, because nothing is read or stored
//! before one of the rows is chosen.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;

use koru_clipboard::{AttachmentPayload, PngBitmap};
use koru_i18n::{Key as Word, fill, t};
use koru_keys::{ShortcutId, registry};

use crate::start::task_of;
use crate::*;

/// The most of a line that a title takes over.
const TITLE_CHARS: usize = 80;

/// Nothing a test does may read the desktop's clipboard. The feature is for
/// the tests of hosts, as in [`LauncherSurface::start_reader`].
const READS_CLIPBOARD: bool = !cfg!(any(test, feature = "no-reader"));

#[derive(Clone, PartialEq, Eq)]
pub enum Pasted {
    Picture(PngBitmap),
    Files(Vec<PathBuf>),
    Text(String),
}

/// What is in it is nobody's business in a log.
impl std::fmt::Debug for Pasted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Picture(picture) => write!(f, "Picture({}x{})", picture.width, picture.height),
            Self::Files(files) => write!(f, "Files({})", files.len()),
            Self::Text(text) => write!(f, "Text({} bytes)", text.len()),
        }
    }
}

/// What a pasted thing becomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PastedUse {
    /// A chat that has it. The note is its first message; without one the chat
    /// waits for the words.
    Chat,
    Document {
        title: String,
    },
    Task {
        title: String,
        due: Option<koru_when::When>,
    },
    /// Files of the workspace, with the note on them.
    Files,
}

/// The rows, by what they make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PastedRow {
    Chat,
    Document,
    Task,
    Files,
}

impl PastedRow {
    pub(crate) fn part(self) -> &'static str {
        match self {
            Self::Chat => "pasted-chat",
            Self::Document => "pasted-document",
            Self::Task => "pasted-task",
            Self::Files => "pasted-files",
        }
    }

    /// The chord of the tile that makes the same thing. No tile makes files.
    pub(crate) fn shortcut(self) -> ShortcutId {
        self.item()
            .map_or(ShortcutId::LaunchFiles, NewItem::shortcut)
    }

    /// The tile that makes the same thing.
    fn item(self) -> Option<NewItem> {
        match self {
            Self::Chat => Some(NewItem::Chat),
            Self::Document => Some(NewItem::Document),
            Self::Task => Some(NewItem::Task),
            Self::Files => None,
        }
    }

    pub(crate) fn glyph(self) -> char {
        self.item().map_or(icons::FOLDER, NewItem::glyph)
    }
}

impl Pasted {
    /// What it is called on its chip.
    pub fn name(&self) -> String {
        let lang = koru_i18n::current();
        match self {
            Self::Picture(_) => t(lang, Word::LchPastedImage).to_owned(),
            Self::Text(_) => t(lang, Word::LchPastedText).to_owned(),
            Self::Files(files) => match files.as_slice() {
                [file] => file_name(file),
                files => fill(
                    t(lang, Word::LchPastedFiles),
                    &[&koru_i18n::number::decimal(lang, files.len() as u64)],
                ),
            },
        }
    }

    pub(crate) fn glyph(&self) -> char {
        match self {
            Self::Picture(_) => icons::IMAGE,
            Self::Text(_) => icons::NOTE,
            Self::Files(files) => match files.as_slice() {
                [file] => koru_ui::file_icon::glyph(None, Some(&file_name(file))),
                _ => icons::FILES,
            },
        }
    }

    /// One of the words for a picture, a file, several, and text.
    fn pick(&self, picture: Word, file: Word, files: Word, text: Word) -> Word {
        match self {
            Self::Picture(_) => picture,
            Self::Files(paths) if paths.len() == 1 => file,
            Self::Files(_) => files,
            Self::Text(_) => text,
        }
    }

    pub(crate) fn heading(&self) -> Word {
        self.pick(
            Word::LchStartImage,
            Word::LchStartFile,
            Word::LchStartFiles,
            Word::LchStartText,
        )
    }

    pub(crate) fn words(&self, row: PastedRow) -> Word {
        match row {
            PastedRow::Chat => Word::LchChatAboutIt,
            PastedRow::Files => Word::LchSaveToFiles,
            PastedRow::Document => self.pick(
                Word::LchDocumentWithImage,
                Word::LchDocumentWithFile,
                Word::LchDocumentWithFiles,
                Word::LchDocumentWithText,
            ),
            PastedRow::Task => self.pick(
                Word::LchTaskWithImage,
                Word::LchTaskWithFile,
                Word::LchTaskWithFiles,
                Word::LchTaskWithText,
            ),
        }
    }

    /// What something made of it is called when there is no note.
    pub fn title(&self) -> String {
        match self {
            Self::Text(text) => title_of(text),
            _ => self.name(),
        }
    }

    /// What a pasted picture is called once it is a file.
    pub fn picture_file_name() -> String {
        koru_ai_core::attachments::screenshot_name(std::time::SystemTime::now())
    }

    /// A chat takes every picture and text, and the files an agent can read.
    fn goes_to_a_chat(&self) -> bool {
        match self {
            Self::Files(files) => files
                .iter()
                .all(|file| koru_ai_core::attachments::allowed_type(&file_name(file)).is_some()),
            _ => true,
        }
    }
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// A text's first line, without the marks that make it a heading, and
/// shortened when it goes on and on.
fn title_of(text: &str) -> String {
    let line = text.trim_start().lines().next().unwrap_or_default().trim();
    let words = line.trim_start_matches('#');
    let heading = (1..=6).contains(&(line.len() - words.len())) && words.starts_with(' ');
    let line = if heading { words.trim() } else { line };
    if line.chars().count() <= TITLE_CHARS {
        return line.to_owned();
    }
    let cut: String = line.chars().take(TITLE_CHARS).collect();
    let words = cut.rsplit_once(char::is_whitespace).map(|(words, _)| words);
    format!("{}…", words.unwrap_or(&cut).trim_end())
}

type ClipboardAnswer = Result<AttachmentPayload, koru_clipboard::Error>;

/// A clipboard being read on its own thread.
pub(crate) struct Reading(mpsc::Receiver<ClipboardAnswer>);

impl LauncherSurface {
    /// Hold `pasted` beside the words, which become a note about it. What was
    /// held before is let go.
    pub fn attach(&mut self, pasted: Pasted) {
        if self.remembered {
            // The last search, offered again, is no note.
            self.query.set_text(&mut self.engine, "");
            self.remembered = false;
        } else if self.pasted.is_none() {
            self.forget_captured();
        }
        self.close_tag_completion();
        self.close_filter_completion();
        self.menu = SearchMenu::None;
        self.pending_read = None;
        self.set_replacing(None);
        self.paste_failed = false;
        self.host_warning = None;
        self.pasted = Some(Arc::new(pasted));
        self.reset_selection();
    }

    /// What is held, if anything is.
    pub fn attached(&self) -> Option<&Arc<Pasted>> {
        self.pasted.as_ref()
    }

    /// Whether this surface holds that very one.
    pub fn holds(&self, pasted: &Arc<Pasted>) -> bool {
        self.attached()
            .is_some_and(|held| Arc::ptr_eq(held, pasted))
    }

    /// Let it go. The words are something to search for again.
    pub(crate) fn detach(&mut self) {
        if self.pasted.take().is_some() {
            // Why it was not saved is about it.
            self.host_warning = None;
            self.query_changed("");
        }
    }

    /// The paste chord. `false` leaves the words on the clipboard to the box.
    pub(crate) fn paste(&mut self) -> bool {
        if !READS_CLIPBOARD || !self.launches() || self.needs_profile() {
            return false;
        }
        self.paste_failed = false;
        if let Some(text) = koru_ui::clipboard::plain() {
            return self.paste_text(text);
        }
        let (answer, reading) = mpsc::channel();
        let limits = koru_clipboard::ImageLimits::default();
        let spawned = koru_clipboard::spawn_attachment_read(limits, move |read| {
            let _ = answer.send(read);
        });
        if spawned.is_ok() {
            self.reading_clipboard = Some(Reading(reading));
        }
        true
    }

    /// Text from the clipboard: held when it is long, and the box's when not.
    pub(crate) fn paste_text(&mut self, text: String) -> bool {
        let long = koru_ui::clipboard::is_more_than_a_line(&text);
        if long {
            self.attach(Pasted::Text(text));
        }
        long
    }

    /// Whether the clipboard is still being read.
    pub(crate) fn reads_clipboard(&self) -> bool {
        self.reading_clipboard.is_some()
    }

    /// Take what the clipboard held, once it is read.
    pub(crate) fn poll_clipboard(&mut self) -> bool {
        let Some(Reading(reading)) = &self.reading_clipboard else {
            return false;
        };
        let read = match reading.try_recv() {
            Ok(read) => read,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Ok(AttachmentPayload::Empty),
        };
        self.reading_clipboard = None;
        self.take_clipboard(read)
    }

    pub(crate) fn take_clipboard(&mut self, read: ClipboardAnswer) -> bool {
        // Something else was started meanwhile.
        if self.progress.is_some() {
            return false;
        }
        match read {
            Ok(AttachmentPayload::Bitmap(picture)) => self.attach(Pasted::Picture(picture)),
            Ok(AttachmentPayload::Files(files)) if !files.is_empty() => {
                self.attach(Pasted::Files(files));
            }
            Ok(_) => return false,
            Err(_) => self.paste_failed = true,
        }
        true
    }

    /// What it can become, the likeliest first.
    pub(crate) fn pasted_rows(&self) -> Vec<PastedRow> {
        let Some(pasted) = self.attached() else {
            return Vec::new();
        };
        let mut rows = vec![PastedRow::Chat, PastedRow::Document, PastedRow::Task];
        match **pasted {
            Pasted::Picture(_) => rows.push(PastedRow::Files),
            Pasted::Files(_) => rows.insert(0, PastedRow::Files),
            Pasted::Text(_) => {}
        }
        rows.retain(|row| {
            row.item().is_none_or(NewItem::offered)
                && (*row != PastedRow::Chat || pasted.goes_to_a_chat())
        });
        rows
    }

    /// What was written about it.
    pub(crate) fn note(&self) -> String {
        self.query.raw_text().trim().to_owned()
    }

    /// What `row` makes, worded.
    pub(crate) fn pasted_use(&self, row: PastedRow) -> PastedUse {
        let note = self.note();
        let titled = || match self.attached() {
            Some(pasted) if note.is_empty() => pasted.title(),
            _ => note.clone(),
        };
        match row {
            PastedRow::Chat => PastedUse::Chat,
            PastedRow::Files => PastedUse::Files,
            PastedRow::Document => PastedUse::Document { title: titled() },
            // Only what the person wrote here is read for a date.
            PastedRow::Task if note.is_empty() => PastedUse::Task {
                title: titled(),
                due: None,
            },
            PastedRow::Task => match task_of(&note, (self.clock)()) {
                Create::Task { title, due } => PastedUse::Task { title, due },
                _ => unreachable!("a task was asked for"),
            },
        }
    }

    /// Ask the host for it. It stays held until the host says it is done with
    /// it ([`clear_words`](Self::clear_words)), so a save that fails loses
    /// nothing.
    pub(crate) fn use_pasted(&mut self, row: PastedRow, disposition: Disposition) {
        let Some(pasted) = self.pasted.clone() else {
            return;
        };
        self.action = Some(LauncherAction::Pasted {
            pasted,
            into: self.pasted_use(row),
            note: self.note(),
            disposition,
        });
    }

    /// The row a chord names while something is held.
    pub(crate) fn chord_row(
        &self,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Option<PastedRow> {
        self.pasted_rows()
            .into_iter()
            .find(|row| registry::get(row.shortcut()).chord.matches(key, text, mods))
    }
}
