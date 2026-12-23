// SPDX-License-Identifier: MPL-2.0
//! A Room's inspected member is independent of the thread's owner and speaker.
use super::*;
use koru_ai_core::{
    ChatId,
    bots::references::{ReferenceParticipant, RoomInfo, RoomThread},
};
use koru_draw::{
    el::icon,
    icons,
    theme::{IconSize, Metric, Radius},
};
pub(crate) const OVERVIEW: Key = Key::surface(SURFACE, "room-overview");
pub(crate) const MORE: Key = Key::surface(SURFACE, "room-more");
pub(crate) const CLOSE: Key = Key::surface(SURFACE, "room-close");
pub(crate) const ADD: Key = Key::surface(SURFACE, "room-add");
pub(crate) const SHARED: Key = Key::surface(SURFACE, "room-artifacts");
pub(crate) fn member_key(id: BotId) -> Key {
    Key::model(id.as_uuid().as_u128(), "inspect-room-bot")
}
pub(crate) fn actions_key(id: BotId) -> Key {
    Key::model(id.as_uuid().as_u128(), "room-member-actions")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Command {
    Overview,
    Inspect(BotId),
    More,
    Add,
    Invite(BotId),
    MemberMenu(BotId),
    MakeLeader(ChatId, BotId),
    Remove(ChatId, BotId),
    ConfirmRemove(ChatId, BotId),
    CancelRemove,
    Rename,
    Close,
    Shared,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Panel {
    pub chat: ChatId,
    pub info: RoomInfo,
    pub title: String,
    pub revision: u64,
    pub selected: Option<BotId>,
    last: Option<BotId>,
    pub status: HashMap<BotId, String>,
    pub cloud: HashMap<BotId, koru_ai_ui::bot_move::Badge>,
    pub shared: Option<String>,
    pub can_add: bool,
}
impl Panel {
    pub fn members(&self) -> impl Iterator<Item = &ReferenceParticipant> {
        self.info
            .participants
            .iter()
            .filter(|m| m.active && !m.deleted)
    }
    pub fn contains(&self, id: BotId) -> bool {
        self.members().any(|m| m.bot_id == id.as_uuid())
    }
    pub fn selected_member(&self) -> Option<&ReferenceParticipant> {
        let id = self.selected?;
        self.members().find(|m| m.bot_id == id.as_uuid())
    }
    pub fn choose(&mut self, member: Option<BotId>) -> bool {
        if let Some(id) = member {
            if !self.contains(id) {
                return false;
            }
            if !self.members().take(4).any(|m| m.bot_id == id.as_uuid()) {
                self.last = Some(id);
            }
        }
        self.selected = member;
        true
    }
    pub fn split(&self, width: f32) -> (Vec<BotId>, Vec<BotId>) {
        let mut ids: Vec<_> = self.members().map(|p| BotId::from_uuid(p.bot_id)).collect();
        let cap = (((width - 147.) / 37.).floor() as usize).clamp(1, 5);
        if ids.len() > cap {
            let extra = self
                .selected
                .filter(|b| !ids[..cap - 1].contains(b))
                .or(self.last);
            if let Some(i) = ids.iter().position(|b| Some(*b) == extra)
                && i >= cap
            {
                ids.swap(cap - 1, i);
            }
        }
        let hidden = ids.split_off(cap.min(ids.len()));
        (ids, hidden)
    }
    pub fn face(&self, size: u16) -> El {
        koru_chats_ui::inbox::RoomAvatar::from_info(&self.info, size)
            .map(|f| leaf("Room avatars", f).decorative())
            .unwrap_or_else(|| icon(icons::CHATS_CIRCLE, IconSize::M).decorative())
    }
    pub(super) fn keys(&self, width: f32) -> Vec<Key> {
        let mut keys = vec![];
        if self.selected.is_none() {
            keys.push(CHAT_MENU);
            keys.push(CLOSE);
            if self.can_add {
                keys.push(ADD)
            }
            for m in self.members() {
                let bot = BotId::from_uuid(m.bot_id);
                keys.push(member_key(bot));
                if self.info.lead_bot != Some(m.bot_id) {
                    keys.push(actions_key(bot));
                }
            }
            if self.shared.is_some() {
                keys.push(SHARED);
            }
        } else {
            keys.push(OVERVIEW);
            let (shown, hidden) = self.split(width);
            keys.extend(shown.into_iter().map(member_key));
            if !hidden.is_empty() {
                keys.push(MORE)
            }
            keys.push(CLOSE);
        }
        keys
    }
    pub(super) fn action(&self, key: Key, width: f32) -> Option<Command> {
        if !self.keys(width).contains(&key) {
            return None;
        }
        Some(match key {
            OVERVIEW => Command::Overview,
            MORE => Command::More,
            CLOSE => Command::Close,
            SHARED => Command::Shared,
            ADD => Command::Add,
            _ if key.part == "room-member-actions" => Command::MemberMenu(
                self.members()
                    .map(|m| BotId::from_uuid(m.bot_id))
                    .find(|&b| actions_key(b) == key)?,
            ),
            _ => Command::Inspect(
                self.members()
                    .map(|m| BotId::from_uuid(m.bot_id))
                    .find(|&b| member_key(b) == key)?,
            ),
        })
    }
}

impl BotView {
    pub(crate) fn bind_context_artifacts(&mut self) {
        if let Some(bot) = self.context_bot() {
            self.artifacts.set_bot(bot);
        }
    }
    pub(crate) fn room_panel(&self) -> Option<&Panel> {
        self.room_panel
            .as_deref()
            .filter(|r| r.chat == self.chat_id())
    }
    pub(crate) fn context_bot(&self) -> Option<BotId> {
        self.room_panel().and_then(|r| r.selected).or(self.bot())
    }
    pub(crate) fn sync_room(&mut self, listed: Option<&RoomThread>) -> bool {
        let chat = self.chat_id();
        let live = self
            .conversation()
            .map(|v| v.dictation_surface())
            .filter(|s| s.current_chat_id() == Some(chat));
        let listed = listed.filter(|r| r.thread == chat.as_uuid());
        let live = live.filter(|s| s.room_info().is_some());
        let latest = listed
            .filter(|l| l.revision >= live.and_then(|s| s.room_revision()).unwrap_or_default());
        let Some(info) = latest
            .map(|r| &r.room)
            .or_else(|| live.and_then(|s| s.room_info()))
        else {
            if self.room_panel.as_ref().is_some_and(|r| r.chat != chat) {
                self.room_panel = None;
                return true;
            }
            return false;
        };
        let revision = live
            .and_then(|s| s.room_revision())
            .unwrap_or_default()
            .max(listed.map_or(0, |r| r.revision));
        let prior = self.room_panel();
        if prior.is_some_and(|r| {
            r.revision > revision
                || r.revision == revision
                    && &r.info == info
                    && latest.is_none_or(|l| l.title.is_empty() || l.title == r.title)
        }) {
            return false;
        }
        let title = latest
            .map(|r| r.title.clone())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.conversation()?
                    .managed_tab_title()
                    .map(|v| v.thread_title)
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| {
                listed
                    .map(|l| l.title.clone())
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_else(|| t(self.lang, Words::QueueRoom).into());
        let mut panel = Panel {
            chat,
            info: info.clone(),
            title,
            revision,
            selected: None,
            last: prior.and_then(|r| r.last),
            status: Default::default(),
            cloud: Default::default(),
            shared: None,
            can_add: false,
        };
        panel.choose(prior.and_then(|r| r.selected));
        self.room_panel = Some(Box::new(panel));
        true
    }
}

fn control(key: Key, label: &str) -> El {
    row("Room control")
        .items_center()
        .gap(Space::S1)
        .pad(Space::S1)
        .radius(Radius::M)
        .id(key)
        .hit()
        .focusable()
        .semantics(Role::Button)
        .name_text(label)
        .states(&ROW_STATES)
        .action(koru_draw::el::Action::Click)
        .action(koru_draw::el::Action::Focus)
}
pub(super) fn close(lang: Lang) -> El {
    control(CLOSE, t(lang, Words::ViewerClose)).child(
        icon(icons::WINDOW_CLOSE, IconSize::S)
            .decorative()
            .ink(Ink::Secondary),
    )
}
struct SwitchFace(crate::bots::faces::FaceLeaf, bool);
impl koru_draw::el::Leaf for SwitchFace {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (31., 31.)
    }
    fn paint(
        &self,
        scene: &mut vello::Scene,
        root: vello::kurbo::Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        state: koru_draw::el::ElState,
    ) {
        use koru_draw::{scene, theme};
        self.0.paint(scene, root, engine, at, cx, state);
        if self.1 {
            scene::stroke(
                scene,
                root,
                cx.palette().accent,
                theme::BORDER_W * 1.5,
                &scene::rrect(at.x + 1., at.y + 1., at.w - 2., at.h - 2., 8.),
            );
        }
    }
}
impl Surface {
    fn member_face(
        &self,
        m: &ReferenceParticipant,
        badge: Option<koru_ai_ui::bot_move::Badge>,
        size: Metric,
    ) -> El {
        let bot = BotId::from_uuid(m.bot_id);
        let live = self
            .live_face
            .as_ref()
            .map(|face| crate::bots::faces::LiveFacePose {
                bot,
                state: Rc::clone(&face.state),
            });
        leaf(
            "Member avatar",
            crate::bots::faces::FaceLeaf {
                live,
                badge,
                ..crate::bots::faces::FaceLeaf::still(
                    koru_ai_core::bots::bot_avatar(m.avatar),
                    &m.name,
                    size,
                )
            },
        )
        .decorative()
    }
    pub(super) fn switcher(&self, data: &Data, panel: &Panel) -> El {
        let (shown, hidden) = panel.split(self.area.w);
        let mut link = control(OVERVIEW, &panel.title).child(
            icon(icons::CHATS_CIRCLE, IconSize::S)
                .decorative()
                .ink(Ink::Secondary),
        );
        if self.area.w >= 310. {
            link = link.child(
                text(t(data.lang, Words::QueueRoom))
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate(),
            );
        }
        let mut bar = row("Room quick switch")
            .items_center()
            .pad_x(self.horizontal_inset())
            .pad_top(Space::S2)
            .gap(Space::S1)
            .child(link);
        for id in shown {
            let Some(m) = panel.members().find(|m| m.bot_id == id.as_uuid()) else {
                continue;
            };
            let active = Some(id) == panel.selected;
            let avatar = crate::bots::faces::FaceLeaf::still(
                koru_ai_core::bots::bot_avatar(m.avatar),
                &m.name,
                Metric::new("ROOM_SWITCH_FACE", 23.),
            );
            bar = bar.child(
                control(member_key(id), &m.name)
                    .pad(Space::S0)
                    .selected(active)
                    .child(leaf("Quick switch avatar", SwitchFace(avatar, active)).decorative()),
            );
        }
        if !hidden.is_empty() {
            let count = format!("+{}", hidden.len());
            bar = bar.child(
                control(
                    MORE,
                    &format!("{} {count}", t(data.lang, Words::RoomMembers)),
                )
                .bg(koru_draw::theme::Surface::Hover)
                .pad_x(Space::S2)
                .child(text(count).role(roles::META).ink(Ink::Secondary)),
            );
        }
        bar.child(koru_draw::el::spacer()).child(close(data.lang))
    }
    pub(super) fn room_overview(
        &self,
        engine: &mut TextEngine,
        data: &Data,
        panel: &Panel,
    ) -> (El, Frame) {
        let lang = data.lang;
        let heading = row("Room identity")
            .items_center()
            .gap(Space::S2)
            .pad_y(Space::S3)
            .child(panel.face(36))
            .child(
                col("Room name and member count")
                    .fill()
                    .child(text(&panel.title).role(roles::POPOVER_HEADING).truncate())
                    .child(
                        text(format!(
                            "{} · {}",
                            t(lang, Words::QueueRoom),
                            koru_i18n::fill(
                                t(lang, Words::AssignRoomBots),
                                &[&panel.members().count().to_string()]
                            )
                        ))
                        .role(roles::META)
                        .ink(Ink::Secondary),
                    ),
            )
            .child(
                control(CHAT_MENU, t(lang, Words::A11yMoreActions))
                    .child(icon(icons::DOTS_THREE, IconSize::M).decorative()),
            )
            .child(close(lang));
        let mut section = row("Room members").items_center().pad_y(Space::S2).child(
            text(t(lang, Words::RoomMembers))
                .role(roles::META)
                .ink(Ink::Secondary)
                .fill(),
        );
        if panel.can_add {
            section = section.child(
                control(ADD, t(lang, Words::RoomPaneAdd))
                    .child(icon(icons::PLUS, IconSize::S).decorative().ink(Ink::Accent))
                    .child(
                        text(t(lang, Words::RoomPaneAdd))
                            .role(roles::META)
                            .ink(Ink::Accent),
                    ),
            );
        }
        let mut body = col("Room details")
            .pad_x(self.horizontal_inset())
            .child(heading)
            .child(section);
        for m in panel.members() {
            let id = BotId::from_uuid(m.bot_id);
            let mut label = m.name.clone();
            let mut line = row("Member")
                .gap(Space::S2)
                .items_center()
                .child(text(&m.name).role(roles::ROW).truncate());
            if Some(m.bot_id) == panel.info.lead_bot {
                label.push_str(&format!(" · {}", t(lang, Words::RoomPaneLead)));
                line = line.child(
                    text(t(lang, Words::RoomPaneLead))
                        .role(roles::META)
                        .ink(Ink::Secondary),
                );
            }
            let mut words = col("Member details").fill().child(line);
            if let Some(status) = panel.status.get(&id) {
                label.push_str(&format!(" · {status}"));
                words = words.child(
                    text(status)
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .truncate(),
                )
            }
            let mut member = row("Room member").items_center().child(
                control(member_key(id), &label)
                    .fill()
                    .pad_y(Space::S2)
                    .gap(Space::S2_5)
                    .child(self.member_face(
                        m,
                        panel.cloud.get(&id).copied(),
                        Metric::new("ROOM_MEMBER_FACE", 32.),
                    ))
                    .child(words),
            );
            if Some(m.bot_id) != panel.info.lead_bot {
                let key = actions_key(id);
                let size = Metric::new("ROOM_MEMBER_MENU", 32.);
                let mut menu = control(
                    key,
                    &format!("{} · {}", m.name, t(lang, Words::A11yMoreActions)),
                )
                .w(size)
                .h(size)
                .pad(Space::S2);
                if [self.hot, self.focus, self.pressed]
                    .into_iter()
                    .flatten()
                    .any(|k| k == key || k == member_key(id))
                {
                    menu = menu.child(
                        icon(icons::DOTS_THREE, IconSize::M)
                            .decorative()
                            .named("Room member menu icon"),
                    );
                }
                member = member.child(menu);
            }
            body = body.child(member);
        }
        if let Some(title) = &panel.shared {
            body = body
                .child(
                    text(t(lang, Words::ArtifactsTitle))
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .pad_top(Space::S3),
                )
                .child(
                    control(SHARED, title)
                        .child(icon(icons::FILES, IconSize::S).decorative())
                        .child(text(title).role(roles::ROW).truncate()),
                );
        }
        let tree = scroll_y("Room context")
            .id(BODY)
            .offset(self.scroll)
            .scrollbar()
            .semantics(Role::Group)
            .name_text(&panel.title)
            .child(body);
        let frame = tree.layout(
            engine,
            &mut self.cache.borrow_mut(),
            self.area,
            FrameCx::root().with_interaction(Interaction {
                hot: self.hot,
                pressed: self.pressed,
                focused: self.focus,
            }),
        );
        (tree, frame)
    }
}
