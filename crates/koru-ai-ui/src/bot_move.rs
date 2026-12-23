// SPDX-License-Identifier: MPL-2.0
//! Device-local placement events. Never place these in provider context,
//! transcript exports, search or clipboard selections.
use super::*;
use koru_draw::el::{self, FrameCx, Length, TextCache};
use koru_draw::theme::tokens::Space;
use std::sync::Arc;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    TakeControl,
    Browser,
    CopyCode,
    Paste,
    PasteApiKey,
    UseDeepSeek,
    Cancel,
    Retry,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Badge {
    Cloud,
    UpgradeToDesktop,
    DowngradeToLight,
    Local,
    SignIn,
    Checking,
    Reconnecting,
    Disconnected,
    Ready,
    Desktop,
}

#[derive(Clone, PartialEq)]
pub struct Event {
    pub at: i64,
    pub time: String,
    pub title: String,
    pub body: String,
    pub symbol: char,
    pub provider: Option<&'static str>,
    pub card: bool,
    pub success: bool,
    pub primary: Option<Action>,
    pub expires: Option<Instant>,
}

#[derive(Clone, PartialEq)]
pub struct Progress {
    pub badge: Badge,
    pub label: String,
    pub started: Instant,
    pub name: String,
    pub avatar: u8,
}

#[derive(Clone, Default, PartialEq)]
pub struct Presentation {
    pub generation: u64,
    pub events: Vec<Event>,
    pub progress: Option<Progress>,
}

#[derive(Default)]
pub(super) struct State {
    current: Option<Arc<Presentation>>,
    desktop: Option<[u8; 32]>,
    help: Option<(MessageId, Event)>,
    control: Option<([u8; 32], MessageId)>,
    rows: Vec<Row>,
    hits: Vec<(Rect, Action)>,
    focus: Option<usize>,
    action: Option<(u64, Action)>,
    cache: TextCache,
}
struct Row {
    before: Option<MessageId>,
    top: f32,
    height: f32,
    width: f32,
}

impl State {
    pub(super) fn reset_positions(&mut self) {
        for r in &mut self.rows {
            r.top = f32::NAN;
        }
    }
    pub(super) fn locked(&self) -> bool {
        self.progress().is_some()
    }
    fn progress(&self) -> Option<&Progress> {
        self.current.as_ref()?.progress.as_ref()
    }
    pub(super) fn has_events(&self) -> bool {
        self.help.is_some() || self.current.as_ref().is_some_and(|s| !s.events.is_empty())
    }
    pub(super) fn extent(&self) -> f32 {
        self.rows.last().map_or(0., |r| r.top + r.height + CARD_GAP)
    }
    pub(super) fn place(&mut self, before: Option<MessageId>, mut top: f32) -> f32 {
        for row in &mut self.rows {
            if row.before == before || (before.is_none() && row.top.is_nan()) {
                row.top = top;
                top += row.height + CARD_GAP;
            }
        }
        top
    }
    fn fire(&mut self, action: Action) {
        if action == Action::TakeControl {
            if let (Some(desktop), Some((id, _))) = (self.desktop, &self.help) {
                self.control = Some((desktop, *id));
            }
            return;
        }
        if let Some(current) = &self.current {
            self.action = Some((current.generation, action));
        }
    }
    pub(super) fn key(&mut self, key: &Key, mods: ModifiersState) -> bool {
        if !self.locked() && self.focus.is_none() && mods != ModifiersState::SHIFT {
            return false;
        }
        if self.hits.is_empty() {
            return false;
        }
        if matches!(key, Key::Named(NamedKey::Tab))
            && (mods.is_empty() || mods == ModifiersState::SHIFT)
        {
            let n = self.hits.len();
            self.focus = match self.focus {
                None => Some(if mods.is_empty() { 0 } else { n - 1 }),
                Some(i) if mods.is_empty() => (i + 1 < n).then_some(i + 1),
                Some(i) => i.checked_sub(1),
            };
            return true;
        }
        if let Some((_, action)) = self.focus.and_then(|i| self.hits.get(i)).copied()
            && mods.is_empty()
            && matches!(key, Key::Named(NamedKey::Enter | NamedKey::Space))
        {
            self.fire(action);
            return true;
        }
        false
    }
    pub(super) fn press(&mut self, x: f32, y: f32) -> bool {
        self.focus = None;
        if let Some((_, a)) = self.hits.iter().find(|(r, _)| r.contains(x, y)).copied() {
            self.fire(a);
            return true;
        }
        false
    }
}

// This is only a hint to show a manual action. A provider reply can never
// start a viewer, select a destination, or send input on the owner's behalf.
fn browser_needs_help(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let browser = [
        "browser", "the site", "the page", "website", "the tab", "chromium",
    ]
    .iter()
    .any(|s| text.contains(s));
    browser
        && ![
            "no captcha",
            "captcha solved",
            "no longer blocked",
            "no sign-in required",
        ]
        .iter()
        .any(|s| text.contains(s))
        && [
            "http 403",
            "403 forbidden",
            "blocked by network security",
            "access denied",
            "blocked my request",
            "blocked access",
            "verify you are human",
            "verify you're human",
            "captcha",
            "you need to sign in",
            "you need to log in",
            "please sign in",
            "please log in",
            "requires you to sign in",
            "requires a login",
            "sign-in required",
            "login required",
            "take over the browser",
        ]
        .iter()
        .any(|s| text.contains(s))
}

impl ChatSurface {
    /// Invalidate both the visible action and any pending click on a new session.
    pub fn set_bot_desktop(&mut self, desktop: Option<[u8; 32]>) -> bool {
        if self.bot_move.desktop == desktop {
            return false;
        }
        self.bot_move.desktop = desktop;
        self.bot_move.help = None;
        self.bot_move.control = None;
        self.bot_move.hits.clear();
        self.bot_move.focus = None;
        self.messages_dirty = true;
        true
    }

    pub fn take_bot_control(&mut self) -> bool {
        self.bot_move.control.take().is_some_and(|(revision, id)| {
            self.bot_move.desktop == Some(revision)
                && !self.bot_move.locked()
                && self
                    .transcript
                    .as_ref()
                    .and_then(|t| t.messages.last())
                    .is_some_and(|m| m.id == id)
        })
    }

    pub fn set_bot_move(&mut self, next: Option<Arc<Presentation>>) -> bool {
        if matches!((&self.bot_move.current,&next),(Some(a),Some(b)) if Arc::ptr_eq(a,b))
            || self.bot_move.current == next
        {
            return false;
        }
        let attention = next.as_ref().is_some_and(|s| {
            s.progress.is_some() || s.events.last().is_some_and(|e| e.primary.is_some())
        });
        if attention || self.bot_move.locked() {
            self.follow_tail = true;
            self.pending_question_anchor = None;
            self.question_navigation_anchor = None;
            self.conversation_glide.stop();
        }
        self.bot_move.current = next;
        self.bot_move.hits.clear();
        self.bot_move.focus = None;
        self.bot_move.rows.clear();
        self.messages_dirty = true;
        true
    }
    pub fn bot_move_locked(&self) -> bool {
        self.bot_move.locked()
    }
    pub fn take_bot_move_action(&mut self) -> Option<(u64, Action)> {
        self.bot_move.action.take()
    }

    pub(super) fn layout_moves(&mut self, width: f32) {
        let state = &mut self.bot_move;
        state.rows.clear();
        state.help = None;
        if state.desktop.is_some()
            && !state.locked()
            && let Some(message) = self.transcript.as_ref().and_then(|t| t.messages.last())
            && message.role == ChatRole::Assistant
            && message.state == MessageState::Complete
            && state
                .current
                .as_ref()
                .and_then(|p| p.events.last())
                .is_none_or(|event| event.at <= message.created_at.millis())
            && browser_needs_help(&message.markdown)
        {
            state.help = Some((message.id, Event {
                at: i64::MAX, time: String::new(), title: "Help your bot in the browser".into(),
                body: "Take control to check the page or sign in. When you’re done, return here and tell your bot to continue.".into(),
                symbol: icons::DESKTOP, provider: None, card: true, success: false,
                primary: Some(Action::TakeControl), expires: None,
            }));
        }
        let moves = state.current.iter().flat_map(|p| p.events.iter());
        for e in moves.chain(state.help.iter().map(|(_, e)| e)) {
            let w = width.min(if e.card { 496. } else { width });
            let inner = (w - 32.).max(1.);
            let mut height = if e.card { 46. } else { 26. };
            if !e.body.is_empty() {
                height += self
                    .engine
                    .simple_layout_wrapped(&e.body, role::meta(), inner)
                    .height()
                    + 6.;
            }
            if e.primary.is_some() {
                height += ActionButton::H
                    + 12.
                    + if e.primary == Some(Action::UseDeepSeek) {
                        ActionButton::H + 8. + if inner < 350. { 22. } else { 0. }
                    } else if e.copy_code() && inner < 460. {
                        ActionButton::H + 8.
                    } else if inner < 350. && e.expires.is_some() {
                        22.
                    } else {
                        0.
                    };
            }
            let before = self
                .transcript
                .as_ref()
                .filter(|_| e.primary != Some(Action::TakeControl))
                .and_then(|t| {
                    t.messages
                        .iter()
                        .find(|m| m.created_at.millis() > e.at)
                        .map(|m| m.id)
                });
            state.rows.push(Row {
                before,
                top: f32::NAN,
                height,
                width: w,
            });
        }
    }
    pub(super) fn draw_moves(&mut self, canvas: &mut Scene, root: Affine, area: Rect) {
        let state = &mut self.bot_move;
        state.hits.clear();
        let p = theme::p();
        let moves = state.current.iter().flat_map(|p| p.events.iter());
        for (e, r) in moves
            .chain(state.help.iter().map(|(_, e)| e))
            .zip(&state.rows)
        {
            let y = area.y + r.top - self.conversation_scroll;
            if y + r.height < area.y || y > area.y + area.h {
                continue;
            }
            let rect = Rect::new(area.x, y, r.width, r.height);
            let _scope = koru_draw::inspect::scope(
                "BotMoveEvent",
                "container",
                root,
                scene::rect(rect.x, y, r.width, r.height),
                |_| {},
            );
            let pad = if e.card { 16. } else { 0. };
            if e.card {
                let shape = scene::rrect(rect.x + 1., rect.y + 1., rect.w - 2., rect.h - 2., 10.);
                scene::stroke(canvas, root, p.panel_border, theme::BORDER_W, &shape);
            }
            let x = rect.x + pad;
            let w = (rect.w - 2. * pad).max(1.);
            let cy = y + if e.card { 23. } else { 13. };
            let glyph = self.engine.icon_layout(e.symbol, 16.);
            let color = if e.success { p.success } else { p.text_dim };
            if let Some(koru_draw::brand::ProfileMark::Brand(mark)) =
                e.provider.and_then(koru_draw::brand::for_profile)
            {
                scene::draw_brand_icon(canvas, root, Rect::new(x, cy - 9., 18., 18.), p.text, mark);
            } else {
                scene::draw_layout_first_line(
                    canvas,
                    root,
                    &glyph,
                    x,
                    cy - glyph.height() * 0.5,
                    Some(color),
                );
            }
            let time = self.engine.simple_layout(&e.time, role::hint());
            let room = (w - 36. - time.width()).max(1.);
            let style = if matches!(e.primary, Some(Action::UseDeepSeek | Action::PasteApiKey)) {
                role::row().with_weight(koru_draw::theme::FontWeight::Bold)
            } else if e.card {
                role::row().with_weight(koru_draw::theme::FontWeight::SemiBold)
            } else {
                role::meta()
            };
            let title = self.engine.simple_layout_wrapped(&e.title, style, room);
            scene::draw_layout_first_line(
                canvas,
                root,
                &title,
                x + 24.,
                cy - scene::first_line_height(&title) * 0.5,
                Some(if e.card { p.text } else { color }),
            );
            let time_x = if e.card {
                x + w - time.width()
            } else {
                x + 36. + title.width().min(room)
            };
            scene::draw_layout_first_line(
                canvas,
                root,
                &time,
                time_x,
                cy - time.height() * 0.5,
                Some(p.text_dim),
            );
            if !e.body.is_empty() {
                let body = self.engine.simple_layout_wrapped(&e.body, role::meta(), w);
                scene::draw_layout(canvas, root, &body, x, y + 42., Some(p.text_dim));
            }
            if let Some(action) = e.primary {
                let by = y + r.height - 14. - ActionButton::H;
                let local_key = action == Action::UseDeepSeek;
                let stacked = local_key || (e.copy_code() && w < 460.);
                if let Some(end) = e.expires {
                    let left = end.saturating_duration_since(Instant::now()).as_secs();
                    let label = self.engine.simple_layout(
                        &format!("Expires in {}:{:02}", left / 60, left % 60),
                        role::hint(),
                    );
                    scene::draw_layout_first_line(
                        canvas,
                        root,
                        &label,
                        x,
                        if local_key && w < 350. {
                            by - ActionButton::H - 30.
                        } else if stacked {
                            by - ActionButton::H - 2.
                        } else if w < 350. {
                            by - 22.
                        } else {
                            by + 6.
                        },
                        Some(p.text_dim),
                    );
                }
                let cancel = matches!(
                    action,
                    Action::Browser | Action::Paste | Action::PasteApiKey
                );
                let buttons = if local_key {
                    vec![Action::Cancel, Action::PasteApiKey, action]
                } else if e.copy_code() {
                    vec![Action::Cancel, Action::CopyCode, action]
                } else if cancel {
                    vec![Action::Cancel, action]
                } else {
                    vec![action]
                };
                let rows: &[&[Action]] = if local_key {
                    &[&buttons[..2], &buttons[2..]]
                } else if stacked {
                    &[&buttons[..1], &buttons[1..]]
                } else {
                    &[&buttons]
                };
                for (i, buttons) in rows.iter().enumerate() {
                    let by = by - (rows.len() - 1 - i) as f32 * (ActionButton::H + 8.);
                    let mut tree = el::row("Move actions")
                        .gap(Space::S2)
                        .items_center()
                        .child(el::boxed("Space").fill());
                    for a in *buttons {
                        let button = a.button(action);
                        tree = tree.child(
                            el::boxed(a.label())
                                .w(Length::Runtime(
                                    button.width(&mut self.engine),
                                    "Button width",
                                ))
                                .h(Length::Runtime(ActionButton::H, "Button height"))
                                .hit()
                                .focusable()
                                .semantics(el::Role::Button)
                                .name_text(a.label())
                                .action(el::Action::Click),
                        );
                    }
                    let frame = tree.layout(
                        &mut self.engine,
                        &mut state.cache,
                        Rect::new(x, by, w, ActionButton::H),
                        FrameCx::root(),
                    );
                    frame.paint_host(&tree, canvas, root, |node, canvas, root| {
                        if let Some(a) = buttons.iter().find(|a| a.label() == node.name) {
                            let b = node.rect;
                            a.button(action).draw_focused(
                                canvas,
                                root,
                                &mut self.engine,
                                b,
                                b.contains(self.pointer.0, self.pointer.1),
                                state.focus == Some(state.hits.len()),
                            );
                            if b.y + b.h > area.y && b.y < area.y + area.h {
                                state.hits.push((b, *a));
                            }
                        }
                    });
                }
            }
        }
    }
    pub(super) fn draw_move_progress(&mut self, canvas: &mut Scene, root: Affine, composer: Rect) {
        let Some(progress) = self
            .bot_move
            .current
            .as_ref()
            .and_then(|c| c.progress.as_ref())
        else {
            return;
        };
        let p = theme::p();
        let now = Instant::now();
        let w = composer.w;
        let y = composer.y - 54.;
        let x = composer.x;
        let _scope = koru_draw::inspect::scope(
            "BotMoveProgress",
            "container",
            root,
            scene::rect(x, y, w, 48.),
            |_| {},
        );
        let face = Rect::new(x + 2., y + 5., 32., 32.);
        koru_draw::face::Face::new(progress.avatar, &progress.name).draw_in(
            canvas,
            root,
            &mut self.engine,
            face,
            p,
        );
        progress.badge.draw(
            canvas,
            root,
            &mut self.engine,
            face,
            progress.started,
            self.reduced_motion,
        );
        let seconds = progress.started.elapsed().as_secs();
        let time = self.engine.simple_layout(
            &format!("{}:{:02}", seconds / 60, seconds % 60),
            role::hint(),
        );
        let title = self.engine.simple_layout_wrapped(
            &progress.label,
            role::row(),
            (w - 60. - time.width()).max(1.),
        );
        let waiting = progress.badge == Badge::SignIn;
        let ty = y + if waiting { 13. } else { 4. };
        scene::draw_layout_first_line(canvas, root, &title, x + 50., ty, Some(p.text));
        scene::draw_layout_first_line(
            canvas,
            root,
            &time,
            x + w - time.width(),
            ty,
            Some(p.text_dim),
        );
        if !waiting {
            let bar =
                koru_ui::ProgressBar::new(koru_ui::ProgressMode::Indeterminate, progress.started);
            let t = if self.reduced_motion {
                progress.started + Duration::from_millis(500)
            } else {
                now
            };
            bar.draw(
                canvas,
                root,
                Rect::new(x + 50., y + 30., (w - 50.).max(1.), 4.),
                t,
                1.,
            );
        }
    }

    pub(super) fn paint_move_lock(&mut self, canvas: &mut Scene, root: Affine) {
        let r = self.send_button();
        let p = theme::p();
        let x = r.x + r.w * 0.5;
        let y = r.y + r.h * 0.5;
        scene::fill(canvas, root, p.row_selected, &scene::circle(x, y, r.h / 2.));
        scene::stroke(
            canvas,
            root,
            p.text_dim,
            1.4,
            &scene::rrect(x - 3., y - 6., 6., 9., 3.),
        );
        let body = scene::rrect(x - 5., y - 1.5, 10., 7., 1.5);
        scene::fill(canvas, root, p.row_selected, &body);
        scene::stroke(canvas, root, p.text_dim, 1.4, &body);
    }
}

impl Event {
    fn copy_code(&self) -> bool {
        self.primary == Some(Action::Browser)
            && self.provider == Some("codex")
            && self.expires.is_some()
    }
}

impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::Cancel => "Cancel move",
            Self::Browser => "Open browser",
            Self::CopyCode => "Copy code",
            Self::Paste => "Paste",
            Self::PasteApiKey => "Paste API key",
            Self::UseDeepSeek => "Use DeepSeek connection from this device",
            Self::Retry => "Try again",
            Self::TakeControl => "Take control",
        }
    }
    fn button(self, primary: Action) -> ActionButton<'static> {
        ActionButton::new(
            self.label(),
            if self == primary {
                ActionStyle::Primary
            } else {
                ActionStyle::Secondary
            },
            None,
        )
    }
}

impl Badge {
    pub fn draw(
        self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        face: Rect,
        started: Instant,
        reduced: bool,
    ) {
        let p = theme::p();
        let delta = if reduced {
            0.
        } else {
            (started.elapsed().as_secs_f32() * 4.).sin() * 1.6
        };
        let (icon, dy) = match self {
            Self::Local => (icons::DESKTOP, delta),
            Self::Cloud | Self::UpgradeToDesktop | Self::DowngradeToLight => (icons::CLOUD, -delta),
            Self::SignIn => (icons::KEY, 0.),
            Self::Checking | Self::Reconnecting => (icons::ARROWS_CLOCKWISE, 0.),
            Self::Ready | Self::Desktop => (icons::CLOUD, 0.),
            Self::Disconnected => (icons::CLOUD_SLASH, 0.),
        };
        let cx = face.x + face.w - 5.;
        let cy = face.y + face.h - 5. + dy;
        let quiet = matches!(self, Self::Ready | Self::Desktop | Self::Disconnected);
        let radius = if quiet { 7.5 } else { 10. };
        scene::fill(canvas, root, p.bg, &scene::circle(cx, cy, radius));
        if !quiet {
            scene::fill(canvas, root, p.accent, &scene::circle(cx, cy, 8.5));
        }
        let label = engine.icon_layout(icon, if quiet { 11. } else { 12. });
        scene::draw_layout_first_line(
            canvas,
            root,
            &label,
            cx - label.width() / 2.,
            cy - label.height() / 2.,
            Some(if quiet { p.text_dim } else { p.on_accent }),
        );
    }
}
