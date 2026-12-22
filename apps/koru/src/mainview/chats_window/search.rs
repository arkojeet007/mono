// SPDX-License-Identifier: MPL-2.0
//! The standalone window owns this picker. Only its scoped roster and
//! Inbox directory contribute choices, never the workspace launcher.
use super::*;
use crate::bots::faces::FaceLeaf;
use koru_chats_ui::inbox::RoomAvatar;
use koru_draw::{
    el::{El, Key as Id, Length, Role, col, divider, icon, leaf, row, scroll_y, spacer, text},
    icons, scene,
    theme::{IconSize, Ink, Line, Metric, Profile, Radius, Space, Surface, roles},
};
use koru_ui::{
    el_leaves::TextInputLeaf,
    text_input::{InputStyle, TextInput},
};
use koru_workspace_host::{ImeTarget, ImeTargetId};
use std::{cell::RefCell, rc::Rc};
use uuid::Uuid;
use vello::{Scene, kurbo::Affine};
use winit::{
    keyboard::{Key, ModifiersState, NamedKey},
    window::CursorIcon,
};

mod accessibility;
mod panel;
#[cfg(test)]
mod tests;
const NAME: &str = "standalone-chat-search";
const ROOT: Id = Id::surface(NAME, "dialog");
const FIELD: Id = Id::surface(NAME, "query");
const CLEAR: Id = Id::surface(NAME, "clear");
const CLOSE: Id = Id::surface(NAME, "dismiss");
const BODY: Id = Id::surface(NAME, "results");
const AVATAR: Metric = Metric::new("Search avatar", 32.);
const ROW: Metric = Metric::new("Search result", 48.);
const GROUP: Metric = Metric::new("Search group", 32.);
const HEADER: Metric = Metric::new("Search header", 58.);
const FOOTER: Metric = Metric::new("Search hints", 42.);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Bot(BotId),
    Room(ChatId),
    Thread(BotId, ChatId),
}
impl Target {
    fn key(self) -> Id {
        match self {
            Self::Bot(id) => Id::model(id.as_uuid().as_u128(), "bot"),
            Self::Room(id) => Id::model(id.as_uuid().as_u128(), "room"),
            Self::Thread(_, id) => Id::model(id.as_uuid().as_u128(), "thread"),
        }
    }
}

struct Hit {
    target: Target,
    title: String,
    source: String,
    unread: bool,
    routine: bool,
    activity: i64,
}

pub(super) struct Search {
    visit: Uuid,
    input: Rc<RefCell<TextInput>>,
    reader: queue::ChatSearchReader,
    hits: Vec<Hit>,
    selected: Option<Id>,
    frame: Option<el::Frame>,
    cache: el::TextCache,
    scroll: f32,
    grab: Option<f32>,
    reveal: bool,
    more: bool,
    poll_at: Option<Instant>,
}

impl Chats {
    pub(super) fn open_search(&mut self) -> bool {
        if self.item.is_some() {
            return false;
        }
        let Some(scope) = self.scope else {
            return false;
        };
        self.menu = None;
        self.list_tip.clear();
        self.capture = None;
        self.header_press = None;
        let mut search = Search {
            visit: Uuid::new_v4(),
            input: Rc::new(RefCell::new(TextInput::new(
                &mut self.engine,
                theme::role::ui(),
            ))),
            reader: queue::ChatSearchReader::new(scope),
            hits: vec![],
            selected: None,
            frame: None,
            cache: Default::default(),
            scroll: 0.,
            grab: None,
            reveal: false,
            more: false,
            poll_at: None,
        };
        search.refresh(&self.roster, true);
        self.search = Some(search);
        true
    }

    fn choose_search(&mut self, key: Id) -> bool {
        let Some(s) = &mut self.search else {
            return false;
        };
        if key == CLOSE {
            self.search = None;
            return true;
        }
        if key == CLEAR {
            s.input.borrow_mut().set_text(&mut self.engine, "");
            s.edited(&self.roster);
            return true;
        }
        let Some(hit) = s.hits.iter().find(|h| h.target.key() == key) else {
            return true;
        };
        let target = hit.target;
        // Re-resolve against the current scope, including the exact thread,
        // before leaving the search. Never fall back to a different chat.
        let mut header = None;
        let (row, chat) = match target {
            Target::Room(chat) => {
                if self
                    .roster
                    .rooms()
                    .iter()
                    .any(|r| r.thread == chat.as_uuid())
                {
                    self.search = None;
                    self.open_room(chat);
                }
                return true;
            }
            Target::Bot(id) => {
                let Some(row) = self.roster.row(id).cloned() else {
                    return true;
                };
                let chat = row.main_chat;
                (row, chat)
            }
            Target::Thread(id, chat) => {
                let Some(row) = self.roster.row(id).cloned() else {
                    return true;
                };
                let Some(item) = s
                    .reader
                    .visible_page()
                    .filter(|p| Some(p.stamp) == self.roster.search_stamp())
                    .and_then(|p| {
                        p.items
                            .iter()
                            .find(|r| r.thread == chat.as_uuid() && r.bot == Some(id.as_uuid()))
                    })
                else {
                    return true;
                };
                if let Some(scope) = self.scope {
                    header = crate::bots::view::assignment::Header::from_thread(
                        item,
                        scope.workspace.as_uuid(),
                    );
                }
                (row, chat)
            }
        };
        self.search = None;
        if self.compact {
            self.open_small(row, chat, false, header);
        } else if self.open(row, chat)
            && header.is_some()
            && let Some(view) = self.active_bot()
        {
            view.set_assignment_header(header);
        }
        true
    }

    pub(super) fn search_key(
        &mut self,
        key: &Key,
        typed: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        let Some(s) = &mut self.search else {
            return false;
        };
        match key {
            Key::Named(NamedKey::Escape) => return self.choose_search(CLOSE),
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::Tab) => {
                let back = matches!(key, Key::Named(NamedKey::ArrowUp))
                    || matches!(key, Key::Named(NamedKey::Tab)) && mods.shift_key();
                let i = s
                    .hits
                    .iter()
                    .position(|h| Some(h.target.key()) == s.selected)
                    .unwrap_or_default();
                let next = if back {
                    i.saturating_sub(1)
                } else {
                    (i + 1).min(s.hits.len().saturating_sub(1))
                };
                if let Some(hit) = s.hits.get(next) {
                    s.selected = Some(hit.target.key());
                    s.reveal = true;
                    if next + 4 >= s.hits.len() {
                        s.more = true;
                        s.refresh(&self.roster, false);
                    }
                }
            }
            Key::Named(NamedKey::Enter) => {
                if let Some(key) = s.selected {
                    return self.choose_search(key);
                }
            }
            _ => {
                let before = s.input.borrow().value();
                s.input.borrow_mut().key(&mut self.engine, key, typed, mods);
                if before != s.input.borrow().raw_text() {
                    s.edited(&self.roster);
                }
            }
        }
        true
    }

    pub(super) fn search_press(&mut self, x: f32, y: f32) -> bool {
        let Some(s) = &mut self.search else {
            return false;
        };
        let Some(frame) = s.frame.as_ref() else {
            return true;
        };
        if !frame.node(ROOT).is_some_and(|n| n.rect.contains(x, y)) {
            return self.choose_search(CLOSE);
        }
        if let Some(bar) = frame.scrollbar(BODY).filter(|b| b.in_gutter(x, y)) {
            let grab = bar.grab_at(x, y);
            s.grab = Some(grab);
            if let Some(offset) = frame.drag_offset(BODY, y, grab) {
                s.scroll = offset;
            }
        } else if let Some(id) = frame.hit_at(x, y) {
            if id == FIELD {
                if let Some(rect) = frame.node(FIELD).map(|n| n.rect) {
                    s.input.borrow_mut().click(&mut self.engine, rect, x, y);
                }
            } else {
                return self.choose_search(id);
            }
        }
        true
    }
}

impl Search {
    pub(super) fn edited(&mut self, roster: &BotsRoster) {
        self.scroll = 0.;
        self.selected = None;
        self.frame = None;
        self.more = false;
        self.grab = None;
        self.refresh(roster, true);
    }
    pub(super) fn refresh(&mut self, roster: &BotsRoster, force: bool) -> bool {
        let query = self.input.borrow().raw_text().trim().to_lowercase();
        let old_len = self.reader.page.as_ref().map(|p| p.items.len());
        let changed = self.reader.update(roster.search_stamp(), &query, self.more);
        self.poll_at = self
            .reader
            .reading()
            .then(|| Instant::now() + Duration::from_millis(32));
        if !changed && !force {
            return false;
        }
        if old_len != self.reader.page.as_ref().map(|p| p.items.len()) {
            self.more = false;
        }
        let lang = crate::format::lang();
        let matches = |s: &str| query.is_empty() || s.to_lowercase().contains(&query);
        let mut hits = Vec::new();
        for bot in roster
            .bots()
            .iter()
            .filter(|b| !b.archived && matches(&b.name))
        {
            hits.push(Hit {
                target: Target::Bot(bot.id),
                title: bot.name.clone(),
                source: String::new(),
                unread: roster.has_unread(bot.id),
                routine: false,
                activity: 0,
            });
        }
        let start = hits.len();
        for r in roster.rooms() {
            let title = roster.room_title(r);
            let member = r
                .room
                .participants
                .iter()
                .find(|m| !m.deleted && matches(&m.name));
            let mut source = t(lang, Words::QueueRoom).to_owned();
            if !matches(title) {
                let Some(member) = member else { continue };
                source.push_str(" · ");
                source.push_str(&member.name);
            }
            let chat = ChatId::from_uuid(r.thread);
            hits.push(Hit {
                target: Target::Room(chat),
                title: title.into(),
                source,
                unread: roster.room_unread(chat),
                routine: false,
                activity: r.updated_at_ms,
            });
        }
        for item in self
            .reader
            .visible_page()
            .into_iter()
            .flat_map(|p| &p.items)
            .filter(|i| !i.room)
        {
            let Some(bot) = item.bot.and_then(|id| roster.row(BotId::from_uuid(id))) else {
                continue;
            };
            let chat = ChatId::from_uuid(item.thread);
            let title =
                if item.title.trim().is_empty() || item.title == koru_ai_core::NEW_CHAT_TITLE {
                    t(
                        lang,
                        if item.kind == "main" {
                            Words::ThreadMain
                        } else {
                            Words::ChatsNew
                        },
                    )
                } else {
                    &item.title
                };
            if self.reader.page.is_none() && !matches(title) && !matches(&bot.name) {
                continue;
            }
            hits.push(Hit {
                target: Target::Thread(bot.id, chat),
                title: title.into(),
                source: bot.name.clone(),
                unread: crate::mainview::thread_unread(item, false),
                routine: item.kind == "routine",
                activity: item.activity_ms,
            });
        }
        hits[start..].sort_by_key(|h| std::cmp::Reverse(h.activity));
        self.hits = hits;
        if !self
            .hits
            .iter()
            .any(|h| Some(h.target.key()) == self.selected)
        {
            self.selected = self.hits.first().map(|h| h.target.key());
            self.scroll = 0.;
        }
        true
    }
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.poll_at
    }
    pub(super) fn ime_target(&self) -> ImeTarget {
        let rect = self
            .frame
            .as_ref()
            .and_then(|f| f.node(FIELD))
            .map(|n| n.rect);
        ImeTarget {
            id: ImeTargetId {
                owner: self.visit.as_u64_pair().0,
                control: 0,
            },
            cursor_area: rect.and_then(|r| self.input.borrow().ime_cursor_area(r).or(Some(r))),
        }
    }
    pub(super) fn ime(
        &mut self,
        engine: &mut TextEngine,
        roster: &BotsRoster,
        event: &winit::event::Ime,
    ) -> bool {
        if self.input.borrow_mut().ime(engine, event) {
            self.edited(roster);
        }
        true
    }
    pub(super) fn scroll(&mut self, dy: f32) {
        self.scroll = (self.scroll + dy).max(0.);
        self.reveal = false;
    }
    pub(super) fn release(&mut self) {
        self.grab = None;
        self.input.borrow_mut().release();
    }
    pub(super) fn hover(&mut self, engine: &mut TextEngine, x: f32, y: f32) -> bool {
        let Some(f) = &self.frame else { return true };
        if let Some(grab) = self.grab {
            if let Some(offset) = f.drag_offset(BODY, y, grab) {
                self.scroll = offset;
            }
        } else if self.input.borrow().is_dragging() {
            if let Some(field) = f.node(FIELD) {
                self.input.borrow_mut().drag(engine, field.rect, x);
            }
        } else if let Some(id) = f.hit_at(x, y)
            && self.hits.iter().any(|h| h.target.key() == id)
        {
            self.selected = Some(id);
        }
        true
    }
    pub(super) fn cursor(&self, (x, y): (f32, f32)) -> CursorIcon {
        match self.frame.as_ref().and_then(|f| f.hit_at(x, y)) {
            Some(FIELD) => CursorIcon::Text,
            Some(_) => CursorIcon::Pointer,
            None => CursorIcon::Default,
        }
    }
}
