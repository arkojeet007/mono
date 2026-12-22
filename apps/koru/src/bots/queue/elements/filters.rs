// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_draw::{scene, theme};
use koru_ui::chip::Chip as FilterChip;

const MARK: f32 = 20.;
const GAP: f32 = 6.;
const PAD: f32 = FilterChip::PAD_X;
const INSET: f32 = 4.;

struct Pill {
    title: String,
    count: String,
    face: Option<u8>,
    faces: Option<koru_chats_ui::inbox::RoomAvatar>,
    selected: bool,
    rtl: bool,
}
impl Pill {
    fn leading(&self) -> f32 {
        if self.face.is_some() || self.faces.is_some() {
            INSET + MARK + GAP
        } else {
            PAD
        }
    }
    fn width(&self, e: &mut TextEngine) -> f32 {
        let width = |e: &mut TextEngine, s: &str| e.simple_layout(s, theme::role::meta()).width();
        (self.leading() + width(e, &self.title) + GAP + width(e, &self.count) + PAD + 12.).ceil()
    }
}
impl Leaf for Pill {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (0., FilterChip::H)
    }
    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        state: ElState,
    ) {
        let p = cx.palette();
        let shape = scene::rrect(at.x, at.y, at.w, at.h, at.h / 2.);
        if self.selected {
            scene::fill(scene, root, p.accent.with_alpha(0.09), &shape);
        }
        if state.hovered {
            scene::fill(scene, root, p.hover_tint, &shape);
        }
        if state.focused && koru_draw::focus::shown() {
            scene::stroke(scene, root, p.focus_ring, theme::BORDER_W * 2., &shape);
        } else {
            scene::stroke(
                scene,
                root,
                if self.selected {
                    p.accent
                } else {
                    p.panel_border
                },
                theme::BORDER_W,
                &shape,
            );
        }
        let x = |offset: f32, w: f32| {
            if self.rtl {
                at.x + at.w - offset - w
            } else {
                at.x + offset
            }
        };
        let slot = Rect::new(x(INSET, MARK), at.y + (at.h - MARK) / 2., MARK, MARK);
        scene.push_clip_layer(vello::peniko::Fill::NonZero, root, &shape);
        if let Some(faces) = &self.faces {
            faces.draw(scene, root, engine, slot, cx);
        } else if let Some(face) = self.face {
            koru_draw::face::Face::new(face, &self.title).draw_in(scene, root, engine, slot, p);
        }
        let ink = if self.selected { p.accent } else { p.text };
        let trailing = if self.selected { PAD + 12. } else { PAD + 6. };
        let count = engine.simple_layout(&self.count, theme::role::meta());
        let available = at.w - self.leading() - trailing - GAP - count.width();
        let words = engine.elided(&self.title, theme::role::meta(), available.max(0.));
        let name = engine.simple_layout(&words, theme::role::meta());
        if name.width() <= available {
            scene::draw_layout_first_line(
                scene,
                root,
                &name,
                x(self.leading(), name.width()),
                scene::centre_y_in(&name, at),
                Some(ink),
            );
        }
        let dim = if self.selected {
            ink.with_alpha(0.76)
        } else {
            p.text_dim
        };
        scene::draw_layout_first_line(
            scene,
            root,
            &count,
            x(at.w - trailing - count.width(), count.width()),
            scene::centre_y_in(&count, at),
            Some(dim),
        );
        if self.selected {
            let close = engine.simple_layout("×", theme::role::ui());
            scene::draw_layout(
                scene,
                root,
                &close,
                x(at.w - 16., close.width()),
                scene::centre_y_in(&close, at),
                Some(ink),
            );
        }
        scene.pop_layer();
    }
}

impl Page<'_> {
    pub(super) fn overflow_choice(&mut self, chip: &Chip) -> El {
        let name = Self::chip_label(self.lang, chip).replace(['\r', '\n'], " ");
        let count = number(self.lang, chip.count);
        let mark = match chip.filter {
            Filter::Room(id) => self.small_avatar(id, true, &name, None),
            Filter::ListedBot(id) | Filter::Bot(id) => {
                self.small_avatar(id, false, &name, chip.avatar)
            }
            Filter::Routine(_) | Filter::Chats(_) => {
                let symbol = if matches!(chip.filter, Filter::Routine(_)) {
                    icons::CLOCK
                } else {
                    icons::CHATS_CIRCLE
                };
                icon(symbol, IconSize::M)
                    .decorative()
                    .ink(Ink::Secondary)
                    .w(quiet::SMALL_FACE)
                    .h(quiet::SMALL_FACE)
            }
        };
        self.nav_action(
            Action::Filter(Some(chip.filter)),
            format!("{name} · {count}"),
            vec![
                mark,
                text(name).role(roles::ROW).truncate().fill(),
                note(count),
            ],
        )
        .gap(Space::S2)
        .pad_x(Space::S2)
        .pad_y(Space::S1)
        .min_h(Metric::new("QUEUE_CHOICE", 32.))
    }

    pub(super) fn chips(&mut self, review: Option<(El, f32)>) -> El {
        let l = self.lang;
        let v = self.view;
        let active = match (v.root, v.filter) {
            (None, Some(Filter::Routine(id))) => v
                .catalog
                .iter()
                .find(|r| r.share.routine == id)
                .map(|r| Filter::ListedBot(r.bot))
                .or(v.filter),
            _ => v.filter,
        };
        let chips: Vec<_> = v.chips.iter().filter(|c| c.count != 0).collect();
        let selected = chips.iter().position(|c| Some(c.filter) == active);
        let mut choices = Vec::new();
        let mut available = self.width + GAP;
        let mut widths = Vec::new();
        let mut shown = 0;
        crate::input_engine::with(|engine| {
            for (i, c) in chips.iter().enumerate() {
                let faces = match c.filter {
                    Filter::Room(id) => self.room_faces(id, 20),
                    _ => None,
                };
                let title = if faces.is_some() {
                    c.label.clone()
                } else {
                    Self::chip_label(self.lang, c)
                };
                let pill = Pill {
                    title: title.replace(['\r', '\n'], " "),
                    count: number(l, c.count),
                    face: c.avatar,
                    faces,
                    selected: Some(c.filter) == active,
                    rtl: l.is_rtl(),
                };
                let width = pill.width(engine).min(178.);
                choices.push((Some(c.filter), pill));
                widths.push(width);
                available -= GAP + width;
                if available >= 0. {
                    shown = i + 1;
                } else if selected.is_none_or(|pos| pos <= i) {
                    break;
                }
            }
        });
        let overflow = shown < chips.len();
        let more = if overflow { 36. } else { 0. };
        if overflow {
            let budget = self.width - GAP - more;
            while shown > 0 && widths[..shown].iter().map(|w| w + GAP).sum::<f32>() > budget {
                shown -= 1;
            }
            if budget >= 82. {
                shown = shown.max(1);
            }
            if shown > 0 {
                if let Some(i) = selected.filter(|&i| i >= shown) {
                    choices.swap(shown - 1, i);
                    widths.swap(shown - 1, i);
                }
                let left =
                    budget - widths[..shown - 1].iter().sum::<f32>() - (shown - 1) as f32 * GAP;
                widths[shown - 1] = widths[shown - 1].min(left);
            }
        }
        let used = widths[..shown].iter().sum::<f32>() + shown as f32 * GAP + more;
        let mut parts = Vec::new();
        for ((filter, pill), width) in choices.into_iter().zip(widths).take(shown) {
            let label = format!("{} · {}", pill.title, pill.count);
            let selected = pill.selected;
            parts.push(
                leaf("Queue filter", pill)
                    .semantic()
                    .id(self.id(Action::Filter(filter)))
                    .w(Length::Runtime(width, "queue filter label"))
                    .hit()
                    .focusable()
                    .action(koru_draw::el::Action::Focus)
                    .action(koru_draw::el::Action::Click)
                    .semantics(Role::Button)
                    .name_text(label)
                    .selected(selected),
            );
        }
        if overflow {
            let label = fill(t(l, QueueMore), &[&number(l, (chips.len() - shown) as u64)]);
            parts.push(
                self.nav_action(Action::Overflow, label, vec![text("…")])
                    .w(Length::Runtime(more, "more filters")),
            );
        }
        parts.push(spacer());
        let mut below = None;
        if let Some((button, width)) = review {
            if used + width + 2. * GAP <= self.width || shown == 0 && !overflow {
                parts.push(button);
            } else {
                below = Some(across(l, "Review selection", vec![spacer(), button]));
            }
        }
        let filters = across(l, "Queue filters", parts).gap(Space::S1_5);
        if let Some(button) = below {
            col("Queue controls")
                .gap(Space::S2)
                .child(filters)
                .child(button)
        } else {
            filters
        }
    }
}
