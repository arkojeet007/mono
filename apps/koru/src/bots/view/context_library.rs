// SPDX-License-Identifier: MPL-2.0

//! Floating Bot chat D15 supersedes the three-tab layout below. With
//! `bots.threads`, Chats lists threads under their Bot and the panel has
//! Routines and Artifacts. The Threads tab is for legacy services only.
//!
//! **The Bot panel: Threads, Routines and Artifacts** (Steven, 2026-11-24: "the
//! routines tab and artifacts (not library)"). Artifacts lists what the Bot
//! has made, newest first, each opening its page; the Library (Role,
//! Knowledge, Memory) lives in the Bot's settings. BotView keeps the
//! readers; this surface owns just layout and transient interaction in
//! window coordinates.
use super::{BotView, controls::ButtonLeaf};
use crate::panes::context::Section;
use koru_ai_core::bots::{BotId, BotLifecycle, BotPage};
use koru_draw::el::{
    El, Frame, FrameCx, Interaction, Key, Role, TextCache, col, leaf, row, scroll_y, text,
};
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme::{Ink, Space, roles};
use koru_i18n::{Key as Words, Lang, t};
use koru_ui::button::ActionStyle;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use winit::keyboard::{Key as InputKey, ModifiersState, NamedKey};

pub(crate) const SURFACE: &str = "bot-context-library";
pub(crate) const BODY: Key = Key::surface(SURFACE, "body");
pub(crate) const AVATAR: Key = Key::surface(SURFACE, "avatar");
pub(crate) const BOT_NAME: Key = Key::surface(SURFACE, "bot-name");
pub(crate) const CHAT_MENU: Key = Key::surface(SURFACE, "chat-menu");
pub(crate) const RELOAD: Key = Key::surface(SURFACE, "reload");
pub(crate) const THREADS_SECTION: Key = Key::surface(SURFACE, "section-threads");
pub(crate) const ARTIFACTS_SECTION: Key = Key::surface(SURFACE, "section-artifacts");
pub(crate) const ROUTINES_SECTION: Key = Key::surface(SURFACE, "section-routines");
const SECTIONS: Key = Key::surface(SURFACE, "sections");
#[cfg(all(windows, feature = "cloud-bot-preview"))]
pub(crate) const PREVIEW: Key = Key::surface(SURFACE, "preview");
#[cfg(all(windows, feature = "cloud-bot-preview"))]
const CONTROL: Key = Key::surface(SURFACE, "take-control");
pub(crate) const PROFILE_SECTION: Key = Key::surface(SURFACE, "section-profile");
const SETTINGS: Key = Key::surface(SURFACE, "profile-settings");
pub(crate) const MOVE: Key = Key::surface(SURFACE, "profile-move");
pub(crate) const SECTIONS_ORDER: &[Section] = &[
    Section::Threads,
    Section::Routines,
    Section::Artifacts,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    Section::BotProfile,
];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Profile {
    pub workspace: Option<String>,
    pub model: String,
    pub location: (&'static str, &'static str),
    pub move_label: &'static str,
    pub placed: bool,
    pub enabled: bool,
}
static NEXT_OCCURRENCE: AtomicU64 = AtomicU64::new(1);
/// A row that opens: lit under the pointer, ringed under the keyboard.
static ROW_STATES: koru_draw::el::StateRecipe = koru_draw::el::StateRecipe {
    name: "bot panel row",
    base: koru_draw::el::Look::NONE,
    selected: koru_draw::el::Look::NONE,
    hover: koru_draw::el::Look::bg(koru_draw::theme::Surface::Hover),
    pressed: koru_draw::el::Look::NONE,
    selected_hover: koru_draw::el::Look::NONE,
    selected_pressed: koru_draw::el::Look::NONE,
    disabled: koru_draw::el::Look::NONE,
    focus: Some(koru_draw::el::Ring::Line(koru_draw::theme::Line::Focus)),
};
pub(super) fn mint_instance() -> u64 {
    NEXT_OCCURRENCE.fetch_add(1, Ordering::Relaxed)
}

/// One thing the Bot made, as its row shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Page {
    pub key: Key,
    /// Its page, when it has one to open (a task has none here).
    pub page: Option<BotPage>,
    pub label: String,
    /// "Doc · from Weekly market digest · today".
    pub detail: String,
    pub kind: koru_ai_core::bots::BotArtifactKind,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Data {
    pub ranked: bool,
    pub tab: u64,
    pub instance: u64,
    pub revision: u64,
    pub bot: BotId,
    pub name: String,
    pub avatar: u8,
    pub lang: Lang,
    pub pages: Vec<Page>,
    threads: Vec<(koru_ai_core::ChatId, String, koru_chats_ui::ChatStatus)>,
    pub current: koru_ai_core::ChatId,
    more: bool,
    retry: bool,
    pub notices: Vec<String>,
    pub loading: bool,
    pub section: Section,
    pub routines: Option<super::context_routines::Data>,
    pub profile: Option<Profile>,
    pub pod_name: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    Control(BotId),
    Settings(BotId),
    Move(BotId, bool),
    ChatMenu,
    Section(Section),
    Routine(super::context_routines::Action),
    Open(BotPage),
    Thread(koru_ai_core::ChatId),
    MoreThreads,
    RetryThreads,
    Reload,
    Escape,
}

impl BotView {
    pub(crate) fn context_subject(&self, tab: u64) -> Option<Data> {
        let bot = self.settings.bot()?;
        if self.create.is_some()
            || self.load == super::Load::Denied
            || bot.lifecycle == BotLifecycle::Trashed
            || self.facts.as_ref().is_some_and(|facts| facts.trashed)
        {
            return None;
        }
        Some(Data {
            ranked: self.ranked_threads(),
            tab,
            instance: self.context_instance,
            revision: bot.revision,
            bot: bot.id,
            name: self.marked_name(&bot.config.name),
            avatar: bot.avatar(),
            lang: self.lang,
            pages: Vec::new(),
            threads: Vec::new(),
            current: self.chat,
            more: false,
            retry: false,
            notices: Vec::new(),
            loading: false,
            section: Section::Artifacts,
            routines: None,
            profile: None,
            pod_name: None,
        })
    }
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(crate) fn context_profile(&self, tab: u64) -> Option<Data> {
        let mut data = self.context_subject(tab)?;
        let bot = self.settings.bot()?;
        data.section = Section::BotProfile;
        data.profile = Some(Profile {
            workspace: self.home_name(),
            model: bot.config.model.requested_model.clone(),
            location: ("", ""),
            move_label: "",
            placed: false,
            enabled: false,
        });
        Some(data)
    }
    pub(crate) fn context_identity(
        &self,
        tab: u64,
        section: Section,
    ) -> Option<(u64, BotId, u64, u64, Section, Option<u64>)> {
        let subject = self.context_subject(tab)?;
        let (revision, section, routines_revision) = match section {
            Section::Threads => (subject.revision, Section::Threads, None),
            Section::BotProfile => (subject.revision, Section::BotProfile, None),
            Section::Routines => (
                subject.revision,
                Section::Routines,
                Some(self.routines.revision),
            ),
            _ => (
                subject
                    .revision
                    .wrapping_add(self.artifacts.generation() << 32),
                Section::Artifacts,
                None,
            ),
        };
        Some((
            subject.tab,
            subject.bot,
            subject.instance,
            revision,
            section,
            routines_revision,
        ))
    }
    pub(crate) fn context_threads(&self, tab: u64) -> Option<Data> {
        let mut data = self.context_subject(tab)?;
        data.section = Section::Threads;
        let list = &self.conversations;
        data.threads = list
            .titles()
            .into_iter()
            .zip(list.listed())
            .map(|((id, mut title), chat)| {
                if title == t(data.lang, Words::ChatsNew) && chat.created_at.millis() > 0 {
                    let created =
                        crate::format::absolute_local(data.lang, chat.created_at.millis());
                    if !created.is_empty() {
                        title.push_str(" · ");
                        title.push_str(&created);
                    }
                }
                (id, title, list.surface.status(id))
            })
            .collect();
        data.more = list.has_more();
        data.loading = list.load() == super::conversations::Load::Loading;
        data.retry = list.load() == super::conversations::Load::Unavailable;
        if let Some(key) = list.notice() {
            data.notices.push(t(data.lang, key).into());
        }
        Some(data)
    }
    pub(crate) fn context_library_shown(&self) -> bool {
        self.context_library_visible
    }
    pub(crate) fn context_library_data(&self, tab: u64) -> Option<Data> {
        use koru_ai_core::bots::BotArtifactKind;
        let mut data = self.context_subject(tab)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let pages = self
            .artifacts
            .items()
            .iter()
            .map(|artifact| {
                let kind = t(
                    self.lang,
                    match artifact.kind {
                        BotArtifactKind::Page => Words::BotsArtifactDoc,
                        BotArtifactKind::Table => Words::BotsArtifactTable,
                        BotArtifactKind::Task => Words::BotsArtifactTask,
                    },
                );
                let source = match &artifact.routine {
                    Some(routine) => {
                        koru_i18n::fill(t(self.lang, Words::BotsArtifactFromRoutine), &[routine])
                    }
                    None => t(self.lang, Words::BotsArtifactFromChat).to_owned(),
                };
                let when = koru_i18n::time::relative_long(self.lang, artifact.saved_at_ms, now);
                Page {
                    key: Key::model(artifact.id.as_u128(), "context-artifact"),
                    page: artifact
                        .workspace
                        .zip(artifact.document)
                        .map(|(workspace, document)| BotPage {
                            workspace,
                            document,
                        }),
                    label: if artifact.title.trim().is_empty() {
                        t(self.lang, Words::AiDocumentLinkUntitled).to_owned()
                    } else {
                        artifact.title.clone()
                    },
                    detail: format!("{kind} · {source} · {when}"),
                    kind: artifact.kind,
                }
            })
            .collect::<Vec<_>>();
        let mut notices = Vec::new();
        if self.artifacts.failed() {
            notices.push(self.words(Words::BotsArtifactsUnavailable));
        } else if self.artifacts.loading() {
            notices.push(self.words(Words::BotsLoading));
        } else if pages.is_empty() {
            notices.push(self.words(Words::BotsArtifactsEmpty));
        } else if self.artifacts.more() {
            // Never a silent cut: the list says it holds the newest.
            notices.push(koru_i18n::fill(
                t(self.lang, Words::BotsArtifactsNewest),
                &[&pages.len().to_string()],
            ));
        }
        // Rows read again may be other rows: a new revision retires a press
        // and an accessibility occurrence made on the old ones.
        data.revision = data
            .revision
            .wrapping_add(self.artifacts.generation() << 32);
        data.pages = pages;
        data.notices = notices;
        data.loading = self.artifacts.loading();
        Some(data)
    }
    pub(crate) fn show_context_library(&mut self, visible: bool) -> bool {
        if self.context_library_visible == visible {
            return false;
        }
        self.context_library_visible = visible;
        if visible {
            self.artifacts.owe_read();
        }
        true
    }
    pub(crate) fn perform_context_library(&mut self, action: Action) -> bool {
        let Some(data) = self.context_library_data(0) else {
            return false;
        };
        match action {
            Action::ChatMenu
            | Action::Section(_)
            | Action::Routine(_)
            | Action::Move(..)
            | Action::Settings(_) => false,
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Action::Control(_) => false,
            Action::Thread(chat) => {
                if !self.conversations.listed().iter().any(|c| c.id == chat) {
                    return false;
                }
                self.request_conversation_open(chat)
            }
            Action::MoreThreads => self.more_conversations(),
            Action::RetryThreads => {
                self.conversations.owe_read();
                true
            }
            Action::Open(page) => {
                if !data.pages.iter().any(|p| p.page.as_ref() == Some(&page)) {
                    return false;
                }
                self.role_request = Some(page);
                true
            }
            Action::Reload => {
                self.artifacts.owe_read();
                true
            }
            Action::Escape => self.release_keyboard(),
        }
    }
}

#[derive(PartialEq)]
struct LayoutKey {
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    preview: Option<blake3::Hash>,
    area: [u32; 4],
    scroll: u32,
    hot: Option<Key>,
    pressed: Option<Key>,
    focus: Option<Key>,
    floating: bool,
    profile: koru_draw::theme::Profile,
    font: koru_draw::theme::FontChoice,
    density: koru_draw::theme::Density,
    palette_ptr: usize,
}

struct CachedLayout {
    key: LayoutKey,
    data: Data,
    tree: El,
    frame: Frame,
}

pub(crate) struct Surface {
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(crate) preview: crate::cloud_desktop::preview::Preview,
    pub(crate) live_face: Option<crate::bots::faces::LiveFacePose>,
    pub data: Option<Data>,
    pub area: Rect,
    pub focus: Option<Key>,
    pub hot: Option<Key>,
    pub pressed: Option<Key>,
    pub scroll: f32,
    pub floating: bool,
    pub drag: Option<f32>,
    cache: RefCell<TextCache>,
    cached_frame: RefCell<Option<CachedLayout>>,
    #[cfg(test)]
    layout_builds: std::cell::Cell<usize>,
    occurrences: HashMap<Key, u64>,
}
impl Default for Surface {
    fn default() -> Self {
        Self {
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            preview: Default::default(),
            live_face: None,
            data: None,
            area: Rect::new(0.0, 0.0, 0.0, 0.0),
            focus: None,
            hot: None,
            pressed: None,
            scroll: 0.0,
            floating: false,
            drag: None,
            cache: RefCell::default(),
            cached_frame: RefCell::new(None),
            #[cfg(test)]
            layout_builds: std::cell::Cell::new(0),
            occurrences: HashMap::new(),
        }
    }
}
impl Surface {
    pub(crate) fn update(&mut self, data: Option<Data>, area: Rect, floating: bool) -> bool {
        let switched = self.data.as_ref().map(|d| (d.tab, d.bot, d.instance))
            != data.as_ref().map(|d| (d.tab, d.bot, d.instance))
            || self.data.as_ref().map(|d| d.section) != data.as_ref().map(|d| d.section);
        let revision = |d: &Data| (d.revision, d.routines.as_ref().map(|r| r.revision));
        let revised = self.data.as_ref().map(revision) != data.as_ref().map(revision)
            || self.data.as_ref().and_then(|d| d.pod_name.as_ref())
                != data.as_ref().and_then(|d| d.pod_name.as_ref())
            || self.data.as_ref().and_then(|d| d.profile.as_ref())
                != data.as_ref().and_then(|d| d.profile.as_ref());
        let changed = self.data != data || self.area != area || self.floating != floating;
        if switched {
            self.focus = None;
            self.hot = None;
            self.pressed = None;
            self.drag = None;
            self.scroll = 0.0;
            self.occurrences.clear();
        }
        if revised {
            self.pressed = None;
            self.drag = None;
            self.hot = None;
            self.occurrences.clear();
        }
        self.data = data;
        self.area = area;
        self.floating = floating;
        if self.data.is_none() {
            *self.cached_frame.borrow_mut() = None;
        }
        let mut keys = self.keys();
        if let Some(routines) = self.data.as_ref().and_then(|d| d.routines.as_ref()) {
            keys.extend(routines.all_keys());
        }
        if self.data.as_ref().is_some_and(|d| d.routines.is_none()) && !keys.contains(&RELOAD) {
            keys.push(RELOAD);
        }
        self.occurrences
            .retain(|key, _| *key == BODY || keys.contains(key));
        for key in std::iter::once(BODY).chain(keys.iter().copied()) {
            self.occurrences
                .entry(key)
                .or_insert_with(|| NEXT_OCCURRENCE.fetch_add(1, Ordering::Relaxed));
        }
        if self.focus.is_some_and(|key| !keys.contains(&key)) {
            self.focus = None;
        }
        if self.pressed.is_some_and(|key| !keys.contains(&key)) {
            self.pressed = None;
        }
        changed
    }
    pub(crate) fn occurrence(&self, key: Key) -> Option<u64> {
        self.occurrences.get(&key).copied()
    }
    pub(crate) fn key_for_occurrence(&self, id: u64) -> Option<Key> {
        self.occurrences
            .iter()
            .find_map(|(key, found)| (*found == id).then_some(*key))
    }
    pub(crate) fn keys(&self) -> Vec<Key> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let mut keys = vec![CHAT_MENU];
        if !data.ranked {
            keys.push(THREADS_SECTION);
        }
        keys.extend([ROUTINES_SECTION, ARTIFACTS_SECTION]);
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        keys.push(PROFILE_SECTION);
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if data.profile.is_none() && self.preview.revision().is_some() {
            keys.insert(0, CONTROL);
        }
        if let Some(profile) = &data.profile {
            keys.push(SETTINGS);
            if profile.enabled {
                keys.push(MOVE);
            }
            return keys;
        }
        if data.section == Section::Threads {
            keys.extend(
                data.threads
                    .iter()
                    .map(|(id, _, _)| super::list::conversation_key(*id)),
            );
            if data.retry {
                keys.push(RELOAD);
            } else if data.more && !data.loading {
                keys.push(super::list::MORE_CONVERSATIONS);
            }
            return keys;
        }
        if let Some(routines) = &data.routines {
            keys.extend(routines.keys());
            return keys;
        }
        keys.extend(
            data.pages
                .iter()
                .filter(|p| p.page.is_some())
                .map(|p| p.key),
        );
        if data
            .notices
            .iter()
            .any(|n| n == t(data.lang, Words::BotsArtifactsUnavailable))
        {
            keys.push(RELOAD);
        }
        keys
    }
    pub(crate) fn action(&self, key: Key) -> Option<Action> {
        let data = self.data.as_ref()?;
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if key == CONTROL && data.profile.is_none() && self.preview.revision().is_some() {
            return Some(Action::Control(data.bot));
        }
        if key == CHAT_MENU {
            return Some(Action::ChatMenu);
        }
        if key == THREADS_SECTION && !data.ranked {
            return Some(Action::Section(Section::Threads));
        }
        if key == ARTIFACTS_SECTION {
            return Some(Action::Section(Section::Artifacts));
        }
        if key == ROUTINES_SECTION {
            return Some(Action::Section(Section::Routines));
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if key == PROFILE_SECTION {
            return Some(Action::Section(Section::BotProfile));
        }
        if let Some(profile) = &data.profile {
            return match key {
                SETTINGS => Some(Action::Settings(data.bot)),
                MOVE if profile.enabled => Some(Action::Move(data.bot, profile.placed)),
                _ => None,
            };
        }
        if data.section == Section::Threads {
            if key == RELOAD && data.retry {
                return Some(Action::RetryThreads);
            }
            if key == super::list::MORE_CONVERSATIONS && data.more && !data.loading {
                return Some(Action::MoreThreads);
            }
            return data
                .threads
                .iter()
                .find(|(id, _, _)| super::list::conversation_key(*id) == key)
                .map(|(id, _, _)| Action::Thread(*id));
        }
        if let Some(routines) = &data.routines {
            return routines.action(key).map(Action::Routine);
        }
        match key {
            RELOAD => Some(Action::Reload),
            _ => data
                .pages
                .iter()
                .find(|p| p.key == key)
                .and_then(|p| p.page.clone())
                .map(Action::Open),
        }
    }
    pub(super) fn button(
        &self,
        engine: &mut TextEngine,
        key: Key,
        label: String,
        disabled: bool,
    ) -> El {
        self.button_styled(engine, key, label, disabled, None)
    }
    /// [`Self::button`] in a style of its own: a destructive *Delete*.
    pub(super) fn button_styled(
        &self,
        engine: &mut TextEngine,
        key: Key,
        label: String,
        disabled: bool,
        style: Option<ActionStyle>,
    ) -> El {
        let selected = self.data.as_ref().is_some_and(|data| match key {
            THREADS_SECTION => data.section == Section::Threads,
            ARTIFACTS_SECTION => data.section == Section::Artifacts,
            ROUTINES_SECTION => data.section == Section::Routines,
            _ => data.routines.as_ref().is_some_and(|r| r.selected(key)),
        });
        leaf(
            "Context Library action",
            ButtonLeaf::new(
                engine,
                label.clone(),
                style.unwrap_or(if selected {
                    ActionStyle::Secondary
                } else {
                    ActionStyle::Ghost
                }),
                disabled,
                self.focus == Some(key),
            ),
        )
        .semantic()
        .id(key)
        .hit()
        .focusable()
        .disabled(disabled)
        .semantics(Role::Button)
        .name_text(label)
        .fill()
    }
    /// **What the Bot has made** (2026-11-24): one row each, its kind's
    /// mark, its title, and what it is, where it came from and when.
    fn artifacts_content(&self, engine: &mut TextEngine, data: &Data) -> El {
        use koru_ai_core::bots::BotArtifactKind;
        let mut content = col("Bot artifacts").pad(Space::S3).gap(Space::S1);
        for notice in &data.notices {
            content = content.child(
                text(notice.clone())
                    .name_text(notice.clone())
                    .named("Artifacts notice")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .wrap(),
            );
        }
        if data
            .notices
            .iter()
            .any(|n| n == t(data.lang, Words::BotsArtifactsUnavailable))
        {
            content = content.child(row("Artifacts retry").child(self.button(
                engine,
                RELOAD,
                t(data.lang, Words::BotsRetry).into(),
                data.loading,
            )));
        }
        for page in &data.pages {
            let glyph = match page.kind {
                BotArtifactKind::Page => koru_draw::icons::FILE_DOC,
                BotArtifactKind::Table => koru_draw::icons::TABLE,
                BotArtifactKind::Task => koru_draw::icons::CHECK_SQUARE,
            };
            let mut entry = row("Bot artifact")
                .gap(Space::S2)
                .pad_y(Space::S1)
                .pad_x(Space::S1)
                .radius(koru_draw::theme::Radius::M)
                .items_center()
                .child(
                    row("Artifact mark")
                        .w(koru_draw::el::Length::Runtime(28.0, "artifact mark"))
                        .h(koru_draw::el::Length::Runtime(28.0, "artifact mark"))
                        .radius(koru_draw::theme::Radius::M)
                        .bg(koru_draw::theme::Surface::Hover)
                        .items_center()
                        .child(koru_draw::el::spacer())
                        .child(
                            koru_draw::el::icon(glyph, koru_draw::theme::IconSize::S)
                                .decorative()
                                .ink(Ink::Secondary),
                        )
                        .child(koru_draw::el::spacer()),
                )
                .child(
                    col("Artifact words")
                        .fill()
                        .child(
                            text(page.label.clone())
                                .named("Artifact title")
                                .role(roles::ROW)
                                .truncate(),
                        )
                        .child(
                            text(page.detail.clone())
                                .named("Artifact detail")
                                .role(roles::META)
                                .ink(Ink::Secondary)
                                .truncate(),
                        ),
                );
            if page.page.is_some() {
                entry = entry
                    .id(page.key)
                    .hit()
                    .focusable()
                    .states(&ROW_STATES)
                    .semantics(Role::Button)
                    .name_text(format!("{}, {}", page.label, page.detail));
            }
            content = content.child(entry);
        }
        content
    }
    fn threads_content(&self, engine: &mut TextEngine, data: &Data) -> El {
        use koru_chats_ui::ChatStatus;
        let mut content = col("Bot threads").pad(Space::S3).gap(Space::S1);
        for notice in &data.notices {
            content = content.child(
                text(notice.clone())
                    .named("Threads notice")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .wrap(),
            );
        }
        for (chat, title, status) in &data.threads {
            let key = super::list::conversation_key(*chat);
            let mut line = row("Bot thread")
                .pad_x(Space::S2)
                .pad_y(Space::S2)
                .gap(Space::S2)
                .radius(koru_draw::theme::Radius::M)
                .items_center()
                .id(key)
                .hit()
                .focusable()
                .states(&ROW_STATES)
                .semantics(Role::Button)
                .selected(*chat == data.current)
                .child(
                    koru_draw::el::icon(
                        koru_draw::icons::CHAT_CIRCLE,
                        koru_draw::theme::IconSize::S,
                    )
                    .decorative()
                    .ink(if *status == ChatStatus::Unread {
                        Ink::Accent
                    } else {
                        Ink::Secondary
                    }),
                )
                .child(
                    text(title.clone())
                        .named("Thread title")
                        .role(roles::ROW)
                        .emphasis(*chat == data.current || *status == ChatStatus::Unread)
                        .fill()
                        .truncate(),
                );
            let mut name = title.clone();
            if let Some(note) = match status {
                ChatStatus::Working => Some(Words::AiAgentWorking),
                ChatStatus::NeedsYou => Some(Words::AssignmentNeedsYou),
                _ => None,
            } {
                let note = t(data.lang, note);
                name.push_str(" · ");
                name.push_str(note);
                line = line.child(text(note).role(roles::META).ink(Ink::Accent));
            }
            content = content.child(line.name_text(name));
        }
        if data.retry || data.more {
            let (key, words) = if data.retry {
                (RELOAD, Words::BotsRetry)
            } else {
                (
                    super::list::MORE_CONVERSATIONS,
                    Words::AssignmentArtifactMore,
                )
            };
            content = content.child(row("Thread navigation").child(self.button(
                engine,
                key,
                t(data.lang, words).into(),
                data.loading,
            )));
        }
        content
    }

    fn layout_key(&self) -> LayoutKey {
        let cx = FrameCx::root();
        LayoutKey {
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            preview: self.preview.revision(),
            area: [
                self.area.x.to_bits(),
                self.area.y.to_bits(),
                self.area.w.to_bits(),
                self.area.h.to_bits(),
            ],
            scroll: self.scroll.to_bits(),
            hot: self.hot,
            pressed: self.pressed,
            focus: self.focus,
            floating: self.floating,
            profile: cx.profile,
            font: koru_draw::theme::ui_font(),
            density: koru_draw::theme::density(),
            palette_ptr: koru_draw::theme::p() as *const _ as usize,
        }
    }

    fn profile(&self, data: &Data) -> El {
        use koru_draw::{
            el::{Action, icon},
            theme::{IconSize, Metric, Radius},
        };
        let face = leaf(
            "Chat profile face",
            crate::bots::faces::FaceLeaf {
                live: self.live_face.clone().filter(|face| face.bot == data.bot),
                ..crate::bots::faces::FaceLeaf::still(
                    data.avatar,
                    &data.name,
                    Metric::new("CHAT_PROFILE_FACE", 42.),
                )
            },
        )
        .decorative()
        .id(AVATAR);
        let title = text(&data.name)
            .id(BOT_NAME)
            .named("Chat profile name")
            .role(roles::POPOVER_HEADING)
            .fill()
            .truncate();
        let menu = row("Chat menu")
            .id(CHAT_MENU)
            .radius(Radius::M)
            .items_center()
            .pad(Space::S1)
            .states(&ROW_STATES)
            .hit()
            .focusable()
            .action(Action::Click)
            .action(Action::Focus)
            .semantics(Role::Button)
            .name_text(format!(
                "{} · {}",
                data.name,
                t(data.lang, Words::A11yMoreActions)
            ))
            .child(icon(koru_draw::icons::DOTS_THREE, IconSize::M).decorative());
        let parts = if data.lang.is_rtl() {
            [menu, title, face]
        } else {
            [face, title, menu]
        };
        row("Chat profile")
            .items_center()
            .pad_x(Space::S3)
            .pad_top(Space::S2_5)
            .gap(Space::S2)
            .children(parts)
    }

    fn build_layout(&self, engine: &mut TextEngine, data: &Data) -> (El, Frame) {
        let content = if let Some(profile) = &data.profile {
            let mut content = col("Bot profile").pad(Space::S3).gap(Space::S2);
            for (label, value) in [
                (Words::CloudInventoryWorkspace, profile.workspace.as_deref()),
                (Words::DelegateModelLabel, Some(profile.model.as_str())),
            ] {
                let Some(value) = value.filter(|s| !s.is_empty()) else {
                    continue;
                };
                let caption = t(data.lang, label);
                content = content.child(
                    col("Profile field")
                        .gap(Space::S1)
                        .child(
                            text(caption)
                                .name_text(caption)
                                .role(roles::META)
                                .ink(Ink::Secondary),
                        )
                        .child(
                            text(value)
                                .named("Profile detail")
                                .name_text(value)
                                .role(roles::ROW)
                                .truncate(),
                        ),
                );
            }
            content.child(row("Bot settings").child(self.button_styled(
                engine,
                SETTINGS,
                t(data.lang, Words::BotsSettingsTitle).into(),
                false,
                Some(ActionStyle::Secondary),
            )))
        } else if data.section == Section::Threads {
            self.threads_content(engine, data)
        } else if let Some(routines) = &data.routines {
            routines.content(self, engine, data.lang)
        } else {
            self.artifacts_content(engine, data)
        };
        if data.ranked {
            self.sections(
                engine,
                data,
                content,
                [
                    ROUTINES_SECTION,
                    ARTIFACTS_SECTION,
                    #[cfg(all(windows, feature = "cloud-bot-preview"))]
                    PROFILE_SECTION,
                ],
                [
                    Words::BotsRoutines,
                    Words::ArtifactsTitle,
                    #[cfg(all(windows, feature = "cloud-bot-preview"))]
                    Words::SetupProfileLabel,
                ],
            )
        } else {
            self.sections(
                engine,
                data,
                content,
                [
                    THREADS_SECTION,
                    ROUTINES_SECTION,
                    ARTIFACTS_SECTION,
                    #[cfg(all(windows, feature = "cloud-bot-preview"))]
                    PROFILE_SECTION,
                ],
                [
                    Words::BotThreads,
                    Words::BotsRoutines,
                    Words::ArtifactsTitle,
                    #[cfg(all(windows, feature = "cloud-bot-preview"))]
                    Words::SetupProfileLabel,
                ],
            )
        }
    }
    fn sections<const N: usize>(
        &self,
        engine: &mut TextEngine,
        data: &Data,
        content: El,
        section_keys: [Key; N],
        words: [Words; N],
    ) -> (El, Frame) {
        let labels = words.map(|key| t(data.lang, key).to_owned());
        // Keep the full accessible names even where a translated label is
        // wider than its share of the track.
        let width = self.area.w - 2. * Space::S3.px(koru_draw::theme::Profile::Desktop);
        let natural =
            koru_ui::segmented::Segmented::width(engine, &labels.each_ref().map(String::as_str));
        let visible = if natural > width {
            let label_width = (width - 2. * koru_ui::segmented::Segmented::INSET) / N as f32
                - 2. * koru_ui::segmented::Segmented::PAD_X;
            labels.each_ref().map(|label| {
                engine
                    .elided(label, koru_draw::theme::role::row(), label_width.max(1.))
                    .to_owned()
            })
        } else {
            labels.clone()
        };
        let selected = match data.section {
            Section::Threads => 0,
            Section::Routines => usize::from(!data.ranked),
            Section::BotProfile => N - 1,
            _ => usize::from(!data.ranked) + 1,
        };
        let selector = leaf(
            "Bot context sections",
            super::controls::ChoiceLeaf::new(
                engine,
                visible.clone(),
                selected,
                section_keys
                    .iter()
                    .position(|key| Some(*key) == self.hot.or(self.focus)),
                false,
            ),
        )
        .semantic()
        .id(SECTIONS);
        let pod_label = data
            .pod_name
            .as_deref()
            .filter(|_| data.profile.is_none())
            .map(|name| {
                text(name)
                    .named("Bot Pod name")
                    .name_text(name)
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate()
            });
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        let computer = self
            .preview
            .revision()
            .filter(|_| data.profile.is_none())
            .map(|_| {
                col("Bot computer")
                    .pad_x(Space::S3)
                    .pad_top(Space::S2_5)
                    .gap(Space::S1)
                    .child(
                        leaf("Live desktop", self.preview.leaf(width.max(1.)))
                            .decorative()
                            .id(PREVIEW),
                    )
                    .child(row("Desktop connection").child(self.button_styled(
                        engine,
                        CONTROL,
                        "Connect".into(),
                        false,
                        Some(ActionStyle::Secondary),
                    )))
            });
        #[cfg(not(all(windows, feature = "cloud-bot-preview")))]
        let computer: Option<El> = None;
        let tree = scroll_y("Bot context")
            .id(BODY)
            .offset(self.scroll)
            .scrollbar()
            .semantics(Role::Group)
            .name(if data.section == Section::BotProfile {
                Words::SetupProfileLabel
            } else if data.section == Section::Threads {
                Words::BotThreads
            } else if data.section == Section::Routines {
                Words::BotsRoutines
            } else {
                Words::ArtifactsTitle
            })
            .child(
                col("Bot context content")
                    .child(self.profile(data))
                    .children(computer)
                    .children(pod_label.map(|label| {
                        col("Bot Pod")
                            .items_center()
                            .pad_x(Space::S3)
                            .pad_top(Space::S1)
                            .child(label)
                    }))
                    .child(
                        col("Bot context sections row")
                            .pad_x(Space::S3)
                            .pad_top(Space::S2_5)
                            .child(selector),
                    )
                    .child(content),
            );
        let tree = if let Some(profile) = &data.profile {
            let (place, status) = profile.location;
            let place = data.pod_name.as_deref().unwrap_or(place);
            let compact = self.area.w >= 310.;
            let associated = row("Associated computer");
            let footer = if compact {
                row("Bot location").items_center()
            } else {
                col("Bot location")
            }
            .pad(Space::S3)
            .gap(Space::S2)
            .child(
                (if compact {
                    associated.fill()
                } else {
                    associated
                })
                .items_center()
                .gap(Space::S2)
                .child(
                    koru_draw::el::icon(
                        if profile.placed {
                            koru_draw::icons::CLOUD
                        } else {
                            koru_draw::icons::DESKTOP
                        },
                        koru_draw::theme::IconSize::S,
                    )
                    .decorative()
                    .ink(Ink::Secondary),
                )
                .child(
                    col("Location and mode")
                        .fill()
                        .child(text(place).name_text(place).role(roles::ROW).truncate())
                        .child(
                            text(status)
                                .name_text(status)
                                .role(roles::META)
                                .ink(Ink::Secondary)
                                .truncate(),
                        ),
                ),
            )
            .child(
                self.button_styled(
                    engine,
                    MOVE,
                    profile.move_label.into(),
                    !profile.enabled,
                    Some(ActionStyle::Secondary),
                )
                .hug_w(),
            );
            col("Bot profile panel").child(tree.fill()).child(footer)
        } else {
            tree
        };
        let mut frame = tree.layout(
            engine,
            &mut self.cache.borrow_mut(),
            self.area,
            FrameCx::root().with_interaction(Interaction {
                hot: self.hot,
                pressed: self.pressed,
                focused: self.focus,
            }),
        );
        // The shared Segmented owns its segment rectangles. Publish those
        // internal controls to the host's pointer/keyboard/accessibility frame;
        // the leaf itself paints and inspects the same segments.
        if let Some(parent) = frame
            .nodes
            .iter()
            .position(|node| node.key == Some(SECTIONS))
        {
            let at = frame.nodes[parent].rect;
            let clip = frame.nodes[parent].clip;
            for (index, rect) in super::controls::segments(engine, &visible, at)
                .into_iter()
                .enumerate()
            {
                let element = col("Context section segment")
                    .h(koru_draw::el::Length::Runtime(
                        rect.h,
                        "shared segment height",
                    ))
                    .id(section_keys[index])
                    .hit()
                    .focusable()
                    .semantics(Role::Button)
                    .name_text(labels[index].clone())
                    .selected(index == selected);
                let mut segment = element
                    .layout(engine, &mut self.cache.borrow_mut(), rect, frame.cx)
                    .nodes
                    .remove(0);
                segment.parent = Some(parent);
                segment.clip = clip;
                frame.nodes.push(segment);
            }
        }
        (tree, frame)
    }

    fn with_cached_layout<R>(
        &self,
        engine: &mut TextEngine,
        read: impl FnOnce(&El, &Frame, &mut TextEngine) -> R,
    ) -> Option<R> {
        let data = self.data.as_ref()?;
        let key = self.layout_key();
        {
            let mut slot = self.cached_frame.borrow_mut();
            let hit = slot
                .as_ref()
                .is_some_and(|cached| cached.key == key && cached.data == *data);
            if !hit {
                let (tree, frame) = self.build_layout(engine, data);
                #[cfg(test)]
                self.layout_builds.set(self.layout_builds.get() + 1);
                *slot = Some(CachedLayout {
                    key,
                    data: data.clone(),
                    tree,
                    frame,
                });
            }
        }
        let slot = self.cached_frame.borrow();
        let cached = slot.as_ref()?;
        Some(read(&cached.tree, &cached.frame, engine))
    }

    pub(crate) fn paint(
        &self,
        engine: &mut TextEngine,
        scene_out: &mut vello::Scene,
        root: vello::kurbo::Affine,
    ) {
        self.with_cached_layout(engine, |tree, frame, engine| {
            frame.paint(tree, scene_out, root, engine);
        });
    }

    #[cfg(test)]
    pub(crate) fn layout_builds(&self) -> usize {
        self.layout_builds.get()
    }

    pub(crate) fn with_frame<R>(&self, f: impl FnOnce(&Frame) -> R) -> Option<R> {
        crate::input_engine::with(|engine| self.with_cached_layout(engine, |_, frame, _| f(frame)))
    }
    pub(crate) fn hit(&self, x: f32, y: f32) -> Option<Key> {
        self.with_frame(|frame| frame.hit_at(x, y)).flatten()
    }
    pub(crate) fn press_scrollbar(&mut self, x: f32, y: f32) -> bool {
        let Some(bar) = self.with_frame(|frame| frame.scrollbar(BODY)).flatten() else {
            return false;
        };
        if !bar.in_gutter(x, y) {
            return false;
        }
        let grab = if bar.on_thumb(x, y) {
            y - bar.thumb_top
        } else {
            bar.thumb_h / 2.0
        };
        self.drag = Some(grab);
        self.scroll = bar.scroll_for_pointer(y, grab);
        true
    }
    pub(crate) fn drag_to(&mut self, y: f32) -> bool {
        let Some(grab) = self.drag else {
            return false;
        };
        if let Some(scroll) = self
            .with_frame(|frame| frame.drag_offset(BODY, y, grab))
            .flatten()
        {
            self.scroll = scroll;
        }
        true
    }
    pub(crate) fn scroll_by(&mut self, dy: f32) {
        let max = self
            .with_frame(|frame| {
                frame
                    .node(BODY)
                    .and_then(|n| n.scroll)
                    .zip(frame.node(BODY).and_then(|n| n.viewport))
                    .map_or(0.0, |((extent, _), viewport)| {
                        (extent - viewport.h).max(0.0)
                    })
            })
            .unwrap_or(0.0);
        self.scroll = (self.scroll + dy).clamp(0.0, max);
    }
    pub(crate) fn focus_first(&mut self) -> bool {
        self.focus = self.data.as_ref().map(|data| match data.section {
            Section::Threads => THREADS_SECTION,
            Section::Routines => ROUTINES_SECTION,
            Section::BotProfile => PROFILE_SECTION,
            _ => ARTIFACTS_SECTION,
        });
        self.reveal();
        self.focus.is_some()
    }
    pub(crate) fn reveal(&mut self) {
        let Some(key) = self.focus else {
            return;
        };
        let delta = self
            .with_frame(|frame| {
                let rect = frame.node(key)?.rect;
                let viewport = frame.node(BODY)?.viewport?;
                Some(if rect.y < viewport.y {
                    rect.y - viewport.y
                } else {
                    (rect.y + rect.h - viewport.y - viewport.h).max(0.0)
                })
            })
            .flatten()
            .unwrap_or(0.0);
        self.scroll_by(delta);
    }
    pub(crate) fn key(&mut self, key: &InputKey, mods: ModifiersState) -> Option<Option<Action>> {
        self.focus?;
        if mods.control_key() || mods.alt_key() || mods.super_key() {
            return None;
        }
        if mods.shift_key() && !matches!(key, InputKey::Named(NamedKey::Tab)) {
            return None;
        }
        match key {
            InputKey::Named(NamedKey::Escape) => Some(Some(Action::Escape)),
            InputKey::Named(NamedKey::Enter | NamedKey::Space) => {
                Some(self.focus.and_then(|k| self.action(k)))
            }
            InputKey::Named(
                NamedKey::Tab
                | NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::ArrowUp
                | NamedKey::ArrowDown,
            ) => {
                let keys = self.keys();
                if keys.is_empty() {
                    return Some(None);
                }
                let back = mods.shift_key()
                    || matches!(
                        key,
                        InputKey::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp)
                    );
                let at = self
                    .focus
                    .and_then(|k| keys.iter().position(|v| *v == k))
                    .unwrap_or(0);
                self.focus = Some(keys[(at + if back { keys.len() - 1 } else { 1 }) % keys.len()]);
                self.reveal();
                Some(None)
            }
            _ => None,
        }
    }
}
