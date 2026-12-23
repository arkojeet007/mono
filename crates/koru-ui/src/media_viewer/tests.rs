// SPDX-License-Identifier: MPL-2.0

//! The viewer's geometry and its input, on a drawing of a known size. The
//! drawing is empty — the viewer never looks inside one, only at its size —
//! and the window is 900 × 600, so the stage above the toolbar's band is
//! 900 × 516 and the numbers below can be checked by hand.
//!
//! The diagram tests came with the viewer from `koru-document`
//! (`diagram_viewer`) and assert what they asserted there; the bitmap stage,
//! the action set and the semantics are tested after them.

use std::sync::Arc;

use koru_diagram::{Counts, DiagramScene, FlowchartScene, Kind as DiagramKind, SceneBody};
use koru_draw::diagram::PreparedDiagram;
use vello::kurbo::Rect;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::*;
use koru_draw::text::TextEngine;

const VIEWPORT: (f32, f32) = (900.0, 600.0);
/// The stage's height: the window above the toolbar's band.
const STAGE_H: f32 = 600.0 - STAGE_BOTTOM;

fn prepared(width: f64, height: f64) -> Arc<PreparedDiagram> {
    Arc::new(PreparedDiagram::new(Arc::new(DiagramScene {
        kind: DiagramKind::Flowchart,
        bounds: Rect::new(0.0, 0.0, width, height),
        counts: Counts::Flowchart {
            nodes: 0,
            edges: 0,
            groups: 0,
        },
        acc_title: None,
        acc_descr: None,
        body: SceneBody::Flowchart(FlowchartScene {
            nodes: Vec::new(),
            edges: Vec::new(),
            clusters: Vec::new(),
        }),
    })))
}

fn viewer(width: f64, height: f64) -> MediaViewer {
    MediaViewer::open(
        Stage::Diagram(prepared(width, height)),
        ViewerOptions {
            actions: ActionSet::DIAGRAM,
            title: String::new(),
        },
        VIEWPORT,
    )
}

fn named(key: NamedKey) -> Key {
    Key::Named(key)
}

fn ch(s: &str) -> Key {
    Key::Character(s.into())
}

fn close_to(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

// ------------------------------------------------------------- opening

/// The stage is the window less the toolbar's band: the bar's height with
/// the same air above it as below, so the bar never sits on the drawing.
#[test]
fn the_stage_stops_above_the_toolbars_band() {
    let v = viewer(400.0, 300.0);
    let stage = v.stage_rect();
    assert_eq!((stage.x, stage.y, stage.w), (0.0, 0.0, 900.0));
    assert_eq!(stage.h, STAGE_H);
    let bar = v.toolbar_rect();
    assert!(
        stage.y + stage.h + TOOLBAR_BOTTOM <= bar.y + 0.01,
        "the bar's air above it is outside the stage: {} vs {}",
        stage.h,
        bar.y
    );
}

/// A drawing that fits opens at natural size, centred in the stage; one
/// that does not opens fitted, so it is seen whole before it is zoomed into.
#[test]
fn opens_at_natural_size_when_it_fits_and_fitted_when_it_does_not() {
    let small = viewer(400.0, 300.0);
    assert_eq!(small.zoom(), 1.0);
    assert_eq!(small.pan(), (0.0, 0.0));
    let rect = small.picture_rect();
    assert!(
        close_to(rect.x, 250.0) && close_to(rect.y, (STAGE_H - 300.0) * 0.5),
        "{rect:?}"
    );
    assert!(!small.draggable());

    let large = viewer(2000.0, 1000.0);
    // 804 / 2000 is the tighter of the two fits (420 / 1000 the other).
    assert!((large.zoom() - 0.402).abs() < 1e-6, "{}", large.zoom());
    assert_eq!(large.pan(), (0.0, 0.0));
    let rect = large.picture_rect();
    assert!(
        rect.x >= FIT_MARGIN - 0.01 && rect.y >= FIT_MARGIN - 0.01,
        "{rect:?}"
    );
    assert!(
        rect.y + rect.h <= STAGE_H - FIT_MARGIN + 0.01,
        "fitted inside the stage, clear of the bar: {rect:?}"
    );
    assert!(!large.draggable(), "fitted, so nothing to drag");
}

/// A drawing with no size — a scene with nothing in it — opens at 1 and
/// breaks no arithmetic.
#[test]
fn an_empty_drawing_opens_at_natural_size() {
    let empty = viewer(0.0, 0.0);
    assert_eq!(empty.zoom(), 1.0);
    assert_eq!(empty.fit_zoom(), 1.0);
    assert_eq!(empty.percent_label(), "100%");
}

// ---------------------------------------------------------------- zoom

/// A step in multiplies by the step, a step out divides, both clamped,
/// and the label prints a whole percentage.
#[test]
fn zoom_steps_are_multiplicative_and_bounded() {
    let mut v = viewer(400.0, 300.0);
    v.zoom_in();
    assert_eq!(v.zoom(), ZOOM_STEP);
    assert_eq!(v.percent_label(), "125%");
    v.zoom_out();
    assert_eq!(v.zoom(), 1.0);
    for _ in 0..100 {
        v.zoom_in();
    }
    assert_eq!(v.zoom(), ZOOM_MAX);
    for _ in 0..100 {
        v.zoom_out();
    }
    assert_eq!(v.zoom(), ZOOM_MIN);
    assert_eq!(v.percent_label(), "10%");
}

/// Zooming around a point keeps that point of the drawing under the
/// anchor — once the drawing overflows the stage. While it still fits it
/// is centred whatever the anchor, which is what keeps a small drawing from
/// wandering off centre as it is zoomed; the clamp is the one rule.
#[test]
fn zooming_keeps_the_point_under_the_anchor_still() {
    // Fits: centred, anchor or no anchor.
    let mut v = viewer(400.0, 300.0);
    v.zoom_to(ZOOM_STEP, (250.0, 150.0));
    let rect = v.picture_rect();
    assert!(
        close_to(rect.x, 200.0) && close_to(rect.y, (STAGE_H - 375.0) * 0.5),
        "{rect:?}"
    );
    assert_eq!(v.pan(), (0.0, 0.0));

    // Overflows: the drawing point under (100, 100) at natural size is
    // (650, 342) of the drawing; at 2× it is still under (100, 100).
    let mut v = viewer(2000.0, 1000.0);
    v.actual_size();
    let rect = v.picture_rect();
    assert!(
        close_to(rect.x, -550.0) && close_to(rect.y, -242.0),
        "{rect:?}"
    );
    v.zoom_to(2.0, (100.0, 100.0));
    let rect = v.picture_rect();
    assert!(
        close_to(rect.x, -1200.0) && close_to(rect.y, -584.0),
        "{rect:?}"
    );
    assert_eq!(rect.w, 4000.0);

    // And around the stage's centre, the drawing's centre stays put.
    let mut v = viewer(2000.0, 1000.0);
    v.zoom_to(1.0, (450.0, STAGE_H * 0.5));
    let rect = v.picture_rect();
    assert!(close_to(rect.x + rect.w * 0.5, 450.0), "{rect:?}");
    assert!(close_to(rect.y + rect.h * 0.5, STAGE_H * 0.5), "{rect:?}");
}

/// Actual size and fit both land centred, whatever the pan was.
#[test]
fn actual_size_and_fit_recentre() {
    let mut v = viewer(2000.0, 1000.0);
    v.actual_size();
    assert_eq!(v.zoom(), 1.0);
    assert_eq!(v.pan(), (0.0, 0.0));
    assert!(v.draggable(), "2000 wide in a 900 stage");
    v.mouse_down(450.0, 300.0);
    v.mouse_move(350.0, 250.0);
    v.mouse_up();
    assert_ne!(v.pan(), (0.0, 0.0), "dragged off centre");
    v.fit();
    assert_eq!(v.pan(), (0.0, 0.0));
    assert!((v.zoom() - 0.402).abs() < 1e-6);
}

/// `Ctrl`+wheel zooms around the pointer; a notch away is a step in, a
/// notch back a step out, and a pixel delta of a hundred is one step too.
#[test]
fn the_zoom_wheel_zooms_around_the_pointer() {
    let mut v = viewer(2000.0, 1000.0);
    v.actual_size();
    v.zoom_wheel(MouseScrollDelta::LineDelta(0.0, 1.0), 100.0, 100.0);
    assert_eq!(v.zoom(), ZOOM_STEP);
    let rect = v.picture_rect();
    assert!(
        close_to(rect.x, -712.5) && close_to(rect.y, -327.5),
        "{rect:?}"
    );
    v.zoom_wheel(MouseScrollDelta::LineDelta(0.0, -1.0), 100.0, 100.0);
    assert!((v.zoom() - 1.0).abs() < 1e-9);
    let rect = v.picture_rect();
    assert!(
        close_to(rect.x, -550.0) && close_to(rect.y, -242.0),
        "back where it was: {rect:?}"
    );
    v.zoom_wheel(
        MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, 100.0)),
        450.0,
        300.0,
    );
    assert!((v.zoom() - ZOOM_STEP).abs() < 1e-9);
    // Nothing from nothing.
    v.zoom_wheel(MouseScrollDelta::LineDelta(0.0, 0.0), 450.0, 300.0);
    assert!((v.zoom() - ZOOM_STEP).abs() < 1e-9);
}

/// The display-zoom chords, offered to the viewer, move the drawing.
#[test]
fn the_zoom_chords_are_the_viewers() {
    let mut v = viewer(400.0, 300.0);
    v.zoom_key(ZoomKey::In);
    assert_eq!(v.zoom(), ZOOM_STEP);
    v.zoom_key(ZoomKey::Out);
    assert_eq!(v.zoom(), 1.0);
    v.zoom_key(ZoomKey::In);
    v.zoom_key(ZoomKey::ActualSize);
    assert_eq!(v.zoom(), 1.0);
}

// ----------------------------------------------------------------- pan

/// A drawing that overflows can be dragged until its edge meets the
/// stage's and no further — its bottom edge stops above the toolbar's
/// band, never under the bar; one that fits does not move at all.
#[test]
fn a_drag_is_clamped_to_the_overflow() {
    let mut v = viewer(2000.0, 1000.0);
    v.actual_size();
    assert!(v.draggable());
    // Overflow: 1100 wide, 484 tall; half of each is the reach.
    assert_eq!(v.mouse_down(450.0, 300.0), Outcome::Handled);
    assert!(v.mouse_move(450.0 + 5000.0, 300.0 + 5000.0));
    assert_eq!(v.pan(), (550.0, 242.0));
    let rect = v.picture_rect();
    assert!(close_to(rect.x, 0.0) && close_to(rect.y, 0.0), "{rect:?}");
    assert!(v.mouse_move(450.0 - 5000.0, 300.0 - 5000.0));
    assert_eq!(v.pan(), (-550.0, -242.0));
    let rect = v.picture_rect();
    assert!(close_to(rect.x + rect.w, 900.0), "{rect:?}");
    assert!(close_to(rect.y + rect.h, STAGE_H), "{rect:?}");
    assert!(
        rect.y + rect.h + TOOLBAR_BOTTOM <= v.toolbar_rect().y + 0.01,
        "the last row of the drawing is clear of the bar"
    );
    assert_eq!(v.mouse_up(), Outcome::Handled, "a drag is not a dismissal");

    let mut small = viewer(400.0, 300.0);
    small.mouse_down(450.0, 300.0);
    small.mouse_move(650.0, 500.0);
    assert_eq!(small.pan(), (0.0, 0.0), "a drawing that fits stays centred");
    assert_eq!(small.mouse_up(), Outcome::Handled);
}

/// The wheel scrolls a drawing that overflows, a notch at a time: wheeling
/// down reveals the lower part, as on a page; a pixel delta is itself;
/// `Shift` turns the wheel sideways and `Alt` turns a sideways one upright;
/// a drawing that fits does not move, and says so.
#[test]
fn the_plain_wheel_scrolls_the_drawing() {
    use super::WheelAxis::{AsTurned, Sideways, UpAndDown};
    let mut v = viewer(2000.0, 1000.0);
    v.actual_size();
    // Down a notch: the drawing moves up, so its lower part comes into view.
    assert!(v.pan_wheel(MouseScrollDelta::LineDelta(0.0, -1.0), AsTurned));
    assert_eq!(v.pan(), (0.0, -PAN_LINE));
    assert!(v.pan_wheel(MouseScrollDelta::LineDelta(0.0, 1.0), AsTurned));
    assert_eq!(v.pan(), (0.0, 0.0));
    // A horizontal wheel moves it sideways; `Shift` makes a vertical one do.
    assert!(v.pan_wheel(MouseScrollDelta::LineDelta(-1.0, 0.0), AsTurned));
    assert_eq!(v.pan(), (-PAN_LINE, 0.0));
    assert!(v.pan_wheel(MouseScrollDelta::LineDelta(0.0, 1.0), Sideways));
    assert_eq!(v.pan(), (0.0, 0.0));
    // `Alt` makes a sideways wheel scroll up and down.
    assert!(v.pan_wheel(MouseScrollDelta::LineDelta(-1.0, 0.0), UpAndDown));
    assert_eq!(v.pan(), (0.0, -PAN_LINE));
    assert!(v.pan_wheel(MouseScrollDelta::LineDelta(0.0, 1.0), UpAndDown));
    assert_eq!(v.pan(), (0.0, 0.0));
    // The modifiers decide the axis: `Shift` over `Alt`, neither as turned.
    use winit::keyboard::ModifiersState;
    assert_eq!(
        super::WheelAxis::from_mods(ModifiersState::SHIFT | ModifiersState::ALT),
        Sideways
    );
    assert_eq!(super::WheelAxis::from_mods(ModifiersState::ALT), UpAndDown);
    assert_eq!(
        super::WheelAxis::from_mods(ModifiersState::empty()),
        AsTurned
    );
    // A trackpad's pixels are pixels.
    assert!(v.pan_wheel(
        MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(0.0, -30.0)),
        AsTurned
    ));
    assert_eq!(v.pan(), (0.0, -30.0));
    // Clamped like a drag: a long scroll stops at the edge.
    for _ in 0..100 {
        v.pan_wheel(MouseScrollDelta::LineDelta(0.0, -1.0), AsTurned);
    }
    assert_eq!(v.pan(), (0.0, -242.0));
    assert!(
        !v.pan_wheel(MouseScrollDelta::LineDelta(0.0, -1.0), AsTurned),
        "at the edge, nothing moves and no frame is asked for"
    );
    // The zoom is untouched throughout.
    assert_eq!(v.zoom(), 1.0);

    let mut small = viewer(400.0, 300.0);
    assert!(!small.pan_wheel(MouseScrollDelta::LineDelta(0.0, -1.0), AsTurned));
    assert_eq!(small.pan(), (0.0, 0.0));
}

/// The arrow keys step a drawing that overflows, in the direction of the
/// arrow — down shows more of the bottom — and do nothing to one that fits.
#[test]
fn the_arrow_keys_step_the_drawing() {
    let mut v = viewer(2000.0, 1000.0);
    v.actual_size();
    assert_eq!(
        v.key(&named(NamedKey::ArrowDown), None, NONE),
        Outcome::Handled
    );
    assert_eq!(v.pan(), (0.0, -PAN_KEY));
    v.key(&named(NamedKey::ArrowUp), None, NONE);
    assert_eq!(v.pan(), (0.0, 0.0));
    v.key(&named(NamedKey::ArrowRight), None, NONE);
    assert_eq!(v.pan(), (-PAN_KEY, 0.0));
    v.key(&named(NamedKey::ArrowLeft), None, NONE);
    assert_eq!(v.pan(), (0.0, 0.0));

    let mut small = viewer(400.0, 300.0);
    small.key(&named(NamedKey::ArrowDown), None, NONE);
    assert_eq!(small.pan(), (0.0, 0.0));
}

/// A press that does not travel is not a drag: the pan is untouched and
/// the pointer keeps the open hand rather than the closed one.
#[test]
fn a_press_within_the_slop_is_not_a_drag() {
    let mut v = viewer(2000.0, 1000.0);
    v.actual_size();
    v.mouse_down(450.0, 300.0);
    assert!(!v.mouse_move(451.0, 301.0));
    assert_eq!(v.pan(), (0.0, 0.0));
    assert_eq!(v.cursor(), CursorIcon::Grab);
    v.mouse_move(480.0, 300.0);
    assert_eq!(v.cursor(), CursorIcon::Grabbing);
}

/// The window growing or shrinking keeps the zoom and re-clamps the pan.
#[test]
fn a_resize_reclamps_the_pan() {
    let mut v = viewer(2000.0, 1000.0);
    v.actual_size();
    v.mouse_down(450.0, 300.0);
    v.mouse_move(5000.0, 5000.0);
    v.mouse_up();
    assert_eq!(v.pan(), (550.0, 242.0));
    v.set_viewport(2000.0, 1100.0);
    assert_eq!(v.zoom(), 1.0);
    assert_eq!(
        v.pan(),
        (0.0, 0.0),
        "it fits the stage now, so it is centred"
    );
}

// ------------------------------------------------------------- toolbar

/// The toolbar sits at the bottom centre, its six buttons in order with the
/// percent between the zoom pair, and each answers its own action.
#[test]
fn the_toolbar_buttons_are_where_they_are_drawn() {
    let v = viewer(400.0, 300.0);
    let bar = v.toolbar_rect();
    assert!(close_to(bar.x + bar.w * 0.5, 450.0), "{bar:?}");
    assert_eq!(bar.y + bar.h, 600.0 - TOOLBAR_BOTTOM);
    let group = v.buttons();
    let buttons = group.buttons();
    assert_eq!(buttons.len(), 6);
    let centre = |rect: koru_draw::geometry::Rect| (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
    let expect = [
        Action::ZoomOut,
        Action::ZoomIn,
        Action::Fit,
        Action::Copy,
        Action::SaveAs,
        Action::Close,
    ];
    for (button, action) in buttons.iter().zip(expect) {
        let (x, y) = centre(button.rect());
        assert_eq!(v.action_at(x, y), Some(action));
        assert!(bar.contains(x, y));
    }
    // Left to right, no overlap, and room for the percent after zoom-out.
    for pair in buttons.windows(2) {
        assert!(pair[0].rect().x + pair[0].rect().w <= pair[1].rect().x);
    }
    assert!(buttons[1].rect().x - (buttons[0].rect().x + buttons[0].rect().w) >= PERCENT_W);
    // Between two buttons is the bar, not a button.
    let (x, y) = centre(v.percent_rect());
    assert_eq!(v.action_at(x, y), None);
    assert!(bar.contains(x, y));
}

/// Each button does what it says, and the three that need the shell say so
/// in the outcome rather than doing anything here.
#[test]
fn toolbar_actions_act_or_ask() {
    let mut v = viewer(400.0, 300.0);
    assert_eq!(v.act(Action::ZoomIn), Outcome::Handled);
    assert_eq!(v.zoom(), ZOOM_STEP);
    assert_eq!(v.act(Action::ZoomOut), Outcome::Handled);
    assert_eq!(v.zoom(), 1.0);
    assert_eq!(v.act(Action::Fit), Outcome::Handled);
    assert_eq!(v.act(Action::Copy), Outcome::Copy);
    assert_eq!(v.act(Action::SaveAs), Outcome::SaveAs);
    assert_eq!(v.act(Action::Close), Outcome::Close);
}

/// A copy confirms at once, the way every copy icon does: the button's
/// glyph turns to the check, the viewer asks for frames while it morphs
/// and a tick when the hold ends, and the glyph returns to copy after.
#[test]
fn a_copy_confirms_with_the_check_and_returns() {
    let mut v = viewer(400.0, 300.0);
    assert_eq!(v.copy_glyph(), icons::COPY);
    assert!(v.maintenance_deadline().is_none());
    assert_eq!(v.act(Action::Copy), Outcome::Copy);
    assert_eq!(v.copy_glyph(), icons::CHECK);
    let copy = v.buttons().buttons()[3].glyph();
    assert_eq!(copy, icons::CHECK, "the toolbar shows the check");
    assert!(v.animating(Instant::now()));
    let deadline = v.maintenance_deadline().expect("the hold ends sometime");
    // Past the hold and the morph back: copy again.
    let after = deadline + std::time::Duration::from_millis(1);
    v.maintain(after);
    v.maintain(after + std::time::Duration::from_millis(theme::GLYPH_MORPH_MS as u64));
    assert_eq!(v.copy_glyph(), icons::COPY);
    assert!(v.maintenance_deadline().is_none());
}

/// Hovering a button lights it and asks for a frame; moving off it asks
/// for one more and no further.
#[test]
fn hover_over_a_button_is_reported_once_each_way() {
    let mut v = viewer(400.0, 300.0);
    let close = v.buttons().buttons()[5].rect();
    let (x, y) = (close.x + close.w * 0.5, close.y + close.h * 0.5);
    assert!(v.mouse_move(x, y));
    assert_eq!(v.cursor(), crate::cursor::PRESS);
    assert!(!v.mouse_move(x + 1.0, y));
    assert!(v.mouse_move(10.0, 10.0));
    assert_eq!(v.cursor(), crate::cursor::IDLE);
    assert!(!v.mouse_move(11.0, 10.0));
}

// --------------------------------------------------------------- input

/// A press on the dimmed page closes on release; one on the toolbar's
/// background does nothing; one on a button acts at once.
#[test]
fn a_click_on_the_scrim_closes_and_one_on_the_bar_does_not() {
    let mut v = viewer(400.0, 300.0);
    assert_eq!(v.mouse_down(10.0, 10.0), Outcome::Handled);
    assert_eq!(v.mouse_up(), Outcome::Close);

    let mut v = viewer(400.0, 300.0);
    let (x, y) = {
        let r = v.percent_rect();
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    };
    assert_eq!(v.mouse_down(x, y), Outcome::Handled);
    assert_eq!(v.mouse_up(), Outcome::Handled);

    let close = v.buttons().buttons()[5].rect();
    assert_eq!(
        v.mouse_down(close.x + close.w * 0.5, close.y + close.h * 0.5),
        Outcome::Close
    );
}

/// `Esc` closes; `+`, `=` and `-` zoom with or without the primary
/// modifier; `0` returns to natural size; `Ctrl+C` asks for a copy and
/// confirms it; the registered save chord asks for a save; anything else
/// is swallowed.
#[test]
fn keys_zoom_close_copy_and_save() {
    let mut v = viewer(400.0, 300.0);
    assert_eq!(v.key(&named(NamedKey::Escape), None, NONE), Outcome::Close);
    assert_eq!(v.key(&ch("+"), Some("+"), NONE), Outcome::Handled);
    assert_eq!(v.zoom(), ZOOM_STEP);
    // `+` is Shift+`=` on most layouts, so Shift is let through.
    assert_eq!(
        v.key(&ch("+"), Some("+"), ModifiersState::SHIFT),
        Outcome::Handled
    );
    assert_eq!(v.zoom(), ZOOM_STEP * ZOOM_STEP);
    assert_eq!(v.key(&ch("-"), Some("-"), NONE), Outcome::Handled);
    assert_eq!(v.key(&ch("-"), Some("-"), NONE), Outcome::Handled);
    assert_eq!(v.zoom(), 1.0);
    assert_eq!(
        v.key(&ch("="), Some("="), koru_keys::PRIMARY),
        Outcome::Handled
    );
    assert_eq!(v.zoom(), ZOOM_STEP);
    assert_eq!(
        v.key(&ch("0"), Some("0"), koru_keys::PRIMARY),
        Outcome::Handled
    );
    assert_eq!(v.zoom(), 1.0);
    assert_eq!(
        v.key(&ch("c"), Some("c"), koru_keys::PRIMARY),
        Outcome::Copy
    );
    assert_eq!(v.copy_glyph(), icons::CHECK, "confirmed at once");
    assert_eq!(
        v.key(
            &ch("x"),
            Some("x"),
            koru_keys::PRIMARY | ModifiersState::SHIFT
        ),
        Outcome::SaveAs
    );
    // A letter that means nothing here is still the viewer's.
    assert_eq!(v.key(&ch("q"), Some("q"), NONE), Outcome::Handled);
    assert_eq!(v.key(&named(NamedKey::Enter), None, NONE), Outcome::Handled);
}

const NONE: ModifiersState = ModifiersState::empty();

/// A double click on the drawing goes to fit from natural size and back;
/// on the toolbar it does nothing.
#[test]
fn a_double_click_toggles_natural_size_and_fit() {
    let mut v = viewer(2000.0, 1000.0);
    assert!((v.zoom() - 0.402).abs() < 1e-6, "opened fitted");
    assert_eq!(v.double_click(450.0, 300.0), Outcome::Handled);
    assert_eq!(v.zoom(), 1.0, "to natural size");
    assert_eq!(v.double_click(450.0, 300.0), Outcome::Handled);
    assert!((v.zoom() - 0.402).abs() < 1e-6, "and back to fit");
    let bar = v.toolbar_rect();
    assert_eq!(v.double_click(bar.x + 1.0, bar.y + 1.0), Outcome::Handled);
    assert!(
        (v.zoom() - 0.402).abs() < 1e-6,
        "the bar is not the drawing"
    );
}

// -------------------------------------------------------------- bitmap

/// A picture `w` × `h` pixels, one colour; its levels are built here as a
/// worker would build them.
fn picture(w: u32, h: u32) -> Arc<ViewerImage> {
    let rgba = image::RgbaImage::from_pixel(w, h, image::Rgba([40, 80, 120, 255]));
    Arc::new(ViewerImage::from_rgba(rgba, (w, h)).expect("a picture"))
}

fn bitmap_viewer(w: u32, h: u32) -> MediaViewer {
    MediaViewer::open(
        Stage::Bitmap {
            image: picture(w, h),
        },
        ViewerOptions {
            actions: ActionSet::PICTURE,
            title: "shot.png".into(),
        },
        VIEWPORT,
    )
}

/// A picture is measured in its own pixels: one that fits opens at 100%,
/// centred and unpadded; one that does not opens fitted, as a drawing does.
#[test]
fn a_picture_opens_at_natural_size_or_fitted() {
    let small = bitmap_viewer(400, 300);
    assert_eq!(small.zoom(), 1.0);
    let rect = small.picture_rect();
    assert!(
        close_to(rect.x, 250.0) && close_to(rect.y, (STAGE_H - 300.0) * 0.5),
        "{rect:?}"
    );
    assert_eq!(
        small.card_rect(),
        rect,
        "a bitmap sits on its card unpadded"
    );

    let large = bitmap_viewer(4000, 2000);
    // 804 / 4000 against 420 / 2000: the width is the tighter fit.
    assert!((large.zoom() - 0.201).abs() < 1e-6, "{}", large.zoom());
    let rect = large.picture_rect();
    assert!(rect.x >= FIT_MARGIN - 0.01 && rect.y + rect.h <= STAGE_H - FIT_MARGIN + 0.01);
    assert!(!large.draggable());
}

/// 100% is one picture pixel to one logical pixel, the wheel zooms around
/// the pointer, and a drag stops where the picture's edge meets the stage's.
#[test]
fn a_picture_zooms_around_the_anchor_and_pans_within_its_overflow() {
    let mut v = bitmap_viewer(2000, 1000);
    v.actual_size();
    let rect = v.picture_rect();
    assert_eq!((rect.w, rect.h), (2000.0, 1000.0));
    v.zoom_to(2.0, (100.0, 100.0));
    let rect = v.picture_rect();
    assert!(
        close_to(rect.x, -1200.0) && close_to(rect.y, -584.0),
        "the point under (100, 100) stayed there: {rect:?}"
    );
    v.actual_size();
    v.mouse_down(450.0, 300.0);
    v.mouse_move(5000.0, 5000.0);
    v.mouse_up();
    assert_eq!(v.pan(), (550.0, 242.0));
    let rect = v.picture_rect();
    assert!(close_to(rect.x, 0.0) && close_to(rect.y, 0.0), "{rect:?}");
}

/// The levels halve from the base down to a thumbnail's size; a picture
/// larger than the GPU's texture limit is capped, keeping its shape and its
/// natural size.
#[test]
fn a_picture_builds_halving_levels_and_is_capped_to_the_texture() {
    let image = picture(1000, 500);
    assert_eq!(image.natural_size(), (1000, 500));
    let widths: Vec<u32> = (0..image.levels())
        .map(|level| image.level(level).image.width)
        .collect();
    assert_eq!(widths, vec![1000, 500, 250, 125]);

    let wide = picture(MAX_TEXTURE_EDGE + 808, 90);
    assert_eq!(wide.natural_size(), (MAX_TEXTURE_EDGE + 808, 90));
    let base = wide.level(0);
    assert_eq!(base.image.width, MAX_TEXTURE_EDGE);
    assert_eq!(base.image.height, 81, "the shape is kept");
}

/// Below 100% the smallest level still at least as wide as the picture on
/// screen is drawn — never one stretched up; at 100% and above, the base.
#[test]
fn the_level_drawn_is_the_smallest_that_still_covers_the_screen() {
    let image = picture(1000, 500);
    assert_eq!(image.level_for(1000.0), 0);
    assert_eq!(image.level_for(2000.0), 0, "above 100%: the base");
    assert_eq!(image.level_for(501.0), 0, "500 would be stretched");
    assert_eq!(image.level_for(500.0), 1);
    assert_eq!(image.level_for(260.0), 1);
    assert_eq!(image.level_for(250.0), 2);
    assert_eq!(image.level_for(10.0), 3, "the smallest kept");
}

/// Decoding sniffs the format and keeps the file's size; bytes that are
/// not a picture, or one over the limits, decode to nothing.
#[test]
fn decoding_reads_a_picture_and_refuses_what_is_not_one() {
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(image::RgbaImage::new(300, 200))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let decoded = ViewerImage::decode(&png, image::Limits::default()).expect("a PNG");
    assert_eq!(decoded.natural_size(), (300, 200));
    assert!(ViewerImage::decode(b"MZ not a picture", image::Limits::default()).is_none());
    let mut tight = image::Limits::default();
    tight.max_image_width = Some(100);
    assert!(ViewerImage::decode(&png, tight).is_none());
}

// ----------------------------------------------------------- actions

/// A picture's toolbar is zoom, fit, copy, save, open in external app and
/// close, and its copy and save chords answer. A diagram's has no open.
#[test]
fn the_action_set_decides_the_toolbar_and_the_chords() {
    let mut v = bitmap_viewer(400, 300);
    let actions: Vec<Action> = v
        .semantics(Lang::En)
        .buttons
        .iter()
        .map(|b| b.action)
        .collect();
    assert_eq!(
        actions,
        vec![
            Action::ZoomOut,
            Action::ZoomIn,
            Action::Fit,
            Action::Copy,
            Action::SaveAs,
            Action::OpenExternally,
            Action::Close
        ]
    );
    let open = v.buttons().buttons()[5].rect();
    assert_eq!(
        v.mouse_down(open.x + open.w * 0.5, open.y + open.h * 0.5),
        Outcome::OpenExternally
    );
    assert_eq!(
        v.key(&ch("c"), Some("c"), koru_keys::PRIMARY),
        Outcome::Copy,
        "a picture copies"
    );
    assert_eq!(v.copy_glyph(), icons::CHECK, "and the copy is confirmed");
    assert_eq!(v.act(Action::SaveAs), Outcome::SaveAs);

    // A diagram offers no open: one button fewer than a picture's seven.
    let mut diagram = viewer(400.0, 300.0);
    assert!(diagram.toolbar_rect().w < v.toolbar_rect().w);
    assert_eq!(diagram.act(Action::OpenExternally), Outcome::Handled);
    // A host can still offer less.
    let mut bare = MediaViewer::open(
        Stage::Bitmap {
            image: picture(400, 300),
        },
        ViewerOptions {
            actions: ActionSet::PICTURE
                .without(Action::Copy)
                .without(Action::SaveAs),
            title: String::new(),
        },
        VIEWPORT,
    );
    assert_eq!(
        bare.key(&ch("c"), Some("c"), koru_keys::PRIMARY),
        Outcome::Handled,
        "no copy on offer"
    );
    assert_eq!(bare.act(Action::SaveAs), Outcome::Handled);
}

/// Hovering a button names it in a tooltip once the shared hover delay has
/// passed — with its chord where it has one — and moving off takes it away.
#[test]
fn a_hovered_button_names_itself_in_a_tooltip() {
    let mut v = bitmap_viewer(400, 300);
    let copy = v.buttons().buttons()[3].rect();
    assert!(v.mouse_move(copy.x + copy.w * 0.5, copy.y + copy.h * 0.5));
    assert_eq!(v.tooltip_label(), Some("Copy"));
    let shows = v
        .maintenance_deadline()
        .expect("the tooltip waits its delay");
    assert!(v.maintain(shows));
    assert!(v.animating(shows), "and fades in");

    // Straight to the next button: the tooltip follows, warm.
    let save = v.buttons().buttons()[4].rect();
    assert!(v.mouse_move(save.x + save.w * 0.5, save.y + save.h * 0.5));
    assert_eq!(v.tooltip_label(), Some("Save as"));

    // Every button has words in every language.
    for lang in Lang::ALL {
        for (action, _) in v.layout() {
            assert!(!action.label(lang).trim().is_empty(), "{lang:?} {action:?}");
        }
    }

    // Pressing a button dismisses its name at once.
    assert_eq!(
        v.mouse_down(save.x + save.w * 0.5, save.y + save.h * 0.5),
        Outcome::SaveAs
    );
    assert_eq!(v.tooltip_label(), None);
}

/// A right-click on the picture opens a menu of copy and save — the
/// toolbar's own — at the pointer; choosing a row does what the button
/// does and closes the menu. A right-click off the picture opens nothing.
#[test]
fn a_right_click_on_the_picture_offers_copy_and_save() {
    let mut engine = TextEngine::new();
    let mut v = bitmap_viewer(400, 300);
    let picture = v.picture_rect();
    let (x, y) = (picture.x + 20.0, picture.y + 20.0);

    assert_eq!(v.context_menu(&mut engine, 5.0, 5.0), Outcome::Handled);
    assert!(!v.menu_open(), "nothing off the picture");

    assert_eq!(v.context_menu(&mut engine, x, y), Outcome::Handled);
    let rows: Vec<(Action, Option<char>)> = v
        .menu_rows_open()
        .expect("the menu is open")
        .iter()
        .map(|row| (row.action, row.icon()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (Action::Copy, Some(icons::COPY)),
            (Action::SaveAs, Some(icons::DOWNLOAD))
        ]
    );
    let first = v.menu_row_rect(0).unwrap();
    assert!(first.x >= x - 1.0 && first.y >= y - 1.0, "at the pointer");

    // A press on the copy row copies, as the button would, and closes it.
    assert_eq!(
        v.mouse_down(first.x + first.w * 0.5, first.y + first.h * 0.5),
        Outcome::Copy
    );
    assert!(!v.menu_open());
    assert_eq!(v.copy_glyph(), icons::CHECK);

    // The save row through the keys: down to it, Enter.
    v.context_menu(&mut engine, x, y);
    v.key(&named(NamedKey::ArrowDown), None, ModifiersState::empty());
    v.key(&named(NamedKey::ArrowDown), None, ModifiersState::empty());
    assert_eq!(
        v.key(&named(NamedKey::Enter), None, ModifiersState::empty()),
        Outcome::SaveAs
    );
    assert!(!v.menu_open());

    // A diagram's menu is the same two rows.
    let mut diagram = viewer(400.0, 300.0);
    let card = diagram.card_rect();
    diagram.context_menu(&mut engine, card.x + 10.0, card.y + 10.0);
    assert_eq!(diagram.menu_rows_open().map(<[MenuRow]>::len), Some(2));
}

/// The menu is dismissed without taking the viewer with it: `Esc` closes
/// the menu, not the viewer, and a press outside it closes it and goes no
/// further — no close on the dimmed window, no drag of the picture.
#[test]
fn the_menu_closes_before_the_viewer_does() {
    let mut engine = TextEngine::new();
    let mut v = bitmap_viewer(400, 300);
    let picture = v.picture_rect();
    let (x, y) = (picture.x + 20.0, picture.y + 20.0);

    v.context_menu(&mut engine, x, y);
    assert_eq!(
        v.key(&named(NamedKey::Escape), None, ModifiersState::empty()),
        Outcome::Handled
    );
    assert!(!v.menu_open());
    assert_eq!(
        v.key(&named(NamedKey::Escape), None, ModifiersState::empty()),
        Outcome::Close,
        "the next Esc closes the viewer"
    );

    v.context_menu(&mut engine, x, y);
    assert_eq!(v.mouse_down(5.0, 5.0), Outcome::Handled);
    assert!(!v.menu_open());
    assert_eq!(
        v.mouse_up(),
        Outcome::Handled,
        "the scrim press was the menu's"
    );

    // A second right-click moves the menu rather than stacking another.
    v.context_menu(&mut engine, x, y);
    v.context_menu(&mut engine, x + 30.0, y + 30.0);
    assert!(v.menu_row_rect(0).unwrap().x >= x + 29.0);
}

/// The actual-size action is the zoom readout's; it has no button but
/// answers a screen reader's press.
#[test]
fn actual_size_is_an_action_without_a_button() {
    let mut v = bitmap_viewer(4000, 2000);
    assert!(v.zoom() < 1.0);
    assert!(
        !v.buttons()
            .buttons()
            .iter()
            .any(|button| button.glyph() == icons::MAGNIFYING_GLASS_PLUS)
    );
    assert_eq!(v.act(Action::ActualSize), Outcome::Handled);
    assert_eq!(v.zoom(), 1.0);
    assert_eq!(v.pan(), (0.0, 0.0));
}

// --------------------------------------------------------- semantics

/// Every button on offer is labelled in every language, at the rect it is
/// drawn at; the readout speaks the zoom; a picture is named by its title
/// and its size, a diagram with no title by its kind.
#[test]
fn semantics_label_every_button_in_every_language() {
    let picture_viewer = bitmap_viewer(1920, 1080);
    let diagram = viewer(400.0, 300.0);
    for lang in Lang::ALL {
        for v in [&picture_viewer, &diagram] {
            let semantics = v.semantics(lang);
            assert!(!semantics.name.is_empty(), "{lang:?}");
            let drawn = v.buttons();
            assert_eq!(semantics.buttons.len(), drawn.buttons().len());
            for (control, button) in semantics.buttons.iter().zip(drawn.buttons()) {
                assert!(
                    !control.label.trim().is_empty(),
                    "{lang:?} {:?}",
                    control.action
                );
                assert_eq!(control.rect, button.rect());
            }
            let zoom = semantics.zoom.value.as_deref().expect("the zoom is spoken");
            assert!(zoom.contains(&format!("{}", (v.zoom() * 100.0).round() as i64)));
            assert_eq!(semantics.zoom.action, Action::ActualSize);
        }
        let semantics = picture_viewer.semantics(lang);
        assert_eq!(semantics.name, "shot.png");
        let size = semantics.description.expect("a picture's size");
        assert!(size.contains("1920") && size.contains("1080"), "{size}");
        assert!(diagram.semantics(lang).description.is_none());
    }
    assert_eq!(diagram.semantics(Lang::En).name, "Diagram");
    assert_eq!(
        picture_viewer.semantics(Lang::En).buttons[5].label,
        "Open in external app"
    );
    assert_eq!(
        picture_viewer.semantics(Lang::En).zoom.value.unwrap(),
        "Zoom 39%"
    );
}

/// **Among several pictures the viewer steps** (Steven, 2026-11-25: "I
/// should be able to go back and forward"): the toolbar leads with previous
/// and next and the count between them, the first has no previous and the
/// last no next, and → ← step while the picture fits — past its width they
/// scroll it as before — and Page Down / Page Up step either way.
#[test]
fn several_pictures_step_back_and_forward() {
    let mut v = bitmap_viewer(400, 300);
    let plain = v.toolbar_rect().w;
    v.set_gallery(0, 1);
    assert!(v.gallery().is_none(), "one picture is no gallery");

    v.set_gallery(0, 2);
    let semantics = v.semantics(Lang::En);
    assert_eq!(semantics.buttons[0].action, Action::Previous);
    assert_eq!(semantics.buttons[1].action, Action::Next);
    assert!(
        semantics
            .description
            .as_deref()
            .unwrap()
            .starts_with("Picture 1 of 2"),
        "{:?}",
        semantics.description
    );
    assert!(v.toolbar_rect().w > plain);
    assert!(!v.can(Action::Previous), "no previous");
    assert_eq!(v.act(Action::Previous), Outcome::Handled);
    let next = v.buttons().buttons()[1].rect();
    assert_eq!(
        v.mouse_down(next.x + next.w * 0.5, next.y + next.h * 0.5),
        Outcome::Next
    );
    assert_eq!(
        v.key(&named(NamedKey::ArrowRight), None, ModifiersState::empty()),
        Outcome::Next
    );
    assert_eq!(
        v.key(&named(NamedKey::PageDown), None, ModifiersState::empty()),
        Outcome::Next
    );

    v.set_gallery(1, 2);
    assert_eq!(v.act(Action::Next), Outcome::Handled, "no next on the last");
    assert_eq!(
        v.key(&named(NamedKey::ArrowLeft), None, ModifiersState::empty()),
        Outcome::Previous
    );
    // Zoomed past the stage's width, the arrows scroll it again.
    for _ in 0..12 {
        v.zoom_in();
    }
    let pan = v.pan();
    assert_eq!(
        v.key(&named(NamedKey::ArrowLeft), None, ModifiersState::empty()),
        Outcome::Handled
    );
    assert_ne!(v.pan(), pan, "it scrolled");
    assert_eq!(
        v.key(&named(NamedKey::PageUp), None, ModifiersState::empty()),
        Outcome::Previous
    );
}

/// On a HiDPI screen, a bitmap's 100% size maps one image pixel to one
/// physical display pixel (`natural / display_scale` logical pixels), so a
/// screenshot opens crisp rather than enlarged by the OS scale factor, while
/// screen-reader metadata still reports the file's pixel dimensions.
#[test]
fn a_bitmap_at_hidpi_sizes_100_percent_to_1_to_1_physical_pixels() {
    let mut engine = TextEngine::new();
    // 900×600 overflows the 804×420 fit room at 1×, but fits at 600×400
    // logical pixels on a 1.5× display.
    let mut v = bitmap_viewer(900, 600);
    assert!(v.zoom() < 1.0, "at 1x it starts fitted: {}", v.zoom());

    v.draw(&mut Scene::new(), Affine::scale(1.5), &mut engine);
    assert!((v.display_scale() - 1.5).abs() < 1e-6);
    assert_eq!(v.zoom(), 1.0, "fits at 1:1 physical pixels on 1.5x");
    let rect = v.picture_rect();
    assert!(
        close_to(rect.w, 600.0) && close_to(rect.h, 400.0),
        "600×400 logical = 900×600 physical on 1.5x: {rect:?}"
    );
    assert!(
        v.semantics(Lang::En)
            .description
            .as_deref()
            .is_some_and(|d| d.contains("900") && d.contains("600")),
        "semantics still reports the file's pixel size: {:?}",
        v.semantics(Lang::En).description
    );

    // A picture that still overflows at 1.5× fits against its HiDPI logical
    // size, and ActualSize lands at 1:1 physical pixels across monitor changes.
    let mut large = bitmap_viewer(3000, 1500);
    large.set_display_scale(1.5);
    // 2000×1000 logical against 804×420 room: 804 / 2000 = 0.402.
    assert!((large.zoom() - 0.402).abs() < 1e-6, "{}", large.zoom());
    large.actual_size();
    let rect = large.picture_rect();
    assert!(
        close_to(rect.w, 2000.0) && close_to(rect.h, 1000.0),
        "100% on 1.5x is 2000×1000 logical (= 3000×1500 physical): {rect:?}"
    );

    // Moving to a 2× monitor keeps 100% at 1:1 physical pixels (1500×750 logical).
    large.set_display_scale(2.0);
    assert_eq!(large.zoom(), 1.0);
    let rect = large.picture_rect();
    assert!(
        close_to(rect.w, 1500.0) && close_to(rect.h, 750.0),
        "100% on 2x is 1500×750 logical (= 3000×1500 physical): {rect:?}"
    );
}

/// Diagrams are laid out in logical pixels and repainted as vectors at every
/// zoom, so OS display scale does not shrink their 100% logical bounds.
#[test]
fn a_diagram_is_unaffected_by_display_scale() {
    let mut diagram = viewer(400.0, 300.0);
    let before = diagram.picture_rect();
    diagram.set_display_scale(2.0);
    assert_eq!(diagram.zoom(), 1.0);
    assert_eq!(diagram.picture_rect(), before);
}
