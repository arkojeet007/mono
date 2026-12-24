// SPDX-License-Identifier: MPL-2.0

//! **Unified sidebar empty state** (Option B · Borderless Centered,
//! `koru-ux.pen` → *Sidebar Empty States*).
//!
//! One quiet centered composition shared across every sidebar mode — Library
//! (*Personal*), Projects, Chats, and Bots — so every empty column speaks with
//! the same visual hierarchy and offers a direct primary action right where the
//! reader's eyes land:
//!
//! ```text
//!          [ 36×36 icon plate ]
//!            Title (13px bold)
//!       One-sentence muted copy that
//!          wraps cleanly centered.
//!           [ + Primary action ]
//!           Secondary · Actions…
//! ```
//!
//! Two entry points share the exact same metrics and painting helpers:
//! - [`SidebarEmptyState::draw`] for direct-scene sidebars (`ExploreView`,
//!   `ChatsSurface`), returning [`EmptyStateLayout`] with hit rectangles for
//!   the primary button and each secondary inline link.
//! - [`SidebarEmptyState::el`] for element-tree sidebars (`BotsRoster`),
//!   emitting an [`koru_draw::el::El`] tree whose layout, hover, keyboard
//!   focus, accessibility, and F12 inspector provenance come from `Frame`.

use koru_draw::el::{
    self, Action, Align, El, ElState, FrameCx, Key, Leaf, Role, col, icon, row, spacer,
};
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme::{IconSize, Ink, Metric, Radius, Space, Surface};
use koru_draw::{icons, scene, theme};
use vello::Scene;
use vello::kurbo::Affine;

/// Vertical padding above a standalone empty state (Library, Projects, Chats).
pub const PAD_TOP: f32 = 32.0;
/// Vertical padding above an empty state stacked under another section (Bots under Inbox).
pub const PAD_TOP_COMPACT: f32 = 20.0;
/// Horizontal padding inside the sidebar column.
pub const PAD_X: f32 = 12.0;
/// Bottom padding after the last control.
pub const PAD_BOTTOM: f32 = 16.0;
/// Vertical gap between the icon plate, copy block, action button, and secondary row.
pub const STACK_GAP: f32 = 10.0;
/// Gap between the title and the muted body sentence.
const COPY_GAP: f32 = 4.0;
/// Rounded-square icon plate dimensions.
const PLATE_SIDE: f32 = 36.0;
const PLATE_RADIUS: f32 = 9.0;
const PLATE_ICON_SIZE: f32 = 17.0;
/// Compact outlined primary button dimensions.
pub const BUTTON_H: f32 = 28.0;
const BUTTON_RADIUS: f32 = 7.0;
const BUTTON_PAD_X: f32 = 10.0;
const BUTTON_ICON_SIZE: f32 = 13.0;
const BUTTON_ICON_GAP: f32 = 6.0;
/// Hit height for each quiet inline secondary link.
const SECONDARY_H: f32 = 20.0;
const SECONDARY_SEP: &str = " · ";

/// Hit-testable geometry laid out by [`SidebarEmptyState::draw`].
#[derive(Clone, Debug, PartialEq)]
pub struct EmptyStateLayout {
    /// Total bounding rect of the empty-state block inside the column.
    pub bounds: Rect,
    /// Hit rect of the primary action button, if one was drawn.
    pub action: Option<Rect>,
    /// Hit rects of the optional inline secondary links, in input order.
    pub secondary: Vec<Rect>,
}

impl Default for EmptyStateLayout {
    fn default() -> Self {
        Self {
            bounds: Rect::new(0.0, 0.0, 0.0, 0.0),
            action: None,
            secondary: Vec::new(),
        }
    }
}

/// Interactive hover/focus state passed into [`SidebarEmptyState::draw`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct EmptyStateHover {
    pub action_hovered: bool,
    pub action_focused: bool,
    /// Index into `SidebarEmptyState::secondary` currently hovered, if any.
    pub secondary_hovered: Option<usize>,
}

/// Element keys for [`SidebarEmptyState::el`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct EmptyStateKeys {
    /// Key for the empty-state group / copy container.
    pub container: Key,
    /// Key for the primary action button, when one is present.
    pub action: Option<Key>,
}

/// Plain data describing one borderless centered sidebar empty state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidebarEmptyState<'a> {
    /// Phosphor glyph centered inside the 36×36 subtle plate.
    pub icon: char,
    /// Short heading (`13px SemiBold`, e.g. *"No chats yet"*).
    pub title: &'a str,
    /// One-sentence muted description wrapped and centered below the heading.
    pub body: &'a str,
    /// Optional primary action label (e.g. *"New chat"*).
    pub action_label: Option<&'a str>,
    /// Leading glyph for the primary button (defaults to `icons::PLUS`).
    pub action_icon: Option<char>,
    /// Optional quiet inline links under the button (e.g. `&["New folder", "Import…"]`).
    pub secondary: &'a [&'a str],
    /// Use tighter top spacing when stacked beneath another section (e.g. Bots under Inbox).
    pub compact_top: bool,
}

impl<'a> SidebarEmptyState<'a> {
    /// Construct a standard sidebar empty state with a `+` primary button.
    pub const fn new(icon: char, title: &'a str, body: &'a str) -> Self {
        Self {
            icon,
            title,
            body,
            action_label: None,
            action_icon: Some(icons::PLUS),
            secondary: &[],
            compact_top: false,
        }
    }

    /// Attach the primary outlined button (with a leading `+` glyph by default).
    pub const fn with_action(mut self, label: &'a str) -> Self {
        self.action_label = Some(label);
        self
    }

    /// Override or clear the primary button's leading glyph.
    pub const fn with_action_icon(mut self, glyph: Option<char>) -> Self {
        self.action_icon = glyph;
        self
    }

    /// Attach optional quiet inline secondary actions separated by ` · `.
    pub const fn with_secondary(mut self, labels: &'a [&'a str]) -> Self {
        self.secondary = labels;
        self
    }

    /// Tighten top padding for empty states seated below another section (such as Bots' Inbox).
    pub const fn compact_top(mut self) -> Self {
        self.compact_top = true;
        self
    }

    fn top_pad(&self) -> f32 {
        if self.compact_top {
            PAD_TOP_COMPACT
        } else {
            PAD_TOP
        }
    }

    /// Measure the block's height and button/link rects without painting.
    pub fn measure(&self, engine: &mut TextEngine, x: f32, y: f32, width: f32) -> EmptyStateLayout {
        if width <= 0.0 {
            return EmptyStateLayout::default();
        }
        let inner_w = (width - PAD_X * 2.0).max(40.0);
        let mut cy = y + self.top_pad();
        // Icon plate
        cy += PLATE_SIDE + STACK_GAP;
        // Title + body
        if !self.title.is_empty() {
            let title = engine.simple_layout_wrapped_centered(
                self.title,
                theme::role::section_heading(),
                inner_w,
            );
            cy += title.height();
            if !self.body.is_empty() {
                cy += COPY_GAP;
            }
        }
        if !self.body.is_empty() {
            let body =
                engine.simple_layout_wrapped_centered(self.body, theme::role::meta(), inner_w);
            cy += body.height();
        }
        // Primary action button
        let action = self.action_label.filter(|l| !l.is_empty()).map(|label| {
            cy += STACK_GAP;
            let btn_w = measure_button_width(engine, label, self.action_icon).min(inner_w);
            let rect = Rect::new(x + (width - btn_w) * 0.5, cy, btn_w, BUTTON_H);
            cy += BUTTON_H;
            rect
        });
        // Secondary inline links
        let secondary = if self.secondary.is_empty() {
            Vec::new()
        } else {
            cy += STACK_GAP;
            let rects = layout_secondary(engine, self.secondary, x, cy, width);
            cy += SECONDARY_H;
            rects
        };
        cy += PAD_BOTTOM;
        EmptyStateLayout {
            bounds: Rect::new(x, y, width, (cy - y).max(0.0)),
            action,
            secondary,
        }
    }

    /// Paint the borderless centered empty state inside the column strip
    /// starting at `(x, y)` with width `width`, returning its hit geometry.
    pub fn draw(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        x: f32,
        y: f32,
        width: f32,
        hover: EmptyStateHover,
    ) -> EmptyStateLayout {
        if width < 60.0 {
            return EmptyStateLayout::default();
        }
        let p = theme::p();
        let inner_w = (width - PAD_X * 2.0).max(40.0);
        let inner_x = x + (width - inner_w) * 0.5;
        let layout = self.measure(engine, x, y, width);

        let _scope = koru_draw::inspect::scope(
            "KoruSidebarEmptyState",
            "surface",
            root,
            scene::rect(
                layout.bounds.x,
                layout.bounds.y,
                layout.bounds.w,
                layout.bounds.h,
            ),
            |r| {
                r.property("variant", "borderless-centered", "Option B");
                r.property("compact_top", self.compact_top, "top inset");
            },
        );

        let mut cy = y + self.top_pad();

        // 1. Subtle 36×36 rounded-9 icon plate
        let plate = Rect::new(x + (width - PLATE_SIDE) * 0.5, cy, PLATE_SIDE, PLATE_SIDE);
        scene::fill(
            scene,
            root,
            p.chip_bg,
            &scene::rrect(plate.x, plate.y, plate.w, plate.h, PLATE_RADIUS),
        );
        let ico = engine.icon_layout(self.icon, PLATE_ICON_SIZE);
        let ix = plate.x + (plate.w - ico.width()) * 0.5;
        let iy = scene::centre_y_in(&ico, plate);
        scene::draw_layout(scene, root, &ico, ix, iy, Some(p.text_dim));
        cy += PLATE_SIDE + STACK_GAP;

        // 2. Centered heading + muted body sentence
        if !self.title.is_empty() {
            let title = engine.simple_layout_wrapped_centered(
                self.title,
                theme::role::section_heading(),
                inner_w,
            );
            scene::draw_layout(scene, root, &title, inner_x, cy, Some(p.text));
            cy += title.height();
            if !self.body.is_empty() {
                cy += COPY_GAP;
            }
        }
        if !self.body.is_empty() {
            let body =
                engine.simple_layout_wrapped_centered(self.body, theme::role::meta(), inner_w);
            scene::draw_layout(scene, root, &body, inner_x, cy, Some(p.text_dim));
        }

        // 3. Compact outlined primary button
        if let (Some(label), Some(btn_rect)) =
            (self.action_label.filter(|l| !l.is_empty()), layout.action)
        {
            paint_action_button(
                scene,
                root,
                engine,
                btn_rect,
                label,
                self.action_icon,
                hover.action_hovered,
                hover.action_focused,
                false,
                p,
            );
        }

        // 4. Optional quiet inline secondary links
        if !self.secondary.is_empty() && layout.secondary.len() == self.secondary.len() {
            let sep_layout = engine.simple_layout(SECONDARY_SEP, theme::role::hint());
            let sep_w = sep_layout.width();
            for (index, (label, rect)) in self
                .secondary
                .iter()
                .zip(layout.secondary.iter())
                .enumerate()
            {
                let hovered = hover.secondary_hovered == Some(index);
                if hovered {
                    let pill = Rect::new(rect.x - 4.0, rect.y, rect.w + 8.0, rect.h);
                    scene::fill(
                        scene,
                        root,
                        p.hover_tint,
                        &scene::rrect(pill.x, pill.y, pill.w, pill.h, 5.0),
                    );
                }
                let txt = engine.simple_layout(label, theme::role::hint());
                let ty = rect.y + (rect.h - scene::first_line_height(&txt)) * 0.5;
                scene::draw_layout_first_line(
                    scene,
                    root,
                    &txt,
                    rect.x,
                    ty,
                    Some(if hovered { p.text } else { p.text_dim }),
                );
                if index + 1 < self.secondary.len() {
                    let sx = rect.x + rect.w;
                    let sy = rect.y + (rect.h - scene::first_line_height(&sep_layout)) * 0.5;
                    scene::draw_layout_first_line(
                        scene,
                        root,
                        &sep_layout,
                        sx,
                        sy,
                        Some(p.row_hint),
                    );
                    let _ = sep_w;
                }
            }
        }

        layout
    }

    /// Build the exact same Option B borderless centered empty state as a
    /// [`koru_draw::el::El`] element tree for element-based sidebars such as
    /// `BotsRoster`.
    pub fn el(
        self,
        engine: &mut TextEngine,
        available_w: f32,
        keys: EmptyStateKeys,
        action_name: Option<koru_i18n::Key>,
        action_disabled: bool,
    ) -> El {
        let inner_w = (available_w - PAD_X * 2.0).max(40.0);
        let top_space = if self.compact_top {
            Space::S5
        } else {
            Space::S8
        };

        let plate_side = Metric::new("Empty state icon plate", PLATE_SIDE);
        let plate = row("Empty state icon plate")
            .w(plate_side)
            .h(plate_side)
            .radius(Radius::L)
            .bg(Surface::Chip)
            .items_center()
            .child(spacer())
            .child(
                icon(self.icon, IconSize::L)
                    .decorative()
                    .ink(Ink::Secondary),
            )
            .child(spacer());

        let title_h = if self.title.is_empty() {
            0.0
        } else {
            engine
                .simple_layout_wrapped_centered(self.title, theme::role::section_heading(), inner_w)
                .height()
        };
        let body_h = if self.body.is_empty() {
            0.0
        } else {
            engine
                .simple_layout_wrapped_centered(self.body, theme::role::meta(), inner_w)
                .height()
        };
        let copy_h = title_h
            + if !self.title.is_empty() && !self.body.is_empty() {
                COPY_GAP
            } else {
                0.0
            }
            + body_h;

        let copy_label = match (self.title.is_empty(), self.body.is_empty()) {
            (false, false) => format!("{}. {}", self.title, self.body),
            (false, true) => self.title.to_owned(),
            (true, false) => self.body.to_owned(),
            (true, true) => String::new(),
        };
        let copy = el::leaf(
            "Empty state copy",
            CenteredCopyLeaf {
                title: self.title.to_owned(),
                body: self.body.to_owned(),
                height: copy_h,
            },
        )
        .semantic()
        .semantics(Role::Group)
        .name_text(copy_label)
        .align_self(Align::Stretch);

        let mut stack = col("KoruSidebarEmptyState")
            .id(keys.container)
            .pad_x(Space::S3)
            .pad_top(top_space)
            .pad_bottom(Space::S4)
            .gap(Space::S2_5)
            .items_center()
            .child(plate)
            .child(copy);

        if let (Some(label), Some(action_key)) =
            (self.action_label.filter(|l| !l.is_empty()), keys.action)
        {
            let btn_w = measure_button_width(engine, label, self.action_icon).min(inner_w);
            let mut btn = el::leaf(
                "Empty state action",
                ActionButtonLeaf {
                    label: label.to_owned(),
                    glyph: self.action_icon,
                    width: btn_w,
                },
            )
            .semantic()
            .semantics(Role::Button)
            .id(action_key)
            .disabled(action_disabled)
            .hit()
            .focusable()
            .action(Action::Click)
            .action(Action::Focus);
            btn = if let Some(key) = action_name {
                btn.name(key)
            } else {
                btn.name_text(label.to_owned())
            };
            stack = stack.child(btn);
        }

        stack
    }
}

fn measure_button_width(engine: &mut TextEngine, label: &str, glyph: Option<char>) -> f32 {
    let text_w = engine.simple_layout(label, theme::role::row()).width();
    let icon_w = glyph.map_or(0.0, |g| {
        engine.icon_layout(g, BUTTON_ICON_SIZE).width() + BUTTON_ICON_GAP
    });
    (BUTTON_PAD_X * 2.0 + icon_w + text_w).ceil()
}

fn layout_secondary(
    engine: &mut TextEngine,
    labels: &[&str],
    col_x: f32,
    y: f32,
    col_w: f32,
) -> Vec<Rect> {
    let sep_w = engine
        .simple_layout(SECONDARY_SEP, theme::role::hint())
        .width();
    let widths: Vec<f32> = labels
        .iter()
        .map(|l| engine.simple_layout(l, theme::role::hint()).width())
        .collect();
    let total_w: f32 = widths.iter().sum::<f32>() + sep_w * labels.len().saturating_sub(1) as f32;
    let mut cx = col_x + (col_w - total_w) * 0.5;
    let mut out = Vec::with_capacity(labels.len());
    for (i, w) in widths.into_iter().enumerate() {
        out.push(Rect::new(cx, y, w, SECONDARY_H));
        cx += w;
        if i + 1 < labels.len() {
            cx += sep_w;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn paint_action_button(
    scene: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    rect: Rect,
    label: &str,
    glyph: Option<char>,
    hovered: bool,
    focused: bool,
    disabled: bool,
    p: &theme::Palette,
) {
    let shape = scene::rrect(rect.x, rect.y, rect.w, rect.h, BUTTON_RADIUS);
    scene::fill(scene, root, p.panel_bg, &shape);
    if hovered && !disabled {
        scene::fill(scene, root, p.hover_tint, &shape);
    }
    let (border, border_w) = if focused && !disabled {
        (p.focus_ring, 1.5)
    } else if hovered && !disabled {
        (p.control_border, theme::BORDER_W)
    } else {
        (p.control_border, theme::BORDER_W)
    };
    scene::stroke(scene, root, border, border_w, &shape);

    let text_ink = if disabled { p.text_dim } else { p.text };
    let icon_ink = p.text_dim;
    let inner_w = (rect.w - BUTTON_PAD_X * 2.0).max(0.0);
    let icon_layout = glyph.map(|g| engine.icon_layout(g, BUTTON_ICON_SIZE));
    let icon_advance = icon_layout
        .as_ref()
        .map_or(0.0, |i| i.width() + BUTTON_ICON_GAP);
    let label_max_w = (inner_w - icon_advance).max(0.0);
    let fitted = engine.elided(label, theme::role::row(), label_max_w);
    let text_layout = engine.simple_layout(&fitted, theme::role::row());
    let content_w = icon_advance + text_layout.width();
    let mut cx = rect.x + (rect.w - content_w) * 0.5;
    if let Some(ico) = icon_layout {
        let iy = scene::centre_y_in(&ico, rect);
        scene::draw_layout(scene, root, &ico, cx, iy, Some(icon_ink));
        cx += ico.width() + BUTTON_ICON_GAP;
    }
    let ty = rect.y + (rect.h - scene::first_line_height(&text_layout)) * 0.5;
    scene::draw_layout_first_line(scene, root, &text_layout, cx, ty, Some(text_ink));
}

struct CenteredCopyLeaf {
    title: String,
    body: String,
    height: f32,
}

impl Leaf for CenteredCopyLeaf {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        (width.unwrap_or(0.0), self.height)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _cx: &FrameCx,
        _state: ElState,
    ) {
        if at.w <= 0.0 {
            return;
        }
        let p = theme::p();
        let mut cy = at.y;
        if !self.title.is_empty() {
            let title = engine.simple_layout_wrapped_centered(
                &self.title,
                theme::role::section_heading(),
                at.w,
            );
            scene::draw_layout(scene, root, &title, at.x, cy, Some(p.text));
            cy += title.height();
            if !self.body.is_empty() {
                cy += COPY_GAP;
            }
        }
        if !self.body.is_empty() {
            let body = engine.simple_layout_wrapped_centered(&self.body, theme::role::meta(), at.w);
            scene::draw_layout(scene, root, &body, at.x, cy, Some(p.text_dim));
        }
    }
}

struct ActionButtonLeaf {
    label: String,
    glyph: Option<char>,
    width: f32,
}

impl Leaf for ActionButtonLeaf {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        let w = width.map_or(self.width, |avail| self.width.min(avail));
        (w, BUTTON_H)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _cx: &FrameCx,
        state: ElState,
    ) {
        paint_action_button(
            scene,
            root,
            engine,
            at,
            &self.label,
            self.glyph,
            state.hovered,
            state.focused,
            state.disabled,
            theme::p(),
        );
    }
}

#[cfg(test)]
mod tests;
