// SPDX-License-Identifier: MPL-2.0

//! Shared Bot details for chats and Room members. Activity uses the same
//! artifact and schedule readers as their dedicated sections. An older
//! service also exposes its conversation list here.
use super::{BotView, controls::ButtonLeaf};
pub(crate) mod room;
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
use koru_ui::{
    el_leaves::TextInputLeaf,
    text_input::{InputStyle, TextInput},
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use winit::keyboard::{Key as InputKey, ModifiersState, NamedKey};

pub(crate) const SURFACE: &str = "bot-context-library";

pub(super) fn list_heading(row_name: &'static str, text_name: &'static str, label: &str) -> El {
    row(row_name)
        .items_center()
        .min_h(koru_draw::theme::Metric::new("BOT_CONTEXT_HEADING", 24.))
        .child(
            text(label.to_uppercase())
                .named(text_name)
                .name_text(label)
                .role(roles::META)
                .ink(Ink::Secondary)
                .emphasis(true)
                .fill(),
        )
}
pub(crate) const BODY: Key = Key::surface(SURFACE, "body");
pub(crate) const AVATAR: Key = Key::surface(SURFACE, "avatar");
pub(crate) const BOT_NAME: Key = Key::surface(SURFACE, "bot-name");
pub(crate) const BOT_STATUS: Key = Key::surface(SURFACE, "bot-status");
const RETRY_THREADS: Key = Key::surface(SURFACE, "retry-threads");
pub(crate) const CHAT_MENU: Key = Key::surface(SURFACE, "chat-menu");
pub(crate) const RELOAD: Key = Key::surface(SURFACE, "reload");
pub(crate) const ACTIVITY_SECTION: Key = Key::surface(SURFACE, "section-activity");
pub(crate) const ARTIFACTS_SECTION: Key = Key::surface(SURFACE, "section-artifacts");
pub(crate) const ROUTINES_SECTION: Key = Key::surface(SURFACE, "section-routines");
pub(crate) const SEARCH: Key = Key::surface(SURFACE, "search");
const SECTIONS: Key = Key::surface(SURFACE, "sections");
#[cfg(all(windows, feature = "cloud-bot-preview"))]
pub(crate) const PREVIEW: Key = Key::surface(SURFACE, "preview");
#[cfg(all(windows, feature = "cloud-bot-preview"))]
const CONTROL: Key = Key::surface(SURFACE, "take-control");
pub(crate) const PROFILE_SECTION: Key = Key::surface(SURFACE, "section-profile");
pub(crate) mod profile;
pub(crate) const MOVE: Key = Key::surface(SURFACE, "profile-move");
pub(crate) fn sections_order() -> &'static [Section] {
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    if crate::bots::cloud_enabled() {
        return &[
            Section::BotActivity,
            Section::Routines,
            Section::Artifacts,
            Section::BotProfile,
        ];
    }
    &[Section::BotActivity, Section::Routines, Section::Artifacts]
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Profile {
    pub workspace: Option<String>,
    pub model: String,
    pub home: Option<koru_store_core::ids::WorkspaceId>,
    pub instructions: Option<String>,
    pub knowledge: Option<usize>,
    pub memory: Option<BotPage>,
    pub access: Option<koru_ai_core::bots::BotAccess>,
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
pub(crate) struct Recent {
    pub chat: koru_ai_core::ChatId,
    title: String,
    status: koru_chats_ui::ChatStatus,
    glyph: char,
    when: String,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Data {
    pub room: Option<Box<room::Panel>>,
    pub tab: u64,
    pub instance: u64,
    pub revision: u64,
    pub bot: BotId,
    pub name: String,
    pub avatar: u8,
    pub lang: Lang,
    pub pages: Vec<Page>,
    pub threads: Vec<Recent>,
    thread_notice: Option<String>,
    threads_loading: bool,
    pub current: koru_ai_core::ChatId,
    more: bool,
    retry: bool,
    pub notices: Vec<String>,
    pub loading: bool,
    pub section: Section,
    pub routines: Option<super::context_routines::Data>,
    pub profile: Option<Profile>,
    pub pod_name: Option<String>,
    pub upcoming: Vec<(String, String)>,
    pub active_chats: Vec<(String, String)>,
    pub status: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    Room(room::Command),
    Search,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    Control(BotId),
    Settings(BotId, super::region::Page),
    EditRole(BotId),
    Move(BotId, bool),
    ChatMenu,
    Close,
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
        let room = self.room_panel();
        let member = room.and_then(|r| r.selected_member());
        Some(Data {
            room: room.cloned().map(Box::new),
            tab,
            instance: self.context_instance,
            revision: bot.revision,
            bot: self.context_bot()?,
            name: member
                .map(|m| m.name.clone())
                .unwrap_or_else(|| self.marked_name(&bot.config.name)),
            avatar: member
                .map(|m| koru_ai_core::bots::bot_avatar(m.avatar))
                .unwrap_or_else(|| bot.avatar()),
            lang: self.lang,
            pages: Vec::new(),
            threads: Vec::new(),
            thread_notice: None,
            threads_loading: false,
            current: self.chat,
            more: false,
            retry: false,
            notices: Vec::new(),
            loading: false,
            section: Section::Artifacts,
            routines: None,
            profile: None,
            pod_name: None,
            status: None,
            upcoming: Vec::new(),
            active_chats: Vec::new(),
        })
    }
    pub(crate) fn context_identity(
        &self,
        tab: u64,
        section: Section,
    ) -> Option<(u64, BotId, u64, u64, Section, Option<u64>)> {
        let subject = self.context_subject(tab)?;
        let (revision, section, routines_revision) = match section {
            Section::BotActivity => (subject.revision, Section::BotActivity, None),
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
    pub(crate) fn context_activity(&self, tab: u64) -> Option<Data> {
        let mut data = self.context_subject(tab)?;
        data.section = Section::BotActivity;
        data.upcoming = super::context_routines::upcoming(&self.routines, self.lang);
        // A Room member must never inherit the lead's personal directory.
        if data.room.is_some() {
            return Some(data);
        }
        let list = &self.conversations;
        let now = chrono::Utc::now().timestamp_millis();
        data.threads = list
            .directory(self.settings.bot().map(|b| b.main_chat))
            .into_iter()
            .map(|(chat, title)| {
                let activity = list.activity.get(&chat.id);
                Recent {
                    chat: chat.id,
                    title,
                    glyph: koru_chats_ui::inbox::ThreadRow::glyph(activity),
                    status: list.surface.status(chat.id),
                    when: activity
                        .filter(|r| r.activity_ms > 0)
                        .map(|r| koru_i18n::time::relative_narrow(data.lang, r.activity_ms, now))
                        .unwrap_or_default(),
                }
            })
            .collect();
        data.more = list.has_more();
        data.threads_loading = list.load() == super::conversations::Load::Loading;
        data.retry = list.load() == super::conversations::Load::Unavailable;
        if let Some(key) = list.notice() {
            data.thread_notice = Some(t(data.lang, key).into());
        }
        if data.threads.is_empty() && data.thread_notice.is_none() && !data.more {
            data.thread_notice = Some(
                t(
                    data.lang,
                    if data.threads_loading {
                        Words::BotsConversationsLoading
                    } else {
                        Words::ThreadNone
                    },
                )
                .into(),
            );
        }
        Some(data)
    }
    pub(crate) fn activity_room(&self, chat: koru_ai_core::ChatId) -> bool {
        self.room_panel().is_none()
            && self
                .conversations
                .activity
                .get(&chat)
                .is_some_and(|r| r.room)
            && self.conversations.listed().iter().any(|c| c.id == chat)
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
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if let Action::Open(page) = &action
            && let Some(read) = &self.profile_read
            && self
                .context_bot()
                .and_then(|bot| read.get(bot))
                .and_then(|d| d.memory.as_ref())
                == Some(page)
        {
            self.role_request = Some(page.clone());
            return true;
        }
        let Some(data) = self.context_library_data(0) else {
            return false;
        };
        match action {
            Action::Room(_)
            | Action::Search
            | Action::ChatMenu
            | Action::Close
            | Action::Section(_)
            | Action::Routine(_)
            | Action::Move(..)
            | Action::EditRole(_)
            | Action::Settings(..) => false,
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Action::Control(_) => false,
            Action::Thread(chat) => {
                if self.room_panel().is_some()
                    || self.activity_room(chat)
                    || !self.conversations.listed().iter().any(|c| c.id == chat)
                {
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
    search: Option<Rc<RefCell<TextInput>>>,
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
            search: None,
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
            || self
                .data
                .as_ref()
                .and_then(|d| d.room.as_ref().map(|r| r.selected))
                != data
                    .as_ref()
                    .and_then(|d| d.room.as_ref().map(|r| r.selected))
            || self.data.as_ref().map(|d| d.section) != data.as_ref().map(|d| d.section);
        let revision = |d: &Data| (d.revision, d.routines.as_ref().map(|r| r.revision));
        let revised = self.data.as_ref().map(revision) != data.as_ref().map(revision)
            || self.data.as_ref().and_then(|d| d.pod_name.as_ref())
                != data.as_ref().and_then(|d| d.pod_name.as_ref())
            || self.data.as_ref().and_then(|d| d.profile.as_ref())
                != data.as_ref().and_then(|d| d.profile.as_ref());
        let changed = self.data != data || self.area != area || self.floating != floating;
        if switched {
            self.search = None;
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
        if self.search.is_none()
            && data
                .as_ref()
                .and_then(|d| d.routines.as_ref())
                .is_some_and(|r| r.searchable())
        {
            self.search = Some(Rc::new(RefCell::new(crate::input_engine::with(|engine| {
                TextInput::new(engine, koru_draw::theme::role::row())
            }))));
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
        let mut keys = Vec::new();
        if let Some(room) = &data.room {
            keys.extend(room.keys(self.area.w));
            if room.selected.is_none() {
                return keys;
            }
        }
        keys.push(CHAT_MENU);
        if data.room.is_none() {
            keys.push(room::CLOSE);
        }
        keys.push(ACTIVITY_SECTION);
        keys.extend([ROUTINES_SECTION, ARTIFACTS_SECTION]);
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if crate::bots::cloud_enabled() {
            keys.push(PROFILE_SECTION);
            if self.preview.revision().is_some() {
                keys.insert(0, CONTROL);
            }
        }
        if let Some(profile) = &data.profile {
            keys.extend(profile::FIELDS);
            if profile.enabled {
                keys.push(MOVE);
            }
            return keys;
        }
        if data.section == Section::BotActivity {
            keys.extend(
                data.threads
                    .iter()
                    .map(|item| super::list::conversation_key(item.chat)),
            );
            if data.retry {
                keys.push(RETRY_THREADS);
            } else if data.more && !data.threads_loading {
                keys.push(super::list::MORE_CONVERSATIONS);
            }
        }
        if let Some(routines) = &data.routines {
            if self.search_visible() {
                keys.push(SEARCH);
            }
            keys.extend(routines.matching_keys(&self.query(), data.lang));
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
        if key == CHAT_MENU {
            return Some(Action::ChatMenu);
        }
        if key == room::CLOSE && data.room.is_none() {
            return Some(Action::Close);
        }
        if let Some(room) = &data.room {
            if let Some(cmd) = room.action(key, self.area.w) {
                return Some(Action::Room(cmd));
            }
            if room.selected.is_none() {
                return None;
            }
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if crate::bots::cloud_enabled() && key == CONTROL && self.preview.revision().is_some() {
            return Some(Action::Control(data.bot));
        }
        if key == ACTIVITY_SECTION {
            return Some(Action::Section(Section::BotActivity));
        }
        if key == ARTIFACTS_SECTION {
            return Some(Action::Section(Section::Artifacts));
        }
        if key == ROUTINES_SECTION {
            return Some(Action::Section(Section::Routines));
        }
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if crate::bots::cloud_enabled() && key == PROFILE_SECTION {
            return Some(Action::Section(Section::BotProfile));
        }
        if let Some(profile) = &data.profile {
            return match key {
                profile::EDIT => Some(Action::EditRole(data.bot)),
                profile::MODEL => Some(Action::Settings(data.bot, super::region::Page::General)),
                profile::MEMORY if profile.memory.is_some() => {
                    profile.memory.clone().map(Action::Open)
                }
                profile::KNOWLEDGE | profile::MEMORY => {
                    Some(Action::Settings(data.bot, super::region::Page::Library))
                }
                profile::ACCESS => Some(Action::Settings(data.bot, super::region::Page::Access)),
                MOVE if profile.enabled => Some(Action::Move(data.bot, profile.placed)),
                _ => None,
            };
        }
        if data.section == Section::BotActivity {
            if key == RETRY_THREADS && data.retry {
                return Some(Action::RetryThreads);
            }
            if key == super::list::MORE_CONVERSATIONS && data.more && !data.threads_loading {
                return Some(Action::MoreThreads);
            }
            if let Some(item) = data
                .threads
                .iter()
                .find(|item| super::list::conversation_key(item.chat) == key)
            {
                return Some(Action::Thread(item.chat));
            }
        }
        if let Some(routines) = &data.routines {
            if key == SEARCH && self.search_visible() {
                return Some(Action::Search);
            }
            if self.search_visible() && !self.keys().contains(&key) {
                return None;
            }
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
            ACTIVITY_SECTION => data.section == Section::BotActivity,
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
        let mut content = col("Bot artifacts").pad_y(Space::S3).gap(Space::S1);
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
        let mut content = col("Bot threads").pad_y(Space::S3).gap(Space::S1);
        if let Some(notice) = &data.thread_notice {
            content = content.child(
                text(notice.clone())
                    .named("Threads notice")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .wrap(),
            );
        }
        for Recent {
            chat,
            title,
            status,
            glyph,
            when,
        } in &data.threads
        {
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
                    koru_draw::el::icon(*glyph, koru_draw::theme::IconSize::M)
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
            } else if !when.is_empty() {
                name.push_str(" · ");
                name.push_str(when);
                line = line.child(text(when).role(roles::META).ink(Ink::Secondary));
            }
            content = content.child(line.name_text(name));
        }
        if data.retry || data.more {
            let (key, words) = if data.retry {
                (RETRY_THREADS, Words::BotsRetry)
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
                data.threads_loading,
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

    pub(super) fn horizontal_inset(&self) -> Space {
        if self.area.w < 320. {
            Space::S3
        } else {
            Space::S4
        }
    }

    fn bot_header(&self, data: &Data) -> El {
        use koru_draw::{
            el::{Action, icon},
            theme::{IconSize, Metric, Radius},
        };
        let narrow = self.area.w < 320.;
        let face = leaf(
            "Chat profile face",
            crate::bots::faces::FaceLeaf {
                live: self.live_face.clone().filter(|face| face.bot == data.bot),
                ..crate::bots::faces::FaceLeaf::still(
                    data.avatar,
                    &data.name,
                    if narrow {
                        Metric::new("CHAT_PROFILE_FACE_SMALL", 32.)
                    } else {
                        Metric::new("CHAT_PROFILE_FACE", 42.)
                    },
                )
            },
        )
        .decorative()
        .id(AVATAR);
        let title = text(&data.name)
            .id(BOT_NAME)
            .named("Chat profile name")
            .role(roles::POPOVER_HEADING)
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
        let mut info = col("Bot identity").fill().gap(Space::S1).child(title);
        if let Some(value) = &data.status {
            info = info.child(
                text(value)
                    .id(BOT_STATUS)
                    .name_text(value)
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate(),
            );
        }
        let mut parts = vec![face, info];
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if crate::bots::cloud_enabled() && self.preview.revision().is_some() {
            parts.push(
                row("Open desktop")
                    .id(CONTROL)
                    .hit()
                    .focusable()
                    .radius(Radius::M)
                    .states(&ROW_STATES)
                    .semantics(Role::Button)
                    .name_text(format!(
                        "{} · {}",
                        data.name,
                        data.pod_name.as_deref().unwrap_or("Desktop")
                    ))
                    .child(
                        leaf(
                            "Desktop thumbnail",
                            self.preview.leaf(if narrow { 48. } else { 64. }),
                        )
                        .decorative()
                        .id(PREVIEW),
                    ),
            )
        }
        parts.push(menu);
        if data.room.is_none() {
            parts.push(room::close(data.lang));
        }
        if data.lang.is_rtl() {
            parts.reverse();
        }
        row("Bot details")
            .items_center()
            .pad_x(self.horizontal_inset())
            .pad_top(Space::S4)
            .gap(if narrow { Space::S1 } else { Space::S2_5 })
            .children(parts)
    }

    fn build_layout(&self, engine: &mut TextEngine, data: &Data) -> (El, Frame) {
        if let Some(room) = &data.room
            && room.selected.is_none()
        {
            return self.room_overview(engine, data, room);
        }
        let content = if let Some(profile) = &data.profile {
            profile::content(data, profile)
        } else if data.section == Section::BotActivity {
            let mut activity = col("Bot activity").pad_y(Space::S4);
            if data.room.is_none() || !data.active_chats.is_empty() {
                activity = activity.child(list_heading(
                    "Recent activity heading",
                    "Recent heading",
                    t(data.lang, Words::HomeRecent),
                ));
            }
            if !data.threads.is_empty() || data.thread_notice.is_some() || data.more || data.retry {
                activity = activity.child(self.threads_content(engine, data));
            }
            for (title, state) in &data.active_chats {
                activity = activity.child(
                    row("Active conversation")
                        .items_center()
                        .pad_top(Space::S3)
                        .gap(Space::S2)
                        .child(
                            koru_draw::el::icon(
                                koru_draw::icons::CHATS_CIRCLE,
                                koru_draw::theme::IconSize::S,
                            )
                            .decorative()
                            .ink(Ink::Secondary),
                        )
                        .child(text(title).role(roles::ROW).fill().truncate())
                        .child(text(state).role(roles::META).ink(Ink::Secondary)),
                );
            }
            if !data.upcoming.is_empty() {
                let mut next = col("Upcoming routines")
                    .pad_top(Space::S3)
                    .gap(Space::S2)
                    .child(list_heading(
                        "Upcoming activity heading",
                        "Upcoming heading",
                        t(data.lang, Words::A11yTaskBucketUpcoming),
                    ));
                for (title, when) in &data.upcoming {
                    next = next.child(
                        row("Upcoming routine")
                            .gap(Space::S2)
                            .items_center()
                            .child(
                                koru_draw::el::icon(
                                    koru_draw::icons::ARROWS_CLOCKWISE,
                                    koru_draw::theme::IconSize::S,
                                )
                                .decorative()
                                .ink(Ink::Secondary),
                            )
                            .child(text(title).role(roles::ROW).fill().truncate())
                            .child(text(when).role(roles::META).ink(Ink::Secondary)),
                    );
                }
                activity = activity.child(next);
            }
            activity
        } else if let Some(routines) = &data.routines {
            routines.content(self, engine, data.lang)
        } else {
            self.artifacts_content(engine, data)
        };
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if crate::bots::cloud_enabled() {
            return self.sections(
                engine,
                data,
                content,
                [
                    ACTIVITY_SECTION,
                    ROUTINES_SECTION,
                    ARTIFACTS_SECTION,
                    PROFILE_SECTION,
                ],
                [
                    Words::RunTabActivity,
                    Words::BotsRoutines,
                    Words::ArtifactsTitle,
                    Words::SetupProfileLabel,
                ],
            );
        }
        self.sections(
            engine,
            data,
            content,
            [ACTIVITY_SECTION, ROUTINES_SECTION, ARTIFACTS_SECTION],
            [
                Words::RunTabActivity,
                Words::BotsRoutines,
                Words::ArtifactsTitle,
            ],
        )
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
        let inset = self.horizontal_inset();
        let width = self.area.w - 2. * inset.px(koru_draw::theme::Profile::Desktop);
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
            Section::BotActivity => 0,
            Section::Routines => 1,
            Section::BotProfile => N - 1,
            _ => 2,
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
        let tree = scroll_y("Bot context")
            .id(BODY)
            .offset(self.scroll)
            .scrollbar()
            .semantics(Role::Group)
            .name(if data.section == Section::BotProfile {
                Words::SetupProfileLabel
            } else if data.section == Section::BotActivity {
                Words::RunTabActivity
            } else if data.section == Section::Routines {
                Words::BotsRoutines
            } else {
                Words::ArtifactsTitle
            })
            .child(
                col("Bot context content")
                    .child(self.bot_header(data))
                    .child(
                        col("Bot context sections row")
                            .pad_x(inset)
                            .pad_y(Space::S3)
                            .child(selector),
                    )
                    .child(koru_draw::el::divider(koru_draw::theme::Line::Divider))
                    .child(content.pad_x(inset)),
            );
        let tree = if let Some(room) = &data.room {
            col("Room member context")
                .child(self.switcher(data, room))
                .child(tree.fill())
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
            _ if data.room.as_ref().is_some_and(|r| r.selected.is_none()) => CHAT_MENU,
            Section::BotActivity => ACTIVITY_SECTION,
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
    fn search_visible(&self) -> bool {
        self.search.is_some()
            && self
                .data
                .as_ref()
                .and_then(|d| d.routines.as_ref())
                .is_some_and(|r| r.overview())
    }
    pub(crate) fn search_value(&self) -> String {
        self.search
            .as_ref()
            .map(|s| s.borrow().value())
            .unwrap_or_default()
    }
    pub(super) fn query(&self) -> String {
        if self.search_visible() {
            self.search_value().trim().to_lowercase()
        } else {
            String::new()
        }
    }
    pub(super) fn search_field(&self, lang: Lang) -> Option<El> {
        let input = self.search.as_ref()?.clone();
        let focused = self.focus == Some(SEARCH);
        let label = t(lang, Words::ThreadSearchRoutines);
        Some(
            leaf(
                "Routine search",
                TextInputLeaf {
                    input,
                    focused,
                    style: InputStyle::form(focused),
                    height: 32.,
                    placeholder: label.into(),
                },
            )
            .semantic()
            .id(SEARCH)
            .semantics(Role::TextInput)
            .name_text(label.to_owned())
            .hit()
            .focusable(),
        )
    }
    pub(crate) fn search_click(&self, x: f32, y: f32) {
        if self.focus == Some(SEARCH)
            && let Some(input) = &self.search
            && let Some(rect) = self
                .with_frame(|f| f.node(SEARCH).map(|n| n.rect))
                .flatten()
        {
            crate::input_engine::with(|e| input.borrow_mut().click(e, rect, x, y));
        }
    }
    pub(crate) fn search_key(
        &mut self,
        key: &InputKey,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if self.focus != Some(SEARCH)
            || matches!(
                key,
                InputKey::Named(NamedKey::Tab | NamedKey::ArrowDown | NamedKey::ArrowUp)
            )
        {
            return false;
        }
        let Some(input) = &self.search else {
            return false;
        };
        let before = input.borrow().value();
        if matches!(key, InputKey::Named(NamedKey::Escape)) {
            if before.is_empty() {
                return false;
            }
            crate::input_engine::with(|e| input.borrow_mut().set_text(e, ""));
        } else if !crate::input_engine::with(|e| {
            matches!(
                input.borrow_mut().key(e, key, text, mods),
                koru_ui::text_field::Typed::Handled
            )
        }) {
            return false;
        }
        if input.borrow().raw_text() != before {
            self.scroll = 0.;
            self.hot = None;
            self.pressed = None;
            *self.cached_frame.borrow_mut() = None;
        }
        true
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
