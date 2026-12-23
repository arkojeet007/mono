// SPDX-License-Identifier: MPL-2.0

//! Live activity tracking for raw PTY sessions.
//!
//! Separates "the process is actively working right now" from "unread bytes
//! arrived while detached". Explicit terminal signals (`OSC 9;4` progress and
//! `OSC 0`/`OSC 2` spinner titles, such as Claude Code's Braille prefix) take
//! precedence and clear immediately on completion; a bounded output-quiescence
//! fallback covers CLIs and shells that emit neither signal while ignoring
//! local keystroke echo and detach focus-out redraws.

use std::time::{Duration, Instant};

use koru_terminal_emulator::TerminalProgress;

/// How long a fallback-tracked session must stay visibly quiet before it
/// returns to idle.
pub(super) const OUTPUT_QUIET_TIMEOUT: Duration = Duration::from_secs(3);

/// Suppresses the fallback briefly after an explicit completion signal so a
/// trailing prompt redraw does not immediately re-arm the spinner.
const SIGNAL_COMPLETE_SUPPRESS: Duration = Duration::from_millis(1_000);

/// Local keystroke echo arrives within this window after non-submit input.
const KEYSTROKE_ECHO_WINDOW: Duration = Duration::from_millis(400);

/// Grace period after detaching, attaching, focusing, or resizing so a TUI's
/// focus or `WINCH` repaint on an idle prompt does not look like active work.
const CONTROL_REDRAW_GRACE: Duration = Duration::from_millis(600);

/// Sustained single-row updates (such as an in-terminal spinner) must occur
/// twice within this window, separated by at least `BURST_MIN_GAP`.
const BURST_WINDOW: Duration = Duration::from_secs(2);
const BURST_MIN_GAP: Duration = Duration::from_millis(120);

/// Whether a transition occurred on a raw PTY session's working state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ActivityTransition {
    Unchanged,
    Started,
    Completed,
}

#[derive(Debug, Default)]
pub(super) struct RawActivityTracker {
    progress_active: bool,
    title_active: bool,
    /// True while the terminal's current title carries an explicit idle marker
    /// (such as Claude Code's `✳`), so periodic idle TUI status-bar redraws
    /// cannot falsely arm the output-quiescence fallback.
    title_idle_marked: bool,
    output_active: bool,
    output_deadline: Option<Instant>,
    burst_started_at: Option<Instant>,
    suppress_output_until: Option<Instant>,
    last_echo_input_at: Option<Instant>,
    redraw_grace_until: Option<Instant>,
}

impl RawActivityTracker {
    pub(super) fn is_working(&self) -> bool {
        self.progress_active || self.title_active || self.output_active
    }

    /// Next quiescence deadline, only when the output fallback is active and
    /// no explicit progress/title signal owns the state. `None` when idle so
    /// no timer or wakeup runs.
    pub(super) fn deadline(&self) -> Option<Instant> {
        (self.output_active && !self.progress_active && !self.title_active)
            .then_some(self.output_deadline)
            .flatten()
    }

    pub(super) fn on_progress(
        &mut self,
        progress: TerminalProgress,
        now: Instant,
    ) -> ActivityTransition {
        let was = self.is_working();
        match progress {
            TerminalProgress::Active => {
                self.progress_active = true;
                self.output_active = false;
                self.output_deadline = None;
                self.burst_started_at = None;
                self.suppress_output_until = None;
            }
            TerminalProgress::Clear | TerminalProgress::Attention => {
                self.progress_active = false;
                self.title_active = false;
                self.output_active = false;
                self.output_deadline = None;
                self.burst_started_at = None;
                self.suppress_output_until = Some(now + SIGNAL_COMPLETE_SUPPRESS);
            }
        }
        transition(was, self.is_working())
    }

    pub(super) fn on_title(&mut self, title: Option<&str>, now: Instant) -> ActivityTransition {
        let was = self.is_working();
        let spinning = title.is_some_and(title_has_spinner);
        let explicit_idle = !spinning && title.is_some_and(title_has_idle_marker);
        if spinning {
            self.title_active = true;
            self.title_idle_marked = false;
            self.output_active = false;
            self.output_deadline = None;
            self.burst_started_at = None;
            self.suppress_output_until = None;
        } else if explicit_idle {
            // Explicit idle marker (e.g. Claude Code's `✳` prompt title):
            // clears any active working state and suppresses output-fallback
            // false positives on idle Ink/TUI redraws until the title moves
            // to a spinner or another program's title.
            self.title_active = false;
            self.progress_active = false;
            self.title_idle_marked = true;
            self.output_active = false;
            self.output_deadline = None;
            self.burst_started_at = None;
            self.suppress_output_until = Some(now + SIGNAL_COMPLETE_SUPPRESS);
        } else {
            self.title_idle_marked = false;
            if self.title_active {
                // Explicit transition from spinner title to a non-spinner title.
                self.title_active = false;
                self.output_active = false;
                self.output_deadline = None;
                self.burst_started_at = None;
                self.suppress_output_until = Some(now + SIGNAL_COMPLETE_SUPPRESS);
            }
        }
        transition(was, self.is_working())
    }

    pub(super) fn on_input(&mut self, is_submit: bool, now: Instant) {
        if is_submit {
            self.last_echo_input_at = None;
            self.suppress_output_until = None;
            self.redraw_grace_until = None;
        } else {
            self.last_echo_input_at = Some(now);
        }
    }

    pub(super) fn on_interrupt(&mut self, now: Instant) -> ActivityTransition {
        let was = self.is_working();
        self.progress_active = false;
        self.title_active = false;
        self.output_active = false;
        self.output_deadline = None;
        self.burst_started_at = None;
        self.suppress_output_until = Some(now + KEYSTROKE_ECHO_WINDOW);
        transition(was, self.is_working())
    }

    pub(super) fn on_detach(&mut self, now: Instant) {
        self.extend_redraw_grace(now + CONTROL_REDRAW_GRACE);
    }

    pub(super) fn on_attach(&mut self, now: Instant) {
        self.extend_redraw_grace(now + CONTROL_REDRAW_GRACE);
    }

    /// Arm a short redraw grace window for focus-in/out (`ESC [ I` / `ESC [ O`)
    /// or terminal resize (`WINCH`) so an idle TUI's repaint never looks like
    /// active work. Already-active work is unaffected.
    pub(super) fn on_control_redraw(&mut self, now: Instant) {
        self.extend_redraw_grace(now + CONTROL_REDRAW_GRACE);
    }

    fn extend_redraw_grace(&mut self, until: Instant) {
        self.redraw_grace_until = Some(
            self.redraw_grace_until
                .map_or(until, |current| current.max(until)),
        );
    }

    pub(super) fn on_output(&mut self, damaged_rows: usize, now: Instant) -> ActivityTransition {
        if damaged_rows == 0 || self.progress_active || self.title_active || self.title_idle_marked
        {
            return ActivityTransition::Unchanged;
        }
        if self.suppress_output_until.is_some_and(|until| now < until) {
            return ActivityTransition::Unchanged;
        }
        let was = self.is_working();
        if self.output_active {
            self.output_deadline = Some(now + OUTPUT_QUIET_TIMEOUT);
            return ActivityTransition::Unchanged;
        }
        if self
            .last_echo_input_at
            .is_some_and(|at| now.saturating_duration_since(at) < KEYSTROKE_ECHO_WINDOW)
        {
            return ActivityTransition::Unchanged;
        }
        if self.redraw_grace_until.is_some_and(|until| now < until) {
            return ActivityTransition::Unchanged;
        }
        if damaged_rows >= 2 {
            self.output_active = true;
            self.output_deadline = Some(now + OUTPUT_QUIET_TIMEOUT);
            self.burst_started_at = None;
        } else {
            match self.burst_started_at {
                Some(started) if now.saturating_duration_since(started) <= BURST_WINDOW => {
                    if now.saturating_duration_since(started) >= BURST_MIN_GAP {
                        self.output_active = true;
                        self.output_deadline = Some(now + OUTPUT_QUIET_TIMEOUT);
                        self.burst_started_at = None;
                    }
                }
                _ => {
                    self.burst_started_at = Some(now);
                }
            }
        }
        transition(was, self.is_working())
    }

    pub(super) fn on_timeout(&mut self, now: Instant) -> ActivityTransition {
        let was = self.is_working();
        if self.output_active && self.output_deadline.is_some_and(|deadline| now >= deadline) {
            self.output_active = false;
            self.output_deadline = None;
            self.burst_started_at = None;
        }
        transition(was, self.is_working())
    }
}

fn transition(was: bool, now: bool) -> ActivityTransition {
    match (was, now) {
        (false, true) => ActivityTransition::Started,
        (true, false) => ActivityTransition::Completed,
        _ => ActivityTransition::Unchanged,
    }
}

/// Whether a terminal title starts with a CLI spinner glyph (such as Claude
/// Code's Braille spinner prefix `⠂`/`⠄`/`⠋`). Idle markers like `✳` return
/// `false`.
pub(super) fn title_has_spinner(title: &str) -> bool {
    let Some(first) = title.trim_start().chars().next() else {
        return false;
    };
    matches!(
        first,
        '\u{2801}'
            ..='\u{28FF}'
                | '◐'
                | '◓'
                | '◑'
                | '◒'
                | '◰'
                | '◱'
                | '◲'
                | '◳'
                | '◴'
                | '◵'
                | '◶'
                | '◷'
    )
}

/// Whether a terminal title starts with an explicit CLI idle marker (such as
/// Claude Code's `✳` prefix while waiting at its prompt).
pub(super) fn title_has_idle_marker(title: &str) -> bool {
    matches!(title.trim_start().chars().next(), Some('✳'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_braille_title_starts_and_asterisk_completes_immediately() {
        let mut tracker = RawActivityTracker::default();
        let t0 = Instant::now();

        assert_eq!(
            tracker.on_title(Some("⠂ Claude Code"), t0),
            ActivityTransition::Started
        );
        assert!(tracker.is_working());
        assert_eq!(tracker.deadline(), None);

        // Trailing prompt redraw in the same batch as completion must not re-arm.
        let t1 = t0 + Duration::from_secs(5);
        assert_eq!(
            tracker.on_title(Some("✳ Claude Code"), t1),
            ActivityTransition::Completed
        );
        assert!(!tracker.is_working());
        assert_eq!(
            tracker.on_output(4, t1 + Duration::from_millis(50)),
            ActivityTransition::Unchanged
        );
        assert!(!tracker.is_working());

        // Later periodic idle TUI redraws while `✳` remains the active title
        // must never falsely re-arm the spinner.
        let t2 = t1 + Duration::from_secs(10);
        assert_eq!(tracker.on_output(6, t2), ActivityTransition::Unchanged);
        assert!(!tracker.is_working());

        // Returning to a non-marked shell title re-enables output fallback.
        let t3 = t2 + Duration::from_secs(2);
        assert_eq!(
            tracker.on_title(Some("pwsh"), t3),
            ActivityTransition::Unchanged
        );
        assert_eq!(
            tracker.on_output(3, t3 + Duration::from_secs(1)),
            ActivityTransition::Started
        );
        assert!(tracker.is_working());
    }

    #[test]
    fn explicit_idle_title_clears_output_fallback_and_control_redraws_do_not_spin() {
        let mut tracker = RawActivityTracker::default();
        let t0 = Instant::now();

        // Startup output burst followed by Claude's idle title settles immediately.
        assert_eq!(tracker.on_output(4, t0), ActivityTransition::Started);
        assert!(tracker.is_working());
        let t1 = t0 + Duration::from_millis(200);
        assert_eq!(
            tracker.on_title(Some("✳ build-evernote"), t1),
            ActivityTransition::Completed
        );
        assert!(!tracker.is_working());

        // Leaving explicit idle title and focusing/resizing/attaching an idle
        // terminal must ignore its immediate viewport repaint.
        let t2 = t1 + Duration::from_secs(5);
        tracker.on_title(None, t2);
        tracker.on_attach(t2);
        assert_eq!(
            tracker.on_output(24, t2 + Duration::from_millis(100)),
            ActivityTransition::Unchanged
        );
        assert!(!tracker.is_working());

        let t3 = t2 + Duration::from_secs(2);
        tracker.on_control_redraw(t3);
        assert_eq!(
            tracker.on_output(24, t3 + Duration::from_millis(150)),
            ActivityTransition::Unchanged
        );
        assert!(!tracker.is_working());

        // Explicit Enter right after attach still tracks immediately.
        let t4 = t3 + Duration::from_millis(100);
        tracker.on_input(true, t4);
        assert_eq!(
            tracker.on_output(3, t4 + Duration::from_millis(50)),
            ActivityTransition::Started
        );
        assert!(tracker.is_working());
    }

    #[test]
    fn osc_progress_overrides_and_clears_without_locking_future_fallback() {
        let mut tracker = RawActivityTracker::default();
        let t0 = Instant::now();

        assert_eq!(
            tracker.on_progress(TerminalProgress::Active, t0),
            ActivityTransition::Started
        );
        assert!(tracker.is_working());
        assert_eq!(tracker.deadline(), None);

        let t1 = t0 + Duration::from_secs(2);
        assert_eq!(
            tracker.on_progress(TerminalProgress::Clear, t1),
            ActivityTransition::Completed
        );
        assert!(!tracker.is_working());

        // Later command without OSC 9;4 still works via output fallback.
        let t2 = t1 + Duration::from_secs(2);
        assert_eq!(tracker.on_output(3, t2), ActivityTransition::Started);
        assert!(tracker.is_working());
        assert_eq!(tracker.deadline(), Some(t2 + OUTPUT_QUIET_TIMEOUT));
        assert_eq!(
            tracker.on_timeout(t2 + OUTPUT_QUIET_TIMEOUT),
            ActivityTransition::Completed
        );
        assert!(!tracker.is_working());
        assert_eq!(tracker.deadline(), None);
    }

    #[test]
    fn keystroke_echo_and_detach_focus_redraw_do_not_start_working() {
        let mut tracker = RawActivityTracker::default();
        let t0 = Instant::now();

        tracker.on_input(false, t0);
        assert_eq!(
            tracker.on_output(2, t0 + Duration::from_millis(40)),
            ActivityTransition::Unchanged
        );
        assert!(!tracker.is_working());

        // Detaching an idle TUI ignores its immediate focus-out redraw.
        let t1 = t0 + Duration::from_secs(2);
        tracker.on_detach(t1);
        assert_eq!(
            tracker.on_output(4, t1 + Duration::from_millis(50)),
            ActivityTransition::Unchanged
        );
        assert!(!tracker.is_working());

        // Real background output after the detach grace window does track and quiesce.
        let t2 = t1 + Duration::from_secs(1);
        assert_eq!(tracker.on_output(1, t2), ActivityTransition::Unchanged);
        assert_eq!(
            tracker.on_output(1, t2 + Duration::from_millis(200)),
            ActivityTransition::Started
        );
        assert!(tracker.is_working());
        assert_eq!(
            tracker.on_timeout(t2 + Duration::from_millis(200) + OUTPUT_QUIET_TIMEOUT),
            ActivityTransition::Completed
        );
        assert!(!tracker.is_working());
    }
}
