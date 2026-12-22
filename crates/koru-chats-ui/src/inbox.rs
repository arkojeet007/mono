// SPDX-License-Identifier: MPL-2.0
//! Chat list and conversation header shared by workspace and chat windows.
//! Hosts own navigation, subscriptions, editing and the per-device seen book.
use koru_ai_core::bots::references::RoomThread;
use koru_draw::{
    el::{
        Action, El, ElState, FrameCx, Key, Leaf, Look, Ring, Role, StateRecipe, col, icon, row,
        text,
    },
    face::Face,
    geometry::Rect,
    icons,
    text::TextEngine,
    theme::{FontWeight, IconSize, Ink, Line, Metric, Radius, Space, Surface, roles},
};
use vello::{Scene, kurbo::Affine};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    All,
    Bots,
    Rooms,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Filters {
    pub kind: Kind,
    pub unread: bool,
    query: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Shown,
    Read,
    Excluded,
}
impl Filters {
    pub fn search(&mut self, query: &str) {
        self.query = query.trim().to_lowercase();
    }
    pub fn searching(&self) -> bool {
        !self.query.is_empty()
    }
    pub fn visibility(&self, kind: Kind, name: &str, unread: bool, open: bool) -> Visibility {
        if (self.kind != Kind::All && self.kind != kind)
            || (self.searching() && !name.to_lowercase().contains(&self.query))
        {
            Visibility::Excluded
        } else if self.unread && !unread && !open {
            Visibility::Read
        } else {
            Visibility::Shown
        }
    }
}

/// The directory puts the current lead first. Order by permanent Bot id
/// before choosing the tiles so a new lead cannot displace a face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomAvatar {
    members: Vec<(u8, String)>,
    size: u16,
}
impl RoomAvatar {
    pub fn new(room: &RoomThread, size: u16) -> Option<Self> {
        Self::from_info(&room.room, size)
    }
    pub fn from_info(room: &koru_ai_core::bots::references::RoomInfo, size: u16) -> Option<Self> {
        let mut ordered: Vec<_> = room.participants.iter().filter(|p| !p.deleted).collect();
        ordered.sort_unstable_by_key(|p| p.bot_id);
        let members: Vec<_> = ordered
            .into_iter()
            .take(4)
            .map(|p| (koru_ai_core::bots::bot_avatar(p.avatar), p.name.clone()))
            .collect();
        (!members.is_empty()).then_some(Self { members, size })
    }
    pub fn draw(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
    ) {
        let side = at.w.min(at.h);
        let n = self.members.len();
        let tile = match n {
            1 => side,
            2 => side * 0.62,
            _ => side * 0.48,
        };
        for (i, (face, name)) in self.members.iter().enumerate() {
            let x = if n == 2 || i % 2 == 1 {
                if i == 0 { 0. } else { side - tile }
            } else if n == 3 && i == 2 {
                (side - tile) * 0.5
            } else {
                0.
            };
            let y = if (n == 2 && i == 1) || i >= 2 {
                side - tile
            } else {
                0.
            };
            Face::new(*face, name).draw_in(
                scene,
                root,
                engine,
                Rect::new(at.x + x, at.y + y, tile, tile),
                cx.palette(),
            );
        }
    }
}
impl Leaf for RoomAvatar {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (self.size as f32, self.size as f32)
    }
    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _: ElState,
    ) {
        self.draw(scene, root, engine, at, cx);
    }
}

static STATES: StateRecipe = StateRecipe {
    name: "chat row",
    base: Look::NONE,
    selected: Look::bg(Surface::Selected),
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::bg(Surface::Selected),
    selected_pressed: Look::bg(Surface::Selected),
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

/// The trailing controls may be a menu target and an unread mark. The
/// status occupies a second line, never a third column beside the title.
pub struct ChatRow<'a> {
    pub key: Key,
    pub kind: Kind,
    pub name: &'a str,
    pub preview: String,
    pub label: String,
    pub selected: bool,
    pub stale: bool,
    pub rtl: bool,
}
impl ChatRow<'_> {
    pub fn element(self, avatar: El, tail: impl IntoIterator<Item = El>) -> El {
        let mut labels = col("Chat labels").fill().gap(Space::S0_5).child(
            text(self.name)
                .named(if self.kind == Kind::Bots {
                    "Bot name"
                } else {
                    "Room name"
                })
                .role(roles::UI)
                .ink(if self.stale { Ink::Hint } else { Ink::Primary })
                .weight(FontWeight::SemiBold)
                .truncate(),
        );
        if !self.preview.is_empty() {
            labels = labels.child(
                text(self.preview)
                    .named(if self.kind == Kind::Bots {
                        "Bot last message"
                    } else {
                        "Room members"
                    })
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate(),
            );
        }
        let mut parts = vec![avatar, labels];
        parts.extend(tail);
        if self.rtl {
            parts.reverse();
        }
        row("Chat row")
            .id(self.key)
            .min_h(Metric::new("CHAT_ROW_MIN", 52.))
            .pad_x(Space::S2)
            .gap(Space::S2_5)
            .items_center()
            .radius(Radius::M)
            .states(&STATES)
            .selected(self.selected)
            .hit()
            .focusable()
            .action(Action::Click)
            .action(Action::Focus)
            .semantics(Role::ListItem)
            .name_text(self.label)
            .children(parts)
    }
}

/// One conversation in either directory. The host supplies the same row
/// identity for paint, keyboard and accessibility, and may add a menu
/// target. An older service provides only a title (no speculative state).
pub struct ThreadRow<'a> {
    pub key: Key,
    pub lang: koru_i18n::Lang,
    pub title: &'a str,
    pub source: Option<&'a str>,
    pub activity: Option<&'a koru_ai_core::bots::threads::Row>,
    pub time: &'a str,
    pub selected: bool,
    pub unread: bool,
}

impl ThreadRow<'_> {
    /// Compact recents and the full directory identify conversations identically.
    pub fn glyph(activity: Option<&koru_ai_core::bots::threads::Row>) -> char {
        let Some(r) = activity else {
            return icons::CHAT_CIRCLE;
        };
        if r.room {
            icons::CHATS_CIRCLE
        } else if let Some(origin) = &r.origin {
            if origin.entity_kind == "task" {
                icons::CHECK_SQUARE
            } else {
                icons::FILE
            }
        } else if r.kind == "routine" {
            icons::CLOCK
        } else {
            icons::CHAT_CIRCLE
        }
    }

    pub fn element(self, avatar: Option<El>, menu: Option<El>) -> El {
        use koru_ai_core::bots::threads::State;
        use koru_i18n::{Key as Words, fill, t, time::LocaleFormat};
        let l = self.lang;
        let r = self.activity;
        let (status, ink) = match r.map(|r| r.state) {
            Some(State::NeedsYou) => (t(l, Words::AssignmentNeedsYou), Ink::Accent),
            Some(State::Working) => (t(l, Words::AssignmentWorking), Ink::Success),
            Some(State::Quiet) if self.unread => (t(l, Words::ChatsStatusUnread), Ink::Accent),
            _ => ("", Ink::Secondary),
        };
        let glyph = Self::glyph(r);
        let mut parts: Vec<String> = vec![];
        if let Some(who) = self.source {
            parts.push(who.into());
        }
        if let Some(r) = r {
            if r.room {
                parts.push(t(l, Words::QueueRoom).into());
            } else if let Some(origin) = &r.origin {
                parts.push(
                    r.page_name
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&origin.title_snapshot)
                        .to_owned(),
                );
            } else if r.kind == "routine" {
                parts.push(t(l, Words::BotsRoutine).into());
            } else if self.source.is_some() && r.kind == "main" {
                parts.push(t(l, Words::ThreadMain).into());
            }
            if r.result_count != 0 {
                let count = LocaleFormat::for_system(Some(l.tag()), None)
                    .whole_number_input(r.result_count.min(u32::MAX as u64) as u32);
                parts.push(fill(
                    t(
                        l,
                        if r.result_count == 1 {
                            Words::ThreadResult
                        } else {
                            Words::ThreadResults
                        },
                    ),
                    &[&count],
                ));
            }
        }
        if !status.is_empty() {
            parts.insert(0, status.to_owned());
        }
        let detail = parts.join(" · ");
        let label = [self.title, &detail, self.time]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let mut labels = col("Thread labels").fill().gap(Space::S0_5).child(
            text(self.title)
                .named("Thread title")
                .role(roles::UI)
                .weight(FontWeight::SemiBold)
                .truncate(),
        );
        // Inside one Bot's thread list the glyph identifies the kind. Keep the
        // full description in the accessible name even on the single-line row.
        let bot_scoped = self.source.is_none();
        if !bot_scoped && !detail.is_empty() {
            labels = labels.child(
                text(detail)
                    .named("Thread activity")
                    .role(roles::META)
                    .ink(ink)
                    .truncate(),
            );
        }
        let mut cells = vec![
            avatar.unwrap_or_else(|| icon(glyph, IconSize::M).decorative().ink(ink)),
            labels,
        ];
        if !self.time.is_empty() {
            cells.push(
                text(self.time)
                    .named("Latest message")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .max_w(Metric::new("THREAD_TIME_MAX", 94.))
                    .truncate(),
            );
        }
        cells.extend(menu);
        if l.is_rtl() {
            cells.reverse();
        }
        row("Thread row")
            .id(self.key)
            .min_h(if bot_scoped {
                koru_draw::theme::metrics::NAV_ROW_MIN
            } else {
                Metric::new("THREAD_ROW_MIN", 44.)
            })
            .pad_x(if bot_scoped { Space::S2 } else { Space::S1 })
            .pad_y(Space::S1)
            .gap(Space::S1)
            .items_center()
            .radius(Radius::M)
            .states(&STATES)
            .selected(self.selected)
            .hit()
            .focusable()
            .action(Action::Click)
            .action(Action::Focus)
            .semantics(Role::ListItem)
            .name_text(label)
            .children(cells)
    }
}
pub fn name_chip(key: Key, avatar: El, name: &str, label: String, open: bool, rtl: bool) -> El {
    let mut parts = vec![
        avatar,
        text(name)
            .role(roles::UI)
            .truncate()
            .max_w(Metric::new("CHAT_NAME_MAX", 180.)),
        icon(icons::CARET_DOWN, IconSize::S).decorative(),
    ];
    if rtl {
        parts.reverse();
    }
    row("Chat name chip")
        .id(key)
        .pad_x(Space::S2)
        .pad_y(Space::S1)
        .gap(Space::S1)
        .items_center()
        .radius(Radius::L)
        .bg(Surface::Raised)
        .states(&STATES)
        .selected(open)
        .hit()
        .focusable()
        .action(Action::Click)
        .action(Action::Focus)
        .semantics(Role::Button)
        .name_text(label)
        .children(parts)
}
/// Command availability follows the host. Floating a single chat is
/// deliberately absent until that host exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatCommand {
    Find,
    OpenMain,
}

impl ChatCommand {
    pub fn menu(detached: bool) -> &'static [Self] {
        if detached {
            &[Self::Find, Self::OpenMain]
        } else {
            &[Self::Find]
        }
    }
    pub fn label(self) -> koru_i18n::Key {
        match self {
            Self::Find => koru_i18n::Key::AiFindPlaceholder,
            Self::OpenMain => koru_i18n::Key::InboxOpenMain,
        }
    }
}
#[cfg(test)]
mod tests;
