// SPDX-License-Identifier: MPL-2.0

//! Unified Cloud Pods Manager tab (`07` + `05`).

pub(crate) mod overlap;
pub(crate) mod state;
mod view;

use koru_ai_core::bots::BotId;
use koru_core::schema::WorkspaceDoc;
use koru_draw::{
    ImageCache,
    el::{Frame, FrameCx, Interaction, Key as Id, TextCache},
    geometry::Rect,
    text::TextEngine,
};
use koru_workspace::Workspace;
use koru_workspace_host::View;
use state::{CloudPodsAction, CloudPodsSnapshot, State};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Instant;
use vello::{Scene, kurbo::Affine};
use winit::{
    event::MouseScrollDelta,
    keyboard::{Key as Input, ModifiersState, NamedKey},
};

const SURFACE: &str = "cloud-pods";
const LIST: Id = Id::surface(SURFACE, "scroll");

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Control {
    AddPod,
    ManageSubscriptions,
    UpgradePod(String),
    SelectPod(String),
    OpenBot(BotId),
    MoveBotLocal(BotId),
    ToggleBotPause { bot: BotId, pause: bool },
}

impl Control {
    pub(super) fn key(&self) -> Id {
        let hash_str = |tag: &str, s: &str| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            tag.hash(&mut h);
            s.hash(&mut h);
            h.finish() as u128
        };
        match self {
            Self::AddPod => Id::surface(SURFACE, "add-pod"),
            Self::ManageSubscriptions => Id::surface(SURFACE, "manage-subscriptions"),
            Self::UpgradePod(id) => Id::model(hash_str("upgrade", id), "cloud-pod-upgrade"),
            Self::SelectPod(id) => Id::model(hash_str("select", id), "cloud-pod-card"),
            Self::OpenBot(bot) => Id::model(bot.as_uuid().as_u128(), "cloud-pod-bot"),
            Self::MoveBotLocal(bot) => Id::model(bot.as_uuid().as_u128(), "cloud-pod-move-local"),
            Self::ToggleBotPause { bot, .. } => {
                Id::model(bot.as_uuid().as_u128(), "cloud-pod-toggle-pause")
            }
        }
    }
}

pub(crate) struct CloudPodsView {
    state: State,
    engine: TextEngine,
    cache: TextCache,
    viewport: (f32, f32),
    frame: Option<Rc<Frame>>,
    controls: Vec<Control>,
    hot: Option<Id>,
    focus: Option<Id>,
    scroll: f32,
}

impl CloudPodsView {
    pub(crate) fn new() -> Self {
        Self {
            state: State::default(),
            engine: TextEngine::new(),
            cache: TextCache::default(),
            viewport: (0., 0.),
            frame: None,
            controls: Vec::new(),
            hot: None,
            focus: None,
            scroll: 0.,
        }
    }

    pub(crate) fn sync(&mut self, snapshot: CloudPodsSnapshot) -> bool {
        if self.state.apply(snapshot) {
            self.frame = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn take_action(&mut self) -> Option<CloudPodsAction> {
        self.state.pending.take()
    }

    #[cfg(test)]
    pub(crate) fn selected_pod_id(&self) -> Option<&str> {
        self.state.selected_pod.as_deref()
    }

    fn interaction(&self) -> Interaction {
        Interaction {
            hot: self.hot,
            pressed: None,
            focused: self.focus,
        }
    }

    fn activate(&mut self, key: Id) -> bool {
        let Some(control) = self.controls.iter().find(|c| c.key() == key).cloned() else {
            return false;
        };
        match control {
            Control::SelectPod(id) => {
                let changed = self.state.select_pod(id);
                if changed {
                    self.frame = None;
                }
                changed
            }
            Control::AddPod => {
                self.state.pending = Some(CloudPodsAction::AddPod);
                true
            }
            Control::ManageSubscriptions => {
                self.state.pending = Some(CloudPodsAction::ManageSubscriptions);
                true
            }
            Control::UpgradePod(id) => {
                self.state.pending = Some(CloudPodsAction::UpgradePod(id));
                true
            }
            Control::OpenBot(bot) => {
                self.state.pending = Some(CloudPodsAction::OpenBot(bot));
                true
            }
            Control::MoveBotLocal(bot) => {
                self.state.pending = Some(CloudPodsAction::MoveBotLocal(bot));
                true
            }
            Control::ToggleBotPause { bot, pause } => {
                self.state.pending = Some(CloudPodsAction::ToggleBotPause { bot, pause });
                true
            }
        }
    }

    fn layout_frame(&mut self) -> (koru_draw::el::El, Rc<Frame>) {
        let lang = crate::format::lang();
        let interaction = self.interaction();
        let (tree, controls) = view::build(
            &self.state,
            &mut self.engine,
            lang,
            self.viewport.0,
            self.scroll,
            interaction,
        );
        let frame = Rc::new(tree.layout(
            &mut self.engine,
            &mut self.cache,
            Rect::new(0., 0., self.viewport.0.max(1.), self.viewport.1.max(1.)),
            FrameCx::root().with_interaction(interaction),
        ));
        if let Some((_, clamped)) = frame.node(LIST).and_then(|n| n.scroll) {
            self.scroll = clamped;
        }
        self.controls = controls;
        self.frame = Some(Rc::clone(&frame));
        (tree, frame)
    }
}

impl View for CloudPodsView {
    fn set_viewport(&mut self, width: f32, height: f32) {
        if (self.viewport.0 - width).abs() > 0.5 || (self.viewport.1 - height).abs() > 0.5 {
            self.viewport = (width, height);
            self.frame = None;
        }
    }

    fn invalidate(&mut self) {
        self.cache.clear();
        self.frame = None;
    }

    fn adopt(&mut self, _doc: &WorkspaceDoc) {}

    fn reseat(&mut self, _doc: &WorkspaceDoc) {
        self.frame = None;
    }

    fn draw(
        &mut self,
        scene: &mut Scene,
        _ws: &Workspace,
        _images: &ImageCache,
        root: Affine,
        _caret_on: bool,
        _pointer: (f32, f32),
    ) {
        let (tree, frame) = self.layout_frame();
        frame.paint(&tree, scene, root, &mut self.engine);
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self.frame.is_none() {
            let _ = self.layout_frame();
        }
        let next = self.frame.as_ref().and_then(|f| f.hit_at(x, y));
        if next != self.hot {
            self.hot = next;
            return true;
        }
        false
    }

    fn mouse_down(&mut self, _doc: &mut WorkspaceDoc, x: f32, y: f32, _ctrl: bool) -> bool {
        if self.frame.is_none() {
            let _ = self.layout_frame();
        }
        let Some(hit) = self.frame.as_ref().and_then(|f| f.hit_at(x, y)) else {
            return false;
        };
        self.focus = Some(hit);
        self.activate(hit)
    }

    fn mouse_up(&mut self, _doc: &mut WorkspaceDoc) -> bool {
        false
    }

    fn mouse_double_click(&mut self, _doc: &WorkspaceDoc, _x: f32, _y: f32) -> bool {
        false
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => y * 48.0,
            MouseScrollDelta::PixelDelta(pos) => pos.y as f32,
        };
        if dy == 0.0 {
            return;
        }
        let prev = self.scroll;
        self.scroll = (self.scroll - dy).max(0.0);
        if (self.scroll - prev).abs() > 0.1 {
            self.frame = None;
        }
    }

    fn key(
        &mut self,
        _doc: &mut WorkspaceDoc,
        key: &Input,
        _text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if self.controls.is_empty() {
            let _ = self.layout_frame();
        }
        if self.controls.is_empty() {
            return false;
        }
        match key {
            Input::Named(NamedKey::Tab) => {
                let current = self
                    .focus
                    .and_then(|f| self.controls.iter().position(|c| c.key() == f));
                let next = match (current, mods.shift_key()) {
                    (None, false) => 0,
                    (None, true) => self.controls.len() - 1,
                    (Some(i), false) => (i + 1) % self.controls.len(),
                    (Some(i), true) => (i + self.controls.len() - 1) % self.controls.len(),
                };
                self.focus = Some(self.controls[next].key());
                true
            }
            Input::Named(NamedKey::Enter | NamedKey::Space) => {
                self.focus.is_some_and(|key| self.activate(key))
            }
            Input::Named(NamedKey::Escape) => self.focus.take().is_some(),
            _ => false,
        }
    }

    fn maintain(&mut self, _doc: &mut WorkspaceDoc, _now: Instant) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koru_agent_wire::BotPod;

    #[test]
    fn cloud_pods_view_renders_empty_state_and_three_column_layout_with_actions() {
        let mut view = CloudPodsView::new();
        view.set_viewport(1200., 700.);
        let _ = view.layout_frame();
        // Empty state still exposes Add Pod.
        assert!(view.activate(Control::AddPod.key()));
        assert_eq!(view.take_action(), Some(CloudPodsAction::AddPod));

        let bot_a = BotId::mint();
        let pod_a = BotPod {
            id: "11111111-1111-4111-8111-111111111111".into(),
            bots: vec![bot_a.as_uuid().to_string()],
            status: "online".into(),
            name: "Pod A".into(),
            region: "us".into(),
            desktop: true,
            hosted_count: Some(12),
            hosted_limit: Some(30),
            active_limit: Some(3),
            active_now: Some(3),
            queued_now: Some(2),
            desktop_count: Some(1),
            desktop_limit: Some(3),
            disk_gb: Some(6),
            disk_free_mb: Some(3174),
        };
        let pod_b = BotPod {
            id: "22222222-2222-4222-8222-222222222222".into(),
            bots: vec![],
            status: "online".into(),
            name: "Pod B".into(),
            region: "us".into(),
            desktop: true,
            hosted_count: Some(0),
            hosted_limit: Some(30),
            active_limit: Some(3),
            active_now: Some(0),
            queued_now: Some(0),
            desktop_count: Some(0),
            desktop_limit: Some(3),
            disk_gb: Some(6),
            disk_free_mb: Some(5529),
        };
        assert!(view.sync(CloudPodsSnapshot {
            pods: vec![pod_a.clone(), pod_b.clone()],
            bots: vec![state::HostedBotRow {
                id: bot_a,
                name: "Claudio".into(),
                avatar: 1,
                pod_id: pod_a.id.clone(),
                light: true,
                state: state::BotLiveState::Working,
                enabled_routines: 2,
            }],
            overlaps: Default::default(),
            loading: false,
            can_subscribe: true,
            can_manage_subscriptions: true,
        }));
        assert_eq!(view.selected_pod_id(), Some(pod_a.id.as_str()));
        let _ = view.layout_frame();
        assert!(view.activate(Control::MoveBotLocal(bot_a).key()));
        assert_eq!(
            view.take_action(),
            Some(CloudPodsAction::MoveBotLocal(bot_a))
        );
        assert!(
            view.activate(
                Control::ToggleBotPause {
                    bot: bot_a,
                    pause: true
                }
                .key()
            )
        );
        assert_eq!(
            view.take_action(),
            Some(CloudPodsAction::ToggleBotPause {
                bot: bot_a,
                pause: true,
            })
        );
        assert!(view.activate(Control::SelectPod(pod_b.id.clone()).key()));
        assert_eq!(view.selected_pod_id(), Some(pod_b.id.as_str()));
    }
}
