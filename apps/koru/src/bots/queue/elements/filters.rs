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
        (self.leading() + width(e, &self.title) + GAP + width(e, &self.count) + PAD).ceil()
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
            scene::fill(scene, root, p.text, &shape);
        }
        if state.hovered {
            scene::fill(scene, root, p.hover_tint, &shape);
        }
        if state.focused && koru_draw::focus::shown() {
            scene::stroke(scene, root, p.focus_ring, theme::BORDER_W * 2., &shape);
        } else if !self.selected {
            scene::stroke(scene, root, p.panel_border, theme::BORDER_W, &shape);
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
        let ink = if self.selected { p.panel_bg } else { p.text };
        let count = engine.simple_layout(&self.count, theme::role::meta());
        let available = at.w - self.leading() - PAD - GAP - count.width();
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
            x(at.w - PAD - count.width(), count.width()),
            scene::centre_y_in(&count, at),
            Some(dim),
        );
        scene.pop_layer();
    }
}

impl Page<'_> {
    pub(super) fn chips(&mut self, count: u64) -> El {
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
        let chips: Vec<_> = v
            .chips
            .iter()
            .filter(|c| c.count != 0 || Some(c.filter) == active)
            .collect();
        let selected = chips.iter().position(|c| Some(c.filter) == active);
        let all_label = if v.root.is_none() {
            QueueAllBots
        } else {
            QueueAll
        };
        let mut choices = vec![(
            None,
            Pill {
                title: t(l, all_label).into(),
                count: number(l, count),
                face: None,
                faces: None,
                selected: active.is_none(),
                rtl: l.is_rtl(),
            },
        )];
        let mut available = self.width - GAP;
        let mut widths = Vec::new();
        let mut shown = 0;
        crate::input_engine::with(|engine| {
            let first = choices[0].1.width(engine).min(if chips.is_empty() {
                available.max(0.)
            } else {
                self.width * 0.48
            });
            widths.push(first);
            available -= first;
            for (i, c) in chips.iter().enumerate() {
                let faces = match c.filter {
                    Filter::Room(id) => self.room_faces(id, 20),
                    _ => None,
                };
                let title = if faces.is_some() {
                    c.label.clone()
                } else {
                    self.chip_label(c)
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
            let budget = self.width - widths[0] - 2. * GAP - more;
            while shown > 0 && widths[1..=shown].iter().map(|w| w + GAP).sum::<f32>() > budget {
                shown -= 1;
            }
            if budget >= 82. {
                shown = shown.max(1);
            }
            if shown > 0
                && let Some(i) = selected
                && i >= shown
            {
                choices.swap(shown, i + 1);
                widths.swap(shown, i + 1);
            }
            if shown > 0 {
                let left = budget - widths[1..shown].iter().sum::<f32>() - shown as f32 * GAP;
                widths[shown] = widths[shown].min(left);
            }
        }
        let mut parts = Vec::new();
        for ((filter, pill), width) in choices.into_iter().zip(widths).take(shown + 1) {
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
        if l.is_rtl() {
            parts.reverse();
        }
        row("Queue filters")
            .gap(Space::S1_5)
            .items_center()
            .children(parts)
    }
}
