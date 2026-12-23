// SPDX-License-Identifier: MPL-2.0
//! The one open Bot's list. The BotView already owns ListBotChats, its
//! cursor, title editing and creation receipts. This host only projects
//! that list and hands back checked requests.
use super::*;
use crate::bots::{BotView, view::conversations::Load as ListLoad};
use koru_ai_core::{
    ChatId,
    bots::threads::{Filter, Row, View},
};
use koru_draw::el::{Object, leaf};
use koru_ui::{
    el_leaves::TextInputLeaf,
    text_input::{InputStyle, TextInput},
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{cell::RefCell, rc::Rc};

// The model part is scoped to one publication. One cheap counter for
// these local controls avoids asking the OS for entropy for every row.
fn occurrence() -> u128 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    u128::from(NEXT.fetch_add(1, Ordering::Relaxed))
}
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Open(ChatId),
    Tab(ChatId),
    Room(ChatId),
    Trash(ChatId),
    Origin(koru_editor::trigger::DocumentTarget),
}

pub(crate) struct ThreadMenu {
    pub bot: BotId,
    pub button: Key,
    pub pointer: Option<(f32, f32)>,
    pub items: Vec<(Key, Words)>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Intent {
    Main,
    More,
    Retry,
    New,
    Open(ChatId),
    Tab(ChatId),
    Trash(ChatId),
    Rename(ChatId),
    Origin(ChatId),
}

struct Entry {
    chat: ChatId,
    title: String,
    initial: String,
    activity: Option<Row>,
    unread: bool,
    // An occurrence is scoped to this Bot and this particular listing.
    token: u128,
}
impl Entry {
    fn key(&self, part: &'static str) -> Key {
        Key::model(self.token, part)
    }
    fn room(&self) -> bool {
        self.activity.as_ref().is_some_and(|r| r.room)
    }
    fn has_origin(&self) -> bool {
        self.activity
            .as_ref()
            .is_some_and(|r| r.origin.as_ref().is_some_and(|o| o.document_id.is_some()))
    }
}
#[derive(Default)]
pub(super) struct Lane {
    bot: Option<BotId>,
    token: u128,
    version: Option<(u64, u64, Lang)>,
    ranked: bool,
    rows: Vec<Entry>,
    total: Option<u64>,
    new_allowed: bool,
    more: bool,
    load: ListLoad,
    notice: Option<Words>,
    expanded: bool,
    /// The row's chevron or double-click changes the inline preview. Opening the
    /// full list or picking a conversation leaves this choice alone.
    inline_open: bool,
    filter: Option<Filter>,
    search: Option<Rc<RefCell<TextInput>>>,
    pending_menu: Option<(Key, Option<(f32, f32)>)>,
    menu: Option<ChatId>,
    rename: Option<Rc<RefCell<TextInput>>>,
    parked: Option<(ChatId, String, Rc<RefCell<TextInput>>)>,
    intent: Option<Intent>,
    revision: u64,
    picker_labels: Vec<Rc<str>>,
}

// Menu actions are Copy. Keep the text on the owning lane and look it up
// by publication key so two open windows cannot replace each other's titles.
thread_local! {
    static PICKER_LABELS: RefCell<std::collections::HashMap<Key, std::rc::Weak<str>>> = RefCell::default();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pick {
    pub key: Key,
    pub selected: Option<bool>,
    pub unread: bool,
    pub routine: bool,
}
impl Pick {
    pub fn label(self) -> String {
        published_label(self.key)
    }
}

pub(crate) fn published_label(key: Key) -> String {
    PICKER_LABELS.with(|labels| {
        labels
            .borrow()
            .get(&key)
            .and_then(std::rc::Weak::upgrade)
            .map(|s| s.to_string())
            .unwrap_or_default()
    })
}

pub(crate) const ROW: &str = "thread-open";
pub(crate) const SEARCH: &str = "thread-search";
pub(crate) const RENAME: &str = "thread-name";
const MENU: &str = "thread-menu";
pub(crate) const ALL: &str = "thread-all";
pub(crate) const NEW: &str = "thread-new";
const MAIN: &str = "thread-main";
const CURRENT: &str = "thread-current";
const TOGGLE: &str = "thread-toggle";
const EXPAND_BOT: &str = "bot-expand-threads";

#[derive(Clone, Copy)]
pub(super) enum RowIntent {
    Expand,
    All,
}
const MORE: &str = "thread-more";
const BACK: &str = "thread-back";
const OPTIONS: &str = "thread-options";
const RETRY: &str = "thread-retry";
const FILTERS: [(&str, Words, Filter); 3] = [
    ("thread-filter-all", Words::QueueAll, Filter::All),
    ("thread-assigned", Words::AssignTimeline, Filter::Assigned),
    ("thread-routines", Words::BotsRoutines, Filter::Routines),
];

impl Lane {
    fn key(&self, part: &'static str) -> Key {
        Key::model(self.token, part)
    }
    fn input(&self, key: Key) -> Option<&Rc<RefCell<TextInput>>> {
        match key.part {
            SEARCH => self.search.as_ref(),
            RENAME => self.rename.as_ref(),
            _ => None,
        }
    }
    fn editing(&self) -> bool {
        self.menu.is_some() || self.expanded
    }
    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.rows
            .iter()
            .take(if self.expanded { usize::MAX } else { 3 })
    }
    fn options(entry: &Entry) -> Vec<(&'static str, Words)> {
        let mut items = vec![("thread-here", Words::SupportOpen)];
        if !entry.room() {
            items.push(("thread-tab", Words::AssignmentPaneOpen));
        }
        if entry.has_origin() {
            items.push(("thread-origin", Words::AssignmentOriginOpen));
        }
        // Rooms own their lifecycle in the Room pane. A participant's
        // personal conversation commands cannot edit the whole Room.
        if !entry.room() {
            items.push(("thread-rename", Words::ThreadRename));
            items.push(("thread-trash", Words::BotsTrashConfirm));
        }
        items
    }
    fn keys(&self) -> Vec<Key> {
        let mut keys = vec![];
        if self.expanded {
            keys.push(self.key(BACK));
        } else {
            keys.push(self.key(TOGGLE));
        }
        if self.expanded && self.new_allowed {
            keys.push(self.key(NEW));
        }
        if self.expanded {
            keys.push(self.key(OPTIONS));
        }
        if !self.inline_open && !self.expanded {
            return keys;
        }
        if self.expanded && self.ranked {
            keys.push(self.key(SEARCH));
            keys.extend(FILTERS.map(|(part, _, _)| self.key(part)));
        }
        for e in self.entries() {
            keys.extend([e.key(ROW), e.key(MENU)]);
            if self.menu == Some(e.chat) && self.rename.is_some() {
                keys.extend([e.key(RENAME), e.key("thread-save"), e.key("thread-dismiss")]);
            }
        }
        if self.load == ListLoad::Unavailable {
            keys.push(self.key(RETRY));
        } else if self.expanded && self.more {
            keys.push(self.key(MORE));
        } else if !self.expanded && self.load == ListLoad::Ready {
            keys.push(self.key(ALL));
        }
        keys
    }
    fn retire(&mut self) {
        self.rows.clear();
        self.load = ListLoad::Loading;
        self.menu = None;
        self.rename = None;
        self.parked = None;
        self.intent = None;
        self.version = None;
        self.revision += 1;
    }
    fn open_all(&mut self) -> Key {
        self.dismiss();
        self.expanded = true;
        if self.ranked {
            self.search = Some(thread_input(""));
        }
        self.key(if self.ranked { SEARCH } else { BACK })
    }
    fn dismiss(&mut self) -> Option<Key> {
        let id = self.menu.take()?;
        self.rename = None;
        self.rows.iter().find(|e| e.chat == id).map(|e| e.key(ROW))
    }
}

fn thread_input(s: &str) -> Rc<RefCell<TextInput>> {
    Rc::new(RefCell::new(crate::input_engine::with(|e| {
        TextInput::with_text(e, koru_draw::theme::role::row(), s)
    })))
}

impl BotsRoster {
    pub(super) fn press_thread(&mut self, key: Key) -> bool {
        self.press_thread_at(key, None)
    }

    fn press_thread_at(&mut self, key: Key, pointer: Option<(f32, f32)>) -> bool {
        if !key.part.starts_with("thread-") || !self.thread_keys().contains(&key) {
            return false;
        }
        self.apply_thread(key, pointer)
    }
    fn apply_thread(&mut self, key: Key, pointer: Option<(f32, f32)>) -> bool {
        let l = &mut self.threads;
        l.parked = None;
        let mut focus = Some(key);
        let mut to_top = false;
        if key.object == l.key(key.part).object {
            match key.part {
                TOGGLE => {
                    l.dismiss();
                    l.inline_open = !l.inline_open;
                }
                ALL => {
                    focus = Some(l.open_all());
                    to_top = true;
                }
                BACK => {
                    let restricted = l.filter.is_some()
                        || l.search
                            .as_ref()
                            .is_some_and(|s| !s.borrow().raw_text().is_empty());
                    l.expanded = false;
                    l.filter = None;
                    l.search = None;
                    l.dismiss();
                    if restricted {
                        l.retire();
                    }
                    focus = l.bot.map(row_key);
                    to_top = true;
                }
                OPTIONS => self.navigation.menu = Some((l.bot, None)),
                NEW => l.intent = Some(Intent::New),
                MAIN => l.intent = Some(Intent::Main),
                MORE => l.intent = Some(Intent::More),
                RETRY => l.intent = Some(Intent::Retry),
                SEARCH => {}
                part => {
                    let Some((_, _, filter)) = FILTERS.into_iter().find(|(p, _, _)| *p == part)
                    else {
                        return false;
                    };
                    if l.filter.unwrap_or(Filter::All) != filter {
                        l.filter = Some(filter);
                        l.retire();
                        to_top = true;
                    }
                }
            }
        } else {
            let Some(e) = l.rows.iter().find(|e| e.key(key.part) == key) else {
                return false;
            };
            let chat = e.chat;
            match key.part {
                ROW | "thread-here" => {
                    if !l.inline_open && !l.expanded {
                        focus = l.bot.map(row_key);
                    }
                    l.intent = Some(Intent::Open(chat));
                }
                "thread-tab" => l.intent = Some(Intent::Tab(chat)),
                "thread-trash" => l.intent = Some(Intent::Trash(chat)),
                "thread-origin" => l.intent = Some(Intent::Origin(chat)),
                "thread-save" => l.intent = Some(Intent::Rename(chat)),
                "thread-dismiss" => focus = l.dismiss(),
                MENU => {
                    l.menu = None;
                    l.rename = None;
                    l.pending_menu = Some((key, pointer));
                }
                "thread-rename" => {
                    let seed = if e.initial == koru_ai_core::NEW_CHAT_TITLE {
                        ""
                    } else {
                        e.initial.as_str()
                    };
                    l.rename = Some(thread_input(seed));
                    focus = Some(e.key(RENAME));
                }
                RENAME => {}
                _ => return false,
            }
        }
        l.revision += 1;
        if to_top {
            self.scroll = 0.;
        }
        self.focus = focus;
        self.reveal_owed = true;
        true
    }
    pub(super) fn thread_menu(&mut self, key: Key, pointer: Option<(f32, f32)>) -> bool {
        if !matches!(key.part, ROW | MENU) {
            return false;
        }
        let Object::Model(id) = key.object else {
            return false;
        };
        self.press_thread_at(Key::model(id, MENU), pointer)
    }
    // The host owns the floating menu. Recheck the row's publication on
    // selection so a refreshed directory cannot retarget a stale command.
    pub(crate) fn take_thread_menu(&mut self) -> Option<ThreadMenu> {
        let (key, pointer) = self.threads.pending_menu.take()?;
        if !self.thread_keys().contains(&key) {
            return None;
        }
        let entry = self.threads.entries().find(|e| e.key(MENU) == key)?;
        let items = Lane::options(entry)
            .into_iter()
            .map(|(part, word)| (entry.key(part), word))
            .collect();
        Some(ThreadMenu {
            bot: self.threads.bot?,
            button: key,
            pointer,
            items,
        })
    }

    pub(crate) fn choose_thread_command(&mut self, key: Key) -> bool {
        if !self.lane_shown()
            || self.writes_blocked()
            || !(self.threads.inline_open || self.threads.expanded)
        {
            return false;
        }
        let Some(chat) = self
            .threads
            .entries()
            .find(|e| {
                e.key(key.part) == key && Lane::options(e).iter().any(|(part, _)| *part == key.part)
            })
            .map(|e| e.chat)
        else {
            return false;
        };
        self.threads.menu = Some(chat);
        self.apply_thread(key, None)
    }

    pub(super) fn escape_thread(&mut self) -> bool {
        if !self.lane_shown() || !self.threads.editing() {
            return false;
        }
        if let Some(key) = self.threads.dismiss() {
            self.threads.revision += 1;
            self.focus = Some(key);
            self.reveal_owed = true;
            return true;
        }
        self.press_thread(self.threads.key(BACK))
    }
    pub(super) fn thread_key(
        &mut self,
        e: &mut TextEngine,
        key: &Input,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Option<bool> {
        let focus = self.focus?;
        if !self.lane_shown() {
            return None;
        }
        if matches!(key, Input::Named(NamedKey::Escape)) && self.escape_thread() {
            return Some(true);
        }
        if focus.part == ROW
            && let Object::Model(id) = focus.object
        {
            match key {
                Input::Named(n @ (NamedKey::Delete | NamedKey::F2)) if mods.is_empty() => {
                    self.choose_thread_command(Key::model(
                        id,
                        if *n == NamedKey::F2 {
                            "thread-rename"
                        } else {
                            "thread-trash"
                        },
                    ));
                    return Some(true);
                }
                _ => {}
            }
        }
        if matches!(key, Input::Named(NamedKey::Tab))
            && (self.threads.editing() || focus.part.starts_with("thread-"))
        {
            return Some(self.key(if mods.shift_key() {
                Press::Up
            } else {
                Press::Down
            }));
        }
        if !matches!(focus.part, SEARCH | RENAME)
            && self.lane_expanded()
            && self.threads.ranked
            && self.threads.menu.is_none()
            && !mods.alt_key()
            && !mods.control_key()
            && !mods.super_key()
            && text.is_some_and(|s| s.chars().any(|c| !c.is_control() && !c.is_whitespace()))
        {
            self.focus = Some(self.threads.key(SEARCH));
        }
        let focus = self.focus?;
        if let Some(input) = self.threads.input(focus) {
            if matches!(key, Input::Named(NamedKey::Enter)) {
                let hit = if focus.part == SEARCH {
                    self.threads.rows.first().map(|e| e.key(ROW))
                } else {
                    self.threads
                        .rows
                        .iter()
                        .find(|e| e.key(RENAME) == focus)
                        .map(|e| e.key("thread-save"))
                };
                if let Some(k) = hit {
                    self.press_thread(k);
                }
                return Some(true);
            }
            let before = input.borrow().value();
            let handled = matches!(
                input.borrow_mut().key(e, key, text, mods),
                koru_ui::text_field::Typed::Handled
            );
            if handled && focus.part == SEARCH && input.borrow().value() != before {
                self.threads.retire();
                self.scroll = 0.;
            }
            self.threads.revision += 1;
            return Some(handled);
        }
        (self.threads.editing() || focus.part.starts_with("thread-")).then_some(false)
    }
    pub(super) fn thread_click(&self, key: Key, at: Rect, x: f32, y: f32) {
        if let Some(input) = self.threads.input(key) {
            crate::input_engine::with(|e| input.borrow_mut().click(e, at, x, y));
        }
    }
    fn thread_field(&self, key: Key, words: Words) -> El {
        let focused = self.focus == Some(key);
        let input = self.threads.input(key).unwrap().clone();
        let label = t(self.lang, words);
        leaf(
            "Thread text",
            TextInputLeaf {
                input,
                style: InputStyle::form(focused),
                placeholder: label.into(),
                focused,
                height: 32.,
            },
        )
        .semantic()
        .id(key)
        .semantics(Role::TextInput)
        .name_text(label.to_owned())
        .hit()
        .focusable()
        .action(Action::Focus)
        .action(Action::Click)
    }
    fn thread_action(&self, key: Key, label: &str) -> El {
        let mut parts = vec![text(label).fill().role(roles::ROW).truncate()];
        if key == self.threads.key(ALL) {
            let rtl = self.lang.is_rtl();
            parts = vec![
                icon(
                    if rtl {
                        icons::CARET_LEFT
                    } else {
                        icons::CARET_RIGHT
                    },
                    IconSize::S,
                )
                .decorative()
                .ink(Ink::Secondary),
                text(label)
                    .fill()
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate(),
            ];
            if !rtl {
                parts.reverse();
            }
        }
        row("Thread action")
            .gap(Space::S1_5)
            .id(key)
            .hit()
            .focusable()
            .items_center()
            .min_h(metrics::NAV_ROW_MIN)
            .pad_x(Space::S2)
            .states(&BOT_ROW_STATES)
            .radius(Radius::M)
            .semantics(Role::Button)
            .name_text(label.to_owned())
            .action(Action::Focus)
            .action(Action::Click)
            .children(parts)
    }

    pub(super) fn thread_control_owner(&self, key: Key) -> Option<BotId> {
        if matches!(key.part, TOGGLE | NEW) && key == self.threads.key(key.part) {
            return self.threads.bot;
        }
        if let Object::Model(id) = key.object
            && key.part == EXPAND_BOT
        {
            return Some(BotId::from_uuid(uuid::Uuid::from_u128(id)));
        }
        None
    }

    pub(super) fn press_inactive_thread_control(&mut self, key: Key) -> bool {
        if key.part != EXPAND_BOT {
            return false;
        }
        if let Some(bot) = self.thread_control_owner(key)
            && !self.writes_blocked()
            && self
                .row(bot)
                .is_some_and(|b| !b.archived && self.visible_bot(b))
            && self.ask_open(bot)
        {
            self.navigation.pending_threads = Some((bot, RowIntent::Expand));
        }
        true
    }
    pub(crate) fn view_all_threads(&mut self, bot: BotId) -> bool {
        if self.writes_blocked()
            || !self
                .row(bot)
                .is_some_and(|b| !b.archived && self.visible_bot(b))
        {
            return false;
        }
        if self.threads.bot == Some(bot) && self.current_lane() {
            return self.show_thread_directory();
        }
        if !self.ask_open(bot) {
            return false;
        }
        self.navigation.pending_threads = Some((bot, RowIntent::All));
        true
    }

    pub(crate) fn wants_inline_threads(&self, bot: BotId) -> bool {
        matches!(self.navigation.pending_threads, Some((id, _)) if bot == id)
    }

    pub(crate) fn double_click_bot(&mut self, area: Rect, top: f32, x: f32, y: f32) -> bool {
        if self.lane_expanded() || Self::is_rail(area) || self.writes_blocked() {
            return false;
        }
        let Some(bot) = self.selected else {
            return false;
        };
        if self.with_input_frame(area, top, |_, f| f.hit_at(x, y)) != Some(row_key(bot)) {
            return false;
        }
        // The host delivers the second down before double-click. Don't open
        // the main conversation again on release.
        self.cancel_drag();
        if !self.lane_shown() {
            self.navigation.pending_threads = Some((bot, RowIntent::Expand));
            return true;
        }
        let changed = self.press_thread(self.threads.key(TOGGLE));
        self.focus = Some(row_key(bot));
        changed
    }

    pub(super) fn bot_thread_toggle(&self, bot: BotId, nested: bool) -> Option<El> {
        let l = &self.threads;
        let key = if nested {
            l.key(TOGGLE)
        } else {
            Key::model(bot.as_uuid().as_u128(), EXPAND_BOT)
        };
        if (self.hover != Some(bot) && self.focus != Some(key)) || self.writes_blocked() {
            return None;
        }
        let caret = if nested && l.inline_open {
            icons::CARET_DOWN
        } else if self.lang.is_rtl() {
            icons::CARET_LEFT
        } else {
            icons::CARET_RIGHT
        };
        Some(self.row_action(key, Words::BotThreads, Some(caret), false))
    }

    pub(super) fn inline_thread_selected(&self) -> bool {
        self.threads.inline_open
            && self
                .threads
                .entries()
                .any(|entry| Some(entry.chat) == self.navigation.current)
    }

    pub(super) fn nested_threads(&self) -> Option<El> {
        if !self.threads.inline_open {
            return None;
        }
        let mut cells = [
            koru_draw::el::divider(Line::Divider),
            col("Open Bot threads")
                .fill()
                .gap(Space::S0_5)
                .children(self.thread_rows()),
        ];
        if self.lang.is_rtl() {
            cells.reverse();
        }
        Some(
            row("Bot thread group")
                .pad_start(Space::Px(26.))
                .gap(Space::S2)
                .children(cells),
        )
    }

    fn show_all_label(&self) -> String {
        let label = t(self.lang, Words::InboxShowAll);
        self.threads.total.filter(|&n| n != 0).map_or_else(
            || label.to_owned(),
            |n| format!("{label} {}", inbox::thread_number(self.lang, n)),
        )
    }

    /// Main chat has its own slot. Reserve one of the three recent slots
    /// for the current chat even when it falls outside the loaded page.
    pub(crate) fn thread_picker(&mut self, bot: BotId, chat: ChatId) -> Vec<Pick> {
        let l = &self.threads;
        if !self.current_lane() || l.bot != Some(bot) || self.writes_blocked() {
            return vec![];
        }
        let Some(owner) = self.row(bot) else {
            return vec![];
        };
        let main = owner.main_chat;
        let mut rows = vec![];
        if l.new_allowed {
            rows.push((
                l.key(NEW),
                t(self.lang, Words::BotsNewConversation).to_owned(),
                None,
                None,
            ));
        }
        rows.push((
            l.key(MAIN),
            t(self.lang, Words::ThreadMain).into(),
            Some(chat == main),
            None,
        ));
        let entries = &self.threads.rows;
        let older = chat != main && !entries.iter().take(3).any(|e| e.chat == chat);
        let recent = if older { 2 } else { 3 };
        for entry in entries.iter().take(recent) {
            rows.push((
                entry.key(ROW),
                entry.title.clone(),
                Some(entry.chat == chat),
                Some(entry),
            ));
        }
        if older {
            let current = entries.iter().find(|e| e.chat == chat);
            let title = current
                .map(|e| e.title.as_str())
                .or_else(|| self.known_title(chat))
                .filter(|name| !name.trim().is_empty() && *name != koru_ai_core::NEW_CHAT_TITLE)
                .unwrap_or_else(|| t(self.lang, Words::BotsOtherConversation));
            rows.push((l.key(CURRENT), title.into(), Some(true), current));
        }
        let filtered = l.filter.is_some_and(|f| f != Filter::All)
            || l.search
                .as_ref()
                .is_some_and(|s| !s.borrow().raw_text().trim().is_empty());
        if filtered || l.more || entries.len() > recent || l.total.is_some_and(|n| n > 3) {
            let label = match l.total {
                Some(n) if !filtered && n > 3 => koru_i18n::fill(
                    t(self.lang, Words::ThreadBrowseCount),
                    &[&inbox::thread_number(self.lang, n)],
                ),
                _ => t(self.lang, Words::ThreadBrowse).into(),
            };
            rows.push((l.key(ALL), label, None, None));
        }
        let owned = &mut self.threads.picker_labels;
        owned.clear();
        PICKER_LABELS.with(|labels| {
            let mut labels = labels.borrow_mut();
            labels.retain(|_, text| text.strong_count() != 0);
            rows.into_iter()
                .map(|(key, label, selected, entry)| {
                    let label: Rc<str> = label.into();
                    labels.insert(key, Rc::downgrade(&label));
                    owned.push(label);
                    Pick {
                        key,
                        selected,
                        unread: entry.is_some_and(|e| e.unread),
                        routine: entry
                            .and_then(|e| e.activity.as_ref())
                            .is_some_and(|row| row.kind == "routine"),
                    }
                })
                .collect()
        })
    }

    pub(crate) fn picked_routine_thread(
        &self,
        bot: BotId,
        source: ChatId,
        pick: Pick,
    ) -> Option<ChatId> {
        let lane = &self.threads;
        if !pick.routine || !self.current_lane() || self.writes_blocked() || lane.bot != Some(bot) {
            return None;
        }
        lane.rows
            .iter()
            .find(|entry| {
                (entry.key(ROW) == pick.key
                    || (pick.key == lane.key(CURRENT) && entry.chat == source))
                    && entry
                        .activity
                        .as_ref()
                        .is_some_and(|r| !r.room && r.kind == "routine")
            })
            .map(|e| e.chat)
    }

    pub(crate) fn choose_thread(&mut self, pick: Pick) -> bool {
        if !self.current_lane() || self.writes_blocked() {
            return false;
        }
        let l = &self.threads;
        if pick.selected == Some(true) {
            return pick.key == l.key(MAIN)
                || pick.key == l.key(CURRENT)
                || l.rows.iter().any(|e| e.key(ROW) == pick.key);
        }
        if pick.key == l.key(ALL) && (l.expanded || l.load == ListLoad::Ready) {
            return self.show_thread_directory();
        }
        // Picker entries can be valid even when no inline rows are visible.
        if pick.key == l.key(MAIN)
            || (pick.key == l.key(NEW) && l.new_allowed)
            || l.rows.iter().take(3).any(|e| e.key(ROW) == pick.key)
        {
            return self.apply_thread(pick.key, None);
        }
        false
    }

    fn show_thread_directory(&mut self) -> bool {
        if !self.threads.expanded {
            return self.apply_thread(self.threads.key(ALL), None);
        }
        let lane = &mut self.threads;
        if lane
            .filter
            .take()
            .is_some_and(|filter| filter != Filter::All)
            || lane
                .search
                .as_ref()
                .is_some_and(|s| !s.borrow().raw_text().is_empty())
        {
            if let Some(search) = &lane.search {
                crate::input_engine::with(|e| search.borrow_mut().set_text(e, ""));
            }
            lane.retire();
            self.scroll = 0.;
        }
        true
    }

    pub(crate) fn thread_options(&self, bot: BotId) -> Option<Key> {
        (self.lane_expanded() && self.threads.bot == Some(bot)).then(|| self.threads.key(OPTIONS))
    }

    pub(crate) fn bubble_menu_key(&mut self, bot: BotId) -> Option<Key> {
        let key = self.thread_options(bot)?;
        if self.float_action(bot) != Some(Words::SmallChatFloat) {
            return None;
        }
        let label: Rc<str> = self.float_label(self.row(bot)?).into();
        self.threads.picker_labels.clear();
        PICKER_LABELS.with(|labels| {
            let mut labels = labels.borrow_mut();
            labels.retain(|_, text| text.strong_count() != 0);
            labels.insert(key, Rc::downgrade(&label));
        });
        self.threads.picker_labels.push(label);
        Some(key)
    }

    pub(crate) fn can_show_bubble(&self, bot: BotId, key: Key) -> bool {
        self.thread_options(bot) == Some(key)
            && self.float_action(bot) == Some(Words::SmallChatFloat)
    }

    pub(super) fn thread_header(&self) -> El {
        let l = &self.threads;
        let bot = self
            .selected
            .and_then(|id| self.row(id))
            .expect("visible thread owner");
        let button = |part, words, g| {
            self.header_button(
                l.key(part),
                words,
                icon(g, IconSize::M).decorative().ink(Ink::Secondary),
            )
        };
        let mut parts = vec![
            button(
                BACK,
                Words::Back,
                if self.lang.is_rtl() {
                    icons::ARROW_RIGHT
                } else {
                    icons::ARROW_LEFT
                },
            ),
            crate::panes::explore::pane_title(
                l.key("thread-heading"),
                &bot.display_name(self.lang),
            ),
        ];
        if l.new_allowed {
            parts.push(button(NEW, Words::BotsNewConversation, icons::PLUS));
        }
        parts.push(button(OPTIONS, Words::A11yMoreActions, icons::DOTS_THREE));
        if self.lang.is_rtl() {
            parts.reverse();
        }
        row("Bot thread header")
            .h(inbox::HEADER_HEIGHT)
            .items_center()
            .gap(Space::S0_5)
            .pad_x(Space::S2)
            .children(parts)
    }

    pub(super) fn thread_rows(&self) -> Vec<El> {
        let l = &self.threads;
        let mut body = vec![];
        let w = |k| t(self.lang, k);
        if l.expanded && l.ranked {
            // Keep the top half of the focus stroke inside the scroll clip.
            body.push(
                col("Thread search")
                    .pad_top(Space::S0_5)
                    .child(self.thread_field(l.key(SEARCH), Words::ThreadSearch)),
            );
            let mut filters = FILTERS.map(|(part, k, f)| {
                inbox::scope_chip(
                    l.key(part),
                    w(k),
                    f == l.filter.unwrap_or(Filter::All),
                    Space::S2,
                )
            });
            if self.lang.is_rtl() {
                filters.reverse();
            }
            body.push(
                row("Thread filters")
                    .gap(Space::S0_5)
                    .items_center()
                    .children(filters),
            );
        }
        let today = chrono::Local::now();
        let now = today.timestamp_millis();
        let mut previous = None;
        for e in l.entries() {
            if l.expanded && l.ranked {
                let date = e
                    .activity
                    .as_ref()
                    .and_then(|r| chrono::DateTime::from_timestamp_millis(r.activity_ms))
                    .map(|at| at.with_timezone(&chrono::Local).date_naive());
                let group = if date == Some(today.date_naive()) {
                    Words::A11yTaskBucketToday
                } else if date.is_some_and(|day| {
                    day >= today.date_naive().week(chrono::Weekday::Mon).first_day()
                }) {
                    Words::AgentAccountWeekWindow
                } else {
                    Words::ThreadEarlier
                };
                if previous != Some(group) {
                    body.push(
                        text(w(group))
                            .role(roles::META)
                            .ink(Ink::Secondary)
                            .pad_x(Space::S2),
                    );
                    previous = Some(group);
                }
            }
            let time = e
                .activity
                .as_ref()
                .filter(|r| r.activity_ms > 0)
                .map(|r| koru_i18n::time::relative_narrow(self.lang, r.activity_ms, now))
                .unwrap_or_default();
            let title = e.title.as_str();
            let menu = self.row_action(
                e.key(MENU),
                Words::A11yMoreActions,
                Some(icons::DOTS_THREE),
                l.menu == Some(e.chat),
            );
            if !l.expanded {
                let selected = self.navigation.current == Some(e.chat);
                let mut title_text = text(title).role(roles::ROW).truncate().fill();
                if selected || e.unread {
                    title_text = title_text.weight(koru_draw::theme::FontWeight::SemiBold);
                }
                let glyph = koru_chats_ui::inbox::ThreadRow::glyph(e.activity.as_ref());
                let mut cells = vec![
                    icon(glyph, IconSize::M)
                        .decorative()
                        .named("Recent thread kind")
                        .ink(Ink::Secondary),
                    title_text,
                ];
                if e.unread {
                    cells.push(self.unread_mark());
                }
                if !time.is_empty() {
                    cells.push(text(&time).role(roles::META).ink(Ink::Secondary).truncate());
                }
                cells.push(menu);
                if self.lang.is_rtl() {
                    cells.reverse();
                }
                let label = if e.unread {
                    format!("{title} · {}", w(Words::ChatsStatusUnread))
                } else {
                    title.to_owned()
                };
                body.push(
                    row("Recent thread")
                        .id(e.key(ROW))
                        .hit()
                        .focusable()
                        .semantics(Role::ListItem)
                        .name_text(label)
                        .action(Action::Focus)
                        .action(Action::Click)
                        .items_center()
                        .min_h(metrics::NAV_ROW_MIN)
                        .pad_x(Space::S2)
                        .gap(Space::S1)
                        .states(&BOT_ROW_STATES)
                        .selected(selected)
                        .radius(Radius::M)
                        .children(cells),
                );
            } else {
                body.push(
                    koru_chats_ui::inbox::ThreadRow {
                        lang: self.lang,
                        key: e.key(ROW),
                        title,
                        source: None,
                        time: &time,
                        activity: e.activity.as_ref(),
                        unread: e.unread,
                        selected: self.navigation.current == Some(e.chat),
                    }
                    .element(None, Some(menu)),
                );
            }
            if l.menu == Some(e.chat) && l.rename.is_some() {
                body.push(
                    col("Rename thread")
                        .gap(Space::S1)
                        .pad_x(Space::S1)
                        .child(self.thread_field(e.key(RENAME), Words::ThreadRename))
                        .child(
                            row("Rename actions")
                                .child(self.thread_action(e.key("thread-save"), w(Words::BotsSave)))
                                .child(self.thread_action(
                                    e.key("thread-dismiss"),
                                    w(Words::BotsDialogCancel),
                                )),
                        ),
                );
            }
        }
        if let Some(notice) = l.notice {
            body.push(text(w(notice)).role(roles::META).ink(Ink::Secondary));
        }
        match l.load {
            ListLoad::Unavailable => {
                body.push(self.thread_action(l.key(RETRY), w(Words::BotsRetry)))
            }
            ListLoad::Cold | ListLoad::Loading => body.push(
                text(w(Words::BotsConversationsLoading))
                    .role(roles::META)
                    .truncate(),
            ),
            ListLoad::Ready if !l.expanded => {
                body.push(self.thread_action(l.key(ALL), &self.show_all_label()));
            }
            ListLoad::Ready if l.more => {
                body.push(self.thread_action(l.key(MORE), w(Words::BotsMoreConversations)))
            }
            ListLoad::Ready if l.rows.is_empty() => body.push(
                text(w(Words::ThreadNone))
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .pad_x(Space::S2)
                    .pad_y(Space::S1)
                    .truncate(),
            ),
            _ => {}
        }
        body
    }
}
impl BotsRoster {
    // The header picker can use the current Bot's threads even when only
    // avatars fit. Inline row controls still require a visible directory.
    fn current_lane(&self) -> bool {
        self.threads.bot.is_some_and(|id| {
            Some(id) == self.selected && self.row(id).is_some_and(|b| self.visible_bot(b))
        })
    }
    pub(super) fn lane_shown(&self) -> bool {
        !self.inbox.rail.get() && self.current_lane()
    }
    pub(crate) fn thread_keys(&self) -> Vec<Key> {
        if self.lane_shown() {
            self.threads.keys()
        } else {
            vec![]
        }
    }
    pub(crate) fn lane_expanded(&self) -> bool {
        self.lane_shown() && self.threads.expanded
    }
    pub(super) fn thread_revision(&self) -> (u128, u64) {
        (self.threads.token, self.threads.revision)
    }
    pub(crate) fn thread_value(&self, key: Key) -> Option<String> {
        self.threads.input(key).map(|i| i.borrow().value())
    }

    /// Run on the focus owner's maintenance pass, immediately after
    /// set_current_conversation. Return host-only navigation or confirmation.
    pub(crate) fn sync_threads(&mut self, view: &mut BotView) -> (bool, Option<Request>) {
        let Some(bot) = self.selected.filter(|id| {
            self.shown
                && !self.suspended
                && self.workspace.is_some()
                && view.bot() == Some(*id)
                && self.snapshot.is_some()
                && !self.writes_blocked()
                && self
                    .row(*id)
                    .is_some_and(|b| self.visible_bot(b) && !b.archived)
        }) else {
            let changed = self.threads.bot.is_some();
            self.threads = Lane::default();
            // A collapsed sidebar, rail or a transient loss of data cannot
            // establish a capability downgrade. Keep the last mode until a
            // current snapshot is available. Do not trigger a hidden read.
            return (changed, None);
        };
        let stamp = self
            .snapshot
            .as_ref()
            .and_then(|s| s.progress.as_ref())
            .map(|p| p.stamp);
        let mut changed = false;
        let l = &mut self.threads;
        if l.bot != Some(bot) || l.ranked != stamp.is_some() {
            let inline_open = l.bot == Some(bot) && l.inline_open;
            *l = Lane {
                bot: Some(bot),
                inline_open,
                token: occurrence(),
                ranked: stamp.is_some(),
                ..Lane::default()
            };
            changed = true;
        }
        let ask = stamp.map(|s| {
            (
                s,
                View {
                    include_global: s.membership.is_some(),
                    workspace: self.workspace.unwrap(),
                    filter: l.filter.unwrap_or(Filter::All),
                    search: l
                        .search
                        .as_ref()
                        .map(|i| i.borrow().value())
                        .unwrap_or_default(),
                    cursor: None,
                },
            )
        });
        let instance = view.thread_instance();
        let identity_loaded = view.identity_loaded();
        let can_create = identity_loaded && view.rename_refusal(view.chat_id()).is_none();
        let notice = view.list_notice();
        let active = view.chat_id();
        let list = view.thread_list();
        let notice = notice.or_else(|| list.create_refused());
        if l.notice != notice {
            l.notice = notice;
            changed = true;
        }
        if list.select(ask, active) {
            changed = true;
        }
        let version = (instance, list.version, self.lang);
        let new_allowed = can_create && !list.creating();
        if let Some((id, intent)) = self.navigation.pending_threads
            && id == bot
        {
            match intent {
                RowIntent::Expand => {
                    l.inline_open = true;
                    self.navigation.pending_threads = None;
                    changed = true;
                }
                RowIntent::All => {
                    self.navigation.pending_threads = None;
                    self.focus = Some(l.open_all());
                    self.scroll = 0.;
                    changed = true;
                }
            }
        }
        if l.new_allowed != new_allowed || l.more != list.has_more() || l.load != list.load() {
            l.new_allowed = new_allowed;
            l.more = list.has_more();
            l.load = list.load();
            changed = true;
        }
        if l.version != Some(version) {
            let focus = self.focus.and_then(|key| {
                l.rows
                    .iter()
                    .find(|e| e.key(key.part) == key)
                    .map(|e| (e.chat, key.part))
            });
            // Keep typing over an unrelated reply. The control disappears
            // while reading and the new occurrence gets the field only
            // when the same owner still lists the unchanged title.
            if let (Some(id), Some(field)) = (l.menu.take(), l.rename.take())
                && let Some(row) = l.rows.iter().find(|e| e.chat == id)
            {
                l.parked = Some((id, row.initial.clone(), field));
            }
            if l.version.is_some_and(|previous| previous.0 != instance) {
                l.parked = None;
            }
            l.intent = None;
            l.version = Some(version);
            // Main chat has a dedicated picker slot and a Bot row.
            let main = self.bots.iter().find(|r| r.id == bot).map(|r| r.main_chat);
            l.rows = list
                .directory(main)
                .into_iter()
                .map(|(chat, title)| {
                    let id = chat.id;
                    let activity = list.activity.get(&id).cloned();
                    let unread = activity
                        .as_ref()
                        .is_some_and(|r| crate::mainview::thread_unread(r, false));
                    Entry {
                        chat: id,
                        title,
                        activity,
                        unread,
                        initial: chat.title.clone(),
                        token: occurrence(),
                    }
                })
                .collect();
            let omitted = list.listed().len() - l.rows.len();
            l.total = list.total().map(|n| n.saturating_sub(omitted as u64));
            if let Some((id, part)) = focus {
                self.focus = l
                    .entries()
                    .find(|e| e.chat == id)
                    .map(|e| e.key(if part == MENU { MENU } else { ROW }))
                    .or_else(|| l.keys().first().copied());
            }
            changed = true;
            if l.load == ListLoad::Ready
                && let Some((id, title, field)) = l.parked.take()
            {
                let edit = l
                    .entries()
                    .find(|e| e.chat == id && !e.room() && e.initial == title)
                    .map(|e| e.key(RENAME));
                if let Some(key) = edit {
                    l.menu = Some(id);
                    l.rename = Some(field);
                    self.focus = Some(key);
                    self.reveal_owed = true;
                }
            }
        } else {
            for e in &mut l.rows {
                let unread = e.activity.as_ref().is_some_and(|r| {
                    r.newest_reply.is_some() && crate::mainview::thread_unread(r, false)
                });
                changed |= e.unread != unread;
                e.unread = unread;
            }
        }
        let mut request = None;
        if let Some(intent) = l.intent.take() {
            let listed = |id: ChatId| l.rows.iter().any(|e| e.chat == id);
            match intent {
                Intent::Main => {
                    request = self
                        .bots
                        .iter()
                        .find(|b| b.id == bot)
                        .map(|b| Request::Open(b.main_chat));
                }
                Intent::New if l.new_allowed => {
                    view.new_conversation();
                }
                Intent::More if l.more => {
                    view.more_conversations();
                }
                Intent::Retry => view.conversation_list_moved(),
                Intent::Open(id) if listed(id) => {
                    request = Some(if l.rows.iter().any(|e| e.chat == id && e.room()) {
                        let previous = self
                            .navigation
                            .thread_room
                            .as_ref()
                            .map(|source| source.room);
                        self.navigation.thread_room = Some(navigation::ThreadRoom {
                            room: id,
                            bot,
                            reader: active,
                            previous,
                        });
                        Request::Room(id)
                    } else {
                        Request::Open(id)
                    })
                }
                Intent::Tab(id) if listed(id) => request = Some(Request::Tab(id)),
                Intent::Trash(id)
                    if listed(id) && view.rename_offered(id) && view.can_trash_conversation(id) =>
                {
                    request = Some(Request::Trash(id))
                }
                Intent::Rename(id) if listed(id) && view.rename_offered(id) => {
                    if let Some(input) = &l.rename {
                        // A list-only companion has no live transcript. Start
                        // the same command client only when a rename needs it.
                        if let Some(chat) = view.conversation_mut() {
                            chat.activate();
                        }
                        view.rename_conversation(id, &input.borrow().value());
                    }
                }
                Intent::Origin(id) => {
                    if let Some(origin) = l
                        .rows
                        .iter()
                        .find(|e| e.chat == id)
                        .and_then(|e| e.activity.as_ref()?.origin.as_ref())
                        && self
                            .workspace
                            .is_some_and(|w| w.as_uuid() == origin.workspace_id)
                        && let Some(doc) = origin.document_id
                    {
                        request = Some(Request::Origin(koru_editor::trigger::DocumentTarget {
                            document: koru_core::DocumentId::from_uuid(doc),
                            node: origin.node_id.map(koru_core::NodeId::from_uuid),
                        }));
                    }
                }
                _ => {}
            }
            if let Some(key) = l.dismiss() {
                self.focus = Some(key);
            }
            changed = true;
        }
        if changed {
            l.revision += 1;
            self.keep_focus();
        }
        (changed, request)
    }
}
