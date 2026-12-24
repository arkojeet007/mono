// SPDX-License-Identifier: MPL-2.0
//! Projection of the Hub snapshot. Selection, search and visibility are local
//! to this window. Neither looking at a chat nor filtering touches a card.
use super::pins::Pin;
use super::*;
use koru_ai_core::{ChatId, bots::references::RoomThread};
use koru_chats_ui::inbox::{ChatRow, Filters, Kind, RoomAvatar, Visibility};
use koru_draw::{
    el::{leaf, spacer},
    theme::{FontWeight, Metric},
};
use koru_ui::{
    el_leaves::TextInputLeaf,
    text_input::{InputStyle, TextInput},
};
use std::{collections::HashSet, rc::Rc};
use uuid::Uuid;
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

/// Keep the status picker off both toolbars while the thread menu is under review.
pub(crate) const SHOW_STATUS_FILTER: bool = false;

/// Keep the Cloud Pods icon off the Bots sidebar while its placement is
/// revisited; Cloud Pods remains reachable from the Bots `…` menu.
pub(crate) const SHOW_CLOUD_PODS_BUTTON: bool = false;

/// The three decreasing strokes of the Chats filter, shared by both toolbars.
pub(crate) fn filter_glyph() -> El {
    leaf("Only unread", FilterGlyph).decorative()
}

pub(crate) const HEADER_HEIGHT: Metric = Metric::new("Chats header", 46.);
/// The header action button square (`30×30`), shared by the Bots and Projects headings.
pub(crate) const HEADER_ACTION_SIZE: Metric = Metric::new("Chats header action", 30.);
pub(crate) fn scope_chip(key: Key, label: &str, selected: bool, pad: Space) -> El {
    row("Chat scope")
        .id(key)
        .h(Metric::new("Chat scope height", 30.))
        .items_center()
        .pad_x(pad)
        .radius(Radius::Full)
        .states(&BOT_ROW_STATES)
        .selected(selected)
        .hit()
        .focusable()
        .action(Action::Focus)
        .action(Action::Click)
        .semantics(Role::Button)
        .name_text(label)
        .child(
            text(label)
                .role(roles::ROW)
                .weight(FontWeight::Medium)
                .ink(if selected {
                    Ink::Primary
                } else {
                    Ink::Secondary
                })
                .truncate(),
        )
}

struct FilterGlyph;
impl koru_draw::el::Leaf for FilterGlyph {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (16., 16.)
    }
    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        _: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _: koru_draw::el::ElState,
    ) {
        let (x, y) = at.centre();
        for (dy, width) in [(-3., 13.), (0., 9.), (3., 5.)] {
            koru_draw::scene::fill(
                scene,
                root,
                cx.palette().text_dim,
                &koru_draw::scene::rrect(x - width / 2., y + dy - 0.6, width, 1.2, 0.6),
            );
        }
    }
}

struct CloudPodsHeaderLeaf {
    tone: CloudPodsTone,
    active: bool,
}
impl koru_draw::el::Leaf for CloudPodsHeaderLeaf {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (26., 26.)
    }
    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _: koru_draw::el::ElState,
    ) {
        let p = cx.palette();
        let icon_color = if self.active {
            p.text
        } else if self.tone == CloudPodsTone::Empty {
            p.text_dim.multiply_alpha(0.5)
        } else {
            p.text_dim
        };
        let (cx_i, cy_i) = at.centre();
        let icon_rect = Rect::new(cx_i - 8., cy_i - 8., 16., 16.);
        koru_shell_chrome::tabs::draw_icon(
            scene,
            root,
            engine,
            icons::CLOUD,
            icon_rect,
            icon_color,
        );
        if self.tone == CloudPodsTone::Working {
            let dx = at.x + at.w - 4.5;
            let dy = at.y + 4.5;
            koru_draw::scene::fill(scene, root, p.bg, &koru_draw::scene::circle(dx, dy, 4.0));
            koru_draw::scene::fill(
                scene,
                root,
                p.success,
                &koru_draw::scene::circle(dx, dy, 2.6),
            );
        }
    }
}

pub(super) struct CountBadge(pub koru_ui::NumericBadge);
impl koru_draw::el::Leaf for CountBadge {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        let r = self.0.rect();
        (r.w, r.h)
    }
    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        _: &mut TextEngine,
        at: Rect,
        _: &FrameCx,
        _: koru_draw::el::ElState,
    ) {
        let r = self.0.rect();
        self.0.draw(
            scene,
            root * Affine::translate(((at.x - r.x) as f64, (at.y - r.y) as f64)),
        );
    }
}

pub(crate) const SEARCH: Key = Key::surface(SURFACE, "search-chats");
pub(crate) const FIELD: Key = Key::surface(SURFACE, "search-field");
pub(crate) const ALL: Key = Key::surface(SURFACE, "all-chats");
pub(crate) const BOTS: Key = Key::surface(SURFACE, "bot-chats");
pub(crate) const ROOMS: Key = Key::surface(SURFACE, "rooms");
pub(crate) const UNREAD: Key = Key::surface(SURFACE, "only-unread");
pub(crate) const FILTER: Key = Key::surface(SURFACE, "chat-filter");
pub(crate) const SHOW: Key = Key::surface(SURFACE, "show-all-chats");
pub(crate) const INFO: Key = Key::surface(SURFACE, "hidden-chats");
pub(crate) const NEW_ROOM: Key = Key::surface(SURFACE, "new-room");
pub(crate) const ADD: Key = Key::surface(SURFACE, "new-chat");
pub(crate) const CLOUD_PODS: Key = Key::surface(SURFACE, "cloud-pods");
pub(crate) const OPTIONS: Key = Key::surface(SURFACE, "list-options");
pub(crate) const TITLE: Key = Key::surface(SURFACE, "chats-heading");
pub(crate) const PARTS: [Key; 12] = [
    ALL, BOTS, ROOMS, SEARCH, FILTER, FIELD, SHOW, INFO, ADD, CLOUD_PODS, OPTIONS, TITLE,
];
pub(crate) const ROOM_PART: &str = "room-chat";
pub(super) fn thread_number(l: koru_i18n::Lang, n: u64) -> String {
    koru_i18n::time::LocaleFormat::for_system(Some(l.tag()), None)
        .whole_number_input(n.min(u32::MAX as u64) as u32)
}
pub(crate) fn room_key(id: Uuid) -> Key {
    Key::model(id.as_u128(), ROOM_PART)
}

/// The revision belongs to the row the user saw.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RoomAction {
    Archive(u64),
    Unarchive(u64, Uuid),
    Trash(u64),
    Cancel,
}

type RoomReply = std::sync::mpsc::Receiver<Result<ChatId, Failure>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrashedRoom {
    pub thread: ChatId,
    pub source: Uuid,
    pub name: String,
}

#[derive(Default)]
pub(super) struct Inbox {
    pub pending_change: Option<RoomReply>,
    pub pending_trash: Option<TrashedRoom>,
    pub change_error: Option<Words>,
    pub changed_room: Option<ChatId>,
    pub trashed_room: Option<TrashedRoom>,
    pub add_menu: bool,
    pub filter_menu: bool,
    pub wants_cloud_pods: bool,
    pub cloud_pods_open: bool,
    pub queue_open: bool,
    pub filters: Filters,
    pub rail: Cell<bool>,
    pub input: Option<Rc<RefCell<TextInput>>>,
    pub open: Option<ChatId>,
    pub unread: HashSet<ChatId>,
    pub observe_replies: bool,
    pub request: Option<ChatId>,
    pub form: Option<Box<new_room::RoomForm>>,
    pub created: Option<ChatId>,
    pub menu: Option<(ChatId, (f32, f32))>,
}

enum Item<'a> {
    Bot(&'a RosterBot),
    Room(&'a RoomThread),
}
impl Item<'_> {
    fn pin(&self) -> Pin {
        match self {
            Self::Bot(b) => Pin::Bot(b.id),
            Self::Room(r) => Pin::Room(ChatId::from_uuid(r.thread)),
        }
    }
    fn recent(&self) -> i64 {
        match self {
            Self::Bot(b) => b.summary.as_ref().map_or(0, |s| s.active_at_ms),
            Self::Room(r) => r.updated_at_ms,
        }
    }
}

#[derive(Default)]
struct Selection<'a> {
    items: Vec<Item<'a>>,
    hidden: usize,
}

impl BotsRoster {
    pub(super) fn progress_label(&self) -> Option<String> {
        let n = self.snapshot.as_ref()?.progress.as_ref()?.in_progress;
        (n != 0).then(|| {
            koru_i18n::fill(
                t(self.lang, Words::ThreadProgressCount),
                &[&thread_number(self.lang, n)],
            )
        })
    }
    pub(super) fn queue_activity(&self) -> String {
        let waiting = self.waiting_count().unwrap_or_default();
        let running = self.progress_label();
        if waiting == 0 {
            return running.unwrap_or_else(|| t(self.lang, Words::QueueAllDone).to_owned());
        }
        let needs = koru_i18n::fill(
            t(self.lang, Words::QueueNeedsCount),
            &[&thread_number(self.lang, waiting)],
        );
        match running {
            Some(line) => format!("{needs} · {line}"),
            None => needs,
        }
    }

    pub(crate) fn queue_label(&self) -> String {
        format!(
            "{} · {}",
            t(self.lang, Words::QueueInbox),
            self.queue_activity()
        )
    }
    pub(crate) fn rooms(&self) -> &[RoomThread] {
        self.snapshot.as_ref().map_or(&[], |s| s.rooms.as_slice())
    }

    pub(super) fn listed_rooms(&self) -> impl Iterator<Item = &RoomThread> {
        self.rooms().iter().chain(
            self.snapshot
                .iter()
                .filter(|_| self.archived_open)
                .flat_map(|s| &s.archived_rooms),
        )
    }

    pub(crate) fn listed_room(&self, chat: ChatId) -> Option<&RoomThread> {
        self.listed_rooms().find(|r| r.thread == chat.as_uuid())
    }

    pub(crate) fn room_actions(&self, chat: ChatId) -> Vec<RoomAction> {
        let Some(room) = self.listed_room(chat) else {
            return vec![];
        };
        if self.writes_blocked()
            || self.inbox.pending_change.is_some()
            || self
                .workspace
                .is_none_or(|w| w.as_uuid() != room.room.workspace_id)
        {
            return vec![];
        }
        let rev = room.revision;
        let mut actions = vec![];
        match room.lifecycle.as_str() {
            "active" => actions.push(RoomAction::Archive(rev)),
            "archived" => {
                if let Some(source) = room.held_by {
                    actions.push(RoomAction::Unarchive(rev, source));
                }
            }
            _ => return vec![],
        }
        actions.push(RoomAction::Trash(rev));
        actions
    }

    pub(crate) fn can_change_room(&self, chat: ChatId, action: RoomAction) -> bool {
        if action == RoomAction::Cancel {
            return true;
        }
        self.visible_room(chat) && self.room_actions(chat).contains(&action)
    }

    pub(crate) fn change_room(&mut self, thread: ChatId, action: RoomAction) -> bool {
        use koru_api_client::bot_threads::Command as Thread;
        if !self.can_change_room(thread, action) {
            return false;
        }
        let id = Uuid::new_v4();
        let mut pending_trash = None;
        let command = match action {
            RoomAction::Archive(revision) => Thread::ArchiveRoom {
                id,
                thread,
                revision,
            },
            RoomAction::Unarchive(revision, source) => Thread::RestoreRoom {
                id,
                thread,
                revision,
                source,
            },
            RoomAction::Trash(revision) => {
                let name = self
                    .listed_room(thread)
                    .map(|r| self.room_title(r).to_owned())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| t(self.lang, Words::QueueRoom).to_owned());
                pending_trash = Some(TrashedRoom {
                    thread,
                    source: id,
                    name,
                });
                Thread::TrashRoom {
                    id,
                    thread,
                    revision,
                }
            }
            RoomAction::Cancel => return false,
        };
        let sent = self.submit_room_change(command);
        if sent && self.inbox.pending_change.is_some() {
            self.inbox.pending_trash = pending_trash;
        }
        sent
    }

    pub(crate) fn submit_room_change(
        &mut self,
        command: koru_api_client::bot_threads::Command,
    ) -> bool {
        if self.writes_blocked() || self.inbox.pending_change.is_some() {
            return false;
        }
        let (reply, rx) = std::sync::mpsc::sync_channel(1);
        if self.link.as_ref().is_some_and(|link| {
            link.send(Command::Room {
                command: Box::new(command),
                reply,
            })
        }) {
            self.inbox.pending_change = Some(rx);
            self.inbox.change_error = None;
        } else {
            self.inbox.change_error = Some(Words::AssignOffline);
        }
        true
    }

    pub(crate) fn room_change_pending(&self) -> bool {
        self.inbox.pending_change.is_some()
    }

    pub(crate) fn poll_room_change(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(rx) = self.inbox.pending_change.as_ref() else {
            return false;
        };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Ok(Ok(chat)) => {
                self.inbox.changed_room = Some(chat);
                if let Some(trashed) = self.inbox.pending_trash.take()
                    && trashed.thread == chat
                {
                    self.inbox.trashed_room = Some(trashed);
                }
            }
            Ok(Err(Failure::Refused(_))) => {
                self.inbox.pending_trash = None;
                self.inbox.change_error = Some(Words::BotsErrNotDone);
            }
            Ok(Err(Failure::Unanswered)) | Err(TryRecvError::Disconnected) => {
                self.inbox.pending_trash = None;
                self.inbox.change_error = Some(Words::RoomUnknown);
            }
        }
        self.inbox.pending_change = None;
        self.fresh = false;
        true
    }

    pub(crate) fn take_changed_room(&mut self) -> Option<ChatId> {
        self.inbox.changed_room.take()
    }

    pub(crate) fn take_trashed_room(&mut self) -> Option<TrashedRoom> {
        self.inbox.trashed_room.take()
    }

    pub(crate) fn room_replies(&mut self) -> (&[(ChatId, u64)], bool) {
        let observe = std::mem::take(&mut self.inbox.observe_replies);
        let replies = self
            .snapshot
            .as_ref()
            .map_or(&[][..], |s| s.room_replies.as_slice());
        (replies, observe)
    }

    pub(crate) fn set_queue_open(&mut self, open: bool) -> bool {
        if self.inbox.queue_open == open {
            return false;
        }
        self.inbox.queue_open = open;
        true
    }

    pub(crate) fn set_cloud_pods_open(&mut self, open: bool) -> bool {
        if self.inbox.cloud_pods_open == open {
            return false;
        }
        self.inbox.cloud_pods_open = open;
        true
    }

    pub(crate) fn set_room_status(
        &mut self,
        open: Option<ChatId>,
        unread: HashSet<ChatId>,
    ) -> bool {
        if self.inbox.open == open && self.inbox.unread == unread {
            return false;
        }
        self.inbox.open = open;
        self.inbox.unread = unread;
        self.keep_focus();
        true
    }

    pub(crate) fn take_room_menu(&mut self) -> Option<(ChatId, (f32, f32))> {
        self.inbox.menu.take()
    }
    // A Room can be in the assignment slot or promoted to a Bot tab.
    // Only unread retains both conversations until their surfaces close.
    fn room_open(&self, id: ChatId) -> bool {
        self.inbox.open == Some(id) || self.navigation.current == Some(id)
    }

    fn room_row_selected(&self, id: ChatId) -> bool {
        self.room_open(id) && !(self.lane_shown() && self.room_directory(id).is_some())
    }

    pub(crate) fn visible_room(&self, chat: ChatId) -> bool {
        self.listed_rooms().any(|r| {
            r.thread == chat.as_uuid()
                && self.inbox.filters.visibility(
                    Kind::Rooms,
                    self.room_title(r),
                    self.inbox.unread.contains(&chat),
                    self.room_open(chat),
                ) == Visibility::Shown
        })
    }
    pub(super) fn room_menu(&mut self, key: Key, at: (f32, f32)) -> bool {
        if key.part != ROOM_PART || !self.focus_chat_control(key) {
            return false;
        }
        let koru_draw::el::Object::Model(id) = key.object else {
            return false;
        };
        self.inbox.menu = Some((ChatId::from_uuid(Uuid::from_u128(id)), at));
        true
    }
    pub(crate) fn keyboard_menu(&mut self, area: Rect, top: f32) -> bool {
        let Some(key) = self.focus else {
            return false;
        };
        let Some(r) = self.with_input_frame(area, top, |_, frame| frame.node(key).map(|n| n.rect))
        else {
            return false;
        };
        if self.thread_menu(key, None) || self.room_menu(key, (r.x, r.y + r.h)) {
            return true;
        }
        if matches!(key.part, ROW_PART | "bot-more") {
            let koru_draw::el::Object::Model(id) = key.object else {
                return false;
            };
            return self.press_key(more_key(BotId::from_uuid(Uuid::from_u128(id))));
        }
        false
    }

    pub(crate) fn take_room(&mut self) -> Option<ChatId> {
        // A creation receipt precedes the next Hub snapshot. Resolve the
        // new thread through the same authorized route as an existing row.
        if let Some(created) = self.inbox.created.take() {
            return Some(created);
        }
        let chat = self.inbox.request.take()?;
        if !self.visible_room(chat) {
            return None;
        }
        self.navigation.thread_room = None;
        Some(chat)
    }

    pub(crate) fn room_unread(&self, id: ChatId) -> bool {
        self.inbox.unread.contains(&id)
    }

    pub(crate) fn room_title<'a>(&self, r: &'a RoomThread) -> &'a str {
        if r.title.trim().is_empty() {
            t(self.lang, Words::QueueRoom)
        } else {
            &r.title
        }
    }
    fn selection(&self) -> Selection<'_> {
        let mut out = Selection::default();
        let mut add = |item, visibility| match visibility {
            Visibility::Shown => out.items.push(item),
            Visibility::Read => out.hidden += 1,
            Visibility::Excluded => {}
        };
        for b in &self.bots {
            add(
                Item::Bot(b),
                self.inbox.filters.visibility(
                    Kind::Bots,
                    &b.name,
                    self.navigation.unread.contains(&b.id),
                    self.selected == Some(b.id),
                ),
            );
        }
        for r in self.listed_rooms() {
            let chat = ChatId::from_uuid(r.thread);
            add(
                Item::Room(r),
                self.inbox.filters.visibility(
                    Kind::Rooms,
                    self.room_title(r),
                    self.inbox.unread.contains(&chat),
                    self.room_open(chat),
                ),
            );
        }
        let pins = self.pins();
        out.items.sort_by_key(|item| {
            (
                pins.iter()
                    .position(|p| *p == item.pin())
                    .unwrap_or(usize::MAX),
                std::cmp::Reverse(item.recent()),
            )
        });
        out
    }
    pub(super) fn visible_pins(&self) -> Vec<Pin> {
        let pins = self.pins();
        self.selection()
            .items
            .iter()
            .map(Item::pin)
            .take_while(|p| pins.contains(p))
            .collect()
    }
    pub(crate) fn visible_bot(&self, b: &RosterBot) -> bool {
        self.inbox.filters.visibility(
            Kind::Bots,
            &b.name,
            self.navigation.unread.contains(&b.id),
            self.selected == Some(b.id),
        ) == Visibility::Shown
    }
    pub(crate) fn is_filtered(&self) -> bool {
        let f = &self.inbox.filters;
        f.searching() || f.unread || f.kind != Kind::All
    }
    pub(super) fn chat_stops(&self, stops: &mut Vec<Key>) {
        if self.lane_expanded() {
            stops.extend(self.thread_keys());
            return;
        }
        if self.inbox.rail.get() && self.waiting_count().is_some() {
            stops.push(ALL_THREADS);
        }
        if self.snapshot.is_some() && !self.inbox.rail.get() {
            if self.has_chat_header() {
                if SHOW_STATUS_FILTER {
                    stops.push(FILTER);
                }
                stops.extend([ADD, OPTIONS]);
            }
            if self.compact || self.inbox.input.is_some() {
                stops.push(FIELD);
            }
            if self.inbox.input.is_some() {
                stops.push(SEARCH);
            }
            stops.extend([ALL, BOTS, ROOMS]);
            if self.waiting_count().is_some() {
                stops.push(ALL_THREADS);
            }
            if SHOW_CLOUD_PODS_BUTTON {
                stops.push(CLOUD_PODS);
            }
        }
        for item in self.selection().items {
            match item {
                Item::Bot(b) if self.inbox.rail.get() => stops.push(row_key(b.id)),
                Item::Bot(b) => {
                    stops.push(row_key(b.id));
                    stops.push(more_key(b.id));
                    if Some(b.id) == self.selected {
                        stops.extend(self.thread_keys());
                    }
                }
                Item::Room(r) => stops.push(room_key(r.thread)),
            }
        }
        if self.inbox.filters.unread && !self.inbox.rail.get() {
            stops.push(SHOW);
        }
    }

    pub(crate) fn focus_chat_control(&mut self, key: Key) -> bool {
        if !self.keyboard_stops().contains(&key) {
            return false;
        }
        self.focus = Some(key);
        self.reveal_owed = true;
        true
    }

    pub(super) fn press_chat(&mut self, key: Key) -> bool {
        if self.snapshot.is_none() {
            return false;
        }
        if key.part.starts_with("thread-") {
            return self.press_thread(key);
        }
        if self.lane_expanded() {
            return false;
        }
        if key.part == ROOM_PART {
            let Some(room) = self.listed_rooms().find(|r| room_key(r.thread) == key) else {
                return false;
            };
            let chat = ChatId::from_uuid(room.thread);
            if !self.focus_chat_control(key) {
                return false;
            }
            self.inbox.request = Some(chat);
            return true;
        }
        match key {
            ADD if self.has_chat_header() => self.inbox.add_menu = true,
            CLOUD_PODS if SHOW_CLOUD_PODS_BUTTON => self.inbox.wants_cloud_pods = true,
            FILTER if SHOW_STATUS_FILTER && self.has_chat_header() => self.inbox.filter_menu = true,
            OPTIONS if self.has_chat_header() => self.navigation.menu = Some((None, None)),
            NEW_ROOM => return self.begin_room(),
            ALL => self.inbox.filters.kind = Kind::All,
            BOTS => self.inbox.filters.kind = Kind::Bots,
            ROOMS => self.inbox.filters.kind = Kind::Rooms,
            UNREAD => self.inbox.filters.unread = !self.inbox.filters.unread,
            SHOW if self.inbox.filters.unread => self.inbox.filters.unread = false,
            SEARCH => {
                if self.inbox.input.take().is_some() {
                    self.inbox.filters.search("");
                } else {
                    let input = crate::input_engine::with(|e| {
                        TextInput::new(e, koru_draw::theme::role::row())
                    });
                    self.inbox.input = Some(Rc::new(RefCell::new(input)));
                }
            }
            FIELD if self.inbox.input.is_some() => {}
            FIELD if self.compact => return self.press_chat(SEARCH),
            _ => return false,
        }
        self.focus = Some(match key {
            SHOW | UNREAD if SHOW_STATUS_FILTER && !self.compact => FILTER,
            SHOW | UNREAD => ALL,
            SEARCH if self.inbox.input.is_some() || self.compact => FIELD,
            SEARCH => ALL,
            _ => key,
        });
        self.scroll = 0.;
        self.reveal_owed = true;
        true
    }

    pub(crate) fn search_key(
        &mut self,
        engine: &mut TextEngine,
        key: &Input,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if self.snapshot.is_none() || self.focus.is_none() || self.inbox.rail.get() {
            return false;
        }
        if let Some(answer) = self.thread_key(engine, key, text, mods) {
            return answer;
        }
        if self.inbox.input.is_some() && matches!(key, Input::Named(NamedKey::Escape)) {
            return self.press_chat(SEARCH);
        }
        if self.focus != Some(FIELD) || self.inbox.input.is_none() {
            if self.inbox.input.is_some()
                || mods.alt_key()
                || mods.control_key()
                || mods.super_key()
                || !text.is_some_and(|s| s.chars().any(|c| !c.is_whitespace() && !c.is_control()))
            {
                return false;
            }
            self.press_chat(SEARCH);
        }
        if matches!(key, Input::Named(NamedKey::Enter)) {
            let first = self
                .keyboard_stops()
                .into_iter()
                .find(|k| matches!(k.part, ROW_PART | ROOM_PART));
            if let Some(k) = first {
                self.press_key(k);
            }
            return true;
        }
        let Some(input) = &self.inbox.input else {
            return false;
        };
        let mut input = input.borrow_mut();
        if matches!(
            input.key(engine, key, text, mods),
            koru_ui::text_field::Typed::Passed
        ) {
            return false;
        }
        self.inbox.filters.search(input.raw_text());
        self.scroll = 0.;
        true
    }

    pub(crate) fn search_text(&self) -> String {
        self.inbox
            .input
            .as_ref()
            .map(|s| s.borrow().value())
            .unwrap_or_default()
    }

    pub(super) fn filter_control(
        &self,
        key: Key,
        words: Words,
        selected: bool,
        glyph: Option<char>,
    ) -> El {
        let label = t(self.lang, words);
        let mut e = row("Chat filter")
            .id(key)
            .items_center()
            .pad_x(Space::S1)
            .min_h(Metric::new("CHAT_FILTER_MIN", 28.))
            .radius(Radius::L)
            .states(&BOT_ROW_STATES)
            .selected(selected)
            .hit()
            .focusable()
            .action(Action::Click)
            .action(Action::Focus)
            .semantics(Role::Button)
            .name_text(label.to_owned());
        if let Some(g) = glyph {
            e = e.child(icon(g, IconSize::M).decorative().ink(if selected {
                Ink::Accent
            } else {
                Ink::Secondary
            }));
        } else {
            if key != SHOW {
                e = e.fill();
            }
            e = e.child(
                text(label)
                    .role(roles::ROW)
                    .fill()
                    .truncate()
                    .ink(if selected {
                        Ink::Primary
                    } else {
                        Ink::Secondary
                    }),
            );
        }
        e
    }
    pub(crate) fn set_compact(&mut self, compact: bool) {
        self.compact = compact;
    }

    pub(crate) fn has_chat_header(&self) -> bool {
        self.snapshot.is_some() && !self.compact && !self.lane_expanded()
    }

    pub(crate) fn take_add_menu(&mut self) -> bool {
        std::mem::take(&mut self.inbox.add_menu)
    }

    pub(crate) fn take_filter_menu(&mut self) -> bool {
        std::mem::take(&mut self.inbox.filter_menu)
    }

    pub(crate) fn set_unread_filter(&mut self, unread: bool) -> bool {
        self.only_unread() == unread || self.press_key(UNREAD)
    }

    pub(crate) fn only_unread(&self) -> bool {
        self.inbox.filters.unread
    }

    pub(crate) fn filter_label(&self) -> Words {
        if self.only_unread() {
            Words::InboxShowAll
        } else {
            Words::InboxOnlyUnread
        }
    }

    pub(super) fn header_button(&self, key: Key, words: Words, glyph: El) -> El {
        let size = HEADER_ACTION_SIZE;
        row("Chats header action")
            .id(key)
            .w(size)
            .h(size)
            .items_center()
            .radius(Radius::M)
            .states(&BOT_ROW_STATES)
            .hit()
            .focusable()
            .action(Action::Focus)
            .action(Action::Click)
            .semantics(Role::Button)
            .name_text(t(self.lang, words))
            .child(spacer())
            .child(glyph)
            .child(spacer())
    }
    pub(super) fn cloud_pods_chip(&self) -> El {
        let size = Metric::new("Chat scope height", 30.);
        let label = if self.cloud_pods.tooltip.is_empty() {
            t(self.lang, Words::CloudPodsTitle).to_owned()
        } else {
            self.cloud_pods.tooltip.clone()
        };
        row("Cloud Pods")
            .id(CLOUD_PODS)
            .w(size)
            .h(size)
            .items_center()
            .radius(Radius::Full)
            .states(&BOT_ROW_STATES)
            .selected(self.inbox.cloud_pods_open)
            .hit()
            .focusable()
            .action(Action::Focus)
            .action(Action::Click)
            .semantics(Role::Button)
            .name_text(label)
            .child(spacer())
            .child(
                leaf(
                    "Cloud Pods icon",
                    CloudPodsHeaderLeaf {
                        tone: self.cloud_pods.tone,
                        active: self.inbox.cloud_pods_open,
                    },
                )
                .decorative(),
            )
            .child(spacer())
    }

    pub(super) fn chat_header(&self) -> El {
        use crate::panes::explore;
        let button = |key, words, glyph| self.header_button(key, words, glyph);
        let mut parts = vec![
            explore::pane_title(TITLE, t(self.lang, Words::BotsTitle)),
            button(
                ADD,
                Words::ChatsNew,
                icon(icons::PLUS, IconSize::M)
                    .decorative()
                    .ink(Ink::Secondary),
            ),
            button(
                OPTIONS,
                Words::A11yMoreActions,
                icon(icons::DOTS_THREE, IconSize::M)
                    .decorative()
                    .ink(Ink::Secondary),
            ),
        ];
        if SHOW_STATUS_FILTER {
            parts.insert(
                1,
                button(FILTER, Words::A11yTaskFilters, filter_glyph()).selected(self.only_unread()),
            );
        }
        if self.lang.is_rtl() {
            parts.reverse();
        }
        row("Chats header")
            .h(HEADER_HEIGHT)
            .items_center()
            .gap(Space::S0_5)
            .pad_x(Space::S2)
            .pad_start(Space::S4)
            .children(parts)
    }

    fn compact_inbox_chip(&self, count: u64) -> El {
        let active = self.inbox.queue_open;
        let glyph = icon(icons::TRAY, IconSize::S)
            .decorative()
            .ink(if count > 0 {
                Ink::Accent
            } else if active {
                Ink::Primary
            } else {
                Ink::Secondary
            });
        let mut chip = row("Inbox")
            .id(ALL_THREADS)
            .h(Metric::new("Chat scope height", 30.))
            .items_center()
            .radius(Radius::Full)
            .states(&BOT_ROW_STATES)
            .selected(active)
            .hit()
            .focusable()
            .action(Action::Focus)
            .action(Action::Click)
            .semantics(Role::Button)
            .name_text(self.queue_label());
        if count > 0 {
            chip = chip.pad_x(Space::S2).gap(Space::S1).child(glyph).child(
                text(thread_number(self.lang, count))
                    .named("Inbox count")
                    .role(roles::META)
                    .weight(FontWeight::SemiBold)
                    .ink(Ink::Accent),
            );
        } else {
            chip = chip
                .w(Metric::new("Chat scope height", 30.))
                .child(spacer())
                .child(glyph)
                .child(spacer());
        }
        chip
    }

    pub(super) fn chat_filters(&self, width: f32) -> Option<El> {
        self.snapshot.as_ref()?;
        let f = &self.inbox.filters;
        let mut filters = col("Chat filters").gap(Space::S2).pad_x(Space::S2);
        if self.compact || self.inbox.input.is_some() {
            let placeholder = t(self.lang, Words::InboxSearch);
            let focused = self.focus == Some(FIELD);
            let field = if let Some(input) = &self.inbox.input {
                leaf(
                    "Chat search",
                    TextInputLeaf {
                        input: input.clone(),
                        // The whole row owns the form plate, including the close button.
                        style: InputStyle {
                            fill: None,
                            border: None,
                            ..InputStyle::form(focused)
                        },
                        focused,
                        placeholder: placeholder.into(),
                        height: 34.,
                    },
                )
                .semantic()
            } else {
                row("Chat search")
                    .items_center()
                    .pad_x(Space::S3)
                    .h(Metric::new("Search height", 34.))
                    .radius(Radius::M)
                    .bg(Surface::Chip)
                    .states(&BOT_ROW_STATES)
                    .child(
                        text(placeholder)
                            .role(roles::UI)
                            .ink(Ink::Secondary)
                            .fill()
                            .truncate(),
                    )
            };
            let mut parts = vec![
                field
                    .fill()
                    .id(FIELD)
                    .hit()
                    .focusable()
                    .action(Action::Focus)
                    .action(Action::Click)
                    .semantics(Role::TextInput)
                    .name_text(placeholder),
            ];
            if self.inbox.input.is_some() {
                parts.push(self.filter_control(
                    SEARCH,
                    Words::BotsDialogCancel,
                    false,
                    Some(icons::WINDOW_CLOSE),
                ));
            }
            if self.lang.is_rtl() {
                parts.reverse();
            }
            let mut search = row("Search chats").items_center().children(parts);
            if self.inbox.input.is_some() {
                search = search
                    .bg(Surface::Raised)
                    .radius(Radius::L)
                    .pad_x(Space::S1);
            }
            filters = filters.child(search);
        }
        let waiting = self.waiting_count();
        let actions_reserve = if SHOW_CLOUD_PODS_BUTTON { 30. } else { 0. }
            + match waiting {
                Some(n) if n > 0 => 54.,
                Some(_) => 34.,
                None => 0.,
            };
        let avail = (width - 28. - actions_reserve).max(78.);
        let pad = if width < 210. {
            Space::S1_5
        } else if width < 250. || (SHOW_CLOUD_PODS_BUTTON && width < 280.) {
            Space::S2
        } else {
            Space::Px(11.)
        };
        let mut scope_items: Vec<El> = [
            (ALL, Words::QueueAll, Kind::All, 0.27),
            (BOTS, Words::BotsTitle, Kind::Bots, 0.33),
            (ROOMS, Words::RoomPaneRooms, Kind::Rooms, 0.40),
        ]
        .into_iter()
        .map(|(key, words, kind, share)| {
            scope_chip(key, t(self.lang, words), f.kind == kind, pad)
                .max_w(Metric::new("Chat scope limit", avail * share))
        })
        .collect();
        let mut action_items: Vec<El> = Vec::with_capacity(2);
        if let Some(count) = waiting {
            action_items.push(self.compact_inbox_chip(count));
        }
        if SHOW_CLOUD_PODS_BUTTON {
            action_items.push(self.cloud_pods_chip());
        }
        if self.lang.is_rtl() {
            scope_items.reverse();
            action_items.reverse();
        }
        let scopes = if self.lang.is_rtl() {
            row("Chat scopes").pad_end(Space::S2)
        } else {
            row("Chat scopes").pad_start(Space::S2)
        }
        .items_center()
        .gap(Space::S0_5)
        .children(scope_items);
        let row_bar = if action_items.is_empty() {
            if self.lang.is_rtl() {
                row("Chat scope alignment").child(spacer()).child(scopes)
            } else {
                scopes
            }
        } else {
            let actions = row("Chat scope actions")
                .items_center()
                .gap(Space::S0_5)
                .children(action_items);
            if self.lang.is_rtl() {
                row("Chat scope alignment")
                    .items_center()
                    .gap(Space::S1)
                    .child(actions)
                    .child(spacer())
                    .child(scopes)
            } else {
                row("Chat scope alignment")
                    .items_center()
                    .gap(Space::S1)
                    .child(scopes)
                    .child(spacer())
                    .child(actions)
            }
        };
        Some(filters.child(row_bar))
    }
    pub(super) fn rail_chats(&self) -> Vec<El> {
        self.selection()
            .items
            .into_iter()
            .map(|item| match item {
                Item::Bot(bot) => self.bot_rail_row(bot),
                Item::Room(room) => self.room_row(room, true),
            })
            .collect()
    }
    fn room_row(&self, r: &RoomThread, rail: bool) -> El {
        let id = ChatId::from_uuid(r.thread);
        let name = self.room_title(r);
        let unread = self.inbox.unread.contains(&id);
        let mut preview = r
            .room
            .participants
            .iter()
            .filter(|m| !m.deleted)
            .map(|m| m.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if preview.is_empty() {
            preview = t(self.lang, Words::QueueRoom).into();
        }
        if r.lifecycle == "archived" {
            preview = format!("{} · {preview}", t(self.lang, Words::BotsArchived));
        }
        let avatar = if let Some(faces) = RoomAvatar::new(r, 36) {
            leaf("Room faces", faces).decorative()
        } else {
            icon(icons::CHATS_CIRCLE, IconSize::L)
                .decorative()
                .w(Metric::new("ROOM_FACE", 36.))
                .h(Metric::new("ROOM_FACE", 36.))
        };
        let label = format!(
            "{} · {name} · {preview}{}",
            t(self.lang, Words::QueueRoom),
            if unread {
                format!(" · {}", t(self.lang, Words::ChatsStatusUnread))
            } else {
                String::new()
            }
        );
        if rail {
            use koru_draw::el::spacer;
            return row("Room rail slot")
                .child(spacer())
                .child(
                    row("Room tile")
                        .id(room_key(r.thread))
                        .w(super::super::faces::RAIL_TILE)
                        .h(super::super::faces::RAIL_TILE)
                        .items_center()
                        .states(&BOT_ROW_STATES)
                        .radius(Radius::L)
                        .selected(self.room_row_selected(id))
                        .hit()
                        .focusable()
                        .action(Action::Click)
                        .action(Action::Focus)
                        .semantics(Role::ListItem)
                        .name_text(label)
                        .child(spacer())
                        .child(avatar)
                        .child(spacer()),
                )
                .child(spacer());
        }
        ChatRow {
            kind: Kind::Rooms,
            key: room_key(r.thread),
            name,
            preview,
            label,
            selected: self.room_row_selected(id),
            stale: self.writes_blocked(),
            rtl: self.lang.is_rtl(),
        }
        .element(
            avatar,
            unread.then(|| self.unread_mark()).into_iter().chain({
                let key = Key::model(r.thread.as_u128(), "room-more");
                if matches!(self.hover_archived,Some(h) if h==key || h==room_key(r.thread)) {
                    Some(
                        koru_draw::el::boxed("Room actions")
                            .id(key)
                            .w(metrics::TRAILING_LANE_W)
                            .h(metrics::NAV_ROW_MIN)
                            .radius(Radius::S)
                            .hit()
                            .semantics(Role::Button)
                            .name(Words::A11yMoreActions)
                            .action(Action::Click)
                            .states(&BOT_ROW_STATES)
                            .child(icon(icons::DOTS_THREE, IconSize::S).decorative()),
                    )
                } else if self.pins().contains(&Pin::Room(id)) {
                    Some(
                        icon(icons::PUSH_PIN, IconSize::S)
                            .decorative()
                            .ink(Ink::Secondary),
                    )
                } else {
                    None
                }
            }),
        )
    }

    pub(super) fn chat_rows(&self) -> Vec<El> {
        let visible = self.selection();
        let mut rows = Vec::new();
        let pins = self.pins();
        let mut pinned = false;
        for item in &visible.items {
            let is_pin = pins.contains(&item.pin());
            if pinned && !is_pin {
                rows.push(
                    col("Pinned conversations divider")
                        .pad_x(Space::S2)
                        .pad_y(Space::S1)
                        .child(koru_draw::el::divider(koru_draw::theme::Line::Divider)),
                );
            }
            pinned = is_pin;
            match item {
                Item::Bot(b) => {
                    rows.push(self.bot_row(b));
                    if self.selected == Some(b.id)
                        && self.lane_shown()
                        && let Some(group) = self.nested_threads()
                    {
                        rows.push(group);
                    }
                }
                Item::Room(r) => rows.push(self.room_row(r, false)),
            }
        }
        if self.inbox.filters.unread {
            let count = koru_i18n::time::LocaleFormat::for_system(Some(self.lang.tag()), None)
                .whole_number_input(visible.hidden.min(u32::MAX as usize) as u32);
            let message = if rows.is_empty() {
                t(self.lang, Words::InboxRead).into()
            } else {
                koru_i18n::fill(
                    t(
                        self.lang,
                        if visible.hidden == 1 {
                            Words::InboxHiddenOne
                        } else {
                            Words::InboxHidden
                        },
                    ),
                    &[&count],
                )
            };
            rows.push(
                Self::sentence("Unread filter summary", INFO, &message)
                    .semantics(Role::Group)
                    .name_text(message),
            );
            rows.push(self.filter_control(SHOW, Words::InboxShowAll, false, None));
        } else if rows.is_empty() && self.is_filtered() {
            let label = t(self.lang, Words::InboxNoMatch);
            rows.push(
                Self::sentence("No matching chats", INFO, label)
                    .semantics(Role::Group)
                    .name_text(label.to_owned()),
            );
        }
        rows
    }
    pub(crate) fn inbox_revision(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.compact.hash(&mut h);
        self.snapshot.is_some().hash(&mut h);
        self.snapshot
            .as_ref()
            .and_then(|s| s.progress.as_ref().map(|p| p.in_progress))
            .hash(&mut h);
        self.offers_room().hash(&mut h);
        self.inbox.filters.hash(&mut h);
        self.thread_revision().hash(&mut h);
        for bot in &self.bots {
            self.navigation.unread.contains(&bot.id).hash(&mut h);
        }
        self.inbox.input.is_some().hash(&mut h);
        self.search_text().hash(&mut h);
        self.inbox.open.hash(&mut h);
        self.navigation.current.hash(&mut h);
        for r in self.listed_rooms() {
            r.lifecycle.hash(&mut h);
            r.thread.hash(&mut h);
            r.title.hash(&mut h);
            r.updated_at_ms.hash(&mut h);
            self.inbox
                .unread
                .contains(&ChatId::from_uuid(r.thread))
                .hash(&mut h);
            for p in &r.room.participants {
                p.bot_id.hash(&mut h);
                p.avatar.hash(&mut h);
                p.name.hash(&mut h);
                p.deleted.hash(&mut h);
            }
        }
        h.finish()
    }
}
