// SPDX-License-Identifier: MPL-2.0
//! One passive workspace icon. Visibility is a hub subscription, not a
//! timer comparing activity dates. The companion is a separate key window.
use crate::bots_hub::{Groups, Interest, Listener, Problem, Scope, Snapshot, Update};
use koru_chats_ui::bubble::{Bubble as Icon, SIZE};
use koru_core::schema::WorkspaceDoc;
use koru_draw::{ImageCache, el, text::TextEngine};
use koru_i18n::{Key as Word, fill, t};
use koru_workspace_host::{
    FloatCommand, FloatingWindow, ItemAction, View,
    accessibility::{ControlPart, Occurrence, SemanticNode, ViewSlot, WindowSlot},
    hover_label::HoverLabel,
    menus::Popup,
    native_surface::{BackgroundIntent, SurfaceHost},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use vello::{Scene, kurbo::Affine};
use winit::{
    event::MouseScrollDelta,
    keyboard::{Key, ModifiersState, NamedKey},
};

#[cfg(test)]
mod tests;

const OPEN: u32 = 1;
const DOCK: u32 = 2;
const HIDE: u32 = 3;
const AUTOMATIC: u32 = 4;
const WORKSPACE: u32 = 5;
const FIRST_CHOICE: u32 = 6;

#[derive(Clone, Copy)]
enum Choice {
    Avatar(uuid::Uuid),
    Bot(uuid::Uuid),
    Room(uuid::Uuid),
}
const COLLECT: Duration = Duration::from_millis(400);
const HOVER_SCALE_DURATION: Duration = Duration::from_millis(110);

/// Smooth cubic ease-out transition (`0.0..=1.0`) driving the bubble's 10%
/// hover grow/shrink, snapping immediately when the OS requests reduced motion.
struct HoverScale {
    reduced_motion: bool,
    target: bool,
    from: f32,
    started: Option<Instant>,
}

impl HoverScale {
    fn new(reduced_motion: bool) -> Self {
        Self {
            reduced_motion,
            target: false,
            from: 0.,
            started: None,
        }
    }

    fn reset(&mut self) {
        self.target = false;
        self.from = 0.;
        self.started = None;
    }

    fn set_hovered(&mut self, hovered: bool, now: Instant) {
        if self.target == hovered {
            return;
        }
        self.from = self.value(now);
        self.target = hovered;
        self.started = (!self.reduced_motion).then_some(now);
    }

    fn value(&self, now: Instant) -> f32 {
        let goal = if self.target { 1. } else { 0. };
        if self.reduced_motion {
            return goal;
        }
        let Some(started) = self.started else {
            return goal;
        };
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= HOVER_SCALE_DURATION {
            return goal;
        }
        let raw = elapsed.as_secs_f32() / HOVER_SCALE_DURATION.as_secs_f32();
        let eased = 1. - (1. - raw).powi(3);
        self.from + (goal - self.from) * eased
    }

    fn animating(&self, now: Instant) -> bool {
        !self.reduced_motion
            && self
                .started
                .is_some_and(|s| now.saturating_duration_since(s) < HOVER_SCALE_DURATION)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visibility {
    Shown,
    Baseline,
    Hidden,
}

pub(crate) struct Bubble {
    scope: Scope,
    workspace: String,
    item: Option<uuid::Uuid>,
    /// Last saved profile item home. Restoration is not proof of visibility.
    profile_home: Option<koru_core::WorkspaceId>,
    admitted: Option<(koru_core::WorkspaceId, bool)>,
    away: bool,
    peers: Vec<uuid::Uuid>,
    listener: Option<Listener>,
    snapshot: Option<Arc<Snapshot>>,
    painted: Option<Arc<Snapshot>>,
    visibility: Visibility,
    hidden_room_position: Option<u64>,
    reply: Option<(koru_ai_core::ChatId, u64)>,
    observed: (u64, u64),
    problem: Option<Problem>,
    command: Option<FloatCommand>,
    intent: Option<BackgroundIntent>,
    drag: bool,
    press: Option<(f32, f32)>,
    popup: Option<Popup>,
    avatar: Option<uuid::Uuid>,
    choices: Vec<Choice>,
    workspace_request: Option<koru_workspace_host::ContainerRequest>,
    tooltip: Option<HoverLabel>,
    host: Option<SurfaceHost>,
    due: Instant,
    viewport: (f32, f32),
    icon: Icon,
    faces: koru_draw::face::FaceClock,
    hover_scale: HoverScale,
    label: String,
    cache: el::TextCache,
    engine: TextEngine,
    window: WindowSlot,
    surfaces: crate::mainview::accessibility::SurfaceState,
    slot: ViewSlot,
    generation: u64,
    revision: u64,
}

impl Bubble {
    pub(crate) fn new(scope: Scope) -> Self {
        let reduced_motion = koru_workspace_host::environment::reduced_motion().unwrap_or(false);
        let mut faces = koru_draw::face::FaceClock::new();
        faces.set_reduced_motion(reduced_motion);
        let mut b = Self {
            scope,
            workspace: String::new(),
            item: None,
            profile_home: None,
            admitted: None,
            away: false,
            peers: vec![],
            listener: None,
            snapshot: None,
            painted: None,
            visibility: Visibility::Shown,
            hidden_room_position: None,
            reply: None,
            observed: (0, 0),
            problem: None,
            command: None,
            intent: None,
            drag: false,
            press: None,
            popup: None,
            avatar: None,
            choices: Vec::new(),
            workspace_request: None,
            tooltip: None,
            host: None,
            due: Instant::now(),
            viewport: (SIZE, SIZE),
            icon: Default::default(),
            faces,
            hover_scale: HoverScale::new(reduced_motion),
            label: String::new(),
            cache: Default::default(),
            engine: TextEngine::new(),
            window: WindowSlot::from_raw(0),
            surfaces: Default::default(),
            slot: ViewSlot::from_raw(0),
            generation: 0,
            revision: 0,
        };
        b.describe();
        b
    }

    pub(crate) fn attach_item(&mut self, id: uuid::Uuid) {
        self.item = Some(id);
    }
    fn local(&self) -> koru_core::WorkspaceId {
        koru_core::WorkspaceId::from_uuid(self.scope.workspace.as_uuid())
    }
    fn authorized(
        &self,
        snapshot: &Snapshot,
        id: uuid::Uuid,
    ) -> Option<(koru_core::WorkspaceId, bool)> {
        if let Some(room) = snapshot.rooms.iter().find(|r| r.thread == id) {
            // A Room belongs to its workspace even when its owner is a
            // profile Bot. A retained history has no live compact reader.
            return (self.profile_home.is_none()
                && room.lifecycle == "active"
                && room.room.workspace_id == self.scope.workspace.as_uuid()
                && snapshot
                    .bots
                    .iter()
                    .any(|b| Some(b.id.as_uuid()) == room.bot && b.lifecycle.is_active()))
            .then(|| (self.local(), false));
        }
        let bot = snapshot
            .bots
            .iter()
            .find(|b| b.id.as_uuid() == id && b.lifecycle.is_active())?;
        let profile = snapshot.features.scope
            && bot
                .summary
                .as_ref()
                .is_some_and(|s| s.scope == koru_ai_core::bots::BotScope::Profile);
        if self
            .profile_home
            .is_some_and(|home| home.as_uuid() != bot.home_workspace.as_uuid())
        {
            return None;
        }
        (profile || bot.home_workspace == self.scope.workspace).then_some((
            koru_core::WorkspaceId::from_uuid(bot.home_workspace.as_uuid()),
            profile,
        ))
    }
    fn groups(&self) -> Groups {
        match self.item {
            Some(id) => Groups::One(Some(id)),
            None => Groups::SharedExcept(self.peers.clone()),
        }
    }
    fn item_name(&self) -> Option<&str> {
        self.item?;
        self.icon
            .room
            .as_ref()
            .map(|(_, name)| name.as_str())
            .or_else(|| self.icon.faces.first().map(|(_, name)| name.as_str()))
    }

    fn room_position(&self, snapshot: &Snapshot) -> Option<u64> {
        let id = self.item?;
        snapshot
            .room_replies
            .iter()
            .find(|(chat, _)| chat.as_uuid() == id)
            .map(|&(_, pos)| pos)
    }
    fn route(&self, cmd: FloatCommand) -> FloatCommand {
        let Some(id) = self.item else { return cmd };
        let action = match cmd {
            FloatCommand::CloseCompanion => ItemAction::Close,
            FloatCommand::Dock => ItemAction::Dock,
            FloatCommand::Focus | FloatCommand::Show => ItemAction::Focus,
            FloatCommand::Item { .. } => return cmd,
        };
        FloatCommand::Item {
            workspace: self.local(),
            id,
            action,
        }
    }
    fn switch_item(&mut self, away: bool) -> bool {
        if self.away == away {
            return false;
        }
        self.away = away;
        self.admitted = None;
        self.intent = None;
        self.command = None;
        self.snapshot = None;
        self.painted = None;
        self.popup = None;
        self.avatar = None;
        self.choices.clear();
        self.workspace_request = None;
        self.press = None;
        self.drag = false;
        self.icon.hover = false;
        self.icon.hover_progress = None;
        self.hover_scale.reset();
        self.reply = None;
        self.problem = None;
        self.generation = self.generation.wrapping_add(1);
        if self.visibility == Visibility::Hidden {
            if let Some(listener) = self.listener.as_mut() {
                listener.park(away);
            }
        } else {
            self.listener = None;
        }
        self.due = Instant::now();
        self.describe();
        true
    }
    fn bind(&mut self, scope: Scope) {
        if self.visibility != Visibility::Shown {
            // A switch itself is quiet. Freeze the new workspace's first
            // complete summary before asking the hub for the marks there.
            self.visibility =
                if self.scope.owner == scope.owner && self.scope.profile == scope.profile {
                    Visibility::Baseline
                } else {
                    Visibility::Shown
                };
        }
        self.listener = None;
        self.intent = None;
        self.command = None;
        self.popup = None;
        self.avatar = None;
        self.choices.clear();
        self.workspace_request = None;
        self.press = None;
        self.drag = false;
        self.icon.hover = false;
        self.icon.hover_progress = None;
        self.hover_scale.reset();
        self.snapshot = None;
        self.painted = None;
        self.reply = None;
        self.problem = None;
        self.peers.clear();
        self.admitted = None;
        self.scope = scope;
        self.due = Instant::now();
        self.generation = self.generation.wrapping_add(1);
        self.describe();
    }

    fn face_bot<'a>(
        &self,
        bots: &'a [koru_ai_core::bots::Bot],
    ) -> Option<&'a koru_ai_core::bots::Bot> {
        if let Some(id) = self.item {
            return bots
                .iter()
                .find(|bot| bot.lifecycle.is_active() && bot.id.as_uuid() == id);
        }
        Self::workspace_face(bots, self.avatar)
    }

    /// The taskbar uses the leading face from the workspace bubble.
    pub(crate) fn workspace_face(
        bots: &[koru_ai_core::bots::Bot],
        avatar: Option<uuid::Uuid>,
    ) -> Option<&koru_ai_core::bots::Bot> {
        let active = bots.iter().filter(|bot| bot.lifecycle.is_active());
        if let Some(id) = avatar
            && let Some(bot) = active.clone().find(|bot| bot.id.as_uuid() == id)
        {
            return Some(bot);
        }
        // min_by_key keeps the first row on ties, including a roster
        // with no conversation activity yet.
        active.min_by_key(|bot| std::cmp::Reverse(Self::activity(bot)))
    }

    fn activity(bot: &koru_ai_core::bots::Bot) -> i64 {
        bot.summary.as_ref().map_or(0, |s| s.active_at_ms)
    }

    fn icon_faces(&self, bots: &[koru_ai_core::bots::Bot]) -> Arc<[(u8, String)]> {
        let Some(lead) = self.face_bot(bots) else {
            return Arc::default();
        };
        let face = |bot: &koru_ai_core::bots::Bot| (bot.avatar(), bot.config.name.clone());
        if self.item.is_some() || self.avatar == Some(lead.id.as_uuid()) {
            return [face(lead)].into();
        }
        // Keep a bounded selection in activity order. Ties follow the
        // roster, including Bots without history. Never sort during paint.
        let mut top = Vec::with_capacity(4);
        top.push(lead);
        for bot in bots
            .iter()
            .filter(|b| b.lifecycle.is_active() && b.id != lead.id)
        {
            let activity = Self::activity(bot);
            let index = top.partition_point(|b| Self::activity(b) >= activity);
            if index < 4 {
                top.truncate(3);
                top.insert(index, bot);
            }
        }
        top.into_iter().map(face).collect()
    }

    fn describe(&mut self) {
        let lang = crate::format::lang();
        let mut words = vec![if self.workspace.is_empty() {
            t(lang, Word::BotsTitle).to_string()
        } else {
            fill(t(lang, Word::FloatChatWorkspace), &[&self.workspace])
        }];
        let snapshot = self.snapshot.as_deref();
        let groups = self.groups();
        self.icon.faces = snapshot
            .map(|s| self.icon_faces(&s.bots))
            .unwrap_or_default();
        self.icon.room = self.item.and_then(|id| {
            let room = snapshot?.rooms.iter().find(|r| r.thread == id)?;
            let title = if room.title.trim().is_empty() {
                t(lang, Word::QueueRoom)
            } else {
                &room.title
            };
            Some((
                koru_chats_ui::inbox::RoomAvatar::new(room, 41),
                title.to_owned(),
            ))
        });
        // A representative face doesn't change the workspace action or name.
        if let Some(name) = self.item_name() {
            words.insert(0, name.to_owned());
        }
        // Inbox totals are per Bot. A Room only owns its own replies.
        let waiting = snapshot
            .filter(|_| self.icon.room.is_none())
            .and_then(|s| s.waiting.as_ref())
            .map(|r| {
                if self.item.is_none() && self.peers.is_empty() {
                    return r.total;
                }
                let mut total = koru_ai_core::bots::queue::Count::default();
                for group in r.groups.iter().filter(|g| groups.includes(g.bot)) {
                    total.to_answer = total.to_answer.saturating_add(group.count.to_answer);
                    total.to_read = total.to_read.saturating_add(group.count.to_read);
                }
                total
            });
        let waiting = waiting.map(|c| c.to_answer.saturating_add(c.to_read));
        let count = waiting.map(|n| {
            koru_i18n::time::LocaleFormat::for_system(Some(lang.tag()), None)
                .whole_number_input(n.min(u32::MAX as u64) as u32)
        });
        if let Some(n) = &count {
            words.push(fill(t(lang, Word::FloatChatWaiting), &[n]));
        }
        self.icon.count = count.filter(|_| waiting != Some(0));
        self.icon.stale = self.problem.is_some();
        self.icon.rtl = lang.is_rtl();
        self.observed = crate::mainview::chat_status::read_revision();
        self.icon.unread = snapshot.is_some_and(|s| {
            crate::mainview::chat_status::bubble_unread_for(s, self.reply, &groups)
        });
        if self.icon.unread {
            words.push(t(lang, Word::ChatsStatusUnread).into());
        }
        let mut working = false;
        if let Some(problem) = self.problem {
            words.push(
                t(
                    lang,
                    match problem {
                        Problem::Denied => Word::BotsNoAccess,
                        Problem::Offline => Word::BotsQueueOffline,
                        Problem::Older => Word::BotsQueueRestart,
                        Problem::Update => Word::BotsUpdateRequired,
                    },
                )
                .into(),
            );
        } else if let Some(s) = snapshot {
            if let Some(active) = s.activity.entries.iter().find(|e| {
                (if self.icon.room.is_some() {
                    Some(e.chat_id.as_uuid()) == self.item
                } else {
                    groups.includes(Some(e.bot_id.as_uuid()))
                }) && e.state == koru_ai_core::bots::BotActivityState::Running
            }) {
                working = true;
                if let Some(bot) = s.bots.iter().find(|b| b.id == active.bot_id) {
                    words.push(fill(t(lang, Word::BotsChildWorking), &[&bot.config.name]));
                }
            }
        } else {
            words.push(t(lang, Word::BotsLoading).into());
        }
        self.faces.set_working(
            working && (!self.icon.faces.is_empty() || self.icon.room.is_some()),
            Instant::now(),
        );
        if self.icon.open {
            words.push(t(lang, Word::ViewerClose).into());
        }
        let next = words.join(" · ");
        if next != self.label {
            self.label = next;
            self.tooltip = None;
            if let Some(host) = &self.host {
                self.tooltip = HoverLabel::new(host.window(), &self.label);
            }
        }
        self.revision = self.revision.wrapping_add(1);
    }
    fn arm(&mut self, snapshot: Option<&Snapshot>) -> bool {
        if let Some(id) = self.item
            && snapshot.is_some_and(|s| s.rooms.iter().any(|r| r.thread == id))
        {
            // The shared directory delivers exact Room reply positions.
            // Bot-wide marks could wake this Room for an unrelated chat.
            self.hidden_room_position = snapshot.and_then(|s| self.room_position(s));
            if self.hidden_room_position.is_none() {
                return false;
            }
            self.visibility = Visibility::Hidden;
            return true;
        }
        let Some((listener, rows)) = self
            .listener
            .as_ref()
            .zip(snapshot.and_then(|s| s.waiting.as_ref()))
        else {
            return false;
        };
        listener.hide(self.groups(), rows);
        self.visibility = Visibility::Hidden;
        true
    }
    fn hide(&mut self) -> bool {
        let painted = self.painted.clone();
        if self.problem.is_some() || !self.arm(painted.as_deref()) {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.revision = self.revision.wrapping_add(1);
        self.intent = Some(BackgroundIntent::SetVisible(false));
        // Also close a minimized companion when hiding the bubble.
        self.command = Some(FloatCommand::CloseCompanion);
        tracing::debug!(target:"koru::bubble",workspace=%self.scope.workspace.as_uuid(),"workspace icon hidden");
        true
    }
    fn show(&mut self) {
        self.hidden_room_position = None;
        if let Some(l) = &self.listener {
            l.show();
        }
        self.visibility = Visibility::Shown;
        self.generation = self.generation.wrapping_add(1);
        self.revision = self.revision.wrapping_add(1);
        tracing::debug!(target:"koru::bubble",workspace=%self.scope.workspace.as_uuid(),"workspace icon returned");
    }
    fn receive(&mut self, update: Update) {
        if self.away {
            return;
        }
        let delivered = update.snapshot.is_some();
        let mut reason = update.wake;
        self.problem = update.problem;
        let invalid = matches!(
            self.problem,
            Some(Problem::Denied | Problem::Update | Problem::Older)
        );
        if let Some(id) = self.item {
            if reason == Some(crate::bots_hub::Wake::Unavailable) {
                // Denial and recovery may coalesce before the next draw.
                // The old marks were retired, not replaced by a new card.
                reason = None;
                if self.visibility == Visibility::Hidden {
                    self.visibility = Visibility::Baseline;
                }
            }
            if !invalid
                && self.problem.is_none()
                && let Some(snapshot) = &update.snapshot
            {
                self.admitted = self.authorized(snapshot, id);
                if self.admitted.is_some()
                    && matches!(
                        self.command,
                        Some(FloatCommand::Item {
                            action: ItemAction::Forget,
                            ..
                        })
                    )
                {
                    self.command = None;
                }
            }
            if invalid || self.admitted.is_none() {
                self.admitted = None;
                self.snapshot = None;
                self.painted = None;
                self.command = None;
                self.intent = None;
                self.reply = None;
                self.popup = None;
                self.press = None;
                self.drag = false;
                self.generation = self.generation.wrapping_add(1);
                if self.visibility == Visibility::Hidden {
                    if let Some(listener) = &self.listener {
                        listener.show();
                    }
                    self.visibility = Visibility::Baseline;
                }
                // Missing in a foreign workspace is not proof of deletion.
                // The same listener can authorize the item again on a later
                // revision. Do not wake it merely because access returned.
                if delivered
                    && self.problem.is_none()
                    && self.profile_home.is_none_or(|home| home == self.local())
                {
                    self.command = Some(FloatCommand::Item {
                        workspace: self.local(),
                        id,
                        action: ItemAction::Forget,
                    });
                }
                self.describe();
                return;
            }
        }
        if invalid {
            self.popup = None;
            self.painted = None;
            self.snapshot = None;
            self.reply = None;
        } else if update.snapshot.is_some() && (self.item.is_none() || self.problem.is_none()) {
            self.snapshot = update.snapshot;
        }
        if self.visibility == Visibility::Hidden
            && let (Some(thread), Some(baseline)) = (self.item, self.hidden_room_position)
            && let Some(position) = self.snapshot.as_deref().and_then(|s| self.room_position(s))
            && position > baseline
        {
            reason = Some(crate::bots_hub::Wake::Reply { thread, position });
        }
        let wake = self.visibility != Visibility::Shown && (reason.is_some() || invalid);
        if wake {
            if !invalid && let Some(crate::bots_hub::Wake::Reply { thread, position }) = reason {
                self.reply = Some((koru_ai_core::ChatId::from_uuid(thread), position));
            }
            tracing::debug!(target:"koru::bubble",?reason, "returning workspace icon");
            self.show();
        } else if self.visibility == Visibility::Baseline && self.problem.is_none() {
            let snapshot = self.snapshot.clone();
            self.arm(snapshot.as_deref());
        }
        if (delivered || update.wake.is_some())
            && let Some(snapshot) = &self.snapshot
        {
            crate::mainview::chat_status::observe_bubble(snapshot, self.reply);
        }
        self.describe();
        if wake && self.visible_after_restore() {
            self.intent = Some(BackgroundIntent::SetVisible(true));
        }
    }
    fn toggle(&mut self) -> bool {
        if !self.visible_after_restore() || self.problem.is_some() && self.item.is_some() {
            return false;
        }
        self.command = Some(if self.icon.open {
            FloatCommand::CloseCompanion
        } else {
            FloatCommand::Focus
        });
        true
    }
    fn choose_menu(&mut self, tag: Option<u32>) -> bool {
        match tag {
            Some(OPEN)
                if self.visible_after_restore()
                    && (self.item.is_none() || self.problem.is_none()) =>
            {
                self.command = Some(FloatCommand::Focus)
            }
            Some(DOCK) => self.command = Some(FloatCommand::Dock),
            Some(HIDE) => {
                self.hide();
            }
            Some(WORKSPACE) => {
                self.workspace_request = Some(crate::mainview::chats_window::bubble_request(
                    self.scope, None,
                ));
            }
            Some(AUTOMATIC) if self.item.is_none() => {
                self.avatar = None;
                self.describe();
            }
            Some(tag) if tag >= FIRST_CHOICE && self.item.is_none() => {
                let Some(&choice) = self.choices.get((tag - FIRST_CHOICE) as usize) else {
                    return false;
                };
                let Some(snapshot) = self.snapshot.as_ref().filter(|_| self.problem.is_none())
                else {
                    return false;
                };
                match choice {
                    Choice::Bot(id) if self.authorized(snapshot, id).is_some() => {
                        self.command = Some(FloatCommand::Item {
                            workspace: self.local(),
                            id,
                            action: ItemAction::Pin(None),
                        });
                    }
                    Choice::Room(id) if snapshot.rooms.iter().any(|r| r.thread == id) => {
                        self.workspace_request =
                            Some(crate::mainview::chats_window::bubble_request(
                                self.scope,
                                Some(koru_ai_core::ChatId::from_uuid(id)),
                            ));
                    }
                    Choice::Avatar(id) if self.authorized(snapshot, id).is_some() => {
                        self.avatar = Some(id);
                        self.describe();
                    }
                    _ => return false,
                }
            }
            _ => return false,
        }
        self.choices.clear();
        self.popup = None;
        true
    }
    fn menu(&mut self) -> bool {
        use koru_draw::icons;
        if !self.visible_after_restore() {
            return false;
        }
        let Some(host) = &self.host else { return false };
        let l = crate::format::lang();
        let open = self
            .item_name()
            .map(|name| fill(t(l, Word::FloatBotOpen), &[name]));
        let mut rows = vec![(open.as_deref().unwrap_or(t(l, Word::FloatChatBots)), OPEN)];
        let mut glyphs = vec![icons::CHAT_CIRCLE];
        if self.problem.is_none()
            && self.painted.as_ref().is_some_and(|s| {
                if self.icon.room.is_some() {
                    self.room_position(s).is_some()
                } else {
                    s.waiting.is_some()
                }
            })
        {
            rows.push((t(l, Word::FloatChatHide), HIDE));
            glyphs.push(icons::EYE_SLASH);
        }
        rows.push((t(l, Word::FloatOpenWorkspace), WORKSPACE));
        glyphs.push(icons::HOUSE);
        let mut popup = Popup::new(&rows);
        self.choices.clear();
        if self.item.is_none() {
            let mut bots = Vec::new();
            let mut rooms = Vec::new();
            let mut tag = |choice| {
                self.choices.push(choice);
                FIRST_CHOICE + (self.choices.len() - 1) as u32
            };
            let mut choices = vec![(
                t(l, Word::AiToolModeAutomatic),
                AUTOMATIC,
                self.avatar.is_none(),
            )];
            if let Some(snapshot) = self.snapshot.as_ref().filter(|_| self.problem.is_none()) {
                for bot in snapshot.bots.iter().filter(|bot| bot.lifecycle.is_active()) {
                    let id = bot.id.as_uuid();
                    let name = bot.config.name.as_str();
                    bots.push((name, tag(Choice::Bot(id))));
                    choices.push((name, tag(Choice::Avatar(id)), self.avatar == Some(id)));
                }
                for room in &snapshot.rooms {
                    let title = if room.title.trim().is_empty() {
                        t(l, Word::QueueRoom)
                    } else {
                        room.title.as_str()
                    };
                    rooms.push((title, tag(Choice::Room(room.thread))));
                }
            }
            for (title, icon, entries) in [
                (Word::BotsTitle, icons::ROBOT, bots),
                (Word::RoomPaneRooms, icons::CHATS_CIRCLE, rooms),
            ] {
                popup = popup.with_directory(
                    t(l, title),
                    t(l, Word::A11ySearch),
                    t(l, Word::AiFindNone),
                    &entries,
                );
                glyphs.push(icon);
            }
            if choices.len() > 1 || self.avatar.is_some() {
                popup = popup.with_choices(t(l, Word::BotsChangeAvatar), &choices);
                glyphs.push(icons::IMAGE);
            }
        }
        popup = popup.with_final_action(t(l, Word::FloatCloseBubble), DOCK);
        glyphs.push(icons::WINDOW_CLOSE);
        popup.show_beside(host, &glyphs);
        self.popup = Some(popup);
        true
    }
    fn target(&self, slot: ViewSlot) -> Occurrence {
        Occurrence::instance(
            self.window,
            slot,
            "workspace-bubble",
            self.generation,
            ControlPart::ROOT,
        )
    }
}

impl View for Bubble {
    fn is_auxiliary(&self) -> bool {
        true
    }
    fn preferred_window_size(&self) -> Option<((f32, f32), (f32, f32))> {
        Some(((SIZE, SIZE), (SIZE, SIZE)))
    }
    fn floating_window(&self) -> Option<FloatingWindow> {
        Some(if let Some(id) = self.item {
            FloatingWindow::Item {
                workspace: self.profile_home.is_none().then(|| self.local()),
                id,
            }
        } else {
            FloatingWindow::Workspace(self.local())
        })
    }
    fn profile_item_home(&self, id: uuid::Uuid) -> Option<koru_core::WorkspaceId> {
        if self.away || self.problem.is_some() || self.item.is_some() {
            return None;
        }
        let (home, profile) = self.authorized(self.snapshot.as_deref()?, id)?;
        profile.then_some(home)
    }
    fn floating_item_scope(&self) -> Option<(koru_core::WorkspaceId, bool)> {
        self.admitted
    }
    fn set_profile_item(&mut self, home: Option<koru_core::WorkspaceId>) {
        self.profile_home = home;
    }
    fn floating_shape(&self) -> Option<koru_window::FloatingShape> {
        let s = self.icon.shape(self.viewport);
        Some(koru_window::FloatingShape {
            body: s.body,
            badge: s.badge,
            radius: s.radius,
        })
    }
    fn set_account_state(&mut self, state: koru_agent_wire::AccountState) -> bool {
        if self.scope.owner == state.active_scope {
            return false;
        }
        self.bind(Scope {
            owner: state.active_scope,
            ..self.scope
        });
        true
    }
    fn set_pane_context(
        &mut self,
        _: Vec<koru_core::ProfileSummary>,
        profile: koru_core::ProfileId,
        workspaces: Vec<koru_core::WorkspaceEntry>,
        current: Option<koru_core::WorkspaceId>,
    ) -> bool {
        let mut resumed = false;
        if self.item.is_some() {
            let foreign = profile.as_uuid() != self.scope.profile;
            if foreign && (!self.away || self.listener.is_some()) {
                self.bind(self.scope);
                self.visibility = Visibility::Shown;
            }
            if foreign
                || current.is_none()
                || self.profile_home.is_none() && current != Some(self.local())
            {
                return self.switch_item(true);
            }
            resumed = self.switch_item(false);
        }
        let Some(current) = current else {
            self.listener = None;
            return false;
        };
        let scope = Scope {
            owner: self.scope.owner,
            profile: profile.as_uuid(),
            workspace: koru_store_core::ids::WorkspaceId::from_uuid(current.as_uuid()),
        };
        let name = workspaces
            .into_iter()
            .find(|w| w.id == current)
            .map(|w| w.name)
            .unwrap_or_default();
        if scope == self.scope && self.workspace == name {
            return resumed;
        }
        self.workspace = name;
        if self.scope != scope {
            self.bind(scope);
        } else {
            self.describe();
        }
        true
    }
    fn attach_surface_host(&mut self, host: SurfaceHost) {
        self.tooltip = HoverLabel::new(host.window(), &self.label);
        self.host = Some(host);
    }
    fn animating(&self) -> bool {
        self.visible_after_restore()
            && (self.faces.animating() || self.hover_scale.animating(Instant::now()))
    }
    fn background_deadline(&self) -> Option<Instant> {
        (!self.away).then_some(self.due)
    }
    fn background_maintain(&mut self, now: Instant, _: bool) -> bool {
        if self.away || now < self.due {
            return false;
        }
        self.due = now + COLLECT;
        if self.listener.is_none() {
            self.listener = Listener::listen(self.scope, Interest::List);
        }
        if let Some(update) = self.listener.as_ref().and_then(Listener::take) {
            self.receive(update);
            return true;
        }
        // Reading elsewhere may clear the dot, even without a service change.
        // Idle ticks need only compare the two local read-book revisions.
        let observed = crate::mainview::chat_status::read_revision();
        if self.observed == observed {
            return false;
        }
        self.observed = observed;
        let unread = self.snapshot.as_deref().is_some_and(|s| {
            crate::mainview::chat_status::bubble_unread_for(s, self.reply, &self.groups())
        });
        if unread != self.icon.unread {
            self.describe();
            return true;
        }
        false
    }
    fn visible_after_restore(&self) -> bool {
        !self.away
            && self.visibility == Visibility::Shown
            && (self.item.is_none() || self.item_name().is_some())
    }
    fn sync_floating_items(&mut self, ids: &[uuid::Uuid]) -> bool {
        if self.item.is_some() || self.peers == ids {
            return false;
        }
        self.peers = ids.to_vec();
        if self.visibility == Visibility::Hidden
            && let Some(l) = &self.listener
        {
            l.regroup(self.groups());
        }
        self.describe();
        true
    }
    fn take_background_intent(&mut self) -> Option<BackgroundIntent> {
        self.intent.take()
    }
    fn adopt_preferences(&mut self, settings: &koru_workspace_host::Settings) {
        if self.item.is_none() {
            let avatar = settings.floating_avatars.get(&self.local()).copied();
            if self.avatar != avatar {
                self.avatar = avatar;
                self.describe();
            }
        }
    }
    fn capture(&self, settings: &mut koru_workspace_host::Settings) {
        if self.item.is_none() {
            if let Some(id) = self.avatar {
                settings.floating_avatars.insert(self.local(), id);
            } else {
                settings.floating_avatars.remove(&self.local());
            }
        }
    }
    fn sync_workspace_float(&mut self, _: bool, open: bool, reveal: bool) -> bool {
        if reveal && !self.visible_after_restore() {
            self.show();
            self.intent = None;
        }
        if self.icon.open == open {
            return false;
        }
        self.icon.open = open;
        self.generation = self.generation.wrapping_add(1);
        self.describe();
        true
    }
    fn take_float_command(&mut self) -> Option<FloatCommand> {
        self.command.take().map(|cmd| self.route(cmd))
    }
    fn take_container_request(&mut self) -> Option<koru_workspace_host::ContainerRequest> {
        self.workspace_request.take()
    }
    fn take_window_request(&mut self) -> Option<koru_window::WindowRequest> {
        std::mem::take(&mut self.drag).then_some(koru_window::WindowRequest::Drag)
    }
    fn key(
        &mut self,
        _: &mut WorkspaceDoc,
        key: &Key,
        _: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        match key {
            Key::Named(NamedKey::Enter | NamedKey::Space) => self.toggle(),
            Key::Named(NamedKey::ContextMenu) => self.menu(),
            Key::Named(NamedKey::F10) if mods.shift_key() => self.menu(),
            Key::Named(NamedKey::Escape) if self.icon.open => self.toggle(),
            _ => false,
        }
    }
    fn mouse_down(&mut self, _: &mut WorkspaceDoc, x: f32, y: f32, _: bool) -> bool {
        if !self.visible_after_restore() {
            return false;
        }
        self.press = self
            .icon
            .hit_shape(self.viewport)
            .contains(x, y)
            .then_some((x, y));
        self.press.is_some()
    }
    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self.press.is_some_and(|(a, b)| (a - x).hypot(b - y) > 4.) {
            self.press = None;
            self.drag = true;
            return true;
        }
        let hover = self.icon.hit_shape(self.viewport).contains(x, y);
        let moved = self.icon.hover != hover;
        if moved {
            let now = Instant::now();
            self.icon.hover = hover;
            self.hover_scale.set_hovered(hover, now);
            self.icon.hover_progress = Some(self.hover_scale.value(now));
        }
        moved
    }
    fn mouse_up(&mut self, _: &mut WorkspaceDoc) -> bool {
        self.press.take().is_some() && self.toggle()
    }
    fn mouse_double_click(&mut self, _: &WorkspaceDoc, _: f32, _: f32) -> bool {
        false
    }
    fn context_menu(&mut self, _: &mut WorkspaceDoc, _: f32, _: f32) -> bool {
        self.menu()
    }
    fn popup_chosen(&mut self, id: &str) -> bool {
        let tag = self.popup.as_ref().and_then(|p| p.tag_of_str(id));
        self.choose_menu(tag)
    }
    fn scroll_by(&mut self, _: MouseScrollDelta) {}
    fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = (w, h);
    }
    fn adopt(&mut self, _: &WorkspaceDoc) {}
    fn reseat(&mut self, _: &WorkspaceDoc) {}
    fn invalidate(&mut self) {
        self.describe();
    }
    fn draw(
        &mut self,
        scene: &mut Scene,
        _: &koru_workspace::Workspace,
        _: &ImageCache,
        root: Affine,
        _: bool,
        _: (f32, f32),
    ) {
        let now = Instant::now();
        let hover_t = self.hover_scale.value(now);
        self.icon.hover_progress = Some(hover_t);
        let mut icon = self.icon.clone();
        if let Some((face, _)) = icon.faces.first() {
            icon.pose = self.faces.pose(*face, self.faces.animating(), now);
        } else if icon.room.is_some() {
            icon.pose = self.faces.pose(0, self.faces.animating(), now);
        }
        let tree = icon.element(self.label.clone());
        let bounds = koru_draw::geometry::Rect::new(0., 0., self.viewport.0, self.viewport.1);
        let frame = tree.layout(
            &mut self.engine,
            &mut self.cache,
            bounds,
            el::FrameCx::root(),
        );
        frame.paint(&tree, scene, root, &mut self.engine);
        self.painted = self.snapshot.clone();
    }
    fn seat_accessibility(&mut self, w: WindowSlot, s: ViewSlot) {
        self.window = w;
        self.slot = s;
    }
    fn semantics_revision(&self) -> u64 {
        self.revision
    }
    fn semantics(
        &self,
        slot: ViewSlot,
        scope: koru_workspace_host::accessibility::Scope,
    ) -> Vec<SemanticNode> {
        let mut children = Vec::new();
        if self.visible_after_restore() {
            children.push(
                SemanticNode::new(self.target(slot), accesskit::Role::Button)
                    .with_label(self.label.clone())
                    .with_bounds(self.icon.shape(self.viewport).body)
                    .with_actions([accesskit::Action::Click, accesskit::Action::ShowContextMenu]),
            );
        }
        self.surfaces.borrow_mut().publish_root(
            Occurrence::surface(self.window, slot, "workspace-bubble", ControlPart::ROOT),
            self.viewport,
            children,
            scope,
        )
    }
    fn accessibility_retired(&self) -> Vec<Occurrence> {
        self.surfaces.borrow_mut().take_retired()
    }
    fn accessibility_action(
        &mut self,
        _: &mut WorkspaceDoc,
        target: Occurrence,
        action: accesskit::Action,
        _: Option<&accesskit::ActionData>,
    ) -> bool {
        if target != self.target(self.slot) || !self.visible_after_restore() {
            return false;
        }
        match action {
            accesskit::Action::Click => self.toggle(),
            accesskit::Action::ShowContextMenu => self.menu(),
            _ => false,
        }
    }
}
