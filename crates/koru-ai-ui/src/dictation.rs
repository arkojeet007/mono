// SPDX-License-Identifier: MPL-2.0

//! **Voice input in the composer** (koru-ai D103): the round microphone button
//! at rest, and the compact inline recording pill beside Send while recording.
//!
//! ```text
//!   idle          [+] [12 ▾]  Message CFO                           [✦] [🎤] [↑]
//!   listening     [+] [12 ▾]  |Listening…                        [■ 0:02 ·····] [↑]
//!   realtime      [+] [12 ▾]  Can you hear me now? …|            [■ 0:07 ·▂█▅·] [↑]
//!   compact       [+] [12 ▾]  Words appear when you stop · Switch… [■ 0:05 ·▂█▅·] [↑]
//!   transcribing  [+] [12 ▾]  Adding your words…                 [◌ Transcribing…] [↑]
//!   downloading   [+] [12 ▾]  ◌ Downloading High accuracy… 42%      [Cancel] [↑]
//! ```
//!
//! ## What is here, and what is not
//!
//! **The words are not here.** A dictation is the editor's ephemeral
//! composition over the composer's own document — `ChatComposer`'s
//! `DictationTarget` — and the controller deciding what happens to it is
//! `koru_dictation::Dictation`, owned by the host. On the High accuracy model,
//! words stream in live at the caret while `■ 0:07 ·▂█▅·` sits beside Send; on
//! the Compact model, the same pill runs while a placeholder explains that
//! words will appear when stopped and offers a one-click *Switch to High
//! accuracy* link.
//!
//! No audio, no microphone and no model are touched from here, so nothing in
//! this module can block the UI thread; the host's controller talks to the
//! Agent-owned voice worker as it always has.
//!
//! ## Frames
//!
//! **Only while the microphone is open.** The 5-bar level meter updates on
//! [`FRAME`] through `maintenance_deadline`, never `animating` (the host's
//! 8 ms wake). When idle, loading, transcribing, or finished, the deadline is
//! `None`.
//!
//! ## Built as elements
//!
//! The inline pill is a `koru_draw::el` tree laid out into the composer
//! shell's `ComposerMicrophone` slot so painting, hit-testing and F12
//! inspector ancestry agree by construction.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use koru_draw::el::{
    Action, El, ElState, Frame, FrameCx, Interaction, Key as ElKey, Leaf, Role, TextCache, leaf,
    row,
};
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme::{self, role};
use koru_draw::{icons, scene};
use koru_ui::tooltip::{Tooltip, TooltipContent};
use vello::Scene;
use vello::kurbo::Affine;
use winit::keyboard::{Key, NamedKey};

use super::{BUTTON_H, COMPOSER_ICON_SIZE, ChatSurface, Focus};

/// The loudest level a host reports: `koru_voice::LevelBucket::MAX`. Written
/// here rather than linked, because this crate links no voice crate — the
/// host converts, and a louder number is clamped rather than refused.
pub(crate) const LEVEL_MAX: u8 = 8;

/// **What a host's dictation is doing, as the composer draws it.**
///
/// Four `Copy` fields and never the words: the pill needs *that* somebody is
/// speaking and how loudly, whether the microphone is open yet, whether the
/// last words are being finished, and whether the active model streams words
/// in realtime (High accuracy) or transcribes on stop (Compact).
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct DictationShown {
    /// The input level, `0..=`[`LEVEL_MAX`].
    pub level: u8,
    /// The microphone is open. `false` while a model loads: the clock has not
    /// started and the level bars rest as five dots.
    pub listening: bool,
    /// The recording was stopped and the recogniser is finishing the last
    /// words. The pill flips to *Transcribing…* and Send stays dimmed.
    pub finishing: bool,
    /// `true` when the active speech model writes words in realtime (High
    /// accuracy); `false` when words arrive only on stop (Compact).
    pub realtime: bool,
}

/// **Inline download progress** while upgrading to the High accuracy model
/// from the composer's Compact placeholder link.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct DictationDownload {
    /// `0.0..=1.0` while bytes are arriving, or `None` while resolving.
    pub fraction: Option<f32>,
}

/// **What a press means while the composer records**, answered before the
/// press reaches anything — see [`ChatSurface::dictation_press_at`].
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum DictationPress {
    /// Recording pill (`■ 0:07 ·▂█▅·`), or anywhere else on the composer:
    /// finish the last words and keep them in the composer.
    Stop,
    /// Throw away what this recording put in; what was typed before stays.
    Cancel,
    /// Send button (`↑`) while recording with text: stop, commit the final
    /// words, and send immediately.
    StopAndSend,
    /// *Switch to High accuracy* link inside the Compact batch placeholder:
    /// cancel the Compact capture and switch/download the High accuracy model.
    SwitchToHighAccuracy,
}

/// One level-meter frame while the microphone is open (~30 fps).
pub(crate) const FRAME: Duration = Duration::from_millis(33);

/// How often a new bar sample enters the 5-bar meter.
const BAR_EVERY: Duration = Duration::from_millis(80);

/// Five compact bars (`·····` at rest, `·▂█▅·` while speaking).
const BAR_COUNT: usize = 5;
const BAR_W: f32 = 2.0;
const BAR_GAP: f32 = 2.0;
const BAR_MIN_H: f32 = 2.0;
const BAR_MAX_H: f32 = 12.0;
const BARS_W: f32 = BAR_COUNT as f32 * BAR_W + (BAR_COUNT - 1) as f32 * BAR_GAP;

/// Envelope weights across the five bars so live speech pulses organically
/// around the centre while silence settles to five crisp 2 px dots.
const BAR_ENVELOPE: [f32; BAR_COUNT] = [0.45, 0.85, 1.0, 0.78, 0.45];

/// The most recent samples kept for the 5-bar meter and catch-up tests.
const MAX_BARS: usize = 64;

/// After a stall (a window dragged, a machine slept) the meter catches up
/// at most this many samples and then resumes from now.
const CATCH_UP: u32 = 32;

/// Stop square size inside the recording pill.
const STOP_SQUARE: f32 = 9.0;
const PILL_PAD_L: f32 = 9.0;
const PILL_PAD_R: f32 = 10.0;
const PILL_GAP: f32 = 6.0;
const PILL_MIN_W: f32 = 88.0;
const SPINNER_ICON_SIZE: f32 = 13.0;
const HINT_WORD_GAP: f32 = 4.0;
const DOWNLOAD_TRACK_W: f32 = 72.0;
const DOWNLOAD_TRACK_H: f32 = 4.0;

const SURFACE: &str = "Composer dictation";
/// Element keys for hit-testing and F12 inspector identity.
pub(crate) const STOP: ElKey = ElKey::surface(SURFACE, "stop");
pub(crate) const DOWNLOAD_CANCEL: ElKey = ElKey::surface(SURFACE, "download-cancel");
/// Developer names shown in the inspector.
pub(crate) const ROW: &str = "Dictation pill";
pub(crate) const PILL_FACE: &str = "Recording pill";

/// Tooltip family keys: idle microphone, recording pill, and upgrade link.
const TIP_MIC: u64 = 1;
const TIP_STOP: u64 = 3;

/// **The composer's voice input**: whether the host offers it, whether the
/// microphone was pressed, the live recording, and any inline model download.
#[derive(Default)]
pub(crate) struct ComposerDictation {
    /// The host can dictate into this composer — it owns a controller and
    /// voice is available on this installation.
    pub(crate) offered: bool,
    /// The microphone was pressed; the host begins a dictation and takes it.
    wants: bool,
    live: Option<Recording>,
    /// Armed when the user clicks Send (`↑`) while recording with text: once
    /// the final transcript commits and the session closes, send the message.
    send_on_commit: bool,
    /// Inline download progress while switching to High accuracy from the
    /// composer's Compact placeholder link.
    download: Option<DictationDownload>,
    /// User clicked the inline `Cancel` pill while downloading High accuracy.
    wants_cancel_download: bool,
    /// Cached screen rect of the clickable *Switch to High accuracy* link from
    /// the most recent paint/layout pass, for hover and hit-testing.
    switch_link_rect: Option<Rect>,
    /// Whether the pointer is currently over *Switch to High accuracy*.
    switch_link_hovered: bool,
    tooltip: Tooltip,
    /// The chevron/right-click panel: which microphone, and *Hold to record*
    /// ([`crate::microphone`]).
    pub(crate) microphone: crate::microphone::Panel,
}

impl ComposerDictation {
    /// Let the tooltip over the microphone or recording pill go.
    pub(crate) fn tooltip_clear(&mut self) {
        self.tooltip.clear();
    }
}

/// One recording, from the host's first `Some` to its `None`.
struct Recording {
    shown: DictationShown,
    /// When the microphone opened: the timer's zero. `None` while it has not.
    since: Option<Instant>,
    /// When the recording was stopped: the timer holds here.
    stopped: Option<Instant>,
    /// Recent sampled levels, oldest first.
    levels: VecDeque<u8>,
    /// When the newest sample was taken.
    sampled: Instant,
    /// The next meter frame.
    next_frame: Instant,
}

impl Recording {
    fn new(shown: DictationShown, now: Instant) -> Self {
        let mut recording = Recording {
            shown: DictationShown::default(),
            since: None,
            stopped: None,
            levels: VecDeque::new(),
            sampled: now,
            next_frame: now + FRAME,
        };
        recording.update(shown, now);
        recording
    }

    /// Take the host's latest. Answers whether anything drawn changed.
    fn update(&mut self, shown: DictationShown, now: Instant) -> bool {
        let shown = DictationShown {
            level: shown.level.min(LEVEL_MAX),
            ..shown
        };
        if self.since.is_none() && shown.listening {
            self.since = Some(now);
            self.sampled = now;
            self.next_frame = now + FRAME;
        }
        if self.stopped.is_none() && shown.finishing {
            self.stopped = Some(now);
        }
        let changed = self.shown != shown;
        self.shown = shown;
        changed
    }

    /// Whether the level meter is moving: the microphone open, and not stopped.
    fn running(&self) -> bool {
        self.since.is_some() && self.stopped.is_none()
    }

    /// How long the microphone has been open, held at the stop.
    fn clock(&self, now: Instant) -> Duration {
        self.since.map_or(Duration::ZERO, |since| {
            self.stopped.unwrap_or(now).saturating_duration_since(since)
        })
    }

    /// Bring the samples up to `now`: one sample per [`BAR_EVERY`].
    fn sample(&mut self, now: Instant) {
        let mut pushed = 0;
        while now.saturating_duration_since(self.sampled) >= BAR_EVERY {
            if pushed == CATCH_UP {
                self.sampled = now;
                break;
            }
            self.levels.push_back(self.shown.level);
            if self.levels.len() > MAX_BARS {
                self.levels.pop_front();
            }
            self.sampled += BAR_EVERY;
            pushed += 1;
        }
    }

    /// How far the sample phase has advanced since the newest sample, `0..1`.
    #[cfg(test)]
    fn phase(&self, now: Instant) -> f32 {
        if self.since.is_none() {
            return 0.0;
        }
        let at = self.stopped.unwrap_or(now);
        (at.saturating_duration_since(self.sampled).as_secs_f32() / BAR_EVERY.as_secs_f32())
            .clamp(0.0, 1.0)
    }

    /// Five normalized bar intensities (`0.0..=1.0`) for the inline pill.
    fn mini_bars(&self) -> [f32; BAR_COUNT] {
        if self.since.is_none() {
            return [0.0; BAR_COUNT];
        }
        let mut out = [0.0f32; BAR_COUNT];
        for (i, slot) in out.iter_mut().enumerate() {
            // Pull the 5 most recent samples oldest-to-newest so energy flows
            // left-to-right across the five bars while peaking near the centre.
            let sample = self
                .levels
                .len()
                .checked_sub(BAR_COUNT - i)
                .map(|k| self.levels[k])
                .unwrap_or(self.shown.level);
            let norm = f32::from(sample) / f32::from(LEVEL_MAX);
            *slot = (norm * BAR_ENVELOPE[i]).clamp(0.0, 1.0);
        }
        out
    }
}

/// `0:07`, `1:23`, `12:05`.
pub(crate) fn clock_text(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

thread_local! {
    /// Layout cache for the inline recording pill so hit-testing between frames
    /// needs no borrowed `TextEngine`.
    static LAYOUT: RefCell<Option<(TextEngine, TextCache)>> = const { RefCell::new(None) };
}

fn layout(tree: &El, area: Rect, cx: FrameCx) -> Frame {
    LAYOUT.with_borrow_mut(|slot| {
        let (engine, cache) = slot.get_or_insert_with(|| (TextEngine::new(), TextCache::default()));
        tree.layout(engine, cache, area, cx)
    })
}

impl ChatSurface {
    /// **Offer voice input here**: the host owns a dictation controller and
    /// voice is available on this installation. Shows the microphone.
    pub fn offer_dictation(&mut self, offered: bool) {
        self.dictation.offered = offered;
    }

    /// Whether the microphone was pressed since the host last asked. Taken by
    /// the asking: the host begins one dictation into this composer, through
    /// the same path its shortcut takes.
    pub fn take_wants_dictation(&mut self) -> bool {
        std::mem::take(&mut self.dictation.wants)
    }

    /// Whether the user clicked the inline *Cancel* pill while downloading the
    /// High accuracy model. Taken by the asking.
    pub fn take_wants_cancel_voice_download(&mut self) -> bool {
        std::mem::take(&mut self.dictation.wants_cancel_download)
    }

    /// Whether the composer is showing a recording.
    pub fn dictating(&self) -> bool {
        self.dictation.live.is_some()
    }

    /// Whether the composer is showing an inline High accuracy model download.
    pub fn dictation_downloading(&self) -> bool {
        self.dictation.download.is_some()
    }

    /// Show, update, or clear the inline High accuracy model download progress
    /// inside the composer. Answers whether anything drawn changed.
    pub fn set_dictation_download(&mut self, download: Option<DictationDownload>) -> bool {
        if self.dictation.download == download {
            return false;
        }
        self.dictation.download = download;
        if download.is_none() {
            self.dictation.wants_cancel_download = false;
        } else {
            self.close_microphones();
            self.dictation.tooltip.clear();
        }
        true
    }

    /// Arm automatic send once the current dictation's final transcript commits.
    pub fn arm_dictation_send(&mut self) {
        if self.dictating() {
            self.dictation.send_on_commit = true;
        }
    }

    /// Clear any armed send-on-commit (called when a dictation is cancelled).
    pub fn clear_dictation_send(&mut self) {
        self.dictation.send_on_commit = false;
    }

    /// If the user clicked Send (`↑`) while recording, submit the committed
    /// composer text now. Answers whether a message was sent/queued.
    pub fn finish_armed_dictation_send(&mut self) -> bool {
        if !std::mem::take(&mut self.dictation.send_on_commit) {
            return false;
        }
        if !self.composer_has_content() {
            return false;
        }
        self.activate_send_button()
    }

    /// Whether the composer's right slot holds an inline dictation/download pill
    /// rather than the idle Agent chip + microphone button.
    pub(crate) fn dictation_pill_active(&self) -> bool {
        self.dictating() || self.dictation.download.is_some()
    }

    /// Whether dictation is active with the Compact (non-realtime) model and
    /// not yet transcribing.
    pub(crate) fn dictating_compact(&self) -> bool {
        self.dictation
            .live
            .as_ref()
            .is_some_and(|live| !live.shown.realtime && live.stopped.is_none())
    }

    /// Compact recording on an empty composer: the batch placeholder + upgrade
    /// link sits inside `ComposerText`.
    pub(crate) fn dictating_compact_empty(&self) -> bool {
        self.dictating_compact()
            && self.composer.is_blank()
            && !self.composer.has_composition_text()
    }

    /// Compact recording when the composer already holds typed text: the draft
    /// stays visible above and the batch hint + upgrade link sits in the footer.
    pub(crate) fn dictating_compact_with_draft(&self) -> bool {
        self.dictating_compact() && !self.composer.is_blank()
    }

    /// Recording stopped and awaiting final transcript (*Transcribing…*).
    pub(crate) fn dictating_finishing(&self) -> bool {
        self.dictation
            .live
            .as_ref()
            .is_some_and(|live| live.stopped.is_some())
    }

    /// Recording live with the High accuracy (realtime) model.
    pub(crate) fn dictating_realtime(&self) -> bool {
        self.dictation
            .live
            .as_ref()
            .is_some_and(|live| live.shown.realtime && live.stopped.is_none())
    }

    /// Whether clicking Send (`↑`) while recording should stop-and-send.
    pub(crate) fn dictation_send_enabled(&self) -> bool {
        if self.dictation.download.is_some() || self.dictating_finishing() {
            return false;
        }
        !self.awaiting_model()
            && (self.composer_has_content() || self.composer.has_composition_text())
    }

    /// **What the host's dictation is doing**, pushed whenever it may have
    /// changed and `None` the pass it ends. Answers whether anything drawn
    /// changed, so the host redraws no more often than that.
    pub fn show_dictation(&mut self, shown: Option<DictationShown>, now: Instant) -> bool {
        let Some(shown) = shown else {
            let ended = self.dictation.live.take().is_some();
            if ended {
                self.dictation.tooltip.clear();
                self.dictation.switch_link_rect = None;
                self.dictation.switch_link_hovered = false;
            }
            return ended;
        };
        match &mut self.dictation.live {
            Some(live) => live.update(shown, now),
            None => {
                self.dictation.live = Some(Recording::new(shown, now));
                self.dictation.wants = false;
                self.dictation.send_on_commit = false;
                self.dictation.tooltip.clear();
                self.close_microphones();
                true
            }
        }
    }

    /// **What a press at `(x, y)` means while the composer records**, for the
    /// host to act on before the press reaches anything else:
    /// - *Switch to High accuracy* link -> [`DictationPress::SwitchToHighAccuracy`];
    /// - enabled Send (`↑`) -> [`DictationPress::StopAndSend`];
    /// - recording pill (`■ 0:07 ·▂█▅·`), or any other press inside the
    ///   composer -> [`DictationPress::Stop`];
    /// - outside the composer -> `None` (ordinary press).
    pub fn dictation_press_at(&self, x: f32, y: f32) -> Option<DictationPress> {
        if self.bot_move.locked() {
            return None;
        }
        self.dictation.live.as_ref()?;
        if self.dictating_compact()
            && self
                .dictation
                .switch_link_rect
                .is_some_and(|r| r.contains(x, y))
        {
            return Some(DictationPress::SwitchToHighAccuracy);
        }
        if self.dictation_send_enabled() && self.send_button().contains(x, y) {
            return Some(DictationPress::StopAndSend);
        }
        if let Some(pill) = self.dictation_pill_rect()
            && pill.contains(x, y)
        {
            return Some(DictationPress::Stop);
        }
        self.composer_hit_rect
            .contains(x, y)
            .then_some(DictationPress::Stop)
    }

    /// Where the microphone is, as of the last frame, while it shows.
    #[doc(hidden)]
    pub fn microphone_for_host_test(&self) -> Option<Rect> {
        self.mic_button().filter(|_| !self.dictation_pill_active())
    }

    /// Where the inline recording pill sits, as of the last frame, while
    /// recording.
    #[doc(hidden)]
    pub fn dictation_pill_for_host_test(&self) -> Option<Rect> {
        self.dictating()
            .then(|| self.dictation_pill_rect())
            .flatten()
    }

    /// Where the *Switch to High accuracy* link sits, as of the last frame,
    /// while recording with the Compact model.
    #[doc(hidden)]
    pub fn dictation_switch_link_for_host_test(&self) -> Option<Rect> {
        self.dictating_compact()
            .then_some(self.dictation.switch_link_rect)
            .flatten()
    }

    /// The microphone slot (idle round button, or inline pill while recording /
    /// downloading). `None` where the host offers no voice input and no pill
    /// is active.
    pub(crate) fn mic_button(&self) -> Option<Rect> {
        if !self.dictation.offered && !self.dictation_pill_active() {
            return None;
        }
        if let Some(shell) = &self.composer_shell {
            return shell.microphone();
        }
        let send = self.send_button();
        let gap = theme::Space::S2.px(theme::Profile::Desktop);
        Some(Rect::new(send.x - gap - send.w, send.y, send.w, send.h))
    }

    /// The inline recording or download-cancel pill's rect inside the toolbar.
    pub(crate) fn dictation_pill_rect(&self) -> Option<Rect> {
        if !self.dictation_pill_active() {
            return None;
        }
        if let Some(shell) = &self.composer_shell
            && let Some(rect) = shell.microphone()
        {
            return Some(rect);
        }
        let send = self.send_button();
        let gap = theme::Space::S2.px(theme::Profile::Desktop);
        let width = PILL_MIN_W;
        Some(Rect::new(send.x - gap - width, send.y, width, send.h))
    }

    /// Measure the right-side inline pill width for the current state so
    /// `composer_shell` reserves its exact slot beside Send.
    pub(crate) fn dictation_pill_width(&mut self, now: Instant) -> f32 {
        if self.dictation.download.is_some() {
            let label = koru_i18n::t(self.lang, koru_i18n::Key::AiDictationCancelDownload);
            let w = self
                .engine
                .simple_layout(label, role::meta())
                .width()
                .ceil();
            return (w + PILL_PAD_R * 2.0).max(56.0);
        }
        let Some(live) = self.dictation.live.as_ref() else {
            return BUTTON_H;
        };
        if live.stopped.is_some() {
            let label = koru_i18n::t(self.lang, koru_i18n::Key::AiDictationTranscribing);
            let w = self
                .engine
                .simple_layout(label, role::meta())
                .width()
                .ceil();
            return PILL_PAD_L + SPINNER_ICON_SIZE + PILL_GAP + w + PILL_PAD_R;
        }
        let timer = clock_text(live.clock(now));
        let timer_w = self
            .engine
            .simple_layout(&timer, role::row())
            .width()
            .ceil();
        (PILL_PAD_L + STOP_SQUARE + PILL_GAP + timer_w + PILL_GAP + BARS_W + PILL_PAD_R)
            .max(PILL_MIN_W)
    }

    /// Accessible name for the active inline pill slot.
    pub(crate) fn dictation_pill_name(&self) -> &'static str {
        if self.dictation.download.is_some() {
            return koru_i18n::t(self.lang, koru_i18n::Key::AiDictationCancelDownload);
        }
        if self.dictating_finishing() {
            koru_i18n::t(self.lang, koru_i18n::Key::AiDictationTranscribing)
        } else {
            koru_i18n::t(self.lang, koru_i18n::Key::AiDictationStop)
        }
    }

    /// The inline pill as a `koru_draw::el` tree, laid out into its slot.
    fn dictation_pill_tree(&self, now: Instant) -> Option<El> {
        if self.dictation.download.is_some() {
            let label = koru_i18n::t(self.lang, koru_i18n::Key::AiDictationCancelDownload);
            return Some(
                row(ROW).items_center().child(
                    leaf(
                        PILL_FACE,
                        DownloadCancelPill {
                            label: label.to_owned(),
                        },
                    )
                    .semantic()
                    .id(DOWNLOAD_CANCEL)
                    .hit()
                    .action(Action::Click)
                    .semantics(Role::Button)
                    .name(koru_i18n::Key::AiDictationCancelDownload)
                    .fill(),
                ),
            );
        }
        let live = self.dictation.live.as_ref()?;
        let finishing = live.stopped.is_some();
        let pill = RecordingPill {
            finishing,
            timer: clock_text(live.clock(now)),
            bars: live.mini_bars(),
            transcribing_label: koru_i18n::t(self.lang, koru_i18n::Key::AiDictationTranscribing)
                .to_owned(),
        };
        Some(
            row(ROW).items_center().child(
                leaf(PILL_FACE, pill)
                    .semantic()
                    .id(STOP)
                    .hit()
                    .action(Action::Click)
                    .semantics(Role::Button)
                    .name(if finishing {
                        koru_i18n::Key::AiDictationTranscribing
                    } else {
                        koru_i18n::Key::AiDictationStop
                    })
                    .disabled(finishing)
                    .fill(),
            ),
        )
    }

    /// The inline pill's resolved frame, under the pointer as it is now.
    #[cfg(test)]
    pub(crate) fn dictation_frame(&self, now: Instant) -> Option<(El, Frame)> {
        let tree = self.dictation_pill_tree(now)?;
        let area = self.dictation_pill_rect()?;
        let hot = layout(&tree, area, FrameCx::root()).hit_at(self.pointer.0, self.pointer.1);
        let frame = layout(
            &tree,
            area,
            FrameCx::root().with_interaction(Interaction {
                hot,
                ..Interaction::default()
            }),
        );
        Some((tree, frame))
    }

    /// Paint the inline recording pill (`■ 0:07 ·▂█▅·` / `◌ Transcribing…`) or
    /// inline download `Cancel` pill inside its `ComposerMicrophone` slot.
    pub(crate) fn draw_dictation_pill(&mut self, canvas: &mut Scene, root: Affine, slot: Rect) {
        let now = Instant::now();
        let Some(tree) = self.dictation_pill_tree(now) else {
            return;
        };
        let hot = layout(&tree, slot, FrameCx::root()).hit_at(self.pointer.0, self.pointer.1);
        let frame = layout(
            &tree,
            slot,
            FrameCx::root().with_interaction(Interaction {
                hot,
                ..Interaction::default()
            }),
        );
        frame.paint(&tree, canvas, root, &mut self.engine);
    }

    /// Compute and paint the Compact batch placeholder (`Words appear when you
    /// stop · Switch to High accuracy for realtime dictation`) inside `rect`,
    /// recording the exact clickable bounds of *Switch to High accuracy*.
    ///
    /// When `footer` is `true`, uses the shorter `Words append when you stop`
    /// copy at `role::meta()` for the footer lane beneath an existing draft.
    pub(crate) fn draw_dictation_batch_hint(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        rect: Rect,
        footer: bool,
    ) {
        let p = theme::p();
        let text_role = if footer { role::meta() } else { role::row() };
        let before = koru_i18n::t(
            self.lang,
            if footer {
                koru_i18n::Key::AiDictationBatchAppendBefore
            } else {
                koru_i18n::Key::AiDictationBatchBefore
            },
        );
        let link = koru_i18n::t(self.lang, koru_i18n::Key::AiDictationSwitchHighAccuracy);
        let after = koru_i18n::t(
            self.lang,
            if footer {
                koru_i18n::Key::AiDictationBatchAppendAfter
            } else {
                koru_i18n::Key::AiDictationBatchAfter
            },
        );
        let before_l = self.engine.simple_layout(before, text_role);
        let link_l = self.engine.simple_layout(link, text_role);
        let after_l = self.engine.simple_layout(after, text_role);

        let all_w =
            before_l.width() + HINT_WORD_GAP + link_l.width() + HINT_WORD_GAP + after_l.width();
        let two_w = before_l.width() + HINT_WORD_GAP + link_l.width();
        let show_before = two_w <= rect.w;
        let show_after = all_w <= rect.w;

        let line_h = before_l.height().max(link_l.height());
        let y = rect.y + (rect.h - line_h) * 0.5;
        let mut x = rect.x;
        let _scope = koru_draw::inspect::scope(
            if footer {
                "DictationFooterHint"
            } else {
                "DictationBatchPlaceholder"
            },
            "element",
            root,
            scene::rect(rect.x, rect.y, rect.w, rect.h),
            |record| {
                record.property("tier", "compact", "batch-dictation");
            },
        );
        if show_before {
            scene::draw_layout_first_line(canvas, root, &before_l, x, y, Some(p.placeholder));
            x += before_l.width() + HINT_WORD_GAP;
        }
        let link_rect = Rect::new(
            x,
            rect.y,
            link_l.width().min((rect.x + rect.w - x).max(0.0)),
            rect.h,
        );
        let hovered = link_rect.w > 0.0 && link_rect.contains(self.pointer.0, self.pointer.1);
        self.dictation.switch_link_rect = (link_rect.w > 0.0).then_some(link_rect);
        self.dictation.switch_link_hovered = hovered;
        if link_rect.w > 0.0 {
            let _link_scope = koru_draw::inspect::scope(
                "SwitchToHighAccuracy",
                "element",
                root,
                scene::rect(link_rect.x, link_rect.y, link_rect.w, link_rect.h),
                |record| {
                    record.property("action", "switch to high accuracy dictation", "link");
                },
            );
            scene::draw_layout_first_line(canvas, root, &link_l, x, y, Some(p.link.fg));
            if hovered {
                let under_y = y + link_l.height() - 1.0;
                scene::fill(
                    canvas,
                    root,
                    p.link.fg,
                    &scene::rect(x, under_y, link_l.width(), 1.0),
                );
            }
            x += link_l.width() + HINT_WORD_GAP;
        }
        if show_after {
            scene::draw_layout_first_line(canvas, root, &after_l, x, y, Some(p.placeholder));
        }
    }

    /// Paint the inline High accuracy download status row (`◌ Downloading High
    /// accuracy model… 42%` + progress bar) inside `rect`.
    pub(crate) fn draw_dictation_download_row(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        rect: Rect,
    ) {
        let Some(download) = self.dictation.download else {
            return;
        };
        let p = theme::p();
        let _scope = koru_draw::inspect::scope(
            "DictationDownloadStatus",
            "element",
            root,
            scene::rect(rect.x, rect.y, rect.w, rect.h),
            |record| {
                record.property("action", "downloading high accuracy model", "status");
            },
        );
        let mut x = rect.x;
        let icon = self.engine.icon_layout(icons::CIRCLE_NOTCH, 14.0);
        let icon_y = rect.y + (rect.h - icon.height()) * 0.5;
        scene::draw_layout_first_line(canvas, root, &icon, x, icon_y, Some(p.link.fg));
        x += icon.width() + 8.0;

        let base = koru_i18n::t(
            self.lang,
            koru_i18n::Key::AiDictationDownloadingHighAccuracy,
        );
        let text = match download.fraction {
            Some(fraction) => {
                let pct = (fraction.clamp(0.0, 1.0) * 100.0).round() as u32;
                format!("{base} {pct}%")
            }
            None => base.to_owned(),
        };
        let label = self.engine.simple_layout(&text, role::row());
        let label_y = rect.y + (rect.h - label.height()) * 0.5;
        scene::draw_layout_first_line(canvas, root, &label, x, label_y, Some(p.text_dim));
        x += label.width() + 10.0;

        let remaining = rect.x + rect.w - x;
        if remaining >= 36.0 {
            let track_w = remaining.min(DOWNLOAD_TRACK_W);
            let track_y = rect.y + (rect.h - DOWNLOAD_TRACK_H) * 0.5;
            scene::fill(
                canvas,
                root,
                p.panel_border,
                &scene::rrect(
                    x,
                    track_y,
                    track_w,
                    DOWNLOAD_TRACK_H,
                    DOWNLOAD_TRACK_H * 0.5,
                ),
            );
            let fill_frac = download.fraction.map_or(0.25, |f| f.clamp(0.06, 1.0));
            scene::fill(
                canvas,
                root,
                p.link.fg,
                &scene::rrect(
                    x,
                    track_y,
                    track_w * fill_frac,
                    DOWNLOAD_TRACK_H,
                    DOWNLOAD_TRACK_H * 0.5,
                ),
            );
        }
    }

    /// The idle round microphone button, beside Send, while nothing is
    /// recording or downloading.
    pub(crate) fn draw_mic(&mut self, canvas: &mut Scene, root: Affine, mic: Rect) {
        if self.dictation_pill_active() {
            return;
        }
        let p = theme::p();
        let disabled = self.awaiting_model();
        let shape = scene::rrect(mic.x, mic.y, mic.w, mic.h, mic.h * 0.5);
        let (fill, ink) = if disabled {
            (p.row_selected, p.text_dim)
        } else {
            (p.code_bg, p.text)
        };
        scene::fill(canvas, root, fill, &shape);
        if !disabled && mic.contains(self.pointer.0, self.pointer.1) {
            scene::fill(canvas, root, p.hover_tint, &shape);
        }
        let glyph = self
            .engine
            .icon_layout(icons::MICROPHONE, COMPOSER_ICON_SIZE);
        scene::draw_layout_first_line(
            canvas,
            root,
            &glyph,
            mic.x + (mic.w - glyph.width()) * 0.5,
            mic.y + (mic.h - glyph.height()) * 0.5,
            Some(ink),
        );
    }

    /// The tooltip over the microphone or the inline recording pill.
    pub(crate) fn draw_dictation_tooltip(&mut self, canvas: &mut Scene, root: Affine) {
        self.dictation.tooltip.draw(
            canvas,
            root,
            &mut self.engine,
            self.viewport,
            Instant::now(),
        );
    }

    /// **A press on the idle microphone, inline download cancel, or active
    /// recording composer.** `None` when the press is none of those.
    pub(crate) fn dictation_mouse_down(&mut self, x: f32, y: f32) -> Option<bool> {
        if self.dictation.download.is_some() {
            if let Some(pill) = self.dictation_pill_rect()
                && pill.contains(x, y)
            {
                self.dictation.wants_cancel_download = true;
                return Some(true);
            }
            return self.composer_hit_rect.contains(x, y).then_some(true);
        }
        if self.dictation.live.is_some() {
            return self.composer_hit_rect.contains(x, y).then_some(true);
        }
        let mic = self.mic_button()?;
        if !mic.contains(x, y) {
            return None;
        }
        if self.awaiting_model() {
            return Some(true);
        }
        self.dictation.wants = true;
        self.dictation.tooltip.clear();
        self.focus = Focus::Composer;
        Some(true)
    }

    /// **A key while the composer records** is the host's: Escape cancels and
    /// any other non-modifier key stops and keeps. This keeps keys that reach
    /// the surface away from the editor mid-composition — and keeps Escape
    /// from arming the stop of a running reply.
    pub(crate) fn dictation_key(&mut self, key: &Key) -> Option<bool> {
        self.dictation.live.as_ref()?;
        let modifier = matches!(
            key,
            Key::Named(
                NamedKey::Control
                    | NamedKey::Shift
                    | NamedKey::Alt
                    | NamedKey::AltGraph
                    | NamedKey::Super
                    | NamedKey::Meta
                    | NamedKey::Hyper
            )
        );
        (!modifier).then_some(true)
    }

    /// **The pointer moved**: hover feedback for the microphone, inline
    /// recording pill, download cancel pill, and *Switch to High accuracy*
    /// link, plus tooltips. Answers whether anything changed.
    pub(crate) fn dictation_hover(&mut self, old: (f32, f32), x: f32, y: f32) -> bool {
        let now = Instant::now();
        let before_link = self.dictation.switch_link_hovered;
        let after_link = self.dictating_compact()
            && self
                .dictation
                .switch_link_rect
                .is_some_and(|r| r.contains(x, y));
        self.dictation.switch_link_hovered = after_link;
        let before = self.dictation_target_at(old.0, old.1);
        let after = self.dictation_target_at(x, y);
        let lang = self.lang;
        let tip = after.map(|(key, anchor)| match key {
            TIP_MIC if self.awaiting_model() => TooltipContent::new(
                key,
                anchor,
                koru_i18n::t(lang, koru_i18n::Key::AiSelectModelFirst),
            ),
            TIP_MIC => {
                TooltipContent::new(key, anchor, koru_i18n::t(lang, koru_i18n::Key::AiDictate))
                    .with_optional_shortcut(koru_keys::show_hint(
                        koru_keys::ShortcutId::Dictate,
                        koru_keys::Section::Tooltip,
                    ))
            }
            _ => TooltipContent::new(
                key,
                anchor,
                koru_i18n::t(lang, koru_i18n::Key::AiDictationStop),
            ),
        });
        let tooltip = self.dictation.tooltip.set_hover(tip, now);
        tooltip
            || before_link != after_link
            || before.map(|(key, _)| key) != after.map(|(key, _)| key)
    }

    /// The idle microphone or active recording pill under `(x, y)`, as a
    /// tooltip key and anchor.
    fn dictation_target_at(&self, x: f32, y: f32) -> Option<(u64, Rect)> {
        if self.dictation.download.is_some() {
            return None;
        }
        if self.dictation.live.is_none() {
            if self.microphone_panel_open() {
                return None;
            }
            return self
                .mic_button()
                .filter(|mic| mic.contains(x, y))
                .map(|mic| (TIP_MIC, mic));
        }
        if self.dictating_finishing() {
            return None;
        }
        let pill = self.dictation_pill_rect()?;
        pill.contains(x, y).then_some((TIP_STOP, pill))
    }

    /// The next meter frame, or the tooltip's next step. `None` whenever
    /// nothing is recording and no tooltip is waiting.
    pub(crate) fn dictation_deadline(&self) -> Option<Instant> {
        let frame = self
            .dictation
            .live
            .as_ref()
            .filter(|live| live.running())
            .map(|live| live.next_frame);
        [frame, self.dictation.tooltip.maintenance_deadline()]
            .into_iter()
            .flatten()
            .min()
    }

    /// One level-meter frame, when due. Answers whether to redraw.
    pub(crate) fn maintain_dictation(&mut self, now: Instant) -> bool {
        let mut changed = self.dictation.tooltip.maintain(now);
        if let Some(live) = self.dictation.live.as_mut()
            && live.running()
            && now >= live.next_frame
        {
            live.sample(now);
            live.next_frame = now + FRAME;
            changed = true;
        }
        changed
    }

    /// Whether the dictation tooltip is fading in or out.
    pub(crate) fn dictation_animating(&self, now: Instant) -> bool {
        self.dictation.tooltip.animating(now)
    }
}

/// **The inline recording pill** (`■ 0:07 ·▂█▅·` while listening, `◌ Transcribing…`
/// while finalizing).
struct RecordingPill {
    finishing: bool,
    timer: String,
    bars: [f32; BAR_COUNT],
    transcribing_label: String,
}

impl Leaf for RecordingPill {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (PILL_MIN_W, BUTTON_H)
    }

    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        state: ElState,
    ) {
        let p = cx.palette();
        let shape = scene::rrect(at.x, at.y, at.w, at.h, at.h * 0.5);
        scene::fill(canvas, root, p.code_bg, &shape);
        if state.hovered && !state.disabled {
            scene::fill(canvas, root, p.hover_tint, &shape);
        }
        let mut x = at.x + PILL_PAD_L;
        if self.finishing {
            let spinner = engine.icon_layout(icons::CIRCLE_NOTCH, SPINNER_ICON_SIZE);
            scene::draw_layout_first_line(
                canvas,
                root,
                &spinner,
                x,
                at.y + (at.h - spinner.height()) * 0.5,
                Some(p.text_dim),
            );
            x += spinner.width() + PILL_GAP;
            let label = engine.simple_layout(&self.transcribing_label, role::meta());
            scene::draw_layout_first_line(
                canvas,
                root,
                &label,
                x,
                at.y + (at.h - label.height()) * 0.5,
                Some(p.text_dim),
            );
            return;
        }
        // Solid rounded stop square.
        let sq_y = at.y + (at.h - STOP_SQUARE) * 0.5;
        scene::fill(
            canvas,
            root,
            p.text,
            &scene::rrect(x, sq_y, STOP_SQUARE, STOP_SQUARE, 2.0),
        );
        x += STOP_SQUARE + PILL_GAP;
        // Timer label (`0:07`).
        let timer = engine.simple_layout(&self.timer, role::row());
        scene::draw_layout_first_line(
            canvas,
            root,
            &timer,
            x,
            at.y + (at.h - timer.height()) * 0.5,
            Some(p.text),
        );
        // 5-bar live level meter anchored cleanly to the right padding.
        let bars_x = (at.x + at.w - PILL_PAD_R - BARS_W).max(x + timer.width() + PILL_GAP);
        let mid_y = at.y + at.h * 0.5;
        for (i, intensity) in self.bars.iter().copied().enumerate() {
            let bx = bars_x + i as f32 * (BAR_W + BAR_GAP);
            let h = BAR_MIN_H + (BAR_MAX_H - BAR_MIN_H) * intensity;
            let color = if h > 3.0 { p.text } else { p.text_dim };
            scene::fill(
                canvas,
                root,
                color,
                &scene::rrect(bx, mid_y - h * 0.5, BAR_W, h, BAR_W * 0.5),
            );
        }
    }
}

/// **The inline `Cancel` pill** shown beside dimmed Send while downloading the
/// High accuracy speech model.
struct DownloadCancelPill {
    label: String,
}

impl Leaf for DownloadCancelPill {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (56.0, BUTTON_H)
    }

    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        state: ElState,
    ) {
        let p = cx.palette();
        let shape = scene::rrect(at.x, at.y, at.w, at.h, at.h * 0.5);
        scene::fill(canvas, root, p.code_bg, &shape);
        if state.hovered {
            scene::fill(canvas, root, p.hover_tint, &shape);
        }
        let layout = engine.simple_layout(&self.label, role::meta());
        scene::draw_layout_first_line(
            canvas,
            root,
            &layout,
            at.x + (at.w - layout.width()) * 0.5,
            at.y + (at.h - layout.height()) * 0.5,
            Some(if state.hovered { p.text } else { p.text_dim }),
        );
    }
}

#[cfg(test)]
mod tests;
