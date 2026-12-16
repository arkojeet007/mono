// SPDX-License-Identifier: MPL-2.0
//! The viewer's caption also serves as the top-edge overlay in full screen.
use super::rfb::Encoding;
use koru_draw::{
    el::{self, FrameCx, Key, TextCache},
    face::Face,
    geometry::Rect,
    icons, scene,
    text::TextEngine,
    theme::{self, Ink, Line, Metric, Space, Surface, Tagged, roles},
};
use koru_ui::{
    Anchor, Control, Menu, MenuItem, Segmented,
    button::{ActionButton, ActionStyle, Lead},
    caption,
};
use std::borrow::Cow;
use vello::{Scene, kurbo::Affine};

const BAR: Key = Key::surface("bot-computer", "caption");
const AVATAR: Key = Key::surface("bot-computer", "avatar");
const MODES: Key = Key::surface("bot-computer", "modes");
const MORE: Key = Key::surface("bot-computer", "more");
const FULLSCREEN: Key = Key::surface("bot-computer", "fullscreen");
const HEIGHT: Metric = Metric::new("CAPTION_H", theme::CAPTION_H);
const GAP: Tagged<Space> = Tagged::new("CAPTION_GAP", Space::S2);
const FACE: Metric = Metric::new("VIEWER_FACE", 24.);
const FACE_SLOT: Metric = Metric::new("VIEWER_FACE_SLOT", 46.);
const MODE_LABELS: [&str; 2] = ["Watch", "Control"];
const CONTROLS: Metric = Metric::new("CAPTION_CONTROLS_W", theme::CAPTION_BTN * 3.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hit {
    Window(caption::Action),
    Watch,
    Control,
    More,
    Details,
    Encoding(Encoding),
    Fullscreen,
}

enum Detail {
    Compression(Encoding),
    Update(String),
}

impl MenuItem for Detail {
    fn label(&self) -> Cow<'_, str> {
        match self {
            Self::Compression(_) => "Compression".into(),
            Self::Update(info) => Cow::Borrowed(info),
        }
    }

    fn selectable(&self) -> bool {
        false
    }

    fn footer(&self) -> bool {
        matches!(self, Self::Update(_))
    }

    fn controls(&self) -> Vec<Control> {
        let Self::Compression(current) = self else {
            return vec![];
        };
        [("Raw", Encoding::Raw), ("ZRLE", Encoding::Zrle)]
            .into_iter()
            .map(|(label, mode)| Control::Segment {
                label: label.into(),
                selected: mode == *current,
            })
            .collect()
    }
}

#[derive(Default)]
pub(super) struct Header {
    cache: TextCache,
    avatar: Option<u8>,
    bar: Option<Rect>,
    modes: Option<Segmented>,
    more: Option<Rect>,
    menu: Option<Menu<Detail>>,
    viewport: (f32, f32),
    fullscreen: Option<Rect>,
    hot: Option<Hit>,
}

impl Header {
    pub(super) fn new(avatar: Option<u8>) -> Self {
        Self {
            avatar,
            ..Self::default()
        }
    }

    pub(super) fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if let Some(menu) = &self.menu
            && menu.panel(self.viewport).contains(x, y)
        {
            return Some(match menu.control_at(self.viewport, x, y) {
                Some((0, 0)) => Hit::Encoding(Encoding::Raw),
                Some((0, 1)) => Hit::Encoding(Encoding::Zrle),
                _ => Hit::Details,
            });
        }
        if self.more.is_some_and(|r| r.contains(x, y)) {
            return Some(Hit::More);
        }
        if self.fullscreen.is_some_and(|r| r.contains(x, y)) {
            return Some(Hit::Fullscreen);
        }
        if let Some(index) = self.modes.as_ref().and_then(|m| m.segment_at(x, y)) {
            return Some(if index == 0 { Hit::Watch } else { Hit::Control });
        }
        caption::direct_hit(self.bar?, x, y).map(Hit::Window)
    }

    pub(super) fn hover(&mut self, hot: Option<Hit>) -> bool {
        if let Some(menu) = &mut self.menu {
            menu.control_hover = match hot {
                Some(Hit::Encoding(mode)) => Some((0, usize::from(mode == Encoding::Zrle))),
                _ => None,
            };
        }
        std::mem::replace(&mut self.hot, hot) != hot
    }

    pub(super) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub(super) fn close_menu(&mut self) -> bool {
        if self.menu.take().is_none() {
            return false;
        }
        self.hot = None;
        true
    }

    pub(super) fn open_menu(&mut self, engine: &mut TextEngine, encoding: Encoding) {
        let Some(button) = self.more else { return };
        // Reserve room for the largest frame so live updates cannot move
        // the controls under the pointer. Draw replaces this before painting.
        self.menu = Some(Menu::aligned(
            engine,
            (button.x + button.w, HEIGHT.value),
            vec![
                Detail::Compression(encoding),
                Detail::Update("Last update  ZRLE  88888.8 KiB".into()),
            ],
            Anchor::ButtonRight,
        ));
    }

    pub(super) fn hide(&mut self) {
        self.bar = None;
        self.fullscreen = None;
        self.modes = None;
        self.more = None;
        self.menu = None;
        self.hot = None;
    }

    pub(super) fn draw(
        &mut self,
        scene: &mut Scene,
        engine: &mut TextEngine,
        width: f32,
        height: f32,
        maximized: bool,
        overlay: bool,
        controlling: Option<bool>,
        native_title: Option<&str>,
        encoding: Encoding,
        last_update: Option<&str>,
    ) {
        let hinted = overlay
            .then(|| {
                koru_keys::show_hint(
                    koru_keys::ShortcutId::ToggleBotViewerFullscreen,
                    koru_keys::Section::Heading,
                )
                .map(|hint| format!("Exit full screen  {hint}"))
            })
            .flatten();
        let lead = overlay.then_some(Lead {
            glyph: icons::ARROWS_IN_SIMPLE,
            ink: Ink::Primary,
            label: None,
        });
        let more = ActionButton::icon(icons::DOTS_THREE, ActionStyle::Ghost);
        let fullscreen = if overlay {
            ActionButton::new(
                hinted.as_deref().unwrap_or("Exit full screen"),
                ActionStyle::Ghost,
                None,
            )
        } else {
            ActionButton::icon(icons::CORNERS_OUT, ActionStyle::Ghost)
        };
        let slot = |name, key, width, height| {
            el::boxed(name)
                .id(key)
                .w(Metric::new("VIEWER_ACTION_W", width))
                .h(Metric::new("VIEWER_ACTION_H", height))
                .hit()
        };
        let title = native_title.unwrap_or("Bot’s computer");
        let mut tree = el::row("Bot computer caption")
            .id(BAR)
            .bg(Surface::Ground)
            .h(HEIGHT)
            .items_center()
            .child(el::boxed("Bot avatar").id(AVATAR).w(FACE_SLOT).h(HEIGHT))
            .child(
                el::text(title)
                    .role(roles::ROW)
                    .emphasis(true)
                    .fill()
                    .truncate(),
            );
        let mut actions = el::row("Viewer actions")
            .gap(GAP)
            .items_center()
            .pad_end(Space::S2);
        let compact = native_title.is_some() && width < 650.;
        let mode_labels = if compact { ["", ""] } else { MODE_LABELS };
        if controlling.is_some() {
            let mode_width = Segmented::width(engine, &mode_labels)
                + if compact {
                    0.
                } else {
                    2. * (ActionButton::ICON_SIZE + ActionButton::GAP)
                };
            actions = actions.child(slot("Watch or control", MODES, mode_width, Segmented::H));
            if native_title.is_some() {
                actions = actions.child(slot("More", MORE, ActionButton::H, ActionButton::H));
                actions = actions.child(slot(
                    "Full screen",
                    FULLSCREEN,
                    fullscreen.width_led(engine, lead),
                    ActionButton::H,
                ));
            }
        } else {
            actions = actions.child(el::text("Connecting…").role(roles::ROW).ink(Ink::Secondary));
        }
        tree = tree.child(actions);
        if !overlay {
            tree = tree
                .child(el::divider(Line::Divider).h(Metric::new(
                    "CAPTION_RULE",
                    theme::text_metrics::SM.line_height,
                )))
                .child(el::boxed("Window controls").w(CONTROLS));
        }
        let bar = Rect::new(0., 0., width, HEIGHT.value);
        let _panel = overlay.then(|| {
            scene::floating_panel_scope(
                scene,
                Affine::IDENTITY,
                bar.x,
                bar.y,
                bar.w,
                bar.h,
                &scene::Panel::popover(0.),
            )
        });
        let frame = tree.layout(engine, &mut self.cache, bar, FrameCx::root());
        self.bar = (!overlay).then_some(bar);
        self.fullscreen = frame.node(FULLSCREEN).map(|node| node.rect);
        self.modes = frame
            .node(MODES)
            .map(|node| Segmented::layout_in(engine, &mode_labels, node.rect));
        self.more = frame.node(MORE).map(|node| node.rect);
        self.viewport = (width, height);
        frame.paint_with_host(
            &tree,
            scene,
            Affine::IDENTITY,
            engine,
            |node, scene, root, engine| {
                let r = node.rect;
                match node.key {
                    Some(BAR) if !overlay => caption::draw_direct_controls(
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
                    Some(AVATAR) => {
                        let avatar = koru_ai_core::bots::bot_avatar(self.avatar);
                        Face::new(avatar, title.strip_suffix("’s computer").unwrap_or(title)).draw(
                            scene,
                            root,
                            engine,
                            Rect::new(
                                r.x + (r.w - FACE.value) * 0.5,
                                r.y + (r.h - FACE.value) * 0.5,
                                FACE.value,
                                FACE.value,
                            ),
                        );
                    }
                    Some(MORE) => more.draw(
                        scene,
                        root,
                        engine,
                        r,
                        self.hot == Some(Hit::More) || self.menu.is_some(),
                    ),
                    Some(MODES) => {
                        if let (Some(modes), Some(control)) = (&self.modes, controlling) {
                            draw_modes(modes, scene, root, engine, control, self.hot, compact);
                        }
                    }
                    Some(FULLSCREEN) => fullscreen.draw_led(
                        scene,
                        root,
                        engine,
                        r,
                        self.hot == Some(Hit::Fullscreen),
                        false,
                        lead,
                    ),
                    _ => {}
                }
            },
        );
        drop(_panel);
        if let (Some(button), Some(menu)) = (self.more, &mut self.menu) {
            menu.set_anchor((button.x + button.w, HEIGHT.value));
            if let [Detail::Compression(selected), Detail::Update(info)] = menu.items_mut() {
                *selected = encoding;
                let latest = last_update
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Waiting for a screen update");
                if info != latest {
                    latest.clone_into(info);
                }
            }
            menu.draw(
                scene,
                Affine::IDENTITY,
                engine,
                self.viewport,
                &[true, true],
            );
        }
    }
}

// KoruSegmented provides the track, raised Watch state, hover and hit
// geometry. Its default labels are text-only. Add the two icon labels and
// the accent for active input inside the same measured slots.
fn draw_modes(
    modes: &Segmented,
    canvas: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    control: bool,
    hot: Option<Hit>,
    compact: bool,
) {
    let hover = match hot {
        Some(Hit::Watch) if control => Some(0),
        Some(Hit::Control) if !control => Some(1),
        _ => None,
    };
    modes.draw(
        canvas,
        root,
        engine,
        &["", ""],
        (!control).then_some(0),
        hover,
        1.,
    );
    let p = theme::p();
    for (i, &rect) in modes.segments.iter().enumerate() {
        let ink = match (i, control) {
            (1, true) => {
                scene::fill(
                    canvas,
                    root,
                    p.accent,
                    &scene::rrect(rect.x, rect.y, rect.w, rect.h, ActionButton::RADIUS),
                );
                p.on_accent
            }
            (0, false) => p.text,
            _ => p.text_dim,
        };
        let icon = engine.icon_layout([icons::EYE, icons::CURSOR][i], ActionButton::ICON_SIZE);
        if compact {
            scene::draw_layout(
                canvas,
                root,
                &icon,
                rect.x + (rect.w - icon.width()) * 0.5,
                rect.y + (rect.h - icon.height()) * 0.5,
                Some(ink),
            );
            continue;
        }
        let label = engine.simple_layout(MODE_LABELS[i], theme::role::row());
        let x = rect.x + (rect.w - icon.width() - ActionButton::GAP - label.width()) * 0.5;
        scene::draw_layout(
            canvas,
            root,
            &icon,
            x,
            rect.y + (rect.h - icon.height()) * 0.5,
            Some(ink),
        );
        scene::draw_layout(
            canvas,
            root,
            &label,
            x + icon.width() + ActionButton::GAP,
            scene::centre_y_in(&label, rect),
            Some(ink),
        );
    }
}
