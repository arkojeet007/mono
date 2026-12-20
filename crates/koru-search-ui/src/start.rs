// SPDX-License-Identifier: MPL-2.0

//! **What can be started from here**: the six New tiles, the commands a person
//! can type the name of, and what the typed words can become.

use std::sync::OnceLock;

use koru_i18n::{Key as Word, fill, t};
use koru_keys::{Section as HintSection, ShortcutId, registry, show_hint};

use crate::*;

/// One of the New tiles. Their order is the grid's, two to a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewItem {
    Document,
    Chat,
    Task,
    Bot,
    Shell,
    AgentTerminal,
}

impl NewItem {
    pub const ALL: [Self; 6] = [
        Self::Document,
        Self::Chat,
        Self::Task,
        Self::Bot,
        Self::Shell,
        Self::AgentTerminal,
    ];

    /// Whether this build has it. A document and a shell are always there.
    pub fn offered(self) -> bool {
        match self {
            Self::Document | Self::Shell => true,
            Self::Chat => koru_features::ai(),
            Self::Task => koru_features::tasks(),
            Self::Bot => koru_features::bots(),
            Self::AgentTerminal => koru_features::agents(),
        }
    }

    pub fn shortcut(self) -> ShortcutId {
        match self {
            Self::Document => ShortcutId::LaunchDocument,
            Self::Chat => ShortcutId::LaunchChat,
            Self::Task => ShortcutId::LaunchTask,
            Self::Bot => ShortcutId::LaunchBot,
            Self::Shell => ShortcutId::LaunchShell,
            Self::AgentTerminal => ShortcutId::LaunchAgentTerminal,
        }
    }

    /// The tile's key part, one word of code.
    pub(crate) fn part(self) -> &'static str {
        match self {
            Self::Document => "new-document",
            Self::Chat => "new-chat",
            Self::Task => "new-task",
            Self::Bot => "new-bot",
            Self::Shell => "new-shell",
            Self::AgentTerminal => "new-agent-terminal",
        }
    }

    pub(crate) fn glyph(self) -> char {
        match self {
            Self::Document => icons::DOCUMENT,
            Self::Chat => icons::CHAT_CIRCLE,
            Self::Task => icons::CHECK_SQUARE,
            Self::Bot => icons::ROBOT,
            Self::Shell => icons::TERMINAL,
            Self::AgentTerminal => icons::CODE,
        }
    }

    /// Its name, and the line under it where there is room for one.
    pub(crate) fn words(self) -> (Word, Word) {
        match self {
            Self::Document => (Word::LauncherDocument, Word::LchDocumentSub),
            Self::Chat => (Word::LauncherChat, Word::LchChatSub),
            Self::Task => (Word::LauncherTask, Word::LchTaskSub),
            Self::Bot => (Word::LchBot, Word::LchBotSub),
            Self::Shell => (Word::LchShell, Word::LchShellSub),
            Self::AgentTerminal => (Word::LchAgentTerminal, Word::LchAgentTerminalSub),
        }
    }
}

/// Something a person can do by typing its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    NewShell,
    NewBot,
    NewAgentTerminal,
    NewCanvas,
    Socials,
    Import,
    Welcome,
}

impl Command {
    pub const ALL: [Self; 7] = [
        Self::NewShell,
        Self::NewBot,
        Self::NewAgentTerminal,
        Self::NewCanvas,
        Self::Socials,
        Self::Import,
        Self::Welcome,
    ];

    pub fn offered(self) -> bool {
        match self {
            Self::NewShell | Self::Import | Self::Welcome => true,
            Self::NewBot => NewItem::Bot.offered(),
            Self::NewAgentTerminal => NewItem::AgentTerminal.offered(),
            Self::NewCanvas => koru_features::canvas(),
            Self::Socials => koru_features::socials(),
        }
    }

    pub(crate) fn part(self) -> &'static str {
        match self {
            Self::NewShell => "command-shell",
            Self::NewBot => "command-bot",
            Self::NewAgentTerminal => "command-agent-terminal",
            Self::NewCanvas => "command-canvas",
            Self::Socials => "command-socials",
            Self::Import => "command-import",
            Self::Welcome => "command-welcome",
        }
    }

    pub(crate) fn glyph(self) -> char {
        match self {
            Self::NewShell => NewItem::Shell.glyph(),
            Self::NewBot => NewItem::Bot.glyph(),
            Self::NewAgentTerminal => NewItem::AgentTerminal.glyph(),
            Self::NewCanvas => icons::CANVAS,
            Self::Socials => icons::CHATS_CIRCLE,
            Self::Import => icons::IMPORT,
            Self::Welcome => icons::SPARKLE,
        }
    }

    pub(crate) fn name(self) -> Word {
        match self {
            Self::NewShell => Word::LchNewShell,
            Self::NewBot => Word::LchNewBot,
            Self::NewAgentTerminal => Word::LchNewAgentTerminal,
            Self::NewCanvas => Word::LchNewCanvas,
            Self::Socials => Word::LchSocials,
            Self::Import => Word::LchImport,
            Self::Welcome => Word::LchWelcome,
        }
    }
}

/// What the host's own rows are, beside what the Store found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Offered {
    Place(Place),
    Command(Command),
}

/// A row the typed words can become, ready to be shown.
pub(crate) struct CreateRow {
    pub create: Create,
    pub part: &'static str,
    /// The tile that makes the same thing, and so whose chord does.
    pub item: NewItem,
    pub title: String,
    /// The date read from the end of the words.
    pub due: Option<String>,
    /// Where it goes.
    pub place: String,
}

impl LauncherSurface {
    /// The tiles on the start page; none until a host in the app offers them.
    pub(crate) fn tiles(&self) -> Vec<NewItem> {
        if self.new_defaults.is_none() || self.needs_profile() {
            return Vec::new();
        }
        NewItem::ALL
            .into_iter()
            .filter(|item| item.offered())
            .collect()
    }

    /// The quiet word at a tile's end: what it starts by default.
    pub(crate) fn tile_default(&self, item: NewItem) -> String {
        let Some(defaults) = &self.new_defaults else {
            return String::new();
        };
        match item {
            NewItem::Task => defaults.task_list.clone(),
            NewItem::Shell => defaults.shell.clone(),
            NewItem::AgentTerminal => defaults
                .agent_terminal
                .clone()
                .unwrap_or_else(|| t(koru_i18n::current(), Word::LchSetUp).to_owned()),
            NewItem::Document | NewItem::Chat | NewItem::Bot => String::new(),
        }
    }

    pub(crate) fn tile_chord(&self, item: NewItem) -> Option<String> {
        show_hint(item.shortcut(), HintSection::Menu)
    }

    /// Work out what the host and the commands answer to the typed words. They
    /// are in memory, so they are there before the Store has answered and while
    /// it cannot.
    pub(crate) fn match_offers(&mut self) {
        let query = self.query.raw_text().trim().to_owned();
        self.leading.clear();
        self.trailing.clear();
        if query.is_empty() {
            return;
        }
        let scoped = match &self.scope {
            SearchScope::Workspace { workspace, .. } => Some(*workspace),
            SearchScope::Global => None,
        };
        self.leading = self
            .places
            .iter()
            .filter(|place| {
                scoped.is_none() || place.workspace.is_none() || place.workspace == scoped
            })
            .filter(|place| place_spans(&place.name, &query).is_some())
            .cloned()
            .map(Offered::Place)
            .collect();
        if self.new_defaults.is_some() {
            let lang = koru_i18n::current();
            self.trailing.extend(
                Command::ALL
                    .into_iter()
                    .filter(|command| command.offered())
                    .filter(|command| place_spans(t(lang, command.name()), &query).is_some())
                    .map(Offered::Command),
            );
        }
        if let Some(host) = &self.host {
            self.trailing
                .extend(host.settings(&query).into_iter().map(Offered::Place));
        }
    }

    /// Whether the typed words can become something here.
    pub(crate) fn create_shown(&self) -> bool {
        self.new_defaults.is_some() && self.typed_words().is_some()
    }

    /// What they can become, the likeliest first.
    pub(crate) fn create_rows(&self) -> Vec<CreateRow> {
        if !self.create_shown() {
            return Vec::new();
        }
        let Some(words) = self.typed_words() else {
            return Vec::new();
        };
        let lang = koru_i18n::current();
        let mut rows = Vec::new();
        if NewItem::Task.offered() {
            let now = (self.clock)();
            let create = task_of(&words, now);
            let Create::Task { title, due } = &create else {
                unreachable!("a task was asked for");
            };
            rows.push(CreateRow {
                title: fill(t(lang, Word::LchNewTaskNamed), &[title]),
                due: due.map(|due| due_words(due, now)),
                part: "create-task",
                item: NewItem::Task,
                place: self.tile_default(NewItem::Task),
                create,
            });
        }
        rows.push(CreateRow {
            title: fill(t(lang, Word::LchNewDocumentNamed), &[&words]),
            due: None,
            part: "create-document",
            item: NewItem::Document,
            place: String::new(),
            create: Create::Document {
                title: words.clone(),
            },
        });
        if NewItem::Chat.offered() {
            rows.push(CreateRow {
                title: fill(t(lang, Word::LchAskNamed), &[&words]),
                due: None,
                part: "create-ask",
                item: NewItem::Chat,
                place: String::new(),
                create: Create::Ask { text: words },
            });
        }
        rows
    }

    /// How many rows [`create_rows`](Self::create_rows) has, without wording
    /// them.
    pub(crate) fn create_count(&self) -> usize {
        if !self.create_shown() {
            return 0;
        }
        1 + usize::from(NewItem::Task.offered()) + usize::from(NewItem::Chat.offered())
    }

    /// A tile pressed, or its chord. **Words typed this time go with it**, the
    /// way the row that shows the chord takes them: a document and a task as
    /// their name, a chat as its question. The last search offered again is not
    /// such words.
    pub(crate) fn start(&mut self, item: NewItem, disposition: Disposition) {
        let words = self.typed_words();
        if words.is_some() {
            self.forget_captured();
        }
        self.action = Some(match (item, words) {
            (NewItem::Document, Some(title)) => LauncherAction::Create {
                create: Create::Document { title },
                disposition,
            },
            (NewItem::Task, Some(words)) => LauncherAction::Create {
                create: task_of(&words, (self.clock)()),
                disposition,
            },
            (NewItem::Chat, Some(text)) => LauncherAction::Create {
                create: Create::Ask { text },
                disposition,
            },
            (item, words) => LauncherAction::New {
                item,
                words,
                disposition,
            },
        });
    }

    /// The tile a chord names, while there are tiles.
    pub(crate) fn chord_item(
        &self,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Option<NewItem> {
        self.tiles().into_iter().find(|item| {
            registry::get(item.shortcut())
                .chord
                .matches(key, text, mods)
        })
    }
}

/// `words` as a task: its title, and the date at its end.
pub(crate) fn task_of(words: &str, now: chrono::NaiveDateTime) -> Create {
    use koru_ui::dates::{phrase_language, typed_date_order};
    static ORDER: OnceLock<koru_when::DateOrder> = OnceLock::new();
    let order = *ORDER.get_or_init(|| {
        typed_date_order(&koru_i18n::time::LocaleFormat::for_system(
            koru_window::system_locale::system_locale().as_deref(),
            None,
        ))
    });
    let split = koru_when::split_due_phrase(
        words,
        koru_when::Reference::without_selection(now),
        order,
        phrase_language(koru_i18n::current()),
    );
    match split {
        Some(split) => Create::Task {
            title: split.title,
            due: Some(split.due),
        },
        None => Create::Task {
            title: words.to_owned(),
            due: None,
        },
    }
}

/// A due date on a chip: today and tomorrow by name, another day as a date,
/// and the time when there is one.
pub(crate) fn due_words(due: koru_when::When, now: chrono::NaiveDateTime) -> String {
    use chrono::{Datelike, Timelike};
    let lang = koru_i18n::current();
    let (day, time) = match due {
        koru_when::When::Date(day) => (day, None),
        koru_when::When::Wall(wall) => (wall.date(), Some(wall.time())),
    };
    let words = match day.signed_duration_since(now.date()).num_days() {
        0 => t(lang, Word::A11yTaskBucketToday).to_owned(),
        1 => t(lang, Word::LchTomorrow).to_owned(),
        _ => koru_i18n::time::absolute_date(
            lang,
            koru_i18n::time::DateTimeParts {
                year: day.year(),
                month: day.month() as u8,
                day: day.day() as u8,
                hour: 0,
                minute: 0,
                second: 0,
            },
            day.year() != now.year(),
        ),
    };
    match time {
        Some(time) => format!("{words} {:02}:{:02}", time.hour(), time.minute()),
        None => words,
    }
}
