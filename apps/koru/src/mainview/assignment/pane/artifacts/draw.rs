// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_draw::{
    el::{FrameCx, Key as Id, Length, Role, col, icon, row, text},
    icons, scene,
    text::TextEngine,
    theme::{IconSize, Ink, Profile, Space, Surface, roles},
};
use vello::{Scene, kurbo::Affine};
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

const PAD: f32 = Space::S2_5.px(Profile::Desktop);
const ROW: f32 = 52.;
const HEADING: f32 = 26.;
const WIDTH: f32 = 344.;
const MENU_ROWS: usize = 8;

impl List {
    fn count(&self) -> usize {
        self.items.len()
            + usize::from(
                self.next.is_some()
                    || self.error.is_some()
                    || self.pending()
                    || self.items.is_empty(),
            )
    }

    fn row(&self, index: usize) -> Option<Row> {
        if index < self.items.len() {
            Some(Row::Item(index))
        } else if self.error.is_some() {
            Some(Row::Retry)
        } else if self.next.is_some() && !self.pending() {
            Some(Row::More)
        } else {
            None
        }
    }

    pub(super) fn popup_area(&self, anchor: Rect, viewport: (f32, f32), rtl: bool) -> Rect {
        let (w, h) = viewport;
        let width = WIDTH.min(w.max(0.));
        let height =
            ((self.count().min(MENU_ROWS) + 1) as f32 * ROW + HEADING + 2. * PAD).min(h.max(0.));
        let x = if rtl {
            anchor.x + anchor.w - width
        } else {
            anchor.x
        };
        let below = anchor.y + anchor.h;
        let y = if below + height <= h || anchor.y < height {
            below
        } else {
            anchor.y - height
        };
        Rect::new(
            x.clamp(0., (w - width).max(0.)),
            y.clamp(0., (h - height).max(0.)),
            width,
            height,
        )
    }

    pub(in crate::mainview::assignment::pane) fn draw(
        &mut self,
        engine: &mut TextEngine,
        canvas: &mut Scene,
        root: Affine,
        area: Rect,
        titles: &HashMap<String, String>,
    ) {
        let lang = crate::format::lang();
        let rtl = lang.is_rtl();
        let popup = self.bot.is_some();
        self.area = Some(area);
        self.hits.clear();
        let heading = popup && area.h >= 2. * PAD + 2. * ROW + HEADING;
        let slots = ((area.h - 2. * PAD - if heading { HEADING } else { 0. }) / ROW)
            .floor()
            .max(0.) as usize;
        if slots == 0 {
            return;
        }
        self.visible = slots.saturating_sub(usize::from(popup));
        self.offset = self
            .offset
            .min(self.count().saturating_sub(self.visible.max(1)));
        let _scope = koru_draw::inspect::scope(
            "Thread artifacts",
            "column",
            root,
            scene::rect(area.x, area.y, area.w, area.h),
            |r| {
                r.property("padding", PAD, "Space::S2_5");
            },
        );
        if popup {
            scene::floating_panel(
                canvas,
                root,
                area.x,
                area.y,
                area.w,
                area.h,
                &scene::Panel::popover(PAD),
            );
        }
        let mut tree = col("Artifact choices").pad(Space::S2_5);
        let mut rows = Vec::new();
        let mut avatar_key = None;
        let thread = self.bot.as_ref().map(|_| (Some(Row::Thread), 0));
        for (at, (action, index)) in thread
            .into_iter()
            .chain(
                (self.offset..self.count())
                    .take(self.visible)
                    .map(|i| (self.row(i), i)),
            )
            .enumerate()
        {
            if heading && at == 1 {
                let count = if self.next.is_none() && !self.items.is_empty() {
                    self.items.len() as u64
                } else {
                    self.total
                };
                let title =
                    fill(t(lang, Key::AssignLinkedArtifacts), &[&count.to_string()]).to_uppercase();
                tree = tree.child(
                    row("Linked artifacts")
                        .pad_x(Space::S2)
                        .items_center()
                        .h(Length::Runtime(HEADING, "section heading"))
                        .child(text(title).role(roles::META).ink(Ink::Secondary).truncate()),
                );
            }
            let (label, glyph) = match action {
                Some(Row::Thread) => (
                    fill(
                        t(lang, Key::AssignmentArtifactThread),
                        &[self.bot.as_deref().unwrap_or_default()],
                    ),
                    icons::ROBOT,
                ),
                Some(Row::Item(i)) => {
                    let item = &self.items[i];
                    (
                        title(item, titles, lang),
                        match item.kind {
                            ArtifactKind::Document => icons::DOCUMENT,
                            ArtifactKind::Image => icons::IMAGE,
                            ArtifactKind::File => icons::FILE,
                        },
                    )
                }
                Some(Row::Retry) => (
                    format!(
                        "{} · {}",
                        t(lang, Key::BotsRetry),
                        t(
                            lang,
                            self.error.unwrap_or(Key::AssignmentArtifactUnavailable)
                        )
                    ),
                    icons::WARNING,
                ),
                Some(Row::More) => (
                    t(lang, Key::AssignmentArtifactMore).to_owned(),
                    icons::CARET_DOWN,
                ),
                None => (
                    t(
                        lang,
                        if self.pending() {
                            Key::ArtifactsLoading
                        } else {
                            Key::AssignmentArtifactEmpty
                        },
                    )
                    .to_owned(),
                    icons::FILE,
                ),
            };
            let id = Id::model(at as u128, "artifact-choice");
            let mut line = row("Artifact choice")
                .items_center()
                .pad_x(Space::S2)
                .gap(Space::S2)
                .h(Length::Runtime(ROW, "artifact and detail"))
                .radius(koru_draw::theme::Radius::M);
            let primary = matches!(action, Some(Row::Item(0))) && !popup;
            let show_open = matches!(action, Some(Row::Item(_))) && !popup;
            let author = match action {
                Some(Row::Item(i)) => self.authors.get(&self.items[i].id).map(|(name, deleted)| {
                    if *deleted {
                        t(lang, Key::RoomChatRemoved).replace("{name}", name)
                    } else {
                        name.clone()
                    }
                }),
                _ => None,
            };
            if let Some(a) = action {
                let spoken = if show_open {
                    format!("{} {label}", t(lang, Key::ArtifactsOpen))
                } else {
                    label.clone()
                };
                let spoken = if primary {
                    format!("{} · {spoken}", t(lang, Key::AssignmentArtifactPrimary))
                } else {
                    spoken
                };
                let spoken = author
                    .as_ref()
                    .map_or_else(|| spoken.clone(), |name| format!("{spoken} · {name}"));
                rows.push((a, id, spoken.clone()));
                line = line
                    .id(id)
                    .hit()
                    .focusable()
                    .semantics(Role::Button)
                    .name_text(spoken);
                if self.focus == Some(a) {
                    line = line.bg(Surface::Selected);
                } else if self.hot == Some(a) {
                    line = line.bg(Surface::Hover);
                }
            }
            let mut leading = row("File type")
                .items_center()
                .w(Length::Runtime(30., "icon tile"))
                .h(Length::Runtime(30., "icon tile"))
                .radius(koru_draw::theme::Radius::M);
            if action == Some(Row::Thread) && self.avatar.is_some() {
                let mark = Id::model(at as u128, "thread-avatar");
                avatar_key = Some(mark);
                leading = leading.id(mark);
            } else {
                leading = leading
                    .bg(Surface::Hover)
                    .child(koru_draw::el::spacer())
                    .child(icon(glyph, IconSize::M).decorative().ink(
                        if index > 0 && action == Some(Row::More) {
                            Ink::Secondary
                        } else {
                            Ink::Accent
                        },
                    ))
                    .child(koru_draw::el::spacer());
            }
            let name = text(label)
                .named("Artifact title")
                .role(roles::ROW)
                .truncate()
                .emphasis(action == Some(Row::Thread));
            let detail = match action {
                Some(Row::Thread) => Some(t(lang, Key::AssignViewReply).to_owned()),
                Some(Row::Item(i)) => {
                    let kind = t(
                        lang,
                        match self.items[i].kind {
                            ArtifactKind::Document => Key::AiDocumentLinkUntitled,
                            ArtifactKind::Image => Key::CanvasImage,
                            ArtifactKind::File => Key::MarkdownFileLabel,
                        },
                    );
                    let mut detail =
                        author.map_or_else(|| kind.to_owned(), |name| format!("{kind} · {name}"));
                    if let Some(&updated) = self.updated.get(&self.items[i].id).filter(|&&n| n > 0)
                    {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_millis() as i64);
                        detail.push_str(" · ");
                        detail.push_str(&koru_i18n::time::relative_long(lang, updated, now));
                    }
                    Some(detail)
                }
                _ => None,
            };
            let name = if let Some(detail) = detail {
                col("Artifact and detail").fill().child(name).child(
                    text(detail)
                        .named("Detail")
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .truncate(),
                )
            } else {
                name.fill()
            };
            let badge = text(t(lang, Key::AssignmentArtifactPrimary))
                .named("Primary")
                .role(roles::META)
                .ink(Ink::Secondary);
            let open = text(t(lang, Key::ArtifactsOpen))
                .named("Open artifact")
                .role(roles::META)
                .ink(Ink::Accent);
            let arrow = popup && matches!(action, Some(Row::Item(_) | Row::Thread));
            let trailing = icon(
                if action == Some(Row::Thread) {
                    icons::PANEL_RIGHT
                } else {
                    icons::POP_OUT
                },
                IconSize::S,
            )
            .decorative()
            .ink(Ink::Secondary);
            if rtl {
                if arrow {
                    line = line.child(trailing);
                }
                if show_open {
                    line = line.child(open);
                }
                if primary {
                    line = line.child(badge);
                }
                line = line.child(name).child(leading);
            } else {
                line = line.child(leading).child(name);
                if arrow {
                    line = line.child(trailing);
                }
                if primary {
                    line = line.child(badge);
                }
                if show_open {
                    line = line.child(open);
                }
            }
            tree = tree.child(line);
        }
        let frame = tree.layout(engine, &mut self.cache, area, FrameCx::root());
        for (a, id, label) in rows {
            if let Some(r) = frame
                .node(id)
                .map(|n| n.rect)
                .filter(|r| r.w > 0. && r.h > 0.)
            {
                self.hits.push((a, r, label));
            }
        }
        frame.paint(&tree, canvas, root, engine);
        if let (Some(face), Some(mark)) = (self.avatar, avatar_key)
            && let Some(node) = frame.node(mark)
        {
            koru_draw::face::Face::new(face, self.bot.as_deref().unwrap_or_default())
                .draw(canvas, root, engine, node.rect);
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<Row> {
        self.hits
            .iter()
            .find(|(_, r, _)| r.contains(x, y))
            .map(|(a, _, _)| *a)
    }

    fn navigate(&mut self, forward: bool, step: usize) {
        let start = usize::from(self.bot.is_some());
        let last = self.count().saturating_sub(1);
        let total = start + last + usize::from(self.row(last).is_some());
        if total == 0 {
            return;
        }
        let current = match self.focus {
            Some(Row::Thread) => 0,
            Some(Row::Item(i)) => i + start,
            Some(_) => last + start,
            None => {
                if forward {
                    total - 1
                } else {
                    0
                }
            }
        };
        let index = if forward {
            if current + 1 >= total {
                0
            } else {
                (current + step).min(total - 1)
            }
        } else if current == 0 {
            total - 1
        } else {
            current.saturating_sub(step)
        };
        if index < start {
            self.focus = Some(Row::Thread);
            self.offset = 0;
        } else {
            let i = index - start;
            self.focus = self.row(i);
            self.offset = self
                .offset
                .clamp((i + 1).saturating_sub(self.visible.max(1)), i);
        }
    }
}

impl MainView {
    pub(crate) fn draw_artifact_popup(&mut self, canvas: &mut Scene, root: Affine) {
        let owner = self.artifact_owner();
        let Some(p) = self
            .assignment_slot
            .gallery
            .popup
            .as_mut()
            .filter(|p| p.owner == owner)
        else {
            return;
        };
        let area = p
            .list
            .popup_area(p.anchor, self.viewport, crate::format::lang().is_rtl());
        p.list
            .draw(&mut self.engine, canvas, root, area, &self.entity_titles);
    }

    pub(crate) fn artifact_key(&mut self, popup: bool, key: &Input, mods: ModifiersState) -> bool {
        let Some(l) = self.assignment_slot.list_mut(popup) else {
            return false;
        };
        match key {
            Input::Named(NamedKey::Escape) if popup => self.assignment_slot.gallery.popup = None,
            Input::Named(NamedKey::ArrowDown) => l.navigate(true, 1),
            Input::Named(NamedKey::ArrowUp) => l.navigate(false, 1),
            Input::Named(NamedKey::PageDown) => l.navigate(true, l.visible.max(1)),
            Input::Named(NamedKey::PageUp) => l.navigate(false, l.visible.max(1)),
            Input::Named(NamedKey::Tab) => l.navigate(!mods.shift_key(), 1),
            Input::Named(NamedKey::Enter | NamedKey::Space) => {
                if let Some(row) = l.focus {
                    return self.activate_artifact_row(popup, row);
                }
            }
            _ => {}
        }
        true
    }

    pub(crate) fn artifact_press(&mut self, popup: bool, x: f32, y: f32) -> bool {
        let Some(l) = self.assignment_slot.list_mut(popup) else {
            return false;
        };
        if let Some(row) = l.hit(x, y) {
            l.focus = Some(row);
            return self.activate_artifact_row(popup, row);
        }
        if popup && !l.area.is_some_and(|r| r.contains(x, y)) {
            self.assignment_slot.gallery.popup = None;
        }
        true
    }

    pub(crate) fn artifact_hover(&mut self, popup: bool, x: f32, y: f32) -> bool {
        let Some(l) = self.assignment_slot.list_mut(popup) else {
            return false;
        };
        let hot = l.hit(x, y);
        std::mem::replace(&mut l.hot, hot) != hot
    }

    pub(crate) fn artifact_scroll(&mut self, popup: bool, delta: f32) -> bool {
        let Some(l) = self.assignment_slot.list_mut(popup) else {
            return false;
        };
        l.offset = l
            .offset
            .saturating_add_signed((delta.abs() / ROW).ceil() as isize * delta.signum() as isize)
            .min(l.count().saturating_sub(l.visible.max(1)));
        l.hot = None;
        l.focus = None;
        true
    }
}
