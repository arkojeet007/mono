// SPDX-License-Identifier: MPL-2.0

//! A free-form color picker anchored to a custom swatch.
//!
//! Designed for Settings (Base color & Accent color, Light & Dark) and
//! Welcome's Customize card (Accent). The picker stays compact and focused:
//!
//! - a 2D saturation/value canvas and a horizontal rainbow hue track;
//! - a live color swatch beside a `#RRGGBB` hex field (with full editing,
//!   selection, undo, and paste via [`TextInput`]);
//! - a live readability guard tuned to the target theme — accent buttons check
//!   WCAG AA text contrast (`>= 4.5:1`) against `on_accent`, while window-frame
//!   base colors check contrast against muted rail icons (`>= 2.6:1`) with
//!   an inline **fix** action that preserves hue;
//! - **Reset to default** and **Done** actions.
//!
//! Geometry is computed once in [`ColorPopoverLayout`] and shared between
//! drawing and hit-testing, so every interactive surface hits exactly where it
//! paints.

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{icons, inspect, scene, theme};
use vello::Scene;
use vello::kurbo::{Affine, Circle};
use vello::peniko::{Color, Fill, Gradient};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::CursorIcon;

use crate::button::{ActionButton, ActionStyle};
use crate::popover::{PopoverAlign, PopoverShell};
use crate::text_field::Typed;
use crate::text_input::{InputStyle, TextInput};

mod history;
pub use history::ColorHistory;

/// Width of the color popover panel.
pub const PANEL_W: f32 = 276.0;
const PAD: f32 = 14.0;
const INNER_W: f32 = PANEL_W - PAD * 2.0;
const SECTION_GAP: f32 = 12.0;
const HEADER_H: f32 = 20.0;
const SV_H: f32 = 136.0;
const SV_RADIUS: f32 = 6.0;
const HUE_H: f32 = 14.0;
const HUE_RADIUS: f32 = 7.0;
const HEX_H: f32 = 30.0;
const HEX_GAP: f32 = 8.0;
const PREVIEW_PAD: f32 = 10.0;
const PREVIEW_TOP_H: f32 = 26.0;
const PREVIEW_RADIUS: f32 = 8.0;
// A single row keeps the panel and drag target stable across contrast changes.
const PREVIEW_H: f32 = PREVIEW_PAD * 2.0 + PREVIEW_TOP_H;
const FIX_LABEL: &str = "fix";
const BASE_STRIP_W: f32 = 136.0;

/// Minimum WCAG contrast ratio for text on a primary accent button (AA).
pub const ACCENT_MIN_CONTRAST: f32 = 4.5;
/// Minimum contrast ratio for muted rail icons (`text_dim`) on a window base
/// color: keeps every built-in `BASE_TINTS_*` preset (including dark Graphite
/// `#444444` at 2.8:1 against `#8A8A8A` and 8.9:1 against active `#F5F5F5`)
/// passing while flagging mid-tones and wrong-theme shades.
pub const BASE_MIN_CONTRAST: f32 = 2.6;
/// Small headroom added by [`fix_contrast`] so 8-bit RGB quantization always
/// lands on or above the threshold.
const FIX_HEADROOM: f32 = 0.05;

/// Which color role and theme appearance the popover is editing.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ColorPopoverMode {
    /// Primary accent color for light (`dark = false`) or dark (`dark = true`).
    Accent { dark: bool },
    /// Window frame base color for light (`dark = false`) or dark (`dark = true`).
    Base { dark: bool },
    /// A profile or workspace tile with an adaptive letter color.
    Tile { dark: bool },
}

impl ColorPopoverMode {
    pub fn is_dark(self) -> bool {
        match self {
            Self::Accent { dark } | Self::Base { dark } | Self::Tile { dark } => dark,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Accent { .. } => "Custom accent",
            Self::Base { .. } => "Custom base color",
            Self::Tile { .. } => "Custom color",
        }
    }

    fn theme_badge(self) -> &'static str {
        if self.is_dark() {
            "Dark theme"
        } else {
            "Light theme"
        }
    }

    fn target_palette(self) -> &'static theme::Palette {
        if self.is_dark() {
            &theme::DARK
        } else {
            &theme::LIGHT
        }
    }

    /// Default color used when opening the popover from a `None` setting.
    pub fn default_rgb(self) -> u32 {
        let p = self.target_palette();
        match self {
            Self::Accent { .. } => color_to_rgb(p.accent),
            Self::Base { .. } => color_to_rgb(p.ground),
            Self::Tile { .. } => color_to_rgb(p.panel_bg),
        }
    }

    /// Minimum WCAG contrast ratio required by this role.
    pub fn min_contrast(self) -> f32 {
        match self {
            Self::Accent { .. } | Self::Tile { .. } => ACCENT_MIN_CONTRAST,
            Self::Base { .. } => BASE_MIN_CONTRAST,
        }
    }

    /// Contrast ratio of `rgb` against the foreground it must keep legible.
    pub fn contrast_ratio(self, rgb: u32) -> f32 {
        let p = self.target_palette();
        let bg = theme::rgb_hex(rgb);
        match self {
            Self::Accent { .. } => inspect::contrast(p.on_accent, bg).unwrap_or(1.0),
            Self::Tile { .. } => inspect::contrast(theme::tile_ink(bg), bg).unwrap_or(1.0),
            Self::Base { .. } => {
                // Rail icons draw muted icons in `text_dim` and the active icon
                // in `text`; check the tighter of the two so neither disappears.
                let dim = inspect::contrast(p.text_dim, bg).unwrap_or(1.0);
                let active = inspect::contrast(p.text, bg).unwrap_or(1.0);
                dim.min(active)
            }
        }
    }
}

/// What a color popover interaction asks its host to do.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ColorPopoverOutcome {
    /// No change.
    None,
    /// State inside the popover changed (hover, focus, typing, selection) and
    /// needs a repaint; no theme color change yet.
    Redraw,
    /// Live color preview changed (drag, hex edit, Fix, or arrow nudge). The
    /// host should update its preview slot without persisting to disk yet.
    Preview(u32),
    /// The user committed `rgb` (Done, Enter, or click outside after editing).
    /// The host should persist `Some(rgb)` and close the popover.
    Commit(u32),
    /// The user clicked **Reset to default**. The host should clear the custom
    /// color (`None`) and close the popover.
    Reset,
    /// The user cancelled (Escape, or click outside without any edits). The
    /// host should drop any live preview and close the popover.
    Cancel,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Drag {
    Sv,
    Hue,
}

/// Every region of a laid-out [`ColorPopover`], in viewport coordinates.
/// Computed once and shared by drawing and hit-testing.
#[derive(Copy, Clone, Debug)]
pub struct ColorPopoverLayout {
    pub shell: PopoverShell,
    pub header: Rect,
    pub sv: Rect,
    pub hue: Rect,
    pub swatch: Rect,
    pub hex: Rect,
    pub preview_box: Rect,
    pub preview_sample: Rect,
    pub preview_badge: Rect,
    pub fix_button: Option<Rect>,
    pub recent: Rect,
    pub reset_button: Rect,
    pub done_button: Rect,
}

/// An interactive floating custom-color picker.
pub struct ColorPopover {
    mode: ColorPopoverMode,
    anchor: Rect,
    align: PopoverAlign,
    opened_above: bool,
    /// Stored value when the popover opened (`None` when opened from default).
    initial: Option<u32>,
    /// Whether the user has modified the color since opening.
    changed: bool,
    /// Hue in `[0.0, 360.0]`, saturation in `[0.0, 1.0]`, value in `[0.0, 1.0]`.
    h: f32,
    s: f32,
    v: f32,
    hex_input: TextInput,
    hex_focused: bool,
    hex_invalid: bool,
    drag: Option<Drag>,
    pointer: (f32, f32),
    last_layout: Option<ColorPopoverLayout>,
    show_recents: bool,
}

impl ColorPopover {
    /// Open a color popover anchored to `anchor` (in viewport coordinates).
    /// `initial` is the currently saved custom color (`None` when default).
    pub fn open(
        engine: &mut TextEngine,
        mode: ColorPopoverMode,
        anchor: Rect,
        viewport: (f32, f32),
        align: PopoverAlign,
        initial: Option<u32>,
    ) -> Self {
        let start_rgb = initial.unwrap_or_else(|| mode.default_rgb()) & 0xFF_FFFF;
        let (h, s, v) = rgb_to_hsv(start_rgb);
        let hex_text = format_hex_rgb(start_rgb);
        let hex_input = TextInput::with_text(engine, theme::role::row(), &hex_text);

        let recipe = theme::overlay::popover();
        let below = anchor.y + anchor.h + recipe.anchor_gap;
        let show_recents = !ColorHistory::current().recent.is_empty();
        let opened_above = below + panel_height(show_recents) > viewport.1 - recipe.viewport_inset;

        let mut this = Self {
            mode,
            anchor,
            align,
            opened_above,
            initial,
            changed: false,
            h,
            s,
            v,
            hex_input,
            hex_focused: false,
            hex_invalid: false,
            drag: None,
            pointer: (-1.0, -1.0),
            last_layout: None,
            show_recents,
        };
        this.last_layout = Some(this.layout(engine, viewport));
        this
    }

    pub fn mode(&self) -> ColorPopoverMode {
        self.mode
    }

    pub fn initial(&self) -> Option<u32> {
        self.initial
    }

    pub fn rgb(&self) -> u32 {
        hsv_to_rgb(self.h, self.s, self.v)
    }

    pub fn contrast_ratio(&self) -> f32 {
        self.mode.contrast_ratio(self.rgb())
    }

    pub fn contrast_passes(&self) -> bool {
        self.contrast_ratio() >= self.mode.min_contrast()
    }

    /// Update the trigger swatch anchor (for example after a scroll or resize).
    pub fn set_anchor(&mut self, anchor: Rect) {
        self.anchor = anchor;
    }

    /// Measure and position every part of the popover for `viewport`.
    pub fn layout(&self, engine: &mut TextEngine, viewport: (f32, f32)) -> ColorPopoverLayout {
        let total_h = panel_height(self.show_recents);
        // Keep the footer reachable in short windows, with stable drag geometry.
        let shrink = (total_h + 2.0 * theme::overlay::popover().viewport_inset - viewport.1)
            .clamp(0.0, SV_H - 48.0);
        let total_h = total_h - shrink;
        let vp = Rect::new(0.0, 0.0, viewport.0, viewport.1);
        let shell = if self.opened_above {
            PopoverShell::anchored_above(self.anchor, vp, PANEL_W, total_h, self.align)
        } else {
            PopoverShell::anchored(self.anchor, vp, PANEL_W, total_h, self.align)
        };

        let x = shell.rect.x + PAD;
        let mut y = shell.rect.y + PAD;

        let header = Rect::new(x, y, INNER_W, HEADER_H);
        y += HEADER_H + SECTION_GAP;

        let sv = Rect::new(x, y, INNER_W, SV_H - shrink);
        y += sv.h + SECTION_GAP;

        let hue = Rect::new(x, y, INNER_W, HUE_H);
        y += HUE_H + SECTION_GAP;

        let swatch = Rect::new(x, y, HEX_H, HEX_H);
        let hex = Rect::new(
            x + HEX_H + HEX_GAP,
            y,
            (INNER_W - HEX_H - HEX_GAP).max(40.0),
            HEX_H,
        );
        y += HEX_H + SECTION_GAP;

        let preview_box = Rect::new(x, y, INNER_W, PREVIEW_H);
        let top_y = y + PREVIEW_PAD;
        let inner_x = x + PREVIEW_PAD;
        let inner_w = INNER_W - PREVIEW_PAD * 2.0;

        let ratio = self.contrast_ratio();
        let passes = ratio >= self.mode.min_contrast();
        let fix_button = (!passes).then(|| {
            // Keep the full row height clickable even though only the label is drawn.
            let width =
                (engine.simple_layout(FIX_LABEL, theme::role::meta()).width() + 12.0).max(26.0);
            Rect::new(inner_x + inner_w - width, top_y, width, PREVIEW_TOP_H)
        });
        let badge_right = fix_button.map_or(inner_x + inner_w, |fix| fix.x);
        let badge_text = badge_label(self.mode, ratio, passes);
        let badge_w = engine
            .simple_layout(&badge_text, theme::role::meta())
            .width()
            + 16.0;
        let badge_h = 20.0;
        let preview_badge = Rect::new(
            badge_right - badge_w,
            top_y + (PREVIEW_TOP_H - badge_h) * 0.5,
            badge_w,
            badge_h,
        );
        let available = preview_badge.x - inner_x - 8.0;
        let sample_w = match self.mode {
            ColorPopoverMode::Tile { .. } => PREVIEW_TOP_H,
            ColorPopoverMode::Accent { .. } => {
                let label_w = engine
                    .simple_layout("Primary action", theme::role::meta())
                    .width();
                (label_w + 20.0).min(available)
            }
            ColorPopoverMode::Base { .. } => BASE_STRIP_W.min(available),
        };
        let preview_sample = Rect::new(inner_x, top_y, sample_w, PREVIEW_TOP_H);

        y += PREVIEW_H + SECTION_GAP;
        let recent = Rect::new(x, y, INNER_W, RECENT_H);
        if self.show_recents {
            y += RECENT_H + SECTION_GAP;
        }

        let reset_w = ActionButton::new("Reset to default", ActionStyle::Ghost, None).width(engine);
        let done_w = ActionButton::new("Done", ActionStyle::Primary, None)
            .width(engine)
            .max(60.0);
        let reset_button = Rect::new(x, y, reset_w, ActionButton::H);
        let done_button = Rect::new(x + INNER_W - done_w, y, done_w, ActionButton::H);

        ColorPopoverLayout {
            shell,
            header,
            sv,
            hue,
            swatch,
            hex,
            preview_box,
            preview_sample,
            preview_badge,
            fix_button,
            recent,
            reset_button,
            done_button,
        }
    }

    /// Handle a primary mouse press in viewport coordinates.
    pub fn mouse_down(
        &mut self,
        engine: &mut TextEngine,
        viewport: (f32, f32),
        x: f32,
        y: f32,
    ) -> ColorPopoverOutcome {
        let previous = self.pointer;
        self.pointer = (x, y);
        let laid = self.layout(engine, viewport);
        self.last_layout = Some(laid);
        if !laid.shell.contains(x, y) {
            return if self.changed {
                ColorPopoverOutcome::Commit(self.rgb())
            } else {
                ColorPopoverOutcome::Cancel
            };
        }
        if let Some((rgb, remove)) = self.recent_hit(&laid, x, y) {
            if remove
                && self
                    .recent_hit(&laid, previous.0, previous.1)
                    .is_some_and(|hit| hit.0 == rgb)
            {
                ColorHistory::remove(rgb);
                // Done without a new selection must not restore the deleted entry.
                if self.initial == Some(rgb) {
                    self.initial = None;
                }
                return ColorPopoverOutcome::Redraw;
            }
            self.blur_hex(engine);
            self.apply_rgb(engine, rgb, true);
            return ColorPopoverOutcome::Preview(rgb);
        }
        if laid.sv.contains(x, y) {
            self.blur_hex(engine);
            self.drag = Some(Drag::Sv);
            self.set_sv_from_point(engine, laid.sv, x, y);
            return ColorPopoverOutcome::Preview(self.rgb());
        }
        if laid.hue.contains(x, y) {
            self.blur_hex(engine);
            self.drag = Some(Drag::Hue);
            self.set_hue_from_point(engine, laid.hue, x);
            return ColorPopoverOutcome::Preview(self.rgb());
        }
        if laid.hex.contains(x, y) {
            self.hex_focused = true;
            self.hex_input.click(engine, laid.hex, x, y);
            return ColorPopoverOutcome::Redraw;
        }
        if laid.fix_button.is_some_and(|r| r.contains(x, y)) {
            self.blur_hex(engine);
            let fixed = fix_contrast(self.rgb(), self.mode);
            self.apply_rgb(engine, fixed, true);
            return ColorPopoverOutcome::Preview(self.rgb());
        }
        if laid.reset_button.contains(x, y) {
            return ColorPopoverOutcome::Reset;
        }
        if laid.done_button.contains(x, y) {
            return self.finish_done();
        }
        self.blur_hex(engine);
        ColorPopoverOutcome::Redraw
    }

    /// Handle pointer movement in viewport coordinates.
    pub fn mouse_move(
        &mut self,
        engine: &mut TextEngine,
        viewport: (f32, f32),
        x: f32,
        y: f32,
    ) -> ColorPopoverOutcome {
        let previous = self.pointer;
        let moved = previous != (x, y);
        self.pointer = (x, y);
        let laid = self.layout(engine, viewport);
        self.last_layout = Some(laid);
        match self.drag {
            Some(Drag::Sv) => {
                self.set_sv_from_point(engine, laid.sv, x, y);
                ColorPopoverOutcome::Preview(self.rgb())
            }
            Some(Drag::Hue) => {
                self.set_hue_from_point(engine, laid.hue, x);
                ColorPopoverOutcome::Preview(self.rgb())
            }
            None => {
                if self.hex_input.drag(engine, laid.hex, x) {
                    ColorPopoverOutcome::Redraw
                } else if moved
                    && (laid.shell.contains(x, y) || laid.shell.contains(previous.0, previous.1))
                {
                    ColorPopoverOutcome::Redraw
                } else {
                    ColorPopoverOutcome::None
                }
            }
        }
    }

    /// Handle pointer release. Returns `true` if a drag ended.
    pub fn mouse_up(&mut self) -> bool {
        let was_drag = self.drag.take().is_some();
        let was_hex = self.hex_input.is_dragging();
        self.hex_input.release();
        was_drag || was_hex
    }

    /// Handle a double click inside the popover (selects the hex field).
    pub fn mouse_double_click(
        &mut self,
        engine: &mut TextEngine,
        viewport: (f32, f32),
        x: f32,
        y: f32,
    ) -> bool {
        let laid = self.layout(engine, viewport);
        if laid.hex.contains(x, y) {
            self.hex_focused = true;
            self.hex_input.select_all(engine);
            return true;
        }
        false
    }

    /// Handle a keyboard event while the popover is open.
    pub fn key(
        &mut self,
        engine: &mut TextEngine,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> ColorPopoverOutcome {
        match key {
            Key::Named(NamedKey::Escape) => return ColorPopoverOutcome::Cancel,
            Key::Named(NamedKey::Enter) => {
                if self.hex_focused {
                    if let Some(rgb) = parse_hex_rgb(&self.hex_input.value()) {
                        self.apply_rgb(engine, rgb, true);
                    }
                }
                return self.finish_done();
            }
            _ => {}
        }

        if self.hex_focused {
            let before = self.hex_input.raw_text().to_owned();
            let typed = self.hex_input.key(engine, key, text, mods);
            if typed == Typed::Handled {
                let after = self.hex_input.raw_text().to_owned();
                if after != before {
                    if let Some(rgb) = parse_hex_rgb(&after) {
                        self.hex_invalid = false;
                        self.changed = true;
                        let (h, s, v) = rgb_to_hsv(rgb);
                        // Keep the user's hue when editing into a grayscale value.
                        if s > 0.001 {
                            self.h = h;
                        }
                        self.s = s;
                        self.v = v;
                        return ColorPopoverOutcome::Preview(self.rgb());
                    } else {
                        self.hex_invalid = true;
                    }
                }
                return ColorPopoverOutcome::Redraw;
            }
            return ColorPopoverOutcome::None;
        }

        // Keyboard nudging on the canvas/hue when the hex box is not focused.
        let step_sv = 0.02;
        let step_hue = 5.0;
        let nudged = match key {
            Key::Named(NamedKey::ArrowLeft) if mods.shift_key() => {
                self.h = (self.h - step_hue).rem_euclid(360.0);
                true
            }
            Key::Named(NamedKey::ArrowRight) if mods.shift_key() => {
                self.h = (self.h + step_hue).rem_euclid(360.0);
                true
            }
            Key::Named(NamedKey::ArrowLeft) if mods.is_empty() => {
                self.s = (self.s - step_sv).clamp(0.0, 1.0);
                true
            }
            Key::Named(NamedKey::ArrowRight) if mods.is_empty() => {
                self.s = (self.s + step_sv).clamp(0.0, 1.0);
                true
            }
            Key::Named(NamedKey::ArrowUp) if mods.is_empty() => {
                self.v = (self.v + step_sv).clamp(0.0, 1.0);
                true
            }
            Key::Named(NamedKey::ArrowDown) if mods.is_empty() => {
                self.v = (self.v - step_sv).clamp(0.0, 1.0);
                true
            }
            _ => false,
        };
        if nudged {
            self.changed = true;
            self.sync_hex_text(engine);
            ColorPopoverOutcome::Preview(self.rgb())
        } else {
            ColorPopoverOutcome::None
        }
    }

    /// Pointer cursor while hovering or dragging the popover.
    pub fn cursor_icon(&self) -> CursorIcon {
        if self.drag.is_some() {
            return CursorIcon::Crosshair;
        }
        let Some(laid) = self.last_layout else {
            return crate::cursor::IDLE;
        };
        let (x, y) = self.pointer;
        if laid.sv.contains(x, y) || laid.hue.contains(x, y) {
            CursorIcon::Crosshair
        } else if laid.hex.contains(x, y) {
            CursorIcon::Text
        } else if self.recent_hit(&laid, x, y).is_some()
            || laid.done_button.contains(x, y)
            || laid.reset_button.contains(x, y)
            || laid.fix_button.is_some_and(|r| r.contains(x, y))
        {
            crate::cursor::PRESS
        } else {
            crate::cursor::IDLE
        }
    }

    /// Draw the popover in viewport coordinates, nesting all parts inside a
    /// `KoruColorPopover` inspector component.
    #[track_caller]
    pub fn draw(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
    ) {
        let laid = self.layout(engine, viewport);
        self.last_layout = Some(laid);
        let rgb = self.rgb();
        let ratio = self.contrast_ratio();
        let passes = ratio >= self.mode.min_contrast();
        let p = theme::p();
        let target = self.mode.target_palette();

        let _component = inspect::scope(
            "KoruColorPopover",
            "component",
            root,
            scene::rect(
                laid.shell.rect.x,
                laid.shell.rect.y,
                laid.shell.rect.w,
                laid.shell.rect.h,
            ),
            |r| {
                r.property(
                    "implementation",
                    "koru_ui::color_popover::ColorPopover",
                    "shared implementation",
                );
                r.property("mode", format!("{:?}", self.mode), "caller mode");
                r.property("hex", format_hex_rgb(rgb), "current color");
                r.property("contrast", format!("{ratio:.2}:1"), "WCAG contrast");
                r.property("docs", "docs/features/koruui/COMPONENTS.md", "catalog");
            },
        );

        laid.shell.draw_containing(canvas, root, |canvas, root| {
            // 1. Header row: title + theme badge pill
            {
                let _header = inspect::scope(
                    "Color popover header",
                    "part",
                    root,
                    scene::rect(laid.header.x, laid.header.y, laid.header.w, laid.header.h),
                    |_| {},
                );
                let title = engine.simple_layout(self.mode.title(), theme::role::row());
                let (_, ty) = scene::centre_in(&title, laid.header);
                scene::draw_layout(canvas, root, &title, laid.header.x, ty, Some(p.text));

                let badge_label = self.mode.theme_badge();
                let badge = engine.simple_layout(badge_label, theme::role::meta());
                let badge_w = badge.width() + 14.0;
                let badge_h = 20.0;
                let badge_rect = Rect::new(
                    laid.header.x + laid.header.w - badge_w,
                    laid.header.y + (laid.header.h - badge_h) * 0.5,
                    badge_w,
                    badge_h,
                );
                let pill = scene::rrect(
                    badge_rect.x,
                    badge_rect.y,
                    badge_rect.w,
                    badge_rect.h,
                    badge_h * 0.5,
                );
                scene::fill(canvas, root, p.chip_bg, &pill);
                scene::stroke(canvas, root, p.panel_border, theme::BORDER_W, &pill);
                let (bx, by) = scene::centre_in(&badge, badge_rect);
                scene::draw_layout(canvas, root, &badge, bx, by, Some(p.text_dim));
            }

            // 2. 2D Saturation / Value canvas
            {
                let sv = laid.sv;
                let _sv = inspect::scope(
                    "Saturation value canvas",
                    "part",
                    root,
                    scene::rect(sv.x, sv.y, sv.w, sv.h),
                    |_| {},
                );
                let shape = scene::rrect(sv.x, sv.y, sv.w, sv.h, SV_RADIUS);
                let pure_hue = theme::rgb_hex(hsv_to_rgb(self.h, 1.0, 1.0));
                let sat_grad = Gradient::new_linear(
                    (sv.x as f64, sv.y as f64),
                    ((sv.x + sv.w) as f64, sv.y as f64),
                )
                .with_stops([(0.0, Color::WHITE), (1.0, pure_hue)]);
                let val_grad = Gradient::new_linear(
                    (sv.x as f64, sv.y as f64),
                    (sv.x as f64, (sv.y + sv.h) as f64),
                )
                .with_stops([(0.0, Color::TRANSPARENT), (1.0, Color::BLACK)]);

                canvas.push_clip_layer(Fill::NonZero, root, &shape);
                canvas.fill(Fill::NonZero, root, &sat_grad, None, &shape);
                canvas.fill(Fill::NonZero, root, &val_grad, None, &shape);
                canvas.pop_layer();

                scene::stroke(
                    canvas,
                    root,
                    p.text.multiply_alpha(0.14),
                    theme::BORDER_W,
                    &shape,
                );

                // SV thumb dot
                let tx = (sv.x + self.s.clamp(0.0, 1.0) * sv.w) as f64;
                let ty = (sv.y + (1.0 - self.v.clamp(0.0, 1.0)) * sv.h) as f64;
                draw_thumb(canvas, root, tx, ty, 6.2, theme::rgb_hex(rgb));
            }

            // 3. Horizontal rainbow hue track
            {
                let hue = laid.hue;
                let _hue = inspect::scope(
                    "Hue slider",
                    "part",
                    root,
                    scene::rect(hue.x, hue.y, hue.w, hue.h),
                    |_| {},
                );
                let shape = scene::rrect(hue.x, hue.y, hue.w, hue.h, HUE_RADIUS);
                let rainbow = Gradient::new_linear(
                    (hue.x as f64, hue.y as f64),
                    ((hue.x + hue.w) as f64, hue.y as f64),
                )
                .with_stops([
                    (0.0 / 6.0, Color::from_rgb8(0xFF, 0x00, 0x00)),
                    (1.0 / 6.0, Color::from_rgb8(0xFF, 0xFF, 0x00)),
                    (2.0 / 6.0, Color::from_rgb8(0x00, 0xFF, 0x00)),
                    (3.0 / 6.0, Color::from_rgb8(0x00, 0xFF, 0xFF)),
                    (4.0 / 6.0, Color::from_rgb8(0x00, 0x00, 0xFF)),
                    (5.0 / 6.0, Color::from_rgb8(0xFF, 0x00, 0xFF)),
                    (1.0, Color::from_rgb8(0xFF, 0x00, 0x00)),
                ]);
                canvas.push_clip_layer(Fill::NonZero, root, &shape);
                canvas.fill(Fill::NonZero, root, &rainbow, None, &shape);
                canvas.pop_layer();
                scene::stroke(
                    canvas,
                    root,
                    p.text.multiply_alpha(0.14),
                    theme::BORDER_W,
                    &shape,
                );

                let hx = (hue.x + (self.h / 360.0).clamp(0.0, 1.0) * hue.w) as f64;
                let hy = (hue.y + hue.h * 0.5) as f64;
                let pure_hue = theme::rgb_hex(hsv_to_rgb(self.h, 1.0, 1.0));
                draw_thumb(canvas, root, hx, hy, 7.0, pure_hue);
            }

            // 4. Live swatch + Hex text field
            {
                let sw = laid.swatch;
                let sw_shape = scene::rrect(sw.x, sw.y, sw.w, sw.h, 6.0);
                scene::fill(canvas, root, theme::rgb_hex(rgb), &sw_shape);
                scene::stroke(canvas, root, p.control_border, theme::BORDER_W, &sw_shape);

                let mut style = InputStyle::form(self.hex_focused);
                style.radius = 6.0;
                if self.hex_invalid {
                    style = style.invalid();
                }
                self.hex_input.draw(
                    canvas,
                    root,
                    engine,
                    laid.hex,
                    style,
                    Some("#3B6BB5"),
                    self.hex_focused,
                );
            }

            // 5. Readability / contrast preview box
            {
                let box_rect = laid.preview_box;
                let _preview = inspect::scope(
                    "Contrast preview",
                    "part",
                    root,
                    scene::rect(box_rect.x, box_rect.y, box_rect.w, box_rect.h),
                    |r| {
                        r.property("passes", passes, "WCAG check");
                        r.property("ratio", format!("{ratio:.2}:1"), "WCAG contrast");
                    },
                );
                let box_shape = scene::rrect(
                    box_rect.x,
                    box_rect.y,
                    box_rect.w,
                    box_rect.h,
                    PREVIEW_RADIUS,
                );
                scene::fill(canvas, root, p.status_bg, &box_shape);
                let border = if passes {
                    p.panel_border
                } else {
                    p.notice_fg.multiply_alpha(0.45)
                };
                scene::stroke(canvas, root, border, theme::BORDER_W, &box_shape);

                // Sample (Accent button or Base window frame strip)
                let sample = laid.preview_sample;
                let sample_shape = scene::rrect(sample.x, sample.y, sample.w, sample.h, 6.0);
                match self.mode {
                    ColorPopoverMode::Tile { .. } => {
                        let fill = theme::rgb_hex(rgb);
                        scene::fill(canvas, root, fill, &sample_shape);
                        let label = engine.simple_layout("A", theme::role::row());
                        let (lx, ly) = scene::centre_in(&label, sample);
                        scene::draw_layout(
                            canvas,
                            root,
                            &label,
                            lx,
                            ly,
                            Some(theme::tile_ink(fill)),
                        );
                    }
                    ColorPopoverMode::Accent { .. } => {
                        scene::fill(canvas, root, theme::rgb_hex(rgb), &sample_shape);
                        let label = engine.simple_layout("Primary action", theme::role::meta());
                        let (lx, ly) = scene::centre_in(&label, sample);
                        scene::draw_layout(canvas, root, &label, lx, ly, Some(target.on_accent));
                    }
                    ColorPopoverMode::Base { .. } => {
                        canvas.push_clip_layer(Fill::NonZero, root, &sample_shape);
                        scene::fill(canvas, root, theme::rgb_hex(rgb), &sample_shape);
                        let page_w = 32.0;
                        let page_x = sample.x + sample.w - page_w;
                        scene::fill(
                            canvas,
                            root,
                            target.bg,
                            &scene::rect(page_x, sample.y, page_w, sample.h),
                        );
                        scene::fill(
                            canvas,
                            root,
                            target.panel_border,
                            &scene::rect(page_x, sample.y, 1.0, sample.h),
                        );
                        // Mini rail icons inside the chosen base ground
                        let rail_w = sample.w - page_w;
                        let slot_w = rail_w / 3.0;
                        let glyphs = [
                            (icons::HOUSE, true),
                            (icons::FOLDER, false),
                            (icons::GEAR, false),
                        ];
                        for (i, (glyph, active)) in glyphs.into_iter().enumerate() {
                            let cell =
                                Rect::new(sample.x + i as f32 * slot_w, sample.y, slot_w, sample.h);
                            if active {
                                let pill_w = 22.0_f32.min(slot_w - 4.0);
                                let pill_h = 18.0;
                                let pill = scene::rrect(
                                    cell.x + (cell.w - pill_w) * 0.5,
                                    cell.y + (cell.h - pill_h) * 0.5,
                                    pill_w,
                                    pill_h,
                                    4.0,
                                );
                                scene::fill(canvas, root, target.row_chosen, &pill);
                            }
                            let icon = engine.icon_layout(glyph, 12.5);
                            let (ix, iy) = scene::centre_in(&icon, cell);
                            let ink = if active { target.text } else { target.text_dim };
                            scene::draw_layout(canvas, root, &icon, ix, iy, Some(ink));
                        }
                        canvas.pop_layer();
                        scene::stroke(canvas, root, p.panel_border, theme::BORDER_W, &sample_shape);
                    }
                }

                // Contrast ratio badge pill
                let badge_rect = laid.preview_badge;
                let badge_shape = scene::rrect(
                    badge_rect.x,
                    badge_rect.y,
                    badge_rect.w,
                    badge_rect.h,
                    badge_rect.h * 0.5,
                );
                let (badge_fill, badge_ink) = if passes {
                    (p.success.multiply_alpha(0.14), p.success)
                } else {
                    (p.notice_bg, p.notice_fg)
                };
                scene::fill(canvas, root, badge_fill, &badge_shape);
                let text = badge_label(self.mode, ratio, passes);
                let badge_layout = engine.simple_layout(&text, theme::role::meta());
                let (bx, by) = scene::centre_in(&badge_layout, badge_rect);
                scene::draw_layout(canvas, root, &badge_layout, bx, by, Some(badge_ink));

                if let Some(fix) = laid.fix_button {
                    let fix_hot = fix.contains(self.pointer.0, self.pointer.1);
                    let ink = if fix_hot { p.text } else { p.notice_fg };
                    let fix_label = engine.simple_layout(FIX_LABEL, theme::role::meta());
                    let (fx, fy) = scene::centre_in(&fix_label, fix);
                    scene::draw_layout(canvas, root, &fix_label, fx, fy, Some(ink));
                }
            }

            if self.show_recents {
                self.draw_recents(canvas, root, engine, &laid);
            }
            // 6. Footer actions: Reset to default + Done
            let reset_hot = laid.reset_button.contains(self.pointer.0, self.pointer.1);
            ActionButton::new("Reset to default", ActionStyle::Ghost, None).draw(
                canvas,
                root,
                engine,
                laid.reset_button,
                reset_hot,
            );
            let done_hot = laid.done_button.contains(self.pointer.0, self.pointer.1);
            ActionButton::new("Done", ActionStyle::Primary, None).draw(
                canvas,
                root,
                engine,
                laid.done_button,
                done_hot,
            );
        });
    }

    fn recent_rects(row: Rect, index: usize) -> (Rect, Rect) {
        let pitch = row.w / history::LIMIT as f32;
        let side = crate::Swatch::SIZE;
        let swatch = Rect::new(
            row.x + index as f32 * pitch + 2.0,
            row.y + row.h - side,
            side,
            side,
        );
        let remove = Rect::new(swatch.x + side - 8.0, swatch.y - 8.0, 16.0, 16.0);
        (swatch, remove)
    }

    fn recent_hit(&self, laid: &ColorPopoverLayout, x: f32, y: f32) -> Option<(u32, bool)> {
        if !self.show_recents || !laid.recent.contains(x, y) {
            return None;
        }
        ColorHistory::current()
            .recent
            .into_iter()
            .enumerate()
            .find_map(|(i, rgb)| {
                let (swatch, remove) = Self::recent_rects(laid.recent, i);
                let deleting = remove.contains(x, y);
                (deleting || swatch.contains(x, y)).then_some((rgb, deleting))
            })
    }

    fn draw_recents(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        laid: &ColorPopoverLayout,
    ) {
        let p = theme::p();
        let (x, y) = self.pointer;
        for (i, rgb) in ColorHistory::current().recent.into_iter().enumerate() {
            let (swatch, remove) = Self::recent_rects(laid.recent, i);
            let hovered = swatch.contains(x, y) || remove.contains(x, y);
            crate::Swatch::draw(
                canvas,
                root,
                swatch,
                Some(theme::rgb_hex(rgb)),
                self.rgb() == rgb,
                hovered,
                false,
                1.0,
            );
            if hovered {
                let (cx, cy) = remove.centre();
                let circle = Circle::new((cx as f64, cy as f64), f64::from(remove.w * 0.5));
                scene::fill(
                    canvas,
                    root,
                    if remove.contains(x, y) {
                        p.hover_tint
                    } else {
                        p.panel_bg
                    },
                    &circle,
                );
                scene::stroke(canvas, root, p.control_border, theme::BORDER_W, &circle);
                let cross = engine.simple_layout("×", theme::role::meta());
                let (cx, cy) = scene::centre_in(&cross, remove);
                scene::draw_layout(canvas, root, &cross, cx, cy, Some(p.text));
            }
        }
    }

    fn finish_done(&self) -> ColorPopoverOutcome {
        if self.changed || self.initial.is_some() {
            ColorPopoverOutcome::Commit(self.rgb())
        } else {
            ColorPopoverOutcome::Cancel
        }
    }

    fn blur_hex(&mut self, engine: &mut TextEngine) {
        if self.hex_focused {
            self.hex_focused = false;
            self.hex_input.blur(engine);
            if self.hex_invalid {
                self.sync_hex_text(engine);
            }
        }
    }

    fn sync_hex_text(&mut self, engine: &mut TextEngine) {
        let formatted = format_hex_rgb(self.rgb());
        self.hex_input.set_text(engine, &formatted);
        self.hex_invalid = false;
    }

    fn apply_rgb(&mut self, engine: &mut TextEngine, rgb: u32, mark_changed: bool) {
        let (h, s, v) = rgb_to_hsv(rgb & 0xFF_FFFF);
        if s > 0.001 {
            self.h = h;
        }
        self.s = s;
        self.v = v;
        if mark_changed {
            self.changed = true;
        }
        self.sync_hex_text(engine);
    }

    fn set_sv_from_point(&mut self, engine: &mut TextEngine, sv: Rect, x: f32, y: f32) {
        self.s = ((x - sv.x) / sv.w.max(1.0)).clamp(0.0, 1.0);
        self.v = (1.0 - (y - sv.y) / sv.h.max(1.0)).clamp(0.0, 1.0);
        self.changed = true;
        self.sync_hex_text(engine);
    }

    fn set_hue_from_point(&mut self, engine: &mut TextEngine, hue: Rect, x: f32) {
        self.h = (((x - hue.x) / hue.w.max(1.0)).clamp(0.0, 1.0)) * 360.0;
        self.changed = true;
        self.sync_hex_text(engine);
    }
}

fn draw_thumb(canvas: &mut Scene, root: Affine, cx: f64, cy: f64, radius: f64, fill_color: Color) {
    scene::stroke(
        canvas,
        root,
        Color::BLACK.multiply_alpha(0.32),
        1.5,
        &Circle::new((cx, cy), radius + 1.2),
    );
    scene::fill(
        canvas,
        root,
        fill_color,
        &Circle::new((cx, cy), radius - 0.8),
    );
    scene::stroke(
        canvas,
        root,
        Color::WHITE,
        2.0,
        &Circle::new((cx, cy), radius),
    );
}

const RECENT_H: f32 = 30.0;

fn panel_height(recents: bool) -> f32 {
    PAD * 2.0
        + HEADER_H
        + SECTION_GAP
        + SV_H
        + SECTION_GAP
        + HUE_H
        + SECTION_GAP
        + HEX_H
        + SECTION_GAP
        + PREVIEW_H
        + if recents { RECENT_H + SECTION_GAP } else { 0.0 }
        + SECTION_GAP
        + ActionButton::H
}

fn badge_label(mode: ColorPopoverMode, ratio: f32, passes: bool) -> String {
    if passes {
        let prefix = match mode {
            ColorPopoverMode::Accent { .. } | ColorPopoverMode::Tile { .. } => "AA",
            ColorPopoverMode::Base { .. } => "UI",
        };
        format!("{prefix} · {ratio:.1}:1")
    } else {
        format!("{ratio:.1}:1")
    }
}

/// Convert an opaque sRGB [`Color`] to `0xRRGGBB`.
pub fn color_to_rgb(color: Color) -> u32 {
    let rgba = color.to_rgba8();
    (u32::from(rgba.r) << 16) | (u32::from(rgba.g) << 8) | u32::from(rgba.b)
}

/// Format `0xRRGGBB` as `#RRGGBB` uppercase.
pub fn format_hex_rgb(rgb: u32) -> String {
    format!("#{:06X}", rgb & 0xFF_FFFF)
}

/// Parse `#RRGGBB` or `RRGGBB` (case-insensitive, surrounding whitespace
/// ignored) into `0xRRGGBB`. Returns `None` for partial or malformed inputs.
pub fn parse_hex_rgb(input: &str) -> Option<u32> {
    let trimmed = input.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

/// Convert `0xRRGGBB` to `(h, s, v)` where `h` is in `[0.0, 360.0)` and `s`, `v`
/// are in `[0.0, 1.0]`.
pub fn rgb_to_hsv(rgb: u32) -> (f32, f32, f32) {
    let r = ((rgb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xFF) as f32 / 255.0;
    let b = (rgb & 0xFF) as f32 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta <= f32::EPSILON {
        0.0
    } else if (max - r).abs() <= f32::EPSILON {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= f32::EPSILON {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let s = if max <= f32::EPSILON {
        0.0
    } else {
        delta / max
    };
    (h.rem_euclid(360.0), s.clamp(0.0, 1.0), max.clamp(0.0, 1.0))
}

/// Convert `(h, s, v)` (`h` in degrees, `s` and `v` in `[0.0, 1.0]`) to
/// `0xRRGGBB`.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);

    let c = v * s;
    let sector = h / 60.0;
    let x = c * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    let m = v - c;

    let (r1, g1, b1) = if sector < 1.0 {
        (c, x, 0.0)
    } else if sector < 2.0 {
        (x, c, 0.0)
    } else if sector < 3.0 {
        (0.0, c, x)
    } else if sector < 4.0 {
        (0.0, x, c)
    } else if sector < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };

    let to_u8 = |channel: f32| ((channel + m).clamp(0.0, 1.0) * 255.0).round() as u32;
    (to_u8(r1) << 16) | (to_u8(g1) << 8) | to_u8(b1)
}

/// Nudge `rgb` by the smallest lightness/saturation adjustment that preserves
/// hue and satisfies `mode`'s WCAG contrast target.
pub fn fix_contrast(rgb: u32, mode: ColorPopoverMode) -> u32 {
    let rgb = rgb & 0xFF_FFFF;
    if mode.contrast_ratio(rgb) >= mode.min_contrast() {
        return rgb;
    }
    let target = mode.min_contrast() + FIX_HEADROOM;
    let (h, s, v) = rgb_to_hsv(rgb);
    // Light Accent (white text) and Dark Base (light rail icons) need a darker
    // fill; Dark Accent (dark text) and Light Base (dark rail icons) need a
    // lighter fill.
    let needs_darker = matches!(
        mode,
        ColorPopoverMode::Accent { dark: false } | ColorPopoverMode::Base { dark: true }
    );

    if needs_darker {
        // Binary search the highest V in [0.0, v] that passes.
        let mut lo = 0.0_f32;
        let mut hi = v;
        let mut best = 0x00_0000;
        for _ in 0..24 {
            let mid = (lo + hi) * 0.5;
            let candidate = hsv_to_rgb(h, s, mid);
            if mode.contrast_ratio(candidate) >= target {
                best = candidate;
                lo = mid;
            } else {
                hi = mid;
            }
        }
        best
    } else {
        // First try pushing V upward to 1.0 while keeping saturation intact.
        if mode.contrast_ratio(hsv_to_rgb(h, s, 1.0)) >= target {
            let mut lo = v;
            let mut hi = 1.0_f32;
            let mut best = hsv_to_rgb(h, s, 1.0);
            for _ in 0..24 {
                let mid = (lo + hi) * 0.5;
                let candidate = hsv_to_rgb(h, s, mid);
                if mode.contrast_ratio(candidate) >= target {
                    best = candidate;
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            return best;
        }
        // If even V = 1.0 is too dark for this hue (for example deep pure blue
        // against dark text), ease saturation down at V = 1.0 to the highest
        // colorful saturation that passes.
        let mut lo = 0.0_f32;
        let mut hi = s;
        let mut best = 0xFF_FFFF;
        for _ in 0..24 {
            let mid = (lo + hi) * 0.5;
            let candidate = hsv_to_rgb(h, mid, 1.0);
            if mode.contrast_ratio(candidate) >= target {
                best = candidate;
                lo = mid;
            } else {
                hi = mid;
            }
        }
        best
    }
}

#[cfg(test)]
mod tests;
