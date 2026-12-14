// SPDX-License-Identifier: MPL-2.0
//! The viewer uses the same caption controls and mark as other focused Koru windows.
use koru_draw::{
    el::{self, FrameCx, Key, TextCache},
    geometry::Rect,
    icons, scene,
    text::TextEngine,
    theme::{self, Ink, Metric, Space, Surface, Tagged, roles},
};
use koru_ui::{
    button::{ActionButton, ActionStyle},
    caption,
};
use vello::{Scene, kurbo::Affine};

const BAR: Key = Key::surface("bot-computer", "caption");
const MARK: Key = Key::surface("bot-computer", "mark");
const CONTROL: Key = Key::surface("bot-computer", "control");
const FULLSCREEN: Key = Key::surface("bot-computer", "fullscreen");
const END: Key = Key::surface("bot-computer", "end");
const HEIGHT: Metric = Metric::new("CAPTION_H", theme::CAPTION_H);
const GAP: Tagged<Space> = Tagged::new("CAPTION_GAP", Space::S2);
const LOGO: Metric = Metric::new("CAPTION_MARK", 16.);
const CONTROLS: Metric = Metric::new("CAPTION_CONTROLS_W", theme::CAPTION_BTN * 3.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Window(caption::Action),
    Control,
    Fullscreen,
    End,
}

#[derive(Default)]
pub(super) struct Header {
    cache: TextCache,
    bar: Option<Rect>,
    control: Option<Rect>,
    fullscreen: Option<Rect>,
    end: Option<Rect>,
    hot: Option<Hit>,
}

impl Header {
    pub(super) fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        // In full screen the top edge reveals the exit button. Once
        // visible, its entire rectangle remains available for a click.
        if self.fullscreen.is_some_and(|r| r.contains(x, y))
            && (self.bar.is_some() || y < theme::CAPTION_INSET_TOP || self.over_exit())
        {
            return Some(Hit::Fullscreen);
        }
        let bar = self.bar?;
        if self.control.is_some_and(|r| r.contains(x, y)) {
            Some(Hit::Control)
        } else if self.end.is_some_and(|r| r.contains(x, y)) {
            Some(Hit::End)
        } else {
            caption::direct_hit(bar, x, y).map(Hit::Window)
        }
    }

    pub(super) fn hover(&mut self, hot: Option<Hit>) -> bool {
        std::mem::replace(&mut self.hot, hot) != hot
    }

    pub(super) fn over_exit(&self) -> bool {
        self.bar.is_none() && self.hot == Some(Hit::Fullscreen)
    }

    pub(super) fn draw_fullscreen(
        &mut self,
        canvas: &mut Scene,
        engine: &mut TextEngine,
        width: f32,
    ) {
        self.bar = None;
        let exit = ActionButton::new(
            "Exit full screen",
            ActionStyle::Ghost,
            Some(icons::ARROWS_IN_SIMPLE),
        );
        let w = exit.width(engine);
        let r = Rect::new((width - w) * 0.5, 0., w, ActionButton::H);
        self.fullscreen = Some(r);
        if self.over_exit() {
            let _panel = scene::floating_panel_scope(
                canvas,
                Affine::IDENTITY,
                r.x,
                r.y,
                r.w,
                r.h,
                &scene::Panel::popover(ActionButton::RADIUS),
            );
            exit.draw(canvas, Affine::IDENTITY, engine, r, true);
        }
    }

    pub(super) fn draw(
        &mut self,
        scene: &mut Scene,
        engine: &mut TextEngine,
        width: f32,
        maximized: bool,
        controlling: Option<bool>,
        native_title: Option<&str>,
    ) {
        let (state, label, style) = match controlling {
            None => ("Connecting…", "", ActionStyle::Ghost),
            Some(true) => (
                "You have control",
                "Release control",
                ActionStyle::Secondary,
            ),
            Some(false) => ("Watching", "Take control", ActionStyle::Primary),
        };
        let toggle = ActionButton::new(label, style, None);
        let fullscreen = if width >= 780. {
            ActionButton::new("Full screen", ActionStyle::Ghost, Some(icons::CORNERS_OUT))
        } else {
            ActionButton::icon(icons::CORNERS_OUT, ActionStyle::Ghost)
        };
        let end = ActionButton::new("Close viewer", ActionStyle::Ghost, None);
        let slot = |name, key, width| {
            el::boxed(name)
                .id(key)
                .w(Metric::new("VIEWER_ACTION_W", width))
                .h(Metric::new("ACTION_H", ActionButton::H))
                .hit()
        };
        let mut tree = el::row("Bot computer caption")
            .id(BAR)
            .bg(Surface::Ground)
            .h(HEIGHT)
            .gap(GAP)
            .items_center()
            .child(el::boxed("Koru mark").id(MARK).w(HEIGHT).h(HEIGHT))
            .child(
                el::text(native_title.unwrap_or("Bot’s computer"))
                    .role(roles::ROW)
                    .emphasis(true)
                    .fill()
                    .truncate(),
            );
        // Keep the control switch and window buttons available even at minimum width.
        if width >= 780. || controlling.is_none() {
            tree = tree.child(
                el::text(state)
                    .role(roles::ROW)
                    .ink(Ink::Secondary)
                    .truncate(),
            );
        }
        if controlling.is_some() {
            tree = tree.child(slot("Toggle control", CONTROL, toggle.width(engine)));
            if native_title.is_some() {
                tree = tree.child(slot("Full screen", FULLSCREEN, fullscreen.width(engine)));
            }
            if width >= 600. {
                tree = tree.child(slot("Close viewer", END, end.width(engine)));
            }
        }
        let tree = tree.child(el::boxed("Window controls").w(CONTROLS));
        let bar = Rect::new(0., 0., width, HEIGHT.value);
        let frame = tree.layout(engine, &mut self.cache, bar, FrameCx::root());
        self.bar = Some(bar);
        self.fullscreen = frame.node(FULLSCREEN).map(|node| node.rect);
        self.control = frame.node(CONTROL).map(|node| node.rect);
        self.end = frame.node(END).map(|node| node.rect);
        frame.paint_with_host(
            &tree,
            scene,
            Affine::IDENTITY,
            engine,
            |node, scene, root, engine| {
                let r = node.rect;
                match node.key {
                    Some(BAR) => caption::draw_direct_controls(
                        scene,
                        root,
                        engine,
                        r,
                        caption::State {
                            hovered: if let Some(Hit::Window(action)) = self.hot {
                                Some(action)
                            } else {
                                None
                            },
                            maximized,
                            ..Default::default()
                        },
                    ),
                    Some(MARK) => koru_ui::logo::KoruLogo::new(LOGO.value)
                        .tint(theme::p().text)
                        .draw(
                            scene,
                            root,
                            r.x + (r.w - LOGO.value) * 0.5,
                            r.y + (r.h - LOGO.value) * 0.5,
                        ),
                    Some(CONTROL) => {
                        toggle.draw(scene, root, engine, r, self.hot == Some(Hit::Control))
                    }
                    Some(FULLSCREEN) => {
                        fullscreen.draw(scene, root, engine, r, self.hot == Some(Hit::Fullscreen))
                    }
                    Some(END) => end.draw(scene, root, engine, r, self.hot == Some(Hit::End)),
                    _ => {}
                }
            },
        );
    }
}
