// SPDX-License-Identifier: MPL-2.0

//! **What a folder page is drawn from, beside its cards**: a folder's tile on
//! the shelf, a row of the list and the strip of headings above it, and the
//! header's two controls. Each is a leaf the page's element tree places; none
//! reads anything — the page hands each the words and the state it draws.

use koru_draw::geometry::Rect;
use koru_draw::pill::FolderTint;
use koru_draw::text::TextEngine;
use koru_draw::{el, icons, scene, theme};
use koru_ui::table::{Column, Metrics, RowState, Table};
use vello::Scene;
use vello::kurbo::Affine;

/// A folder tile's height: one line, as the shelf was drawn (koru-ux.pen,
/// *Folder page · Folder cards*, option A).
pub(super) const TILE_H: f32 = 40.0;
const TILE_RADIUS: f32 = 10.0;
const TILE_PAD_X: f32 = 12.0;
/// The folder mark's box, and the gap after it.
const MARK: f32 = 16.0;
const MARK_GAP: f32 = 8.0;

/// A list row's height.
pub(super) const ROW_H: f32 = 32.0;
/// The strip of column headings above the rows.
pub(super) const HEAD_H: f32 = 28.0;
/// The `…` at a row's end.
const MORE_W: f32 = 28.0;
/// The date column, and the size column a folder on disk adds.
const DATE_W: f32 = 148.0;
const SIZE_W: f32 = 92.0;
/// Below this a row shows its name alone.
const COLUMNS_MIN_W: f32 = 440.0;

/// **A folder on the shelf**: its mark in the folder's own color, its name,
/// and how many things it holds when the page knows.
pub(super) struct FolderTile {
    pub(super) title: String,
    pub(super) tint: FolderTint,
    /// How many things it holds, already formatted; empty when unknown.
    pub(super) count: String,
    pub(super) min_w: f32,
}

/// Where a tile shows its name: where a rename field goes.
pub(super) fn tile_label_rect(at: Rect) -> Rect {
    let x = at.x + TILE_PAD_X + MARK + MARK_GAP;
    Rect::new(x, at.y, (at.x + at.w - TILE_PAD_X - x).max(0.0), at.h)
}

/// The folder's own color, or the quiet ink of an uncolored one.
fn mark_ink(tint: FolderTint) -> vello::peniko::Color {
    tint.color().unwrap_or(theme::p().text_dim)
}

impl el::Leaf for FolderTile {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (self.min_w, TILE_H)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &el::FrameCx,
        state: el::ElState,
    ) {
        let p = theme::p();
        let shape = scene::rrect(at.x, at.y, at.w, at.h, TILE_RADIUS);
        scene::fill(scene, root, p.panel_bg, &shape);
        // The ring a card wears, so a tile and a card answer the pointer
        // and the keyboard the same way.
        let (ring, width) = if state.focused {
            (p.focus_ring, 2.0)
        } else if state.hovered {
            (p.focus_ring, theme::BORDER_W)
        } else {
            (p.panel_border, theme::BORDER_W)
        };
        scene::stroke(scene, root, ring, width, &shape);

        koru_shell_chrome::tabs::draw_icon(
            scene,
            root,
            engine,
            icons::FOLDER,
            Rect::new(at.x + TILE_PAD_X, at.y + (at.h - MARK) * 0.5, MARK, MARK),
            mark_ink(self.tint),
        );

        let mut label = tile_label_rect(at);
        if !self.count.is_empty() {
            let count = engine.simple_layout(&self.count, theme::role::hint());
            let w = count.width();
            scene::draw_layout_first_line(
                scene,
                root,
                &count,
                at.x + at.w - TILE_PAD_X - w,
                at.y + (at.h - scene::first_line_height(&count)) * 0.5,
                Some(p.row_hint),
            );
            label.w = (label.w - w - MARK_GAP).max(0.0);
        }
        paint_text(
            scene,
            root,
            engine,
            label,
            &self.title,
            theme::role::ui(),
            p.text,
        );
    }
}

/// One line of text, elided to `cell` and centered on its height.
fn paint_text(
    scene: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    cell: Rect,
    text: &str,
    style: theme::TextStyle,
    color: vello::peniko::Color,
) {
    if cell.w <= 0.0 || text.is_empty() {
        return;
    }
    let fitted = engine.elided(text, style, cell.w);
    let layout = engine.simple_layout(&fitted, style);
    scene::draw_layout_first_line(
        scene,
        root,
        &layout,
        cell.x,
        cell.y + (cell.h - scene::first_line_height(&layout)) * 0.5,
        Some(color),
    );
}

/// **Where a list's columns sit**, from a row's own rect: the name takes
/// what the others leave. A narrow page shows the name alone.
#[derive(Copy, Clone, Debug, PartialEq)]
pub(super) struct Columns {
    pub(super) name: Rect,
    pub(super) date: Option<Rect>,
    pub(super) size: Option<Rect>,
    pub(super) more: Rect,
}

impl Columns {
    pub(super) fn of(at: Rect, sized: bool) -> Self {
        let more = Rect::new(at.x + at.w - MORE_W, at.y, MORE_W, at.h);
        let name_x = at.x + MARK + MARK_GAP;
        if at.w < COLUMNS_MIN_W {
            return Self {
                name: Rect::new(name_x, at.y, (more.x - name_x - MARK_GAP).max(0.0), at.h),
                date: None,
                size: None,
                more,
            };
        }
        let mut end = more.x;
        let size = sized.then(|| {
            end -= SIZE_W;
            Rect::new(end, at.y, SIZE_W - MARK_GAP, at.h)
        });
        end -= DATE_W;
        let date = Rect::new(end, at.y, DATE_W - MARK_GAP, at.h);
        Self {
            name: Rect::new(name_x, at.y, (end - name_x - MARK_GAP).max(0.0), at.h),
            date: Some(date),
            size,
            more,
        }
    }
}

/// The table the list's painters are borrowed from: rounded, quiet rows,
/// as Trash draws its own.
fn table(at: Rect) -> Table {
    Table::new(
        at,
        Metrics::manager()
            .with_pad(0.0)
            .with_row_h(ROW_H)
            .with_header(0.0)
            .with_footer(0.0)
            .roomy(),
        0.0,
    )
}

/// **The headings above a list's rows.**
pub(super) struct ListHead {
    pub(super) name: &'static str,
    pub(super) date: &'static str,
    pub(super) size: Option<&'static str>,
}

impl el::Leaf for ListHead {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        (width.unwrap_or(0.0), HEAD_H)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &el::FrameCx,
        _: el::ElState,
    ) {
        let columns = Columns::of(at, self.size.is_some());
        // The name's heading starts where the rows' marks do.
        let mut heads = vec![Column::new(at.x, self.name)];
        if let Some(date) = columns.date {
            heads.push(Column::new(date.x, self.date));
        }
        if let (Some(size), Some(label)) = (columns.size, self.size) {
            heads.push(Column::new(size.x, label));
        }
        table(at).paint_columns(scene, root, engine, &heads);
    }
}

/// **One row of the list**: the item's mark, its name, when it last changed
/// (or was last opened), its size for a file on disk, and a `…` that opens
/// its menu while the row is pointed at or the keyboard is on it.
pub(super) struct ListRow {
    pub(super) title: String,
    pub(super) glyph: char,
    /// A folder's own color; `None` for anything that is not a folder.
    pub(super) tint: Option<FolderTint>,
    pub(super) date: String,
    pub(super) size: String,
    /// Whether the list has a size column at all.
    pub(super) sized: bool,
    /// The pointer is on the row's `…`.
    pub(super) more_hot: bool,
}

/// Where a row shows its name: where a rename field goes.
pub(super) fn row_label_rect(at: Rect, sized: bool) -> Rect {
    Columns::of(at, sized).name
}

/// Where a row's `…` is.
pub(super) fn row_more_rect(at: Rect) -> Rect {
    let more = Columns::of(at, false).more;
    let side = more.w.min(more.h - 4.0);
    Rect::new(
        more.x + (more.w - side) * 0.5,
        more.y + (more.h - side) * 0.5,
        side,
        side,
    )
}

impl el::Leaf for ListRow {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        (width.unwrap_or(0.0), ROW_H)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &el::FrameCx,
        state: el::ElState,
    ) {
        let p = theme::p();
        let table = table(at);
        if state.hovered || state.focused {
            table.paint_row_fill(scene, root, at, RowState::Hovered);
        }
        if state.focused {
            scene::stroke(
                scene,
                root,
                p.focus_ring,
                2.0,
                &scene::rrect(at.x - 7.0, at.y + 1.0, at.w + 14.0, at.h - 2.0, 6.0),
            );
        }
        let columns = Columns::of(at, self.sized);
        koru_shell_chrome::tabs::draw_icon(
            scene,
            root,
            engine,
            self.glyph,
            Rect::new(at.x, at.y + (at.h - MARK) * 0.5, MARK, MARK),
            self.tint.map_or(p.text_dim, mark_ink),
        );
        table.paint_cell(
            scene,
            root,
            engine,
            columns.name,
            &self.title,
            theme::role::ui(),
            p.text,
        );
        if let Some(date) = columns.date {
            table.paint_cell(
                scene,
                root,
                engine,
                date,
                &self.date,
                theme::role::hint(),
                p.row_hint,
            );
        }
        if let Some(size) = columns.size {
            table.paint_cell(
                scene,
                root,
                engine,
                size,
                &self.size,
                theme::role::hint(),
                p.row_hint,
            );
        }
        if state.hovered || state.focused {
            table.paint_trailing_dots(scene, root, engine, row_more_rect(at), self.more_hot);
        }
    }
}

/// **The header's sort field**: the shared dropdown, saying the order in
/// force. Its list is the page's to open.
pub(super) struct SortField {
    pub(super) label: String,
    pub(super) width: f32,
    pub(super) open: bool,
}

impl el::Leaf for SortField {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (self.width, koru_ui::Dropdown::H)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &el::FrameCx,
        state: el::ElState,
    ) {
        koru_ui::Dropdown::new(&self.label)
            .open(self.open)
            .draw_focused(scene, root, engine, at, state.hovered, state.focused, 1.0);
    }
}

/// **The header's view button**: the shared icon button, wearing the mark of
/// the view a press switches to.
pub(super) struct ViewToggle {
    pub(super) glyph: char,
}

impl el::Leaf for ViewToggle {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (koru_ui::Dropdown::H, koru_ui::Dropdown::H)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &el::FrameCx,
        state: el::ElState,
    ) {
        koru_ui::icon_button::draw_with(
            scene,
            root,
            engine,
            at,
            self.glyph,
            koru_ui::icon_button::State {
                hovered: state.hovered,
                active: false,
                disabled: false,
            },
            koru_ui::icon_button::Metrics::INLINE,
        );
        if state.focused {
            scene::stroke(
                scene,
                root,
                theme::p().focus_ring,
                2.0,
                &scene::rrect(at.x, at.y, at.w, at.h, 6.0),
            );
        }
    }
}

/// The quiet folder badge sitting above the empty-state heading.
pub(super) struct EmptyBadge;

const EMPTY_BADGE_SIDE: f32 = 44.0;
const EMPTY_BADGE_RADIUS: f32 = 10.0;
const EMPTY_BADGE_ICON: f32 = 22.0;

impl el::Leaf for EmptyBadge {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (EMPTY_BADGE_SIDE, EMPTY_BADGE_SIDE)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &el::FrameCx,
        _: el::ElState,
    ) {
        let p = theme::p();
        let shape = scene::rrect(at.x, at.y, at.w, at.h, EMPTY_BADGE_RADIUS);
        scene::fill(scene, root, p.panel_bg, &shape);
        scene::stroke(scene, root, p.panel_border, theme::BORDER_W, &shape);
        koru_shell_chrome::tabs::draw_icon(
            scene,
            root,
            engine,
            icons::FOLDER,
            Rect::new(
                at.x + (at.w - EMPTY_BADGE_ICON) * 0.5,
                at.y + (at.h - EMPTY_BADGE_ICON) * 0.5,
                EMPTY_BADGE_ICON,
                EMPTY_BADGE_ICON,
            ),
            p.text_dim,
        );
    }
}

/// An outlined action button inside the empty-state drop-zone placeholder.
pub(super) struct EmptyActionButton {
    pub(super) label: String,
    pub(super) glyph: char,
    pub(super) glyph_tint: Option<FolderTint>,
    pub(super) compact: bool,
    pub(super) width: f32,
}

impl EmptyActionButton {
    pub(super) fn new(
        engine: &mut TextEngine,
        label: String,
        glyph: char,
        glyph_tint: Option<FolderTint>,
        compact: bool,
    ) -> Self {
        let style = if compact {
            theme::role::row()
        } else {
            theme::role::ui()
        };
        let pad_x = if compact { 10.0 } else { 14.0 };
        let icon = if compact { 13.0 } else { 15.0 };
        let gap = if compact { 6.0 } else { 8.0 };
        let text_w = engine.simple_layout(&label, style).width();
        let width = (pad_x * 2.0 + icon + gap + text_w).ceil();
        Self {
            label,
            glyph,
            glyph_tint,
            compact,
            width,
        }
    }

    fn height(&self) -> f32 {
        if self.compact { 28.0 } else { 36.0 }
    }
}

impl el::Leaf for EmptyActionButton {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (self.width, self.height())
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &el::FrameCx,
        state: el::ElState,
    ) {
        let p = theme::p();
        let radius = if self.compact { 6.0 } else { 8.0 };
        let shape = scene::rrect(at.x, at.y, at.w, at.h, radius);
        scene::fill(scene, root, p.panel_bg, &shape);
        if state.hovered {
            scene::fill(scene, root, p.hover_tint, &shape);
        }
        let (ring, ring_w) = if state.focused {
            (p.focus_ring, 2.0)
        } else if state.hovered {
            (p.focus_ring, theme::BORDER_W)
        } else if self.compact {
            (p.panel_border, theme::BORDER_W)
        } else {
            (p.control_border, theme::BORDER_W)
        };
        scene::stroke(scene, root, ring, ring_w, &shape);

        let pad_x = if self.compact { 10.0 } else { 14.0 };
        let icon = if self.compact { 13.0 } else { 15.0 };
        let gap = if self.compact { 6.0 } else { 8.0 };
        let glyph_color = self
            .glyph_tint
            .and_then(|tint| tint.color())
            .unwrap_or(p.text_dim);
        koru_shell_chrome::tabs::draw_icon(
            scene,
            root,
            engine,
            self.glyph,
            Rect::new(at.x + pad_x, at.y + (at.h - icon) * 0.5, icon, icon),
            glyph_color,
        );
        let style = if self.compact {
            theme::role::row()
        } else {
            theme::role::ui()
        };
        let label_x = at.x + pad_x + icon + gap;
        paint_text(
            scene,
            root,
            engine,
            Rect::new(
                label_x,
                at.y,
                (at.x + at.w - pad_x - label_x).max(0.0),
                at.h,
            ),
            &self.label,
            style,
            p.text,
        );
    }
}

/// Stroke the dashed drop-zone outline around the empty-state box.
pub(super) fn paint_empty_box_border(scene: &mut Scene, root: Affine, at: Rect) {
    let p = theme::p();
    let shape = scene::rrect(at.x, at.y, at.w, at.h, 12.0);
    let pen = vello::kurbo::Stroke::new(f64::from(theme::BORDER_W)).with_dashes(0.0, [5.0, 4.0]);
    scene.stroke(&pen, root, p.panel_border, None, &shape);
}
