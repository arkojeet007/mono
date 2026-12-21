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

/// Grace period after detaching so a TUI's focus-out redraw (`ESC [ O`) on an
/// idle prompt does not look like active work.
const DETACH_REDRAW_GRACE: Duration = Duration::from_millis(500);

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
    output_active: bool,
    output_deadline: Option<Instant>,
    burst_started_at: Option<Instant>,
    suppress_output_until: Option<Instant>,
    last_echo_input_at: Option<Instant>,
    detached_at: Option<Instant>,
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
        if spinning {
            self.title_active = true;
            self.output_active = false;
            self.output_deadline = None;
            self.burst_started_at = None;
            self.suppress_output_until = None;
        } else if self.title_active {
            // Explicit transition from spinner title to idle title (e.g.
            // Claude Code switching from Braille frames to `✳`).
            self.title_active = false;
            self.output_active = false;
            self.output_deadline = None;
            self.burst_started_at = None;
            self.suppress_output_until = Some(now + SIGNAL_COMPLETE_SUPPRESS);
        }
        transition(was, self.is_working())
    }

    pub(super) fn on_input(&mut self, is_submit: bool, now: Instant) {
        if is_submit {
            self.last_echo_input_at = None;
            self.suppress_output_until = None;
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
        self.detached_at = Some(now);
    }

    pub(super) fn on_attach(&mut self) {
        self.detached_at = None;
    }

    pub(super) fn on_output(&mut self, damaged_rows: usize, now: Instant) -> ActivityTransition {
        if damaged_rows == 0 || self.progress_active || self.title_active {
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
        if self
            .detached_at
            .is_some_and(|at| now.saturating_duration_since(at) < DETACH_REDRAW_GRACE)
        {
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
