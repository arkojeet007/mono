// SPDX-License-Identifier: MPL-2.0

//! The right-click menu, over whatever was right-clicked.
//!
//! This is the menu's **semantics** — what a menu can be about ([`MenuSubject`]),
//! what a row does ([`MenuAction`]), and which rows a subject offers. The
//! geometry and drawing — where the menu sits, which row the pointer is over,
//! how it paints — are the shared [`koru_ui::Menu`] widget, which knows
//! nothing about tabs or workspaces. That keeps the semantics in one file and
//! the recipe in one crate: the search window's `…` menu drives the same
//! widget, and a panel recipe with two implementations drifts.
//!
//! It opens at a point — the cursor for a right-click, or the bottom-left of the
//! `…` button when that is what was pressed — and clamps inside the viewport so
//! it never runs off the window's edge.
//!
//! ## Why the items are a `Vec` fixed at open time
//!
//! This was a `const ITEMS: [TabAction; 6]` while a tab was the only subject.
//! Two things ended that. A workspace menu has dividers and a different length,
//! and several of its rows read differently depending on the workspace (*Pin to
//! Top* against *Unpin*). Both are answered by building the list once, when the
//! menu opens, from the subject as it was then.
//!
//! **Fixing it at open time is the point, not a shortcut.** The profile document
//! syncs on a poll, so the workspace list can change underneath an open menu; a
//! menu whose rows were recomputed each frame could relabel itself between the
//! press and the release. The subject is a `WorkspaceId` for the same reason —
//! never an index into a list that another window is writing to.

use std::borrow::Cow;
use std::cell::RefCell;

use koru_core::ids::ListId;
use koru_core::{NodeId, WorkspaceId};
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme;

use crate::bots::roster::inbox::RoomAction;
use koru_session_profiles::built_in_profiles;
use koru_session_protocol::{ProfileKind, ProjectId, SessionId, SessionProfileKey};
/// Re-exported so this module's callers name the anchor the way they always
/// have; the enum itself lives with the widget.
pub use koru_ui::Anchor;
/// A stepper cell in a menu row — the widget's, so `zoom_controls` and
/// `MenuItem::controls` name one type.
pub use koru_ui::Control;
/// The tests assert the clamp against the same constant the widget clamps with.
#[cfg(test)]
pub(crate) use koru_ui::menu::EDGE_MARGIN;

/// What the menu is about.
///
/// A tab is identified by position because the strip is this window's alone and
/// nothing edits it while the menu is up. A workspace is identified by **id**,
/// because the list it lives in is a cache of a document two processes write to.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum MenuSubject {
    Assignment(super::assignment::menu::Target),
    RailOverflow,
    /// The caption `+` button: create or import rather than acting on a tab.
    NewTab,
    /// **Several task rows** selected on the Tasks page — Ctrl/Shift+click —
    /// and the menu over all of them. `native` are the ones typed into the
    /// page, which *Add document* gives a home to. Ids, never row
    /// indices: the page is a cache of the store's answer. Never fewer than
    /// two; one task is [`Task`](Self::Task).
    Tasks {
        tasks: Vec<(koru_core::DocumentId, NodeId)>,
        native: Vec<(koru_core::DocumentId, NodeId)>,
    },
    /// The floor's `?`: the help popover. **Not [`Window`](Self::Window)**,
    /// whose menu the caption's ⋯ tracker shuts the moment the pointer
    /// leaves its button — which took the help popover down on the first
    /// move.
    Help,
    Tab(usize),
    Workspace(WorkspaceId),
    /// A right-click on the rail's profile tile or a Profile row in the
    /// switcher popover. Identified by id for [`Workspace`](Self::Workspace)'s
    /// reason.
    Profile(koru_core::ProfileId),
    /// A right-click in the Agents navigator: a project row's menu, or —
    /// `project: None` — empty tree space and the Unassigned bucket, which
    /// offer only *New session*. The id, never a row index: the tree is a
    /// cache of a catalog the session host rewrites on its own schedule
    /// (ADR-264), and the bucket is a presentation identity no id names.
    AgentTree {
        project: Option<ProjectId>,
    },
    /// The Projects heading's `…` menu (filter inactive worktrees, folds).
    CodeActions,
    /// A right-click on a Koru Projects worktree row.
    Worktree {
        project: ProjectId,
        path: String,
    },
    /// A right-click on a **session** row in the Agents navigator: koru-
    /// terminal's session menu (Open in new tab, Move to new window, Move to
    /// project ▸, Terminate). The session id, never a row index: the tree is
    /// a cache of a catalog the session host rewrites on its own schedule
    /// (ADR-264, Q-E7 P8).
    AgentSession {
        session: SessionId,
    },
    /// A right-click on **run** rows in the Agents navigator. One row, and
    /// it deletes them. Run ids rather than row indices, for the session
    /// menu's reason: the tree is a cache of a listing another process
    /// rewrites on its own schedule.
    ///
    /// **A set, like [`Nodes`](Self::Nodes)**, because the Agents column
    /// carries the library's multi-selection now (ADR-379): a right-click
    /// inside the selection is about the whole of it. Never empty.
    AgentRuns {
        runs: Vec<koru_delegate_core::RunId>,
    },
    /// A right-click on a chat row in the **Chats** navigator. *Rename…*
    /// renames one chat in its row, like `F2`; the delete row deletes the
    /// pick — through the confirmation, like the Delete key.
    /// The chat's id, never a row index: the list is a cache of an answer
    /// the AI service rewrites whenever a chat changes.
    AiChat {
        /// The picked chats, in list order.
        chats: Vec<koru_ai_ui::ChatId>,
    },
    /// **A Bot tab header's ⋯** (Bots P1.8 S14): the Bot's lifecycle rows.
    /// By the Bot's id and the asking tab's own identity (`Tab::id`), never
    /// a tab index: a row chosen is answered to the tab that asked, while it
    /// is still that Bot's, not to whichever of its tabs is in front.
    Bot {
        bot: koru_ai_core::bots::BotId,
        tab: u64,
    },
    BotRoster {
        bot: Option<koru_ai_core::bots::BotId>,
    },
    /// Multi-selected active Bots in the Bots roster (Ctrl/Cmd+click).
    BotSelection {
        bots: Vec<koru_ai_core::bots::BotId>,
    },
    RoomChat {
        chat: koru_ai_core::ChatId,
        visit: Option<uuid::Uuid>,
    },
    BotChat {
        bot: koru_ai_core::bots::BotId,
        tab: u64,
        chat: koru_ai_core::ChatId,
    },
    /// **A Routine row's menu** in a Bot's Routines panel (Steven,
    /// 2026-11-26: "Allow me to right click and run"): Run now, its
    /// Edit routine, Delete. By id: the list is a cache of the owner's.
    Routine {
        schedule: koru_delegate_core::ScheduleId,
    },
    /// **A conversation row's menu in a Bot's tab** (S14): one
    /// conversation's Trash. The Bot and the conversation by id, the tab
    /// that asked by its identity.
    BotConversation {
        bot: koru_ai_core::bots::BotId,
        chat: koru_ai_ui::ChatId,
        tab: u64,
    },
    /// **A message to forward** (2026-11-30): where to — a Bot or a chat.
    /// The message is carried whole, fixed when the menu opens.
    Forward {
        markdown: String,
    },
    /// A schedule row or one of its metadata rows, captured by stable id.
    AgentSchedules {
        schedules: Vec<koru_delegate_core::ScheduleId>,
    },
    /// A library row in the explore column — its `…`, or a right-click on it.
    Nodes(Vec<NodeId>),
    /// Rows in the Files projection. File actions are deliberately separate
    /// from page move, export and trash actions.
    Files(Vec<NodeId>),
    /// A row in the Trash tab.
    Trashed(Vec<NodeId>),
    /// **A run pill in a document**, right-clicked. Its rows are what the run
    /// produced, and picking one opens it as a tab (ADR-369).
    ///
    /// The Run **document**'s id, because that is what the pill stores and
    /// what the window keys a run's resolved state by. Never a row index into
    /// the results: the list is a projection of a document another process
    /// writes, and it can grow while the menu is up — which is exactly why
    /// the titles are snapshotted at open ([`set_run_pill_results`]) and the
    /// action carries a position into that snapshot.
    RunPill {
        document: koru_core::DocumentId,
    },
    /// A row in the Tasks tab.
    ///
    /// **The document as well as the node**, because a task is a node in a
    /// document this window may not have open — which is exactly why every one
    /// of these actions has to say where to go looking, and why none of them is
    /// a bare `NodeId` the way an Explore row's is.
    Task {
        document: koru_core::DocumentId,
        node: NodeId,
    },
    /// A queue row in the tasks rail. Carries the whole target rather than the
    /// bucket alone, so the one *Open in new tab* row serves a queue and a list
    /// without the handler asking which it came from.
    RailTarget(crate::panes::explore::rail::RailTarget),
    /// A list row in the tasks rail.
    ///
    /// **By id, and for the workspace menu's reason**: the list table is a cache
    /// of a system document another window also writes, so a menu holding an
    /// index into it could act on whatever row slid into that position while it
    /// was open.
    List(ListId),
    /// A Tasks page's `+` — the page (a list or a queue) and its two offers:
    /// the note inline, and files as context.
    Page(koru_core::ids::PageKey),
    /// One file attached to a Tasks page, with the page it is on: a file's
    /// own rows, plus taking it off the page.
    PageAttachment {
        page: koru_core::ids::PageKey,
        file: koru_core::DocumentId,
    },
    /// The Trash tab's own `…`. One row, and it empties the bin.
    Trash,
    /// The window itself — what the caption's overflow button opens. Window
    /// destinations live here; minimize, maximize and close remain direct
    /// caption controls.
    Window,
    /// **A document's `…`, in its title row** — where Koru AI's ✦ stood.
    /// The document and its title are taken when the menu opens, so a row
    /// acts on the page it was opened over, not whatever tab is active by
    /// the time it is chosen.
    Document {
        document: koru_core::DocumentId,
        title: String,
    },
    /// **A file's `…`**, over its tab: the tab's id, taken when the menu
    /// opens, for the reason `Document` takes its document.
    File {
        tab: u64,
    },
    /// **An external folder, or an entry inside one** (the user, 2026-12-20:
    /// its menu "should look the same as the regular folder popover"). The
    /// typed target, never a row index: the tree is a listing another
    /// process rewrites. `path` is the entry on disk, which *Show in
    /// Explorer* reveals and wears as its tooltip; `revision` is the catalog
    /// revision a removal is checked against.
    DirectoryEntry {
        target: koru_api_client::directory_roots::DirectoryTarget,
        path: std::path::PathBuf,
        revision: u64,
    },
}

/// Koru's social account exposed by Help. Its brand name is not translated.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Social {
    X,
}

impl Social {
    pub fn name(self) -> &'static str {
        match self {
            Social::X => "X",
        }
    }

    pub fn glyph(self) -> char {
        match self {
            Social::X => koru_draw::icons::X_LOGO,
        }
    }
}

/// What a menu item does. Resolved by the container, not here.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum MenuAction {
    AssignDocument,
    Assignment(super::assignment::menu::Verb),
    RailView {
        mode: crate::panes::explore::NavigatorMode,
        slot: usize,
    },
    /// A horizontal rule. An item like any other as far as indices go — so the
    /// `enabled` slice a caller passes lines up without it having to know which
    /// rows are real — but never hovered, never chosen, and shorter.
    Divider,
    /// Non-selectable caption for a multi-select menu: "3 Documents".
    SelectionHeader(usize),

    // --------------------------------------------------------- new content
    /// The Library `+` menu's rows (the user's 2026-12-02 note): a page in
    /// the folder in front, a folder — ask for a name, then file it where the
    /// person is (Library PLAN.final §5.1) — and an attached disk folder.
    LibraryAddDocument,
    LibraryAddFolder,
    LibraryAddExternalFolder,
    /// An external folder's own rows ([`MenuSubject::DirectoryEntry`]): make
    /// a file or a folder in it, rename it, show it in the system's file
    /// manager, and — an attached folder only — take it off the workspace.
    /// The two notes are lines to read, never chosen.
    DirectoryNewFile,
    DirectoryNewFolder,
    DirectoryRename,
    /// Move the entry to the system's Recycle Bin, from where it can be
    /// restored (the user, 2026-12-20: "I should be able to delete files
    /// too"). Never offered for the attached folder itself.
    DirectoryRecycle,
    DirectoryReveal,
    DirectoryRemoveHint,
    DirectoryRemove,
    DirectoryMutationUnavailable,
    /// **What Bots and agents may do in this attached folder**, carrying
    /// whether it is open to writing now (the user, 2026-12-22: "MCP access
    /// -> read | read and write"). Opens the two choices; the one in force
    /// is named at the row's end, so the answer is read without opening it.
    DirectoryMcpAccess(bool),
    /// One of the two: read, or read and write.
    DirectoryMcpAccessIs {
        write: bool,
        selected: bool,
    },
    /// Parent of the Import list in the Files menu.
    ImportAs,
    /// One registered import format's row, carrying the format's stable id.
    /// The label comes from the format's descriptor — the registry decides
    /// what can be imported, this menu only displays it.
    ImportFormat(&'static str),

    // ------------------------------------------------------------------ tabs
    /// Pop the tab out into its own window.
    PopOut,
    /// Close the right-clicked tab.
    Close,
    /// Close every other closable tab.
    CloseOthers,
    /// Close closable tabs to the left of the right-clicked one.
    CloseLeft,
    /// Close closable tabs to the right of the right-clicked one.
    CloseRight,
    /// Close every tab. What is left is one welcome tab, the same as closing
    /// the last one by hand — never an empty window.
    CloseAll,
    PinTab,
    UnpinTab,
    ShowTabTitle,
    HideTabTitle,
    /// Switch Explore to this tab's home workspace and scroll the file into view.
    RevealInExplore,

    // ------------------------------------------------------------ workspaces
    /// Open a new terminal session running a shell profile.
    NewShell,
    /// Open a new terminal session running an agent profile.
    NewAgent,
    /// A built-in terminal profile surfaced by the session menu's *Shell* or
    /// *Agents* flyout. The usize is the index into
    /// [`koru_session_profiles::built_in_profiles`].
    TerminalProfile(usize),
    /// Parent of the running-session list under *Shell*.
    ActiveShells,
    /// Parent of the running-session list under *Agents*.
    ActiveAgents,
    /// A running shell or agent session listed under *Active*. Choosing it
    /// focuses the tab already showing it, or attaches a new one.
    OpenRunningSession(SessionId),
    /// *Manage…*, at the foot of the *Agents* flyout: Settings on Coding →
    /// Agent providers, where agents are turned on and off.
    ManageAgents,
    /// **Open in chat**, on a document's `…`: a new Koru AI chat in a split
    /// beside the document, the document already a chip in its composer.
    OpenInChat,
    /// A file's `…` (a file from an attached folder, open in its tab):
    /// the four things the pane's button row used to offer.
    File(crate::notepad_view::Action),
    NewSocialPost,
    /// Parent of the *Move to split* flyout on a tab's menu: the tab moves into
    /// a new pane split off on the chosen side.
    Move,
    /// One side of *Move to split*.
    MoveToSplit(koru_editor::SplitSide),
    /// Assign a task from its own menu.
    AssignTask,
    /// *Import files…* — the file picker, files kept as files. The first
    /// row of the New… launcher's Import list, above the content formats.
    ImportFiles,
    /// Read every file of the workspace again. The reader's settings are
    /// the Library `…`'s *OCR settings* row.
    RescanAllFiles,
    /// **One of a run's results**, by its position in the snapshot the menu
    /// opened with. Picking it opens that version as a tab — the same
    /// primitive the run's own Result view and the Artifacts column reach.
    OpenRunResult(usize),
    /// The row a run with nothing registered shows instead of an empty menu.
    /// Never pressable: it is a statement, not an offer.
    RunHasNoResults,
    /// Set or change a project's directory on disk (`SetProjectRoot`).
    SetProjectFolder,
    /// Forward the message to a Bot's main conversation, by the Bot.
    ForwardToBot(koru_ai_core::bots::BotId),
    /// Forward the message to a chat.
    ForwardToChat(koru_ai_ui::ChatId),
    /// Delete a project from the Agents tree — bookkeeping, never a process
    /// operation in disguise (ADR-264): the record and its folder setting go,
    /// nothing on disk does. Refused while the project has running sessions,
    /// with the sentence saying so where the row is.
    DeleteProject,
    /// Create a new Git worktree under this project (Koru Projects).
    CodeNewWorktree,
    /// Open the Remove worktree safety check and confirmation dialog.
    CodeRemoveWorktree,
    /// Start a new session inside a worktree (Frame 6 context menu).
    CodeNewSession,
    /// Open a terminal directly in a worktree folder (Frame 6 context menu).
    CodeOpenTerminalHere,
    /// Reveal a worktree folder in the OS file explorer (Frame 6 context menu).
    CodeShowInFolder,
    /// Copy a worktree's local path to the clipboard (Frame 6 context menu).
    CodeCopyPath,
    /// Open a project's GitHub repository (or a worktree's branch) in the browser.
    CodeViewInGitHub,
    /// Reset a Git project's manual worktree order back to automatic sorting.
    CodeResetWorktreeOrder,
    /// Reset a worktree's (or local-folder project's) manual session order.
    CodeResetSessionOrder,
    /// Toggle hiding worktrees without active sessions from the Projects `…` menu.
    CodeHideInactiveWorktrees(bool),
    /// Collapse all projects and worktrees in the Projects sidebar.
    CodeCollapseAll,
    /// Expand all projects and worktrees in the Projects sidebar.
    CodeExpandAll,
    /// Switch a Koru Projects terminal tab to its Chat UI.
    SwitchToChatUi,
    /// Switch a Koru Projects chat tab to its Terminal UI.
    SwitchToTerminalUi,
    /// **Delete a run** (P7a): into the workspace's Trash, from where it
    /// comes back whole. What the Trash's own empty does to it afterwards
    /// is the Trash's question, and it is asked there.
    DeleteRun,
    /// **Delete a chat** from the Chats navigator: asks first, and the chat
    /// stays with a sentence under it when its agent could not be stopped
    /// (UC13).
    DeleteAiChat,
    /// **Archive a Bot** (S14): asks first, then the owner stops its work
    /// as the person's Stop and archives it.
    ArchiveBot,
    EditBotIdentity,
    /// **Edit a Bot's role** (2026-12-01): its Role page opens as a page
    /// tab; the Bot reads it again at its next turn.
    EditBotRole,
    /// **Move a Bot to another folder** (2026-12-01): the folder dialog,
    /// then its files move and its conversations continue there.
    MoveBotFolder,
    /// **Switch a Bot's model** (2026-12-01): its conversation's model
    /// picker opens; another agent's model hands the conversation over.
    SwitchBotModel,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    RouteGrokChat,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    TestPodCheckout,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    RouteLocalVm,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    MoveLocal,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    MoveAllBots {
        local: bool,
    },
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    MoveSelectedBots {
        local: bool,
        count: usize,
    },
    BotsStartRoom,
    SetSelectedRoutines {
        enabled: bool,
        count: usize,
    },
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    SwitchCloudMode {
        light: bool,
    },
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    ControlCloud,
    BotSettings,
    BotSettingsPage(crate::bots::view::region::Page),
    PauseBot,
    ResumeBot,
    BotNewConversation,
    BotViewAllThreads,
    BotDownloadDiagnostics,
    Inbox(koru_chats_ui::inbox::ChatCommand),
    Room(RoomAction),
    BotTeamPause(koru_i18n::Key),
    BotMetrics,
    BotArchived(bool),
    BotRooms,
    ManageCloudSubscription,
    ChatsWindow,
    ChatList(koru_i18n::Key),
    ChatStatus(bool),
    ThreadCommand(koru_draw::el::Key, koru_i18n::Key),
    ThreadPick(crate::bots::roster::threads::Pick),
    EditPickedRoutine(crate::bots::roster::threads::Pick),
    ThreadDetails,
    RoomPanel(crate::bots::view::context_library::room::Command),
    ChatUnread {
        unread: bool,
        selected: bool,
    },
    FloatChat(koru_i18n::Key),
    ShowBotBubble(koru_draw::el::Key),
    /// Open the Trash tab from a navigator header menu (e.g. Bots `…`).
    OpenTrash,
    /// **Move a Bot to Trash** (S14): asks first; its conversations go with
    /// it and nothing else moves.
    TrashBot,
    /// A Routine row's *Run now* (2026-11-26).
    RoutineRunNow,
    /// Opens the complete editor for the selected routine.
    RoutineEdit,
    RoutineAccess,
    /// A Routine row's *Delete*: asks first, as its page's does.
    RoutineDelete,
    /// **Unarchive a Bot** (S14): the Restore naming the Archive that holds
    /// it. Offered only when the window knows that operation.
    UnarchiveBot,
    /// **Move one Bot conversation to Trash** (S14): asks first; only its
    /// work is stopped.
    TrashBotConversation,
    /// Read the costs of the conversation captured by the menu subject.
    ViewMetrics,
    /// *Rename…* on a chat row's menu (koru-ai D86): the field `F2` opens,
    /// over the row. Its own row rather than [`Rename`](Self::Rename)
    /// because this menu shows no chords for now.
    RenameAiChat,
    /// *Pin* / *Unpin* on a chat row's menu (D86): into or out of the
    /// Chats list's Pinned group.
    PinAiChat,
    UnpinAiChat,
    /// Rename a recurring schedule in its navigator row.
    ScheduleRename,
    /// Edit the complete future definition of a recurring schedule.
    ScheduleEdit,
    /// Stop future occurrences without affecting an already claimed Run.
    SchedulePause,
    /// Start again at the next future occurrence, for any paused reason.
    ScheduleResume,
    /// Permanently retire the schedule while keeping every Run it made.
    ScheduleDelete,

    // ---------------------------------------------------- a navigator session
    // Koru Terminal's session menu, spoken in this container's rows (Q-E7 P8).
    // Their labels reuse Koru Terminal's own i18n keys so the two trees say
    // the same words; nothing new lands in the i18n table.
    /// Open or focus the session's tab — the same attach clicking the row does.
    SessionOpenInNewTab,
    /// koru.exe's pop-out: a new window seated on this session, detached here.
    SessionMoveToNewWindow,
    /// Parent of the *Move to project ▸* flyout.
    SessionMoveToProject,
    /// One destination of that flyout: `AssignProject`, `None` for *No project*
    /// (out of every project, back to the Unassigned bucket). The project the
    /// session is already in is dimmed. The name is device state, so it comes
    /// from a snapshot the menu captures at open — see
    /// [`set_session_project_names`].
    SessionAssignProject(Option<ProjectId>),
    /// The explicit kill, behind Koru Terminal's confirm.
    SessionTerminate,
    /// *Install Koru MCP*, on the tab of an agent that has no per-launch form
    /// for it (ADR-472): registers the bridge in the agent's own configuration.
    InstallMcp,
    /// The same row once the bridge is registered: takes it out again.
    UninstallMcp,
    /// Parent of the *Terminal theme ▸* flyout on a session tab's menu.
    TerminalTheme,
    /// Parent of the *Terminal font ▸* flyout.
    TerminalFont,
    /// A theme for this agent's terminals: `light`, `dark`, or `None` to
    /// follow Settings (ADR-475).
    TerminalThemeIs(Option<&'static str>),
    /// A monospaced font family's token for this agent's terminals, or `None`
    /// to follow Settings.
    TerminalFontIs(Option<&'static str>),
    /// *More fonts...*: opens the picker over every installed family.
    TerminalFontMore,

    Open,
    OpenInNewWindow,
    /// Open an Explore document in a new Main tab, even if one already shows it.
    OpenInNewTab,
    /// Open an Explore document in a new window.
    OpenDocumentInNewWindow,
    Rename,
    ChangeIconAndColor,
    /// Open the Profile settings page for the right-clicked Profile.
    ProfileSettings,
    Pin,
    Unpin,
    Export,
    Archive,
    Unarchive,
    Delete,
    RestoreWorkspace,
    /// A step up or down the workspace's Profile's own order (maintainers' decision 6).
    MoveWorkspaceUp,
    MoveWorkspaceDown,
    /// Parent of the *Move to Profile ▸* flyout: the Profiles this workspace
    /// could go to, snapshotted as the menu opens
    /// ([`set_workspace_menu_snapshot`]).
    MoveToProfile,
    /// One destination of that flyout. The move asks its own confirmation.
    MoveWorkspaceTo(koru_core::ProfileId),
    /// Put the workspace's id on the clipboard.
    CopyWorkspaceId,
    /// Copy the document's canonical `koru://doc/<id>` URL to the clipboard.
    CopyUrl,

    // ------------------------------------------------------------ attributes
    /// Parent of the attributes submenu on a library document (roadmap A2).
    Attributes,
    /// Open the tag chooser over the document's root node.
    AttributeTags,
    /// Open the accent color picker over the document's root node.
    AttributeColor,
    /// Open the due date grid over the document's root node (roadmap A3).
    AttributeDue,
    /// Open the priority picker over the document's root node (roadmap A4).
    AttributePriority,

    // ----------------------------------------------------------- the trash
    /// Open the **Move to…** picker for a library document.
    MoveTo,
    /// Multi-select form of [`MoveTo`] — counts the roots in the label.
    MoveNodesTo(usize),
    /// Move a document to the Trash. **Not destructive**: it is a move, it is
    /// undoable, and the toast that follows says so. Spelling it red would put
    /// it in the same register as *Delete permanently*, which is the one thing
    /// in this menu that cannot be taken back.
    MoveToTrash,
    MoveNodesToTrash(usize),
    /// File-selection spelling of the same reversible move.
    MoveFilesToTrash(usize),
    /// Parent of the export-format submenu.
    ExportAs,
    /// One registered export format's row, carrying the format's stable id.
    ExportFormat(&'static str),
    /// Materialize a temporary copy and ask the OS-associated application to
    /// open it.
    OpenFileInApp,
    /// Copy a workspace file to an explicitly selected destination.
    SaveFileAs,
    /// Create the file's attached note and open it. Shown for one file that
    /// has none.
    AddNote,
    /// Open the note the file already has. Shown for one file that has one.
    OpenNote,
    /// Save what was read out of the file to a text file — OCR TECHNICAL §9's
    /// debugging entry, **shown only with `KORU_READ_DEBUG=1`**, for one file
    /// under Explore → Files ([`explore_file_items`]).
    ViewExtractedText,
    /// *Read all pages* (OCR Plan 3.2, EXPERIENCE §4): read the rest of a
    /// file that stopped at the page limit. Shown for one file under Explore
    /// → Files where the Store offers it ([`explore_file_items`]).
    ReadAllPages,
    /// *Read again*: read one file's words once more. Shown where the Store
    /// offers it — the file has been read, or reading it failed.
    ReadAgain,
    ForceOcr,
    Restore,
    DeletePermanently,
    EmptyTrash,

    // ----------------------------------------------------------- the tasks
    // A task row's menu. Prefixed, because `Open` above already means a
    // workspace and `Restore` already means a binned document — a task is a
    // fourth subject and the bare names would collide.
    /// **Open this queue or list in a tab of its own.**
    ///
    /// The one row a bucket's menu has, and the first row a list's has. Its own
    /// action rather than [`OpenInNewTab`](Self::OpenInNewTab), whose word is
    /// plural because an Explore selection can be many documents; a rail row is
    /// always one page.
    RailOpenInNewTab,
    /// **Go to where the task is written, in a tab of its own.**
    ///
    /// The Tasks page's first row, and the whole of how somebody leaves it for
    /// the document — a whole-row click used to do this and now selects
    /// instead, so this is no longer a shortcut for the click but the gesture
    /// itself, named for where it goes rather than for what it does to a
    /// window.
    ///
    /// **It was two rows and is one.** *Go to origin* and *Open in new tab*
    /// were separate actions differing only in a `bool`, and in the ordinary
    /// case — the task's document already open in another tab — they did the
    /// same thing on screen, which is a menu telling you a lie about having a
    /// choice. The one row keeps the new tab, for the double click's reason:
    /// Back does not return you to a queue and a row, so a gesture that
    /// replaced the Tasks page would be a one-way door. The tab glyph on the
    /// row is what says so without a second sentence.
    ///
    /// Its own action rather than [`Open`](Self::Open) because
    /// [`label`](Self::label) is answered by the action alone, and *Open* is
    /// already the word for a workspace and for a binned document.
    TaskGoToOrigin,
    /// **Open the page of the list the row is in.** Offered on a queue page
    /// for a row that carries a membership, beside *View in origin*: the two
    /// are the places a row leads. The list chip on the row is the same door
    /// (finding 36).
    TaskGoToList,
    /// **Make a document for a page-made task**, in *View in origin*'s place
    /// on a row that has no origin: a page named *Notes* and the task's words,
    /// at the root of the workspace, with the task as its first paragraph —
    /// then open it there. `TaskCommand::CreateHome`.
    TaskCreateDocument,
    /// Run the canonical complete command over the row.
    TaskComplete,
    /// **Put this task on Today by hand**, whatever its due says, and take it
    /// off again. Two actions rather than one that flips, on
    /// [`TaskComplete`](Self::TaskComplete)/[`TaskReopen`](Self::TaskReopen)'s
    /// precedent: the menu is built from the row's state when it opens and
    /// frozen, so a row that relabelled itself between the press and the
    /// release is the thing that precedent exists to prevent.
    TaskPinToday,
    TaskUnpinToday,
    /// …and its other direction, on a row that is already done.
    TaskReopen,
    /// **Open the node, then open its due picker over it.** The picker is the
    /// editor's, and the editor needs the document — so this is one gesture
    /// spelled as *go there and act*, the same shape an Explore row's
    /// [`AttributeDue`](Self::AttributeDue) already has.
    ///
    /// The design draws the current value at the row's right-hand end. That is
    /// deliberately not here: [`MenuAction`] is `Copy`, a date is a `String`,
    /// and widening the enum to carry one would touch every menu in the window
    /// for a hint. The value is on the row's own chip a few pixels away.
    TaskDue,
    /// The same, for priority.
    TaskPriority,
    /// **Open the membership picker over the row**, which is a different shape
    /// from the two above and has to be: there is no editor picker for
    /// `koru.list` to go to, and there could not usefully be one — a list's
    /// values live in the workspace's system document rather than in the
    /// attribute registry, so `/attr` would offer the key with nothing behind
    /// it. The Tasks view opens its own chooser where the row is
    /// (`tasks_view::menu::ListPick`) and dispatches the ordinary task command.
    TaskList,
    // ----------------------------------------------------------- the lists
    // A rail list's menu. Prefixed, like the task and window rows above, and
    // here for a reason the collision alone does not cover: [`Rename`] carries
    // **F2** in its chord column, and F2 renames the document in front of you.
    // Borrowing the row would print a shortcut that does something else.
    /// Rename the list, in a field over the row it is already on.
    ListRename,
    /// Make a list inside this one: the row's hover `+`, reachable without a
    /// pointer.
    ListNewInside,
    /// Take a nested list out to the top level. Only on a list that is
    /// inside another.
    ListMoveToTop,
    /// Parent of the swatch submenu. No ellipsis: it opens rows rather than a
    /// picker, which is the difference `ExportAs` already draws.
    ListColor,
    /// One accent token's row, carrying the token itself — the same
    /// `AccentColor` string the list stores, never an index into the palette.
    ListSwatch(&'static str),
    /// Delete the list. **Behind the confirm** SPEC §8 asks for, because the
    /// memberships go with it and the tasks do not — which is a sentence worth
    /// reading before it happens rather than after.
    ListDelete,
    /// The page's `+`: show the note inline — or hide it, when `shown`. The
    /// words stay either way; this is the band, not the document.
    PageDescription {
        shown: bool,
    },
    /// The page's `+`: attach files from the computer as context.
    PageAttach,
    /// The page's `+`: link a document or file the workspace already has,
    /// picked with the `@` list.
    PageAddExisting,
    /// Take the file off the page. The file stays in the workspace's Files.
    DetachFromPage,

    /// Take the row off the Tasks list. **Behind the E-3 confirm**, because it
    /// clears the due date and the marker on somebody's paragraph and the
    /// paragraph itself stays — which is a sentence worth reading before it
    /// happens rather than after.
    TaskRemove,

    // --------------------------------------------------------- the window
    // Prefixed, because `Close`, `Pin` and `Unpin` above already mean a tab and
    // a workspace. A window is a third subject and the names would collide.
    /// Keep this window above the others.
    WindowAlwaysOnTop,
    /// Let it go back to the ordinary stacking order.
    WindowUnpinTop,
    /// Fill the left or right half of the monitor's work area.
    /// Opens the placement submenu. Acts on nothing itself. These four are
    /// only ever *built* behind `cfg(windows)` (the menu row below), so on
    /// other platforms they are matched but never constructed.
    #[cfg_attr(not(windows), allow(dead_code))]
    WindowArrange,
    #[cfg_attr(not(windows), allow(dead_code))]
    WindowSnapLeft,
    #[cfg_attr(not(windows), allow(dead_code))]
    WindowSnapRight,
    #[cfg_attr(not(windows), allow(dead_code))]
    WindowResetPosition,
    HeaderSettings,
    HeaderUpdates,
    /// The zoom row: a label and the three controls [`zoom_controls`] builds.
    /// Never chosen as a whole — see [`MenuAction::selectable`].
    HeaderZoom,
    HeaderTheme,
    /// Read-only development branch, at the bottom of the window menu.
    HeaderBranch,
    WindowTheme(theme::ThemePreference),
    /// What that row's `−`, `+` and `↺` do. **Not rows**: they are only ever
    /// reached by pressing a control, which is why nothing puts them in an
    /// item list. They are `MenuAction`s all the same, so a press still ends
    /// up in `run_menu_action` — the one place a menu choice takes effect.
    ZoomOut,
    ZoomIn,
    ZoomActualSize,
    /// Support: the Intercom chat in a window of its own, where *Help* used
    /// to sit (ADR-276).
    HeaderSupport,
    HeaderShortcuts,
    HeaderMobile,
    // ------------------------------------------------------------ help
    /// The Feedback tab. **The only feedback row** (the review's note): *Report
    /// a problem* was a second door to the same tab and went.
    HelpSendFeedback,
    /// Koru's repository on GitHub, in the browser, to star it.
    HelpStarOnGitHub,
    /// One of Koru's social accounts, in the browser.
    HelpSocial(Social),
    /// The internal session recorder: opens the setup modal
    /// (the internal session-recorder design). Only ever *built* behind the
    /// internal-and-Windows gate in [`window_items`]; a public build matches
    /// it but never constructs it — the `WindowArrange` pattern, with a
    /// runtime gate rather than a `cfg` one.
    HeaderStartRecording,
    /// What the row becomes while this window is recording: stops and
    /// finalizes. Same gate, same chord — the row is built at open time, so
    /// start and stop are two actions rather than one that relabels.
    HeaderStopRecording,
}

thread_local! {
    static PLUS_FILES: RefCell<(u64, Vec<(u64, koru_api_client::directory_roots::DirectoryTarget, String)>)> = const { RefCell::new((0, Vec::new())) };
    /// The look the session tab whose menu is open has, `(theme, font)` tokens,
    /// so its flyouts can mark the current choice: snapshotted as the menu
    /// opens, for the reason [`SESSION_PROJECT_NAMES`] is.
    static TERMINAL_LOOK: RefCell<(Option<String>, Option<String>)> =
        const { RefCell::new((None, None)) };
}

/// Record the look the menu about to open belongs to.
pub fn set_terminal_look_snapshot(look: (Option<String>, Option<String>)) {
    TERMINAL_LOOK.with(|cell| *cell.borrow_mut() = look);
}

pub(super) fn thread_items(picks: Vec<crate::bots::roster::threads::Pick>) -> Vec<MenuAction> {
    let mut items = Vec::new();
    for pick in picks {
        if let Some(MenuAction::ThreadPick(last)) = items.last()
            && last.selected.is_some() != pick.selected.is_some()
        {
            items.push(MenuAction::Divider);
        }
        items.push(MenuAction::ThreadPick(pick));
    }
    if !items.is_empty() {
        items.extend([MenuAction::Divider, MenuAction::ThreadDetails]);
    }
    items
}

/// The name of a folder's access for Bots and agents.
fn directory_access_value(write: bool) -> &'static str {
    use koru_i18n::{Key, t};
    t(
        crate::format::lang(),
        if write {
            Key::DirectoryMcpAccessReadWrite
        } else {
            Key::DirectoryMcpAccessRead
        },
    )
}

fn chat_filter_value(unread: bool) -> &'static str {
    use koru_i18n::{Key, t};
    t(
        crate::format::lang(),
        if unread {
            Key::InboxOnlyUnread
        } else {
            Key::QueueAll
        },
    )
}

thread_local! {
    static SESSION_PROJECT_NAMES: RefCell<Vec<(ProjectId, String)>> =
        const { RefCell::new(Vec::new()) };
    /// Why *Terminate* is refused for the session the open menu is about, or
    /// `None` when it can be taken — Koru Terminal's own sentence, snapshotted
    /// the same way, so [`disabled_reason`](MenuAction) can show it beside the
    /// dimmed row.
    static SESSION_TERMINATE_REFUSAL: RefCell<Option<&'static str>> = const { RefCell::new(None) };
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    static CLOUD_REFUSAL: RefCell<Option<&'static str>> = const { RefCell::new(None) };
    /// Why *Delete run* is dimmed, or `None` when it is offered — the same
    /// snapshot for the same reason: `disabled_reason` has no room for
    /// state, and the state here is a listing another process rewrites
    /// while the menu stands open.
    static RUN_DELETE_REFUSAL: RefCell<Option<&'static str>> = const { RefCell::new(None) };
    /// Why schedule management is refused for the schedule whose menu is
    /// open. Unlike the other refusal snapshots this includes a catalog name,
    /// so it owns the localized sentence rather than borrowing a static row.
    static SCHEDULE_MANAGE_REFUSAL: RefCell<Option<String>> = const { RefCell::new(None) };
    /// How many runs *Delete run* is about, snapshotted for
    /// `RUN_DELETE_REFUSAL`'s reason. One is the row's plain wording; more
    /// than one counts them, so the menu says what it will do before it is
    /// pressed rather than in the dialog afterwards.
    static RUN_DELETE_COUNT: RefCell<usize> = const { RefCell::new(1) };
    /// The same for *Delete chat*: how many chats the menu is about.
    static CHAT_DELETE_COUNT: RefCell<usize> = const { RefCell::new(1) };
    /// What the floor menu's *Trash* row counts.
    /// What the run whose pill was right-clicked has produced — one title per
    /// row, snapshotted when the menu opens for `SESSION_PROJECT_NAMES`'
    /// reason and one more: a run that is still working registers results
    /// while the menu is up, and a menu that relabelled itself between the
    /// press and the release would open whatever slid into that position.
    ///
    /// **Drawn, never logged.** A result's title is somebody's writing
    /// (standing requirement 7); it reaches this table to be painted and goes
    /// nowhere else.
    static RUN_PILL_RESULTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Snapshot what a run produced, so the pill's menu can name each result.
/// Called by the container as it opens the menu.
pub fn set_run_pill_results(titles: Vec<String>) {
    RUN_PILL_RESULTS.with(|cell| *cell.borrow_mut() = titles);
}

/// The rows a run pill's menu offers: one per result, or the one sentence
/// that says there are none. **Never an empty menu** — a panel that opens
/// with nothing in it reads as a bug rather than as an answer.
pub fn run_pill_items() -> Vec<MenuAction> {
    RUN_PILL_RESULTS.with(|cell| {
        let titles = cell.borrow();
        if titles.is_empty() {
            return vec![MenuAction::RunHasNoResults];
        }
        (0..titles.len()).map(MenuAction::OpenRunResult).collect()
    })
}

/// The title of one snapshotted result, for the row that opens it.
fn run_result_label(index: usize) -> String {
    RUN_PILL_RESULTS.with(|cell| cell.borrow().get(index).cloned().unwrap_or_default())
}

thread_local! {
    static RUNNING_SHELLS: RefCell<Vec<(SessionId, String)>> =
        const { RefCell::new(Vec::new()) };
    static RUNNING_AGENTS: RefCell<Vec<(SessionId, String)>> =
        const { RefCell::new(Vec::new()) };
}

thread_local! {
    /// The names a *Forward to* menu's rows read, by the Bot's or the
    /// chat's id: snapshotted as the menu opens, as the session menu's are.
    static FORWARD_NAMES: RefCell<Vec<(uuid::Uuid, String)>> = const { RefCell::new(Vec::new()) };
}

/// The side of the face a *Forward to* menu's Bot row leads with: its
/// row's text height, so the row keeps the menu's own height.
pub(crate) fn forward_face_side() -> f32 {
    theme::text_metrics::SM.line_height
}

/// Snapshot the *Forward to* menu's names.
pub fn set_forward_names(names: Vec<(uuid::Uuid, String)>) {
    FORWARD_NAMES.with(|cell| *cell.borrow_mut() = names);
}

fn forward_name(id: uuid::Uuid) -> String {
    FORWARD_NAMES.with(|cell| {
        cell.borrow()
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, name)| name.clone())
            .unwrap_or_default()
    })
}

/// How many recent chats a menu offers.
pub const RECENT_CHATS_MAX: usize = crate::taskbar::RECENT_MAX;

/// Snapshot the running sessions the *Shell* and *Agents* flyouts list. Called
/// as the menu opens, so a flyout opened a moment later still names what was
/// true then.
pub fn set_running_sessions(shells: Vec<(SessionId, String)>, agents: Vec<(SessionId, String)>) {
    RUNNING_SHELLS.with(|cell| *cell.borrow_mut() = shells);
    RUNNING_AGENTS.with(|cell| *cell.borrow_mut() = agents);
}

thread_local! {
    /// The coding agents turned off on this machine (Settings → Coding →
    /// Agent providers), by agent key. Their rows leave the *Agents* flyout
    /// wherever it opens; a session already running keeps its *Active* row.
    static HIDDEN_AGENTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Record the agents turned off, for the next agent menu to leave out.
pub fn set_hidden_agents(keys: Vec<String>) {
    HIDDEN_AGENTS.with(|cell| *cell.borrow_mut() = keys);
}

thread_local! {
    /// The order the coding agents are listed in (Agent providers), every
    /// agent named; the *Agents* flyout lists its rows in it.
    static AGENT_ORDER: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Record the agents' order, for the next agent menu to follow.
pub fn set_agent_order(keys: Vec<String>) {
    AGENT_ORDER.with(|cell| *cell.borrow_mut() = keys);
}

thread_local! {
    /// The presence probe's latest answer, by `built_in_profiles()` index —
    /// `None` until the first probe has answered. The window hands it over
    /// when an agent menu opens and again whenever a fresh answer lands, so a
    /// flyout opened a moment after its parent already reads the new answer.
    static PROFILE_PRESENCE: RefCell<Option<Vec<bool>>> = const { RefCell::new(None) };
}

/// Record the presence probe's answer, for the next agent menu to leave out
/// the agents this machine does not have.
pub fn set_profile_presence(presence: Option<Vec<bool>>) {
    PROFILE_PRESENCE.with(|cell| *cell.borrow_mut() = presence);
}

/// **Whether the probe has said this agent's program is not here.** An
/// *Agents* flyout lists only what it can launch (product decision,
/// 2026-11-05): a row that can only say *Not installed* is clutter there,
/// and installing is *Manage…*'s job (Settings → Agent providers).
///
/// `false` before any answer, so the menu a person opens at launch is the
/// full list rather than empty; the probe is a `PATH` walk that lands within
/// milliseconds, and the window rebuilds an open flyout when it does
/// (`MainView::refresh_open_agent_flyout`). A shell is never left out — a
/// missing one still dims with its note, which is Koru Terminal's rule.
fn agent_missing(index: usize) -> bool {
    PROFILE_PRESENCE.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|rows| !rows.get(index).copied().unwrap_or(false))
    })
}

/// Whether a built-in profile is an agent turned off on this machine.
fn agent_hidden(profile: &koru_session_profiles::LaunchProfile) -> bool {
    profile
        .label
        .agent_key()
        .is_some_and(|key| HIDDEN_AGENTS.with(|cell| cell.borrow().iter().any(|off| off == key)))
}

thread_local! {
    /// The Profiles the open workspace menu's *Move to Profile ▸* flyout
    /// offers, and the reason each of its dimmed rows gives — snapshotted as
    /// the menu opens, for `SESSION_PROJECT_NAMES`' reason: a row's label and
    /// its reason come from state [`MenuAction::label`] cannot reach.
    static WORKSPACE_DESTINATIONS: RefCell<Vec<(koru_core::ProfileId, String)>> =
        const { RefCell::new(Vec::new()) };
    static WORKSPACE_REFUSALS: RefCell<Vec<(MenuAction, String)>> =
        const { RefCell::new(Vec::new()) };
}

/// Snapshot what the workspace menu about to open needs: where the workspace
/// could be moved, and why each of its dimmed rows is dimmed. Called by the
/// container as it opens the menu, every time, so no other workspace's
/// answers survive into it.
pub fn set_workspace_menu_snapshot(
    destinations: Vec<(koru_core::ProfileId, String)>,
    refusals: Vec<(MenuAction, String)>,
) {
    WORKSPACE_DESTINATIONS.with(|cell| *cell.borrow_mut() = destinations);
    WORKSPACE_REFUSALS.with(|cell| *cell.borrow_mut() = refusals);
}

fn workspace_destination_name(id: koru_core::ProfileId) -> String {
    WORKSPACE_DESTINATIONS.with(|cell| {
        cell.borrow()
            .iter()
            .find(|(profile, _)| *profile == id)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| "Profile".to_owned())
    })
}

/// The *Move to Profile ▸* flyout: every other Profile, in the order the
/// controller lists them.
fn workspace_destination_items() -> Vec<MenuAction> {
    WORKSPACE_DESTINATIONS.with(|cell| {
        cell.borrow()
            .iter()
            .map(|(id, _)| MenuAction::MoveWorkspaceTo(*id))
            .collect()
    })
}

/// **Only rows no other menu has.** *Rename…* is on the tab and project menus
/// too, and the snapshot outlives the workspace menu, so a workspace's reason
/// must not turn up beside somebody else's dimmed row.
fn workspace_menu_refusal(action: MenuAction) -> Option<String> {
    if matches!(action, MenuAction::Rename) {
        return None;
    }
    WORKSPACE_REFUSALS.with(|cell| {
        cell.borrow()
            .iter()
            .find(|(row, _)| *row == action)
            .map(|(_, reason)| reason.clone())
    })
}

pub fn set_session_project_names(names: Vec<(ProjectId, String)>) {
    SESSION_PROJECT_NAMES.with(|cell| *cell.borrow_mut() = names);
}

/// Snapshot why *Delete run* is refused for the runs the menu is about.
pub fn set_run_delete_refusal(reason: Option<&'static str>) {
    RUN_DELETE_REFUSAL.with(|cell| *cell.borrow_mut() = reason);
}

/// Snapshot how many chats *Delete chat* is about, so the row can count them.
pub fn set_chat_delete_count(count: usize) {
    CHAT_DELETE_COUNT.with(|cell| *cell.borrow_mut() = count.max(1));
}

/// Snapshot how many runs *Delete run* is about, so the row can count them.
pub fn set_run_delete_count(count: usize) {
    RUN_DELETE_COUNT.with(|cell| *cell.borrow_mut() = count.max(1));
}

/// Snapshot why *Terminate* is refused for the session the menu is about.
pub fn set_session_terminate_refusal(reason: Option<&'static str>) {
    SESSION_TERMINATE_REFUSAL.with(|cell| *cell.borrow_mut() = reason);
}

/// Snapshot the selected Bot's connection state when its menu opens.
#[cfg(all(windows, feature = "cloud-bot-preview"))]
pub(super) fn set_cloud_refusal(reason: Option<&'static str>) {
    CLOUD_REFUSAL.with(|cell| *cell.borrow_mut() = reason);
}

/// Snapshot the owner-specific refusal shown beside a remote schedule's
/// disabled management rows. `None` means this device owns the schedule.
pub fn set_schedule_manage_refusal(reason: Option<String>) {
    SCHEDULE_MANAGE_REFUSAL.with(|cell| *cell.borrow_mut() = reason);
}

/// The snapshotted name for a project id, or a plain fallback for one the
/// snapshot does not hold (the catalog moved under an open menu).
fn session_project_name(id: ProjectId) -> String {
    SESSION_PROJECT_NAMES.with(|cell| {
        cell.borrow()
            .iter()
            .find(|(project, _)| *project == id)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| "Project".to_owned())
    })
}

/// The *Move to project ▸* flyout: *No project* first — the value the wire
/// takes to move a session out of every project — then each snapshotted
/// project. The current project is dimmed by the container's enabled mask, not
/// omitted, so the check is the explanation (Koru Terminal's `destination_rows`).
fn session_project_items() -> Vec<MenuAction> {
    let mut items = vec![MenuAction::SessionAssignProject(None)];
    SESSION_PROJECT_NAMES.with(|cell| {
        for (id, _) in cell.borrow().iter() {
            items.push(MenuAction::SessionAssignProject(Some(*id)));
        }
    });
    items
}

impl MenuAction {
    /// Whether this build shows the surface the row belongs to
    /// (`koru_features`, guide/contributing/FEATURE-FLAGS.md).
    ///
    /// **Every menu passes through [`shown`]** as [`ContextMenu`] is built, and
    /// `MainView::run_menu_action` refuses a hidden action as well, so a row
    /// cannot be reached by an index that outlived a filter. Shell rows and
    /// shell sessions are never hidden; agent ones are with agents.
    pub fn shown_in_product(self) -> bool {
        use koru_features as f;
        match self {
            // Agents (shell sessions stay).
            Self::NewAgent | Self::ActiveAgents | Self::ManageAgents => f::agents(),
            // Koru Projects: project, worktree, and Chat/Terminal UI switch actions.
            Self::SetProjectFolder
            | Self::DeleteProject
            | Self::CodeNewWorktree
            | Self::CodeRemoveWorktree
            | Self::CodeNewSession
            | Self::CodeOpenTerminalHere
            | Self::CodeShowInFolder
            | Self::CodeCopyPath
            | Self::CodeViewInGitHub
            | Self::CodeResetWorktreeOrder
            | Self::CodeResetSessionOrder
            | Self::CodeHideInactiveWorktrees(_)
            | Self::CodeCollapseAll
            | Self::CodeExpandAll
            | Self::SwitchToChatUi
            | Self::SwitchToTerminalUi => f::code(),
            Self::TerminalProfile(index) => {
                f::agents()
                    || built_in_profiles()
                        .into_iter()
                        .nth(index)
                        .is_none_or(|profile| profile.kind != ProfileKind::Agent)
            }
            Self::AssignTask | Self::AssignDocument | Self::Assignment(_) | Self::ViewMetrics => {
                f::bots()
            }
            // Koru AI chat, with the runs and schedules Delegate has made —
            // those keep their menus whether or not a new one can be started.
            Self::OpenInChat
            | Self::ForwardToBot(_)
            | Self::ForwardToChat(_)
            | Self::DeleteAiChat
            | Self::RenameAiChat
            | Self::PinAiChat
            | Self::UnpinAiChat
            | Self::OpenRunResult(_)
            | Self::RunHasNoResults
            | Self::DeleteRun
            | Self::ScheduleRename
            | Self::ScheduleEdit
            | Self::SchedulePause
            | Self::ScheduleResume
            | Self::ScheduleDelete => f::ai(),
            // The Tasks view: its rows, its rail, its lists — and the
            // priority attribute, whose only reader is the Tasks view. Due
            // stays: it still makes a task.
            Self::RailOpenInNewTab
            | Self::TaskGoToOrigin
            | Self::TaskGoToList
            | Self::TaskCreateDocument
            | Self::TaskComplete
            | Self::TaskPinToday
            | Self::TaskUnpinToday
            | Self::TaskReopen
            | Self::TaskDue
            | Self::TaskPriority
            | Self::TaskList
            | Self::TaskRemove
            | Self::ListRename
            | Self::ListNewInside
            | Self::ListMoveToTop
            | Self::ListColor
            | Self::ListSwatch(_)
            | Self::ListDelete
            | Self::PageDescription { .. }
            | Self::PageAttach
            | Self::PageAddExisting
            | Self::DetachFromPage
            | Self::AttributePriority => f::tasks(),
            // Socials authoring (the Agent's publisher runs regardless).
            Self::NewSocialPost => f::socials(),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Self::RouteGrokChat
            | Self::TestPodCheckout
            | Self::RouteLocalVm
            | Self::MoveLocal
            | Self::MoveAllBots { .. }
            | Self::MoveSelectedBots { .. }
            | Self::SwitchCloudMode { .. }
            | Self::ControlCloud => crate::bots::cloud_enabled(),
            _ => true,
        }
    }

    pub fn label(self) -> Cow<'static, str> {
        match self {
            MenuAction::Assignment(verb) => return verb.label(),
            MenuAction::RailView { mode, .. } => {
                return Cow::Borrowed(mode.label_in(crate::format::lang()));
            }
            MenuAction::SelectionHeader(count) => {
                return Cow::Owned(if count == 1 {
                    "1 Document".into()
                } else {
                    format!("{count} Documents")
                });
            }
            MenuAction::MoveNodesToTrash(_) => return Cow::Borrowed("Move to trash"),
            MenuAction::ReadAllPages => {
                return Cow::Borrowed(koru_workspace_host::reading_requests::label(
                    koru_workspace_host::reading_requests::ReadRequestKind::ReadAll,
                    crate::format::lang(),
                ));
            }
            MenuAction::ReadAgain => {
                return Cow::Borrowed(koru_workspace_host::reading_requests::label(
                    koru_workspace_host::reading_requests::ReadRequestKind::ReadAgain,
                    crate::format::lang(),
                ));
            }
            // The token as it is written in the swatch set, with its first
            // letter raised. One source, so a colour added to `ACCENT_TOKENS`
            // gets a row here without a second table to keep in step.
            MenuAction::ListSwatch(token) => return Cow::Owned(color_label(token)),
            MenuAction::TerminalTheme => return Cow::Borrowed("Terminal theme"),
            MenuAction::TerminalFont => return Cow::Borrowed("Terminal font"),
            MenuAction::TerminalFontMore => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::SettingsMoreFonts,
                ));
            }
            MenuAction::TerminalThemeIs(token) => {
                let name = match token {
                    None => "Default (Settings)",
                    Some("light") => "Light",
                    Some("dark") => "Dark",
                    Some(other) => other,
                };
                return Cow::Borrowed(name);
            }
            MenuAction::TerminalFontIs(token) => {
                let name = match token {
                    None => "Default (Settings)".to_owned(),
                    Some(token) => koru_draw::theme::FontChoice::parse(token)
                        .label()
                        .to_owned(),
                };
                return Cow::Owned(name);
            }
            MenuAction::MoveFilesToTrash(count) => {
                return Cow::Owned(format!("Move {count} to trash"));
            }
            // The result's own name, as the run registered it.
            MenuAction::OpenRunResult(index) => return Cow::Owned(run_result_label(index)),
            // The run views' own sentence for a run that registered nothing,
            // so the pill and the run say the same thing.
            MenuAction::RunHasNoResults => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::RunResultNone,
                ));
            }
            MenuAction::Divider => "",
            MenuAction::Move => koru_i18n::t(crate::format::lang(), koru_i18n::Key::LchMoveToSplit),
            MenuAction::MoveToSplit(side) => koru_i18n::t(
                crate::format::lang(),
                match side {
                    koru_editor::SplitSide::Up => koru_i18n::Key::LchSideUp,
                    koru_editor::SplitSide::Right => koru_i18n::Key::LchSideRight,
                    koru_editor::SplitSide::Down => koru_i18n::Key::LchSideDown,
                    koru_editor::SplitSide::Left => koru_i18n::Key::LchSideLeft,
                },
            ),
            MenuAction::LibraryAddDocument => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::LibraryAddDocument)
            }
            MenuAction::LibraryAddFolder => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::LibraryAddFolder)
            }
            MenuAction::LibraryAddExternalFolder => koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::LibraryAddExternalFolder,
            ),
            MenuAction::DirectoryNewFile => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::DirectoryNewFile)
            }
            MenuAction::DirectoryNewFolder => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::DirectoryNewFolder)
            }
            MenuAction::DirectoryRename => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::DirectoryRenameEntry)
            }
            MenuAction::DirectoryRecycle => koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::DirectoryMoveToRecycleBin,
            ),
            MenuAction::DirectoryReveal => super::directory_roots::reveal_label(),
            MenuAction::DirectoryRemoveHint => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::DirectoryRemoveHint)
            }
            MenuAction::DirectoryRemove => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::DirectoryRemove)
            }
            MenuAction::DirectoryMutationUnavailable => koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::DirectoryMutationUnavailable,
            ),
            MenuAction::NewShell => "Shell",
            MenuAction::NewAgent => "Agents",
            MenuAction::ManageAgents => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::MenuManageAgents)
            }
            MenuAction::ActiveShells | MenuAction::ActiveAgents => "Active",
            MenuAction::TerminalProfile(index) => {
                return Cow::Owned(terminal_profile_label(index));
            }
            MenuAction::AssignDocument | MenuAction::AssignTask => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::AssignToBot,
                ));
            }
            MenuAction::OpenRunningSession(id) => {
                return Cow::Owned(plus_running_title(id));
            }
            MenuAction::OpenInChat => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::DocumentOpenInChat)
            }
            // The same words the file's banner buttons say.
            MenuAction::File(action) => crate::notepad_view::action_label(action),
            MenuAction::NewSocialPost => {
                koru_i18n::socials::t(crate::format::lang(), koru_i18n::socials::Key::NewPost)
            }
            MenuAction::RoomPanel(command) => {
                use crate::bots::view::context_library::room::Command::*;
                let key = match command {
                    Inspect(bot) | Invite(bot) => return Cow::Owned(forward_name(bot.as_uuid())),
                    MakeLeader(..) => koru_i18n::Key::RoomMakeLeader,
                    Remove(..) => koru_i18n::Key::RoomRemoveMember,
                    ConfirmRemove(chat, bot) => {
                        return Cow::Owned(koru_i18n::fill(
                            koru_i18n::t(crate::format::lang(), koru_i18n::Key::RoomRemoveConfirm),
                            &[&forward_name(bot.as_uuid()), &forward_name(chat.as_uuid())],
                        ));
                    }
                    CancelRemove => koru_i18n::Key::BotsDialogCancel,
                    Rename => koru_i18n::Key::ThreadRename,
                    Add => koru_i18n::Key::RoomPaneAdd,
                    _ => koru_i18n::Key::RoomDetails,
                };
                return Cow::Borrowed(koru_i18n::t(crate::format::lang(), key));
            }
            MenuAction::ForwardToBot(bot) => {
                return Cow::Owned(forward_name(bot.as_uuid()));
            }
            MenuAction::ForwardToChat(chat) => {
                return Cow::Owned(forward_name(chat.as_uuid()));
            }
            // The i18n rows Koru Terminal's tree menu already owns; nothing
            // new lands in i18n.
            MenuAction::SetProjectFolder => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::TerminalChangeFolder,
                ));
            }
            MenuAction::DeleteProject => {
                return Cow::Borrowed(koru_i18n::code::t(
                    crate::format::lang(),
                    koru_i18n::code::Key::RemoveProject,
                ));
            }
            MenuAction::CodeNewWorktree => {
                return Cow::Borrowed(koru_i18n::code::t(
                    crate::format::lang(),
                    koru_i18n::code::Key::NewWorktree,
                ));
            }
            MenuAction::CodeRemoveWorktree => {
                return Cow::Borrowed(koru_i18n::code::t(
                    crate::format::lang(),
                    koru_i18n::code::Key::RemoveWorktree,
                ));
            }
            MenuAction::CodeNewSession => return Cow::Borrowed("New session"),
            MenuAction::CodeOpenTerminalHere => return Cow::Borrowed("Open terminal here"),
            MenuAction::CodeShowInFolder => return Cow::Borrowed("Show in folder"),
            MenuAction::CodeCopyPath => return Cow::Borrowed("Copy path"),
            MenuAction::CodeViewInGitHub => return Cow::Borrowed("View in GitHub"),
            MenuAction::CodeResetWorktreeOrder => {
                return Cow::Borrowed(koru_i18n::code::t(
                    crate::format::lang(),
                    koru_i18n::code::Key::ResetWorktreeOrder,
                ));
            }
            MenuAction::CodeResetSessionOrder => {
                return Cow::Borrowed(koru_i18n::code::t(
                    crate::format::lang(),
                    koru_i18n::code::Key::ResetSessionOrder,
                ));
            }
            MenuAction::CodeHideInactiveWorktrees(_) => {
                return Cow::Borrowed(koru_i18n::code::t(
                    crate::format::lang(),
                    koru_i18n::code::Key::HideInactiveWorktrees,
                ));
            }
            MenuAction::CodeCollapseAll => return Cow::Borrowed("Collapse all"),
            MenuAction::CodeExpandAll => return Cow::Borrowed("Expand all"),
            MenuAction::RenameAiChat => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::ScheduleRename,
                ));
            }
            MenuAction::PinAiChat => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::ChatsPin,
                ));
            }
            MenuAction::UnpinAiChat => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::ChatsUnpin,
                ));
            }
            MenuAction::EditBotIdentity => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsEditIdentity,
                ));
            }
            MenuAction::EditBotRole => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsEditRole,
                ));
            }
            MenuAction::MoveBotFolder => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsMoveFolder,
                ));
            }
            MenuAction::SwitchBotModel => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsSwitchModel,
                ));
            }
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::RouteGrokChat => "Move to cloud",
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::TestPodCheckout => "Test Pod checkout",
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::RouteLocalVm => "Run in local VM",
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::MoveLocal => "Move local",
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::MoveAllBots { local: true } => "Move all bots to this device",
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::MoveAllBots { local: false } => "Move all bots to the cloud",
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::MoveSelectedBots { local: true, count } => {
                if count == 0 {
                    return Cow::Borrowed("Move to this device");
                }
                let unit = if count == 1 { "bot" } else { "bots" };
                return Cow::Owned(format!("Move {count} {unit} to this device"));
            }
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::MoveSelectedBots {
                local: false,
                count,
            } => {
                if count == 0 {
                    return Cow::Borrowed("Move to the cloud");
                }
                let unit = if count == 1 { "bot" } else { "bots" };
                return Cow::Owned(format!("Move {count} {unit} to the cloud"));
            }
            MenuAction::BotsStartRoom => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsStartRoom,
                ));
            }
            MenuAction::SetSelectedRoutines { enabled, count } => {
                let base = koru_i18n::t(
                    crate::format::lang(),
                    if enabled {
                        koru_i18n::Key::BotsEnableRoutines
                    } else {
                        koru_i18n::Key::BotsPauseRoutines
                    },
                );
                return if count > 0 {
                    Cow::Owned(format!("{base} ({count})"))
                } else {
                    Cow::Borrowed(base)
                };
            }
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::SwitchCloudMode { light: true } => "Downgrade to Light",
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::SwitchCloudMode { light: false } => "Upgrade to Desktop",
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::ControlCloud => "Take control",
            MenuAction::BotSettings | MenuAction::BotSettingsPage(_) => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsSettings,
                ));
            }
            MenuAction::PauseBot => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsMenuPause,
                ));
            }
            MenuAction::ResumeBot => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsMenuResume,
                ));
            }
            MenuAction::Inbox(command) => {
                return Cow::Borrowed(koru_i18n::t(crate::format::lang(), command.label()));
            }
            MenuAction::Room(action) => {
                use koru_i18n::Key;
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    match action {
                        RoomAction::Archive(_) => Key::BotsArchiveConfirm,
                        RoomAction::Unarchive(..) => Key::BotsUnarchive,
                        RoomAction::Trash(_) => Key::BotsTrashConfirm,
                        RoomAction::Cancel => Key::BotsDialogCancel,
                    },
                ));
            }
            MenuAction::BotNewConversation => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsNewConversation,
                ));
            }
            MenuAction::BotViewAllThreads => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsViewAllThreads,
                ));
            }
            MenuAction::BotDownloadDiagnostics => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsDownloadDiagnostics,
                ));
            }
            MenuAction::BotMetrics => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::MetricsTitle,
                ));
            }
            MenuAction::ThreadCommand(_, words) | MenuAction::BotTeamPause(words) => {
                return Cow::Borrowed(koru_i18n::t(crate::format::lang(), words));
            }
            MenuAction::EditPickedRoutine(_) => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::RoutineEditorHeading,
                ));
            }
            MenuAction::ThreadPick(pick) => {
                let mut label = pick.label();
                if pick.routine {
                    label.push_str(" · ");
                    label.push_str(koru_i18n::t(
                        crate::format::lang(),
                        koru_i18n::Key::BotsRoutine,
                    ));
                }
                if pick.unread {
                    label.push_str(" · ");
                    label.push_str(koru_i18n::t(
                        crate::format::lang(),
                        koru_i18n::Key::ChatsStatusUnread,
                    ));
                }
                return Cow::Owned(label);
            }
            MenuAction::ThreadDetails => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::ThreadBotDetails,
                ));
            }
            MenuAction::ChatStatus(unread) => {
                let status =
                    koru_i18n::t(crate::format::lang(), koru_i18n::Key::TerminalDetailStatus);
                return Cow::Owned(format!("{status}, {}", chat_filter_value(unread)));
            }
            MenuAction::ChatUnread { unread, .. } => {
                return Cow::Borrowed(chat_filter_value(unread));
            }
            // Spoken whole: the row and the choice in force.
            MenuAction::DirectoryMcpAccess(write) => {
                let name = koru_i18n::t(crate::format::lang(), koru_i18n::Key::DirectoryMcpAccess);
                return Cow::Owned(format!("{name}, {}", directory_access_value(write)));
            }
            MenuAction::DirectoryMcpAccessIs { write, .. } => {
                return Cow::Borrowed(directory_access_value(write));
            }
            MenuAction::ShowBotBubble(key) => {
                return Cow::Owned(crate::bots::roster::threads::published_label(key));
            }
            MenuAction::FloatChat(koru_i18n::Key::SmallChatFloat) => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::FloatChatOpen,
                ));
            }
            MenuAction::FloatChat(word) | MenuAction::ChatList(word) => {
                return Cow::Borrowed(koru_i18n::t(crate::format::lang(), word));
            }
            MenuAction::ChatsWindow => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::ChatsOpenWindow,
                ));
            }
            MenuAction::BotRooms => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::RoomPaneRooms,
                ));
            }
            MenuAction::ManageCloudSubscription => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsMenuManageCloudSubscription,
                ));
            }
            MenuAction::BotArchived(_) => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsMenuShowArchived,
                ));
            }
            MenuAction::OpenTrash => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::WorkspacesTrash,
                ));
            }
            MenuAction::ArchiveBot => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsArchiveConfirm,
                ));
            }
            MenuAction::RoutineRunNow => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsRoutineRunNow,
                ));
            }
            MenuAction::RoutineEdit => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::RoutineEditorHeading,
                ));
            }
            MenuAction::RoutineAccess => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::RoutineAccessHeading,
                ));
            }
            MenuAction::RoutineDelete => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::RoutineDeleteAction,
                ));
            }
            MenuAction::TrashBot => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsTrashConfirm,
                ));
            }
            MenuAction::UnarchiveBot => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsUnarchive,
                ));
            }
            MenuAction::ViewMetrics => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::MetricsView,
                ));
            }
            MenuAction::TrashBotConversation => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::BotsTrashConversation,
                ));
            }
            MenuAction::DeleteAiChat => {
                let lang = crate::format::lang();
                let count = CHAT_DELETE_COUNT.with(|cell| *cell.borrow());
                if count <= 1 {
                    return Cow::Borrowed(koru_i18n::t(lang, koru_i18n::Key::ChatsDelete));
                }
                // The row says how many, the way *Delete run* does (the
                // review's note: delete several chats as several documents).
                return Cow::Owned(koru_i18n::fill(
                    koru_i18n::t(lang, koru_i18n::Key::ChatsDeleteMany),
                    &[&koru_i18n::number::decimal(lang, count as u64)],
                ));
            }
            MenuAction::DeleteRun => {
                let lang = crate::format::lang();
                let count = RUN_DELETE_COUNT.with(|cell| *cell.borrow());
                if count <= 1 {
                    return Cow::Borrowed(koru_i18n::t(lang, koru_i18n::Key::RunDelete));
                }
                // **The row says how many.** A menu raised on four selected
                // runs whose one verb read *Delete run* would be a promise
                // about one of them.
                return Cow::Owned(koru_i18n::fill(
                    koru_i18n::t(lang, koru_i18n::Key::RunDeleteMany),
                    &[&koru_i18n::number::decimal(lang, count as u64)],
                ));
            }
            // The session menu reuses Koru Terminal's i18n keys, so the two
            // trees say the same words (Q-E7 P8).
            MenuAction::SessionOpenInNewTab => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::TerminalOpenInNewTab,
                ));
            }
            MenuAction::SessionMoveToNewWindow => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::TerminalPopOut,
                ));
            }
            MenuAction::SessionMoveToProject => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::TerminalMoveToProject,
                ));
            }
            MenuAction::SessionAssignProject(None) => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::TerminalMoveOutOfProject,
                ));
            }
            MenuAction::SessionAssignProject(Some(id)) => {
                return Cow::Owned(session_project_name(id));
            }
            MenuAction::MoveWorkspaceTo(profile) => {
                return Cow::Owned(workspace_destination_name(profile));
            }
            MenuAction::SessionTerminate => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::TerminalTerminate,
                ));
            }
            // No ellipsis after the word (the user, 2026-12-03).
            MenuAction::ImportAs => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::LauncherImport)
            }
            MenuAction::ImportFiles => "Import files",
            MenuAction::RescanAllFiles => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::FilesRescanAll)
            }
            MenuAction::ImportFormat(id) => {
                koru_workspace_host::formats::import_menu_name(id, crate::format::lang())
                    .unwrap_or(id)
            }
            MenuAction::PopOut => "Move to new window",
            MenuAction::InstallMcp => "Install Koru MCP",
            MenuAction::UninstallMcp => "Remove Koru MCP",
            MenuAction::Close => "Close",
            MenuAction::CloseOthers => "Close other tabs",
            MenuAction::CloseLeft => "Close tabs to the left",
            MenuAction::CloseRight => "Close tabs to the right",
            MenuAction::CloseAll => "Close all tabs",
            MenuAction::PinTab => "Pin tab",
            MenuAction::UnpinTab => "Unpin",
            MenuAction::ShowTabTitle => "Show title",
            MenuAction::HideTabTitle => "Hide title",
            MenuAction::SwitchToChatUi => "Switch to chat UI",
            MenuAction::SwitchToTerminalUi => "Switch to terminal UI",
            MenuAction::RevealInExplore => "Reveal in Explore",
            MenuAction::Open => "Open",
            MenuAction::OpenInNewWindow => "Open in new window",
            // Multi-select puts the count in [`SelectionHeader`]; the row stays
            // short. "Tabs" is honest for one or many — each open is its own tab.
            MenuAction::OpenInNewTab => "Open in new tabs",
            MenuAction::OpenDocumentInNewWindow => "Open in a new window",
            // One word for every row that renames — a file, a workspace, a
            // chat, a schedule — so it is one key in every language.
            MenuAction::Rename | MenuAction::ScheduleRename | MenuAction::ListRename => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::ScheduleRename,
                ));
            }
            MenuAction::ScheduleEdit => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::ScheduleEdit,
                ));
            }
            MenuAction::SchedulePause => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::SchedulePause,
                ));
            }
            MenuAction::ScheduleResume => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::ScheduleResume,
                ));
            }
            MenuAction::ScheduleDelete => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::ScheduleDelete,
                ));
            }
            MenuAction::ChangeIconAndColor => "Change icon & color",
            MenuAction::ProfileSettings => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::SettingsTab)
            }
            MenuAction::Pin => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::PinToRail,
                ));
            }
            MenuAction::Unpin => {
                return Cow::Borrowed(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::UnpinFromRail,
                ));
            }
            MenuAction::Export => "Export backup",
            MenuAction::Archive => "Archive workspace",
            MenuAction::Unarchive => "Unarchive workspace",
            MenuAction::RestoreWorkspace => "Restore workspace",
            MenuAction::Delete => "Delete workspace",
            MenuAction::MoveWorkspaceUp => "Move up",
            MenuAction::MoveWorkspaceDown => "Move down",
            MenuAction::MoveToProfile => "Move to profile",
            MenuAction::CopyWorkspaceId => "Copy ID",
            MenuAction::CopyUrl => "Copy URL",
            MenuAction::Attributes => "Attributes",
            MenuAction::AttributeTags => "Tags",
            MenuAction::AttributeColor => "Color",
            MenuAction::AttributeDue => "Due",
            MenuAction::AttributePriority => "Priority",
            MenuAction::MoveTo => "Move to",
            MenuAction::MoveNodesTo(_) => "Move to",
            MenuAction::MoveToTrash => "Move to trash",
            MenuAction::ExportAs => "Export",
            MenuAction::ExportFormat(id) => koru_workspace_host::formats::export_descriptor(id)
                .map(|descriptor| descriptor.name)
                .unwrap_or(id),
            MenuAction::OpenFileInApp => "Open in app",
            MenuAction::SaveFileAs => "Save as",
            MenuAction::AddNote => "Add note",
            MenuAction::ForceOcr => koru_workspace_host::reading_requests::label(
                koru_workspace_host::reading_requests::ReadRequestKind::ForceOcr,
                crate::format::lang(),
            ),
            MenuAction::ViewExtractedText => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::ReadingViewText)
            }
            MenuAction::OpenNote => "Open note",
            MenuAction::Restore => "Restore",
            MenuAction::DeletePermanently => "Delete permanently",
            MenuAction::EmptyTrash => "Empty Trash",
            MenuAction::RailOpenInNewTab => "Open in new tab",
            MenuAction::TaskGoToOrigin => "Open document",
            MenuAction::TaskGoToList => "Go to list",
            MenuAction::TaskCreateDocument => "Add document",
            MenuAction::TaskComplete => "Complete",
            MenuAction::TaskPinToday => "Add to Today",
            MenuAction::TaskUnpinToday => "Remove from Today",
            MenuAction::TaskReopen => "Reopen",
            MenuAction::TaskDue => "Due",
            MenuAction::TaskPriority => "Priority",
            MenuAction::TaskList => "List",
            MenuAction::ListNewInside => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::TaskListNewInside)
            }
            MenuAction::ListMoveToTop => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::TaskListMoveToTop)
            }
            MenuAction::ListColor => "Color",
            MenuAction::ListDelete => "Delete list",
            MenuAction::PageDescription { shown: false } => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::PageShowInline)
            }
            MenuAction::PageDescription { shown: true } => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::PageHideInline)
            }
            MenuAction::PageAttach => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::PageAttachFile)
            }
            MenuAction::PageAddExisting => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::PageLinkExisting)
            }
            MenuAction::DetachFromPage => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::PageDetach)
            }
            MenuAction::TaskRemove => "Remove from Tasks",
            MenuAction::WindowAlwaysOnTop | MenuAction::WindowUnpinTop => koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::TerminalWindowAlwaysOnTop,
            ),
            MenuAction::WindowArrange => "Arrange Window",
            MenuAction::WindowSnapLeft => "Snap Left",
            MenuAction::WindowSnapRight => "Snap Right",
            MenuAction::WindowResetPosition => "Reset Window Position",
            MenuAction::HeaderSettings => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::WindowMenuAllSettings)
            }
            MenuAction::HeaderUpdates => "Updates",
            MenuAction::HeaderZoom => "Zoom",
            MenuAction::HeaderTheme => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::SettingsTheme)
            }
            MenuAction::HeaderBranch => crate::build_stamp::caption_branch().unwrap_or(""),
            MenuAction::WindowTheme(preference) => theme_menu_label(preference),
            // Never drawn — the controls are glyphs — but the registry is
            // still where the words come from, so a row made of one of these
            // later would say what the View menu already says.
            MenuAction::ZoomOut => koru_keys::registry::get(koru_keys::ShortcutId::ZoomOut).label,
            MenuAction::ZoomIn => koru_keys::registry::get(koru_keys::ShortcutId::ZoomIn).label,
            MenuAction::ZoomActualSize => {
                koru_keys::registry::get(koru_keys::ShortcutId::ZoomReset).label
            }
            MenuAction::HeaderSupport => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::SupportWindowTitle)
            }
            MenuAction::HeaderShortcuts => "Keyboard shortcuts",
            MenuAction::HeaderMobile => "Get the mobile app",
            MenuAction::HelpSendFeedback => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::SendFeedback)
            }
            MenuAction::HelpStarOnGitHub => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::StarOnGitHub)
            }
            MenuAction::HelpSocial(social) => social.name(),
            MenuAction::HeaderStartRecording => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::RecordingMenuStart)
            }
            MenuAction::HeaderStopRecording => {
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::RecordingMenuStop)
            }
        }
        .into()
    }

    /// The letter a plain key chooses while the menu is open — underlined in
    /// the label. `None` for a row without one. Only the session menu's flyouts
    /// and launchers carry one; the letters echo the launcher's (D, T, C, A,
    /// S, I) where they overlap.
    pub fn mnemonic(self) -> Option<char> {
        match self {
            MenuAction::NewShell => Some('s'),
            MenuAction::NewAgent => Some('a'),
            _ => None,
        }
    }

    /// The chord that does the same thing, set quietly at the row's right-hand
    /// end. A blank column says "no shortcut" more honestly than an invented
    /// chord — which is why `Rename` names F2 and nothing else claims one.
    ///
    /// **From the registry, not a literal.** Every one of these used to be a
    /// hardcoded `"Ctrl+…"`, and every one of them was wrong on macOS — see
    /// `koru_keys::registry`. `String` rather than `&'static str` because ⌘S
    /// and `Ctrl+S` cannot both be baked into the binary.
    ///
    /// **The section switch is asked here rather than at the two draw sites**,
    /// and that is the load-bearing half: `menu_width` measures the chord column
    /// and `draw` paints it, so gating only the paint would leave every row a
    /// gap where a chord used to be. One answer, both callers.
    ///
    /// Not every row's chord can be a [`koru_keys::Hinted`] — *Open in New
    /// Window* is a modified **click**, built per platform rather than looked
    /// up — which is why this asks `hint::shown` and formats, instead of
    /// returning something `show_hint` could take.
    pub fn shortcut(self) -> Option<String> {
        if !koru_keys::hint::shown(koru_keys::Section::Menu) {
            return None;
        }
        // The primary modifier, written the way this platform writes it, for
        // the row whose gesture is a *click* rather than a chord.
        let primary = || {
            koru_keys::label_for(koru_keys::PRIMARY, koru_keys::On::Letter(' '))
                .trim_end()
                .to_string()
        };
        match self {
            // A click with the primary modifier, not a chord — so it is built
            // rather than looked up. `⌘-click` on macOS, `Ctrl+Click` elsewhere.
            MenuAction::OpenInNewWindow => {
                let sep = if cfg!(target_os = "macos") { "" } else { "+" };
                Some(format!("{}{sep}Click", primary()))
            }
            MenuAction::WindowSnapLeft => cfg!(windows).then(|| "Win+Left".to_string()),
            MenuAction::WindowSnapRight => cfg!(windows).then(|| "Win+Right".to_string()),
            _ => self
                .shortcut_id()
                .and_then(|id| koru_keys::show_hint(id, koru_keys::Section::Menu)),
        }
    }

    /// **The registry entry whose chord does the same thing as this action**,
    /// where a registry can express it.
    ///
    /// Split out of [`shortcut`](Self::shortcut) because a chord is now asked
    /// for twice, in two different sections: the row's own quiet column, and
    /// the tooltip on a stepper control. Two lookups meant two lists, and two
    /// lists of "which chord is this?" is exactly how a menu ends up teaching a
    /// chord the app does not have.
    ///
    /// [`OpenInNewWindow`](Self::OpenInNewWindow) and the two Windows snaps are
    /// deliberately absent: a modified *click* and a shell chord are not
    /// registry entries, so they stay special cases in `shortcut` rather than
    /// pretending to be ids here.
    pub fn shortcut_id(self) -> Option<koru_keys::ShortcutId> {
        use koru_keys::ShortcutId;
        Some(match self {
            MenuAction::RailView { slot, .. } => return koru_keys::rail_slot(slot),
            MenuAction::ChatList(koru_i18n::Key::BotChatSearch) => ShortcutId::Search,
            MenuAction::ChatList(koru_i18n::Key::FloatChatHideRail) => ShortcutId::ToggleExplore,
            MenuAction::Close => ShortcutId::CloseTab,
            MenuAction::CloseOthers => ShortcutId::CloseOtherTabs,
            MenuAction::RoomPanel(crate::bots::view::context_library::room::Command::Overview)
            | MenuAction::ThreadDetails => ShortcutId::ToggleContext,
            MenuAction::Inbox(koru_chats_ui::inbox::ChatCommand::Find) => ShortcutId::FindInChat,
            MenuAction::SessionTerminate => ShortcutId::TerminateSession,
            MenuAction::Rename | MenuAction::ScheduleRename => ShortcutId::RenameDocument,
            MenuAction::RevealInExplore => ShortcutId::ToggleExplore,
            MenuAction::MoveTo | MenuAction::MoveNodesTo(_) => ShortcutId::MoveDocument,
            MenuAction::AssignTask => ShortcutId::AssignToBot,
            MenuAction::WindowAlwaysOnTop | MenuAction::WindowUnpinTop => ShortcutId::PinWindow,
            MenuAction::HeaderSettings => ShortcutId::Settings,
            // The stepper's three. They are never rows, so nothing draws these
            // in a chord column — they are here because the controls' tooltips
            // teach the chords, and the chord a tooltip teaches must be the one
            // the app actually dispatches.
            MenuAction::ZoomOut => ShortcutId::ZoomOut,
            MenuAction::ZoomIn => ShortcutId::ZoomIn,
            MenuAction::ZoomActualSize => ShortcutId::ZoomReset,
            MenuAction::HeaderStartRecording => ShortcutId::ToggleRecording,
            MenuAction::HeaderStopRecording => ShortcutId::ToggleRecording,
            _ => return None,
        })
    }

    /// The Phosphor glyph drawn beside the label, if this item carries one.
    /// AI Chat carries the same sparkle as its other launch surfaces; Pop Out
    /// and stateful/destructive rows use their established action glyphs.
    ///
    /// Stateful window rows carry one so the current pin state remains visible.
    pub fn icon(self) -> Option<char> {
        match self {
            MenuAction::RailView { mode, .. } => Some(
                crate::panes::explore::ExploreView::navigator_mode_icon(mode),
            ),
            MenuAction::LibraryAddFolder => Some(koru_draw::icons::FOLDER),
            MenuAction::LibraryAddDocument => Some(koru_draw::icons::DOCUMENT),
            MenuAction::LibraryAddExternalFolder => Some(koru_draw::icons::FOLDER),
            MenuAction::DirectoryReveal => Some(koru_draw::icons::FOLDER),
            MenuAction::DirectoryRemove => Some(koru_draw::icons::LINK_SIMPLE_BREAK),
            MenuAction::DirectoryRecycle => Some(koru_draw::icons::TRASH),
            // Who the setting is about: Bots and agents.
            MenuAction::DirectoryMcpAccess(_) => Some(koru_draw::icons::ROBOT),
            MenuAction::NewShell => Some(koru_draw::icons::TERMINAL),
            MenuAction::NewAgent => Some(koru_draw::icons::SPARKLE),
            MenuAction::ChatList(koru_i18n::Key::ChatsPin | koru_i18n::Key::ChatsUnpin) => {
                Some(koru_draw::icons::PUSH_PIN)
            }
            MenuAction::ChatList(koru_i18n::Key::ChatPinUp) => Some(koru_draw::icons::CARET_UP),
            MenuAction::ChatList(koru_i18n::Key::ChatPinDown) => Some(koru_draw::icons::CARET_DOWN),
            MenuAction::ChatList(koru_i18n::Key::InboxSearch | koru_i18n::Key::BotChatSearch)
            | MenuAction::Inbox(koru_chats_ui::inbox::ChatCommand::Find) => {
                Some(koru_draw::icons::SEARCH)
            }
            MenuAction::BotNewConversation => Some(koru_draw::icons::PLUS),
            MenuAction::Room(action) => Some(match action {
                RoomAction::Archive(_) => koru_draw::icons::ARCHIVE,
                RoomAction::Unarchive(..) => koru_draw::icons::UNARCHIVE,
                RoomAction::Trash(_) => koru_draw::icons::TRASH,
                RoomAction::Cancel => koru_draw::icons::WINDOW_CLOSE,
            }),
            MenuAction::ThreadCommand(_, word) => Some(match word {
                koru_i18n::Key::AssignmentPaneOpen => koru_draw::icons::TABS,
                koru_i18n::Key::ThreadRename => koru_draw::icons::PENCIL,
                koru_i18n::Key::BotsTrashConfirm => koru_draw::icons::TRASH,
                koru_i18n::Key::AssignmentOriginOpen => koru_draw::icons::LINK,
                _ => koru_draw::icons::CHAT_CIRCLE,
            }),
            MenuAction::ThreadPick(pick) if pick.key.part == crate::bots::roster::threads::NEW => {
                Some(koru_draw::icons::PLUS)
            }
            MenuAction::ThreadPick(pick) if pick.key.part == crate::bots::roster::threads::ALL => {
                Some(koru_draw::icons::CHATS_CIRCLE)
            }
            MenuAction::ThreadPick(pick) if pick.routine => {
                Some(koru_draw::icons::ARROWS_CLOCKWISE)
            }
            MenuAction::ThreadPick(_) => Some(koru_draw::icons::CHAT_CIRCLE),
            MenuAction::RoomPanel(command) => {
                use crate::bots::view::context_library::room::Command::*;
                match command {
                    Inspect(_) | Invite(_) => None,
                    MakeLeader(..) => Some(koru_draw::icons::STAR),
                    Remove(..) | ConfirmRemove(..) => Some(koru_draw::icons::MINUS),
                    CancelRemove => None,
                    Rename => Some(koru_draw::icons::PENCIL),
                    Add => Some(koru_draw::icons::USER_PLUS),
                    _ => Some(koru_draw::icons::CHATS_CIRCLE),
                }
            }
            MenuAction::ThreadDetails => Some(koru_draw::icons::FADERS),
            MenuAction::BotSettings | MenuAction::BotSettingsPage(_) => {
                Some(koru_draw::icons::GEAR)
            }
            MenuAction::BotViewAllThreads => Some(koru_draw::icons::CHATS_CIRCLE),
            MenuAction::BotDownloadDiagnostics => Some(koru_draw::icons::DOWNLOAD),
            MenuAction::BotMetrics => Some(koru_draw::icons::CHART_BAR),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::ControlCloud => Some(koru_draw::icons::CURSOR),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::MoveLocal
            | MenuAction::MoveAllBots { local: true }
            | MenuAction::MoveSelectedBots { local: true, .. } => Some(koru_draw::icons::DESKTOP),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::SwitchCloudMode { light } => Some(if light {
                koru_draw::icons::CLOUD
            } else {
                koru_draw::icons::DESKTOP
            }),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::RouteGrokChat
            | MenuAction::MoveAllBots { local: false }
            | MenuAction::MoveSelectedBots { local: false, .. } => Some(koru_draw::icons::CLOUD),
            MenuAction::BotsStartRoom => Some(koru_draw::icons::CHATS_CIRCLE),
            MenuAction::SetSelectedRoutines { enabled: true, .. } => Some(koru_draw::icons::PLAY),
            MenuAction::SetSelectedRoutines { enabled: false, .. } => Some(koru_draw::icons::PAUSE),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::TestPodCheckout => Some(koru_draw::icons::CLOUD),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::RouteLocalVm => Some(koru_draw::icons::DESKTOP),

            MenuAction::ChatList(
                koru_i18n::Key::FloatChatDock | koru_i18n::Key::FloatChatHideRail,
            ) => Some(koru_draw::icons::PANEL_LEFT),
            MenuAction::ShowBotBubble(_) | MenuAction::FloatChat(_) => {
                Some(koru_draw::icons::PICTURE_IN_PICTURE)
            }
            MenuAction::Inbox(koru_chats_ui::inbox::ChatCommand::OpenMain) => {
                Some(koru_draw::icons::POP_OUT)
            }
            MenuAction::ChatsWindow => Some(koru_draw::icons::POP_OUT),
            MenuAction::BotRooms => Some(koru_draw::icons::CHATS_CIRCLE),
            MenuAction::ManageCloudSubscription => Some(koru_draw::icons::CLOUD),
            MenuAction::BotArchived(_) | MenuAction::ArchiveBot => Some(koru_draw::icons::ARCHIVE),
            MenuAction::CodeHideInactiveWorktrees(_) => Some(koru_draw::icons::EYE_SLASH),
            MenuAction::CodeCollapseAll => Some(koru_draw::icons::FOLD_ALL),
            MenuAction::CodeExpandAll => Some(koru_draw::icons::UNFOLD_ALL),
            MenuAction::UnarchiveBot => Some(koru_draw::icons::UNARCHIVE),
            MenuAction::OpenTrash => Some(koru_draw::icons::TRASH),
            MenuAction::ResumeBot
            | MenuAction::BotTeamPause(
                koru_i18n::Key::BotsTeamResumeAll | koru_i18n::Key::BotsTeamResuming,
            ) => Some(koru_draw::icons::PLAY),
            MenuAction::PauseBot | MenuAction::BotTeamPause(_) => Some(koru_draw::icons::PAUSE),
            MenuAction::ManageAgents => Some(koru_draw::icons::FADERS),
            // A profile row wears the launched product's mark (Q-E6 P3/P4).
            // A glyph mark — the *System* row's OS logo — answers here; a
            // vector brand mark answers through [`brand_icon`] instead, and
            // an unknown profile keeps a plain row.
            MenuAction::TerminalProfile(index) => match terminal_profile_mark(index) {
                Some(koru_draw::brand::ProfileMark::Glyph(glyph)) => Some(glyph),
                _ => None,
            },
            // Koru AI's mark, the one the ✦ button this menu replaced wore.
            MenuAction::OpenInChat => Some(koru_draw::icons::SPARKLE),
            MenuAction::File(action) => Some(match action {
                crate::notepad_view::Action::Reload => koru_draw::icons::ARROWS_CLOCKWISE,
                crate::notepad_view::Action::SaveCopy => koru_draw::icons::COPY,
                crate::notepad_view::Action::OpenInApp => koru_draw::icons::POP_OUT,
                crate::notepad_view::Action::ShowPlain => koru_draw::icons::FILE_CODE,
                crate::notepad_view::Action::ShowFormatted => koru_draw::icons::FILE_MD,
                crate::notepad_view::Action::Convert => koru_draw::icons::NOTE_PENCIL,
                crate::notepad_view::Action::AddToFolder => koru_draw::icons::FOLDER,
                crate::notepad_view::Action::ImportFile => koru_draw::icons::IMPORT,
                crate::notepad_view::Action::Rename => koru_draw::icons::PENCIL,
                crate::notepad_view::Action::ShowInFolder => koru_draw::icons::FOLDER,
                crate::notepad_view::Action::CopyPath => koru_draw::icons::LINK,
                crate::notepad_view::Action::KeepMine
                | crate::notepad_view::Action::TryAgain
                | crate::notepad_view::Action::Reopen => koru_draw::icons::ARROWS_CLOCKWISE,
                crate::notepad_view::Action::CopyDetails => koru_draw::icons::COPY,
            }),
            MenuAction::NewSocialPost => Some(koru_draw::icons::MEGAPHONE),
            MenuAction::Move => Some(koru_draw::icons::ARROWS_IN_SIMPLE),
            MenuAction::MoveToSplit(side) => Some(match side {
                koru_editor::SplitSide::Up => koru_draw::icons::CARET_UP,
                koru_editor::SplitSide::Right => koru_draw::icons::CARET_RIGHT,
                koru_editor::SplitSide::Down => koru_draw::icons::CARET_DOWN,
                koru_editor::SplitSide::Left => koru_draw::icons::CARET_LEFT,
            }),
            // The row that opens the list. The list itself is names only —
            // *Import files* is its first, and wears nothing the formats
            // below it do not.
            MenuAction::ImportAs => Some(koru_draw::icons::IMPORT),
            MenuAction::AssignTask | MenuAction::AssignDocument => Some(koru_draw::icons::ROBOT),
            MenuAction::Assignment(verb) => Some(verb.icon()),
            // A result is a document, and it opens as one.
            MenuAction::OpenRunResult(_) => Some(koru_draw::icons::FILE),
            MenuAction::HeaderSettings => Some(koru_draw::icons::FADERS),
            MenuAction::HeaderTheme => Some(koru_draw::icons::CIRCLE_HALF),
            MenuAction::HeaderZoom => Some(koru_draw::icons::SEARCH),
            MenuAction::HeaderBranch => Some(koru_draw::icons::GIT_BRANCH),
            MenuAction::HeaderSupport => Some(koru_draw::icons::HEADSET),
            // Destinations shared with the help popover.
            MenuAction::HelpSendFeedback => Some(koru_draw::icons::CHAT_CIRCLE),
            MenuAction::HelpStarOnGitHub | MenuAction::CodeViewInGitHub => {
                Some(koru_draw::icons::GITHUB)
            }
            MenuAction::HelpSocial(social) => Some(social.glyph()),
            MenuAction::PopOut | MenuAction::SessionMoveToNewWindow => {
                Some(koru_draw::icons::POP_OUT)
            }
            MenuAction::PinTab | MenuAction::UnpinTab => Some(koru_draw::icons::PUSH_PIN),
            MenuAction::SwitchToChatUi => Some(koru_draw::icons::CHAT_CIRCLE),
            MenuAction::SwitchToTerminalUi | MenuAction::CodeOpenTerminalHere => {
                Some(koru_draw::icons::TERMINAL)
            }
            MenuAction::CodeNewSession => Some(koru_draw::icons::PLUS),
            MenuAction::CodeShowInFolder => Some(koru_draw::icons::FOLDER),
            // A path is copied as a link is: the glyph a file's own *Copy
            // path* and a document's *Copy URL* wear.
            MenuAction::CodeCopyPath => Some(koru_draw::icons::LINK),
            MenuAction::CodeRemoveWorktree => Some(koru_draw::icons::TRASH),
            MenuAction::MoveToTrash
            | MenuAction::MoveNodesToTrash(_)
            | MenuAction::MoveFilesToTrash(_)
            | MenuAction::EmptyTrash
            | MenuAction::DeletePermanently => Some(koru_draw::icons::TRASH),
            MenuAction::Restore | MenuAction::RestoreWorkspace => Some(koru_draw::icons::UNDO),
            // The tab glyph, because the row opens one — it is what carries
            // *in a tab of its own* now that the second row is gone.
            MenuAction::TaskGoToOrigin => Some(koru_draw::icons::DOCUMENT),
            MenuAction::TaskGoToList => Some(koru_draw::icons::LIST),
            MenuAction::TaskCreateDocument => Some(koru_draw::icons::DOCUMENT),
            MenuAction::ListColor => Some(koru_draw::icons::PALETTE),
            MenuAction::ListNewInside => Some(koru_draw::icons::PLUS),
            MenuAction::ListMoveToTop => Some(koru_draw::icons::ARROW_UP),
            MenuAction::PageDescription { .. } => Some(koru_draw::icons::NOTE),
            MenuAction::PageAttach => Some(koru_draw::icons::PAPERCLIP),
            MenuAction::PageAddExisting | MenuAction::CopyUrl => Some(koru_draw::icons::LINK),
            MenuAction::ListDelete
            | MenuAction::DeleteAiChat
            | MenuAction::TrashBot
            | MenuAction::TrashBotConversation
            | MenuAction::RoutineDelete => Some(koru_draw::icons::TRASH),
            MenuAction::RoutineRunNow => Some(koru_draw::icons::PLAY),
            MenuAction::RoutineAccess => Some(koru_draw::icons::KEY),
            MenuAction::RoutineEdit => Some(koru_draw::icons::PENCIL),
            MenuAction::ViewMetrics => Some(koru_draw::icons::ACTIVITY),
            MenuAction::Attributes => Some(koru_draw::icons::FADERS),
            MenuAction::AttributeTags => Some(koru_draw::icons::TAG),
            MenuAction::AttributeColor => Some(koru_draw::icons::PALETTE),
            MenuAction::AttributeDue => Some(koru_draw::icons::DATE),
            MenuAction::AttributePriority => Some(koru_draw::icons::FLAG),
            MenuAction::AddNote | MenuAction::OpenNote => Some(koru_draw::icons::NOTE),
            MenuAction::WindowAlwaysOnTop | MenuAction::WindowUnpinTop => {
                Some(koru_draw::icons::PUSH_PIN)
            }
            // A window's outline: what the rows behind it all move.
            MenuAction::WindowArrange => Some(koru_draw::icons::SQUARE),
            MenuAction::WindowSnapLeft => Some(koru_draw::icons::ALIGN_LEFT),
            MenuAction::WindowSnapRight => Some(koru_draw::icons::ALIGN_RIGHT),
            MenuAction::WindowResetPosition => Some(koru_draw::icons::UNDO),
            // The record dot — the one row that starts a capture.
            MenuAction::HeaderStartRecording => Some(koru_draw::icons::RECORD),
            // …and its square while the capture is live.
            MenuAction::HeaderStopRecording => Some(koru_draw::icons::STOP),
            // ---- One glyph for one verb, in every menu that offers it.
            //
            // A popover with a glyph on some rows and none on the rest reads
            // as unfinished (the user, 2026-12-20: "icon and no icon together
            // looks strange"), so a menu's rows all carry one or none does —
            // `a_menu_never_mixes_rows_with_and_without_icons` holds that.
            // Every glyph here is one the app already draws for the same
            // thing somewhere else: the pencil a file's own Rename wears, the
            // folder and page of the Library's `+`, the tab strip's ×.
            MenuAction::Rename
            | MenuAction::DirectoryRename
            | MenuAction::RenameAiChat
            | MenuAction::ListRename
            | MenuAction::ScheduleRename => Some(koru_draw::icons::PENCIL),
            // What the Library's `+` wears for the same two kinds; a folder
            // on disk is blue there and here ([`icon_accent`]).
            MenuAction::DirectoryNewFile => Some(koru_draw::icons::FILE),
            MenuAction::DirectoryNewFolder | MenuAction::SetProjectFolder => {
                Some(koru_draw::icons::FOLDER)
            }
            MenuAction::OpenInNewTab
            | MenuAction::RailOpenInNewTab
            | MenuAction::SessionOpenInNewTab => Some(koru_draw::icons::TABS),
            // Out of this window: another one, or another app.
            MenuAction::OpenInNewWindow
            | MenuAction::OpenDocumentInNewWindow
            | MenuAction::OpenFileInApp => Some(koru_draw::icons::POP_OUT),
            MenuAction::Open => Some(koru_draw::icons::ARROW_RIGHT),
            // Sent somewhere else, as a forwarded message is.
            MenuAction::MoveTo
            | MenuAction::MoveNodesTo(_)
            | MenuAction::MoveToProfile
            | MenuAction::SessionMoveToProject => Some(koru_draw::icons::FORWARD),
            MenuAction::ExportAs | MenuAction::Export => Some(koru_draw::icons::FILE_ARROW_UP),
            MenuAction::SaveFileAs => Some(koru_draw::icons::FLOPPY_DISK),
            MenuAction::ViewExtractedText | MenuAction::ShowTabTitle => Some(koru_draw::icons::EYE),
            MenuAction::HideTabTitle => Some(koru_draw::icons::EYE_SLASH),
            MenuAction::ReadAllPages => Some(koru_draw::icons::FILES),
            MenuAction::ReadAgain | MenuAction::RescanAllFiles => {
                Some(koru_draw::icons::ARROWS_CLOCKWISE)
            }
            MenuAction::ForceOcr => Some(koru_draw::icons::SEARCH),
            MenuAction::Close
            | MenuAction::CloseOthers
            | MenuAction::CloseLeft
            | MenuAction::CloseRight
            | MenuAction::CloseAll
            | MenuAction::TaskRemove => Some(koru_draw::icons::WINDOW_CLOSE),
            MenuAction::RevealInExplore => Some(koru_draw::icons::PANEL_LEFT),
            MenuAction::TerminalTheme => Some(koru_draw::icons::CIRCLE_HALF),
            MenuAction::TerminalFont => Some(koru_draw::icons::HEADING),
            MenuAction::SessionTerminate => Some(koru_draw::icons::STOP),
            MenuAction::InstallMcp | MenuAction::UninstallMcp => Some(koru_draw::icons::WRENCH),
            MenuAction::ActiveShells => Some(koru_draw::icons::TERMINAL),
            MenuAction::ActiveAgents => Some(koru_draw::icons::SPARKLE),
            MenuAction::CodeNewWorktree => Some(koru_draw::icons::GIT_BRANCH),
            MenuAction::DeleteProject
            | MenuAction::DeleteRun
            | MenuAction::ScheduleDelete
            | MenuAction::Delete => Some(koru_draw::icons::TRASH),
            MenuAction::Pin
            | MenuAction::Unpin
            | MenuAction::PinAiChat
            | MenuAction::UnpinAiChat => Some(koru_draw::icons::PUSH_PIN),
            MenuAction::ScheduleEdit => Some(koru_draw::icons::CLOCK),
            MenuAction::SchedulePause => Some(koru_draw::icons::PAUSE),
            MenuAction::ScheduleResume => Some(koru_draw::icons::PLAY),
            MenuAction::ChangeIconAndColor => Some(koru_draw::icons::PALETTE),
            MenuAction::ProfileSettings => Some(koru_draw::icons::GEAR),
            MenuAction::MoveWorkspaceUp => Some(koru_draw::icons::CARET_UP),
            MenuAction::MoveWorkspaceDown => Some(koru_draw::icons::CARET_DOWN),
            MenuAction::CopyWorkspaceId => Some(koru_draw::icons::COPY),
            MenuAction::Archive => Some(koru_draw::icons::ARCHIVE),
            MenuAction::Unarchive => Some(koru_draw::icons::UNARCHIVE),
            MenuAction::DetachFromPage => Some(koru_draw::icons::LINK_SIMPLE_BREAK),
            MenuAction::TaskComplete => Some(koru_draw::icons::CHECK_SQUARE),
            MenuAction::TaskReopen => Some(koru_draw::icons::SQUARE),
            MenuAction::TaskPinToday | MenuAction::TaskUnpinToday => Some(koru_draw::icons::SUN),
            MenuAction::TaskDue => Some(koru_draw::icons::DATE),
            MenuAction::TaskPriority => Some(koru_draw::icons::FLAG),
            MenuAction::TaskList => Some(koru_draw::icons::LIST_CHECKS),
            _ => None,
        }
    }

    /// Whether the glyph draws in Phosphor's **Fill** weight rather than the
    /// regular one.
    ///
    /// Pin state is shown by its switch; menu icons retain their regular weight.
    pub fn filled_icon(self) -> bool {
        false
    }

    /// The vector product mark a profile row wears when its product's logo is
    /// path data rather than a Phosphor glyph — Claude's starburst, OpenAI's
    /// knot and the rest. The other half of [`icon`](Self::icon)'s
    /// `TerminalProfile` arm: each row answers exactly one of the two.
    pub fn brand_icon(self) -> Option<&'static koru_draw::brand::BrandIcon> {
        match self {
            MenuAction::TerminalProfile(index) => match terminal_profile_mark(index) {
                Some(koru_draw::brand::ProfileMark::Brand(brand)) => Some(brand),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether the pointer and the keyboard may land here.
    /// Whether the pointer and the keyboard may land on the row as a whole.
    ///
    /// [`HeaderZoom`](Self::HeaderZoom) is not: it is a label and three
    /// controls, and there is no such thing as "choosing Zoom". Pressing it
    /// goes through [`zoom_controls`], and the keyboard steps past it to the
    /// next real destination.
    pub fn selectable(self) -> bool {
        !matches!(
            self,
            MenuAction::Divider
                | MenuAction::SelectionHeader(_)
                | MenuAction::HeaderZoom
                | MenuAction::HeaderTheme
                | MenuAction::HeaderBranch
                | MenuAction::DirectoryRemoveHint
                | MenuAction::DirectoryMutationUnavailable
        )
    }

    /// Whether choosing this is destructive enough to be spelled in red.
    ///
    /// The rows that take something away. *Archive* is not on this list: it
    /// hides a workspace and is undone by unarchiving it.
    ///
    /// [`TaskRemove`](Self::TaskRemove) is, and it is the odd one — it destroys
    /// no content at all. It is red because the *document view's* copy of the
    /// same row is (`remove_from_tasks_is_the_red_last_row_below_a_hairline`),
    /// and one gesture spelled two ways in two menus is worse than a red row
    /// that clears a due date.
    ///
    /// [`ListDelete`](Self::ListDelete) is red for the plainer reason: the list
    /// does not come back. That the tasks in it do is what its confirmation is
    /// for, not something a quiet row could say.
    pub fn destructive(self) -> bool {
        matches!(self, Self::Assignment(verb) if verb.destructive())
            || matches!(
                self,
                MenuAction::Delete
                    | MenuAction::DeleteProject
                    | MenuAction::CodeRemoveWorktree
                    | MenuAction::DeleteRun
                    | MenuAction::DeleteAiChat
                    | MenuAction::ThreadCommand(_, koru_i18n::Key::BotsTrashConfirm)
                    | MenuAction::Room(RoomAction::Trash(_))
                    | MenuAction::TrashBot
                    | MenuAction::TrashBotConversation
                    | MenuAction::RoutineDelete
                    | MenuAction::DeletePermanently
                    | MenuAction::EmptyTrash
                    | MenuAction::SessionTerminate
                    | MenuAction::TaskRemove
                    | MenuAction::ListDelete
            )
    }
}

/// How the shared widget sees a row. The bodies stay on the inherent methods
/// above — they are the semantics, and every older call site already names
/// them; this impl only forwards.
impl koru_ui::MenuItem for MenuAction {
    fn padded_action(&self) -> bool {
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if matches!(
            self,
            Self::ControlCloud
                | Self::MoveLocal
                | Self::MoveAllBots { .. }
                | Self::MoveSelectedBots { .. }
                | Self::RouteGrokChat
                | Self::TestPodCheckout
                | Self::RouteLocalVm
                | Self::SwitchCloudMode { .. }
        ) {
            return true;
        }
        matches!(
            self,
            Self::WindowAlwaysOnTop
                | Self::WindowUnpinTop
                | Self::HeaderTheme
                | Self::HeaderZoom
                | Self::HeaderSettings
                | Self::HeaderBranch
                | Self::BotNewConversation
                | Self::BotViewAllThreads
                | Self::BotDownloadDiagnostics
                | Self::Room(_)
                | Self::RoomPanel(_)
                | Self::Inbox(_)
                | Self::BotSettings
                | Self::BotSettingsPage(_)
                | Self::BotMetrics
                | Self::BotRooms
                | Self::ManageCloudSubscription
                | Self::BotsStartRoom
                | Self::SetSelectedRoutines { .. }
                | Self::ChatsWindow
                | Self::ChatList(_)
                | Self::ChatStatus(_)
                | Self::ThreadCommand(..)
                | Self::ThreadPick(_)
                | Self::ThreadDetails
                | Self::ChatUnread { .. }
                | Self::FloatChat(_)
                | Self::ShowBotBubble(_)
                | Self::BotArchived(_)
                | Self::CodeHideInactiveWorktrees(_)
                | Self::CodeCollapseAll
                | Self::CodeExpandAll
                | Self::OpenTrash
                | Self::BotTeamPause(_)
                | Self::PauseBot
                | Self::ResumeBot
                | Self::ArchiveBot
                | Self::UnarchiveBot
                | Self::TrashBot
        )
    }
    fn checked(&self) -> Option<bool> {
        match self {
            Self::FloatChat(koru_i18n::Key::FloatChatOn) => Some(true),
            Self::BotArchived(on) => Some(*on),
            Self::CodeHideInactiveWorktrees(on) => Some(*on),
            Self::ChatUnread { selected, .. } => Some(*selected),
            Self::DirectoryMcpAccessIs { selected, .. } => Some(*selected),
            Self::ThreadPick(pick) => pick.selected,
            Self::TerminalThemeIs(token) => {
                Some(TERMINAL_LOOK.with(|look| look.borrow().0.as_deref() == *token))
            }
            Self::TerminalFontIs(token) => {
                Some(TERMINAL_LOOK.with(|look| look.borrow().1.as_deref() == *token))
            }
            _ => None,
        }
    }
    fn label(&self) -> Cow<'_, str> {
        if let Self::ThreadPick(pick) = self {
            return Cow::Owned(pick.label());
        }
        if matches!(self, MenuAction::ChatStatus(_)) {
            return Cow::Borrowed(koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::TerminalDetailStatus,
            ));
        }
        // Drawn as its name, with the choice in force at the row's end.
        if matches!(self, MenuAction::DirectoryMcpAccess(_)) {
            return Cow::Borrowed(koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::DirectoryMcpAccess,
            ));
        }
        (*self).label()
    }

    fn font_stack(&self) -> Option<&'static str> {
        matches!(self, MenuAction::HeaderBranch).then_some(theme::SOURCE_CODE_FAMILY)
    }

    fn controls_plate(&self) -> bool {
        matches!(self, MenuAction::HeaderZoom)
    }

    fn footer(&self) -> bool {
        matches!(self, MenuAction::HeaderBranch)
    }

    fn icon(&self) -> Option<char> {
        (*self).icon()
    }

    /// An external folder wears the external-folder colour wherever it is
    /// offered, the same colour its row wears in the tree.
    fn icon_accent(&self) -> Option<&str> {
        matches!(
            self,
            MenuAction::LibraryAddExternalFolder | MenuAction::DirectoryNewFolder
        )
        .then_some(crate::panes::directory_tree::EXTERNAL_FOLDER_ACCENT)
    }

    /// **A Bot to forward to wears its face** (2026-12-01: "Show the
    /// avatars for the bots when forwarding the message"): the menu keeps
    /// the room and the window paints the face there
    /// ([`forward_face_side`]).
    fn reserved_lead(&self) -> f32 {
        match self {
            MenuAction::ForwardToBot(_)
            | MenuAction::RoomPanel(
                crate::bots::view::context_library::room::Command::Inspect(_)
                | crate::bots::view::context_library::room::Command::Invite(_),
            ) => forward_face_side(),
            _ => 0.0,
        }
    }

    fn filled_icon(&self) -> bool {
        (*self).filled_icon()
    }

    fn brand_icon(&self) -> Option<&'static koru_draw::brand::BrandIcon> {
        (*self).brand_icon()
    }

    /// A colour row shows its colour: the rail's swatch at the row's scale,
    /// from the same accent token the list stores (acceptance round 2 —
    /// the rows were names alone). A task-list row does the same.
    fn swatch(&self) -> Option<Option<&str>> {
        match self {
            MenuAction::ListSwatch(token) => Some(Some(token)),
            _ => None,
        }
    }

    fn indent(&self) -> usize {
        match self {
            _ => 0,
        }
    }

    fn mnemonic(&self) -> Option<char> {
        (*self).mnemonic()
    }

    fn shortcut(&self) -> Option<String> {
        if let Self::ChatStatus(unread) = self {
            return Some(chat_filter_value(*unread).to_owned());
        }
        if let Self::DirectoryMcpAccess(write) = self {
            return Some(directory_access_value(*write).to_owned());
        }
        if matches!(self, MenuAction::HeaderBranch) {
            return Some("dev".into());
        }
        (*self).shortcut()
    }

    fn has_submenu(&self) -> bool {
        submenu(*self).is_some()
    }

    fn divider(&self) -> bool {
        matches!(self, MenuAction::Divider)
    }

    fn height(&self) -> f32 {
        match self {
            // A touch shorter than a real row so the caption sits as a heading.
            MenuAction::SelectionHeader(_) => theme::ROW_H - 4.0,
            MenuAction::Divider => koru_ui::menu::MenuDivider::HEIGHT,
            MenuAction::HeaderBranch => theme::ROW_H + 8.0,
            _ if self.padded_action() => koru_ui::menu::ActionRow::height(),
            _ => theme::ROW_H,
        }
    }

    fn destructive(&self) -> bool {
        (*self).destructive()
    }

    fn selectable(&self) -> bool {
        (*self).selectable()
    }

    fn controls(&self) -> Vec<koru_ui::Control> {
        row_controls(*self)
            .into_iter()
            .map(|(control, _)| control)
            .collect()
    }

    fn card(&self) -> Option<koru_ui::MenuCard> {
        None
    }

    /// The repository leaves the app: an `↗` where its chord would be.
    fn trailing_icon(&self) -> Option<char> {
        matches!(self, MenuAction::HelpStarOnGitHub).then_some(koru_draw::icons::POP_OUT)
    }

    fn unread(&self) -> bool {
        matches!(self, Self::ThreadPick(pick) if pick.unread)
    }

    /// A dimmed row that does not explain itself is a dead end; the rows that
    /// can be dimmed here are dimmed for reasons a person cannot see from the
    /// row, so each answers with its one reason and needs no subject.
    ///
    /// A profile row has exactly one way to be dimmed: the presence probe said
    /// its executable is not on this machine (`MainView::item_is_enabled` over
    /// the cached probe). One rule for shells and agents alike, so the note
    /// reads beside whichever program the probe found missing — the same
    /// *Not installed* treatment Koru Terminal's launch menus give it.
    fn disabled_reason(&self) -> Option<Cow<'static, str>> {
        // A workspace row's reason is the one its menu worked out as it
        // opened: the controller's, or the window's own.
        if let Some(reason) = workspace_menu_refusal(*self) {
            return Some(Cow::Owned(reason));
        }
        match self {
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::SwitchCloudMode { light } => CLOUD_REFUSAL
                .with(|cell| cell.borrow().map(Cow::Borrowed))
                .or_else(|| {
                    (!*light).then_some(Cow::Borrowed(
                        "All three Desktops are in use. Switch another bot to Light first.",
                    ))
                }),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            MenuAction::RouteGrokChat
            | MenuAction::RouteLocalVm
            | MenuAction::ControlCloud
            | MenuAction::MoveLocal => CLOUD_REFUSAL.with(|cell| cell.borrow().map(Cow::Borrowed)),
            // The help popover's row that waits on a later phase says so
            // (disabled, never hidden).
            MenuAction::Open | MenuAction::OpenInNewWindow => {
                Some(Cow::Borrowed("This workspace is already open"))
            }
            MenuAction::Archive | MenuAction::Delete => {
                Some(Cow::Borrowed("Koru needs one workspace open"))
            }
            MenuAction::TerminalProfile(_) => Some(Cow::Borrowed(koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::TerminalNotInstalled,
            ))),
            // An importer this build has no configuration for — the Google
            // Docs importer without an OAuth registration (C6).
            MenuAction::ImportFormat(id) => {
                koru_workspace_host::formats::import_unavailable_reason(id, crate::format::lang())
                    .map(Cow::Borrowed)
            }
            // Koru Terminal's own sentence beside the refusal, so the two
            // trees say the same thing about the same rule.
            MenuAction::DeleteProject => Some(Cow::Borrowed(koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::TerminalDeleteProjectRunning,
            ))),
            // Koru Terminal's own sentence beside a Terminate that cannot be
            // taken (the session exited, or another window controls it),
            // snapshotted when the menu opened (Q-E7 P8).
            MenuAction::SessionTerminate => {
                SESSION_TERMINATE_REFUSAL.with(|cell| cell.borrow().map(Cow::Borrowed))
            }
            // A run that is still writing into a folder cannot be put away
            // reversibly, which is the whole of why the row is dimmed. The
            // sentence is the same one the refusal would say (P7a).
            MenuAction::DeleteRun => {
                RUN_DELETE_REFUSAL.with(|cell| cell.borrow().map(Cow::Borrowed))
            }
            // Dimmed only while another lifecycle operation of the Bot is
            // moving or parked: the owner holds one at a time.
            MenuAction::TrashBotConversation => Some(Cow::Borrowed(koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::BotsErrPending,
            ))),
            MenuAction::ScheduleRename
            | MenuAction::ScheduleEdit
            | MenuAction::SchedulePause
            | MenuAction::ScheduleResume
            | MenuAction::ScheduleDelete => {
                SCHEDULE_MANAGE_REFUSAL.with(|cell| cell.borrow().clone().map(Cow::Owned))
            }
            _ => None,
        }
    }
}

/// The Projects heading's `…` menu, styled identically to the Bots header menu.
pub(super) fn code_heading_menu_items(hide_inactive: bool) -> Vec<MenuAction> {
    use MenuAction::*;
    vec![
        CodeHideInactiveWorktrees(hide_inactive),
        Divider,
        CodeCollapseAll,
        CodeExpandAll,
        Divider,
        OpenTrash,
    ]
}

/// The team control is absent until its state is known.
pub(super) fn bots_menu_items(archived: bool, team: Option<koru_i18n::Key>) -> Vec<MenuAction> {
    use MenuAction::*;
    let mut items = vec![
        ChatsWindow,
        Divider,
        BotMetrics,
        BotRooms,
        ManageCloudSubscription,
    ];
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    if crate::bots::cloud_enabled() {
        items.extend([
            Divider,
            MoveAllBots { local: true },
            MoveAllBots { local: false },
        ]);
    }
    if let Some(words) = team {
        items.extend([Divider, BotTeamPause(words)]);
    }
    items.extend([Divider, BotArchived(archived), OpenTrash]);
    items
}

pub(super) fn bot_action_items(archived: bool, paused: bool, in_cloud: bool) -> Vec<MenuAction> {
    use MenuAction::*;
    let mut items = vec![BotSettings, BotMetrics];
    if in_cloud {
        items.push(BotDownloadDiagnostics);
    }
    items.extend([
        Divider,
        // An archived Bot cannot run. The host disables Pause until unarchive.
        if paused && !archived {
            ResumeBot
        } else {
            PauseBot
        },
        if archived { UnarchiveBot } else { ArchiveBot },
        Divider,
        TrashBot,
    ]);
    items
}

/// The tab menu.
///
/// **Closing verbs first, then the one that keeps the tab.** *Move to New
/// Window* is the only row here that does not get rid of anything — it moves
/// the tab somewhere you can still see it — so it sits below a divider rather
/// than at the head of a list of four ways to close things. It led that list
/// before, which put the one constructive row where the eye lands first and the
/// most-used one (*Close*) second.
pub const TAB_ITEMS: [MenuAction; 8] = [
    MenuAction::Close,
    MenuAction::CloseOthers,
    MenuAction::CloseLeft,
    MenuAction::CloseRight,
    MenuAction::CloseAll,
    MenuAction::Divider,
    MenuAction::Move,
    MenuAction::PopOut,
];

/// A tab over a real workspace document also owns the two document-level
/// actions that are useful without returning to Explore. Tabs with no manifest
/// document — Welcome, Manage, Trash, drafts and release notes — keep the
/// ordinary tab menu rather than showing document actions dimmed.
///
/// `pinnable` is the tab's own answer (`TabElement::pinnable`), never
/// derived here from `document`: a second copy of the pin rule in the menu is
/// how a task list once had no *Pin tab* row.
#[cfg(test)]
pub fn tab_items(
    document: bool,
    pinnable: bool,
    pinned: bool,
    show_title: bool,
) -> Vec<MenuAction> {
    tab_items_for(document, pinnable, pinned, show_title, None, false, None)
}

/// [`tab_items`], with *Install Koru MCP* above the window verb when the tab
/// is an agent that can be given the bridge only by registering it. `mcp` is
/// `None` for any other tab, and for an agent whether it is registered already
/// (then the row removes it).
pub fn tab_items_for(
    document: bool,
    pinnable: bool,
    pinned: bool,
    show_title: bool,
    mcp: Option<bool>,
    terminal_look: bool,
    code_switch: Option<MenuAction>,
) -> Vec<MenuAction> {
    let mut items = Vec::new();
    if pinnable && !pinned {
        items.push(MenuAction::PinTab);
        items.push(MenuAction::Divider);
    }
    if pinned {
        items.push(MenuAction::UnpinTab);
        items.push(if show_title {
            MenuAction::HideTabTitle
        } else {
            MenuAction::ShowTabTitle
        });
        items.push(MenuAction::Divider);
    }
    if let Some(switch_action) = code_switch {
        items.push(switch_action);
        items.push(MenuAction::Divider);
    }
    // The two that move the tab stay last, under whatever its kind adds.
    let (closing, moving) = TAB_ITEMS.split_at(TAB_ITEMS.len() - 2);
    items.extend_from_slice(closing);
    // A session tab draws a terminal, so its theme and font are its own to
    // choose, per agent (ADR-475).
    if terminal_look {
        items.push(MenuAction::TerminalTheme);
        items.push(MenuAction::TerminalFont);
        items.push(MenuAction::Divider);
        // Ends the process, where *Close* only lets go of it.
        items.push(MenuAction::SessionTerminate);
        items.push(MenuAction::Divider);
    }
    if let Some(registered) = mcp {
        items.push(if registered {
            MenuAction::UninstallMcp
        } else {
            MenuAction::InstallMcp
        });
        items.push(MenuAction::Divider);
    }
    if document {
        items.push(MenuAction::RevealInExplore);
        items.push(MenuAction::CopyUrl);
        items.push(MenuAction::Rename);
        items.push(MenuAction::MoveToTrash);
        items.push(MenuAction::NewSocialPost);
        items.push(MenuAction::Divider);
    }
    items.extend_from_slice(moving);
    items
}

/// A library row's menu.
///
/// **Multi-select** leads with a non-selectable count header so every row can
/// stay short ("Move to…", not "Move 4 nodes to…"), then: move, open tabs,
/// open window, copy URL, export, trash. Rename is single-only — one prompt
/// cannot name several documents.
pub fn node_items(count: usize) -> Vec<MenuAction> {
    if count > 1 {
        vec![
            MenuAction::SelectionHeader(count),
            MenuAction::Divider,
            MenuAction::MoveNodesTo(count),
            MenuAction::OpenInNewTab,
            MenuAction::OpenDocumentInNewWindow,
            MenuAction::CopyUrl,
            MenuAction::ExportAs,
            MenuAction::Divider,
            MenuAction::MoveNodesToTrash(count),
        ]
    } else {
        vec![
            MenuAction::OpenInNewTab,
            MenuAction::OpenDocumentInNewWindow,
            MenuAction::Rename,
            MenuAction::Attributes,
            MenuAction::MoveTo,
            MenuAction::CopyUrl,
            MenuAction::ExportAs,
            MenuAction::Divider,
            MenuAction::MoveToTrash,
            MenuAction::NewSocialPost,
        ]
    }
}

/// A Koru folder's menu: a page's, without *Attributes* — tags, color, due
/// and priority belong to a page, and a folder carries none of them.
pub fn folder_items() -> Vec<MenuAction> {
    let mut items = node_items(1);
    items.retain(|action| *action != MenuAction::Attributes);
    items
}

/// A workspace file is opaque content, not a page. Opening and copying remain
/// file-specific; trashing reuses the same reversible manifest move as a page.
/// What the Attributes row opens: the four attribute pickers R0 ships, A3/A4
/// add Due… and Priority… here.
pub fn attribute_items() -> Vec<MenuAction> {
    vec![
        MenuAction::AttributeTags,
        MenuAction::AttributeColor,
        MenuAction::AttributeDue,
        MenuAction::AttributePriority,
    ]
}

/// A workspace file's menu.
///
/// `note` is whether the file already carries one: `Some(true)` offers *Open
/// note*, `Some(false)` *Add note*, and `None` — a multi-selection, which no
/// single note belongs to — offers neither.
pub fn file_items(count: usize, note: Option<bool>) -> Vec<MenuAction> {
    let trash = if count > 1 {
        MenuAction::MoveFilesToTrash(count)
    } else {
        MenuAction::MoveToTrash
    };
    if count > 1 {
        // A multi-selection gets neither Rename nor a note row: one prompt
        // cannot name several files, and no single note belongs to them.
        vec![
            MenuAction::OpenFileInApp,
            MenuAction::SaveFileAs,
            MenuAction::Divider,
            trash,
        ]
    } else {
        let mut items = vec![MenuAction::OpenFileInApp, MenuAction::Rename];
        items.push(MenuAction::SaveFileAs);
        match note {
            Some(true) => items.push(MenuAction::OpenNote),
            Some(false) => items.push(MenuAction::AddNote),
            None => {}
        }
        items.push(MenuAction::Divider);
        items.push(trash);
        items
    }
}

/// The Files view's menu: [`file_items`] and View extracted text for one file,
/// independently of the last reading status. Reading export lives in the OCR tab.
///
/// **Then, for one file, *Read all pages* and *Re-scan* where the Store
/// offers them** (OCR Plan 3.2; `koru_workspace_host::reading_requests`):
/// `offers` is the Store's last answer for the file, kept by the view —
/// `None` when nothing is known yet, which shows neither. They are a group of
/// their own at the menu's very end, so a menu corrected in place when a
/// fresh answer arrives moves no row above them.
pub fn explore_file_items(
    count: usize,
    note: Option<bool>,
    offers: Option<koru_workspace_host::reading_requests::ReadingOffers>,
) -> Vec<MenuAction> {
    let mut items = file_items(count, note);
    if count == 1 {
        // The Files menu has one way to re-scan: explicit recognition. Keep
        // automatic retries available to the Settings failed-item workflow.
        let entries: Vec<_> = koru_workspace_host::reading_requests::entries(offers, false)
            .into_iter()
            .filter(|kind| {
                *kind != koru_workspace_host::reading_requests::ReadRequestKind::ReadAgain
            })
            .collect();
        items.push(MenuAction::Divider);
        items.push(MenuAction::ViewExtractedText);
        if !entries.is_empty() {
            items.push(MenuAction::Divider);
            items.extend(entries.into_iter().map(|kind| match kind {
                koru_workspace_host::reading_requests::ReadRequestKind::ReadAll => {
                    MenuAction::ReadAllPages
                }
                koru_workspace_host::reading_requests::ReadRequestKind::ReadAgain => {
                    MenuAction::ReadAgain
                }
                koru_workspace_host::reading_requests::ReadRequestKind::ForceOcr => {
                    MenuAction::ForceOcr
                }
            }));
        }
    }
    items
}

/// Formats behind *Export*. Each format is backed by its own exporter crate,
/// registered in `koru_workspace_host::formats` — the menu is a projection of it.
pub fn export_items() -> Vec<MenuAction> {
    koru_workspace_host::formats::export_menu_formats()
        .into_iter()
        .map(|descriptor| MenuAction::ExportFormat(descriptor.id))
        .collect()
}

/// Built-in shell profiles, the lower half of the *Shell* flyout.
pub fn shell_profile_items() -> Vec<MenuAction> {
    profile_items_of_kind(ProfileKind::Shell)
}

/// Built-in agent profiles, the lower half of the *Agents* flyout.
pub fn agent_profile_items() -> Vec<MenuAction> {
    profile_items_of_kind(ProfileKind::Agent)
}

/// Shell flyout: *Active ▸* when any shell is running, then the profile list.
pub fn shell_plus_items() -> Vec<MenuAction> {
    RUNNING_SHELLS.with(|cell| {
        active_then_profiles(
            !cell.borrow().is_empty(),
            MenuAction::ActiveShells,
            shell_profile_items(),
        )
    })
}

/// Agents flyout: *Active ▸* when any agent is running, then the agents that
/// are on **and installed**, then — after a rule — *Manage…*, which opens
/// Settings on Coding → Agent providers, where an agent left out of this
/// list is turned back on or installed. With nothing to list it is *Manage…*
/// alone.
pub fn agent_plus_items() -> Vec<MenuAction> {
    let mut items = RUNNING_AGENTS.with(|cell| {
        active_then_profiles(
            !cell.borrow().is_empty(),
            MenuAction::ActiveAgents,
            agent_profile_items(),
        )
    });
    if !items.is_empty() {
        items.push(MenuAction::Divider);
    }
    items.push(MenuAction::ManageAgents);
    items
}

fn active_then_profiles(
    has_running: bool,
    active: MenuAction,
    profiles: Vec<MenuAction>,
) -> Vec<MenuAction> {
    let mut items = Vec::new();
    if has_running {
        items.push(active);
        if !profiles.is_empty() {
            items.push(MenuAction::Divider);
        }
    }
    items.extend(profiles);
    items
}

fn running_plus_items(
    running: &'static std::thread::LocalKey<RefCell<Vec<(SessionId, String)>>>,
) -> Vec<MenuAction> {
    running.with(|cell| {
        cell.borrow()
            .iter()
            .map(|(id, _)| MenuAction::OpenRunningSession(*id))
            .collect()
    })
}

fn plus_running_title(id: SessionId) -> String {
    let from_shells = RUNNING_SHELLS.with(|cell| {
        cell.borrow()
            .iter()
            .find(|(session, _)| *session == id)
            .map(|(_, name)| name.clone())
    });
    from_shells
        .or_else(|| {
            RUNNING_AGENTS.with(|cell| {
                cell.borrow()
                    .iter()
                    .find(|(session, _)| *session == id)
                    .map(|(_, name)| name.clone())
            })
        })
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Session".to_owned())
}

/// The session menu's name for a built-in profile row.
///
/// **The shared projection, not the wire fallback.** Koru Terminal rendered
/// these rows through `koru_session_profiles::display_name`, which is where
/// "Codex CLI" reads "Codex" (owner, 2026-09-02); this menu calls the same
/// function, so the projection stays the one place a profile is named. The two non-brand words — the platform shell and an unnamed custom
/// profile — pass through the i18n rows Koru Terminal already owns; nothing
/// new lands in i18n.
///
/// Owned rather than borrowed because the catalogue is built per ask; the
/// alternative was a second copy of the mapping with `'static` names, which
/// is the drift this function exists to end.
pub(crate) fn terminal_profile_label(index: usize) -> String {
    let lang = crate::format::lang();
    built_in_profiles()
        .into_iter()
        .nth(index)
        .map(|profile| {
            koru_session_profiles::display_name(
                &profile,
                koru_i18n::t(lang, koru_i18n::Key::TerminalPlatformShell),
                koru_i18n::t(lang, koru_i18n::Key::TerminalCustomProfile),
            )
            .to_owned()
        })
        // An index the catalogue does not know answers a plain word rather
        // than panicking a draw; nothing constructs one today.
        .unwrap_or_else(|| "Terminal".to_owned())
}

/// The session menu's mark for a built-in profile row: the shared
/// `koru_draw::brand::for_profile` projection over the profile's frozen wire
/// key — the same mapping the session tab draws from, so the row you click
/// and the tab it opens cannot wear different faces. `None` for an index the
/// catalogue does not know, which keeps a plain row rather than panicking a
/// draw.
fn terminal_profile_mark(index: usize) -> Option<koru_draw::brand::ProfileMark> {
    let profile = built_in_profiles().into_iter().nth(index)?;
    match &profile.id {
        SessionProfileKey::BuiltIn(key) => koru_draw::brand::for_profile(key.as_str()),
        SessionProfileKey::Custom(_) => None,
    }
}

fn profile_items_of_kind(kind: ProfileKind) -> Vec<MenuAction> {
    let mut profiles: Vec<_> = built_in_profiles()
        .into_iter()
        .enumerate()
        .filter(|(index, profile)| {
            profile.kind == kind
                && profile.label != koru_session_profiles::ProfileLabel::CodexEmbedded
                && !agent_hidden(profile)
                && !(profile.kind == ProfileKind::Agent && agent_missing(*index))
        })
        .collect();
    // Agents in the person's order (Agent providers); a row with no agent
    // key — a shell — keeps its place after them, in catalogue order.
    AGENT_ORDER.with(|cell| {
        let order = cell.borrow();
        if !order.is_empty() {
            profiles.sort_by_key(|(_, profile)| {
                super::agent_providers::order_rank(&order, profile.label.agent_key())
            });
        }
    });
    profiles
        .into_iter()
        .map(|(index, _)| MenuAction::TerminalProfile(index))
        .collect()
}

/// The Agents tree's right-click menu — Koru Terminal's project menu, spoken
/// in this container's rows.
///
/// *Shell ▸* and *Agents ▸* are **the session menu's own rows**, each opening
/// the same flyout (*Active ▸* when anything of that kind is running, then
/// `built_in_profiles()` partitioned by kind), so one catalogue stands behind
/// every launch surface in the window.
/// A project row adds Rename… and Delete project; the bucket and empty space
/// offer only the launches — the bucket cannot be renamed or deleted
/// (ADR-264), and a menu should not list what cannot be chosen there. For the
/// same reason a folder that is no Git repository is offered no worktree.
pub fn agent_tree_items(
    project: bool,
    has_git: bool,
    has_github: bool,
    can_reset_worktree_order: bool,
    can_reset_session_order: bool,
) -> Vec<MenuAction> {
    let mut items = vec![MenuAction::NewShell, MenuAction::NewAgent];
    if project {
        if has_git || has_github {
            items.push(MenuAction::Divider);
        }
        if has_git {
            items.push(MenuAction::CodeNewWorktree);
        }
        if has_github {
            items.push(MenuAction::CodeViewInGitHub);
        }
        items.push(MenuAction::Divider);
        if has_git && can_reset_worktree_order {
            items.push(MenuAction::CodeResetWorktreeOrder);
        } else if !has_git && can_reset_session_order {
            items.push(MenuAction::CodeResetSessionOrder);
        }
        items.push(MenuAction::SetProjectFolder);
        items.push(MenuAction::Rename);
        items.push(MenuAction::Divider);
        items.push(MenuAction::DeleteProject);
    }
    items
}

/// Context menu items for a Koru Projects worktree row (Frame 6 of
/// `koru-code-experience.pen`).
pub fn worktree_items(
    can_open: bool,
    can_rename: bool,
    can_remove: bool,
    has_github: bool,
    can_reset_session_order: bool,
) -> Vec<MenuAction> {
    let mut items = Vec::new();
    if can_open {
        items.push(MenuAction::CodeNewSession);
        items.push(MenuAction::CodeOpenTerminalHere);
        items.push(MenuAction::Divider);
        items.push(MenuAction::CodeShowInFolder);
        items.push(MenuAction::CodeCopyPath);
    } else {
        items.push(MenuAction::CodeCopyPath);
    }
    if has_github {
        items.push(MenuAction::CodeViewInGitHub);
    }
    if can_reset_session_order || can_rename {
        if !items.is_empty() {
            items.push(MenuAction::Divider);
        }
        if can_reset_session_order {
            items.push(MenuAction::CodeResetSessionOrder);
        }
        if can_rename {
            items.push(MenuAction::Rename);
        }
    }
    if can_remove {
        if !items.is_empty() {
            items.push(MenuAction::Divider);
        }
        items.push(MenuAction::CodeRemoveWorktree);
    }
    items
}

/// **A run row's menu.** One row, because a run has one verb here: the
/// others a person might want — open it, see what it produced — are the
/// row's own click and the run's page. The same one row for a selection of
/// several: what changes is the label's count, not the shape of the menu.
pub fn agent_run_items() -> Vec<MenuAction> {
    vec![MenuAction::DeleteRun]
}

/// A chat row's menu in the Chats navigator — its right-click and its ⋯
/// (koru-ai D86): *Rename…*, *Pin* or *Unpin*, a divider, then *Delete
/// chat*. Rename and the pin are single-only, as a library row's rename is
/// — one field cannot name several chats.
pub fn ai_chat_items(count: usize, pinned: bool) -> Vec<MenuAction> {
    if count > 1 {
        vec![MenuAction::DeleteAiChat]
    } else {
        vec![
            MenuAction::RenameAiChat,
            if pinned {
                MenuAction::UnpinAiChat
            } else {
                MenuAction::PinAiChat
            },
            MenuAction::Divider,
            MenuAction::DeleteAiChat,
        ]
    }
}

/// The first schedule-management increment adds rename. The following
/// vertical increments append edit, lifecycle, and retirement in their final
/// order.
pub fn agent_schedule_items(states: &[koru_delegate_schedule::ScheduleState]) -> Vec<MenuAction> {
    let mut items = Vec::new();
    if states.len() == 1 {
        items.extend([MenuAction::ScheduleRename, MenuAction::ScheduleEdit]);
    }
    if states
        .iter()
        .all(|state| matches!(state, koru_delegate_schedule::ScheduleState::Active { .. }))
    {
        items.push(MenuAction::SchedulePause);
    } else if states
        .iter()
        .all(|state| matches!(state, koru_delegate_schedule::ScheduleState::Paused { .. }))
    {
        items.push(MenuAction::ScheduleResume);
    }
    if !states.is_empty()
        && states
            .iter()
            .all(|state| !matches!(state, koru_delegate_schedule::ScheduleState::Retired))
    {
        items.push(MenuAction::Divider);
        items.push(MenuAction::ScheduleDelete);
    }
    items
}

/// A session row's menu (Q-E7 P8): Koru Terminal's four items in its order —
/// Open in new tab, Move to new window, Move to project ▸, Terminate. No
/// divider, matching Koru Terminal's `session_rows`; the project flyout hangs
/// off *Move to project ▸* through [`submenu`].
pub fn session_items() -> Vec<MenuAction> {
    vec![
        MenuAction::SessionOpenInNewTab,
        MenuAction::Rename,
        MenuAction::SessionMoveToNewWindow,
        MenuAction::SessionMoveToProject,
        MenuAction::SessionTerminate,
    ]
}

/// **An external folder's menu, or an entry's inside one**, in the regular
/// folder menu's order: where it is, its name, what can be made in it, then
/// — below a hairline — what takes it away: an entry goes to the Recycle Bin,
/// an attached folder comes off the workspace, with the line that says its
/// files stay.
///
/// `mutations` is whether this connection can create and rename on disk:
/// `Some(false)` says so in a line of its own, `None` (not yet known) offers
/// nothing and says nothing.
///
/// `access` is the attached folder's own setting for Bots and agents —
/// `Some(true)` when they may write in it — and `None` for an entry inside
/// one, which has no setting of its own. It is the folder's whether or not
/// its disk can be reached now, so it is offered either way.
pub fn directory_entry_items(
    reveal: bool,
    root: bool,
    directory: bool,
    available: bool,
    mutations: Option<bool>,
    access: Option<bool>,
) -> Vec<MenuAction> {
    let mut items = Vec::new();
    if reveal {
        items.push(MenuAction::DirectoryReveal);
    }
    if available && mutations == Some(true) {
        if !root {
            items.push(MenuAction::DirectoryRename);
        }
        if directory {
            items.extend([MenuAction::DirectoryNewFile, MenuAction::DirectoryNewFolder]);
        }
        // Below a hairline, where the regular folder menu has *Move to
        // trash*. The attached folder itself is never deleted from here: it
        // is taken off the workspace, which leaves its files.
        if !root {
            items.extend([MenuAction::Divider, MenuAction::DirectoryRecycle]);
        }
    } else if mutations == Some(false) {
        items.push(MenuAction::DirectoryMutationUnavailable);
    }
    if let Some(write) = access.filter(|_| root) {
        items.extend([MenuAction::Divider, MenuAction::DirectoryMcpAccess(write)]);
    }
    if root {
        items.extend([
            MenuAction::Divider,
            MenuAction::DirectoryRemoveHint,
            MenuAction::DirectoryRemove,
        ]);
    }
    items
}

/// The Library `+`: a document, a folder and an external folder, then the one
/// Import list — what can be added where the person is (the user's 2026-12-02
/// notes). The external folder sits under the folder, its sibling, in its own
/// colour; it is offered only where this build can attach one.
pub fn library_add_items(external_folders: bool) -> Vec<MenuAction> {
    let mut items = vec![MenuAction::LibraryAddDocument, MenuAction::LibraryAddFolder];
    if external_folders {
        items.push(MenuAction::LibraryAddExternalFolder);
    }
    items.extend([MenuAction::Divider, MenuAction::ImportAs]);
    items
}

/// Formats behind *Import…* / *Import content…*. A projection of the shell's
/// format registry (`koru_workspace_host::formats`): registering an importer with a
/// `menu_name` lists it here, and nothing else has to change.
/// **The one Import list**: *Import files…*, a rule, then every content
/// format [`import_items`] lists. Every *Import…* in the app opens it — the
/// New… launcher's tile, a menu's *Import… ▸* flyout and the explore
/// column's `…` — so the choice between files and content is made in one
/// place, the same way, wherever somebody started.
pub fn import_menu_items() -> Vec<MenuAction> {
    let mut items = vec![MenuAction::ImportFiles, MenuAction::Divider];
    items.extend(import_items());
    items
}

pub fn import_items() -> Vec<MenuAction> {
    koru_workspace_host::formats::import_menu_formats()
        .into_iter()
        .map(|descriptor| MenuAction::ImportFormat(descriptor.id))
        .collect()
}

/// A trashed item's menu: put it back, or really remove it.
///
/// **There is no "Restore to…".** Restore puts a document back where it came
/// from, and picking a destination needs a folder chooser over the library tree
/// that does not exist yet. A row that opened nothing would teach nothing; see
/// `docs/deferred/`.
pub fn trashed_items() -> Vec<MenuAction> {
    vec![
        MenuAction::Restore,
        MenuAction::Divider,
        MenuAction::DeletePermanently,
    ]
}

/// The Trash tab's own `…`.
pub fn trash_items() -> Vec<MenuAction> {
    vec![MenuAction::EmptyTrash]
}

/// The overflow beside the selected routine's title.
pub(super) fn routine_detail_items() -> Vec<MenuAction> {
    vec![
        MenuAction::ViewMetrics,
        MenuAction::RoutineAccess,
        MenuAction::Divider,
        MenuAction::RoutineDelete,
    ]
}

/// A document's `…`, in its title row.
pub fn document_items() -> Vec<MenuAction> {
    shown(vec![MenuAction::OpenInChat, MenuAction::AssignDocument])
}

/// A file's `…` (the koru-file-status design): a copy elsewhere, a new
/// name, the disk's version; then where the file lives — in the file
/// manager, in its own app, as a path. A Markdown file also offers the other
/// way to show it (`view`). There is no Save: edits save themselves.
///
/// A preview offers what its file can become first — the banner's buttons,
/// reachable from the keyboard and a screen reader here — and keeps only
/// the rows that read it: nothing in a preview can be saved or renamed.
pub fn open_file_items(
    view: Option<crate::notepad_view::Action>,
    preview: &[crate::notepad_view::Action],
) -> Vec<MenuAction> {
    let [copy, rename, reload, reveal, open, path] =
        crate::notepad_view::Action::ALL.map(MenuAction::File);
    let mut items: Vec<_> = if preview.is_empty() {
        vec![copy, rename, reload]
    } else {
        let mut items: Vec<_> = preview.iter().copied().map(MenuAction::File).collect();
        items.extend([MenuAction::Divider, reload]);
        items
    };
    items.extend(view.map(MenuAction::File));
    items.extend([MenuAction::Divider, reveal, open, path]);
    items
}

/// A rail list's menu: the three things you can do to a list.
///
/// **Three rows, and no fourth.** SPEC §8 gives a list a name, a swatch and an
/// existence, and that is all there is to manage — reordering is the rail's own
/// gesture when it grows one, and *Open* is what the row already does on a plain
/// click. The divider is what keeps the red row from sitting flush against the
/// two that change a label.
pub fn list_items(nested: bool) -> Vec<MenuAction> {
    let mut items = vec![
        MenuAction::RailOpenInNewTab,
        MenuAction::Divider,
        MenuAction::ListNewInside,
    ];
    // Only a list that is inside another has somewhere to be moved out to.
    if nested {
        items.push(MenuAction::ListMoveToTop);
    }
    items.extend([
        MenuAction::Divider,
        MenuAction::ListRename,
        MenuAction::ListColor,
        MenuAction::Divider,
        MenuAction::ListDelete,
    ]);
    items
}

/// A queue row's menu: one row, because a computed queue has nothing to rename,
/// recolour or delete — and *Open in new tab* is still a thing you can do to it.
pub fn rail_bucket_items() -> Vec<MenuAction> {
    vec![MenuAction::RailOpenInNewTab]
}

/// The swatches behind *Color*, one row per token in the shared accent set,
/// each wearing its colour (`MenuItem::swatch`) ahead of its name.
pub fn list_color_items() -> Vec<MenuAction> {
    koru_draw::theme::ACCENT_TOKENS
        .into_iter()
        .map(MenuAction::ListSwatch)
        .collect()
}

/// A Tasks page's `+`: the note inline (or hidden, when it is shown), and
/// files as context.
pub fn page_plus_items(shown: bool) -> Vec<MenuAction> {
    vec![
        MenuAction::PageDescription { shown },
        MenuAction::PageAttach,
        MenuAction::PageAddExisting,
    ]
}

/// The attachments lane's `+`: the page's menu without the note — the lane
/// is about what the page holds, not what it says.
pub fn page_lane_items() -> Vec<MenuAction> {
    vec![MenuAction::PageAttach, MenuAction::PageAddExisting]
}

/// A document linked to a Tasks page: what a document's own row offers to
/// open it, then taking it off the page — which leaves the document where
/// it is.
pub fn page_link_items() -> Vec<MenuAction> {
    vec![
        MenuAction::OpenInNewTab,
        MenuAction::OpenDocumentInNewWindow,
        MenuAction::CopyUrl,
        MenuAction::Rename,
        MenuAction::Divider,
        MenuAction::DetachFromPage,
    ]
}

/// A local file offers its file-row actions; a foreign file offers Open and
/// Save As. Both can be detached without removing the file.
pub fn page_attachment_items(note: Option<bool>) -> Vec<MenuAction> {
    // No local manifest row means the file belongs elsewhere (or its
    // ownership is still unknown). Only reads and detaching are available.
    let mut items = match note {
        Some(_) => file_items(1, note),
        None => vec![MenuAction::OpenFileInApp, MenuAction::SaveFileAs],
    };
    items.push(MenuAction::Divider);
    items.push(MenuAction::DetachFromPage);
    items
}

/// `"teal"` → `"Teal"`. ASCII, because the tokens are.
fn color_label(token: &str) -> String {
    let mut chars = token.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// The workspace menu, built against the workspace as it is now.
///
/// Grouped by what the groups cost you: getting there, changing how it looks,
/// getting at its files, and the two that change whether it is in your life.
pub fn workspace_items(pinned: bool, archived: bool, deleted: bool) -> Vec<MenuAction> {
    let mut items = vec![
        MenuAction::Open,
        MenuAction::OpenInNewWindow,
        MenuAction::Divider,
        MenuAction::Rename,
        MenuAction::ChangeIconAndColor,
        if pinned {
            MenuAction::Unpin
        } else {
            MenuAction::Pin
        },
        MenuAction::MoveWorkspaceUp,
        MenuAction::MoveWorkspaceDown,
        MenuAction::Divider,
        MenuAction::MoveToProfile,
        MenuAction::CopyWorkspaceId,
        MenuAction::Export,
        MenuAction::Divider,
    ];
    if deleted {
        items.push(MenuAction::RestoreWorkspace);
    } else {
        items.push(if archived {
            MenuAction::Unarchive
        } else {
            MenuAction::Archive
        });
        items.push(MenuAction::Delete);
    }
    items
}

/// The profile menu, opened by right-clicking the rail's profile tile or a
/// Profile row in the switcher popover.
pub fn profile_items() -> Vec<MenuAction> {
    vec![
        MenuAction::Rename,
        MenuAction::ChangeIconAndColor,
        MenuAction::Divider,
        MenuAction::ProfileSettings,
    ]
}

/// The caption overflow menu: window state first, application destinations
/// after it. Minimize, maximize and close remain direct caption controls.
///
/// The first row reads off the window's state rather than naming both halves —
/// the `Pin`/`Unpin` precedent, and for the reason this module's header gives: the
/// list is fixed when the menu opens, so a row cannot relabel itself between the
/// press and the release.
///
/// `recording` is whether *this* window is mid-lifecycle (countdown, starting,
/// recording, stopping): the row then reads **Stop recording**. Another window
/// holding the process's one recording is a different answer — the row still
/// reads Start, and [`MainView::item_is_enabled`](crate::mainview::MainView)
/// dims it.
pub fn window_items(pinned: bool, _maximized: bool, recording: bool) -> Vec<MenuAction> {
    let mut items = vec![
        if pinned {
            MenuAction::WindowUnpinTop
        } else {
            MenuAction::WindowAlwaysOnTop
        },
        MenuAction::Divider,
        MenuAction::HeaderTheme,
        MenuAction::HeaderZoom,
        MenuAction::Divider,
        MenuAction::HeaderSettings,
    ];
    if OVERFLOW_HIDDEN_ROWS_SHOWN {
        items.push(MenuAction::HeaderSupport);
    }
    if koru_channel::ReleaseChannel::this_build_is_internal()
        && crate::build_stamp::caption_branch().is_some()
    {
        items.push(MenuAction::HeaderBranch);
    }
    if OVERFLOW_HIDDEN_ROWS_SHOWN {
        items.extend([
            MenuAction::HeaderShortcuts,
            MenuAction::HeaderMobile,
            MenuAction::Divider,
            MenuAction::HeaderUpdates,
        ]);
        // The session recorder is an internal Windows tool
        // (the internal session-recorder design): a public build never shows the row.
        // `cfg!` rather than `#[cfg]` so the construction type-checks on every
        // platform and the variant is never dead code.
        if cfg!(windows) && koru_channel::ReleaseChannel::this_build_is_internal() {
            items.push(MenuAction::Divider);
            items.push(if recording {
                MenuAction::HeaderStopRecording
            } else {
                MenuAction::HeaderStartRecording
            });
        }
    }
    items
}

/// **Hidden legacy destinations.** Support,
/// Keyboard shortcuts, Get the mobile app, Updates and the session recorder's
/// row are left out of [`window_items`]. Each is still built and handled, so
/// turning this on puts every row back where it was. The recorder's chord (F9)
/// is unaffected.
pub(crate) const OVERFLOW_HIDDEN_ROWS_SHOWN: bool = false;

/// **The zoom row's controls, and what pressing each one does** — one list, so
/// the glyph and the action behind it cannot drift apart.
///
/// The readout in the middle answers `None`, which is what makes it a readout
/// rather than a fourth button.
///
/// Controls read live state while their labels and bounds remain stable. The
/// number reflects each zoom change immediately. The panel still cannot
/// resize under the pointer, because [`koru_ui::Control`]'s widths are
/// constants rather than measurements — `100%` and `90%` occupy the same cell.
///
/// **The factor is a parameter, not a read of the global**, so every answer
/// here — which glyph, which end of the range, what the readout says — is a
/// pure function of one float that a test can name. `row_controls` is the one
/// line that reaches for `theme::zoom()`.
pub fn zoom_controls(zoom: f32) -> Vec<(Control, Option<MenuAction>)> {
    vec![
        (
            Control::Link {
                label: koru_i18n::t(crate::format::lang(), koru_i18n::Key::UiLabReset).to_owned(),
                visible: theme::clamp_zoom(zoom) != 1.0,
            },
            Some(MenuAction::ZoomActualSize),
        ),
        (
            Control::Button {
                glyph: koru_draw::icons::MINUS,
                enabled: theme::can_zoom_out(zoom),
            },
            Some(MenuAction::ZoomOut),
        ),
        (Control::Readout(theme::zoom_percent(zoom)), None),
        (
            Control::Button {
                glyph: koru_draw::icons::PLUS,
                enabled: theme::can_zoom_in(zoom),
            },
            Some(MenuAction::ZoomIn),
        ),
    ]
}

/// What pressing control `control` of `row` does, or `None` for a readout and
/// for any row that has no controls at all.
pub fn control_action(row: MenuAction, control: usize) -> Option<MenuAction> {
    row_controls(row).into_iter().nth(control)?.1
}

/// **What a stepper control says when you rest on it**: what it does, and the
/// chord that does the same thing.
///
/// A glyph is a good button and a poor label — `−` says *which way* and nothing
/// about how far, and `↺` says *back* without saying back to what. The chip
/// answers both, and teaches the chord on the way, which is the whole reason a
/// menu carries chords at all.
///
/// **`Section::Tooltip`, not `Section::Menu`.** Whether a chord appears in a
/// hover chip and whether it appears in a row's quiet right-hand column are two
/// separate settings, and this is a chip. The words and the chord both come
/// from the registry through the action, so neither can drift from what the
/// keyboard actually does.
///
/// `None` for a readout, and for any row with no controls.
pub fn control_tooltip(row: MenuAction, control: usize) -> Option<(String, Option<String>)> {
    if matches!(
        row_controls(row).get(control)?.0,
        Control::Link { visible: false, .. }
    ) {
        return None;
    }
    let action = control_action(row, control)?;
    Some((
        action.label().into_owned(),
        action
            .shortcut_id()
            .and_then(|id| koru_keys::show_hint(id, koru_keys::Section::Tooltip)),
    ))
}

/// The controls a row carries, paired with their actions. One row has any
/// today; the shape is a lookup rather than an `if` so a second stepper is a
/// new arm rather than a new mechanism.
fn row_controls(row: MenuAction) -> Vec<(Control, Option<MenuAction>)> {
    match row {
        MenuAction::ThreadPick(pick) if pick.routine => vec![(
            Control::Button {
                glyph: koru_draw::icons::PENCIL,
                enabled: true,
            },
            Some(MenuAction::EditPickedRoutine(pick)),
        )],
        MenuAction::WindowAlwaysOnTop | MenuAction::WindowUnpinTop => vec![(
            Control::Toggle {
                on: row == MenuAction::WindowUnpinTop,
            },
            Some(row),
        )],
        MenuAction::HeaderZoom => zoom_controls(theme::zoom()),
        MenuAction::HeaderTheme => [
            theme::ThemePreference::System,
            theme::ThemePreference::Light,
            theme::ThemePreference::Dark,
        ]
        .into_iter()
        .map(|preference| {
            (
                Control::Segment {
                    label: theme_menu_label(preference).to_owned(),
                    selected: theme::theme_preference() == preference,
                },
                Some(MenuAction::WindowTheme(preference)),
            )
        })
        .collect(),
        _ => Vec::new(),
    }
}

fn theme_menu_label(preference: theme::ThemePreference) -> &'static str {
    let key = match preference {
        theme::ThemePreference::System => koru_i18n::Key::SettingsSystem,
        theme::ThemePreference::Light => koru_i18n::Key::SettingsLight,
        theme::ThemePreference::Dark => koru_i18n::Key::SettingsDark,
    };
    koru_i18n::t(crate::format::lang(), key)
}

/// How many controls `items` carry between them — the ids a menu reserves
/// beyond its rows' (see [`ContextMenu::control_instance`]).
fn controls_total(items: &[MenuAction]) -> usize {
    items.iter().map(|item| row_controls(*item).len()).sum()
}

/// What *Arrange Window* opens.
///
/// The two halves, then the way back out of them.
#[cfg(windows)]
pub fn arrange_items() -> Vec<MenuAction> {
    vec![
        MenuAction::WindowSnapLeft,
        MenuAction::WindowSnapRight,
        MenuAction::Divider,
        MenuAction::WindowResetPosition,
    ]
}

/// Whether choosing this row opens a submenu rather than doing something.
///
/// One row today. It carries a `›` at its right-hand end instead of a chord,
/// which is the only visual difference between "this acts" and "there is more
/// behind this".
pub fn submenu(self_: MenuAction) -> Option<Vec<MenuAction>> {
    if let MenuAction::ChatStatus(current) = self_ {
        return Some(
            [false, true]
                .into_iter()
                .map(|unread| MenuAction::ChatUnread {
                    unread,
                    selected: unread == current,
                })
                .collect(),
        );
    }
    if let MenuAction::DirectoryMcpAccess(current) = self_ {
        return Some(
            [false, true]
                .into_iter()
                .map(|write| MenuAction::DirectoryMcpAccessIs {
                    write,
                    selected: write == current,
                })
                .collect(),
        );
    }
    if self_ == MenuAction::TerminalTheme {
        return Some(vec![
            MenuAction::TerminalThemeIs(None),
            MenuAction::Divider,
            MenuAction::TerminalThemeIs(Some("light")),
            MenuAction::TerminalThemeIs(Some("dark")),
        ]);
    }
    if self_ == MenuAction::TerminalFont {
        let mut items = vec![MenuAction::TerminalFontIs(None), MenuAction::Divider];
        items.extend(
            koru_settings::FontFamily::ALL
                .iter()
                .copied()
                .filter(|family| family.is_mono())
                .map(|family| MenuAction::TerminalFontIs(Some(family.token()))),
        );
        items.push(MenuAction::Divider);
        items.push(MenuAction::TerminalFontMore);
        return Some(items);
    }
    if self_ == MenuAction::ImportAs {
        return Some(import_menu_items());
    }
    if self_ == MenuAction::ExportAs {
        return Some(export_items());
    }
    if self_ == MenuAction::Attributes {
        return Some(attribute_items());
    }
    if self_ == MenuAction::ListColor {
        return Some(list_color_items());
    }
    if self_ == MenuAction::NewShell {
        return Some(shell_plus_items());
    }
    if self_ == MenuAction::NewAgent {
        return Some(agent_plus_items());
    }
    if self_ == MenuAction::ActiveShells {
        let items = running_plus_items(&RUNNING_SHELLS);
        return (!items.is_empty()).then_some(items);
    }
    if self_ == MenuAction::ActiveAgents {
        let items = running_plus_items(&RUNNING_AGENTS);
        return (!items.is_empty()).then_some(items);
    }
    if self_ == MenuAction::Move {
        use koru_editor::SplitSide;
        return Some(vec![
            MenuAction::MoveToSplit(SplitSide::Up),
            MenuAction::MoveToSplit(SplitSide::Right),
            MenuAction::MoveToSplit(SplitSide::Down),
            MenuAction::MoveToSplit(SplitSide::Left),
        ]);
    }
    if self_ == MenuAction::SessionMoveToProject {
        return Some(session_project_items());
    }
    if self_ == MenuAction::MoveToProfile {
        let items = workspace_destination_items();
        return (!items.is_empty()).then_some(items);
    }
    #[cfg(windows)]
    if self_ == MenuAction::WindowArrange {
        return Some(arrange_items());
    }
    let _ = self_;
    None
}

/// `items` minus every row this build hides
/// ([`MenuAction::shown_in_product`]), with the dividers tidied so a hidden
/// group leaves no doubled, leading or trailing rule behind. Identity-based:
/// rows are filtered before the menu exists, so every index the menu hands
/// out afterwards names a row it is showing.
pub fn shown(items: Vec<MenuAction>) -> Vec<MenuAction> {
    // Untouched when nothing is hidden, so a menu built with every surface on
    // is exactly the menu its builder wrote.
    if items.iter().all(|item| item.shown_in_product()) {
        return items;
    }
    let mut out: Vec<MenuAction> = Vec::with_capacity(items.len());
    for item in items {
        if !item.shown_in_product() {
            continue;
        }
        if item == MenuAction::Divider && out.last().is_none_or(|last| *last == MenuAction::Divider)
        {
            continue;
        }
        out.push(item);
    }
    while out.last() == Some(&MenuAction::Divider) {
        out.pop();
    }
    out
}

/// The menu, as the container holds it: the subject it acts on, plus the
/// shared widget that places and paints the rows.
///
/// **`Deref` to the widget is deliberate.** Every call site keeps reading
/// `menu.hover`, `menu.items()`, `menu.panel(..)` and `menu.draw(..)` exactly
/// as it did when the geometry lived here — only the subject is this
/// wrapper's own.
#[derive(Clone)]
pub struct ContextMenu {
    /// What the menu acts on — whatever was under the cursor when it opened.
    pub subject: MenuSubject,
    /// **This opening of this menu**, numbered once and never reused.
    ///
    /// The rows are fixed when a menu opens and the subject with them, so two
    /// openings of "the tab menu" are two different lists over two different
    /// tabs. A client that queued a request against the first must not have it
    /// land on the second — §5's *never route a stale action to a new menu
    /// that reused an ID* — and an identity built from the subject, or from a
    /// row's position alone, would do precisely that. Minted here, in the one
    /// place every menu is constructed, the way `Tab::id` is.
    ///
    /// **A block of numbers, not one.** `instance + 1 + i` is row `i`'s own
    /// id, reserved with the menu, so no two live rows anywhere can share one.
    /// Rows never move within an opening — they are fixed when it opens — so
    /// an offset inside the block is a stable identity for exactly as long as
    /// the identity is allowed to exist, which is what *transient surfaces
    /// have an instance lifetime* means. A row is therefore addressed by
    /// reading the tree rather than by a locator built in advance, the same as
    /// any menu on any platform.
    ///
    /// Accessibility and optional UI inspection share it; nothing persists it.
    pub instance: u64,
    inner: koru_ui::Menu<MenuAction>,
}

/// Reserve `rows + 1` ids for one opening of a menu: the menu, then a row each.
///
/// Monotonic and never reused: a number that could come round again is the bug
/// this exists to prevent. The counter only moves forward, and a process would
/// have to open menus for longer than the universe has existed to wrap it.
pub(super) fn mint_menu_instance(rows: usize) -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(rows as u64 + 1, Ordering::Relaxed)
}

impl std::ops::Deref for ContextMenu {
    type Target = koru_ui::Menu<MenuAction>;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl std::ops::DerefMut for ContextMenu {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

impl MenuSubject {
    /// Contextual right-click / row-action menus (Lane 1) stay text-only so
    /// every label shares one clean left rail. App chrome, launchers and
    /// pickers (Lane 2) keep their leading icons.
    pub fn is_text_only(&self) -> bool {
        matches!(
            self,
            Self::Tab(_)
                | Self::Nodes(_)
                | Self::Files(_)
                | Self::PageAttachment { .. }
                | Self::Worktree { .. }
                | Self::AgentTree { .. }
                | Self::AgentSession { .. }
                | Self::AgentRuns { .. }
                | Self::AgentSchedules { .. }
                | Self::AiChat { .. }
                | Self::Task { .. }
                | Self::Tasks { .. }
                | Self::List(_)
                | Self::RailTarget(_)
                | Self::Workspace(_)
                | Self::Profile(_)
                | Self::Trashed(_)
                | Self::Trash
                | Self::RunPill { .. }
                | Self::Routine { .. }
                | Self::BotConversation { .. }
                // A folder kept on disk, or an entry in one: the same
                // right-click menu a Koru folder's row opens (`Nodes`), so
                // it is drawn the same way.
                | Self::DirectoryEntry { .. }
        )
    }
}

/// Never hide swatches, brand marks or reserved avatar slots — those leading
/// visuals *are* the picker's content (e.g. a list heading's colour picker).
fn menu_is_text_only(subject: &MenuSubject, items: &[MenuAction]) -> bool {
    use koru_ui::MenuItem as _;
    subject.is_text_only()
        && !items.iter().any(|item| {
            item.swatch().is_some() || item.brand_icon().is_some() || item.reserved_lead() > 0.0
        })
}

/// Submenus that are Lane 2 pickers or launchers keep their leading icons and
/// swatches even when opened from a text-only parent menu.
fn submenu_keeps_icons(items: &[MenuAction]) -> bool {
    items.iter().any(|a| {
        matches!(
            a,
            MenuAction::AttributeTags
                | MenuAction::AttributeColor
                | MenuAction::AttributeDue
                | MenuAction::AttributePriority
                | MenuAction::ListSwatch(_)
                | MenuAction::TerminalProfile(_)
                | MenuAction::ActiveShells
                | MenuAction::ActiveAgents
                | MenuAction::ManageAgents
                | MenuAction::ImportFiles
                | MenuAction::ImportFormat(_)
                | MenuAction::WindowSnapLeft
                | MenuAction::WindowSnapRight
                | MenuAction::WindowResetPosition
        )
    })
}

impl ContextMenu {
    /// Reuse this opening's native projection IDs in read-only inspection.
    /// Flyout ownership comes from the host's actual parent row, never from
    /// proximity of the independently clamped panels.
    pub fn draw_inspected(
        &self,
        scene: &mut vello::Scene,
        root: vello::kurbo::Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
        enabled: &[bool],
        owner_row: Option<u64>,
    ) {
        let row_occurrence = |i| Some(self.row_instance(i));
        self.inner.draw_with_inspection(
            scene,
            root,
            engine,
            viewport,
            enabled,
            koru_ui::menu::KoruMenuInspection {
                occurrence: Some(self.instance),
                row_occurrence: Some(&row_occurrence),
                owner_row,
                // The existing host does not retain a trigger occurrence for
                // every opening. A subject or anchor is not that identity.
                trigger: None,
            },
        );
    }

    pub fn new(
        engine: &mut TextEngine,
        subject: MenuSubject,
        anchor: (f32, f32),
        items: Vec<MenuAction>,
    ) -> Self {
        Self::aligned(engine, subject, anchor, items, Anchor::Cursor)
    }

    /// ...with the corner said out loud. What a `…` button uses.
    pub fn aligned(
        engine: &mut TextEngine,
        subject: MenuSubject,
        anchor: (f32, f32),
        items: Vec<MenuAction>,
        align: Anchor,
    ) -> Self {
        let items = shown(items);
        Self {
            instance: mint_menu_instance(items.len() + controls_total(&items)),
            inner: if matches!(items.first(), Some(MenuAction::ThreadPick(_))) {
                let width = koru_ui::menu::measure_width(engine, &items).clamp(264., 304.);
                let below = (anchor.0 - width * 0.5, anchor.1);
                koru_ui::Menu::at_width(below, items, align, width)
            } else if matches!(
                subject,
                MenuSubject::BotRoster { .. }
                    | MenuSubject::BotSelection { .. }
                    | MenuSubject::CodeActions
            ) {
                // Bots and Projects menus use the same base width. Longer
                // translations and larger text can still widen the panel.
                let width = koru_ui::menu::measure_width(engine, &items).max(208.0);
                koru_ui::Menu::at_width(anchor, items, align, width)
            } else if menu_is_text_only(&subject, &items) {
                koru_ui::Menu::text_only(engine, anchor, items, align)
            } else {
                koru_ui::Menu::aligned(engine, anchor, items, align)
            },
            subject,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn for_tab(
        engine: &mut TextEngine,
        tab: usize,
        document: bool,
        pinnable: bool,
        pinned: bool,
        show_title: bool,
        mcp: Option<bool>,
        terminal_look: bool,
        code_switch: Option<MenuAction>,
        anchor: (f32, f32),
    ) -> Self {
        Self::new(
            engine,
            MenuSubject::Tab(tab),
            anchor,
            tab_items_for(
                document,
                pinnable,
                pinned,
                show_title,
                mcp,
                terminal_look,
                code_switch,
            ),
        )
    }

    /// A flyout beside its parent row — see [`koru_ui::Menu::as_submenu`].
    /// Text-only parent menus open text-only submenus unless the submenu is a
    /// picker or launcher whose icons/swatches carry meaning (`Attributes`,
    /// `Color`, `Shell`, `Agents`, `Import`, `Arrange`).
    pub fn as_submenu(
        engine: &mut TextEngine,
        subject: MenuSubject,
        parent: Rect,
        items: Vec<MenuAction>,
        viewport: (f32, f32),
    ) -> Self {
        let items = shown(items);
        let inner = if subject.is_text_only() && !submenu_keeps_icons(&items) {
            koru_ui::Menu::as_submenu_text_only(engine, parent, items, viewport)
        } else {
            koru_ui::Menu::as_submenu(engine, parent, items, viewport)
        };
        Self {
            subject,
            instance: mint_menu_instance(inner.items().len() + controls_total(inner.items())),
            inner,
        }
    }

    /// The same menu at a width somebody else measured — see
    /// [`koru_ui::Menu::at_width`].
    #[cfg(test)]
    pub fn at_width(
        subject: MenuSubject,
        anchor: (f32, f32),
        items: Vec<MenuAction>,
        align: Anchor,
        width: f32,
    ) -> Self {
        let items = shown(items);
        Self {
            subject,
            instance: mint_menu_instance(items.len() + controls_total(&items)),
            inner: koru_ui::Menu::at_width(anchor, items, align, width),
        }
    }

    /// Where this menu was anchored. Tests only.
    #[cfg(test)]
    pub fn anchor_for_test(&self) -> (f32, f32) {
        self.inner.anchor_for_test()
    }

    /// The accessibility id of row `i` of this opening. See
    /// [`instance`](ContextMenu::instance).
    pub fn row_instance(&self, i: usize) -> u64 {
        self.instance + 1 + i as u64
    }

    /// …and the row an id names, if it is one of this opening's.
    pub fn row_of_instance(&self, id: u64) -> Option<usize> {
        let offset = id.checked_sub(self.instance + 1)?;
        let i = usize::try_from(offset).ok()?;
        (i < self.items().len()).then_some(i)
    }

    /// The accessibility id of control `c` of row `row` — the ids after the
    /// rows' in this opening's block, in row order then control order, so a
    /// stepper's `−` and a strip's logos are each named once and never by a
    /// row's number.
    pub fn control_instance(&self, row: usize, c: usize) -> u64 {
        let before: usize = self
            .items()
            .iter()
            .take(row)
            .map(|item| row_controls(*item).len())
            .sum();
        self.instance + 1 + self.items().len() as u64 + (before + c) as u64
    }

    /// …and the control an id names, if it is one of this opening's.
    pub fn control_of_instance(&self, id: u64) -> Option<(usize, usize)> {
        let offset = id.checked_sub(self.instance + 1 + self.items().len() as u64)?;
        let mut rest = usize::try_from(offset).ok()?;
        for (row, item) in self.items().iter().enumerate() {
            let n = row_controls(*item).len();
            if rest < n {
                return Some((row, rest));
            }
            rest -= n;
        }
        None
    }
}

#[cfg(test)]
mod tests;
