// SPDX-License-Identifier: MPL-2.0

//! **The Bots roster**: the person's own Bots whose home is the window's
//! workspace, one row each, in the person's session order (creation order
//! until they rearrange it).
//!
//! ## What a row says
//!
//! The Bot's **name**, and **Paused** when its owner says it is paused.
//!
//! One clipped latest-main-reply caption, overridden by Needs you while a
//! current request is open. The dot combines main-message unread, pending
//! Routine results and open requests. Conversations and their actions live
//! inside the Bot tab. Activity remains available to that tab and lifecycle
//! confirmations; it adds no roster sub-rows or keyboard targets.
//!
//! ## What it says when it has no rows
//!
//! - **Asked, nothing back yet**: *Loading bots…* — never a zero claimed early.
//! - **The service did not answer**: it says so, **over what it showed
//!   before** — a failed read is never *you have no Bots*.
//! - **The service answered with none**: one short line, *No bots yet*
//!   (QUESTIONS O155). The main area embeds the *New bot* surface directly
//!   while there is none (`bots::view::new_bot`), and the navigator heading
//!   keeps its `+`.
//!
//! ## Unfinished creations (S8)
//!
//! Beside every listing the link reads the workspace's **unfinished
//! creations** (`ListBotCreations`, the same request's second answer), so a
//! creation a restart interrupted is never invisible: a small *Unfinished*
//! group under the Bots, one row each — its name, where it stands in words,
//! **Retry** when Retry can resolve it, and **Abandon**, which the window
//! asks about first. Both work from the creation's request id alone. An
//! abandoned one's answer names what it left: its role page, with *Open role
//! page*, and its folder.
//!
//! ## How it is built
//!
//! An element tree (`docs/features/koruui/ELEMENTS-GUIDE.md`): one layout makes
//! one frame, and paint, the pointer, the keyboard's reveal, the accessibility
//! tree and the F12 inspector all read it. Rows and the list are named
//! elements with token padding and gaps; nothing is a bare number.
//!
//! ## When it works
//!
//! **Only while it is shown.** The host says when that changes
//! ([`set_shown`](BotsRoster::set_shown)); a hidden roster sends nothing,
//! folds nothing and lays nothing out. Being hidden marks it stale, so the
//! next showing joins the current snapshot. Only BotsHub probes the engine.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use koru_ai_core::bots::{
    Bot, BotActivity, BotActivityPage, BotActivityState, BotCommand, BotCreation, BotCreationStage,
    BotId, BotLifecycle, BotLifecycleKind, BotLifecycleStage, BotPage, BotRequestId, BotResponse,
};
use koru_chats_ui::ChatStatus;
use koru_draw::el::{
    Action, El, Frame, FrameCx, Interaction, Key, Look, Ring, Role, StateRecipe, TextCache, col,
    icon, row, scroll_y, text,
};
use koru_draw::geometry::Rect;
use koru_draw::icons;
use koru_draw::text::TextEngine;
use koru_draw::theme::{IconSize, Ink, Line, Radius, Space, Surface, alias, metrics, roles};
use koru_i18n::{Key as Words, Lang, t};
use koru_store_core::ids::WorkspaceId;
use vello::Scene;
use vello::kurbo::Affine;

use super::link::{Answer, BotsLink, Command, Failure, Reread};
use crate::bots_hub::{Interest, Listener, Problem, Scope, Update};

mod allowance_strip;
pub(crate) mod inbox;
mod navigation;
pub(crate) mod new_room;
pub(crate) mod pins;
mod summary;
pub(crate) mod threads;
pub(crate) use allowance_strip::AllowanceAction;
use navigation::face_key;
pub(crate) use navigation::more_key;

/// The surface every key below that names no Bot belongs to.
pub(crate) const SURFACE: &str = "bots";
/// A Bot row's part. The row is the Bot's model key with this part.
pub(crate) const ROW_PART: &str = "bot";
/// The list viewport.
pub(crate) const LIST: Key = Key::surface(SURFACE, "list");
pub(crate) const ALL_THREADS: Key = Key::surface(SURFACE, "all-threads");
/// The line over the list while it loads or the service is not answering.
pub(crate) const NOTICE: Key = Key::surface(SURFACE, "notice");
/// The empty roster's sentence.
pub(crate) const EMPTY: Key = Key::surface(SURFACE, "empty");
/// The sentence saying the activity read stopped before the end.
pub(crate) const MORE_WORK: Key = Key::surface(SURFACE, "more-work");
/// *Pause all Bots* / *Resume all Bots*: the roster's first control.
pub(crate) const TEAM_CONTROL: Key = Key::surface(SURFACE, "team-pause");
/// The line under it: what it waits for, or that every Bot is paused.
pub(crate) const TEAM_LINE: Key = Key::surface(SURFACE, "team-pause-line");
/// **How long an activity read counts as what is running now** for the
/// question before an Archive or a Trash (`bots::stops`). Work a window
/// does not see start — a task started through the API, another device's
/// reply — moves nothing here, so an older read is not trusted to say
/// nothing runs, and the question then defaults to Cancel.
pub(crate) const ACTIVITY_FRESH: std::time::Duration = std::time::Duration::from_secs(30);
/// While the shown roster holds any `Running` Bot activity — for example a
/// scheduled Routine or a background conversation whose tab is not open — re-read
/// activity on this slow cadence so finished work clears automatically instead of
/// leaving the sidebar stuck animating at 20 FPS indefinitely.
const ACTIVITY_RUNNING_POLL: std::time::Duration = std::time::Duration::from_secs(3);
/// The bounded clock an unanswered listing is asked again on: 250 ms,
/// doubling to two seconds, the lifecycle UI's own.
const LIST_FIRST: std::time::Duration = std::time::Duration::from_millis(250);
const LIST_MAX: std::time::Duration = std::time::Duration::from_secs(2);
/// The Archived filter's *Show archived bots* / *Hide archived bots* (S14).
pub(crate) const ARCHIVED_TOGGLE: Key = Key::surface(SURFACE, "archived-toggle");
/// The Archived filter's heading.
pub(crate) const ARCHIVED_HEADING: Key = Key::surface(SURFACE, "archived-heading");
/// The Archived filter's sentence: loading, none, not answering, or that a
/// Bot whose Archive the owner does not name cannot be unarchived from here.
pub(crate) const ARCHIVED_NOTICE: Key = Key::surface(SURFACE, "archived-notice");
/// An archived row's part, under the Bot's own id.
pub(crate) const ARCHIVED_PART: &str = "bot-archived";
/// An archived row's *Unarchive*, under the Bot's own id.
pub(crate) const UNARCHIVE_PART: &str = "bot-unarchive";

/// The empty roster's *Create a bot* (S8).
pub(crate) const CREATE: Key = Key::surface(SURFACE, "create");
/// Multi-select action bar controls shown above the list when 2+ Bots are selected.
pub(crate) const MULTI_BAR_ROOM: Key = Key::surface(SURFACE, "multi-start-room");
pub(crate) const MULTI_BAR_MORE: Key = Key::surface(SURFACE, "multi-more");
pub(crate) const MULTI_BAR_CLEAR: Key = Key::surface(SURFACE, "multi-clear");
/// The Unfinished group's heading (S8).
pub(crate) const UNFINISHED_HEADING: Key = Key::surface(SURFACE, "unfinished-heading");
/// Why the last Retry or Abandon from here did not happen.
pub(crate) const UNFINISHED_NOTICE: Key = Key::surface(SURFACE, "unfinished-notice");
/// Under the Unfinished rows when the owner held more than were listed.
pub(crate) const UNFINISHED_MORE: Key = Key::surface(SURFACE, "unfinished-more");
/// An abandoned creation's sentences — what happened, what it left — and
/// its role page's *Open role page*.
pub(crate) const ABANDONED_LINES: [Key; 3] = [
    Key::surface(SURFACE, "abandoned"),
    Key::surface(SURFACE, "abandoned-more"),
    Key::surface(SURFACE, "abandoned-last"),
];
pub(crate) const OPEN_LEFT_PAGE: Key = Key::surface(SURFACE, "open-left-page");
/// An unfinished creation's row, its Retry and its Abandon, under the
/// creation's request id.
pub(crate) const CREATION_PART: &str = "bot-creation";
pub(crate) const CREATION_RETRY_PART: &str = "bot-creation-retry";
pub(crate) const CREATION_ABANDON_PART: &str = "bot-creation-abandon";

/// An unfinished creation's row key: its request's own id.
pub(crate) fn creation_key(request: BotRequestId) -> Key {
    Key::model(request.as_uuid().as_u128(), CREATION_PART)
}

pub(crate) fn creation_retry_key(request: BotRequestId) -> Key {
    Key::model(request.as_uuid().as_u128(), CREATION_RETRY_PART)
}

pub(crate) fn creation_abandon_key(request: BotRequestId) -> Key {
    Key::model(request.as_uuid().as_u128(), CREATION_ABANDON_PART)
}

/// An unfinished creation's state line, under its row.
pub(crate) const CREATION_STATE_PART: &str = "bot-creation-state";

pub(crate) fn creation_state_key(request: BotRequestId) -> Key {
    Key::model(request.as_uuid().as_u128(), CREATION_STATE_PART)
}

/// An archived row's key.
pub(crate) fn archived_key(bot: BotId) -> Key {
    Key::model(bot.as_uuid().as_u128(), ARCHIVED_PART)
}

/// An archived row's *Unarchive*.
pub(crate) fn unarchive_key(bot: BotId) -> Key {
    Key::model(bot.as_uuid().as_u128(), UNARCHIVE_PART)
}

/// The mark a sub-row wears and the status it says, from the owner's
/// state: the Chats list's own vocabulary.
pub(crate) fn activity_status(state: BotActivityState) -> ChatStatus {
    match state {
        BotActivityState::Running => ChatStatus::Working,
        BotActivityState::NeedsYou | BotActivityState::CouldNotStart => ChatStatus::NeedsYou,
    }
}

/// A row's key: the Bot's own id, never its place in the list.
pub(crate) fn row_key(bot: BotId) -> Key {
    Key::model(bot.as_uuid().as_u128(), ROW_PART)
}

/// A Bot row's treatments, the library's: the open Bot on the card, the
/// pointer's row tinted, the keyboard's ringed.
pub(crate) static BOT_ROW_STATES: StateRecipe = StateRecipe {
    name: "bot row",
    base: Look::NONE,
    selected: Look::bg(Surface::Selected),
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::bg(Surface::Selected),
    selected_pressed: Look::bg(Surface::Selected),
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

/// Where the roster stands.
#[derive(Copy, Clone, Default, PartialEq, Eq, Debug)]
pub(crate) enum Load {
    /// Never asked, or about another workspace than the one it now shows.
    #[default]
    Cold,
    /// Asked, nothing back yet.
    Loading,
    Ready,
    /// The service did not answer. **Not an empty roster**: what was on
    /// screen stays.
    Unavailable,
    /// **Koru AI answered, refusing this window access to Bots** past the
    /// while a starting Koru takes to vouch for it ([`super::link::Vouching`]).
    /// The shared reader also retires the inaccessible snapshot.
    Denied,
    UpdateRequired,
}

/// One row: what the service said about one Bot that the roster draws, and
/// what opening it needs — its main conversation, its home and its agent.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct RosterBot {
    pub summary: Option<koru_ai_core::bots::BotSummary>,
    pub id: BotId,
    pub name: String,
    pub paused: bool,
    /// The conversation its tab opens on, and the one id a Bot tab is
    /// found by wherever else that conversation is opened from.
    pub main_chat: koru_ai_core::ChatId,
    pub home: WorkspaceId,
    pub provider: koru_ai_core::AiProviderId,
    /// **A row of the Archived filter** (`list_lifecycle`): the Bot is
    /// archived, and the tab it opens says so from the start — never as
    /// active until its own read (the fourth window run's finding A).
    /// `false` on the roster's own rows, which list active Bots only.
    pub archived: bool,
    /// The finished Archive or Trash the owner names as holding the Bot
    /// (`held_by`): what the tab's Unarchive names before its own read.
    pub held_by: Option<koru_ai_core::bots::BotLifecycleHolder>,
    /// **The face the Bot wears** (QUESTIONS O155): the one the person
    /// picked, else the default one, as the Bot itself says
    /// (`Bot::avatar`). An index into `koru_draw::face::ROWS`.
    pub avatar: u8,
}

impl RosterBot {
    pub(crate) fn global(&self) -> bool {
        self.summary
            .as_ref()
            .is_some_and(|s| s.scope == koru_ai_core::bots::BotScope::Profile)
    }
    pub(crate) fn display_name(&self, lang: koru_i18n::Lang) -> String {
        if self.global() {
            format!("{} · {}", self.name, t(lang, Words::BotGlobal))
        } else {
            self.name.clone()
        }
    }
}

impl From<Bot> for RosterBot {
    fn from(bot: Bot) -> Self {
        Self {
            avatar: bot.avatar(),
            summary: bot.summary,
            id: bot.id,
            name: bot.config.name,
            paused: bot.paused,
            main_chat: bot.main_chat,
            home: bot.home_workspace,
            provider: bot.config.model.provider,
            archived: bot.lifecycle == BotLifecycle::Archived,
            held_by: bot.held_by,
        }
    }
}

/// What the roster has done, so a test can assert a count rather than a
/// clock. Cumulative.
#[derive(Copy, Clone, Default, PartialEq, Eq, Debug)]
pub(crate) struct Work {
    /// Requests handed to the link.
    pub commands: usize,
    /// Element layouts made.
    pub layouts: usize,
}

/// A key the roster answers while it holds the keyboard. Its own vocabulary,
/// the Chats view's keys less the ones that would act on something the
/// roster does not offer yet: no Delete, no menu.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum Press {
    Up,
    Down,
    Home,
    End,
    /// Enter or Space: ask for the Bot under the keyboard.
    Open,
    Escape,
}

impl Press {
    /// The keys the roster claims, and only those: everything else falls
    /// through, so a focused list never makes the window feel stuck.
    pub(crate) fn of(key: &winit::keyboard::Key) -> Option<Self> {
        use winit::keyboard::{Key, NamedKey};
        match key {
            Key::Named(NamedKey::ArrowUp) => Some(Self::Up),
            Key::Named(NamedKey::ArrowDown) => Some(Self::Down),
            Key::Named(NamedKey::Home) => Some(Self::Home),
            Key::Named(NamedKey::End) => Some(Self::End),
            Key::Named(NamedKey::Enter) | Key::Named(NamedKey::Space) => Some(Self::Open),
            Key::Character(text) if text == " " => Some(Self::Open),
            Key::Named(NamedKey::Escape) => Some(Self::Escape),
            _ => None,
        }
    }
}

/// Outcome of a bulk routine enable/pause request across multi-selected Bots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BulkRoutineResult {
    pub bots: Vec<BotId>,
    pub enabled: bool,
    pub updated: usize,
    pub failed: usize,
}

#[derive(Default)]
struct MultiRoutines {
    seq: u64,
    for_bots: Vec<BotId>,
    loading: bool,
    counts: std::collections::HashMap<BotId, super::link::BotRoutineCounts>,
    toggle_seq: u64,
    toggling: bool,
    updated: bool,
    result: Option<BulkRoutineResult>,
}

/// Visual state of the Bots header `☁` Cloud Pods button (Option A).
#[derive(Copy, Clone, Default, PartialEq, Eq, Hash, Debug)]
pub(crate) enum CloudPodsTone {
    /// 0 Pods configured (muted/inactive look, still clickable).
    #[default]
    Empty,
    /// At least one Pod online and idle.
    Ready,
    /// At least one bot working on a Pod (green dot).
    Working,
    /// At least one turn queued on a Pod (amber dot).
    Queued,
    /// Pod full, low disk (< 512 MiB), or routine overlap (warm notice plate).
    Warning,
}

#[derive(Clone, Default, PartialEq, Eq, Hash, Debug)]
pub(crate) struct CloudPodsIndicator {
    pub pod_count: usize,
    pub tone: CloudPodsTone,
    pub tooltip: String,
}

#[derive(Clone, Default, PartialEq, Eq, Hash, Debug)]
pub(crate) struct BotCloudStatus {
    pub pod_name: String,
    pub queued: Option<u32>,
}

#[derive(Default)]
struct PodRoutinesCache {
    seq: u64,
    rev: u64,
    for_bots: Vec<BotId>,
    loading: bool,
    retry_at: Option<std::time::Instant>,
    by_bot: std::collections::HashMap<BotId, Vec<super::link::PodRoutineRecord>>,
}

#[derive(Default)]
pub(crate) struct BotsRoster {
    compact: bool,
    threads: threads::Lane,
    navigation: navigation::Navigation,
    inbox: inbox::Inbox,
    scope: Option<Scope>,
    listener: Option<Listener>,
    suspended: bool,
    collect_at: Option<std::time::Instant>,
    problem: Option<Problem>,
    snapshot: Option<std::sync::Arc<crate::bots_hub::Snapshot>>,
    wants_queue: bool,
    lang: Lang,
    load: Load,
    /// In the person's local order, applied to every new listing.
    bots: Vec<RosterBot>,
    workspace: Option<WorkspaceId>,
    shown: bool,
    /// **Something other than the navigator needs the listing**: a page on
    /// screen links to a Bot, or the window holds a click on one
    /// (ADR-000-objectlinks). A roster that is needed and not shown keeps
    /// its listing current and does nothing else — no activity, no Archived
    /// filter, no team pause, no Room form ([`Self::maintain`]).
    needed: bool,
    /// The service has been asked since the roster was last shown, or its
    /// workspace last changed. `false` — the default — means what is on
    /// screen may be older than the service: the next pass that shows it asks.
    fresh: bool,
    seq: u64,
    in_flight: bool,
    /// The Bot last asked for: it wears the card. By id, so a refresh that
    /// reorders or adds rows keeps it.
    selected: Option<BotId>,
    /// Multi-selected active Bots toggled via Ctrl/Cmd+click.
    multi_selection: Vec<BotId>,
    /// Cached routine counts and in-flight toggle state for `multi_selection`.
    multi_routines: MultiRoutines,
    /// The control the keyboard is on, by its element key — never a place
    /// in the list. `Some` doubles as *the roster holds the keyboard*.
    focus: Option<Key>,
    hover: Option<BotId>,
    /// The list's offset, as the last layout clamped it.
    scroll: f32,
    /// The keyboard moved; the next draw brings its row into view.
    reveal_owed: bool,
    /// A Bot `Ctrl+Shift+E` asked to be shown before the list held it: it
    /// is selected, with the keyboard on it, when the list that does
    /// arrives (2026-11-25).
    reveal_pending: Option<BotId>,
    wants_open: Option<BotId>,
    /// **The owner's running and Needs-you conversations** for the roster's
    /// workspace (S10), by Bot then conversation; and whether the read
    /// stopped before the end.
    activity: Vec<BotActivity>,
    activity_truncated: bool,
    /// An activity read is owed: shown again, the roster listed, or the
    /// window said a Bot conversation's work moved. Coalesced: one read on
    /// its way at a time, and one more after it if more was owed.
    activity_owed: bool,
    activity_seq: u64,
    activity_in_flight: bool,
    /// **When the activity shown was answered**, while it is still what the
    /// window knows of running work: cleared by a failed read, by the
    /// roster being hidden (nothing is read while hidden) and by a change
    /// of workspace.
    activity_read_at: Option<std::time::Instant>,
    /// Next bounded re-read of activity while any Bot is reported `Running`
    /// on a shown roster, so work that finishes outside an open tab clears.
    activity_next: Option<std::time::Instant>,
    work: Cell<Work>,
    cache: RefCell<TextCache>,
    cached_frame: RefCell<Option<CachedRosterFrame>>,
    started: bool,
    link: Option<BotsLink>,
    // ------------------------------------- the Archived filter (S14)
    /// The filter is open: the workspace's archived Bots are listed under
    /// the active ones, from the owner's `ListLifecycle`.
    archived_open: bool,
    archived: Vec<Bot>,
    archived_load: Load,
    archived_seq: u64,
    archived_in_flight: bool,
    /// The archived list was read since it was opened or the roster was
    /// last shown; `false` means the next shown pass asks.
    archived_fresh: bool,
    /// Unarchives on their way, by their request.
    unarchiving: std::collections::HashMap<BotRequestId, (BotId, String)>,
    finished: Vec<super::lifecycle::Finished>,
    /// Why the last Unarchive did not happen.
    unarchive_refused: Option<Words>,
    hover_archived: Option<Key>,
    // ---------------------------------------- unfinished creations (S8)
    /// The workspace's unfinished creations, oldest first, as the link last
    /// read them beside the list.
    creations: Vec<BotCreation>,
    /// The listing's second answer is still owed.
    creations_in_flight: bool,
    /// The owner held more unfinished creations than one listing reads:
    /// the group says so under its rows.
    creations_more: bool,
    /// A Retry or an Abandon on its way, by the creation's request.
    creations_acting: std::collections::HashSet<BotRequestId>,
    /// **When a moving creation is listed again**: the create form's
    /// bounded clock (250 ms doubling to two seconds), only while shown and
    /// only while one of them moves, so a creation retried from here leaves
    /// the group when it finishes and its Bot is listed.
    creations_next: Option<std::time::Instant>,
    creations_backoff: std::time::Duration,
    /// **When a listing Koru AI did not answer is asked again**: the same
    /// bounded clock, only while shown. A roster shown right after a restart
    /// asks before the service is up; without this it said *Koru AI isn't
    /// answering…* until it was hidden and shown again (the first window
    /// run's finding 4).
    list_next: Option<std::time::Instant>,
    list_backoff: std::time::Duration,
    /// **Since when the listing is refused as unvouched**: asked again on
    /// the same clock for a bounded while, said as loading meanwhile (the
    /// second window run: after every restart the first listing was refused
    /// `forbidden` 3 ms after the first frame, and the roster said *Koru AI
    /// isn't answering…* until it was hidden and shown again).
    vouching: super::link::Vouching,
    /// Why the last Retry or Abandon from here did not happen.
    creation_refused: Option<Words>,
    /// The creation abandoned from here last: what it left, said once.
    abandoned: Option<BotCreation>,
    /// The listing's sequence when [`Self::abandoned`] was said: the next
    /// listing asked after it takes the note away (the third window run: it
    /// stayed under an empty *Unfinished* heading after a Bot of that name
    /// was made).
    abandoned_at: u64,
    /// *Create a bot* was pressed: the window opens the form. Taken once.
    wants_create: bool,
    /// An Abandon pressed: the request and the name, for the window to ask
    /// about first. Taken once.
    abandon_ask: Option<(BotRequestId, String)>,
    /// A page an abandoned creation left, to open. Taken once.
    open_page: Option<BotPage>,
    /// Creations a Retry or an Abandon from here answered for, by request:
    /// a create tab holding one reads it again. Taken once.
    creations_moved: Vec<BotRequestId>,
    /// Conversation titles as open Bot tabs show them (`know_titles`).
    titles: std::collections::HashMap<koru_ai_core::ChatId, String>,
    // ------------------------------------------------ faces (O155)
    /// **A copy of the window's one face clock** and the Bots it says are
    /// working, handed in by the window (`set_faces`): read by cached face
    /// leaves at paint time so ambient ticks do not re-layout the roster.
    face_state: std::rc::Rc<RefCell<super::faces::FaceClockState>>,
    reduced_motion: bool,
    // ------------------------------------------- pause all Bots
    /// **Whether every Bot is paused**, as the service last answered, and
    /// the change this roster sent (`team_pause`). Read when shown and,
    /// while a change is not confirmed, on its bounded clock.
    team: super::team_pause::TeamPause,
    /// *Pause all Bots* was pressed: the window asks first. Taken once.
    wants_team_pause: bool,
    // ----------------------------------------- allowance exhaustion (2.1)
    /// Dismissed episodes, staged account switch and options for the Global
    /// Bots pane allowance strip.
    allowance: allowance_strip::AllowanceState,
    // ----------------------------------------- cloud pods (Phase B Rung 1B)
    cloud_pods: CloudPodsIndicator,
    bot_cloud_statuses: std::collections::HashMap<BotId, BotCloudStatus>,
    pod_routines: PodRoutinesCache,
}

impl BotsRoster {
    /// Test only: the window's paths never need it.
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Give the roster its link, once, the first time it is shown.
    /// Nothing under test: [`BotsLink::start`] answers `None` there.
    pub(crate) fn start(&mut self, root: Option<PathBuf>) {
        if self.started {
            return;
        }
        self.started = true;
        self.link = BotsLink::start(root);
    }

    /// A roster that already listed `bots`, as a window test needs it.
    #[cfg(test)]
    pub(crate) fn listed_for_test(&mut self, bots: Vec<RosterBot>) {
        self.bots = bots;
        self.load = Load::Ready;
        self.prune_multi_selection();
    }

    #[cfg(test)]
    pub(crate) fn set_link_for_test(&mut self, link: BotsLink) {
        self.started = true;
        self.link = Some(link);
    }

    #[cfg(test)]
    pub(crate) fn enable_rooms_for_test(&mut self) {
        if let Some(existing) = self.snapshot.take() {
            let mut features = existing.features;
            features.create_room = true;
            self.snapshot = Some(std::sync::Arc::new(crate::bots_hub::Snapshot {
                progress: existing.progress.clone(),
                features,
                bots: existing.bots.clone(),
                activity: existing.activity.clone(),
                rooms: existing.rooms.clone(),
                archived_rooms: existing.archived_rooms.clone(),
                room_replies: existing.room_replies.clone(),
                creations: existing.creations.clone(),
                waiting: existing.waiting.clone(),
            }));
        }
    }

    /// A roster over a link a test holds the other end of.
    #[cfg(test)]
    pub(crate) fn with_link(link: BotsLink) -> Self {
        Self {
            started: true,
            link: Some(link),
            ..Self::new()
        }
    }

    pub(crate) fn set_lang(&mut self, lang: Lang) {
        if let Some(form) = self.room_form_mut() {
            form.set_lang(lang);
        }
        self.lang = lang;
    }

    pub(crate) fn load(&self) -> Load {
        self.load
    }

    pub(crate) fn bots(&self) -> &[RosterBot] {
        &self.bots
    }

    pub(crate) fn search_stamp(&self) -> Option<koru_ai_core::bots::queue::Stamp> {
        self.snapshot
            .as_ref()?
            .waiting
            .as_ref()
            .map(|rows| rows.stamp)
    }

    #[cfg(windows)]
    pub(crate) fn icon_snapshot(&self) -> Option<&std::sync::Arc<crate::bots_hub::Snapshot>> {
        self.snapshot.as_ref()
    }

    /// What the roster has done, for a test to count.
    #[cfg(test)]
    pub(crate) fn work(&self) -> Work {
        self.work.get()
    }

    /// **The window's face clock, and the Bots that are working now**
    /// (QUESTIONS O155): a working Bot's face moves, every other is still.
    /// The window decides both from what it already knows
    /// (`MainView::sync_bot_faces`).
    pub(crate) fn set_faces(&mut self, clock: &koru_draw::face::FaceClock, working: &[BotId]) {
        let mut state = self.face_state.borrow_mut();
        state.clock = clock.clone();
        if state.working != working {
            state.working = working.to_vec();
        }
    }

    #[cfg(any(test, all(windows, feature = "cloud-bot-preview")))]
    pub(crate) fn set_move_badges(
        &mut self,
        moves: Vec<(BotId, koru_ai_ui::bot_move::Badge, std::time::Instant)>,
    ) -> bool {
        let mut state = self.face_state.borrow_mut();
        if state.moves == moves {
            return false;
        }
        state.moves = moves;
        true
    }
    pub(crate) fn set_reduced_motion(&mut self, reduced: bool) -> bool {
        self.face_state.borrow_mut().reduced = reduced;
        let changed = self.reduced_motion != reduced;
        self.reduced_motion = reduced;
        changed
    }

    pub(crate) fn animating(&self) -> bool {
        self.shown
            && self
                .activity
                .iter()
                .any(|entry| activity_status(entry.state).animating(self.reduced_motion))
    }

    /// The Bots the activity read says have a reply running now: one of the
    /// two things the window's face clock is told (the other is a Bot tab's
    /// own conversation).
    pub(crate) fn running_bots(&self) -> impl Iterator<Item = BotId> + '_ {
        self.activity
            .iter()
            .filter(|entry| entry.state == BotActivityState::Running)
            .map(|entry| entry.bot_id)
    }

    /// The pose `bot`'s face is drawn in now.
    fn face_pose(&self, bot: &RosterBot) -> koru_draw::face::FacePose {
        let state = self.face_state.borrow();
        state.clock.pose(
            bot.avatar,
            state.working.contains(&bot.id),
            std::time::Instant::now(),
        )
    }

    pub(crate) fn live_face(&self, bot: BotId) -> super::faces::LiveFacePose {
        super::faces::LiveFacePose {
            bot,
            state: std::rc::Rc::clone(&self.face_state),
        }
    }

    pub(crate) fn selected(&self) -> Option<BotId> {
        self.selected
    }

    /// The control the keyboard is on, by its element key: a Bot row, an
    /// Unfinished row's Retry or Abandon, the Archived toggle, an archived
    /// row or its Unarchive.
    pub(crate) fn focus(&self) -> Option<Key> {
        self.focus
    }

    /// **Which workspace the roster is about**: the window's. Another
    /// workspace's Bots are not this one's, so a change clears the rows and
    /// any answer still on its way for the old one; it asks again only once
    /// it is shown. `true` when it changed.
    pub(crate) fn set_workspace(&mut self, workspace: Option<WorkspaceId>) -> bool {
        if self.workspace == workspace {
            return false;
        }
        self.disconnect();
        self.snapshot = None;
        self.wants_queue = false;
        self.problem = None;
        self.workspace = workspace;
        self.navigation_workspace_changed();
        self.inbox = Default::default();
        self.threads = Default::default();
        self.bots.clear();
        self.load = Load::Cold;
        self.selected = None;
        self.multi_selection.clear();
        self.multi_routines = MultiRoutines::default();
        self.bot_cloud_statuses.clear();
        let next_rev = self.pod_routines.rev.wrapping_add(1);
        self.pod_routines = PodRoutinesCache {
            rev: next_rev,
            ..Default::default()
        };
        self.focus = None;
        self.hover = None;
        self.scroll = 0.0;
        self.wants_open = None;
        self.in_flight = false;
        // An answer for the old workspace is never this one's.
        self.seq = self.seq.wrapping_add(1);
        self.fresh = false;
        self.activity.clear();
        self.activity_truncated = false;
        self.activity_in_flight = false;
        self.activity_read_at = None;
        self.activity_next = None;
        self.activity_seq = self.activity_seq.wrapping_add(1);
        self.archived.clear();
        self.archived_load = Load::Cold;
        self.archived_fresh = false;
        self.archived_in_flight = false;
        self.archived_seq = self.archived_seq.wrapping_add(1);
        self.creations.clear();
        self.creations_in_flight = false;
        self.creation_refused = None;
        self.abandoned = None;
        self.creations_more = false;
        // An answer still on its way is the old workspace's, never this one's.
        self.unarchiving.clear();
        self.creations_acting.clear();
        self.creations_next = None;
        self.list_next = None;
        self.list_backoff = LIST_FIRST;
        self.vouching.reset();
        // Another workspace's remote Bots are not this one's either.
        true
    }

    /// The unanswered listing's clock, come due now: a test standing in
    /// for the time passing. `false` when no clock runs.
    #[cfg(test)]
    pub(crate) fn list_retry_due_for_test(&mut self) -> bool {
        match &mut self.list_next {
            Some(at) => {
                *at = std::time::Instant::now();
                true
            }
            None => false,
        }
    }

    /// **Whether the roster is what the navigator shows.** Leaving marks it
    /// stale — nothing tells a hidden roster what changed — so coming back
    /// asks once. `true` when it changed.
    pub(crate) fn set_shown(&mut self, shown: bool) -> bool {
        if self.shown == shown {
            return false;
        }
        self.shown = shown;
        if !shown {
            self.park_room();
            self.disconnect();
            self.cancel_drag();
            self.fresh = false;
            self.in_flight = false;
            self.archived_fresh = false;
            // Nothing tells a hidden roster that work started or stopped.
            self.activity_read_at = None;
            self.activity_next = None;
            self.focus = None;
            self.hover = None;
            // Nothing is listed while hidden: shown again, it lists once.
            self.creations_next = None;
            self.list_next = None;
            // Shown again, an unvouched window has the whole while again.
            self.vouching.reset();
            self.team.hidden();
        }
        true
    }

    /// **Whether the listing is needed while the roster is not shown.**
    /// Letting go of it while hidden ends the listening, as hiding does, so
    /// a roster nobody needs asks for nothing. `true` when it changed.
    pub(crate) fn set_needed(&mut self, needed: bool) -> bool {
        if self.needed == needed {
            return false;
        }
        self.needed = needed;
        if !needed && !self.shown {
            self.disconnect();
            self.fresh = false;
            self.in_flight = false;
            self.list_next = None;
            self.vouching.reset();
        }
        true
    }

    /// The workspace the listing is about.
    pub(crate) fn workspace(&self) -> Option<WorkspaceId> {
        self.workspace
    }

    pub(crate) fn set_scope(&mut self, scope: Option<Scope>) -> bool {
        if self.scope == scope {
            return false;
        }
        // A changed account or profile invalidates even the same workspace id.
        // The first binding may already have this workspace's local rows.
        if self.scope.is_some() {
            self.set_workspace(None);
        }
        self.scope = scope;
        self.set_workspace(scope.map(|scope| scope.workspace));
        true
    }

    pub(crate) fn suspend(&mut self, suspended: bool) {
        if self.suspended != suspended {
            self.suspended = suspended;
            if suspended {
                self.disconnect();
            }
        }
    }

    fn disconnect(&mut self) {
        self.listener = None;
        self.collect_at = None;
    }

    pub(crate) fn writes_blocked(&self) -> bool {
        matches!(
            self.problem,
            Some(Problem::Offline | Problem::Denied | Problem::Update)
        )
    }

    fn receive_snapshot(&mut self, update: Update) {
        self.problem = update.problem;
        match update.problem {
            Some(problem @ (Problem::Denied | Problem::Update)) => {
                // Leave no stale rows, menus, activity or unfinished work.
                let workspace = self.workspace;
                let listener = self.listener.take();
                self.set_workspace(None);
                self.set_workspace(workspace);
                self.listener = listener;
                self.problem = Some(problem);
                self.load = if problem == Problem::Denied {
                    Load::Denied
                } else {
                    Load::UpdateRequired
                };
                self.fresh = true;
                return;
            }
            Some(Problem::Offline) => {
                self.load = Load::Unavailable;
                self.activity_read_at = None;
                self.navigation.menu = None;
                self.wants_team_pause = false;
            }
            _ => {}
        }
        if let Some(snapshot) = update.snapshot
            && !self
                .snapshot
                .as_ref()
                .is_some_and(|old| std::sync::Arc::ptr_eq(old, &snapshot))
        {
            self.seq = self.seq.wrapping_add(1);
            self.navigation.results.clear();
            if let Some(queue) = &snapshot.waiting {
                self.navigation
                    .results
                    .extend(queue.groups.iter().filter_map(|group| {
                        Some((BotId::from_uuid(group.bot?), group.count.to_read != 0))
                    }));
            }
            self.take(Ok(snapshot.bots.clone()));
            self.take_creations(self.seq, Ok(snapshot.creations.clone()));
            if let Some(workspace) = self.workspace {
                self.take_activity(self.activity_seq, workspace, Ok(snapshot.activity.clone()));
            }
            self.snapshot = Some(snapshot);
            self.inbox.observe_replies = true;
            self.activity_owed = false;
            self.activity_next = None;
            if self.problem == Some(Problem::Offline) {
                self.load = Load::Unavailable;
                self.activity_read_at = None;
            }
        }
        self.sync_room_form();
        self.keep_focus();
    }

    fn maintain_shared(&mut self) -> bool {
        let Some(scope) = self.scope else {
            return false;
        };
        let now = std::time::Instant::now();
        if self.listener.is_none() {
            self.listener = Listener::listen(scope, Interest::Directory);
            if self.listener.is_none() {
                self.load = Load::Unavailable;
                self.problem = Some(Problem::Offline);
                return false;
            }
            self.fresh = true;
            if self.load == Load::Cold {
                self.load = Load::Loading;
            }
        } else if !self.fresh || self.activity_owed {
            if let Some(listener) = &self.listener {
                listener.refresh();
            }
            self.fresh = true;
            self.activity_owed = false;
        }
        let update = self.listener.as_ref().and_then(Listener::take);
        let changed = update.is_some();
        if let Some(update) = update {
            self.receive_snapshot(update);
        }
        if self.collect_at.is_none_or(|at| at <= now) {
            let wait = if self.load == Load::Loading { 50 } else { 1000 };
            self.collect_at = Some(now + std::time::Duration::from_millis(wait));
        }
        changed
    }

    /// The pass the window runs on its wake path. A hidden roster returns
    /// at once: no request, no answer folded — unless a page needs its
    /// listing ([`Self::set_needed`]), which is then all it keeps.
    /// `true` when a repaint is owed.
    pub(crate) fn maintain(&mut self) -> bool {
        if self.suspended {
            return false;
        }
        if !self.shown {
            if self.needed {
                return self.maintain_listing();
            }
            return self.pod_routines.loading && self.poll();
        }
        // A moving creation’s clock came due: list again.
        if self
            .creations_next
            .is_some_and(|at| at <= std::time::Instant::now())
        {
            self.creations_next = None;
            self.fresh = false;
        }
        // An unanswered listing's clock came due: ask again.
        if self
            .list_next
            .is_some_and(|at| at <= std::time::Instant::now())
        {
            self.list_next = None;
            self.fresh = false;
        }
        // A running Bot's bounded activity re-read came due: ask again so
        // finished background work (e.g. a Routine) clears.
        if self
            .activity_next
            .is_some_and(|at| at <= std::time::Instant::now())
        {
            self.activity_next = None;
            self.activity_owed = true;
        }
        // The direct command pair is the existing injected roster fixture.
        // Production joins the process reader for all three live listings.
        let shared = self.listener.is_some() || !cfg!(test);
        let asked = if shared {
            self.maintain_shared()
        } else {
            !self.fresh && self.refresh()
        };
        let archived = !self.writes_blocked()
            && self.archived_open
            && !self.archived_fresh
            && self.ask_archived();
        let answered = self.poll();
        let room = self.maintain_room_form() | self.poll_room_change();
        let activity = !shared && self.ask_activity();
        let team = !self.writes_blocked() && self.ask_team();
        let acc_gen = crate::agent_accounts::generation();
        let allow_gen = super::allowance::generation();
        // No allowance row can change before the roster has loaded.
        let gen_moved = self.load == Load::Ready
            && (acc_gen != self.allowance.last_accounts_gen
                || allow_gen != self.allowance.last_allowance_gen);
        let allowance_changed = if gen_moved {
            self.allowance.last_accounts_gen = acc_gen;
            self.allowance.last_allowance_gen = allow_gen;
            if !self.bots.is_empty() {
                *self.cached_frame.borrow_mut() = None;
                true
            } else {
                false
            }
        } else {
            false
        };
        asked || answered || activity || archived || team || room || allowance_changed
    }

    /// **The listing alone**, for a roster that is needed and not shown: the
    /// Bots and what they are called, kept current the way a shown roster
    /// keeps them, and none of what only the navigator draws.
    fn maintain_listing(&mut self) -> bool {
        if self
            .list_next
            .is_some_and(|at| at <= std::time::Instant::now())
        {
            self.list_next = None;
            self.fresh = false;
        }
        let shared = self.listener.is_some() || !cfg!(test);
        let asked = if shared {
            self.maintain_shared()
        } else {
            !self.fresh && self.refresh()
        };
        asked | self.poll()
    }

    /// Pending action from the Global Bots pane allowance strip (`+` or `Switch to …`).
    pub(crate) fn take_allowance_action(&mut self) -> Option<AllowanceAction> {
        self.allowance.pending_action.take()
    }

    /// Every Bot a row stands for, in the order the roster draws them.
    fn rows(&self) -> impl Iterator<Item = &RosterBot> + '_ {
        self.bots.iter()
    }

    /// The Bot a row stands for, by its id.
    pub(crate) fn row(&self, bot: BotId) -> Option<&RosterBot> {
        self.rows().find(|row| row.id == bot)
    }

    /// Whether the row says *Paused with the team*, from the engine's
    /// confirmed team pause.
    fn held_with_team(&self, _bot: &RosterBot) -> bool {
        self.team.holds_bots()
    }

    // --------------------------------------------- pause all Bots

    /// The control's model: what it says and whether it can be pressed.
    pub(crate) fn team(&self) -> &super::team_pause::TeamPause {
        &self.team
    }

    /// Read whether every Bot is paused, when a read is owed: shown again,
    /// or a change that is not confirmed yet came due on its clock.
    fn ask_team(&mut self) -> bool {
        if self.workspace.is_none() || !self.team.read_due(std::time::Instant::now()) {
            return false;
        }
        let Some(link) = &self.link else {
            return false;
        };
        let seq = self.team.reading();
        // A full queue leaves the read owed: the next pass asks again.
        if !link.send(Command::TeamPause { seq }) {
            self.team.read(seq, Err(Failure::Unanswered));
        }
        true
    }

    /// **The control was pressed.** Pausing asks first: the window puts the
    /// question and answers with [`Self::pause_team_confirmed`]. Resuming is
    /// sent at once. `false` while the control is disabled or not drawn.
    pub(crate) fn press_team(&mut self) -> bool {
        if self.writes_blocked() {
            return false;
        }
        if self.team.press_asks() {
            self.wants_team_pause = true;
            return true;
        }
        self.send_team_change(false)
    }

    /// *Pause all Bots* was pressed, for the window to ask about. Taken once.
    pub(crate) fn take_team_pause_ask(&mut self) -> bool {
        std::mem::take(&mut self.wants_team_pause)
    }

    /// The person said yes to *Pause all Bots?*.
    pub(crate) fn pause_team_confirmed(&mut self) -> bool {
        self.send_team_change(true)
    }

    fn send_team_change(&mut self, paused: bool) -> bool {
        if self.writes_blocked() {
            return false;
        }
        let Some(change) = self.team.begin(paused) else {
            return false;
        };
        match &self.link {
            Some(link)
                if link.send(Command::SetTeamPause {
                    change: change.clone(),
                }) =>
            {
                self.team.sent(change)
            }
            _ => self.team.not_sent(),
        }
        true
    }

    /// The control and its line, when there is something to say: while Bots
    /// are listed, and whenever every Bot is paused or a change is on its
    /// way, so a paused team can always be resumed from here.
    fn team_section(&self) -> Option<El> {
        self.team
            .line()
            .map(|line| Self::sentence("Bots team line", TEAM_LINE, t(self.lang, line)))
    }

    // ------------------------------------------- the Archived filter (S14)

    /// Whether the Archived filter is open.
    pub(crate) fn archived_open(&self) -> bool {
        self.archived_open
    }

    /// The archived Bots, as the owner last listed them.
    pub(crate) fn archived(&self) -> &[Bot] {
        &self.archived
    }

    pub(crate) fn archived_load(&self) -> Load {
        self.archived_load
    }

    /// **Open or close the Archived filter.** Opening asks the owner once;
    /// closing keeps nothing on its way.
    pub(crate) fn toggle_archived(&mut self) -> bool {
        self.archived_open = !self.archived_open;
        if self.archived_open {
            self.archived_fresh = false;
        }
        self.unarchive_refused = None;
        true
    }

    /// **The Archive that holds `bot`**, as the Archived filter's entry
    /// names it (`held_by`, `list_lifecycle`): what its Unarchive names,
    /// after a restart too.
    fn archive_source(&self, bot: BotId) -> Option<BotRequestId> {
        self.archived
            .iter()
            .find(|row| row.id == bot)?
            .held_by
            .as_ref()
            .filter(|holder| holder.kind == BotLifecycleKind::Archive)
            .map(|holder| holder.request_id)
    }

    /// Whether `bot`'s row offers *Unarchive*: the owner names its Archive.
    ///
    /// Not while another operation of the Bot is open (`open_operation`):
    /// the owner would refuse it, and that operation is the tab's to follow.
    pub(crate) fn can_unarchive(&self, bot: BotId) -> bool {
        !self.writes_blocked()
            && self.archive_source(bot).is_some()
            && self
                .archived
                .iter()
                .find(|row| row.id == bot)
                .is_some_and(|row| row.open_operation.is_none())
    }

    /// **A Bot tab's own answer says what one of the listed Bots is now** —
    /// renamed, paused or resumed there: its row says so at once, shown or
    /// not, rather than when the roster next lists. A Bot the roster does
    /// not list is left to the list. `true` when a row changed.
    pub(crate) fn know_bot(&mut self, mut bot: RosterBot) -> bool {
        // A settings response carries no list projection. Keep the confirmed
        // preview/counts until the next owner listing supplies new facts.
        if bot.summary.is_none() {
            bot.summary = self.row(bot.id).and_then(|row| row.summary.clone());
        }
        match self.bots.iter_mut().find(|row| row.id == bot.id) {
            Some(row) if *row != bot => {
                *row = bot;
                true
            }
            _ => false,
        }
    }

    /// **A create tab's own answer says where a creation stands** — it
    /// stopped unfinished, it is still being made, or it ended: the
    /// Unfinished group says so at once, shown or not, rather than when the
    /// roster next lists (the second window run: the group appeared only
    /// after the roster was shown again). Another workspace's creation is
    /// not this roster's. `true` when the group changed.
    pub(crate) fn know_creation(&mut self, creation: BotCreation) -> bool {
        if Some(creation.home_workspace) != self.workspace {
            return false;
        }
        let at = self
            .creations
            .iter()
            .position(|row| row.request_id == creation.request_id);
        let unfinished = matches!(
            creation.stage,
            BotCreationStage::Pending | BotCreationStage::Incomplete
        );
        let changed = match (at, unfinished) {
            (Some(at), true) if self.creations[at] != creation => {
                self.creations[at] = creation;
                true
            }
            (None, true) => {
                self.creations.push(creation);
                true
            }
            (Some(at), false) => {
                self.creations.remove(at);
                true
            }
            _ => false,
        };
        if changed {
            self.keep_focus();
        }
        changed
    }

    /// **The creations a Retry or an Abandon from here moved**, by their
    /// request, for the window to tell a create tab holding one: it reads
    /// its creation again rather than go on offering what was done here.
    /// Taken once.
    pub(crate) fn take_creations_moved(&mut self) -> Vec<BotRequestId> {
        std::mem::take(&mut self.creations_moved)
    }

    /// **Another surface of the window changed a Bot's lifecycle**: both
    /// lists are read again on the next shown pass.
    pub(crate) fn owe_lifecycle_refresh(&mut self) {
        self.fresh = false;
        self.archived_fresh = false;
        self.team.owe_refresh();
    }

    fn ask_archived(&mut self) -> bool {
        let (Some(workspace), Some(link)) = (self.workspace, &self.link) else {
            return false;
        };
        let seq = self.archived_seq.wrapping_add(1);
        if !link.send(Command::Lifecycle {
            seq,
            workspace,
            lifecycle: BotLifecycle::Archived,
        }) {
            return false;
        }
        self.archived_seq = seq;
        self.archived_fresh = true;
        self.archived_in_flight = true;
        if self.archived_load == Load::Cold {
            self.archived_load = Load::Loading;
        }
        let mut work = self.work.get();
        work.commands += 1;
        self.work.set(work);
        true
    }

    /// **Unarchive `bot`**: the Restore naming its Archive, at the revision
    /// the Archived filter listed. Nothing is shown as unarchived until the
    /// owner says so. `false` when nothing was sent.
    pub(crate) fn unarchive(&mut self, bot: BotId) -> bool {
        if self.writes_blocked() {
            return false;
        }
        if !self.can_unarchive(bot) {
            return false;
        }
        let (Some(listed), Some(source), Some(link)) = (
            self.archived.iter().find(|row| row.id == bot),
            self.archive_source(bot),
            &self.link,
        ) else {
            return false;
        };
        if self.unarchiving.values().any(|(id, _)| *id == bot) {
            return false;
        }
        let request = BotRequestId::mint();
        let command = BotCommand::Restore {
            request_id: request,
            bot_id: bot,
            expected_revision: listed.revision,
            source_request_id: source,
        };
        let name = listed.config.name.clone();
        if !link.send(Command::Write {
            bot,
            request,
            command: Box::new(command),
        }) {
            self.unarchive_refused = Some(Words::BotsErrUnreachable);
            return true;
        }
        let mut work = self.work.get();
        work.commands += 1;
        self.work.set(work);
        self.unarchive_refused = None;
        self.unarchiving.insert(request, (bot, name));
        true
    }

    /// Whether `bot`'s Unarchive is on its way.
    pub(crate) fn unarchiving(&self, bot: BotId) -> bool {
        self.unarchiving.values().any(|(id, _)| *id == bot)
    }

    /// The Unarchives that finished, for the window to tell the Bot's tabs
    /// and the Trash. Taken once.
    pub(crate) fn take_finished(&mut self) -> Vec<super::lifecycle::Finished> {
        std::mem::take(&mut self.finished)
    }

    /// Fold an Unarchive's answer. `true` when it was one of this roster's.
    fn take_unarchived(
        &mut self,
        request: BotRequestId,
        result: Result<BotResponse, Failure>,
    ) -> bool {
        let Some((bot, name)) = self.unarchiving.remove(&request) else {
            return false;
        };
        match result {
            Ok(BotResponse::Lifecycle { operation })
                if operation.request_id == request
                    && operation.stage == BotLifecycleStage::Completed =>
            {
                // **Out of the Archived filter the moment it answered**, not
                // when the re-list does, so a late second press sends
                // nothing.
                self.archived.retain(|row| row.id != bot);
                self.finished.push(super::lifecycle::Finished {
                    bot,
                    name,
                    home: self.workspace,
                    kind: BotLifecycleKind::Restore,
                    request,
                    reverses: Some(BotLifecycleKind::Archive),
                    chat: None,
                    at_ms: 0,
                    routines: super::routines::control::Restored::of(&operation),
                });
            }
            // The outcome is unknown: never said as not unarchived. The
            // lists read again show which.
            Ok(_) | Err(Failure::Unanswered) => {
                self.unarchive_refused = Some(Words::BotsErrUnreachable);
            }
            // Unarchived already, or the Bot moved since: the re-list says
            // what it is now (`restore_refusal_words`).
            Err(Failure::Refused(code)) => {
                self.unarchive_refused = Some(super::lifecycle::restore_refusal_words(&code));
            }
        }
        // Either way the lists are the owner's to say again.
        self.fresh = false;
        self.archived_fresh = false;
        true
    }

    /// The archived Bot a row asked for, as the window opens it: its tab
    /// reads it and shows it as archived.
    fn archived_row(&self, bot: BotId) -> Option<RosterBot> {
        self.archived
            .iter()
            .find(|row| row.id == bot)
            .cloned()
            .map(RosterBot::from)
    }

    /// **An activity read is owed** — the window saw a Bot conversation's
    /// work start, stop or ask (S10). Sent on the next pass while the
    /// roster is shown, never from a hidden one and never on a timer.
    pub(crate) fn owe_activity(&mut self) {
        self.activity_owed = true;
        self.fresh = false;
    }

    /// Ask for the workspace's activity when it is owed and none is on its
    /// way. `true` when a request went.
    fn ask_activity(&mut self) -> bool {
        if !self.activity_owed || self.activity_in_flight {
            return false;
        }
        let (Some(workspace), Some(link)) = (self.workspace, &self.link) else {
            return false;
        };
        let seq = self.activity_seq.wrapping_add(1);
        if !link.send(Command::Activity { seq, workspace }) {
            return false;
        }
        self.activity_seq = seq;
        self.activity_owed = false;
        self.activity_in_flight = true;
        self.activity_next = None;
        let mut work = self.work.get();
        work.commands += 1;
        self.work.set(work);
        true
    }

    /// The owner's running and Needs-you conversations, as last read.
    pub(crate) fn activity(&self) -> &[BotActivity] {
        &self.activity
    }

    /// Whether the activity read stopped before the end.
    pub(crate) fn activity_truncated(&self) -> bool {
        self.activity_truncated
    }

    /// **The activity read, while it is what is running now** — for the
    /// question before an Archive or a Trash (`bots::stops`), which sends
    /// nothing to find out. Its entries and whether it stopped before the
    /// end, only when it answered for this workspace, nothing was owed or on
    /// its way since (a Bot tab's work moving owes a read), the roster has
    /// been shown throughout, and it is no older than [`ACTIVITY_FRESH`].
    /// `None` otherwise: the window does not know.
    pub(crate) fn activity_now(&self, now: std::time::Instant) -> Option<(&[BotActivity], bool)> {
        let at = self.activity_read_at?;
        let fresh = now.saturating_duration_since(at) <= ACTIVITY_FRESH
            && !self.activity_owed
            && !self.activity_in_flight;
        fresh.then_some((self.activity.as_slice(), self.activity_truncated))
    }

    /// One Bot's running and Needs-you conversations, as the rows' marks.
    pub(crate) fn activity_of(
        &self,
        bot: BotId,
    ) -> std::collections::HashMap<koru_ai_core::ChatId, ChatStatus> {
        self.activity
            .iter()
            .filter(|entry| entry.bot_id == bot)
            .map(|entry| (entry.chat_id, activity_status(entry.state)))
            .collect()
    }

    /// The title an open Bot tab shows for `chat`, when one has listed it.
    pub(crate) fn known_title(&self, chat: koru_ai_core::ChatId) -> Option<&str> {
        self.titles.get(&chat).map(String::as_str)
    }

    /// **The titles open Bot tabs show for their conversations**, so an
    /// activity row says the same words as the conversation's row. `true`
    /// when one moved.
    pub(crate) fn know_titles(
        &mut self,
        titles: impl IntoIterator<Item = (koru_ai_core::ChatId, String)>,
    ) -> bool {
        let mut moved = false;
        for (chat, title) in titles {
            if self.titles.get(&chat) != Some(&title) {
                self.titles.insert(chat, title);
                moved = true;
            }
        }
        moved
    }

    /// Ask the service again, when there is a workspace to ask about and a
    /// link to ask through. A full queue leaves it unasked, to ask on a later
    /// pass. `true` when a request went.
    fn refresh(&mut self) -> bool {
        if self.in_flight {
            return false;
        }
        let (Some(workspace), Some(link)) = (self.workspace, &self.link) else {
            return false;
        };
        let seq = self.seq.wrapping_add(1);
        if !link.send(Command::List { seq, workspace }) {
            return false;
        }
        self.seq = seq;
        self.fresh = true;
        self.in_flight = true;
        self.creations_in_flight = true;
        let mut work = self.work.get();
        work.commands += 1;
        self.work.set(work);
        // A refresh over rows already shown does not blank them: they stay
        // until the answer replaces them, and an unanswered service keeps
        // saying so until one does.
        if self.load == Load::Cold {
            self.load = Load::Loading;
        }
        true
    }

    /// Fold in what the link answered. **The only place an answer is
    /// accepted**, and only the latest request's for this workspace: an
    /// older reply can never replace newer state. **In the order the link
    /// answered** — it is one thread, first in first out — so a listing
    /// sent before an Unarchive is never folded after the Unarchive's answer.
    fn poll(&mut self) -> bool {
        let Some(link) = &self.link else {
            return false;
        };
        let answers = link.drain();
        let mut changed = false;
        for answer in answers {
            // The roster asks for lists, for activity, for its Archived
            // filter and its Unarchives; any other answer is not its.
            match answer {
                Answer::Listed {
                    seq,
                    workspace,
                    result,
                } => {
                    if seq != self.seq || Some(workspace) != self.workspace {
                        continue;
                    }
                    self.in_flight = false;
                    self.take(result);
                    changed = true;
                }
                Answer::Activity {
                    seq,
                    workspace,
                    result,
                } => changed |= self.take_activity(seq, workspace, result),
                Answer::TeamPause {
                    seq,
                    change,
                    result,
                } => {
                    changed |= match change {
                        Some(request) => self.team.changed(request, result),
                        None => self.team.read(seq, result),
                    };
                }
                Answer::Lifecycle {
                    seq,
                    workspace,
                    lifecycle: BotLifecycle::Archived,
                    result,
                } => {
                    if seq != self.archived_seq || Some(workspace) != self.workspace {
                        continue;
                    }
                    self.archived_in_flight = false;
                    match result {
                        Ok(bots) => {
                            self.archived = bots;
                            self.archived_load = Load::Ready;
                        }
                        // What was listed stays; the sentence says it may be
                        // old.
                        Err(f) if f.update_required() => self.archived_load = Load::UpdateRequired,
                        Err(_) => self.archived_load = Load::Unavailable,
                    }
                    changed = true;
                }
                Answer::Wrote {
                    request, result, ..
                } => {
                    changed |= if self.unarchiving.contains_key(&request) {
                        self.take_unarchived(request, result)
                    } else {
                        self.take_creation(request, result)
                    };
                }
                Answer::Creations {
                    seq,
                    workspace,
                    result,
                } => {
                    if seq != self.seq || Some(workspace) != self.workspace {
                        continue;
                    }
                    self.take_creations(seq, result);
                    changed = true;
                }
                Answer::BulkRoutines { seq, result } => {
                    if seq != self.multi_routines.seq {
                        continue;
                    }
                    self.multi_routines.loading = false;
                    self.multi_routines.counts.clear();
                    if let Ok(counts) = result {
                        self.multi_routines.counts.extend(counts);
                    }
                    self.multi_routines.updated = true;
                    changed = true;
                }
                Answer::BotsRoutinesToggled {
                    seq,
                    bots,
                    enabled,
                    updated,
                    failed,
                    counts,
                } => {
                    if seq != self.multi_routines.toggle_seq {
                        continue;
                    }
                    self.multi_routines.toggling = false;
                    for (bot, count) in counts {
                        self.multi_routines.counts.insert(bot, count);
                    }
                    self.multi_routines.updated = true;
                    self.multi_routines.result = Some(BulkRoutineResult {
                        bots,
                        enabled,
                        updated,
                        failed,
                    });
                    changed = true;
                }
                Answer::PodRoutines {
                    seq,
                    rows,
                    had_errors,
                } => {
                    if seq != self.pod_routines.seq {
                        continue;
                    }
                    self.pod_routines.loading = false;
                    let requested: std::collections::HashSet<BotId> =
                        self.pod_routines.for_bots.iter().copied().collect();
                    self.pod_routines
                        .by_bot
                        .retain(|id, _| requested.contains(id));
                    for (bot_id, entries) in rows {
                        if requested.contains(&bot_id) {
                            self.pod_routines.by_bot.insert(bot_id, entries);
                        }
                    }
                    self.pod_routines.retry_at = had_errors
                        .then(|| std::time::Instant::now() + std::time::Duration::from_secs(10));
                    self.pod_routines.rev = self.pod_routines.rev.wrapping_add(1);
                    changed = true;
                }
                _ => {}
            }
        }
        if changed {
            self.keep_focus();
        }
        changed
    }

    fn take_creations(
        &mut self,
        seq: u64,
        result: Result<super::link::Listing<BotCreation>, Failure>,
    ) {
        self.creations_in_flight = false;
        // **What was abandoned here was said once**: a listing
        // asked after it lists the workspace without it, and the
        // note goes with it.
        if seq != self.abandoned_at {
            self.abandoned = None;
        }
        // A failed read keeps what was listed.
        if let Ok(listed) = result {
            self.creations_more = listed.more;
            self.creations = listed
                .items
                .into_iter()
                .filter(|creation| {
                    matches!(
                        creation.stage,
                        BotCreationStage::Pending | BotCreationStage::Incomplete
                    )
                })
                .collect();
        }
        self.schedule_creations();
    }

    /// **The keyboard stays in the roster** when what it was on leaves — a
    /// Bot no longer listed, a Retry that is acting, an Unarchive done: on
    /// the first control there is, or nowhere when there is none.
    fn keep_focus(&mut self) {
        if let Some(focus) = self.focus {
            let stops = self.keyboard_stops();
            if !stops.contains(&focus) {
                self.focus = stops.first().copied();
            }
        }
    }

    fn take(&mut self, result: Result<Vec<Bot>, Failure>) {
        match result {
            Ok(bots) => {
                self.cancel_drag();
                self.bots = bots.into_iter().map(RosterBot::from).collect();
                self.apply_order();
                self.load = Load::Ready;
                // A listing is the roster's own command: its activity is read
                // after it, once.
                self.activity_owed = true;
                // Kept by id; a Bot the answer no longer lists lets go.
                let selected = self.selected.filter(|id| self.has(*id));
                let hover = self.hover.filter(|id| self.has(*id));
                self.selected = selected;
                self.hover = hover;
                self.prune_multi_selection();
                if let Some(bot) = self.reveal_pending.take() {
                    let _ = self.reveal(bot);
                }
                self.list_next = None;
                self.list_backoff = LIST_FIRST;
                self.vouching.reset();
            }
            // What was shown stays; the line over it says why it may be old.
            // Asked again on the bounded clock while shown when asking
            // again may help — never for a refusal that would only repeat.
            Err(failure) => {
                let now = std::time::Instant::now();
                let again = match self.vouching.read_failed(&failure, now) {
                    Reread::Again => {
                        self.load = Load::Unavailable;
                        true
                    }
                    // Koru AI answered: the window is not vouched for yet.
                    // Still loading, not *isn't answering*; rows shown stay.
                    Reread::Unvouched => {
                        if self.load != Load::Ready {
                            self.load = Load::Loading;
                        }
                        true
                    }
                    Reread::Denied => {
                        self.load = Load::Denied;
                        false
                    }
                    Reread::Final => {
                        self.load = if failure.update_required() {
                            Load::UpdateRequired
                        } else {
                            Load::Unavailable
                        };
                        false
                    }
                };
                if again {
                    let wait = self.list_backoff.max(LIST_FIRST);
                    self.list_next = Some(now.checked_add(wait).unwrap_or(now));
                    self.list_backoff = (wait * 2).min(LIST_MAX);
                }
            }
        }
    }

    /// Fold an activity answer: only the latest read's, for this workspace.
    /// A failed read keeps what was shown. `true` when it was this roster's.
    pub(crate) fn take_activity(
        &mut self,
        seq: u64,
        workspace: WorkspaceId,
        result: Result<BotActivityPage, Failure>,
    ) -> bool {
        if seq != self.activity_seq || Some(workspace) != self.workspace {
            return false;
        }
        self.activity_in_flight = false;
        let now = std::time::Instant::now();
        match result {
            Ok(page) => {
                self.activity = page.entries;
                self.activity_truncated = page.truncated;
                self.activity_read_at = Some(now);
            }
            // What was shown stays on the rows, but it is not what the
            // window knows is running now.
            Err(_) => self.activity_read_at = None,
        }
        self.activity_next = (self.shown
            && self
                .activity
                .iter()
                .any(|entry| entry.state == BotActivityState::Running))
        .then(|| now + ACTIVITY_RUNNING_POLL);
        true
    }

    /// The activity as a read answered `at`, the roster shown: a test
    /// standing in for `ListActivity`'s answer at a time of its choosing.
    #[cfg(test)]
    pub(crate) fn activity_read_for_test(
        &mut self,
        entries: Vec<BotActivity>,
        truncated: bool,
        at: std::time::Instant,
    ) {
        self.shown = true;
        self.activity = entries;
        self.activity_truncated = truncated;
        self.activity_owed = false;
        self.activity_in_flight = false;
        self.activity_read_at = Some(at);
    }

    fn has(&self, id: BotId) -> bool {
        self.row(id).is_some()
    }

    /// When the shown roster next wants a bounded activity re-read while a Bot
    /// is reported `Running` (`None` whenever hidden or nothing runs).
    pub(crate) fn activity_deadline(&self) -> Option<std::time::Instant> {
        if self.suspended {
            return None;
        }
        if self.shown {
            return self.collect_at.or(self.activity_next);
        }
        // Needed and not shown: the listing's own collection, nothing else.
        self.needed.then_some(self.collect_at).flatten()
    }

    /// Whether an answer is owed — the one reason the window keeps a wake
    /// clock for the roster.
    pub(crate) fn awaiting(&self) -> bool {
        // Needed and not shown, only the listing can be owed.
        if !self.shown {
            return self.needed && !self.suspended && (self.in_flight || self.list_next.is_some());
        }
        self.shown
            && (self.room_pending()
                || self.inbox.pending_change.is_some()
                || self.in_flight
                || self.activity_in_flight
                || self.archived_in_flight
                || self.creations_in_flight
                || self.creations_next.is_some()
                || self.list_next.is_some()
                || !self.unarchiving.is_empty()
                || !self.creations_acting.is_empty()
                || self.team.awaiting())
    }

    /// The Bot a row, a key or an accessibility action asked for, taken
    /// once, with what its tab needs: the window opens or focuses it. An
    /// archived row opens too: its conversations stay readable.
    pub(crate) fn take_wants_open(&mut self) -> Option<RosterBot> {
        let bot = self.wants_open.take()?;
        self.row(bot).cloned().or_else(|| self.archived_row(bot))
    }

    /// Ask for an archived Bot's tab — its row's press.
    pub(crate) fn ask_open_archived(&mut self, bot: BotId) -> bool {
        if !self.archived.iter().any(|row| row.id == bot) {
            return false;
        }
        self.selected = Some(bot);
        self.wants_open = Some(bot);
        true
    }

    /// **The Bot whose main conversation is `chat`**, as far as this roster
    /// knows — the one association the window has before the engine labels
    /// a chat with its Bot. `None` is *not known*, never *not a Bot's*.
    pub(crate) fn bot_for_chat(&self, chat: koru_ai_core::ChatId) -> Option<&RosterBot> {
        self.rows().find(|bot| bot.main_chat == chat)
    }

    /// Ask for `bot`: it takes the card and is recorded for the host.
    pub(crate) fn ask_open(&mut self, bot: BotId) -> bool {
        if !self.has(bot) {
            return false;
        }
        self.selected = Some(bot);
        self.wants_open = Some(bot);
        true
    }

    // ---------------------------------------------------------- keyboard

    pub(crate) fn has_keyboard(&self) -> bool {
        self.focus.is_some()
    }

    /// **What the arrow keys walk, in the order the roster draws it**: the
    /// Bot rows, each followed by its running and Needs-you sub-rows; the
    /// Unfinished group's
    /// *Open role page* and each row's Retry and Abandon; the Archived
    /// toggle; and while it is open each archived row and its Unarchive.
    /// Exactly the controls drawn now, so the keyboard never lands on one
    /// that is not there.
    pub(crate) fn keyboard_stops(&self) -> Vec<Key> {
        if self.lane_expanded() {
            return self.thread_keys();
        }
        // Each Bot row, then its running and Needs-you sub-rows under it,
        // as `bot_row` draws them: the pointer and an assistive technology
        // press those too.
        let mut stops: Vec<Key> = Vec::new();
        if !self.inbox.rail.get() && self.multi_selection.len() >= 2 {
            if self.can_start_room_with(&self.multi_selection) {
                stops.push(MULTI_BAR_ROOM);
            }
            stops.push(MULTI_BAR_MORE);
            stops.push(MULTI_BAR_CLEAR);
        }
        self.chat_stops(&mut stops);
        if self.inbox.rail.get() || self.is_filtered() {
            return stops;
        }
        if self.shows_empty_state() && !self.writes_blocked() {
            stops.push(CREATE);
        }
        if self
            .abandoned
            .as_ref()
            .and_then(|abandoned| abandoned.left_behind.as_ref())
            .is_some_and(|left| left.role_page.is_some())
        {
            stops.push(OPEN_LEFT_PAGE);
        }
        for creation in &self.creations {
            if self.creations_acting.contains(&creation.request_id) {
                continue;
            }
            if creation.retryable {
                stops.push(creation_retry_key(creation.request_id));
            }
            stops.push(creation_abandon_key(creation.request_id));
        }
        if self.archived_open {
            for bot in &self.archived {
                stops.push(archived_key(bot.id));
                stops.push(more_key(bot.id));
                if !self.unarchiving(bot.id) && self.can_unarchive(bot.id) {
                    stops.push(unarchive_key(bot.id));
                }
            }
        }
        stops
    }

    /// **Focus enters on open**: on the Bot last asked for when the list
    /// holds it, else the first control there is. `false` with none.
    pub(crate) fn focus_first(&mut self) -> bool {
        let landing = self
            .selected
            .filter(|id| self.row(*id).is_some_and(|b| self.visible_bot(b)))
            .map(row_key)
            .or_else(|| {
                // The first Bot or list control; the team
                // control only when it is all there is. It is one Up away.
                let stops = self.keyboard_stops();
                stops
                    .iter()
                    .find(|stop| **stop != TEAM_CONTROL)
                    .or(stops.first())
                    .copied()
            });
        self.focus = landing;
        self.reveal_owed = landing.is_some();
        landing.is_some()
    }

    /// **Show `bot`'s row**, selected and with the keyboard on it: what
    /// `Ctrl+Shift+E` in a Bot tab means. A list that does not hold it yet
    /// remembers it and lands there when it arrives; `false` until then.
    pub(crate) fn reveal(&mut self, bot: BotId) -> bool {
        if !self.has(bot) {
            self.reveal_pending = Some(bot);
            return false;
        }
        self.reveal_pending = None;
        if self.row(bot).is_some_and(|b| !self.visible_bot(b)) {
            self.inbox.input = None;
            self.inbox.filters = Default::default();
        }
        self.selected = Some(bot);
        self.focus = Some(row_key(bot));
        self.reveal_owed = true;
        true
    }

    /// Put the keyboard on `bot`'s row.
    pub(crate) fn set_focus(&mut self, bot: BotId) -> bool {
        if !self.has(bot) {
            return false;
        }
        self.focus = Some(row_key(bot));
        self.reveal_owed = true;
        true
    }

    /// Give the keyboard back. `true` when the roster had it.
    pub(crate) fn clear_focus(&mut self) -> bool {
        self.focus.take().is_some()
    }

    /// A key while the roster holds the keyboard. `false` for a key it does
    /// not claim, which falls through. **Up and Down walk every control the
    /// roster draws** ([`Self::keyboard_stops`]); Enter does what a press of
    /// the focused control does, through the same functions the pointer and
    /// an assistive technology use.
    pub(crate) fn key(&mut self, press: Press) -> bool {
        if press == Press::Escape && self.escape_thread() {
            return true;
        }
        if press == Press::Escape && self.inbox.input.is_some() {
            return self.press_chat(inbox::SEARCH);
        }
        if press == Press::Escape && self.cancel_drag() {
            return true;
        }
        if press == Press::Escape && self.clear_multi_selection() {
            return true;
        }
        let Some(focus) = self.focus else {
            return false;
        };
        let stops = self.keyboard_stops();
        let Some(index) = stops.iter().position(|stop| *stop == focus) else {
            // What it was on left: land on the first control there is.
            self.focus = stops.first().copied();
            self.reveal_owed = self.focus.is_some();
            return true;
        };
        let last = stops.len().saturating_sub(1);
        let to = match press {
            Press::Up => index.saturating_sub(1),
            Press::Down => (index + 1).min(last),
            Press::Home => 0,
            Press::End => last,
            Press::Open => return self.press_key(focus),
            Press::Escape => {
                self.focus = None;
                return true;
            }
        };
        self.focus = Some(stops[to]);
        self.reveal_owed = true;
        true
    }

    /// **Enter on a control**: a Bot row opens its tab; the Unfinished and
    /// Archived controls go to their own press functions.
    pub(crate) fn press_key(&mut self, key: Key) -> bool {
        if self.lane_expanded() && !key.part.starts_with("thread-") {
            return false;
        }
        if key == MULTI_BAR_ROOM && self.multi_selection.len() >= 2 {
            let bots = self.multi_selection.clone();
            return self.begin_room_with(&bots);
        }
        if key == MULTI_BAR_MORE && self.multi_selection.len() >= 2 {
            self.navigation.multi_menu = Some((self.multi_selection.clone(), None));
            return true;
        }
        if key == MULTI_BAR_CLEAR {
            return self.clear_multi_selection();
        }
        if self.press_chat(key) {
            return true;
        }
        if self.is_filtered()
            && matches!(key.part, ROW_PART | "bot-more")
            && !self.keyboard_stops().contains(&key)
        {
            return false;
        }
        if key == ALL_THREADS && self.waiting_count().is_some() {
            self.wants_queue = true;
            return true;
        }
        if let Some(bot) = self
            .bots
            .iter()
            .map(|bot| bot.id)
            .chain(self.archived.iter().map(|bot| bot.id))
            .find(|bot| more_key(*bot) == key)
        {
            self.navigation.menu = Some((Some(bot), None));
            return true;
        }
        if allowance_strip::AllowanceState::owns_key(key) {
            if self.allowance.press(key, &self.bots) {
                *self.cached_frame.borrow_mut() = None;
                return true;
            }
            return false;
        }
        if key == TEAM_CONTROL {
            return self.press_team();
        }
        if key.part == ROW_PART
            && let koru_draw::el::Object::Model(id) = key.object
        {
            let bot = self
                .rows()
                .map(|bot| bot.id)
                .find(|bot| bot.as_uuid().as_u128() == id);
            if let Some(bot) = bot {
                return self.ask_open(bot);
            }
        }
        let pressed =
            if key == ARCHIVED_TOGGLE || key.part == ARCHIVED_PART || key.part == UNARCHIVE_PART {
                self.press_archived(key)
            } else {
                self.press_unfinished(key)
            };
        if pressed {
            self.keep_focus();
        }
        pressed
    }

    // --------------------------------------------------------- multi-select

    pub(crate) fn multi_selected(&self) -> &[BotId] {
        &self.multi_selection
    }

    pub(crate) fn clear_multi_selection(&mut self) -> bool {
        if self.multi_selection.is_empty() {
            return false;
        }
        self.multi_selection.clear();
        self.navigation.multi_menu = None;
        self.multi_routines.for_bots.clear();
        self.multi_routines.counts.clear();
        self.multi_routines.loading = false;
        self.keep_focus();
        true
    }

    pub(crate) fn toggle_multi_selected(&mut self, bot: BotId) -> bool {
        let Some(row) = self.row(bot) else {
            return false;
        };
        if row.archived || !self.visible_bot(row) {
            return false;
        }
        if self.multi_selection.is_empty() {
            if let Some(current) = self.selected
                && current != bot
                && self
                    .row(current)
                    .is_some_and(|r| !r.archived && self.visible_bot(r))
            {
                self.multi_selection.push(current);
            }
            self.multi_selection.push(bot);
        } else if let Some(pos) = self.multi_selection.iter().position(|id| *id == bot) {
            self.multi_selection.remove(pos);
        } else {
            self.multi_selection.push(bot);
        }
        self.cancel_drag();
        self.focus = Some(row_key(bot));
        self.reveal_owed = true;
        self.sync_multi_routines();
        true
    }

    fn prune_multi_selection(&mut self) {
        if self.multi_selection.is_empty() {
            return;
        }
        let before = self.multi_selection.len();
        self.multi_selection
            .retain(|id| self.bots.iter().any(|b| b.id == *id && !b.archived));
        if self.multi_selection.len() != before {
            self.sync_multi_routines();
        }
    }

    fn sync_multi_routines(&mut self) {
        if self.multi_selection.len() < 2 {
            self.multi_routines.for_bots.clear();
            self.multi_routines.counts.clear();
            self.multi_routines.loading = false;
            return;
        }
        if self.multi_routines.for_bots == self.multi_selection {
            return;
        }
        self.multi_routines.for_bots = self.multi_selection.clone();
        self.multi_routines.counts.clear();
        let Some(link) = &self.link else {
            self.multi_routines.loading = false;
            return;
        };
        self.multi_routines.seq = self.multi_routines.seq.wrapping_add(1);
        let seq = self.multi_routines.seq;
        self.multi_routines.loading = link.send(Command::ReadBulkRoutines {
            seq,
            bots: self.multi_selection.clone(),
        });
    }

    /// Aggregate active and paused routine counts across `bots`, when read.
    pub(crate) fn multi_routine_counts(
        &self,
        bots: &[BotId],
    ) -> Option<super::link::BotRoutineCounts> {
        if bots.is_empty() || self.multi_routines.loading {
            return None;
        }
        let mut total = super::link::BotRoutineCounts::default();
        let mut matched = false;
        for id in bots {
            if let Some(c) = self.multi_routines.counts.get(id) {
                total.active += c.active;
                total.paused += c.paused;
                matched = true;
            }
        }
        matched.then_some(total)
    }

    pub(crate) fn multi_routines_toggling(&self) -> bool {
        self.multi_routines.toggling
    }

    pub(crate) fn set_selected_routines_enabled(&mut self, bots: &[BotId], enabled: bool) -> bool {
        if self.writes_blocked() || self.multi_routines.toggling || bots.is_empty() {
            return false;
        }
        let active_bots: Vec<BotId> = bots
            .iter()
            .copied()
            .filter(|id| self.row(*id).is_some_and(|r| !r.archived))
            .collect();
        if active_bots.is_empty() {
            return false;
        }
        let Some(link) = &self.link else {
            return false;
        };
        self.multi_routines.toggle_seq = self.multi_routines.toggle_seq.wrapping_add(1);
        let seq = self.multi_routines.toggle_seq;
        if link.send(Command::SetBotsRoutinesEnabled {
            seq,
            bots: active_bots,
            enabled,
        }) {
            self.multi_routines.toggling = true;
            true
        } else {
            false
        }
    }

    pub(crate) fn take_bulk_routine_result(&mut self) -> Option<BulkRoutineResult> {
        self.multi_routines.result.take()
    }

    pub(crate) fn take_multi_routines_updated(&mut self) -> bool {
        std::mem::take(&mut self.multi_routines.updated)
    }

    #[cfg(test)]
    pub(crate) fn set_multi_routine_counts_for_test(
        &mut self,
        counts: Vec<(BotId, super::link::BotRoutineCounts)>,
    ) {
        self.multi_routines.loading = false;
        self.multi_routines.for_bots = counts.iter().map(|(id, _)| *id).collect();
        self.multi_routines.counts = counts.into_iter().collect();
    }

    // --------------------------------------------------------- cloud pods

    pub(crate) fn set_cloud_pods_indicator(&mut self, indicator: CloudPodsIndicator) -> bool {
        if self.cloud_pods == indicator {
            return false;
        }
        self.cloud_pods = indicator;
        true
    }

    pub(crate) fn cloud_pods_indicator(&self) -> &CloudPodsIndicator {
        &self.cloud_pods
    }

    pub(crate) fn take_cloud_pods(&mut self) -> bool {
        std::mem::take(&mut self.inbox.wants_cloud_pods)
    }

    pub(crate) fn set_bot_cloud_statuses(
        &mut self,
        statuses: std::collections::HashMap<BotId, BotCloudStatus>,
    ) -> bool {
        if self.bot_cloud_statuses == statuses {
            return false;
        }
        self.bot_cloud_statuses = statuses;
        true
    }

    pub(crate) fn bot_cloud_status(&self, bot: BotId) -> Option<&BotCloudStatus> {
        self.bot_cloud_statuses.get(&bot)
    }

    pub(crate) fn is_bot_working(&self, bot: BotId) -> bool {
        self.activity
            .iter()
            .any(|e| e.bot_id == bot && e.state == BotActivityState::Running)
            || self.face_state.borrow().working.contains(&bot)
    }

    pub(crate) fn request_pod_routines(&mut self, bots: &[BotId]) {
        let mut sorted: Vec<BotId> = bots.to_vec();
        sorted.sort_by_key(|id| id.as_uuid());
        sorted.dedup();
        if sorted.is_empty() {
            self.pod_routines.for_bots.clear();
            self.pod_routines.retry_at = None;
            if !self.pod_routines.by_bot.is_empty() {
                self.pod_routines.by_bot.clear();
                self.pod_routines.rev = self.pod_routines.rev.wrapping_add(1);
            }
            self.pod_routines.loading = false;
            return;
        }
        let retry_due = self
            .pod_routines
            .retry_at
            .is_some_and(|at| std::time::Instant::now() >= at);
        if self.pod_routines.for_bots == sorted && !retry_due {
            return;
        }
        // Never lock `for_bots` until the command actually leaves over a live link.
        let Some(link) = &self.link else {
            self.pod_routines.loading = false;
            return;
        };
        self.pod_routines.seq = self.pod_routines.seq.wrapping_add(1);
        let seq = self.pod_routines.seq;
        if link.send(Command::ReadPodRoutines {
            seq,
            bots: sorted.clone(),
        }) {
            self.pod_routines.for_bots = sorted;
            self.pod_routines.retry_at = None;
            self.pod_routines.loading = true;
        } else {
            self.pod_routines.loading = false;
        }
    }

    pub(crate) fn invalidate_pod_routines(&mut self) {
        self.pod_routines.for_bots.clear();
        self.pod_routines.retry_at = None;
    }

    pub(crate) fn pod_routines_loading(&self) -> bool {
        self.pod_routines.loading
    }

    pub(crate) fn pod_routines_needs_request(
        &self,
        bots: &[BotId],
        now: std::time::Instant,
    ) -> bool {
        if bots.is_empty() {
            return !self.pod_routines.for_bots.is_empty() || !self.pod_routines.by_bot.is_empty();
        }
        if self.pod_routines.retry_at.is_some_and(|at| now >= at) {
            return true;
        }
        let mut sorted: Vec<BotId> = bots.to_vec();
        sorted.sort_by_key(|id| id.as_uuid());
        sorted.dedup();
        self.pod_routines.for_bots != sorted
    }

    pub(crate) fn pod_routines_revision(&self) -> u64 {
        self.pod_routines.rev
    }

    pub(crate) fn pod_routines_map(
        &self,
    ) -> &std::collections::HashMap<BotId, Vec<super::link::PodRoutineRecord>> {
        &self.pod_routines.by_bot
    }

    #[cfg(all(test, windows, feature = "cloud-bot-preview"))]
    pub(crate) fn set_pod_routines_for_test(
        &mut self,
        rows: Vec<(BotId, Vec<super::link::PodRoutineRecord>)>,
    ) {
        self.pod_routines.loading = false;
        self.pod_routines.by_bot.clear();
        let mut bots = Vec::new();
        for (bot_id, entries) in rows {
            bots.push(bot_id);
            self.pod_routines.by_bot.insert(bot_id, entries);
        }
        bots.sort_by_key(|id| id.as_uuid());
        bots.dedup();
        self.pod_routines.for_bots = bots;
        self.pod_routines.rev = self.pod_routines.rev.wrapping_add(1);
    }

    // ----------------------------------------------------------- pointer

    /// A press in the roster's band. Always the roster's: a press on its
    /// background must not fall through to the view beside the column.
    pub(crate) fn mouse_down(&mut self, area: Rect, top: f32, x: f32, y: f32) -> bool {
        self.mouse_down_with(area, top, x, y, false)
    }

    pub(crate) fn mouse_down_with(
        &mut self,
        area: Rect,
        top: f32,
        x: f32,
        y: f32,
        ctrl: bool,
    ) -> bool {
        let hit = self.with_input_frame(area, top, |_, frame| frame.hit_at(x, y));
        if matches!(hit, Some(MULTI_BAR_ROOM | MULTI_BAR_MORE | MULTI_BAR_CLEAR)) {
            if hit == Some(MULTI_BAR_MORE) && self.multi_selection.len() >= 2 {
                let at = self
                    .with_input_frame(area, top, |_, frame| {
                        frame
                            .node(MULTI_BAR_MORE)
                            .map(|n| (n.rect.x, n.rect.y + n.rect.h))
                    })
                    .unwrap_or((x, y));
                self.navigation.multi_menu = Some((self.multi_selection.clone(), Some(at)));
                return true;
            }
            if let Some(key) = hit {
                return self.press_key(key);
            }
        }
        if ctrl {
            if !self.lane_expanded()
                && let Some(key) = hit
                && key.part == ROW_PART
                && let koru_draw::el::Object::Model(raw) = key.object
                && let Some(bot) = self
                    .bots
                    .iter()
                    .map(|b| b.id)
                    .find(|id| id.as_uuid().as_u128() == raw)
            {
                self.toggle_multi_selected(bot);
            }
            return true;
        }
        if let Some(bot) = self
            .bots
            .iter()
            .map(|bot| bot.id)
            .find(|bot| Some(more_key(*bot)) == hit)
            && self.multi_selection.len() >= 2
            && self.multi_selection.contains(&bot)
        {
            self.navigation.multi_menu = Some((self.multi_selection.clone(), Some((x, y))));
            return true;
        }
        let unfinished = self.unfinished_at(area, top, x, y);
        let archived = self.archived_at(area, top, x, y);
        let clicked_bot = self.bot_at(area, top, x, y);
        self.clear_multi_selection();
        if let Some(key) = hit
            && self.press_inactive_thread_control(key)
        {
            return true;
        }
        if let Some(key) = hit.filter(|k| k.part.starts_with("thread-")) {
            if let Some(rect) = self.with_input_frame(area, top, |_, f| f.node(key).map(|n| n.rect))
                && self.press_thread(key)
            {
                self.thread_click(key, rect, x, y);
                if let Some(bot) = self.thread_control_owner(key) {
                    self.focus = Some(row_key(bot));
                }
            }
            return true;
        }
        if self.lane_expanded() {
            return true;
        }
        if let Some(key) = hit
            && let koru_draw::el::Object::Model(raw) = key.object
        {
            let id = uuid::Uuid::from_u128(raw);
            if key.part == "room-more" {
                return self.room_menu(inbox::room_key(id), (x, y));
            }
            if key.part == inbox::ROOM_PART {
                let pin = pins::Pin::Room(koru_ai_core::ChatId::from_uuid(id));
                if self.pins().contains(&pin) {
                    self.start_pin_drag(pin, x, y);
                    return true;
                }
            }
        }
        if let Some(key) = hit
            && self.press_chat(key)
        {
            if key == inbox::FIELD
                && let Some(input) = &self.inbox.input
            {
                let rect = self.with_input_frame(area, top, |_, f| f.node(key).map(|n| n.rect));
                if let Some(r) = rect {
                    crate::input_engine::with(|e| input.borrow_mut().click(e, r, x, y));
                }
            }
            return true;
        }
        if hit == Some(ALL_THREADS) {
            return self.press_key(ALL_THREADS);
        }
        if let Some(bot) = self
            .bots
            .iter()
            .map(|bot| bot.id)
            .chain(self.archived.iter().map(|bot| bot.id))
            .find(|bot| Some(more_key(*bot)) == hit)
        {
            self.navigation.menu = Some((Some(bot), Some((x, y))));
            return true;
        }
        if let Some(key) = hit
            && allowance_strip::AllowanceState::owns_key(key)
        {
            if self.allowance.press(key, &self.bots) {
                *self.cached_frame.borrow_mut() = None;
            }
            return true;
        }
        if hit == Some(TEAM_CONTROL) {
            self.press_team();
            return true;
        }

        if let Some(key) = unfinished {
            self.press_unfinished(key);
            return true;
        }
        if let Some(key) = archived {
            self.press_archived(key);
            return true;
        }
        if let Some(bot) = clicked_bot {
            self.begin_drag(bot, area, top, x, y);
        }
        true
    }

    /// The Archived filter's control under a point: its toggle, an archived
    /// row, or a row's *Unarchive*.
    fn archived_at(&self, area: Rect, top: f32, x: f32, y: f32) -> Option<Key> {
        let key = self.with_input_frame(area, top, |_, frame| frame.hit_at(x, y))?;
        (key == ARCHIVED_TOGGLE
            || key.part == ARCHIVED_PART
            || key.part == UNARCHIVE_PART
            || self.archived.iter().any(|bot| more_key(bot.id) == key))
        .then_some(key)
    }

    /// **Do what an Archived filter control asks** — the pointer's press and
    /// an assistive technology's click alike. `true` when it was one.
    pub(crate) fn press_archived(&mut self, key: Key) -> bool {
        if key == ARCHIVED_TOGGLE {
            return self.toggle_archived();
        }
        let koru_draw::el::Object::Model(id) = key.object else {
            return false;
        };
        let Some(bot) = self
            .archived
            .iter()
            .map(|row| row.id)
            .find(|bot| bot.as_uuid().as_u128() == id)
        else {
            return false;
        };
        if key.part == UNARCHIVE_PART {
            return self.unarchive(bot);
        }
        self.ask_open_archived(bot)
    }

    /// The pointer moved. `true` when the row under it changed.
    pub(crate) fn mouse_move(&mut self, area: Rect, top: f32, x: f32, y: f32) -> bool {
        if self.navigation.drag.is_some() {
            return self.move_drag(area, top, x, y);
        }
        let archived = self
            .unfinished_at(area, top, x, y)
            .or_else(|| self.archived_at(area, top, x, y))
            .or_else(|| {
                self.with_input_frame(area, top, |_, f| f.hit_at(x, y))
                    .filter(|k| {
                        inbox::PARTS.contains(k)
                            || k.part == inbox::ROOM_PART
                            || k.part == "room-more"
                            || *k == ALL_THREADS
                            || k.part.starts_with("thread-")
                    })
            });
        let hover = if let Some(key) = archived {
            self.thread_control_owner(key)
        } else {
            self.bot_at(area, top, x, y)
        };
        let lit = std::mem::replace(&mut self.hover_archived, archived) != archived;
        std::mem::replace(&mut self.hover, hover) != hover || lit
    }

    pub(crate) fn clear_hover(&mut self) -> bool {
        let archived = self.hover_archived.take().is_some();
        self.hover.take().is_some() || archived
    }

    /// The list's offset, as the last layout clamped it: what the published
    /// rows' clipped bounds move with.
    pub(crate) fn scroll_offset(&self) -> f32 {
        self.scroll
    }

    pub(crate) fn scroll_by(&mut self, dy: f32) {
        // Clamped at the next layout, which knows the content's extent.
        self.scroll = (self.scroll - dy).max(0.0);
    }

    fn bot_at(&self, area: Rect, top: f32, x: f32, y: f32) -> Option<BotId> {
        if self.bots.is_empty() {
            return None;
        }
        let key = self.with_input_frame(area, top, |_, frame| frame.hit_at(x, y))?;
        self.thread_control_owner(key).or_else(|| {
            self.rows()
                .map(|bot| bot.id)
                .find(|bot| row_key(*bot) == key || more_key(*bot) == key)
        })
    }

    // ------------------------------------------------------------ frame

    /// The band the roster owns: the column below its heading.
    pub(crate) fn band(area: Rect, top: f32) -> Rect {
        Rect::new(area.x, top, area.w, (area.y + area.h - top).max(0.0))
    }

    /// The line over the list, when there is one to say — what the roster
    /// draws and what it publishes, from this one place.
    pub(crate) fn notice(&self) -> Option<Words> {
        match self.problem {
            Some(Problem::Older) => return Some(Words::BotsQueueRestart),
            Some(Problem::Offline) => return Some(Words::BotsQueueOffline),
            _ => {}
        }
        match self.load {
            Load::Loading => Some(Words::BotsLoading),
            Load::Unavailable => Some(Words::BotsUnavailable),
            Load::Denied => Some(Words::BotsNoAccess),
            Load::UpdateRequired => Some(Words::BotsUpdateRequired),
            Load::Cold | Load::Ready => self.inbox.change_error,
        }
    }

    /// A row's accessible name: the Bot's name, and that it is paused.
    pub(crate) fn accessible_name(&self, bot: &RosterBot) -> String {
        let name = if bot.paused {
            koru_i18n::fill(t(self.lang, Words::BotsRowPaused), &[bot.name.as_str()])
        } else if self.held_with_team(bot) {
            // Held by the team pause alone: its own pause is named
            // first, above.
            koru_i18n::fill(
                t(self.lang, Words::BotsRowPausedWithTeam),
                &[bot.name.as_str()],
            )
        } else {
            bot.name.clone()
        };
        let name = if bot.global() {
            format!("{name} · {}", t(self.lang, Words::BotGlobal))
        } else {
            name
        };
        let name = if self.floating(bot.id) {
            format!("{name}, {}", t(self.lang, Words::FloatBotActive))
        } else {
            name
        };
        let preview = summary::caption(bot, self.lang);
        let name = if preview.is_empty() {
            name
        } else {
            format!("{name}, {preview}")
        };
        if self.has_unread(bot.id) {
            format!("{name}, {}", t(self.lang, Words::ChatsStatusUnread))
        } else {
            name
        }
    }

    pub(super) fn bot_row_preview(&self, bot: &RosterBot) -> String {
        let allowance_exhausted = if !bot.paused && !bot.archived {
            super::allowance::bot_exhaustion(bot.id, &bot.provider)
        } else {
            None
        };
        let allowance_subline = allowance_exhausted.as_ref().map(|(_, routines)| {
            if routines.missed_routines.is_empty() {
                t(self.lang, Words::BotsAllowanceOutBotPaused).to_owned()
            } else {
                let missed = routines.missed_routines.len().to_string();
                koru_i18n::fill(
                    t(self.lang, Words::BotsAllowanceOutBotPausedMissed),
                    &[&missed],
                )
            }
        });
        let cloud = self.bot_cloud_statuses.get(&bot.id);
        if let Some(status) = allowance_subline {
            status
        } else if bot.paused {
            if let Some(cloud) = cloud {
                format!("{} · {}", cloud.pod_name, t(self.lang, Words::BotsPaused))
            } else {
                t(self.lang, Words::BotsPaused).into()
            }
        } else if self.held_with_team(bot) {
            t(self.lang, Words::BotsPausedWithTeam).into()
        } else {
            summary::placement_caption(
                bot,
                self.lang,
                self.placement(bot.id),
                cloud,
                self.is_bot_working(bot.id),
            )
        }
    }

    fn bot_row(&self, bot: &RosterBot) -> El {
        let key = row_key(bot.id);
        let multi_active = !self.multi_selection.is_empty();
        let selected = if multi_active {
            self.multi_selection.contains(&bot.id)
        } else {
            self.selected == Some(bot.id)
        };
        let allowance_exhausted = if !bot.paused && !bot.archived {
            super::allowance::bot_exhaustion(bot.id, &bot.provider)
        } else {
            None
        };
        let preview = self.bot_row_preview(bot);
        let avatar = koru_draw::el::leaf(
            "Bot face",
            super::faces::FaceLeaf {
                face: bot.avatar,
                name: bot.name.clone(),
                pose: self.face_pose(bot),
                live: Some(self.live_face(bot.id)),
                badge: None,
                size: super::faces::LIST_FACE,
            },
        )
        .decorative()
        .id(face_key(bot.id));
        let mut tail = vec![];
        let nested = !multi_active && selected && self.lane_shown();
        if allowance_exhausted.is_some() {
            tail.push(
                koru_draw::el::leaf("Bot allowance paused dot", allowance_strip::AmberDotLeaf)
                    .decorative(),
            );
        } else if self.has_unread(bot.id) && self.hover != Some(bot.id) {
            tail.push(self.unread_mark());
        }
        if let Some(toggle) = self.bot_thread_toggle(bot.id, nested) {
            tail.push(toggle);
        }
        tail.push(self.more_button(bot.id));
        if self.lang.is_rtl() {
            tail.reverse();
        }
        let tail = row("Bot controls").items_center().children(tail);
        let primary = koru_chats_ui::inbox::ChatRow {
            key,
            kind: koru_chats_ui::inbox::Kind::Bots,
            name: &bot.display_name(self.lang),
            preview,
            label: self.accessible_name(bot),
            selected: selected && !(nested && self.inline_thread_selected()),
            stale: self.writes_blocked(),
            rtl: self.lang.is_rtl(),
        }
        .element(avatar, [tail])
        .fill();
        // The margins press the row's primary, so the whole band is the row.
        col("Bot block").child(
            row("Bot row")
                .min_h(super::faces::ROW_MIN)
                .hit_as(key)
                .child(primary),
        )
    }

    fn sentence(name: &'static str, part: Key, words: &str) -> El {
        row(name)
            .id(part)
            .pad_x(alias::NAV_PAD)
            .pad_y(Space::S1)
            .child(
                text(words)
                    .named("Bots sentence")
                    .role(roles::META)
                    .ink(Ink::Hint)
                    .wrap()
                    .fill(),
            )
    }

    /// Whether the given roster band is narrow enough to render as the compact
    /// Bots avatar rail (just centered faces and corner attention dots).
    pub(crate) fn is_rail(area: Rect) -> bool {
        area.w > 0.0 && area.w < 180.0
    }

    /// Cloud controls in the list, and avatar names in the compact rail.
    pub(crate) fn rail_tooltip(
        &self,
        area: Rect,
        top: f32,
        x: f32,
        y: f32,
    ) -> Option<(u64, Rect, String)> {
        use koru_ai_ui::bot_move::Badge;
        let rail = Self::is_rail(area);
        if !area.contains(x, y) || y < top {
            return None;
        }
        self.with_input_frame(area, top, |_, frame| {
            let key = frame.hit_at(x, y)?;
            if matches!(
                key,
                inbox::ADD | inbox::CLOUD_PODS | inbox::OPTIONS | inbox::FILTER | ALL_THREADS
            ) {
                let id = match key {
                    inbox::ADD => (1u64 << 61) + 1,
                    inbox::FILTER => (1u64 << 61) + 2,
                    inbox::OPTIONS => (1u64 << 61) + 3,
                    inbox::CLOUD_PODS => (1u64 << 61) + 4,
                    ALL_THREADS => (1u64 << 61) + 5,
                    _ => return None,
                };
                let node = frame.node(key)?;
                let koru_draw::el::Name::Text(label) = node.label.as_ref()? else {
                    return None;
                };
                return Some((id, node.rect, label.clone()));
            }
            if !rail {
                let bot = self.bots.iter().find(|b| row_key(b.id) == key)?.id;
                let tip_id = (bot.as_uuid().as_u128() as u64) | (1u64 << 62);
                let rect = frame.node(face_key(bot))?.rect;
                let mode = match self.placement(bot)? {
                    Badge::Desktop => "Cloud · Desktop",
                    Badge::Ready => "Cloud · Light",
                    _ => return None,
                };
                return rect.contains(x, y).then(|| (tip_id, rect, mode.into()));
            }
            if key == CREATE {
                let rect = frame.node(key)?.rect;
                return Some((1u64 << 61, rect, t(self.lang, Words::BotsCreate).to_owned()));
            }
            if key.part == inbox::ROOM_PART {
                let node = frame.node(key)?;
                let koru_draw::el::Name::Text(label) = node.label.as_ref()? else {
                    return None;
                };
                let koru_draw::el::Object::Model(id) = key.object else {
                    return None;
                };
                return Some((id as u64, node.rect, label.clone()));
            }
            let bot = self.bots.iter().find(|bot| row_key(bot.id) == key)?;
            let rect = frame.node(key)?.rect;
            let tip_id = (bot.id.as_uuid().as_u128() as u64) | (1u64 << 62);
            Some((tip_id, rect, bot.name.clone()))
        })
    }

    fn bot_rail_add_row(&self) -> El {
        row("Bot rail add slot")
            .pad_y(Space::S2)
            .child(koru_draw::el::spacer())
            .child(
                koru_draw::el::boxed("Bot rail add")
                    .id(CREATE)
                    .disabled(self.writes_blocked())
                    .w(super::faces::RAIL_TILE)
                    .h(super::faces::RAIL_TILE)
                    .items_center()
                    .radius(Radius::L)
                    .states(&BOT_ROW_STATES)
                    .hit()
                    .focusable()
                    .action(Action::Click)
                    .action(Action::Focus)
                    .semantics(Role::Button)
                    .name(Words::BotsCreate)
                    .child(koru_draw::el::spacer())
                    .child(icon(icons::PLUS, IconSize::M).decorative())
                    .child(koru_draw::el::spacer()),
            )
            .child(koru_draw::el::spacer())
    }

    fn bot_rail_row(&self, bot: &RosterBot) -> El {
        let key = row_key(bot.id);
        let selected = if self.multi_selection.is_empty() {
            self.selected == Some(bot.id)
        } else {
            self.multi_selection.contains(&bot.id)
        };
        row("Bot rail slot")
            .child(koru_draw::el::spacer())
            .child(
                koru_draw::el::boxed("Bot rail tile")
                    .id(key)
                    .w(super::faces::RAIL_TILE)
                    .h(super::faces::RAIL_TILE)
                    .items_center()
                    .radius(Radius::L)
                    .states(&BOT_ROW_STATES)
                    .hit()
                    .focusable()
                    .action(Action::Click)
                    .action(Action::Focus)
                    .semantics(Role::ListItem)
                    .name_text(self.accessible_name(bot))
                    .selected(selected)
                    .child(koru_draw::el::spacer())
                    .child(
                        koru_draw::el::leaf(
                            "Bot rail face",
                            super::faces::RailFaceLeaf {
                                face: bot.avatar,
                                name: bot.name.clone(),
                                pose: self.face_pose(bot),
                                live: Some(self.live_face(bot.id)),
                                size: super::faces::RAIL_FACE,
                                badge: self.has_unread(bot.id),
                            },
                        )
                        .decorative(),
                    )
                    .child(koru_draw::el::spacer()),
            )
            .child(koru_draw::el::spacer())
    }

    pub(crate) fn take_queue(&mut self) -> bool {
        std::mem::take(&mut self.wants_queue)
    }

    pub(crate) fn focus_queue(&mut self) -> bool {
        if self.waiting_count().is_none() {
            return false;
        }
        self.focus = Some(ALL_THREADS);
        true
    }

    pub(crate) fn waiting_count(&self) -> Option<u64> {
        let count = self.snapshot.as_ref()?.waiting.as_ref()?.total;
        Some(count.to_answer + count.to_read)
    }

    fn all_threads(&self, rail: bool, engine: &mut TextEngine) -> Option<El> {
        use koru_draw::el::{leaf, spacer};
        use koru_draw::theme::{FontWeight, Metric};
        let count = self.waiting_count()?;
        let rtl = self.lang.is_rtl();
        let label = t(self.lang, Words::QueueInbox);
        let badge = (rail && count > 0)
            .then(|| {
                koru_ui::NumericBadge::measure(
                    engine,
                    Rect::new(0., 0., 0., 0.),
                    &inbox::thread_number(self.lang, count),
                )
            })
            .flatten()
            .map(|badge| leaf("Waiting cards", inbox::CountBadge(badge)).decorative());
        let mut parts = vec![];
        let side = super::faces::LIST_FACE;
        let glyph = icon(icons::TRAY, IconSize::L)
            .decorative()
            .ink(if count > 0 {
                Ink::Accent
            } else {
                Ink::Secondary
            });
        if rail {
            parts.push(spacer());
            parts.push(badge.unwrap_or(glyph));
            parts.push(spacer());
        } else {
            parts.push(
                row("Threads avatar")
                    .w(side)
                    .h(side)
                    .radius(Radius::L)
                    .bg(Surface::Chip)
                    .items_center()
                    .child(spacer())
                    .child(glyph)
                    .child(spacer()),
            );
            let mut lines = col("Thread counts").fill().gap(Space::S0_5).child(
                text(label)
                    .role(roles::UI)
                    .weight(FontWeight::SemiBold)
                    .truncate(),
            );
            lines = lines.child(
                text(self.queue_activity())
                    .named("Thread activity")
                    .role(roles::META)
                    .ink(if count > 0 {
                        Ink::Accent
                    } else {
                        Ink::Secondary
                    })
                    .truncate(),
            );
            parts.push(lines);
            if rtl {
                parts.reverse();
            }
        }
        let entry = row("Inbox")
            .id(ALL_THREADS)
            .items_center()
            .states(&BOT_ROW_STATES)
            .selected(self.inbox.queue_open)
            .hit()
            .focusable()
            .action(Action::Click)
            .action(Action::Focus)
            .semantics(Role::Button)
            .name_text(self.queue_label())
            .children(parts);
        Some(if rail {
            row("Inbox rail slot")
                .child(spacer())
                .child(
                    entry
                        .w(super::faces::RAIL_TILE)
                        .h(super::faces::RAIL_TILE)
                        .radius(Radius::L),
                )
                .child(spacer())
                .pad_bottom(Space::S1)
        } else {
            col("Pinned chats")
                .pad_x(Space::S2)
                .pad_top(Space::S1)
                .child(
                    entry
                        .pad_x(Space::S2)
                        .gap(Space::S2_5)
                        .min_h(Metric::new("Pinned chat", 52.))
                        .radius(Radius::M),
                )
        })
    }
    fn multi_selection_bar(&self) -> Option<El> {
        let count = self.multi_selection.len();
        if count < 2 {
            return None;
        }
        let count_label = koru_i18n::fill(
            t(self.lang, Words::ProfileChooserCount),
            &[&count.to_string()],
        );
        let can_room = self.can_start_room_with(&self.multi_selection);
        let mut bar = row("Bot selection bar")
            .bg(Surface::Chip)
            .radius(Radius::M)
            .pad_x(Space::S2)
            .pad_y(Space::S1)
            .gap(Space::S1)
            .items_center()
            .child(
                text(count_label)
                    .named("Selected bot count")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .fill()
                    .truncate(),
            );
        if can_room {
            bar = bar.child(
                row("Start room action")
                    .id(MULTI_BAR_ROOM)
                    .pad_x(Space::S1_5)
                    .min_h(metrics::NAV_ROW_MIN)
                    .gap(Space::S1)
                    .items_center()
                    .radius(Radius::S)
                    .states(&BOT_ROW_STATES)
                    .hit()
                    .focusable()
                    .action(Action::Click)
                    .action(Action::Focus)
                    .semantics(Role::Button)
                    .name(Words::BotsStartRoom)
                    .child(
                        icon(icons::CHATS_CIRCLE, IconSize::S)
                            .decorative()
                            .ink(Ink::Accent),
                    )
                    .child(
                        text(t(self.lang, Words::BotsStartRoom))
                            .role(roles::META)
                            .ink(Ink::Accent)
                            .truncate(),
                    ),
            );
        }
        bar = bar
            .child(self.row_action(
                MULTI_BAR_MORE,
                Words::A11yMoreActions,
                Some(icons::DOTS_THREE),
                false,
            ))
            .child(self.row_action(
                MULTI_BAR_CLEAR,
                Words::ViewerClose,
                Some(icons::WINDOW_CLOSE),
                false,
            ));
        Some(
            row("Bot selection strip")
                .pad_x(Space::S2)
                .child(bar.fill()),
        )
    }

    fn tree_for(&self, area: Rect, engine: &mut TextEngine) -> El {
        let rail = Self::is_rail(area);
        if rail {
            return col("Bots roster")
                .id(Key::surface(SURFACE, "roster"))
                .children(self.all_threads(true, engine))
                .child(
                    scroll_y("Bots list")
                        .id(LIST)
                        .fill()
                        .offset(self.scroll)
                        .gap(Space::S1)
                        .semantics(Role::List)
                        .name(Words::BotsTitle)
                        .children(self.rail_chats()),
                )
                .child(self.bot_rail_add_row());
        }
        let mut root = col("Bots roster")
            .id(Key::surface(SURFACE, "roster"))
            .gap(Space::S0_5);
        if self.has_chat_header() || self.lane_expanded() {
            // Keep the title, filters and avatars on the navigator's text inset.
            root = root.pad_start(Space::S0_5);
        }
        if self.has_chat_header() {
            root = root.child(self.chat_header());
        }
        if let Some(notice) = self.notice() {
            root = root.child(Self::sentence("Bots notice", NOTICE, t(self.lang, notice)));
        }
        if self.lane_expanded() {
            return root.child(self.thread_header()).child(
                scroll_y("Bot threads")
                    .id(LIST)
                    .fill()
                    .offset(self.scroll)
                    .scrollbar()
                    .gap(Space::S1)
                    .semantics(Role::List)
                    .name(Words::BotThreads)
                    .pad_x(Space::S2)
                    .children(self.thread_rows()),
            );
        }
        root = root
            .children(self.chat_filters(area.w))
            .children(self.team_section())
            .children(self.multi_selection_bar());
        root = root.children(allowance_strip::build(
            &self.allowance,
            &self.bots,
            self.lang,
        ));
        if self.shows_empty_state() {
            return root
                .child(
                    col("Bots empty band")
                        .fill()
                        .child(koru_draw::el::spacer())
                        .child(
                            koru_ui::SidebarEmptyState::new(
                                icons::ROBOT,
                                t(self.lang, Words::BotsNoneYet),
                                t(self.lang, Words::BotsEmptyBody),
                            )
                            .with_action(t(self.lang, Words::BotsCreateAction))
                            .compact_top()
                            .el(
                                engine,
                                area.w,
                                koru_ui::EmptyStateKeys {
                                    container: EMPTY,
                                    action: Some(CREATE),
                                },
                                Some(Words::BotsCreateAction),
                                self.writes_blocked(),
                            ),
                        )
                        .child(koru_draw::el::spacer()),
                )
                .children(self.unfinished_section())
                .child(self.archived_section());
        }
        if self.activity_truncated {
            root = root.child(Self::sentence(
                "Bots more work",
                MORE_WORK,
                t(self.lang, Words::BotsMoreWork),
            ));
        }
        root.child(
            scroll_y("Bots list")
                .id(LIST)
                .pad_x(Space::S2)
                .fill()
                .offset(self.scroll)
                .scrollbar()
                .gap(Space::S0_5)
                .semantics(Role::List)
                .name(Words::BotsTitle)
                .children(self.chat_rows())
                .children(
                    (!self.is_filtered())
                        .then(|| self.unfinished_section())
                        .flatten(),
                )
                .children((!self.is_filtered()).then(|| self.archived_section())),
        )
    }

    fn shows_empty_state(&self) -> bool {
        self.load == Load::Ready
            && self.bots.is_empty()
            && self.listed_rooms().next().is_none()
            && !self.is_filtered()
    }

    /// A quiet text action in the roster's own row treatment: the empty
    /// state's *Create a bot*, an Unfinished row's *Retry* and *Abandon*.
    fn text_button(&self, name: &'static str, key: Key, words: Words, label: String) -> El {
        row(name)
            .id(key)
            .pad_x(Space::S2)
            .min_h(metrics::NAV_ROW_MIN)
            .items_center()
            .radius(Radius::M)
            .states(&BOT_ROW_STATES)
            .hit()
            .action(Action::Click)
            .semantics(Role::Button)
            .name_text(label)
            .disabled(self.writes_blocked())
            .child(
                text(t(self.lang, words))
                    .named("Bots action label")
                    .role(roles::META)
                    .ink(Ink::Accent),
            )
    }

    /// **The Unfinished group** (S8): its heading and one row per creation
    /// that has not finished — its name, where it stands, *Retry* when Retry
    /// can resolve it, *Abandon* — and what an Abandon from here left. Absent
    /// while there is nothing to say.
    ///
    /// **Absent, not empty**: an empty group still took its top padding,
    /// an 8 px element the inspector showed under every roster (the first
    /// window run's inspector finding).
    fn unfinished_section(&self) -> Option<El> {
        if self.creations.is_empty() && self.abandoned.is_none() && self.creation_refused.is_none()
        {
            return None;
        }
        let mut section = col("Bots unfinished")
            .pad_x(alias::ROW_PLATE_INSET)
            .pad_top(Space::S2)
            .gap(Space::S1);
        // **The heading heads unfinished creations only**: a group holding
        // none — only what an Abandon left, or a Retry's word — draws no
        // *Unfinished* over it (the third window run: an empty heading over
        // an abandoned note).
        if !self.creations.is_empty() {
            section = section.child(
                text(t(self.lang, Words::BotsUnfinished))
                    .named("Bots unfinished heading")
                    .id(UNFINISHED_HEADING)
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate(),
            );
        }
        if let Some(words) = self.creation_refused {
            section = section.child(
                text(t(self.lang, words))
                    .named("Bots unfinished notice")
                    .id(UNFINISHED_NOTICE)
                    .role(roles::META)
                    .ink(Ink::Hint)
                    .wrap(),
            );
        }
        if let Some(abandoned) = &self.abandoned {
            for (words, key) in crate::bots::view::create::abandoned_lines(self.lang, abandoned)
                .into_iter()
                .zip(ABANDONED_LINES)
            {
                section = section.child(
                    text(words)
                        .named("Bots abandoned")
                        .id(key)
                        .role(roles::META)
                        .ink(Ink::Hint)
                        .wrap(),
                );
            }
            if abandoned
                .left_behind
                .as_ref()
                .is_some_and(|left| left.role_page.is_some())
            {
                section = section.child(self.text_button(
                    "Bots open left page",
                    OPEN_LEFT_PAGE,
                    Words::BotsOpenRole,
                    t(self.lang, Words::BotsOpenRole).to_owned(),
                ));
            }
        }
        for creation in &self.creations {
            section = section.child(self.creation_row(creation));
        }
        // **Never a silent cut**: the owner held more than one listing reads.
        if self.creations_more {
            section = section.child(
                text(t(self.lang, Words::BotsUnfinishedMore))
                    .named("Bots unfinished more")
                    .id(UNFINISHED_MORE)
                    .role(roles::META)
                    .ink(Ink::Hint)
                    .wrap(),
            );
        }
        Some(section)
    }

    /// Whether the owner held more unfinished creations than were listed.
    pub(crate) fn creations_more(&self) -> bool {
        self.creations_more
    }

    /// **One unfinished creation**: a head row — its name, *Retry*,
    /// *Abandon* — and under it where it stands, on its own line with the
    /// row's whole width.
    ///
    /// **The state is never squeezed beside the buttons**: drawn in a column
    /// between the name and the buttons, a sentence like *The working folder
    /// couldn't be made or read.* wrapped into a column about 90 px wide
    /// at the navigator's width, and the row, measured as one line, was
    /// overlapped by *Show archived bots* (the second window run's finding
    /// 3b, `scr-b12-04`).
    fn creation_row(&self, creation: &BotCreation) -> El {
        let name = self.creation_name(creation);
        let mut head = row("Bot creation head")
            .min_h(metrics::NAV_ROW_MIN)
            .gap(Space::S2)
            .items_center()
            .child(icon(icons::ROBOT, IconSize::S).decorative())
            .child(
                text(name.clone())
                    .named("Bot creation name")
                    .role(roles::ROW)
                    .ink(Ink::Secondary)
                    .fill()
                    .truncate(),
            );
        let acting = self.creations_acting.contains(&creation.request_id);
        if acting {
            head = head.child(
                text(t(self.lang, Words::BotsSaving))
                    .named("Bot creation acting")
                    .role(roles::META)
                    .ink(Ink::Hint),
            );
        } else {
            if creation.retryable {
                head = head.child(self.text_button(
                    "Bot creation retry",
                    creation_retry_key(creation.request_id),
                    Words::BotsRetry,
                    koru_i18n::fill(t(self.lang, Words::BotsRetryNamed), &[name.as_str()]),
                ));
            }
            head = head.child(self.text_button(
                "Bot creation abandon",
                creation_abandon_key(creation.request_id),
                Words::BotsAbandon,
                koru_i18n::fill(t(self.lang, Words::BotsAbandonNamed), &[name.as_str()]),
            ));
        }
        // **No `fill` down the group's column**: in a column it shares out
        // the height, so the row was given one line's height whatever its
        // words needed — what let *Show archived bots* draw over them.
        col("Bot creation row")
            .id(creation_key(creation.request_id))
            .pad_x(alias::ROW_PLATE_INSET)
            .child(head)
            .child(
                row("Bot creation state row")
                    .id(creation_state_key(creation.request_id))
                    .pad_bottom(Space::S1)
                    .child(
                        text(self.creation_state(creation))
                            .named("Bot creation state")
                            .role(roles::META)
                            .ink(Ink::Hint)
                            .wrap()
                            .fill(),
                    ),
            )
    }

    /// An unfinished creation's name, or *New bot* when it has none.
    pub(crate) fn creation_name(&self, creation: &BotCreation) -> String {
        if creation.name.trim().is_empty() {
            t(self.lang, Words::BotsNewBot).to_owned()
        } else {
            creation.name.clone()
        }
    }

    /// Where an unfinished creation stands, in its first sentence: why it
    /// stopped, or that it is still being made.
    pub(crate) fn creation_state(&self, creation: &BotCreation) -> String {
        crate::bots::creation::stage_words(creation)
            .first()
            .map(|words| t(self.lang, *words).to_owned())
            .unwrap_or_default()
    }

    /// An unfinished creation's accessible name: its name, not finished.
    pub(crate) fn creation_accessible_name(&self, creation: &BotCreation) -> String {
        koru_i18n::fill(
            t(self.lang, Words::BotsUnfinishedRow),
            &[self.creation_name(creation).as_str()],
        )
    }

    // ---------------------------------------- unfinished creations (S8)

    /// The workspace's unfinished creations, as last listed.
    pub(crate) fn creations(&self) -> &[BotCreation] {
        &self.creations
    }

    /// The creation abandoned from here last, while the roster says so.
    pub(crate) fn abandoned(&self) -> Option<&BotCreation> {
        self.abandoned.as_ref()
    }

    /// Why the last Retry or Abandon from here did not happen.
    pub(crate) fn creation_refused(&self) -> Option<Words> {
        self.creation_refused
    }

    /// Whether `request`'s Retry or Abandon is on its way.
    pub(crate) fn creation_acting(&self, request: BotRequestId) -> bool {
        self.creations_acting.contains(&request)
    }

    /// **Create a bot** was asked for: the empty state's button, or an
    /// assistive technology's click on it.
    pub(crate) fn ask_create(&mut self) -> bool {
        if self.writes_blocked() {
            return false;
        }
        self.wants_create = true;
        true
    }

    /// *Create a bot*, for the window to open. Taken once.
    pub(crate) fn take_wants_create(&mut self) -> bool {
        std::mem::take(&mut self.wants_create)
    }

    /// An Abandon pressed, for the window to ask about. Taken once.
    pub(crate) fn take_abandon_ask(&mut self) -> Option<(BotRequestId, String)> {
        self.abandon_ask.take()
    }

    /// A page an abandoned creation left, to open. Taken once.
    pub(crate) fn take_open_page(&mut self) -> Option<BotPage> {
        self.open_page.take()
    }

    /// **Send a creation command by its request alone**: Retry, or an
    /// Abandon the person confirmed. `false` when nothing was sent.
    fn act_on_creation(&mut self, request: BotRequestId, command: BotCommand) -> bool {
        if self.writes_blocked() {
            return false;
        }
        let (Some(creation), Some(link)) = (
            self.creations.iter().find(|c| c.request_id == request),
            &self.link,
        ) else {
            return false;
        };
        if self.creations_acting.contains(&request) {
            return false;
        }
        if !link.send(Command::Write {
            bot: creation.bot_id,
            request,
            command: Box::new(command),
        }) {
            self.creation_refused = Some(Words::BotsErrUnreachable);
            return true;
        }
        let mut work = self.work.get();
        work.commands += 1;
        self.work.set(work);
        self.creation_refused = None;
        self.creations_acting.insert(request);
        true
    }

    /// **Read one creation** (`ReadBotCreation`, by its request alone), its
    /// answer folded as a Retry's is. `false` when nothing was sent.
    fn read_creation(&mut self, request: BotRequestId) -> bool {
        let (Some(creation), Some(link)) = (
            self.creations.iter().find(|c| c.request_id == request),
            &self.link,
        ) else {
            return false;
        };
        if !link.send(Command::Write {
            bot: creation.bot_id,
            request,
            command: Box::new(BotCommand::ReadBotCreation {
                request_id: request,
            }),
        }) {
            return false;
        }
        let mut work = self.work.get();
        work.commands += 1;
        self.work.set(work);
        self.creations_acting.insert(request);
        true
    }

    /// **Retry** an unfinished creation, when Retry can resolve it.
    pub(crate) fn retry(&mut self, request: BotRequestId) -> bool {
        if !self
            .creations
            .iter()
            .any(|creation| creation.request_id == request && creation.retryable)
        {
            return false;
        }
        self.act_on_creation(
            request,
            BotCommand::RetryBotCreation {
                request_id: request,
            },
        )
    }

    /// **Abandon** an unfinished creation, once the person confirmed it.
    pub(crate) fn abandon(&mut self, request: BotRequestId) -> bool {
        self.act_on_creation(
            request,
            BotCommand::AbandonBotCreation {
                request_id: request,
            },
        )
    }

    /// Fold a Retry's or an Abandon's answer. `true` when it was one of
    /// this roster's.
    /// **Keep the clock while a listed creation moves**: the next listing
    /// at the current step, doubling to two seconds; none once none moves.
    fn schedule_creations(&mut self) {
        const FIRST: std::time::Duration = std::time::Duration::from_millis(250);
        const MAX: std::time::Duration = std::time::Duration::from_secs(2);
        let moving = self
            .creations
            .iter()
            .any(|creation| creation.stage == BotCreationStage::Pending);
        if !moving {
            self.creations_next = None;
            self.creations_backoff = FIRST;
            return;
        }
        let wait = self.creations_backoff.max(FIRST);
        let now = std::time::Instant::now();
        self.creations_next = Some(now.checked_add(wait).unwrap_or(now));
        self.creations_backoff = (wait * 2).min(MAX);
    }

    fn take_creation(
        &mut self,
        request: BotRequestId,
        result: Result<BotResponse, Failure>,
    ) -> bool {
        if !self.creations_acting.remove(&request) {
            return false;
        }
        // Whatever it came to, a create tab holding this creation reads it
        // again: it must not go on offering Retry and Abandon for a
        // creation finished or abandoned here.
        self.creations_moved.push(request);
        match result {
            Ok(BotResponse::Creation { creation }) if creation.request_id == request => {
                match creation.stage {
                    BotCreationStage::Pending | BotCreationStage::Incomplete => {
                        if let Some(row) = self
                            .creations
                            .iter_mut()
                            .find(|row| row.request_id == request)
                        {
                            *row = creation;
                        }
                    }
                    BotCreationStage::Abandoned => {
                        self.creations.retain(|row| row.request_id != request);
                        self.abandoned = Some(creation);
                        self.abandoned_at = self.seq;
                    }
                    // The owner's stage speaks: made, or refused before it
                    // made anything.
                    BotCreationStage::Completed => {
                        self.creations.retain(|row| row.request_id != request);
                        self.creation_refused = Some(Words::BotsCreateCreated);
                    }
                    BotCreationStage::Rejected => {
                        self.creations.retain(|row| row.request_id != request);
                        self.creation_refused = Some(Words::BotsUnfinishedRejected);
                    }
                }
            }
            // The outcome is unknown: never said as refused. The listing
            // read again shows whether it is still unfinished.
            Ok(_) | Err(Failure::Unanswered) => {
                self.creation_refused = Some(Words::BotsErrUnreachable);
            }
            // **`request_conflict` says the creation is not where the
            // command found it**: Abandon met one that finished — made, or
            // rejected (`abandon_creation`) — or the record moved between
            // its read and its write (`abandon_bot_creation`,
            // `advance_bot_creation`). Which one is the owner's to say: the
            // creation is read, and its stage speaks.
            Err(Failure::Refused(code)) if code == "request_conflict" => {
                if !self.read_creation(request) {
                    self.creation_refused = Some(Words::BotsErrUnreachable);
                }
            }
            Err(Failure::Refused(code)) => {
                self.creation_refused = Some(super::settings::general_refusal_words(&code));
            }
        }
        // Either way the lists are the owner's to say again: a finished
        // creation's Bot is listed now.
        self.fresh = false;
        true
    }

    /// **Do what an Unfinished control asks** — the pointer's press and an
    /// assistive technology's click alike. `true` when it was one.
    pub(crate) fn press_unfinished(&mut self, key: Key) -> bool {
        if key == CREATE {
            return self.ask_create();
        }
        if key == OPEN_LEFT_PAGE {
            self.open_page = self
                .abandoned
                .as_ref()
                .and_then(|abandoned| abandoned.left_behind.as_ref())
                .and_then(|left| left.role_page.clone());
            return self.open_page.is_some();
        }
        let koru_draw::el::Object::Model(id) = key.object else {
            return false;
        };
        let Some(creation) = self
            .creations
            .iter()
            .find(|creation| creation.request_id.as_uuid().as_u128() == id)
        else {
            return false;
        };
        let request = creation.request_id;
        match key.part {
            CREATION_RETRY_PART => self.retry(request),
            CREATION_ABANDON_PART => {
                if self.creations_acting.contains(&request) {
                    return false;
                }
                self.abandon_ask = Some((request, self.creation_name(creation)));
                true
            }
            _ => false,
        }
    }

    /// The Unfinished control under a point.
    fn unfinished_at(&self, area: Rect, top: f32, x: f32, y: f32) -> Option<Key> {
        let key = self.with_input_frame(area, top, |_, frame| frame.hit_at(x, y))?;
        (key == CREATE
            || key == OPEN_LEFT_PAGE
            || key.part == CREATION_RETRY_PART
            || key.part == CREATION_ABANDON_PART)
            .then_some(key)
    }

    /// **The Archived filter** (S14; EXPERIENCE: archived Bots stay "in an
    /// Archived filter outside the active roster"), under the active rows:
    /// its toggle, and while open its heading, its sentence and one row per
    /// archived Bot, each opening the Bot's tab — its conversations stay
    /// readable — with *Unarchive* when the owner names the Archive.
    fn archived_section(&self) -> El {
        let mut section = col("Bots archived")
            .pad_x(alias::ROW_PLATE_INSET)
            .pad_top(Space::S2)
            .gap(Space::S1);
        if !self.archived_open {
            return section;
        }
        section = section.child(
            text(t(self.lang, Words::BotsArchived))
                .named("Bots archived heading")
                .id(ARCHIVED_HEADING)
                .role(roles::META)
                .ink(Ink::Secondary)
                .truncate(),
        );
        if let Some(words) = self.archived_notice() {
            section = section.child(
                text(t(self.lang, words))
                    .named("Bots archived notice")
                    .id(ARCHIVED_NOTICE)
                    .role(roles::META)
                    .ink(Ink::Hint)
                    .wrap(),
            );
        }
        for bot in &self.archived {
            section = section.child(self.archived_bot_row(bot));
        }
        section
    }

    /// **The Archived filter's sentence**, while it is open: loading, none,
    /// not answering, why an Unarchive did not happen — or that a Bot whose
    /// Archive the owner does not name (`held_by`) cannot be unarchived from
    /// here, said once rather than as a dead button.
    pub(crate) fn archived_notice(&self) -> Option<Words> {
        if !self.archived_open {
            return None;
        }
        match self.archived_load {
            Load::Cold | Load::Loading if self.archived.is_empty() => {
                Some(Words::BotsArchivedLoading)
            }
            Load::Unavailable => Some(Words::BotsArchivedUnavailable),
            Load::UpdateRequired => Some(Words::BotsUpdateRequired),
            Load::Ready if self.archived.is_empty() => Some(Words::BotsArchivedEmpty),
            _ if self.unarchive_refused.is_some() => self.unarchive_refused,
            _ if self.archived.iter().any(|bot| !self.can_unarchive(bot.id)) => {
                Some(Words::BotsUndoUnavailable)
            }
            _ => None,
        }
    }

    /// One archived Bot: its name, opening its tab, and *Unarchive*.
    fn archived_bot_row(&self, bot: &Bot) -> El {
        let key = archived_key(bot.id);
        let mut line = row("Bot archived row")
            .id(key)
            .fill()
            .min_h(metrics::NAV_ROW_MIN)
            .pad_x(alias::ROW_PLATE_INSET)
            .gap(Space::S2)
            .items_center()
            .radius(Radius::M)
            .states(&BOT_ROW_STATES)
            .hit()
            .action(Action::Click)
            .semantics(Role::ListItem)
            .name_text(bot.config.name.clone())
            .selected(self.selected == Some(bot.id))
            .child(icon(icons::ROBOT, IconSize::S).decorative())
            .child(
                text(&bot.config.name)
                    .named("Bot archived name")
                    .role(roles::ROW)
                    .ink(Ink::Secondary)
                    .fill()
                    .truncate(),
            );
        if self.unarchiving(bot.id) {
            line = line.child(
                text(t(self.lang, Words::BotsRestoring))
                    .named("Bot unarchiving")
                    .role(roles::META)
                    .ink(Ink::Hint),
            );
        } else if self.can_unarchive(bot.id) {
            let words = t(self.lang, Words::BotsUnarchive);
            line = line.child(
                row("Bot unarchive")
                    .id(unarchive_key(bot.id))
                    .pad_x(Space::S2)
                    .min_h(metrics::NAV_ROW_MIN)
                    .items_center()
                    .radius(Radius::M)
                    .states(&BOT_ROW_STATES)
                    .hit()
                    .action(Action::Click)
                    .semantics(Role::Button)
                    .name_text(koru_i18n::fill(
                        t(self.lang, Words::BotsUnarchiveNamed),
                        &[bot.config.name.as_str()],
                    ))
                    .child(
                        text(words)
                            .named("Bot unarchive label")
                            .role(roles::META)
                            .ink(Ink::Accent),
                    ),
            );
        }
        line.child(self.more_button(bot.id))
    }

    fn interaction(&self) -> Interaction {
        Interaction {
            hot: self.hover_archived.or(self.hover.map(row_key)),
            pressed: self.carried_key(),
            focused: self.focus,
        }
    }

    fn layout_key(&self, area: Rect, top: f32) -> RosterLayoutKey {
        use std::hash::{Hash, Hasher};
        let band = Self::band(area, top);
        let rail = Self::is_rail(area);
        let cx = FrameCx::root();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.face_state.borrow().moves.hash(&mut h);
        self.pins().hash(&mut h);
        self.hover.hash(&mut h);
        self.hover_archived.hash(&mut h);
        (self.lang as u8).hash(&mut h);
        (self.load as u8).hash(&mut h);
        self.notice().map(|key| key as usize).hash(&mut h);
        self.selected.map(|id| id.as_uuid()).hash(&mut h);
        self.multi_selection.len().hash(&mut h);
        for id in &self.multi_selection {
            id.as_uuid().hash(&mut h);
        }
        self.can_start_room_with(&self.multi_selection).hash(&mut h);
        self.waiting_count().hash(&mut h);
        self.inbox.queue_open.hash(&mut h);
        self.inbox.cloud_pods_open.hash(&mut h);
        self.cloud_pods.hash(&mut h);
        let mut cloud_keys: Vec<_> = self.bot_cloud_statuses.keys().copied().collect();
        cloud_keys.sort_by_key(|id| id.as_uuid());
        for id in cloud_keys {
            id.as_uuid().hash(&mut h);
            self.bot_cloud_statuses[&id].hash(&mut h);
        }
        for entry in &self.activity {
            entry.bot_id.as_uuid().hash(&mut h);
            (entry.state as u8).hash(&mut h);
        }
        self.inbox_revision().hash(&mut h);
        self.activity_truncated.hash(&mut h);
        self.reduced_motion.hash(&mut h);
        self.team.holds_bots().hash(&mut h);
        self.team.line().map(|w| w as usize).hash(&mut h);
        self.bots.len().hash(&mut h);
        for bot in &self.bots {
            bot.id.as_uuid().hash(&mut h);
            bot.name.hash(&mut h);
            bot.avatar.hash(&mut h);
            bot.paused.hash(&mut h);
            bot.archived.hash(&mut h);
            self.has_unread(bot.id).hash(&mut h);
            summary::caption(bot, self.lang).hash(&mut h);
            if let Some(s) = &bot.summary {
                if let Some(latest) = &s.latest {
                    latest.message.as_uuid().hash(&mut h);
                    latest.at_ms.hash(&mut h);
                    latest.text.hash(&mut h);
                }
                s.pending_results.hash(&mut h);
                s.open_requests.hash(&mut h);
                s.failed_starts.hash(&mut h);
                s.active_at_ms.hash(&mut h);
            }
        }
        self.creations.len().hash(&mut h);
        for creation in &self.creations {
            creation.request_id.as_uuid().hash(&mut h);
            creation.name.hash(&mut h);
            creation.retryable.hash(&mut h);
            self.creation_state(creation).hash(&mut h);
            self.creations_acting
                .contains(&creation.request_id)
                .hash(&mut h);
        }
        self.creations_more.hash(&mut h);
        self.creation_refused.map(|w| w as usize).hash(&mut h);
        if let Some(abandoned) = &self.abandoned {
            abandoned.request_id.as_uuid().hash(&mut h);
            abandoned.name.hash(&mut h);
            abandoned
                .left_behind
                .as_ref()
                .is_some_and(|l| l.role_page.is_some())
                .hash(&mut h);
        }
        self.archived_open.hash(&mut h);
        if self.archived_open {
            (self.archived_load as u8).hash(&mut h);
            self.unarchive_refused.map(|w| w as usize).hash(&mut h);
            self.archived.len().hash(&mut h);
            for bot in &self.archived {
                bot.id.as_uuid().hash(&mut h);
                bot.config.name.hash(&mut h);
                self.unarchiving(bot.id).hash(&mut h);
                self.can_unarchive(bot.id).hash(&mut h);
            }
        }
        RosterLayoutKey {
            band: [
                band.x.to_bits(),
                band.y.to_bits(),
                band.w.to_bits(),
                band.h.to_bits(),
            ],
            rail,
            scroll: self.scroll.to_bits(),
            interaction: self.interaction(),
            theme: cx.theme.key,
            contrast: cx.contrast,
            profile: cx.profile,
            font: koru_draw::theme::ui_font(),
            density: koru_draw::theme::density(),
            palette_ptr: koru_draw::theme::p() as *const _ as usize,
            content_hash: h.finish(),
        }
    }

    #[cfg(test)]
    fn layout(&self, engine: &mut TextEngine, area: Rect, top: f32) -> (El, Frame) {
        let tree = self.tree_for(area, engine);
        let frame = tree.layout(
            engine,
            &mut self.cache.borrow_mut(),
            Self::band(area, top),
            FrameCx::root().with_interaction(self.interaction()),
        );
        let mut work = self.work.get();
        work.layouts += 1;
        self.work.set(work);
        (tree, frame)
    }

    fn with_cached_layout<R>(
        &self,
        engine: &mut TextEngine,
        area: Rect,
        top: f32,
        read: impl FnOnce(&El, &Frame, &mut TextEngine) -> R,
    ) -> R {
        let key = self.layout_key(area, top);
        self.inbox.rail.set(key.rail);
        {
            let mut slot = self.cached_frame.borrow_mut();
            let miss = slot.as_ref().is_none_or(|cached| cached.key != key);
            if miss {
                let tree = self.tree_for(area, engine);
                let frame = tree.layout(
                    engine,
                    &mut self.cache.borrow_mut(),
                    Self::band(area, top),
                    FrameCx::root().with_interaction(key.interaction),
                );
                let mut work = self.work.get();
                work.layouts += 1;
                self.work.set(work);
                *slot = Some(CachedRosterFrame { key, tree, frame });
            }
        }
        let slot = self.cached_frame.borrow();
        let cached = slot.as_ref().expect("cached roster frame populated");
        read(&cached.tree, &cached.frame, engine)
    }

    /// The frame as input and accessibility read it, laid out with the
    /// thread's input engine: no paint is running when they ask.
    pub(crate) fn with_input_frame<R>(
        &self,
        area: Rect,
        top: f32,
        read: impl FnOnce(&El, &Frame) -> R,
    ) -> R {
        crate::input_engine::with(|engine| {
            self.with_cached_layout(engine, area, top, |tree, frame, _| read(tree, frame))
        })
    }

    /// Paint the roster below its host's heading, from `top` down.
    pub(crate) fn draw(
        &mut self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        area: Rect,
        top: f32,
    ) {
        if std::mem::take(&mut self.reveal_owed) {
            let revealed = self.with_cached_layout(engine, area, top, |_, frame, _| {
                self.focus.and_then(|key| frame.reveal(key))
            });
            if let Some((_, offset)) = revealed {
                self.scroll = offset;
            }
        }
        let clamped = self.with_cached_layout(engine, area, top, |tree, frame, engine| {
            frame.paint(tree, scene, root, engine);
            if let Some((key, after)) = self.pin_drop()
                && let Some(node) = frame.node(key)
            {
                let r = node.rect;
                let y = if after { r.y + r.h } else { r.y };
                koru_draw::scene::fill(
                    scene,
                    root,
                    node.cx.palette().accent,
                    &koru_draw::scene::rect(r.x + 8., y - 1., (r.w - 16.).max(0.), 2.),
                );
                koru_draw::scene::fill(
                    scene,
                    root,
                    node.cx.palette().accent,
                    &koru_draw::scene::circle(r.x + 8., y, 3.),
                );
            }
            if self.inbox.input.is_some()
                && let Some(r) = frame.rect_of("Search chats")
            {
                let style = koru_ui::text_input::InputStyle::form(self.focus == Some(inbox::FIELD));
                if let Some(color) = style.border {
                    let shape = koru_draw::scene::rrect(r.x, r.y, r.w, r.h, style.radius);
                    let _scope = koru_draw::inspect::scope(
                        "Search chats",
                        "input",
                        root,
                        koru_draw::scene::rect(r.x, r.y, r.w, r.h),
                        |_| {},
                    );
                    koru_draw::scene::stroke(
                        scene,
                        root,
                        color,
                        koru_draw::theme::BORDER_W,
                        &shape,
                    );
                }
            }
            frame
                .node(LIST)
                .and_then(|node| node.scroll)
                .map(|(_, offset)| offset)
        });
        if let Some(offset) = clamped
            && offset.to_bits() != self.scroll.to_bits()
        {
            self.scroll = offset;
            if let Some(cached) = self.cached_frame.borrow_mut().as_mut() {
                cached.key.scroll = offset.to_bits();
            }
        }
    }

    /// Build exact dirty-region patches for every visible working Bot face in
    /// the cached roster layout. Returns `None` if the cached layout is stale,
    /// any working Bot's face is partially clipped by the scroll viewport, or
    /// its row carries a keyboard focus ring (caller falls back to full draw).
    pub(crate) fn ambient_face_patches(
        &self,
        area: Rect,
        top: f32,
        base_color: vello::peniko::Color,
        engine: &mut TextEngine,
        scale_zoom: f64,
        viewport_w: u32,
        viewport_h: u32,
    ) -> Option<Vec<koru_workspace_host::AmbientPatch>> {
        if self.reveal_owed {
            return None;
        }
        let key = self.layout_key(area, top);
        let slot = self.cached_frame.borrow();
        let cached = slot.as_ref().filter(|cached| cached.key == key)?;
        let rail = key.rail;
        let face_state = self.face_state.borrow();
        if face_state
            .working
            .iter()
            .any(|id| face_state.moves.iter().any(|(moving, _, _)| moving == id))
        {
            return None;
        }
        if face_state.working.is_empty() || !face_state.clock.animating() {
            return Some(Vec::new());
        }
        let now = std::time::Instant::now();
        let frame = &cached.frame;
        let mut patches = Vec::new();
        for bot in &self.bots {
            if !face_state.working.contains(&bot.id) {
                continue;
            }
            let rkey = row_key(bot.id);
            let Some(row_idx) = frame.nodes.iter().position(|n| n.key == Some(rkey)) else {
                continue;
            };
            let row_node = &frame.nodes[row_idx];
            if row_node.ring.is_some() {
                return None;
            }
            let face_name = if rail { "Bot rail face" } else { "Bot face" };
            let face_node = frame.nodes.iter().enumerate().find_map(|(idx, node)| {
                if node.name != face_name {
                    return None;
                }
                let mut cur = node.parent;
                while let Some(parent) = cur {
                    if parent == row_idx {
                        return Some(&frame.nodes[idx]);
                    }
                    cur = frame.nodes[parent].parent;
                }
                None
            })?;
            let side = if rail {
                super::faces::RAIL_FACE
            } else {
                super::faces::LIST_FACE
            };
            let face_rect = super::faces::centred(face_node.rect, side.value);
            let badge = rail && self.has_unread(bot.id);
            let pad = 1.0;
            let extra_br = if badge { 4.5 } else { pad };
            let patch_rect = Rect::new(
                face_rect.x - pad,
                face_rect.y - pad,
                face_rect.w + pad + extra_br,
                face_rect.h + pad + extra_br,
            );
            if let Some(clip) = face_node.clip {
                let disjoint = patch_rect.x + patch_rect.w <= clip.x
                    || patch_rect.x >= clip.x + clip.w
                    || patch_rect.y + patch_rect.h <= clip.y
                    || patch_rect.y >= clip.y + clip.h;
                if disjoint {
                    continue;
                }
                let fully_inside = patch_rect.x >= clip.x
                    && patch_rect.y >= clip.y
                    && patch_rect.x + patch_rect.w <= clip.x + clip.w
                    && patch_rect.y + patch_rect.h <= clip.y + clip.h;
                if !fully_inside {
                    return None;
                }
            }
            let row_bg = row_node.look.bg.map(|surface| row_node.cx.surface(surface));
            if row_bg.is_some() {
                // Ensure the patch lies strictly inside the rounded plate
                // without overlapping any of its corner arcs (either clear
                // horizontally or clear vertically of the corner radius).
                let corner = if rail { 8.0 } else { 6.0 };
                let inside_box = patch_rect.x >= row_node.rect.x
                    && patch_rect.y >= row_node.rect.y
                    && patch_rect.x + patch_rect.w <= row_node.rect.x + row_node.rect.w
                    && patch_rect.y + patch_rect.h <= row_node.rect.y + row_node.rect.h;
                let clears_x = patch_rect.x >= row_node.rect.x + corner
                    && patch_rect.x + patch_rect.w <= row_node.rect.x + row_node.rect.w - corner;
                let clears_y = patch_rect.y >= row_node.rect.y + corner
                    && patch_rect.y + patch_rect.h <= row_node.rect.y + row_node.rect.h - corner;
                if !inside_box || !(clears_x || clears_y) {
                    return None;
                }
            }
            let palette = face_node.cx.palette();
            let pose = face_state.clock.pose(bot.avatar, true, now);
            let patch = koru_workspace_host::AmbientPatch::from_logical(
                patch_rect,
                scale_zoom,
                viewport_w,
                viewport_h,
                base_color,
                |scene, patch_root| {
                    if let Some(bg) = row_bg {
                        koru_draw::scene::fill(
                            scene,
                            patch_root,
                            bg,
                            &koru_draw::scene::rect(
                                patch_rect.x,
                                patch_rect.y,
                                patch_rect.w,
                                patch_rect.h,
                            ),
                        );
                    }
                    koru_draw::face::Face::new(bot.avatar, &bot.name)
                        .posed(pose)
                        .draw_in(scene, patch_root, engine, face_rect, palette);
                    if badge {
                        let cx_dot = face_rect.x + face_rect.w - 3.0;
                        let cy_dot = face_rect.y + face_rect.h - 3.0;
                        koru_draw::scene::fill(
                            scene,
                            patch_root,
                            palette.bg,
                            &koru_draw::scene::circle(cx_dot, cy_dot, 6.5),
                        );
                        koru_draw::scene::fill(
                            scene,
                            patch_root,
                            palette.accent,
                            &koru_draw::scene::circle(cx_dot, cy_dot, 4.5),
                        );
                    }
                },
            )?;
            patches.push(patch);
        }
        Some(patches)
    }
}

#[derive(Clone, PartialEq)]
struct RosterLayoutKey {
    band: [u32; 4],
    rail: bool,
    scroll: u32,
    interaction: Interaction,
    theme: &'static str,
    contrast: koru_draw::theme::Contrast,
    profile: koru_draw::theme::tokens::Profile,
    font: koru_draw::theme::FontChoice,
    density: koru_draw::theme::Density,
    palette_ptr: usize,
    content_hash: u64,
}

struct CachedRosterFrame {
    key: RosterLayoutKey,
    tree: El,
    frame: Frame,
}

/// **The Chats list's status mark**, as an element leaf: the ring of a
/// running conversation, paced by the window's existing status clock, and
/// the question of one that needs the person. Its words are the row's.
struct MarkLeaf(ChatStatus, bool);

impl koru_draw::el::Leaf for MarkLeaf {
    fn measure(&self, _width: Option<f32>) -> (f32, f32) {
        (metrics::TRAILING_LANE_W.value, metrics::NAV_ROW_MIN.value)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _cx: &FrameCx,
        _state: koru_draw::el::ElState,
    ) {
        if let Some(mark) = self.0.mark(self.1.then(std::time::Instant::now)) {
            koru_shell_chrome::status_mark::draw(scene, root, engine, at, mark);
        }
    }
}

#[cfg(test)]
mod tests;
