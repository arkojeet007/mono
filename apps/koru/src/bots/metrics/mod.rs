// SPDX-License-Identifier: MPL-2.0
//! One transient tab. Only the focused, visible tab owns a polling deadline.
mod accounts;
mod layout;
mod state;
#[cfg(test)]
mod tests;
mod view;
use super::roster::RosterBot;
use koru_ai_core::{ChatId, WorkspaceId, bots::*};
use koru_core::schema::WorkspaceDoc;
use koru_delegate_core::ScheduleId;
use koru_draw::{
    ImageCache,
    el::{Frame, FrameCx, Interaction, Key as Id, TextCache},
    geometry::Rect,
    text::TextEngine,
};
use koru_i18n::Key;
use koru_workspace::Workspace;
use koru_workspace_host::View;
use std::rc::Rc;
use std::time::{Duration, Instant};
use uuid::Uuid;
use vello::{Scene, kurbo::Affine};
use winit::{
    event::MouseScrollDelta,
    keyboard::{Key as Input, ModifiersState, NamedKey},
};

const LIST: Id = Id::surface("metrics", "scroll");
const RANGE: Id = Id::surface("metrics", "range");
const RANGES: [MetricsRange; 4] = [
    MetricsRange::Day,
    MetricsRange::Week,
    MetricsRange::Month,
    MetricsRange::AllTime,
];
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Action {
    Tools(usize),
    ToolService(u64),
    Account(usize, Option<u64>),
    Range,
    Clear,
    Refresh,
    Bot(BotId),
    Routine(BotId, ScheduleId, ChatId),
    MoreRoutines,
    PreviousRoutines,
    More,
    Previous,
    Sort(MetricsSort),
}
impl Action {
    fn id(self) -> Id {
        Id::surface(
            "metrics",
            match self {
                Self::Tools(i) => return Id::model(i as u128, "tool"),
                Self::ToolService(key) => return Id::model(key.into(), "tool-provider"),
                Self::Range => return RANGE,
                Self::Account(i, key) => {
                    return Id::model(
                        ((i as u128) << 64) | key.unwrap_or_default() as u128,
                        "account-choice",
                    );
                }
                Self::Clear => "clear",
                Self::Refresh => "refresh",
                Self::Routine(_, id, _) => {
                    return Id::model(id.as_uuid().as_u128(), "routine-metrics");
                }
                Self::MoreRoutines => "next-routines",
                Self::PreviousRoutines => "previous-routines",
                Self::More => "next",
                Self::Previous => "previous",
                Self::Bot(b) => return Id::model(b.as_uuid().as_u128(), "bot-metrics"),
                Self::Sort(k) => match k {
                    MetricsSort::Name => "name",
                    MetricsSort::Tokens => "tokens",
                    MetricsSort::Turns => "turns",
                    MetricsSort::ActiveTime => "active",
                    MetricsSort::Pages => "pages",
                },
            },
        )
    }
}

pub(crate) struct MetricsView {
    state: state::State,
    engine: TextEngine,
    cache: TextCache,
    viewport: (f32, f32),
    frame: Option<Rc<Frame>>,
    layouts: [Option<layout::Cached>; RANGES.len()],
    scrolls: [f32; RANGES.len()],
    actions: Vec<Action>,
    segments: Vec<Rect>,
    focus: Option<Action>,
    hot: Option<Action>,
    scroll: f32,
    drag: Option<f32>,
}

impl MetricsView {
    fn instance(&self, id: Id) -> u64 {
        let mut r = koru_workspace_host::accessibility::Revision::new();
        r.uuid(self.state.workspace.as_uuid()).str(&format!(
            "{:?}/{:?}/{id:?}",
            self.state.scope, self.state.range
        ));
        r.finish()
    }
    pub(crate) fn controls(&self) -> Vec<(u64, String, Rect, bool)> {
        let mut result = vec![];
        if let Some(frame) = &self.frame {
            for n in &frame.nodes {
                if let (Some(id), Some(koru_draw::el::Name::Text(label))) = (n.key, &n.label) {
                    result.push((self.instance(id), label.clone(), n.rect, n.focusable));
                }
            }
        }
        result
    }
    pub(crate) fn focused_id(&self) -> Option<u64> {
        self.focus.map(|a| self.instance(a.id()))
    }
    pub(crate) fn accessible_action(&mut self, id: u64, action: accesskit::Action) -> bool {
        let Some(a) = self
            .actions
            .iter()
            .copied()
            .find(|a| self.instance(a.id()) == id)
        else {
            return false;
        };
        match action {
            accesskit::Action::Click => self.activate(a),
            accesskit::Action::Focus => {
                self.focus = Some(a);
                if let Some((_, offset)) = self.frame.as_ref().and_then(|f| f.reveal(a.id())) {
                    self.scroll = offset;
                }
                true
            }
            _ => false,
        }
    }
    pub(crate) fn revise(&self, r: &mut koru_workspace_host::accessibility::Revision) {
        r.str(&format!(
            "{:?}/{:?}/{:?}/{:?}/{:?}/{:?}/{:?}",
            self.state.range,
            self.state.expanded,
            self.state.selected,
            self.focus,
            self.state.notice,
            self.scroll,
            self.state
                .preview
                .as_ref()
                .map(|p| p.updated)
                .or_else(|| self.state.data.as_ref().map(|d| d.updated))
        ));
    }
    pub fn new(ws: WorkspaceId, scope: MetricsScope) -> Self {
        Self {
            state: state::State::new(ws, scope),
            engine: TextEngine::new(),
            cache: TextCache::default(),
            viewport: (0., 0.),
            frame: None,
            layouts: Default::default(),
            scrolls: Default::default(),
            actions: vec![],
            segments: vec![],
            focus: None,
            hot: None,
            scroll: 0.,
            drag: None,
        }
    }
    fn reset(&mut self) {
        self.state.clear();
        self.cache.clear();
        self.layouts = Default::default();
        self.scrolls = Default::default();
        self.detach();
        self.scroll = 0.;
    }
    fn detach(&mut self) {
        self.segments.clear();
        self.drag = None;
        self.frame = None;
        self.actions.clear();
        self.hot = None;
        self.focus = None;
    }
    #[cfg(any(test, all(windows, feature = "cloud-bot-preview")))]
    pub(crate) fn set_cloud_bots(&mut self, bots: impl Iterator<Item = Uuid> + Clone) -> bool {
        if self.state.cloud_bots.iter().copied().eq(bots.clone()) {
            return false;
        }
        // Placement changes independently of the usage snapshot. Keep range,
        // sort and scroll, but rebuild the row and its accessible name.
        self.state.cloud_bots = bots.collect();
        self.layouts = Default::default();
        self.frame = None;
        true
    }
    pub fn open(&mut self, ws: WorkspaceId, scope: MetricsScope) {
        if self.state.workspace == ws && self.state.scope == scope && self.state.notice.is_none() {
            return;
        }
        self.state.workspace = ws;
        self.state.scope = scope;
        self.reset();
    }
    pub fn visibility(&mut self, ws: Option<WorkspaceId>, focused: bool) -> bool {
        let visible = focused && ws.is_some();
        if ws.is_none() {
            if !self.state.visible && !self.state.has_cache() {
                return false;
            }
            self.reset();
        } else if let Some(ws) = ws.filter(|w| *w != self.state.workspace) {
            self.open(ws, MetricsScope::Workspace);
        } else if visible == self.state.visible {
            return false;
        } else if visible {
            self.state.select(self.state.range);
        } else {
            self.state.suspend();
            self.detach();
        }
        self.state.visible = visible;
        if visible && self.state.has_cache() && self.state.data.is_none() {
            self.state.start(None);
        }
        true
    }
    pub fn take_target(&mut self) -> Option<(RosterBot, Option<ChatId>)> {
        self.state.target.take()
    }
    fn activate(&mut self, a: Action) -> bool {
        match a {
            Action::Tools(i) => {
                let expanded = &mut self.state.expanded;
                expanded.category = (expanded.category != Some(i)).then_some(i);
                expanded.services.clear();
                self.focus = Some(a);
            }
            Action::ToolService(key) => {
                let services = &mut self.state.expanded.services;
                if !services.remove(&key) {
                    services.insert(key);
                }
                self.focus = Some(a);
            }
            Action::Account(i, key) => {
                self.state.selected[i] = key;
                self.focus = Some(a);
            }
            Action::Refresh => self.reset(),
            Action::Clear => self.open(self.state.workspace, MetricsScope::Workspace),
            Action::Range => return self.range(1),
            Action::Bot(_) | Action::Routine(..) => self.state.start(Some(a)),
            Action::MoreRoutines => {
                let Some(cursor) = self
                    .state
                    .data
                    .as_ref()
                    .and_then(|d| d.routines.as_ref()?.next.clone())
                else {
                    return false;
                };
                self.state
                    .routine_previous
                    .push(self.state.routine_cursor.replace(cursor));
                self.state.start(None);
            }
            Action::PreviousRoutines => {
                let Some(cursor) = self.state.routine_previous.pop() else {
                    return false;
                };
                self.state.routine_cursor = cursor;
                self.state.start(None);
            }
            Action::Sort(sort) => {
                self.state.descending = self.state.sort != sort || !self.state.descending;
                self.state.sort = sort;
                self.state.cursor = None;
                self.state.previous.clear();
                self.state.start(None);
            }
            Action::More => {
                let Some(cursor) = self.state.data.as_ref().and_then(|d| d.bots.next.clone())
                else {
                    return false;
                };
                self.state.previous.push(self.state.cursor.replace(cursor));
                self.state.start(None);
            }
            Action::Previous => {
                let Some(cursor) = self.state.previous.pop() else {
                    return false;
                };
                self.state.cursor = cursor;
                self.state.start(None);
            }
        }
        true
    }
    fn range(&mut self, delta: i32) -> bool {
        let i = RANGES
            .iter()
            .position(|r| *r == self.state.range)
            .unwrap_or_default();
        self.select_period(RANGES[(i as i32 + delta).rem_euclid(4) as usize]);
        self.focus = Some(Action::Range);
        true
    }
    fn select_period(&mut self, range: MetricsRange) {
        if range == self.state.range {
            return;
        }
        self.scrolls[self.state.index()] = self.scroll;
        self.state.select(range);
        let over_range = self.hot == Some(Action::Range);
        self.detach();
        if over_range {
            self.hot = Some(Action::Range);
        }
        self.scroll = self.scrolls[self.state.index()];
    }
    fn hit(&self, x: f32, y: f32) -> Option<Action> {
        let id = self.frame.as_ref()?.hit_at(x, y)?;
        self.actions.iter().copied().find(|a| a.id() == id)
    }
}
impl View for MetricsView {
    fn key(
        &mut self,
        _: &mut WorkspaceDoc,
        key: &Input,
        _: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if self.focus == Some(Action::Range)
            && matches!(
                key,
                Input::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)
            )
        {
            return self.range(
                if matches!(key, Input::Named(NamedKey::ArrowLeft))
                    != crate::format::lang().is_rtl()
                {
                    -1
                } else {
                    1
                },
            );
        }
        match key {
            Input::Named(NamedKey::Tab | NamedKey::ArrowDown | NamedKey::ArrowUp)
                if !self.actions.is_empty() =>
            {
                let back = mods.shift_key() || matches!(key, Input::Named(NamedKey::ArrowUp));
                let n = self.actions.len();
                let i = self
                    .actions
                    .iter()
                    .position(|a| Some(*a) == self.focus)
                    .map_or(if back { n - 1 } else { 0 }, |i| {
                        if back { (i + n - 1) % n } else { (i + 1) % n }
                    });
                let a = self.actions[i];
                self.focus = Some(a);
                if let Some((_, v)) = self.frame.as_ref().and_then(|f| f.reveal(a.id())) {
                    self.scroll = v.max(0.);
                }
                true
            }
            Input::Named(NamedKey::Enter | NamedKey::Space) => self
                .focus
                .is_some_and(|a| self.actions.contains(&a) && self.activate(a)),
            Input::Named(NamedKey::Home) => {
                self.scroll = 0.;
                true
            }
            Input::Named(NamedKey::End) => {
                self.scroll = f32::MAX;
                true
            }
            Input::Named(NamedKey::PageUp | NamedKey::PageDown) => {
                self.scroll = (self.scroll
                    + if matches!(key, Input::Named(NamedKey::PageUp)) {
                        -self.viewport.1
                    } else {
                        self.viewport.1
                    })
                .max(0.);
                true
            }
            _ => false,
        }
    }
    fn mouse_down(&mut self, _: &mut WorkspaceDoc, x: f32, y: f32, _: bool) -> bool {
        if let Some(g) = self.frame.as_ref().and_then(|f| f.scrollbar(LIST))
            && g.on_thumb(x, y)
        {
            self.drag = Some(y - g.thumb_top);
            return true;
        }
        let Some(a) = self.hit(x, y) else {
            return false;
        };
        if a == Action::Range {
            if let Some(i) = self.segments.iter().position(|r| r.contains(x, y)) {
                self.select_period(
                    RANGES[if crate::format::lang().is_rtl() {
                        3 - i
                    } else {
                        i
                    }],
                );
            }
            return true;
        }
        self.activate(a)
    }
    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        if let Some(grab) = self.drag
            && let Some(v) = self
                .frame
                .as_ref()
                .and_then(|f| f.drag_offset(LIST, y, grab))
        {
            self.scroll = v;
            return true;
        }
        let hot = self.hit(x, y);
        let changed = self.hot != hot;
        self.hot = hot;
        changed
    }
    fn mouse_up(&mut self, _: &mut WorkspaceDoc) -> bool {
        self.drag.take().is_some()
    }
    fn mouse_double_click(&mut self, _: &WorkspaceDoc, _: f32, _: f32) -> bool {
        false
    }
    fn scroll_by(&mut self, d: MouseScrollDelta) {
        self.scroll = (self.scroll
            - match d {
                MouseScrollDelta::LineDelta(_, y) => {
                    y * koru_draw::theme::role::ui().metrics.line_height * 3.
                }
                MouseScrollDelta::PixelDelta(p) => p.y as f32,
            })
        .max(0.);
    }
    fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = (w, h);
    }
    fn adopt(&mut self, _: &WorkspaceDoc) {}
    fn reseat(&mut self, _: &WorkspaceDoc) {
        self.reset();
    }
    fn invalidate(&mut self) {
        self.cache.clear();
        self.layouts = Default::default();
        self.frame = None;
    }
    fn maintenance_deadline(&self) -> Option<Instant> {
        self.state.deadline()
    }
    fn maintain(&mut self, _: &mut WorkspaceDoc, now: Instant) -> bool {
        let changed = self.state.tick(now);
        if changed {
            self.frame = None;
            self.actions.clear();
            if self.state.notice.is_some() {
                self.focus = None;
                self.layouts = Default::default();
                self.scrolls = Default::default();
                self.scroll = 0.;
                self.cache.clear();
            }
        }
        changed
    }
    fn draw(
        &mut self,
        scene: &mut Scene,
        _: &Workspace,
        _: &ImageCache,
        root: Affine,
        _: bool,
        _: (f32, f32),
    ) {
        self.paint_report(scene, root, crate::format::lang());
    }
}
