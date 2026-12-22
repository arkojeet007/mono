// SPDX-License-Identifier: MPL-2.0
//! Main-composer Routine review, using the existing reader and shared action card.
use super::*;
use koru_ai_core::Timestamp;
use koru_ai_core::bots::{BotChatPurpose, BotId};
use koru_ai_wire::bot_routines as wire;
use koru_draw::theme::tokens::{Profile, Space};
use koru_i18n::{Key as Words, t};
use uuid::Uuid;
mod assignment;
mod card;
pub use card::ReviewBody;
mod controls;
pub use controls::{Arrow as ReviewArrow, RunFacts as ReviewRunFacts, Spec as ReviewSpec};
mod run_details;
pub(crate) mod waiting;

/// Desktop supplies one snapshot. Never infer this count from the open chat.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct QueuePill {
    pub count: u64,
    pub results: u64,
    pub through: Option<u64>,
    pub routines: Vec<wire::RoutineShare>,
    pub more: bool,
}
struct CountControl(String, f32);

impl koru_draw::el::Leaf for CountControl {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (self.1, ActionButton::H)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        rect: Rect,
        _: &koru_draw::el::FrameCx,
        state: koru_draw::el::ElState,
    ) {
        draw_count(
            scene,
            root,
            engine,
            rect,
            &self.0,
            state.hovered,
            state.focused,
            1.,
        );
    }
}

impl QueuePill {
    /// The expanded pill for a review hosted outside the conversation.
    pub fn control(engine: &mut TextEngine, label: String) -> koru_draw::el::El {
        let width = count_width(engine, &label);
        koru_draw::el::leaf("Routine review pill", CountControl(label, width)).semantic()
    }
}

fn count_width(engine: &mut TextEngine, label: &str) -> f32 {
    ActionButton::new(label, ActionStyle::Primary, Some(icons::CARET_DOWN)).width(engine)
        + 2.0 * Space::S1.px(Profile::Desktop)
}

fn draw_count(
    canvas: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    rect: Rect,
    label: &str,
    hovered: bool,
    focused: bool,
    turn: f32,
) {
    let p = theme::p();
    let radius = rect.h * 0.5;
    let shape = scene::rrect(rect.x, rect.y, rect.w, rect.h, radius);
    let _scope = koru_draw::inspect::scope(
        "Routine review pill",
        "button",
        root,
        scene::rect(rect.x, rect.y, rect.w, rect.h),
        |record| record.property("radius", "h / 2", "fully round"),
    );
    scene::fill(canvas, root, p.accent, &shape);
    if hovered {
        scene::fill(canvas, root, p.hover_tint, &shape);
    }
    if focused {
        scene::stroke(
            canvas,
            root,
            p.accent,
            theme::BORDER_W,
            &scene::rrect(
                rect.x - 2.0,
                rect.y - 2.0,
                rect.w + 4.0,
                rect.h + 4.0,
                radius + 2.0,
            ),
        );
    }
    let text = engine.simple_layout(label, role::row());
    let caret = engine
        .icon_layout(icons::CARET_DOWN, ActionButton::ICON_SIZE)
        .width();
    let content = text.width() + ActionButton::GAP + caret;
    let x = rect.x + (rect.w - content) * 0.5;
    scene::draw_layout(
        canvas,
        root,
        &text,
        x,
        koru_ui::text_field::baseline_centred_y(&text, rect.y, rect.h),
        Some(p.on_accent),
    );
    paint_turning_caret(
        canvas,
        root,
        engine,
        Rect::new(x + text.width() + ActionButton::GAP, rect.y, caret, rect.h),
        ActionButton::ICON_SIZE,
        turn,
        p.on_accent,
    );
}

pub enum QueueRequest {
    Open { routine: Option<Uuid>, direct: bool },
    Menu,
    Clear { count: u64, through: u64 },
}

#[cfg(test)]
mod tests;

/// A composer attachment keeps its identity while a send is awaiting a receipt.
#[derive(Clone)]
pub(crate) struct Attachment {
    pub detail: wire::ReviewDetail,
    token: Uuid,
}

#[derive(Copy, Clone, PartialEq, Eq, Default, Debug)]
enum MenuAnchor {
    /// Opened from the open card's `< 1 of N ⌄ >` count button (or header).
    #[default]
    Count,
    /// Opened by right-clicking the composer's unread decision cards pill.
    Pill,
}

#[derive(Default)]
pub(crate) struct State {
    profile: Option<Uuid>,
    pill: Option<QueuePill>,
    pill_token: Uuid,
    frozen: Option<QueuePill>,
    queue: Option<QueueRequest>,
    /// Present only for a pane opened from a Needs you pill. The first
    /// page must select this thread before ordinary queue navigation starts.
    assignment: Option<ChatId>,
    seek: bool,
    pub(crate) background: bool,
    revision: Option<(Uuid, u64)>,
    dirty: bool,
    answer: Option<(ChatId, Uuid, Uuid)>,
    pub selected: Option<wire::ReviewDetail>,
    token: Uuid,
    items: Vec<wire::ReviewItem>,
    count: u64,
    next: Option<wire::Cursor>,
    stamp: Option<Timestamp>,
    pending: Option<(Uuid, wire::Command)>,
    requested_token: Uuid,
    failed: bool,
    // Keep a read failure separate from any later composer error.
    read_error: Option<String>,
    retry_read_at: Option<Instant>,
    read_retries: usize,
    open: bool,
    cursor: Part,
    scroll: f32,
    scroll_max: f32,
    header: Option<Rect>,
    body: Option<Rect>,
    footer: Option<Rect>,
    advance: bool,
    /// Where a pending Skip's result sat; the card resumes there once the
    /// refreshed queue arrives.
    skipped_at: Option<usize>,
    resume_at: Option<usize>,
    /// What the card last drew, kept while the next result loads.
    shown: Option<wire::ReviewDetail>,
    /// Each control where it was last drawn: hover, tooltips, presses.
    targets: Vec<(Part, Rect, bool)>,
    /// A whole result being read part by part to be copied.
    copying: Option<(Uuid, String)>,
    /// A save of the result as a document, kept after an uncertain answer.
    saving: Option<wire::Command>,
    save_waiting: bool,
    words: Option<card::WordsLayout>,
    /// Where the words were last drawn, scroll included.
    words_at: Option<Rect>,
    /// The words' selection, anchor then focus, in bytes.
    selection: Option<(usize, usize)>,
    selecting: bool,
    /// The link a press in the words landed on: followed on release unless
    /// the press became a selection, as a chat reply's link is.
    pressed_link: Option<String>,
    /// Where that press landed: a pointer that moves less than
    /// [`LINK_SLOP`] from it is still a click on the link, not a drag
    /// (2026-11-25: "Allow me to click the links" — a hand's tremor between
    /// press and release made a one-letter selection, and the link stayed
    /// shut).
    pressed_at: (f32, f32),
    /// The result whose card's draft the person moved into the composer
    /// to edit: a button pressed then sends the composer's text as it.
    draft_editing: Option<Uuid>,
    /// **Clearing many at once** (Steven, 2026-11-24: "I have 308 events I
    /// won't be able to go through all of them"). Each Routine's share of
    /// the queue, from the last first page.
    routines: Vec<wire::RoutineShare>,
    /// Only this Routine's cards are shown.
    filter: Option<Uuid>,
    /// The count's menu is open (from the card's count button or from
    /// right-clicking the composer's unread decision cards pill).
    menu: bool,
    /// Which surface opened the review menu, controlling anchor placement.
    menu_anchor: MenuAnchor,
    /// Where the menu was last drawn.
    menu_at: Option<Rect>,
    /// A clear waiting on the person's word: every Routine's, or one's.
    confirm: Option<Option<Uuid>>,
    remember_clear: bool,
    /// The Routine to pause once its clear lands, at its revision.
    pause_after: Option<(Uuid, u32)>,
    /// A drag of the card's top edge: where it started, and the card's
    /// height then.
    resizing: Option<(f32, f32)>,
    /// Where the card was last drawn, and the room it had to grow into.
    panel: Option<Rect>,
    room: f32,
    /// **The full view** (Steven, 2026-11-25: "We need a full view expand
    /// mode"): the card takes the conversation's whole height above the
    /// composer, its result in the reading column, its arrows at the sides.
    /// Left on closing the card.
    full: bool,
    /// The full view's side arrows where they were last drawn.
    sides: Vec<(Part, Rect, bool)>,
    /// **Edit the Routine** (Steven, 2026-11-25): its Bot, its id and its
    /// name, taken once by the window, which opens its instructions as a
    /// note.
    edit_request: Option<(Uuid, Uuid, String)>,
    metrics_request: Option<Uuid>,
    /// **The cards settled while the card is open** (Steven, 2026-11-25:
    /// "I pressed enter without fully going over a card ... allow me to go
    /// back"): oldest first, as each was shown, marked with how it was
    /// settled. *Previous* from the first waiting card steps back into them;
    /// they go when the card closes.
    done: Vec<wire::ReviewDetail>,
    /// **The run's details** (Steven, 2026-12-03): open or shut, as the
    /// person left them, from one result to the next until the page closes.
    run_open: bool,
    /// Which result's tool list is filtered or shown in full: both go when
    /// another result is shown.
    run_list: Option<(Uuid, bool, bool)>,
}

/// The most Routines the count's menu lists, most waiting first.
const MENU_ROUTINES: usize = 8;

thread_local! {
    static SKIP_CLEAR_PROMPT: std::cell::RefCell<std::collections::HashSet<Uuid>> = Default::default();
    /// **The height the person dragged the card to** (Steven, 2026-11-25:
    /// "Allow me to grow the card vertically", "Remember the last high
    /// position"; 2026-11-27: "Remember the height of the card the user
    /// selected"): the tallest every Routine card grows before its result
    /// scrolls, in place of [`MAX_PANEL_H`] — one height, the last chosen,
    /// in every chat. The window saves it with its layout and gives it back
    /// at the next start ([`crate::set_routine_card_height`]).
    ///
    /// **Kept as chosen, cut where drawn.** A card never stands taller than
    /// the room above the composer in the window it is drawn in, but the
    /// chosen height is not lowered to it: a height chosen in a tall window
    /// fits a short one, and comes back when the window does. Per thread,
    /// so the UI's own and each test's apart.
    static REMEMBERED_HEIGHT: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// The local Profile's confirmation preference, shared by its Room, Bot and Inbox windows.
pub fn skips_result_clear_confirmation(profile: Uuid) -> bool {
    SKIP_CLEAR_PROMPT.with_borrow(|profiles| profiles.contains(&profile))
}

pub fn remember_result_clear_confirmation(profile: Uuid) {
    SKIP_CLEAR_PROMPT.with_borrow_mut(|profiles| profiles.insert(profile));
}

/// The height the person last dragged a card to on this thread.
pub(crate) fn remembered_height() -> Option<f32> {
    REMEMBERED_HEIGHT.with(std::cell::Cell::get)
}

/// Remember `height` as the one chosen. `None`, and a height no drag could
/// have made — not a number, or shorter than [`MIN_PANEL_H`] — change
/// nothing, so a damaged saved value never shapes the card.
pub(crate) fn remember_height(height: Option<f32>) {
    if let Some(height) = height.filter(|h| h.is_finite() && *h >= MIN_PANEL_H) {
        REMEMBERED_HEIGHT.with(|cell| cell.set(Some(height)));
    }
}

/// The tallest the card grows before its result scrolls inside it, until
/// the person drags it taller.
const MAX_PANEL_H: f32 = 360.0;

/// Whether the card offers its full view (2026-11-25). Off for now
/// (Steven, 2026-11-30: "Remove the full view for now").
const FULL_VIEW: bool = false;

/// **The review is a page** (Steven, 2026-12-02: "update the card design",
/// the canvas's *Full Page Card*; "Always full page"): it takes the
/// conversation above the composer, *Back to chat* closes it, and the pager
/// at its top steps through the results. The floating card and its full
/// view are kept for when this is off.
const PAGE: bool = true;

/// The shortest a drag makes the card: its header, a few lines, its footer.
const MIN_PANEL_H: f32 = 140.0;

/// How far either side of the card's top edge a press takes the edge.
const GRIP: f32 = 4.0;

/// How far a press on a link may move and still open it.
const LINK_SLOP: f32 = 4.0;

/// One control of the review card, named rather than numbered: the header's
/// arrows and close, and the footer's actions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    Previous,
    Next,
    #[default]
    Close,
    More,
    Retry,
    Skip,
    /// **OK** (2026-11-23): seen, nothing to do.
    Ok,
    Copy,
    Save,
    /// **Run again** (Steven, 2026-11-24): the Routine runs once more, and
    /// this result is settled as seen once the new run has started — the
    /// new run brings its own card.
    RunAgain,
    /// One of the Bot's card's answers, by its place (2026-11-24).
    Action(u8),
    /// *Open* on one of the card's documents, by its place.
    Open(u8),
    /// Move the card's draft into the composer to edit it.
    EditDraft,
    /// Open the Routine's or waiting conversation, in its own tab.
    OpenConversation,
    /// Stop waiting on a turn that could not start (`setup_failure`).
    StopWaiting,
    /// The count, which opens the queue's menu (2026-11-24).
    Count,
    /// One of the menu's choices: `0` every Routine, then each listed one.
    Show(u8),
    /// The menu's *Clear all…*.
    ClearAll,
    /// The filter chip's close: every Routine's cards again.
    ShowEvery,
    /// The filter's *Clear these*.
    ClearThese,
    /// The confirmation's *Clear*.
    ConfirmClear,
    RememberClear,
    AskPause,
    /// The confirmation's *Clear and pause the routine*.
    ConfirmPause,
    /// The confirmation's *Cancel*.
    CancelClear,
    /// *Full view* (2026-11-25).
    Expand,
    /// The full view's way back to the card.
    Collapse,
    /// The result line's *Edit*: the Routine's instructions (2026-11-25).
    EditRoutine,
    RoutineMetrics,
    /// **The run's details** at the result's end, open or shut
    /// (2026-12-03).
    RunDetails,
    /// The details' *Failed only*, and its way back to every call.
    RunFailedOnly,
    /// The details' *Show all N calls*.
    RunShowAll,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Self::Previous => "review-previous",
            Self::Next => "review-next",
            Self::Close => "review-close",
            Self::More => "review-more",
            Self::Retry => "review-retry",
            Self::Skip => "review-skip",
            Self::Ok => "review-ok",
            Self::Copy => "review-copy",
            Self::Save => "review-save",
            Self::RunAgain => "review-run-again",
            Self::Action(i) => ["review-action-0", "review-action-1", "review-action-2"]
                .get(usize::from(i))
                .copied()
                .unwrap_or("review-action"),
            Self::Open(i) => [
                "review-open-0",
                "review-open-1",
                "review-open-2",
                "review-open-3",
            ]
            .get(usize::from(i))
            .copied()
            .unwrap_or("review-open"),
            Self::EditDraft => "review-edit-draft",
            Self::OpenConversation => "review-open-conversation",
            Self::StopWaiting => "review-stop-waiting",
            Self::Count => "review-count",
            Self::Show(i) => [
                "review-show-0",
                "review-show-1",
                "review-show-2",
                "review-show-3",
                "review-show-4",
                "review-show-5",
                "review-show-6",
                "review-show-7",
                "review-show-8",
            ]
            .get(usize::from(i))
            .copied()
            .unwrap_or("review-show"),
            Self::ClearAll => "review-clear-all",
            Self::ShowEvery => "review-show-every",
            Self::ClearThese => "review-clear-these",
            Self::ConfirmClear => "review-clear-confirm",
            Self::RememberClear => "review-remember-clear",
            Self::AskPause => "review-ask-pause",
            Self::ConfirmPause => "review-clear-pause",
            Self::CancelClear => "review-clear-cancel",
            Self::Expand => "review-expand",
            Self::Collapse => "review-collapse",
            Self::EditRoutine => "review-edit-routine",
            Self::RoutineMetrics => "review-routine-metrics",
            Self::RunDetails => "review-run-details",
            Self::RunFailedOnly => "review-run-failed-only",
            Self::RunShowAll => "review-run-show-all",
        }
    }
    /// A number of its own for each part, for tooltip identities.
    pub(crate) fn code(self) -> u64 {
        match self {
            Self::Previous => 0,
            Self::Next => 1,
            Self::Close => 2,
            Self::More => 3,
            Self::Retry => 4,
            Self::Skip => 5,
            Self::Ok => 6,
            Self::Copy => 7,
            Self::Save => 8,
            Self::RunAgain => 9,
            Self::EditDraft => 10,
            Self::OpenConversation => 11,
            Self::Count => 12,
            Self::ClearAll => 13,
            Self::ShowEvery => 14,
            Self::ClearThese => 15,
            Self::ConfirmClear => 16,
            Self::RememberClear => 27,
            Self::AskPause => 28,
            Self::ConfirmPause => 17,
            Self::CancelClear => 18,
            Self::Expand => 19,
            Self::Collapse => 20,
            Self::EditRoutine => 21,
            Self::RoutineMetrics => 26,
            Self::RunDetails => 22,
            Self::RunFailedOnly => 23,
            Self::RunShowAll => 24,
            Self::StopWaiting => 25,
            Self::Action(i) => 0x100 | u64::from(i),
            Self::Open(i) => 0x200 | u64::from(i),
            Self::Show(i) => 0x300 | u64::from(i),
        }
    }
}

impl ChatSurface {
    pub(crate) fn attached_review(&self) -> Option<Attachment> {
        if !self.review.open {
            return None;
        }
        Some(Attachment {
            detail: self.review.selected.clone()?,
            token: self.review.token,
        })
    }
    pub(crate) fn take_review_context(&mut self) -> Option<Attachment> {
        let attachment = self.attached_review();
        self.review.open = false;
        self.review.selected = None;
        attachment
    }
    pub(crate) fn restore_review_context(&mut self, attachment: Option<Attachment>) {
        self.review.selected = attachment
            .filter(|a| {
                self.review_subject()
                    .is_some_and(|s| s.0.as_uuid() == a.detail.bot)
            })
            .map(|a| a.detail);
        self.review.shown = self.review.selected.clone();
        self.review.open = self.review.selected.is_some();
        self.review.token = Uuid::new_v4();
        self.review.scroll = 0.0;
    }
    pub(crate) fn review_send_ready(&self) -> bool {
        !self.review.open || (self.review.selected.is_some() && self.review.answer.is_none())
    }
    pub(crate) fn review_context_changed(&self, old: Option<&Attachment>) -> bool {
        self.review.open && old.is_none_or(|a| a.token != self.review.token)
    }
    pub(crate) fn accepted_review_context(&mut self, attachment: &Attachment) {
        // An assignment's live composer is ordinary conversation input.
        // Only the exact Answer receipt can settle its question.
        if attachment.detail.item.assignment_origin.is_some()
            || attachment.detail.item.room_hop_pause.is_some()
        {
            self.review.stamp = None;
            self.refresh_reviews();
            return;
        }
        if self.review.token == attachment.token {
            if self.review.open {
                self.answered_review(&attachment.detail);
            } else {
                self.take_review_context();
            }
        }
        self.review.stamp = None;
        self.refresh_reviews();
    }

    /// **A reply settles its card, and the card goes on** (Steven,
    /// 2026-11-25: "When I type a message and press enter don't close the
    /// card if there are more"). The engine marked the result handled with
    /// the reply, so it leaves the queue here too and the next waiting one
    /// takes the card, as after *OK*; the card shuts only when none is left.
    /// A next one not loaded yet is opened by the refresh that follows.
    fn answered_review(&mut self, detail: &wire::ReviewDetail) {
        let occurrence = detail.item.occurrence;
        // A card already settled — one stepped back to, or reopened from a
        // reply — stays where it is: nothing left the queue.
        if !matches!(detail.item.review.as_deref(), Some("pending" | "question")) {
            return;
        }
        let at = self.review_position().unwrap_or(0);
        self.settled(detail.clone(), "handled");
        self.review
            .items
            .retain(|item| item.occurrence != occurrence);
        self.review.count = self.review.count.saturating_sub(1);
        self.review.selected = None;
        self.review.shown = None;
        self.review.selection = None;
        self.review.selecting = false;
        if self.review.items.is_empty() && self.review.count == 0 {
            self.review.resume_at = None;
            self.close_review();
            return;
        }
        self.review.resume_at = Some(at);
        let next = self
            .review
            .items
            .get(at.min(self.review.items.len().saturating_sub(1)))
            .map(|item| item.occurrence);
        if let (Some(next), Some((bot, _, _))) = (next, self.review_subject())
            && self.open_routine_result(bot, next)
        {
            self.review.resume_at = None;
        }
    }
    /// **Keep a settled card to go back to** (2026-11-25): as it was shown,
    /// marked with how it was settled, so it reads as no longer waiting.
    fn settled(&mut self, mut detail: wire::ReviewDetail, how: &str) {
        detail.item.review = Some(how.to_owned());
        // An answered question is read again, not answered again.
        detail.item.question = None;
        detail.item.room_hop_pause = None;
        self.review
            .done
            .retain(|d| d.item.occurrence != detail.item.occurrence);
        self.review.done.push(detail);
    }
    /// Where the displayed card sits among those settled while the card is
    /// open.
    fn review_done_position(&self) -> Option<usize> {
        let shown = self.review_displayed()?;
        self.review
            .done
            .iter()
            .position(|d| d.item.occurrence == shown.item.occurrence)
    }
    /// Show a settled card again, as it was.
    fn show_done(&mut self, at: usize) -> bool {
        let Some(detail) = self.review.done.get(at).cloned() else {
            return false;
        };
        self.review.token = Uuid::new_v4();
        self.review.scroll = 0.0;
        self.review.selection = None;
        self.review.selecting = false;
        self.review.shown = Some(detail.clone());
        self.review.selected = Some(detail);
        true
    }
    /// **Shut the card** — by its ✕, or because nothing waits any more
    /// (Steven, 2026-11-27: "Let's remove the last screen": the card no
    /// longer ends on *All caught up*). What it showed and settled goes with
    /// it; the composer keeps the keys it held.
    fn close_review(&mut self) -> bool {
        self.review.targets.clear();
        if self.review.answer.take().is_some() {
            self.waiting = self.attempt.is_some();
        }
        self.review.seek = false;
        if self.review.assignment.take().is_some() {
            self.review.pending = None;
            self.review.failed = false;
            self.review.count = 0;
            self.waiting = self.attempt.is_some();
        }
        self.forget_review();
        self.review.full = false;
        self.review.open = false;
        self.review.selected = None;
        self.review.shown = None;
        self.review.selection = None;
        self.review.selecting = false;
        self.review.resume_at = None;
        self.review.menu = false;
        self.review.menu_at = None;
        self.review.confirm = None;
        self.review.run_open = false;
        self.review.run_list = None;
        if self.focus == Focus::RoutineReview {
            self.focus = Focus::Composer;
        }
        true
    }
    /// **The review opens with the keyboard in the composer** (Steven,
    /// 2026-12-03: "The first enter is not working … it closes the card"):
    /// Done wears the Enter key and the reply is typed there. Left on the
    /// review's controls, the first Enter pressed whichever one the cursor
    /// rested on — *Back to chat*, by default — and shut the page. Tab and
    /// Shift+Tab still reach the controls.
    fn open_with_keys_in_composer(&mut self) {
        self.focus = Focus::Composer;
    }
    /// The card is shut: what it showed and settled goes with it.
    fn forget_review(&mut self) {
        self.review.done.clear();
    }
    pub(crate) fn suspend_reviews(&mut self) {
        // Once the carrier is gone the next queue read reconciles a
        // decision whose receipt was lost. Never replay that decision.
        self.review.answer = None;
        self.review.stamp = None;
        self.review.failed = self.review.pending.is_some();
        self.review.retry_read_at = None;
    }
    pub(crate) fn resume_reviews(&mut self) {
        if self.review.failed
            && let Some((_, command)) = self.review.pending.take()
        {
            self.request_review(command);
        } else {
            self.refresh_reviews();
        }
    }
    fn review_subject(&self) -> Option<(BotId, ChatId, Timestamp)> {
        let s = self.managed.as_ref()?;
        (s.snapshot.conversation.label.purpose == BotChatPurpose::Main
            || self.review.assignment == Some(s.thread()))
        .then_some((
            s.snapshot.conversation.label.bot_id,
            s.thread(),
            s.snapshot.conversation.chat.updated_at,
        ))
    }
    /// A replacement Bot connection invalidates the old read, even if the
    /// local conversation revision did not change. The regular reader still
    /// verifies access. No queued send, answer or mutation is resubmitted.
    pub fn bot_connection_changed(&mut self, bot: BotId) {
        if self.review_subject().is_none_or(|s| s.0 != bot) || self.review.assignment.is_some() {
            return;
        }
        self.refresh_room();
        self.review.read_retries = 0;
        self.review.retry_read_at = None;
        self.review.stamp = None;
        self.review.dirty = true;
        match &self.review.pending {
            Some((
                _,
                wire::Command::Reviews {
                    before: None,
                    thread: None,
                    ..
                },
            )) => {
                self.review.pending = None;
                self.review.failed = false;
                self.waiting = self.attempt.is_some();
            }
            Some((_, command @ (wire::Command::Review { .. } | wire::Command::Reviews { .. }))) => {
                if !self.review.background && self.reader.is_some() {
                    let command = command.clone();
                    self.review.pending = None;
                    self.request_review(command);
                }
                return;
            }
            Some(_) => return,
            None => {}
        }
        if self.reader.is_some() {
            self.refresh_reviews();
        }
    }

    pub(crate) fn retry_review_read(&mut self, now: Instant) {
        if self.review.background
            || self.reader.is_none()
            || !self.review.retry_read_at.is_some_and(|at| now >= at)
        {
            return;
        }
        self.review.retry_read_at = None;
        if self.review.failed
            && matches!(
                self.review.pending,
                Some((
                    _,
                    wire::Command::Reviews {
                        before: None,
                        thread: None,
                        ..
                    }
                ))
            )
        {
            self.review.failed = false;
            self.review.pending = None;
            self.review.stamp = None;
            self.refresh_reviews();
        }
    }

    /// Host-owned only for a Bot's main conversation. An assignment keeps
    /// its attached card and its own menu, including on older services.
    pub fn queue_bot(&self) -> Option<BotId> {
        self.review_subject()
            .filter(|_| self.review.assignment.is_none())
            .map(|s| s.0)
    }
    pub fn set_queue_pill(&mut self, pill: Option<QueuePill>) -> bool {
        if self.review.pill == pill || self.queue_bot().is_none() {
            return false;
        }
        if self.queue_menu().is_none() {
            self.review.pill_token = Uuid::new_v4();
        }
        self.review.pill = pill;
        self.messages_dirty = true;
        true
    }
    pub fn take_queue_request(&mut self) -> Option<QueueRequest> {
        self.review.queue.take()
    }
    fn pill_request(&mut self) -> bool {
        if self.review.pill.as_ref().is_none_or(|p| p.count == 0) {
            return false;
        }
        if self.review.open && !self.review.failed {
            return self.close_review();
        }
        self.open_pill_review(None)
    }
    // The hub supplies the count, but a Bot's composer owns its review.
    // Read on entry so work that arrived while the card was closed is included.
    fn open_pill_review(&mut self, routine: Option<Uuid>) -> bool {
        self.dismiss_review_menu();
        self.open_with_keys_in_composer();
        if self.review.failed
            && let Some((_, command)) = self.review.pending.take()
        {
            self.review.open = true;
            return self.request_review(command);
        }
        self.show_only(routine)
    }
    fn queue_menu(&self) -> Option<&QueuePill> {
        (self.review.menu_anchor == MenuAnchor::Pill && self.review.menu)
            .then(|| self.review.frozen.as_ref())
            .flatten()
    }
    pub(crate) fn refresh_reviews(&mut self) {
        if self.review.pill.is_some() && !self.review.open {
            return;
        }
        let Some((bot, _, stamp)) = self.review_subject() else {
            return;
        };
        if self.review.background {
            return;
        }
        if self.review.pending.is_none() && !self.review.failed && self.review.stamp != Some(stamp)
        {
            self.review.stamp = Some(stamp);
            self.review.dirty = false;
            self.request_review(wire::Command::Reviews {
                bot,
                thread: self.review.assignment,
                before: None,
                routine: self.review.filter,
            });
        }
    }
    fn request_review(&mut self, command: wire::Command) -> bool {
        let Some((_, thread, _)) = self.review_subject() else {
            return false;
        };
        if self.review.pending.is_some() && !self.review.failed {
            return false;
        }
        let request = Uuid::new_v4();
        self.review.requested_token = self.review.token;
        self.review.retry_read_at = None;
        self.review.failed = false;
        self.review.pending = Some((request, command.clone()));
        if !self.send_command(Command::RoutineReview {
            thread,
            request,
            command,
        }) {
            self.review.failed = true;
        }
        true
    }
    pub fn open_routine_result(&mut self, bot: BotId, occurrence: Uuid) -> bool {
        if self.review_subject().is_none_or(|s| s.0 != bot) {
            return false;
        }
        if self.review.pending.is_some() {
            return false;
        }
        self.review.open = true;
        self.review.token = Uuid::new_v4();
        self.review.scroll = 0.0;
        self.review.targets.clear();
        if let Some(item) = self
            .review
            .items
            .iter()
            .find(|item| {
                item.occurrence == occurrence
                    && (item.question.is_some()
                        || item.failed_start.is_some()
                        || item.room_hop_pause.is_some())
            })
            .cloned()
        {
            let text = if let Some(question) = item.question.as_ref() {
                review_question_markdown(self.lang, &item, question)
            } else if let Some(failed) = item.failed_start.as_ref() {
                review_failed_start_markdown(self.lang, &item, failed)
            } else if let Some(pause) = item.room_hop_pause.as_ref() {
                t(self.lang, Words::RoomChatPause).replace("{count}", &self.number(pause.hop_count))
            } else {
                String::new()
            };
            let detail = wire::ReviewDetail {
                replied: None,
                bot: bot.as_uuid(),
                item,
                text,
                offset: 0,
                next: None,
                run: None,
            };
            self.review.shown = Some(detail.clone());
            self.review.selected = Some(detail);
            self.review.selection = None;
            return true;
        }
        self.review.selected = None;
        self.request_review(wire::Command::Review {
            bot,
            occurrence,
            offset: 0,
        })
    }
    pub(crate) fn review_response(
        &mut self,
        thread: ChatId,
        request: Uuid,
        result: Result<wire::Response, koru_ai_wire::Failure>,
    ) -> bool {
        let Some((bot, current, _)) = self.review_subject() else {
            if self.review.pending.is_none() && self.attempt.is_none() {
                self.waiting = false;
            }
            return false;
        };
        if thread != current || self.review.pending.as_ref().is_none_or(|p| p.0 != request) {
            if self.review.pending.is_none() && self.attempt.is_none() {
                self.waiting = false;
            }
            return false;
        }
        let response = match result {
            Ok(value) => value,
            Err(failure) => {
                self.waiting = self.attempt.is_some();
                self.review.failed = true;
                let words = self.review_failure(&failure);
                if let Some((
                    _,
                    command @ (wire::Command::Reviews { .. } | wire::Command::Review { .. }),
                )) = &self.review.pending
                {
                    self.review.read_error = Some(words.clone());
                    if matches!(
                        command,
                        wire::Command::Reviews {
                            before: None,
                            thread: None,
                            ..
                        }
                    ) && (failure.retryable || failure.code == "unauthenticated")
                        && let Some(delay) = [2, 5, 12, 25].get(self.review.read_retries)
                    {
                        self.review.read_retries += 1;
                        self.review.retry_read_at =
                            Some(Instant::now() + Duration::from_secs(*delay));
                    }
                }
                self.status = Some(words);
                return true;
            }
        };
        let (_, command) = self.review.pending.take().unwrap();
        if matches!((&command, &response),
            (wire::Command::Reviews { .. }, wire::Response::Reviews { page }) if page.bot == bot.as_uuid())
            || matches!((&command, &response),
            (wire::Command::Review { .. }, wire::Response::Review { detail }) if detail.bot == bot.as_uuid())
        {
            self.review.read_retries = 0;
            self.review.retry_read_at = None;
            if let Some(previous) = self.review.read_error.take()
                && self.status.as_ref() == Some(&previous)
            {
                self.status = None;
            }
        }
        // `queue_command` sets `self.waiting = true` for `Command::RoutineReview`.
        // Clear it here before handling the response so a completed review read
        // does not leave `ai:poll` waking the event loop at 62.5 Hz forever; any
        // follow-up review request queued below re-arms `self.waiting`.
        self.waiting = self.attempt.is_some();
        if self.review.dirty && matches!(command, wire::Command::Reviews { .. }) {
            self.refresh_reviews();
            return true;
        }
        match (command, response) {
            // A page read for another filter than the one shown now: read
            // again for this one.
            (wire::Command::Reviews { routine, .. }, wire::Response::Reviews { .. })
                if routine != self.review.filter =>
            {
                self.review.stamp = None;
                self.refresh_reviews();
            }
            // Nothing of the one Routine shown waits any more: show every
            // Routine's again.
            (wire::Command::Reviews { before: None, .. }, wire::Response::Reviews { page })
                if page.bot == bot.as_uuid() && self.review.filter.is_some() && page.count == 0 =>
            {
                self.review.routines = page.routines;
                self.review.filter = None;
                self.review.items.clear();
                self.review.next = None;
                self.review.resume_at = Some(0);
                self.review.stamp = None;
                self.refresh_reviews();
            }
            (wire::Command::Reviews { before, .. }, wire::Response::Reviews { page })
                if page.bot == bot.as_uuid() =>
            {
                if before.is_none() {
                    self.review.routines = page.routines.clone();
                }
                let previous_len = self.review.items.len();
                if self.review.count != page.count {
                    self.note_activity();
                }
                self.review.count = page.count;
                if before.is_none() {
                    self.review.items.clear();
                }
                for item in page.items {
                    if !self
                        .review
                        .items
                        .iter()
                        .any(|old| old.occurrence == item.occurrence)
                    {
                        self.review.items.push(item);
                    }
                }
                self.review.next = page.next;
                if before.is_none() && self.sync_assignment_card(bot) {
                    self.messages_dirty = true;
                    return true;
                }
                if self.review.open && (self.review.selected.is_none() || self.review.advance) {
                    let resume = self.review.resume_at.take();
                    let index = if self.review.advance {
                        previous_len
                    } else {
                        resume.map_or(0, |at| at.min(self.review.items.len().saturating_sub(1)))
                    };
                    self.review.advance = false;
                    if let Some(item) = self.review.items.get(index) {
                        self.open_routine_result(bot, item.occurrence);
                    } else if self.review.selected.is_none() {
                        // Nothing is waiting any more: the card shuts.
                        self.close_review();
                    }
                }
            }
            (
                wire::Command::Review {
                    occurrence, offset, ..
                },
                wire::Response::Review { detail },
            ) if detail.bot == bot.as_uuid()
                && detail.item.occurrence == occurrence
                && detail.offset == offset
                && self
                    .review
                    .copying
                    .as_ref()
                    .is_some_and(|(o, words)| *o == occurrence && words.len() == offset) =>
            {
                self.copied_part(bot, occurrence, detail);
            }
            (
                wire::Command::Review {
                    occurrence, offset, ..
                },
                wire::Response::Review { detail },
            ) if detail.bot == bot.as_uuid()
                && detail.item.occurrence == occurrence
                && detail.offset == offset
                && self.review.requested_token == self.review.token =>
            {
                self.review.shown = Some(detail.clone());
                self.review.selected = Some(detail);
                self.review.selection = None;
                self.review.scroll = 0.0;
            }
            (
                wire::Command::ClearReviews { id, .. },
                wire::Response::ClearedReviews { request, .. },
            ) if id == request => {
                // What was cleared is gone: the card starts again from
                // whatever waits now, every Routine's, with Enter ready for Done.
                self.review.confirm = None;
                self.review.filter = None;
                self.review.done.clear();
                self.review.items.clear();
                self.review.next = None;
                self.review.selected = None;
                self.review.shown = None;
                self.review.resume_at = Some(0);
                self.review.token = Uuid::new_v4();
                self.review.stamp = None;
                self.open_with_keys_in_composer();
                if let Some((routine, revision)) = self.review.pause_after.take() {
                    self.request_review(wire::Command::Enable {
                        id: Uuid::new_v4(),
                        bot,
                        routine,
                        revision,
                        enabled: false,
                    });
                } else {
                    self.refresh_reviews();
                }
                self.note_activity();
            }
            (wire::Command::Enable { .. }, wire::Response::Enabled { .. }) => {
                self.review.stamp = None;
                self.refresh_reviews();
            }
            (
                wire::Command::SaveReview { id, .. },
                wire::Response::SavedReview {
                    request,
                    document,
                    title,
                    ..
                },
            ) if id == request => {
                self.review.saving = None;
                self.apply_update(Update::Exported(
                    title,
                    Some(koru_ai_core::DocumentId::from_uuid(document)),
                ));
            }
            (
                wire::Command::RunNow { id, routine, .. },
                wire::Response::Started { request, .. },
            ) if id == request => {
                // The new run brings its own card: a result still waiting
                // is settled as seen, and the card moves on.
                if let Some(detail) = self.review_displayed().filter(|d| {
                    d.item.routine == routine && d.item.review.as_deref() == Some("pending")
                }) {
                    let occurrence = detail.item.occurrence;
                    self.review.skipped_at = Some(self.review_position().unwrap_or(0));
                    self.request_review(wire::Command::SkipReview {
                        id: Uuid::new_v4(),
                        bot,
                        occurrence,
                        done: true,
                    });
                }
            }
            (
                wire::Command::SkipReview {
                    id,
                    occurrence,
                    done,
                    ..
                },
                wire::Response::SkippedReview { request, item, .. },
            ) if id == request && item.occurrence == occurrence => {
                // A card closed while the skip was in flight stays closed.
                let resume = self.review.skipped_at.take().filter(|_| self.review.open);
                if self.review.requested_token == self.review.token {
                    if let Some(detail) = self
                        .review
                        .selected
                        .clone()
                        .filter(|d| d.item.occurrence == occurrence)
                    {
                        self.settled(detail, if done { "handled" } else { "skipped" });
                    }
                    self.take_review_context();
                    // Move on to whatever now waits in the skipped
                    // result's place; the refresh below opens it.
                    if let Some(at) = resume {
                        self.review.open = true;
                        self.review.token = Uuid::new_v4();
                        self.review.resume_at = Some(at);
                    }
                }
                self.review.stamp = None;
                self.refresh_reviews();
                self.note_activity();
            }
            _ => {
                self.review.stamp = None;
            }
        }
        if self.review.save_waiting
            && self.review.pending.is_none()
            && let Some(command) = self.review.saving.clone()
        {
            self.review.save_waiting = false;
            self.request_review(command);
        }
        if self.review.dirty {
            self.refresh_reviews();
        }
        self.messages_dirty = true;
        true
    }
    pub(crate) fn review_label(&self) -> Option<String> {
        if self.bot_move_locked() {
            return None;
        }
        self.review_subject()?;
        if self.review.assignment.is_some() {
            return None;
        }
        if self.review.failed && self.review.pill.is_none() {
            return Some(t(self.lang, Words::BotsRetry).into());
        }
        // Nothing waiting, nothing to count: a result reopened from a reply
        // is a reminder of what it said, not a queue (2026-11-23).
        let count = self
            .review
            .pill
            .as_ref()
            .map_or_else(|| self.review_total(), |p| p.count);
        if count == 0 {
            return None;
        }
        let mut label = koru_i18n::time::LocaleFormat::for_system(Some(self.lang.tag()), None)
            .whole_number_input(count.min(99) as u32);
        if count > 99 {
            label.push('+');
        }
        Some(label)
    }
    /// Share the main chat's queue with its roster row. A filtered thread,
    /// failed read or outstanding refresh cannot establish an empty queue.
    pub fn bot_reviews_pending(&self, bot: BotId) -> Option<bool> {
        (self.review_subject()?.0 == bot
            && self.review.assignment.is_none()
            && self.review.stamp.is_some()
            && self.review.pending.is_none()
            && !self.review.failed
            && !self.review.dirty)
            .then(|| self.review_total() != 0)
    }

    /// Everything waiting, whichever Routine is shown.
    fn review_total(&self) -> u64 {
        if self.review.filter.is_some() {
            self.review
                .routines
                .iter()
                .map(|share| share.results + share.questions)
                .sum()
        } else {
            self.review.count
        }
    }
    fn number(&self, n: u64) -> String {
        koru_i18n::time::LocaleFormat::for_system(Some(self.lang.tag()), None)
            .whole_number_input(n.min(u32::MAX as u64) as u32)
    }
    /// The shares a clear of `routine` (or of every Routine) covers.
    fn clear_shares(&self, routine: Option<Uuid>) -> impl Iterator<Item = &wire::RoutineShare> {
        self.review
            .routines
            .iter()
            .filter(move |share| routine.is_none_or(|r| r == share.routine))
    }
    /// **The confirmation's words** (2026-11-24): what clearing means, and
    /// how many questions stay.
    fn clear_words(&self, routine: Option<Uuid>) -> String {
        let results: u64 = self.clear_shares(routine).map(|s| s.results).sum();
        let questions: u64 = self.clear_shares(routine).map(|s| s.questions).sum();
        let name = routine.and_then(|r| {
            self.review
                .routines
                .iter()
                .find(|s| s.routine == r)
                .map(|s| s.name.as_str())
        });
        let title = match (name, results) {
            (Some(name), 1) => {
                koru_i18n::fill(t(self.lang, Words::BotsReviewClearRoutineTitleOne), &[name])
            }
            (Some(name), n) => koru_i18n::fill(
                t(self.lang, Words::BotsReviewClearRoutineTitle),
                &[&self.number(n), name],
            ),
            (None, 1) => t(self.lang, Words::BotsReviewClearAllTitleOne).to_owned(),
            (None, n) => koru_i18n::fill(
                t(self.lang, Words::BotsReviewClearAllTitle),
                &[&self.number(n)],
            ),
        };
        let mut words = format!(
            "### {}\n\n{}",
            title.trim(),
            if name.is_some() {
                t(self.lang, Words::BotsReviewClearMeans)
            } else {
                t(self.lang, Words::BotsReviewClearMeansAll)
            }
        );
        match questions {
            0 => {}
            1 => {
                words.push_str("\n\n");
                words.push_str(t(self.lang, Words::BotsReviewClearQuestionStays));
            }
            n => {
                words.push_str("\n\n");
                words.push_str(&koru_i18n::fill(
                    t(self.lang, Words::BotsReviewClearQuestionsStay),
                    &[&self.number(n)],
                ));
            }
        }
        words
    }
    /// **Show only one Routine's cards**, or every Routine's again
    /// (2026-11-24). The card starts from that Routine's newest.
    fn show_only(&mut self, routine: Option<Uuid>) -> bool {
        self.review.menu = false;
        self.review.menu_at = None;
        self.review.confirm = None;
        if self.review.filter == routine && (self.review.open || self.review.pill.is_none()) {
            if !self.review.open {
                self.review.open = true;
                self.open_with_keys_in_composer();
                if self.review.selected.is_none() {
                    self.review_action(Part::Next);
                }
            } else {
                self.open_with_keys_in_composer();
            }
            return true;
        }
        self.review.filter = routine;
        // The first page replaces the items on arrival. Keep the pager
        // and the displayed result in place while the new filter loads.
        if !self.review.open {
            self.review.items.clear();
        }
        self.review.next = None;
        self.review.advance = false;
        if let Some(selected) = self.review.selected.take() {
            self.review.shown = Some(selected);
        }
        self.review.open = true;
        self.open_with_keys_in_composer();
        self.review.token = Uuid::new_v4();
        self.review.resume_at = Some(0);
        self.review.stamp = None;
        self.refresh_reviews();
        true
    }
    /// **Clear what the confirmation names**, through the newest result
    /// it counted: one that arrives meanwhile stays. With `pause`, the
    /// Routine is paused once the clear lands.
    fn clear_reviews(&mut self, bot: BotId, pause: bool) -> bool {
        let Some(routine) = self.review.confirm else {
            return false;
        };
        let Some(through_ms) = self
            .clear_shares(routine)
            .filter(|s| s.results > 0)
            .map(|s| s.newest_ms)
            .max()
        else {
            self.review.confirm = None;
            return false;
        };
        self.review.pause_after = routine
            .filter(|_| pause)
            .and_then(|r| self.review.routines.iter().find(|s| s.routine == r))
            .filter(|s| s.enabled && s.revision > 0)
            .map(|s| (s.routine, s.revision));
        self.request_review(wire::Command::ClearReviews {
            through_sequence: None,
            id: Uuid::new_v4(),
            bot,
            routine,
            through_ms: Some(through_ms),
        })
    }
    /// Whether the currently open review menu lists individual waiting items
    /// rather than Routine filter shares + *Clear all*.
    fn review_menu_lists_items(&self) -> bool {
        match self.review.menu_anchor {
            MenuAnchor::Count => self.assignment_item(),
            MenuAnchor::Pill => self.queue_menu().is_none() && self.review.routines.is_empty(),
        }
    }
    /// Whether right-clicking the composer's unread decision cards pill can
    /// open the Routine filter / *Clear all* popover.
    fn review_pill_menu_available(&self) -> bool {
        if let Some(pill) = &self.review.pill {
            return self.queue_bot().is_some() && (pill.count > 0 || self.queue_menu().is_some());
        }
        self.review_subject().is_some()
            && self.review_label().is_some()
            && !self.review.failed
            && (!self.review.routines.is_empty() || !self.review.items.is_empty())
            && self.review.confirm.is_none()
    }
    /// Open or toggle the filter popover from a right-click on the composer's
    /// unread decision cards pill (`ComposerReview`).
    pub(crate) fn review_pill_context_menu(&mut self) -> bool {
        if self.review.menu && self.review.menu_anchor == MenuAnchor::Pill {
            self.review.menu = false;
            self.review.menu_at = None;
            self.open_with_keys_in_composer();
            return true;
        }
        if !self.review_pill_menu_available() {
            return false;
        }
        self.review.pill_token = Uuid::new_v4();
        self.review.frozen = self.review.pill.clone();
        if self
            .review
            .frozen
            .as_ref()
            // Only the Inbox can freeze a set of individual result IDs
            // when the Bot has no main-chat sequence for a bulk clear.
            .is_some_and(|p| {
                p.more || p.routines.len() > MENU_ROUTINES || (p.results > 0 && p.through.is_none())
            })
        {
            self.review.queue = Some(QueueRequest::Menu);
            return true;
        }
        self.dismiss_popovers();
        self.review.menu = true;
        self.review.menu_anchor = MenuAnchor::Pill;
        self.review.cursor = Part::Show(0);
        self.focus = Focus::RoutineReview;
        true
    }
    /// Open or toggle the filter popover from a right-click on the open
    /// decision card's header (`< 1 of N ⌄ >`).
    pub(crate) fn review_context_menu(&mut self, x: f32, y: f32) -> bool {
        if self.review.open
            && self.review_count_menu()
            && self
                .review
                .header
                .is_some_and(|header| header.contains(x, y))
        {
            if self.review.menu && self.review.menu_anchor == MenuAnchor::Count {
                self.review.menu = false;
                self.review.menu_at = None;
                self.open_with_keys_in_composer();
            } else {
                self.dismiss_popovers();
                self.review.menu = true;
                self.review.menu_anchor = MenuAnchor::Count;
                self.review.cursor = Part::Show(0);
                self.focus = Focus::RoutineReview;
            }
            return true;
        }
        false
    }
    /// Whether the Routine filter / *Clear all* popover is currently open.
    pub(crate) fn review_menu_open(&self) -> bool {
        self.review.menu
    }
    /// Close an open review filter popover, returning whether one was open.
    pub(crate) fn dismiss_review_menu(&mut self) -> bool {
        if !self.review.menu {
            return false;
        }
        self.review.menu = false;
        self.review.menu_at = None;
        if !self.review.open && self.focus == Focus::RoutineReview {
            self.focus = Focus::Composer;
        }
        true
    }
    /// The count's menu as it would be drawn now.
    fn review_menu(&self, id: Uuid) -> controls::Menu {
        if self.review_menu_lists_items() {
            let rows = self
                .review
                .items
                .iter()
                .take(MENU_ROUTINES + 1)
                .enumerate()
                .map(|(i, item)| {
                    (
                        Part::Show(i as u8),
                        review_item_title(self.lang, item),
                        self.number((i + 1) as u64),
                        Some(i) == self.review_position(),
                    )
                })
                .collect();
            return controls::Menu::new(&controls::MenuSpec {
                id,
                show_heading: true,
                heading: t(self.lang, Words::BotsReviewCountMenu),
                rows,
                clear: None,
                focused: (self.focus == Focus::RoutineReview).then_some(self.review.cursor),
            });
        }
        let pill = self.queue_menu();
        let routines = pill.map_or(&self.review.routines, |p| &p.routines);
        let all: u64 = pill.map_or_else(
            || routines.iter().map(|s| s.results + s.questions).sum(),
            |p| p.count,
        );
        let mut rows = vec![(
            Part::Show(0),
            t(
                self.lang,
                if pill.is_some() {
                    Words::QueueAll
                } else {
                    Words::BotsReviewShowAll
                },
            )
            .to_owned(),
            self.number(all),
            self.review.filter.is_none(),
        )];
        for (i, share) in routines.iter().take(MENU_ROUTINES).enumerate() {
            rows.push((
                Part::Show(i as u8 + 1),
                share.name.clone(),
                self.number(share.results + share.questions),
                self.review.filter == Some(share.routine),
            ));
        }
        let results: u64 =
            pill.map_or_else(|| routines.iter().map(|s| s.results).sum(), |p| p.results);
        controls::Menu::new(&controls::MenuSpec {
            id,
            show_heading: false,
            heading: t(self.lang, Words::BotsReviewShow),
            rows,
            clear: (results > 0).then(|| {
                (
                    Part::ClearAll,
                    koru_i18n::fill(
                        t(self.lang, Words::BotsReviewClearAll),
                        &[&self.number(results)],
                    ),
                )
            }),
            focused: (self.focus == Focus::RoutineReview).then_some(self.review.cursor),
        })
    }
    /// The menu's parts, in the keyboard's order.
    fn menu_parts(&self) -> Vec<Part> {
        if let Some(pill) = self.queue_menu() {
            let mut parts: Vec<_> = (0..=pill.routines.len())
                .map(|i| Part::Show(i as u8))
                .collect();
            if pill.results != 0 {
                parts.push(Part::ClearAll);
            }
            return parts;
        }
        if self.review_menu_lists_items() {
            return (0..self.review.items.len().min(MENU_ROUTINES + 1))
                .map(|i| Part::Show(i as u8))
                .collect();
        }
        let mut parts: Vec<Part> = (0..=self.review.routines.len().min(MENU_ROUTINES))
            .map(|i| Part::Show(i as u8))
            .collect();
        if self.review.routines.iter().any(|s| s.results > 0) {
            parts.push(Part::ClearAll);
        }
        parts
    }
    /// Where the selected result sits among the loaded waiting results.
    fn review_position(&self) -> Option<usize> {
        let selected = self.review_displayed()?;
        self.review
            .items
            .iter()
            .position(|item| item.occurrence == selected.item.occurrence)
    }
    fn review_selected_pending(&self) -> bool {
        self.review_displayed().is_some_and(|d| {
            matches!(
                d.item.review.as_deref(),
                Some("pending" | "question" | "failed_start" | "room_hop_pause")
            )
        })
    }
    /// The displayed item's waiting question, when it is one.
    fn review_question(&self) -> Option<&wire::WaitingQuestion> {
        self.review_displayed()?.item.question.as_ref()
    }
    /// The displayed item's failed start, when it is one.
    fn review_failed_start(&self) -> Option<&wire::FailedStart> {
        self.review_displayed()?.item.failed_start.as_ref()
    }

    fn room_pause(&self) -> Option<&koru_ai_core::bots::references::RoomHopPause> {
        self.review_displayed()?.item.room_hop_pause.as_ref()
    }

    /// The obligation identity is the pause's fence, shared by every
    /// participant's Main and the thread pane. Wait for the exact receipt.
    fn decide_room_pause(&mut self, stop: bool) -> bool {
        use koru_ai_wire::bot_threads::Command as C;
        let Some(pause) = self.room_pause() else {
            return false;
        };
        let thread = ChatId::from_uuid(pause.thread);
        let target = pause.target;
        if self.review.assignment.is_some()
            && self
                .room_info()
                .is_none_or(|r| r.pause_target != Some(target))
        {
            self.refresh_room();
            self.review.stamp = None;
            self.refresh_reviews();
            return false;
        }
        let id = Uuid::new_v4();
        let command = if stop {
            C::StopRoom { id, thread, target }
        } else {
            C::ContinueRoom { id, thread, target }
        };
        if !self.queue_command(Command::Engine { thread, command }) {
            return false;
        }
        self.review.answer = Some((thread, id, target));
        true
    }

    pub(crate) fn room_pause_receipt(&mut self, thread: ChatId, request: Uuid) -> bool {
        let Some(target) = self.room_pause().map(|p| p.target) else {
            return false;
        };
        self.assignment_answered(thread, request, target)
    }
    /// **The question's or approval's answers as buttons**: approval choices,
    /// or one question with options (not secret), while its Bot still listens.
    /// Anything else is answered in the conversation.
    fn question_options(&self) -> Option<Vec<(String, bool)>> {
        let question = self.review_question()?;
        if !question.provider_available {
            return None;
        }
        match &question.prompt {
            koru_ai_wire::bot_threads::Prompt::Approval { choices, .. } => {
                if choices.is_empty() {
                    return Some(vec![
                        (t(self.lang, Words::AiAgentAllow).into(), true),
                        (t(self.lang, Words::AiAgentReject).into(), false),
                    ]);
                }
                Some(
                    choices
                        .iter()
                        .enumerate()
                        .map(|(i, choice)| {
                            let key = match choice.intent {
                                koru_ai_wire::bot_threads::ApprovalIntent::Allow => {
                                    Words::AiAgentAllowOnce
                                }
                                koru_ai_wire::bot_threads::ApprovalIntent::AllowRemembered => {
                                    Words::AiAgentAllowAlways
                                }
                                koru_ai_wire::bot_threads::ApprovalIntent::Reject => {
                                    Words::AiAgentReject
                                }
                                koru_ai_wire::bot_threads::ApprovalIntent::RejectRemembered => {
                                    Words::AiAgentRejectAlways
                                }
                            };
                            let label = if choice.label.trim().is_empty() {
                                t(self.lang, key).into()
                            } else {
                                choice.label.clone()
                            };
                            (label, i == 0 && choice.intent.grants())
                        })
                        .collect(),
                )
            }
            koru_ai_wire::bot_threads::Prompt::Questions { questions, .. } => {
                let [only] = questions.as_slice() else {
                    return None;
                };
                if only.secret || only.options.is_empty() {
                    return None;
                }
                Some(
                    only.options
                        .iter()
                        .enumerate()
                        .map(|(i, o)| (o.label.clone(), i == 0))
                        .collect(),
                )
            }
        }
    }
    /// Remove a settled waiting item from the local review queue and step to
    /// the next item (or close the card when none remain).
    fn finish_waiting_item(&mut self, occurrence: Uuid, settled_status: &str) {
        let at = self.review_position().unwrap_or(0);
        if let Some(detail) = self.review.selected.clone() {
            self.settled(detail, settled_status);
        }
        self.review
            .items
            .retain(|item| item.occurrence != occurrence);
        self.review.count = self.review.count.saturating_sub(1);
        self.review.selected = None;
        self.review.shown = None;
        let Some((bot, _, _)) = self.review_subject() else {
            return;
        };
        match self
            .review
            .items
            .get(at.min(self.review.items.len().saturating_sub(1)))
        {
            Some(item) => {
                let occurrence = item.occurrence;
                self.open_routine_result(bot, occurrence);
            }
            None => {
                self.close_review();
            }
        }
        self.note_activity();
    }
    /// **Answer, or decline, the waiting question or approval**: the same
    /// answer the question/approval card in its conversation sends. The item
    /// leaves the queue at once; the next refresh agrees.
    fn answer_question(&mut self, choice: Option<usize>) -> bool {
        let Some(question) = self.review_question().cloned() else {
            return false;
        };
        let answer = match (&question.prompt, choice) {
            (koru_ai_wire::bot_threads::Prompt::Approval { choices, .. }, Some(index)) => {
                if choices.is_empty() {
                    let decision = if index == 0 {
                        koru_ai_wire::bot_threads::ApprovalDecision::Approve
                    } else {
                        koru_ai_wire::bot_threads::ApprovalDecision::Reject
                    };
                    koru_ai_wire::bot_threads::Answer::Approval {
                        decision,
                        choice: None,
                    }
                } else {
                    let Some(picked) = choices.get(index) else {
                        return false;
                    };
                    let decision = if picked.intent.grants() {
                        koru_ai_wire::bot_threads::ApprovalDecision::Approve
                    } else {
                        koru_ai_wire::bot_threads::ApprovalDecision::Reject
                    };
                    koru_ai_wire::bot_threads::Answer::Approval {
                        decision,
                        choice: Some(picked.id.clone()),
                    }
                }
            }
            (koru_ai_wire::bot_threads::Prompt::Approval { .. }, None) => {
                // Never reject an approval on Skip; just advance to the next card.
                return self.review_action(Part::Next);
            }
            (koru_ai_wire::bot_threads::Prompt::Questions { .. }, None) => {
                koru_ai_wire::bot_threads::Answer::Questions { answers: None }
            }
            (koru_ai_wire::bot_threads::Prompt::Questions { questions, .. }, Some(index)) => {
                let Some((asked, option)) = questions
                    .first()
                    .and_then(|q| Some((q, q.options.get(index)?)))
                else {
                    return false;
                };
                koru_ai_wire::bot_threads::Answer::Questions {
                    answers: Some(vec![koru_ai_wire::bot_threads::QuestionAnswer {
                        question_id: asked.id.clone(),
                        value: koru_ai_wire::bot_threads::QuestionAnswerValue::Option {
                            label: option.label.clone(),
                        },
                    }]),
                }
            }
        };
        let request = Uuid::new_v4();
        let sent = self.queue_command(Command::Engine {
            thread: question.thread,
            command: koru_ai_wire::bot_threads::Command::Answer {
                id: request,
                question: question.id,
                answer,
            },
        });
        if !sent {
            return false;
        }
        if self.assignment_item() {
            self.review.answer = Some((question.thread, request, question.id));
            self.review.targets.clear();
        } else {
            self.finish_waiting_item(question.id, "answered");
        }
        true
    }
    /// Retry or stop a failed start from its review card.
    fn act_failed_start(&mut self, stop: bool) -> bool {
        let Some(failed) = self.review_failed_start().cloned() else {
            return false;
        };
        let command = if stop {
            let Some(worker) = failed.worker else {
                return false;
            };
            koru_ai_wire::bot_threads::Command::Stop {
                id: Uuid::new_v4(),
                turn: koru_ai_wire::bot_threads::Turn {
                    id: failed.turn,
                    generation: failed.generation,
                    worker,
                    session: failed.session.unwrap_or_default(),
                },
            }
        } else {
            koru_ai_wire::bot_threads::Command::Retry {
                expected_generation: None,
                id: Uuid::new_v4(),
                thread: failed.thread,
                turn: failed.turn,
                fresh: false,
            }
        };
        let sent = self.queue_command(Command::Engine {
            thread: failed.thread,
            command,
        });
        if !sent {
            return false;
        }
        self.finish_waiting_item(failed.turn, if stop { "stopped" } else { "retried" });
        true
    }
    fn review_can_step(&self, forward: bool) -> bool {
        if self.review.confirm.is_some() {
            return false;
        }
        let settled = !self.review.done.is_empty();
        // A settled card: back to the one before it; on to the next, the
        // first waiting one, or the last card.
        if let Some(i) = self.review_done_position() {
            return forward || i > 0;
        }
        match (forward, self.review_position()) {
            (false, Some(i)) => i > 0 || settled,
            (false, None) => false,
            (true, Some(i)) => i + 1 < self.review.items.len() || self.review.next.is_some(),
            // A result reopened from a reply is not in the queue: Next
            // starts the queue.
            (true, None) => !self.review.items.is_empty(),
        }
    }
    /// Use the active Store Profile for review preferences when the surrounding
    /// chat does not open a store-backed session of its own.
    pub fn set_review_profile(&mut self, profile: Option<Uuid>) {
        self.review.profile = profile;
    }

    fn review_clear_profile(&self) -> Option<Uuid> {
        self.review
            .profile
            .or_else(|| self.profile.map(|id| id.as_uuid()))
    }

    /// The footer's labelled actions: *Show more* reads on, *Retry* repeats
    /// a failed request, *Skip* dismisses a waiting result.
    fn review_actions(&self) -> Vec<(Part, String, bool)> {
        if self.review.failed && (self.assignment_item() || self.review.assignment.is_some()) {
            return vec![(Part::Retry, t(self.lang, Words::BotsRetry).into(), true)];
        }
        let mut actions = vec![];
        if let Some(routine) = self.review.confirm {
            let results: u64 = self.clear_shares(routine).map(|s| s.results).sum();
            if self
                .review_clear_profile()
                .is_some_and(|id| !skips_result_clear_confirmation(id))
            {
                actions.push((
                    Part::RememberClear,
                    t(self.lang, Words::QueueRememberClear).into(),
                    self.review.remember_clear,
                ));
            }
            actions.push((
                Part::ConfirmClear,
                koru_i18n::fill(
                    t(self.lang, Words::BotsReviewClearConfirm),
                    &[&self.number(results)],
                ),
                true,
            ));
            actions.push((
                Part::CancelClear,
                t(self.lang, Words::BotsReviewClearCancel).into(),
                false,
            ));
            if routine.is_some_and(|r| {
                self.review
                    .routines
                    .iter()
                    .any(|s| s.routine == r && s.enabled && s.revision > 0)
            }) {
                actions.push((
                    Part::ConfirmPause,
                    t(self.lang, Words::BotsReviewClearAndPause).into(),
                    false,
                ));
            }
            return actions;
        }
        if let Some(pause) = self.room_pause() {
            return vec![
                (
                    Part::Action(0),
                    t(self.lang, Words::RoomChatContinue)
                        .replace("{count}", &self.number(pause.hop_limit)),
                    true,
                ),
                (
                    Part::StopWaiting,
                    t(self.lang, Words::RoomChatStop).into(),
                    false,
                ),
            ];
        }
        if self.review_question().is_some() {
            let is_conversation = self
                .review_displayed()
                .is_some_and(|d| d.item.routine.is_nil());
            match self.question_options() {
                Some(options) => {
                    actions.extend(
                        options
                            .into_iter()
                            .enumerate()
                            .map(|(i, (label, primary))| (Part::Action(i as u8), label, primary)),
                    );
                    if is_conversation && !self.assignment_item() {
                        actions.push((
                            Part::OpenConversation,
                            t(self.lang, Words::BotsChildOpenConversation).into(),
                            false,
                        ));
                    }
                }
                None => actions.push((
                    Part::OpenConversation,
                    t(self.lang, Words::BotsChildOpenConversation).into(),
                    true,
                )),
            }
            if !is_conversation || self.review_can_step(true) {
                actions.push((
                    Part::Skip,
                    t(self.lang, Words::BotsReviewSkipToNext).into(),
                    false,
                ));
            }
            return actions;
        }
        if let Some(failed) = self.review_failed_start() {
            let can_retry = !matches!(failed.reason.as_str(), "unsupported" | "memory_in_trash");
            if can_retry {
                actions.push((Part::Retry, t(self.lang, Words::BotsRetry).into(), true));
            }
            actions.push((
                Part::OpenConversation,
                t(self.lang, Words::BotsChildOpenConversation).into(),
                !can_retry,
            ));
            if failed.worker.is_some() {
                actions.push((
                    Part::StopWaiting,
                    t(self.lang, Words::BotsEngineStopWaiting).into(),
                    false,
                ));
            }
            return actions;
        }
        if self.review_displayed().is_some_and(|d| d.next.is_some()) {
            actions.push((
                Part::More,
                t(self.lang, Words::RunActivityMore).into(),
                false,
            ));
        }
        if self.review.failed {
            actions.push((Part::Retry, t(self.lang, Words::BotsRetry).into(), true));
        }
        if self.review_selected_pending() {
            // OK leads the footer, before the result's icons (Steven: "Ok
            // [icons]"); Skip keeps the end. A card's own answers take OK's
            // place, in the Bot's order (2026-11-24).
            let answers: Vec<_> = self
                .review_card()
                .map(|card| {
                    card.actions
                        .iter()
                        .enumerate()
                        .map(|(i, a)| (Part::Action(i as u8), a.label.clone(), a.primary))
                        .collect()
                })
                .unwrap_or_default();
            if answers.is_empty() {
                actions.insert(
                    0,
                    (Part::Ok, t(self.lang, Words::BotsReviewOk).into(), true),
                );
            } else {
                for (at, answer) in answers.into_iter().enumerate() {
                    actions.insert(at, answer);
                }
            }
            actions.push((
                Part::Skip,
                t(self.lang, Words::BotsReviewSkipToNext).into(),
                false,
            ));
        }
        if self.review_displayed().is_some_and(|d| d.item.revision > 0) {
            // Before Skip, which keeps the end.
            let at = actions
                .iter()
                .position(|(part, _, _)| *part == Part::Skip)
                .unwrap_or(actions.len());
            actions.insert(
                at,
                (
                    Part::RunAgain,
                    t(self.lang, Words::BotsReviewRunAgain).into(),
                    false,
                ),
            );
        }
        if self
            .review_clear_profile()
            .is_some_and(skips_result_clear_confirmation)
            && self.review.filter.is_some_and(|r| {
                self.clear_shares(Some(r))
                    .any(|s| s.enabled && s.revision > 0 && s.results > 0)
            })
        {
            actions.push((
                Part::AskPause,
                t(self.lang, Words::BotsReviewClearAndPause).into(),
                false,
            ));
        }
        actions
    }
    /// **The shown result's run details** (2026-12-03), as the person
    /// left them; `None` for a result whose run measured nothing.
    fn run_details_spec(&self) -> Option<run_details::Spec> {
        let detail = self.review_displayed()?;
        let report = detail.run.as_ref().filter(|r| run_details::measured(r))?;
        let occurrence = detail.item.occurrence;
        let (failed_only, all) = self
            .review
            .run_list
            .filter(|(at, _, _)| *at == occurrence)
            .map_or((false, false), |(_, failed, all)| (failed, all));
        let provider = self
            .transcript
            .as_ref()
            .map(|transcript| &transcript.chat.current_model.provider)
            .map(|provider| (provider.clone(), crate::agents::is_agent_provider(provider)));
        Some(run_details::Spec {
            id: detail.item.occurrence,
            lang: self.lang,
            report: report.clone(),
            metrics: self.review_edit().is_some(),
            failed_only,
            all,
            provider,
        })
    }
    /// The details' controls: open or shut them; filter the calls to those
    /// that failed, and back; show every call.
    fn run_details_action(&mut self, part: Part) -> bool {
        let Some(occurrence) = self.review_displayed().map(|d| d.item.occurrence) else {
            return false;
        };
        let (mut failed, mut all) = self
            .review
            .run_list
            .filter(|(at, _, _)| *at == occurrence)
            .map_or((false, false), |(_, failed, all)| (failed, all));
        match part {
            Part::RunDetails => self.review.run_open = !self.review.run_open,
            Part::RunFailedOnly => failed = !failed,
            Part::RunShowAll => all = true,
            _ => return false,
        }
        self.review.run_list = Some((occurrence, failed, all));
        true
    }
    /// The run details' controls in the keyboard's order, where they are.
    fn run_details_parts(&self) -> Vec<Part> {
        let Some(spec) = self.run_details_spec() else {
            return vec![];
        };
        let mut parts = vec![Part::RunDetails];
        if self.review.run_open {
            if spec.metrics {
                parts.push(Part::RoutineMetrics);
            }
            if spec.report.tools.iter().any(|tool| !tool.succeeded) {
                parts.push(Part::RunFailedOnly);
            }
            if self
                .review
                .targets
                .iter()
                .any(|(part, _, _)| *part == Part::RunShowAll)
            {
                parts.push(Part::RunShowAll);
            }
        }
        parts
    }
    /// The parts the keyboard steps through, in order: the header's
    /// arrows that act now and Close, then the footer.
    fn review_parts(&self) -> Vec<Part> {
        if self.review.answer.is_some() {
            return vec![Part::Close];
        }
        if self.review.menu {
            return self.menu_parts();
        }
        let mut parts = vec![];
        if self.review_count_menu() {
            parts.push(Part::Count);
        }
        if self.review_can_step(false) {
            parts.push(Part::Previous);
        }
        if self.review_can_step(true) {
            parts.push(Part::Next);
        }
        if FULL_VIEW {
            parts.push(self.review_size_part());
        }
        parts.push(Part::Close);
        if self.review.filter.is_some() && self.review.confirm.is_none() {
            parts.push(Part::ShowEvery);
            parts.push(Part::ClearThese);
        }
        // The run's details sit between the header and the footer.
        parts.extend(self.run_details_parts());
        parts.extend(self.review_actions().into_iter().map(|(part, _, _)| part));
        parts
    }
    /// **The queue's menu**, beside the heading of a waiting card with
    /// something to list. It names no position (Steven, 2026-11-25: "remove
    /// the badge number"): a card stepped back to has none, and the pill
    /// keeps the count.
    fn review_count_menu(&self) -> bool {
        self.review_selected_pending()
            && self.review_position().is_some()
            && (!self.review.routines.is_empty() || self.assignment_item())
            && self.review.confirm.is_none()
    }
    /// Whether the review fills the conversation: always as the page, else
    /// while the card's full view is open.
    fn review_full(&self) -> bool {
        PAGE || self.review.full
    }
    /// The header's size button: *Full view*, or the way back from it.
    fn review_size_part(&self) -> Part {
        if self.review.full {
            Part::Collapse
        } else {
            Part::Expand
        }
    }

    /// The full view's keys, from the registry where hints are shown.
    fn review_full_keys(&self) -> Option<String> {
        let hint = |id| koru_keys::show_hint(id, koru_keys::Section::Guide);
        let previous = hint(koru_keys::ShortcutId::ReviewPrevious)?;
        let next = hint(koru_keys::ShortcutId::ReviewNext)?;
        Some(koru_i18n::fill(
            t(self.lang, Words::BotsReviewFullViewKeys),
            &[&previous, &next, "Esc"],
        ))
    }

    fn review_chrome(
        &mut self,
        id: Uuid,
        width: f32,
        footer_width: Option<f32>,
    ) -> controls::Chrome {
        let pending = self.review_selected_pending();
        let actions = self.review_actions();
        let shown = self.review_displayed().is_some() && self.review.confirm.is_none();
        // **The header names the Routine** (Steven, 2026-11-29: "a much
        // cleaner header"): its name, and under it the Bot, when the result
        // came and when it runs next; *Needs you* while it waits. With no
        // result to name, what the card holds.
        let title = match self.review_displayed().filter(|_| shown) {
            Some(detail) => review_item_title(self.lang, &detail.item),
            None if pending || self.review_displayed().is_none() => {
                t(self.lang, Words::DelegateRunNeedsYou).to_owned()
            }
            None => t(self.lang, Words::BotsReviewResult).to_owned(),
        };
        let subtitle = shown.then(|| self.review_words().0);
        let next = shown.then(|| self.review_next_run()).flatten();
        // **The run's facts** in the header's line (2026-12-03), their
        // chevron turning as the details open and shut.
        let run_report = self
            .review_displayed()
            .filter(|_| shown && PAGE)
            .and_then(|detail| detail.run.clone());
        self.run_chevron
            .set(self.review.run_open, std::time::Instant::now());
        let run_turn = self.run_chevron.progress();
        let face = self
            .working_bot
            .as_ref()
            .map(|bot| (bot.face, bot.name.clone()));
        let needs_you = (pending && shown && self.assignment_item())
            .then(|| t(self.lang, Words::AssignmentNeedsYou));
        let total = self.review_total();
        let position = self
            .review_position()
            .filter(|_| self.review.confirm.is_none())
            .map(|at| at as u64 + 1)
            .filter(|at| *at <= total)
            .map(|at| {
                koru_i18n::fill(
                    t(self.lang, Words::AiFindCount),
                    &[&self.number(at), &self.number(total)],
                )
            });
        let edit = self.review_edit();
        let filter = self
            .review
            .filter
            .and_then(|r| self.review.routines.iter().find(|s| s.routine == r));
        let clear_these = filter.map(|share| {
            koru_i18n::fill(
                t(self.lang, Words::BotsReviewClearThese),
                &[&self.number(share.results)],
            )
        });
        let mut tools = vec![
            controls::Arrow {
                part: Part::Copy,
                enabled: shown,
                name: t(self.lang, Words::AiReplyCopy),
            },
            controls::Arrow {
                part: Part::Save,
                enabled: shown,
                name: t(self.lang, Words::AiReplySave),
            },
        ];
        let full_keys = (self.review.full && !PAGE)
            .then(|| self.review_full_keys())
            .flatten();
        let card = self.review_card().cloned();
        if card
            .as_ref()
            .and_then(|card| card.draft.as_ref())
            .is_some_and(|draft| draft.editable)
            && self.review_selected_pending()
        {
            tools.push(controls::Arrow {
                part: Part::EditDraft,
                enabled: shown,
                name: t(self.lang, Words::BotsReviewEditDraft),
            });
        }
        let documents: Vec<(Part, String, Option<String>)> = card
            .iter()
            .filter(|_| shown)
            .flat_map(|card| card.documents.iter().enumerate())
            .map(|(i, d)| (Part::Open(i as u8), d.label.clone(), d.detail.clone()))
            .collect();
        let spec = controls::Spec {
            id,
            rtl: self.lang.is_rtl(),
            title: &title,
            subtitle: subtitle.as_deref(),
            next: next.as_deref(),
            run: run_report.as_ref().map(|report| controls::RunFacts {
                lang: self.lang,
                report,
                open: self.review.run_open,
                turn: run_turn,
            }),
            face: face.as_ref().map(|(face, name)| (*face, name.as_str())),
            needs_you,
            position: position.as_deref(),
            count_menu: self
                .review_count_menu()
                .then(|| t(self.lang, Words::BotsReviewCountMenu)),
            filter: filter
                .zip(clear_these.as_deref())
                .filter(|(share, _)| self.review.confirm.is_none() && share.results > 0)
                .map(|(share, clear)| {
                    (
                        share.name.as_str(),
                        t(self.lang, Words::BotsReviewShowEvery),
                        clear,
                    )
                }),
            arrows: {
                // In the full view the arrows are at the result's sides;
                // the page's are its pager, and *Back to chat* closes it.
                let mut arrows = Vec::new();
                if PAGE || !self.review.full {
                    arrows.push(controls::Arrow {
                        part: Part::Previous,
                        enabled: self.review_can_step(false),
                        name: t(self.lang, Words::BotsReviewPrevious),
                    });
                    arrows.push(controls::Arrow {
                        part: Part::Next,
                        enabled: self.review_can_step(true),
                        name: t(self.lang, Words::BotsReviewNext),
                    });
                }
                // **No full view for now** (Steven, 2026-11-30: "Remove the
                // full view for now"): its button is not offered. The view
                // itself is kept for when it comes back.
                if FULL_VIEW && !PAGE {
                    arrows.push(controls::Arrow {
                        part: self.review_size_part(),
                        enabled: true,
                        name: t(
                            self.lang,
                            if self.review.full {
                                Words::BotsReviewLeaveFullView
                            } else {
                                Words::BotsReviewFullView
                            },
                        ),
                    });
                }
                if !PAGE {
                    arrows.push(controls::Arrow {
                        part: Part::Close,
                        enabled: true,
                        name: t(self.lang, Words::ViewerClose),
                    });
                }
                arrows
            },
            hint: full_keys.as_deref(),
            footer_width,
            tools: if shown && self.review_question().is_none() {
                &tools
            } else {
                &[]
            },
            documents: &documents,
            open: t(self.lang, Words::BotsReviewOpenDocument),
            actions: &actions,
            metrics: edit
                .as_ref()
                .filter(|_| {
                    !self.review.run_open || !run_report.as_ref().is_some_and(run_details::measured)
                })
                .map(|_| t(self.lang, Words::MetricsView)),
            edit: edit
                .as_ref()
                .map(|(label, name)| (label.as_str(), name.as_str())),
            focused: (self.focus == Focus::RoutineReview).then_some(self.review.cursor),
            busy: self.review.answer.is_some()
                || self.review.pending.is_some() && !self.review.failed,
            page: PAGE.then(|| self.review_back_label()),
        };
        controls::Chrome::new(&mut self.engine, &spec, width)
    }
    /// The line above the result and the result's words.
    fn review_words(&self) -> (String, String) {
        if self.review.failed
            && (self.assignment_item() || self.review.assignment.is_some())
            && let Some(status) = &self.status
        {
            return (String::new(), status.clone());
        }
        if let Some(routine) = self.review.confirm {
            return (String::new(), self.clear_words(routine));
        }
        let Some(detail) = self.review_displayed() else {
            return (String::new(), t(self.lang, Words::SupportLoading).into());
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let when = koru_i18n::time::relative_long(self.lang, detail.item.published_at_ms, now);
        let mut words = detail.text.clone();
        if detail.offset == 0
            && let Some(card) = &detail.item.shown_card
        {
            words = card_markdown(card, &words);
        }
        // **What the person replied** (2026-11-24): a result read again from
        // its run shows the answer it got.
        if let Some(replied) = detail.replied.as_deref().filter(|r| !r.trim().is_empty()) {
            words.push_str("\n\n---\n\n**");
            words.push_str(t(self.lang, Words::BotsReviewYouReplied));
            words.push_str("**\n\n");
            for line in replied.trim().lines() {
                words.push_str("> ");
                words.push_str(line);
                words.push('\n');
            }
        }
        // The header's line: the Bot, when the result came, when it runs
        // next. The Routine's name is the header's title.
        let mut meta = match self.working_bot.as_ref() {
            Some(bot) => format!("{} · {when}", bot.name),
            None => when,
        };
        if let Some(origin) = &detail.item.assignment_origin {
            let title = origin.title_snapshot.trim();
            let title = if title.is_empty() {
                t(self.lang, Words::AssignmentUntitledDocument)
            } else {
                title
            };
            meta.push_str(" · ");
            meta.push_str(&koru_i18n::fill(
                t(self.lang, Words::BotsReviewAssignedFrom),
                &[title],
            ));
        }
        (meta, words)
    }
    /// **When the shown result's Routine runs next** (Steven, 2026-11-25:
    /// "Show the next run"), as the Routines list says it, while the
    /// Routine is on: at the end of the header's line (2026-12-03).
    fn review_next_run(&self) -> Option<String> {
        let detail = self.review_displayed()?;
        let at = self
            .review
            .routines
            .iter()
            .find(|share| share.routine == detail.item.routine && share.enabled)
            .and_then(|share| share.next_due_ms)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let soon = if at - now < 60_000 {
            t(self.lang, Words::TimeNow).to_owned()
        } else {
            koru_i18n::fill(
                t(self.lang, Words::BotsRoutineNextIn),
                &[&koru_i18n::time::relative_narrow(self.lang, now, at)],
            )
        };
        Some(koru_i18n::fill(
            t(self.lang, Words::BotsRoutineNextAt),
            &[&soon],
        ))
    }
    /// The footer's *Edit routine*, for a result of a Routine: its label
    /// and its accessible name.
    fn review_edit(&self) -> Option<(String, String)> {
        if self.review.confirm.is_some() {
            return None;
        }
        let item = &self.review_displayed()?.item;
        if item.question.is_some() || item.failed_start.is_some() || item.routine.is_nil() {
            return None;
        }
        Some((
            t(self.lang, Words::DelegateScheduleEditTitle).to_owned(),
            koru_i18n::fill(t(self.lang, Words::BotsRoutineEditTitle), &[&item.name]),
        ))
    }
    pub fn take_routine_metrics_request(&mut self) -> Option<Uuid> {
        self.review.metrics_request.take()
    }
    /// The Routine whose *Edit* was pressed on the card, taken once: its
    /// Bot, its id and its name. The window opens its instructions.
    pub fn take_routine_edit_request(&mut self) -> Option<(Uuid, Uuid, String)> {
        self.review.edit_request.take()
    }
    /// The card the Bot showed with the displayed result.
    pub(crate) fn review_card(&self) -> Option<&koru_ai_core::bots::ResultCard> {
        self.review_displayed()?.item.shown_card.as_ref()
    }
    /// **Answer a card** (2026-11-24): the button's words, and the draft as
    /// the person left it, go to the Bot as their reply to this result —
    /// the same send as typing one with the card open — and the result is
    /// settled as seen.
    fn answer_card(&mut self, bot: BotId, index: usize) -> bool {
        let Some(detail) = self.review.selected.clone() else {
            return false;
        };
        let Some(card) = detail.item.shown_card.as_ref() else {
            return false;
        };
        let Some(action) = card.actions.get(index) else {
            return false;
        };
        if detail.item.review.as_deref() != Some("pending") {
            return false;
        }
        let editing = self.review.draft_editing == Some(detail.item.occurrence);
        let edited = editing.then(|| self.composer.message().markdown.trim().to_owned());
        let reply = card.reply(action, edited.as_deref().filter(|d| !d.is_empty()));
        let typing = (!editing).then(|| self.composer.stash());
        self.composer.set_message(&reply, |_| String::new());
        let sent = self.send_composer();
        if let Some(typing) = typing {
            self.composer.unstash(typing);
        }
        if !sent {
            return false;
        }
        self.review.draft_editing = None;
        self.review.skipped_at = Some(self.review_position().unwrap_or(0));
        self.request_review(wire::Command::SkipReview {
            id: Uuid::new_v4(),
            bot,
            occurrence: detail.item.occurrence,
            done: true,
        })
    }
    /// The composer's hint while a result card is attached.
    pub(crate) fn review_placeholder(&self) -> Option<String> {
        if !self.review.open || self.room_info().is_some() {
            return None;
        }
        let state = self.managed.as_ref()?;
        self.review_subject()?;
        let ask = koru_i18n::fill(
            t(self.lang, Words::BotsReviewComposerPlaceholder),
            &[&state.snapshot.conversation.label.bot_name],
        );
        // The card's keys, from the registry, where hints are shown — only
        // for a waiting result: a reminder has nothing to skip.
        if !self.review_selected_pending() {
            return Some(ask);
        }
        let hint = |id| koru_keys::show_hint(id, koru_keys::Section::Guide);
        let keys = match (
            hint(koru_keys::ShortcutId::ReviewPrevious),
            hint(koru_keys::ShortcutId::ReviewNext),
            hint(koru_keys::ShortcutId::ReviewSkip),
        ) {
            (Some(previous), Some(next), Some(skip)) => koru_i18n::fill(
                t(self.lang, Words::BotsReviewComposerKeys),
                &[&previous, &next, &skip],
            ),
            _ => return Some(ask),
        };
        Some(format!("{ask} · {keys}"))
    }
    /// Whether `(x, y)` is on the open card or its floating filter popover.
    pub(crate) fn review_covers(&self, x: f32, y: f32) -> bool {
        if self
            .review_menu_at()
            .is_some_and(|rect| rect.contains(x, y))
        {
            return true;
        }
        self.review.open
            && [
                self.review.header,
                self.review.body,
                self.review.footer,
                self.review.panel,
            ]
            .into_iter()
            .flatten()
            .any(|rect| rect.contains(x, y))
    }
    /// **Where the count's menu is drawn**, while it is open: it hangs
    /// over the card's words and the composer, and is the card there
    /// (Steven, 2026-11-24: "hovering over the entries shows the text
    /// cursor and clicking on them is not reliable").
    pub(crate) fn review_menu_at(&self) -> Option<Rect> {
        self.review.menu_at.filter(|_| self.review.menu)
    }

    /// The card's Save icon, when the name prompt was opened from it.
    pub(crate) fn review_save_anchor(&self, message: MessageId) -> Option<Rect> {
        if !self.review.open {
            return None;
        }
        let detail = self.review_displayed()?;
        if detail.item.reply != message.as_uuid() {
            return None;
        }
        self.review
            .targets
            .iter()
            .find(|(part, _, _)| *part == Part::Save)
            .map(|(_, rect, _)| *rect)
    }

    pub(crate) fn review_action(&mut self, part: Part) -> bool {
        if let Some(pill) = self.queue_menu() {
            let request = match part {
                Part::Show(0) => return self.open_pill_review(None),
                Part::Show(index) => {
                    let Some(share) = pill.routines.get(usize::from(index) - 1) else {
                        return false;
                    };
                    return self.open_pill_review(Some(share.routine));
                }
                Part::ClearAll => {
                    let Some(through) = pill.through else {
                        return false;
                    };
                    QueueRequest::Clear {
                        count: pill.results,
                        through,
                    }
                }
                _ => return false,
            };
            self.review.queue = Some(request);
            self.dismiss_review_menu();
            return true;
        }
        if self.review.answer.is_some() && part != Part::Close {
            return false;
        }
        if self.review.failed
            && (self.assignment_item() || self.review.assignment.is_some())
            && part != Part::Close
        {
            if part == Part::Retry
                && let Some((_, command)) = self.review.pending.take()
            {
                return self.request_review(command);
            }
            return false;
        }
        let Some((bot, _, _)) = self.review_subject() else {
            return false;
        };
        if part == Part::RoutineMetrics {
            let Some(id) = self
                .review_displayed()
                .map(|d| d.item.routine)
                .filter(|id| !id.is_nil())
            else {
                return false;
            };
            self.review.metrics_request = Some(id);
            return true;
        }
        if part == Part::EditRoutine {
            let Some(item) = self.review_displayed().map(|d| d.item.clone()) else {
                return false;
            };
            self.review.edit_request = Some((bot.as_uuid(), item.routine, item.name));
            return true;
        }
        if matches!(
            part,
            Part::RunDetails | Part::RunFailedOnly | Part::RunShowAll
        ) {
            return self.run_details_action(part);
        }
        if matches!(part, Part::Expand | Part::Collapse) {
            self.review.full = part == Part::Expand;
            self.review.menu = false;
            self.review.cursor = if self.review.full {
                Part::Collapse
            } else {
                Part::Expand
            };
            return true;
        }
        if part == Part::Close {
            self.close_review();
            self.focus = Focus::Composer;
            return true;
        }
        // **Clearing many at once** (2026-11-24).
        match part {
            Part::Count => {
                if self.review.menu && self.review.menu_anchor == MenuAnchor::Count {
                    self.review.menu = false;
                    self.review.menu_at = None;
                } else {
                    self.review.menu = true;
                    self.review.menu_anchor = MenuAnchor::Count;
                    self.review.cursor = Part::Show(0);
                }
                return true;
            }
            Part::Show(i) if self.review_menu_lists_items() => {
                let Some(item) = self.review.items.get(usize::from(i)) else {
                    return false;
                };
                let id = item.occurrence;
                self.review.menu = false;
                self.review.menu_at = None;
                self.open_with_keys_in_composer();
                return self.open_routine_result(bot, id);
            }
            Part::Show(0) | Part::ShowEvery => return self.show_only(None),
            Part::Show(i) => {
                let Some(routine) = self
                    .review
                    .routines
                    .get(usize::from(i) - 1)
                    .map(|s| s.routine)
                else {
                    return false;
                };
                return self.show_only(Some(routine));
            }
            Part::ClearAll | Part::ClearThese | Part::AskPause => {
                if self.review.pending.is_some() {
                    return false;
                }
                self.review.menu = false;
                self.review.menu_at = None;
                self.review.open = true;
                self.review.confirm = Some(if part == Part::ClearAll {
                    None
                } else {
                    self.review.filter
                });
                self.review.remember_clear = false;
                if part != Part::AskPause
                    && self
                        .review_clear_profile()
                        .is_some_and(skips_result_clear_confirmation)
                {
                    let sent = self.clear_reviews(bot, false);
                    self.review.confirm = None;
                    return sent;
                }
                self.review.scroll = 0.0;
                self.review.cursor = Part::ConfirmClear;
                self.focus = Focus::RoutineReview;
                return true;
            }
            Part::RememberClear if self.review.confirm.is_some() => {
                self.review.remember_clear = !self.review.remember_clear;
                return true;
            }
            Part::CancelClear => {
                self.review.confirm = None;
                if self.review.selected.is_none() {
                    self.close_review();
                    self.focus = Focus::Composer;
                } else {
                    self.review.cursor = Part::Close;
                }
                return true;
            }
            Part::ConfirmClear | Part::ConfirmPause => {
                if self.review.pending.is_some() {
                    return false;
                }
                let submitted = self.clear_reviews(bot, part == Part::ConfirmPause);
                if submitted
                    && part == Part::ConfirmClear
                    && self.review.remember_clear
                    && let Some(profile) = self.review_clear_profile()
                {
                    remember_result_clear_confirmation(profile);
                }
                return submitted;
            }
            _ => {}
        }
        if self.room_pause().is_some() && matches!(part, Part::Action(_) | Part::StopWaiting) {
            return match part {
                Part::Action(0) => self.decide_room_pause(false),
                Part::StopWaiting => self.decide_room_pause(true),
                _ => false,
            };
        }
        if self.review_question().is_some()
            && matches!(part, Part::Action(_) | Part::Skip | Part::OpenConversation)
        {
            return match part {
                Part::Action(i) => self.answer_question(Some(usize::from(i))),
                // Skip declines a Routine question, or steps past a non-routine card.
                Part::Skip if self.assignment_item() => self.review_action(Part::Next),
                Part::Skip => self.answer_question(None),
                Part::OpenConversation => {
                    let Some(thread) = self.review_question().map(|q| q.thread) else {
                        return false;
                    };
                    if self.review.assignment == Some(thread) {
                        return self.close_review();
                    }
                    let name = self
                        .managed
                        .as_ref()
                        .map(|state| state.snapshot.conversation.label.bot_name.clone())
                        .unwrap_or_default();
                    self.navigation_mut().open = Some((bot, name, thread));
                    true
                }
                _ => false,
            };
        }
        if self.review_failed_start().is_some()
            && matches!(
                part,
                Part::Retry | Part::StopWaiting | Part::OpenConversation
            )
        {
            return match part {
                Part::Retry => self.act_failed_start(false),
                Part::StopWaiting => self.act_failed_start(true),
                Part::OpenConversation => {
                    let Some(thread) = self.review_failed_start().map(|f| f.thread) else {
                        return false;
                    };
                    if self.review.assignment == Some(thread) {
                        return self.close_review();
                    }
                    let name = self
                        .managed
                        .as_ref()
                        .map(|state| state.snapshot.conversation.label.bot_name.clone())
                        .unwrap_or_default();
                    self.navigation_mut().open = Some((bot, name, thread));
                    true
                }
                _ => false,
            };
        }
        if part == Part::Copy {
            return self.copy_review(bot);
        }
        if let Part::Open(i) = part {
            let Some(document) = self
                .review_card()
                .and_then(|card| card.documents.get(usize::from(i)))
                .map(|d| d.document)
            else {
                return false;
            };
            self.request_document_open(koru_link::KoruLink::Document {
                document,
                node: None,
            });
            return true;
        }
        if part == Part::EditDraft {
            let Some((occurrence, draft)) = self.review_displayed().and_then(|d| {
                let draft = d.item.shown_card.as_ref()?.draft.as_ref()?;
                draft
                    .editable
                    .then(|| (d.item.occurrence, draft.text.clone()))
            }) else {
                return false;
            };
            self.composer.set_message(&draft, |_| String::new());
            self.review.draft_editing = Some(occurrence);
            self.focus = Focus::Composer;
            return true;
        }
        if part == Part::Save {
            return self.ask_review_save_name();
        }
        if part == Part::Retry {
            if self.review.failed
                && let Some((_, command)) = self.review.pending.take()
            {
                return self.request_review(command);
            }
            return false;
        }
        if self.review.pending.is_some() {
            return false;
        }
        match part {
            Part::Previous | Part::Next => {
                let forward = part == Part::Next;
                if !self.review_can_step(forward) {
                    return false;
                }
                // **Back into what was settled** (2026-11-25), and on out
                // of it again.
                if let Some(i) = self.review_done_position() {
                    if !forward {
                        return self.show_done(i - 1);
                    }
                    if i + 1 < self.review.done.len() {
                        return self.show_done(i + 1);
                    }
                    return match self.review.items.first().map(|item| item.occurrence) {
                        Some(occurrence) => self.open_routine_result(bot, occurrence),
                        None => self.close_review(),
                    };
                }
                if !forward && self.review_position() == Some(0) {
                    return self.show_done(self.review.done.len() - 1);
                }
                let next = match (part, self.review_position()) {
                    (Part::Previous, Some(i)) => i - 1,
                    (_, Some(i)) => i + 1,
                    _ => 0,
                };
                if let Some(item) = self.review.items.get(next) {
                    return self.open_routine_result(bot, item.occurrence);
                }
                if let Some(before) = self.review.next.clone() {
                    self.review.advance = true;
                    return self.request_review(wire::Command::Reviews {
                        bot,
                        thread: self.review.assignment,
                        before: Some(before),
                        routine: self.review.filter,
                    });
                }
                false
            }
            Part::Skip | Part::Ok => {
                let Some(detail) = self.review.selected.as_ref() else {
                    return false;
                };
                if detail.item.review.as_deref() != Some("pending") {
                    return false;
                }
                let occurrence = detail.item.occurrence;
                // After the skip lands, the card moves on to the result
                // that took this one's place.
                self.review.skipped_at = Some(self.review_position().unwrap_or(0));
                self.request_review(wire::Command::SkipReview {
                    id: Uuid::new_v4(),
                    bot,
                    occurrence,
                    done: part == Part::Ok,
                })
            }
            Part::More => {
                let Some((occurrence, offset)) = self
                    .review
                    .selected
                    .as_ref()
                    .and_then(|d| Some((d.item.occurrence, d.next?)))
                else {
                    return false;
                };
                self.request_review(wire::Command::Review {
                    bot,
                    occurrence,
                    offset,
                })
            }
            Part::Action(i) => self.answer_card(bot, usize::from(i)),
            Part::RunAgain => {
                let Some(item) = self.review_displayed().map(|d| d.item.clone()) else {
                    return false;
                };
                if item.revision == 0 {
                    return false;
                }
                self.request_review(wire::Command::RunNow {
                    id: Uuid::new_v4(),
                    bot,
                    routine: item.routine,
                    revision: item.revision,
                })
            }
            Part::Close
            | Part::Retry
            | Part::Copy
            | Part::Save
            | Part::Open(_)
            | Part::EditDraft
            | Part::OpenConversation
            | Part::StopWaiting
            | Part::Count
            | Part::Show(_)
            | Part::ClearAll
            | Part::ShowEvery
            | Part::ClearThese
            | Part::RememberClear
            | Part::AskPause
            | Part::ConfirmClear
            | Part::ConfirmPause
            | Part::CancelClear
            | Part::Expand
            | Part::Collapse
            | Part::RoutineMetrics
            | Part::EditRoutine
            | Part::RunDetails
            | Part::RunFailedOnly
            | Part::RunShowAll => false,
        }
    }
    /// The full view's arrows, one at each side of the result, halfway down
    /// what shows of it.
    fn draw_review_sides(&mut self, canvas: &mut Scene, root: Affine, id: Uuid, body: Rect) {
        let size = controls::SIDE;
        let inset = Space::S3.px(Profile::Desktop);
        let y = body.y + (body.h - size) * 0.5;
        let focused = (self.focus == Focus::RoutineReview)
            .then(|| controls::side_key(id, self.review.cursor));
        for (part, x, words) in [
            (Part::Previous, body.x + inset, Words::BotsReviewPrevious),
            (
                Part::Next,
                body.x + body.w - inset - size,
                Words::BotsReviewNext,
            ),
        ] {
            let at = Rect::new(x, y, size, size);
            let enabled = self.review_can_step(part == Part::Next);
            scene::floating_panel(
                canvas,
                root,
                at.x,
                at.y,
                at.w,
                at.h,
                &scene::Panel::popover(size * 0.5),
            );
            let tree = controls::side_button(id, part, t(self.lang, words), enabled);
            controls::paint_side(
                &tree,
                canvas,
                root,
                &mut self.engine,
                at,
                self.pointer,
                focused,
            );
            self.review.sides.push((part, at, enabled));
            self.review.targets.push((part, at, enabled));
        }
    }

    pub(crate) fn draw_review(&mut self, canvas: &mut Scene, root: Affine) {
        self.review.header = None;
        self.review.body = None;
        self.review.footer = None;
        self.review.targets.clear();
        self.review.words_at = None;
        self.review.panel = None;
        self.review.sides.clear();
        self.review.menu_at = None;
        if !self.review.open {
            // Closed: nothing is kept to show next time.
            self.forget_review();
            self.review.full = false;
            self.review.shown = None;
            self.review.selection = None;
            self.review.selecting = false;
            if self.review.menu {
                self.draw_review_menu_popover(canvas, root);
            }
            return;
        }
        let Some((_, thread, _)) = self.review_subject() else {
            return;
        };
        let full = self.review_full();
        // The reading column: the composer's, in the card and the full view
        // alike, so the result reads at the width the person types at.
        let column_x = self.composer_hit_rect.x;
        let width = self.composer_hit_rect.w;
        // The page ends 12 above the composer (the canvas's *Full Page
        // Card*); the card floats 8 above it.
        let gap = if PAGE {
            Space::S3.px(Profile::Desktop)
        } else {
            Space::S2.px(Profile::Desktop)
        };
        // The page's header is its reading column and a small step either
        // side, where its controls' plates sit; the full view spans the
        // conversation, side to side.
        let edge = Space::S1.px(Profile::Desktop);
        let (header_x, header_w) = if PAGE {
            (column_x - edge, width + 2.0 * edge)
        } else if full {
            (self.viewport.x, self.viewport.w)
        } else {
            (column_x, width)
        };
        let chrome = self.review_chrome(thread.as_uuid(), header_w, full.then_some(width));
        let header_h = chrome.header_height(header_w);
        let footer_h = chrome.footer_height(width);
        let (_, words) = self.review_words();
        // The page's words run the column's width, under its heading's face.
        let inset = if PAGE {
            0.0
        } else {
            Space::S3.px(Profile::Desktop)
        };
        let (blocks, height) = self.review_words_layout(&words, (width - 2.0 * inset).max(1.0));
        let link_icons = self.card_link_icons(blocks.iter().map(|card| &card.block));
        let hover_pointer = std::rc::Rc::new(std::cell::Cell::new(None));
        // The run's details close the result (2026-12-03).
        let mut run_keys = vec![];
        let details = self
            .run_details_spec()
            .filter(|_| PAGE && self.review.run_open)
            .and_then(|spec| {
                run_details::tree(
                    &mut self.engine,
                    &spec,
                    (width - 2.0 * inset).max(1.0),
                    &mut run_keys,
                )
            });
        let body = controls::body(
            blocks,
            height,
            self.review_selection_range(),
            std::rc::Rc::clone(&hover_pointer),
            self.link_previews,
            link_icons,
            !PAGE,
            details,
        );
        let content_h = controls::measure(&body, controls::BODY, width);
        let room =
            (self.composer_hit_rect.y - self.viewport.y - Space::S6.px(Profile::Desktop)).max(0.0);
        self.review.room = room;
        let panel = if full {
            // Everything above the composer.
            Rect::new(
                self.viewport.x,
                self.viewport.y,
                self.viewport.w,
                (self.composer_hit_rect.y - gap - self.viewport.y).max(0.0),
            )
        } else {
            // The card fits its result, up to the height the person dragged
            // it to and the room above the composer; a long result scrolls
            // inside it.
            let available = remembered_height().unwrap_or(MAX_PANEL_H).min(room);
            let panel_h = (header_h + content_h + footer_h).min(available);
            Rect::new(
                column_x,
                self.composer_hit_rect.y - panel_h - gap,
                width,
                panel_h,
            )
        };
        let header = Rect::new(
            if full { header_x } else { panel.x },
            panel.y,
            if full { header_w } else { panel.w },
            header_h.min(panel.h),
        );
        let body_rect = Rect::new(
            panel.x,
            panel.y + header.h,
            panel.w,
            (panel.h - header.h - footer_h).max(0.0),
        );
        let footer = (footer_h > 0.0)
            .then(|| Rect::new(column_x, panel.y + panel.h - footer_h, width, footer_h));
        self.review.scroll_max = (content_h - body_rect.h).max(0.0);
        self.review.scroll = self.review.scroll.min(self.review.scroll_max);
        let style = if full {
            // Flat, on the conversation's own ground: a view, not a popover.
            let mut style = scene::Panel::popover(0.0)
                .fill(koru_draw::theme::p().bg)
                .borderless();
            style.elevation = scene::Elevation::Flat;
            style
        } else {
            scene::Panel::popover(Space::S3.px(Profile::Desktop))
        };
        let _panel =
            scene::floating_panel_scope(canvas, root, panel.x, panel.y, panel.w, panel.h, &style);
        if !full {
            // The top edge's grip: where the card is dragged taller.
            let grip_w = Space::S6.px(Profile::Desktop);
            let grip = scene::rrect(
                panel.x + (panel.w - grip_w) * 0.5,
                panel.y + Space::S1.px(Profile::Desktop),
                grip_w,
                3.0,
                1.5,
            );
            let tint = koru_draw::theme::p().text_dim.multiply_alpha(0.35);
            scene::fill(canvas, root, tint, &grip);
        }
        chrome.draw(canvas, root, &mut self.engine, header, footer, self.pointer);
        let clip = vello::kurbo::Rect::new(
            body_rect.x as f64,
            body_rect.y as f64,
            (body_rect.x + body_rect.w) as f64,
            (body_rect.y + body_rect.h) as f64,
        );
        canvas.push_clip_layer(vello::peniko::Fill::NonZero, root, &clip);
        let area = Rect::new(column_x, body_rect.y - self.review.scroll, width, content_h);
        // The details' controls light under the pointer, while it is over
        // the part of the result shown, and ring under the keyboard.
        let laid = questions::elements::layout(&body, area, koru_draw::el::FrameCx::root());
        hover_pointer.set(
            (!self.review.menu && body_rect.contains(self.pointer.0, self.pointer.1))
                .then_some(self.pointer),
        );
        let hot = body_rect
            .contains(self.pointer.0, self.pointer.1)
            .then(|| laid.hit_at(self.pointer.0, self.pointer.1))
            .flatten();
        let focused = (self.focus == Focus::RoutineReview)
            .then(|| {
                run_keys
                    .iter()
                    .find(|(part, _, _)| *part == self.review.cursor)
                    .map(|(_, key, _)| *key)
            })
            .flatten();
        let frame = questions::elements::layout(
            &body,
            area,
            koru_draw::el::FrameCx::root().with_interaction(koru_draw::el::Interaction {
                hot,
                pressed: None,
                focused,
            }),
        );
        frame.paint(&body, canvas, root, &mut self.engine);
        if let Some(at) = frame.rect_of(run_details::PANEL) {
            run_details::outline(canvas, root, at);
        }
        self.review.words_at = frame.rect_of(controls::WORDS);
        // Where the details' controls are, cut to the part shown.
        let run_targets: Vec<(Part, Rect, bool)> = run_keys
            .iter()
            .filter_map(|(part, key, enabled)| {
                let at = frame.node(*key)?.rect;
                let top = at.y.max(body_rect.y);
                let bottom = (at.y + at.h).min(body_rect.y + body_rect.h);
                (bottom > top).then(|| (*part, Rect::new(at.x, top, at.w, bottom - top), *enabled))
            })
            .collect();
        canvas.pop_layer();
        self.review.targets = chrome.targets(header, footer);
        self.review.targets.extend(run_targets);
        // The page's pager is in its bar; the full view's arrows are at the
        // result's sides.
        if full && !PAGE {
            self.draw_review_sides(canvas, root, thread.as_uuid(), body_rect);
        }
        self.review.header = Some(header);
        self.review.body = Some(body_rect);
        self.review.footer = footer;
        self.review.panel = Some(panel);
        self.review.menu_at = None;
        if self.review.menu {
            self.draw_review_menu_popover(canvas, root);
        }
    }
    /// Draw the floating Routine filter / *Clear all* popover anchored either
    /// to the open card's `< 1 of N ⌄ >` count or to the composer's unread
    /// decision cards pill.
    fn draw_review_menu_popover(&mut self, canvas: &mut Scene, root: Affine) {
        let Some((_, thread, _)) = self.review_subject() else {
            self.review.menu = false;
            return;
        };
        let gap = Space::S1_5.px(Profile::Desktop);
        let top = self.viewport.y + gap;
        let bottom = self.viewport.y + self.viewport.h - gap;
        let (anchor, min_x, max_x, prefer_above) = match self.review.menu_anchor {
            MenuAnchor::Count => {
                if !self.review.open || !self.review_count_menu() {
                    self.review.menu = false;
                    return;
                }
                let Some(panel) = self.review.panel else {
                    self.review.menu = false;
                    return;
                };
                let Some(count) = self
                    .review
                    .targets
                    .iter()
                    .find(|(part, _, _)| *part == Part::Count)
                    .map(|(_, rect, _)| *rect)
                else {
                    return;
                };
                (count, panel.x, panel.x + panel.w, false)
            }
            MenuAnchor::Pill => {
                if !self.review_pill_menu_available() {
                    self.review.menu = false;
                    return;
                }
                let Some(pill) = self.composer_shell.as_ref().and_then(|s| s.review()) else {
                    return;
                };
                (
                    pill,
                    self.viewport.x,
                    self.viewport.x + self.viewport.w,
                    true,
                )
            }
        };
        // Leave room for the shadow at both edges of a narrow chat.
        let inset = Space::S4
            .px(Profile::Desktop)
            .min((max_x - min_x).max(0.) * 0.1);
        let (min_x, max_x) = (min_x + inset, max_x - inset);
        let room = (max_x - min_x).max(1.0);
        let menu = self.review_menu(thread.as_uuid());
        let w = menu.width(&mut self.engine, room);
        let h = menu.height(w);
        let x = anchor.x.min(max_x - w).max(min_x);
        // Inside the window (Steven, 2026-11-24: "It can go out of the
        // viewport"): above the composer pill when it fits (or below the
        // card's count when it fits), falling back to the opposite side.
        let below = anchor.y + anchor.h + gap;
        let above = anchor.y - gap - h;
        let y = if prefer_above {
            if above >= top {
                above
            } else if below + h <= bottom {
                below
            } else {
                top
            }
        } else if below + h <= bottom {
            below
        } else if above >= top {
            above
        } else {
            (bottom - h).max(top)
        };
        let at = Rect::new(x, y, w, h);
        menu.draw(canvas, root, &mut self.engine, at, self.pointer);
        // The menu lies over the card and composer: its rows answer first.
        let mut targets = menu.targets(at);
        targets.append(&mut self.review.targets);
        self.review.targets = targets;
        self.review.menu_at = Some(at);
    }
    /// Handle a left-click while the Routine filter / *Clear all* popover is
    /// open: rows activate their choice, and any press outside closes it.
    pub(crate) fn review_menu_press(&mut self, x: f32, y: f32) -> Option<bool> {
        if !self.review.menu {
            return None;
        }
        let (_, thread, _) = self.review_subject()?;
        if let Some(at) = self.review_menu_at()
            && at.contains(x, y)
        {
            if let Some(part) = self.review_menu(thread.as_uuid()).hit(at, x, y) {
                self.review.cursor = part;
                self.review_action(part);
            }
            if self.review.menu || self.review.confirm.is_some() {
                self.focus = Focus::RoutineReview;
            } else {
                self.open_with_keys_in_composer();
            }
            return Some(true);
        }
        self.review.menu = false;
        self.review.menu_at = None;
        self.open_with_keys_in_composer();
        Some(true)
    }
    pub(crate) fn review_press(&mut self, x: f32, y: f32) -> Option<bool> {
        let (_, thread, _) = self.review_subject()?;
        // The open menu lies over everything else here: its rows take the
        // press, and a press anywhere else only lets it go.
        if let Some(handled) = self.review_menu_press(x, y) {
            return Some(handled);
        }
        // The card's top edge grows or shrinks it (2026-11-25).
        if !self.review_full()
            && self.review_grip_at(x, y)
            && let Some(panel) = self.review.panel
        {
            self.open_with_keys_in_composer();
            self.review.resizing = Some((y, panel.h));
            return Some(true);
        }
        if self.review.open
            && self
                .review
                .targets
                .iter()
                .any(|(part, at, _)| *part == Part::RoutineMetrics && at.contains(x, y))
        {
            self.open_with_keys_in_composer();
            return Some(self.review_action(Part::RoutineMetrics));
        }
        // The footer's *Edit routine*.
        if self.review.open
            && self
                .review
                .targets
                .iter()
                .any(|(part, at, _)| *part == Part::EditRoutine && at.contains(x, y))
        {
            self.open_with_keys_in_composer();
            return Some(self.review_action(Part::EditRoutine));
        }
        // The run's details, at the result's end.
        if self.review.open
            && let Some(part) = self
                .review
                .targets
                .iter()
                .find(|(part, at, _)| {
                    matches!(
                        part,
                        Part::RunDetails | Part::RunFailedOnly | Part::RunShowAll
                    ) && at.contains(x, y)
                })
                .map(|(part, _, _)| *part)
        {
            // **A click leaves the keyboard in the composer** (Steven,
            // 2026-12-03: "after I opened the run usage I'm not able to move
            // ahead with enter, it keeps opening/closing the pane"): Enter
            // stays Done's, as when the page opens. The cursor still marks
            // the control, so Shift+Tab lands on it.
            self.open_with_keys_in_composer();
            self.review.cursor = part;
            return Some(self.review_action(part));
        }
        // A press in the result's words starts a selection; any other
        // press lets the old one go, as in a chat reply. A press on a link
        // follows it on release (2026-11-24: "Make URLs in the card
        // clickable"). Clicking anywhere in the card also keeps keyboard focus
        // ready for Enter -> Done (Steven, 2026-12-07).
        if self.review.open {
            self.review.pressed_link = self.review_link_at(x, y);
            self.review.pressed_at = (x, y);
            if self.review_text_press(x, y) || self.review.pressed_link.is_some() {
                self.open_with_keys_in_composer();
                return Some(true);
            }
        }
        self.clear_review_selection();
        if self
            .composer_shell
            .as_ref()
            .and_then(|s| s.review())
            .is_some_and(|r| r.contains(x, y))
        {
            if self.pill_request() {
                return Some(true);
            }
            self.focus = Focus::RoutineReview;
            if self.review.failed
                && let Some((_, command)) = self.review.pending.take()
            {
                return Some(self.request_review(command));
            }
            self.review.open = !self.review.open;
            if self.review.open {
                self.open_with_keys_in_composer();
                if self.review.selected.is_none() {
                    self.review_action(Part::Next);
                }
            }
            if !self.review.open {
                self.review.menu = false;
                self.review.menu_at = None;
                self.review.selected = None;
                self.review.resume_at = None;
                self.forget_review();
                self.open_with_keys_in_composer();
            }
            return Some(true);
        }
        if !self.review.open {
            return None;
        }
        // The full view's side arrows lie over its result.
        if let Some((part, _, enabled)) = self
            .review
            .sides
            .iter()
            .find(|(_, rect, _)| rect.contains(x, y))
            .copied()
        {
            self.open_with_keys_in_composer();
            if enabled {
                self.review.cursor = part;
                self.review_action(part);
            }
            return Some(true);
        }
        let header = self.review.header?;
        let footer = self.review.footer;
        if header.contains(x, y) || footer.is_some_and(|r| r.contains(x, y)) {
            let chrome = self.review_chrome(
                thread.as_uuid(),
                header.w,
                self.review_full().then(|| footer.map_or(header.w, |r| r.w)),
            );
            if let Some(part) = chrome.hit(header, footer, x, y) {
                self.review.cursor = part;
                self.review_action(part);
            }
            // Keep keyboard focus on the review controls only while a dropdown
            // menu or clear confirmation is open; every other click leaves
            // Enter bound to Done (Steven, 2026-12-07).
            if self.review.menu || self.review.confirm.is_some() {
                self.focus = Focus::RoutineReview;
            } else {
                self.open_with_keys_in_composer();
            }
            return Some(true);
        }
        if self.review.body.is_some_and(|r| r.contains(x, y)) {
            self.open_with_keys_in_composer();
            return Some(true);
        }
        // Nothing of the conversation answers under the full view.
        if self.review_full() && self.review.panel.is_some_and(|r| r.contains(x, y)) {
            self.open_with_keys_in_composer();
            return Some(true);
        }
        None
    }
    pub(crate) fn review_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Option<bool> {
        if self.review.seek && matches!(key, Key::Named(NamedKey::Escape)) && mods.is_empty() {
            return Some(self.dismiss_assignment_attention());
        }
        if self.review.menu
            && !self.review.open
            && matches!(key, Key::Named(NamedKey::Escape))
            && mods.is_empty()
        {
            self.review.menu = false;
            self.review.menu_at = None;
            self.open_with_keys_in_composer();
            return Some(true);
        }
        if self.review.open && self.review_subject().is_some() {
            let chord = |id| koru_keys::registry::get(id).chord.matches(key, text, mods);
            // Alt+S skips the result on the card wherever the keyboard is.
            if chord(koru_keys::ShortcutId::ReviewSkip) {
                return Some(self.review_action(Part::Skip));
            }
            // Escape lets go of a selection in the result first, then
            // closes the card, wherever the keyboard is.
            // The composer's own popup is closed by its Escape first.
            if matches!(key, Key::Named(NamedKey::Escape))
                && mods.is_empty()
                && !self.composer.picker_open()
            {
                if self.clear_review_selection() {
                    return Some(true);
                }
                if self.review.menu {
                    self.review.menu = false;
                    self.review.cursor = Part::Count;
                    self.open_with_keys_in_composer();
                    return Some(true);
                }
                if self.review.confirm.is_some() {
                    let handled = self.review_action(Part::CancelClear);
                    self.open_with_keys_in_composer();
                    return Some(handled);
                }
                if self.review.full && !PAGE {
                    return Some(self.review_action(Part::Collapse));
                }
                return Some(self.review_action(Part::Close));
            }
            // ← and → step through the results while the card holds the
            // keyboard, or the composer is empty: a caret keeps its arrows.
            let arrows_free = self.focus == Focus::RoutineReview
                || (self.focus == Focus::Composer && self.composer.text().is_empty());
            if arrows_free && chord(koru_keys::ShortcutId::ReviewPrevious) {
                self.review_action(Part::Previous);
                return Some(true);
            }
            if arrows_free && chord(koru_keys::ShortcutId::ReviewNext) {
                self.review_action(Part::Next);
                return Some(true);
            }
            // **Enter with nothing to say is OK** (Steven, 2026-11-25:
            // "make Ok enter without any comments"): an empty composer's
            // Enter marks the result handled and the card moves on. With
            // words it sends them as ever; a queued message keeps its
            // steer.
            if self.focus == Focus::Composer
                && matches!(key, Key::Named(NamedKey::Enter))
                && mods.is_empty()
                && !self.composer.picker_open()
                && !self.composer.composing()
                && !self.composer_has_content()
                && self.shown_queue().is_none()
            {
                // A waiting card's Enter is its OK; a card stepped back to
                // goes on to the next.
                if let Some(part) = self
                    .review_actions()
                    .iter()
                    .map(|(part, _, _)| *part)
                    .find(|part| *part == Part::Ok)
                {
                    return Some(self.review_action(part));
                }
                if self.review_done_position().is_some() {
                    return Some(self.review_action(Part::Next));
                }
            }
        }
        if self.focus == Focus::Composer
            && mods.shift_key()
            && !koru_keys::is_chord(mods)
            && matches!(key, Key::Named(NamedKey::Tab))
            // The pill, or an open card with no pill (a reminder).
            && (self.review_label().is_some() || self.review.open)
        {
            self.focus = Focus::RoutineReview;
            self.review.cursor = self.review_parts()[0];
            return Some(true);
        }
        if self.focus != Focus::RoutineReview {
            return None;
        }
        let parts = self.review_parts();
        if !parts.contains(&self.review.cursor) {
            self.review.cursor = parts[0];
        }
        let at = parts
            .iter()
            .position(|part| *part == self.review.cursor)
            .unwrap_or(0);
        if self.review.menu
            && let Key::Named(named @ (NamedKey::ArrowDown | NamedKey::ArrowUp)) = key
        {
            let next = if *named == NamedKey::ArrowDown {
                (at + 1).min(parts.len() - 1)
            } else {
                at.saturating_sub(1)
            };
            self.review.cursor = parts[next];
            return Some(true);
        }
        match key {
            Key::Named(NamedKey::PageDown | NamedKey::PageUp) if self.review.open => {
                let page = self.review.body.map_or(0.0, |r| r.h);
                let direction = if matches!(key, Key::Named(NamedKey::PageDown)) {
                    1.0
                } else {
                    -1.0
                };
                self.review.scroll =
                    (self.review.scroll + direction * page).clamp(0.0, self.review.scroll_max);
                Some(true)
            }
            Key::Named(NamedKey::Escape) => {
                if self.review.menu {
                    self.review.menu = false;
                    self.review.menu_at = None;
                    self.open_with_keys_in_composer();
                    return Some(true);
                }
                Some(self.review_action(if self.review.full && !PAGE {
                    Part::Collapse
                } else {
                    Part::Close
                }))
            }
            Key::Named(NamedKey::Tab) => {
                if (self.review.open || self.review.menu)
                    && !mods.shift_key()
                    && at + 1 < parts.len()
                {
                    self.review.cursor = parts[at + 1];
                } else if (self.review.open || self.review.menu) && mods.shift_key() && at > 0 {
                    self.review.cursor = parts[at - 1];
                } else if mods.shift_key()
                    && (self.focus_managed_navigation(true)
                        || self.focus_managed_attention(true)
                        || self.step_managed_question(None, false)
                        || self.focus_last_work())
                {
                } else {
                    self.focus = Focus::Composer;
                }
                Some(true)
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) if mods.is_empty() => {
                if self.review.open || self.review.menu {
                    Some(self.review_action(self.review.cursor))
                } else if self.pill_request() {
                    Some(true)
                } else {
                    self.review.open = true;
                    self.open_with_keys_in_composer();
                    Some(self.review_action(Part::Next))
                }
            }
            _ => {
                self.focus = Focus::Composer;
                None
            }
        }
    }
    /// The pill's width: the compact action's content and air, and the
    /// extra its round ends need.
    pub(crate) fn review_control_width(&mut self, label: &str) -> f32 {
        count_width(&mut self.engine, label)
    }
    /// **The review pill**: fully round, in the accent, its count and a
    /// chevron that turns up while the card is open and back as it closes.
    pub(crate) fn draw_review_control(&mut self, canvas: &mut Scene, root: Affine, rect: Rect) {
        let Some(label) = self.review_label() else {
            return;
        };
        self.review_chevron
            .set(self.review.open, std::time::Instant::now());
        draw_count(
            canvas,
            root,
            &mut self.engine,
            rect,
            &label,
            rect.contains(self.pointer.0, self.pointer.1),
            self.focus == Focus::RoutineReview,
            self.review_chevron.progress(),
        );
    }
    pub(crate) fn review_scroll(&mut self, delta: MouseScrollDelta) -> Option<bool> {
        let (x, y) = self.pointer;
        let over = if self.review_full() {
            self.review.panel
        } else {
            self.review.body
        };
        if !self.review.open || !over.is_some_and(|r| r.contains(x, y)) {
            return None;
        }
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => y * 24.0,
            MouseScrollDelta::PixelDelta(p) => p.y as f32,
        };
        self.review.scroll = (self.review.scroll - dy).clamp(0.0, self.review.scroll_max);
        Some(true)
    }
}

/// **A card's own words, then the Bot's** (2026-11-24): the title as a
/// heading, the body, and the draft quoted, drawn as the result's words
/// are; the Bot's words follow under a rule.
pub(crate) fn card_markdown(card: &koru_ai_core::bots::ResultCard, words: &str) -> String {
    let mut out = format!("### {}", card.title.trim());
    if let Some(body) = &card.body {
        out.push_str("\n\n");
        out.push_str(body.trim());
    }
    if let Some(draft) = &card.draft {
        out.push_str("\n\n");
        for line in draft.text.trim().lines() {
            out.push_str("> ");
            out.push_str(line);
            out.push('\n');
        }
    }
    if !words.trim().is_empty() {
        out.push_str("\n\n---\n\n");
        out.push_str(words);
    }
    out
}

/// Card title for a review queue item: Routine items keep their Routine name;
/// non-routine waiting/failed conversations name the peer Bot or thread.
fn review_item_title(lang: koru_i18n::Lang, item: &wire::ReviewItem) -> String {
    if !item.routine.is_nil() {
        return item.name.clone();
    }
    let peer = item
        .question
        .as_ref()
        .and_then(|q| q.peer.as_deref())
        .or_else(|| item.failed_start.as_ref().and_then(|f| f.peer.as_deref()));
    if let Some(peer) = peer.filter(|p| !p.trim().is_empty()) {
        return koru_i18n::fill(t(lang, Words::BotsReviewConversationWith), &[peer.trim()]);
    }
    let trimmed = item.name.trim();
    if !trimmed.is_empty() && trimmed != koru_ai_core::NEW_CHAT_TITLE {
        return trimmed.to_owned();
    }
    t(lang, Words::BotsOtherConversation).to_owned()
}

fn review_question_markdown(
    lang: koru_i18n::Lang,
    item: &wire::ReviewItem,
    question: &wire::WaitingQuestion,
) -> String {
    let mut out = String::new();
    if item.routine.is_nil() {
        let context = if let Some(peer) = question.peer.as_deref().filter(|p| !p.trim().is_empty())
        {
            koru_i18n::fill(t(lang, Words::BotsReviewWaitingWith), &[peer.trim()])
        } else {
            let name = review_item_title(lang, item);
            koru_i18n::fill(t(lang, Words::BotsReviewWaitingIn), &[name.as_str()])
        };
        out.push_str(&context);
        out.push_str("\n\n");
    }
    out.push_str(&question_markdown_localized(lang, question));
    out
}

fn review_failed_start_markdown(
    lang: koru_i18n::Lang,
    item: &wire::ReviewItem,
    failed: &wire::FailedStart,
) -> String {
    let run_ended = failed.reason == "run_ended";
    if let Some(peer) = failed.peer.as_deref().filter(|p| !p.trim().is_empty()) {
        let key = if run_ended {
            Words::BotsReviewRunEndedWith
        } else {
            Words::BotsReviewCouldNotStartWith
        };
        return koru_i18n::fill(t(lang, key), &[peer.trim()]);
    }
    let trimmed = item.name.trim();
    if !trimmed.is_empty() && trimmed != koru_ai_core::NEW_CHAT_TITLE {
        let key = if run_ended {
            Words::BotsReviewRunEndedIn
        } else {
            Words::BotsReviewCouldNotStartIn
        };
        return koru_i18n::fill(t(lang, key), &[trimmed]);
    }
    let key = if run_ended {
        Words::BotsEngineRunEnded
    } else {
        Words::BotsEngineCouldNotStart
    };
    t(lang, key).to_owned()
}

fn question_markdown_localized(lang: koru_i18n::Lang, question: &wire::WaitingQuestion) -> String {
    use koru_ai_wire::bot_threads::Prompt;
    let mut out = String::new();
    match &question.prompt {
        Prompt::Questions { questions, .. } => {
            for asked in questions {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str("### ");
                out.push_str(asked.question.trim());
                for option in &asked.options {
                    out.push_str("\n\n- **");
                    out.push_str(option.label.trim());
                    out.push_str("**");
                    if !option.description.trim().is_empty() {
                        out.push_str(" — ");
                        out.push_str(option.description.trim());
                    }
                }
            }
        }
        Prompt::Approval {
            summary, detail, ..
        } => {
            out.push_str("### ");
            out.push_str(&agents::summary_words(lang, summary));
            if let Some(detail) = detail.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
                out.push_str("\n\n");
                out.push_str(detail);
            }
        }
    }
    out
}
