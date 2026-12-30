// SPDX-License-Identifier: MPL-2.0

//! The explore column: the workspace's library as a tree you can open things
//! from.
//!
//! Rows are a **cache rebuilt from the document**, the same contract `Body` has
//! and for the same reason: the document is the truth, and a view is a
//! projection that can be thrown away and rebuilt whenever it changes.
//!
//! It shows the document-like landmarks in the *library* realm. People remain
//! available to references and assignee pickers, but are intentionally omitted
//! from this navigation tree. The `outline/` realm is what the permanent
//! Workspace tab already shows, so listing it here as well would be the same
//! rows twice.
//!
//! ## Two constraints worth knowing
//!
//! This crate must not depend on `koru-workspace`, so the "what is this node
//! called" lookup is inlined rather than calling `koru_workspace::name_of`.
//! It is four lines, and the alternative is a dependency edge from the chrome
//! to the workspace that nothing else needs.
//!
//! And rows are **culled to the visible band** before drawing, like
//! `rowlayout::visible_range` does for the editor: a library with a thousand
//! nodes must cost a screenful of layouts per frame, not a thousand.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

use koru_core::explore::{ExploreEntry, KIND_CANVAS, KIND_DOCUMENT, KIND_FILE, KIND_FOLDER};

/// The `row_kinds` entry of an external row: no manifest kind, so
/// `may_hold` gives it no `+` and nothing nests into it.
const EXTERNAL_KIND: &str = "external";
use koru_core::schema::{Parent, WorkspaceDoc};
use koru_core::{DocumentId, Kind, NodeId, ProfileId, ProfileSummary, WorkspaceEntry, WorkspaceId};
use koru_draw::anim::ease_out_cubic as ease;
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme;
use koru_draw::{icons, scene};
use koru_session_protocol::{
    ProcessState, ProjectId, ProjectSummary, SessionId, SessionProfileKey, SessionSummary,
    WorkspaceScope,
};
use vello::Scene;
use vello::kurbo::Affine;
use vello::peniko;
use winit::window::CursorIcon;

use super::Outcome;
use super::fold;
use super::{DropTarget, DropZone};
use koru_shell_chrome::tabs::draw_icon;

use crate::panes::sidebar::apps_rail;
use crate::panes::sidebar::rail_order::RailOrder;
use koru_app_shell::tabslide::TabSlides;
use koru_shell_chrome::title_icon::{PAGE_ICON_SLOT, draw_page_emoji, split_leading_emoji};

/// Presentation of a document root, separate from its manifest listing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DocumentAppearance {
    pub color: Option<String>,
    pub priority: Option<koru_core::attributes::Priority>,
}

impl DocumentAppearance {
    pub(crate) fn from_node(node: &koru_core::node::Node) -> Self {
        Self {
            color: node.color_token().map(str::to_owned),
            priority: node.priority(),
        }
    }
}

/// How far the pointer must travel before a press on a manifest row stops being
/// a click and becomes a drag. Small enough that an intent to drag reads as
/// one, large enough that a click on a row does not shuffle the tree.
const DRAG_ARM_PX: f32 = 4.0;

/// How long a press must be held before the cursor reveals the grab hand. The
/// hand is an affordance for "you may drag", and showing it on hover would imply
/// every manifest row is draggable furniture; showing it only after a held press
/// lets an ordinary click read as a click.
const DRAG_HOLD_MS: f32 = 100.0;

/// How long the pointer must linger on a collapsed node during a drag before it
/// springs open — long enough not to fire in passing, short enough to feel like
/// a deliberate pause.
const SPRING_OPEN_SECS: f32 = 0.3;

/// The keys held on a press, as the press reads them.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct PressMods {
    /// Toggles the row in the selection.
    pub ctrl: bool,
    /// Extends the selection from its anchor.
    pub shift: bool,
    /// Alone, on a document, canvas or chat row, or a Tasks rail row: ask
    /// where it opens — the place chooser a reference in a document shows
    /// (ADR-58).
    pub alt: bool,
}

impl PressMods {
    /// Alt with nothing else: the place chooser's press. Alt with Ctrl or
    /// Shift is that key's press, as in a document.
    fn asks_where(self) -> bool {
        self.alt && !self.ctrl && !self.shift
    }
}

/// What a plain click on a row does when it turns out not to be a drag.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum ClickAction {
    /// Nothing beyond selecting. A file whose bytes are already here: a stray
    /// click must not launch another application. Double-click opens it.
    Select,
    /// Documents activate on a plain click.
    Open,
    /// A file listed here but held on another device. The click is the request
    /// for its bytes — which is the whole point of showing it as a placeholder.
    Download,
}

/// Whether this device holds a file's bytes.
///
/// A file's *reference* replicates with the workspace manifest; its payload does
/// not follow until somebody asks for it. So a device can list a file it has
/// never downloaded, and the row has to say which it is — otherwise clicking one
/// is a coin toss between instant and a wait on a peer that may be asleep.
///
/// Only files have this. A document's content arrives with its reference.
#[derive(Copy, Clone, Default, PartialEq, Eq, Debug)]
pub enum FileState {
    /// Local bytes, or not a file at all. The ordinary row.
    #[default]
    Present,
    /// Listed here, held elsewhere. Drawn as a placeholder; a click fetches it.
    Remote,
    /// A fetch is running for this row.
    Fetching,
}

/// One line of the tree.
#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub node: NodeId,
    pub depth: u16,
    pub label: String,
    pub kind: Kind,
    pub mime: Option<String>,
    pub icon: Option<String>,
    pub has_children: bool,
    pub expanded: bool,
    pub file_state: FileState,
    /// The note attached to this file, if it has one — a `DocumentId` in
    /// `NodeId`'s clothing, the same bridge [`node`](Self::node) is. Clicking
    /// the note glyph opens it as a tab; nothing else carries this.
    pub note: Option<NodeId>,
}

/// Which projection the left navigator is showing. Files share the workspace
/// manifest with documents, but they are deliberately a mode of the same pane
/// rather than a tab: navigation furniture must not become workspace content.
///
/// **Tasks is the third**, and the same argument decides it: a queue is an
/// index over the workspace, not a thing in it. It is the one mode whose rows
/// are not the manifest — see [`rail`] — which is why [`kind`](Self::kind)
/// answers `None` for it rather than naming a manifest kind nothing carries.
/// `Agents` projects the **session host's catalog** — the device's sessions
/// grouped by project, the same catalog Koru Terminal's tree shows — rather
/// than the workspace manifest. The pane holds no project truth of its own:
/// every gesture that changes anything (create, rename, delete a project;
/// move a session between projects) is reported as an [`Outcome`] and the
/// container sends the typed backend verb — the tree reflects the
/// `ProjectsChanged`/catalog that comes back on the wake path (Q-E4/Q-E6,
/// ADR-264).
#[derive(Copy, Clone, Default, PartialEq, Eq, Hash, Debug)]
pub enum NavigatorMode {
    /// **Home**: Today, with Inbox and Upcoming to come (workspace
    /// foundation, rung 5). First in the row; `Alt+H` (the review's note, E69
    /// — Q-C had left it without one).
    Home,
    /// **Pages, canvases, files and folders in one tree** (Library
    /// PLAN.final §5.2). It was two modes, Documents and Files, filtering the
    /// same manifest by kind; folders made that split wrong, because a folder
    /// holds both. The stored tokens of both read as this one.
    #[default]
    Library,
    Tasks,
    /// **Every AI chat, newest first**, with who answered it (AGENTUX I5).
    /// Right of Tasks (R3). Like Artifacts its rows are not the manifest:
    /// they are the AI service's, read through the gateway by
    /// [`koru_chats_ui::ChatsSurface`]. Opening, starting and the question
    /// before a delete are reported as outcomes; the container answers them.
    Chats,
    /// **Koru Projects**: repositories, Git worktrees, agent chats, terminal
    /// sessions, scheduled work and delegated runs (TECHNICAL.final C3).
    Code,
    /// What the workspace's delegated runs produced, and what they left in
    /// their `.artifacts/<RunId>/` folders that is not a result yet (D19,
    /// D29, D37). Like `Tasks` its rows are not the manifest: they are the
    /// Artifact Store's, read through the gateway by
    /// [`koru_artifacts_ui::ArtifactsSurface`], which owns everything in
    /// this mode below the heading — including the presses, because unlike
    /// the tasks rail it can perform what it offers.
    Artifacts,
    /// **Every canvas in the workspace, one flat list** (CANVAS P1.3). The
    /// seventh icon, after Artifacts. Manifest-backed like Documents and Files
    /// — the rows are the manifest's `canvas` entries — but never a tree: a
    /// canvas holds no pages, and nothing here is reordered or nested. See
    /// [`canvases`] for the section's rules.
    Canvases,
    /// **Social posts, channel queues and the publishing schedule** (ADR-452).
    /// The eighth icon, after Canvases. Its rows are the Socials store's, read
    /// by [`koru_socials_ui`]; opening one is reported for the container.
    Socials,
    /// **The person's own Bots in this workspace** (Bots P1.8). Last in the
    /// default order, so no other view's slot moves. Its rows are the Bot
    /// service's, read by [`crate::bots::BotsRoster`] on its own thread;
    /// shown wherever agents and Koru AI are ([`crate::bots::shown`]).
    Bots,
}

impl NavigatorMode {
    /// Whether this mode's rows are the workspace manifest — the Library and
    /// Canvases. `false` for Tasks, whose rows are a queue over the
    /// workspace, for Agents, whose rows come from the session catalog, and
    /// for the modes whose surfaces own their rows.
    fn manifest_backed(self) -> bool {
        matches!(self, Self::Library | Self::Canvases)
    }

    /// Whether this mode draws a manifest entry of `kind`. The Library draws
    /// everything a person files — pages, canvases, files and folders — and
    /// leaves a note under its file; Canvases draws canvases only.
    fn lists(self, kind: &str) -> bool {
        match self {
            Self::Library => matches!(kind, KIND_DOCUMENT | KIND_CANVAS | KIND_FILE | KIND_FOLDER),
            Self::Canvases => kind == KIND_CANVAS,
            _ => false,
        }
    }

    /// The stable token a session stores. Never the enum's discriminant and
    /// never a bool: `navigator_files=1` was a flag for a two-state control,
    /// and a third mode is exactly what a flag cannot carry.
    pub fn token(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Library => "library",
            Self::Tasks => "tasks",
            Self::Chats => "chats",
            Self::Code => "code",
            Self::Artifacts => "artifacts",
            Self::Canvases => "canvases",
            Self::Socials => "socials",
            Self::Bots => "bots",
        }
    }

    /// The word the apps row and the icon's tooltip say, in the window's
    /// language. (The chord on the tooltip's second line is its slot's, not
    /// the view's: `ExploreView::rail_shortcut`.)
    pub fn label(self) -> &'static str {
        self.label_in(crate::format::lang())
    }

    /// The same word in `lang`. **Every mode keyed**: the four that were
    /// English literals reuse the rows the accessibility names already had
    /// (the apps row made them a new surface's words — PLAN.final P2).
    pub fn label_in(self, lang: koru_i18n::Lang) -> &'static str {
        use koru_i18n::{Key, t};
        match self {
            Self::Home => t(lang, Key::HomeTitle),
            Self::Library => t(lang, Key::LibraryTitle),
            Self::Tasks => t(lang, Key::A11yTasksHeading),
            Self::Chats => t(lang, Key::ChatsTitle),
            Self::Code => koru_i18n::code::t(lang, koru_i18n::code::Key::Title),
            Self::Artifacts => t(lang, Key::ArtifactsTitle),
            Self::Canvases => t(lang, Key::CanvasesTitle),
            Self::Socials => koru_i18n::socials::t(lang, koru_i18n::socials::Key::Title),
            Self::Bots => t(lang, Key::BotsTitle),
        }
    }

    // **No `shortcut()` here.** A view has no digit of its own: `Alt+1` is
    // the first slot down the rail, whatever the person put there (the user,
    // 2026-11-03), so the chord is asked of the rail —
    // `ExploreView::rail_shortcut` — not of the view. Home's `Alt+H` is the
    // registry's `ShowHome`.

    /// Every mode, in the rail's **default** order — the person can reorder
    /// it (`sidebar::rail_order`). Adding a mode is one entry here rather
    /// than four widths to keep in step.
    pub const ALL: [Self; 9] = [
        Self::Home,
        Self::Library,
        Self::Tasks,
        Self::Chats,
        Self::Code,
        Self::Artifacts,
        Self::Canvases,
        Self::Socials,
        Self::Bots,
    ];

    /// Whether this build shows the mode (`koru_features`,
    /// guide/contributing/FEATURE-FLAGS.md): Code with `koru_features::code()`
    /// (nightly and local dev builds by default, hidden on stable/beta),
    /// Tasks with tasks, Chats with Koru AI, Artifacts with agent views,
    /// Canvases with canvas, Socials with socials, Bots where agents and Koru
    /// AI both are — never behind agent views (`crate::bots::shown`). The
    /// Library always. Home while `koru_features::HOME_SHOWN` says so — hidden
    /// for now (2026-11-03).
    pub fn shown_in_product(self) -> bool {
        match self {
            Self::Home => koru_features::home(),
            Self::Library => true,
            Self::Tasks => koru_features::tasks(),
            Self::Chats => koru_features::ai(),
            Self::Code => koru_features::code(),
            Self::Artifacts => koru_features::agent_views(),
            Self::Canvases => koru_features::canvas(),
            Self::Socials => koru_features::socials(),
            Self::Bots => crate::bots::shown(),
        }
    }

    /// [`ALL`](Self::ALL) minus the modes this build hides, in the same
    /// order: the rail's **default** order. A hidden mode leaves no gap: the
    /// icons close up, and the digits with them — a hidden view takes no
    /// slot, so `Alt+3` is whatever sits third.
    ///
    /// **Test-only now.** The icons, their rects, the hit test and the
    /// accessibility tree are built from the person's order
    /// (`sidebar::rail_order::RailOrder::visible`, which filters the same
    /// way); the suites compare against this default.
    #[cfg(test)]
    pub fn visible() -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|mode| mode.shown_in_product())
            .collect()
    }

    /// A stored token, or `None` for one this build does not know — which
    /// reopens on the Library rather than guessing. `documents` and `files`
    /// are the two modes the Library replaced; both read as it, so a saved
    /// session or rail order from before reopens where it was.
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "home" => Some(Self::Home),
            "library" | "documents" | "files" => Some(Self::Library),
            "tasks" => Some(Self::Tasks),
            "chats" => Some(Self::Chats),
            // C3: saved `agents` rail entries map directly to `Code` so nobody's
            // order or `Alt+N` slot moves.
            "code" | "agents" => Some(Self::Code),
            "artifacts" => Some(Self::Artifacts),
            "canvases" => Some(Self::Canvases),
            "socials" => Some(Self::Socials),
            "bots" => Some(Self::Bots),
            _ => None,
        }
    }
}

/// The single open rail menu or the library heading action menu.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum PopoverKind {
    Help,
    /// The current workspace menu, also opened by `Ctrl+Alt+W`.
    Summary,
    /// Profiles on this computer, also opened by `Ctrl+Alt+P`.
    Profiles,
    /// The compact action menu at the right end of the library heading.
    LibraryActions,
}

/// The pane's open popover.
///
/// **A floating panel, not a section that pushes the library down.** It was the
/// latter first, and the list jumping 180px every time you glanced at the
/// workspace name is what decided it — a menu should cover what is under it and
/// give it back, which is what every other menu in the app already does.
///
/// `None` is the common case and costs nothing, the same shape `MainView::menu`
/// has.
///
/// ## It outlives being shut
///
/// A popover that vanished on the frame it was dismissed would have nothing to
/// fade, so `closing` keeps it in `Some` until its fade reaches zero. Everything
/// that takes input therefore asks [`ExploreView::live`] rather than
/// `popover.is_some()` — a menu on its way out must not answer for a click meant
/// for what is behind it, which is precisely the bug an "is it there" test would
/// miss.
#[derive(Clone)]
struct Popover {
    kind: PopoverKind,
    /// Which row the pointer or the keyboard is on.
    hover: Option<usize>,
    /// Offset of the scrollable item band between the fixed heading and footer.
    scroll: f32,
    /// 0 gone, 1 fully open. Eased, so the chevron and the panel move together
    /// off one number.
    progress: f32,
    /// When the current fade began and the progress it began from. `None` at
    /// rest — and that is what [`ExploreView::popover_animating`] reports, so
    /// the shell's fast wake-up ends on its own (ADR-26).
    fade: Option<(Instant, f32)>,
    /// On its way out. Dropped entirely when `progress` reaches 0.
    closing: bool,
    /// Where the slide between the pages is: 0 the main page, 1 Profiles.
    page: f32,
    /// When the current slide began and the page it began from. `None` at rest,
    /// for the same reason `fade` is.
    slide: Option<(Instant, f32)>,
    /// The control whose element allocation anchors this panel.
    anchor: PopoverAnchor,
}

/// Where the who/where popover hangs.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum PopoverAnchor {
    HelpRail,
    /// Beside the library heading action.
    Heading,
    /// Beside the rail's profile square, its foot level with the square's.
    Rail,
    /// Beside the rail's `…` under the workspace squares, aligned to its top.
    WorkspaceRail,
    /// At the mouse: Ctrl+Alt+W's quick switcher opens where the pointer is
    /// (2026-11-10), its corner on [`ExploreView::switcher_at`].
    Pointer,
}

impl Popover {
    /// Whether `kind` is the page showing.
    fn showing(&self, kind: PopoverKind) -> bool {
        self.kind == kind
    }
}

/// The page value the popover slides to for `kind`.
fn page_of(kind: PopoverKind) -> f32 {
    if kind == PopoverKind::Profiles {
        1.0
    } else {
        0.0
    }
}

/// One row of an open popover, in the order it is listed.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum PopoverRow {
    Help(help::Action),
    WorkspaceAction(workspace_menu_elements::MenuAction),
    WorkspaceNotice,
    /// **The Unassigned group** at the top of the Workspace menu (root-catalog
    /// §3.6): an index into the controller's unassigned list. The row opens
    /// Manage on it; its two actions follow it as rows of their own.
    Unassigned(usize),
    UnassignedMove(usize),
    /// Only for a workspace from a deleted Profile this device can restore.
    UnassignedRestore(usize),
    /// **In the Trash here, still in the account** (trash-recovery): an
    /// index into the controller's list for this window's Profile. The row
    /// says what it is and does nothing; its one action follows it.
    TrashedInAccount(usize),
    /// *Restore to {Profile}*: the controller's question, then the restore.
    TrashedRestoreTo(usize),
    /// Workspace heading with a separate Manage workspaces target.
    WorkspacesHeading,
    /// The one line an empty Profile's list shows (§3.10): furniture, like
    /// the notice.
    WorkspacesEmpty,
    /// An index into the open Profile's workspace list. The row switches; the
    /// gear that shows on hover opens the Manage tab on it.
    Workspace(usize),
    /// The Profile heading's Manage profiles control.
    ProfilesHeading,
    ProfileAction(popover_elements::profiles::MenuAction),
    /// An index into the profile list — **every** profile the machine knows.
    /// The row switches to it; the gear that shows on hover opens the Manage
    /// tab on it.
    Profile(usize),
    /// A mode-dependent action from the library heading's `…` menu.
    LibraryAction(actions::Action),
}

impl PopoverRow {
    /// Whether the keyboard may land on it. A heading with nothing to press
    /// is furniture: *WORKSPACES · n* and *PROFILES · n* are skipped; the
    /// foot (its `+`) is a stop.
    fn selectable(self) -> bool {
        !matches!(self, Self::WorkspaceNotice | Self::WorkspacesEmpty)
    }
}

/// Which part of a popover row a point is on.
///
/// A row is one target with, at most, one control at its trailing end — a
/// workspace's or profile's gear, the heading's ⋯. The press and the hover
/// both read this, so the gear a hover shows is the gear a press hits.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum PopoverPart {
    /// The row itself.
    Row,
    /// The gear at a workspace's or profile's trailing end: the Manage tab.
    Gear,
    Pin,
}

/// What the sync icon says, from the Agent's account state for the open
/// Profile (the review's artboard: five states) and, since the root catalog
/// (Plan 2.2), from the organization sync the Agent reports per linked
/// device: four more, none of which is ever "up to date" while an eligible
/// root unit is unapplied.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum SyncStatus {
    /// No cloud for this Profile: muted.
    #[default]
    NotSetUp,
    UpToDate,
    /// Connecting, or a Profile the Agent is still receiving: the accent.
    Syncing,
    /// A cloud that exists and cannot be reached: a grey dot.
    Offline,
    /// Failed, cancelled, or waiting for consent: a red dot.
    NeedsAttention,
    /// Root units or a placement from another device have not all arrived.
    Pending,
    /// This device's own sync setting keeps the organization here (Q5's
    /// "waiting for your switch").
    PausedBySettings,
    /// A Workspace's stored sync choice is above its Profile's ceiling.
    BlockedByMismatch,
    /// Another device holds part of the organization back for privacy.
    Held,
}

impl SyncStatus {
    pub fn key(self) -> koru_i18n::Key {
        match self {
            Self::NotSetUp => koru_i18n::Key::SyncNotSetUp,
            Self::UpToDate => koru_i18n::Key::SyncUpToDate,
            Self::Syncing => koru_i18n::Key::SyncSyncing,
            Self::Offline => koru_i18n::Key::SyncOffline,
            Self::NeedsAttention => koru_i18n::Key::SyncNeedsAttention,
            Self::Pending => koru_i18n::Key::SyncPending,
            Self::PausedBySettings => koru_i18n::Key::SyncPausedBySettings,
            Self::BlockedByMismatch => koru_i18n::Key::SyncBlockedByMismatch,
            Self::Held => koru_i18n::Key::SyncHeld,
        }
    }

    /// The sentence behind an organization reading, for a reader; `None`
    /// for the account-derived states, whose words stand alone.
    pub fn hint(self) -> Option<koru_i18n::Key> {
        match self {
            Self::Pending => Some(koru_i18n::Key::SyncPendingHint),
            Self::PausedBySettings => Some(koru_i18n::Key::SyncPausedBySettingsHint),
            Self::BlockedByMismatch => Some(koru_i18n::Key::SyncBlockedByMismatchHint),
            Self::Held => Some(koru_i18n::Key::SyncHeldHint),
            Self::NotSetUp
            | Self::UpToDate
            | Self::Syncing
            | Self::Offline
            | Self::NeedsAttention => None,
        }
    }

    fn from_organization(reading: organization_sync::OrganizationSync) -> Self {
        use organization_sync::OrganizationSync as Reading;
        match reading {
            Reading::UpToDate => Self::UpToDate,
            Reading::Pending => Self::Pending,
            Reading::Held => Self::Held,
            Reading::PausedBySettings => Self::PausedBySettings,
            Reading::BlockedByMismatch => Self::BlockedByMismatch,
        }
    }
}

/// One caret mid-turn.
///
/// `progress` is 0 pointing right (shut) to 1 pointing down (open), which is a
/// quarter turn of one glyph rather than two glyphs swapped — the same trick the
/// header's chevron uses, and the reason either can be partway.
struct Turn {
    node: NodeId,
    progress: f32,
    /// When this turn began and the progress it began from. Elapsed time against
    /// a duration, never a per-frame step, or a dropped frame strands it.
    started: Instant,
    from: f32,
    /// Where it is going: 1 opening, 0 shutting.
    to: f32,
}

/// A manifest row the pointer has hold of.
///
/// Seeded on a press over a document or file row and **latent** until the
/// pointer crosses [`DRAG_ARM_PX`]: under that, the release is a click (it
/// opens the node, or toggles the selection under Ctrl). Past it, the drag
/// [`arms`](Self::armed): the carried rows lift and follow the pointer while
/// their neighbours slide, the way a tab reorder does.
///
/// `index` is the grab row's current slot and follows it as the cache reorders,
/// so hit-testing and the drop-zone math read a cache that already reflects the
/// last swap. The carried set is a snapshot of the selection at arm time (plus
/// the grab), so a Ctrl-built multi-select moves together.
struct RowDrag {
    /// The row under the pointer that began the drag.
    grab: NodeId,
    /// Where the grab row currently sits in `rows`. Follows the reorder.
    index: usize,
    /// The press's offset into the row, so the block travels from the point it
    /// was grabbed rather than snapping its top edge under the cursor.
    grab_dy: f32,
    /// The press's `y`, for the arm threshold and to anchor the block.
    origin_y: f32,
    /// When the press began, for the held-press cursor reveal.
    pressed_at: Instant,
    /// Where the pointer is now, in window space. Also drives auto-scroll.
    y: f32,
    /// The column rect at the last move, for edge-band auto-scroll.
    area: Rect,
    /// Whether the threshold has been crossed. False until it is.
    armed: bool,
    /// Whether the press is selection-only (Ctrl or Shift). Only the no-arm
    /// release reads it; a plain click still opens its row.
    select_only: bool,
    /// What a plain click on this row means, decided at press time.
    click: ClickAction,
    /// The nodes being carried, snapshotted at arm time. Empty until then, so
    /// a latent drag costs nothing.
    carried: HashSet<NodeId>,
    /// The carried roots in document order. Kept separately because a
    /// multi-drag projects all of them into the grab row's single visual slot.
    carried_order: Vec<NodeId>,
    /// Entries that actually travel, including descendants inside each
    /// carried root. Distinct from `carried_order.len()`: one selected root can
    /// visibly carry several documents beneath it.
    item_count: usize,
    /// The last drop zone applied, so a relocate only happens when it changes.
    last: Option<DropTarget>,
    /// A collapsed node the pointer is resting on as a Nest target: held past
    /// [`SPRING_OPEN_SECS`] it springs open. The wait is the shared one
    /// (`koru_ui::tree_drag`), the tasks rail's too.
    spring: koru_ui::tree_drag::SpringOpen<NodeId>,
}

/// The part of `F6`'s focus the column draws a ring for: an apps-row chip
/// or a floor control (`mainview/chrome_focus.rs`). The window decides where
/// the keyboard is; the column only paints it.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ExploreChromeFocus {
    RailOverflow,
    Workspace(Option<WorkspaceId>),
    /// The `…` under the workspace squares.
    WorkspaceMenu,
    App(usize),
    Pin(koru_settings::pins::PinId),
    PinOverflow,
    RailHelp,
    RailSettings,
    RailProfile,
}

/// Every rect in a workspace row of the switcher, derived from the row alone.
///
/// See [`ExploreView::workspace_row_parts`]: the workspace row's element,
/// laid out, read back.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct WorkspaceRowParts {
    /// The rounded tile carrying the workspace's colour and emoji.
    pub chip: Rect,
    /// What is left for the name, before the trailing lane.
    pub name: Rect,
    /// The workspace's Manage gear, before the pin control.
    pub trailing: Rect,
    /// The separate pin/unpin control at the right edge.
    pub pin: Rect,
}

/// A row pinned to the floor of the column, below the library.
///
/// **A list, not a special case.** The column's standing places, as against
/// the library's contents. They are reserved out of the rows' band, so the
/// library scrolls *above* them, and adding one grows the stack upward without
/// a second draw path. Trash is the one row (back since 2026-11-18, after E63
/// had moved it to a floor menu that no longer carries it); the Trash tab
/// names itself through [`ExploreView::set_footer_active`].
///
/// They are ordinary nav rows: no separator, no panel, the same hover fill and
/// the same icon lane as a document row. A band with a rule over it would read
/// as a different kind of thing, which is the opposite of what they are.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum FooterRow {
    Trash,
}

/// Stable-within-the-window keys for schedule presentation rows. A fired run
/// also appears in the Runs section, so neither its RunId nor the ScheduleId
/// alone can be used as a unique tree row identity.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum ScheduleNode {
    Schedule(koru_delegate_core::ScheduleId),
    Rule(koru_delegate_core::ScheduleId),
    Next(koru_delegate_core::ScheduleId),
    Owner(koru_delegate_core::ScheduleId),
    State(koru_delegate_core::ScheduleId),
    Run(koru_delegate_core::ScheduleId, koru_delegate_core::RunId),
    Catalog,
}

/// Every rect inside a library row. See [`ExploreView::row_parts`].
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct RowParts {
    /// Zero-sized for a leaf, so clicking where a caret would be does not
    /// expand nothing. **The icon's slot** on a Documents row (the review's
    /// note, Notion's shape): the chevron replaces the icon while the
    /// pointer is on the row, so the row keeps a file row's padding. Only an
    /// Agents row with children keeps a lane of its own, left of its icon.
    pub caret: Rect,
    pub icon: Rect,
    /// Zero-width when no priority is set; otherwise between icon and title.
    pub priority: Rect,
    /// What is left for the label, between the icon and the note lane (or the
    /// `…` when the row has no note).
    pub label: Rect,
    /// The note glyph at the right of a file row that has one. **Zero-sized
    /// when the row has no note**, so hit-testing it answers nothing.
    pub note: Rect,
    /// The `+` that makes a document inside this one, left of the `…`.
    /// Drawn on hover on a Documents row; **its width is reserved always**
    /// there, and zero-sized on every other row.
    pub plus: Rect,
    /// The `…` that opens this row's menu. Drawn on hover; **its width is
    /// reserved always.**
    pub dots: Rect,
}

/// An open Koru AI chat rendered as a live session child row under its worktree
/// in the Code navigator (matching Frame 5 of `koru-code-experience.pen`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeWorktreeChatEntry {
    pub chat_id: koru_chats_ui::ChatId,
    pub title: String,
    pub provider_id: String,
    pub state: crate::code::worktree_view::WorktreeSessionState,
}

#[derive(Default)]
pub struct ExploreView {
    /// The workspace's attached disk folders, flattened — drawn as rows of
    /// this tree in the Library ([`push_directory_rows`](Self::push_directory_rows)).
    pub directory_tree: super::directory_tree::Tree,
    /// Each external row's node, to its index in `directory_tree.rows`. A
    /// node here is a presentation identity, never a document's.
    external_nodes: HashMap<NodeId, usize>,
    floating: bool,
    mode: NavigatorMode,
    /// Which rail control the pointer is on, if any.
    rail_hover: Option<apps_rail::Hit>,
    /// The order the rail's views sit in, which the person drags
    /// (`sidebar::rail_order`, `apps_rail_drag`).
    rail_order: RailOrder,
    /// A view's square held by the pointer.
    rail_drag: Option<apps_rail_drag::RailDrag>,
    pub(crate) mini_app_pins: Vec<koru_settings::pins::Pin>,
    pub(crate) pins_busy: bool,
    pub(crate) pins_menu_needed: bool,
    pin_drag: Option<apps_rail_drag::PinDrag>,
    pin_slides: TabSlides,
    pin_move: Option<(koru_settings::pins::PinId, koru_settings::pins::Placement)>,
    workspace_drag: Option<apps_rail_drag::workspaces::WorkspaceDrag>,
    workspace_slides: TabSlides,
    /// The slide the rail's views ride when the order changes under them —
    /// the tab strip's own.
    rail_slides: TabSlides,
    /// Which part of the hovered popover row the pointer is on — the gear,
    /// the ⋯, a toolbar control — so the draw lights the control a press
    /// would hit. `None` while the pointer is off the popover.
    popover_part: Option<PopoverPart>,
    /// Which chrome control `F6` has the keyboard on, as the window tells it
    /// before each frame.
    chrome_focus: Option<ExploreChromeFocus>,
    /// Whether the Agent reports a Profile Cloud holds.
    cloud_subscribed: bool,
    /// The Agent's last account state, which the sync icon and your card's
    /// subtitle read for the open Profile ([`sync_status`](Self::sync_status)).
    account: Option<koru_agent_wire::AccountState>,
    /// The Agent's last organization sync status (root-catalog Plan 2.2),
    /// folded to one reading per Profile and Workspace; the sync icon and
    /// the Workspace menu's rows read it ([`organization_sync`]).
    organization: organization_sync::OrganizationReadings,
    /// Devices besides this one that hold the Profile: the summary's *Link a
    /// device* row says *n linked* (frame 6A).
    linked_count: usize,
    /// Home's nav: Inbox, Today, Upcoming and the recents (`home_nav.rs`).
    home_nav: home_nav::HomeNav,
    /// The tasks mode's content. Composed rather than a second view, because
    /// the header, the mode row and the column's own fill are the same in all
    /// three modes — a sibling would have to be handed all of them.
    rail: rail::TasksRail,
    /// Whether the artifacts column's reader has been started. The
    /// container starts it the first time the column is shown, because it is
    /// the only thing that knows this window's `--root` — and a column
    /// nobody has opened dials nothing.
    artifacts_started: bool,
    /// The artifacts mode's content, composed for the rail's reason.
    ///
    /// **It performs what it offers.** The rail reports a request because it
    /// cannot open a tab; this one registers a file and asks the gateway for
    /// a provenance walk through its own client, so its presses answer
    /// `true`/`false` and the container routes nothing.
    artifacts: koru_artifacts_ui::ArtifactsSurface,
    /// Whether the Chats view's reader has been started — the first time it
    /// is shown, by the container, which knows this window's `--root`.
    chats_started: bool,
    /// The Chats mode's content, composed for the rail's reason. Unlike the
    /// artifacts column it reports what it cannot do itself — open a tab,
    /// start a chat, ask before a delete — as [`Outcome`]s.
    chats: koru_chats_ui::ChatsSurface,
    /// The Bots mode's content (Bots P1.8). It asks the Bot service only
    /// while it is shown; a Bot pressed is recorded on it for the Bot view.
    bots: crate::bots::BotsRoster,
    socials: Option<koru_socials_ui::SharedSurface>,
    /// The manifest is already the projection supplied by the Store. Keeping
    /// this small cache lets the mode buttons swap lists without another IPC
    /// round trip or a document walk.
    manifest_entries: Vec<ExploreEntry>,
    bot_instruction_pages: Option<std::sync::Arc<HashSet<uuid::Uuid>>>,
    /// Each drawn manifest row's kind token — page, canvas, file or folder —
    /// rebuilt with the rows. `Row::kind` says how a row opens (a file is
    /// selected, everything else is a tab); this says what it *is*, which the
    /// nesting rule, the row's glyph and the folder click all need.
    row_kinds: HashMap<NodeId, &'static str>,
    document_appearances: HashMap<NodeId, DocumentAppearance>,
    /// Files whose bytes this device does not hold, and the ones being fetched
    /// right now.
    ///
    /// A side table rather than a field on [`ExploreEntry`]: that type mirrors
    /// the Store's `DocumentEntry` field for field, and locality is a fact about
    /// *this device* rather than about the workspace, so it has no business in a
    /// replicated shape. Answering it means reading each file document's blob
    /// hash and comparing it against the local blob list, which is a worker's
    /// job — so it arrives here already decided, and never on the draw path.
    file_states: HashMap<NodeId, FileState>,
    // ---------------------------------------------------------- agents mode
    /// The session host's project registry, pushed by the container whenever
    /// the per-window backend delivers `BackendEvent::Projects`. Held here for
    /// the same reason `manifest_entries` is: the mode buttons swap lists
    /// without another round trip, and the catalog already arrived on the wake
    /// path — nothing here does IO.
    agent_projects: Vec<ProjectSummary>,
    /// The device's sessions, pushed on every catalog event the same way.
    agent_sessions: Vec<SessionSummary>,
    /// Whether the session host has said what projects, and what sessions,
    /// there are. Until it has, an empty list is silence and not an answer:
    /// a link to a project or a terminal is not dimmed on it
    /// (ADR-000-objectlinks).
    agent_projects_heard: bool,
    agent_sessions_heard: bool,
    /// Bridged row key → the session it names. `Row::node` carries the
    /// session's UUID bytes (the same bridge the manifest rows use for
    /// `DocumentId`), and this map is how a press converts back without
    /// guessing from depth.
    agent_session_ids: HashMap<NodeId, SessionId>,
    /// **The workspace's delegated runs**, listed under their own heading
    /// beneath the projects. A run is not a session — it outlives every
    /// session it used, and it exists on devices that never ran one — so it
    /// is its own group rather than a row among the sessions (P1.16).
    agent_runs: Vec<koru_runs_ui::RunRow>,
    agent_run_ids: HashMap<NodeId, koru_delegate_core::RunId>,
    /// **The run rows that are still working**, so the draw asks a set rather
    /// than searching the listing per row. Rebuilt with the rows, and empty
    /// on every projection but Agents — which is what keeps the turning ring
    /// off a navigator that is not showing runs.
    agent_runs_working: HashSet<NodeId>,
    /// **The run rows that are stopped and waiting for a person** — an
    /// interrupted run, which offers Resume and is doing nothing until
    /// somebody presses it. A second set rather than a flag on the first,
    /// because these rows must never contribute to
    /// [`ExploreView::runs_turning`]: a pause mark does not move, and a
    /// surface that asked for frames to redraw a still glyph would be a
    /// navigator that never goes idle.
    agent_runs_paused: HashSet<NodeId>,
    /// When the working rings started turning. **One anchor for the whole
    /// list**, so six runs turn together instead of each starting from
    /// wherever it happened to appear; `None` the moment nothing is working,
    /// which is what makes [`ExploreView::animating`] fall back to `false`.
    agent_runs_spin_started: Option<Instant>,
    /// Scheduled work is a third typed catalog in the Agents projection. Its
    /// rows arrive already localized from `ScheduleIndex`; this pane owns only
    /// tree geometry and interaction roles.
    agent_schedules: Vec<crate::schedule_index::ScheduleRow>,
    agent_schedule_state: crate::schedule_index::CatalogState,
    /// False until the index has supplied its first state. Keeps a cold
    /// Explore fixture (and a window before its first maintenance pass) from
    /// pretending it has already queried schedules.
    agent_schedules_known: bool,
    agent_schedule_ids: HashMap<NodeId, koru_delegate_core::ScheduleId>,
    /// Schedule rows whose durable lifecycle is paused. Kept separate from
    /// localized state words so icon choice never parses display text.
    agent_schedules_paused: HashSet<NodeId>,
    agent_schedule_run_ids: HashMap<NodeId, koru_delegate_core::RunId>,
    agent_schedule_metadata: HashSet<NodeId>,
    agent_schedule_metadata_ids: HashMap<NodeId, koru_delegate_core::ScheduleId>,
    /// Presentation identities for rows whose domain identity is not unique in
    /// this tree (one Run can appear under Runs and under a Schedule).
    agent_schedule_nodes: HashMap<ScheduleNode, NodeId>,
    /// Folded Agents groups. A set of its own rather than `collapsed`,
    /// because that one is pruned against the manifest or the document and
    /// captured into the session settings — a project id lives in neither, so
    /// sharing the set would forget every Agents fold on the next Documents
    /// rebuild.
    agent_collapsed: HashSet<NodeId>,
    // --------------------------------------------------------- Koru Projects
    /// Per-project Git worktree listings pushed from `MainView::code`.
    code_worktrees: HashMap<ProjectId, koru_session_protocol::WorktreeListOutcome>,
    code_discovery: HashMap<ProjectId, crate::code::refresh::Discovery>,
    code_loading: HashMap<NodeId, Instant>,
    code_retries: HashMap<NodeId, ProjectId>,
    /// Projects whose Git remote resolves to a GitHub repository (drawn with
    /// the GitHub icon in the Code navigator instead of a plain folder/branch).
    code_github_projects: HashSet<ProjectId>,
    /// Per-worktree (normalized path) diff & unpushed counts.
    code_statuses: HashMap<String, koru_session_protocol::WorktreeStatus>,
    /// Live open-chat activity & unread state keyed by chat id string.
    code_chat_activity: HashMap<String, crate::code::projection::ChatActivity>,
    /// Per-worktree inline errors keyed by normalized worktree path.
    code_row_errors: HashMap<String, String>,
    /// Bridged row key -> `(ProjectId, worktree_path)` for Code worktree rows.
    code_worktree_rows: HashMap<NodeId, (ProjectId, String)>,
    /// Recorded chat title for each Code worktree row, so quick-filtering in
    /// Code mode also finds worktrees by their chat's name.
    code_worktree_chat_titles: HashMap<NodeId, String>,
    /// Worktree rows whose agent is waiting on the user (`NeedsYou`).
    code_worktree_needs_you: HashSet<NodeId>,
    /// Worktree rows with an unseen finished reply (`Unread`).
    code_worktree_unread: HashSet<NodeId>,
    /// Worktree rows representing the repository's primary/home checkout (`main`),
    /// drawn with the `HOUSE` glyph instead of `GIT_BRANCH`.
    code_worktree_home_rows: HashSet<NodeId>,
    /// Live state (`NeedsYou`, `Working`, `Idle`) per Code session child row.
    code_session_states: HashMap<NodeId, crate::code::worktree_view::WorktreeSessionState>,
    /// Provider id (`"agent-claude"`, `"agent-codex"`, `"terminal"`, …) per Code
    /// session child row, rendered in the trailing 20×18 brand badge.
    code_session_providers: HashMap<NodeId, String>,
    /// Koru AI chat child rows under worktrees/projects -> their `ChatId`.
    code_chat_session_ids: HashMap<NodeId, koru_chats_ui::ChatId>,
    /// Project/worktree AI chats (open or closed) grouped by normalized folder
    /// path (pushed from `MainView`).
    code_worktree_open_chats: HashMap<String, Vec<CodeWorktreeChatEntry>>,
    /// Cached ended/resumable session counts keyed by normalized worktree path.
    code_worktree_ended_counts: HashMap<String, usize>,
    /// Collapsed worktree summary per row: `(any_needs_you, running_provider_ids, ended_count)`.
    code_worktree_collapsed_badges: HashMap<NodeId, (bool, Vec<String>, usize)>,
    /// Informational rows under a project (e.g. *Projects need Git 2.36 or later*).
    code_info_rows: HashSet<NodeId>,
    /// User-customized manual order for worktrees (per project) and sessions
    /// (per worktree / local-folder project). Persisted device-locally.
    code_order: crate::code::order::CodeManualOrder,
    /// Hide worktrees with no active child sessions in Code mode.
    code_hide_inactive: bool,
    /// Full projected worktree keys per Git project (including hidden inactive
    /// worktrees) so manual reorders preserve hidden slots.
    code_project_full_worktrees: HashMap<ProjectId, Vec<String>>,
    /// Currently visible worktree keys per Git project.
    code_project_visible_worktrees: HashMap<ProjectId, Vec<String>>,
    /// Session row -> `(project_id, session_group_key, unified session key, depth)`.
    code_session_row_meta:
        HashMap<NodeId, (ProjectId, String, crate::code::order::CodeSessionKey, u16)>,
    /// Ordered unified session keys currently shown for each session group.
    code_group_sessions: HashMap<String, Vec<crate::code::order::CodeSessionKey>>,
    /// Quiet "N inactive hidden · Show" disclosure rows -> `(ProjectId, count)`.
    code_hidden_inactive_rows: HashMap<NodeId, (ProjectId, usize)>,
    rows: Vec<Row>,
    scroll: f32,
    /// Offset from the thumb top while the library scrollbar is grabbed.
    scroll_drag: Option<f32>,
    /// The pointer is in the scrollbar's wider hit lane.
    scrollbar_hover: bool,
    hover: Option<usize>,
    /// Which pinned footer row the pointer is on, if any.
    footer_hover: Option<FooterRow>,
    /// Which pinned row the active tab is showing, if any — the footer's
    /// counterpart to [`selected`](Self::selected).
    footer_active: Option<FooterRow>,
    /// The empty-state primary button, as laid out by the last draw.
    /// `None` when the column is not empty, or before the first frame.
    empty_cta: Option<Rect>,
    cta_hover: bool,
    /// Optional quiet inline links under the empty-state primary button
    /// (e.g. *New folder* and *Import…* in an empty Library column).
    empty_secondary: Vec<(Rect, Outcome)>,
    empty_secondary_hover: Option<usize>,
    /// The empty-state "Subscribe to Koru Cloud" button under it, when the
    /// sentence offers Cloud. Laid out by the last draw, like `empty_cta`.
    empty_subscribe: Option<Rect>,
    subscribe_hover: bool,
    /// How many items are in the Trash, as of the last [`rebuild`](Self::rebuild).
    /// **Never asked per frame** — see where it is set.
    trash_count: usize,
    pending_document_deletions: usize,
    workspace_notice: Option<String>,
    /// **The quick switcher's query** (2026-11-10): `Some` while Ctrl+Alt+W
    /// shows the workspace page as a filtered list under a search field,
    /// like the `/` menu. The field itself is the container's, which owns
    /// the keyboard; it hands each change here.
    workspace_filter: Option<String>,
    /// The quick switcher's search field, painted inside the panel by the
    /// page's own element so it is part of the floating panel (2026-11-10).
    workspace_filter_field: Option<std::rc::Rc<std::cell::RefCell<koru_ui::text_field::TextField>>>,
    /// Where the pointer was when Ctrl+Alt+W opened the quick switcher.
    switcher_at: Option<(f32, f32)>,
    /// **The visiting workspace**: the last workspace opened that is not
    /// pinned, which keeps its square after the pins while a pinned one is
    /// open, until another unpinned one takes its place (2026-11-10).
    rail_visitor: Option<WorkspaceId>,
    workspace_controller: Option<crate::manage::SharedWorkspaces>,
    workspace_waiting: Option<String>,
    /// Which row's `…` menu is open, so the button stays visible while it is.
    menu_row: Option<NodeId>,
    /// Nodes whose children are hidden. Collapsed is the *exception* so that a
    /// newly-seen node appears rather than having to be found.
    collapsed: HashSet<NodeId>,
    /// Every row's parent, **including the ones a fold is hiding**.
    ///
    /// The rows cannot answer this: a document three folds deep contributes no
    /// row at all, which is precisely the case [`reveal`](Self::reveal) exists
    /// for. Recorded from the projection, before anything is filtered, in both
    /// rebuild paths.
    parents: HashMap<NodeId, NodeId>,
    /// A row to bring into view once the rows next hold it.
    ///
    /// Two steps, not one: [`reveal`](Self::reveal) can expand the folds
    /// straight away, but the row it wants has no index until the rebuild it
    /// just made necessary has run, and no `y` until a caller offers the
    /// column's rect.
    pending_reveal: Option<NodeId>,
    /// A Collapse-all or Expand-all press waiting for the next
    /// [`rebuild`](Self::rebuild), which is the first place after the click with
    /// a `WorkspaceDoc` in hand to walk.
    pending_fold: Option<fold::Fold>,
    /// Whether the library heading's `…` actions button is under the pointer.
    actions_hover: bool,
    /// The pointer is on the Library's `+`.
    new_hover: bool,
    code_filter_hover: bool,
    code_new_hover: bool,
    bots_more_hover: bool,
    /// The row the active tab is showing, so the tree says where you are.
    selected: Option<NodeId>,
    /// The row the **keyboard** is on, which is not the same thing.
    ///
    /// `selected` follows the active tab — it says *what you have open*.
    /// This says *what you are looking at with the arrows*, and the whole point
    /// of the two being separate is that moving through the tree does not open
    /// anything. Enter is what makes the two agree.
    ///
    /// `Some` doubles as **the tree holds the keyboard**: while it does, the
    /// arrows and Enter are the tree's rather than the document's. Clicking into
    /// the document, `Escape`, or opening a row all give that back — a list that
    /// keeps the arrows after you have left it is a list that has stolen them.
    ///
    /// A `NodeId` rather than a row index, because the rows are a cache rebuilt
    /// on every change: an index would point at a different node the moment
    /// anything above it expanded.
    focus: Option<NodeId>,
    /// A focus whose row a rebuild did not hold, waiting for one that does.
    /// See [`restore_focus`](Self::restore_focus).
    focus_parked: Option<NodeId>,

    // ---------------------------------------------------- header and popovers
    /// **Every** profile on the machine, not only the open one.
    profiles: Vec<ProfileSummary>,
    current_profile: Option<ProfileId>,
    receiving_profiles: HashSet<ProfileId>,
    workspaces: Vec<WorkspaceEntry>,
    /// Every Profile's workspaces from the Store catalog, so the switcher can
    /// list a Profile that is not open. The open one reads `workspaces`.
    catalog: HashMap<ProfileId, Vec<WorkspaceEntry>>,
    profile_workspace_counts: HashMap<ProfileId, usize>,
    current: Option<WorkspaceId>,
    /// Which popover is open, and which of its rows is highlighted.
    popover: Option<Popover>,
    /// The profile menu retained behind its Help flyout. The active popover
    /// continues to own Help's existing input, scroll and accessibility.
    help_parent: Option<Popover>,
    /// Pointer anchor for the diagonal aim corridor from the Profile menu's
    /// *Help* row toward the Help flyout.
    help_aim: Option<(f32, f32)>,
    /// The Workspaces page's own text engine and shaping cache, for the
    /// frame that answers input and the accessibility tree.
    page_layout: RefCell<popover_elements::PageLayout>,
    help: help::Model,
    rail_layout: RefCell<koru_draw::el::TextCache>,
    heading_layout: RefCell<koru_draw::el::TextCache>,
    /// Carets part-way through their quarter turn, by node.
    ///
    /// **Only the ones actually moving.** A settled caret is not in here at all
    /// — its angle is implied by `expanded` — so a tree of a thousand nodes
    /// carries state for the one or two you have just clicked, and the list
    /// empties itself as they arrive. That is also what keeps
    /// [`animating`](Self::animating) honest: nothing to advance means nothing
    /// to redraw for.
    turns: Vec<Turn>,
    /// Which half of the header the pointer is on, if either.

    // ------------------------------------------------------------- drag-to-move
    /// Documents chosen with Ctrl+click or Shift+click. The same set is drawn,
    /// carried by a drag, and handed to a menu opened inside it.
    selection: HashSet<NodeId>,
    /// The fixed end of the next Shift+click range. A node id rather than an
    /// index because rebuilding the row cache can move every index.
    selection_anchor: Option<NodeId>,
    /// The quick filter's text, while it is showing (`quick_filter`).
    quick: Option<String>,
    /// The field it is typed in: the shared one-line input.
    quick_input: Option<koru_ui::text_input::TextInput>,
    /// Quick filters parked for other navigator modes so switching views
    /// preserves each view's filter until its text is deleted or Escape clears it.
    quick_parked: HashMap<NavigatorMode, (String, Option<koru_ui::text_input::TextInput>)>,
    /// Whether typing in the sidebar goes to the quick filter.
    quick_armed: bool,
    /// The filter holds the keyboard when no row can: nothing matched, so
    /// there is nowhere to land the focus ring, and Escape still has to be
    /// able to put the filter away.
    quick_holds_keyboard: bool,
    /// Rows the filter kept only because a match is inside them.
    quick_dim: HashSet<NodeId>,
    quick_matches: usize,
    /// The filter moved and the rows have not been built since.
    quick_stale: bool,
    /// *Search everywhere* was pressed, with this text.
    wants_search: Option<String>,
    /// A press on a document row, latent until it moves past `DRAG_ARM_PX`.
    drag: Option<RowDrag>,
    /// The vertical slide rows make into their new slots during a drag. Empty
    /// at rest, so an idle pane carries nothing for it.
    slides: RowSlides,
    /// When [`advance_drag`](Self::advance_drag) last ran, so auto-scroll scales
    /// by elapsed time rather than per frame. `None` until a drag arms.
    drag_tick: Option<Instant>,
    /// Set by the container while the drag is over a pane: there the drop opens
    /// the document — the pane's slot marker or split preview is the answer —
    /// so the lifted row must not follow the pointer saying "move". The tree's
    /// ghost is only honest over the tree.
    carried_hidden: bool,
}

impl ExploreView {
    pub fn set_account_state(&mut self, state: &koru_agent_wire::AccountState) -> bool {
        let receiving = state
            .enrollments
            .iter()
            .filter_map(|row| ProfileId::parse(&row.profile_id))
            .collect();
        // The nearest fact to "subscribed" the Agent reports: a Profile Cloud
        // holds. The summary's Koru Cloud row reads it.
        let subscribed = !state.cloud_profiles.is_empty();
        let changed = self.receiving_profiles != receiving
            || self.cloud_subscribed != subscribed
            || self.account.as_ref() != Some(state);
        self.receiving_profiles = receiving;
        self.cloud_subscribed = subscribed;
        self.account = Some(state.clone());
        changed
    }

    /// The Agent's organization sync status (root-catalog Plan 2.2), whole.
    /// Answers whether anything the icon or a row shows changed.
    pub fn set_root_sync(&mut self, status: &koru_agent_wire::RootSyncStatus) -> bool {
        let readings = organization_sync::OrganizationReadings::from_status(status);
        let changed = self.organization != readings;
        self.organization = readings;
        changed
    }

    /// The organization reading for `profile`: its own unit's and its
    /// Workspaces', as the Agent's linked devices reported them. `None`
    /// when no linked device has said anything.
    pub(crate) fn organization_status(
        &self,
        profile: ProfileId,
    ) -> Option<organization_sync::OrganizationSync> {
        if self.organization.is_empty() {
            return None;
        }
        let members: Vec<WorkspaceId> = if self.current_profile == Some(profile) {
            self.workspaces.iter().map(|w| w.id).collect()
        } else {
            self.catalog
                .get(&profile)
                .map(|rows| rows.iter().map(|w| w.id).collect())
                .unwrap_or_default()
        };
        self.organization.profile(profile, members)
    }

    /// One Workspace's organization reading, for its row in the menu;
    /// `None` when nothing was said about it or it is up to date, which the
    /// row does not need to say.
    pub(crate) fn workspace_organization_status(
        &self,
        workspace: WorkspaceId,
    ) -> Option<SyncStatus> {
        self.organization
            .workspace(workspace)
            .filter(|reading| *reading != organization_sync::OrganizationSync::UpToDate)
            .map(SyncStatus::from_organization)
    }

    /// What the sync icon and the chip's second line say about the open
    /// Profile: the Agent's account stage first, then the Profile's own cloud
    /// row, then — since the root catalog (Plan 2.2) — what the linked
    /// devices say about the Profile's organization. A Profile the Agent is
    /// still receiving is *Syncing*; one with no cloud row and nothing on its
    /// way is *Not set up*. An organization that is pending, paused, blocked
    /// or held is said before any claim of being up to date: catalog
    /// receipts, not document hydration, decide convergence (§7.2). A
    /// Profile with no cloud whose organization a linked device reports up
    /// to date is *Up to date* — the surviving replica's ordinary reading.
    pub fn sync_status(&self) -> SyncStatus {
        use koru_agent_wire::{AccountStage, CloudConnectionStage};
        let organization = self
            .current_profile
            .and_then(|profile| self.organization_status(profile));
        let cloud = 'cloud: {
            let Some(state) = self.account.as_ref() else {
                break 'cloud SyncStatus::NotSetUp;
            };
            match state.stage {
                AccountStage::NotConfigured
                | AccountStage::SignedOut
                | AccountStage::AwaitingAccountCreation => break 'cloud SyncStatus::NotSetUp,
                AccountStage::Unavailable => return SyncStatus::Offline,
                AccountStage::Failed | AccountStage::Cancelled => {
                    return SyncStatus::NeedsAttention;
                }
                _ => {}
            }
            let Some(profile) = self.current_profile else {
                break 'cloud SyncStatus::NotSetUp;
            };
            let id = profile.to_string();
            match state
                .cloud_profiles
                .iter()
                .find(|row| row.profile_id == id)
                .map(|row| row.stage)
            {
                Some(CloudConnectionStage::Syncing) => SyncStatus::UpToDate,
                Some(CloudConnectionStage::Connecting) => SyncStatus::Syncing,
                Some(CloudConnectionStage::Retrying) => return SyncStatus::Offline,
                Some(CloudConnectionStage::WaitingForConsent) => {
                    return SyncStatus::NeedsAttention;
                }
                None if self.receiving_profiles.contains(&profile) => SyncStatus::Syncing,
                None => SyncStatus::NotSetUp,
            }
        };
        match organization {
            Some(reading) if reading != organization_sync::OrganizationSync::UpToDate => {
                SyncStatus::from_organization(reading)
            }
            Some(_) if cloud == SyncStatus::NotSetUp => SyncStatus::UpToDate,
            _ => cloud,
        }
    }

    /// How many devices besides this one hold the Profile — what the
    /// summary's *Link a device* row prints. Answers whether it changed.
    pub fn set_linked_count(&mut self, count: usize) -> bool {
        let changed = self.linked_count != count;
        self.linked_count = count;
        changed
    }
    pub fn new() -> Self {
        Self::default()
    }

    // Unconstructed since the ADR-262 move made dead code visible; a later wave of
    // the app-shell migration deletes or revives it.
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn navigator_mode(&self) -> NavigatorMode {
        self.mode
    }

    /// The manifest kind a drawn row is — page, canvas, file or folder — or
    /// `None` for a row the manifest did not build.
    #[cfg(test)]
    pub fn row_kind(&self, node: NodeId) -> Option<&'static str> {
        self.row_kinds.get(&node).copied()
    }

    /// **What the Library is called where a person reads it**: the open
    /// workspace's own name — the column is exactly that workspace's contents
    /// (the user, 2026-12-02) — or the mode's word while no workspace is open.
    /// Every other mode is its own word.
    pub fn heading_label(&self) -> String {
        if self.mode == NavigatorMode::Library
            && let Some(name) = self.current_workspace_name()
        {
            return name.to_owned();
        }
        self.mode.label().to_owned()
    }

    /// The open workspace's name, when there is one and it has a name.
    pub fn current_workspace_name(&self) -> Option<&str> {
        let current = self.current?;
        self.workspaces
            .iter()
            .find(|entry| entry.id == current)
            .map(|entry| entry.name.as_str())
            .filter(|name| !name.trim().is_empty())
    }

    pub fn show_library(&mut self) {
        self.set_navigator_mode(NavigatorMode::Library);
    }

    pub fn show_tasks(&mut self) {
        self.set_navigator_mode(NavigatorMode::Tasks);
    }

    pub fn show_home(&mut self) {
        self.set_navigator_mode(NavigatorMode::Home);
    }

    pub fn home_nav_mut(&mut self) -> &mut home_nav::HomeNav {
        &mut self.home_nav
    }

    pub fn show_artifacts(&mut self) {
        self.set_navigator_mode(NavigatorMode::Artifacts);
    }

    pub fn show_chats(&mut self) {
        self.set_navigator_mode(NavigatorMode::Chats);
    }

    pub fn show_socials(&mut self) {
        self.set_navigator_mode(NavigatorMode::Socials);
    }

    pub fn show_bots(&mut self) {
        self.set_navigator_mode(NavigatorMode::Bots);
    }

    /// Whether the Bots roster is what is showing.
    pub fn showing_bots(&self) -> bool {
        self.mode == NavigatorMode::Bots
    }

    /// Give the Bots roster its link to the Bot service, once — the first
    /// time it is shown, by the container, which knows this window's `--root`.
    pub fn start_bots(&mut self, root: Option<std::path::PathBuf>) {
        self.bots.start(root);
    }

    pub fn bots_mut(&mut self) -> &mut crate::bots::BotsRoster {
        &mut self.bots
    }

    /// The roster, to read: which Bot a conversation is (Bots P1.8 S4).
    pub fn bots(&self) -> &crate::bots::BotsRoster {
        &self.bots
    }

    /// Whether the roster owes an answer — the one reason the container
    /// keeps a wake clock for it.
    pub fn bots_awaiting(&self) -> bool {
        self.bots.awaiting()
    }

    /// Build dirty-region GPU patches for working Bot faces in the shown Bots
    /// sidebar, or `None` to fall back to a full frame redraw.
    pub fn ambient_bots_face_patches(
        &mut self,
        area: Rect,
        engine: &mut TextEngine,
        scale_zoom: f64,
        viewport_w: u32,
        viewport_h: u32,
    ) -> Option<Vec<koru_workspace_host::AmbientPatch>> {
        if self.mode != NavigatorMode::Bots || self.current.is_none() || self.floating {
            return Some(Vec::new());
        }
        self.bots.set_lang(crate::format::lang());
        let band = self.above_footer(area);
        let top = self.rows_top(area);
        self.bots.ambient_face_patches(
            band,
            top,
            pane_fill(),
            engine,
            scale_zoom,
            viewport_w,
            viewport_h,
        )
    }

    pub fn showing_socials(&self) -> bool {
        self.mode == NavigatorMode::Socials
    }

    pub fn socials(&self) -> Option<koru_socials_ui::SharedSurface> {
        self.socials.clone()
    }

    /// One authoring surface is shared by the navigator and its main tab.
    pub fn ensure_socials(
        &mut self,
        root: Option<std::path::PathBuf>,
    ) -> koru_socials_ui::SharedSurface {
        self.socials
            .get_or_insert_with(|| {
                let mut surface = koru_socials_ui::Surface::new(root);
                surface.set_browser_opener(koru_window::open_uri);
                std::rc::Rc::new(std::cell::RefCell::new(surface))
            })
            .clone()
    }

    fn socials_outcome(outcome: koru_socials_ui::NavigationOutcome) -> Outcome {
        match outcome {
            koru_socials_ui::NavigationOutcome::Ignored => Outcome::Ignored,
            koru_socials_ui::NavigationOutcome::Changed => Outcome::Consumed,
            koru_socials_ui::NavigationOutcome::Open => Outcome::OpenSocials,
        }
    }

    /// Give the Chats view its reader, once — and ask for the list, because
    /// the view boots when it is first shown.
    pub fn start_chats(&mut self, root: Option<std::path::PathBuf>) {
        if self.chats_started {
            return;
        }
        self.chats_started = true;
        // Started in place, not replaced: a `Ctrl+Shift+E` that arrived before
        // the reader did is remembered on this surface.
        self.chats.start(root);
        self.chats.refresh();
    }

    /// The Chats view as it stands — read by a Koru chat link to tell whether
    /// the chat it names is this window's.
    pub fn chats(&self) -> &koru_chats_ui::ChatsSurface {
        &self.chats
    }

    pub fn chats_mut(&mut self) -> &mut koru_chats_ui::ChatsSurface {
        &mut self.chats
    }

    /// Whether a Chats row's ring is turning (koru-ai D83) — the one reason
    /// the view asks for frames.
    pub fn chats_turning(&self) -> bool {
        self.chats.animating()
    }

    /// Whether the Chats view is what is showing.
    pub fn showing_chats(&self) -> bool {
        self.mode == NavigatorMode::Chats
    }

    /// Whether the Code / Projects view is what is showing.
    pub fn showing_code(&self) -> bool {
        self.mode == NavigatorMode::Code
    }

    /// Whether the Chats view owes an answer — the one reason the container
    /// keeps a wake clock for it.
    pub fn chats_awaiting(&self) -> bool {
        self.chats.awaiting()
    }

    /// **Show the Chats view on one chat, with the keyboard on it** — what
    /// `Ctrl+Shift+E` in an AI chat tab means. The mode switch and the
    /// surface's reveal in one call, so `rows_top` stays this pane's
    /// arithmetic.
    ///
    /// `false` when the list does not hold the chat yet; the surface lands on
    /// it when the list that does arrives.
    pub fn reveal_chat(&mut self, chat: koru_chats_ui::ChatId, area: Rect) -> bool {
        self.show_chats();
        let top = self.rows_top(area);
        self.chats.reveal(chat, self.above_footer(area), top)
    }

    /// Where the container's rename field goes over a chat's row in the
    /// Chats view, in window coordinates (koru-ai D89): the row's text area
    /// to its end pad, widened by the field's own text pad so the typed
    /// text starts where the title did. `None` when the view is not showing
    /// or the row is scrolled out of it.
    pub fn chat_label_rect(&self, area: Rect, chat: koru_chats_ui::ChatId) -> Option<Rect> {
        if self.mode != NavigatorMode::Chats {
            return None;
        }
        let inner = self.content_area(area);
        self.chats
            .rename_rect(inner, self.rows_top(area), chat, koru_ui::text_field::PAD)
    }

    /// The chat under a point in the Chats view — what `F2` renames.
    pub fn chat_at(&mut self, area: Rect, x: f32, y: f32) -> Option<koru_chats_ui::ChatId> {
        if self.mode != NavigatorMode::Chats {
            return None;
        }
        let top = self.rows_top(area);
        self.chats.chat_at(self.above_footer(area), top, x, y)
    }

    /// What the Chats surface asked for on the press or key just handled,
    /// as the outcome the container answers.
    fn chats_outcome(&mut self) -> Outcome {
        if let Some(chat) = self.chats.take_wants_open() {
            return Outcome::OpenAiChat(chat);
        }
        // A row's own buttons (D86): its pin, and its ⋯ — the menu a
        // right-click opens, under the button.
        if let Some((chat, pinned)) = self.chats.take_wants_pin() {
            return Outcome::PinAiChat(chat, pinned);
        }
        if let Some((chats, at)) = self.chats.take_wants_menu() {
            return Outcome::AiChatMenu { chats, at };
        }
        if self.chats.take_wants_new() {
            return Outcome::NewAiChat;
        }
        let chats = self.chats.take_wants_delete();
        if !chats.is_empty() {
            return Outcome::DeleteAiChats(chats);
        }
        Outcome::Consumed
    }

    /// Give the artifacts column its reader, once.
    pub fn start_artifacts(&mut self, root: Option<std::path::PathBuf>) {
        if self.artifacts_started {
            return;
        }
        self.artifacts_started = true;
        self.artifacts = koru_artifacts_ui::ArtifactsSurface::new(root);
    }

    /// The artifacts column as it stands. **Test-only, and marked so**: the
    /// container drives it through `artifacts_mut`, and a public reader with
    /// no caller outside the suite is dead code that reads as API — the rail
    /// carries the same gate for the same reason.
    #[cfg(test)]
    pub fn artifacts(&self) -> &koru_artifacts_ui::ArtifactsSurface {
        &self.artifacts
    }

    pub fn artifacts_mut(&mut self) -> &mut koru_artifacts_ui::ArtifactsSurface {
        &mut self.artifacts
    }

    /// Whether the artifacts column is what is showing.
    pub fn showing_artifacts(&self) -> bool {
        self.mode == NavigatorMode::Artifacts
    }

    /// **Show the artifacts column on one version, with the keyboard on it.**
    ///
    /// The seam `Ctrl+Shift+E` on a result tab reaches: the mode switch and
    /// the surface's own reveal in one call, so `rows_top` — where this
    /// column's rows begin — stays this pane's arithmetic rather than the
    /// container's.
    ///
    /// `false` when the catalog holds no such version yet; the column is
    /// still showing, and the caller decides what to do about the keyboard.
    pub fn reveal_artifact(
        &mut self,
        version: koru_artifacts_ui::ArtifactVersionId,
        area: Rect,
    ) -> bool {
        self.show_artifacts();
        let top = self.rows_top(area);
        self.artifacts
            .reveal_version(version, self.above_footer(area), top)
    }

    /// The tasks rail, for the container to push counts and lists into and to
    /// read the selection back out of.
    pub fn rail(&self) -> &rail::TasksRail {
        &self.rail
    }

    pub fn rail_mut(&mut self) -> &mut rail::TasksRail {
        &mut self.rail
    }

    /// Whether the tasks rail is what the column is showing.
    pub fn showing_tasks(&self) -> bool {
        self.mode == NavigatorMode::Tasks
    }

    pub fn showing_home(&self) -> bool {
        self.mode == NavigatorMode::Home
    }

    /// Where the rail's rows begin — the same floor the library's rows use, so
    /// the two modes start on the same line under the mode row.
    pub fn rail_top(&self, area: Rect) -> f32 {
        self.rows_top(area)
    }

    /// Show the Agents catalog. `Ctrl+Shift+E` on a run tab is its caller in
    /// the container: revealing a run means this column, on that run's row.
    pub fn show_agents(&mut self) {
        self.set_navigator_mode(NavigatorMode::Code);
    }

    /// Resolve the Code tree worktree node for `(project, folder)` using the
    /// same most-specific worktree placement rule as `project_code`.
    fn code_worktree_node_for_folder(
        &self,
        project: ProjectId,
        folder: Option<&str>,
    ) -> Option<NodeId> {
        let koru_session_protocol::WorktreeListOutcome::Worktrees { worktrees, .. } =
            self.code_worktrees.get(&project)?
        else {
            return None;
        };
        if worktrees.is_empty() {
            return None;
        }
        let ci = koru_git::platform_case_insensitive();
        let wt_paths: Vec<&str> = worktrees.iter().map(|w| w.path.as_str()).collect();
        let home_idx = worktrees.iter().position(|w| w.home).unwrap_or(0);
        let idx = folder
            .and_then(|cwd| koru_git::most_specific_containing_path(cwd, &wt_paths, ci))
            .unwrap_or(home_idx);
        Some(Self::code_worktree_node(project, &worktrees[idx].path))
    }

    /// Row `NodeId` representing a project-connected session or chat in the
    /// Code tree (preferring the live session row, then worktree, then project).
    pub fn code_item_node(
        &self,
        project: ProjectId,
        worktree_path: Option<&str>,
        session: Option<SessionId>,
    ) -> NodeId {
        if let Some(sid) = session {
            let s_node = NodeId::from_uuid(sid.as_uuid());
            if self.rows.iter().any(|r| r.node == s_node) {
                return s_node;
            }
        }
        let effective_folder = worktree_path.or_else(|| {
            session
                .and_then(|sid| self.agent_session(sid))
                .and_then(|s| s.working_directory.as_deref())
        });
        if let Some(wt_node) = self.code_worktree_node_for_folder(project, effective_folder)
            && self.rows.iter().any(|r| r.node == wt_node)
        {
            return wt_node;
        }
        let proj_node = NodeId::from_uuid(project.as_uuid());
        if self.rows.iter().any(|r| r.node == proj_node) {
            return proj_node;
        }
        session
            .map(|sid| NodeId::from_uuid(sid.as_uuid()))
            .or_else(|| self.code_worktree_node_for_folder(project, effective_folder))
            .unwrap_or(proj_node)
    }

    /// Switch to the Code view, unfold `project` (and its matching worktree, if
    /// any), rebuild the Code tree rows, and select + reveal the session,
    /// worktree, or project row.
    pub fn reveal_code_item(
        &mut self,
        project: ProjectId,
        worktree_path: Option<&str>,
        session: Option<SessionId>,
    ) -> NodeId {
        self.show_agents();
        let proj_node = NodeId::from_uuid(project.as_uuid());
        if self.mode != NavigatorMode::Code {
            return proj_node;
        }
        self.agent_collapsed.remove(&proj_node);

        let effective_folder = worktree_path.map(str::to_owned).or_else(|| {
            session
                .and_then(|sid| self.agent_session(sid))
                .and_then(|s| s.working_directory.clone())
        });
        if let Some(wt_node) =
            self.code_worktree_node_for_folder(project, effective_folder.as_deref())
        {
            self.agent_collapsed.remove(&wt_node);
        }

        // Rebuild now that any collapsed ancestors are open so the target row
        // exists in `self.rows` before `set_selected` and `focus_tree`.
        self.rebuild_agent_rows();

        let target = self.code_item_node(project, effective_folder.as_deref(), session);
        self.set_selected(Some(target));
        self.reveal(target);
        target
    }

    #[cfg(test)]
    pub fn collapse_code_node(&mut self, node: NodeId) {
        self.agent_collapsed.insert(node);
        if self.mode == NavigatorMode::Code {
            self.rebuild_agent_rows();
        }
    }

    /// Replace the session half of the Agents catalog. Returns whether the
    /// visible rows changed, so a caller can skip a repaint.
    ///
    /// Stored whatever the mode, so switching to Agents shows the catalog the
    /// window already holds; rebuilt only when Agents is the mode showing.
    pub fn set_agent_sessions(&mut self, sessions: Vec<SessionSummary>) -> bool {
        self.agent_sessions_heard = true;
        if self.agent_sessions == sessions {
            return false;
        }
        self.agent_sessions = sessions;
        if self.mode != NavigatorMode::Code {
            return false;
        }
        self.rebuild_agent_rows();
        true
    }

    /// The project half, same contract as [`set_agent_sessions`].
    ///
    /// [`set_agent_sessions`]: Self::set_agent_sessions
    pub fn set_agent_projects(&mut self, projects: Vec<ProjectSummary>) -> bool {
        self.agent_projects_heard = true;
        if self.agent_projects == projects {
            return false;
        }
        self.agent_projects = projects;
        if self.mode != NavigatorMode::Code {
            return false;
        }
        self.rebuild_agent_rows();
        true
    }

    /// Push fresh Koru Projects worktree listings, statuses, live chat activity and
    /// row errors from `MainView::code`.
    pub fn set_code_projection_inputs(
        &mut self,
        worktrees: HashMap<ProjectId, koru_session_protocol::WorktreeListOutcome>,
        discovery: HashMap<ProjectId, crate::code::refresh::Discovery>,
        statuses: HashMap<String, koru_session_protocol::WorktreeStatus>,
        chat_activity: HashMap<String, crate::code::projection::ChatActivity>,
        row_errors: HashMap<String, String>,
    ) -> bool {
        if self.code_worktrees == worktrees
            && self.code_discovery == discovery
            && self.code_statuses == statuses
            && self.code_chat_activity == chat_activity
            && self.code_row_errors == row_errors
        {
            return false;
        }
        self.code_worktrees = worktrees;
        self.code_discovery = discovery;
        self.code_statuses = statuses;
        self.code_chat_activity = chat_activity;
        self.code_row_errors = row_errors;
        if self.mode != NavigatorMode::Code {
            return false;
        }
        self.rebuild_agent_rows();
        true
    }

    /// Push the set of projects whose Git remote resolves to GitHub.
    pub fn set_code_github_projects(&mut self, projects: HashSet<ProjectId>) -> bool {
        if self.code_github_projects == projects {
            return false;
        }
        self.code_github_projects = projects;
        self.mode == NavigatorMode::Code
    }

    /// Push project/worktree AI chats (open or closed) and cached ended session
    /// counts so the Code tree can show chat rows under each worktree/project
    /// and collapsed badges.
    pub fn set_code_worktree_sessions_summary(
        &mut self,
        open_chats: HashMap<String, Vec<CodeWorktreeChatEntry>>,
        ended_counts: HashMap<String, usize>,
    ) -> bool {
        if self.code_worktree_open_chats == open_chats
            && self.code_worktree_ended_counts == ended_counts
        {
            return false;
        }
        self.code_worktree_open_chats = open_chats;
        self.code_worktree_ended_counts = ended_counts;
        if self.mode != NavigatorMode::Code {
            return false;
        }
        self.rebuild_agent_rows();
        true
    }

    /// Open AI chat id for a Code session child row, if this row is a chat.
    pub fn code_chat_session_id(&self, node: NodeId) -> Option<koru_chats_ui::ChatId> {
        self.code_chat_session_ids.get(&node).copied()
    }

    /// `(ProjectId, worktree_path)` for a Code worktree row.
    pub fn code_worktree_at(&self, node: NodeId) -> Option<(ProjectId, &str)> {
        self.code_worktree_rows
            .get(&node)
            .map(|(pid, path)| (*pid, path.as_str()))
    }

    /// Restore device-local Projects sidebar manual ordering and filter state
    /// from `Settings`.
    pub fn restore_code_sidebar_state(
        &mut self,
        worktrees_raw: &str,
        sessions_raw: &str,
        hide_inactive: bool,
    ) {
        self.code_order = crate::code::order::CodeManualOrder::parse(worktrees_raw, sessions_raw);
        self.code_hide_inactive = hide_inactive;
        if self.mode == NavigatorMode::Code {
            self.rebuild_agent_rows();
        }
    }

    /// Capture device-local Projects sidebar manual ordering and filter state
    /// for `Settings`.
    pub fn code_sidebar_state_storage(&self) -> (String, String, bool) {
        (
            self.code_order.worktrees_to_storage(),
            self.code_order.sessions_to_storage(),
            self.code_hide_inactive,
        )
    }

    /// Whether worktrees without active sessions are currently hidden.
    pub fn code_hide_inactive(&self) -> bool {
        self.code_hide_inactive
    }

    /// Set whether worktrees without active sessions are hidden. Returns true
    /// when the state changed.
    pub fn set_code_hide_inactive(&mut self, hide: bool) -> bool {
        if self.code_hide_inactive == hide {
            return false;
        }
        self.code_hide_inactive = hide;
        if self.mode == NavigatorMode::Code {
            self.rebuild_agent_rows();
        }
        true
    }

    /// Toggle hiding worktrees without active sessions.
    pub fn toggle_code_hide_inactive(&mut self) -> bool {
        self.set_code_hide_inactive(!self.code_hide_inactive)
    }

    /// Collapse or expand every collapsible group in the Projects sidebar.
    pub fn apply_code_fold(&mut self, fold: fold::Fold) -> bool {
        self.pending_fold = Some(fold);
        if self.mode == NavigatorMode::Code {
            self.rebuild_agent_rows();
        }
        true
    }

    #[cfg(test)]
    pub fn empty_cta_rect(&self) -> Option<Rect> {
        self.empty_cta
    }

    /// Whether `project` has a manual worktree order that can be reset.
    pub fn has_custom_code_worktree_order(&self, project: ProjectId) -> bool {
        self.code_order.has_custom_worktree_order(project)
    }

    /// Whether local-folder `project` has a manual session order that can be reset.
    pub fn has_custom_code_project_session_order(&self, project: ProjectId) -> bool {
        let group = crate::code::order::project_session_group_key(project);
        self.code_order.has_custom_session_order(&group)
    }

    /// Whether `(project, worktree_path)` has a manual session order that can be reset.
    pub fn has_custom_code_worktree_session_order(
        &self,
        project: ProjectId,
        worktree_path: &str,
    ) -> bool {
        let group = crate::code::order::worktree_session_group_key(
            project,
            worktree_path,
            koru_git::platform_case_insensitive(),
        );
        self.code_order.has_custom_session_order(&group)
    }

    /// Clear `project`'s manual worktree order and return to automatic sorting.
    pub fn reset_code_worktree_order(&mut self, project: ProjectId) -> bool {
        if !self.code_order.reset_worktree_order(project) {
            return false;
        }
        if self.mode == NavigatorMode::Code {
            self.rebuild_agent_rows();
        }
        true
    }

    /// Clear a local-folder project's manual session order.
    pub fn reset_code_project_session_order(&mut self, project: ProjectId) -> bool {
        let group = crate::code::order::project_session_group_key(project);
        if !self.code_order.reset_session_order(&group) {
            return false;
        }
        if self.mode == NavigatorMode::Code {
            self.rebuild_agent_rows();
        }
        true
    }

    /// Clear a worktree's manual session order.
    pub fn reset_code_worktree_session_order(
        &mut self,
        project: ProjectId,
        worktree_path: &str,
    ) -> bool {
        let group = crate::code::order::worktree_session_group_key(
            project,
            worktree_path,
            koru_git::platform_case_insensitive(),
        );
        if !self.code_order.reset_session_order(&group) {
            return false;
        }
        if self.mode == NavigatorMode::Code {
            self.rebuild_agent_rows();
        }
        true
    }
    /// Visible project ids that have a local folder (candidates for Git worktrees).
    pub fn visible_code_project_ids(&self) -> Vec<ProjectId> {
        let current = (
            self.current_profile.map(|p| p.as_uuid()),
            self.current.map(|w| w.as_uuid()),
        );
        self.agent_projects
            .iter()
            .filter(|project| {
                project.root_directory.is_some()
                    && match project.workspace_scope {
                        None => true,
                        Some(scope) => {
                            current
                                == (
                                    Some(scope.profile.as_uuid()),
                                    Some(scope.workspace.as_uuid()),
                                )
                        }
                    }
            })
            .map(|p| p.id)
            .collect()
    }

    /// The project registry this navigator was last handed.
    ///
    /// Read by the delegation modal's working-scope picker, which offers the
    /// same projects the Agents navigator groups sessions under — one list, so
    /// a folder you can launch a session in and a folder you can delegate into
    /// cannot disagree.
    pub fn agent_projects(&self) -> &[ProjectSummary] {
        &self.agent_projects
    }

    /// Every session this window has heard of, running and not. What a run
    /// view's pass reads `handover` off, so the surface is told where a
    /// takeover stands by the session's own catalog rather than by guessing —
    /// and what the session menu filters into live shells and agents.
    pub fn agent_sessions(&self) -> &[SessionSummary] {
        &self.agent_sessions
    }

    /// Whether the project list is an answer from the session host, rather
    /// than the empty list a window starts with.
    pub fn agent_projects_heard(&self) -> bool {
        self.agent_projects_heard
    }

    /// The same for the session list.
    pub fn agent_sessions_heard(&self) -> bool {
        self.agent_sessions_heard
    }

    /// **The sessions this window's Runs own.** A Run's terminal is listed
    /// under its Run and nowhere else in the navigator, and is not offered
    /// to link (`crate::code::projection::terminal_to_go_to`).
    pub fn run_claimed_sessions(&self) -> HashSet<SessionId> {
        self.agent_runs
            .iter()
            .filter_map(|run| run.session)
            .collect()
    }

    /// The catalog's summary for one session, if this window has heard of it —
    /// what the container labels a tab with when the navigator opens one.
    pub fn agent_session(&self, session: SessionId) -> Option<&SessionSummary> {
        self.agent_sessions
            .iter()
            .find(|summary| summary.id == session)
    }

    fn set_navigator_mode(&mut self, mode: NavigatorMode) {
        // **A hidden mode is never shown**, whoever asks — a restored token, a
        // reveal, an accessibility action. Documents is the floor, the same
        // answer an unknown token gets.
        let mode = if mode.shown_in_product() {
            mode
        } else {
            NavigatorMode::Library
        };
        if self.mode == mode {
            return;
        }
        // Each view keeps its own quick filter across view switches; only
        // deleting its text, clicking ×, Escape, or a workspace switch clears it.
        self.switch_quick_filter_mode(mode);
        self.mode = mode;
        self.scroll = 0.0;
        self.focus = None;
        self.focus_parked = None;
        self.selection.clear();
        // **The roster works only while shown**: leaving it marks it stale
        // and lets the keyboard go; coming back asks once, on the
        // container's next pass.
        self.bots.set_shown(mode == NavigatorMode::Bots);
        // The anchor is the fixed end of a selection that has just gone; a
        // Shift+click in the new mode extends from the row it lands on.
        self.selection_anchor = None;
        // **Coming back to the artifacts column asks again.** Nothing here
        // polls on a timer, so what is on screen is as old as the last time
        // it was looked at — and *coming back to a result you can read* is
        // the whole point of the column. Free before the reader exists: the
        // first showing asks through `set_workspace` instead.
        if mode == NavigatorMode::Artifacts {
            self.artifacts.refresh();
        }
        // **The Chats view boots when shown**, for the same reason; while it
        // is showing, the container refreshes it whenever a chat surface
        // says the list changed. Code mode refreshes it too so recorded
        // worktree chat titles are current for quick-filtering. Free before
        // its reader exists.
        if matches!(mode, NavigatorMode::Chats | NavigatorMode::Code) {
            self.chats.refresh();
        }
        self.chats.clear_focus();
        if let Some(surface) = &self.socials {
            surface.borrow_mut().navigation_blur();
        }
        // A half-typed list name does not follow you out of the mode it was
        // being typed in. The container drops its field on the same press.
        self.rail.end_new_list();
        self.rail.clear_queue_focus();
        self.clear_empty_targets();
        self.clear_hover();
        self.rebuild_manifest_rows();
    }

    /// The fold set the mode's rows read. Agents keeps its own — see the
    /// field note on [`agent_collapsed`](Self::agent_collapsed) — so the
    /// caret and the arrows fold whichever tree is showing without the
    /// manifest prune forgetting the other's state.
    fn fold_set(&mut self) -> &mut HashSet<NodeId> {
        match self.mode {
            NavigatorMode::Code => &mut self.agent_collapsed,
            // Tasks folds nothing of its own — the rail owns its rows — so it
            // shares the manifest's set rather than inventing a third.
            NavigatorMode::Library
            | NavigatorMode::Tasks
            // Chats and Artifacts fold nothing of the manifest either — each
            // surface owns its own rows, keyed by ids this set has no word
            // for. Canvases are a flat list: no row there has a fold.
            | NavigatorMode::Chats
            | NavigatorMode::Artifacts
            | NavigatorMode::Canvases
            | NavigatorMode::Home
            | NavigatorMode::Socials
            | NavigatorMode::Bots => &mut self.collapsed,
        }
    }

    /// [`fold_set`](Self::fold_set), read-only.
    fn fold_set_ref(&self) -> &HashSet<NodeId> {
        match self.mode {
            NavigatorMode::Code => &self.agent_collapsed,
            NavigatorMode::Library
            | NavigatorMode::Tasks
            | NavigatorMode::Chats
            | NavigatorMode::Artifacts
            | NavigatorMode::Canvases
            | NavigatorMode::Home
            | NavigatorMode::Socials
            | NavigatorMode::Bots => &self.collapsed,
        }
    }

    /// Which nodes are collapsed, so a session can put them back.
    ///
    /// **Only the ones still in the tree** — but the filtering happens in
    /// [`rebuild`](Self::rebuild), against the *document*, not here against the
    /// rows.
    ///
    /// It used to be here: collapsing a node and then deleting it would
    /// otherwise leave its id in the set for the life of the process and then in
    /// the settings file forever, and the rows looked like the live answer. They
    /// are not. A node collapsed *behind* another collapsed node contributes no
    /// row at all, so Collapse all followed by a session capture threw away
    /// everything below the first fold. Liveness is a question about the
    /// document, and that is where it is now asked.
    pub fn collapsed(&self) -> Vec<NodeId> {
        self.collapsed.iter().copied().collect()
    }

    /// Put a remembered set back. Anything naming a node that has gone is
    /// dropped by [`collapsed`] on the way out, so nothing has to be trusted on
    /// the way in.
    ///
    /// [`collapsed`]: Self::collapsed
    pub fn set_collapsed(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        self.collapsed = ids.into_iter().collect();
    }

    /// Learn the parent of every document, ahead of any rebuild.
    ///
    /// **A reveal happens before the rows are walked, not after.** Opening a
    /// search result unfolds the branch above it and *then* marks the pane
    /// stale, so `reveal` runs against whatever `parents` held at the time — and
    /// after a workspace switch that is the previous workspace's chains, in
    /// which the document being revealed does not appear at all. The walk found
    /// no parent, unfolded nothing, and the result opened behind a shut caret.
    ///
    /// Called from wherever the listing is pushed, which is one line earlier
    /// than the rebuild and always current.
    pub fn note_parents(&mut self, entries: &[ExploreEntry]) {
        self.parents.clear();
        for entry in entries {
            if let Some(parent) = entry.parent {
                self.parents.insert(
                    NodeId::from_uuid(entry.id.as_uuid()),
                    NodeId::from_uuid(parent.as_uuid()),
                );
            }
        }
    }

    /// Open every fold above `node`, and ask for its row to be scrolled to.
    ///
    /// **Opening a search result is the case this exists for.** A hit names a
    /// document anywhere in the library, and the tree it lives in is very often
    /// shut — so the tab opened, the row highlighted, and the highlight was
    /// three collapsed carets away from anything on screen.
    ///
    /// Returns whether a fold actually changed, because that is what makes the
    /// rows wrong: the caller marks the pane stale and rebuilds. The scroll is
    /// asked for either way and is applied by
    /// [`apply_reveal`](Self::apply_reveal), which is the first place after the
    /// rebuild that knows both the row's index and the column's rect.
    pub fn reveal(&mut self, node: NodeId) -> bool {
        self.pending_reveal = Some(node);
        let mut changed = false;
        let mut at = node;
        // Bounded by the map rather than trusted to terminate: the projection is
        // a tree, so the walk ends at a root — but a parent chain read from a
        // manifest is data, and a cycle in it would hang the pane rather than
        // draw it wrong.
        for _ in 0..self.parents.len() {
            let Some(parent) = self.parents.get(&at).copied() else {
                break;
            };
            changed |= self.collapsed.remove(&parent);
            at = parent;
        }
        changed
    }

    /// Unfold `node` so what is made inside it shows — a row's `+` asks
    /// this before the shell makes the child. Returns whether it was folded.
    pub fn expand(&mut self, node: NodeId) -> bool {
        self.collapsed.remove(&node)
    }

    /// Scroll the row [`reveal`](Self::reveal) asked for into the band, if the
    /// rows now hold it. Returns whether the scroll moved.
    ///
    /// **The request survives a miss.** The rows may not have been rebuilt yet,
    /// the column may be shut, or the window may still be swapping to the
    /// workspace the document is in — all three are "not yet" rather than "not
    /// here", and a `NodeId` names one document, so a request that lands late
    /// lands on the right row.
    pub fn apply_reveal(&mut self, area: Rect) -> bool {
        let Some(node) = self.pending_reveal else {
            return false;
        };
        let Some(i) = self.rows.iter().position(|r| r.node == node) else {
            return false;
        };
        self.pending_reveal = None;
        let before = self.scroll;
        self.scroll_into_view(area, i);
        self.scroll != before
    }

    // ------------------------------------------------------ keyboard the tree

    /// Which node the keyboard is on, if the tree has it.
    /// An external row is not a node anything may rename, move or delete, so
    /// with the keyboard on one this answers `None`; [`focused_directory_row`](Self::focused_directory_row)
    /// is that row.
    pub fn focused(&self) -> Option<NodeId> {
        self.focus
            .filter(|node| !self.external_nodes.contains_key(node))
    }

    /// Whether the tree holds the keyboard — and therefore whether the arrows
    /// and Enter belong to it rather than to the document.
    pub fn has_focus(&self) -> bool {
        // A filter with nothing under it still holds the keyboard, so Escape
        // reaches it. Cleared with the filter and with every other give-back.
        if self.quick_holds_keyboard && self.quick.is_some() {
            return true;
        }
        // The artifacts column holds the keyboard on its own terms — its
        // rows are not `self.rows` — and *the column has the keyboard* is
        // one question however the mode answers it.
        if self.showing_tasks() {
            self.rail.has_queue_focus()
        } else {
            self.focus.is_some()
                || (self.mode == NavigatorMode::Artifacts && self.artifacts.has_keyboard())
                || (self.mode == NavigatorMode::Chats && self.chats.has_keyboard())
                || (self.mode == NavigatorMode::Bots && self.bots.has_keyboard())
                || (self.showing_socials()
                    && self
                        .socials
                        .as_ref()
                        .is_some_and(|s| s.borrow().navigation_has_keyboard()))
        }
    }

    /// Put the keyboard back on the row it was on, after a rebuild.
    ///
    /// A focus naming a node that has gone must not keep the keyboard — the
    /// arrows would be swallowed. But **a rebuild can be without a row for a
    /// moment**: opening a document rebuilds the list more than once as the
    /// document lands, and dropping the focus on the first of those is what
    /// handed the arrows to the document straight after a click. So a focus
    /// whose row is missing is *parked*, holds no keyboard while it is, and
    /// is taken up again by the next rebuild that has the row.
    fn restore_focus(&mut self, keep: Option<NodeId>) {
        let has = |id: &NodeId| self.rows.iter().any(|r| r.node == *id);
        let wanted = keep.or(self.focus_parked);
        match wanted {
            Some(id) if has(&id) => {
                self.focus = Some(id);
                self.focus_parked = None;
            }
            Some(id) => {
                self.focus = None;
                self.focus_parked = Some(id);
            }
            None => self.focus = None,
        }
    }

    /// Give the keyboard back. Returns whether the tree had it, so a caller can
    /// decide whether the press that did it was worth a repaint.
    pub fn clear_focus(&mut self) -> bool {
        self.focus_parked = None;
        let filter_had = self.quick_holds_keyboard;
        self.quick_holds_keyboard = false;
        let artifacts = self.mode == NavigatorMode::Artifacts
            && self.artifacts.key(
                Rect::new(0.0, 0.0, 1.0, 1.0),
                0.0,
                koru_artifacts_ui::Press::Escape,
            );
        let chats = self.chats.clear_focus();
        let bots = self.bots.clear_focus();
        let socials = self.socials.as_ref().is_some_and(|s| {
            let mut s = s.borrow_mut();
            let focused = s.navigation_has_keyboard();
            s.navigation_blur();
            focused
        });
        let rail_had_focus = self.rail.clear_queue_focus();
        let tree_had_focus = self.focus.take().is_some();
        tree_had_focus || artifacts || chats || bots || socials || rail_had_focus || filter_had
    }

    /// Take the keyboard, landing on the row that is already open if one is —
    /// so `Ctrl+E` starts you **on the document you are in** rather than at the
    /// top of a list you would have to walk back down. Scrolled to, because a
    /// focus ring below the fold is a focus you cannot see.
    pub fn focus_tree(&mut self, area: Rect) -> bool {
        // Coming in on the keyboard: letters filter.
        self.quick_armed = true;
        if self.showing_socials() {
            return self.socials.as_ref().is_some_and(|surface| {
                surface.borrow_mut().navigation_focus();
                true
            });
        }
        if self.mode == NavigatorMode::Artifacts {
            let top = self.rows_top(area);
            return self.artifacts.focus_first(self.above_footer(area), top);
        }
        // **Focus enters on open**: on the chat in front of you when the
        // list holds it, else the newest.
        if self.mode == NavigatorMode::Chats {
            let top = self.rows_top(area);
            if self.chats.focus_first(self.above_footer(area), top) || self.chats.has_keyboard() {
                return true;
            }
            return self.hold_keyboard_for_filter();
        }
        // On the Bot last asked for when the roster holds it, else the first.
        if self.mode == NavigatorMode::Bots {
            return self.bots.focus_first() || self.bots.has_keyboard();
        }
        if self.showing_tasks() {
            let top = self.rows_top(area);
            self.focus = None;
            if self.rail.focus_queues(self.above_footer(area), top) {
                return true;
            }
            return self.hold_keyboard_for_filter();
        }
        if self.rows.is_empty() {
            return self.hold_keyboard_for_filter();
        }
        let landing = self
            .selected
            .and_then(|id| self.rows.iter().position(|r| r.node == id))
            .unwrap_or(0);
        self.focus = Some(self.rows[landing].node);
        self.scroll_into_view(area, landing);
        true
    }

    /// No row can take the keyboard, but a showing filter still has to, so
    /// Escape can put it away. `false` when there is no filter.
    fn hold_keyboard_for_filter(&mut self) -> bool {
        if self.quick.is_none() {
            return false;
        }
        self.quick_holds_keyboard = true;
        true
    }

    /// A press on empty ground while a filter is showing: the pane takes the
    /// keyboard, the way a press on a row does, so the next Escape clears it.
    fn take_quick_filter_keyboard(&mut self, area: Rect) {
        if self.quick.is_none() || self.has_focus() {
            return;
        }
        let _ = self.focus_tree(area);
    }

    /// Which row the keyboard is on, as an index into the visible rows.
    fn focus_index(&self) -> Option<usize> {
        let id = self.focus?;
        self.rows.iter().position(|r| r.node == id)
    }

    /// The row that contains row `i` — the nearest one above it at a shallower
    /// depth.
    ///
    /// Read off the rows rather than the document, because "the parent" here
    /// means *the row you would fold this one into*, which is a question about
    /// what is on screen. A node whose parent contributed no row of its own
    /// (`push` recurses through everything that is not a document) has no parent
    /// here either, which is the right answer: there is nothing to fold into.
    fn parent_of(&self, i: usize) -> Option<usize> {
        let depth = self.rows.get(i)?.depth;
        self.rows[..i].iter().rposition(|r| r.depth < depth)
    }

    /// The keys the tree answers to while it holds the keyboard.
    ///
    /// `None` for anything else, which **falls through** to the document — so
    /// typing still reaches what you are writing in even while the tree has the
    /// arrows. Only navigation is claimed, and only while there is a row to
    /// navigate from.
    ///
    /// **Nothing here opens anything.** Moving through a tree is looking, not
    /// choosing; `Enter` is the one key that hands over, and it is also the one
    /// that gives the keyboard back.
    pub fn nav_key(&mut self, area: Rect, key: &winit::keyboard::Key) -> Option<Outcome> {
        self.nav_key_with_modifiers(area, key, winit::keyboard::ModifiersState::empty())
    }

    pub fn nav_key_with_modifiers(
        &mut self,
        area: Rect,
        key: &winit::keyboard::Key,
        mods: winit::keyboard::ModifiersState,
    ) -> Option<Outcome> {
        use winit::keyboard::{Key, NamedKey};
        // Moving by keyboard is being in the sidebar: letters filter from
        // here. Enter opens what the keyboard is on, and in the views whose
        // rows are pages the letters after it are that page's.
        match key {
            Key::Named(
                NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::ArrowLeft
                | NamedKey::ArrowRight
                | NamedKey::Home
                | NamedKey::End,
            ) => self.quick_armed = true,
            Key::Named(NamedKey::Enter)
                if matches!(
                    self.mode,
                    NavigatorMode::Library | NavigatorMode::Canvases | NavigatorMode::Chats
                ) =>
            {
                self.quick_armed = false
            }
            _ => {}
        }
        if self.showing_socials() {
            let surface = self.socials.as_ref()?;
            let outcome = surface.borrow_mut().navigation_key(key, mods);
            return match Self::socials_outcome(outcome) {
                Outcome::Ignored => None,
                outcome => Some(outcome),
            };
        }
        // The artifacts column claims the same keys and no others, and
        // answers them itself.
        if self.mode == NavigatorMode::Artifacts {
            let press = koru_artifacts_ui::Press::of(key)?;
            let top = self.rows_top(area);
            return self
                .artifacts
                .key(self.above_footer(area), top, press)
                .then_some(Outcome::Consumed);
        }
        // The Chats view claims its contract's keys — the arrows, Home/End,
        // Enter, Delete, Escape — and no others.
        if self.mode == NavigatorMode::Chats {
            let press = koru_chats_ui::Press::of_with(key, mods)?;
            let top = self.rows_top(area);
            if !self.chats.key(self.above_footer(area), top, press) {
                return None;
            }
            return Some(self.chats_outcome());
        }
        // The roster claims the arrows, Home/End, Enter/Space and Escape, and
        // no others: it offers nothing to delete or rename yet.
        if self.mode == NavigatorMode::Bots {
            use crate::bots::roster::Press;
            use winit::keyboard::{Key, NamedKey};
            if matches!(key, Key::Named(NamedKey::ContextMenu))
                || (mods.shift_key() && matches!(key, Key::Named(NamedKey::F10)))
            {
                return self
                    .bots
                    .keyboard_menu(self.above_footer(area), self.rows_top(area))
                    .then_some(Outcome::Consumed);
            }
            let press = if matches!(key, Key::Named(NamedKey::Tab)) {
                if mods.control_key() || mods.alt_key() || mods.super_key() {
                    return None;
                }
                if mods.shift_key() {
                    Press::Up
                } else {
                    Press::Down
                }
            } else {
                Press::of(key)?
            };
            return self.bots.key(press).then_some(Outcome::Consumed);
        }
        if self.showing_tasks() {
            let top = self.rows_top(area);
            return self.rail.queue_key(self.above_footer(area), top, key);
        }
        let i = self.focus_index()?;
        if let Some(outcome) = self.directory_row_key(area, i, key) {
            return Some(outcome);
        }
        // In Code mode (while unfiltered), Ctrl+Shift+Up/Down reorders the
        // focused worktree or session among its siblings, matching the apps
        // rail's move chord (`ShortcutId::MoveRowUp`/`MoveRowDown`).
        if self.mode == NavigatorMode::Code && self.quick.is_none() {
            let move_up = koru_keys::registry::get(koru_keys::ShortcutId::MoveRowUp)
                .chord
                .matches(key, None, mods);
            let move_down = koru_keys::registry::get(koru_keys::ShortcutId::MoveRowDown)
                .chord
                .matches(key, None, mods);
            if move_up || move_down {
                self.nudge_focused_code_row(area, i, move_up);
                return Some(Outcome::Consumed);
            }
        }
        match key {
            Key::Named(NamedKey::ArrowDown) | Key::Named(NamedKey::ArrowUp) => {
                let down = matches!(key, Key::Named(NamedKey::ArrowDown));
                let n = self.rows.len().max(1);
                // **Filtered, the answers are a ring**: Down from the last is
                // the first. The whole tree stops at its ends, as it did.
                let next = if self.quick.is_some() {
                    if down { (i + 1) % n } else { (i + n - 1) % n }
                } else if down {
                    (i + 1).min(n - 1)
                } else {
                    i.saturating_sub(1)
                };
                self.focus = Some(self.rows[next].node);
                self.scroll_into_view(area, next);
                Some(Outcome::Consumed)
            }
            // Open this one, or — if it is already open — step into it. The
            // second half is what makes Right a way *down* as well as a way
            // open, so one key walks a whole branch.
            Key::Named(NamedKey::ArrowRight) => {
                let row = self.rows[i].clone();
                if row.has_children && self.fold_set_ref().contains(&row.node) {
                    self.fold_set().remove(&row.node);
                    self.start_turn(row.node, true);
                } else if let Some(child) = self.rows.get(i + 1).filter(|c| c.depth > row.depth) {
                    self.focus = Some(child.node);
                    self.scroll_into_view(area, i + 1);
                }
                Some(Outcome::Consumed)
            }
            // Shut this one, or — if it is already shut — fold the branch it is
            // in and land on the row that contains it. Pressed repeatedly that
            // walks you out to the top, folding as it goes, which is what
            // "collapse to the nearest parent" means.
            Key::Named(NamedKey::ArrowLeft) => {
                let row = self.rows[i].clone();
                if row.has_children && !self.fold_set_ref().contains(&row.node) {
                    self.fold_set().insert(row.node);
                    self.start_turn(row.node, false);
                } else if let Some(p) = self.parent_of(i) {
                    let parent = self.rows[p].clone();
                    self.fold_set().insert(parent.node);
                    self.start_turn(parent.node, false);
                    self.focus = Some(parent.node);
                    self.scroll_into_view(area, p);
                }
                Some(Outcome::Consumed)
            }
            // **The only key that opens anything**, and it gives the keyboard
            // back at the same time: you asked for the document, so the document
            // should have it.
            Key::Named(NamedKey::Enter) => {
                let node = self.rows[i].node;
                if self.mode == NavigatorMode::Code
                    && self.code_hidden_inactive_rows.contains_key(&node)
                {
                    self.set_code_hide_inactive(false);
                    return Some(Outcome::Consumed);
                }
                self.focus = None;
                Some(self.open_row_outcome(node))
            }
            Key::Named(NamedKey::Escape) => {
                self.focus = None;
                Some(Outcome::Consumed)
            }
            _ => None,
        }
    }

    /// Scroll so row `i` is inside the band, moving as little as possible.
    fn scroll_into_view(&mut self, area: Rect, i: usize) {
        let top = self.rows_top(area);
        let band = (self.rows_bottom(area) - top).max(0.0);
        let y = i as f32 * theme::NAV_ROW_H;
        let above = y - self.scroll;
        if above < 0.0 {
            self.scroll += above;
        } else if above + theme::NAV_ROW_H > band {
            self.scroll += above + theme::NAV_ROW_H - band;
        }
        self.clamp_scroll(area);
    }

    /// Which pinned row the active tab is showing, if any.
    ///
    /// The footer's counterpart to [`set_selected`](Self::set_selected): the
    /// Trash tab makes the Trash row active, and it wears the same card an open
    /// document does.
    pub fn set_footer_active(&mut self, row: Option<FooterRow>) -> bool {
        let changed = self.footer_active != row;
        self.footer_active = row;
        changed
    }

    pub fn set_selected(&mut self, node: Option<NodeId>) -> bool {
        let changed = self.selected != node;
        self.selected = node;
        changed
    }

    /// Pick exactly one actionable row independently of the active tab. This
    /// is the persistent half of following a schedule pill: `selected` is
    /// re-derived from the active tab every refresh, while this set records a
    /// person's explicit row selection until their next row gesture.
    pub(crate) fn select_only(&mut self, node: NodeId) -> bool {
        let changed = self.selection.len() != 1 || !self.selection.contains(&node);
        self.selection.clear();
        self.selection.insert(node);
        self.selection_anchor = Some(node);
        changed
    }

    /// The document row the open tab is highlighting, if any.
    pub fn selected(&self) -> Option<NodeId> {
        self.selected
    }

    /// **The one file a person has selected**, if that is what the selection
    /// is (D259 §4).
    ///
    /// `None` for anything else, and deliberately so for a *multi*-selection:
    /// the context pane explains one thing, and "the context of these four
    /// files" is a different question nobody has asked for. A document row is
    /// not a file either — it has its own Cloud context, which is the one the
    /// pane already showed.
    ///
    /// O(rows) over a list already in memory, and asked only while the Cloud
    /// section is on screen.
    pub fn selected_file(&self) -> Option<&Row> {
        let mut chosen = self
            .rows
            .iter()
            .filter(|row| self.selection.contains(&row.node));
        let row = chosen.next()?;
        if chosen.next().is_some() {
            return None;
        }
        (row.kind == Kind::File).then_some(row)
    }

    /// Every row in the multi-selection, in tree order. Empty when nothing is
    /// selected. Used by Move to… (Ctrl+M) so a multi-select moves as one set.
    pub fn selection_nodes(&self) -> Vec<NodeId> {
        self.rows
            .iter()
            .map(|r| r.node)
            .filter(|id| self.selection.contains(id))
            .collect()
    }

    /// Rebuild the rows from the document.
    ///
    /// Cheap enough to call on every `adopt`: it is a walk of the library and a
    /// string per node, with no text layout — the labels are measured only for
    /// the handful of rows actually drawn.
    pub fn rebuild(&mut self, ws: &WorkspaceDoc) {
        if self.mode == NavigatorMode::Code {
            // Agents rows come from the session catalog, not the document —
            // but the pinned Trash row is on screen in every mode, and this
            // is its counting place on the document-backed path.
            self.trash_count = ws.trash_len();
            self.rebuild_agent_rows();
            return;
        }
        let span = koru_core::timing::Span::start("explore rebuild");
        self.rows.clear();
        // Tasks shows the rail rather than the library, and a walk whose rows
        // nothing draws is the one cost this column is least allowed to pay —
        // `rebuild` runs on every adopt. Same guard, same reason, as
        // `rebuild_manifest_rows`.
        if !self.mode.manifest_backed() {
            self.slides.clear();
            return;
        }
        // A rebuild renumbers every row, at which point an offset recorded
        // against an old index would be applied to a different row — the same
        // reason the tab slide clears on any structural change.
        self.slides.clear();
        // A focus naming a node that has gone would keep the keyboard while
        // answering for nothing — the arrows would appear to be swallowed.
        let keep = self.focus.take();
        // **The structure comes from the model now.** This used to walk the
        // tree itself — deciding what counted as a document, recursing through
        // what did not, and working out each row's depth. All three are facts
        // about the workspace rather than about the pane, and `explore()` is
        // where they live; what is left here is presentation: labels, icons,
        // folds and the numbering.
        //
        // `explore_bridged` rather than `explore` because a row still has to
        // carry a `NodeId` for opening, dragging and renaming. That is the one
        // line that changes when a document becomes its own document.
        let Ok(mut entries) = ws.explore_bridged() else {
            return;
        };
        // **A canvas is a manifest kind**, and a workspace with no manifest has
        // none: its tree projection is pages. Listing those under Canvases
        // would be the one place a page claimed to be something else.
        if self.mode == NavigatorMode::Canvases {
            entries.retain(|(entry, _)| entry.kind == KIND_CANVAS);
        }
        let top: Vec<NodeId> = entries
            .iter()
            .filter(|(e, _)| e.parent.is_none())
            .map(|(_, node)| *node)
            .collect();
        // Fold or unfold everything, if that was asked for since the last
        // rebuild. It waits until here because collapsing *all* of it means
        // walking the document, and the click that asked has no `ws`.
        match self.pending_fold.take() {
            Some(fold::Fold::Expand) => self.collapsed.clear(),
            Some(fold::Fold::Collapse) => {
                self.collapsed.clear();
                for id in top.iter().copied() {
                    self.collapse_every(ws, id);
                }
            }
            None => {}
        }
        // Drop ids naming nodes that have left the document. This is the only
        // place that can be asked: a node collapsed behind another collapsed
        // node has no row, so filtering against the rows would forget it. See
        // [`collapsed`](Self::collapsed).
        self.collapsed.retain(|id| ws.kind_of(*id).is_some());
        self.push_entries(ws, &entries);
        self.restore_focus(keep);
        self.apply_quick_filter();
        // Drop selection entries naming nodes that have left the tree, the way
        // `collapsed` is filtered — a slow leak of ids naming nothing.
        self.selection
            .retain(|id| self.rows.iter().any(|r| r.node == *id));
        self.selection_anchor = self
            .selection_anchor
            .filter(|id| self.rows.iter().any(|r| r.node == *id));
        // **Counted here, never per frame.** `rebuild` already walks the library
        // once per structural change and this is one key lookup on the end of
        // it. Drawing reads the field and asks the document nothing (AGENTS.md:
        // "nothing walks the document on a timer").
        //
        // It goes stale while the sidebar is shut, because `rebuild` does not
        // run then — which costs nothing, since the row is not on screen and
        // opening the column rebuilds before the first frame. Do not "fix" that
        // into a per-frame walk.
        self.trash_count = ws.trash_len();
        let n = self.rows.len();
        span.stop_with(|| format!("{n} rows"));
    }

    /// Collapse `id` and everything under it that could ever show a chevron.
    ///
    /// Walks the *document*, not the rows: Collapse all has to reach the folds
    /// hidden behind other folds, or reopening one top-level document would
    /// reveal a subtree still spread out underneath it.
    fn collapse_every(&mut self, ws: &WorkspaceDoc, id: NodeId) {
        let children = ws.children(Parent::Node(id)).unwrap_or_default();
        if ws.kind_of(id) == Some(Kind::Document)
            && children.iter().any(|c| has_document_under(ws, *c))
        {
            self.collapsed.insert(id);
        }
        for child in children {
            self.collapse_every(ws, child);
        }
    }

    /// Emit `id`'s row if it is a document, then its document descendants.
    /// Returns whether anything was emitted at or under it.
    ///
    /// A node that is *not* a document is recursed **through** rather than
    /// skipped: a document nested inside a canvas still deserves a row,
    /// flattened to its nearest document ancestor's depth rather than vanishing
    /// with its parent.
    /// Turn the model's projection into rows.
    ///
    /// The entries arrive pre-order with a parent each, so **depth is derived
    /// in one pass**: a parent always precedes its children, so its depth is
    /// already known by the time they are reached. That replaces a recursive
    /// walk that had to be told what a document was.
    ///
    /// Two things stay here because they are the pane's, not the model's:
    ///
    /// - **Folds.** A collapsed document's descendants are skipped, but whether
    ///   it *has* any still decides its caret — so `has_children` is computed
    ///   from the projection before anything is filtered, rather than by asking
    ///   the document a second question.
    /// - **Labels and icons.** A leading emoji in the title is the page icon
    ///   and is stripped so it is not drawn twice; the explicit F2 icon is the
    ///   fallback. That needs the node, which is why the entries are bridged.
    /// Build rows from the **workspace's** entries, with no document loaded.
    ///
    /// The store lists a workspace from its manifest, and the documents it names
    /// are not open — that is the point of a manifest. So there is no node to
    /// read a label or an icon from, and both come from the entry: the title,
    /// and a leading emoji in it.
    ///
    /// **`Row::node` carries the `DocumentId`'s bytes**, not a `NodeId` from any
    /// document. Both are UUID newtypes, so the conversion is total and
    /// reversible, and it means selection, folds, drag and hit-testing keep
    /// working unchanged on rows that name a document rather than a node. The
    /// caller converts back before asking the shell to open one. It is a bridge
    /// and it goes when `Row` carries a `DocumentId` outright.
    /// The attached folders of the workspace in front, flattened. In the
    /// Library they are rows of this tree, so the rows are built again.
    pub fn set_directory_rows(&mut self, rows: Vec<super::directory_tree::Row>) {
        self.directory_tree.set_rows(rows);
        if self.mode == NavigatorMode::Library {
            self.rebuild_manifest_rows();
        }
    }

    /// The external entry `node` stands for, if it is one.
    pub fn directory_row(&self, node: NodeId) -> Option<&super::directory_tree::Row> {
        self.external_nodes
            .get(&node)
            .and_then(|i| self.directory_tree.rows.get(*i))
    }

    /// The external entry the keyboard is on, if it is on one.
    pub fn focused_directory_row(&self) -> Option<&super::directory_tree::Row> {
        self.directory_row(self.focus?)
    }

    /// The menu of the external entry the keyboard is on, raised under its row
    /// (Shift+F10, the context-menu key).
    pub fn focused_directory_menu(&self, area: Rect) -> Option<super::directory_tree::Action> {
        let node = self.focus?;
        let entry = self.directory_row(node)?;
        let i = self.rows.iter().position(|row| row.node == node)?;
        let (_, r) = self.row_rects(area).into_iter().find(|(j, _)| *j == i)?;
        super::directory_tree::menu_for(
            entry,
            self.directory_tree.can_mutate,
            (r.x + theme::NAV_PAD, r.y + r.h),
        )
    }

    /// Put the keyboard on `target`'s row and scroll to it, once the listing
    /// that holds it has arrived. `false` until then.
    pub fn reveal_directory(
        &mut self,
        area: Rect,
        target: &koru_api_client::directory_roots::DirectoryTarget,
    ) -> bool {
        let node = Self::external_node(target);
        let Some(i) = self.rows.iter().position(|row| row.node == node) else {
            return false;
        };
        self.focus = Some(node);
        self.scroll_into_view(area, i);
        true
    }

    /// Scroll an external entry's row into view without giving it the
    /// keyboard: the row of a file that was just opened elsewhere.
    pub fn show_directory_row(
        &mut self,
        area: Rect,
        target: &koru_api_client::directory_roots::DirectoryTarget,
    ) -> bool {
        let node = Self::external_node(target);
        let Some(i) = self.rows.iter().position(|row| row.node == node) else {
            return false;
        };
        self.scroll_into_view(area, i);
        true
    }

    /// **A stable presentation identity for an external entry**: the same
    /// folder or file is the same row across rebuilds, so the keyboard and a
    /// caret's turn stay on it. Hashed from the target, the way the Agents
    /// tree names its rows — never a document id, and never stored.
    pub(crate) fn external_node(
        target: &koru_api_client::directory_roots::DirectoryTarget,
    ) -> NodeId {
        use std::hash::{Hash, Hasher};
        let half = |salt: u8| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            salt.hash(&mut h);
            target.hash(&mut h);
            h.finish()
        };
        let high = u128::from(half(0x45)) << 64;
        NodeId::from_uuid(uuid::Uuid::from_u128(high | u128::from(half(0x58))))
    }

    /// The attached folders, after the workspace's own rows and in the same
    /// tree: the external entry's depth is its depth in the tree.
    fn push_directory_rows(&mut self) {
        use koru_api_client::directory_roots::DirectoryEntryKind;
        for (index, entry) in self.directory_tree.rows.iter().enumerate() {
            let node = Self::external_node(&entry.target);
            let folder = entry.kind == DirectoryEntryKind::Directory;
            self.rows.push(Row {
                node,
                depth: u16::try_from(entry.depth).unwrap_or(u16::MAX),
                label: entry.name.clone(),
                kind: if folder || entry.kind == DirectoryEntryKind::Link {
                    Kind::Document
                } else {
                    Kind::File
                },
                mime: None,
                icon: None,
                has_children: folder && entry.available,
                expanded: entry.expanded,
                file_state: FileState::Present,
                note: None,
            });
            // Holds nothing the Library files: no `+`, no nesting.
            self.row_kinds.insert(node, EXTERNAL_KIND);
            self.external_nodes.insert(node, index);
        }
    }

    /// An external row's keys, where they differ from a page's: Right and
    /// Left open and shut the folder on disk, Left on an entry steps to its
    /// folder, and Enter or Space does what a press does. `None` leaves the
    /// key to the tree (the arrows up and down, Escape).
    fn directory_row_key(
        &mut self,
        area: Rect,
        i: usize,
        key: &winit::keyboard::Key,
    ) -> Option<Outcome> {
        use koru_api_client::directory_roots::DirectoryEntryKind;
        use winit::keyboard::{Key, NamedKey};
        let entry = self.directory_row(self.rows.get(i)?.node)?.clone();
        let folder = entry.kind == DirectoryEntryKind::Directory;
        let toggle = || {
            Some(Outcome::Directory(super::directory_tree::Action::Toggle(
                entry.target.clone(),
            )))
        };
        match key {
            Key::Named(NamedKey::ArrowRight) if folder && entry.available && !entry.expanded => {
                toggle()
            }
            Key::Named(NamedKey::ArrowRight) => Some(Outcome::Consumed),
            Key::Named(NamedKey::ArrowLeft) if folder && entry.expanded => toggle(),
            Key::Named(NamedKey::ArrowLeft) => {
                if let Some(parent) = self.parent_of(i) {
                    self.focus = Some(self.rows[parent].node);
                    self.scroll_into_view(area, parent);
                }
                Some(Outcome::Consumed)
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => Some(
                super::directory_tree::action_for(&entry)
                    .map(Outcome::Directory)
                    .unwrap_or(Outcome::Consumed),
            ),
            _ => None,
        }
    }

    pub fn rebuild_from_entries(&mut self, entries: &[ExploreEntry]) {
        self.manifest_entries = entries.to_vec();
        self.rebuild_manifest_rows();
    }

    pub(crate) fn set_bot_instruction_pages(
        &mut self,
        pages: Option<std::sync::Arc<HashSet<uuid::Uuid>>>,
    ) -> bool {
        if self.bot_instruction_pages == pages {
            return false;
        }
        self.bot_instruction_pages = pages;
        if self.mode == NavigatorMode::Library {
            self.rebuild_manifest_rows();
        }
        true
    }

    fn rebuild_manifest_rows(&mut self) {
        // Agents mode reaches here through the same two rebuild entry points
        // the manifest modes use (`set_navigator_mode`, `rebuild_from_entries`)
        // and diverts to its own projection — so the container's one
        // `explore_stale` path refreshes whichever mode is showing.
        if self.mode == NavigatorMode::Code {
            return self.rebuild_agent_rows();
        }
        // Tasks is an index over the workspace rather than a projection of the
        // manifest, so it contributes no rows at all and the rail draws in
        // their place. Building them anyway would cost a walk per rebuild for
        // a list nothing shows.
        if !self.mode.manifest_backed() {
            self.rows.clear();
            self.slides.clear();
            self.row_kinds.clear();
            return;
        }
        // A flat list, not a tree: its own few lines, in `canvases`.
        if self.mode == NavigatorMode::Canvases {
            return self.rebuild_canvas_rows();
        }
        let span = koru_core::timing::Span::start("explore rebuild (manifest)");
        let mode = self.mode;
        // **One tree, in the manifest's own order** (Library PLAN.final §5.2,
        // Q8): pages, canvases, files and folders where the person put them.
        // The Files mode's newest-first reversal went with the mode — a file
        // now sits in the folder it was filed in.
        let entries: Vec<ExploreEntry> = self
            .manifest_entries
            .iter()
            .filter(|entry| mode.lists(&entry.kind))
            .filter(|entry| {
                self.mode != NavigatorMode::Library
                    || !self
                        .bot_instruction_pages
                        .as_ref()
                        .is_some_and(|ids| ids.contains(&entry.id.as_uuid()))
            })
            .cloned()
            .collect();
        let entries = entries.as_slice();
        self.rows.clear();
        self.slides.clear();
        self.row_kinds.clear();
        self.external_nodes.clear();
        let keep = self.focus.take();

        let mut depth_of: HashMap<DocumentId, u16> = HashMap::new();
        let mut has_children: HashSet<DocumentId> = HashSet::new();
        // Also here, and not only where the listing is pushed: this path is
        // driven directly by tests and by the store-backed rebuild, and a
        // parent map that depended on a caller having remembered would be one
        // more thing to get wrong.
        self.note_parents(entries);
        // **Depth is counted from the nearest ancestor this mode lists.** A
        // page whose manifest parent is filtered out of the section — a page
        // nested under a canvas, which Documents does not list — used to be
        // drawn one level in under nothing (`unwrap_or(0) + 1`). Walking up
        // the whole manifest to the first listed ancestor puts it under the
        // row it actually sits beneath, or at the top when there is none.
        let parent_of: HashMap<DocumentId, DocumentId> = self
            .manifest_entries
            .iter()
            .filter_map(|entry| entry.parent.map(|parent| (entry.id, parent)))
            .collect();
        for entry in entries {
            let mut above = entry.parent;
            // Bounded by the map, for `reveal`'s reason: a parent chain read
            // from a manifest is data, and a cycle must not hang the pane.
            for _ in 0..=parent_of.len() {
                match above {
                    Some(p) if !depth_of.contains_key(&p) => above = parent_of.get(&p).copied(),
                    _ => break,
                }
            }
            let depth = match above.filter(|p| depth_of.contains_key(p)) {
                Some(p) => {
                    has_children.insert(p);
                    depth_of.get(&p).copied().unwrap_or(0) + 1
                }
                None => 0,
            };
            depth_of.insert(entry.id, depth);
        }

        // **Collapse all and expand all, on this path too.** They were applied
        // only in `rebuild`, which walks the *document* — so store-backed, where
        // the rows come from the manifest, both buttons set a flag nothing ever
        // read and pressing them did nothing at all.
        //
        // The same rule as the tree's: only a row with something under it earns
        // a fold, or collapsing everything leaves a caret on a document with
        // nothing beneath it. `has_children` is the answer, already counted.
        match self.pending_fold.take() {
            Some(fold::Fold::Expand) => self.collapsed.clear(),
            Some(fold::Fold::Collapse) => {
                self.collapsed = has_children
                    .iter()
                    .map(|id| NodeId::from_uuid(id.as_uuid()))
                    .collect();
            }
            None => {}
        }
        // Ids naming entries that have left the workspace are dropped here,
        // against the complete manifest rather than this mode's projection.
        // Files and documents share the set because their ids share one
        // namespace; pruning against only `entries` made Files discard every
        // remembered document fold, so returning to Documents expanded the
        // whole tree.
        //
        // An empty manifest is also what a window holds between restoring the
        // set from `Settings` and receiving the first entries. Do not read it
        // as proof that nothing exists or every remembered fold is lost before
        // it can be shown.
        if !self.manifest_entries.is_empty() {
            let live: HashSet<NodeId> = self
                .manifest_entries
                .iter()
                .map(|e| NodeId::from_uuid(e.id.as_uuid()))
                .collect();
            self.collapsed.retain(|id| live.contains(id));
        }

        let mut skip_below: Option<u16> = None;
        for entry in entries {
            let depth = depth_of.get(&entry.id).copied().unwrap_or(0);
            let node = NodeId::from_uuid(entry.id.as_uuid());
            if let Some(above) = skip_below {
                if depth > above {
                    continue;
                }
                skip_below = None;
            }
            let expanded = self.quick_opens_folds() || !self.collapsed.contains(&node);
            if !expanded {
                skip_below = Some(depth);
            }
            let raw = if entry.title.is_empty() {
                "Untitled".to_string()
            } else {
                entry.title.clone()
            };
            let (leading, rest) = split_leading_emoji(&raw);
            let icon = leading.map(str::to_owned);
            let label = if leading.is_some() {
                rest.to_owned()
            } else {
                raw
            };
            self.rows.push(Row {
                node,
                depth,
                label,
                // Off the entry's own manifest kind, now that one tree holds
                // every kind. **A file is the exception, not the rule**: every
                // other listed kind — a page, a canvas, a folder — opens as a
                // tab (`MainView::document_view` picks the view), and a file
                // is what a click only selects.
                kind: if entry.kind == KIND_FILE {
                    Kind::File
                } else {
                    Kind::Document
                },
                mime: entry.mime.clone(),
                icon,
                has_children: has_children.contains(&entry.id),
                expanded,
                file_state: self.file_state_of(node),
                note: entry.note.map(|note| NodeId::from_uuid(note.as_uuid())),
            });
            self.row_kinds.insert(node, listed_kind(&entry.kind));
        }
        if mode == NavigatorMode::Library {
            self.push_directory_rows();
        }

        self.restore_focus(keep);
        self.apply_quick_filter();
        self.selection
            .retain(|id| self.rows.iter().any(|r| r.node == *id));
        self.selection_anchor = self
            .selection_anchor
            .filter(|id| self.rows.iter().any(|r| r.node == *id));
        let n = self.rows.len();
        span.stop_with(|| format!("{n} rows"));
    }

    /// The virtual Unassigned bucket's row key. The nil UUID cannot collide
    /// with a minted project or session id — both are v4 — and giving the
    /// bucket a minted id would make it look like a project something could
    /// address. It is a presentation identity, exactly as Koru Terminal's
    /// `GroupId::Unassigned` is: never renamable, never a destination.
    fn agent_unassigned_node() -> NodeId {
        NodeId::from_uuid(uuid::Uuid::nil())
    }

    pub fn code_worktree_node(project: ProjectId, path: &str) -> NodeId {
        let norm =
            koru_git::normalize_path_for_compare(path, koru_git::platform_case_insensitive());
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"koru-code-wt\0");
        hasher.update(project.as_uuid().as_bytes());
        hasher.update(norm.as_bytes());
        let hash = hasher.finalize();
        let bytes: [u8; 16] = hash.as_bytes()[..16].try_into().unwrap();
        NodeId::from_uuid(uuid::Uuid::from_bytes(bytes))
    }

    fn code_info_node(project: ProjectId, discovery: bool) -> NodeId {
        let mut hasher = blake3::Hasher::new();
        if discovery {
            hasher.update(b"discovery");
        }
        hasher.update(b"koru-code-info\0");
        hasher.update(project.as_uuid().as_bytes());
        let hash = hasher.finalize();
        let bytes: [u8; 16] = hash.as_bytes()[..16].try_into().unwrap();
        NodeId::from_uuid(uuid::Uuid::from_bytes(bytes))
    }

    fn code_hidden_inactive_node(project: ProjectId) -> NodeId {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"koru-code-hidden-inactive\0");
        hasher.update(project.as_uuid().as_bytes());
        let hash = hasher.finalize();
        let bytes: [u8; 16] = hash.as_bytes()[..16].try_into().unwrap();
        NodeId::from_uuid(uuid::Uuid::from_bytes(bytes))
    }

    /// Whether `node` is a Git-backed Code project row that supports creating a new worktree.
    fn code_git_project_for_row(&self, node: NodeId) -> Option<ProjectId> {
        if self.mode != NavigatorMode::Code {
            return None;
        }
        let project = self
            .agent_projects
            .iter()
            .find(|p| NodeId::from_uuid(p.id.as_uuid()) == node)?;
        (project.root_directory.is_some() && self.agent_project_has_git(project.id))
            .then_some(project.id)
    }

    /// Whether the project's folder is in a Git repository, as far as it has
    /// been read.
    pub fn agent_project_has_git(&self, id: ProjectId) -> bool {
        matches!(
            self.code_worktrees.get(&id),
            Some(koru_session_protocol::WorktreeListOutcome::Worktrees { .. })
        )
    }

    /// Whether this row names a session (as against a project group).
    fn is_agent_session_row(&self, node: NodeId) -> bool {
        self.agent_session_ids.contains_key(&node)
    }

    /// The *Runs* heading. A presentation identity like the *Projects* one:
    /// never a fold, never a destination, never a thing to open.
    fn agent_runs_header_node() -> NodeId {
        NodeId::from_uuid(uuid::Uuid::from_u128(2))
    }

    /// The *Schedules* heading. Like Projects/Runs it is section furniture,
    /// never a schedule row or an action target.
    fn agent_schedules_header_node() -> NodeId {
        NodeId::from_uuid(uuid::Uuid::from_u128(3))
    }

    fn schedule_node(&mut self, key: ScheduleNode) -> NodeId {
        *self.agent_schedule_nodes.entry(key).or_default()
    }

    /// Replace the run half of the Agents catalog. Returns whether the rows
    /// showing changed, so an unchanged listing costs no rebuild.
    pub fn set_agent_runs(&mut self, runs: Vec<koru_runs_ui::RunRow>) -> bool {
        if self.agent_runs == runs {
            return false;
        }
        self.agent_runs = runs;
        if self.mode != NavigatorMode::Code {
            return false;
        }
        self.rebuild_agent_rows();
        true
    }

    /// Replace the schedule half of the Agents catalog. Read-only rows are
    /// already localized and joined to the run index by `ScheduleIndex`.
    pub(crate) fn set_agent_schedules(
        &mut self,
        schedules: Vec<crate::schedule_index::ScheduleRow>,
        state: crate::schedule_index::CatalogState,
    ) -> bool {
        if self.agent_schedules_known
            && self.agent_schedules == schedules
            && self.agent_schedule_state == state
        {
            return false;
        }
        self.agent_schedules = schedules;
        self.agent_schedule_state = state;
        self.agent_schedules_known = true;
        if self.mode != NavigatorMode::Code {
            return false;
        }
        self.rebuild_agent_rows();
        true
    }

    /// Resolve only schedule parents and their metadata. A fired Run child and
    /// the Schedules heading are not aliases for schedule management.
    pub(crate) fn agent_schedule_at(&self, node: NodeId) -> Option<koru_delegate_core::ScheduleId> {
        self.agent_schedule_ids
            .get(&node)
            .copied()
            .or_else(|| self.agent_schedule_metadata_ids.get(&node).copied())
    }

    pub(crate) fn agent_schedule_node(
        &self,
        schedule: koru_delegate_core::ScheduleId,
    ) -> Option<NodeId> {
        self.agent_schedule_nodes
            .get(&ScheduleNode::Schedule(schedule))
            .copied()
    }

    pub(crate) fn agent_schedule_label_rect(
        &self,
        area: Rect,
        schedule: koru_delegate_core::ScheduleId,
    ) -> Option<Rect> {
        let node = self
            .agent_schedule_nodes
            .get(&ScheduleNode::Schedule(schedule))?;
        self.row_label_rect(area, *node)
    }

    /// Which run a row names, if it names one. What the suite asks so a
    /// press can be checked against the row it landed on rather than
    /// against the outcome the press happened to produce.
    #[cfg(test)]
    pub fn agent_run(&self, node: NodeId) -> Option<koru_delegate_core::RunId> {
        self.agent_run_ids.get(&node).copied()
    }

    /// The runs this navigator is listing, as the container last pushed
    /// them. Read when a menu or a drag has to say what a run *is* —
    /// whether it is still working, and whether it produced anything — and
    /// the container's own copy is the index behind this one.
    pub fn agent_runs(&self) -> &[koru_runs_ui::RunRow] {
        &self.agent_runs
    }

    /// The session id for a session row in the Code tree.
    pub fn agent_session_id(&self, node: NodeId) -> Option<SessionId> {
        self.agent_session_ids.get(&node).copied()
    }

    /// **Whether a run in this listing is driving `session`.**
    ///
    /// What the container asks before opening a session tab: a session a run
    /// holds the controller of opens read-only (ADR-361). Asked of the tree
    /// rather than of the index behind it, because the tree's listing is the
    /// one the person just clicked in.
    pub fn session_belongs_to_a_run(&self, session: SessionId) -> bool {
        self.agent_runs
            .iter()
            .any(|run| run.session == Some(session))
    }

    /// The product mark a session row wears — the **same** projection the tab
    /// draws (`koru_draw::brand::for_profile` over the session's frozen wire
    /// key), so the row and its tab cannot show different faces (Q-E7 P6).
    /// `None` for a custom profile or a built-in this build predates; the row
    /// then keeps the generic terminal glyph.
    fn agent_session_mark(&self, node: NodeId) -> Option<koru_draw::brand::ProfileMark> {
        let session = self.agent_session_ids.get(&node)?;
        let summary = self
            .agent_sessions
            .iter()
            .find(|summary| summary.id == *session)?;
        match &summary.profile {
            SessionProfileKey::BuiltIn(key) => koru_draw::brand::for_profile(key.as_str()),
            SessionProfileKey::Custom(_) => None,
        }
    }

    /// The device's projects the *Move to project ▸* flyout offers, in the
    /// tree's own collation and under the same workspace-scope visibility the
    /// rows use — the menu affordance for the verb P5's drag already sends.
    /// Read by the container when it opens a session's right-click menu.
    pub fn agent_menu_projects(&self) -> Vec<(ProjectId, String)> {
        let current = (
            self.current_profile.map(|p| p.as_uuid()),
            self.current.map(|w| w.as_uuid()),
        );
        let mut visible: Vec<&ProjectSummary> = self
            .agent_projects
            .iter()
            .filter(|project| match project.workspace_scope {
                None => true,
                Some(scope) => {
                    current
                        == (
                            Some(scope.profile.as_uuid()),
                            Some(scope.workspace.as_uuid()),
                        )
                }
            })
            .collect();
        visible.sort_by_key(|project| (project.name.to_lowercase(), project.id));
        visible
            .into_iter()
            .map(|project| (project.id, project.name.clone()))
            .collect()
    }

    /// The project a session is filed under, for dimming its current row in the
    /// *Move to project ▸* flyout.
    pub fn agent_session_project_of(&self, session: SessionId) -> Option<ProjectId> {
        self.agent_session_project(session)
    }

    /// The project a group row names, when it names one — `None` for the
    /// bucket and the heading, which is what every caller needing a real
    /// mutation target checks (the same shape as Koru Terminal's
    /// `GroupId::project`).
    pub fn agent_project_at(&self, node: NodeId) -> Option<ProjectId> {
        self.agent_projects
            .iter()
            .find(|project| NodeId::from_uuid(project.id.as_uuid()) == node)
            .map(|project| project.id)
    }

    /// The registry's current name for a project, for seeding the rename
    /// prompt with what is already true.
    pub fn agent_project_name(&self, id: ProjectId) -> Option<&str> {
        self.agent_projects
            .iter()
            .find(|project| project.id == id)
            .map(|project| project.name.as_str())
    }

    /// The project's recorded folder, if it has one. What the launch path
    /// starts sessions in, and what S11's refusal checks against.
    pub fn agent_project_root(&self, id: ProjectId) -> Option<&str> {
        self.agent_projects
            .iter()
            .find(|project| project.id == id)?
            .root_directory
            .as_deref()
    }

    /// Display names of every starting or running session placed in project `id`,
    /// ordered by creation time then id.
    pub fn agent_project_running_sessions(&self, id: ProjectId) -> Vec<String> {
        let mut live: Vec<&SessionSummary> = self
            .agent_sessions
            .iter()
            .filter(|session| {
                session.project_id == Some(id)
                    && matches!(
                        session.process,
                        ProcessState::Starting | ProcessState::Running
                    )
            })
            .collect();
        live.sort_by_key(|session| (session.created_at_ms, session.id));
        live.into_iter()
            .map(|session| session.display_name.clone())
            .collect()
    }

    /// The catalog project a session is filed under, for the drop path's
    /// no-op check (dropping a session where it already is moves nothing).
    fn agent_session_project(&self, session: SessionId) -> Option<ProjectId> {
        self.agent_sessions
            .iter()
            .find(|summary| summary.id == session)
            .and_then(|summary| summary.project_id)
    }

    /// The scope a project created from this window carries: the window's own
    /// `(profile, workspace)` — Koru Terminal's `creation_scope`, read off the
    /// context the header already shows. Through the string form because that
    /// is the typed ids' only constructor besides `mint`, and minting here
    /// would invent an identity rather than copy the catalog's. `None` (no
    /// context yet, or a non-v4 id) creates the project unscoped, which is
    /// visible everywhere rather than orphaned nowhere.
    pub fn agent_creation_scope(&self) -> Option<WorkspaceScope> {
        let profile = self
            .current_profile?
            .as_uuid()
            .hyphenated()
            .to_string()
            .parse()
            .ok()?;
        let workspace = self
            .current?
            .as_uuid()
            .hyphenated()
            .to_string()
            .parse()
            .ok()?;
        Some(WorkspaceScope { profile, workspace })
    }

    /// What opening the row `node` means in the mode showing. The manifest
    /// modes open the node; an Agents session row asks for its tab, and an
    /// Agents group row is a place, not a thing to open.
    fn open_row_outcome(&self, node: NodeId) -> Outcome {
        if let Some(entry) = self.directory_row(node) {
            return super::directory_tree::action_for(entry)
                .map(Outcome::Directory)
                .unwrap_or(Outcome::Consumed);
        }
        if self.mode != NavigatorMode::Code {
            return Outcome::OpenNode(node);
        }
        if let Some(run) = self.agent_schedule_run_ids.get(&node) {
            return Outcome::OpenRun(*run);
        }
        if self.agent_schedule_ids.contains_key(&node)
            || self.agent_schedule_metadata.contains(&node)
            || node == Self::agent_schedules_header_node()
        {
            return Outcome::Consumed;
        }
        if let Some(run) = self.agent_run_ids.get(&node) {
            return Outcome::OpenRun(*run);
        }
        if let Some(chat_id) = self.code_chat_session_ids.get(&node).copied() {
            return Outcome::OpenAiChat(chat_id);
        }
        if let Some((project, path)) = self.code_worktree_rows.get(&node) {
            return Outcome::OpenWorktree {
                project: *project,
                path: path.clone(),
            };
        }
        if let Some(project) = self.code_retries.get(&node) {
            return Outcome::RetryWorktrees(*project);
        }
        if self.code_info_rows.contains(&node) {
            return Outcome::Consumed;
        }
        if self.code_hidden_inactive_rows.contains_key(&node) {
            return Outcome::Consumed;
        }
        match self.agent_session_ids.get(&node) {
            Some(session) => Outcome::OpenSession(*session),
            None => Outcome::Consumed,
        }
    }

    /// A press on an Agents **group** row, after the caret and the session
    /// rows have declined it: the row folds in place — the whole row answers,
    /// not only the caret, because a plain press on a group has nothing else
    /// it could mean (its verbs are the right-click menu's).
    fn agents_row_pressed(&mut self, node: NodeId) -> Outcome {
        if let Some(run) = self.agent_schedule_run_ids.get(&node).copied() {
            return Outcome::OpenRun(run);
        }
        if self.agent_schedule_metadata.contains(&node)
            || node == Self::agent_schedules_header_node()
        {
            return Outcome::Consumed;
        }
        if let Some(session) = self.agent_session_ids.get(&node).copied() {
            return Outcome::OpenSession(session);
        }
        if let Some(chat_id) = self.code_chat_session_ids.get(&node).copied() {
            return Outcome::OpenAiChat(chat_id);
        }
        if let Some(run) = self.agent_run_ids.get(&node).copied() {
            return Outcome::OpenRun(run);
        }
        if let Some((project, path)) = self.code_worktree_rows.get(&node) {
            return Outcome::OpenWorktree {
                project: *project,
                path: path.clone(),
            };
        }
        if let Some(project) = self.code_retries.get(&node) {
            return Outcome::RetryWorktrees(*project);
        }
        if self.code_info_rows.contains(&node) {
            return Outcome::Consumed;
        }
        if self.code_hidden_inactive_rows.contains_key(&node) {
            self.set_code_hide_inactive(false);
            return Outcome::Consumed;
        }
        let has_children = self
            .rows
            .iter()
            .find(|row| row.node == node)
            .is_some_and(|row| row.has_children);
        if has_children {
            let expanded = self.agent_collapsed.remove(&node);
            if !expanded {
                self.agent_collapsed.insert(node);
            }
            self.start_turn(node, expanded);
        }
        Outcome::Consumed
    }

    /// Build rows from the **session catalog**: this workspace's projects,
    /// each with its sessions beneath it, then the virtual Unassigned bucket.
    ///
    /// The visibility rule is a lean reading of the deleted Terminal app's
    /// `placement()` (ADR-264): a project scoped to
    /// exactly this window's `(profile, workspace)` is shown, a project with
    /// no scope is shown (it belongs to no workspace, so no workspace's
    /// filter excludes it — and this pane has no bottom group to file it
    /// under yet), and a project scoped elsewhere is hidden **with its
    /// sessions** — hiding the group and stranding its rows in the bucket
    /// would relabel placed work as unplaced. The orphan/repair area stays
    /// Koru Terminal's: it needs the including-deleted workspace catalog,
    /// which this pane does not hold, and inventing a repair surface without
    /// it would be guessing about somebody's workspaces.
    ///
    /// A session whose project id names nothing the registry has — or that
    /// nobody placed — is *unplaced*, which is the bucket.
    ///
    /// Ordering is the catalog surface's own collation (ADR-264): projects by
    /// case-folded name then id, sessions by creation time then id, so equal
    /// names still order deterministically instead of shuffling.
    fn rebuild_agent_rows(&mut self) {
        let span = koru_core::timing::Span::start("explore rebuild (agents)");
        self.rows.clear();
        self.slides.clear();
        let keep = self.focus.take();
        self.agent_session_ids.clear();
        self.agent_run_ids.clear();
        self.agent_runs_working.clear();
        self.agent_runs_paused.clear();
        self.agent_schedule_ids.clear();
        self.agent_schedules_paused.clear();
        self.agent_schedule_run_ids.clear();
        self.agent_schedule_metadata.clear();
        self.agent_schedule_metadata_ids.clear();
        self.code_worktree_rows.clear();
        self.code_worktree_chat_titles.clear();
        self.code_worktree_needs_you.clear();
        self.code_worktree_unread.clear();
        self.code_worktree_home_rows.clear();
        self.code_session_states.clear();
        self.code_session_providers.clear();
        self.code_chat_session_ids.clear();
        self.code_worktree_collapsed_badges.clear();
        self.code_info_rows.clear();
        self.code_project_full_worktrees.clear();
        self.code_project_visible_worktrees.clear();
        self.code_session_row_meta.clear();
        self.code_group_sessions.clear();
        self.code_hidden_inactive_rows.clear();
        self.code_loading.clear();
        self.code_retries.clear();

        // Allocate schedule presentation identities before collapse-all reads
        // them. The map keeps the same row stable across list invalidations.
        let schedules = self.agent_schedules.clone();
        for schedule in &schedules {
            self.schedule_node(ScheduleNode::Schedule(schedule.schedule));
        }

        let current = (
            self.current_profile.map(|p| p.as_uuid()),
            self.current.map(|w| w.as_uuid()),
        );
        let mut visible: Vec<&ProjectSummary> = self
            .agent_projects
            .iter()
            .filter(|project| match project.workspace_scope {
                None => true,
                Some(scope) => {
                    current
                        == (
                            Some(scope.profile.as_uuid()),
                            Some(scope.workspace.as_uuid()),
                        )
                }
            })
            .collect();
        visible.sort_by_key(|project| (project.name.to_lowercase(), project.id));
        let known: HashSet<ProjectId> = self.agent_projects.iter().map(|p| p.id).collect();

        // **The sessions a run is driving belong to that run**, not to the
        // bucket. A delegated run works in a temporary folder and so has no
        // project, which put its session under *Unassigned* with nothing
        // saying what it was for — three rows reading *Codex (Embedded)*
        // beside three runs, and no line between them. A session named by a
        // run in this window's listing is drawn under that run below, and
        // is skipped here so it appears once.
        //
        // A session whose run this window does not know still goes in the
        // bucket: the listing is one device's answer about one workspace,
        // and a session it cannot account for is not a session to hide.
        let claimed: HashMap<SessionId, usize> = self
            .agent_runs
            .iter()
            .enumerate()
            .filter_map(|(index, run)| run.session.map(|session| (session, index)))
            .collect();

        // Sessions, grouped: placed under a project the registry knows, or in
        // the bucket. A hidden project's sessions stay in the map and are
        // never emitted — scoped-away work hides whole, it does not migrate.
        let mut grouped: HashMap<Option<ProjectId>, Vec<&SessionSummary>> = HashMap::new();
        for session in &self.agent_sessions {
            if claimed.contains_key(&session.id) {
                continue;
            }
            let group = match session.project_id {
                Some(id) if known.contains(&id) => Some(id),
                _ => None,
            };
            grouped.entry(group).or_default().push(session);
        }
        for sessions in grouped.values_mut() {
            sessions.sort_by_key(|session| (session.created_at_ms, session.id));
        }

        // Collapse all / expand all, over the groups this projection has.
        match self.pending_fold.take() {
            Some(fold::Fold::Expand) => self.agent_collapsed.clear(),
            Some(fold::Fold::Collapse) => {
                self.agent_collapsed = visible
                    .iter()
                    .filter(|project| {
                        grouped
                            .get(&Some(project.id))
                            .is_some_and(|sessions| !sessions.is_empty())
                    })
                    .map(|project| NodeId::from_uuid(project.id.as_uuid()))
                    .chain(
                        grouped
                            .get(&None)
                            .is_some_and(|sessions| !sessions.is_empty())
                            .then(Self::agent_unassigned_node),
                    )
                    // A run with its session under it folds like a group,
                    // because that is what it now is.
                    .chain(
                        self.agent_runs
                            .iter()
                            .filter(|run| run.session.is_some())
                            .map(|run| NodeId::from_uuid(run.run.as_uuid())),
                    )
                    .chain(schedules.iter().filter_map(|schedule| {
                        self.agent_schedule_nodes
                            .get(&ScheduleNode::Schedule(schedule.schedule))
                            .copied()
                    }))
                    .collect();
            }
            None => {}
        }

        let run_claimed: HashSet<SessionId> = claimed.keys().copied().collect();
        let current_profile_str = self
            .current_profile
            .map(|p| p.as_uuid().hyphenated().to_string());
        let profile_names: HashMap<String, String> = self
            .profiles
            .iter()
            .map(|p| (p.id.as_uuid().hyphenated().to_string(), p.name.clone()))
            .collect();
        let projection =
            crate::code::projection::project_code(&crate::code::projection::ProjectionInput {
                visible_projects: &visible,
                all_known_project_ids: &known,
                worktrees_by_project: &self.code_worktrees,
                statuses_by_path: &self.code_statuses,
                sessions: &self.agent_sessions,
                run_claimed_sessions: &run_claimed,
                chat_activity: &self.code_chat_activity,
                row_errors: &self.code_row_errors,
                current_profile_id: current_profile_str.as_deref(),
                profile_names: &profile_names,
                case_insensitive: koru_git::platform_case_insensitive(),
            });

        let lang = crate::format::lang();
        let ci = koru_git::platform_case_insensitive();
        let open_folds = self.quick_opens_folds();
        for proj in projection.projects {
            let node = NodeId::from_uuid(proj.project.id.as_uuid());
            let expanded = open_folds || !self.agent_collapsed.contains(&node);
            let local_chats = if !matches!(
                &proj.body,
                crate::code::projection::ProjectedProjectBody::Worktrees(_)
            ) {
                proj.project
                    .root_directory
                    .as_deref()
                    .map(|root| koru_git::normalize_path_for_compare(root, ci))
                    .and_then(|norm| self.code_worktree_open_chats.get(&norm))
                    .cloned()
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            use crate::code::refresh::Discovery;
            use koru_i18n::code::Key as CodeKey;
            let discovery = self.code_discovery.get(&proj.project.id).copied();
            let cached = self.code_worktrees.contains_key(&proj.project.id);
            let message = match discovery {
                Some(Discovery::Loading(_)) if cached || !expanded => {
                    self.agent_runs_working.insert(node);
                    None
                }
                Some(Discovery::Loading(_)) => Some(CodeKey::LoadingWorktrees),
                Some(Discovery::Slow(_)) => Some(CodeKey::StillLoadingWorktrees),
                Some(Discovery::Failed) => Some(CodeKey::RetryWorktrees),
                None => None,
            };
            let has_children = discovery.is_some()
                || match &proj.body {
                    crate::code::projection::ProjectedProjectBody::Worktrees(wts) => {
                        !wts.is_empty()
                    }
                    crate::code::projection::ProjectedProjectBody::GitUnavailable { .. } => true,
                    crate::code::projection::ProjectedProjectBody::LocalFolder(sessions) => {
                        !sessions.is_empty() || !local_chats.is_empty()
                    }
                };
            self.rows.push(Row {
                node,
                depth: 0,
                label: proj.project.name.clone(),
                kind: Kind::Task,
                mime: None,
                icon: None,
                has_children,
                expanded,
                file_state: FileState::Present,
                note: None,
            });
            if !expanded {
                continue;
            }
            if let Some(key) = message {
                let info = Self::code_info_node(proj.project.id, true);
                self.code_info_rows.insert(info);
                match discovery {
                    Some(Discovery::Loading(start) | Discovery::Slow(start)) => {
                        self.code_loading.insert(info, start);
                    }
                    Some(Discovery::Failed) => {
                        self.code_retries.insert(info, proj.project.id);
                    }
                    None => {}
                }
                self.rows.push(Row {
                    node: info,
                    depth: 1,
                    label: koru_i18n::code::t(lang, key).to_owned(),
                    kind: Kind::Task,
                    mime: None,
                    icon: None,
                    has_children: false,
                    expanded: true,
                    file_state: FileState::Present,
                    note: None,
                });
            }
            match proj.body {
                crate::code::projection::ProjectedProjectBody::Worktrees(mut wts) => {
                    let ci = koru_git::platform_case_insensitive();
                    self.code_order
                        .sort_worktrees(proj.project.id, &mut wts, |wt| {
                            crate::code::order::worktree_item_key(&wt.summary.path, ci)
                        });
                    let full_keys: Vec<String> = wts
                        .iter()
                        .map(|wt| crate::code::order::worktree_item_key(&wt.summary.path, ci))
                        .collect();
                    self.code_project_full_worktrees
                        .insert(proj.project.id, full_keys);

                    let hide_inactive = self.code_hide_inactive && !open_folds;
                    let mut visible_keys: Vec<String> = Vec::with_capacity(wts.len());
                    let mut hidden_inactive: usize = 0;

                    for wt in wts {
                        let norm_wt = koru_git::normalize_path_for_compare(&wt.summary.path, ci);
                        let open_chats = self
                            .code_worktree_open_chats
                            .get(&norm_wt)
                            .cloned()
                            .unwrap_or_default();
                        let has_children = !wt.sessions.is_empty() || !open_chats.is_empty();
                        if hide_inactive && !has_children {
                            hidden_inactive += 1;
                            continue;
                        }
                        visible_keys
                            .push(crate::code::order::worktree_item_key(&wt.summary.path, ci));

                        let wt_node = Self::code_worktree_node(proj.project.id, &wt.summary.path);
                        self.code_worktree_rows
                            .insert(wt_node, (proj.project.id, wt.summary.path.clone()));
                        if wt.summary.home {
                            self.code_worktree_home_rows.insert(wt_node);
                        }
                        if let Some(chat_id) = wt
                            .summary
                            .koru
                            .as_ref()
                            .and_then(|meta| meta.chat.as_deref())
                            && let Some(chat) = self
                                .chats
                                .chats()
                                .iter()
                                .find(|chat| chat.id.to_string() == chat_id)
                            && !chat.title.trim().is_empty()
                        {
                            self.code_worktree_chat_titles
                                .insert(wt_node, chat.title.clone());
                        }
                        match wt.agent_status {
                            koru_chats_ui::ChatStatus::Working => {
                                self.agent_runs_working.insert(wt_node);
                            }
                            koru_chats_ui::ChatStatus::NeedsYou => {
                                self.code_worktree_needs_you.insert(wt_node);
                            }
                            koru_chats_ui::ChatStatus::Unread => {
                                self.code_worktree_unread.insert(wt_node);
                            }
                            koru_chats_ui::ChatStatus::Idle => {}
                        }
                        let ended_count = self
                            .code_worktree_ended_counts
                            .get(&norm_wt)
                            .copied()
                            .unwrap_or(0);

                        let mut any_needs_you = self.code_worktree_needs_you.contains(&wt_node);
                        let mut badge_providers: Vec<String> = Vec::new();
                        for chat in &open_chats {
                            if chat.state
                                == crate::code::worktree_view::WorktreeSessionState::NeedsYou
                            {
                                any_needs_you = true;
                            }
                            badge_providers.push(chat.provider_id.clone());
                        }
                        for session in &wt.sessions {
                            let st = crate::code::worktree_view::session_state_of(session);
                            if st == crate::code::worktree_view::WorktreeSessionState::NeedsYou {
                                any_needs_you = true;
                            }
                            let (pid, _) =
                                crate::code::worktree_view::provider_for_session_summary(session);
                            badge_providers.push(pid);
                        }
                        if !badge_providers.is_empty() || ended_count > 0 {
                            self.code_worktree_collapsed_badges
                                .insert(wt_node, (any_needs_you, badge_providers, ended_count));
                        }

                        let label = wt.summary.name.clone();
                        let wt_expanded = open_folds || !self.agent_collapsed.contains(&wt_node);
                        self.rows.push(Row {
                            node: wt_node,
                            depth: 1,
                            label,
                            kind: Kind::Task,
                            mime: None,
                            icon: None,
                            has_children,
                            expanded: wt_expanded,
                            file_state: FileState::Present,
                            note: None,
                        });
                        if wt_expanded {
                            let group_key = crate::code::order::worktree_session_group_key(
                                proj.project.id,
                                &wt.summary.path,
                                ci,
                            );
                            self.push_code_sessions(
                                proj.project.id,
                                group_key,
                                2,
                                open_chats,
                                wt.sessions,
                            );
                        }
                    }
                    self.code_project_visible_worktrees
                        .insert(proj.project.id, visible_keys);
                    if hidden_inactive > 0 {
                        let hidden_node = Self::code_hidden_inactive_node(proj.project.id);
                        self.code_hidden_inactive_rows
                            .insert(hidden_node, (proj.project.id, hidden_inactive));
                        let label =
                            koru_i18n::code::t(lang, koru_i18n::code::Key::InactiveWorktreesHidden)
                                .replace("{count}", &hidden_inactive.to_string());
                        self.rows.push(Row {
                            node: hidden_node,
                            depth: 1,
                            label,
                            kind: Kind::Task,
                            mime: None,
                            icon: None,
                            has_children: false,
                            expanded: true,
                            file_state: FileState::Present,
                            note: None,
                        });
                    }
                }
                crate::code::projection::ProjectedProjectBody::GitUnavailable {
                    found_version: _,
                    sessions,
                } => {
                    let info_node = Self::code_info_node(proj.project.id, false);
                    self.code_info_rows.insert(info_node);
                    self.rows.push(Row {
                        node: info_node,
                        depth: 1,
                        label: koru_i18n::code::t(lang, koru_i18n::code::Key::NeedsGitMessage)
                            .to_owned(),
                        kind: Kind::Task,
                        mime: None,
                        icon: None,
                        has_children: false,
                        expanded: true,
                        file_state: FileState::Present,
                        note: None,
                    });
                    let group_key = crate::code::order::project_session_group_key(proj.project.id);
                    self.push_code_sessions(proj.project.id, group_key, 1, local_chats, sessions);
                }
                crate::code::projection::ProjectedProjectBody::LocalFolder(sessions) => {
                    let group_key = crate::code::order::project_session_group_key(proj.project.id);
                    self.push_code_sessions(proj.project.id, group_key, 1, local_chats, sessions);
                }
            }
        }

        // Unassigned and Schedules sections are intentionally omitted in Koru Projects;
        // the Code sidebar shows Projects (with the dashed "No projects yet" empty
        // card when none exist) and active Runs when present.
        let _ = projection.other_sessions;
        self.agent_schedule_nodes.clear();

        // **The runs, under their own heading.** Below the sessions because
        // a session is what is happening now and a run is what was asked
        // for; a person looking for the thing they started yesterday scrolls
        // to it rather than hunting for it among live processes.
        if !self.agent_runs.is_empty() {
            self.rows.push(Row {
                node: Self::agent_runs_header_node(),
                depth: 0,
                label: "Runs".to_owned(),
                kind: Kind::Task,
                mime: None,
                icon: None,
                has_children: false,
                expanded: true,
                file_state: FileState::Present,
                note: None,
            });
            for run in &self.agent_runs {
                let node = NodeId::from_uuid(run.run.as_uuid());
                self.agent_run_ids.insert(node, run.run);
                // **A run that is still working turns; one that is waiting
                // for a person is paused; one that has stopped keeps the
                // folder.** The answer is the listing's own
                // (`koru_runs_ui::motion`), whose *unfinished* half is what
                // the run index polls by — so nothing turns on a list that is
                // not being refreshed, and an interrupted run is still
                // watched without pretending work is happening in it.
                match run.motion {
                    koru_runs_ui::Motion::Working => {
                        self.agent_runs_working.insert(node);
                    }
                    koru_runs_ui::Motion::Paused => {
                        self.agent_runs_paused.insert(node);
                    }
                    koru_runs_ui::Motion::Still => {}
                }
                // The session this run is being driven in, when this device
                // is driving one and the catalog still has it. A run whose
                // session ended has no child and folds to nothing.
                let session = run
                    .session
                    .and_then(|id| self.agent_sessions.iter().find(|summary| summary.id == id));
                let expanded = open_folds || !self.agent_collapsed.contains(&node);
                self.rows.push(Row {
                    node,
                    depth: 1,
                    // **The run's name, not its objective.** A sentence is
                    // not a name you can point at in a list; the objective
                    // is the Overview's own section, one press away.
                    label: run.name.clone(),
                    kind: Kind::Task,
                    mime: None,
                    icon: None,
                    has_children: session.is_some(),
                    expanded,
                    file_state: FileState::Present,
                    // A row's `note` is a document a file carries, not a
                    // sentence — where a run got to is the run view's
                    // Overview, which is one press away.
                    note: None,
                });
                if let Some(session) = session.filter(|_| expanded) {
                    let row = NodeId::from_uuid(session.id.as_uuid());
                    self.agent_session_ids.insert(row, session.id);
                    self.rows.push(Row {
                        node: row,
                        depth: 2,
                        label: session.display_name.clone(),
                        kind: Kind::Task,
                        mime: None,
                        icon: None,
                        has_children: false,
                        expanded: true,
                        file_state: FileState::Present,
                        note: None,
                    });
                }
            }
        }

        // Drop fold entries naming groups the catalog no longer has — but not
        // while the catalog is empty, which is also what a window holds
        // between opening and the backend's first answer.
        if !self.agent_projects.is_empty() || !self.agent_sessions.is_empty() {
            let live: HashSet<NodeId> = self
                .agent_projects
                .iter()
                .map(|project| NodeId::from_uuid(project.id.as_uuid()))
                .chain(std::iter::once(Self::agent_unassigned_node()))
                // A run is a group too now, and a run that folded shut must
                // still be shut on the next rebuild.
                .chain(
                    self.agent_runs
                        .iter()
                        .map(|run| NodeId::from_uuid(run.run.as_uuid())),
                )
                .chain(self.agent_schedule_ids.keys().copied())
                // Worktrees can fold shut too — retain every known worktree
                // node across both visible rows and collapsed projects so
                // collapsing a worktree (or its parent project) never drops
                // its fold state on the next rebuild.
                .chain(self.code_worktree_rows.keys().copied())
                .chain(self.code_worktrees.iter().flat_map(|(proj_id, outcome)| {
                    let slice = match outcome {
                        koru_session_protocol::WorktreeListOutcome::Worktrees {
                            worktrees, ..
                        } => worktrees.as_slice(),
                        _ => &[],
                    };
                    slice
                        .iter()
                        .map(move |wt| Self::code_worktree_node(*proj_id, &wt.path))
                }))
                .collect();
            self.agent_collapsed.retain(|id| live.contains(id));
        }

        // Prune stale manual-order entries only once the host catalog for each
        // dimension has answered, so cold-startup loads never drop saved order.
        if self.agent_projects_heard {
            self.code_order.prune_projects(&known);
        }
        for (proj_id, outcome) in &self.code_worktrees {
            if let koru_session_protocol::WorktreeListOutcome::Worktrees { worktrees, .. } = outcome
                && !worktrees.is_empty()
            {
                let live_wts: HashSet<String> = worktrees
                    .iter()
                    .map(|wt| crate::code::order::worktree_item_key(&wt.path, ci))
                    .collect();
                self.code_order.prune_project_worktrees(*proj_id, &live_wts);
            }
        }
        if self.agent_sessions_heard {
            let live_terminals: HashSet<SessionId> = self
                .agent_sessions
                .iter()
                .filter(|s| crate::code::projection::terminal_to_go_to(s, None))
                .map(|s| s.id)
                .collect();
            self.code_order.prune_live_terminals(&live_terminals);
        }

        // **The clock the rings turn on, started once and stopped for good.**
        // It starts when the first working run appears and is kept across
        // rebuilds while any is still working, so a listing that arrives every
        // three seconds does not reset the turn to noon each time. The moment
        // none is working it is dropped, which is what returns `animating` to
        // `false` and stops the shell waking this window (ADR-26).
        self.agent_runs_spin_started = if self.agent_runs_working.is_empty() {
            None
        } else {
            self.agent_runs_spin_started
                .or_else(|| Some(Instant::now()))
        };

        self.restore_focus(keep);
        self.apply_quick_filter();
        self.selection
            .retain(|id| self.rows.iter().any(|r| r.node == *id));
        self.selection_anchor = self
            .selection_anchor
            .filter(|id| self.rows.iter().any(|r| r.node == *id));
        let n = self.rows.len();
        span.stop_with(|| format!("{n} rows"));
    }

    /// Emit unified AI chat + live terminal session rows for one worktree or
    /// local-folder project, applying any saved manual session order.
    fn push_code_sessions(
        &mut self,
        project_id: ProjectId,
        group_key: String,
        depth: u16,
        chats: Vec<CodeWorktreeChatEntry>,
        terminals: Vec<SessionSummary>,
    ) {
        enum Child {
            Chat(CodeWorktreeChatEntry),
            Terminal(SessionSummary),
        }
        impl Child {
            fn key(&self) -> crate::code::order::CodeSessionKey {
                match self {
                    Self::Chat(c) => crate::code::order::CodeSessionKey::Chat(c.chat_id),
                    Self::Terminal(s) => crate::code::order::CodeSessionKey::Terminal(s.id),
                }
            }
        }
        let mut unified: Vec<Child> = Vec::with_capacity(chats.len() + terminals.len());
        unified.extend(chats.into_iter().map(Child::Chat));
        unified.extend(terminals.into_iter().map(Child::Terminal));
        self.code_order
            .sort_sessions(&group_key, &mut unified, Child::key);
        let ordered_keys: Vec<crate::code::order::CodeSessionKey> =
            unified.iter().map(Child::key).collect();
        self.code_group_sessions
            .insert(group_key.clone(), ordered_keys);

        for item in unified {
            match item {
                Child::Chat(chat) => {
                    let row = NodeId::from_uuid(chat.chat_id.as_uuid());
                    let key = crate::code::order::CodeSessionKey::Chat(chat.chat_id);
                    self.code_chat_session_ids.insert(row, chat.chat_id);
                    self.code_session_states.insert(row, chat.state);
                    self.code_session_providers.insert(row, chat.provider_id);
                    self.code_session_row_meta
                        .insert(row, (project_id, group_key.clone(), key, depth));
                    if chat.state == crate::code::worktree_view::WorktreeSessionState::Working {
                        self.agent_runs_working.insert(row);
                    }
                    self.rows.push(Row {
                        node: row,
                        depth,
                        label: chat.title,
                        kind: Kind::Task,
                        mime: None,
                        icon: None,
                        has_children: false,
                        expanded: true,
                        file_state: FileState::Present,
                        note: None,
                    });
                }
                Child::Terminal(session) => {
                    let row = NodeId::from_uuid(session.id.as_uuid());
                    let key = crate::code::order::CodeSessionKey::Terminal(session.id);
                    let st = crate::code::worktree_view::session_state_of(&session);
                    let (pid, _) =
                        crate::code::worktree_view::provider_for_session_summary(&session);
                    self.agent_session_ids.insert(row, session.id);
                    self.code_session_states.insert(row, st);
                    self.code_session_providers.insert(row, pid);
                    self.code_session_row_meta
                        .insert(row, (project_id, group_key.clone(), key, depth));
                    if st == crate::code::worktree_view::WorktreeSessionState::Working {
                        self.agent_runs_working.insert(row);
                    }
                    self.rows.push(Row {
                        node: row,
                        depth,
                        label: session.display_name,
                        kind: Kind::Task,
                        mime: None,
                        icon: None,
                        has_children: false,
                        expanded: true,
                        file_state: FileState::Present,
                        note: None,
                    });
                }
            }
        }
    }

    /// Move the currently focused Code worktree or session row one sibling slot
    /// up (`up == true`) or down (`up == false`) via keyboard shortcut.
    fn nudge_focused_code_row(&mut self, area: Rect, focus_index: usize, up: bool) -> bool {
        let Some(node) = self.rows.get(focus_index).map(|r| r.node) else {
            return false;
        };
        let moved = if let Some((project_id, path)) = self.code_worktree_rows.get(&node).cloned() {
            let ci = koru_git::platform_case_insensitive();
            let wt_key = crate::code::order::worktree_item_key(&path, ci);
            let full = self
                .code_project_full_worktrees
                .get(&project_id)
                .cloned()
                .unwrap_or_default();
            let visible = self
                .code_project_visible_worktrees
                .get(&project_id)
                .cloned()
                .unwrap_or_default();
            self.code_order
                .nudge_visible_worktree(project_id, &full, &visible, &wt_key, up)
        } else if let Some((_, group_key, sess_key, _)) =
            self.code_session_row_meta.get(&node).cloned()
        {
            let current = self
                .code_group_sessions
                .get(&group_key)
                .cloned()
                .unwrap_or_default();
            self.code_order
                .nudge_session(group_key, &current, sess_key, up)
        } else {
            false
        };
        if moved {
            self.rebuild_agent_rows();
            self.focus = Some(node);
            if let Some(next_idx) = self.rows.iter().position(|r| r.node == node) {
                self.scroll_into_view(area, next_idx);
            }
        }
        moved
    }

    fn push_entries(&mut self, ws: &WorkspaceDoc, entries: &[(ExploreEntry, NodeId)]) {
        let mut depth_of: HashMap<DocumentId, u16> = HashMap::new();
        let mut has_children: HashSet<DocumentId> = HashSet::new();
        // A row is keyed by its `NodeId` here rather than by the entry's id, so
        // the parent chain has to be spelled that way too. Pre-order is what
        // makes one pass enough: a parent's node is recorded before any child
        // asks for it.
        let mut node_of: HashMap<DocumentId, NodeId> = HashMap::new();
        self.parents.clear();
        for (entry, node) in entries {
            node_of.insert(entry.id, *node);
            let depth = match entry.parent {
                Some(p) => {
                    has_children.insert(p);
                    if let Some(parent) = node_of.get(&p).copied() {
                        self.parents.insert(*node, parent);
                    }
                    depth_of.get(&p).copied().unwrap_or(0) + 1
                }
                None => 0,
            };
            depth_of.insert(entry.id, depth);
        }

        // Skip the subtree under a collapsed row. Pre-order means everything
        // below a document sits between it and the next entry at its depth or
        // above, so one watermark is enough — the same shape `Body::rebuild`
        // uses to stop at a child document.
        let mut skip_below: Option<u16> = None;
        for (entry, node) in entries {
            let depth = depth_of.get(&entry.id).copied().unwrap_or(0);
            if let Some(above) = skip_below {
                if depth > above {
                    continue;
                }
                skip_below = None;
            }
            let Ok(read) = ws.read(*node) else { continue };
            self.document_appearances
                .insert(*node, DocumentAppearance::from_node(&read));
            let expanded = self.quick_opens_folds() || !self.collapsed.contains(node);
            if !expanded {
                skip_below = Some(depth);
            }
            // **Both counters are zero, and were before this pass too.** They
            // number unnamed images and code blocks ("Image 3"), from when
            // those earned rows of their own; only documents do now, and the
            // old walk had already returned before it could increment either.
            // So `label_for` is reached with a document every time and takes
            // its text branch. Passed explicitly rather than deleted, because
            // the function is still tested on the other kinds and will be
            // wanted again when images or canvases earn rows — see ROADMAP.
            let raw = label_for(&read, 0, 0);
            // A leading emoji in the title is the page icon in the tree (and is
            // stripped from the label so it is not drawn twice). It wins over
            // the explicit F2 page icon; that is only the fallback when the
            // title has no leading emoji.
            let (leading, rest) = split_leading_emoji(&raw);
            let icon = leading
                .map(str::to_owned)
                .or_else(|| read.meta.icon.clone());
            let label = if leading.is_some() {
                rest.to_owned()
            } else {
                raw
            };
            self.rows.push(Row {
                node: *node,
                depth,
                label,
                kind: read.kind,
                mime: match &read.content {
                    koru_core::Content::Blob { mime, .. } => Some(mime.clone()),
                    _ => None,
                },
                icon,
                has_children: has_children.contains(&entry.id),
                expanded,
                file_state: self.file_state_of(*node),
                note: entry.note.map(|note| NodeId::from_uuid(note.as_uuid())),
            });
        }
    }

    /// What the last locality sweep said about this row.
    ///
    /// Unknown means present: a file whose state has not been decided yet draws
    /// as an ordinary row rather than flickering through a placeholder on every
    /// rebuild. Being told a file is here when it is not costs one honest error
    /// on click; the reverse would make the whole list twitch.
    fn file_state_of(&self, node: NodeId) -> FileState {
        self.file_states.get(&node).copied().unwrap_or_default()
    }

    /// Replace what this device knows about which files it holds.
    ///
    /// Computed off the draw path — one blob-hash read per file document plus
    /// the local blob list — and pushed in whenever the manifest changes or a
    /// fetch finishes. Returns whether anything moved, so a caller can skip a
    /// rebuild it does not need.
    pub fn set_file_states(&mut self, states: HashMap<NodeId, FileState>) -> bool {
        if self.file_states == states {
            return false;
        }
        self.file_states = states;
        for row in &mut self.rows {
            row.file_state = self.file_states.get(&row.node).copied().unwrap_or_default();
        }
        true
    }

    /// Mark one row as fetching, or back again, without a whole sweep.
    ///
    /// The click that starts a download has to change the row it just hit, and
    /// waiting for the next locality sweep to say so would leave the press with
    /// no visible answer.
    pub fn set_file_state(&mut self, node: NodeId, state: FileState) {
        self.file_states.insert(node, state);
        if let Some(row) = self.rows.iter_mut().find(|row| row.node == node) {
            row.file_state = state;
        }
    }

    /// Whether this row is listed here but held elsewhere.
    // Test-driven only since the ADR-262 move; kept as the documented seam.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_remote_file(&self, node: NodeId) -> bool {
        self.file_state_of(node) == FileState::Remote
    }

    // -------------------------------------------------- the header and popovers

    /// Tell the pane who and where it is. Cheap and idempotent; returns whether
    /// anything changed, so a caller can skip a repaint.
    ///
    /// `profiles` is **every** profile the machine knows about, not just this
    /// one — that omission is what made the profile switcher unable to switch
    /// profiles: it drew one row, for the profile you were already in.
    pub fn set_context(
        &mut self,
        profiles: Vec<ProfileSummary>,
        current_profile: ProfileId,
        workspaces: Vec<WorkspaceEntry>,
        current: impl Into<Option<WorkspaceId>>,
    ) -> bool {
        let previous_hover = self.live().and_then(|popover| popover.hover);
        let focused_profile = previous_hover
            .and_then(|index| self.popover_rows().get(index).copied())
            .and_then(|row| match row {
                PopoverRow::Profile(i) => self.profiles.get(i).map(|profile| profile.id),
                _ => None,
            });
        let focused_workspace = self
            .live()
            .and_then(|p| p.hover)
            .and_then(|index| self.popover_rows().get(index).copied())
            .and_then(|row| match row {
                PopoverRow::Workspace(i) => self.workspaces.get(i).map(|w| w.id),
                _ => None,
            });
        let current = current.into();
        let changed = self.profiles != profiles
            || self.current_profile != Some(current_profile)
            || self.workspaces != workspaces
            || self.current != current;
        self.profiles = profiles;
        self.current_profile = Some(current_profile);
        self.workspaces = workspaces;
        self.current = current;
        self.note_rail_visitor();
        self.check_workspace_drag_membership();
        if let Some(id) = focused_workspace {
            let rows = self.popover_rows();
            if rows
                .iter()
                .any(|row| matches!(row, PopoverRow::Workspace(i) if self.workspaces[*i].id == id))
            {
                self.highlight_popover_workspace(id);
            } else {
                let workspace_rows: Vec<_> = rows
                    .iter()
                    .enumerate()
                    .filter_map(|(i, row)| matches!(row, PopoverRow::Workspace(_)).then_some(i))
                    .collect();
                let next = workspace_rows
                    .iter()
                    .copied()
                    .find(|i| *i >= previous_hover.unwrap_or(0))
                    .or_else(|| workspace_rows.last().copied());
                if let Some(popover) = self.popover.as_mut() {
                    popover.hover = next.or_else(|| {
                        rows.iter()
                            .position(|row| *row == PopoverRow::WorkspacesHeading)
                    });
                }
                if next.is_none() {
                    self.popover_part = Some(PopoverPart::Gear);
                }
            }
        }
        if let Some(id) = focused_profile {
            let rows = self.popover_rows();
            let profile_rows: Vec<_> = rows
                .iter()
                .enumerate()
                .filter_map(|(index, row)| {
                    if let PopoverRow::Profile(i) = row {
                        Some((index, self.profiles[*i].id))
                    } else {
                        None
                    }
                })
                .collect();
            let next = profile_rows
                .iter()
                .find(|(_, candidate)| *candidate == id)
                .or_else(|| {
                    profile_rows
                        .iter()
                        .find(|(index, _)| *index >= previous_hover.unwrap_or(0))
                })
                .or_else(|| profile_rows.last())
                .map(|(index, _)| *index);
            if let Some(popover) = self.popover.as_mut() {
                popover.hover = next.or_else(|| {
                    rows.iter().position(|row| {
                        *row == PopoverRow::ProfileAction(
                            popover_elements::profiles::MenuAction::New,
                        )
                    })
                });
            }
            if next.is_none() || next.is_some_and(|index| matches!(rows[index], PopoverRow::Profile(i) if Some(self.profiles[i].id) == self.current_profile)) {
                self.popover_part = None;
            }
        }
        changed
    }

    /// The Unassigned group's rows, as the shared controller read them with
    /// the catalog (root-catalog §3.6). Empty without a controller.
    pub(crate) fn unassigned_rows(&self) -> Vec<koru_workspaces_ui::UnassignedRow> {
        self.workspace_controller
            .as_ref()
            .map(|controller| controller.borrow().unassigned().to_vec())
            .unwrap_or_default()
    }

    /// The deleted Profile an Unassigned row came from and the deletion this
    /// device can restore it by — `None` for a row unassigned for another
    /// reason, or whose deletion another device holds (M2).
    pub(crate) fn unassigned_restorable(
        &self,
        row: &koru_workspaces_ui::UnassignedRow,
    ) -> Option<(ProfileId, koru_store_core::ids::DeletionId)> {
        if !row.from_deleted_profile() {
            return None;
        }
        let former = row.former_profile?;
        let deletion = self
            .workspace_controller
            .as_ref()?
            .borrow()
            .deletion_of(former)?;
        Some((crate::manage::workspaces::app_profile(former), deletion))
    }

    /// The workspaces in this device's Trash that the account still keeps
    /// under **this window's Profile** (trash-recovery PLAN.final P2) — the
    /// only Profile's menu they are listed in, because it is where *Restore*
    /// puts them. Empty without a controller or a Profile.
    pub(crate) fn trashed_in_account_rows(&self) -> Vec<koru_workspaces_ui::TrashedInAccountRow> {
        let (Some(controller), Some(profile)) =
            (self.workspace_controller.as_ref(), self.current_profile)
        else {
            return Vec::new();
        };
        controller
            .borrow()
            .trashed_in_account_of(crate::manage::workspaces::catalog_profile(profile))
            .into_iter()
            .cloned()
            .collect()
    }

    pub(crate) fn set_workspace_controller(&mut self, controller: crate::manage::SharedWorkspaces) {
        self.workspace_controller = Some(controller);
    }

    pub(crate) fn workspace_pin_state(&self, id: WorkspaceId) -> (bool, bool, Option<String>) {
        if let Some(controller) = &self.workspace_controller {
            let controller = controller.borrow();
            let wid = crate::manage::workspaces::catalog_workspace(id);
            if let Some(row) = controller.row(wid) {
                return (
                    controller.effective_pinned(row),
                    controller.pending_pin(wid).is_some(),
                    controller.reason_for(&koru_workspaces_ui::Action::TogglePinned(wid), row),
                );
            }
        }
        (
            self.workspaces
                .iter()
                .find(|w| w.id == id)
                .is_some_and(|w| w.pinned),
            false,
            None,
        )
    }

    /// Every Profile's workspaces, so the switcher can list one that is not
    /// open. Returns whether anything changed.
    pub fn set_profile_workspaces(
        &mut self,
        workspaces: HashMap<ProfileId, Vec<WorkspaceEntry>>,
    ) -> bool {
        if self.catalog == workspaces {
            return false;
        }
        self.catalog = workspaces;
        true
    }

    pub fn set_profile_workspace_counts(&mut self, counts: HashMap<ProfileId, usize>) -> bool {
        if self.profile_workspace_counts == counts {
            return false;
        }
        self.profile_workspace_counts = counts;
        true
    }

    /// A workspace of any Profile from that catalog, with the Profile that
    /// owns it — so a verb can name a workspace whose Profile is not open.
    pub fn catalog_workspace(&self, id: WorkspaceId) -> Option<(ProfileId, &WorkspaceEntry)> {
        self.catalog.iter().find_map(|(owner, rows)| {
            rows.iter()
                .find(|workspace| workspace.id == id)
                .map(|workspace| (*owner, workspace))
        })
    }

    /// One Profile's workspaces from that catalog; empty when it has none.
    pub fn catalog_workspaces_of(&self, owner: ProfileId) -> &[WorkspaceEntry] {
        self.catalog.get(&owner).map_or(&[], Vec::as_slice)
    }

    /// The profile this pane is in, if the shell has said yet.
    pub fn profile(&self) -> Option<&ProfileSummary> {
        let id = self.current_profile?;
        self.profiles.iter().find(|p| p.id == id)
    }

    /// The blob hash of the avatar to draw, if there is one. The container looks
    /// it up and hands the brush back to [`draw`] — this crate has no decoder.
    ///
    /// [`draw`]: Self::draw
    pub fn avatar_hash(&self) -> Option<&str> {
        self.profile()?.avatar.as_deref()
    }

    /// The popover that is **taking input**, which is not the same as the one
    /// being drawn: one that is fading out is still on screen and must already
    /// be deaf.
    fn live(&self) -> Option<&Popover> {
        self.popover.as_ref().filter(|p| !p.closing)
    }

    pub fn popover_open(&self) -> bool {
        self.live().is_some()
    }

    pub(crate) fn popover_is(&self, kind: PopoverKind) -> bool {
        self.live().is_some_and(|p| p.kind == kind)
    }

    /// Retain the heading anchor through dismissal so its fade does not jump.
    pub(crate) fn popover_anchors_to_heading(&self) -> bool {
        self.popover
            .as_ref()
            .is_some_and(|p| p.anchor == PopoverAnchor::Heading)
    }

    /// Which row of the open popover is highlighted, if any.
    ///
    /// Public because a row's **remove** box only draws while its row is hot, so
    /// "is that row hovered" is the same question as "is the ✕ reachable" — and
    /// that is worth being able to assert from the container, where the bug
    /// was: the popover is wider than the column it hangs off, so a pointer
    /// moving towards the ✕ left the pane's region and the hover was cleared by
    /// the very move that approached it.
    // Test-driven only since the ADR-262 move; kept as the documented seam.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn popover_hover(&self) -> Option<usize> {
        self.live().and_then(|p| p.hover)
    }

    /// Whether there is anything to *draw* — including one on its way out.
    /// Only the container's draw order asks this.
    pub fn popover_visible(&self) -> bool {
        self.popover.is_some()
    }

    /// True only while a fade or a caret's turn is in flight. Must return to
    /// `false` on its own, or the shell spins at frame rate forever (ADR-26).
    pub fn popover_animating(&self) -> bool {
        self.popover
            .as_ref()
            .is_some_and(|p| p.fade.is_some() || p.slide.is_some())
            || !self.turns.is_empty()
    }

    /// How far round `node`'s caret is: 0 pointing right, 1 pointing down.
    ///
    /// A node with no turn in flight is wherever `expanded` says it is, which is
    /// why a settled caret costs no state.
    fn turn_of(&self, node: NodeId, expanded: bool) -> f32 {
        match self.turns.iter().find(|t| t.node == node) {
            Some(t) => t.progress,
            None if expanded => 1.0,
            None => 0.0,
        }
    }

    /// Start `node`'s caret turning towards `expanded`.
    ///
    /// Re-aimed rather than restarted if one is already in flight, so clicking
    /// twice quickly turns back from where it had got to instead of jumping to
    /// the far end first.
    fn start_turn(&mut self, node: NodeId, expanded: bool) {
        let now = Instant::now();
        let to = if expanded { 1.0 } else { 0.0 };
        match self.turns.iter_mut().find(|t| t.node == node) {
            Some(t) => {
                t.from = t.progress;
                t.started = now;
                t.to = to;
            }
            None => self.turns.push(Turn {
                node,
                progress: 1.0 - to,
                started: now,
                from: 1.0 - to,
                to,
            }),
        }
    }

    /// Advance every caret mid-turn, dropping the ones that have arrived.
    fn advance_turns(&mut self, now: Instant) -> bool {
        if self.turns.is_empty() {
            return false;
        }
        let secs = (theme::POPOVER_FADE_MS / 1000.0).max(f32::EPSILON);
        for t in &mut self.turns {
            let x = (now.duration_since(t.started).as_secs_f32() / secs).clamp(0.0, 1.0);
            t.progress = t.from + (t.to - t.from) * ease(x);
        }
        // Arrived means "at its end and out of time", so a caret cannot be
        // dropped early by a `progress` that merely passed through its target.
        self.turns
            .retain(|t| now.duration_since(t.started).as_secs_f32() < secs);
        true
    }

    /// How far open `kind` is, 0 to 1 — and 0 for a kind that is not the one
    /// showing. The header's chevron read this; the tests still do.
    #[cfg(test)]
    pub fn popover_progress(&self, kind: PopoverKind) -> f32 {
        match self.popover.as_ref() {
            Some(p) if p.kind == kind => p.progress,
            _ => 0.0,
        }
    }

    /// Advance the fade and the slide between pages. Returns whether anything
    /// moved.
    ///
    /// A **deadline against elapsed time**, not a per-frame step, for the reason
    /// [`panel`] gives: a dropped frame strands a decrement, and a stranded
    /// animation is a window that never stops redrawing.
    ///
    /// [`panel`]: ../../../crates/koru-app-shell/src/panel.rs
    pub fn advance_popover(&mut self, now: Instant) -> bool {
        let mut moved = self.advance_turns(now);
        let Some(p) = self.popover.as_mut() else {
            return moved;
        };
        let secs = (theme::POPOVER_FADE_MS / 1000.0).max(f32::EPSILON);
        if let Some((started, from)) = p.slide {
            let t = (now.duration_since(started).as_secs_f32() / secs).clamp(0.0, 1.0);
            let to = page_of(p.kind);
            p.page = from + (to - from) * ease(t);
            if t >= 1.0 {
                p.page = to;
                p.slide = None;
            }
            moved = true;
        }
        let Some((started, from)) = p.fade else {
            return moved;
        };
        let t = (now.duration_since(started).as_secs_f32() / secs).clamp(0.0, 1.0);
        let to = if p.closing { 0.0 } else { 1.0 };
        p.progress = from + (to - from) * ease(t);
        if t >= 1.0 {
            p.progress = to;
            p.fade = None;
            if p.closing {
                self.popover = None;
            }
        }
        true
    }

    /// Shut whichever popover is open. Returns whether one was, so the caller
    /// can decide whether the press that did it was worth a repaint.
    ///
    /// It stays in `Some` until the fade finishes, but stops taking input on
    /// this call — so the press that dismissed it cannot also choose a row.
    pub fn close_popover(&mut self) -> bool {
        // A cascade opens and closes as one unit. Removing its anchor while
        // fading the child would relocate Help to the standalone position.
        self.help_aim = None;
        if self.help_parent.take().is_some() {
            return self.popover.take().is_some();
        }
        let Some(p) = self.popover.as_mut() else {
            return false;
        };
        if p.closing {
            return false;
        }
        p.closing = true;
        p.hover = None;
        p.fade = Some((Instant::now(), p.progress));
        true
    }

    /// Show `kind`, whatever was showing before.
    ///
    /// **Not [`toggle_popover`](Self::toggle_popover)**, which a second press of
    /// the same chord would close: this is what a keyboard shortcut asks for,
    /// and a shortcut that opens the switcher has to leave it open so the arrows
    /// can walk it. Escape and Enter are how it shuts, which is what
    /// [`popover_key`](Self::popover_key) already answers.
    ///
    /// A chord opens for the keyboard, so the keyboard starts somewhere: on
    /// the workspace you are in (the review's note, QUESTIONS.md E28), or on the
    /// Profile you are in.
    ///
    /// Answers whether anything changed, so a caller repaints only when it must.
    pub fn open_popover(&mut self, kind: PopoverKind) -> bool {
        if self.live().is_some_and(|p| p.showing(kind)) {
            return false;
        }
        self.toggle_popover(kind);
        match kind {
            PopoverKind::Summary => {
                self.hover_current_workspace();
            }
            PopoverKind::Profiles => {
                self.hover_current_profile();
            }
            PopoverKind::Help => {
                if let Some(p) = &mut self.popover {
                    p.hover = Some(0);
                }
            }
            PopoverKind::LibraryActions => {}
        }
        true
    }

    /// Open `kind` where a chord or the chip puts it, or shut it if it is
    /// already the page showing: the workspaces above the chip, the Profiles
    /// beside the rail's profile square. Two pages, two doors, nothing
    /// between them (the review's note: no views inside the popover).
    fn toggle_popover(&mut self, kind: PopoverKind) {
        let anchor = match kind {
            PopoverKind::Help => PopoverAnchor::HelpRail,
            PopoverKind::Profiles => PopoverAnchor::Rail,
            PopoverKind::Summary => PopoverAnchor::WorkspaceRail,
            PopoverKind::LibraryActions => PopoverAnchor::Heading,
        };
        self.toggle_popover_from(kind, anchor);
    }

    /// Open `kind` hung off `anchor`, or shut it if that is what is showing.
    ///
    /// Asking for the other page while one is up slides to it rather than
    /// closing — one panel, two pages — and moves the panel to the other
    /// anchor.
    fn toggle_popover_from(&mut self, kind: PopoverKind, anchor: PopoverAnchor) {
        self.help_parent = None;
        self.help_aim = None;
        let now = Instant::now();
        let switcher = |k: PopoverKind| k != PopoverKind::LibraryActions;
        match self.popover.as_mut() {
            Some(p) if !p.closing && p.showing(kind) && p.anchor == anchor => {
                self.close_popover();
            }
            Some(p) if !p.closing && switcher(p.kind) && switcher(kind) => {
                p.kind = kind;
                p.anchor = anchor;
                p.hover = None;
                p.scroll = 0.0;
                p.page = page_of(kind);
                p.slide = None;
            }
            Some(p) => {
                p.kind = kind;
                p.anchor = anchor;
                p.hover = None;
                p.scroll = 0.0;
                p.closing = false;
                p.fade = Some((now, p.progress));
                p.page = page_of(kind);
                p.slide = None;
            }
            None => {
                self.popover = Some(Popover {
                    kind,
                    hover: None,
                    scroll: 0.0,
                    progress: 0.0,
                    fade: Some((now, 0.0)),
                    closing: false,
                    page: page_of(kind),
                    slide: None,
                    anchor,
                })
            }
        }
    }

    /// The rows of the open popover, in order. Empty when none is.
    fn popover_rows(&self) -> Vec<PopoverRow> {
        match self.popover.as_ref() {
            Some(p) => self.rows_for(p.kind),
            None => Vec::new(),
        }
    }

    /// The rows of one page, whether or not it is the one showing — mid-slide
    /// both are drawn.
    fn rows_for(&self, kind: PopoverKind) -> Vec<PopoverRow> {
        match kind {
            PopoverKind::Help => self.help.rows().into_iter().map(PopoverRow::Help).collect(),
            PopoverKind::Summary if self.workspace_filter.is_some() => {
                self.filtered_workspace_rows()
            }
            PopoverKind::Summary => {
                let list = &self.workspaces;
                let mut out = Vec::with_capacity(list.len() + 1);
                // No Profile card and its sync controls at the top, and no
                // Trash at the foot: the menu is the rail's `…` now, and it
                // lists workspaces. Sync is the Profile menu's, Trash the
                // column's floor row.
                // **Unassigned first** (root-catalog §3.6): a workspace no
                // Profile lists is reachable before this Profile's own rows,
                // and only while there is one.
                for (i, row) in self.unassigned_rows().iter().enumerate() {
                    out.push(PopoverRow::Unassigned(i));
                    out.push(PopoverRow::UnassignedMove(i));
                    if self.unassigned_restorable(row).is_some() {
                        out.push(PopoverRow::UnassignedRestore(i));
                    }
                }
                // Then what is in the Trash here while the account still
                // keeps it under this Profile: the row and its one action.
                for i in 0..self.trashed_in_account_rows().len() {
                    out.push(PopoverRow::TrashedInAccount(i));
                    out.push(PopoverRow::TrashedRestoreTo(i));
                }
                out.push(PopoverRow::WorkspacesHeading);
                // **Pinned first, archived not at all — except the one you are
                // in — and deleted never.** A workspace can be archived while
                // this window is showing it, so its current row remains useful.
                // Delete is different: the shell has already moved the window
                // elsewhere, and the manager's Deleted section is the one
                // deliberate route back to it.
                //
                // The index is into the list and is what the row carries, so
                // filtering here cannot renumber anything: the rows are built
                // *from* indices rather than being renumbered after.
                let mut shown: Vec<usize> = (0..list.len())
                    .filter(|&i| {
                        let w = &list[i];
                        w.deleted_at.is_none() && (!w.archived || self.current == Some(w.id))
                    })
                    .collect();
                shown.sort_by_key(|&i| !list[i].pinned);
                if shown.is_empty() {
                    out.push(PopoverRow::WorkspacesEmpty);
                }
                out.extend(shown.into_iter().map(PopoverRow::Workspace));
                out.extend([
                    PopoverRow::WorkspaceAction(workspace_menu_elements::MenuAction::New),
                    PopoverRow::WorkspaceAction(workspace_menu_elements::MenuAction::Import),
                ]);
                if self.pending_document_deletions > 0 {
                    out.push(PopoverRow::WorkspaceAction(
                        workspace_menu_elements::MenuAction::ReviewDeletions,
                    ));
                }
                if self.workspace_waiting.is_some() || self.workspace_notice.is_some() {
                    out.push(PopoverRow::WorkspaceNotice);
                }
                if self.workspace_retryable() {
                    out.push(PopoverRow::WorkspaceAction(
                        workspace_menu_elements::MenuAction::Retry,
                    ));
                }
                // The chip's page ends with its workspaces: sync, settings
                // and help are the rail's now (the review's note).
                out
            }
            // *PROFILES · n*, **every** Profile — the one you are in with
            // its tick, as the chip's page lists workspaces — and the foot
            // (the review's note, E78).
            PopoverKind::Profiles => {
                let mut out = Vec::new();
                out.extend((0..self.profiles.len()).map(PopoverRow::Profile));
                use popover_elements::profiles::MenuAction;
                out.extend(
                    [
                        MenuAction::New,
                        MenuAction::Sync,
                        MenuAction::Settings,
                        MenuAction::Help,
                    ]
                    .into_iter()
                    .map(PopoverRow::ProfileAction),
                );
                out
            }
            PopoverKind::LibraryActions => actions::available(self.mode)
                .iter()
                .copied()
                .map(PopoverRow::LibraryAction)
                .collect(),
        }
    }

    /// A row's height for the panel's own size: the minimum the page's
    /// element gives it, from the same tokens.
    fn popover_row_h(_row: PopoverRow) -> f32 {
        POPOVER_ROW_H
    }

    /// Whether the flat `LibraryActions` popover draws a hairline divider
    /// above row `index`. *Trash* sits in its own bottom section when other
    /// actions precede it, matching the Bots and Projects `…` menus.
    fn actions_divider_above(index: usize, row: PopoverRow) -> bool {
        index > 0 && row == PopoverRow::LibraryAction(actions::Action::Trash)
    }

    fn page_natural_h(&self, kind: PopoverKind) -> f32 {
        if let Some(height) = self.element_page_height(kind) {
            return height;
        }
        self.rows_for(kind)
            .into_iter()
            .enumerate()
            .map(|(i, row)| {
                Self::popover_row_h(row)
                    + if Self::actions_divider_above(i, row) {
                        ACTIONS_DIVIDER_H
                    } else {
                        0.0
                    }
            })
            .sum::<f32>()
            + POPOVER_PAD * 2.0
    }

    /// The floating panel, or `None` when nothing is open.
    ///
    /// **The one function that owns the popover's geometry**, alongside
    /// [`popover_rects`] which stacks inside it. Anchored above the floor chip
    /// and clamped to the window. Mid-slide its height moves between the two
    /// pages' heights, off the same number the pages slide by.
    ///
    /// [`popover_rects`]: Self::popover_rects
    pub fn popover_panel(&self, area: Rect, viewport: (f32, f32)) -> Option<Rect> {
        let p = self.popover.as_ref()?;
        self.panel_at(area, viewport, p.page)
    }

    /// The panel where the slide **ends**: the page showing, at its own
    /// height. Input is measured against this, never the mid-slide panel —
    /// a page taller than the one it replaces would otherwise have its rows
    /// squeezed out of reach for the length of the slide, and a press would
    /// land on whatever the shorter panel put there.
    fn settled_panel(&self, area: Rect, viewport: (f32, f32)) -> Option<Rect> {
        let p = self.popover.as_ref()?;
        self.panel_at(area, viewport, page_of(p.kind))
    }

    fn panel_at(&self, area: Rect, viewport: (f32, f32), page: f32) -> Option<Rect> {
        let p = self.popover.as_ref()?;
        self.panel_for(area, viewport, page, p)
    }

    fn panel_for(&self, area: Rect, viewport: (f32, f32), page: f32, p: &Popover) -> Option<Rect> {
        if p.kind == PopoverKind::Help && self.help_parent.is_some() {
            return self.help_flyout_panel(area, viewport);
        }
        if area.w <= 0.0 && p.anchor == PopoverAnchor::Heading {
            return None;
        }
        let available_h = (viewport.1 - POPOVER_EDGE * 2.0).max(0.0);
        let mut h = if p.kind == PopoverKind::Help {
            self.page_natural_h(p.kind)
                .min(SWITCHER_MAX_H)
                .min(available_h)
        } else if p.kind == PopoverKind::LibraryActions {
            self.page_natural_h(p.kind).min(available_h)
        } else {
            let cap = |kind| {
                self.page_natural_h(kind)
                    .min(SWITCHER_MAX_H)
                    .min(available_h)
            };
            let main = cap(PopoverKind::Summary);
            let profiles = cap(PopoverKind::Profiles);
            main + (profiles - main) * page
        };
        let beside_rail =
            p.kind != PopoverKind::LibraryActions && p.anchor != PopoverAnchor::Heading;
        let w = if p.kind == PopoverKind::LibraryActions {
            if self.rows_for(p.kind).len() <= 1 {
                COMPACT_ACTIONS_POPOVER_W
            } else {
                ACTIONS_POPOVER_W
            }
        } else if p.kind == PopoverKind::Profiles {
            theme::metrics::PROFILE_MENU_W.value
        } else if beside_rail {
            POPOVER_W
        } else {
            POPOVER_W.max(area.w - theme::NAV_PAD * 2.0)
        };
        let rail = if area.w > 0.0 {
            self.rail_of(area)
        } else {
            Rect::new(
                area.x.max(0.0),
                area.y + theme::CAPTION_H,
                theme::RAIL_W,
                (area.h - theme::CAPTION_H).max(0.0),
            )
        };
        let x = match p.kind {
            PopoverKind::Summary | PopoverKind::Profiles | PopoverKind::Help if beside_rail => {
                rail.x + rail.w + POPOVER_GAP
            }
            PopoverKind::Summary | PopoverKind::Profiles | PopoverKind::Help => {
                rail.x + rail.w + POPOVER_GAP
            }
            // Under its button and off to the right (the review's note), the
            // way the floor's menu and the Profiles page open beside what
            // raised them.
            PopoverKind::LibraryActions => self.actions_button(area).x.max(POPOVER_EDGE),
        };
        let x = x.min((viewport.0 - w - POPOVER_EDGE).max(POPOVER_EDGE));
        // **The quick switcher at the mouse**: its corner on the pointer,
        // pulled back inside the window wherever it would cross an edge.
        if p.anchor == PopoverAnchor::Pointer
            && let Some((px, py)) = self.switcher_at
        {
            let x = px.min(viewport.0 - w - POPOVER_EDGE).max(POPOVER_EDGE);
            let y = py.min(viewport.1 - h - POPOVER_EDGE).max(POPOVER_EDGE);
            return Some(Rect::new(x, y, w, h));
        }
        let y = match p.kind {
            PopoverKind::Summary => {
                let menu = self.apps_rail_rects(rail).workspace_menu;
                let square = if menu.w > 0.0 { menu } else { rail };
                square
                    .y
                    .min((viewport.1 - h - POPOVER_EDGE).max(POPOVER_EDGE))
            }
            // The library's menu hangs under its button, as it always has.
            PopoverKind::LibraryActions => {
                let anchor = self.actions_button(area);
                (anchor.y + anchor.h + POPOVER_GAP)
                    .min((viewport.1 - h - POPOVER_EDGE).max(anchor.y))
            }
            PopoverKind::Profiles | PopoverKind::Help => {
                let rects = self.apps_rail_rects(rail);
                let square = rects.profile;
                let foot = (square.y + square.h).min(viewport.1 - POPOVER_EDGE);
                h = h.min((foot - POPOVER_EDGE).max(POPOVER_ROW_H));
                (foot - h).max(POPOVER_EDGE)
            }
        };
        Some(Rect::new(x.max(0.0), y.max(0.0), w, h))
    }

    /// Every row of the open popover, in the panel. Drawing, hit-testing and the
    /// keyboard all come here.
    pub fn popover_rects(&self, area: Rect, viewport: (f32, f32)) -> Vec<(PopoverRow, Rect)> {
        let Some(panel) = self.settled_panel(area, viewport) else {
            return Vec::new();
        };
        let Some(p) = self.popover.as_ref() else {
            return Vec::new();
        };
        // The switcher's pages are their element frames (ELEMENTS-PLAN P4,
        // P5); the library's menu is a flat list.
        if p.kind != PopoverKind::LibraryActions {
            return self
                .with_page(area, viewport, |frame| self.page_rows(frame))
                .unwrap_or_default();
        }
        self.page_rects(p.kind, panel)
    }

    /// The library's menu rows in `panel`, top to bottom. The switcher's
    /// two pages are laid out by their elements instead.
    fn page_rects(&self, kind: PopoverKind, panel: Rect) -> Vec<(PopoverRow, Rect)> {
        let mut y = panel.y + POPOVER_PAD;
        self.rows_for(kind)
            .into_iter()
            .enumerate()
            .map(|(i, row)| {
                if Self::actions_divider_above(i, row) {
                    y += ACTIONS_DIVIDER_H;
                }
                let h = Self::popover_row_h(row);
                let r = Rect::new(panel.x, y, panel.w, h);
                y += h;
                (row, r)
            })
            .collect()
    }

    fn popover_list_band(&self, area: Rect, viewport: (f32, f32)) -> Option<Rect> {
        self.with_page(area, viewport, popover_elements::list_of)
            .flatten()
            .map(|(rect, _, _)| rect)
    }

    fn popover_scroll_max(&self, area: Rect, viewport: (f32, f32)) -> f32 {
        self.with_page(area, viewport, popover_elements::list_of)
            .flatten()
            .map_or(0.0, |(list, content, _)| (content - list.h).max(0.0))
    }

    fn clamp_popover_scroll(&mut self, area: Rect, viewport: (f32, f32)) {
        let max = self.popover_scroll_max(area, viewport);
        if let Some(popover) = self.popover.as_mut() {
            popover.scroll = popover.scroll.clamp(0.0, max);
        }
    }

    /// Scroll only the item band; the heading and footer never move.
    pub fn scroll_popover(&mut self, area: Rect, viewport: (f32, f32), dy: f32) -> bool {
        if !matches!(
            self.live().map(|p| p.kind),
            Some(PopoverKind::Summary | PopoverKind::Profiles | PopoverKind::Help)
        ) {
            return false;
        }
        let before = self.popover.as_ref().map_or(0.0, |p| p.scroll);
        if let Some(popover) = self.popover.as_mut() {
            popover.scroll -= dy;
        }
        self.clamp_popover_scroll(area, viewport);
        self.popover.as_ref().is_some_and(|p| p.scroll != before)
    }

    /// Keep a row reached with the arrow keys inside the scrolling identity
    /// band. Pointer scrolling and keyboard navigation share the same offset;
    /// only the latter needs this reveal step.
    pub fn reveal_popover_hover(&mut self, area: Rect, viewport: (f32, f32)) -> bool {
        let Some(index) = self.live().and_then(|popover| popover.hover) else {
            return false;
        };
        // The offset the page's frame says shows the lit part — the primary
        // or the gear, whichever the keyboard or pointer is on. The foot and
        // the heading are never scrolled to.
        let Some(key) = self.lit_key(Some(index)) else {
            return false;
        };
        let Some(offset) = self
            .with_page(area, viewport, |frame| frame.reveal(key))
            .flatten()
            .map(|(_, offset)| offset)
        else {
            return false;
        };
        if let Some(popover) = self.popover.as_mut() {
            popover.scroll = offset;
        }
        self.clamp_popover_scroll(area, viewport);
        true
    }

    /// Where each piece of a workspace row goes: the row's element laid
    /// out in `r` and read back, so the parts are the page's own. Zero-sized
    /// rects for a row that is not a workspace, so a caller never has to ask
    /// twice.
    pub fn workspace_row_parts(&self, row: PopoverRow, r: Rect) -> WorkspaceRowParts {
        let empty = Rect::new(r.x, r.y, 0.0, 0.0);
        let PopoverRow::Workspace(i) = row else {
            return WorkspaceRowParts {
                chip: empty,
                name: empty,
                trailing: empty,
                pin: empty,
            };
        };
        self.workspace_parts_in(i, r).unwrap_or(WorkspaceRowParts {
            chip: empty,
            name: empty,
            trailing: empty,
            pin: empty,
        })
    }

    /// Where a workspace's row is, so the container can draw a field over it.
    ///
    /// The rename field lives in the container, not here — this pane stays below
    /// `koru-editor`, and `TextField` is the editor's. So the pane
    /// hands out the rectangle and the container puts an editable box in it,
    /// which keeps the crate boundary and reuses the one text field the app has.
    pub fn popover_workspace_rect(
        &self,
        area: Rect,
        viewport: (f32, f32),
        id: WorkspaceId,
    ) -> Option<Rect> {
        let list = &self.workspaces;
        self.popover_rects(area, viewport)
            .into_iter()
            .find_map(|(row, r)| match row {
                PopoverRow::Workspace(i) if list.get(i).is_some_and(|w| w.id == id) => {
                    Some(self.workspace_row_parts(row, r).name)
                }
                _ => None,
            })
    }

    pub fn popover_profile_rect(
        &self,
        area: Rect,
        viewport: (f32, f32),
        id: ProfileId,
    ) -> Option<Rect> {
        if self.live().map(|p| p.kind) != Some(PopoverKind::Profiles) {
            return None;
        }
        let band = self.popover_list_band(area, viewport)?;
        let k = self
            .rows_for(PopoverKind::Profiles)
            .into_iter()
            .filter(|row| matches!(row, PopoverRow::Profile(_)))
            .position(|row| {
                matches!(row, PopoverRow::Profile(i)
                    if self.profiles.get(i).is_some_and(|profile| profile.id == id))
            })?;
        // The single-line name's width, with the row's hit height.
        self.with_page(area, viewport, |frame| {
            let r = frame.named(popover_elements::profiles::ROW).nth(k)?.rect;
            let lines = frame.named(popover_elements::profiles::NAME).nth(k)?.rect;
            (r.y >= band.y && r.y + r.h <= band.y + band.h)
                .then(|| Rect::new(lines.x, r.y, lines.w, r.h))
        })
        .flatten()
    }

    /// Keep the workspace that owns an open context menu visibly hot.
    pub fn highlight_popover_workspace(&mut self, id: WorkspaceId) -> bool {
        let list = &self.workspaces;
        let Some(index) = self.popover_rows().iter().position(|row| {
            matches!(row, PopoverRow::Workspace(i) if list.get(*i).is_some_and(|w| w.id == id))
        }) else {
            return false;
        };
        let Some(popover) = self.popover.as_mut().filter(|p| !p.closing) else {
            return false;
        };
        let changed = popover.hover != Some(index);
        popover.hover = Some(index);
        changed
    }

    /// Keep the profile that owns an open context menu visibly hot.
    pub fn highlight_popover_profile(&mut self, id: ProfileId) -> bool {
        let Some(index) = self.popover_rows().iter().position(|row| {
            matches!(row, PopoverRow::Profile(i)
                if self.profiles.get(*i).is_some_and(|p| p.id == id))
        }) else {
            return false;
        };
        let Some(popover) = self.popover.as_mut().filter(|p| !p.closing) else {
            return false;
        };
        let changed = popover.hover != Some(index);
        popover.hover = Some(index);
        changed
    }

    /// A right-click on the popover. A workspace or profile row asks the
    /// container for its menu and the page stays, the row lit as the menu's
    /// subject; any other row, and the panel itself, swallow the press.
    pub fn popover_context_menu(
        &mut self,
        area: Rect,
        viewport: (f32, f32),
        x: f32,
        y: f32,
    ) -> Outcome {
        let Some((i, row, _)) = self.popover_part_at(area, viewport, x, y) else {
            return Outcome::Consumed;
        };
        match row {
            PopoverRow::Workspace(index) => {
                let Some(workspace) = self.workspaces.get(index).map(|w| w.id) else {
                    return Outcome::Consumed;
                };
                if let Some(p) = self.popover.as_mut() {
                    p.hover = Some(i);
                }
                Outcome::WorkspaceMenu {
                    workspace,
                    at: (x, y),
                }
            }
            PopoverRow::Profile(index) => {
                let Some(profile) = self.profiles.get(index).map(|p| p.id) else {
                    return Outcome::Consumed;
                };
                if let Some(p) = self.popover.as_mut() {
                    p.hover = Some(i);
                }
                Outcome::ProfileMenu {
                    profile,
                    at: (x, y),
                }
            }
            _ => Outcome::Consumed,
        }
    }

    fn popover_at(
        &self,
        area: Rect,
        viewport: (f32, f32),
        x: f32,
        y: f32,
    ) -> Option<(usize, PopoverRow)> {
        self.popover_part_at(area, viewport, x, y)
            .map(|(i, row, _)| (i, row))
    }

    /// The row under a point, and which part of it: the gear at a
    /// workspace's or profile's trailing end, the heading's ⋯, one of the
    /// toolbar's controls, or the row itself.
    fn popover_part_at(
        &self,
        area: Rect,
        viewport: (f32, f32),
        x: f32,
        y: f32,
    ) -> Option<(usize, PopoverRow, PopoverPart)> {
        // Deaf the moment it is dismissed, however long it is still on screen.
        let kind = self.live()?.kind;
        if kind != PopoverKind::LibraryActions {
            return self
                .with_page(area, viewport, |frame| self.page_part_at(frame, x, y))
                .flatten();
        }
        self.popover_rects(area, viewport)
            .into_iter()
            .enumerate()
            .find(|(_, (_, r))| r.contains(x, y))
            .map(|(i, (row, _))| (i, row, PopoverPart::Row))
    }

    /// Import retains its parent while the format flyout is open. Inert
    /// heading words also retain the page; navigation closes it.
    fn stays_open(row: PopoverRow, part: PopoverPart) -> bool {
        match row {
            PopoverRow::Workspace(_) if part == PopoverPart::Pin => true,
            PopoverRow::WorkspaceAction(action) => {
                action == workspace_menu_elements::MenuAction::Import
            }
            PopoverRow::WorkspaceNotice | PopoverRow::WorkspacesEmpty => true,
            // The destination flyout opens beside the page; the page stays
            // so the row it is about stays lit.
            PopoverRow::UnassignedMove(_) => true,
            PopoverRow::Unassigned(_) | PopoverRow::UnassignedRestore(_) => false,
            // The row is words; its action closes the page for the question.
            PopoverRow::TrashedInAccount(_) => true,
            PopoverRow::TrashedRestoreTo(_) => false,
            PopoverRow::WorkspacesHeading => part != PopoverPart::Gear,
            PopoverRow::ProfilesHeading => part != PopoverPart::Gear,
            // The foot's words do nothing; each button is a destination —
            // Settings, the Manage tab, the website, a creator.
            PopoverRow::ProfileAction(popover_elements::profiles::MenuAction::Help) => true,
            PopoverRow::ProfileAction(_) | PopoverRow::Help(_) => false,
            PopoverRow::Profile(_) | PopoverRow::Workspace(_) | PopoverRow::LibraryAction(_) => {
                false
            }
        }
    }

    /// Choose `row`'s `part` the way a press or Enter does: the popover
    /// shuts first when the choice is the end of it, so the same press
    /// cannot also choose a row of a page on its way out.
    fn press(&mut self, row: PopoverRow, part: PopoverPart) -> Outcome {
        if !Self::stays_open(row, part) {
            self.close_popover();
        }
        self.choose(row, part)
    }

    /// What Enter means on `row`: the foot's `+`, the gear when the
    /// keyboard has moved onto a workspace's gear, else the row itself.
    fn keyboard_part(&self, row: PopoverRow) -> PopoverPart {
        match row {
            PopoverRow::Workspace(_) if self.popover_part == Some(PopoverPart::Pin) => {
                PopoverPart::Pin
            }
            PopoverRow::WorkspacesHeading | PopoverRow::ProfilesHeading => PopoverPart::Gear,
            PopoverRow::Workspace(_) | PopoverRow::Profile(_)
                if self.popover_part == Some(PopoverPart::Gear) =>
            {
                PopoverPart::Gear
            }
            _ => PopoverPart::Row,
        }
    }

    /// What the container should do about a popover row's part being chosen.
    fn choose(&mut self, row: PopoverRow, part: PopoverPart) -> Outcome {
        match row {
            PopoverRow::WorkspaceAction(action) => action.outcome(),
            PopoverRow::WorkspaceNotice | PopoverRow::WorkspacesEmpty => Outcome::Consumed,
            // An Unassigned row opens Manage on it, where both of its actions
            // are too; its two sub-rows are the actions themselves.
            PopoverRow::Unassigned(i) => match self.unassigned_rows().get(i) {
                Some(row) => {
                    Outcome::ManageWorkspace(crate::manage::workspaces::app_workspace(row.id))
                }
                None => Outcome::Consumed,
            },
            PopoverRow::UnassignedMove(i) => match self.unassigned_rows().get(i) {
                Some(row) => {
                    Outcome::MoveUnassigned(crate::manage::workspaces::app_workspace(row.id))
                }
                None => Outcome::Consumed,
            },
            PopoverRow::UnassignedRestore(i) => match self
                .unassigned_rows()
                .get(i)
                .and_then(|row| self.unassigned_restorable(row))
            {
                Some((profile, deletion)) => Outcome::RestoreProfile { profile, deletion },
                None => Outcome::Consumed,
            },
            PopoverRow::TrashedInAccount(_) => Outcome::Consumed,
            // Into the Profile the row names, which is this window's.
            PopoverRow::TrashedRestoreTo(i) => match self.trashed_in_account_rows().get(i) {
                Some(row) => Outcome::RestoreWorkspaceTo {
                    workspace: crate::manage::workspaces::app_workspace(row.id),
                    profile: crate::manage::workspaces::app_profile(row.profile),
                },
                None => Outcome::Consumed,
            },
            PopoverRow::Workspace(i) => {
                let Some(id) = self.workspaces.get(i).map(|w| w.id) else {
                    return Outcome::Consumed;
                };
                if part == PopoverPart::Pin {
                    if self.workspace_pin_state(id).2.is_some() {
                        Outcome::Consumed
                    } else {
                        Outcome::ToggleWorkspacePin(id)
                    }
                } else if part == PopoverPart::Gear {
                    Outcome::ManageWorkspace(id)
                } else {
                    Outcome::SwitchWorkspace(id)
                }
            }
            // The host resolves the Profile's usable remembered workspace.
            // The trailing action opens it separately without switching here.
            PopoverRow::Profile(i) => {
                let Some(id) = self.profiles.get(i).map(|p| p.id) else {
                    return Outcome::Consumed;
                };
                if part == PopoverPart::Gear {
                    // The current Profile's lane is its settings; another's
                    // opens it beside this window.
                    return if self.current_profile == Some(id) {
                        Outcome::ManageProfile(id)
                    } else {
                        Outcome::OpenProfileInNewWindow(id)
                    };
                }
                if self.current_profile == Some(id) {
                    Outcome::Consumed
                } else {
                    Outcome::SwitchProfile(id)
                }
            }
            // A heading's words do nothing.
            PopoverRow::WorkspacesHeading if part == PopoverPart::Gear => Outcome::ManageWorkspaces,
            PopoverRow::WorkspacesHeading => Outcome::Consumed,
            PopoverRow::ProfilesHeading if part == PopoverPart::Gear => self
                .current_profile
                .map(Outcome::ManageProfile)
                .unwrap_or(Outcome::Consumed),
            PopoverRow::ProfilesHeading => Outcome::Consumed,
            PopoverRow::Help(action) => Outcome::Help(action),
            PopoverRow::ProfileAction(action) => action.outcome(),
            PopoverRow::LibraryAction(action) => self.choose_library_action(action),
        }
    }

    fn open_heading_actions(&mut self, area: Rect) -> Outcome {
        if self.mode == NavigatorMode::Code {
            self.close_popover();
            let button = self.actions_button(area);
            Outcome::LibraryMenu {
                at: (button.x, button.y + button.h),
            }
        } else {
            self.toggle_popover(PopoverKind::LibraryActions);
            Outcome::Consumed
        }
    }

    fn choose_library_action(&mut self, action: actions::Action) -> Outcome {
        match action {
            // Filed where the person is: the folder whose page is in front,
            // else the root (Q6) — the container knows which tab that is.
            actions::Action::NewFolder => {
                self.close_popover();
                Outcome::NewFolder
            }
            actions::Action::Import => match self.mode {
                NavigatorMode::Library => Outcome::ImportContent,
                // Never offered by either. Tasks lists no actions at all, and
                // `actions::available` lists no Import for Agents, whose
                // catalog nothing here may write.
                NavigatorMode::Tasks
                | NavigatorMode::Chats
                | NavigatorMode::Code
                | NavigatorMode::Artifacts
                | NavigatorMode::Canvases
                | NavigatorMode::Home
                | NavigatorMode::Socials
                | NavigatorMode::Bots => Outcome::Consumed,
            },
            actions::Action::CollapseAll => {
                self.pending_fold = Some(fold::Fold::Collapse);
                Outcome::Consumed
            }
            actions::Action::ExpandAll => {
                self.pending_fold = Some(fold::Fold::Expand);
                Outcome::Consumed
            }
            actions::Action::OcrSettings => {
                self.close_popover();
                Outcome::OcrSettings
            }
            actions::Action::ManageWorkspace => {
                self.close_popover();
                self.current
                    .map_or(Outcome::ManageWorkspaces, Outcome::ManageWorkspace)
            }
            actions::Action::Trash => {
                self.close_popover();
                Outcome::OpenTrash
            }
        }
    }

    /// Whether this mode's `…` offers *Collapse all* and *Expand all*.
    pub fn has_folds(&self) -> bool {
        actions::available(self.mode).contains(&actions::Action::CollapseAll)
    }

    /// **Ctrl+Shift+− / Ctrl+Shift++** while the column holds the keyboard:
    /// the `…` menu's *Collapse all* / *Expand all*, in the modes that offer
    /// them. `false` where the mode has no folds, so the keys go on.
    pub fn fold_all(&mut self, expand: bool) -> bool {
        if !self.has_folds() {
            return false;
        }
        self.pending_fold = Some(if expand {
            fold::Fold::Expand
        } else {
            fold::Fold::Collapse
        });
        true
    }

    /// The keys an open popover answers to.
    ///
    /// `None` for anything else, and that falls **through** to the container's
    /// chords rather than being swallowed: a popover hanging off a column is not
    /// a modal over the document, so Ctrl+E must still shut the pane under it.
    ///
    /// Enter on a Profile row switches with the list left up; on the
    /// heading it opens the ⋯ menu; on a workspace it switches and shuts.
    /// **Ctrl+Alt+W: the workspaces as a filtered list** (2026-11-10). The
    /// workspace page with only its rows under a search field — no heading,
    /// no unassigned group, no New or Import — so typing narrows it and
    /// Enter switches. Shut again when it is already what is showing.
    ///
    /// **At the mouse** when it is over the window: the corner of the panel
    /// on the pointer, kept inside the window. With no pointer to go by it
    /// hangs off the rail as the menu does.
    pub fn open_workspace_switcher(
        &mut self,
        engine: &mut TextEngine,
        pointer: Option<(f32, f32)>,
    ) -> bool {
        if self.workspace_filter_active() {
            return self.close_popover();
        }
        self.workspace_filter = Some(String::new());
        self.workspace_filter_field = Some(std::rc::Rc::new(std::cell::RefCell::new(
            koru_ui::text_field::TextField::new(engine, theme::role::ui()),
        )));
        self.switcher_at = pointer;
        let anchor = if pointer.is_some() {
            PopoverAnchor::Pointer
        } else {
            PopoverAnchor::WorkspaceRail
        };
        if self.live().is_some_and(|p| p.kind == PopoverKind::Summary) {
            if let Some(p) = self.popover.as_mut() {
                p.anchor = anchor;
            }
            self.hover_current_workspace();
            return true;
        }
        self.toggle_popover_from(PopoverKind::Summary, anchor);
        self.hover_current_workspace();
        true
    }

    /// A key for the quick switcher's field: typed in, and the list narrowed
    /// to what it now says.
    pub fn workspace_filter_key(
        &mut self,
        engine: &mut TextEngine,
        key: &winit::keyboard::Key,
        text: Option<&str>,
        mods: winit::keyboard::ModifiersState,
    ) -> bool {
        let Some(field) = self.workspace_filter_field.clone() else {
            return false;
        };
        field.borrow_mut().key(engine, key, text, mods);
        let query = field.borrow().value();
        self.set_workspace_filter(&query);
        true
    }

    /// Whether the quick switcher is the page showing.
    pub fn workspace_filter_active(&self) -> bool {
        self.workspace_filter.is_some()
            && self.live().is_some_and(|p| p.kind == PopoverKind::Summary)
    }

    /// The field's text changed: narrow the list, and put the keyboard on
    /// the first match — what Enter then opens.
    pub fn set_workspace_filter(&mut self, query: &str) {
        if self.workspace_filter.as_deref() == Some(query) {
            return;
        }
        self.workspace_filter = Some(query.to_owned());
        let first = (!self.filtered_workspace_rows().is_empty()).then_some(0);
        if let Some(p) = self.popover.as_mut() {
            p.hover = first;
            p.scroll = 0.0;
        }
        self.popover_part = None;
    }

    /// The rows the quick switcher lists: the workspace page's own — pinned
    /// first, archived only when it is the one open, deleted never — whose
    /// names hold the query, ignoring case.
    fn filtered_workspace_rows(&self) -> Vec<PopoverRow> {
        let query = self
            .workspace_filter
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let list = &self.workspaces;
        let mut shown: Vec<usize> = (0..list.len())
            .filter(|&i| {
                let w = &list[i];
                w.deleted_at.is_none()
                    && (!w.archived || self.current == Some(w.id))
                    && (query.is_empty() || w.name.to_lowercase().contains(&query))
            })
            .collect();
        shown.sort_by_key(|&i| !list[i].pinned);
        shown.into_iter().map(PopoverRow::Workspace).collect()
    }

    /// Where the quick switcher's field is, while it shows. Tests only: the
    /// field paints itself as an element of the page.
    #[cfg(test)]
    pub fn popover_filter_rect(&self, area: Rect, viewport: (f32, f32)) -> Option<Rect> {
        if !self.workspace_filter_active() {
            return None;
        }
        self.with_page(area, viewport, |frame| {
            frame
                .node(popover_elements::WORKSPACE_FILTER)
                .map(|node| node.rect)
        })
        .flatten()
    }

    pub fn popover_key(&mut self, key: &winit::keyboard::Key) -> Option<Outcome> {
        if matches!(
            key,
            winit::keyboard::Key::Named(
                winit::keyboard::NamedKey::Escape | winit::keyboard::NamedKey::ArrowLeft
            )
        ) && self.restore_help_parent()
        {
            return Some(Outcome::Consumed);
        }
        if matches!(
            key,
            winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowRight)
        ) && self.hovering_profile_help()
        {
            return Some(Outcome::OpenHelp);
        }
        use winit::keyboard::{Key, NamedKey};
        self.live()?;
        let rows = self.popover_rows();
        let hovered = self
            .live()
            .and_then(|p| p.hover)
            .and_then(|i| rows.get(i).copied());
        match key {
            Key::Named(NamedKey::Escape) => {
                self.close_popover();
                Some(Outcome::Consumed)
            }
            Key::Named(NamedKey::ArrowDown) | Key::Named(NamedKey::ArrowUp) => {
                let forward = matches!(key, Key::Named(NamedKey::ArrowDown));
                let from = self.live().and_then(|p| p.hover);
                if let Some(p) = self.popover.as_mut() {
                    p.hover = next_selectable(&rows, from, forward);
                }
                // A row is reached on its primary; its gear is one Right away.
                self.popover_part = None;
                Some(Outcome::Consumed)
            }
            // **Left and Right move between a lit workspace or Profile
            // row's primary and its gear** (ELEMENTS.final D2). Anywhere else
            // — the foot included, one stop as it has always been — they
            // mean nothing here and fall through.
            Key::Named(NamedKey::ArrowRight)
                if matches!(hovered, Some(PopoverRow::Workspace(_)))
                    && self.popover_part == Some(PopoverPart::Gear) =>
            {
                self.popover_part = Some(PopoverPart::Pin);
                Some(Outcome::Consumed)
            }
            Key::Named(NamedKey::ArrowLeft)
                if matches!(hovered, Some(PopoverRow::Workspace(_)))
                    && self.popover_part == Some(PopoverPart::Pin) =>
            {
                self.popover_part = Some(PopoverPart::Gear);
                Some(Outcome::Consumed)
            }
            Key::Named(NamedKey::ArrowRight)
                if matches!(
                    hovered,
                    Some(PopoverRow::Workspace(_) | PopoverRow::Profile(_))
                ) && self.popover_part.is_none() =>
            {
                self.popover_part = Some(PopoverPart::Gear);
                Some(Outcome::Consumed)
            }
            Key::Named(NamedKey::ArrowLeft)
                if matches!(
                    hovered,
                    Some(PopoverRow::Workspace(_) | PopoverRow::Profile(_))
                ) && self.popover_part == Some(PopoverPart::Gear) =>
            {
                self.popover_part = None;
                Some(Outcome::Consumed)
            }
            // Enter chooses the lit part — the gear, a head's `+` when a head
            // is lit, else the row — and shuts the popover when that choice
            // is the end of it.
            Key::Named(NamedKey::Enter | NamedKey::Space) => Some(match hovered {
                Some(row) => self.press(row, self.keyboard_part(row)),
                None => {
                    self.close_popover();
                    Outcome::Consumed
                }
            }),
            _ => None,
        }
    }

    /// The keyboard on the workspace you are in, when the page lists it.
    /// Answers whether it did; otherwise the hover is left as it was.
    fn hover_current_workspace(&mut self) -> bool {
        let list = &self.workspaces;
        let Some(index) = self.popover_rows().iter().position(|row| {
            matches!(row, PopoverRow::Workspace(i)
                if list.get(*i).is_some_and(|w| Some(w.id) == self.current))
        }) else {
            return false;
        };
        if let Some(p) = self.popover.as_mut() {
            p.hover = Some(index);
        }
        true
    }

    /// The keyboard on the Profile you are in — its row, with the tick
    /// (E78), the way the chip's page lands on the open workspace.
    fn hover_current_profile(&mut self) -> bool {
        let Some(index) = self.popover_rows().iter().position(|row| {
            matches!(row, PopoverRow::Profile(i)
                if self.profiles.get(*i).map(|p| p.id) == self.current_profile)
        }) else {
            return false;
        };
        if let Some(p) = self.popover.as_mut() {
            p.hover = Some(index);
        }
        true
    }

    /// Where the first library row sits.
    ///
    /// Everything above it — the workspace row, the divider, the section gap,
    /// the "Library" heading and the second section gap — is chrome the rows
    /// begin below. `row_rects`, `scroll_by` and `draw` all come here, so the
    /// band they agree on cannot drift when the header grows again.
    ///
    /// **Constant.** It briefly depended on an open switcher's height, back when
    /// the switcher pushed the library down; a popover floats over the rows
    /// instead, so opening one moves nothing. The trailing `NAV_PAD` is the gap
    /// between the tab row and the nodes content — the same gap the header and
    /// the tab row have, owned by the shell's stack and visible in the
    /// inspector as a `Gap`.
    /// Whether the pane is currently in Bots compact avatar-rail mode (narrower
    /// than the normal sidebar floor while showing Bots).
    pub(crate) fn showing_bots_rail(&self, area: Rect) -> bool {
        self.mode == NavigatorMode::Bots && area.w > 0.0 && area.w < koru_draw::theme::SIDEBAR_MIN_W
    }

    /// Tooltip target for a filter icon or a compact Bots rail item.
    pub(crate) fn bots_rail_tooltip(
        &self,
        area: Rect,
        x: f32,
        y: f32,
    ) -> Option<(u64, Rect, String)> {
        if !self.showing_bots() {
            return None;
        }
        self.bots
            .rail_tooltip(self.above_footer(area), self.rows_top(area), x, y)
    }

    fn rows_top(&self, area: Rect) -> f32 {
        if self.showing_bots_rail(area) {
            return area.y + self.lane_height() + HEADER_PAD;
        }
        if self.roster_owns_heading() {
            let top = area.y + self.lane_height();
            // Center the roster's own title row on the navigator heading.
            return top
                + HEADER_PAD
                + (HEADER_H - crate::bots::roster::inbox::HEADER_HEIGHT.value) * 0.5;
        }
        self.heading_band(area).y + HEADER_H + theme::NAV_PAD + self.quick_band()
    }

    /// The rail beside this pane: `RAIL_W` wide to its left, under the lane.
    /// The container cuts the two from one column (`MainView::explore_area`
    /// and `rail_area`), and this is the same arithmetic read back, so the
    /// popover can hang off the rail's profile square without being handed a
    /// second rect.
    pub fn rail_of(&self, area: Rect) -> Rect {
        let lane = theme::CAPTION_H.min(area.h);
        let w = if area.w > 0.0 { theme::RAIL_W } else { 0.0 };
        Rect::new(
            area.x - theme::RAIL_W,
            area.y + lane,
            w,
            (area.h - lane).max(0.0),
        )
    }

    /// The rail, laid out. One function for drawing, hit-testing and the
    /// accessibility tree. Zero-width squares in a collapsed column. The
    /// views in the person's order ([`rail_modes`](Self::rail_modes)).
    pub fn apps_rail_rects(&self, rail: Rect) -> apps_rail::Rects {
        self.with_rail_frame(rail, |model, frame| model.rectangles(frame, rail))
    }

    /// Where `F6` has the keyboard, for the ring. The window owns the focus;
    /// this is told, not asked.
    pub fn set_chrome_focus(&mut self, focus: Option<ExploreChromeFocus>) -> bool {
        if self.chrome_focus == focus {
            return false;
        }
        self.chrome_focus = focus;
        true
    }

    /// The band the library's heading and its `…` sit in: under the lane
    /// and the rail's pad, the rail's square's height — the same row as the
    /// Home square beside it (E72).
    ///
    /// Zero-width in a collapsed column, so heading actions decline it — the same
    /// guard `row_rects` and `header_at` use, and for the same reason.
    pub(crate) fn set_floating(&mut self, floating: bool) {
        self.floating = floating;
    }

    fn lane_height(&self) -> f32 {
        if self.floating { 0.0 } else { WORKSPACE_ROW_H }
    }

    /// The pane's horizontal content band: `area` inset by [`PANE_PAD_X`] on
    /// both sides so the heading, quick filter, rows and mode subviews breathe
    /// off the rail hairline and the document border.
    ///
    /// The pane's background fill, right border hairline, scrollbar and popover
    /// anchoring keep the outer `area`.
    pub fn content_area(&self, area: Rect) -> Rect {
        let inset = PANE_PAD_X.min(area.w * 0.5).max(0.0);
        Rect::new(
            area.x + inset,
            area.y,
            (area.w - inset * 2.0).max(0.0),
            area.h,
        )
    }

    fn heading_band(&self, area: Rect) -> Rect {
        let inner = self.content_area(area);
        if inner.w <= 0.0 {
            return Rect::new(area.x, area.y, 0.0, 0.0);
        }
        Rect::new(
            inner.x,
            inner.y + self.lane_height() + HEADER_PAD,
            inner.w,
            HEADER_H,
        )
    }

    /// Where the mode selectors end, which is the floor every heading action
    /// yields to.
    ///
    /// **One function, because there are three modes now.** Four call sites
    /// each wrote `NAV_PAD + HEADER_H * 2.0 + 2.0` from the same premise, and
    /// adding a third icon to a two-icon sum in three places is how a `…`
    /// starts overlapping a button.
    /// Where the band's title sits: the app's name (*Home*, *Documents*,
    /// *Files*, *Tasks*, *Chats*…) at the band's left pad, out to the `…`,
    /// in `role::pane_title` — 22 px, level with the rail's Home square
    /// (E72). The band held the mode icons once; with those on the rail it
    /// had only the `…` left, and a row that names nothing above a list is
    /// a row the eye has to work out (the review's note). Zero-sized when the
    /// band is.
    #[cfg(test)]
    pub fn heading_title_rect(&self, area: Rect) -> Rect {
        self.heading_part_rect(area, heading_elements::TITLE)
    }

    /// The heading's trailing button: the library's compact `…` in a mode
    /// with actions, *New chat* in the Chats view (the review's note). It
    /// yields instead of overlapping the title while a narrow pane is
    /// animating.
    fn actions_button(&self, area: Rect) -> Rect {
        self.heading_part_rect(area, heading_elements::ACTIONS)
    }

    /// The Library's `+`, left of the `…`; zero-sized in every other mode.
    fn new_button(&self, area: Rect) -> Rect {
        self.heading_part_rect(area, heading_elements::NEW)
    }

    fn new_at(&self, area: Rect, x: f32, y: f32) -> bool {
        let button = self.new_button(area);
        button.w > 0.0 && button.contains(x, y)
    }

    fn actions_at(&self, area: Rect, x: f32, y: f32) -> bool {
        let button = self.actions_button(area);
        button.w > 0.0 && button.contains(x, y)
    }

    fn code_filter_button(&self, area: Rect) -> Rect {
        self.heading_part_rect(area, heading_elements::CODE_FILTER)
    }

    pub fn code_filter_button_rect(&self, area: Rect) -> Rect {
        self.code_filter_button(area)
    }

    fn code_filter_at(&self, area: Rect, x: f32, y: f32) -> bool {
        let button = self.code_filter_button(area);
        button.w > 0.0 && button.contains(x, y)
    }

    fn code_new_button(&self, area: Rect) -> Rect {
        self.heading_part_rect(area, heading_elements::CODE_NEW)
    }

    #[cfg(test)]
    pub fn library_heading_rect(&self, area: Rect) -> Rect {
        self.heading_part_rect(area, heading_elements::TITLE)
    }

    #[cfg(test)]
    pub fn code_new_button_rect(&self, area: Rect) -> Rect {
        self.code_new_button(area)
    }

    fn code_new_at(&self, area: Rect, x: f32, y: f32) -> bool {
        let button = self.code_new_button(area);
        button.w > 0.0 && button.contains(x, y)
    }

    /// The apps' squares, top to bottom, in the person's order — the rail
    /// (the review's artboard 11; [`rail_modes`](Self::rail_modes)). Kept under
    /// its old name because the chords, the tooltip and the accessibility tab
    /// list all read it; it takes the **rail's** rect now, not the pane's.
    pub fn navigator_mode_rects(&self, rail: Rect) -> Vec<(NavigatorMode, Rect)> {
        self.apps_rail_rects(rail).apps
    }

    /// A press in the rail: an app shows its nav; Settings, Help and the
    /// profile square are the container's destinations, except that the
    /// square's popover is this pane's own, hung beside the square.
    ///
    /// A press on an app also takes hold of its square, the way a press on a
    /// tab both selects it and picks it up (`apps_rail_drag`).
    pub fn apps_rail_mouse_down(&mut self, rail: Rect, x: f32, y: f32) -> Outcome {
        let rects = self.apps_rail_rects(rail);
        match self.rail_hit(rail, x, y) {
            // **A square switches, and a pinned one can be carried** — the
            // open one too, so the run can be put in any order. A pinned
            // square switches on release so the same press can start a drag;
            // a visiting square outside the pinned run is not carried and
            // switches on press.
            Some(apps_rail::Hit::Workspace(id)) => {
                self.close_popover();
                self.press_workspace_square(id, &rects, y)
            }
            // No workspace open: the waiting square still opens the menu,
            // the one way to choose one.
            Some(apps_rail::Hit::WaitingWorkspace) | Some(apps_rail::Hit::WorkspaceMenu) => {
                self.toggle_popover(PopoverKind::Summary);
                Outcome::Consumed
            }
            Some(apps_rail::Hit::App(mode)) => {
                if self.view_projection(rail.h).promoted != Some(mode)
                    && let Some((_, square)) = rects.apps.iter().find(|(m, _)| *m == mode)
                {
                    self.begin_rail_drag(mode, *square, y);
                }
                self.set_navigator_mode(mode);
                if mode == NavigatorMode::Socials {
                    Outcome::OpenSocials
                } else if mode == NavigatorMode::Library {
                    Outcome::LibraryHome
                } else {
                    Outcome::Consumed
                }
            }
            Some(apps_rail::Hit::Pin(id)) => {
                if let Some((_, square)) = rects.pins.iter().find(|(pin, _)| *pin == id) {
                    self.begin_pin_drag(id, *square, y);
                }
                Outcome::OpenMiniAppPin(id)
            }
            Some(apps_rail::Hit::PinOverflow) => Outcome::OpenMiniAppPins,
            Some(apps_rail::Hit::Overflow) => Outcome::OpenRailOverflow,
            Some(apps_rail::Hit::Help) => Outcome::OpenHelp,
            Some(apps_rail::Hit::Settings) => {
                self.close_popover();
                Outcome::OpenSettings
            }
            Some(apps_rail::Hit::Profile) => {
                self.toggle_profile_popover();
                Outcome::Consumed
            }
            None => Outcome::Consumed,
        }
    }

    /// The pointer over the rail. Answers whether the hover changed.
    pub fn apps_rail_mouse_move(&mut self, rail: Rect, x: f32, y: f32) -> bool {
        let hit = self.rail_hit(rail, x, y);
        let changed = hit != self.rail_hover;
        self.rail_hover = hit;
        changed
    }

    /// The rail's profile square: the Profiles page beside the square — or,
    /// while that popover is up, shut (the chip's rule: one control, one
    /// popover).
    pub fn toggle_profile_popover(&mut self) {
        let showing_its_page = self.live().is_some_and(|p| {
            p.kind != PopoverKind::LibraryActions && p.anchor == PopoverAnchor::Rail
        });
        if showing_its_page {
            self.close_popover();
        } else {
            self.toggle_popover_from(PopoverKind::Profiles, PopoverAnchor::Rail);
        }
    }

    /// The pointer has left the rail.
    pub fn clear_rail_hover(&mut self) -> bool {
        let changed = self.rail_hover.is_some();
        self.rail_hover = None;
        changed
    }

    /// The glyph the mode switcher draws for each mode. Its own function so
    /// drawing and the test agree on one answer: the Agents mark is a robot
    /// (Q-E7 P7), the per-row session icons are the products' own marks (P6).
    pub(crate) fn navigator_mode_icon(mode: NavigatorMode) -> char {
        match mode {
            // Two sheets, a folder, an offset check (the review's notes, E69):
            // marks that read as places rather than as one page each.
            NavigatorMode::Library => icons::FILES,
            NavigatorMode::Tasks => icons::CHECK_SQUARE_OFFSET,
            NavigatorMode::Code => icons::CUBE,
            // Named by the surface, so the mode row and the column cannot
            // disagree about which picture means *artifacts*.
            NavigatorMode::Artifacts => koru_artifacts_ui::MODE_ICON,
            // Named by the surface, for the same reason.
            NavigatorMode::Chats => koru_chats_ui::MODE_ICON,
            NavigatorMode::Canvases => icons::CANVAS,
            NavigatorMode::Socials => icons::MEGAPHONE,
            // The Agents view's robot for now: whether Bots gets a mark of
            // its own is the maintainers' question (Bots P1.8).
            NavigatorMode::Bots => icons::ROBOT,
            NavigatorMode::Home => icons::HOUSE,
        }
    }

    /// The rail: a shade darker than the pane, the apps as squares with the
    /// active one on a card, *Manage apps* dimmed under them, and at the
    /// foot Settings, Help and the profile square — the Profile's tile with
    /// its sync dot (the review's artboard 11).
    pub fn draw_apps_rail(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        rail: Rect,
    ) {
        if rail.w <= 0.0 {
            return;
        }
        let p = theme::p();
        let r = self.apps_rail_rects(rail);
        let _section = koru_draw::inspect::scope(
            "KoruRail",
            "container",
            root,
            scene::rect(r.band.x, r.band.y, r.band.w, r.band.h),
            |rec| {
                rec.property("width", theme::RAIL_W, "rail");
                rec.property("square", apps_rail::SQUARE, "control side");
            },
        );
        // **The ground runs up under the lane** (2026-11-03, the user's
        // screenshot: a short line between the Koru mark and the first
        // app). The rail's ground and the lane's are the same colour but
        // were two rects meeting edge to edge at the lane's foot; wherever
        // that edge falls between device pixels (most display scales), each
        // fill antialiases its half of the row and the window's clear
        // colour shows through the seam as a faint rule across the rail.
        // Starting the ground at the column's top puts it under the lane,
        // which is drawn after it, so no edge falls there at all. Nothing
        // moves: the squares are laid out from the band as before.
        let lane_h = theme::CAPTION_H.min(r.band.y);
        scene::fill(
            scene,
            root,
            theme::base_fill(),
            &scene::rect(r.band.x, r.band.y - lane_h, r.band.w, r.band.h + lane_h),
        );
        // Hairline between the rail and the docked pane, meeting the explorer's
        // top hairline cleanly at 90 degrees.
        if !self.floating {
            scene::fill(
                scene,
                root,
                p.panel_border,
                &scene::rect(
                    r.band.x + r.band.w - 0.5,
                    r.band.y - 0.5,
                    0.5,
                    (r.band.h + 0.5).max(0.0),
                ),
            );
        }
        self.paint_rail_elements(scene, root, engine, rail);
    }

    /// Where row `i` sits — scrolled or not, on screen or not.
    ///
    /// **The arithmetic on its own.** [`row_rects`](Self::row_rects) is this
    /// plus the culling; the accessibility projection is this *without* it,
    /// because a row scrolled out of view is still a row a screen reader has to
    /// be able to find and reveal. Two callers, one sum, so a row can never be
    /// published somewhere other than where it is drawn.
    pub fn row_band(&self, area: Rect, i: usize) -> Rect {
        let inner = self.content_area(area);
        let y = self.rows_top(area) + i as f32 * theme::NAV_ROW_H - self.scroll;
        Rect::new(inner.x, y, inner.w, theme::NAV_ROW_H)
    }

    /// The one function that owns the row geometry. Drawing and hit-testing
    /// both come here, so a row can never be clickable somewhere other than
    /// where it is drawn.
    ///
    /// Rows outside the band below the header are not returned at all, which is
    /// both the culling and the hit test's bounds check.
    pub fn row_rects(&self, area: Rect) -> Vec<(usize, Rect)> {
        // A collapsed column has no rows to offer. `Rect::contains` is
        // inclusive on every edge, so a zero-width row at x=0 would otherwise
        // answer for clicks meant for the view beside it.
        if self.content_area(area).w <= 0.0 {
            return Vec::new();
        }
        let top = self.rows_top(area);
        let first = ((self.scroll / theme::NAV_ROW_H).floor().max(0.0)) as usize;
        let visible = (area.h / theme::NAV_ROW_H).ceil() as usize + 2;
        (first..(first + visible).min(self.rows.len()))
            .map(|i| (i, self.row_band(area, i)))
            // Culled against the rows' **own** band, not the pane's. Scrolled
            // far enough, a row's `y` goes above `top` — and against `area.y` it
            // would survive the filter and be drawn over the header. The floor
            // is `rows_bottom`, not the pane's, so the library scrolls above the
            // pinned Trash row rather than under it.
            .filter(|(_, r)| r.y + r.h > top && r.y < self.rows_bottom(area))
            .collect()
    }

    /// Whether `row` pays for a caret lane left of its icon. Every tree row —
    /// Documents and Code alike — keeps a file row's padding and shows its
    /// disclosure chevron in the icon's slot only on hover.
    fn reserves_caret_lane(&self, _row: &Row) -> bool {
        false
    }

    /// The caret box inside a row, or a zero-sized rect for a leaf. Separate so
    /// clicking the caret expands without also opening the node. The lane
    /// where one is reserved, else the icon's slot.
    fn caret_rect(&self, row: &Row, r: Rect) -> Rect {
        if !row.has_children {
            return Rect::new(r.x, r.y, 0.0, 0.0);
        }
        if self.reserves_caret_lane(row) {
            return Rect::new(
                r.x + theme::NAV_PAD + row.depth as f32 * theme::NAV_INDENT,
                r.y,
                theme::NAV_INDENT,
                r.h,
            );
        }
        Rect::new(icon_lane(r.x, row.depth, false), r.y, PAGE_ICON_SLOT, r.h)
    }

    pub(crate) fn set_document_appearances(
        &mut self,
        appearances: HashMap<NodeId, DocumentAppearance>,
    ) {
        self.document_appearances = appearances;
    }

    pub(crate) fn set_document_appearance(&mut self, id: NodeId, appearance: DocumentAppearance) {
        self.document_appearances.insert(id, appearance);
    }

    fn document_appearance(&self, row: &Row) -> Option<&DocumentAppearance> {
        (self.mode == NavigatorMode::Library && row.kind == Kind::Document)
            .then(|| self.document_appearances.get(&row.node))
            .flatten()
    }

    /// Every rect inside a library row, derived from the row and its band alone.
    ///
    /// One function per row rather than two, so the label's width and the `…`'s
    /// position cannot be computed from different premises.
    pub fn row_parts(&self, row: &Row, r: Rect) -> RowParts {
        // A Documents row keeps a file row's padding: its chevron takes the
        // icon's slot on hover rather than a lane of its own. See
        // `reserves_caret_lane` and `icon_lane`.
        let icon_x = icon_lane(r.x, row.depth, self.reserves_caret_lane(row));
        // `PAGE_ICON_SLOT`, not a number of its own: the slot has to hold a
        // colour emoji as well as an outline glyph, and the tab strip reserves
        // the same width for the same reason.
        let after_icon = icon_x + PAGE_ICON_SLOT + 4.0;
        let priority = Rect::new(
            after_icon,
            r.y,
            if self
                .document_appearance(row)
                .and_then(|a| a.priority)
                .is_some()
            {
                PAGE_ICON_SLOT
            } else {
                0.0
            },
            r.h,
        );
        let text_x = after_icon
            + if priority.w > 0.0 {
                priority.w + 4.0
            } else {
                0.0
            };
        let dots = Rect::new(
            (r.x + r.w - theme::NAV_PAD - ROW_DOTS).max(r.x),
            r.y + (r.h - ROW_DOTS) * 0.5,
            ROW_DOTS,
            ROW_DOTS,
        );
        // The `+` sits immediately left of the `…`, on a Documents row only
        // (the review's note): a document can hold a document; a file, a
        // canvas or a session cannot. Zero-sized elsewhere, for the reason
        // the note lane is.
        // A folder takes a new page too; a canvas does not (PLAN.final Q11).
        // A row the manifest did not build (the document walk's) keeps the
        // old rule: a document takes a child.
        let takes_a_page = match self.row_kinds.get(&row.node) {
            Some(kind) => koru_core::explore::may_hold(kind, KIND_DOCUMENT),
            None => row.kind == Kind::Document,
        };
        let plus = if (self.mode == NavigatorMode::Library && takes_a_page)
            || self.code_git_project_for_row(row.node).is_some()
        {
            Rect::new(dots.x - ROW_DOTS - ROW_PLUS_GAP, dots.y, ROW_DOTS, ROW_DOTS)
        } else {
            Rect::new(dots.x, dots.y, 0.0, 0.0)
        };
        // The note lane sits immediately left of the trailing buttons, and
        // exists only on a row that carries a note. Zero-sized otherwise —
        // `Rect::contains` is inclusive on every edge, so a zero-width rect
        // at the row's edge would answer for clicks on the `…`'s doorstep.
        let note = if row.note.is_some() {
            let x = (plus.x - ROW_NOTE - 4.0).max(text_x);
            Rect::new(x, r.y + (r.h - ROW_NOTE) * 0.5, ROW_NOTE, ROW_NOTE)
        } else {
            Rect::new(dots.x, dots.y, 0.0, 0.0)
        };
        // Reserve width for Code collapsed worktree summary badges / "N ended"
        // so the worktree name elides cleanly before them.
        let code_trailing_extra = if self.mode == NavigatorMode::Code {
            if self.code_hidden_inactive_rows.contains_key(&row.node) {
                (44.0 - ROW_DOTS).max(0.0)
            } else if let Some((needs_you, providers, ended_count)) =
                self.code_worktree_collapsed_badges.get(&row.node)
            {
                if !row.expanded && !providers.is_empty() {
                    let shown = providers.len().min(2) as f32;
                    let extra_count = if providers.len() > 2 { 20.0 } else { 0.0 };
                    let dot = if *needs_you { 10.0 } else { 0.0 };
                    (dot + shown * 22.0 + extra_count - ROW_DOTS).max(0.0)
                } else if providers.is_empty() && *ended_count > 0 {
                    (48.0 - ROW_DOTS).max(0.0)
                } else {
                    0.0
                }
            } else {
                0.0
            }
        } else {
            0.0
        };
        // The label stops at whichever adornment the row actually has.
        let right = (if row.note.is_some() { note.x } else { plus.x }) - code_trailing_extra;
        RowParts {
            caret: self.caret_rect(row, r),
            icon: Rect::new(icon_x, r.y, PAGE_ICON_SLOT, r.h),
            priority,
            // **Bounded by the trailing lanes whether or not they are
            // showing.** If the `…` took its space only on hover, the label
            // would reflow as the pointer moved down the list, which reads as
            // the list twitching rather than as a button arriving. Same rule,
            // same reason, as `workspace_row_parts`.
            label: Rect::new(text_x, r.y, (right - 6.0 - text_x).max(1.0), r.h),
            note,
            plus,
            dots,
        }
    }

    /// The Trash row, pinned to the floor of the column.
    ///
    /// **Reserved out of the rows' band**, so the library scrolls *above* it
    /// rather than under it. That is the whole of "pinned": there is no second
    /// draw path and no second scroll origin, only one fewer row of band.
    ///
    /// Zero-sized in a collapsed column, the guard `row_rects` and `header_at`
    /// both use — `Rect::contains` is inclusive on every edge, so a zero-width
    /// row at `x = 0` would answer for a click meant for the view beside it.
    /// Which rows are pinned to the floor, top to bottom.
    ///
    /// **The Trash, again** — the column's floor row, where the workspace
    /// menu now says it is (DESIGN.md, *The workspace menu*, 2026-11-10).
    /// It left for the floor menu once (E63), the floor went (ADR-491), and
    /// the workspace menu then dropped its row as being at the column's
    /// foot — which left the Trash with no door at all: a document, a run
    /// or a Bot in it could not be restored (the first window run of Bots,
    /// No navigator pane pins a Trash row at its foot anymore: every pane view
    /// reaches *Trash* from the bottom of its heading `…` menu so the column
    /// uses its full height.
    fn footer_rows(&self) -> &'static [FooterRow] {
        &[]
    }

    /// Where each pinned row sits.
    ///
    /// Bottom-anchored, so adding a row grows the stack upward and the library's
    /// band shrinks by exactly that much. Empty in a collapsed column — the
    /// guard `row_rects` and `header_at` both use, because `Rect::contains` is
    /// inclusive on every edge and a zero-width row at `x = 0` would answer for
    /// a click meant for the view beside it.
    pub fn footer_rects(&self, area: Rect) -> Vec<(FooterRow, Rect)> {
        let inner = self.content_area(area);
        if inner.w <= 0.0 {
            return Vec::new();
        }
        let rows = self.footer_rows();
        let mut out = Vec::with_capacity(rows.len());
        // Above the floor band (QUESTIONS.md Q-P): the pinned rows keep
        // their place at the nav's foot, and the floor is the window's.
        let mut y = inner.y + inner.h - FOOTER_PAD;
        for row in rows.iter().rev() {
            y -= theme::NAV_ROW_H;
            out.push((*row, Rect::new(inner.x, y, inner.w, theme::NAV_ROW_H)));
        }
        out.reverse();
        out
    }

    /// Whether an armed drag is currently over the Trash row.
    ///
    /// **`y` only.** A row-drag follows the pointer vertically and is allowed to
    /// wander outside the column horizontally — the same reason `drop_target_for`
    /// ignores `x` — so asking for a hit inside the rect would make the gesture
    /// fail whenever the pointer drifted a few pixels left or right.
    fn pointer_over_trash(&self, area: Rect, y: f32) -> bool {
        self.footer_rects(area)
            .into_iter()
            .any(|(row, r)| row == FooterRow::Trash && y >= r.y && y < r.y + r.h)
    }

    /// Whether the Trash row should be drawn as a live drop target.
    pub fn trash_is_drop_target(&self, area: Rect) -> bool {
        self.drag
            .as_ref()
            .is_some_and(|d| d.armed && self.pointer_over_trash(area, d.y))
    }

    /// Which pinned row `(x, y)` is on, if any.
    pub fn footer_at(&self, area: Rect, x: f32, y: f32) -> Option<FooterRow> {
        self.footer_rects(area)
            .into_iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(row, _)| row)
    }

    /// Where the library rows end. Four places used to say `area.y + area.h`;
    /// the pinned rows come out of the band once, here.
    fn rows_bottom(&self, area: Rect) -> f32 {
        self.footer_rects(area)
            .first()
            .map(|(_, r)| r.y)
            .unwrap_or(area.y + area.h)
    }

    /// The column above its pinned rows: the rect a mode's own surface (the
    /// tasks rail, Home's nav, the artifacts column, the Chats list, the
    /// roster) is drawn, hit-tested, scrolled and published in.
    ///
    /// Those surfaces own "everything below the heading", and they were
    /// handed the whole column — so the Trash row, published in every mode
    /// but Socials, was drawn and pressable only where the library rows
    /// stood (the third window run of Bots: invisible in Chats and Bots).
    /// Every one of them is now handed this, the same band the library
    /// rows get, and the pinned rows are drawn and hit in every mode that
    /// lists them. Inside the column's side padding ([`content_area`]),
    /// as the library rows are.
    ///
    /// [`content_area`]: Self::content_area
    pub(crate) fn above_footer(&self, area: Rect) -> Rect {
        // The shared Chats list supplies its own gutters in every host.
        let inner = if self.roster_owns_heading() && !self.showing_bots_rail(area) {
            area
        } else {
            self.content_area(area)
        };
        Rect::new(
            inner.x,
            inner.y,
            inner.w,
            (self.rows_bottom(area) - inner.y).max(0.0),
        )
    }

    /// What a pinned row shows: its glyph and its label.
    ///
    /// **No count.** A number here is one more thing to read on every glance at
    /// the column, and it answers a question almost nobody is asking — the bin
    /// is a place you go when you want it, and it says how full it is when you
    /// get there. It also means the row is **always live**: a row that refused
    /// to open with nothing to explain why is worse than one that opens on
    /// "The Trash is empty."
    fn footer_parts(&self, row: FooterRow) -> (char, &'static str) {
        match row {
            FooterRow::Trash => (
                icons::TRASH,
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::WorkspacesTrash),
            ),
        }
    }

    /// How many items are in the Trash, as of the last rebuild.
    /// How many documents are in the workspace's trash.
    ///
    /// Pushed rather than counted here, because the bin is the *manifest's* and
    /// this crate holds none. `rebuild` still sets it from `ws.trash_len()` for
    /// a workspace with no manifest, which is what the editor's own suite
    /// drives; a push overrides that the moment one arrives.
    pub fn set_trash_count(&mut self, n: usize) -> bool {
        let changed = self.trash_count != n;
        self.trash_count = n;
        changed
    }

    pub fn trash_count(&self) -> usize {
        self.trash_count
    }

    /// The node row `i` shows, if `i` is a row.
    // Test-driven only since the ADR-262 move; kept as the documented seam.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn row_node(&self, i: usize) -> Option<NodeId> {
        self.rows.get(i).map(|r| r.node)
    }

    /// The node of the row at `(x, y)`, if there is one there.
    ///
    /// What `F2` asks: the container has a point and wants to know which node
    /// the person is pointing at, without learning what a row index means.
    pub fn row_node_at(&self, area: Rect, x: f32, y: f32) -> Option<NodeId> {
        self.row_at(area, x, y).map(|i| self.rows[i].node)
    }

    /// The label column of the row naming `node`, so a rename field can sit
    /// over the name rather than over the caret or the `…`.
    pub fn row_label_rect(&self, area: Rect, node: NodeId) -> Option<Rect> {
        self.row_rects(area).into_iter().find_map(|(i, r)| {
            (self.rows[i].node == node).then(|| self.row_parts(&self.rows[i], r).label)
        })
    }

    fn row_at(&self, area: Rect, x: f32, y: f32) -> Option<usize> {
        self.row_rects(area)
            .into_iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(i, _)| i)
    }

    /// Window coordinates, not panel-local: this is chrome, and the container
    /// hands it the rect it lives in.
    ///
    /// `ctrl` is the only route to opening a workspace in a second window, the
    /// same modifier that means "somewhere else" everywhere it already appears.
    ///
    /// `viewport` is the window, which the popover needs and the rows do not —
    /// a floating panel is clamped to the window rather than to the column.
    #[cfg(test)]
    pub fn mouse_down(
        &mut self,
        area: Rect,
        viewport: (f32, f32),
        x: f32,
        y: f32,
        ctrl: bool,
    ) -> Outcome {
        self.mouse_down_with(
            area,
            viewport,
            x,
            y,
            PressMods {
                ctrl,
                ..PressMods::default()
            },
        )
    }

    /// Pointer press with the selection modifiers, and no Alt.
    #[cfg(test)]
    pub fn mouse_down_with_modifiers(
        &mut self,
        area: Rect,
        viewport: (f32, f32),
        x: f32,
        y: f32,
        ctrl: bool,
        shift: bool,
    ) -> Outcome {
        self.mouse_down_with(
            area,
            viewport,
            x,
            y,
            PressMods {
                ctrl,
                shift,
                alt: false,
            },
        )
    }

    /// Pointer press with the complete selection modifiers supplied by the
    /// container. Shift arrives through `View::set_mods`, while Ctrl is part of
    /// the shell's established pointer vocabulary.
    /// …and with every key the press reads, Alt among them: alone, on a
    /// document, canvas or chat row, or a Tasks rail row, it means *ask where
    /// it opens* — the place chooser, at the press — rather than select or
    /// open here.
    pub fn mouse_down_with(
        &mut self,
        area: Rect,
        viewport: (f32, f32),
        x: f32,
        y: f32,
        mods: PressMods,
    ) -> Outcome {
        let PressMods { ctrl, shift, .. } = mods;
        // A click outside the trigger/bridge chooses that parent row directly
        // rather than being swallowed by the hover aim corridor.
        self.help_aim = None;
        self.help_pointer_to_parent(area, viewport, x, y);
        if self.help_parent_or_bridge_contains(area, viewport, x, y) {
            return Outcome::Consumed;
        }
        // The popover first: it floats *over* the pane, so a row underneath it
        // would otherwise answer for a press meant for a menu item — the same
        // ordering a tab's close box needs against the tab it sits in.
        if self.popover_open() {
            if let Some((_, row, part)) = self.popover_part_at(area, viewport, x, y) {
                return self.press(row, part);
            }
            // Anywhere else shuts it.
            self.close_popover();
            return Outcome::Consumed;
        }
        if let Some(out) = self.quick_press(area, x, y) {
            return out;
        }
        // Match the document scrollbar: the wider invisible gutter claims the
        // press before any row beneath it. The thumb drags from the exact grab
        // point; the track above and below pages by one visible band.
        if let Some(g) = self.scrollbar_geom(area)
            && g.in_gutter(x, y)
        {
            if g.on_thumb(x, y) {
                self.scroll_drag = Some(y - g.thumb_top);
            } else {
                let band = (g.track_bottom - g.track_top).max(0.0);
                self.scroll += if y < g.thumb_top { -band } else { band };
                self.clamp_scroll(area);
            }
            return Outcome::Consumed;
        }

        if self.new_at(area, x, y) {
            self.close_popover();
            if self.mode == NavigatorMode::Chats {
                return Outcome::NewAiChat;
            }
            let button = self.new_button(area);
            return Outcome::LibraryNew {
                at: (button.x, button.y + button.h),
            };
        }
        // The Library's heading names the workspace, and is the way to its
        // Home: the cards of its top level.
        if self.mode == NavigatorMode::Library
            && !self.showing_bots_rail(area)
            && self
                .heading_part_rect(area, heading_elements::TITLE)
                .contains(x, y)
        {
            self.close_popover();
            return Outcome::LibraryHome;
        }
        if self.mode == NavigatorMode::Code
            && !self.showing_bots_rail(area)
            && self.code_filter_at(area, x, y)
        {
            self.toggle_code_hide_inactive();
            return Outcome::Consumed;
        }
        if self.mode == NavigatorMode::Code
            && !self.showing_bots_rail(area)
            && self.code_new_at(area, x, y)
        {
            return Outcome::NewAgentProject;
        }
        if self.mode == NavigatorMode::Bots
            && !self.showing_bots_rail(area)
            && self
                .heading_part_rect(area, heading_elements::BOTS_MORE)
                .contains(x, y)
        {
            self.bots.request_menu((x, y));
            return Outcome::Consumed;
        }
        if !self.showing_bots_rail(area) && self.actions_at(area, x, y) {
            // The Bots heading's is *Create a bot* (S8), with a workspace
            // to create it in.
            if self.mode == NavigatorMode::Bots {
                return if self.current.is_some() {
                    Outcome::CreateBot
                } else {
                    Outcome::Consumed
                };
            }
            return self.open_heading_actions(area);
        }

        // The pinned rows, before any mode's own surface and before `row_at`:
        // they sit below the band those are given (`above_footer`) and are
        // part of none of them. A collapsed column offers none, so the
        // zero-width guard is inside `footer_rects` rather than repeated here.
        if let Some(row) = self.footer_at(area, x, y) {
            // **Always live**, empty or not. Without a count beside it there is
            // nothing to explain a row that refuses to open, and the Trash says
            // it is empty perfectly well once you are in it.
            return match row {
                FooterRow::Trash => Outcome::OpenTrash,
            };
        }

        // The rail owns everything below the heading in tasks mode — including
        // the background, which is still ours: a press on it must not fall
        // through to the view beside the column.
        if self.mode == NavigatorMode::Tasks {
            let top = self.rows_top(area);
            // Alt alone on a queue, a list or Reminders asks where its page
            // opens, as a document row does (ADR-58). Asked before the rail
            // sees the press, so nothing is selected and no list drag is
            // armed.
            if mods.asks_where()
                && let Some(target) = self.rail.target_at(self.above_footer(area), top, x, y)
            {
                return Outcome::Tasks(rail::TasksRailRequest::ChoosePlace { target, at: (x, y) });
            }
            // A queue or a list opens a page with nothing to type in: the
            // next letters are the filter's.
            self.quick_armed = true;
            let request =
                self.rail
                    .mouse_down(self.above_footer(area), top, x, y, mods.ctrl, mods.shift);
            // Nothing matched: the press is on empty ground, and that is
            // still activating the pane.
            if request.is_none() {
                self.take_quick_filter_keyboard(area);
            }
            return match request {
                Some(request) => Outcome::Tasks(request),
                None => Outcome::Consumed,
            };
        }
        // Home's nav owns everything below the heading in its mode, on the
        // rail's terms.
        if self.mode == NavigatorMode::Home {
            let top = self.rows_top(area);
            return self.home_nav.mouse_down(self.above_footer(area), top, x, y);
        }
        // The artifacts surface owns everything below the heading in its
        // mode, on the rail's terms and for the rail's reason — and reports
        // no request, because it performs what it offers itself.
        if self.mode == NavigatorMode::Artifacts {
            let top = self.rows_top(area);
            self.artifacts
                .mouse_down(self.above_footer(area), top, x, y);
            return Outcome::Consumed;
        }
        // The Chats view owns everything below the heading in its mode, and
        // reports what it cannot do itself.
        if self.mode == NavigatorMode::Chats {
            let top = self.rows_top(area);
            // Alt alone on a chat asks where it opens, as it does on a
            // document row — off the row's pin and ⋯, which keep their own
            // meaning. Nothing is picked: the chooser is the answer.
            if mods.asks_where()
                && let Some(chat) = self
                    .chats
                    .chat_pressed_at(self.above_footer(area), top, x, y)
            {
                return Outcome::ChoosePlace {
                    reference: koru_editor::Reference::Chat(koru_editor::ChatTarget {
                        chat: chat.as_uuid(),
                        block: None,
                    }),
                    at: (x, y),
                };
            }
            // A press on a chat row is being in the sidebar too.
            self.quick_armed = true;
            // A press off every row is the pane's empty ground. A press on a
            // row keeps the meaning it already had and does not also pull the
            // keyboard off the chat it just opened.
            let band = self.above_footer(area);
            let on_row = self.chats.chat_at(band, top, x, y).is_some();
            self.chats.mouse_down_with(band, top, x, y, ctrl, shift);
            if !on_row {
                self.take_quick_filter_keyboard(area);
            }
            return self.chats_outcome();
        }

        if self.showing_socials() {
            return self.socials.as_ref().map_or(Outcome::Consumed, |surface| {
                Self::socials_outcome(surface.borrow_mut().navigation_mouse_down(x, y))
            });
        }

        // The roster owns everything below the heading while there is a
        // workspace for it to be about; a press on a Bot is recorded on it.
        if self.mode == NavigatorMode::Bots && self.current.is_some() {
            let top = self.rows_top(area);
            self.bots
                .mouse_down_with(self.above_footer(area), top, x, y, ctrl);
            return Outcome::Consumed;
        }

        // The empty-state controls, which stand where the rows would be.
        if self.rows.is_empty() && self.empty_cta.is_some_and(|cta| cta.contains(x, y)) {
            if self.mode == NavigatorMode::Library && self.current.is_some() {
                self.close_popover();
                let cta = self.empty_cta.expect("checked above");
                return Outcome::LibraryNew {
                    at: (cta.x, cta.y + cta.h),
                };
            }
            return self.empty_state().2;
        }
        if self.rows.is_empty()
            && let Some((_, outcome)) = self
                .empty_secondary
                .iter()
                .find(|(rect, _)| rect.contains(x, y))
        {
            return outcome.clone();
        }
        if koru_features::cloud_sync() && self.empty_subscribe.is_some_and(|cta| cta.contains(x, y))
        {
            return Outcome::SubscribeCloud;
        }
        let Some(i) = self.row_at(area, x, y) else {
            // Still ours — a press on the column's background must not fall
            // through to whatever is behind it. While a filter is showing,
            // that press is also how the pane takes the keyboard.
            self.take_quick_filter_keyboard(area);
            return Outcome::Consumed;
        };
        // Pointing at a row is also how the tree takes the keyboard, so the
        // arrows carry on from what you just clicked rather than from wherever
        // they were last. The Agents heading is furniture: pressing its `+`
        // must not park the focus ring on a label.
        if !(self.mode == NavigatorMode::Code
            && self.rows[i].node == Self::agent_schedules_header_node())
        {
            self.focus = Some(self.rows[i].node);
        }
        let rects = self.row_rects(area);
        let Some((_, r)) = rects.iter().find(|(j, _)| *j == i) else {
            return Outcome::Consumed;
        };
        let row = self.rows[i].clone();
        let parts = self.row_parts(&row, *r);
        // **An external row is a row like any other to look at, and the
        // window's to act on**: it joins no selection and seeds no drag, and
        // its `…` is the attached folder's own menu.
        if let Some(entry) = self.directory_row(row.node).cloned() {
            self.selection.clear();
            self.selection_anchor = None;
            let action = if parts.dots.contains(x, y) {
                super::directory_tree::menu_for(
                    &entry,
                    self.directory_tree.can_mutate,
                    (parts.dots.x + parts.dots.w, parts.dots.y + parts.dots.h),
                )
            } else if entry.kind == koru_api_client::directory_roots::DirectoryEntryKind::Directory
            {
                // **The chevron opens and shuts the folder; the row shows
                // its page** and opens it, as a Koru folder's row does.
                if entry.available && parts.caret.contains(x, y) {
                    Some(super::directory_tree::Action::Toggle(entry.target.clone()))
                } else {
                    super::directory_tree::action_for(&entry)
                }
            } else {
                // **A text file opens in the tab in front on a click**, as a
                // page does; anything else is only chosen, and its
                // double-click opens it in its own app (the user's notes of
                // 2026-12-03).
                super::directory_tree::click_for(&entry)
            };
            return action.map(Outcome::Directory).unwrap_or(Outcome::Consumed);
        }
        // **The `…` before anything else in the row**, and — more to the point —
        // before the drag is seeded below. The lane is reserved on every row
        // whether the button shows or not, so a press inside it can only ever
        // mean the menu; not seeding a drag there is what keeps the ordering
        // from being load-bearing.
        // No `…` in Agents mode: its rows raise their menus by right-click,
        // Koru Terminal's shape — the one thing in the trailing lane there is
        // the heading's `+`, handled in the Agents branch below.
        // The `+` beside it, with the same standing: a press there means *a
        // document inside this one*, never *open* and never *move*.
        if self.mode != NavigatorMode::Code && parts.plus.w > 0.0 && parts.plus.contains(x, y) {
            return Outcome::NewChildDocument(row.node);
        }
        if self.mode != NavigatorMode::Code && parts.dots.contains(x, y) {
            let nodes = self.select_for_menu(row.node);
            self.menu_row = Some(row.node);
            return Outcome::NodeMenu {
                nodes,
                // The button's bottom-right, so the menu hangs back under it
                // rather than out past the column's edge.
                at: (parts.dots.x + parts.dots.w, parts.dots.y + parts.dots.h),
                from_button: true,
            };
        }
        // The note glyph, with the same standing as the `…`: it answers for
        // its lane before the row can seed a drag, because pressing it means
        // *open the note*, never *move the file*. Its own outcome rather than
        // `OpenNode`, which in this projection means *Save as* for the row's
        // own id — and this id is the note's.
        if let Some(note) = row.note
            && parts.note.contains(x, y)
        {
            return Outcome::OpenNote(note);
        }
        if parts.caret.contains(x, y) {
            self.quick_armed = true;
            // Toggled against the fold set rather than `row.expanded`, which
            // is a *cached* copy: the rows are only refreshed when the caller
            // rebuilds, so trusting them here would make two clicks in a row
            // collapse twice instead of collapsing and expanding.
            let expanded = self.fold_set().remove(&row.node);
            if !expanded {
                self.fold_set().insert(row.node);
            }
            self.start_turn(row.node, expanded);
            return Outcome::Consumed;
        }
        // Code rows: project rows offer `+` (new worktree) and `…` (project
        // menu), a session row seeds a latent drag (release opens its tab,
        // crossing the threshold carries it between projects), and a project
        // row folds. Reported before the manifest drag seed below so the
        // document machinery never arms over the catalog.
        if self.mode == NavigatorMode::Code {
            if parts.plus.w > 0.0
                && parts.plus.contains(x, y)
                && let Some(project_id) = self.code_git_project_for_row(row.node)
            {
                return Outcome::NewWorktree(project_id);
            }
            if parts.dots.contains(x, y)
                && let Some(project_id) = self.agent_project_at(row.node)
            {
                self.menu_row = Some(row.node);
                return Outcome::AgentTreeMenu {
                    project: Some(project_id),
                    at: (parts.dots.x, parts.dots.y + parts.dots.h),
                };
            }
            // A press on a Code row is being in the sidebar: typing next
            // filters the pane, matching Documents, Files, Tasks, and Chats.
            self.quick_armed = true;
            // **A run row seeds one too.** Its release opens the run, exactly
            // as a plain press always did; what crossing the threshold buys
            // is the one thing a run can be dragged *to* — the pinned Trash
            // row, which is the same gesture the document tree already has.
            //
            // **And it builds the selection on the way**, through the same
            // `press_selection` a document row uses — so Ctrl and Shift
            // compose with the latent drag here exactly as they do there
            // rather than undoing it: the release is still what opens the
            // run, and `select_only` is what tells it not to.
            let is_run = self.agent_run_ids.contains_key(&row.node);
            let is_schedule = self.agent_schedule_ids.contains_key(&row.node);
            let is_worktree = self.code_worktree_rows.contains_key(&row.node);
            let is_session = self.is_agent_session_row(row.node)
                || self.code_chat_session_ids.contains_key(&row.node);
            if is_schedule {
                if self
                    .selection
                    .iter()
                    .any(|node| !self.agent_schedule_ids.contains_key(node))
                {
                    self.selection.clear();
                    self.selection_anchor = None;
                }
                if !ctrl && !shift {
                    self.selection.clear();
                }
                self.press_selection(i, ctrl, shift);
                if ctrl || shift {
                    return Outcome::Consumed;
                }
                return self.agents_row_pressed(row.node);
            }
            if is_run || is_session || is_worktree {
                if is_run {
                    if self
                        .selection
                        .iter()
                        .any(|node| !self.agent_run_ids.contains_key(node))
                    {
                        self.selection.clear();
                        self.selection_anchor = None;
                    }
                    self.press_selection(i, ctrl, shift);
                } else {
                    // A session or worktree is not a run, so it joins no
                    // selection — and a press on one drops the runs' selection
                    // rather than letting `arm_drag` carry them off behind it.
                    self.selection.clear();
                    self.selection_anchor = None;
                }
                self.drag = Some(RowDrag {
                    grab: row.node,
                    index: i,
                    grab_dy: y - r.y,
                    origin_y: y,
                    pressed_at: Instant::now(),
                    y,
                    area,
                    armed: false,
                    select_only: is_run && (ctrl || shift),
                    // Unused on the Agents release path — `mouse_up` answers
                    // through `open_row_outcome`, which is the session's tab
                    // or the run's.
                    click: ClickAction::Select,
                    carried: HashSet::new(),
                    carried_order: Vec::new(),
                    item_count: 1,
                    last: None,
                    spring: Default::default(),
                });
                return Outcome::Consumed;
            }
            // A group row is a place. Pressing one puts the runs' selection
            // down, the way pressing a document row that is not in the
            // selection does.
            self.selection.clear();
            self.selection_anchor = None;
            return self.agents_row_pressed(row.node);
        }
        // Alt+click on a page or a canvas asks where it opens: the place
        // chooser at the press, the one a reference in a document shows
        // (ADR-58; until 2026-11-04 a background tab, E49). Answered on the
        // press, before any drag is seeded, so the release has nothing to
        // open.
        if mods.asks_where() && matches!(row.kind, Kind::Document | Kind::Canvas) {
            return Outcome::ChoosePlace {
                reference: koru_editor::Reference::Node(row.node),
                at: (x, y),
            };
        }
        // Manifest rows may be dragged. Seed a **latent** drag — it stays a
        // click until the pointer crosses `DRAG_ARM_PX`. Documents activate on
        // release; files stay selected because opening or saving a file is an
        // explicit action. Non-manifest landmarks open immediately.
        if matches!(row.kind, Kind::Document | Kind::File) {
            // **A press on a row is being in the sidebar**: the letters that
            // follow filter it (owner, 2026-11-16, after the first build
            // gave them to the document a press had opened). A press in the
            // page gives the keyboard back, as it always has.
            self.quick_armed = true;
            self.press_selection(i, ctrl, shift);
            self.drag = Some(RowDrag {
                grab: row.node,
                index: i,
                grab_dy: y - r.y,
                origin_y: y,
                pressed_at: Instant::now(),
                y,
                area,
                armed: false,
                select_only: ctrl || shift,
                click: match (row.kind, row.file_state) {
                    (Kind::Document, _) => ClickAction::Open,
                    (Kind::File, FileState::Remote) => ClickAction::Download,
                    _ => ClickAction::Select,
                },
                carried: HashSet::new(),
                carried_order: Vec::new(),
                item_count: 1,
                last: None,
                spring: Default::default(),
            });
            return Outcome::Consumed;
        }
        Outcome::OpenNode(row.node)
    }

    /// **The press half of the multi-selection**, for every projection that
    /// has one.
    ///
    /// Plain, Ctrl and Shift mean the same three things in the library and in
    /// the Agents tree, so they are decided once here rather than twice: the
    /// only thing that differs between the two is *which rows may join a
    /// selection at all*, and that is [`joins_selection`](Self::joins_selection).
    fn press_selection(&mut self, i: usize, ctrl: bool, shift: bool) {
        let node = self.rows[i].node;
        if shift {
            // Rows are a pre-order projection of the tree, so the inclusive
            // slice includes every visible child between the two ends.
            let anchor = self
                .selection_anchor
                .and_then(|id| self.rows.iter().position(|r| r.node == id))
                .unwrap_or(i);
            let (first, last) = if anchor <= i {
                (anchor, i)
            } else {
                (i, anchor)
            };
            // Include the lower endpoint's visible subtree too. Its
            // children follow it in pre-order and stop at the next row at
            // the same or a shallower depth.
            let last_depth = self.rows[last].depth;
            let mut subtree_end = last;
            while self
                .rows
                .get(subtree_end + 1)
                .is_some_and(|r| r.depth > last_depth)
            {
                subtree_end += 1;
            }
            let range: Vec<NodeId> = self.rows[first..=subtree_end]
                .iter()
                .map(|r| r.node)
                .filter(|node| self.joins_selection(*node))
                .collect();
            self.selection.clear();
            self.selection.extend(range);
            if self.selection_anchor.is_none() {
                self.selection_anchor = Some(node);
            }
        } else if ctrl {
            // Ctrl builds a selection rather than clearing it; the toggle
            // is what a no-arm release leaves behind.
            if !self.selection.remove(&node) {
                self.selection.insert(node);
            }
            self.selection_anchor = Some(node);
        } else {
            // Keep an existing multi-selection alive while the press is
            // latent, so dragging any selected row carries the whole set.
            // A release that never arms collapses it back to this row.
            if !self.selection.contains(&node) {
                self.selection.clear();
                self.selection.insert(node);
            }
            self.selection_anchor = Some(node);
        }
    }

    /// **May this row join the multi-selection?**
    ///
    /// The library says yes to everything in its band — a Shift range there
    /// spans a subtree, and the odd landmark caught between two documents has
    /// always travelled with them. The Agents tree says yes only to **runs**:
    /// its other rows are a live process and a registry record, each with its
    /// own verbs and neither of them a thing the set-shaped ones (delete, and
    /// the drag onto the bin) could act on. Without this the one selection
    /// model would hand a *Delete 4 runs* menu a project and a session.
    fn joins_selection(&self, node: NodeId) -> bool {
        if self.external_nodes.contains_key(&node) {
            return false;
        }
        if self.mode != NavigatorMode::Code {
            return true;
        }
        self.agent_run_ids.contains_key(&node) || self.agent_schedule_ids.contains_key(&node)
    }

    /// The runs of the multi-selection, in the order the rows are shown.
    ///
    /// The row order rather than the listing's, because *in the order the
    /// rows are shown* is what a Shift range means and what a receipt counts.
    fn selected_runs(&self) -> Vec<koru_delegate_core::RunId> {
        self.rows
            .iter()
            .filter(|row| self.selection.contains(&row.node))
            .filter_map(|row| self.agent_run_ids.get(&row.node).copied())
            .collect()
    }

    fn selected_schedules(&self) -> Vec<koru_delegate_core::ScheduleId> {
        self.rows
            .iter()
            .filter(|row| self.selection.contains(&row.node))
            .filter_map(|row| self.agent_schedule_ids.get(&row.node).copied())
            .collect()
    }

    /// Count what a latent drag will actually move, including documents nested
    /// below each selected root.
    ///
    /// Mouse geometry deliberately has no document parameter, so the container
    /// calls this immediately after a row press while it already holds the
    /// workspace. Selected descendants are excluded as roots before summing,
    /// otherwise a Shift range would count the same subtree twice.
    /// Say how many documents this drag is carrying.
    ///
    /// **Pushed when there is a manifest**, because the count lives there and
    /// this crate holds none. [`refresh_drag_item_count`] below counts through
    /// the document *tree*, which knows nothing about manifest documents — so
    /// store-backed it answered for a shape that is not there, and the drop
    /// label over-counted in one direction and under-counted in the other.
    ///
    /// [`refresh_drag_item_count`]: Self::refresh_drag_item_count
    pub fn set_drag_item_count(&mut self, count: usize) {
        if let Some(d) = self.drag.as_mut() {
            d.item_count = count.max(1);
        }
    }

    /// The selected roots this drag is carrying, for a caller that can count
    /// what travels with them.
    pub fn dragged_roots(&self) -> Vec<NodeId> {
        let Some(grab) = self.drag.as_ref().map(|d| d.grab) else {
            return Vec::new();
        };
        let mut roots: Vec<NodeId> = self.selection.iter().copied().collect();
        if !roots.contains(&grab) {
            roots.push(grab);
        }
        roots
    }

    pub fn refresh_drag_item_count(&mut self, ws: &WorkspaceDoc) {
        let Some(grab) = self.drag.as_ref().map(|d| d.grab) else {
            return;
        };
        let mut selected = self.selection.clone();
        selected.insert(grab);
        let roots: Vec<_> = selected
            .iter()
            .copied()
            .filter(|node| {
                !ws.ancestors(*node)
                    .map(|ancestors| ancestors.iter().any(|id| selected.contains(id)))
                    .unwrap_or(false)
            })
            .collect();
        let count = roots
            .into_iter()
            .map(|node| 1 + ws.nested_documents(node))
            .sum::<usize>()
            .max(1);
        if let Some(d) = self.drag.as_mut() {
            d.item_count = count;
        }
    }

    /// A right-click on the apps rail: workspace tiles open their workspace
    /// menu and the profile tile opens the current profile's menu.
    pub fn apps_rail_context_menu(&mut self, rail: Rect, x: f32, y: f32) -> Outcome {
        match self.rail_hit(rail, x, y) {
            Some(apps_rail::Hit::Workspace(workspace)) => Outcome::WorkspaceMenu {
                workspace,
                at: (x, y),
            },
            Some(apps_rail::Hit::Profile) => match self.current_profile {
                Some(profile) => Outcome::ProfileMenu {
                    profile,
                    at: (x, y),
                },
                None => Outcome::Consumed,
            },
            _ => Outcome::Consumed,
        }
    }

    /// What a right-click in the column means.
    ///
    /// A row wants its node menu. Empty space in the rows band offers importing;
    /// chrome outside that band is swallowed rather than falling through to the
    /// view underneath, exactly as the popover's right-click is.
    /// Opening a menu is the container's job; this updates the pane's selection
    /// and reports the nodes the menu is about.
    pub fn context_menu(&mut self, area: Rect, x: f32, y: f32) -> Outcome {
        if self.mode == NavigatorMode::Library
            && let Some(i) = self.row_at(area, x, y)
            && let Some(entry) = self.directory_row(self.rows[i].node).cloned()
        {
            self.focus = Some(self.rows[i].node);
            self.selection.clear();
            self.selection_anchor = None;
            return super::directory_tree::menu_for(&entry, self.directory_tree.can_mutate, (x, y))
                .map(Outcome::Directory)
                .unwrap_or(Outcome::Consumed);
        }
        let rail = self.rail_of(area);
        if rail.contains(x, y) {
            return self.apps_rail_context_menu(rail, x, y);
        }
        // The rail owns everything below the heading in tasks mode, on this
        // gesture for the reason it owns `mouse_down`: `self.rows` is the
        // library's, and asking it where a right-click landed in tasks mode
        // would answer with a document nothing on screen is showing.
        if self.mode == NavigatorMode::Tasks {
            let top = self.rows_top(area);
            return match self.rail.context_menu(self.above_footer(area), top, x, y) {
                Some(request) => Outcome::Tasks(request),
                None => Outcome::Consumed,
            };
        }
        // **No row menu here, deliberately.** Everything a result offers is
        // on the row; a right-click that opened a menu of one disabled item
        // would be a promise the column cannot keep. The press is still
        // ours, so it does not fall through to the view beside the column.
        // A Bot's row raises its own ⋯ menu; the container builds it.
        if self.mode == NavigatorMode::Bots && self.current.is_some() {
            let top = self.rows_top(area);
            self.bots.context_menu(self.above_footer(area), top, x, y);
            return Outcome::Consumed;
        }
        if matches!(
            self.mode,
            NavigatorMode::Artifacts | NavigatorMode::Socials | NavigatorMode::Bots
        ) {
            return Outcome::Consumed;
        }
        // A chat row's menu, whose one verb is *Delete chat*. Reported, not
        // built — the boundary every other row menu here keeps.
        if self.mode == NavigatorMode::Chats {
            let top = self.rows_top(area);
            return match self.chats.context_menu(self.above_footer(area), top, x, y) {
                Some(chats) => Outcome::AiChatMenu { chats, at: (x, y) },
                None => Outcome::Consumed,
            };
        }

        // The Agents projection raises Koru Terminal's tree menus: a project
        // row offers New session ▸, Rename… and Delete project; the bucket and
        // empty tree space offer only New session — the bucket is never
        // renamed, deleted or chosen (ADR-264). A session row offers its own
        // menu — Open in new tab, Move to new window, Move to project ▸,
        // Terminate (Q-E7 P8) — reported for the container to build.
        if self.mode == NavigatorMode::Code {
            return match self.row_at(area, x, y) {
                Some(i) => {
                    let node = self.rows[i].node;
                    // A session row raises Koru Terminal's session menu: Open
                    // in new tab, Move to new window, Move to project ▸,
                    // Terminate (Q-E7 P8). The pane reports which session; the
                    // container builds the menu, the same boundary the project
                    // menu keeps.
                    if self.code_hidden_inactive_rows.contains_key(&node) {
                        self.selection.clear();
                        self.selection_anchor = None;
                        return Outcome::Consumed;
                    }
                    if let Some((project, path)) = self.code_worktree_rows.get(&node) {
                        self.selection.clear();
                        self.selection_anchor = None;
                        return Outcome::WorktreeMenu {
                            project: *project,
                            path: path.clone(),
                            at: (x, y),
                        };
                    }
                    if let Some(chat_id) = self.code_chat_session_ids.get(&node).copied() {
                        self.selection.clear();
                        self.selection_anchor = None;
                        return Outcome::AiChatMenu {
                            chats: vec![chat_id],
                            at: (x, y),
                        };
                    }
                    if let Some(session) = self.agent_session_ids.get(&node).copied() {
                        // A session joins no run selection, so a menu about
                        // one puts that selection down first — the library's
                        // rule that a menu's subject is what is chosen.
                        self.selection.clear();
                        self.selection_anchor = None;
                        return Outcome::AgentSessionMenu {
                            session,
                            at: (x, y),
                        };
                    }
                    // A run row's one verb is Delete. Reported, not built:
                    // whether these runs may be deleted and what should happen
                    // to what they produced are both the container's.
                    //
                    // **The selection when the click landed inside it**, on
                    // `select_for_menu`'s own rule — a right-click on a run
                    // that is not selected makes it the sole selection first,
                    // so the menu's subject is always what the column is
                    // showing as chosen.
                    if self.agent_run_ids.contains_key(&node) {
                        self.select_for_menu(node);
                        return Outcome::AgentRunMenu {
                            runs: self.selected_runs(),
                            at: (x, y),
                        };
                    }
                    if self.agent_schedule_ids.contains_key(&node) {
                        self.select_for_menu(node);
                        return Outcome::AgentScheduleMenu {
                            schedules: self.selected_schedules(),
                            at: (x, y),
                        };
                    }
                    if let Some(schedule) = self.agent_schedule_metadata_ids.get(&node).copied() {
                        self.selection.clear();
                        self.selection_anchor = None;
                        return Outcome::AgentScheduleMenu {
                            schedules: vec![schedule],
                            at: (x, y),
                        };
                    }
                    // A fired-run child and the heading never resolve to a
                    // schedule mutation.
                    if self.agent_schedule_run_ids.contains_key(&node)
                        || node == Self::agent_schedules_header_node()
                    {
                        self.selection.clear();
                        self.selection_anchor = None;
                        return Outcome::Consumed;
                    }
                    // Neither a session nor a run: the menu is about a place,
                    // and the runs' selection is not its subject.
                    self.selection.clear();
                    self.selection_anchor = None;
                    if let Some(project) = self.agent_project_at(node) {
                        return Outcome::AgentTreeMenu {
                            project: Some(project),
                            at: (x, y),
                        };
                    }
                    // The bucket or the heading: launch into Unassigned.
                    Outcome::AgentTreeMenu {
                        project: None,
                        at: (x, y),
                    }
                }
                None => {
                    let top = self.rows_top(area);
                    let bottom = self.rows_bottom(area);
                    let in_rows_band =
                        Rect::new(area.x, top, area.w, (bottom - top).max(0.0)).contains(x, y);
                    let on_scrollbar = self.scrollbar_geom(area).is_some_and(|g| g.in_gutter(x, y));
                    if in_rows_band && !on_scrollbar {
                        Outcome::AgentTreeMenu {
                            project: None,
                            at: (x, y),
                        }
                    } else {
                        Outcome::Consumed
                    }
                }
            };
        }
        match self.row_at(area, x, y) {
            Some(i) => {
                let nodes = self.select_for_menu(self.rows[i].node);
                Outcome::NodeMenu {
                    nodes,
                    at: (x, y),
                    from_button: false,
                }
            }
            // The library menu is *import into this workspace*, and nothing
            // imports as a canvas: empty space in the section offers nothing.
            None if self.mode == NavigatorMode::Canvases => Outcome::Consumed,
            None => {
                let top = self.rows_top(area);
                let bottom = self.rows_bottom(area);
                let in_rows_band =
                    Rect::new(area.x, top, area.w, (bottom - top).max(0.0)).contains(x, y);
                let on_scrollbar = self.scrollbar_geom(area).is_some_and(|g| g.in_gutter(x, y));
                if in_rows_band && !on_scrollbar {
                    Outcome::LibraryMenu { at: (x, y) }
                } else {
                    Outcome::Consumed
                }
            }
        }
    }

    /// Use the complete selection only when the menu was requested from inside
    /// it. A menu on an unselected row first makes that row the sole selection,
    /// matching the action's visible subject.
    fn select_for_menu(&mut self, node: NodeId) -> Vec<NodeId> {
        if !self.selection.contains(&node) {
            self.selection.clear();
            self.selection.insert(node);
            self.selection_anchor = Some(node);
        }
        self.rows
            .iter()
            .map(|r| r.node)
            .filter(|id| self.selection.contains(id))
            .collect()
    }

    /// Forget which row's menu is open, so its `…` stops being drawn.
    pub fn close_row_menu(&mut self) -> bool {
        self.menu_row.take().is_some()
    }

    /// A double-click on an image row asks the container to open its rename
    /// field. A double-click on a file whose bytes are here opens it in the
    /// associated app. Document rows already navigated on the first click.
    /// **A double-click on a row that holds rows opens it, or shuts it** — a
    /// document with documents inside, or a list with lists inside. Answers
    /// whether it did, so the caller rebuilds and repaints.
    ///
    /// Not on the chevron's own slot: a press there already toggled, twice,
    /// and a third would undo the gesture.
    pub fn toggle_fold_at(&mut self, area: Rect, viewport: (f32, f32), x: f32, y: f32) -> bool {
        if self.popover_at(area, viewport, x, y).is_some() {
            return false;
        }
        if self.showing_bots() {
            return self
                .bots
                .double_click_bot(self.above_footer(area), self.rows_top(area), x, y);
        }
        if self.showing_tasks() {
            let top = self.rows_top(area);
            return self.rail.toggle_fold_at(self.above_footer(area), top, x, y);
        }
        if self.mode != NavigatorMode::Library {
            return false;
        }
        let Some(i) = self.row_at(area, x, y) else {
            return false;
        };
        let row = self.rows[i].clone();
        if !row.has_children {
            return false;
        }
        let on_caret = self
            .row_rects(area)
            .into_iter()
            .find(|(r, _)| *r == i)
            .is_some_and(|(_, rect)| self.row_parts(&row, rect).caret.contains(x, y));
        if on_caret {
            return false;
        }
        let opening = self.fold_set_ref().contains(&row.node);
        if opening {
            self.fold_set().remove(&row.node);
        } else {
            self.fold_set().insert(row.node);
        }
        self.start_turn(row.node, opening);
        true
    }

    pub fn mouse_double_click(&self, area: Rect, viewport: (f32, f32), x: f32, y: f32) -> Outcome {
        // The header and the popover acted on the first click. Without this,
        // the second click of a double-click would re-toggle the popover and it
        // would appear to ignore every other press.
        if self.popover_at(area, viewport, x, y).is_some() {
            return Outcome::Consumed;
        }
        let Some(i) = self.row_at(area, x, y) else {
            return Outcome::Consumed;
        };
        let row = &self.rows[i];
        // A file on disk: a text file opened on the first click, anything
        // else opens in its own app now. A folder toggled on each press.
        if let Some(entry) = self.directory_row(row.node) {
            return super::directory_tree::double_click_for(entry)
                .map(Outcome::Directory)
                .unwrap_or(Outcome::Consumed);
        }
        // The note glyph answered on the first click — opening the note — so
        // its lane is not the row's: a double-click that lands there must not
        // also open the file in its OS app on the way down.
        let parts = self
            .row_rects(area)
            .into_iter()
            .find(|(r, _)| *r == i)
            .map(|(_, rect)| self.row_parts(row, rect));
        if row.note.is_some() && parts.is_some_and(|p| p.note.contains(x, y)) {
            return Outcome::Consumed;
        }
        match (row.kind, row.file_state) {
            (Kind::Image, _) => Outcome::RenameImage(row.node),
            (Kind::File, FileState::Remote) => Outcome::DownloadFile(row.node),
            (Kind::File, FileState::Present) => Outcome::OpenFile(row.node),
            // A page or a canvas: nothing beyond the first click. A tab of
            // its own is Alt+click's (the review's note, after a day of the
            // double-click doing it).
            _ => Outcome::Consumed,
        }
    }

    pub fn mouse_move(&mut self, area: Rect, viewport: (f32, f32), x: f32, y: f32) -> bool {
        let returned_to_parent = self.help_pointer_to_parent(area, viewport, x, y);
        if returned_to_parent {
            self.popover_part = None;
        }
        // A grabbed thumb follows the pointer outside its narrow lane, exactly
        // like the document scrollbar and the row drag below.
        if let Some(grab) = self.scroll_drag {
            if let Some(g) = self.scrollbar_geom(area) {
                self.scroll = g.scroll_for_pointer(y, grab);
                self.clamp_scroll(area);
            }
            return true;
        }

        // A drag in flight follows the pointer wherever it goes — including out
        // of the column, the way a leaf row-drag does — so it is settled before
        // any hover tracking that would otherwise move a highlight under it.
        // **Nothing is carried while the quick filter is on**: the rows
        // shown are not neighbours, and a drop between two of them would
        // land somewhere the reader cannot see.
        let filtering = self.quick.is_some();
        if let Some(d) = self.drag.as_mut() {
            d.y = y;
            d.area = area;
            if !d.armed {
                if filtering || (y - d.origin_y).abs() < DRAG_ARM_PX {
                    // Still latent: track the hover the way a click would, so
                    // the row under the pointer reads as active.
                    let hover = self.row_at(area, x, y);
                    let moved = hover != self.hover;
                    self.hover = hover;
                    return moved;
                }
                self.arm_drag();
            }
            self.update_drop(Instant::now());
            return true;
        }

        let on_popover = self.popover_part_at(area, viewport, x, y);
        let popover = on_popover.map(|(i, _, _)| i);
        let popover_part = on_popover.map(|(_, _, part)| part);
        let in_heading = popover.is_none()
            && !self.showing_bots_rail(area)
            && self.heading_band(area).contains(x, y);
        let actions = in_heading && self.actions_at(area, x, y);
        let on_new = in_heading && self.new_at(area, x, y);
        let code_filter =
            in_heading && self.mode == NavigatorMode::Code && self.code_filter_at(area, x, y);
        let code_filter_moved =
            std::mem::replace(&mut self.code_filter_hover, code_filter) != code_filter;
        let code_new =
            in_heading && self.mode == NavigatorMode::Code && self.code_new_at(area, x, y);
        let code_new_moved = std::mem::replace(&mut self.code_new_hover, code_new) != code_new;
        let bots_more = in_heading
            && self.mode == NavigatorMode::Bots
            && self
                .heading_part_rect(area, heading_elements::BOTS_MORE)
                .contains(x, y);
        let bots_more_moved = std::mem::replace(&mut self.bots_more_hover, bots_more) != bots_more;
        let on_footer = if popover.is_some() {
            None
        } else {
            self.footer_at(area, x, y)
        };
        let on_cta = popover.is_none()
            && self.rows.is_empty()
            && self.empty_cta.is_some_and(|c| c.contains(x, y));
        let on_empty_secondary = if popover.is_none() && self.rows.is_empty() {
            self.empty_secondary
                .iter()
                .position(|(rect, _)| rect.contains(x, y))
        } else {
            None
        };
        let on_subscribe =
            popover.is_none() && self.empty_subscribe.is_some_and(|c| c.contains(x, y));
        let scrollbar =
            popover.is_none() && self.scrollbar_geom(area).is_some_and(|g| g.in_gutter(x, y));
        let hover = if popover.is_some()
            || actions
            || on_new
            || code_filter
            || code_new
            || on_footer.is_some()
            || scrollbar
        {
            None
        } else {
            self.row_at(area, x, y)
        };

        // The rail's own rows, tracked on the same pass and under the same
        // exclusions — the heading, the mode buttons and an open popover all
        // outrank it.
        let artifacts_moved = if self.mode == NavigatorMode::Artifacts {
            let top = self.rows_top(area);
            if popover.is_some() || actions {
                self.artifacts.clear_hover()
            } else {
                self.artifacts
                    .mouse_move(self.above_footer(area), top, x, y)
            }
        } else {
            false
        };
        let chats_moved = if self.mode == NavigatorMode::Chats {
            let top = self.rows_top(area);
            if popover.is_some() || actions {
                self.chats.clear_hover()
            } else {
                self.chats.mouse_move(self.above_footer(area), top, x, y)
            }
        } else {
            false
        };
        let bots_moved = if self.mode == NavigatorMode::Bots {
            let top = self.rows_top(area);
            if !self.bots.pointer_active() && (popover.is_some() || actions || bots_more) {
                self.bots.clear_hover()
            } else {
                self.bots.mouse_move(self.above_footer(area), top, x, y)
            }
        } else {
            false
        };
        let home_moved = if self.mode == NavigatorMode::Home {
            let top = self.rows_top(area);
            if popover.is_some() || actions {
                self.home_nav.clear_hover()
            } else {
                self.home_nav.mouse_move(self.above_footer(area), top, x, y)
            }
        } else {
            false
        };
        let rail_moved = home_moved
            | if self.mode == NavigatorMode::Tasks {
                let top = self.rows_top(area);
                // A live drag follows the pointer wherever it went, including over
                // the header — the same rule the library's own drag keeps.
                if !self.rail.dragging() && (popover.is_some() || actions) {
                    self.rail.clear_hover()
                } else {
                    self.rail.mouse_move(self.above_footer(area), top, x, y)
                }
            } else {
                false
            };
        let socials_moved = self.showing_socials()
            && self.socials.as_ref().is_some_and(|surface| {
                let blocked = popover.is_some() || actions;
                surface.borrow_mut().navigation_mouse_move(
                    if blocked { -1. } else { x },
                    if blocked { -1. } else { y },
                )
            });
        let mut moved = returned_to_parent
            || socials_moved
            || rail_moved
            || artifacts_moved
            || chats_moved
            || bots_moved
            || hover != self.hover
            || popover_part != self.popover_part
            || actions != self.actions_hover
            || on_new != self.new_hover
            || code_filter_moved
            || code_new_moved
            || bots_more_moved
            || on_footer != self.footer_hover
            || on_cta != self.cta_hover
            || on_empty_secondary != self.empty_secondary_hover
            || on_subscribe != self.subscribe_hover
            || scrollbar != self.scrollbar_hover;
        self.hover = hover;
        self.popover_part = popover_part;
        self.actions_hover = actions;
        self.new_hover = on_new;
        self.footer_hover = on_footer;
        self.cta_hover = on_cta;
        self.empty_secondary_hover = on_empty_secondary;
        self.subscribe_hover = on_subscribe;
        self.scrollbar_hover = scrollbar;
        // A closing one keeps whatever it had: repainting a highlight onto a
        // panel already on its way out is the pointer chasing a ghost.
        if let Some(p) = self.popover.as_mut().filter(|p| !p.closing) {
            moved |= p.hover != popover;
            p.hover = popover;
        }
        if self.hovering_profile_help() {
            self.help_aim = Some((x, y));
        } else if self.help_parent.is_none() {
            self.help_aim = None;
        }
        moved
    }

    // --------------------------------------------------------- drag-to-move
    //
    // The contract mirrors the tab strip's, lifted into a tree. The `rows` cache
    // is the live display truth and reorders the instant a swap is decided; what
    // animates is only how far from its slot each row is *drawn* ([`RowSlides`]).
    // The carried rows themselves are drawn where the pointer puts them and get
    // exactly one easing, on release. Chrome never mutates the document: a drag
    // ends by reporting [`Outcome::MoveNodes`], and the container calls
    // `move_node`.

    /// A drag is armed — the pointer crossed the threshold and rows are moving.
    pub fn drag_armed(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.armed)
    }

    /// Whether the current armed row drag represents a document/file that can
    /// be dropped onto an editor pane to open/split there. Code worktrees,
    /// sessions and runs stay inside the sidebar tree.
    pub fn drag_can_drop_into_pane(&self) -> bool {
        self.drag_armed() && self.dragged_roots().len() == 1 && self.mode != NavigatorMode::Code
    }

    /// A press is in flight, latent or armed.
    pub fn drag_active(&self) -> bool {
        self.drag.is_some()
    }

    /// Any pointer capture that must keep receiving moves outside the pane —
    /// the library's row drag, a scrollbar, or a list row on the tasks rail.
    pub fn pointer_active(&self) -> bool {
        self.drag.is_some()
            || self.scroll_drag.is_some()
            || self.rail.dragging()
            || self.bots.pointer_active()
    }

    /// Abort either kind of pointer capture. Returns whether anything changed.
    pub fn cancel_pointer(&mut self) -> bool {
        let had = self.pointer_active();
        self.scroll_drag = None;
        let _ = self.cancel_drag();
        let _ = self.rail.cancel_drag();
        had
    }

    /// Abort a press or armed drag without committing. The document was never
    /// mutated — only the row cache was — so the caller rebuilds from the
    /// document to restore positions. Returns whether a drag was cleared.
    pub fn cancel_drag(&mut self) -> bool {
        let bots = self.bots.cancel_drag();
        let Some(_) = self.drag.take() else {
            return bots;
        };
        self.drag_tick = None;
        self.slides.clear();
        if self.mode == NavigatorMode::Code {
            self.rebuild_agent_rows();
        }
        true
    }

    /// Show or hide the lifted carried rows mid-drag. The container hides them
    /// while the pointer is over a pane — there the drop opens the document and
    /// the pane's own preview (slot marker, split wash) is the answer, so a
    /// ghost row following the pointer would promise a tree move that will not
    /// happen. Answers whether it changed, for the redraw question.
    pub fn set_carried_hidden(&mut self, hidden: bool) -> bool {
        std::mem::replace(&mut self.carried_hidden, hidden) != hidden
    }

    /// Whether the lifted carried rows are currently hidden — test-facing.
    #[cfg(test)]
    pub fn carried_hidden(&self) -> bool {
        self.carried_hidden
    }

    /// Drop any in-flight slide. Used when a move could not be committed and the
    /// cache has to snap back to what the document says.
    pub fn clear_animation(&mut self) {
        self.slides.clear();
    }

    /// Whether a row slide is in flight — the release settle or a neighbour's
    /// relocation. Distinct from [`animating`](Self::animating), which also
    /// covers popover fades and an armed drag.
    pub fn slides_animating(&self) -> bool {
        self.slides.animating()
    }

    /// True while a slide, a popover fade, or an armed drag is in flight. The
    /// armed-drag term keeps frames coming for auto-scroll even when the slides
    /// are at rest; it ends with the release, so this returns to `false` on its
    /// own (ADR-26). The held-press term keeps frames coming for the ~100 ms it
    /// takes the grab cursor to reveal, then drops out the moment it has.
    /// ...and while a run in the *Runs* group is still working, which is the
    /// one term here that is not a gesture: it is the list itself moving.
    pub fn animating(&self) -> bool {
        self.popover_animating()
            || self.slides.animating()
            || self.drag_armed()
            || self.hold_reveal_pending()
            || self.rail.animating()
            || self.rail_slides.animating()
            || self.pin_slides.animating()
            || self.workspace_slides.animating()
            || self.runs_turning()
    }

    /// **Whether a run in the navigator still has a ring to turn.**
    ///
    /// `agent_runs_working` is filled only by the Agents rebuild and cleared
    /// at the top of it, so a navigator showing documents, files or tasks
    /// answers `false` and does no timer work — and so does one whose runs
    /// have all finished, failed or been cancelled. That is standing
    /// requirement 3's "idle surfaces do no timer work", and it is the same
    /// answer `koru_runs_ui`'s worker stops polling on.
    fn runs_turning(&self) -> bool {
        self.mode == NavigatorMode::Code
            && (!self.agent_runs_working.is_empty() || !self.code_loading.is_empty())
    }

    /// How far round every working run's ring is at `now`, in radians.
    ///
    /// One anchor for the list rather than one per row: six rings turning out
    /// of step read as six unrelated things happening, and the truth is one.
    /// The loop is the app's progress loop — `PULSE_LOOP_MS`, the same 1.2 s
    /// the pulsing dots breathe on — over `koru_draw::anim::loop_phase`,
    /// which is this tree's one piece of repeating-animation arithmetic.
    fn runs_spin_angle(&self, now: Instant) -> f64 {
        let Some(started) = self.agent_runs_spin_started else {
            return 0.0;
        };
        f64::from(koru_draw::anim::loop_phase(
            started,
            now,
            theme::PULSE_LOOP_MS,
        )) * std::f64::consts::TAU
    }

    /// A latent press not yet held past `DRAG_HOLD_MS` — the window in which the
    /// cursor still has to flip to the grab hand, so the shell keeps frames
    /// coming until it does.
    fn hold_reveal_pending(&self) -> bool {
        match self.drag.as_ref() {
            Some(d) if !d.armed => {
                Instant::now().duration_since(d.pressed_at).as_secs_f32() < DRAG_HOLD_MS / 1000.0
            }
            _ => false,
        }
    }

    /// Advance the slide and, while a drag is armed, drive edge-band auto-scroll
    /// and the spring-open of a collapsed node held under the pointer. Returns
    /// whether anything moved. Called from the container's `advance` pass so
    /// every motion in the window runs off one `Instant`.
    pub fn advance_drag(&mut self, ws: &WorkspaceDoc, now: Instant) -> bool {
        let mut moved = self.slides.advance(now)
            | self.rail.advance(now)
            | self.rail_slides.advance(now)
            | self.pin_slides.advance(now)
            | self.workspace_slides.advance(now);
        if !self.drag_armed() {
            self.drag_tick = Some(now);
            return moved;
        }
        let dt = self
            .drag_tick
            .map(|prev| now.duration_since(prev).as_secs_f32())
            .unwrap_or(0.0);
        self.drag_tick = Some(now);
        let (y, area) = {
            let d = self.drag.as_ref().expect("armed");
            (d.y, d.area)
        };
        if area.h <= 0.0 {
            return moved;
        }
        let top = self.rows_top(area);
        // Library floor, not the pane: the edge band is the last ~2 library rows,
        // not the Trash footer. `scroll_by` is `scroll -= dy`, so positive dy
        // reveals content above (same sign the wheel uses).
        let bottom = self.rows_bottom(area);
        // Only inside the rows' own region: a grab held in the header above, or
        // over the pinned Trash footer below, must not keep the list crawling —
        // the band is the last few library rows at each end, nothing past them.
        let dy = koru_ui::tree_drag::edge_scroll(
            y,
            top,
            bottom,
            theme::AUTO_SCROLL_BAND,
            theme::AUTO_SCROLL_MAX_SPEED,
            dt,
        );
        if dy != 0.0 {
            self.scroll_by(area, dy);
            // The list moved under the pointer, so the drop zone may have too.
            self.update_drop(now);
            moved = true;
        }
        // Spring-open: a collapsed Nest target held past the threshold opens in
        // place, so the drag can descend into it.
        let spring = self
            .drag
            .as_mut()
            .and_then(|d| d.spring.due(now, SPRING_OPEN_SECS))
            .filter(|node| self.collapsed.contains(node));
        if let Some(node) = spring {
            self.collapsed.remove(&node);
            self.rebuild_during_drag(ws, now);
            moved = true;
        }
        moved
    }

    /// Rebuild the cache mid-drag (for a spring-open) without losing the carried
    /// block's dragged position.
    ///
    /// [`rebuild`] puts the carried block back at its document position, since
    /// the move has not been committed yet; this re-folds the carried roots and
    /// re-applies the last drop zone so the block lands where the drag had it,
    /// while the newly-expanded target's children appear in between.
    ///
    /// [`rebuild`]: Self::rebuild
    fn rebuild_during_drag(&mut self, ws: &WorkspaceDoc, now: Instant) {
        let (carried, last) = match self.drag.as_ref() {
            Some(d) => (d.carried.clone(), d.last),
            None => return,
        };
        self.rebuild(ws);
        self.collapse_carried_subtrees(&carried);
        let representative = self.drag.as_ref().map(|d| d.grab);
        if let Some(representative) = representative {
            self.collapse_carried_selection(&carried, representative);
        }
        if let Some(DropTarget::Row { node, zone }) = last
            && let Some(ti) = self.rows.iter().position(|r| r.node == node)
        {
            self.relocate_carried(ti, zone, &carried, now);
        }
    }

    /// Cross the arm threshold: snapshot the carried set, lift the rows.
    fn arm_drag(&mut self) {
        let (carried, grabbed) = if let Some(d) = self.drag.as_ref() {
            // The carried set is the press-built selection plus the grab, so a
            // Ctrl-built multi-select moves together and a plain drag carries
            // exactly the one node.
            let mut c = self.selection.clone();
            c.insert(d.grab);
            (c, d.grab)
        } else {
            return;
        };
        // A grabbed node that was open folds up for the move — the carried
        // block is the roots, not the whole subtree — and opens again once the
        // rebuilt cache lands after the drop. `collapsed` is left untouched:
        // this is a visual fold for the drag alone, and a node that was already
        // shut has nothing to hide. See [`collapse_carried_subtrees`].
        self.collapse_carried_subtrees(&carried);
        let carried_order = self.carried_roots_in_order(&carried);
        let representative = carried_order
            .iter()
            .copied()
            .find(|node| *node == grabbed)
            .or_else(|| carried_order.first().copied());
        let Some(representative) = representative else {
            return;
        };
        self.collapse_carried_selection(&carried, representative);
        if let Some(d) = self.drag.as_mut() {
            d.grab = representative;
            d.carried = carried;
            d.carried_order = carried_order;
            d.item_count = d.item_count.max(d.carried_order.len());
            // Refresh the slot: the fold above may have removed rows above the
            // grab, shifting its index.
            d.index = self
                .rows
                .iter()
                .position(|r| r.node == d.grab)
                .unwrap_or(d.index);
            d.armed = true;
        }
        // A lifted row owns the hover; tracking it underneath would light a
        // second row behind the drag.
        self.hover = None;
        self.drag_tick = None;
        self.update_drop(Instant::now());
    }

    /// Strip the non-carried children of each carried root from the row cache,
    /// so the carried block is compact during the drag.
    ///
    /// A node that was **expanded** when grabbed has its subtree hidden for the
    /// move; the rebuilt cache after the drop shows it expanded again, because
    /// [`collapsed`] was never changed. A node that was already **collapsed**
    /// has no children in the cache to strip, and stays collapsed after the
    /// move — exactly the two cases the gesture calls for.
    ///
    /// [`collapsed`]: ExploreView::collapsed
    fn collapse_carried_subtrees(&mut self, carried: &HashSet<NodeId>) {
        let mut kept = Vec::with_capacity(self.rows.len());
        // The depth of the outermost carried root whose subtree we are currently
        // inside, or `None` when we are not. Sibling and nested carried roots
        // are handled by the depth comparison: a new root at a shallower-or-equal
        // depth closes the previous fold and may open its own.
        let mut fold_depth: Option<u16> = None;
        for r in &self.rows {
            let d = r.depth;
            if let Some(fd) = fold_depth {
                if d <= fd {
                    fold_depth = None;
                }
            }
            if carried.contains(&r.node) && fold_depth.is_none() {
                // A carried root opens a fold at its depth, unless one is already
                // open above it (in which case it is a nested carried node and
                // rides along inside the outer fold).
                fold_depth = Some(d);
                kept.push(r.clone());
            } else if fold_depth.is_none() {
                kept.push(r.clone());
            }
            // else: a non-carried child of a carried root — dropped for the drag.
        }
        self.rows = kept;
    }

    /// Project a multi-selection into one row for the duration of a drag.
    ///
    /// The complete ordered set remains on [`RowDrag`]; this only changes the
    /// disposable row cache. Keeping every selected root here made the lifted
    /// selection look like a stack of separate cards and consume several drop
    /// slots even though the gesture is one move.
    fn collapse_carried_selection(&mut self, carried: &HashSet<NodeId>, representative: NodeId) {
        self.rows
            .retain(|row| !carried.contains(&row.node) || row.node == representative);
    }

    /// Recompute the drop zone and, if it changed, relocate the carried block
    /// in the cache so neighbours begin sliding to their new slots.
    fn update_drop(&mut self, now: Instant) {
        let (carried, y, grab_dy, area) = match self.drag.as_ref() {
            Some(d) if d.armed => (d.carried.clone(), d.y, d.grab_dy, d.area),
            _ => return,
        };
        // Code mode drags:
        // - Worktrees reorder among sibling worktrees of the same project.
        // - Sessions (AI chats and live terminals) reorder among sibling
        //   sessions of the same worktree/project; live terminals dragged onto
        //   a different project header switch to a cross-project Nest target.
        // - Runs only drop onto Trash (no tree reorder or project highlight).
        if self.mode == NavigatorMode::Code {
            self.update_code_drop(&carried, y, grab_dy, area, now);
            return;
        }
        if self.mode == NavigatorMode::Canvases {
            return self.hold_canvas_drop();
        }
        let Some(target) = self.drop_target_for(&carried, y, grab_dy, area) else {
            // No valid landing: clear any in-flight slide target and any
            // spring-open candidate so a later valid one starts fresh.
            if let Some(d) = self.drag.as_mut() {
                d.last = None;
                d.spring.clear();
            }
            return;
        };
        let same = self.drag.as_ref().and_then(|d| d.last) == Some(target);
        if same || self.holds_nest(target, &carried, y, grab_dy, area) {
            return;
        }
        if let DropTarget::Row { node, zone } = target
            && let Some(ti) = self.rows.iter().position(|r| r.node == node)
        {
            self.relocate_carried(ti, zone, &carried, now);
        }
        if let Some(d) = self.drag.as_mut() {
            d.last = Some(target);
            // A Nest target that is collapsed is a spring-open candidate: rest
            // on it past `SPRING_OPEN_SECS` and it opens in place. Anything else
            // cancels the wait.
            let candidate = match target {
                DropTarget::Row {
                    node,
                    zone: DropZone::Nest,
                } if self.collapsed.contains(&node) => Some(node),
                _ => None,
            };
            d.spring.rest_on(candidate, now);
        }
    }

    /// **"Into this row" holds while the pointer rests on the row it made.**
    ///
    /// Nesting relocates the carried block to just under its new parent, which
    /// moves a parent that sat *below* it up a slot — so the very next pointer
    /// step read the parent's lower edge, answered *after*, and undid the nest.
    /// A page could not be dragged into the row just below it at all. While the
    /// last landing is `Nest` on a row and the new answer is only *after* that
    /// same row with the grab's centre still over the carried block's own
    /// (indented) slot, the nest stands; moving past that slot, or anywhere
    /// else, lets the new answer through.
    fn holds_nest(
        &self,
        target: DropTarget,
        carried: &HashSet<NodeId>,
        y: f32,
        grab_dy: f32,
        area: Rect,
    ) -> bool {
        let Some(DropTarget::Row {
            node: nested_in,
            zone: DropZone::Nest,
        }) = self.drag.as_ref().and_then(|d| d.last)
        else {
            return false;
        };
        if target
            != (DropTarget::Row {
                node: nested_in,
                zone: DropZone::After,
            })
        {
            return false;
        }
        let Some(slot) = self.rows.iter().position(|r| carried.contains(&r.node)) else {
            return false;
        };
        let top = self.rows_top(area) + slot as f32 * theme::NAV_ROW_H - self.scroll;
        let centre = y - grab_dy + theme::NAV_ROW_H * 0.5;
        centre >= top && centre <= top + theme::NAV_ROW_H
    }

    /// The nearest non-carried row to the grab row's centre, and the zone the
    /// grab sits in relative to it. `None` when every row is carried.
    ///
    /// Computed against non-carried rows only: the carried block follows the
    /// pointer, so the pointer is always over one of its own rows, and the
    /// meaningful question is which *other* row the block has reached.
    fn drop_target_for(
        &self,
        carried: &HashSet<NodeId>,
        y: f32,
        grab_dy: f32,
        area: Rect,
    ) -> Option<DropTarget> {
        if self.rows.is_empty() || area.w <= 0.0 {
            return None;
        }
        let top = self.rows_top(area);
        let centre = y - grab_dy + theme::NAV_ROW_H * 0.5;
        // The arithmetic is the shared one (`koru_ui::tree_drag`); what is
        // this tree's own is which rows may take a child: the Library's
        // nesting rule (`koru_core::explore::may_hold`) over everything being
        // carried — a folder takes anything filed, a page takes pages only,
        // and a file or a canvas takes nothing (PLAN.final §4, Q11). A row the
        // manifest did not build (Agents) keeps the old rule: a document.
        let carried_kinds: Vec<&'static str> = carried
            .iter()
            .filter_map(|node| self.row_kinds.get(node).copied())
            .collect();
        // The external rows close the tree and are none of the workspace's
        // own order, so a drop never lands among them: past the last
        // manifest row is after it, as past the end of the tree always was.
        let rows: Vec<koru_ui::tree_drag::Row> = self
            .rows
            .iter()
            .take_while(|r| !self.external_nodes.contains_key(&r.node))
            .map(|r| koru_ui::tree_drag::Row {
                depth: usize::from(r.depth),
                carried: carried.contains(&r.node),
                can_nest: match self.row_kinds.get(&r.node) {
                    Some(kind) => carried_kinds
                        .iter()
                        .all(|child| koru_core::explore::may_hold(kind, child)),
                    None => r.kind == Kind::Document,
                },
            })
            .collect();
        use koru_ui::tree_drag::{Target, Zone};
        match koru_ui::tree_drag::drop_target(&rows, theme::NAV_ROW_H, top - self.scroll, centre)? {
            Target::Root => Some(DropTarget::Library),
            Target::Row { index, zone } => Some(DropTarget::Row {
                node: self.rows[index].node,
                zone: match zone {
                    Zone::Before => DropZone::Before,
                    Zone::After => DropZone::After,
                    Zone::Nest => DropZone::Nest,
                },
            }),
        }
    }

    /// The project group an Agents drag is resting on: the group row itself,
    /// or the group that owns the session row nearest the carried row's
    /// centre. `None` over the heading or nothing — a landing that means no
    /// move.
    ///
    /// The same nearest-slot arithmetic `drop_target_for` uses, resolved one
    /// level up: a session dropped on another session joins that session's
    /// project, because where the eye put it is inside that group.
    fn agents_drop_group(&self, y: f32, grab_dy: f32, area: Rect) -> Option<NodeId> {
        if self.rows.is_empty() || area.w <= 0.0 {
            return None;
        }
        let top = self.rows_top(area);
        let centre = y - grab_dy + theme::NAV_ROW_H * 0.5;
        let grab = self.drag.as_ref().map(|d| d.grab);
        let mut best: Option<(usize, f32)> = None;
        for (i, r) in self.rows.iter().enumerate() {
            if Some(r.node) == grab {
                continue;
            }
            let slot_c = top + i as f32 * theme::NAV_ROW_H - self.scroll + theme::NAV_ROW_H * 0.5;
            let dist = (centre - slot_c).abs();
            match best {
                Some((_, d)) if dist >= d => {}
                _ => best = Some((i, dist)),
            }
        }
        let (i, _) = best?;
        let target_node = self.rows[i].node;
        if self.agent_schedule_ids.contains_key(&target_node)
            || self.agent_schedule_metadata.contains(&target_node)
            || self.agent_schedule_run_ids.contains_key(&target_node)
            || target_node == Self::agent_schedules_header_node()
        {
            return None;
        }
        // Resolve to the owning top-level group: any nested row (worktree,
        // session, or disclosure row) belongs to the nearest depth-0 row above
        // it; a depth-0 row is its own answer.
        let owning = if self.rows[i].depth > 0 {
            self.rows[..i]
                .iter()
                .rposition(|r| r.depth == 0)
                .map(|j| self.rows[j].node)?
        } else {
            self.rows[i].node
        };
        Some(owning)
    }

    /// Compute the drop target among sibling rows (worktrees of one project,
    /// or sessions of one group) using each sibling's full visual block span so
    /// variable-height expanded subtrees swap cleanly without oscillating.
    fn code_sibling_drop_target(
        &self,
        siblings: &[usize],
        y: f32,
        grab_dy: f32,
        area: Rect,
    ) -> Option<(usize, DropZone)> {
        if siblings.is_empty() || area.w <= 0.0 {
            return None;
        }
        let top = self.rows_top(area);
        let centre = y - grab_dy + theme::NAV_ROW_H * 0.5;
        let block_bounds = |idx: usize| -> (f32, f32) {
            let depth = self.rows[idx].depth;
            let mut end = idx + 1;
            while end < self.rows.len() && self.rows[end].depth > depth {
                end += 1;
            }
            let b_top = top + idx as f32 * theme::NAV_ROW_H - self.scroll;
            let b_bottom = top + end as f32 * theme::NAV_ROW_H - self.scroll;
            (b_top, b_bottom)
        };

        let first = siblings[0];
        let (first_top, first_bottom) = block_bounds(first);
        if centre <= (first_top + first_bottom) * 0.5 {
            return Some((first, DropZone::Before));
        }
        let last = *siblings.last().unwrap();
        let (last_top, last_bottom) = block_bounds(last);
        if centre >= (last_top + last_bottom) * 0.5 {
            return Some((last, DropZone::After));
        }

        let mut best: Option<(usize, f32, f32)> = None;
        for &idx in siblings {
            let (b_top, b_bottom) = block_bounds(idx);
            let mid = (b_top + b_bottom) * 0.5;
            if centre >= b_top && centre <= b_bottom {
                return Some((
                    idx,
                    if centre < mid {
                        DropZone::Before
                    } else {
                        DropZone::After
                    },
                ));
            }
            let dist = (centre - mid).abs();
            match best {
                Some((_, _, d)) if dist >= d => {}
                _ => best = Some((idx, mid, dist)),
            }
        }
        best.map(|(idx, mid, _)| {
            (
                idx,
                if centre < mid {
                    DropZone::Before
                } else {
                    DropZone::After
                },
            )
        })
    }

    /// Update an armed Code mode drag: reorder worktrees or sessions live with
    /// `RowSlides`, or highlight a destination project for cross-project
    /// terminal moves.
    fn update_code_drop(
        &mut self,
        carried: &HashSet<NodeId>,
        y: f32,
        grab_dy: f32,
        area: Rect,
        now: Instant,
    ) {
        let Some(grab) = self.drag.as_ref().map(|d| d.grab) else {
            return;
        };

        // 1. Run rows: only drop on Trash.
        if self.agent_run_ids.contains_key(&grab) {
            if let Some(d) = self.drag.as_mut() {
                d.last = None;
                d.spring.clear();
            }
            return;
        }

        // 2. Worktree rows: reorder among visible sibling worktrees of the same project.
        if let Some(&(project_id, _)) = self.code_worktree_rows.get(&grab) {
            let siblings: Vec<usize> = self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    !carried.contains(&r.node)
                        && self
                            .code_worktree_rows
                            .get(&r.node)
                            .is_some_and(|(pid, _)| *pid == project_id)
                })
                .map(|(i, _)| i)
                .collect();
            let Some((ti, zone)) = self.code_sibling_drop_target(&siblings, y, grab_dy, area)
            else {
                if let Some(d) = self.drag.as_mut() {
                    d.last = None;
                    d.spring.clear();
                }
                return;
            };
            let target = DropTarget::Row {
                node: self.rows[ti].node,
                zone,
            };
            if self.drag.as_ref().and_then(|d| d.last) == Some(target) {
                return;
            }
            self.relocate_carried(ti, zone, carried, now);
            if let Some(d) = self.drag.as_mut() {
                d.last = Some(target);
                d.spring.clear();
            }
            return;
        }

        // 3. Session rows (AI chats and live terminals).
        if let Some((project_id, group_key, _, _)) = self.code_session_row_meta.get(&grab).cloned()
        {
            // Live terminal dragged onto a *different* project keeps the
            // cross-project move gesture (`Outcome::MoveSessionToProject`).
            if self.agent_session_ids.contains_key(&grab)
                && let Some(group_node) = self.agents_drop_group(y, grab_dy, area)
            {
                let different_project = group_node == Self::agent_unassigned_node()
                    || self
                        .agent_project_at(group_node)
                        .is_some_and(|pid| pid != project_id);
                if different_project {
                    if let Some(d) = self.drag.as_mut() {
                        d.last = Some(DropTarget::Row {
                            node: group_node,
                            zone: DropZone::Nest,
                        });
                        d.spring.clear();
                    }
                    return;
                }
            }

            let siblings: Vec<usize> = self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    !carried.contains(&r.node)
                        && self
                            .code_session_row_meta
                            .get(&r.node)
                            .is_some_and(|(_, g, _, _)| g == &group_key)
                })
                .map(|(i, _)| i)
                .collect();
            let Some((ti, zone)) = self.code_sibling_drop_target(&siblings, y, grab_dy, area)
            else {
                if let Some(d) = self.drag.as_mut() {
                    d.last = None;
                    d.spring.clear();
                }
                return;
            };
            let target = DropTarget::Row {
                node: self.rows[ti].node,
                zone,
            };
            if self.drag.as_ref().and_then(|d| d.last) == Some(target) {
                return;
            }
            self.relocate_carried(ti, zone, carried, now);
            if let Some(d) = self.drag.as_mut() {
                d.last = Some(target);
                d.spring.clear();
            }
            return;
        }

        if let Some(d) = self.drag.as_mut() {
            d.last = None;
            d.spring.clear();
        }
    }

    /// The group row an armed Agents drag would drop into, for the draw pass's
    /// highlight. Only active for cross-project `DropZone::Nest` landings —
    /// sibling reorders use live `RowSlides` without highlighting a neighbour.
    fn agents_drop_target_row(&self) -> Option<NodeId> {
        if self.mode != NavigatorMode::Code {
            return None;
        }
        match self.drag.as_ref().filter(|d| d.armed)?.last {
            Some(DropTarget::Row {
                node,
                zone: DropZone::Nest,
            }) => Some(node),
            _ => None,
        }
    }

    /// Release: a click if it never armed, otherwise commit the carried set to
    /// its landing and hand the move to the container.
    pub fn mouse_up(&mut self) -> Outcome {
        if self.bots.mouse_up() {
            return Outcome::Consumed;
        }
        // The rail's own drag first: it is the only pointer capture the tasks
        // mode has, and the library's never starts while that mode is showing.
        if self.rail.dragging() {
            return match self.rail.mouse_up() {
                Some(request) => Outcome::Tasks(request),
                None => Outcome::Consumed,
            };
        }
        if self.scroll_drag.take().is_some() {
            return Outcome::Consumed;
        }
        let d = match self.drag.take() {
            Some(d) => d,
            None => return Outcome::Ignored,
        };
        // The Agents drag resolves to a move verb, never a reorder — and its
        // unarmed release is the click that opens the session's tab. Answered
        // before the Trash arm below: a session is not a document, and a
        // release over the pinned bin must not report a trash of nothing.
        if self.mode == NavigatorMode::Code {
            self.slides.clear();
            self.drag_tick = None;
            if !d.armed {
                // Under the threshold, on the library's own terms: Ctrl and
                // Shift leave the selection change the press made and open
                // nothing, while a plain click collapses the selection back
                // to this row and opens it.
                if d.select_only {
                    return Outcome::Consumed;
                }
                if self.agent_run_ids.contains_key(&d.grab) {
                    self.selection.clear();
                    self.selection.insert(d.grab);
                    self.selection_anchor = Some(d.grab);
                }
                return self.open_row_outcome(d.grab);
            }
            // **Dropped on the Trash row**, asked before the tree's own
            // landing for the reason the document arm gives: the pinned rows
            // sit below the band the drop targets are computed in. A run is
            // the one thing in this tree that can be binned — a session is a
            // process, and a project is a registry record with its own
            // Delete in the menu.
            //
            // **The whole selection goes**, not the row that was grabbed:
            // `arm_drag` lifted the set, the ghost counted the set, and a
            // drop that binned one of four would be the gesture doing less
            // than it showed.
            if self.pointer_over_trash(d.area, d.y) {
                let runs: Vec<koru_delegate_core::RunId> = d
                    .carried_order
                    .iter()
                    .filter_map(|node| self.agent_run_ids.get(node).copied())
                    .collect();
                if runs.is_empty() {
                    self.rebuild_agent_rows();
                    return Outcome::Consumed;
                }
                self.selection.clear();
                self.selection_anchor = None;
                return Outcome::TrashRuns(runs);
            }
            // Worktree manual reorder within its project.
            if let Some(&(project_id, _)) = self.code_worktree_rows.get(&d.grab) {
                let ci = koru_git::platform_case_insensitive();
                let visible_after: Vec<String> = self
                    .rows
                    .iter()
                    .filter_map(|r| {
                        self.code_worktree_rows
                            .get(&r.node)
                            .filter(|(pid, _)| *pid == project_id)
                            .map(|(_, path)| crate::code::order::worktree_item_key(path, ci))
                    })
                    .collect();
                let full_before = self
                    .code_project_full_worktrees
                    .get(&project_id)
                    .cloned()
                    .unwrap_or_default();
                let visible_before = self
                    .code_project_visible_worktrees
                    .get(&project_id)
                    .cloned()
                    .unwrap_or_default();
                let rows_before_rebuild = self.rows.len();
                self.code_order.commit_visible_worktree_order(
                    project_id,
                    &full_before,
                    &visible_before,
                    &visible_after,
                );
                self.rebuild_agent_rows();
                if self.rows.len() == rows_before_rebuild {
                    self.settle_carried(&d, Instant::now());
                }
                return Outcome::Consumed;
            }
            // Session row: either a cross-project terminal move (`Nest`) or a
            // manual sibling reorder within the same worktree/project.
            if let Some((_, group_key, _, _)) = self.code_session_row_meta.get(&d.grab).cloned() {
                if let Some(DropTarget::Row {
                    node,
                    zone: DropZone::Nest,
                }) = d.last
                {
                    let session = self.agent_session_ids.get(&d.grab).copied();
                    self.rebuild_agent_rows();
                    let Some(session) = session else {
                        return Outcome::Consumed;
                    };
                    let project = if node == Self::agent_unassigned_node() {
                        None
                    } else {
                        match self.agent_project_at(node) {
                            Some(id) => Some(id),
                            None => return Outcome::Consumed,
                        }
                    };
                    if self.agent_session_project(session) == project {
                        return Outcome::Consumed;
                    }
                    return Outcome::MoveSessionToProject { session, project };
                }
                let after: Vec<crate::code::order::CodeSessionKey> = self
                    .rows
                    .iter()
                    .filter_map(|r| {
                        self.code_session_row_meta
                            .get(&r.node)
                            .filter(|(_, g, _, _)| g == &group_key)
                            .map(|(_, _, k, _)| *k)
                    })
                    .collect();
                let before = self
                    .code_group_sessions
                    .get(&group_key)
                    .cloned()
                    .unwrap_or_default();
                self.code_order
                    .commit_session_order(group_key, &before, &after);
                self.rebuild_agent_rows();
                self.settle_carried(&d, Instant::now());
                return Outcome::Consumed;
            }
            return Outcome::Consumed;
        }
        if !d.armed {
            // Under the threshold: a plain click opens, while Ctrl and Shift
            // leave the selection change they made on press.
            return if d.select_only {
                Outcome::Consumed
            } else {
                self.selection.clear();
                self.selection.insert(d.grab);
                self.selection_anchor = Some(d.grab);
                match d.click {
                    ClickAction::Open => Outcome::OpenNode(d.grab),
                    ClickAction::Download => Outcome::DownloadFile(d.grab),
                    ClickAction::Select => Outcome::Consumed,
                }
            };
        }
        // **Dropped on the Trash row.** Asked before the tree's own landing,
        // because the pinned rows sit below the library's band and
        // `drop_target_for` only knows about rows in it — it would answer "after
        // the last one" for a pointer down here and quietly reorder instead of
        // binning.
        if self.pointer_over_trash(d.area, d.y) {
            self.slides.clear();
            self.drag_tick = None;
            let nodes = d.carried_order.clone();
            self.selection.clear();
            self.selection_anchor = None;
            return Outcome::TrashNodes(nodes);
        }
        // Canvases are never reordered or nested: a release over the list is
        // no move, and the carried row eases back to its own slot.
        // **The landing is the one the drag was showing** — the carried block
        // already sits there — so a release cannot land somewhere the rows did
        // not say (`holds_nest`). Asked afresh only when nothing was shown.
        let landing = if self.mode == NavigatorMode::Canvases {
            None
        } else {
            d.last
                .or_else(|| self.drop_target_for(&d.carried, d.y, d.grab_dy, d.area))
        };
        // Nesting into a **collapsed** target expands it, so the dropped child
        // is visible rather than vanishing under a shut caret. The cache's shape
        // changes when it does (hidden children appear), so a settle would ease
        // toward the wrong slot — clear the slide and let the rebuild show the
        // final layout instead.
        let expanded_nest = matches!(
            landing,
            Some(DropTarget::Row {
                node: t,
                zone: DropZone::Nest,
            }) if self.collapsed.remove(&t)
        );
        if !expanded_nest {
            // Ease the carried rows from the pointer into their slots, so the
            // gesture ends the way it ran rather than snapping.
            self.settle_carried(&d, Instant::now());
        } else {
            self.slides.clear();
        }
        self.drag_tick = None;
        match landing {
            Some(target) => Outcome::MoveNodes {
                nodes: d.carried_order,
                target,
            },
            None => Outcome::Consumed,
        }
    }

    /// The carried **root** nodes — the selected documents, not the descendants
    /// that ride along with them — in the order they currently sit in the cache.
    /// `move_node` relocates each one's whole subtree, so the descendants are
    /// the container's concern, not the list carried here.
    fn carried_roots_in_order(&self, carried: &HashSet<NodeId>) -> Vec<NodeId> {
        self.rows
            .iter()
            .map(|r| r.node)
            .filter(|n| carried.contains(n))
            .collect()
    }

    fn carried_item_count(&self) -> usize {
        self.drag.as_ref().map(|d| d.item_count).unwrap_or(0)
    }

    /// Move the carried block to `target`/`zone` in the cache and start its
    /// neighbours sliding. See the module-level notes on the block model.
    fn relocate_carried(
        &mut self,
        target_i: usize,
        zone: DropZone,
        carried: &HashSet<NodeId>,
        now: Instant,
    ) {
        let top = match self.drag.as_ref() {
            Some(d) if d.area.w > 0.0 => self.rows_top(d.area),
            _ => return,
        };
        let scroll = self.scroll;
        // Drawn Y per node before the reorder — old slot plus whatever slide is
        // still owed, so a swap mid-slide carries on from where the row is.
        let mut drawn_y = std::collections::HashMap::with_capacity(self.rows.len());
        for (i, r) in self.rows.iter().enumerate() {
            let slot = top + i as f32 * theme::NAV_ROW_H - scroll;
            drawn_y.insert(r.node, slot + self.slides.offset(i));
        }

        let target_node = self.rows[target_i].node;

        // Split into kept rows and the carried block (carried roots and their
        // landmark descendants), remembering each carried row's root so its
        // depth can be rebased onto the new base.
        let mut kept: Vec<Row> = Vec::new();
        let mut block: Vec<Row> = Vec::new();
        let mut block_root_depth: Vec<u16> = Vec::new();
        let mut i = 0;
        while i < self.rows.len() {
            let r = self.rows[i].clone();
            if carried.contains(&r.node) {
                let root_depth = r.depth;
                block.push(r);
                block_root_depth.push(root_depth);
                i += 1;
                // Its subtree in the cache follows at a greater depth.
                while i < self.rows.len() && self.rows[i].depth > root_depth {
                    block.push(self.rows[i].clone());
                    block_root_depth.push(root_depth);
                    i += 1;
                }
            } else {
                kept.push(r);
                i += 1;
            }
        }
        if block.is_empty() {
            return;
        }

        // Where in `kept` the block goes, and the base depth for its roots.
        let (seam, base_depth) = {
            let kt = kept.iter().position(|r| r.node == target_node);
            let Some(kt) = kt else {
                return;
            };
            // The target's non-carried subtree, counted in `kept` rows after it.
            let kd = kept[kt].depth;
            let mut subtree = 0;
            for r in &kept[kt + 1..] {
                if r.depth > kd {
                    subtree += 1;
                } else {
                    break;
                }
            }
            match zone {
                DropZone::Before => (kt, kd),
                DropZone::After => (kt + 1 + subtree, kd),
                DropZone::Nest => (kt + 1 + subtree, kd + 1),
            }
        };
        // Rebase the block's depths onto `base_depth`, preserving the relative
        // shape of each carried subtree.
        for (r, &root) in block.iter_mut().zip(&block_root_depth) {
            r.depth = base_depth + r.depth.saturating_sub(root);
        }

        // Assemble the new cache and the per-row slide offsets.
        let mut new_rows = Vec::with_capacity(self.rows.len());
        let mut from = vec![0.0_f32; self.rows.len()];
        let place = |rows: &mut Vec<Row>, from: &mut [f32], src: &[Row]| {
            for r in src {
                let j = rows.len();
                rows.push(r.clone());
                let slot = top + j as f32 * theme::NAV_ROW_H - scroll;
                from[j] = drawn_y.get(&r.node).copied().unwrap_or(slot) - slot;
            }
        };
        place(&mut new_rows, &mut from, &kept[..seam]);
        let block_start = new_rows.len();
        place(&mut new_rows, &mut from, &block);
        place(&mut new_rows, &mut from, &kept[seam..]);

        // The carried rows are drawn at the pointer, not their slot, so their
        // slide entry is unused until the release settles it. Zero it so a
        // mid-drag relocation never eases a row the eye is already tracking.
        for j in block_start..new_rows.len() {
            from[j] = 0.0;
        }
        self.rows = new_rows;
        self.slides.relocate(from, now);
        if let Some(d) = self.drag.as_mut() {
            d.index = self
                .rows
                .iter()
                .position(|r| r.node == d.grab)
                .unwrap_or(d.index);
        }
    }

    /// On release, ease the carried rows from the pointer into their slots.
    /// Neighbours keep whatever motion they still owe, carried-on from where
    /// they are.
    fn settle_carried(&mut self, d: &RowDrag, now: Instant) {
        if self.rows.is_empty() {
            return;
        }
        let top = self.rows_top(d.area);
        let scroll = self.scroll;
        // After its last relocate the carried block is contiguous: every
        // carried root sits beside the next, each with its subtree. Find the
        // spans, then the block's overall extent.
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        while i < self.rows.len() {
            if d.carried.contains(&self.rows[i].node) {
                let root_depth = self.rows[i].depth;
                let start = i;
                i += 1;
                while i < self.rows.len() && self.rows[i].depth > root_depth {
                    i += 1;
                }
                ranges.push((start, i));
            } else {
                i += 1;
            }
        }
        if ranges.is_empty() {
            return;
        }
        let first_start = ranges[0].0;
        let last_end = ranges.last().map(|&(_, e)| e).unwrap_or(first_start);
        // The grab row's top follows the pointer; the block stacks above and
        // below it the way it is laid out in the cache.
        let grab_abs = self
            .rows
            .iter()
            .position(|r| r.node == d.grab)
            .unwrap_or(first_start);
        let grab_offset = grab_abs.saturating_sub(first_start) as f32;
        let block_top = d.y - d.grab_dy - grab_offset * theme::NAV_ROW_H;

        let mut from = vec![0.0_f32; self.rows.len()];
        for j in 0..self.rows.len() {
            // Neighbours carry on from where they are; carried rows are
            // overwritten below.
            from[j] = self.slides.offset(j);
        }
        for j in first_start..last_end {
            let slot = top + j as f32 * theme::NAV_ROW_H - scroll;
            let drawn = block_top + (j - first_start) as f32 * theme::NAV_ROW_H;
            from[j] = drawn - slot;
        }
        self.slides.relocate(from, now);
    }

    pub fn clear_hover(&mut self) -> bool {
        self.help_aim = None;
        let restored_parent = self.restore_help_parent();
        let socials_cleared = self
            .socials
            .as_ref()
            .is_some_and(|surface| surface.borrow_mut().navigation_mouse_move(-1., -1.));
        let subview_cleared = self.rail.clear_hover()
            | self.bots.clear_hover()
            | self.chats.clear_hover()
            | self.artifacts.clear_hover()
            | self.home_nav.clear_hover()
            | socials_cleared;
        let had = subview_cleared
            || restored_parent
            || self.hover.is_some()
            || self.rail_hover.is_some()
            || self.actions_hover
            || self.new_hover
            || self.code_filter_hover
            || self.code_new_hover
            || self.bots_more_hover
            || self.footer_hover.is_some()
            || self.cta_hover
            || self.empty_secondary_hover.is_some()
            || self.subscribe_hover
            || self.scrollbar_hover;
        self.hover = None;
        self.rail_hover = None;
        self.actions_hover = false;
        self.new_hover = false;
        self.code_filter_hover = false;
        self.code_new_hover = false;
        self.bots_more_hover = false;
        self.footer_hover = None;
        self.cta_hover = false;
        self.empty_secondary_hover = None;
        self.subscribe_hover = false;
        self.scrollbar_hover = false;
        if let Some(p) = self.popover.as_mut() {
            p.hover = None;
        }
        had
    }

    pub fn scroll_by(&mut self, area: Rect, dy: f32) {
        if self.showing_socials() {
            if let Some(surface) = &self.socials {
                surface.borrow_mut().navigation_scroll(
                    &winit::event::MouseScrollDelta::PixelDelta(winit::dpi::PhysicalPosition::new(
                        0., dy as f64,
                    )),
                );
            }
            return;
        }
        // The rail keeps its own offset: a workspace with forty lists scrolls,
        // and the library's scroll is a different position over a different
        // list — sharing one number would make switching modes jump.
        if self.mode == NavigatorMode::Tasks {
            let top = self.rows_top(area);
            self.rail.scroll_by(self.above_footer(area), top, dy);
            return;
        }
        if self.mode == NavigatorMode::Artifacts {
            let top = self.rows_top(area);
            self.artifacts.scroll_by(self.above_footer(area), top, dy);
            return;
        }
        if self.mode == NavigatorMode::Chats {
            let top = self.rows_top(area);
            self.chats.scroll_by(self.above_footer(area), top, dy);
            return;
        }
        if self.mode == NavigatorMode::Bots {
            self.bots.scroll_by(dy);
            return;
        }
        self.scroll -= dy;
        self.clamp_scroll(area);
    }

    /// Hold the scroll inside what there is to scroll. Its own function because
    /// the wheel and the keyboard both need it and they must not disagree about
    /// where the bottom is.
    fn clamp_scroll(&mut self, area: Rect) {
        let content = self.rows.len() as f32 * theme::NAV_ROW_H;
        // The band the rows actually have, which shrinks as the header grows.
        // Same source as `row_rects`, so the two cannot disagree about where
        // the list starts.
        let band = (self.rows_bottom(area) - self.rows_top(area)).max(0.0);
        let max = (content - band).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max);
    }

    /// Geometry over only the rows band: header and pinned footer are
    /// navigation chrome, not scrollable content.
    fn scrollbar_geom(&self, area: Rect) -> Option<koru_ui::scrollbar::ScrollbarGeom> {
        if self.showing_socials() {
            return None;
        }
        let top = self.rows_top(area);
        let bottom = self.rows_bottom(area);
        let band = Rect::new(area.x, top, area.w, (bottom - top).max(0.0));
        let content = self.rows.len() as f32 * theme::NAV_ROW_H;
        koru_ui::scrollbar::ScrollbarGeom::for_content(band, content, self.scroll)
    }

    pub fn cursor_icon(&self) -> CursorIcon {
        if self.bots.drag_armed() {
            return CursorIcon::Grabbing;
        }
        if self.scroll_drag.is_some() || self.scrollbar_hover {
            return CursorIcon::NsResize;
        }
        // The grab hand is a *press-and-hold* affordance, not a hover one. A
        // document row shows the ordinary cursor until the pointer has been
        // held on it past `DRAG_HOLD_MS`, and only then becomes a grab — so an
        // ordinary click reads as a click rather than as draggable furniture.
        if let Some(d) = self.drag.as_ref() {
            if d.armed {
                return CursorIcon::Grabbing;
            }
            if self.held_past_threshold() {
                return CursorIcon::Grab;
            }
            // Latent but under the hold: the ordinary cursor.
            return koru_ui::cursor::IDLE;
        }
        // A document row shows the ordinary cursor either way — the grab hand
        // is a press-and-hold affordance, not a hover one — so this arm and
        // the one below now agree. It is kept separate because *why* they
        // agree differs, and the grab is a real cursor change one hold away.
        let over_document = self
            .hover
            .and_then(|i| self.rows.get(i))
            .is_some_and(|r| r.kind == Kind::Document);
        if over_document {
            return koru_ui::cursor::IDLE;
        }
        // Koru does not use the hand cursor (`docs/features/design/DESIGN.md`), so a pressable
        // row and an inert one look the same to the pointer. The hit test
        // still has to be right — the row's own hover background is what says
        // it can be pressed.
        if self.hover.is_some()
            || self.actions_hover
            || self.new_hover
            || self.code_filter_hover
            || self.code_new_hover
            || self.bots_more_hover
            || self.cta_hover
            || self.empty_secondary_hover.is_some()
            || self.subscribe_hover
            || self.footer_hover.is_some()
            || self.rail.pressable()
            || self.popover.as_ref().is_some_and(|p| p.hover.is_some())
        {
            koru_ui::cursor::PRESS
        } else {
            koru_ui::cursor::IDLE
        }
    }

    /// Whether a latent press has been held long enough to reveal the grab hand.
    fn held_past_threshold(&self) -> bool {
        match self.drag.as_ref() {
            Some(d) if !d.armed => {
                Instant::now().duration_since(d.pressed_at).as_secs_f32() >= DRAG_HOLD_MS / 1000.0
            }
            _ => false,
        }
    }

    /// Whether the empty state's sentence offers Koru Cloud, and so carries
    /// the Subscribe button under its own: a profile with no workspace yet
    /// that is waiting on another device to bring them.
    fn empty_state_offers_cloud(&self) -> bool {
        // No Koru Cloud pointer in a build that hides it (koru-features).
        koru_features::cloud_sync()
            && !matches!(
                self.mode,
                NavigatorMode::Tasks
                    | NavigatorMode::Chats
                    | NavigatorMode::Code
                    | NavigatorMode::Artifacts
                    | NavigatorMode::Bots
            )
            && self.current.is_none()
            && self
                .current_profile
                .is_some_and(|id| self.receiving_profiles.contains(&id))
    }

    /// Copy and action for a library with no rows. A local Welcome document is
    /// deliberately not a workspace: until Store has one, every content action
    /// must lead through workspace creation rather than promise a destination
    /// that does not exist.
    fn empty_state(&self) -> (&'static str, &'static str, Outcome) {
        if self.workspace_waiting.is_some() {
            return ("", "", Outcome::Consumed);
        }
        if self.mode == NavigatorMode::Code {
            return ("No projects yet", "Open project", Outcome::NewAgentProject);
        }
        if matches!(
            self.mode,
            NavigatorMode::Home
                | NavigatorMode::Tasks
                | NavigatorMode::Chats
                | NavigatorMode::Socials
                | NavigatorMode::Artifacts
        ) {
            return (
                "No sessions yet. Start one from the + menu.",
                "",
                Outcome::Consumed,
            );
        }
        if self.current.is_none() {
            return (
                if self
                    .current_profile
                    .is_some_and(|id| self.receiving_profiles.contains(&id))
                {
                    if koru_features::cloud_sync() {
                        "Your workspaces will appear when a device that has them comes online. You can also create a workspace, or subscribe to Koru Cloud to keep your files securely in the cloud."
                    } else {
                        "Your workspaces will appear when a device that has them comes online. You can also create a workspace."
                    }
                } else {
                    "There isn't a workspace here yet. Create one to start adding content."
                },
                "Create workspace",
                Outcome::NewWorkspace,
            );
        }
        match self.mode {
            NavigatorMode::Library => (
                if self
                    .current_profile
                    .is_some_and(|id| self.receiving_profiles.contains(&id))
                {
                    "Synced documents will appear here as they arrive. You can also create a document."
                } else {
                    "Nothing here yet. Documents you make appear in this column."
                },
                "Create document",
                Outcome::NewDocument,
            ),
            NavigatorMode::Canvases => canvases::empty_state(),
            // Never reached with a workspace: the roster draws its own empty
            // sentence, and with none the column says Create workspace above.
            NavigatorMode::Home
            | NavigatorMode::Tasks
            | NavigatorMode::Chats
            | NavigatorMode::Code
            | NavigatorMode::Socials
            | NavigatorMode::Artifacts
            | NavigatorMode::Bots => ("", "", Outcome::Consumed),
        }
    }

    /// The column at rest: its heading and the current mode's rows. The
    /// popover over it is drawn by `draw_popover`, which is where the
    /// person's picture goes.
    pub fn draw(&mut self, scene: &mut Scene, root: Affine, engine: &mut TextEngine, area: Rect) {
        let p = theme::p();
        scene::fill(
            scene,
            root,
            if self.floating {
                p.panel_bg
            } else {
                pane_fill()
            },
            &scene::rect(area.x, area.y, area.w, area.h),
        );
        // Hairline down the inside edge, separating the column from the view
        // — from under the lane, which is the header's ground and has no
        // seam in it (the review's artboard); the card's corner meets it there.
        let lane_h = self.lane_height().min(area.h);
        if !self.floating {
            scene::fill(
                scene,
                root,
                p.panel_border,
                &scene::rect(
                    area.x + area.w - 0.5,
                    area.y + lane_h - 0.5,
                    0.5,
                    (area.h - lane_h + 0.5).max(0.0),
                ),
            );
        }

        // The explore shell is one section structure for every tab: the
        // lane, the heading band, and the nodes band. Only the nodes band's
        // contents change between tabs; the pinned footer rows answer to the
        // shell, not to the nodes band they sit below. The apps are in the
        // rail beside the pane (`draw_apps_rail`).
        {
            // **The lane.** The window's own band at the top of the pane —
            // the mark, Search and the toggle — is window chrome, drawn and
            // hit-tested by the container over this band
            // (`MainView::draw_lane`); the column only keeps its room.
            let _section = koru_draw::inspect::scope(
                "KoruLane",
                "container",
                root,
                scene::rect(area.x, area.y, area.w.max(0.0), self.lane_height()),
                |r| {
                    r.property("drawn by", "MainView::draw_lane", "window chrome");
                },
            );
        }
        // The gap between the shell's sections is the stack's geometry, not
        // a margin any one section owns — named, so the spacing between the
        // rows is itself inspectable instead of an anonymous constant in
        // `rows_top`.
        if area.w > 0.0 {
            let _gap = koru_draw::inspect::scope(
                "Gap",
                "part",
                root,
                scene::rect(area.x, area.y + self.lane_height(), area.w, HEADER_PAD),
                |r| {
                    r.property("height", HEADER_PAD, "the rail's pad");
                    r.property("separates", "KoruLane / ExploreTabs", "shell stack");
                },
            );
        }
        if !self.showing_bots_rail(area) && !self.roster_owns_heading() {
            {
                let band = self.heading_band(area);
                let _section = koru_draw::inspect::scope(
                    "ExploreTabs",
                    "container",
                    root,
                    scene::rect(band.x, band.y, band.w, band.h),
                    |_| {},
                );
                self.paint_heading_elements(scene, root, engine, area);
            }
            self.draw_quick_filter(scene, root, engine, area);
            if area.w > 0.0 {
                let top = self.rows_top(area);
                let _gap = koru_draw::inspect::scope(
                    "Gap",
                    "part",
                    root,
                    scene::rect(area.x, top - theme::NAV_PAD, area.w, theme::NAV_PAD),
                    |r| {
                        r.property("height", theme::NAV_PAD, "shell section gap");
                        r.property("separates", "ExploreTabs / ExploreNodes", "shell stack");
                    },
                );
            }
        }

        self.draw_nodes(scene, root, engine, area, p);
        // In every mode that lists them (`footer_rows`): the same list the
        // hit test and the published tree read, so a row a screen reader can
        // press is a row a person can see and click.
        if !self.footer_rects(area).is_empty() {
            self.draw_footer_rows(scene, root, engine, area, p);
        }
    }

    /// The nodes band — the one section of the shell that changes between
    /// tabs: the library rows for Documents and Files, the rail for Tasks,
    /// the results column for Artifacts, or the mode's empty state. A mode's
    /// own surface is handed the column above the pinned rows
    /// ([`above_footer`](Self::above_footer)).
    fn draw_nodes(
        &mut self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        area: Rect,
        p: &theme::Palette,
    ) {
        let top = self.rows_top(area);
        let band = self.above_footer(area);
        let _section = koru_draw::inspect::scope(
            "ExploreNodes",
            "container",
            root,
            scene::rect(
                area.x,
                top,
                area.w.max(0.0),
                (self.rows_bottom(area) - top).max(0.0),
            ),
            |record| {
                record.property(
                    "mode",
                    format!("{:?}", self.mode),
                    "NavigatorMode; only this section's contents change between tabs",
                );
            },
        );

        // The tasks mode's whole content. It comes before the empty-state
        // branch below on purpose: the rail has no rows in `self.rows` and
        // never will, so falling through would draw "Nothing here yet" over it.
        let inner = self.content_area(area);
        if self.mode == NavigatorMode::Tasks {
            self.clear_empty_targets();
            self.rail.draw(scene, root, engine, band, top);
            return;
        }
        // Home's nav, for the rail's reason: its rows are never in `self.rows`.
        if self.mode == NavigatorMode::Home {
            self.clear_empty_targets();
            self.home_nav.draw(scene, root, engine, band, top);
            return;
        }
        // The artifacts mode's whole content, before the empty-state branch
        // for the rail's reason: its rows are never in `self.rows`, so
        // falling through would draw "Nothing here yet" over a column full
        // of results.
        if self.mode == NavigatorMode::Artifacts {
            self.clear_empty_targets();
            self.artifacts.set_lang(crate::format::lang());
            self.artifacts.draw(scene, root, engine, band, top);
            return;
        }
        // The Chats view's whole content, before the empty-state branch for
        // the same reason: its rows are never in `self.rows`.
        if self.mode == NavigatorMode::Chats {
            self.clear_empty_targets();
            self.chats.set_lang(crate::format::lang());
            self.chats.draw(scene, root, engine, band, top);
            return;
        }

        // The roster's whole content, for the Chats view's reason — while
        // there is a workspace it is about. With none, the empty-state branch
        // below offers Create workspace, as every other view does.
        if self.mode == NavigatorMode::Bots && self.current.is_some() {
            self.clear_empty_targets();
            self.bots.set_lang(crate::format::lang());
            self.bots.draw(scene, root, engine, band, top);
            return;
        }

        if self.showing_socials() {
            self.clear_empty_targets();
            if let Some(surface) = &self.socials {
                let band = Rect::new(inner.x, top, inner.w, (inner.y + inner.h - top).max(0.));
                surface.borrow_mut().navigation_draw(scene, root, band);
            }
            return;
        }

        if self.rows.is_empty() {
            if self.quick.is_some() {
                self.clear_empty_targets();
                return;
            }
            let lead = leading_x(0.0);
            let x = inner.x + lead;
            let max_w = (inner.w - lead * 2.0).max(1.0);
            if let Some(waiting) = &self.workspace_waiting {
                let hint = engine.simple_layout_wrapped(waiting, theme::role::meta(), max_w);
                self.clear_empty_targets();
                scene::draw_layout(scene, root, &hint, x, top, Some(p.text_dim));
                return;
            }
            self.draw_unified_empty_state(scene, root, engine, inner, top, self.rows_bottom(area));
            return;
        }
        self.clear_empty_targets();

        // The rows get their own clip. A row straddling `top` should be *cut* at
        // the header rather than dropped by the cull, or the list would appear
        // to jump a whole row as it scrolled under it. The floor is
        // `rows_bottom`, not the pane: without that cut, a straddling row paints
        // into the pinned Trash band (which has no idle fill to cover it).
        let bottom = self.rows_bottom(area);
        scene.push_clip_layer(
            vello::peniko::Fill::NonZero,
            root,
            &scene::rect(area.x, top, area.w, (bottom - top).max(0.0)),
        );
        let armed = self.drag_armed();
        for (i, r) in self.row_rects(area) {
            let Some(row) = self.rows.get(i).cloned() else {
                continue;
            };
            // The carried rows are lifted and drawn separately; a second copy in
            // their slots would show the drag and the drop at once.
            if armed
                && self
                    .drag
                    .as_ref()
                    .is_some_and(|d| d.carried.contains(&row.node))
            {
                continue;
            }
            // How far this row is being drawn off its slot by the slide.
            let oy = self.slides.offset(i);
            let r = Rect::new(r.x, r.y + oy, r.w, r.h);
            let treatment = self.row_treatment(&row, i);
            let _row_scope = koru_draw::inspect::scope(
                "ExploreRow",
                "container",
                root,
                scene::rect(r.x, r.y, r.w, r.h),
                |record| {
                    record.property("treatment", format!("{treatment:?}"), "row state");
                },
            );
            let chip = row_chip(r);
            match treatment {
                // An Agents drag resting on this group: the accent target
                // treatment the Trash row uses, because it means the same
                // thing — let go and it goes in.
                RowTreatment::DropTarget => {
                    scene::fill(scene, root, p.accent.multiply_alpha(0.14), &chip);
                    scene::stroke(scene, root, p.accent, theme::BORDER_W, &chip);
                }
                // The heading is furniture: no hover fill, no card — its `+`
                // is the only live part, drawn by `draw_row_body`.
                RowTreatment::Idle => {}
                RowTreatment::Card => draw_chosen_row(scene, root, r, p),
                RowTreatment::Hover => scene::fill(scene, root, p.hover_tint, &chip),
            }
            // **An outline, not a fill.** Where the keyboard is and what is
            // open are two different things, and while you are walking the tree
            // both are usually on screen at once — a second filled row would
            // read as two documents open. A ring says "here, not yet chosen",
            // which is exactly what moving through a tree means.
            //
            // **In the border colour, not `caret`.** It used to be near-black,
            // and since a press sets the focus before the release opens the
            // document, every click flashed a black rectangle for as long as the
            // button was down. The same grey the open row's card uses says the
            // same thing without the bang: outlined is *here*, outlined and
            // filled is *open*.
            if self.focus == Some(row.node) && treatment != RowTreatment::Card {
                scene::stroke(
                    scene,
                    root,
                    p.panel_border,
                    theme::BORDER_W,
                    &row_chip(Rect::new(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0)),
                );
            }
            // Full-strength on a card, dim off one. A picked row drawn as a
            // white sheet with dim text on it would read as half-disabled,
            // which is the opposite of what choosing it meant.
            self.draw_row_body(
                scene,
                root,
                engine,
                &row,
                r,
                p,
                treatment == RowTreatment::Card,
                self.hover == Some(i),
            );
        }

        // The carried block is lifted out of the flow and follows the pointer.
        // It is drawn last, over its neighbours, the way a carried tab is.
        if armed {
            self.draw_carried(scene, root, engine, area, top, p);
        }
        scene.pop_layer();

        if let Some(g) = self.scrollbar_geom(area) {
            koru_ui::scrollbar::draw(
                scene,
                root,
                g,
                self.scroll_drag.is_some() || self.scrollbar_hover,
            );
        }
    }

    pub(super) fn clear_empty_targets(&mut self) {
        self.empty_cta = None;
        self.empty_subscribe = None;
        self.empty_secondary.clear();
        self.empty_secondary_hover = None;
    }

    fn centered_empty_y(
        state: &koru_ui::SidebarEmptyState<'_>,
        engine: &mut TextEngine,
        x: f32,
        width: f32,
        top: f32,
        bottom: f32,
        extra_h: f32,
    ) -> f32 {
        let measured = state.measure(engine, x, 0.0, width);
        let content_h =
            (measured.bounds.h - koru_ui::empty_state::PAD_TOP - koru_ui::empty_state::PAD_BOTTOM)
                .max(0.0)
                + extra_h;
        (top + ((bottom - top) - content_h) * 0.5 - koru_ui::empty_state::PAD_TOP).max(top)
    }

    /// Unified Option B (Borderless Centered) empty state shared across
    /// Library (*Personal*), Projects (*Code*), Canvases, and no-workspace
    /// states (`koru-ux.pen` → *Sidebar Empty States*), centered vertically
    /// inside the pane below its heading.
    fn draw_unified_empty_state(
        &mut self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        inner: Rect,
        top: f32,
        bottom: f32,
    ) {
        let lang = crate::format::lang();
        let hover = koru_ui::EmptyStateHover {
            action_hovered: self.cta_hover,
            action_focused: false,
            secondary_hovered: self.empty_secondary_hover,
        };
        let receiving = self
            .current_profile
            .is_some_and(|id| self.receiving_profiles.contains(&id));

        if self.mode == NavigatorMode::Code {
            let state = koru_ui::SidebarEmptyState::new(
                icons::FOLDER,
                koru_i18n::t(lang, koru_i18n::Key::TerminalNoProjects),
                koru_i18n::t(lang, koru_i18n::Key::SidebarEmptyProjectsBody),
            )
            .with_action(koru_i18n::t(lang, koru_i18n::Key::SidebarEmptyOpenProject));
            let draw_y = Self::centered_empty_y(&state, engine, inner.x, inner.w, top, bottom, 0.0);
            let layout = state.draw(scene, root, engine, inner.x, draw_y, inner.w, hover);
            self.empty_cta = layout.action;
            self.empty_secondary.clear();
            self.empty_subscribe = None;
            return;
        }

        if self.current.is_none() {
            let (hint_text, cta_label, _) = self.empty_state();
            let state =
                koru_ui::SidebarEmptyState::new(icons::STACK, "", hint_text).with_action(cta_label);
            let extra_h = if self.empty_state_offers_cloud() {
                SUBSCRIBE_GAP + CTA_H
            } else {
                0.0
            };
            let draw_y =
                Self::centered_empty_y(&state, engine, inner.x, inner.w, top, bottom, extra_h);
            let layout = state.draw(scene, root, engine, inner.x, draw_y, inner.w, hover);
            self.empty_cta = layout.action;
            self.empty_secondary.clear();
            let max_w = (inner.w - koru_ui::empty_state::PAD_X * 2.0).max(40.0);
            self.empty_subscribe = self.empty_state_offers_cloud().then(|| {
                let label = koru_i18n::t(lang, koru_i18n::Key::CloudSubscribe);
                let btn_w = koru_ui::button::button_width(engine, label).min(max_w);
                let cta_bottom = layout
                    .action
                    .map_or(layout.bounds.y + layout.bounds.h, |cta| cta.y + cta.h);
                let rect = Rect::new(
                    inner.x + (inner.w - btn_w) * 0.5,
                    cta_bottom + SUBSCRIBE_GAP,
                    btn_w,
                    CTA_H,
                );
                koru_ui::button::draw_button(
                    scene,
                    root,
                    engine,
                    rect,
                    label,
                    koru_ui::button::ButtonRole::Primary,
                    self.subscribe_hover,
                    false,
                );
                rect
            });
            return;
        }

        if self.mode == NavigatorMode::Library {
            let title = koru_i18n::t(lang, koru_i18n::Key::SidebarEmptyLibraryTitle);
            let body = if receiving {
                self.empty_state().0
            } else {
                koru_i18n::t(lang, koru_i18n::Key::SidebarEmptyLibraryBody)
            };
            let state = koru_ui::SidebarEmptyState::new(icons::DOCUMENT, title, body)
                .with_action(koru_i18n::t(lang, koru_i18n::Key::LibraryAdd));
            let draw_y = Self::centered_empty_y(&state, engine, inner.x, inner.w, top, bottom, 0.0);
            let layout = state.draw(scene, root, engine, inner.x, draw_y, inner.w, hover);
            self.empty_cta = layout.action;
            self.empty_secondary.clear();
            self.empty_subscribe = None;
            return;
        }

        let (hint_text, cta_label, _) = self.empty_state();
        let mut state = koru_ui::SidebarEmptyState::new(icons::DOCUMENT, "", hint_text);
        if !cta_label.is_empty() {
            state = state.with_action(cta_label);
        }
        let draw_y = Self::centered_empty_y(&state, engine, inner.x, inner.w, top, bottom, 0.0);
        let layout = state.draw(scene, root, engine, inner.x, draw_y, inner.w, hover);
        self.empty_cta = layout.action;
        self.empty_secondary.clear();
        self.empty_subscribe = None;
    }

    /// The pinned Trash row at the foot of the column.
    ///
    /// Dimmed and inert when the bin is empty, and then it shows no count at
    /// all: a `0` beside a row is a number somebody has to read before deciding
    /// it means nothing.
    /// The rows pinned to the floor of the column.
    ///
    /// **Ordinary nav rows, not a panel.** No separator and no band: they use
    /// the same hover fill and the same icon lane as a document row, because
    /// they are the same kind of thing — somewhere in this column you can go.
    fn draw_footer_rows(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        area: Rect,
        p: &theme::Palette,
    ) {
        let band_top = self.rows_bottom(area);
        let _footer = koru_draw::inspect::scope(
            "ExploreFooter",
            "container",
            root,
            scene::rect(
                area.x,
                band_top,
                area.w.max(0.0),
                (area.y + area.h - band_top).max(0.0),
            ),
            |_| {},
        );
        let dropping = self.trash_is_drop_target(area);
        for (row, r) in self.footer_rects(area) {
            let _row_scope = koru_draw::inspect::scope(
                "ExploreRow",
                "container",
                root,
                scene::rect(r.x, r.y, r.w, r.h),
                |record| {
                    record.property("row", format!("{row:?}"), "FooterRow");
                    record.property("active", self.footer_active == Some(row), "view state");
                },
            );
            let (glyph, label) = self.footer_parts(row);
            let label = if dropping && row == FooterRow::Trash {
                trash_drop_label(self.carried_item_count())
            } else {
                label.to_owned()
            };
            // A drag resting here reads as a target rather than as a hover:
            // the accent says "let go and it goes in", which a grey tint does
            // not, and the two states are never both true.
            if dropping && row == FooterRow::Trash {
                let chip = row_chip(r);
                scene::fill(scene, root, p.accent.multiply_alpha(0.14), &chip);
                scene::stroke(scene, root, p.accent, theme::BORDER_W, &chip);
            } else if self.footer_active == Some(row) {
                // The same grey the open document wears, because it means the
                // same thing: this is what you are looking at.
                draw_chosen_row(scene, root, r, p);
            } else if self.footer_hover == Some(row) {
                // The library rows' own fill, inset the same 4px, so a pinned
                // row highlights exactly like the ones above it.
                scene::fill(scene, root, p.hover_tint, &row_chip(r));
            }
            let fg = if dropping && row == FooterRow::Trash {
                p.accent
            } else {
                p.text
            };
            // The mode's own lane: a pinned row reserves no caret lane, as no
            // row above it does any more, so the footer cannot drift a lane
            // right of the list it is pinned under.
            let icon_x = icon_lane(r.x, 0, false);
            draw_icon(
                scene,
                root,
                engine,
                glyph,
                Rect::new(icon_x, r.y, 18.0, r.h),
                fg,
            );
            let text = engine.simple_layout(&label, theme::role::ui());
            scene::draw_layout_first_line(
                scene,
                root,
                &text,
                icon_x + 22.0,
                r.y + (r.h - scene::first_line_height(&text)) * 0.5,
                Some(fg),
            );
        }
    }

    /// What row `i` is wearing. See [`RowTreatment`].
    ///
    /// **Order is the whole content of this function.** A drop target outranks
    /// everything, because it is about the gesture in flight rather than about
    /// the row; a chosen row outranks a hovered one, because the pointer merely
    /// being somewhere must never overwrite what you picked.
    pub(crate) fn row_treatment(&self, row: &Row, i: usize) -> RowTreatment {
        if self.agents_drop_target_row() == Some(row.node) {
            return RowTreatment::DropTarget;
        }
        // Files have one selection: the explicit picked set. A search/reveal
        // must not leave the active-tab marker painting a second, untoggleable
        // selection after the person picks another file. Documents still show
        // which tab is open as well as the rows selected for a batch gesture.
        if self.selection.contains(&row.node)
            || (row.kind != Kind::File && self.selected == Some(row.node))
        {
            return RowTreatment::Card;
        }
        if self.hover == Some(i) {
            return RowTreatment::Hover;
        }
        RowTreatment::Idle
    }

    /// A row's caret, icon and label — everything after the fills and the focus
    /// ring. Shared by the main pass and the lifted carried block so the two
    /// cannot drift apart in what a row looks like.
    fn draw_row_body(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        row: &Row,
        r: Rect,
        p: &theme::Palette,
        emphasised: bool,
        hovered: bool,
    ) {
        let parts = self.row_parts(row, r);
        let appearance = self.document_appearance(row);
        let icon_color = appearance
            .and_then(|a| a.color.as_deref())
            .and_then(theme::accent_tone)
            .map_or(p.text_dim, |tone| tone.swatch);
        if let Some(priority) = appearance.and_then(|a| a.priority) {
            let color = theme::accent_tone(koru_editor::chips::priority_accent(priority))
                .map_or(p.text_dim, |tone| tone.swatch);
            draw_icon(scene, root, engine, icons::FLAG, parts.priority, color);
        }
        // The chevron: always in its own lane where a row has one (Agents);
        // otherwise **in the icon's slot while the pointer is on the row**,
        // where it replaces the icon (the review's note, Notion's shape).
        let caret_in_slot = row.has_children && !self.reserves_caret_lane(row);
        if row.has_children && (hovered || !caret_in_slot) {
            let caret = parts.caret;
            let (cx, cy) = caret.centre();
            let turn = self.turn_of(row.node, row.expanded);
            let spun = root
                * Affine::translate((cx as f64, cy as f64))
                * Affine::rotate(turn as f64 * std::f64::consts::FRAC_PI_2)
                * Affine::translate((-(cx as f64), -(cy as f64)));
            draw_caret(scene, spun, engine, caret, p.text_dim);
        }
        let icon_x = parts.icon.x;
        let loading = self
            .code_loading
            .get(&row.node)
            .filter(|_| self.mode == NavigatorMode::Code);
        let text_x = if loading.is_some() {
            icon_x + koru_ui::PulsingDots::WIDTH + theme::Space::S2.px(theme::Profile::Desktop)
        } else {
            parts.label.x
        };
        // Bounded by the `…`'s reserved lane, so the label is the same width
        // hovered and idle and cannot shuffle as the pointer goes past.
        // **One signal, not two.** The open document used to be semibold as well
        // as full-strength, which earned its keep while "open" was a slightly
        // darker stripe. It is a card now — filled, outlined, lifted off the
        // column — and a weight change on top of that is a second answer to a
        // question already answered, and one that makes the row jump as the
        // selection moves.
        let label = engine.elided_layout(
            &row.label,
            theme::role::ui(),
            (parts.label.w + parts.label.x - text_x).max(0.0),
        );
        let label_metrics = label.lines().next().map(|line| *line.metrics());
        let line_h = label_metrics.map_or(0.0, |metrics| metrics.line_height);
        let label_y = r.y + (r.h - line_h) * 0.5;
        if caret_in_slot && hovered {
            // The chevron has the slot.
        } else if self.mode == NavigatorMode::Code {
            // A session wears its product's mark — the **same** projection the
            // tab draws (Q-E7 P6) — falling back to the terminal glyph only
            // when the profile resolves to no mark. A project group keeps the
            // folder glyph. `row.kind` is only the drag-machinery guard on
            // this projection — see `rebuild_agent_rows`.
            let slot = Rect::new(icon_x, r.y, PAGE_ICON_SLOT, r.h);
            if let Some(&start) = loading {
                koru_ui::PulsingDots::new(start).draw(
                    scene,
                    root,
                    slot,
                    Instant::now(),
                    p.text_dim,
                );
            } else if let Some(&state) = self.code_session_states.get(&row.node) {
                let icon_box = Rect::new(
                    slot.x + (slot.w - 14.0) * 0.5,
                    slot.y + (slot.h - 14.0) * 0.5,
                    14.0,
                    14.0,
                );
                if state == crate::code::worktree_view::WorktreeSessionState::Working
                    && self.agent_runs_working.contains(&row.node)
                {
                    let (cx, cy) = icon_box.centre();
                    let spun = root
                        * Affine::translate((cx as f64, cy as f64))
                        * Affine::rotate(self.runs_spin_angle(Instant::now()))
                        * Affine::translate((-(cx as f64), -(cy as f64)));
                    draw_icon(scene, spun, engine, icons::CIRCLE_NOTCH, icon_box, p.accent);
                } else {
                    crate::code::worktree_view::draw_session_state_icon(
                        scene, root, engine, state, icon_box,
                    );
                }
            } else if self.is_agent_session_row(row.node) {
                match self.agent_session_mark(row.node) {
                    Some(koru_draw::brand::ProfileMark::Glyph(glyph)) => {
                        draw_icon(scene, root, engine, glyph, slot, p.text_dim);
                    }
                    Some(koru_draw::brand::ProfileMark::Brand(brand)) => {
                        let side = theme::CAPTION_ICON;
                        scene::draw_brand_icon(
                            scene,
                            root,
                            Rect::new(icon_x + (PAGE_ICON_SLOT - side) * 0.5, r.y, side, r.h),
                            p.text_dim,
                            brand,
                        );
                    }
                    None => draw_icon(scene, root, engine, icons::TERMINAL, slot, p.text_dim),
                }
            } else if self.agent_schedule_ids.contains_key(&row.node) {
                draw_icon(
                    scene,
                    root,
                    engine,
                    if self.agent_schedules_paused.contains(&row.node) {
                        icons::PAUSE
                    } else {
                        icons::CLOCK_COUNTDOWN
                    },
                    slot,
                    p.text_dim,
                );
            } else if self.agent_schedule_metadata.contains(&row.node) {
                // Metadata is text under the schedule, not another object. An
                // empty icon lane preserves the tree's fixed pitch without
                // suggesting that it can be opened.
            } else if self.agent_schedule_run_ids.contains_key(&row.node) {
                draw_icon(scene, root, engine, icons::FOLDER, slot, p.text_dim);
            } else if self.code_worktree_rows.contains_key(&row.node) {
                let glyph = if self.code_worktree_home_rows.contains(&row.node) {
                    icons::HOUSE
                } else {
                    icons::GIT_BRANCH
                };
                let color = if self.code_worktree_unread.contains(&row.node) {
                    p.accent
                } else {
                    p.text_dim
                };
                draw_icon(scene, root, engine, glyph, slot, color);
            } else if self.agent_runs_working.contains(&row.node) {
                let (cx, cy) = slot.centre();
                let spun = root
                    * Affine::translate((cx as f64, cy as f64))
                    * Affine::rotate(self.runs_spin_angle(Instant::now()))
                    * Affine::translate((-(cx as f64), -(cy as f64)));
                draw_icon(scene, spun, engine, icons::CIRCLE_NOTCH, slot, p.text_dim);
            } else if self.code_worktree_needs_you.contains(&row.node) {
                draw_icon(scene, root, engine, icons::PAUSE, slot, p.notice_fg);
            } else if self.code_info_rows.contains(&row.node) {
                draw_icon(scene, root, engine, icons::WARNING, slot, p.notice_fg);
            } else if self.code_hidden_inactive_rows.contains_key(&row.node) {
                draw_icon(scene, root, engine, icons::EYE_SLASH, slot, p.placeholder);
            } else if self.agent_runs_paused.contains(&row.node) {
                // **A run that stopped and is waiting for a person does not
                // turn.** An interrupted run's process is gone after a
                // restart and it sits still until Resume is pressed; a ring
                // going round beside it said work was happening when none
                // was. A **pause** mark rather than a stop mark, because
                // Resume is exactly what the row offers and a stop sign
                // beside it would say two different things (ADR-376).
                //
                // Drawn from `root`, not from a spun affine: it is a still
                // glyph, and nothing here asks for another frame.
                draw_icon(scene, root, engine, icons::PAUSE, slot, p.text_dim);
            } else if let Some(project_id) = self.agent_project_at(row.node) {
                let glyph = if self.code_github_projects.contains(&project_id) {
                    icons::GITHUB
                } else if self.agent_project_has_git(project_id) {
                    icons::GIT_BRANCH
                } else {
                    icons::FOLDER
                };
                draw_icon(scene, root, engine, glyph, slot, p.text_dim);
            } else {
                draw_icon(scene, root, engine, icons::FOLDER, slot, p.text_dim);
            }
        } else if let Some(entry) = self.directory_row(row.node)
            && entry.kind != koru_api_client::directory_roots::DirectoryEntryKind::File
        {
            let glyph = match entry.kind {
                koru_api_client::directory_roots::DirectoryEntryKind::Link => icons::LINK,
                _ => icons::FOLDER,
            };
            let colour = theme::accent_tone(super::directory_tree::EXTERNAL_FOLDER_ACCENT)
                .map_or(p.text_dim, |tone| tone.swatch);
            draw_icon(
                scene,
                root,
                engine,
                glyph,
                Rect::new(icon_x, r.y, PAGE_ICON_SLOT, r.h),
                colour,
            );
        } else if row.kind == Kind::File {
            // A file held elsewhere shows the download glyph in place of its
            // type glyph, because that is what pressing it does. Keeping the
            // type icon and dimming it would say "disabled" — the opposite of
            // the truth, which is that this row is the one that wants a click.
            let (glyph, icon_colour) = match row.file_state {
                FileState::Remote => (icons::IMPORT, p.placeholder),
                FileState::Fetching => (icons::IMPORT, p.accent),
                FileState::Present => (
                    koru_ui::file_icon::FileIcon::new(row.mime.as_deref(), Some(&row.label))
                        .glyph(),
                    p.text_dim,
                ),
            };
            draw_icon(
                scene,
                root,
                engine,
                glyph,
                Rect::new(icon_x, r.y, PAGE_ICON_SLOT, r.h),
                icon_colour,
            );
        } else if let Some(icon) = &row.icon {
            let label_centre_y =
                label_metrics.map(|m| label_y + m.baseline - (m.ascent - m.descent) * 0.5);
            draw_page_emoji(scene, root, engine, icon, icon_x, r, label_centre_y);
        } else {
            // Every row under Canvases is a canvas; its row wears the glyph the
            // section's icon and the canvas's tab wear.
            // **A document that holds documents wears the stacked glyph**, so
            // a group reads as one before its chevron is found by hovering.
            // In the Library a canvas and a folder wear their own marks, so the
            // tree says what each row *is* before it is opened.
            let entry_kind = self.row_kinds.get(&row.node).copied();
            let glyph = if self.mode == NavigatorMode::Canvases || entry_kind == Some(KIND_CANVAS) {
                icons::CANVAS
            } else if entry_kind == Some(KIND_FOLDER) {
                icons::FOLDER
            } else if row.kind == Kind::Document && row.has_children {
                icons::FILES
            } else {
                icon_for(row.kind)
            };
            draw_icon(
                scene,
                root,
                engine,
                glyph,
                Rect::new(icon_x, r.y, PAGE_ICON_SLOT, r.h),
                icon_color,
            );
        }
        let needs_you_row = self.mode == NavigatorMode::Code
            && self.code_session_states.get(&row.node)
                == Some(&crate::code::worktree_view::WorktreeSessionState::NeedsYou);
        let label_colour = match row.file_state {
            // Placeholder, not disabled: the name is real and the bytes are not
            // here yet. `placeholder` is the token that means exactly that, and
            // this is its first use.
            FileState::Remote => p.placeholder,
            FileState::Fetching => p.accent,
            FileState::Present if emphasised || needs_you_row => p.text,
            FileState::Present => p.text_dim,
        };
        // While the quick filter is on: a row kept only for what is inside
        // it is dim, and a match wears its highlight.
        // A folder that is no longer where it was attached keeps its row (its
        // menu removes it) and reads as a placeholder, and so do Code's quiet
        // hidden-inactive disclosure rows.
        let label_colour = if self.quick_dim.contains(&row.node)
            || self
                .directory_row(row.node)
                .is_some_and(|entry| !entry.available)
            || (self.mode == NavigatorMode::Code
                && self.code_hidden_inactive_rows.contains_key(&row.node))
        {
            p.placeholder
        } else {
            label_colour
        };
        let quick = self.quick_spans(&row.label);
        if quick.is_empty() {
            scene::draw_layout_first_line(scene, root, &label, text_x, label_y, Some(label_colour));
        } else {
            koru_ui::highlighted_text::draw_highlighted_line(
                scene,
                root,
                engine,
                &row.label,
                quick,
                text_x,
                label_y,
                parts.label.w,
                theme::role::ui(),
                label_colour,
                p.text,
                p.highlights[0].1,
            );
        }
        // The note marker is **always** drawn on a row that has one, not
        // hover-only like the `…`: it says something true about the file, and
        // it is the way into the note. Dim like the type glyph — it is an
        // adornment, not the row's subject.
        if row.note.is_some() {
            draw_icon(scene, root, engine, icons::NOTE, parts.note, p.text_dim);
        }
        // On hover, like the editor's grip and `+`: a mark sitting permanently
        // beside every name reads as part of the name. It stays while its own
        // menu is open, or the button would vanish under the menu it opened.
        let has_menu = self.directory_row(row.node).is_none_or(|entry| {
            super::directory_tree::menu_for(entry, self.directory_tree.can_mutate, (0.0, 0.0))
                .is_some()
        });
        // In Code mode, project rows carry `…` (and `+` for Git projects) on
        // hover while worktree/session rows keep their trailing badges.
        if self.mode == NavigatorMode::Code {
            if self.agent_project_at(row.node).is_some() {
                if hovered || self.menu_row == Some(row.node) {
                    actions::draw_dots(scene, root, engine, parts.dots, false);
                    if parts.plus.w > 0.0 {
                        draw_icon(scene, root, engine, icons::PLUS, parts.plus, p.text_dim);
                    }
                }
            } else if let Some(provider_id) = self.code_session_providers.get(&row.node) {
                // Trailing 20×18 agent brand badge on session rows (Frame 5).
                let tile = Rect::new(
                    r.x + r.w - theme::NAV_PAD - 20.0,
                    r.y + (r.h - 18.0) * 0.5,
                    20.0,
                    18.0,
                );
                scene::fill(
                    scene,
                    root,
                    p.ground,
                    &scene::rrect(tile.x, tile.y, tile.w, tile.h, 4.0),
                );
                let mark_box = Rect::new(tile.x + 4.0, tile.y + 3.0, 12.0, 12.0);
                if provider_id == "terminal" {
                    draw_icon(scene, root, engine, icons::TERMINAL, mark_box, p.text_dim);
                } else {
                    crate::code::agent_picker::draw_agent_mark(
                        scene,
                        root,
                        engine,
                        provider_id,
                        mark_box,
                        p.text,
                    );
                }
            } else if self.code_hidden_inactive_rows.contains_key(&row.node) {
                let show =
                    koru_i18n::code::t(crate::format::lang(), koru_i18n::code::Key::ShowAction);
                let l = engine.simple_layout(show, theme::role::meta());
                scene::draw_layout(
                    scene,
                    root,
                    &l,
                    r.x + r.w - theme::NAV_PAD - l.width(),
                    scene::centre_y_in(&l, r),
                    Some(p.accent),
                );
            } else if let Some((needs_you, providers, ended_count)) =
                self.code_worktree_collapsed_badges.get(&row.node)
            {
                let mut rx = r.x + r.w - theme::NAV_PAD;
                if !row.expanded && !providers.is_empty() {
                    if providers.len() > 2 {
                        let extra = format!("+{}", providers.len() - 2);
                        let l = engine.simple_layout(&extra, theme::role::meta());
                        rx -= l.width() + 2.0;
                        scene::draw_layout(
                            scene,
                            root,
                            &l,
                            rx,
                            scene::centre_y_in(&l, r),
                            Some(p.text_dim),
                        );
                        rx -= 3.0;
                    }
                    for provider_id in providers.iter().take(2).rev() {
                        rx -= 20.0;
                        let tile = Rect::new(rx, r.y + (r.h - 18.0) * 0.5, 20.0, 18.0);
                        scene::fill(
                            scene,
                            root,
                            p.ground,
                            &scene::rrect(tile.x, tile.y, tile.w, tile.h, 4.0),
                        );
                        let mark_box = Rect::new(tile.x + 4.0, tile.y + 3.0, 12.0, 12.0);
                        if provider_id == "terminal" {
                            draw_icon(scene, root, engine, icons::TERMINAL, mark_box, p.text_dim);
                        } else {
                            crate::code::agent_picker::draw_agent_mark(
                                scene,
                                root,
                                engine,
                                provider_id,
                                mark_box,
                                p.text,
                            );
                        }
                        rx -= 2.0;
                    }
                    if *needs_you {
                        rx -= 8.0;
                        let dot = vello::kurbo::Circle::new(
                            (rx as f64 + 3.0, (r.y + r.h * 0.5) as f64),
                            3.0,
                        );
                        scene::fill(scene, root, p.notice_fg, &dot);
                    }
                } else if providers.is_empty() && *ended_count > 0 {
                    let ended_str = format!("{ended_count} ended");
                    let l = engine.simple_layout(&ended_str, theme::role::meta());
                    scene::draw_layout(
                        scene,
                        root,
                        &l,
                        rx - l.width(),
                        scene::centre_y_in(&l, r),
                        Some(p.text_dim),
                    );
                }
            }
        } else if has_menu && (hovered || self.menu_row == Some(row.node)) {
            actions::draw_dots(scene, root, engine, parts.dots, false);
            if parts.plus.w > 0.0 {
                draw_icon(scene, root, engine, icons::PLUS, parts.plus, p.text_dim);
            }
        }
    }

    /// The lifted carried selection: one representative row drawn at the
    /// pointer, over a fill that reads as "the thing being dragged".
    fn draw_carried(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        area: Rect,
        top: f32,
        p: &theme::Palette,
    ) {
        let Some(d) = self.drag.as_ref() else {
            return;
        };
        if d.carried.is_empty() {
            return;
        }
        // Over a pane the drop opens the document — the pane's slot marker or
        // split preview is speaking, and a lifted row promising a tree move
        // would be lying the whole way.
        if self.carried_hidden {
            return;
        }
        // A multi-selection has already collapsed to the representative row in
        // the cache. The generic range arithmetic remains useful for the plain
        // one-root case and for its release settle.
        let mut first_start = None;
        let mut grab_abs = 0;
        let mut end = 0;
        for (i, r) in self.rows.iter().enumerate() {
            if d.carried.contains(&r.node) {
                first_start.get_or_insert(i);
                end = i + 1;
                if r.node == d.grab {
                    grab_abs = i;
                }
            }
        }
        let Some(first_start) = first_start else {
            return;
        };
        // Extend `end` over any descendants trailing the final carried root.
        let root_depth = self.rows[first_start].depth;
        while end < self.rows.len() && self.rows[end].depth > root_depth {
            end += 1;
        }
        let grab_offset = grab_abs.saturating_sub(first_start) as f32;
        let block_top = d.y - d.grab_dy - grab_offset * theme::NAV_ROW_H;
        // Keep the block for the rows band even if the pointer has left it, so
        // a drag past the top or bottom does not paint over the header.
        let _ = top;
        let inner = self.content_area(area);
        for j in first_start..end {
            let mut row = self.rows[j].clone();
            if d.item_count > 1 {
                row.label = multi_drag_label(&row.label, d.item_count);
            }
            let ry = block_top + (j - first_start) as f32 * theme::NAV_ROW_H;
            let r = Rect::new(inner.x, ry, inner.w, theme::NAV_ROW_H);
            // Lifted, so it wears a card: the sheet colour, outlined. That is
            // what "off the column" looks like here, and a carried row is off
            // the column by definition.
            draw_lifted_row(scene, root, r, p);
            self.draw_row_body(scene, root, engine, &row, r, p, true, false);
        }
    }

    /// The floating panel and its rows.
    ///
    /// Drawn by its **own call**, after both columns, rather than from inside
    /// `draw`: a popover hangs over the active view, so where it lands in the
    /// frame is a z-order decision the container should be making out loud.
    pub fn draw_popover(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        area: Rect,
        viewport: (f32, f32),
        avatar: Option<&peniko::ImageBrush>,
    ) {
        if let Some(parent) = self.help_parent.as_ref() {
            self.draw_popover_state(scene, root, engine, area, viewport, avatar, parent);
        }
        if let Some(state) = self.popover.as_ref() {
            self.draw_popover_state(scene, root, engine, area, viewport, avatar, state);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_popover_state(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        area: Rect,
        viewport: (f32, f32),
        avatar: Option<&peniko::ImageBrush>,
        state: &Popover,
    ) {
        let Some(panel) = self.panel_for(area, viewport, state.page, state) else {
            return;
        };
        // **It appears and goes rather than blinking.** Two things at once, both
        // off the one eased number: it fades, and it settles the last few pixels
        // down from the button that opened it — which is what says the panel
        // came *from* there rather than arriving from nowhere.
        //
        // Shadowing `root` is deliberate: everything below draws under the same
        // transform the group is clipped by, so nothing can be left behind by
        // the motion.
        let t = state.progress;
        if t <= 0.0 {
            return;
        }
        let root = root * Affine::translate((0.0, -((1.0 - t) * theme::POPOVER_RISE) as f64));
        // **Only while it is actually moving.** A fully-open popover is the
        // common case by a long way — it sits there while you read it — and an
        // opacity group is a texture allocation per frame. At `t == 1` the group
        // would composite the panel unchanged, so it is skipped and the menu at
        // rest costs exactly what it did before there was an animation.
        let fading = t < 1.0;
        if fading {
            // Generous enough for the shadow's rings, which reach further than
            // the panel: clipping them would give the fade a square edge.
            const HALO: f32 = 24.0;
            scene::fade_layer(
                scene,
                root,
                t,
                &scene::rect(
                    panel.x - HALO,
                    panel.y - HALO,
                    panel.w + HALO * 2.0,
                    panel.h + HALO * 2.0,
                ),
            );
        }
        // The frame every floating thing wears. The shadow is a soft falloff
        // rather than one offset rect — a slab with a hard edge reads as a
        // second panel behind the first rather than as depth. The record is
        // held open to the end so the pages' rows nest under the panel in
        // the inspector instead of lying beside it (the review's note, E73).
        let _panelled = scene::floating_panel_scope(
            scene,
            root,
            panel.x,
            panel.y,
            panel.w,
            panel.h,
            &scene::Panel::popover(POPOVER_RADIUS),
        );

        if state.slide.is_some() {
            // **Both pages, side by side, sliding together.** The main page
            // leaves to the left as the Profiles page arrives from the right,
            // and the reverse on the way back. Clipped to the panel so
            // neither page is seen outside it.
            scene.push_clip_layer(
                peniko::Fill::NonZero,
                root,
                &scene::rrect(panel.x, panel.y, panel.w, panel.h, POPOVER_RADIUS),
            );
            for kind in [PopoverKind::Summary, PopoverKind::Profiles] {
                let dx = (page_of(kind) - state.page) * panel.w;
                let current = kind == state.kind;
                let scroll = if current { state.scroll } else { 0.0 };
                let hover = if current { state.hover } else { None };
                self.draw_page(
                    scene,
                    root * Affine::translate((dx as f64, 0.0)),
                    engine,
                    kind,
                    panel,
                    scroll,
                    hover,
                    avatar,
                );
            }
            scene.pop_layer();
        } else {
            self.draw_page(
                scene,
                root,
                engine,
                state.kind,
                panel,
                state.scroll,
                state.hover,
                avatar,
            );
        }
        if fading {
            scene.pop_layer();
        }
    }

    /// One page of a popover: its rows in `panel`, the list clipped to its
    /// band, and the band's scrollbar. `hover` is an index into this page's
    /// rows, and only the page taking input has one.
    #[allow(clippy::too_many_arguments)]
    fn draw_page(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        kind: PopoverKind,
        panel: Rect,
        scroll: f32,
        hover: Option<usize>,
        avatar: Option<&peniko::ImageBrush>,
    ) {
        if kind != PopoverKind::LibraryActions {
            self.draw_element_page(scene, root, engine, kind, panel, scroll, hover, avatar);
            return;
        }
        let p = theme::p();
        for (i, (row, r)) in self.page_rects(kind, panel).into_iter().enumerate() {
            if Self::actions_divider_above(i, row) {
                let dy = r.y - ACTIONS_DIVIDER_H * 0.5 - 0.5;
                scene::fill(
                    scene,
                    root,
                    p.panel_border,
                    &scene::rect(panel.x + 8.0, dy, (panel.w - 16.0).max(0.0), 1.0),
                );
            }
            let hot = hover == Some(i);
            // **Every row is a `Row` part** in the inspector (the review's
            // note, E79), so the air between rows is read off named rects.
            let _row = koru_draw::inspect::scope(
                "Row",
                "part",
                root,
                scene::rect(r.x, r.y, r.w, r.h),
                |rec| {
                    rec.property("row", format!("{row:?}"), "PopoverRow");
                    rec.property("height", r.h, "popover_row_h");
                },
            );
            if hot {
                scene::fill(
                    scene,
                    root,
                    p.hover_tint,
                    &scene::rrect(r.x + 4.0, r.y, (r.w - 8.0).max(0.0), r.h, 5.0),
                );
            }
            let icon_x = r.x + theme::NAV_PAD;
            let text_x = icon_x + 22.0;
            if let PopoverRow::LibraryAction(action) = row {
                draw_icon(
                    scene,
                    root,
                    engine,
                    actions::glyph(action),
                    Rect::new(icon_x, r.y, 16.0, r.h),
                    p.text_dim,
                );
                let mut right = r.x + r.w - theme::NAV_PAD;
                if let Some(id) = actions::shortcut(action) {
                    let hint = koru_keys::label(&koru_keys::registry::get(id).chord);
                    let l = engine.simple_layout(&hint, theme::role::hint());
                    let w = l.width();
                    let line_h = l.lines().next().map_or(0.0, |x| x.metrics().line_height);
                    scene::draw_layout_first_line(
                        scene,
                        root,
                        &l,
                        right - w,
                        r.y + (r.h - line_h) * 0.5,
                        Some(p.placeholder),
                    );
                    right -= w + 8.0;
                }
                draw_middle(
                    scene,
                    root,
                    engine,
                    actions::label(action, self.mode),
                    Rect::new(text_x, r.y, (right - text_x).max(1.0), r.h),
                    theme::role::row(),
                    p.text,
                );
            }
        }
    }
}

impl ExploreView {
    /// A switcher page, painted from its element frame, with the band
    /// chrome a scrolling list wears around it: the hairline under the list
    /// and its thumb, read off the frame's own list geometry.
    #[allow(clippy::too_many_arguments)]
    fn draw_element_page(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        kind: PopoverKind,
        panel: Rect,
        scroll: f32,
        hover: Option<usize>,
        avatar: Option<&peniko::ImageBrush>,
    ) {
        let p = theme::p();
        let Some((tree, frame)) = self.page_at(engine, kind, panel, scroll, hover, avatar) else {
            return;
        };
        let list = popover_elements::list_of(&frame);
        let scrolls = list.filter(|(band, content, _)| *content > band.h);
        if let Some((band, _, _)) = scrolls {
            // A list that scrolls is separated from what is under it, so rows
            // slipping out of view read as going *under* the page's floor.
            scene::fill(
                scene,
                root,
                p.panel_border,
                &scene::rect(band.x + 8.0, band.y + band.h, (band.w - 16.0).max(0.0), 1.0),
            );
        }
        frame.paint(&tree, scene, root, engine);
        if let Some((band, content, offset)) = scrolls {
            let scroll_max = content - band.h;
            let thumb_h = (band.h * band.h / content).max(24.0).min(band.h);
            let thumb_y = band.y + (band.h - thumb_h) * (offset / scroll_max);
            scene::fill(
                scene,
                root,
                p.row_hint,
                &scene::rrect(band.x + band.w - 4.0, thumb_y, 2.0, thumb_h, 1.0),
            );
        }
    }
}

/// The pane's own fill, the colour of its card. One answer, because the
/// window reads it too: the document's top-left corner, where it meets the
/// pane, is masked in it (`MainView::draw_cards`).
pub(crate) fn pane_fill() -> peniko::Color {
    theme::p().pane_bg
}

/// The trailing lane of a popover row: the tick, the gear, a caret.
/// The same lane a Profile row's trailing caret has, so every row's control
/// lines up. Where the tests aim a press at a row's gear; the app's rows
/// take theirs from their element layout.
#[cfg(test)]
pub(crate) fn trailing_lane(r: Rect) -> Rect {
    koru_ui::profile_picker::row_parts(r).trailing
}

/// A row's trailing lane: the gear while the pointer is on the row, else the
/// tick on the one you are in. The gear is lit when the pointer is on it.
#[allow(clippy::too_many_arguments)]
fn draw_trailing(
    scene: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    lane: Rect,
    current: bool,
    hot: bool,
    part: Option<PopoverPart>,
    p: &theme::Palette,
) {
    if hot {
        let on_gear = part == Some(PopoverPart::Gear);
        if on_gear {
            scene::fill(
                scene,
                root,
                p.hover_tint,
                &scene::rrect(
                    lane.x - 2.0,
                    lane.y + (lane.h - 22.0) * 0.5,
                    lane.w + 4.0,
                    22.0,
                    5.0,
                ),
            );
        }
        draw_icon(
            scene,
            root,
            engine,
            icons::FADERS,
            lane,
            if on_gear { p.text } else { p.text_dim },
        );
    } else if current {
        draw_icon(scene, root, engine, icons::CHECK, lane, p.text_dim);
    }
}

/// The keyboard's ring around a chrome control: `focus_ring`, two borders
/// wide, one pixel outside the control — the bell's ring, so every stop of
/// `F6`'s rotation wears the same one.

/// Vertically centre one line of text in `at`, truncated to its width.
fn draw_middle(
    scene: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    text: &str,
    at: Rect,
    style: theme::TextStyle,
    colour: vello::peniko::Color,
) {
    let l = engine.simple_layout_wrapped(text, style, at.w.max(1.0));
    let line_h = l.lines().next().map_or(0.0, |x| x.metrics().line_height);
    scene::draw_layout_first_line(
        scene,
        root,
        &l,
        at.x,
        at.y + (at.h - line_h) * 0.5,
        Some(colour),
    );
}

/// A name that is definitely something. An empty one reads as a broken row
/// rather than an unnamed thing.
fn label_fit(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        "Untitled".to_string()
    } else {
        trimmed.to_string()
    }
}

/// A tree row's disclosure caret, centred in `at` and drawn under `root` —
/// which is where its quarter turn comes from.
///
/// Its own function rather than [`draw_icon`] because that draws at
/// `CAPTION_ICON`, the size of a *command*: a close box, a window button, the
/// `+`. A disclosure caret is not a command, it is punctuation on the row, and
/// at command size it competed with the file icon beside it for attention.
/// [`CARET_SIZE`] is three quarters of it.
fn draw_caret(
    scene: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    at: Rect,
    colour: peniko::Color,
) {
    let layout = engine.icon_layout(icons::CARET_RIGHT, CARET_SIZE);
    let (w, h) = (layout.width(), layout.height());
    scene::draw_layout(
        scene,
        root,
        &layout,
        at.x + (at.w - w) * 0.5,
        at.y + (at.h - h) * 0.5,
        Some(colour),
    );
}

/// Step to the next row the keyboard may land on, wrapping, skipping furniture.
/// The same shape `MainView::next_enabled` has for a menu with dimmed items.
fn next_selectable(rows: &[PopoverRow], from: Option<usize>, forward: bool) -> Option<usize> {
    if rows.is_empty() {
        return None;
    }
    let n = rows.len();
    let mut i = match from {
        Some(i) => i,
        None if forward => n - 1,
        None => 0,
    };
    for _ in 0..n {
        i = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        if rows[i].selectable() {
            return Some(i);
        }
    }
    None
}

/// Room above the first row, for the column's own heading: **the rail's
/// square's height**, placed the rail's pad under the lane, so the app's
/// name sits level with the Home square beside it (the review's note, E72,
/// after ChatGPT's sidebar, where the mark and the title share a row).
const HEADER_H: f32 = apps_rail::SQUARE;
/// Above the heading band: the rail's own pad, for the same reason.
const HEADER_PAD: f32 = apps_rail::PAD_TOP;
/// Horizontal breathing room inside the explorer pane, separating its heading,
/// quick filter, rows and mode subviews from the rail hairline on the left and
/// the document border on the right.
pub(super) const PANE_PAD_X: f32 = 8.0;

/// The lane's band at the top of the pane: `CAPTION_H` tall, one row with the
/// caption across the divide, drawn by the window (`MainView::draw_lane`).
const WORKSPACE_ROW_H: f32 = theme::CAPTION_H;
/// A tree row's disclosure caret, at **three quarters** of `CAPTION_ICON`.
/// It is punctuation on the row rather than a command, and at command size it
/// competed with the file icon beside it; at half it was too small to see.
const CARET_SIZE: f32 = theme::CAPTION_ICON * 0.75;

/// Heights of a popover's rows.
const SECTION_H: f32 = 20.0;
const POPOVER_ROW_H: f32 = theme::ROW_H;
/// The switcher's cap. Taller than a plain menu's, because each page carries a
/// fixed head and a four-row footer around its scrolling list.
const SWITCHER_MAX_H: f32 = 500.0;

/// The `…` between the name and the tick.
/// Where a row's icon sits, given its depth and whether the row carries the
/// caret lane.
///
/// **The lane is paid for only where a caret can appear** — the same rule the
/// document canvas already keeps for the checkbox gutter. Documents rows all
/// carry it: any node can gain children as a peer's edit lands, and an icon
/// that jumped sideways when one did would read as a bug. The flat projections
/// (Files, the tasks rail) never draw a caret, so they do not reserve it, and
/// an Agents row reserves it only while it actually has one — the way Finder
/// shifts a folder's icon for its disclosure triangle and no other's.
///
/// Shared by the tree rows and the pinned footer rows, so the two **cannot**
/// drift out of alignment — a Trash row that sat a few pixels left of every
/// row above it reads as a different kind of list.
/// Where a depth-0 row's glyph is drawn: the icon lane plus the glyph's
/// centring in its slot. The heading's title and Home's RECENT heading
/// start here too, so a column's words and marks share one left edge (the
/// review's note, E76).
fn leading_x(x: f32) -> f32 {
    icon_lane(x, 0, false) + (PAGE_ICON_SLOT - theme::CAPTION_ICON) * 0.5
}

fn icon_lane(x: f32, depth: u16, caret: bool) -> f32 {
    // `caret` is true only for an Agents row with children now (the review's
    // note): a Documents row shows its chevron in the icon's slot on hover.
    x + theme::NAV_PAD
        + depth as f32 * theme::NAV_INDENT
        + if caret { theme::NAV_INDENT } else { 0.0 }
}

/// The `…` at the end of a library row. Its width is reserved on every row
/// whether or not the button is showing — see [`ExploreView::row_parts`].
const ROW_DOTS: f32 = 20.0;
/// Between a Documents row's `+` and its `…`.
const ROW_PLUS_GAP: f32 = 2.0;
/// The note affordance at the end of a **file** row that carries a note.
/// Unlike the `…`, its lane is reserved only for a row that has one — the
/// others get the label width back.
const ROW_NOTE: f32 = ROW_DOTS;
/// The corner radius of a row's chip — the open card, the hover tint and the
/// keyboard ring, which all have to agree or they read as three shapes.
const ROW_RADIUS: f32 = 6.0;
/// Visible air between consecutive navigation chips. Hit targets keep the full
/// row height, so density improves without creating dead pointer strips.
const ROW_GAP: f32 = 2.0;

/// The chip a row's fill, card and ring are all drawn on.
///
/// **One shape for every row in the column** — a library row, a carried row and
/// a pinned footer row — so the three cannot drift into looking like three
/// different lists. Inset from the column's edges so the card reads as sitting
/// *in* the pane rather than spanning it.
fn row_chip(r: Rect) -> vello::kurbo::RoundedRect {
    scene::rrect(
        r.x + 4.0,
        r.y + ROW_GAP * 0.5,
        r.w - 8.0,
        (r.h - ROW_GAP).max(0.0),
        ROW_RADIUS,
    )
}

fn trash_drop_label(count: usize) -> String {
    format!(
        "Move {count} {} to trash",
        if count == 1 { "item" } else { "items" }
    )
}

fn multi_drag_label(label: &str, count: usize) -> String {
    format!("{count} items · {label}")
}

/// **What a row is wearing**, decided in one place and painted in another.
///
/// It used to be a five-armed `if` chain inside a hundred-line draw pass, which
/// is why a picked row could sit in the hover's clothes for a release without
/// anything noticing: there was nothing to ask. Naming the outcome makes the
/// question answerable without a font, a GPU or a window — see
/// `a_picked_row_wears_the_same_card_as_the_open_one` in this module's tests —
/// and leaves the paint a `match` with no opinions in it.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum RowTreatment {
    /// An armed Agents drag is resting here; let go and it goes in.
    DropTarget,
    /// The chosen grey, `row_chosen`. **The open row and every picked row**,
    /// because the column is saying the same thing about all of them: this is
    /// one of the rows you are working with.
    Card,
    /// The pointer is passing over. A tint, which is all a pointer has earned.
    Hover,
    /// Nothing behind it.
    Idle,
}

/// The grey a **chosen** row wears: `row_chosen`, a step darker than
/// `hover_tint`, so what you are looking at never reads as what is under the
/// pointer.
///
/// Shared by the open document, every row of a multi-selection, the active
/// pinned row, the Tasks rail's queue or list and Home's Today, because they
/// mean the same thing: this is the row you are working with. It was the
/// sheet colour, outlined; a grey fill is how the sidebars it sits beside mark
/// the same thing, and a translucent ink darkens whatever rail colour the
/// column has been given.
fn draw_chosen_row(scene: &mut Scene, root: Affine, r: Rect, p: &theme::Palette) {
    scene::fill(scene, root, p.row_chosen, &row_chip(r));
}

/// The card the block a drag carries wears: the sheet colour, outlined.
///
/// Opaque, unlike [`draw_chosen_row`]'s grey: it follows the pointer over
/// other rows, and a translucent fill would let their words show through it.
fn draw_lifted_row(scene: &mut Scene, root: Affine, r: Rect, p: &theme::Palette) {
    let chip = row_chip(r);
    scene::fill(scene, root, p.panel_bg, &chip);
    scene::stroke(scene, root, p.panel_border, theme::BORDER_W, &chip);
}
/// Air below the last pinned row, so it floats off the floor rather than
/// sitting on it.
const FOOTER_PAD: f32 = 6.0;
/// The empty-state Cloud button height, and the gap above it.
const CTA_H: f32 = 30.0;
const SUBSCRIBE_GAP: f32 = 8.0;
// There is no emoji-size constant here any more: `koru_draw::tile` derives the
// glyph from the tile's size, so a caller changes one number. The trap it exists
// for is real — a colour emoji fills its em box far more completely than an
// outline glyph, the same reason [`koru_shell_chrome::PAGE_EMOJI_SIZE`] is smaller than it
// looks like it should be — but it is now solved in one place rather than five.

/// The floating panel: at least this wide, and never narrower than the pane it
/// hangs from.
const POPOVER_W: f32 = theme::PANEL_W;
/// The library's actions menu: a menu's width, hung under its `…` with its
/// right edge at the button's (the review's note: it grew with the pane and
/// read as a sheet rather than a menu).
const ACTIONS_POPOVER_W: f32 = 240.0;
const COMPACT_ACTIONS_POPOVER_W: f32 = 168.0;
const ACTIONS_DIVIDER_H: f32 = 9.0;
const POPOVER_PAD: f32 = theme::PANEL_PAD;
const POPOVER_RADIUS: f32 = 8.0;
/// How far below the header the panel sits, and how close to the window's edge
/// it may be pushed.
const POPOVER_GAP: f32 = 4.0;
const POPOVER_EDGE: f32 = 4.0;

// There is deliberately no chord constant for "New workspace". The one that
// used to be printed here, `Ctrl+Shift+N`, was assumed free and is not — it is
// the document's Narrow view mode. See the note in the row's draw arm.

/// Whether anything under `id` — or `id` itself — is a document.
///
/// Only reached for a *collapsed* node, where the rows that would answer the
/// question have not been built: it shows a chevron only if opening it would
/// reveal a document. An expanded one gets the same answer for free from
/// `push`'s return value, which is why this is not the general path.
///
/// `kind_of` rather than `read`, for the reason in `push` — and it matters more
/// here. This is the *collapsed* path, so a shut document with ten thousand
/// paragraphs in it gets walked in full to answer "is there a caret?", and every
/// one of those nodes would otherwise be read whole.
fn has_document_under(ws: &WorkspaceDoc, id: NodeId) -> bool {
    let Some(kind) = ws.kind_of(id) else {
        return false;
    };
    if kind == Kind::Document {
        return true;
    }
    ws.children(Parent::Node(id))
        .unwrap_or_default()
        .into_iter()
        .any(|child| has_document_under(ws, child))
}

/// What a row is called.
///
/// A blob has no text and a code block's text is its code, not a title, so an
/// unnamed image or code block is numbered by position among its parent's
/// landmarks of the same kind ("Image 3", "Code 2"). A divider is always
/// "Divider" (it carries no text either). A ListBlock's text is empty too, so
/// it falls back to "List N" or its `meta.name`. Everything else uses its own
/// text. A user-authored `meta.name` replaces the generated fallback for images,
/// code blocks and lists.
fn label_for(node: &koru_core::node::Node, image_no: usize, code_no: usize) -> String {
    let generated = match node.kind {
        Kind::Image => format!("Image {image_no}"),
        Kind::Code => format!("Code {code_no}"),
        Kind::Divider => return "Divider".to_string(),
        Kind::Quote => {
            return node
                .content
                .as_text()
                .filter(|text| !text.is_empty())
                .unwrap_or("Quote")
                .to_string();
        }
        Kind::ListBlock => format!("List {image_no}"),
        Kind::Callout => "Callout".to_string(),
        _ => {
            return node
                .content
                .as_text()
                .filter(|t| !t.is_empty())
                .unwrap_or("Untitled")
                .to_string();
        }
    };
    node.meta
        .name
        .as_deref()
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or(generated)
}

/// The glyph a kind wears in the tree.
///
/// **Exhaustive on purpose, with no `_` arm**: adding a kind should be a
/// compile error here, so whoever adds it picks an icon rather than inheriting
/// a generic one nobody notices is wrong.
///
/// This is not where version tolerance lives. A kind *this build has never
/// heard of* never reaches this function — `read_node` rejects it and
/// [`ExploreView::push`] skips the node — which is the silent-invisibility
/// problem `docs/deferred/` describes, and it has to be fixed in the schema.
/// The static token for a listed manifest kind, so a row's kind is a `&'static
/// str` the nesting rule can compare without holding the entry. Anything the
/// Library does not list reads as a page, which is what it would open as.
fn listed_kind(kind: &str) -> &'static str {
    match kind {
        KIND_FILE => KIND_FILE,
        KIND_CANVAS => KIND_CANVAS,
        KIND_FOLDER => KIND_FOLDER,
        _ => KIND_DOCUMENT,
    }
}

fn icon_for(kind: Kind) -> char {
    match kind {
        Kind::Document => icons::DOCUMENT,
        Kind::File => icons::FILE,
        Kind::Contact => icons::CONTACT,
        Kind::Task => icons::CHECK_SQUARE,
        Kind::Paragraph => icons::LIST,
        Kind::ListBlock => icons::LIST_CHECKS,
        Kind::Table => icons::TABLE,
        Kind::Code => icons::CODE,
        Kind::Image | Kind::Canvas => icons::IMAGE,
        Kind::Divider => icons::DIVIDER,
        Kind::Quote => icons::QUOTES,
        Kind::Callout => icons::LIGHTBULB,
        // The trash root never earns a row — `children(Parent::Root)` omits
        // it, so `push` never sees one. The arm exists because this match has no
        // `_`, and it names the right glyph anyway: the pinned row at the foot of
        // the column draws exactly this.
        Kind::Trash => icons::TRASH,
    }
}

/// What this column offers a screen reader, and what a request to one of its
/// controls means. A child module rather than a section of this file: the pane
/// gets a call, not another embedded subsystem (§7.10).
pub(crate) mod accessibility;
pub mod actions;
mod apps_rail_drag;
mod apps_rail_elements;
mod canvases;
mod heading_elements;
pub(crate) use heading_elements::pane_title;
pub mod home_nav;
pub(crate) mod organization_sync;
pub(crate) mod quick_filter;
pub mod rail;
mod rail_overflow;
mod slides;
pub(crate) mod workspace_menu_elements;

use slides::RowSlides;

#[cfg(test)]
mod external_tests;
pub(crate) mod help;
#[cfg(test)]
mod popover_baseline;
pub(crate) mod popover_elements;
#[cfg(test)]
mod profile_menu_tests;
#[cfg(test)]
mod tests;
