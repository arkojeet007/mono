// SPDX-License-Identifier: MPL-2.0

//! **What a file tab says about its file, and where** (the koru-file-status
//! design, 2026-12-03).
//!
//! A quiet label beside the `…` for ambient state, a banner for anything that
//! persists and needs a decision, a toast (the container's) for events that
//! are already over, and an empty state for a file Koru cannot show. Edits
//! save themselves a moment after typing stops; every banner is a reason that
//! autosave has stopped, and says what can be done about it.

use std::time::{Duration, Instant};

use koru_draw::{geometry::Rect, scene, theme};
use koru_ui::button::{ActionButton, ActionStyle};
use vello::{Scene, kurbo::Affine};

use super::{Action, FileStatus, NotepadView, label};

/// Quiet after the last keystroke before the edits are written.
pub(super) const AUTOSAVE_AFTER: Duration = Duration::from_millis(1_000);
/// A failed write is tried once more, this much later, before it is a banner.
pub(super) const RETRY_AFTER: Duration = Duration::from_secs(3);
/// How long *Updated from disk* stays.
pub(super) const UPDATED_FOR: Duration = Duration::from_secs(2);
/// A write shorter than this never says *Saving…*.
pub(super) const SAVING_AFTER: Duration = Duration::from_millis(500);
/// An open shorter than this never says *Loading…*.
pub(super) const LOADING_AFTER: Duration = Duration::from_millis(300);

/// Why autosave has stopped. Each is a banner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The file changed outside Koru while this tab had edits.
    Conflict,
    /// A write failed, and failed again; the system's reason.
    SaveFailed(String),
    /// The tab no longer reaches its file.
    Disconnected(Disconnect),
    /// Anything else, with the raw message *Copy details* copies.
    Broken(String),
}

/// One component, four reasons (the design's *Disconnected* banner).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Disconnect {
    Unavailable(String),
    /// The attached folder is gone; its name, when the container knew it.
    FolderRemoved(Option<String>),
    RenameUnconfirmed,
    RenamedWhileOpening,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Neutral,
    Warning,
    Error,
}

pub(super) struct Banner {
    pub tone: Tone,
    pub title: String,
    pub reason: Option<String>,
    pub actions: Vec<Action>,
}

/// The clocks the status keeps. Instants are passed in, so a test drives
/// them.
#[derive(Default)]
pub(super) struct Timers {
    /// When the edits are written, if nothing is typed before then.
    pub autosave: Option<Instant>,
    /// When a failed write is tried again.
    pub retry: Option<Instant>,
    /// Whether the write in hand is already the second try.
    pub retried: bool,
    pub updated_until: Option<Instant>,
    pub saving_since: Option<Instant>,
    pub loading_since: Option<Instant>,
    /// The label last drawn, so a clock that changes it asks for a frame.
    pub shown: Option<(&'static str, bool)>,
}

impl Problem {
    /// The words *Copy details* puts on the clipboard.
    pub fn details(&self) -> Option<&str> {
        match self {
            Problem::SaveFailed(message)
            | Problem::Broken(message)
            | Problem::Disconnected(Disconnect::Unavailable(message)) => Some(message),
            _ => None,
        }
    }
}

impl NotepadView {
    pub fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref()
    }

    /// Whether the tab's edits would reach its file without asking: what a
    /// close waits for rather than questions.
    pub fn can_flush(&self) -> bool {
        self.preview.is_none()
            && self.problem.is_none()
            && self.status == FileStatus::Ready
            && !self.root_removed
            && !self.target_unconfirmed
            && self.buffer.is_some()
    }

    pub(super) fn schedule_autosave(&mut self, now: Instant) {
        if self.preview.is_none() && self.buffer.is_some() {
            self.timers.autosave = Some(now + AUTOSAVE_AFTER);
        }
    }

    /// Run what is due at `now`: the autosave, a retry, a label's expiry.
    /// `true` when the tab should be drawn again.
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.timers.retry.is_some_and(|at| at <= now) {
            self.timers.retry = None;
            self.request_save();
        }
        if self.timers.autosave.is_some_and(|at| at <= now) {
            if self.is_saving() {
                // The write in flight carries older text; the rest follows it.
                self.timers.autosave = Some(now + AUTOSAVE_AFTER);
            } else {
                self.timers.autosave = None;
                if self.can_flush() && self.timers.retry.is_none() {
                    self.request_save();
                }
            }
        }
        if self.timers.updated_until.is_some_and(|until| until <= now) {
            self.timers.updated_until = None;
        }
        if self.is_saving() {
            self.timers.saving_since.get_or_insert(now);
        } else {
            self.timers.saving_since = None;
        }
        if self.status == FileStatus::Loading {
            self.timers.loading_since.get_or_insert(now);
        } else {
            self.timers.loading_since = None;
        }
        let shown = self.status_label(now);
        let changed = shown != self.timers.shown;
        self.timers.shown = shown;
        changed
    }

    /// The next instant [`tick`](Self::tick) has something to do.
    pub fn wake_at(&self) -> Option<Instant> {
        [
            self.timers.autosave,
            self.timers.retry,
            self.timers.updated_until,
            self.timers
                .saving_since
                .filter(|_| self.is_saving())
                .map(|since| since + SAVING_AFTER),
            self.timers
                .loading_since
                .filter(|_| self.status == FileStatus::Loading)
                .map(|since| since + LOADING_AFTER),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The quiet label beside the `…`, and whether it is a warning.
    pub(super) fn status_label(&self, now: Instant) -> Option<(&'static str, bool)> {
        use koru_i18n::Key;
        let quiet = |key| Some((label(key), false));
        let warning = |key| Some((label(key), true));
        if self.is_renaming() {
            return quiet(Key::DirectoryRenaming);
        }
        if self.preview.is_some() && self.problem.is_none() {
            return None;
        }
        match &self.problem {
            Some(Problem::Conflict) => return warning(Key::FileStatusChangedOutside),
            Some(_) if self.is_dirty() => return warning(Key::FileStatusNotSaved),
            Some(_) => return None,
            None => {}
        }
        match self.status {
            FileStatus::Loading => self
                .timers
                .loading_since
                .is_some_and(|since| now >= since + LOADING_AFTER)
                .then(|| (label(Key::DirectoryLoading), false)),
            FileStatus::Unsupported | FileStatus::Unavailable => None,
            FileStatus::ChangedOnDisk => warning(Key::FileStatusChangedOutside),
            FileStatus::Ready if self.timers.retry.is_some() => warning(Key::FileStatusRetrying),
            FileStatus::Ready
                if self.is_saving()
                    && self
                        .timers
                        .saving_since
                        .is_some_and(|since| now >= since + SAVING_AFTER) =>
            {
                quiet(Key::DirectorySaving)
            }
            FileStatus::Ready if self.timers.updated_until.is_some_and(|until| now < until) => {
                quiet(Key::FileStatusUpdated)
            }
            // At rest the label says nothing (the user, 2026-12-03): saved
            // is what a file is unless something here says otherwise.
            FileStatus::Ready => None,
        }
    }

    /// The banner the tab shows now, if any.
    pub(super) fn banner(&self) -> Option<Banner> {
        use koru_i18n::Key;
        if self.preview.is_some() && self.problem.is_none() {
            return Some(Banner {
                tone: Tone::Neutral,
                title: koru_i18n::fill(label(Key::FilePreviewBanner), &[&self.name]),
                reason: None,
                actions: self.preview_actions(),
            });
        }
        let problem = self.problem.as_ref()?;
        let (tone, title, reason, actions) = match problem {
            Problem::Conflict => (
                Tone::Warning,
                label(Key::FileConflictTitle).to_owned(),
                Some(label(Key::FileConflictReason).to_owned()),
                vec![Action::Reload, Action::KeepMine],
            ),
            Problem::SaveFailed(message) => (
                Tone::Error,
                label(Key::DirectorySaveFailed).to_owned(),
                Some(message.clone()),
                vec![Action::TryAgain, Action::SaveCopy],
            ),
            Problem::Broken(message) => (
                Tone::Error,
                label(Key::FileBrokenTitle).to_owned(),
                Some(message.clone()),
                vec![Action::SaveCopy, Action::CopyDetails],
            ),
            Problem::Disconnected(reason) => {
                let text = match reason {
                    Disconnect::Unavailable(message) => {
                        koru_i18n::fill(label(Key::FileDisconnectedUnavailable), &[message])
                    }
                    Disconnect::FolderRemoved(Some(folder)) => {
                        koru_i18n::fill(label(Key::FileDisconnectedFolderRemoved), &[folder])
                    }
                    Disconnect::FolderRemoved(None) => label(Key::DirectoryRootRemoved).to_owned(),
                    Disconnect::RenameUnconfirmed => {
                        label(Key::FileDisconnectedRenameUnconfirmed).to_owned()
                    }
                    Disconnect::RenamedWhileOpening => {
                        label(Key::FileDisconnectedRenamedWhileOpening).to_owned()
                    }
                };
                let actions = match reason {
                    Disconnect::Unavailable(_) | Disconnect::RenameUnconfirmed => {
                        vec![Action::SaveCopy, Action::TryAgain]
                    }
                    Disconnect::FolderRemoved(_) => vec![Action::SaveCopy],
                    Disconnect::RenamedWhileOpening => vec![Action::SaveCopy, Action::Reopen],
                };
                // A tab that never had its text has no edits to keep: the
                // reason is the whole of what it can say.
                if self.buffer.is_none() {
                    (Tone::Warning, text, None, actions)
                } else {
                    (
                        Tone::Warning,
                        label(Key::FileDisconnectedTitle).to_owned(),
                        Some(text),
                        actions,
                    )
                }
            }
        };
        Some(Banner {
            tone,
            title,
            // A failure with nothing more to say has no second line.
            reason: reason.filter(|reason| !reason.trim().is_empty()),
            actions: actions
                .into_iter()
                .filter(|action| self.enabled(*action))
                .collect(),
        })
    }

    /// The banner as one sentence for a screen reader: title, then reason.
    pub(super) fn banner_text(&self) -> Option<String> {
        let banner = self.banner()?;
        Some(match banner.reason {
            Some(reason) => format!("{} {reason}", banner.title),
            None => banner.title,
        })
    }

    /// A file Koru cannot show: an empty state in place of the text.
    pub(super) fn not_editable(&self) -> bool {
        self.buffer.is_none() && self.status == FileStatus::Unsupported
    }

    /// Lay the banner out at the top of the chrome column: its height, and
    /// each button where it will be drawn.
    pub(super) fn banner_layout(&mut self) -> Option<(Banner, BannerLayout)> {
        let banner = self.banner()?;
        let (left, width) = self.banner_column();
        let inner_x = left + PAD_X + ICON + GAP;
        let inner_w = (width - (inner_x - left) - PAD_X).max(1.0);
        let title = self
            .engine
            .simple_layout_wrapped(&banner.title, TITLE, inner_w);
        let reason = banner.reason.as_deref().map(|reason| {
            self.engine
                .simple_layout_wrapped(reason, theme::role::hint(), inner_w)
        });
        let mut y = TOP + PAD_Y;
        let title_y = y;
        y += title.height();
        let reason_y = y + 4.0;
        if let Some(reason) = &reason {
            y = reason_y + reason.height();
        }
        let mut buttons = Vec::new();
        if !banner.actions.is_empty() {
            y += 10.0;
            let mut x = inner_x;
            for action in &banner.actions {
                let w = button(*action, primary(*action)).width(&mut self.engine);
                // A row that would overflow starts the next one.
                if x > inner_x && x + w > inner_x + inner_w {
                    x = inner_x;
                    y += ActionButton::H + 8.0;
                }
                buttons.push((Rect::new(x, y, w, ActionButton::H), *action));
                x += w + 8.0;
            }
            y += ActionButton::H;
        }
        let rect = Rect::new(left, TOP, width, y + PAD_Y - TOP);
        Some((
            banner,
            BannerLayout {
                rect,
                title,
                title_at: (inner_x, title_y),
                reason: reason.map(|layout| (layout, (inner_x, reason_y))),
                buttons,
            },
        ))
    }

    /// The banner's column: the content's own, as the design draws it over
    /// the page; the pane less its margins for plain text.
    fn banner_column(&self) -> (f32, f32) {
        if self.formatted.is_some() || self.preview.is_some() {
            crate::result_document::ResultDocument::text_column(self.viewport.w)
        } else {
            (12.0, (self.viewport.w - 24.0).max(1.0))
        }
    }

    /// The banner's height when one shows, else nothing; where the status
    /// row starts below it.
    pub(super) fn banner_h(&mut self) -> f32 {
        self.banner_layout()
            .map_or(0.0, |(_, layout)| layout.rect.y + layout.rect.h + 8.0)
    }

    /// Draw the banner, and remember where its buttons went.
    pub(super) fn draw_banner(&mut self, canvas: &mut Scene, root: Affine) {
        self.surface_buttons.clear();
        let Some((banner, layout)) = self.banner_layout() else {
            return;
        };
        let p = theme::p();
        let (fill, border, icon) = match banner.tone {
            Tone::Neutral => (p.status_bg, p.panel_border, p.row_hint),
            Tone::Warning => (p.notice_bg, p.notice_fg.multiply_alpha(0.45), p.notice_fg),
            Tone::Error => (
                p.close_hover.multiply_alpha(0.08),
                p.close_hover.multiply_alpha(0.35),
                p.close_hover,
            ),
        };
        let r = layout.rect;
        let shape = scene::rrect(r.x, r.y, r.w, r.h, 8.0);
        scene::fill(canvas, root, p.bg, &shape);
        scene::fill(canvas, root, fill, &shape);
        scene::stroke(canvas, root, border, theme::BORDER_W, &shape);
        if banner.tone != Tone::Neutral {
            let glyph = self.engine.icon_layout(koru_draw::icons::WARNING, ICON);
            scene::draw_layout(
                canvas,
                root,
                &glyph,
                r.x + PAD_X,
                layout.title_at.1 + 1.0,
                Some(icon),
            );
        }
        scene::draw_layout(
            canvas,
            root,
            &layout.title,
            layout.title_at.0,
            layout.title_at.1,
            Some(p.text),
        );
        if let Some((reason, (x, y))) = &layout.reason {
            scene::draw_layout(canvas, root, reason, *x, *y, Some(p.text_dim));
        }
        let pointer = self.pointer;
        for (rect, action) in &layout.buttons {
            button(*action, primary(*action)).draw(
                canvas,
                root,
                &mut self.engine,
                *rect,
                rect.contains(pointer.0, pointer.1),
            );
        }
        self.surface_buttons = layout.buttons;
    }

    /// The empty state of a file Koru cannot show: what it is, why, and the
    /// two ways to look at it anyway.
    pub(super) fn draw_not_editable(&mut self, canvas: &mut Scene, root: Affine, top: f32) {
        use koru_i18n::Key;
        let p = theme::p();
        let w = self.viewport.w;
        let width = (w - 48.0).clamp(1.0, 420.0);
        let x = (w - width) * 0.5;
        let glyph = self.engine.icon_layout(koru_draw::icons::FILE, 22.0);
        let title =
            self.engine
                .simple_layout_wrapped(label(Key::FileNotEditableTitle), TITLE, width);
        let reason = self
            .unsupported
            .clone()
            .filter(|reason| !reason.trim().is_empty())
            .unwrap_or_else(|| label(Key::FileNotEditableReason).to_owned());
        let reason = self
            .engine
            .simple_layout_wrapped(&reason, theme::role::hint(), width);
        let actions: Vec<_> = [Action::OpenInApp, Action::ShowInFolder]
            .into_iter()
            .filter(|action| self.enabled(*action))
            .collect();
        let widths: Vec<f32> = actions
            .iter()
            .enumerate()
            .map(|(i, action)| button(*action, i == 0).width(&mut self.engine))
            .collect();
        let row = widths.iter().sum::<f32>() + 8.0 * widths.len().saturating_sub(1) as f32;
        let total =
            glyph.height() + 10.0 + title.height() + 4.0 + reason.height() + 16.0 + ActionButton::H;
        let mut y = (top + ((self.viewport.h - top) - total) * 0.4).max(top);
        scene::draw_layout(
            canvas,
            root,
            &glyph,
            (w - glyph.width()) * 0.5,
            y,
            Some(p.row_hint),
        );
        y += glyph.height() + 10.0;
        scene::draw_layout(
            canvas,
            root,
            &title,
            x + (width - title.width()) * 0.5,
            y,
            Some(p.text),
        );
        y += title.height() + 4.0;
        scene::draw_layout(
            canvas,
            root,
            &reason,
            x + (width - reason.width()) * 0.5,
            y,
            Some(p.text_dim),
        );
        y += reason.height() + 16.0;
        let mut bx = (w - row) * 0.5;
        let pointer = self.pointer;
        self.surface_buttons.clear();
        for (i, (action, bw)) in actions.into_iter().zip(widths).enumerate() {
            let rect = Rect::new(bx, y, bw, ActionButton::H);
            button(action, i == 0).draw(
                canvas,
                root,
                &mut self.engine,
                rect,
                rect.contains(pointer.0, pointer.1),
            );
            self.surface_buttons.push((rect, action));
            bx += bw + 8.0;
        }
    }

    /// The banner or empty-state button under `(x, y)`, if any.
    pub(super) fn surface_hit(&self, x: f32, y: f32) -> Option<Action> {
        self.surface_buttons
            .iter()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, action)| *action)
    }
}

pub(super) struct BannerLayout {
    pub rect: Rect,
    title: parley::Layout<theme::Brush>,
    title_at: (f32, f32),
    reason: Option<(parley::Layout<theme::Brush>, (f32, f32))>,
    pub buttons: Vec<(Rect, Action)>,
}

const TOP: f32 = 8.0;
const PAD_X: f32 = 14.0;
const PAD_Y: f32 = 12.0;
const ICON: f32 = 16.0;
const GAP: f32 = 10.0;
const TITLE: theme::TextStyle =
    theme::TextStyle::new(theme::text_metrics::SM, theme::FontWeight::SemiBold);

/// The actions that lead: the way forward that keeps the edits. *Reload from
/// disk* never does — it throws them away.
fn primary(action: Action) -> bool {
    matches!(
        action,
        Action::TryAgain | Action::Reopen | Action::Convert | Action::OpenInApp
    )
}

fn button(action: Action, primary: bool) -> ActionButton<'static> {
    ActionButton::new(
        action_label(action),
        if primary {
            ActionStyle::Primary
        } else {
            ActionStyle::Secondary
        },
        None,
    )
}

/// What a surface button says. The `…` menu's rows say the same.
pub fn action_label(action: Action) -> &'static str {
    use koru_i18n::Key;
    label(match action {
        Action::Reload => Key::FileReloadFromDisk,
        Action::SaveCopy => Key::DirectorySaveCopy,
        Action::OpenInApp => Key::FileOpenInDefaultApp,
        Action::ShowPlain => Key::DirectoryOpenPlainText,
        Action::ShowFormatted => Key::DirectoryOpenFormatted,
        Action::Convert => Key::FilePreviewConvert,
        Action::AddToFolder => Key::FilePreviewAddToFolder,
        Action::ImportFile => Key::FilePreviewImportFile,
        Action::KeepMine => Key::FileKeepMine,
        Action::TryAgain => Key::FileTryAgain,
        Action::Reopen => Key::FileReopen,
        Action::CopyDetails => Key::FileCopyDetails,
        Action::Rename => Key::FileRename,
        Action::ShowInFolder => {
            if cfg!(target_os = "macos") {
                Key::DirectoryShowInFinder
            } else {
                Key::DirectoryShowInExplorer
            }
        }
        Action::CopyPath => Key::FileCopyPath,
    })
}
