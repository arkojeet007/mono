// SPDX-License-Identifier: MPL-2.0

//! All input methods use the same wrapping rows and scroll window.
use super::*;
use koru_document::menu;

/// The document menu owns row metrics, icon and label columns, hover and
/// chrome. Only the window into a long Bot roster belongs to the composer.
struct Picker {
    menu: menu::Menu,
    items: Vec<menu::Row>,
    indices: Vec<usize>,
    viewport: (f32, f32),
}

pub(super) struct Layout {
    pub bounds: Rect,
    pub first: usize,
    count: usize,
    stride: f32,
    total: usize,
    cells: Vec<Rect>,
    picker: Option<Picker>,
}

impl Layout {
    pub(super) fn new(m: &Composer, viewport: (f32, f32), rtl: bool, rows: &[Row]) -> Self {
        let picker = m.page == Page::Bots;
        let max_width = match m.page {
            Page::Bots => m.parent_menu.map_or(276., |(parent, _)| parent.w),
            Page::Context => 380.,
            Page::Compose if m.draft.bots.len() > 1 => 580.,
            Page::Compose => 540.,
        };
        let width = (viewport.0 - 2. * PAD).clamp(1., max_width);
        let pad = if picker { theme::PANEL_PAD } else { PAD };
        let available = (width - 2. * pad).max(1.);
        let stride = if picker { theme::ROW_H } else { ROW };
        let divider = if picker {
            koru_ui::menu::MenuDivider::HEIGHT
        } else {
            0.
        };
        let capacity =
            (((viewport.1 - 2. * (PAD + pad) - divider) / stride).floor() as usize).max(1);
        let count = if picker { capacity.min(10) } else { capacity };
        let mut cells = Vec::with_capacity(rows.len());
        let mut line = 0;
        let mut x = 0.;
        let mut i = 0;
        let mut place = |start: f32, w: f32, line: usize, lines: usize| {
            let w = w.min(available).max(1.);
            let start = start.min(available - w);
            let left = if rtl { available - start - w } else { start };
            cells.push(Rect::new(
                pad + left,
                line as f32 * stride,
                w,
                stride * lines as f32 - GAP,
            ));
        };
        let fits_footer = available >= 465. && m.error.is_none();
        while i < rows.len() {
            let row = &rows[i];
            let composing = m.page == Page::Compose;
            let chip_width = |label: &str, extra: f32| {
                (label.chars().count().min(28) as f32 * 7.5 + extra).min(available)
            };
            if composing && i == 0 {
                let title = chip_width(&row.text, GAP).min(available * 0.36);
                place(0., title, line, 1);
                place(available - ROW, ROW, line, 1);
                x = title + GAP;
                i += 2;
                continue;
            }
            let member = composing && row.face.is_some();
            let add_bot = row.action == Some(Action::Go(Page::Bots));
            let context = matches!(
                row.action,
                Some(Action::Remove(_) | Action::RemoveFile(_) | Action::Go(Page::Context))
            );
            if member || add_bot || context {
                let w = chip_width(
                    &row.text,
                    if member {
                        56.
                    } else if matches!(row.action, Some(Action::Go(_))) {
                        36.
                    } else {
                        55.
                    },
                );
                if x > 0. && x + w > available - if line == 0 { ROW + GAP } else { 0. } {
                    x = 0.;
                    line += 1;
                }
                if member {
                    let remove = (ROW - GAP).min(w * 0.35);
                    place(x, w - remove, line, 1);
                    place(x + w - remove, remove, line, 1);
                    i += 1;
                } else {
                    place(x, w, line, 1);
                }
                x += w + GAP;
                i += 1;
                continue;
            }
            if x > 0. {
                line += 1;
                x = 0.;
            }
            if composing && i == rows.len() - 3 && fits_footer {
                let submit = chip_width(&rows[i + 2].text, 48.).clamp(96., 180.);
                let cancel = chip_width(&rows[i + 1].text, 24.).clamp(72., 115.);
                place(0., available - submit - cancel - 2. * GAP, line, 1);
                place(available - submit - cancel - GAP, cancel, line, 1);
                place(available - submit, submit, line, 1);
                i += 3;
            } else if row.action == Some(Action::Cancel) && composing {
                let half = (available - GAP) * 0.5;
                place(0., half, line, 1);
                place(half + GAP, half, line, 1);
                i += 2;
            } else {
                let lines = if row.action == Some(Action::Input) {
                    count.min(3)
                } else {
                    1
                };
                place(0., available, line, lines);
                line += lines - 1;
                i += 1;
            }
            line += 1;
        }
        let count = count.min(line);
        let height = count as f32 * stride + 2. * pad + divider;
        let (x, y) = if let Some((parent, row)) = m.parent_menu {
            let right = parent.x + parent.w + GAP;
            let left = parent.x - width - GAP;
            let use_left =
                (rtl && left >= PAD) || (right + width + PAD > viewport.0 && left >= PAD);
            (if use_left { left } else { right }, row.y - pad)
        } else {
            (
                if rtl { m.anchor.0 - width } else { m.anchor.0 },
                m.anchor.1 + GAP,
            )
        };
        let x = x.min(viewport.0 - width - PAD).max(PAD);
        let y = y.min(viewport.1 - height - PAD).max(PAD);
        let mut layout = Self {
            bounds: Rect::new(x, y, width, height),
            first: m.offset.min(line - count),
            count,
            stride,
            total: line,
            cells,
            picker: None,
        };
        if m.hits.is_empty()
            && m.offset == 0
            && let Some(i) = rows.iter().position(|r| r.action == Some(m.focus))
        {
            layout.first = layout.reveal(i);
        }
        if picker {
            let mut menu = menu::Menu::new(Rect::new(x, y - GAP, 0., 0.), width);
            let mut items = Vec::new();
            let mut indices = Vec::new();
            for row in rows.iter().skip(layout.first).take(count) {
                if row.action == Some(Action::New) && !items.is_empty() {
                    items.push(menu::Row::Divider);
                }
                indices.push(items.len());
                if row.action == Some(m.focus) {
                    menu.hover = Some(items.len());
                }
                let item = match (row.heading, row.action) {
                    (Some(label), _) => menu::Row::Heading(label),
                    (_, Some(Action::New)) => {
                        menu::Row::text(row.text.clone()).with_icon(koru_draw::icons::PLUS)
                    }
                    (_, Some(Action::Go(Page::Compose))) => menu::Row::text(row.text.clone())
                        .with_icon(if rtl {
                            koru_draw::icons::ARROW_RIGHT
                        } else {
                            koru_draw::icons::ARROW_LEFT
                        }),
                    _ => menu::Row::text(row.text.clone()).enabled(row.action.is_some()),
                };
                items.push(item);
            }
            layout.bounds = menu.panel(&items, viewport);
            layout.picker = Some(Picker {
                menu,
                items,
                indices,
                viewport,
            });
        }
        layout
    }

    pub(super) fn draw_picker(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut koru_draw::text::TextEngine,
        rows: &[Row],
        m: &mut Composer,
    ) {
        let Some(picker) = &self.picker else { return };
        let mut faces = Vec::new();
        picker.menu.draw(
            canvas,
            root,
            engine,
            &picker.items,
            picker.viewport,
            &[],
            |_, _, index, rect, _| {
                faces.push((index, rect));
            },
        );
        for (offset, &index) in picker.indices.iter().enumerate() {
            let row = &rows[self.first + offset];
            if let Some(action) = row.action {
                m.hits.push((
                    action,
                    picker.menu.row_rect(&picker.items, picker.viewport, index),
                ));
            }
            if let Some(avatar) = row.face
                && let Some((_, slot)) = faces.iter().find(|(i, _)| *i == index)
            {
                let d = theme::IconSize::L.px(theme::Profile::Desktop);
                Face::new(avatar, &row.text).draw(
                    canvas,
                    root,
                    engine,
                    Rect::new(slot.x, slot.y + (slot.h - d) / 2., d, d),
                );
            }
        }
    }

    pub(super) fn scrollbar(&self) -> Option<koru_ui::scrollbar::ScrollbarGeom> {
        let mut area = self.bounds;
        area.h = self.count as f32 * self.stride;
        area.y += (self.bounds.h - area.h) * 0.5;
        koru_ui::scrollbar::ScrollbarGeom::for_content(
            area,
            self.total as f32 * self.stride,
            self.first as f32 * self.stride,
        )
    }

    pub(super) fn drag(&self, y: f32, grab: f32) -> usize {
        self.scrollbar().map_or(0, |bar| {
            (bar.scroll_for_pointer(y, grab) / self.stride).round() as usize
        })
    }

    pub(super) fn reveal(&self, index: usize) -> usize {
        let cell = self.cells[index];
        let first = (cell.y / self.stride).round() as usize;
        let end = ((cell.y + cell.h + GAP) / self.stride).round() as usize;
        self.first.clamp(end.saturating_sub(self.count), first)
    }

    pub(super) fn row(&self, index: usize) -> Option<Rect> {
        if let Some(picker) = &self.picker {
            let i = *picker.indices.get(index.checked_sub(self.first)?)?;
            return Some(picker.menu.row_rect(&picker.items, picker.viewport, i));
        }
        let mut cell = self.cells[index];
        cell.y -= self.first as f32 * self.stride;
        if cell.y < 0. || cell.y + cell.h > self.count as f32 * self.stride {
            return None;
        }
        cell.x += self.bounds.x;
        cell.y += self.bounds.y + (self.bounds.h - self.count as f32 * self.stride) / 2.;
        Some(cell)
    }
}
