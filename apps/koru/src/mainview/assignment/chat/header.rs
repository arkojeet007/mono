// SPDX-License-Identifier: MPL-2.0

//! One measured frame for draw, hit testing, keyboard and AccessKit.
use super::rooms::Screen;
use super::*;
use crate::bots::{
    faces,
    view::controls::{ButtonLeaf, IconLeaf},
};
use koru_draw::{
    el::{
        El, Frame, FrameCx, Interaction, Key as Id, Role, TextCache, boxed, col, divider, leaf,
        row, text,
    },
    geometry::Rect,
    icons, scene,
    text::TextEngine,
    theme::{Ink, Line, Space, Surface, alias, roles},
};
use koru_i18n::{Lang, t};
use koru_ui::button::ActionStyle;
use vello::{Scene, kurbo::Affine};
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

pub(super) const SURFACE: &str = "assignment-page-controls";
const BODY: Id = Id::surface(SURFACE, "body");
const SWITCH: Id = Id::surface(SURFACE, "switch");
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Control {
    Open,
    ChatMenu,
    Close,
    Origin,
    Retry,
    Thread,
    Artifacts,
    Add,
    Members,
    Lead,
    Metrics,
    Stop,
    Find,
    Trash,
    Restore,
    Delete,
    Confirm,
    Back,
    Previous,
    Next,
    Pick(usize),
    EntryMetrics(usize),
}
impl Control {
    fn id(self) -> Id {
        if let Self::Pick(index) = self {
            return Id::model(index as u128, "room-choice");
        }
        if let Self::EntryMetrics(index) = self {
            return Id::model(index as u128, "room-choice-metrics");
        }
        Id::surface(
            SURFACE,
            match self {
                Self::Open => "tab",
                Self::ChatMenu => "chat-menu",
                Self::Close => "close",
                Self::Origin => "origin",
                Self::Retry => "retry",
                Self::Thread => "thread",
                Self::Artifacts => "artifacts",
                Self::Add => "add",
                Self::Members => "members",
                Self::Lead => "lead",
                Self::Metrics => "room-metrics",
                Self::Stop => "stop",
                Self::Find => "find",
                Self::Trash => "trash",
                Self::Restore => "restore",
                Self::Delete => "delete",
                Self::Confirm => "confirm",
                Self::Back => "back",
                Self::Previous => "previous",
                Self::Next => "next",
                Self::Pick(_) | Self::EntryMetrics(_) => unreachable!(),
            },
        )
    }
    pub(super) fn label(self, lang: Lang) -> &'static str {
        t(
            lang,
            match self {
                Self::Open => Key::AssignmentPaneOpen,
                Self::ChatMenu => Key::A11yMoreActions,
                Self::Close => Key::ViewerClose,
                Self::Origin => Key::AssignmentOriginOpen,
                Self::Retry => Key::BotsRetry,
                Self::Thread => Key::AssignmentPaneThread,
                Self::Artifacts => Key::ArtifactsTitle,
                Self::Add => Key::RoomPaneAdd,
                Self::Members => Key::RoomMembers,
                Self::Lead => Key::RoomPaneChoose,
                Self::Metrics | Self::EntryMetrics(_) => Key::MetricsView,
                Self::Stop => Key::AssignStopWork,
                Self::Find => Key::AiFindPlaceholder,
                Self::Trash => Key::RoomPaneTrash,
                Self::Restore => Key::TrashRestore,
                Self::Delete | Self::Confirm => Key::RoomPaneDelete,
                Self::Back => Key::Back,
                Self::Previous => Key::CloudInventoryPrevious,
                Self::Next => Key::CloudInventoryNext,
                Self::Pick(_) => Key::RoomPaneRooms,
            },
        )
    }
}

/// Compact stack built from the same face primitive and contrasting outline
/// as the empty Bots panel. The adjacent names provide the spoken identity.
struct RoomFaces {
    faces: Vec<(u8, String)>,
    rtl: bool,
}
const FACE: koru_draw::theme::Metric = koru_draw::theme::Metric::new("ROOM_FACE", 24.);
const OVERLAP: koru_draw::theme::Metric = koru_draw::theme::Metric::new("ROOM_OVERLAP", 8.);
impl koru_draw::el::Leaf for RoomFaces {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (
            FACE.value + (FACE.value - OVERLAP.value) * self.faces.len().saturating_sub(1) as f32,
            FACE.value,
        )
    }
    fn paint(
        &self,
        out: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _: koru_draw::el::ElState,
    ) {
        use koru_draw::face::{Face, FacePose, geometry};
        let size = FACE.value.min(at.h).min(at.w);
        let step = (size - OVERLAP.value).max(0.);
        let rim = Space::S1.px(cx.profile) * 0.5;
        for (i, (avatar, name)) in self.faces.iter().enumerate() {
            let x = if self.rtl {
                at.x + at.w - size - step * i as f32
            } else {
                at.x + step * i as f32
            };
            let y = at.y + (at.h - size) * 0.5;
            if i > 0 {
                let outline = geometry(*avatar, size + 2. * rim, FacePose::STILL);
                scene::fill(
                    out,
                    root * Affine::translate(((x - rim) as f64, (y - rim) as f64)),
                    cx.surface(Surface::Ground),
                    &outline.tile,
                );
            }
            Face::new(*avatar, name).draw_in(
                out,
                root,
                engine,
                Rect::new(x, y, size, size),
                cx.palette(),
            );
        }
    }
}

impl Details {
    pub(super) fn room_label(&self, c: Control, lang: Lang) -> String {
        match c {
            Control::Pick(index) => self
                .rooms
                .entry(index)
                .map(|e| e.label.clone())
                .unwrap_or_default(),
            Control::EntryMetrics(index) => self
                .rooms
                .entry(index)
                .map(|entry| format!("{} · {}", c.label(lang), entry.label))
                .unwrap_or_default(),
            Control::Confirm if !self.rooms.trashed() => t(lang, Key::RoomPaneTrash).to_owned(),
            _ => c.label(lang).to_owned(),
        }
    }
    fn line(&self, lang: Lang, c: Control, interaction: Interaction) -> El {
        let label = self.room_label(c, lang);
        let mut line = row("Room choice")
            .pad(Space::S2)
            .items_center()
            .gap(Space::S2)
            .id(c.id())
            .hit()
            .focusable()
            .semantics(Role::Button)
            .name_text(label.clone());
        if interaction.focused == Some(c.id()) {
            line = line.bg(Surface::Selected)
        } else if interaction.hot == Some(c.id()) {
            line = line.bg(Surface::Hover)
        }
        let visible = if matches!(c, Control::EntryMetrics(_)) {
            c.label(lang).to_owned()
        } else {
            label
        };
        let name = text(visible)
            .role(roles::POPOVER_HEADING)
            .ink(Ink::Accent)
            .fill()
            .truncate();
        if let Control::Pick(i) = c
            && let Some(entry) = self.rooms.entry(i)
            && let Some(avatar) = entry.avatar
        {
            let face = leaf(
                "Participant",
                faces::FaceLeaf::still(avatar, &entry.label, FACE),
            )
            .decorative();
            if lang.is_rtl() {
                line.child(name).child(face)
            } else {
                line.child(face).child(name)
            }
        } else {
            line.child(name)
        }
    }
    fn pager(&self, mut tree: El, lang: Lang, interaction: Interaction) -> El {
        let (prev, next) = self.rooms.pagination();
        let mut controls = vec![];
        if prev {
            controls.push(Control::Previous)
        }
        if next {
            controls.push(Control::Next)
        }
        if !controls.is_empty() {
            if lang.is_rtl() {
                controls.reverse()
            }
            let mut pages = row("Pages").items_center().gap(Space::S2);
            for c in controls {
                let btn = self.line(lang, c, interaction).fill();
                pages = pages.child(btn);
            }
            tree = tree.child(pages);
        }
        tree
    }
    fn room_tree(
        &self,
        _engine: &mut TextEngine,
        lang: Lang,
        interaction: Interaction,
        close: El,
    ) -> El {
        let mut body = col("Room controls")
            .bg(Surface::Ground)
            .pad(alias::NAV_PAD)
            .gap(Space::S2);
        let label = text(t(lang, self.rooms.heading()))
            .role(roles::POPOVER_HEADING)
            .fill()
            .wrap();
        let bar = row("Room actions").items_center().gap(Space::S2);
        let bar = if lang.is_rtl() {
            bar.child(close).child(label)
        } else {
            bar.child(label).child(close)
        };
        body = body.child(bar).child(divider(Line::Divider));
        if let Some(key) = self.rooms.notice {
            body = body.child(text(t(lang, key)).role(roles::META).wrap())
        }
        if self.rooms.busy() {
            return body.child(text(t(lang, Key::AssignLoading)).role(roles::META));
        }
        let button = |c| self.line(lang, c, interaction);
        if self.thread.is_some() {
            body = body.child(button(Control::Back));
        }
        if self.rooms.screen == Some(Screen::Menu) {
            if self.rooms.room.is_some() {
                body = body
                    .child(button(Control::Members))
                    .child(button(Control::Lead))
                    .child(button(Control::Metrics));
            }
            if self.summary().is_some_and(|s| s.origin.is_some()) {
                body = body.child(button(Control::Origin));
            }
            body = body.child(button(Control::Find));
            if self.rooms.room.is_some() {
                body = body.child(button(Control::Trash));
            }
            return body;
        }
        if matches!(self.rooms.screen, Some(Screen::Confirm(_))) {
            if let Some(s) = self.summary() {
                body = body.child(text(s.title.clone()).role(roles::META).truncate())
            }
            return body.child(button(Control::Confirm));
        }
        if self.rooms.screen == Some(Screen::Members) {
            let lead = self.rooms.room.as_ref().and_then(|room| room.lead_bot);
            for member in self.rooms.members_page() {
                let mut parts = vec![
                    leaf(
                        "Member face",
                        faces::FaceLeaf::still(
                            member.avatar.unwrap_or_default(),
                            &member.name,
                            FACE,
                        ),
                    )
                    .decorative(),
                    text(rooms::participant_label(member, lang))
                        .named("Member name")
                        .role(roles::ROW)
                        .fill()
                        .truncate(),
                ];
                if Some(member.bot_id) == lead {
                    parts.push(
                        text(t(lang, Key::RoomPaneLead))
                            .named("Room lead")
                            .role(roles::META)
                            .ink(Ink::Accent),
                    );
                }
                if lang.is_rtl() {
                    parts.reverse();
                }
                body = body.child(
                    row("Room member")
                        .id(member_key(member.bot_id))
                        .gap(Space::S2)
                        .items_center()
                        .pad(Space::S2)
                        .children(parts),
                );
            }
            body = self.pager(body, lang, interaction);
            return body.child(button(Control::Lead));
        }
        for i in 0..rooms::PAGE {
            if self.rooms.entry(i).is_some() {
                let pick = button(Control::Pick(i));
                if matches!(self.rooms.screen, Some(Screen::Trash)) {
                    let entry = row("Room").items_center().gap(Space::S2);
                    let metrics = button(Control::EntryMetrics(i)).fill();
                    body = body.child(if lang.is_rtl() {
                        entry.child(metrics).child(pick.fill())
                    } else {
                        entry.child(pick.fill()).child(metrics)
                    });
                } else {
                    body = body.child(pick);
                }
            }
        }
        if self.rooms.entry(0).is_none() && self.rooms.notice.is_none() {
            let key = if self.thread.is_some() {
                Key::RoomPaneNoBots
            } else {
                Key::RoomPaneNone
            };
            body = body.child(text(t(lang, key)).role(roles::META).wrap());
        }
        self.pager(body, lang, interaction)
    }
    fn history_tree(&self, tree: El, lang: Lang, interaction: Interaction) -> El {
        let mut body = col("Room history")
            .pad_x(alias::NAV_PAD)
            .pad_y(Space::S2)
            .gap(Space::S2);
        body = body.child(
            text(t(lang, Key::RoomPaneHistory))
                .role(roles::POPOVER_HEADING)
                .truncate(),
        );
        if let Some(key) = self.rooms.notice {
            body = body.child(text(t(lang, key)).role(roles::META).wrap());
        } else if self.rooms.pending() {
            body = body.child(text(t(lang, Key::AssignLoading)).role(roles::META));
        } else {
            body = self.pager(body, lang, interaction);
            if let Some((name, part)) = self.rooms.message(lang) {
                body = body
                    .child(
                        text(name)
                            .named("Speaker")
                            .role(roles::POPOVER_HEADING)
                            .truncate(),
                    )
                    .child(
                        text(part.to_owned())
                            .named("Message")
                            .role(roles::META)
                            .wrap(),
                    );
            }
        }
        tree.child(body)
    }
}

struct Layout {
    segments: Vec<(Control, Rect)>,
    area: Rect,
    lang: Lang,
    tree: El,
    frame: Frame,
    interaction: Interaction,
    cx: FrameCx,
}

#[derive(Default)]
pub(super) struct Header {
    pub(super) focus: Option<Control>,
    hot: Option<Control>,
    cache: TextCache,
    layout: Option<Layout>,
}
fn member_key(id: Uuid) -> Id {
    Id::model(id.as_u128(), "room-member")
}
impl Header {
    pub(super) fn member_bounds(&self, id: Uuid) -> Option<Rect> {
        self.layout
            .as_ref()?
            .frame
            .node(member_key(id))
            .map(|n| n.rect)
    }
    pub(super) fn invalidate(&mut self) {
        self.layout = None;
    }
    pub(super) fn controls(&self) -> impl Iterator<Item = (Control, Rect)> + '_ {
        [
            Control::Open,
            Control::ChatMenu,
            Control::Close,
            Control::Origin,
            Control::Retry,
            Control::Artifacts,
            Control::Add,
            Control::Members,
            Control::Lead,
            Control::Metrics,
            Control::Stop,
            Control::Find,
            Control::Trash,
            Control::Restore,
            Control::Delete,
            Control::Back,
            Control::Confirm,
        ]
        .into_iter()
        .chain((0..rooms::PAGE).flat_map(|i| [Control::Pick(i), Control::EntryMetrics(i)]))
        .chain([Control::Previous, Control::Next])
        .filter_map(|c| {
            let r = self.layout.as_ref()?.frame.node(c.id())?.rect;
            (r.w > 0. && r.h > 0.).then_some((c, r))
        })
        .chain(self.layout.iter().flat_map(|l| l.segments.iter().copied()))
    }
    fn hit(&self, x: f32, y: f32) -> Option<Control> {
        self.controls()
            .find(|(_, r)| r.contains(x, y))
            .map(|(c, _)| c)
    }
    pub(super) fn area(&self) -> Option<Rect> {
        Some(self.layout.as_ref()?.area)
    }
    pub(super) fn body(&self) -> Option<Rect> {
        Some(self.layout.as_ref()?.frame.node(BODY)?.rect)
    }
}

impl Details {
    fn switch_labels(&self, lang: Lang) -> Option<[String; 2]> {
        let count = self.summary()?.artifact_count;
        if count == 0 {
            return None;
        }
        let mut labels = [
            t(lang, Key::AssignmentPaneThread).to_owned(),
            format!("{} ({count})", t(lang, Key::ArtifactsTitle)),
        ];
        if lang.is_rtl() {
            labels.reverse();
        }
        Some(labels)
    }
    pub(super) fn status(&self, lang: Lang) -> &'static str {
        if let Some(held) = &self.rooms.held {
            return t(
                lang,
                match held.lifecycle.as_str() {
                    "active" => Key::RoomPaneReadOnly,
                    "trashed" => Key::WorkspacesTrash,
                    _ => Key::BotsArchived,
                },
            );
        }
        let key = match self.session.as_ref().map(|s| s.summary.status) {
            Some(ReferenceStatus::NeedsYou) => Key::AssignmentNeedsYou,
            Some(ReferenceStatus::Working) => Key::AssignmentWorking,
            Some(ReferenceStatus::Stopped) => Key::AssignmentStopped,
            Some(ReferenceStatus::Failed) => Key::AssignmentFailed,
            Some(ReferenceStatus::Replied) => Key::AssignmentReplied,
            Some(_) => Key::AssignmentPaneThread,
            None => self.error.unwrap_or(Key::AssignLoading),
        };
        t(lang, key)
    }
    fn tree(
        &self,
        engine: &mut TextEngine,
        lang: Lang,
        origin: bool,
        interaction: Interaction,
    ) -> El {
        let rtl = lang.is_rtl();
        let action = |engine: &mut TextEngine, c: Control| {
            let label = c.label(lang);
            let glyph = match c {
                Control::Close => Some(icons::WINDOW_CLOSE),
                Control::Add => Some(icons::PLUS),
                Control::Artifacts => Some(icons::PAPERCLIP),
                Control::Stop => Some(icons::STOP),
                Control::Open => Some(icons::POP_OUT),
                Control::ChatMenu => Some(icons::DOTS_THREE),
                Control::Metrics => Some(icons::ACTIVITY),
                Control::Trash => Some(icons::TRASH),
                Control::Previous => Some(if rtl {
                    icons::CARET_RIGHT
                } else {
                    icons::CARET_LEFT
                }),
                Control::Next => Some(if rtl {
                    icons::CARET_LEFT
                } else {
                    icons::CARET_RIGHT
                }),
                _ => None,
            };
            let el = if let Some(glyph) = glyph {
                leaf(
                    "Thread action",
                    IconLeaf {
                        glyph,
                        disabled: false,
                    },
                )
            } else {
                leaf(
                    "Thread action",
                    ButtonLeaf::new(
                        engine,
                        label.into(),
                        ActionStyle::Secondary,
                        false,
                        interaction.focused == Some(c.id()),
                    ),
                )
            };
            el.semantic()
                .id(c.id())
                .hit()
                .focusable()
                .semantics(Role::Button)
                .name_text(label)
        };
        let mut title = row("Thread header")
            .items_center()
            .pad_x(alias::NAV_PAD)
            .pad_y(Space::S2)
            .gap(Space::S2);
        let close = action(engine, Control::Close);
        let mut column = col("Assignment thread").bg(Surface::Ground);
        if self.rooms.overlay() {
            return self.room_tree(engine, lang, interaction, close);
        }
        if let Some(s) = self.summary() {
            let mut people = self.people().iter().collect::<Vec<_>>();
            people.sort_by_key(|p| !p.active);
            let face = leaf(
                "Room participants",
                RoomFaces {
                    rtl,
                    faces: people
                        .into_iter()
                        .take(3)
                        .map(|p| (p.avatar.unwrap_or_default(), p.name.clone()))
                        .collect(),
                },
            );
            let face = if self.rooms.room.is_some() && self.rooms.active() && self.session.is_some()
            {
                let face = face
                    .semantic()
                    .id(Control::Members.id())
                    .hit()
                    .focusable()
                    .semantics(Role::Button)
                    .name_text(Control::Members.label(lang));
                if interaction.focused == Some(Control::Members.id()) {
                    face.bg(Surface::Selected)
                } else if interaction.hot == Some(Control::Members.id()) {
                    face.bg(Surface::Hover)
                } else {
                    face
                }
            } else {
                face.decorative()
            };
            let label = col("Bot identity")
                .fill()
                .gap(Space::S1)
                .child(
                    text(self.names(lang))
                        .named("Bot name")
                        .role(roles::POPOVER_HEADING)
                        .emphasis(true)
                        .truncate(),
                )
                .child(
                    text(self.status(lang))
                        .named("Assignment status")
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .truncate(),
                );
            let mut top = vec![face, label];
            if self.rooms.active() && self.rooms.members() < 8 {
                top.push(action(engine, Control::Add))
            }
            if self.session.is_some() && self.list.is_none() {
                if matches!(
                    s.status,
                    ReferenceStatus::Working | ReferenceStatus::NeedsYou
                ) {
                    top.push(action(engine, Control::Stop));
                }
                if s.artifact_count > 0 {
                    top.push(action(engine, Control::Artifacts));
                }
                top.push(action(engine, Control::ChatMenu));
                if rtl {
                    top.reverse();
                }
                for part in top {
                    title = title.child(part);
                }
                return column
                    .child(title)
                    .child(divider(Line::Divider))
                    .child(boxed("Conversation").id(BODY).fill());
            }
            if self.rooms.room.is_some() {
                top.push(action(engine, Control::Metrics));
            }
            if self.session.is_some() {
                top.push(action(engine, Control::Open));
            }
            top.push(close);
            if rtl {
                top.reverse()
            }
            for item in top {
                title = title.child(item)
            }
            column = column.child(title).child(divider(Line::Divider));
            if self.rooms.room.is_some() {
                let mut tools = row("Manage Room")
                    .items_center()
                    .pad_x(alias::NAV_PAD)
                    .pad_y(Space::S1)
                    .gap(Space::S1);
                let mut buttons = if self.rooms.trashed() {
                    vec![Control::Restore, Control::Delete]
                } else if !self.rooms.active() {
                    vec![Control::Restore, Control::Trash]
                } else if self.session.is_some() {
                    vec![Control::Lead, Control::Trash]
                } else {
                    vec![Control::Trash]
                };
                if rtl {
                    buttons.reverse()
                }
                for c in buttons {
                    tools = tools.child(action(engine, c))
                }
                column = column.child(tools);
            }
            let mut context = row("Thread context")
                .items_center()
                .pad_x(alias::NAV_PAD)
                .pad_y(Space::S2)
                .gap(Space::S2);
            let caption = s
                .origin
                .as_ref()
                .map(|o| o.title_snapshot.as_str())
                .filter(|label| !label.is_empty())
                .unwrap_or(&s.title);
            let caption = text(caption.to_owned())
                .named("Source title")
                .role(roles::META)
                .ink(Ink::Secondary)
                .fill()
                .truncate();
            context = if origin {
                let link = action(engine, Control::Origin);
                if rtl {
                    context.child(link).child(caption)
                } else {
                    context.child(caption).child(link)
                }
            } else {
                context.child(caption)
            };
            column = column.child(context).child(divider(Line::Divider));
            if let Some(labels) = self.switch_labels(lang) {
                let selected = usize::from(self.list.is_some() != rtl);
                let hover = [Control::Thread, Control::Artifacts]
                    .into_iter()
                    .find(|c| {
                        interaction.focused == Some(c.id()) || interaction.hot == Some(c.id())
                    })
                    .map(|c| usize::from((c == Control::Artifacts) != rtl));
                column = column.child(
                    row("Thread sections")
                        .pad_x(alias::NAV_PAD)
                        .pad_y(Space::S2)
                        .child(
                            leaf(
                                "Thread or artifacts",
                                crate::bots::view::controls::ChoiceLeaf::new(
                                    engine, labels, selected, hover, false,
                                ),
                            )
                            .semantic()
                            .id(SWITCH)
                            .fill()
                            .semantics(Role::Group)
                            .name_text(t(lang, Key::ArtifactsTitle)),
                        ),
                );
            }
        } else {
            let heading = text(t(lang, Key::AssignmentPaneThread))
                .role(roles::POPOVER_HEADING)
                .fill()
                .truncate();
            title = if rtl {
                title.child(close).child(heading)
            } else {
                title.child(heading).child(close)
            };
            column = column.child(title).child(divider(Line::Divider)).child(
                text(self.status(lang))
                    .named("Thread notice")
                    .role(roles::META)
                    .pad(Space::S3)
                    .wrap(),
            );
            if self.error.is_some() {
                column = column.child(
                    row("Retry opening")
                        .pad_x(alias::NAV_PAD)
                        .child(action(engine, Control::Retry)),
                );
            }
        }
        if self.rooms.held.is_some() && self.list.is_none() {
            column = self.history_tree(column, lang, interaction);
        }
        column.child(boxed("Conversation").id(BODY).fill())
    }

    pub(super) fn measure(
        &mut self,
        engine: &mut TextEngine,
        lang: Lang,
        area: Rect,
        origin: bool,
        focused: bool,
    ) {
        let interaction = Interaction {
            hot: self.header.hot.map(Control::id),
            pressed: None,
            focused: self.header.focus.filter(|_| focused).map(Control::id),
        };
        let cx = FrameCx::root().with_interaction(interaction);
        if self.header.layout.as_ref().is_some_and(|l| {
            l.area == area
                && l.lang == lang
                && l.interaction == interaction
                && std::ptr::eq(cx.theme, l.cx.theme)
                && cx.contrast == l.cx.contrast
                && cx.profile == l.cx.profile
        }) {
            return;
        }
        let tree = self.tree(engine, lang, origin, interaction);
        let frame = tree.layout(engine, &mut self.header.cache, area, cx);
        let mut segments = Vec::new();
        if let Some(labels) = self.switch_labels(lang)
            && let Some(node) = frame.node(SWITCH)
        {
            let mut controls = [Control::Thread, Control::Artifacts];
            if lang.is_rtl() {
                controls.reverse();
            }
            segments.extend(
                controls
                    .into_iter()
                    .zip(crate::bots::view::controls::segments(
                        engine, &labels, node.rect,
                    )),
            );
        }
        self.header.layout = Some(Layout {
            segments,
            area,
            lang,
            tree,
            frame,
            interaction,
            cx,
        });
    }
}

impl MainView {
    pub(crate) fn draw_page_controls(
        &mut self,
        scene: &mut Scene,
        root: Affine,
        area: Rect,
    ) -> Option<Rect> {
        let focused = self.page_has_focus();
        let origin = self.assignment_origin().is_some();
        let p = self.assignment_slot.current.as_mut()?;
        let _scope = koru_draw::inspect::scope(
            "Page thread controls",
            "column",
            root,
            scene::rect(area.x, area.y, area.w, area.h),
            |_| {},
        );
        p.measure(
            &mut self.engine,
            crate::format::lang(),
            area,
            origin,
            focused,
        );
        let layout = p.header.layout.as_ref().unwrap();
        layout
            .frame
            .paint(&layout.tree, scene, root, &mut self.engine);
        if let Some(list) = p.list.as_mut()
            && let Some(body) = p.header.body()
        {
            list.draw(&mut self.engine, scene, root, body, &self.entity_titles);
        } else if p.session.is_some()
            && !p.rooms.overlay()
            && let Some(body) = p.header.body()
            && body.w > 0.
            && body.h > 0.
        {
            return Some(body);
        }
        None
    }

    pub(super) fn run_assignment_control(&mut self, c: Control) -> bool {
        match c {
            Control::Thread => self.show_assignment_thread(),
            Control::Artifacts => self.show_assignment_artifacts(),
            Control::Open => self.finish_assignment_chat(true),
            Control::Close => self.close_assignment_chat(),
            Control::Origin => {
                let Some(target) = self.assignment_origin() else {
                    return false;
                };
                self.close_assignment_chat();
                self.open_document_target(target, OpenWhere::NewTab);
                true
            }
            Control::Retry => {
                let Some(p) = self.assignment_slot.current.as_mut() else {
                    return false;
                };
                if p.error.take().is_none() {
                    return false;
                }
                p.job = p.thread.and_then(resolve);
                p.header.focus = None;
                p.header.invalidate();
                true
            }
            other => self.run_room_control(other),
        }
    }

    pub(crate) fn page_controls_press(&mut self, x: f32, y: f32) -> bool {
        let Some(p) = self.assignment_slot.current.as_mut() else {
            return false;
        };
        self.chrome_focus = None;
        p.header.focus = None;
        if let Some(c) = p.header.hit(x, y) {
            return self.run_assignment_control(c);
        }
        if p.list.is_some() {
            return self.artifact_press(false, x, y);
        }
        p.rooms.overlay()
            || p.session.is_none()
            || !p.header.body().is_some_and(|r| r.contains(x, y))
    }

    pub(crate) fn page_controls_hover(&mut self, x: f32, y: f32) -> bool {
        let moved = self.artifact_hover(false, x, y);
        let Some(p) = self.assignment_slot.current.as_mut() else {
            return false;
        };
        let hit = p.header.hit(x, y);
        std::mem::replace(&mut p.header.hot, hit) != hit || moved
    }

    pub(crate) fn page_controls_key(
        &mut self,
        key: &Input,
        _text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        let Some(p) = self.assignment_slot.current.as_mut() else {
            return false;
        };
        if *key == Input::Named(NamedKey::Escape) {
            if p.rooms.overlay() && p.thread.is_some() {
                return self.run_room_control(Control::Back);
            }
            if p.list.is_some() {
                return self.show_assignment_thread();
            }
            return self.close_assignment_chat();
        }
        if *key == Input::Named(NamedKey::Tab)
            && (mods == ModifiersState::empty() || mods == ModifiersState::SHIFT)
            && (p.header.focus.is_some()
                || p.rooms.overlay()
                || p.session.is_none()
                || p.list.is_some()
                || mods.shift_key())
        {
            let mut controls: Vec<_> = p.header.controls().map(|(c, _)| Some(c)).collect();
            if p.session.is_some() && !p.rooms.overlay() {
                controls.push(None);
            }
            if mods.shift_key() {
                controls.reverse();
            }
            p.header.focus = controls
                .iter()
                .position(|c| *c == p.header.focus)
                .and_then(|i| controls.get(i + 1))
                .or_else(|| controls.first())
                .copied()
                .flatten();
            return true;
        }
        if let Some(c) = p.header.focus {
            if matches!(c, Control::Thread | Control::Artifacts)
                && p.header.controls().any(|(key, _)| key == Control::Thread)
                && matches!(
                    key,
                    Input::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)
                )
            {
                p.header.focus = Some(if c == Control::Thread {
                    Control::Artifacts
                } else {
                    Control::Thread
                });
                return true;
            }
            if matches!(key, Input::Named(NamedKey::Enter | NamedKey::Space)) {
                if !p.header.controls().any(|(key, _)| key == c) {
                    return false;
                }
                return self.run_assignment_control(c);
            }
            return true;
        }
        if p.list.is_some() {
            return self.artifact_key(false, key, mods);
        }
        p.session.is_none() || p.rooms.overlay()
    }
}
