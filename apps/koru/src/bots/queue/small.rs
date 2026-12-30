// SPDX-License-Identifier: MPL-2.0
//! One adapter for a bubble window and a page overlay. The host supplies
//! its already bound surface, scope, header and queue pill. It handles the
//! same requests as any ChatHost. No second reader or window subscription.
use super::*;
use crate::mainview::chat_requests::{ChatHost, ChatRequest};
use koru_ai_ui::{
    ChatSurface, QueuePill,
    small_chat::{Button, Control, Header, KoruSmallChat},
};
use koru_core::schema::WorkspaceDoc;
use koru_draw::{ImageCache, geometry::Rect};
use koru_workspace::Workspace;
use koru_workspace_host::{ImeTarget, ImeTargetId, View, accessibility::Revision};
use std::collections::VecDeque;
use vello::{Scene, kurbo::Affine};
use winit::{
    event::{Ime, MouseScrollDelta},
    keyboard::{Key as Input, ModifiersState, NamedKey},
    window::CursorIcon,
};

#[cfg(test)]
mod tests;

/// Only layout, painting and forming an answer are exposed to UI Lab.
/// Neither visibility nor a worker can be activated by the specimen.
pub(crate) struct CardSample(Box<QueueView>);

impl CardSample {
    pub(crate) fn new(lang: Lang) -> Self {
        let scope = Scope {
            owner: 0,
            profile: Uuid::nil(),
            workspace: koru_ai_core::WorkspaceId::from_uuid(Uuid::nil()),
        };
        let mut queue = Box::new(QueueView::with_zone(
            scope,
            Sessions::default(),
            Open::default(),
            koru_time_zone::SystemZone::utc(),
        ));
        let id = Uuid::from_u128(1);
        let thread = Uuid::from_u128(2);
        let order = Order {
            level: Level::Normal,
            to_read: false,
            at_ms: 0,
            id: CardId::Question(id),
        };
        let address = Address {
            thread,
            order,
            bot: Some(Uuid::from_u128(3)),
            room: false,
            routine: None,
            result_sequence: None,
        };
        let prompt = thread::Prompt::Approval {
            summary: t(lang, Key::SmallChatSample).into(),
            choices: vec![],
            detail: None,
        };
        let item = routine::ReviewItem {
            occurrence: id,
            routine: Uuid::nil(),
            name: t(lang, Key::BotsTitle).into(),
            card: id,
            reply: Uuid::nil(),
            published_at_ms: 0,
            review: None,
            preview: String::new(),
            truncated: false,
            revision: 0,
            shown_card: None,
            question: Some(routine::WaitingQuestion {
                id,
                thread: ChatId::from_uuid(thread),
                prompt,
                provider_available: false,
                peer: None,
                thread_kind: None,
            }),
            failed_start: None,
            assignment_origin: None,
            room_hop_pause: None,
        };
        queue.attached = Some((thread, order.id));
        queue.select(Opened {
            card: Card { address, item },
            text: String::new(),
            run: None,
            settled: false,
        });
        Self(queue)
    }
    pub(crate) fn parts(&mut self, lang: Lang, r: Rect) -> Vec<(usize, Rect)> {
        self.0.set_viewport(r.w, r.h);
        let (_, frame) = self.0.layout(lang);
        (0..2)
            .filter_map(|i| {
                let mut b = frame.node(self.0.key_for(Action::Decide(i)))?.rect;
                b.x += r.x;
                b.y += r.y;
                Some((i, b))
            })
            .collect()
    }
    pub(crate) fn paint(
        &mut self,
        scene: &mut Scene,
        root: Affine,
        lang: Lang,
        r: Rect,
        hot: Option<usize>,
        focus: Option<usize>,
    ) {
        self.0.set_viewport(r.w, r.h);
        self.0.focus = focus.map(Action::Decide);
        self.0.hot = hot.map(Action::Decide);
        self.0.paint(
            scene,
            root * Affine::translate((r.x as f64, r.y as f64)),
            lang,
        );
    }
    pub(crate) fn answer(&self, i: usize) -> bool {
        self.0.request_action(Action::Decide(i)).is_some()
    }
}

#[allow(dead_code)] // Consumed at placement by the window and page.
pub(crate) enum Request {
    Header(Control),
    Chat(ChatRequest),
    Queue(Target),
}

/// Owned by the host for exactly one binding. Desktop gives visibility
/// the current workspace. A page gives it the page's own scope. On a
/// mismatch the owner must return to the list and bind afresh.
pub(crate) struct SmallChatView {
    shell: KoruSmallChat,
    chat: Box<ChatSurface>,
    queue: Box<QueueView>,
    scope: Scope,
    visible: bool,
    engine: TextEngine,
    viewport: (f32, f32),
    requests: VecDeque<Request>,
}

fn instance(button: &Button) -> u64 {
    let mut r = Revision::new();
    r.str(&format!("{:?}", button.key));
    r.finish()
}

// Placed by the desktop window and page overlay in the following rungs.
#[allow(dead_code)]
impl SmallChatView {
    pub(crate) fn new(
        header: Header,
        mut chat: Box<ChatSurface>,
        scope: Scope,
        sessions: Sessions,
    ) -> Self {
        // Owned conversations keep their home. The task of a global Bot
        // starts in the workspace of this visit, as it does in AiChatView.
        chat.set_context_workspace(Some(scope.workspace));
        chat.set_reduced_motion(
            koru_workspace_host::environment::reduced_motion().unwrap_or(false),
        );
        Self {
            shell: KoruSmallChat::new(header),
            chat,
            queue: Box::new(QueueView::new(scope, sessions, Open::default())),
            scope,
            visible: false,
            engine: TextEngine::new(),
            viewport: (0., 0.),
            requests: Default::default(),
        }
    }
    pub(crate) fn into_chat(mut self) -> Box<ChatSurface> {
        self.chat.set_host_keyboard(false);
        self.chat
    }
    pub(crate) fn enable_thread_picker(&mut self, enabled: bool) {
        self.shell.enable_thread_picker(enabled);
    }
    pub(crate) fn set_window_pin(&mut self, pinned: bool) {
        self.shell.set_window_pin(pinned);
    }
    pub(crate) fn set_list_header(&mut self, height: Option<koru_draw::theme::Metric>) {
        self.shell.set_list_header(height);
    }
    pub(crate) fn set_show_rail(&mut self, show: bool) {
        self.shell.set_show_rail(show);
    }
    pub(crate) fn set_context_open(&mut self, open: bool) {
        self.shell.set_context_open(open);
    }
    pub(crate) fn header_tooltip(
        &self,
        x: f32,
        y: f32,
        body: Rect,
    ) -> Option<koru_ui::TooltipContent> {
        let button =
            self.shell.controls().iter().find(|b| {
                b.control != Control::Output && b.rect.contains(x - body.x, y - body.y)
            })?;
        let mut rect = button.rect;
        rect.x += body.x;
        rect.y += body.y;
        let tip =
            koru_ui::TooltipContent::new(instance(button), rect, button.name.clone()).wrapped();
        Some(if button.control == Control::Context {
            tip.with_optional_shortcut(koru_keys::show_hint(
                koru_keys::ShortcutId::ToggleContext,
                koru_keys::Section::Tooltip,
            ))
        } else if button.control == Control::ShowRail {
            tip.with_optional_shortcut(koru_keys::show_hint(
                koru_keys::ShortcutId::ToggleExplore,
                koru_keys::Section::Tooltip,
            ))
        } else {
            tip
        })
    }
    pub(crate) fn draggable_header(&self, x: f32, y: f32) -> bool {
        self.visible
            && self.shell.header_rect().is_some_and(|r| r.contains(x, y))
            && !self.shell.controls().iter().any(|b| b.rect.contains(x, y))
    }
    pub(crate) fn click_header(&mut self, x: f32, y: f32) -> bool {
        let Some(button) = self.shell.hit(x, y) else {
            return false;
        };
        self.header(button.key, true)
    }
    pub(crate) fn thread_anchor(&self) -> (f32, f32) {
        self.shell
            .identity()
            .map_or((0., 0.), |(_, _, r)| (r.x, r.y + r.h))
    }
    pub(crate) fn update(&mut self, header: Header, pill: Option<QueuePill>) {
        self.shell.update(header);
        self.chat.set_review_profile(Some(self.scope.profile));
        self.chat
            .set_queue_pill(if self.shell.on_page() { None } else { pill });
    }
    pub(crate) fn visibility(&mut self, scope: Option<Scope>, visible: bool) -> bool {
        let bound = scope == Some(self.scope);
        let show = visible && bound;
        let changed = show != self.visible;
        self.visible = show;
        if !show {
            self.requests.clear();
            if changed || (!bound && self.shell.showing_card()) {
                self.shell.enter(bound && self.shell.showing_card());
                self.queue.owner = Uuid::new_v4();
                self.queue.reset_controls();
                self.chat.set_host_keyboard(false);
            }
        }
        if show && !self.shell.showing_card() {
            if changed {
                self.arm_receipts(Instant::now());
            }
            return changed;
        }
        self.queue.visibility(scope.filter(|_| bound), show) || changed
    }
    /// A page question (or any explicitly addressed card) stays in its
    /// thread. Desktop's ordinary waiting pill can enter a full pass.
    pub(crate) fn attach(&mut self, thread: ChatId, id: CardId) -> bool {
        if !self.visible || self.chat.shown_chat_id() != Some(thread) {
            return false;
        }
        self.queue.attach(thread.as_uuid(), id);
        self.enter(true);
        true
    }
    fn enter(&mut self, card: bool) {
        self.shell.enter(card);
        self.chat.set_host_keyboard(card);
        self.queue.reset_controls();
        self.queue
            .visibility(Some(self.scope), self.visible && card);
        if !card {
            self.queue.epoch += 1;
            self.queue.opening += 1;
            self.arm_receipts(Instant::now());
        }
    }
    pub(crate) fn insert_result_quote(&mut self, passage: &str) -> bool {
        if self.shell.showing_card() {
            self.enter(false);
        }
        self.shell.release_keyboard();
        self.chat.set_host_keyboard(false);
        self.chat.insert_result_quote(passage)
    }
    fn arm_receipts(&mut self, now: Instant) {
        self.queue.deadline = (self.queue.pending.is_some() || self.queue.copying.is_some())
            .then(|| now + Duration::from_millis(45));
    }
    fn header(&mut self, key: Id, press: bool) -> bool {
        if !self.shell.activate(key, press) {
            return false;
        }
        self.chat.set_host_keyboard(true);
        self.sync();
        true
    }
    fn sync(&mut self) -> bool {
        if !self.visible {
            return false;
        }
        if let Some(c) = self.shell.take_request() {
            if c == Control::Back && self.shell.showing_card() {
                self.enter(false);
            } else {
                self.requests.push_back(Request::Header(c));
            }
            return true;
        }
        if self.shell.showing_card() {
            if let Some(target) = self.queue.take_target() {
                match target {
                    Target::Return => self.enter(false),
                    t => self.requests.push_back(Request::Queue(t)),
                }
                return true;
            }
        } else if !self.shell.on_page()
            && let Some(bot) = self.chat.queue_bot()
            && let Some(request) = self.chat.take_queue_request()
        {
            self.queue
                .open(self.scope, Open::pill(bot.as_uuid(), request));
            self.enter(true);
            return true;
        }
        false
    }
    pub(crate) fn take_request(&mut self) -> Option<Request> {
        self.sync();
        self.requests.pop_front()
    }
    pub(crate) fn showing_card(&self) -> bool {
        self.shell.showing_card()
    }
    pub(crate) fn return_to_chat(&mut self) {
        if self.shell.showing_card() {
            self.enter(false);
        }
    }
    pub(crate) fn resume_card(&mut self) -> bool {
        if !self.visible || self.shell.showing_card() {
            return false;
        }
        self.enter(true);
        true
    }
    pub(crate) fn focus_composer(&mut self) {
        self.shell.release_keyboard();
        self.chat.set_host_keyboard(false);
        self.chat.focus_assignment_composer();
    }
    pub(crate) fn surface(&self) -> &ChatSurface {
        &self.chat
    }
    pub(crate) fn surface_mut(&mut self) -> &mut ChatSurface {
        &mut self.chat
    }
    pub(crate) fn body(&self) -> Option<Rect> {
        self.visible.then(|| self.shell.body()).flatten()
    }
    fn local(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let r = self.body()?;
        r.contains(x, y).then_some((x - r.x, y - r.y))
    }
    /// AccessKit uses these bounds in the host's coordinates. Live chat
    /// controls use the same ChatHost surface and body offset as input.
    pub(crate) fn controls(&self) -> Vec<(u64, String, Rect, bool)> {
        let Some(body) = self.body() else {
            return vec![];
        };
        let mut buttons = self
            .shell
            .controls()
            .iter()
            .map(|b| (instance(b), b.name.clone(), b.rect, true))
            .collect::<Vec<_>>();
        if let Some((key, name, rect)) = self.shell.identity() {
            let mut r = Revision::new();
            r.str(&format!("{key:?}"));
            buttons.insert(1.min(buttons.len()), (r.finish(), name, rect, false));
        }
        if self.shell.showing_card() {
            buttons.extend(
                self.queue
                    .controls()
                    .into_iter()
                    .map(|(id, label, mut r, focus)| {
                        r.x += body.x;
                        r.y += body.y;
                        (id, label, r, focus)
                    }),
            );
        }
        buttons
    }
    pub(crate) fn field_value(&self, id: u64) -> Option<String> {
        if !self.shell.showing_card() {
            return None;
        }
        self.body()?;
        self.queue.field_value(id)
    }
    pub(crate) fn set_value(&mut self, id: u64, text: &str) -> bool {
        self.body().is_some() && self.shell.showing_card() && self.queue.set_value(id, text)
    }
    pub(crate) fn focused_id(&self) -> Option<u64> {
        self.body()?;
        if let Some(c) = self.shell.focused() {
            self.shell
                .controls()
                .iter()
                .find(|b| b.control == c)
                .map(instance)
        } else if self.shell.showing_card() {
            self.queue.focused_id()
        } else {
            None
        }
    }
    pub(crate) fn accessible_action(&mut self, id: u64, action: accesskit::Action) -> bool {
        if self.body().is_none() {
            return false;
        }
        if let Some(b) = self.shell.controls().iter().find(|b| instance(b) == id) {
            return match action {
                accesskit::Action::Click => self.header(b.key, true),
                accesskit::Action::Focus => self.header(b.key, false),
                _ => false,
            };
        }
        let handled = self.shell.showing_card() && self.queue.accessible_action(id, action);
        if handled {
            self.shell.release_keyboard();
            self.sync();
        }
        handled
    }
    pub(crate) fn revise(&self, r: &mut Revision) {
        if let Some((_, text, _)) = self.shell.identity() {
            r.str(&text);
        }
        r.str(self.shell.title()).str(&format!(
            "{:?}/{:?}",
            self.shell.controls(),
            self.shell.focused()
        ));
        if self.shell.showing_card() {
            self.queue.revise(r);
        }
    }
    fn paint(&mut self, scene: &mut Scene, root: Affine, lang: Lang, caret: bool) {
        if !self.visible {
            return;
        }
        let (w, h) = self.viewport;
        self.shell
            .layout(&mut self.engine, Rect::new(0., 0., w, h), lang);
        self.shell.draw(
            scene,
            root,
            &mut self.engine,
            lang,
            &mut self.chat,
            caret,
            |scene, root, r| {
                self.queue.set_viewport(r.w, r.h);
                self.queue.paint(scene, root, lang);
            },
        );
    }
}

impl ChatHost for SmallChatView {
    fn handle_chat_request(&mut self, request: ChatRequest) -> bool {
        if !self.visible || self.shell.showing_card() {
            return false;
        }
        self.requests.push_back(Request::Chat(request));
        true
    }
    fn active_chat(&mut self) -> Option<&mut ChatSurface> {
        (self.visible && !self.shell.showing_card() && self.shell.focused().is_none())
            .then_some(&mut *self.chat)
    }
    fn active_bot(&mut self) -> Option<&mut crate::bots::BotView> {
        None
    }
}

impl View for SmallChatView {
    fn key(
        &mut self,
        ws: &mut WorkspaceDoc,
        key: &Input,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if !self.visible {
            return false;
        }
        let card = self.shell.showing_card();
        if self
            .shell
            .key(key, mods.shift_key(), crate::format::lang().is_rtl())
        {
            self.chat
                .set_host_keyboard(card || self.shell.focused().is_some());
            self.sync();
            return true;
        }
        if self.shell.focused().is_some() {
            return false;
        }
        if matches!(key, Input::Named(NamedKey::Escape)) {
            if card && self.queue.menu.is_none() {
                self.enter(false);
                return true;
            }
            if !card {
                if !self.chat.dismiss_popovers() {
                    self.requests.push_back(Request::Header(Control::Close));
                }
                return true;
            }
        }
        if card {
            self.queue.key(ws, key, text, mods)
        } else {
            self.chat.key(key, text, mods)
        }
    }
    fn set_mods(&mut self, m: ModifiersState) {
        self.chat.set_mods(m);
    }
    fn ime_target(&self) -> Option<ImeTarget> {
        if !self.shell.showing_card() || self.shell.focused().is_some() {
            return None;
        }
        let r = self.body()?;
        let mut target = self.queue.ime_target()?;
        if let Some(rect) = &mut target.cursor_area {
            rect.x += r.x;
            rect.y += r.y;
        }
        Some(target)
    }
    fn ime(&mut self, ws: &mut WorkspaceDoc, target: ImeTargetId, event: &Ime) -> bool {
        self.ime_target().is_some_and(|t| t.id == target) && self.queue.ime(ws, target, event)
    }
    fn mouse_down(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        if !self.visible {
            return false;
        }
        if let Some(b) = self.shell.hit(x, y) {
            return self.header(b.key, true);
        }
        let Some((x, y)) = self.local(x, y) else {
            return false;
        };
        self.shell.release_keyboard();
        if self.shell.showing_card() {
            self.queue.mouse_down(ws, x, y, ctrl)
        } else {
            self.chat.set_host_keyboard(false);
            self.chat.mouse_down(x, y)
        }
    }
    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        let Some(body) = self.body() else {
            return false;
        };
        let hover = self.shell.hover(x, y);
        let (x, y) = (x - body.x, y - body.y);
        let change = if self.shell.showing_card() {
            self.queue.mouse_move(x, y)
        } else {
            self.chat.mouse_move(x, y)
        };
        hover || change
    }
    fn mouse_up(&mut self, ws: &mut WorkspaceDoc) -> bool {
        if !self.visible {
            return false;
        }
        if self.shell.showing_card() {
            self.queue.mouse_up(ws)
        } else {
            self.chat.mouse_up()
        }
    }
    fn mouse_double_click(&mut self, ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        let Some((x, y)) = self.local(x, y) else {
            return false;
        };
        if self.shell.showing_card() {
            self.queue.mouse_double_click(ws, x, y)
        } else {
            self.chat.mouse_double_click(x, y)
        }
    }
    fn context_menu(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32) -> bool {
        let Some((x, y)) = self.local(x, y) else {
            return false;
        };
        if self.shell.showing_card() {
            self.queue.context_menu(ws, x, y)
        } else {
            self.chat.context_menu(x, y)
        }
    }
    fn scroll_by(&mut self, d: MouseScrollDelta) {
        if !self.visible {
            return;
        }
        if self.shell.showing_card() {
            self.queue.scroll_by(d);
        } else {
            self.chat.scroll_by(d);
        }
    }
    fn cursor_icon(&self) -> CursorIcon {
        if self.shell.showing_card() {
            self.queue.cursor_icon()
        } else {
            self.chat.cursor_icon()
        }
    }
    fn set_viewport(&mut self, w: f32, h: f32) {
        if self.viewport != (w, h) {
            self.viewport = (w, h);
            self.shell.invalidate();
        }
    }
    fn set_window_focused(&mut self, focused: bool) {
        self.chat.set_window_focused(focused);
    }
    fn adopt(&mut self, _: &WorkspaceDoc) {}
    fn reseat(&mut self, ws: &WorkspaceDoc) {
        self.queue.reseat(ws);
    }
    fn invalidate(&mut self) {
        self.shell.invalidate();
        self.queue.invalidate();
        self.chat.invalidate();
    }
    fn maintenance_deadline(&self) -> Option<Instant> {
        if !self.visible {
            return None;
        }
        if self.shell.showing_card() {
            self.queue
                .maintenance_deadline()
                .into_iter()
                .chain(self.chat.background_deadline())
                .min()
        } else {
            self.chat
                .maintenance_deadline()
                .into_iter()
                .chain(self.queue.deadline)
                .min()
        }
    }
    fn maintain(&mut self, _: &mut WorkspaceDoc, now: Instant) -> bool {
        if !self.visible {
            return false;
        }
        let changed = if self.shell.showing_card() {
            self.queue.tick(now) | self.chat.drain_in_background(now)
        } else {
            if self.queue.deadline.is_some_and(|deadline| deadline <= now) {
                self.queue.drain_replies();
                self.arm_receipts(now);
            }
            self.chat.maintain(now)
        };
        self.sync() || changed
    }
    fn draw(
        &mut self,
        scene: &mut Scene,
        _: &Workspace,
        _: &ImageCache,
        root: Affine,
        caret: bool,
        _: (f32, f32),
    ) {
        self.paint(scene, root, crate::format::lang(), caret);
    }
}
