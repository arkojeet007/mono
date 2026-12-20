// SPDX-License-Identifier: MPL-2.0

//! **A message over whatever the person is doing**, in a window that never
//! takes the keyboard: *Task “Buy oat milk” saved to Inbox, Open · Undo*.
//!
//! One at a time, at the foot of the display the Launcher was on. It knows
//! what its two words are, not what they do; the owner is told which one was
//! pressed. Shown only where
//! [`is_supported`](koru_window::non_activating::is_supported) says so.
//!
//! **The chip is the window.** On Windows a window cannot be seen through: it is
//! cut to a rounded shape, and whatever the shape holds is opaque. Room around
//! the chip for a shadow would be a white box around it.

use std::time::Instant;

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_ui::toast::{MARGIN, MAX_W, Outcome, Toast};
use vello::Scene;
use vello::kurbo::Affine;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::window::{Icon, WindowAttributes};

use crate::global_input::TargetDisplay;

/// Apart from the generations of the Agent's other windows, so going from one
/// to the other always makes a new window.
const GENERATIONS: u64 = 1 << 32;

#[derive(Default)]
pub(crate) struct ToastWindowHost {
    shown: Option<Shown>,
    /// How many there have been.
    generation: u64,
}

struct Shown {
    toast: Toast,
    /// Measures under the pointer, where the loop lends no engine.
    engine: TextEngine,
    display: Option<TargetDisplay>,
    size: (f32, f32),
}

impl Shown {
    /// What the toast is placed in, so that the chip fills the window.
    fn over(&self) -> Rect {
        let (w, h) = self.size;
        Rect::new(-MARGIN, -MARGIN, w + MARGIN * 2.0, h + MARGIN * 2.0)
    }

    fn floor(&self) -> f32 {
        self.size.1 + MARGIN
    }
}

impl ToastWindowHost {
    pub fn visible(&self) -> bool {
        self.shown.is_some()
    }

    pub fn generation(&self) -> u64 {
        GENERATIONS + self.generation
    }

    #[cfg(test)]
    pub fn toast(&self) -> Option<&Toast> {
        self.shown.as_ref().map(|shown| &shown.toast)
    }

    /// Show `toast` on `display`, in place of the one before it.
    pub fn show(&mut self, toast: Toast, display: Option<TargetDisplay>) {
        let mut engine = TextEngine::new();
        let widest = MAX_W + MARGIN * 2.0;
        let chip = toast.rect(&mut engine, Rect::new(0.0, 0.0, widest, 0.0), 0.0);
        self.generation += 1;
        self.shown = Some(Shown {
            toast,
            engine,
            display,
            size: (chip.w.ceil(), chip.h.ceil()),
        });
    }

    pub fn dismiss(&mut self) -> bool {
        self.shown.take().is_some()
    }

    pub fn window(&self, icon: Option<Icon>) -> WindowAttributes {
        let (width, height) = self.shown.as_ref().map_or((1.0, 1.0), |shown| shown.size);
        let mut attributes = winit::window::Window::default_attributes()
            .with_title("Koru")
            .with_inner_size(LogicalSize::new(width, height))
            .with_transparent(true)
            .with_resizable(false)
            .with_decorations(false)
            .with_window_level(winit::window::WindowLevel::AlwaysOnTop)
            .with_window_icon(icon);
        let display = self.shown.as_ref().and_then(|shown| shown.display);
        if let Some(display) = display {
            attributes = attributes.with_position(position(display, width, height));
        }
        #[cfg(windows)]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attributes = attributes
                .with_skip_taskbar(true)
                .with_undecorated_shadow(false);
        }
        attributes
    }

    pub fn draw(&self, scene: &mut Scene, engine: &mut TextEngine, now: Instant) {
        let Some(shown) = &self.shown else {
            return;
        };
        let alpha = shown.toast.alpha(now).unwrap_or(0.0);
        let (w, h) = shown.size;
        // Under the chip, so that its words fade into it and not into the
        // color a window starts with.
        koru_draw::scene::fill(
            scene,
            Affine::IDENTITY,
            koru_draw::theme::p().bubble_bg,
            &koru_draw::scene::rect(0.0, 0.0, w, h),
        );
        let over = shown.over();
        shown.toast.draw(
            scene,
            Affine::IDENTITY,
            engine,
            over,
            shown.floor(),
            alpha,
            now,
        );
    }

    /// What was pressed; a press beside the chip is nothing.
    pub fn click(&mut self, engine: &mut TextEngine, x: f32, y: f32) -> Outcome {
        match &mut self.shown {
            Some(shown) => {
                let (over, floor) = (shown.over(), shown.floor());
                shown.toast.mouse_down(engine, over, floor, x, y)
            }
            None => Outcome::Miss,
        }
    }

    /// The pointer on the chip holds it there.
    pub fn pointer_moved(&mut self, x: f32, y: f32) -> bool {
        self.shown.as_mut().is_some_and(|shown| {
            let (over, floor) = (shown.over(), shown.floor());
            shown.toast.mouse_move(&mut shown.engine, over, floor, x, y)
        })
    }

    /// When there is something to do about it. Once it goes, that is now: the
    /// loop asks a moment after it maintained, and what ended in between must
    /// not be slept over.
    pub fn deadline(&self, now: Instant) -> Option<Instant> {
        let toast = &self.shown.as_ref()?.toast;
        if toast.animating(now) || toast.alpha(now).is_none() {
            return Some(now);
        }
        toast.deadline(now)
    }

    pub fn animating(&self, now: Instant) -> bool {
        self.shown
            .as_ref()
            .is_some_and(|shown| shown.toast.animating(now))
    }

    /// Take it away once it has faded.
    pub fn maintain(&mut self, now: Instant) -> bool {
        let gone = self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.toast.alpha(now).is_none());
        gone && self.dismiss()
    }
}

/// In the middle of the display's foot, over the taskbar.
fn position(display: TargetDisplay, width: f32, height: f32) -> PhysicalPosition<i32> {
    let (left, _, right, bottom) = display.work_area;
    let scale = f64::from(display.dpi.max(96)) / 96.0;
    let physical = |logical: f32| (f64::from(logical) * scale).round() as i32;
    PhysicalPosition::new(
        left + (right - left - physical(width)) / 2,
        bottom - physical(height + MARGIN),
    )
}

/// Where the window in front is.
pub(crate) fn display_in_front() -> Option<TargetDisplay> {
    #[cfg(windows)]
    if !cfg!(test) {
        return koru_windows_input::foreground_display().map(Into::into);
    }
    None
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const DISPLAY: TargetDisplay = TargetDisplay {
        work_area: (1920, 0, 3840, 1032),
        dpi: 144,
    };

    fn saved(now: Instant) -> Toast {
        Toast::new("Task “Milk” saved to Inbox".into(), Some("Open"), now).with_secondary("Undo")
    }

    #[test]
    fn nothing_shown_is_nothing_to_do() {
        let host = ToastWindowHost::default();
        let now = Instant::now();
        assert!(!host.visible() && !host.animating(now));
        assert_eq!(host.deadline(now), None);
    }

    /// Five seconds without a frame to draw, then it fades and is gone.
    #[test]
    fn it_sleeps_while_it_holds_and_goes_by_itself() {
        let mut host = ToastWindowHost::default();
        let now = Instant::now();
        host.show(saved(now), Some(DISPLAY));
        let due = host.deadline(now).expect("it goes by itself");
        assert_eq!(due, now + Duration::from_secs(5));
        assert!(!host.animating(now + Duration::from_secs(4)));
        assert!(!host.maintain(due));
        assert!(host.animating(due));
        let faded = due + Duration::from_secs(1);
        assert_eq!(host.deadline(faded), Some(faded));
        assert!(host.maintain(due + Duration::from_secs(1)));
        assert!(!host.visible());
    }

    #[test]
    fn the_pointer_on_it_holds_it() {
        let mut host = ToastWindowHost::default();
        let now = Instant::now();
        host.show(saved(now), Some(DISPLAY));
        let (w, h) = host.shown.as_ref().unwrap().size;
        host.pointer_moved(w * 0.5, h * 0.5);
        assert_eq!(host.deadline(now), None);
        assert!(!host.maintain(now + Duration::from_secs(60)));
        host.pointer_moved(-1.0, -1.0);
        assert!(host.deadline(Instant::now()).is_some());
    }

    /// The chip fills its window, and nothing is pressed that is not under the
    /// pointer.
    #[test]
    fn its_words_are_pressed_where_they_are() {
        let mut host = ToastWindowHost::default();
        let mut engine = TextEngine::new();
        host.show(saved(Instant::now()), Some(DISPLAY));
        let shown = host.shown.as_ref().unwrap();
        let (over, floor) = (shown.over(), shown.floor());
        let chip = shown.toast.rect(&mut engine, over, floor);
        let (w, h) = shown.size;
        assert!(chip.x.abs() < 1.0 && chip.y.abs() < 1.0, "{chip:?}");
        assert!((w - chip.w).abs() < 1.0 && (h - chip.h).abs() < 1.0);
        let open = shown.toast.action_rect(&mut engine, over, floor).unwrap();
        let undo = shown
            .toast
            .secondary_rect(&mut engine, over, floor)
            .unwrap();
        for (at, expected) in [(open, Outcome::Action), (undo, Outcome::Secondary)] {
            let (x, y) = at.centre();
            assert_eq!(host.click(&mut engine, x, y), expected);
        }
        assert_eq!(host.click(&mut engine, 2.0, 2.0), Outcome::Miss);
    }

    #[test]
    fn it_stands_at_the_foot_of_its_display() {
        let at = position(DISPLAY, 400.0, 80.0);
        assert_eq!((at.x, at.y), (1920 + (1920 - 600) / 2, 1032 - 120 - 30));
    }

    /// Each has a window of its own size, and none is the Launcher's.
    #[test]
    fn another_toast_is_another_window() {
        let mut host = ToastWindowHost::default();
        host.show(saved(Instant::now()), None);
        let first = host.generation();
        host.show(saved(Instant::now()), None);
        assert!(host.generation() != first && first > GENERATIONS);
    }
}
