// SPDX-License-Identifier: MPL-2.0
//! The companion keeps the same list, conversation and Inbox across widths.
//! The conversation and its addressed card share the 3.4 shell.
use super::*;
use crate::bots::queue::small::{Request, SmallChatView};
use koru_ai_ui::small_chat::{Control, Header, Host};
use koru_draw::{
    icons,
    theme::{Ink, Metric, Space, roles},
};
use koru_ui::icon_button::{self, Metrics, State, Tone};
use koru_workspace_host::FloatCommand;
use vello::{Scene, kurbo::Affine};
use winit::keyboard::{Key, ModifiersState, NamedKey};

const BUTTON: Metric = Metric::new("Compact chat action", 32.);
pub(super) const HEIGHT: Metric = Metric::new("Compact chat heading", 48.);
#[derive(Clone, Copy)]
pub(super) enum Destination {
    Chat(ChatId),
    Card(ChatId),
    Details(ChatId, Section),
    Threads(BotId),
    Inbox,
    InboxThread(ChatId),
    InboxStep(queue::InboxPlace),
}
pub(super) struct Conversation {
    pub view: SmallChatView,
    pub bot: RosterBot,
    pub room: bool,
    room_revision: Option<u64>,
    origin: Option<crate::bots::view::assignment::Header>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Button {
    ShowRail,
    Back,
    Pin,
    Unread,
    Create,
    Open,
    Dock,
    Close,
}

impl Button {
    pub fn part(self) -> &'static str {
        match self {
            Self::ShowRail => "show-rail",
            Self::Back => "back",
            Self::Pin => "pin",
            Self::Unread => "only-unread",
            Self::Open => "open",
            Self::Create => "create",
            Self::Dock => "dock",
            Self::Close => "close",
        }
    }
    pub fn label(self, queue: bool) -> Words {
        match self {
            Self::ShowRail => Words::FloatChatShowRail,
            Self::Back => Words::Back,
            Self::Pin => Words::FloatKeepOnTop,
            Self::Open if queue => Words::InboxOpenMain,
            Self::Open => Words::ChatsOpenWindow,
            Self::Create => Words::ChatsNew,
            Self::Unread => Words::InboxOnlyUnread,
            Self::Dock => Words::FloatChatDock,
            Self::Close => Words::ViewerClose,
        }
    }
    fn glyph(self, rtl: bool) -> Option<char> {
        Some(match self {
            Self::Unread => return None,
            Self::ShowRail => icons::PANEL_LEFT,
            Self::Back if rtl => icons::ARROW_RIGHT,
            Self::Back => icons::ARROW_LEFT,
            Self::Pin => icons::PUSH_PIN,
            Self::Open => icons::POP_OUT,
            Self::Create => icons::PLUS,
            Self::Dock => icons::WINDOW_RESTORE,
            Self::Close => icons::WINDOW_CLOSE,
        })
    }
    pub(super) fn key(self) -> el::Key {
        el::Key::surface("compact-chat", self.part())
    }
}

impl Chats {
    pub(super) fn small(&self) -> Option<&Conversation> {
        let Visit::Small(s) = self.visits.get(&self.active?)? else {
            return None;
        };
        Some(s)
    }
    pub(super) fn small_mut(&mut self) -> Option<&mut Conversation> {
        let Visit::Small(s) = self.visits.get_mut(&self.active?)? else {
            return None;
        };
        Some(s)
    }
    pub(super) fn on_list(&self) -> bool {
        self.compact && self.active.is_none() && !self.in_queue
    }
    // Inbox can fill the right pane even before the roster arrives. Keep
    // pending Bot/Room opens intact and don't auto-open across workspaces.
    pub(super) fn fill_wide_pane(&mut self) {
        if self.split_chat()
            && self.on_list()
            && let Some(queue) = self.queue.as_mut()
        {
            self.in_queue = true;
            self.compact_focus = None;
            queue.floating = true;
            queue.visibility(self.scope, true);
        }
    }

    pub(super) fn select_wide_chat(&mut self) -> bool {
        if !self.columns.select_on_widen {
            return false;
        }
        // Show all from a narrow chat already has a selected thread.
        // Restore that same visit beside its directory when it widens.
        if self.roster.lane_expanded()
            && let Some(bot) = self.lane.as_ref().and_then(|lane| lane.bot())
            && let Some(id) = self.roster.current_thread(bot)
            && self.visits.contains_key(&id)
        {
            self.forward_path.clear();
            return self.select_chat(id);
        }
        if self.active.is_some()
            || self.roster.lane_expanded()
            || self.roster.is_filtered()
            || self.roster.room_form().is_some()
            || self.menu.is_some()
        {
            self.columns.select_on_widen = false;
            return false;
        }
        let Some(row) = self
            .roster
            .bots()
            .iter()
            .filter(|b| !b.archived && self.roster.visible_bot(b))
            .min_by_key(|b| std::cmp::Reverse(b.summary.as_ref().map_or(0, |s| s.active_at_ms)))
            .cloned()
        else {
            if self.roster.load() == roster::Load::Ready {
                self.columns.select_on_widen = false;
            }
            return false;
        };
        self.columns.select_on_widen = false;
        let chat = row.main_chat;
        self.open(row, chat)
    }
    pub(super) fn compact_title(&self) -> Words {
        if self.in_queue {
            Words::QueueInbox
        } else {
            Words::BotsTitle
        }
    }

    fn identity(&self, bot: &RosterBot, id: ChatId, room: bool) -> Header {
        let lang = crate::format::lang();
        let mut room_avatar = None;
        let (title, status, ink) = if room {
            let r = self
                .roster
                .rooms()
                .iter()
                .find(|r| r.thread == id.as_uuid());
            let name = r
                .map(|r| r.title.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(t(lang, Words::QueueRoom));
            let mut members = vec![t(lang, Words::QueueRoom).to_string()];
            if let Some(r) = r {
                room_avatar = koru_chats_ui::inbox::RoomAvatar::new(r, 36);
                for p in r.room.participants.iter().filter(|p| !p.deleted) {
                    members.push(if Some(p.bot_id) == r.room.lead_bot {
                        format!("{} ({})", p.name, t(lang, Words::RoomPaneLead))
                    } else {
                        p.name.clone()
                    });
                }
            }
            (name.into(), members.join(" · "), Ink::Secondary)
        } else {
            let pill = self.pill.pill(bot.id.as_uuid());
            let active = self.roster.activity_of(bot.id);
            let (status, ink) = if pill.count > 0 {
                (t(lang, Words::ChatsStatusNeedsYou), Ink::Accent)
            } else if bot.paused {
                (t(lang, Words::BotsPaused), Ink::Hint)
            } else if active.get(&id) == Some(&koru_chats_ui::ChatStatus::Working) {
                (t(lang, Words::ChatsStatusWorking), Ink::Success)
            } else {
                ("", Ink::Secondary)
            };
            (bot.display_name(lang), status.into(), ink)
        };
        Header {
            host: Host::Desktop {
                can_float: if room {
                    self.roster.can_float_room(id)
                } else {
                    self.roster.float_action(bot.id) == Some(Words::SmallChatFloat)
                },
            },
            title,
            bot: bot.display_name(lang),
            avatar: bot.avatar,
            room_avatar,
            status,
            ink,
        }
    }

    pub(super) fn open_small(
        &mut self,
        bot: RosterBot,
        chat: ChatId,
        room: bool,
        origin: Option<crate::bots::view::assignment::Header>,
    ) -> bool {
        let Some(scope) = self.scope else {
            return false;
        };
        self.forward_path.clear();
        let source = self.roster.room_directory(chat).map(|(id, _)| id);
        if (room && source.is_none())
            || self
                .lane
                .as_ref()
                .is_some_and(|v| v.bot() != Some(source.unwrap_or(bot.id)))
        {
            self.lane = None;
        }
        if !room && self.lane.is_none() {
            self.lane = Some(Box::new(BotView::opened_on(&bot, chat, None)));
        }
        if let Some(lane) = self.lane.as_mut() {
            lane.release_conversation();
        }
        if !self.visits.contains_key(&chat) {
            let owned = koru_ai_ui::OwnedConversation {
                chat,
                destination: bot.home,
                provider: bot.provider.clone(),
                offers: crate::bots::view::BOT_OFFERS,
                refusals: crate::bots::view::BOT_REFUSALS,
            };
            let surface = crate::ai_chat_view::AiChatView::owned(owned).into_surface();
            let mut view = SmallChatView::new(
                self.identity(&bot, chat, room),
                surface,
                scope,
                self.sessions.clone(),
            );
            view.enable_thread_picker(!room);
            self.visits.insert(
                chat,
                Visit::Small(Box::new(Conversation {
                    view,
                    bot,
                    room,
                    room_revision: None,
                    origin: None,
                })),
            );
        }
        if let Some(Visit::Small(v)) = self.visits.get_mut(&chat) {
            v.view.set_window_pin(self.pinned);
            v.origin = origin;
        }
        self.select_chat(chat);
        self.refresh_small();
        true
    }
    pub(super) fn refresh_small(&mut self) {
        let Some(chat) = self.active else { return };
        let Some(s) = self.small() else { return };
        let bot = self.roster.row(s.bot.id).unwrap_or(&s.bot).clone();
        let mut header = self.identity(&bot, chat, s.room);
        if let Some(origin) = &s.origin
            && !self.roster.writes_blocked()
        {
            let label = format!(
                "{} · {}",
                t(crate::format::lang(), Words::AssignmentOriginOpen),
                origin.title
            );
            if origin.source.is_some() {
                header.host = Host::Page {
                    output: Some(label),
                };
            } else {
                header.status = origin.title.to_string();
            }
        }
        let pill = (!s.room).then(|| self.pill.pill(bot.id.as_uuid()));
        let room = self
            .roster
            .rooms()
            .iter()
            .find(|r| r.thread == chat.as_uuid());
        let revision = room.map(|r| r.revision);
        let names = room.map(|r| {
            r.room
                .participants
                .iter()
                .filter(|p| !p.deleted)
                .map(|p| (p.bot_id, p.name.clone()))
                .collect()
        });
        if let Some(s) = self.small_mut() {
            s.bot = bot;
            s.view.update(header, pill);
            if let Some(names) = names {
                s.view.surface_mut().set_mention_names(&names);
                if s.room_revision != revision {
                    if s.room_revision.is_some() {
                        s.view.surface_mut().refresh_room();
                    }
                    s.room_revision = revision;
                }
            }
        }
    }
    pub(super) fn small_requests(&mut self) -> bool {
        let Some(id) = self.active else { return false };
        let Some(s) = self.small_mut() else {
            return false;
        };
        match s.view.take_request() {
            Some(Request::Header(Control::Back)) => self.return_to_inbox() || self.back_to_list(),
            Some(Request::Header(Control::ShowRail)) => self.show_rail(),
            Some(Request::Header(Control::Context)) => self.toggle_details(),
            Some(Request::Header(Control::Pin)) => self.toggle_pin(),
            Some(Request::Header(Control::Threads)) => {
                let bot = s.bot.id;
                let at = s.view.thread_anchor();
                self.thread_menu(bot, (self.body.x + at.0, self.body.y + at.1 + 5.))
                    || self.back_to_list()
            }
            Some(Request::Header(Control::Close)) => self.close_compact(),
            Some(Request::Header(Control::Open)) => {
                let destination = if s.room {
                    Forward::Room(id)
                } else {
                    Forward::Chat(s.bot.clone(), id)
                };
                self.open_in_main(destination)
            }
            Some(Request::Header(Control::Output)) => {
                let Some(source) = s.origin.as_ref().and_then(|h| h.source.clone()) else {
                    return false;
                };
                if self.roster.writes_blocked()
                    || self
                        .scope
                        .is_none_or(|s| s.workspace.as_uuid() != source.workspace.as_uuid())
                {
                    return false;
                }
                self.handle_chat_request(ChatRequest::Page(koru_editor::trigger::DocumentTarget {
                    document: source.document,
                    node: Some(source.node),
                }))
            }
            Some(Request::Header(Control::Float)) => {
                if s.room {
                    self.roster.request_float_room(id)
                } else {
                    let bot = s.bot.id;
                    self.roster.request_float(bot, Words::SmallChatFloat, None)
                }
            }
            None => false,
            Some(Request::Queue(request)) => self.queue_target(Some(request)),
            Some(Request::Chat(request)) => self.handle_chat_request(request),
        }
    }
    pub(super) fn go_forward(&mut self) -> bool {
        if self.menu.is_some() || self.panel.floating || self.roster.room_form().is_some() {
            return false;
        }
        let Some(next) = self.forward_path.pop() else {
            return false;
        };
        let moved = match next {
            Destination::InboxThread(id)
                if self.active.is_none() && self.visits.contains_key(&id) =>
            {
                let moved = self.select_chat(id);
                self.from_inbox = moved;
                moved
            }
            Destination::Chat(id) if self.on_list() => {
                let Some(Visit::Small(visit)) = self.visits.get(&id) else {
                    return false;
                };
                let (bot, room, origin) = (visit.bot.clone(), visit.room, visit.origin.clone());
                let remaining = std::mem::take(&mut self.forward_path);
                let ok = if room {
                    self.open_room(id)
                } else {
                    self.open_small(bot, id, false, origin)
                };
                self.forward_path = remaining;
                ok
            }
            Destination::Card(id) if self.active == Some(id) => {
                self.small_mut().is_some_and(|s| s.view.resume_card())
            }
            Destination::Details(id, section) if self.active == Some(id) => {
                self.pane_action(library::Action::Section(section))
            }
            Destination::Threads(bot)
                if self.on_list() && self.lane.as_ref().and_then(|l| l.bot()) == Some(bot) =>
            {
                self.roster
                    .thread_keys()
                    .into_iter()
                    .find(|k| k.part == roster::threads::ALL)
                    .is_some_and(|key| self.roster.press_key(key))
            }
            Destination::Inbox if self.on_list() && self.queue.is_some() => {
                self.in_queue = true;
                self.queue.as_mut().unwrap().visibility(self.scope, true);
                self.focus_on(Focus::Chat);
                true
            }
            Destination::InboxStep(place) if self.in_queue => {
                self.queue.as_mut().is_some_and(|q| q.resume_inbox(place))
            }
            _ => false,
        };
        if moved {
            self.list_tip.clear();
            self.layout();
        } else {
            self.forward_path.push(next);
        }
        moved
    }
    // Reuse the parked queue. show_queue opens a fresh pass and loses the
    // directory's search, loaded pages, scroll position and focused row.
    pub(super) fn return_to_inbox(&mut self) -> bool {
        let Some(chat) = self
            .active
            .filter(|_| self.from_inbox && self.queue.is_some())
        else {
            return false;
        };
        self.forward_path.push(Destination::InboxThread(chat));
        self.leave();
        self.active = None;
        self.in_queue = self.compact;
        self.queue.as_mut().unwrap().visibility(self.scope, true);
        self.sync_selection();
        self.layout();
        self.focus_on(Focus::Chat);
        true
    }

    pub(super) fn back_to_list(&mut self) -> bool {
        // The list is already present. Keep the current visit (including
        // its draft and scroll position) and don't add a history entry.
        if self.split_chat() {
            self.compact_focus = None;
            if self.rail_hidden() {
                self.show_rail();
            }
            self.focus_on(Focus::List);
            return true;
        }
        if let Some(id) = self.active {
            self.forward_path.push(Destination::Chat(id));
        } else if self.in_queue {
            self.forward_path.push(Destination::Inbox);
        }
        if self.lane.is_none()
            && let Some(s) = self.small().filter(|s| !s.room)
        {
            self.lane = Some(Box::new(BotView::opened_on(&s.bot, s.bot.main_chat, None)));
        }
        self.leave();
        self.active = None;
        self.origin = None;
        self.in_queue = false;
        if let Some(q) = self.queue.as_mut() {
            q.visibility(self.scope, false);
        }
        self.sync_selection();
        self.layout();
        self.focus_on(Focus::List);
        true
    }
    pub(super) fn close_compact(&mut self) -> bool {
        self.compact_command = Some(FloatCommand::CloseCompanion);
        true
    }
    fn toggle_pin(&mut self) -> bool {
        self.outgoing = Some(WindowRequest::TogglePin);
        true
    }
    pub(super) fn compact_label(&self, b: Button) -> Words {
        if b == Button::Pin && self.pinned {
            Words::FloatUnpinWindow
        } else if b == Button::Unread {
            self.roster.filter_label()
        } else if b == Button::Dock && self.item.is_some() {
            Words::FloatBotBack
        } else {
            b.label(self.in_queue)
        }
    }
    pub(super) fn buttons(&self) -> &'static [Button] {
        if !self.compact || self.active.is_some() || (self.on_list() && self.roster.lane_expanded())
        {
            return &[];
        }
        if self.in_queue
            && self.split_chat()
            && self.queue.as_ref().is_some_and(|q| q.at_inbox_root())
        {
            if self.rail_hidden() {
                &[
                    Button::ShowRail,
                    Button::Pin,
                    Button::Open,
                    Button::Dock,
                    Button::Close,
                ]
            } else {
                &[Button::Pin, Button::Open, Button::Dock, Button::Close]
            }
        } else if self.in_queue {
            if self.rail_hidden() {
                &[
                    Button::ShowRail,
                    Button::Back,
                    Button::Pin,
                    Button::Open,
                    Button::Dock,
                    Button::Close,
                ]
            } else {
                &[
                    Button::Back,
                    Button::Pin,
                    Button::Open,
                    Button::Dock,
                    Button::Close,
                ]
            }
        } else {
            const LIST: &[Button] = &[
                Button::Unread,
                Button::Create,
                Button::Pin,
                Button::Open,
                Button::Dock,
                Button::Close,
            ];
            if roster::inbox::SHOW_STATUS_FILTER {
                LIST
            } else {
                &LIST[1..]
            }
        }
    }
    pub(super) fn button_bounds(&self, b: Button) -> Option<Rect> {
        self.chrome.as_ref()?.1.node(b.key()).map(|n| n.rect)
    }
    pub(super) fn compact_tooltip(&self, x: f32, y: f32) -> Option<koru_ui::TooltipContent> {
        for &b in self.buttons() {
            if let Some(rect) = self.button_bounds(b).filter(|r| r.contains(x, y)) {
                let label = t(crate::format::lang(), self.compact_label(b));
                let tip =
                    koru_ui::TooltipContent::new((1u64 << 60) + b as u64, rect, label).wrapped();
                return Some(if b == Button::ShowRail {
                    tip.with_optional_shortcut(koru_keys::show_hint(
                        koru_keys::ShortcutId::ToggleExplore,
                        koru_keys::Section::Tooltip,
                    ))
                } else {
                    tip
                });
            }
        }
        self.small()?.view.header_tooltip(x, y, self.body)
    }
    pub(super) fn compact_shell(&self) -> el::El {
        let mut frame = el::col("Floating chat");
        let buttons = self.buttons();
        if !buttons.is_empty() {
            let l = crate::format::lang();
            let make_button = |b: Button| {
                let mut action = el::row("Compact action")
                    .id(b.key())
                    .w(BUTTON)
                    .h(BUTTON)
                    .focusable()
                    .hit()
                    .semantics(el::Role::Button)
                    .name_text(t(l, self.compact_label(b)))
                    .action(el::Action::Click);
                if b == Button::Unread {
                    action = action
                        .states(&roster::BOT_ROW_STATES)
                        .items_center()
                        .radius(theme::Radius::M)
                        .selected(self.roster.only_unread())
                        .child(el::spacer())
                        .child(roster::inbox::filter_glyph())
                        .child(el::spacer());
                }
                action
            };
            let leading = |b: Button| matches!(b, Button::ShowRail | Button::Back);
            let mut parts = vec![];
            for &b in buttons.iter().filter(|&&b| leading(b)) {
                parts.push(make_button(b));
            }
            if self.in_queue && !buttons.contains(&Button::Back) {
                parts.push(
                    el::row("Inbox icon")
                        .w(BUTTON)
                        .items_center()
                        .child(el::spacer())
                        .child(el::icon(icons::TRAY, theme::IconSize::M).decorative())
                        .child(el::spacer()),
                );
            }
            let label = t(l, self.voice.notice.map_or(self.compact_title(), |v| v.0));
            let key = el::Key::surface("compact-chat", "heading");
            parts.push(if self.in_queue {
                el::text(label)
                    .role(roles::POPOVER_HEADING)
                    .fill()
                    .truncate()
                    .id(key)
                    .semantics(el::Role::Heading)
                    .name_text(label)
            } else {
                crate::panes::explore::pane_title(key, label)
            });
            for &b in buttons.iter().filter(|&&b| !leading(b)) {
                parts.push(make_button(b));
            }
            if l.is_rtl() {
                parts.reverse();
            }
            frame = frame.child(
                el::row("Compact toolbar")
                    .h(self.header_height(HEIGHT))
                    .pad_x(Space::S2)
                    .gap(Space::S1)
                    .items_center()
                    .children(parts),
            );
        }
        frame.child(
            el::col(if self.on_list() {
                "Chats list"
            } else {
                "Chats content"
            })
            .fill(),
        )
    }
    pub(super) fn draw_buttons(&mut self, scene: &mut Scene, root: Affine) {
        for &b in self.buttons() {
            let Some(glyph) = b.glyph(crate::format::lang().is_rtl()) else {
                continue;
            };
            let glyph =
                if b == Button::Back && self.queue.as_ref().is_some_and(|q| q.at_inbox_root()) {
                    icons::TRAY
                } else {
                    glyph
                };
            if let Some(r) = self.button_bounds(b) {
                let _button = koru_draw::inspect::scope(
                    "Compact action",
                    "button",
                    root,
                    koru_draw::scene::rect(r.x, r.y, r.w, r.h),
                    |_| {},
                );
                icon_button::draw_focused(
                    scene,
                    root,
                    &mut self.engine,
                    r,
                    glyph,
                    State {
                        hovered: r.contains(self.pointer.0, self.pointer.1),
                        active: b == Button::Pin && self.pinned,
                        disabled: false,
                    },
                    Metrics::INLINE,
                    Tone::Default,
                    self.compact_focus == Some(b),
                );
            }
        }
    }
    pub(super) fn compact_action(&mut self, b: Button) -> bool {
        if !self.buttons().contains(&b) {
            return false;
        }
        match b {
            Button::ShowRail => self.show_rail(),
            Button::Back => self.inbox_back(),
            Button::Pin => self.toggle_pin(),
            Button::Open if self.in_queue => self.open_in_main(Forward::AllThreads),
            Button::Open => {
                self.pop_out = self.scope.map(|scope| Open {
                    scope,
                    selected: None,
                });
                true
            }
            Button::Dock => {
                self.compact_command = Some(FloatCommand::Dock);
                true
            }
            Button::Create => self.list_menu(roster::inbox::ADD),
            Button::Unread => self.roster.press_key(roster::inbox::UNREAD),
            Button::Close => self.close_compact(),
        }
    }
    pub(super) fn inbox_back(&mut self) -> bool {
        let place = self.queue.as_ref().and_then(|q| q.inbox_place());
        if self.queue.as_mut().is_some_and(|q| q.back_in_inbox()) {
            if let Some(place) = place {
                self.forward_path.push(Destination::InboxStep(place));
            }
            true
        } else {
            self.back_to_list()
        }
    }
    pub(super) fn compact_key(&mut self, key: &Key, mods: ModifiersState) -> bool {
        let controls = self.buttons();
        if controls.is_empty() {
            return false;
        }
        if matches!(key, Key::Named(NamedKey::F6)) {
            self.compact_focus = if self.compact_focus.is_some() {
                None
            } else {
                controls.first().copied()
            };
            return true;
        }
        let Some(b) = self.compact_focus else {
            return false;
        };
        match key {
            Key::Named(NamedKey::Enter | NamedKey::Space) => return self.compact_action(b),
            Key::Named(NamedKey::Tab | NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
                let reverse = if matches!(key, Key::Named(NamedKey::Tab)) {
                    mods.shift_key()
                } else {
                    matches!(key, Key::Named(NamedKey::ArrowLeft)) != crate::format::lang().is_rtl()
                };
                let i = controls.iter().position(|x| *x == b).unwrap_or_default();
                let next = if reverse {
                    i.checked_sub(1)
                } else {
                    Some(i + 1)
                };
                self.compact_focus = next.and_then(|at| controls.get(at).copied());
            }
            Key::Named(NamedKey::Escape) => self.compact_focus = None,
            _ => {}
        }
        true
    }
}
