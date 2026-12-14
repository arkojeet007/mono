// SPDX-License-Identifier: MPL-2.0

//! The container: a caption row of tabs, two collapsible side columns, and the
//! active tab's view between them.
//!
//! This is the one thing only something that can see every view crate is able to
//! say — which is why it lives in the manager rather than in `koru-shell-chrome`. The
//! chrome knows *where* things are; this knows what they mean.
//!
//! ## What is in which file
//!
//! | | |
//! | --- | --- |
//! | `mod.rs` | the struct, what a tab means, and `impl View` — the routing |
//! | [`open`] | how a document arrives in a tab — Explore, pills, replace, land |
//! | [`nav`] | where the window is standing, and how it gets back |
//! | [`tabset`] | the open tabs as a type, holding the active-index invariant |
//! | [`layout`] | cutting the window up, and keeping the visible tab laid out |
//! | [`draw`] | the caption row, and the order a frame goes down in |
//! | [`session`] | what survives a restart |
//! | [`panel`] | one side column, and its slide |
//! | [`tabslide`] | how far a reordered tab still has to travel |
//! | [`tab`] | `Tab` and `TabView` — what a tab holds |
//! | [`keys`] | the chords the container claims before the view sees them |
//!
//! ## It implements `View` and not `Editing`, deliberately
//!
//! A container has no `Body` and no `ViewState`, so [`Editing`] is not even
//! implementable here — and that is the payoff rather than a limitation. The
//! eight method names the two traits share (`key`, `mouse_down`, `mouse_move`,
//! `mouse_up`, `mouse_double_click`, `scroll_by`, `set_viewport`, `adopt`) are a
//! silent-dispatch hazard wherever both are in scope. Confining that to
//! [`Leaf`], where it is already solved with inherent methods and covered by the
//! suite, means the container cannot reintroduce it.
//!
//! ## The leaf keeps believing it owns a window
//!
//! Rather than teaching `ViewState` about insets, the container **lies about the
//! window**: it passes the content rect's *size* as the viewport and subtracts
//! the content rect's *origin* from every pointer coordinate before delegating.
//! Everything inside — scroll clamping, the scrollbar's geometry, `over_content`,
//! the toolbar's hit test — is then correct with no change at all.
//!
//! Three things that scheme does not cover, each handled here:
//!
//! - `View::draw`'s `pointer` is window-space and feeds the link tooltip, so it
//!   is translated alongside the transform.
//! - `scroll_by` carries no coordinates, so the wheel is routed on the last
//!   pointer position this view remembers.
//! - `hover_at` resolves a row from `y` alone and ignores `x`, so a pointer over
//!   a side column would still light a row. The leaf is only asked for a cursor
//!   while the pointer is inside content, and its hover is cleared on the way
//!   out.

#[cfg(test)]
mod harness;
#[cfg(test)]
mod profile_menu_tests;

/// What this window offers a screen reader, and what a request to one of its
/// controls means. A focused module rather than another subsystem grown
/// inside this file (§7.10); this file gets four small `impl View` methods
/// that call into it.
pub(crate) mod accessibility;
mod agent_account_ops;
mod agent_cli_updates;
mod agent_install;
mod agent_mcp;
mod agent_providers;
mod bot_context;
mod bot_lifecycle;
mod bot_onboard;
mod bot_roster;
mod bot_work;
mod bots;
mod canvas;
mod canvas_chain;
mod canvas_runs;
mod chat_status;
mod chrome_debug;
mod chrome_focus;
mod closed_tabs;
#[cfg(all(windows, feature = "cloud-bot-preview"))]
mod cloud_setup;
pub(crate) mod cloud_sync;
pub(crate) mod context_menu;
pub(crate) mod delegate;
pub(crate) mod dictation;
mod document_appearance;
mod document_previews;
pub(crate) mod draw;
mod error_dialog;
mod file_images;
mod file_paste;
mod file_preview;
mod files_reader;
mod font_picker;
mod help_menu;
mod history;
mod icon_action;
mod import_dialog;
mod keys;
mod launcher;
pub(crate) mod layout;
mod link_device;
pub(crate) mod linked_devices;
mod mini_app;
mod mini_app_artifacts;
mod mini_app_pins;
mod move_to;
mod nav;
mod nav_debug;
mod new_bot;
mod new_document;
mod new_list;
mod open;
pub mod panes;
mod place_chooser;
mod profile_probe;
mod profile_wait;
mod quick_switch;
mod rail_overflow;
mod reader_offer;
mod recording;
mod reminder_creation;
mod reminder_management;
mod reminder_shell;
mod reminders;
mod reminders_view;
mod routine_startup;
pub(crate) mod routing;
mod run_trash;
mod runs;
mod schedules;
mod session;
mod session_backend;
mod session_lanes;
mod snapshot_prompt;
pub mod tab;
pub mod tab_rules;
mod task_events;
pub(crate) mod taskcounts;
pub(crate) mod tasks;
mod terminal_look;
pub(crate) mod trash;
mod update_ui;
mod welcome_progress;
mod workspace_controller;
mod workspace_icon;
mod workspace_menu;
mod workspace_rename;
mod zoomlabel;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use std::collections::{HashMap, HashSet};

use koru_ai_provider::{CredentialStore, OsCredentialStore, SecretString};
use koru_ai_ui::ChatSurface;
use koru_app_shell::panel::Panel;
use koru_app_shell::tabslide::TabSlides;
use koru_app_shell::tabstrip::TabStrip;
use koru_shell_chrome::regions::{self, Hit, Regions};
use koru_shell_chrome::tabs;
use koru_workspace_host::routing::{Blockers, ModalKind, PromptKind};
use koru_workspace_host::{PaneRequest, Settings, View, ZoomIntent};

/// The same workspace, in this crate's vocabulary.
///
/// **Two `WorkspaceId` types and no conversion between them**, because the
/// neutral surfaces speak `koru-store-core`'s ids and Koru's model speaks
/// `koru-core`'s. They are the same uuid; a `From` impl would need one crate
/// to depend on the other, which is the coupling the surface split exists to
/// avoid. So it is spelled once, here, where the seam is.
/// What a Profile controller's effect asks of the window, as the
/// `PaneRequest` the shell carries out. **One mapping**, so no caller spells
/// what the controller's effects mean a second time.
fn profiles_effect_request(effect: crate::manage::profiles::Effect) -> PaneRequest {
    use crate::manage::profiles::Effect;
    match effect {
        Effect::OpenWebsite(url) => PaneRequest::OpenWebsite(url),
        Effect::OpenUri(uri) => PaneRequest::OpenUri(uri),
        Effect::CreateConnectedProfile { owner_scope, draft } => {
            PaneRequest::CreateConnectedProfile { owner_scope, draft }
        }
        Effect::RestoreLocalProfile(profile) => PaneRequest::RestoreLocalProfile { profile },
        Effect::SwitchProfile(profile) => PaneRequest::SwitchProfile(profile),
        Effect::BindAccount {
            profile,
            expected_identity_id,
            new_identity_id,
        } => PaneRequest::BindLocalProfileAccount {
            profile,
            expected_identity_id,
            new_identity_id,
        },
        Effect::RemoveLocalProfile {
            profile,
            delete_workspaces,
            preview,
        } => PaneRequest::RemoveLocalProfile {
            profile,
            delete_workspaces,
            preview,
        },
        Effect::FinishHostedDeletion {
            profile,
            discovered_after_offline,
        } => PaneRequest::FinishHostedProfileDeletion {
            profile,
            discovered_after_offline,
        },
        Effect::ContinueDeletedOffline {
            profile,
            expected_identity_id,
        } => PaneRequest::ContinueDeletedProfileOffline {
            profile,
            expected_identity_id,
        },
        Effect::Account {
            owner_scope,
            command,
            submission: Some(submission),
        } => PaneRequest::AccountTracked {
            submission,
            owner_scope,
            command,
        },
        Effect::Account {
            owner_scope,
            command,
            submission: None,
        } => PaneRequest::AccountOwned {
            owner_scope,
            command,
        },
    }
}

use crate::panes::context::{ContextView, Section};
use crate::panes::explore::ExploreView;
use crate::panes::{DropTarget, DropZone, Outcome};
use koru_core::schema::{Parent, WorkspaceDoc};
use koru_core::{DocumentId, Kind, NodeId, ProfileId, ProfileSummary, WorkspaceEntry, WorkspaceId};
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{ImageCache, scene as draw_scene, theme};
use koru_editor::{Editing, OpenWhere};
use koru_ui::caption::Action as CaptionAction;
use koru_ui::keys::debug as inputdebug;
use koru_ui::{Tooltip, TooltipContent};
use koru_window::{WindowRequest, snap};
use koru_workspace::Workspace;
use trash::ConfirmSubject;
use vello::Scene;
use vello::kurbo::Affine;
use vello::peniko::Fill;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState};
use winit::window::CursorIcon;

use crate::leaf::Leaf;
use context_menu::{Anchor as MenuAnchor, ContextMenu, MenuAction, MenuSubject};
use error_dialog::{ErrorDialog, Outcome as ErrorOutcome};
use import_dialog::{ImportDialog, Outcome as ImportOutcome};
use keys::Chord;
use link_device::{LinkDevice, Outcome as LinkDeviceOutcome};
use linked_devices::LinkedDevices;
use nav::Spot;
use new_document::{Action as NewDocumentAction, NewDocument, Purpose as PromptPurpose};
use snapshot_prompt::{Action as SnapshotAction, SnapshotPrompt};
use tab::{Tab, TabView};

/// Which surface owns the media viewer lifted over the window
/// (`MainView::lifted_viewer`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum LiftedViewer {
    /// A workspace image, in window coordinates.
    FileImage,
    /// The focused document's diagram viewer; its pane's rect.
    Document(Rect),
    /// A picture in the Koru AI column's chat, laid out in window
    /// coordinates.
    AiPane,
    /// A picture in the focused pane's AI chat tab; its pane's rect.
    AiTab(Rect),
}

/// A zoom gesture offered to a lifted viewer.
#[derive(Copy, Clone, Debug)]
enum ViewerZoom {
    Key(ZoomIntent),
    Wheel(MouseScrollDelta, f32, f32),
}
use tab_rules::KoruTabs;
use workspace_icon::{EmojiColorPanel, Outcome as IconOutcome, Target as IconTarget};
use workspace_rename::{Outcome as RenameOutcome, Target as RenameTarget, WorkspaceRename};
use zoomlabel::ZoomLabel;

/// **Two `WorkspaceId` types and no conversion between them**, because the

/// The same crossing for a profile. Two id types for one uuid is the

/// Now, as the epoch milliseconds every relative time in this window is
/// read against. A clock a surface is *handed* rather than one it holds:
/// `koru-i18n`'s formatters take a moment and never ask for one.
fn epoch_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn reminder_language(lang: koru_i18n::Lang) -> koru_editor::utils::when::Language {
    match lang {
        koru_i18n::Lang::En => koru_editor::utils::when::Language::English,
        koru_i18n::Lang::Es => koru_editor::utils::when::Language::Spanish,
        koru_i18n::Lang::PtBr => koru_editor::utils::when::Language::PortugueseBrazil,
        koru_i18n::Lang::De => koru_editor::utils::when::Language::German,
        koru_i18n::Lang::Fr => koru_editor::utils::when::Language::French,
        koru_i18n::Lang::Ar => koru_editor::utils::when::Language::Arabic,
        koru_i18n::Lang::ZhHans => koru_editor::utils::when::Language::ChineseSimplified,
        koru_i18n::Lang::Ja => koru_editor::utils::when::Language::Japanese,
    }
}

fn reminder_system_week_start() -> koru_editor::utils::when::WeekStart {
    use koru_editor::utils::when::WeekStart;
    use koru_workspace_host::environment::FirstDayOfWeek;

    match koru_workspace_host::environment::preferred_first_day_of_week() {
        Some(FirstDayOfWeek::Monday) => WeekStart::Monday,
        Some(FirstDayOfWeek::Saturday) => WeekStart::Saturday,
        Some(FirstDayOfWeek::Sunday) => WeekStart::Sunday,
        None => WeekStart::Monday,
    }
}

#[derive(Clone)]
struct ReminderEnvironment {
    resolution: koru_editor::utils::when::ResolutionContext,
    locale: koru_i18n::time::LocaleFormat,
    display_rules: koru_editor::utils::zone::IanaZoneRules,
}

/// Sample the device clock, zone, and full locale capabilities during
/// maintenance. Presentation keeps the region and OS clock preference while
/// natural-language resolution receives its corresponding semantic inputs.
fn reminder_environment() -> ReminderEnvironment {
    let zone = koru_editor::utils::zone::SystemZone::detect();
    let current_zone = koru_core::time::ZoneRules::zone(&zone).clone();
    let display_rules = koru_editor::utils::zone::IanaZoneRules::from_name(&current_zone)
        .expect("SystemZone always contains validated IANA rules");
    let system_locale = koru_window::system_locale::system_locale();
    let locale = koru_i18n::time::LocaleFormat::for_system(
        system_locale.as_deref(),
        koru_workspace_host::environment::preferred_hour_cycle(),
    );
    let resolution = koru_editor::utils::when::ResolutionContext {
        now_ms: chrono::Utc::now().timestamp_millis(),
        language: reminder_language(locale.lang()),
        date_order: reminder_date_order(&locale),
        current_zone,
        selection: None,
        end_of_day: None,
        due_anchor: None,
        system_week_start: reminder_system_week_start(),
        week_start_override: None,
    };
    ReminderEnvironment {
        resolution,
        locale,
        display_rules,
    }
}

fn reminder_date_order(
    locale: &koru_i18n::time::LocaleFormat,
) -> koru_editor::utils::when::DateOrder {
    use koru_editor::utils::when::DateOrder;
    use koru_i18n::time::NumericDateOrder;

    match locale.date_order() {
        NumericDateOrder::MonthDayYear => DateOrder::MonthFirst,
        NumericDateOrder::DayMonthYear => DateOrder::DayFirst,
        NumericDateOrder::YearMonthDay => DateOrder::YearFirst,
    }
}

/// Whether the caption draws its own minimise/maximise/close.
///
/// True now that the window is undecorated. Kept as a named constant rather
/// than inlined because it is the single switch between "the OS draws the
/// titlebar" and "we do", and every piece of caption geometry takes it — so
/// putting the OS titlebar back is one line here, not a search.
const WINDOW_BUTTONS: bool = true;
/// The reminder-attention bell owns the optional product caption slot —
/// when this build shows reminders (koru-features). With them hidden the slot
/// is empty and the tab strip takes the room back.
fn reminder_bell() -> bool {
    koru_features::reminders()
}

/// Whether an Explore outcome picks an item or opens a destination — used to
/// hide the floating preview pane back after a selection.
fn outcome_picks_from_preview(out: &Outcome) -> bool {
    use crate::panes::explore::rail::TasksRailRequest;
    matches!(
        out,
        Outcome::OpenNode(_)
            | Outcome::OpenNote(_)
            | Outcome::OpenFile(_)
            | Outcome::DownloadFile(_)
            | Outcome::OpenSession(_)
            | Outcome::OpenRun(_)
            | Outcome::OpenAiChat(_)
            | Outcome::NewAiChat
            | Outcome::OpenSocials
            | Outcome::OpenHome
            | Outcome::OpenRecentDocument(_)
            | Outcome::OpenTrash
            | Outcome::OpenSettings
            | Outcome::NewDocument
            | Outcome::NewCanvas
            | Outcome::ImportFiles
            | Outcome::Tasks(
                TasksRailRequest::OpenBucket { .. }
                    | TasksRailRequest::OpenList { .. }
                    | TasksRailRequest::OpenReminders { .. }
            )
    )
}
/// The first [`TooltipContent`] key a menu **control** claims; the control's
/// index is added to it.
///
/// A key is what tells the chip it has moved to a different target rather than
/// been re-hovered, so every family of adjacent targets needs a band of its
/// own. This one sits clear of the caption's small numbers and of the two
/// existing bands (`40 +` for view modes, `100 +` for pinned rows).
const MENU_CONTROL_TIP: u64 = 200;
/// One post-activation retry lets a just-finished Store mutation reach its
/// indexed usage row without turning the workspace manager into a poller.
// The Store's projection worker deliberately sleeps for up to 250 ms while
// idle. Leave enough room for it to wake, mirror the manifest listing, and let
// the usage reader observe that transaction before the one-shot retry.
/// How often an open workspace manager takes what its link has.
///
/// **A tick rather than a wake, because a pane inside Koru has no proxy.** The
/// surface's answers arrive on its own thread — a catalog, a consequence, an
/// outcome — and something has to notice. `SettingsSurface` reaches this tab
/// the same way and says so: the event-loop proxy belongs to the shell, and
/// `maintenance_deadline`/`maintain` is a `try_recv` and a clock comparison.
///
/// Only armed while the manager is the visible tab, so a window with a
/// document open ticks for nothing.
const WORKSPACES_POLL: Duration = Duration::from_millis(120);

/// How often a deep link re-asks what its heading is called.
///
/// The same two seconds the pane context already runs on. There is nothing to
/// subscribe to: the app is told about manifest changes -- titles, trash -- and
/// never about a heading being retyped, least of all one in another workspace.
const DEEP_LINK_POLL: Duration = Duration::from_secs(2);

/// Enough to reverse a *Move to…* while its toast is up.
#[derive(Clone, Debug)]
struct MoveUndo {
    id: koru_core::DocumentId,
    /// Where it was before the move.
    from_ws: WorkspaceId,
    from_parent: Option<koru_core::DocumentId>,
    from_index: usize,
    /// Where it is now (after the confirmed move).
    to_ws: WorkspaceId,
}

/// Whether the caption offers the context column's **toggle**.
///
/// True again: the workspace-foundation canvas draws *Show context* at the
/// caption's right end on every frame, beside the overflow menu
/// (QUESTIONS.md Q4). The document title row keeps its own context and AI
/// buttons, and the caption's toggle is drawn dimmed, never hidden, while
/// the column has nothing to show. False would produce zero-width geometry
/// and give the slot back to the tabs, which is still one line here, not
/// another layout path.
const CONTEXT_TOGGLE: bool = true;

const SEARCH_MODAL_MARGIN: f32 = 16.0;
const MOVE_TO_MODAL_W: f32 = 420.0;
const MOVE_TO_MODAL_H: f32 = 360.0;

fn search_modal_bounds(viewport: (f32, f32)) -> Rect {
    koru_search_ui::SearchModal::new(viewport).bounds()
}

fn move_to_modal_bounds(viewport: (f32, f32)) -> Rect {
    let w = MOVE_TO_MODAL_W.min((viewport.0 - SEARCH_MODAL_MARGIN * 2.0).max(1.0));
    let h = MOVE_TO_MODAL_H.min((viewport.1 - SEARCH_MODAL_MARGIN * 2.0).max(1.0));
    Rect::new((viewport.0 - w) * 0.5, (viewport.1 - h) * 0.5, w, h)
}

/// Roots of a multi-select: drop any id that is a descendant of another chosen
/// id so a parent move does not double-count children.
fn move_roots(
    ids: &[koru_core::DocumentId],
    entries: &[koru_core::explore::ExploreEntry],
) -> Vec<koru_core::DocumentId> {
    let chosen: HashSet<_> = ids.iter().copied().collect();
    let parent_of: std::collections::HashMap<_, _> =
        entries.iter().map(|e| (e.id, e.parent)).collect();
    ids.iter()
        .copied()
        .filter(|id| {
            let mut at = parent_of.get(id).copied().flatten();
            while let Some(p) = at {
                if chosen.contains(&p) {
                    return false;
                }
                at = parent_of.get(&p).copied().flatten();
            }
            true
        })
        .collect()
}

/// A search result waiting for the document it names.
///
/// **A result can name a document this window does not have open**, and opening
/// one is a round trip through the shell: the node cannot be resolved until it
/// comes back. So the target waits here — and *keeps* waiting, which is the
/// whole of the fix it represents. The drain used to `take()` the target and
/// only then ask whether it resolved, so the first `adopt` after the request
/// threw it away: a workspace switch alone fires several, so a result in
/// another workspace reliably opened nothing at all.
///
/// It is bounded by a deadline rather than kept forever, because a target that
/// never resolves is one nobody is waiting for any more — and an unbounded one
/// would fire minutes later, on a document somebody opened for their own
/// reasons.
struct DeferredTarget {
    /// The document to reveal in the tree once it is here. Carried so the
    /// retry can reveal it: the first attempt is the one that fails, and a
    /// reveal on a failed attempt is a reveal nobody sees.
    document: Option<NodeId>,
    /// The row to land on, when the hit named one. **`None` with a `document`
    /// means the hit was that document's title**, whose row is row 0 of its own
    /// body — knowable only once the document is open, which is why it cannot
    /// be filled in here.
    node: Option<NodeId>,
    trash_root: Option<NodeId>,
    match_text: Option<String>,
    /// Whether the shell has been asked for the document yet. The ask fails
    /// while the manifest has not caught up with a workspace just switched to,
    /// and without this nothing would ever ask again — the drain would wait for
    /// a document nobody had requested.
    asked: bool,
    /// When to give up. `None` for a cold-launch target, which is drained once
    /// by `restore` and never waits.
    until: Option<Instant>,
}

/// How long a deferred target waits for its document before it is dropped.
///
/// Long enough for a workspace switch and a document open over a socket, short
/// enough that nobody connects it to something they did next.
const DEFERRED_TARGET_WAIT: Duration = Duration::from_secs(10);

fn trace_navigation_node(node: Option<NodeId>) -> String {
    node.map(|node| node.to_storage())
        .unwrap_or_else(|| "none".to_owned())
}
/// What the toast's action button does, if it has one.
///
/// The toast itself only carries a label; this is the payload the container
/// remembers so pressing the button can act without the widget knowing about
/// nodes or paths.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum ToastPayload {
    /// Undo trash / restore these document roots.
    Restore(Vec<NodeId>),
    /// **Restore a Bot conversation a link led to** (Bots P1.8 S14): the
    /// owner said it is in Trash, and the window's book knows that Trash.
    RestoreBotChat {
        bot: koru_ai_core::bots::BotId,
        chat: koru_ai_ui::ChatId,
    },
    /// **A link's Bot conversation in Trash with no Restore to offer**: one
    /// press would not bring it back, or the owner's listing is still being
    /// read. No action; the payload names the conversation so the receipt
    /// can be said again when the listing answers.
    BotChatInTrash { chat: koru_ai_ui::ChatId },
    /// Undo trash on **runs**: take them back out of the workspace's bin.
    ///
    /// Its own arm rather than nodes in [`Self::Restore`], because a run's
    /// restore is two halves — the worker forgets what was decided about
    /// its results, and the document comes back out — and only one of them
    /// is a manifest edit.
    ///
    /// A set, for [`Self::Restore`]'s reason: an Undo that took back the
    /// last of four is not an undo of what was asked for.
    RestoreRuns(Vec<koru_delegate_core::RunId>),
    /// Reveal this path in the OS file manager (file or folder).
    Reveal(PathBuf),
    /// Open/focus the first document produced by a content import.
    Open(koru_core::DocumentId),
    /// Switch Explore to Files and reveal the imported file there.
    ShowFile(koru_core::DocumentId),
    /// A running import. Its action asks the shell to cancel; the marker also
    /// prevents worker updates from recreating the toast after it is closed.
    ImportProgress,
    /// A running speech-model download. Its action is **Stop** and asks the
    /// shell for cooperative cancellation; the marker keeps a stage update
    /// from recreating the toast somebody closed, exactly as the import's
    /// does. Closing it hides progress and never changes the download.
    VoiceDownload,
    /// Support replied: *Open* reveals the chat.
    OpenSupport,
    /// A trusted device deleted a Profile; reveal the remaining Profiles so
    /// the person can choose where to go next.
    OpenProfiles,
    /// Cloud sync paused by the Free 100-note limit: open *Koru Cloud* so the
    /// person can inspect workspaces or upgrade.
    OpenCloud,
    /// A feedback report both attempts failed to deliver. Its action reopens
    /// the form, which the restored draft has already refilled, so the person
    /// can look at what they wrote before pressing Send again.
    ReopenFeedback,
    /// A task captured on a page it will not show on. *View task* opens the
    /// queue or list it went to with the row selected; *Undo* takes it back.
    TaskAdded {
        document: koru_core::DocumentId,
        node: NodeId,
        target: crate::panes::explore::rail::RailTarget,
    },
    /// **An import's summary that also offers to read the pictures and
    /// scanned PDFs it brought** (OCR Plan 3.3): its action goes where `go`
    /// does, its line's answers are `line` in the order drawn, and `terms`
    /// are what **Turn on** agrees to — the terms the line showed the size
    /// of.
    ImportReading {
        go: Box<ToastPayload>,
        line: Vec<koru_search_ui::LineAction>,
        terms: Option<koru_store_wire::reader::ReaderTerms>,
    },
    /// A download of the reader that Turn on started from that line. Its
    /// action is **Stop**; like the voice download's, closing it hides the
    /// progress and never changes the download.
    ReaderDownload,
    /// That download ended without installing: **Try again** (which resumes,
    /// with these terms) and **Not now**.
    ReaderEnded {
        terms: Option<koru_store_wire::reader::ReaderTerms>,
    },
    /// A workspace is in this device's Trash while the account still keeps
    /// it under a Profile here (trash-recovery P4). Its action opens the
    /// question *Restore to {Profile}* asks; nothing is restored by the
    /// press alone.
    RestoreWorkspaceTo {
        workspace: koru_store_core::ids::WorkspaceId,
        profile: koru_store_core::ids::ProfileId,
    },
    /// Message only — no action button.
    None,
}

/// What a task command's receipt is owed beyond the counts: nothing, a new
/// home to open, or a toast saying where a capture went.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Landing {
    Plain,
    /// *Create document*: open the page the receipt names, caret on the task.
    OpenHome,
    /// A capture that lands somewhere other than the page it was typed on:
    /// say where, with a way there and a way back.
    Announce {
        message: String,
        target: crate::panes::explore::rail::RailTarget,
    },
}

/// A download's fraction as the bar's own mode. `None` is indeterminate — see
/// `koru_workspace_host::voice_install::progress_line` for which stages have a figure
/// and which deliberately do not.
fn voice_progress(fraction: Option<f32>) -> koru_ui::ProgressMode {
    match fraction {
        Some(fraction) => koru_ui::ProgressMode::Determinate(fraction),
        None => koru_ui::ProgressMode::Indeterminate,
    }
}

/// Which attribute picker a deferred explore-row gesture opens once its
/// document is active.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum AttrPickerKind {
    Tags,
    Color,
    Due,
    Priority,
}

impl AttrPickerKind {
    /// The editor-side name for the same choice.
    fn picker(self) -> koru_editor::AttrPicker {
        match self {
            Self::Tags => koru_editor::AttrPicker::Tags,
            Self::Color => koru_editor::AttrPicker::Color,
            Self::Due => koru_editor::AttrPicker::Due,
            Self::Priority => koru_editor::AttrPicker::Priority,
        }
    }
}

/// Which chat surface asked the shell for a folder.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum AiChatFolderSource {
    Pane,
    AiChatTab,
    /// A Bot tab's *Change…* (Bots P1.8 S5): the folder goes to the Bot
    /// owner, never to the chat. Found again by its conversation's id.
    BotTab,
}

#[derive(Clone, Copy)]
struct DraftOrigin {
    tab: u64,
    scope: Option<(ProfileId, WorkspaceId)>,
}

pub struct MainView {
    /// The pane tree: independent tab groups laid out inside the content area.
    panes: panes::PaneTree,
    viewport: (f32, f32),
    regions: Regions,
    /// The chrome's own fonts. Separate from any leaf's, because a leaf's cache
    /// is sized to what *it* draws.
    engine: TextEngine,

    /// Active split preview while a tab is being dragged over a group view.
    split_intent: Option<panes::SplitIntent>,
    /// A tab being dragged between groups, or out for a tear-off/pop-out.
    pane_drag: Option<panes::PaneDrag>,
    /// The slot a cross-pane drop would land in while the pointer is over a
    /// target group's strip: the group, and the flat index the marker showed.
    drop_slot: Option<(panes::PanePath, usize)>,
    /// Set by the shell while this window's in-flight tab drag is over another
    /// window that accepts it. The pop-out pill promises a window of its own;
    /// over a receiving window that promise is false and the target's preview
    /// is speaking, so the pill stays down.
    foreign_targeted: bool,

    /// The explore column, and whether it is in or out.
    sidebar: Panel,
    explore_preview: bool,
    explore_preview_open: Option<Instant>,
    explore_preview_fade: Option<Instant>,
    explore_preview_deadline: Option<Instant>,
    explore: ExploreView,
    /// Whether the tree needs rebuilding before it is next drawn. Set by
    /// `adopt` and by anything that expands a row, so a rebuild costs one walk
    /// per change rather than one per frame.
    explore_stale: bool,
    /// The document whose title the caret was in on the last frame.
    ///
    /// A document's name is its first row now, so it is typed rather than
    /// committed — and the tab strip and the explore tree are *caches* of that
    /// name. Following it keystroke by keystroke means a tab whose width
    /// changes under the pointer and a tree row that re-sorts while you are
    /// looking at it, for a name that is not finished being written.
    ///
    /// So they wait. This holds what was being named last frame; when it stops
    /// matching, the caret has left the title and both caches take the finished
    /// name in one go. Compared in `draw_frame`, which is the one point every
    /// way of moving the caret goes through — a key, a click, a tab switch,
    /// clicking away from the rows entirely.
    naming: Option<NodeId>,
    /// Whether the taskbar's Recent list is behind the recents. Same shape as
    /// `explore_stale`, and for the same reason: the names come out of the
    /// document, and that is not a per-frame lookup.
    recents_stale: bool,
    /// Whether `pane_context` has changed since the explore column was last
    /// given it. Same shape again, and the same reason: handing it over means
    /// cloning two `Vec`s, which is not a per-frame cost either.
    context_stale: bool,

    /// The context column, on the right.
    context: Panel,
    context_view: ContextView,
    bot_context: crate::bots::view::context_library::Surface,
    context_document_section: crate::panes::context::Section,
    context_return_tab: Option<(u64, u64, Option<koru_draw::el::Key>)>,
    bot_context_release_owed: bool,
    /// Koru AI is its own full-height left pane. It is intentionally not a
    /// section of the context column: chat has independent width, focus and
    /// lifetime.
    ai_panel: Panel,
    /// **Boxed.** Same reason as `AiChatView`: `ChatSurface` is ~41 KB, and
    /// keeping it inline bloated every `MainView` constructor's stack frame.
    ai_chat: Box<ChatSurface>,
    /// *Link previews* moved under a chat outside a press — another window's
    /// choice arriving through the authority — and the next maintenance pass
    /// owes the window a frame for it.
    link_previews_moved: bool,
    ai_diagrams: crate::chat_diagrams::ChatDiagrams,
    file_preview: Option<file_preview::FilePreview>,
    /// The chat whose folder pick is out with the shell, and which surface
    /// asked: the pane's, or an AI chat tab's.
    ai_chat_folder_ask: Option<(AiChatFolderSource, koru_ai_ui::ChatId)>,
    /// The create form whose folder pick is out with the shell (Bots P1.8
    /// S8), by the BotId its draft reserves: it has no conversation to be
    /// found by. Never set beside [`Self::ai_chat_folder_ask`].
    bot_create_folder_ask: Option<koru_ai_core::bots::BotId>,
    /// **The first-bot surfaces** (QUESTIONS O155, `mainview/new_bot.rs`):
    /// the *New bot* dialog while it stands, the empty Bots view's state,
    /// and the window's one clock for Bot faces.
    first_bot: new_bot::FirstBot,
    /// **A Bot's quick setup, the window's half** (QUESTIONS O155): the Role
    /// writes this window has with a worker (`bot_onboard`).
    bot_setups: bot_onboard::BotSetups,
    /// **Previews of the documents Bots made** (2026-12-01): pages read on
    /// a worker and drawn once for the chats' tiles.
    document_previews: document_previews::DocumentPreviews,
    /// **Whose each conversation is, as far as the window knows** (Bots
    /// P1.8, B1): what `chat_tab` asks before choosing a chat tab or a Bot
    /// tab, and its one read off the window thread (`bots::labels`).
    bot_labels: crate::bots::labels::ChatLabels,
    bot_roster_action: Option<(koru_ai_core::bots::BotId, u64, MenuAction)>,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    cloud_check: Option<cloud_setup::Check>,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    cloud_bot: Option<uuid::Uuid>,
    /// **The trashed Bots and Bot conversations, for the Trash tab** (S14):
    /// read only while a Trash tab is in front, off the window thread.
    bot_trash: crate::bots::trash::BotTrash,
    /// **Chat opens held while Koru AI is off** until the label read says
    /// whose each chat is: a Bot's opens as its tab, any other is dropped
    /// (`bots.rs`, `MainView::chat_door_open`).
    held_chat_opens: Vec<bots::HeldChatOpen>,
    ai_computer_ask: Option<(AiChatFolderSource, koru_ai_ui::ComputerPickerKind)>,
    ai_import_asks: std::collections::HashMap<uuid::Uuid, (AiChatFolderSource, koru_ai_ui::ChatId)>,
    ai_focused: bool,
    document_history: history::HistoryPanel,
    /// What the context column's Cloud tab shows — one query per refresh on a
    /// worker thread, and nothing at all while the tab is not showing.
    cloud_sync: cloud_sync::CloudSyncPanel,
    /// The Cloud tab's image sweep is owed. Set by the tab's own poll and by a
    /// document change, consumed on the next frame — the image cache is the
    /// frame thread's and the document tree is the maintenance pass's, so the
    /// two are joined by a flag rather than by walking the document every
    /// frame (see `draw::missing_images`).
    cloud_images_due: bool,
    /// The last answer that sweep gave: how many images are not here, and the
    /// devices known to hold them.
    cloud_images: (usize, Vec<String>),
    /// What the tasks rail's numbers come from — one query per refresh on a
    /// worker thread, and nothing at all while the rail is not showing.
    task_counts: taskcounts::TaskCountsPanel,
    /// The Store saying this workspace's tasks changed, from another device
    /// or another window: what refreshes the rail and the Tasks page without
    /// waiting for their timers.
    task_events: task_events::TaskEvents,
    document_appearances: document_appearance::DocumentAppearances,
    /// **The one place the local date is watched.** Every bucket is a function
    /// of *today*, so midnight — and waking on the other side of one — makes all
    /// five wrong at the same instant and nothing else announces it. Compared on
    /// the maintenance tick this window already runs; there is no timer of its
    /// own and no clock read per frame.
    tasks_day: crate::tasks_view::query::DayWatch,
    /// The context column's Tasks section is out of date.
    ///
    /// **A flag rather than a walk on a tick.** Filling that section reads the
    /// open document, and *nothing walks the document on a timer* — so it is
    /// rebuilt when something that could have changed it happened, and only
    /// while the section is on screen to see it.
    context_tasks_stale: bool,
    /// The document those rows were read from. A tab change is a change like
    /// any other, and noticing it here is cheaper than threading a flag through
    /// every path that opens a document.
    context_tasks_doc: Option<koru_core::DocumentId>,
    /// The tasks rail's inline "+ New list" field, while one is being typed.
    /// `None` is the common case and costs nothing, the same shape the rename
    /// field has.
    new_list: Option<new_list::NewList>,
    /// Ctrl+Tab held: the open tabs, most recent first.
    quick_switch: Option<quick_switch::QuickSwitch>,
    /// When each tab was last *used* (written in, a task made on), by tab id,
    /// on `use_clock`. What the quick switch orders by. Absent: never used.
    tab_used: std::collections::HashMap<u64, u64>,
    use_clock: u64,
    /// A list the rail asked for, waiting for the shell to create it in the
    /// workspace system document. The tag chooser's `wants_create_tag` seam,
    /// one for one.
    wants_create_list: Option<koru_workspace_host::tasks::ListCreate>,
    /// Where the keyboard was in the rail when the inline list field opened,
    /// so closing the field hands it back (nested-lists §6). `None` when the
    /// field was opened with the pointer.
    list_field_origin: Option<crate::panes::explore::rail::RailFocus>,
    /// Renames, recolours and deletions of lists that already exist, waiting for
    /// the same sweep. A `Vec` rather than a second `Option` because two of them
    /// can happen between two turns — and because a **delete only ever arrives
    /// here from the confirmation**, which is what makes that dialog the one
    /// door rather than a thing that can be walked around.
    list_edits: Vec<koru_workspace_host::tasks::ListEdit>,
    /// Tasks pages whose `+` asked for files, for the shell's picker.
    wants_page_attachment: Vec<koru_core::ids::PageKey>,
    /// The workspace list table as the shell last pushed it. The rail's names,
    /// swatches and order come from here; only the counts come off the wire.
    list_table: Vec<koru_core::system::ListNode>,
    /// Store-backed reminder behavior and cached semantic state. The final
    /// surface geometry/navigation is intentionally not represented here.
    reminders: reminders::Controller,
    reminder_creation: reminder_creation::Surface,
    /// Clock, locale and device zone sampled by maintenance. Reminder input
    /// handlers only clone this value and add the target's due anchor.
    reminder_environment: ReminderEnvironment,
    /// When the OS locale/timezone portion of `reminder_environment` was last
    /// probed. `now_ms` updates every tick; OS syscalls refresh every 5 s.
    reminder_env_refreshed_at: Instant,
    /// Transient reminder-only chrome over cached presentation data.
    reminder_shell: reminder_shell::Shell,
    /// Optimistic submissions waiting until their document is active, because
    /// `maintain` receives only that document's `WorkspaceDoc`.
    pending_reminder_submissions:
        std::collections::VecDeque<(reminders::Target, koru_editor::reminders::RequestIdentity)>,
    pending_reminder_cancels:
        std::collections::VecDeque<(reminders::Target, koru_editor::reminders::RequestIdentity)>,

    /// Where the pointer last was, in window space. Kept because `scroll_by`
    /// arrives without coordinates and has to be routed somewhere.
    pointer: (f32, f32),
    /// Whether the pointer was inside the content rect last time it moved, so
    /// the crossing out can clear the leaf's hover exactly once.
    pointer_in_content: bool,
    hover: Option<Hit>,

    /// The right-click menu over a tab or a workspace row, when one is open.
    /// Modal while it is up: a left click chooses an item or dismisses it, `Esc`
    /// closes it, and the keys `Up`/`Down`/`Enter` drive it. `None` the rest of
    /// the time.
    ///
    /// Modal **over the switcher popover, not instead of it** — a menu opened
    /// from a workspace row leaves the row it names on screen underneath.
    menu: Option<ContextMenu>,
    /// The place chooser an Alt+click on a reference opened, while it stands
    /// (`place_chooser`). Modal the way the menu is, and never up beside it.
    place_chooser: Option<place_chooser::PlaceAsk>,
    /// The Ctrl+N New… dialog (`launcher`), centred over the window.
    /// Modal the way the place chooser is; Alt on a tile hands over to it.
    launcher: Option<launcher::LauncherAsk>,
    /// The modal opened by the taskbar's “New document” action. It is kept at
    /// container level so completing it can create a document and open its tab
    /// in one workspace edit.
    new_document: Option<NewDocument>,
    /// The Profile a *New workspace* prompt makes its workspace in, when it is
    /// not the open one — the switcher can list another Profile's workspaces.
    new_workspace_owner: Option<ProfileId>,
    /// The Ctrl+S save-a-snapshot prompt. See [`snapshot_prompt`].
    snapshot_prompt: Option<SnapshotPrompt>,
    /// Stable target named by a cold jump-list or global-search launch, or by a
    /// result in a document this window has asked the shell to open. Applied
    /// **after** session restore so the restored tab set does not replace it.
    /// Keeping node and Trash root together also preserves deleted-page hits.
    deferred_search_target: Option<DeferredTarget>,
    /// Stable destination received by a newly launched process. It is queued
    /// only after restore, then goes through the shell's Store resolver just
    /// like an in-process pill or search result.
    deferred_navigation: Option<(DocumentId, Option<NodeId>, Option<String>)>,
    /// Explore row to select and scroll after a Reveal / Ctrl+Shift+E that may
    /// first switch workspace. Applied once the tree for the home workspace is
    /// rebuilt (see [`Self::apply_pending_explore_reveal`]).
    pending_explore_reveal: Option<NodeId>,
    /// How the next `land_on` after a Store load should place the document.
    ///
    /// A **queue**, not a single slot: multi-select *Open in new tab* asks for
    /// several documents at once, and each Navigate arrival must claim its own
    /// disposition. Matching is by document id so an intermediate switch
    /// announcement cannot steal another page's NewTab.
    pending_lands: std::collections::VecDeque<(koru_core::DocumentId, OpenWhere)>,
    /// Where a store-routed explore drop puts its tab once the document
    /// arrives — see [`panes::PendingPaneDrop`]. A Vec for the same reason
    /// `pending_lands` is a queue: two drops can be in flight together, and
    /// each arrival claims only its own.
    pending_pane_drops: Vec<panes::PendingPaneDrop>,
    /// What each task command still waiting for its receipt owes when it
    /// lands, in order — `pending_count_deltas`'s twin, popped on the same
    /// two turns.
    pending_landings: std::collections::VecDeque<Landing>,
    pending_task_receipts:
        std::collections::VecDeque<(Option<u64>, koru_workspace_host::tasks::TaskCommand)>,
    /// A failure the person at the keyboard has to see. The topmost surface in
    /// the window, and the one a press outside does not dismiss — see
    /// [`error_dialog`]. [`Self::updates_modal`] dismisses on the *release* of
    /// an outside press, so the paired mouse-up cannot reach the document
    /// underneath (ADR-150).
    error: Option<ErrorDialog>,
    /// Legacy workspace inspection, rendered in-app so the tree can scroll
    /// independently of the question and its buttons.
    import_dialog: Option<ImportDialog>,

    // ------------------------------------------------------------ the trash
    //
    // The explicit row menu and drag-to-Trash can each carry several nodes, and
    // `apply` holds only a **shared** document, so neither can act where it is
    // raised. One queue and one drain keep confirmation, undo and toasts on the
    // same path.
    /// A node waiting to be moved to the Trash, and **whether the person has
    /// already been asked about it**.
    ///
    /// The flag is not bookkeeping: without it the drain would raise the same
    /// confirmation again the moment the last one was answered, because
    /// answering it is what clears the dialog. Carrying "already asked" on the
    /// request rather than inferring it from the dialog is what makes the loop
    /// terminate.
    pending_trash: Option<(NodeId, bool)>,
    /// More documents waiting their turn, from a drag that carried several.
    ///
    /// A queue rather than a set handed to one call, so **each still gets its
    /// own confirmation** — dropping four pages on the bin should ask about the
    /// one with twenty children, not silently take the lot because the first was
    /// small.
    trash_queue: std::collections::VecDeque<NodeId>,
    pending_restore: Option<Vec<NodeId>>,
    /// A trashed document somebody asked to fork rather than restore.
    pending_save_copy: Option<NodeId>,
    /// Whether the *In Trash* band is up, and where its two buttons are — both
    /// cached at draw time.
    ///
    /// `cursor_icon` has no document to ask, and the band sits over the editor,
    /// so without this the editor answers and the pointer becomes an I-beam over
    /// a strip there is nothing to type in.
    notice_showing: bool,
    notice_buttons: Vec<Rect>,
    pending_delete_forever: Option<(Vec<NodeId>, bool)>,
    pending_empty_trash: Option<bool>,
    /// What **this window** binned, so it can tell when somebody else takes one
    /// of them back out. Bounded by what this session deleted.
    trashed_here: std::collections::HashSet<NodeId>,
    /// A question that has to be answered before something is destroyed, and
    /// what it is about — the dialog itself carries only strings.
    confirm: Option<(koru_ui::Confirm, ConfirmSubject)>,
    file_paste: Option<file_paste::Offer>,
    files_reader: files_reader::FilesReader,
    file_images: file_images::FileImages,
    pending_file_paste_draft: Option<(u64, Vec<std::path::PathBuf>)>,
    /// The transient chip at the foot of the content, and what its action means.
    /// The toast, and what its action button does (if anything).
    ///
    /// Trash offers **Undo** with the roots to restore; export offers **Show**
    /// with a path to reveal. A plain notice (including Move to… undo) carries
    /// [`ToastPayload::None`].
    toast: Option<(koru_ui::Toast, ToastPayload)>,
    /// The registration of Koru's bridge in an agent's configuration that is
    /// running (`agent_mcp.rs`), and what it will answer.
    agent_mcp: agent_mcp::Install,
    /// Reverse of a *Move to…* while its toast is up. **Every root** of a
    /// multi-move, so Undo takes the whole gesture back (not only the first).
    move_undo: Option<Vec<MoveUndo>>,
    /// The centred **Move to…** picker, when open.
    move_to: Option<move_to::MoveToSurface>,
    /// The terminal font picker, and whose font it is choosing.
    font_picker: Option<font_picker::Open>,
    /// Who this window says it is, written into documents it bins so the *other*
    /// window can say who did it.
    ///
    /// **Self-declared, never inferred.** Taken from the open profile — the one
    /// place a person has already told us their name — in `set_pane_context`.
    /// `None` is a normal state and every message built from it has a form with
    /// no "by" clause; see `NodeMeta::trashed_by`.
    actor: Option<String>,
    /// `(profile name, owner display name)` from onboarding, for the Welcome
    /// greeting. The owner name is not stored anywhere else.
    welcome_owner: Option<(String, String)>,
    /// The workspace onboarding just created, until the window context names it.
    welcome_workspace_hint: Option<String>,
    /// The Welcome page's machine-wide ticks, read from and written to the Store.
    welcome_progress: welcome_progress::WelcomeProgress,
    app_menu_changes: Vec<(bool, std::sync::mpsc::Receiver<crate::app_menu::Outcome>)>,
    /// Renaming a workspace in its switcher row.
    ///
    /// **The field lives here, not in the pane.** The pane was built in a chrome
    /// crate that could not depend on `koru-editor` (ADR-262 later moved it into
    /// this app), and `TextField` is the editor's — so the pane hands
    /// out the row's rectangle (`popover_workspace_rect`) and the container
    /// draws an editable box in it. That keeps the crate boundary and reuses the
    /// one text field the app has, rather than growing a second one in chrome.
    ///
    /// The `hint` is how a name that is not acceptable is refused: **inline,
    /// not a dialog**. The field is still open and the caret is still in it, so
    /// a modal would take the text away in order to complain about it.
    workspace_rename: Option<WorkspaceRename>,
    /// A resize of the explore pane in flight: the gap between the pointer and
    /// the pane's edge when it was grabbed, so the edge does not jump to the
    /// pointer on the first move.
    sidebar_drag: Option<f32>,
    /// Whether the current sidebar resize drag began from Bots avatar-rail mode
    /// (changes the expand hysteresis threshold so expanding jumps cleanly back
    /// to full width without oscillating).
    sidebar_drag_from_bots_rail: bool,
    /// Whether the Bots pane is snapped to compact avatar-rail mode (live).
    bots_rail: bool,
    /// Committed Bots avatar-rail state (updates on mouse-up so dragging does
    /// not reflow tabs on every mouse-move).
    bots_rail_committed: bool,
    /// Last sidebar layout width passed to `regions::solve`, used to reflow
    /// once when switching between Bots (in rail mode) and full-width modes.
    sidebar_layout_w: f32,
    /// Pointer-to-right-edge offset while the AI pane is being resized.
    ai_drag: Option<f32>,
    /// The context column's grip, held: where in the column it was taken.
    context_drag: Option<f32>,
    /// A split-pane divider being dragged: which split, and where on the
    /// hairline it was grabbed.
    divider_drag: Option<panes::DividerDrag>,
    /// The emoji-and-colour modal, when one is open.
    workspace_icon: Option<EmojiColorPanel>,
    /// Global device-linking modal, reached from the profile popover. It owns
    /// presentation only; Agent owns identity, link codes, trust and revocation.
    link_device: Option<LinkDevice>,
    /// What Agent last said about this device, its linked peers and the
    /// relay — fed from every snapshot whether or not anything shows it.
    /// The Link dialog's Linked-devices tab reads it.
    linked_devices: LinkedDevices,
    /// The transient "{n}%" indicator shown when the display zoom changes.
    zoom_label: ZoomLabel,
    /// The zoom value last frame, so a change to the `theme::zoom()` global can
    /// be detected and the indicator armed. Zoom is a shell-level transform the
    /// view otherwise never sees.
    last_zoom: f32,

    /// Which tab asked for `/image`, so the file the shell comes back with
    /// lands where it was requested rather than wherever the focus went.
    image_request: Option<usize>,
    attachment_request: Option<usize>,

    /// A window-level action the caption row asked for. Drained by the shell
    /// inside the same press, because dragging a window has to be.
    window_request: Option<WindowRequest>,
    review_document_deletions: bool,
    /// What the pane's switcher asked for. At most one can be in flight: each
    /// ends in a document being swapped, a folder picker, or a new process.
    /// What this view has asked the shell for, in the order it asked.
    ///
    /// A queue rather than one slot: see [`ask_pane`](Self::ask_pane).
    pane_requests: std::collections::VecDeque<PaneRequest>,
    /// Fallback only while a keyed workspace command is pending. Worker
    /// answers and catalog events wake the window without an idle timer.
    workspaces_poll_due: Option<Instant>,
    /// One workspace controller for this window, also borrowed by Manage.
    workspace_controller: crate::manage::SharedWorkspaces,
    /// Last known Koru Cloud facts for the signed-in account, seeded into a
    /// newly opened Settings tab so Cloud paints cached data immediately and
    /// refreshes in the background.
    cloud_cache: Option<crate::manage::profiles::CloudCache>,
    profile_wait: profile_wait::WaitPane,
    /// **The preferences as this container last heard them.** Most of what a
    /// Settings page draws reads a process global, but the pieces it keeps a
    /// field of do not — a tab opened an hour into a session would otherwise
    /// show the defaults rather than what is stored. `restore` keeps this
    /// current.
    preferences: Settings,
    /// Who and where this window is, as the pane draws it. Set by the shell,
    /// which is the only thing that knows — a view holds no profile document.
    /// What the workspace holds, pushed by the shell. `None` before the first
    /// push; empty is a real answer meaning a workspace with no documents.
    entries: Option<Vec<koru_core::explore::ExploreEntry>>,
    /// What the Store last said may be asked of each file's reading (*Read all
    /// pages*, *Read again*; OCR Plan 3.2), pushed by the shell through
    /// `View::set_reading_offers`. A file's menu opens from this and never
    /// fetches; opening it asks the shell for a fresh answer.
    reading_offers: std::collections::HashMap<
        koru_core::DocumentId,
        koru_workspace_host::reading_requests::ReadingOffers,
    >,
    /// Where the open single-file menu was opened, so a fresh answer can
    /// correct it in place: its file, the anchor and whether from the `…`.
    file_menu_opened: Option<(NodeId, (f32, f32), bool)>,
    /// Why this window is not reaching the store, pushed by the shell.
    ///
    /// `None` — the overwhelmingly common case — is what the chip's absence
    /// means. A view has no store of its own to ask.
    store_trouble: Option<koru_workspace::StoreTrouble>,
    /// The workspace's trashed documents, pushed by the shell. Kept so a Trash
    /// tab opened later can be handed the list it needs.
    trashed_documents: Option<Vec<koru_core::explore::ExploreEntry>>,
    /// Whether this workspace's trash empties by itself, pushed by the shell
    /// beside the list, for the same reason: a Trash tab opened later says
    /// "Removed in N days" only where it is true.
    trash_empties: bool,
    /// Whether the offline chip's popover is open.
    ///
    /// The chip says *that* something is wrong; the popover says what, and how
    /// much. Splitting them is what keeps the chip small enough to live in the
    /// caption without shouting — a count sitting there permanently reads as an
    /// alarm, and this is a state a store restart puts a window in for a second
    /// at a time.
    offline_open: bool,
    /// **What the Store has confirmed, per document, and what has already been
    /// said about it.** Pushed by the shell — and only while a screen reader is
    /// attached, so an ordinary session never fills it in. The subsystem is
    /// `mainview/accessibility/persistence.rs`; this file is a call site
    /// (§7.10).
    save_status: accessibility::persistence::Persistence,
    /// **What has become of the reminders this person submitted, and what has
    /// already been said about it.** Kept up to date by the maintenance pass
    /// that already collects the optimistic records, so unlike
    /// [`save_status`](Self::save_status) it costs a comparison over a list
    /// rather than a reading nobody asked for. The subsystem is
    /// `mainview/accessibility/reminders.rs`; this file is a call site (§7.10).
    reminder_news: accessibility::reminders::ReminderNews,
    /// Which of [`entries`](Self::entries) is open, pushed beside them.
    ///
    /// **Not derivable from the tab.** A row is keyed by `DocumentId` and a
    /// tab's root is a `NodeId` inside a document — two different uuids — so
    /// asking `document_root()` which row is current answers `None` every time.
    /// That is what left no row in Explore drawing as the one you are on.
    active_document: Option<koru_core::DocumentId>,
    /// The page documents Tasks tabs asked the shell to activate and the
    /// shell has not yet announced — their own notes, which they show
    /// themselves. When one of these lands, no document tab is opened for
    /// it; any other way of activating the same document (Explore, a pill,
    /// Back) opens the note in a tab of its own. **A list, not the latest
    /// ask**: a second ask before the first is answered (two rail presses,
    /// a re-pointed tab) must not turn the first answer into a tab.
    tasks_activation: Vec<koru_core::DocumentId>,
    /// Which page each open document is the note of, as the shell answered —
    /// `None` for an ordinary document. What gives a list's note its default
    /// list in a tab of its own, not only in the band (plan D5, *body and own
    /// tab*).
    page_of: std::collections::HashMap<koru_core::DocumentId, Option<koru_core::ids::PageKey>>,
    /// A note was just learned to be one: its own tab's title row is hidden
    /// at the next catch-up, which has the document in hand.
    hide_page_title_rows: bool,
    /// A Store document whose rename prompt should open once the shell has
    /// loaded it, and when to stop waiting for it. Explore rows carry manifest
    /// `DocumentId`s, while the prompt needs the root node inside that
    /// document, so renaming any document other than the active one
    /// necessarily crosses this asynchronous swap.
    ///
    /// **The deadline is what keeps an unanswered gesture from firing later**,
    /// on a document somebody opened for their own reasons — the same bound,
    /// and the same reasoning, as [`DeferredTarget::until`]. It is read on the
    /// next arrival rather than on a tick: nothing here is worth waking the
    /// loop for, and an expired request that nothing ever announces is one
    /// nobody can see.
    pending_document_rename: Option<(koru_core::DocumentId, Instant)>,
    /// A Store document whose attribute picker (tags, color, due or
    /// priority) should open once the shell has loaded it — the explore
    /// rows' Attributes submenu, the same asynchronous swap and the same
    /// deadline `pending_document_rename` carries.
    pending_document_attrs: Option<(koru_core::DocumentId, AttrPickerKind, Instant)>,
    /// A task the document asked to be shown on the Tasks page, and the
    /// deadline the ask expires at.
    ///
    /// **Latched, because the page answers on its own schedule.** Selecting a
    /// row the store has not sent yet writes a selection `catch_up` drops on
    /// the next answer — it drops one whose row has left the page, and a row
    /// that has not arrived yet looks exactly the same. So the ask is held and
    /// re-applied until the row shows up or the deadline passes.
    pending_task_reveal: Option<(koru_core::DocumentId, NodeId, std::time::Instant)>,
    /// A task chosen in search, being read so it can be opened on the Tasks
    /// page it is on now (`tasks_view::landing`). At most one.
    search_landing: crate::tasks_view::landing::SearchLanding,
    /// **A task open waiting to be checked against the resolver**, because the
    /// document that answers is not open yet when the row is pressed.
    ///
    /// SPEC §3 forbids the fallback: a `task:` reference that no longer names a
    /// task must not quietly open the paragraph underneath it. The check has to
    /// be made where the document is in hand, so the gesture is latched here and
    /// spent by [`MainView::refuse_stale_task_open`] at the landing — see
    /// `mainview/tasks.rs`. Same deadline as the pickers above, and for the same
    /// reason.
    pending_task_open: Option<(koru_core::DocumentId, NodeId, Instant)>,
    /// Task changes the Tasks tab asked for, waiting for the shell — which is
    /// the side that holds a `&mut Workspace` and can park the document the
    /// task lives in. See `mainview/tasks.rs`.
    task_commands: Vec<koru_workspace_host::tasks::TaskCommand>,
    /// What each queued task command will do to the rail's numbers, computed
    /// from the row when the request was made and applied when the receipt
    /// says the write landed — in the order the commands are served.
    pending_count_deltas: Vec<crate::tasks_view::echo::CountDelta>,
    /// The workspace tag table as last pushed by the shell, kept so a tab
    /// opened later can still be given it.
    tag_table: Vec<koru_core::system::TagEntry>,
    /// A draft has asked the shell for a real document and is waiting for it.
    ///
    /// Creating one is a round trip now, so promotion cannot finish inside the
    /// keystroke that triggers it. Without this the draft would ask again on
    /// every character and make one document per keypress.
    promoting: Option<DraftOrigin>,
    /// At most one queued intent per retained draft tab. A second atomic
    /// input need not wait for another key after the first creation settles.
    queued_drafts: std::collections::VecDeque<DraftOrigin>,
    pane_context: Option<(
        Vec<ProfileSummary>,
        ProfileId,
        Vec<WorkspaceEntry>,
        Option<WorkspaceId>,
    )>,
    /// Last Store-backed active Workspace count for every visible Profile.
    /// Replayed when Manage opens after the host published the fact.
    profile_workspace_counts: std::collections::HashMap<ProfileId, usize>,
    /// The signed-in generation for which this window requested exact local
    /// lifecycle reconciliation. This is independent of whether Manage
    /// Profiles happens to be open.
    profile_lifecycle_reconciled_generation: Option<u64>,
    account_scope: u64,
    account_state: koru_agent_wire::AccountState,
    hidden_profile_count: usize,
    retained_profiles: Vec<ProfileSummary>,
    /// A document tab the container asked to **pop out** into its own window.
    /// Drained by the shell, which is the only thing that can make a window.
    wants_popout: Option<NodeId>,
    /// Whether the window fills the screen, pushed by the shell. The caption's
    /// maximise button becomes a restore button when it does.
    maximized: bool,
    /// Whether this window is kept above the others, pushed by the shell. The
    /// caption's pin button shows it pressed (in the accent colour) when it is.
    pinned: bool,
    /// Current pointer modifiers. The shell's mouse-down vocabulary carries
    /// Ctrl directly; Shift arrives through `View::set_mods`.
    mods: ModifiersState,
    /// The submenu hanging off a row of [`menu`](Self::menu), and which row.
    ///
    /// A second `ContextMenu` rather than nesting one inside the other: it is
    /// the same thing at the same level of the z-order, positioned differently,
    /// and every rule the parent follows — clamped to the viewport, rows fixed
    /// at open, hover tracked per frame — is one it should follow too. Nesting
    /// would have meant teaching `panel`, `item_at` and `step` about depth.
    submenu: Option<(usize, ContextMenu)>,
    /// The flyout hanging off a row of [`submenu`](Self::submenu) — *Active ▸*
    /// under Shell or Agents. A third panel at the same z-order, for the same
    /// reason the first flyout is not nested inside the widget.
    nested: Option<(usize, ContextMenu)>,
    /// Whether the pane toggle's tooltip is muted until the pointer leaves it.
    ///
    /// **Set by pressing the toggle.** The hint explains what the button will
    /// do; once you have done it, leaving the hint sitting under the pointer
    /// re-explains a thing you have just watched happen, and its label flips to
    /// the opposite verb while you are still looking at it. Cleared the moment
    /// the pointer moves off the button, so pointing at it again asks again.
    toggle_tip_muted: bool,
    /// Where `F6` has put the keyboard on the sidebar's chrome, if anywhere
    /// (`chrome_focus.rs`).
    chrome_focus: Option<chrome_focus::ChromeStop>,
    folded_rail_focus: Option<crate::panes::explore::NavigatorMode>,
    /// The sidebar's fold in flight: when it began and whether it is
    /// opening. `None` at rest. The slide itself is the panel's; this is the
    /// clock the fade and the riding chain read (`theme::motion::pane_fold`).
    fold: Option<(Instant, bool)>,
    /// The OS's reduced-motion setting, read once at construction: under it
    /// the fold lands at once and the fade is skipped. No preference of our
    /// own yet (QUESTIONS.md Q8).
    pub(super) reduced_motion: bool,
    /// The chats the person was looking at on the last status pass
    /// (`chat_status`, koru-ai D83): a look that began is marked seen, and
    /// so is one that ended.
    chats_looking: std::collections::HashSet<koru_ai_ui::ChatId>,
    /// Whether the hosting window currently has focus. Unfocused visible
    /// windows pace ambient working animations on `UNFOCUSED_AMBIENT_FRAME`.
    pub(super) window_focused: bool,
    /// Next paced frame time while a chat or Bot status ring is turning, so
    /// `maintain_chat_status` redraws at `self.ambient_frame()` instead
    /// of triggering an immediate back-to-back redraw spin.
    pub(super) chat_status_frame_at: Option<Instant>,
    /// True when the most recent `View::maintain` call returned `true` solely
    /// because an ambient visual clock ticked (sidebar Bot faces / tab spinners).
    last_maintain_ambient_only: bool,
    /// How many times the window has been re-cut. The fold's contract is one
    /// reflow per toggle, and the layout tests count.
    #[cfg(test)]
    pub(super) relayouts: usize,
    /// Shared timing for the adjacent icon controls in the caption.
    tooltip: Tooltip,
    /// Recently opened documents, most recent first.
    ///
    /// **Stable document ids, not workspace nodes.** The store catalogues a
    /// document under one id across every workspace, so a recent survives a
    /// workspace switch and is resolved against the live listing rather than
    /// against whichever document happens to be under the caret.
    recents: Vec<koru_core::DocumentId>,
    /// The same list with titles — `(document, title)`, most recent first —
    /// recorded at `land_on`, the one moment the root node and the store id
    /// are both in hand. It is what the move picker's empty query lists: the
    /// search service only remembers search-driven navigations, so its
    /// empty-query answer is not what a person means by "recent".
    recent_documents: Vec<(koru_core::DocumentId, String)>,
    /// Where you have been, oldest first, and where in it you are standing.
    ///
    /// **Not `recents`.** That list de-duplicates, is document-granular and is
    /// written to `Settings`; this one is ordered, keeps duplicates, truncates
    /// its forward branch on a new jump, and is **not persisted** — the same
    /// choice VS Code makes, and the reason is that a back button restoring a
    /// place from a week ago is not what "back" means to anyone.
    ///
    /// On `MainView` because its lifetime is the window's: tab switches, closes
    /// and reorders all happen inside it, which is what `recents` already
    /// relies on.
    history: Vec<Spot>,
    /// Where in [`history`](Self::history) we are standing — the index of the
    /// spot currently showing, once there is one.
    history_at: usize,
    /// Set while a back/forward step is being performed, so restoring a spot
    /// does not record a jump of its own and walk the cursor forward again.
    restoring: bool,
    /// A Store-backed history destination waiting for the shell to swap the
    /// active document. Another document cannot be resolved in the currently
    /// loaded `WorkspaceDoc`, so its row and scroll are restored on the
    /// subsequent `show_active_document` push.
    history_pending: Option<Spot>,
    /// The pending history target was requested through `Navigate`.
    /// Workspace switching announces the active document before that original
    /// routed request resumes; keep history suppression through the second
    /// phase so it cannot truncate the forward branch as a new jump.
    history_pending_routed: bool,
    /// A pin-safe tab click waiting for the shell to swap the active document.
    /// Separate from [`history_pending`]: Back and a pin click can be in flight
    /// at once, and one field serving both waiters is how a restore lands on
    /// the wrong document.
    tab_pending: Option<Spot>,
    /// Set by the welcome page's *Apply to all* button. The next `capture`
    /// clears every per-document view-mode override for this workspace, so
    /// documents not currently open follow the global default too. `Cell`
    /// because `capture` is `&self`.
    clear_doc_view_prefs: std::cell::Cell<bool>,
    /// The agent's last word on updating, and the way to answer it. Cheap to
    /// clone, absent in every test, and never `Option` — a window with no agent
    /// holds a feed that reports nothing rather than a `None` every call site
    /// has to unwrap.
    updates: crate::agent::UpdateFeed,
    /// This build's release-notes headlines, read once off the event thread
    /// at construction (`whatsnew::read_headlines_async`) and kept for the
    /// help popover. `None` until the read lands or when no notes shipped.
    help_headlines: Option<Vec<String>>,
    help_headlines_rx: Option<std::sync::mpsc::Receiver<Option<Vec<String>>>>,
    /// The published releases the Help popover lists, once read.
    help_releases: Option<Vec<crate::whatsnew::PublishedRelease>>,
    help_releases_rx:
        Option<std::sync::mpsc::Receiver<Option<Vec<crate::whatsnew::PublishedRelease>>>>,
    /// One attempt per opening; a successful list is kept for the window.
    help_releases_asked: bool,
    help_notes_read: bool,
    /// The global-search chord the agent registered (`Ctrl+Shift+K`), once it
    /// has said so; `None` before that, without an agent, or with no chord.
    /// The Search tooltip teaches it beside this window's own.
    global_search_chord: Option<String>,
    /// The agent's last word on the coding-agent CLIs, and the way to answer
    /// a card. Absent in every test, like `updates`.
    agent_clis: crate::agent::AgentCliFeed,
    /// The cards' own state: hover, a press in flight, the progress bars.
    agent_cli_cards: agent_cli_updates::Cards,
    /// Shared control-plane connection used by the device-linking modal.
    agent: crate::agent::AgentLink,
    reminder_preferences: crate::reminder_settings::Controller,
    update_was_offered: bool,
    /// The header's explicit update-management surface. Distinct from the
    /// agent's consent modal, which appears only when a channel mismatch needs
    /// acknowledgement.
    updates_modal: bool,
    /// A press began outside the updates modal's panel. The dismissal happens
    /// on the matching release — closing on the press let the mouse-up land in
    /// the document underneath (ADR-150), and swallowing the up with no memory
    /// of where the down was would make an inside press-and-slide dismiss too.
    updates_modal_outside_press: bool,
    /// A consent has left this window and is waiting for the agent's next
    /// report. The transport is asynchronous, so this prevents a second click
    /// from enqueueing another install before `Installing` reaches us.
    ///
    /// Stamped so it can expire: an agent that died between the click and its
    /// reply never sends the stage change that clears this, and a banner deaf
    /// forever is worse than a rare double-enqueue against a fresh agent
    /// (`UPDATE_ACTION_TIMEOUT`). The proper fix is a liveness signal on the
    /// feed - clear when the connection drops or `instance_id` changes.
    update_action_pending: Option<(koru_agent_wire::UpdateStage, std::time::Instant)>,
    /// A consent whose fate the person deserves to hear: it timed out
    /// unanswered, or the link was already gone when they clicked. Shown as a
    /// banner line while the report is still on that stage — a silently
    /// re-armed button reads as a reset, which is worse than the truth.
    update_action_stalled: Option<(koru_agent_wire::UpdateStage, &'static str)>,
    /// The same domain surface used by the dedicated search window. `Some`
    /// here makes it a modal overlay over the container.
    search: Option<crate::search::SearchSurface>,
    /// **Where a live dictation is going, decided once** — see
    /// [`routing::LiveDictation`] and `MainView::dictate`.
    dictation: Option<routing::LiveDictation>,
    /// **The listening surface, alive exactly while a session is.**
    ///
    /// Separate from `dictation` above, which is a *routing* decision this
    /// container makes at `Begin`; this is what the shell pushes back about
    /// the session's own state, and it is `None` for the whole of the time
    /// nothing is being said. See [`dictation`] for why that `None` is the
    /// lifetime rule rather than a flag anybody has to remember to clear.
    listening: Option<dictation::Listening>,
    /// Store-backed title search for the inline `@` picker. Presentation and
    /// anchoring stay in the editor; this owns the non-blocking service seam.
    entity_search: koru_search_ui::EntitySearch,
    entity_workspaces: Vec<koru_editor::components::entity_picker::WorkspaceChoice>,
    /// Manifest/search title cache keyed by stable document id.
    entity_titles: std::collections::HashMap<String, String>,
    /// Kind from search hits or Store metadata, for linked chips outside the
    /// active workspace's listing.
    entity_file_kinds: std::collections::HashMap<koru_core::DocumentId, bool>,
    entity_faces_requested: std::collections::HashSet<koru_core::DocumentId>,
    /// Documents known to be in Trash. Metadata is retained across workspace
    /// switches so returning to a backlink can immediately show it.
    entity_trashed: std::collections::HashSet<String>,
    /// Heading text by `"{document}#{node}"` — the other half of a deep-link
    /// caption. The title half lives in `entity_titles` under the bare document
    /// key, and the two are recomposed rather than stored joined, so a rename
    /// of either shows up without the other being re-fetched.
    entity_headings: std::collections::HashMap<String, String>,
    /// Documents an open tab deep-links into. One outline per document, however
    /// many pills point into it.
    deep_link_documents: std::collections::HashSet<koru_core::DocumentId>,
    /// Documents whose manifest kind is `"note"` — a file's attached page —
    /// as of the last `set_entries`. The tab strip reads it to wear the file
    /// glyph for a note tab; kept as a set so the draw path asks one lookup
    /// rather than scanning the listing.
    note_documents: std::collections::HashSet<koru_core::DocumentId>,
    /// When the deep-link captions were last re-asked for.
    deep_links_polled: Option<Instant>,
    /// A search hidden by successful navigation. Reopening Ctrl+K restores the
    /// exact query instead of constructing an empty surface; explicit close or
    /// outside-click still discards it.
    retained_search: Option<crate::search::SearchSurface>,
    /// A dedicated search window closes when its surface closes; an in-app
    /// overlay merely reveals the container underneath.
    search_only: bool,
    /// The singleton support window: the chat and only the chat, never a
    /// tab (ADR-276). Drawn and routed instead of the tab strip.
    support: Option<crate::support::SupportView>,
    support_only: bool,
    /// The floating support icon (D17), a container in icon-only mode.
    fab: Option<crate::support::FabView>,
    fab_only: bool,
    /// What this pane wants done to itself off the input path; the host
    /// drains it in both loop paths.
    background_intents:
        std::collections::VecDeque<koru_workspace_host::native_surface::BackgroundIntent>,
    /// A dedicated Feedback window the tray opened.
    feedback_only: bool,
    /// Whether this window offers search at all.
    ///
    /// **`--no-search`, carried rather than looked up.** It used to be a
    /// process-wide flag on the index host; the index is gone and this is what
    /// is left of it, so it travels as a value from `main` instead of becoming
    /// a second global.
    search_enabled: bool,
    /// A separate Loro subscriber feeds the derived local index. It batches
    /// only actual CRDT changes, so navigation and pointer handling do no index
    /// work, and a sustained edit is still published within 30 seconds.
    /// Pointer over the OK button on the "installed build is newer" modal.
    update_newer_ok_hot: bool,
    /// The task this window's caret was last in — the caret half of the
    /// content-burst boundary ([ADR-286]).
    ///
    /// On the container rather than on a tab because a *window* has one caret:
    /// switching tabs is itself the caret leaving, and a tab that is not in
    /// front has no caret to leave anything.
    ///
    /// [ADR-286]: ../../../docs/decisions/ADR-276-300.md#adr-286-taskboundary--six-canonical-commands-own-task-state-and-every-host-is-a-thin-wrapper-around-them
    task_caret: crate::tasks::TaskCaret,

    // ---------------------------------------------------------- run tabs
    /// The workspace's delegated runs, listed for the Agents navigator on a
    /// thread of its own. A window that never opens the Agents mode still
    /// holds it; it asks nothing until a workspace is named.
    run_index: koru_runs_ui::RunIndex,
    mini_app_artifacts: crate::mini_app::artifact::Io,
    mini_app_pins: mini_app_pins::State,
    /// The workspace's repeating delegations. Its worker blocks on the typed
    /// schedule watch; no timer is attached to this field.
    schedule_index: crate::schedule_index::ScheduleIndex,
    /// **One device-local value, kept current** (ADR-365): where Koru makes a
    /// folder for a delegated run that belongs to no project.
    ///
    /// A link and not a read, because the delegation modal has to *show* that
    /// path and opening the modal may touch no disk. The worker behind this
    /// holds the whole Global section. Folder selection and the Routine
    /// startup offer each patch only their own preference.
    delegate_folder: koru_api_client::GlobalLink,
    routine_startup: routine_startup::StartupOffer,

    // ------------------------------------------------------- session tabs
    /// This window's connection to the session backend, made on first session
    /// use — a window that never opens one pays nothing. See
    /// `mainview/session_backend.rs`.
    session_backend: Option<session_backend::SessionBackend>,
    /// A connection of its own for every other terminal on screen
    /// (`mainview/session_lanes.rs`).
    session_lanes: Vec<session_lanes::SessionLane>,
    /// The tabs closed by hand, newest last (`mainview/closed_tabs.rs`).
    closed_tabs: Vec<closed_tabs::ClosedTab>,
    /// Test builds cannot start a connection; the lanes a test asks for hand
    /// their command channels here instead.
    #[cfg(test)]
    lane_commands: Vec<std::sync::mpsc::Receiver<koru_session_backend::BackendCommand>>,
    /// Captures the last `koru://` URL copied by `CopyUrl` in tests so unit
    /// tests verify the exact clipboard payload without touching the desktop
    /// clipboard.
    #[cfg(test)]
    last_copied_url: Option<String>,
    /// The session tab whose controller lease is in flight; the host's
    /// `Attached` answer names a session onto it. The tab, not "the active
    /// one" — the person may have switched away before the answer lands.
    session_attaching: Option<u64>,
    /// The session tab holding the window's one controller lease.
    session_attached: Option<u64>,
    /// The tab the last settle drove the controller for — edge-triggering, so
    /// a failed attach presents once rather than retrying every pass.
    session_settled: Option<u64>,
    /// A session a *Terminate* is waiting to confirm once this window holds its
    /// controller. Terminate acts on the controller the backend holds, so a
    /// session this window is not attached to is attached first (open/focus its
    /// tab) and the confirm fires when the attach lands — Koru Terminal's
    /// `terminate_after_attach`, per window (Q-E7 P8).
    terminate_after_attach: Option<koru_session_protocol::SessionId>,
    /// A session the container asked to move to a new window (Q-E7 P8's pop-
    /// out). Drained by the shell, the only thing that can open a window; it
    /// duplicates a container and seats the session there.
    wants_session_popout: Option<koru_session_protocol::SessionId>,
    /// Which `+` menu profile rows this machine can launch — the off-thread
    /// presence probe's cached answer, refreshed each time the menu opens.
    /// See `mainview/profile_probe.rs`.
    profile_probe: profile_probe::ProfileProbe,
    /// The *Install* tabs *Agent providers* opened that have not ended yet;
    /// when one ends the agents are checked again. See
    /// `mainview/agent_install.rs`.
    agent_installs: Vec<agent_install::AgentInstall>,
    /// Sign-in tabs of agent accounts that have not ended yet.
    /// The agent accounts' generation this window last showed, and the
    /// registry file's stamp then: the first pass, a reading, a sign-in
    /// checked or a change from another window moves one of them.
    accounts_generation: Option<(u64, Option<std::time::SystemTime>)>,
    /// A forwarded message waiting for its chat's view, by the chat.
    pending_forward: Option<(koru_ai_ui::ChatId, String)>,
    provider_readiness: Option<Vec<koru_session_protocol::ProviderReadiness>>,
    /// **The one delegation surface** (ROADMAP P1.14). Four gestures reach it
    /// and `MainView::begin_delegation` is the only thing that opens it.
    delegation: Option<delegate::Delegation>,
    /// **The session recorder's setup modal** (SESSIONRECORD, internal Windows
    /// builds only). The caption-menu row and F9 are gated before this is
    /// reached, so on a public build the field is `None` forever.
    recording_modal: Option<recording::modal::Modal>,
    /// **The recorder's lifecycle**, once *Record* has settled — countdown,
    /// clean present, start, recording, stop. `None` is Idle. The modal and a
    /// lifecycle never stand at once. See `mainview::recording::Lifecycle`.
    recording_lifecycle: Option<recording::Lifecycle>,
    /// The validated request a *Record* press settled, driving the countdown
    /// and the `StartRecording` that follows it. Held so the size lock and
    /// the capture cannot disagree about what was asked for.
    recording_request: Option<recording::modal::Request>,
    /// A stop asked for while the shell's start worker still held the answer:
    /// it lands the moment `RecordingEvent::Started` does.
    recording_stop_when_started: bool,
    /// A close the view vetoed mid-lifecycle. Re-asked when the lifecycle
    /// ends — the `Stopped`/`Failed` events, or the abort's next maintain.
    recording_close_after_stop: bool,
    /// The recorder's eyes while a capture is live: observed actions and the
    /// 500 ms mouse heartbeat, stamped from the encoder's first-frame origin.
    /// Created at `Started`, drained by the shell's finalize worker.
    recording_telemetry: Option<recording::telemetry::Recorder>,
    /// What the menu was on the last maintain pass. The rising edge is the
    /// recorder's menu-open observation — one detector covers every kind of
    /// menu and every gesture that opens one, so a fifteenth `menu = Some`
    /// site can never forget to observe.
    recording_menu_was_open: bool,
    /// The clean frame the start waits for has been drawn. Set in the draw
    /// pass, read in the next maintain — the two halves of the handshake.
    clean_frame_drawn: bool,
    /// The pin-and-create in flight, on its own thread. One at a time. It
    /// outlives a closed modal and is never replaced before maintenance
    /// drains its answer; opening another delegation is gated until then.
    delegate_job: Option<delegate::job::Job>,
    /// **Crumbs owed to documents** (D7, D8): a pill per accepted delegation,
    /// waiting for the shell's sweep. A `Vec` because two delegations can be
    /// accepted between two turns, and a queue rather than a write here
    /// because the document the gesture named is not necessarily the one this
    /// view is holding — `koru_workspace_host::runpill` says why.
    pending_run_pills: Vec<koru_workspace_host::runpill::RunPill>,
    /// Schedule crumbs owed to their document-origin rows, through the same
    /// workspace edit seam as Run crumbs.
    pending_schedule_pills: Vec<koru_workspace_host::schedulepill::SchedulePill>,
    /// **What a run pill says**, keyed by the Run document's storage id: the
    /// status caption resolved off the window thread, and the run's own header
    /// so a redraw needs no second request. See `delegate::pills`.
    run_pill_states: std::collections::HashMap<String, delegate::pills::RunPillState>,
    /// The worker that resolves them. Idle until a run pill is on screen.
    run_pill_worker: delegate::pills::RunPills,
    /// Which runs the open leaves are drawing pills for, keyed the same way.
    /// Recomputed each maintain pass — a leaf that closed asks for nothing.
    run_pills_wanted: std::collections::HashMap<String, koru_store_core::ids::DocumentId>,
    /// **The runs a canvas's agent nodes start**, keyed by `(canvas, node)`:
    /// many at once, apart from the modal's one job. See `canvas_runs`.
    canvas_runs: canvas_runs::CanvasRuns,
    /// **The chains a canvas's start nodes run**, and the agent nodes run on
    /// their own: what each step is doing, derived from the runs above and
    /// from what the canvas's nodes record. See `canvas_chain`.
    canvas_chains: canvas_chain::CanvasChains,
    /// **What this window calls the devices it knows**, and which one it is.
    ///
    /// D16 names the executing device on a device that is not running the
    /// work, and a name is a display-time lookup — the run's header carries an
    /// id, because a stable identifier never derives from a name. Kept here
    /// rather than read from the linked-devices dialog, which is usually shut.
    device_names: std::collections::HashMap<koru_device::DeviceId, String>,
    this_device: Option<koru_device::DeviceId>,
    /// Agent connection generations on which the device-list bootstrap was
    /// requested and acknowledged. Schedule rows and run pills share this
    /// state: one ask per live generation, retried only after reconnect, with
    /// no idle timer.
    device_names_requested_generation: Option<u64>,
    device_names_acknowledged_generation: Option<u64>,
    /// The gateway client the job clones, cached during drawing exactly as
    /// the tasks rail and the history panel cache theirs. **No request is
    /// made where it is set**, and a window without one delegates nothing and
    /// says so.
    delegate_client: Option<koru_api_client::Client>,
    /// Which window this container was seated in, told once at pane
    /// creation by `View::seat_accessibility`. Every occurrence this view
    /// publishes is scoped by it, and a view does not choose it.
    accessibility_window: koru_workspace_host::accessibility::WindowSlot,
    /// **What this window has published about the open document's body**, and
    /// to whom.
    ///
    /// A `RefCell` because `View::semantics` is `&self` — deliberately, since
    /// that is what makes `Editing::reflow` and the Store unreachable from a
    /// semantic query — while minting an AccessKit id for a text run is
    /// mutation. Plan 1b.2's answer was a cell beside the view rather than a
    /// widened seam; see `accessibility::document`.
    bodies: accessibility::document::State,
    /// **What this window's chrome published last time it went out**, so the
    /// next one can name what has left the window.
    ///
    /// A second record beside `bodies` because the two halves are published
    /// differently: the body is a difference and knows row by row what it
    /// removed; the chrome is re-sent whole and can only know by comparing one
    /// publish with the last. See `accessibility::Surfaces` — without it the
    /// host's occurrence map grows for the life of a screen-reader session and
    /// goes on routing requests to menus that closed.
    surfaces: accessibility::SurfaceState,
}

impl MainView {
    fn focused_group(&self) -> &panes::TabGroup {
        self.panes.focused()
    }
    fn focused_group_mut(&mut self) -> &mut panes::TabGroup {
        self.panes.focused_mut()
    }
    fn group_at(&self, path: &panes::PanePath) -> &panes::TabGroup {
        self.panes.group(path).unwrap()
    }

    fn tabs(&self) -> &TabStrip<Tab> {
        self.focused_group().tabs()
    }
    fn tabs_mut(&mut self) -> &mut TabStrip<Tab> {
        self.focused_group_mut().tabs_mut()
    }
    fn tab_scroll(&self) -> f32 {
        self.focused_group().scroll
    }
    fn set_tab_scroll(&mut self, v: f32) {
        self.focused_group_mut().scroll = v;
    }
    fn tab_widths(&self) -> &Vec<f32> {
        &self.focused_group().widths
    }
    fn tab_widths_mut(&mut self) -> &mut Vec<f32> {
        &mut self.focused_group_mut().widths
    }
    fn tab_widths_stale(&self) -> bool {
        self.focused_group().widths_stale
    }
    fn set_tab_widths_stale(&mut self, v: bool) {
        self.focused_group_mut().widths_stale = v;
    }
    fn tab_scroll_drag(&self) -> Option<f32> {
        self.focused_group().scroll_drag
    }
    fn set_tab_scroll_drag(&mut self, v: Option<f32>) {
        self.focused_group_mut().scroll_drag = v;
    }
    fn slides(&self) -> &TabSlides {
        &self.focused_group().slides
    }
    fn slides_mut(&mut self) -> &mut TabSlides {
        &mut self.focused_group_mut().slides
    }
    fn group_drag(&self) -> &Option<panes::TabDrag> {
        &self.focused_group().drag
    }
    fn group_drag_mut(&mut self) -> &mut Option<panes::TabDrag> {
        &mut self.focused_group_mut().drag
    }

    /// Whether the pointer is carrying something by the reorder gesture the
    /// tab strip and the rail share: a tab along its strip or torn off it,
    /// or a view's square down the rail. What keeps tooltips down.
    fn carrying(&self) -> bool {
        self.group_drag().is_some() || self.pane_drag.is_some() || self.explore.rail_dragging()
    }

    /// Fold a bool-returning visit across every tab of every pane group. The
    /// bools OR together: any tab reporting a change is a change. This is the
    /// paned spelling of what a single strip used to do with
    /// `tabs.iter_mut().fold(false, ..)`.
    fn each_tab_mut(&mut self, mut visit: impl FnMut(&mut Tab) -> bool) -> bool {
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                changed |= visit(tab);
            }
        }
        changed
    }

    fn focused_view_rect(&self) -> Rect {
        let content = self.content();
        let path = self.panes.focused_path().clone();
        let rect = self
            .panes
            .leaf_rects(content)
            .into_iter()
            .find(|(p, _)| p == &path)
            .map(|(_, r)| r)
            .unwrap_or(content);
        panes::PaneTree::view_rect_in(content, rect)
    }

    fn update_split_intent(&mut self, x: f32, y: f32) -> bool {
        let old = self.split_intent.clone();
        if !self.content().contains(x, y) {
            self.split_intent = None;
        } else if let Some(target) = self.pane_at(x, y) {
            let view_rect = self
                .panes
                .view_rect_for(self.content(), &target)
                .unwrap_or_else(|| self.content());
            self.split_intent =
                panes::resolve_split_intent(view_rect, (x, y), &target, self.split_intent.as_ref());
        } else {
            self.split_intent = None;
        }
        self.split_intent != old
    }

    /// The slot marker's side of a cross-pane drag: while the pointer is over
    /// a *target* group's strip, the flat index a drop would land at. Over
    /// content the split preview speaks instead; over the source strip the
    /// drop is a no-op, so no slot. The lane is the share the window chrome
    /// left the pane, so a slot can never be offered under a window button.
    fn update_drop_slot(&mut self, x: f32, y: f32) {
        self.drop_slot = None;
        let Some(drag) = self.pane_drag.as_ref() else {
            return;
        };
        let source = drag.source.clone();
        for (path, _) in self.panes.leaf_rects(self.content()) {
            if path == source {
                continue;
            }
            let Some(header) = self.lane_rect_for(&path) else {
                continue;
            };
            if !header.contains(x, y) {
                continue;
            }
            if let Some(slot) = self.panes.group(&path).and_then(|g| g.drop_slot(header, x)) {
                self.drop_slot = Some((path, slot.0));
            }
            break;
        }
    }

    fn commit_pane_drag(&mut self, _ws: &mut WorkspaceDoc, x: f32, y: f32) -> bool {
        let Some(drag) = self.pane_drag.take() else {
            return false;
        };
        self.split_intent = None;
        let drop_slot = self.drop_slot.take();

        // A release over a target strip lands in the slot the marker showed.
        // First, not after the pop-out check: a top-row lane is in the title
        // bar, which is above the content rect, and a strip drop is not a
        // tear-off.
        if let Some((target, index)) = drop_slot {
            if let Some(tab) = self.take_tab_from_group(&drag.source, drag.tab_id) {
                let doc = tab.document;
                self.panes.insert_tab_at(&target, tab, index);
                self.settle_pane_drop(doc);
            }
            return true;
        }

        if !self.content().contains(x, y) {
            // Only a document leaves the window. A shell or agent tab released
            // outside simply goes home: it was never taken out of its group,
            // so there is nothing to undo.
            if !self.pane_drag_poppable(&drag) {
                return true;
            }
            if let Some(tab) = self.take_tab_from_group(&drag.source, drag.tab_id) {
                let doc = tab.document;
                if let Some(node) = tab.view.root() {
                    self.wants_popout = Some(node);
                }
                self.settle_pane_drop(doc);
            }
            return true;
        }

        let Some(target) = self.pane_at(x, y) else {
            return true;
        };

        // Split if the pointer is in an edge zone of the target pane.
        if let Some(view_rect) = self.panes.view_rect_for(self.content(), &target) {
            if let Some(intent) = panes::resolve_split_intent(view_rect, (x, y), &target, None) {
                if let Some(tab) = self.take_tab_from_group(&drag.source, drag.tab_id) {
                    let doc = tab.document;
                    self.panes.split(&target, intent.dir, tab);
                    self.settle_pane_drop(doc);
                }
                return true;
            }
        }

        // Dead centre (or over a header) means a normal drop into the target group.
        if target != drag.source {
            if let Some(tab) = self.take_tab_from_group(&drag.source, drag.tab_id) {
                let doc = tab.document;
                self.panes.insert_into_group(&target, tab);
                self.settle_pane_drop(doc);
            }
        }
        true
    }

    /// Lift a tab out of its group. **Nothing else** — no collapse, no
    /// document close: between the take and the landing the tree is meant to
    /// stand exactly as it did, because every path the landing is aimed at was
    /// computed against it, and the document is about to be shown again.
    /// [`settle_pane_drop`](Self::settle_pane_drop) is the tail that runs once
    /// the tab has landed.
    fn take_tab_from_group(&mut self, source: &panes::PanePath, tab_id: u64) -> Option<Tab> {
        let index = self
            .panes
            .group(source)?
            .iter_tabs()
            .position(|t| t.id == tab_id)?;
        self.panes.group_mut(source)?.take_tab(index)
    }

    /// The `+` menu's *Move*: lift the active tab out of its group and split
    /// the focused pane on `side`, landing the tab in the new pane — the same
    /// path a cross-pane drag to an edge takes.
    fn move_active_to_split(&mut self, side: koru_editor::SplitSide) -> bool {
        let source = self.panes.focused_path().clone();
        let tab_id = self.tabs().active_tab().id;
        let Some(tab) = self.take_tab_from_group(&source, tab_id) else {
            return false;
        };
        let doc = tab.document;
        self.panes
            .split(&source, place_chooser::split_dir(side), tab);
        self.settle_pane_drop(doc);
        true
    }

    /// Move focus to the next pane, in tree order, wrapping. `false` when the
    /// window has a single pane, so there is nowhere to move to.
    fn focus_next_pane(&mut self) -> bool {
        let groups: Vec<panes::PanePath> = self.panes.iter_groups().map(|(path, _)| path).collect();
        if groups.len() <= 1 {
            return false;
        }
        let current = self.panes.focused_path().clone();
        let at = groups.iter().position(|path| *path == current).unwrap_or(0);
        let next = groups[(at + 1) % groups.len()].clone();
        self.panes.set_focus(next);
        true
    }

    /// The one tail every drop path runs, **after** the tab has landed:
    /// emptied groups collapse (only now is it safe — the landing's paths were
    /// computed against the pre-collapse tree), and a document no longer shown
    /// anywhere is let go — a check made after the landing precisely so a
    /// moved document is still shown. A pop-out passes its document here
    /// deliberately: this window no longer shows it, and the close is what the
    /// pop-out means. The collapse owns the focus hand-off.
    fn settle_pane_drop(&mut self, doc: Option<koru_core::DocumentId>) {
        self.panes.collapse_empty_groups();
        if let Some(doc) = doc {
            if !self
                .panes
                .iter_groups()
                .any(|(_, g)| g.iter_tabs().any(|t| t.document == Some(doc)))
            {
                self.ask_pane(PaneRequest::CloseDocument(doc));
            }
        }
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.slides_mut().clear();
    }

    /// Feed the first-reminder prerequisite from the existing authoritative
    /// reminder reconciliation. Piece 7 deliberately owns no poller.
    pub(crate) fn observe_reminders(&mut self, any: bool) -> bool {
        self.reminder_preferences.observe_reminders(any)
    }

    pub(crate) fn apply_reminder_settings_intent(
        &mut self,
        intent: crate::reminder_settings::Intent,
    ) {
        self.reminder_preferences
            .apply(intent, crate::format::lang());
    }

    /// Push the controller's content-free presentation into every open
    /// Settings tab. This is a state copy only; views never poll the Agent.
    fn sync_reminder_settings_views(&mut self) -> bool {
        let model = &self.reminder_preferences.model;
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::Settings(view) = &mut tab.view {
                    changed |= view.set_reminder_preferences(model);
                }
            }
        }
        changed
    }

    /// A container showing one welcome tab, which is what a window opens on.
    ///
    /// There is no permanent tab. The outline used to be one — it was the only
    /// way back to the `outline/` realm — but it is becoming a `TaskGroup` node
    /// inside a document rather than a view of its own, so nothing is left that
    /// only a fixed tab could reach. What a fresh profile lands on instead is
    /// the seeded Get started document, opened from the pane.
    #[allow(dead_code)] // test harnesses build containers without an agent
    pub fn new() -> Self {
        Self::new_with(crate::agent::UpdateFeed::absent(), true)
    }

    pub fn new_with(updates: crate::agent::UpdateFeed, search_enabled: bool) -> Self {
        Self::new_with_agent(
            updates,
            crate::agent::AgentLink::absent(),
            search_enabled,
            koru_workspaces_ui::WorkspaceLinks::inert(),
        )
    }

    pub fn new_with_agent(
        updates: crate::agent::UpdateFeed,
        agent: crate::agent::AgentLink,
        search_enabled: bool,
        workspace_links: koru_workspaces_ui::WorkspaceLinks,
    ) -> Self {
        Self::new_with_services(updates, agent, search_enabled, workspace_links, true)
    }

    /// The same chrome before a Profile exists, with content readers disabled.
    pub(crate) fn new_for_setup() -> Self {
        Self::new_with_services(
            crate::agent::UpdateFeed::absent(),
            crate::agent::AgentLink::absent(),
            false,
            koru_workspaces_ui::WorkspaceLinks::inert(),
            false,
        )
    }

    fn new_with_services(
        updates: crate::agent::UpdateFeed,
        agent: crate::agent::AgentLink,
        search_enabled: bool,
        workspace_links: koru_workspaces_ui::WorkspaceLinks,
        content_services: bool,
    ) -> Self {
        Self {
            panes: panes::PaneTree::new(Tab::welcome()),
            viewport: (900.0, 560.0),
            regions: regions::solve(900.0, 560.0, 0.0, 0.0),
            engine: TextEngine::new(),
            split_intent: None,
            pane_drag: None,
            drop_slot: None,
            foreign_targeted: false,
            // Shut by default: an empty tree beside an empty workspace is worse
            // than no tree, and the toggle is one keystroke away.
            sidebar: Panel::new(theme::SIDEBAR_W + theme::RAIL_W, false),
            explore_preview: false,
            explore_preview_open: None,
            explore_preview_fade: None,
            explore_preview_deadline: None,
            explore: ExploreView::new(),
            explore_stale: true,
            naming: None,
            recents_stale: true,
            context_stale: true,
            context: Panel::new(theme::CONTEXT_W, false),
            context_view: ContextView::new(),
            bot_context: Default::default(),
            context_document_section: Default::default(),
            context_return_tab: None,
            bot_context_release_owed: false,
            ai_panel: Panel::new(480.0, false),
            ai_chat_folder_ask: None,
            bot_create_folder_ask: None,
            first_bot: Default::default(),
            bot_setups: Default::default(),
            document_previews: Default::default(),
            bot_labels: crate::bots::labels::ChatLabels::default(),
            bot_roster_action: None,
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            cloud_check: None,
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            cloud_bot: cloud_setup::resume(),
            bot_trash: crate::bots::trash::BotTrash::default(),
            held_chat_opens: Vec::new(),
            ai_computer_ask: None,
            ai_import_asks: std::collections::HashMap::new(),
            ai_diagrams: Default::default(),
            ai_chat: {
                let mut chat = Box::new(ChatSurface::new_at(
                    koru_workspace_host::cli::root_from_args(),
                ));
                chat.offer_mini_apps(true);
                // Koru has a Settings tab: the picker's + opens *Agent
                // providers*.
                chat.offer_agent_settings(true);
                // A changed file's path shows the file in Explorer or Finder
                // (D62).
                chat.offer_reveal_paths(koru_workspace_host::reveal::is_supported());
                // The workspace shell dictates into the pane's composer: the
                // microphone shows wherever voice is available (D103).
                chat.offer_dictation(koru_dictation::available());
                // And it keeps the Voice preferences: the chevron beside
                // the microphone chooses which one, as Settings does.
                chat.offer_microphone_choice(koru_dictation::available());
                chat
            },
            link_previews_moved: false,
            file_preview: None,
            ai_focused: false,
            document_history: {
                // One resolved language for everything the app dates. Stored
                // both here and as `format`'s process global, set before any
                // draw can ask.
                let lang = koru_i18n::Lang::for_system(
                    koru_window::system_locale::system_locale().as_deref(),
                );
                crate::format::set_lang(lang);
                let mut panel = history::HistoryPanel::default();
                panel.set_lang(lang);
                panel
            },
            cloud_sync: {
                // The language is already resolved and stored by the block
                // above; read it back rather than resolving the locale twice.
                let mut panel = cloud_sync::CloudSyncPanel::default();
                panel.set_lang(crate::format::lang());
                panel
            },
            cloud_images_due: true,
            cloud_images: (0, Vec::new()),
            task_counts: taskcounts::TaskCountsPanel::default(),
            task_events: task_events::TaskEvents::default(),
            document_appearances: document_appearance::DocumentAppearances::default(),
            tasks_day: crate::tasks_view::query::DayWatch::default(),
            context_tasks_stale: true,
            context_tasks_doc: None,
            new_list: None,
            quick_switch: None,
            tab_used: std::collections::HashMap::new(),
            use_clock: 0,
            wants_create_list: None,
            list_field_origin: None,
            list_edits: Vec::new(),
            wants_page_attachment: Vec::new(),
            list_table: Vec::new(),
            reminders: reminders::Controller::default(),
            reminder_creation: reminder_creation::Surface::default(),
            reminder_environment: reminder_environment(),
            reminder_env_refreshed_at: Instant::now(),
            reminder_shell: {
                let mut shell = reminder_shell::Shell::default();
                shell.set_edit_available(true);
                shell.set_recreate_available(true);
                shell
            },
            pending_reminder_submissions: std::collections::VecDeque::new(),
            pending_reminder_cancels: std::collections::VecDeque::new(),
            pointer: (0.0, 0.0),
            pointer_in_content: false,
            hover: None,
            menu: None,
            place_chooser: None,
            launcher: None,
            new_document: None,
            new_workspace_owner: None,
            snapshot_prompt: None,
            deferred_search_target: None,
            deferred_navigation: None,
            pending_explore_reveal: None,
            pending_lands: std::collections::VecDeque::new(),
            pending_pane_drops: Vec::new(),
            pending_landings: std::collections::VecDeque::new(),
            pending_task_receipts: std::collections::VecDeque::new(),
            error: None,
            import_dialog: None,
            pending_trash: None,
            trash_queue: std::collections::VecDeque::new(),
            pending_restore: None,
            pending_save_copy: None,
            notice_showing: false,
            notice_buttons: Vec::new(),
            pending_delete_forever: None,
            pending_empty_trash: None,
            trashed_here: std::collections::HashSet::new(),
            confirm: None,
            file_paste: None,
            files_reader: files_reader::FilesReader::default(),
            file_images: file_images::FileImages::default(),
            pending_file_paste_draft: None,
            toast: None,
            agent_mcp: agent_mcp::Install::default(),
            move_undo: None,
            move_to: None,
            font_picker: None,
            actor: None,
            welcome_owner: None,
            welcome_workspace_hint: None,
            welcome_progress: welcome_progress::WelcomeProgress::default(),
            app_menu_changes: Vec::new(),
            workspace_rename: None,
            sidebar_drag: None,
            sidebar_drag_from_bots_rail: false,
            bots_rail: false,
            bots_rail_committed: false,
            sidebar_layout_w: 0.0,
            ai_drag: None,
            context_drag: None,
            divider_drag: None,
            workspace_icon: None,
            link_device: None,
            linked_devices: LinkedDevices::default(),
            zoom_label: ZoomLabel::new(),
            last_zoom: theme::zoom(),
            image_request: None,
            attachment_request: None,
            window_request: None,
            review_document_deletions: false,
            pane_requests: std::collections::VecDeque::new(),
            workspaces_poll_due: None,
            profile_wait: profile_wait::WaitPane::default(),
            workspace_controller: std::rc::Rc::new(std::cell::RefCell::new(
                koru_workspaces_ui::WorkspacesController::with_links(workspace_links),
            )),
            cloud_cache: None,
            preferences: Settings::default(),
            entries: None,
            reading_offers: std::collections::HashMap::new(),
            file_menu_opened: None,
            store_trouble: None,
            trashed_documents: None,
            trash_empties: false,
            offline_open: false,
            save_status: accessibility::persistence::Persistence::default(),
            reminder_news: accessibility::reminders::ReminderNews::default(),
            active_document: None,
            tasks_activation: Vec::new(),
            page_of: std::collections::HashMap::new(),
            hide_page_title_rows: false,
            pending_document_rename: None,
            pending_document_attrs: None,
            pending_task_reveal: None,
            search_landing: Default::default(),
            pending_task_open: None,
            task_commands: Vec::new(),
            pending_count_deltas: Vec::new(),
            tag_table: Vec::new(),
            promoting: None,
            queued_drafts: Default::default(),
            pane_context: None,
            profile_workspace_counts: std::collections::HashMap::new(),
            profile_lifecycle_reconciled_generation: None,
            account_scope: 0,
            account_state: Default::default(),
            hidden_profile_count: 0,
            retained_profiles: Vec::new(),
            wants_popout: None,
            maximized: false,
            pinned: false,
            mods: ModifiersState::empty(),
            submenu: None,
            nested: None,
            toggle_tip_muted: false,
            chrome_focus: None,
            folded_rail_focus: None,
            fold: None,
            reduced_motion: koru_workspace_host::environment::reduced_motion().unwrap_or(false),
            window_focused: true,
            chats_looking: std::collections::HashSet::new(),
            chat_status_frame_at: None,
            last_maintain_ambient_only: false,
            #[cfg(test)]
            relayouts: 0,
            help_headlines: None,
            help_headlines_rx: content_services.then(crate::whatsnew::read_headlines_async),
            help_releases: None,
            help_releases_rx: None,
            help_releases_asked: false,
            help_notes_read: false,
            global_search_chord: None,
            tooltip: Tooltip::default(),
            recents: Vec::new(),
            recent_documents: Vec::new(),
            history: Vec::new(),
            history_at: 0,
            restoring: false,
            history_pending: None,
            history_pending_routed: false,
            tab_pending: None,
            clear_doc_view_prefs: std::cell::Cell::new(false),
            updates,
            agent_clis: agent.agent_cli_feed(),
            agent_cli_cards: agent_cli_updates::Cards::default(),
            agent,
            reminder_preferences: crate::reminder_settings::Controller::default(),
            update_was_offered: false,
            updates_modal: false,
            updates_modal_outside_press: false,
            update_action_pending: None,
            update_action_stalled: None,
            search: None,
            dictation: None,
            listening: None,
            // The window's own store, like the global-search overlay — never
            // the channel default, or a rooted window's mention picker would
            // offer another profile's workspaces and documents.
            entity_search: if content_services {
                koru_search_ui::EntitySearch::new_at(crate::search::gateway_root())
            } else {
                koru_search_ui::EntitySearch::without_reader()
            },
            entity_workspaces: Vec::new(),
            entity_titles: std::collections::HashMap::new(),
            entity_file_kinds: std::collections::HashMap::new(),
            entity_faces_requested: std::collections::HashSet::new(),
            entity_trashed: std::collections::HashSet::new(),
            entity_headings: std::collections::HashMap::new(),
            deep_link_documents: std::collections::HashSet::new(),
            note_documents: std::collections::HashSet::new(),
            deep_links_polled: None,
            retained_search: None,
            search_only: false,
            support: None,
            support_only: false,
            fab: None,
            fab_only: false,
            background_intents: std::collections::VecDeque::new(),
            feedback_only: false,
            search_enabled,
            update_newer_ok_hot: false,
            task_caret: crate::tasks::TaskCaret::default(),
            // **Under test it dials nothing.** A dependency is never
            // compiled with `cfg(test)`, so an inert index here is what
            // keeps this binary's suite from listing runs off whatever
            // gateway the machine has running.
            mini_app_artifacts: crate::mini_app::artifact::Io::default(),
            mini_app_pins: mini_app_pins::State::default(),
            run_index: match cfg!(test) || !content_services {
                true => koru_runs_ui::RunIndex::inert(),
                false => koru_runs_ui::RunIndex::open(
                    koru_channel::segment(),
                    koru_workspace_host::cli::root_from_args(),
                ),
            },
            schedule_index: match cfg!(test) || !content_services {
                true => crate::schedule_index::ScheduleIndex::inert(),
                false => crate::schedule_index::ScheduleIndex::open(),
            },
            // Disabled under test for the same reason the run index is inert:
            // a suite must not read or write the settings of whatever stack
            // the machine happens to be running. A disabled link answers the
            // registry's defaults forever, which is what a first run reads.
            delegate_folder: match cfg!(test) || !content_services {
                true => koru_api_client::GlobalLink::disabled(),
                false => koru_api_client::GlobalLink::global(
                    koru_channel::segment().to_owned(),
                    koru_workspace_host::cli::root_from_args(),
                ),
            },
            routine_startup: Default::default(),
            session_backend: None,
            session_lanes: Vec::new(),
            closed_tabs: Vec::new(),
            #[cfg(test)]
            lane_commands: Vec::new(),
            #[cfg(test)]
            last_copied_url: None,
            session_attaching: None,
            session_attached: None,
            session_settled: None,
            terminate_after_attach: None,
            wants_session_popout: None,
            profile_probe: profile_probe::ProfileProbe::new(),
            agent_installs: Vec::new(),
            accounts_generation: None,
            pending_forward: None,
            provider_readiness: None,
            delegation: None,
            recording_modal: None,
            recording_lifecycle: None,
            recording_request: None,
            recording_stop_when_started: false,
            recording_close_after_stop: false,
            recording_telemetry: None,
            recording_menu_was_open: false,
            clean_frame_drawn: false,
            delegate_job: None,
            pending_run_pills: Vec::new(),
            pending_schedule_pills: Vec::new(),
            run_pill_states: std::collections::HashMap::new(),
            run_pill_worker: delegate::pills::RunPills::default(),
            run_pills_wanted: std::collections::HashMap::new(),
            canvas_runs: canvas_runs::CanvasRuns::default(),
            canvas_chains: canvas_chain::CanvasChains::default(),
            device_names: std::collections::HashMap::new(),
            this_device: None,
            device_names_requested_generation: None,
            device_names_acknowledged_generation: None,
            delegate_client: None,
            // Overwritten before the window is ever shown. Zero is not a
            // slot the host ever hands out, so a projection built from an
            // unseated view is visibly wrong rather than quietly wrong.
            accessibility_window: koru_workspace_host::accessibility::WindowSlot::from_raw(0),
            bodies: accessibility::document::State::default(),
            surfaces: accessibility::SurfaceState::default(),
        }
    }

    pub fn install_reminder_wake_proxy(
        &mut self,
        proxy: winit::event_loop::EventLoopProxy<koru_workspace_host::app::Wake>,
    ) {
        self.delegate_folder.on_update({
            let proxy = proxy.clone();
            move || {
                let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
            }
        });
        self.mini_app_artifacts.set_waker(std::sync::Arc::new({
            let proxy = proxy.clone();
            move || {
                let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
            }
        }));
        self.mini_app_pins.set_waker(std::sync::Arc::new({
            let proxy = proxy.clone();
            move || {
                let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
            }
        }));
        self.reminders.set_waker(std::sync::Arc::new({
            let proxy = proxy.clone();
            move || {
                let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
            }
        }));
        self.run_index.set_waker(std::sync::Arc::new({
            let proxy = proxy.clone();
            move || {
                let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
            }
        }));
        self.task_events.set_waker(std::sync::Arc::new({
            let proxy = proxy.clone();
            move || {
                let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
            }
        }));
        self.schedule_index.set_waker(std::sync::Arc::new({
            let proxy = proxy.clone();
            move || {
                let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
            }
        }));
        koru_ai_ui::set_wake_callback(std::sync::Arc::new(move || {
            let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
        }));
    }

    pub fn search_window(updates: crate::agent::UpdateFeed) -> Self {
        let mut view = Self::new_with(updates, true);
        view.search = Some(crate::search::SearchSurface::new());
        view.search_only = true;
        view
    }

    pub fn feedback_window(updates: crate::agent::UpdateFeed) -> Self {
        let mut view = Self::new_with(updates, true);
        *view.tabs_mut() = TabStrip::new(Tab::feedback(), Tab::welcome);
        view.feedback_only = true;
        view
    }

    /// The singleton support window. A container in support-only mode, the
    /// way the search window is a container in search-only mode: the caption
    /// row with its window buttons, and the chat below — no tab strip, no
    /// sidebar, nothing else. The session outlives this view; it lives in
    /// the app's `Manager`.
    pub fn support_window(
        updates: crate::agent::UpdateFeed,
        session: crate::support::Session,
    ) -> Self {
        let mut view = Self::new_with(updates, true);
        view.support = Some(crate::support::SupportView::new(
            session,
            crate::format::lang(),
        ));
        view.support_only = true;
        view
    }

    /// The floating support icon: a container in icon-only mode, 48 × 48,
    /// drawing nothing but the icon and its badge.
    pub fn fab_window(updates: crate::agent::UpdateFeed, session: crate::support::Session) -> Self {
        let mut view = Self::new_with(updates, true);
        view.fab = Some(crate::support::FabView::new(session, crate::format::lang()));
        view.fab_only = true;
        view
    }

    /// Collect what the support view or the icon asked the host for.
    fn gather_support_intents(&mut self) {
        if let Some(support) = self.support.as_mut() {
            while let Some(intent) = support.take_intent() {
                self.background_intents.push_back(intent);
            }
        }
        if let Some(fab) = self.fab.as_mut() {
            while let Some(intent) = fab.take_intent() {
                self.background_intents.push_back(intent);
            }
            if std::mem::take(&mut fab.wants_drag) {
                self.window_request = Some(WindowRequest::Drag);
            }
        }
    }

    /// The chat's area: everything below the caption row.
    pub(super) fn support_content(&self) -> Rect {
        let cap = self.regions.caption;
        Rect::new(
            0.0,
            cap.y + cap.h,
            self.viewport.0,
            (self.viewport.1 - cap.y - cap.h).max(0.0),
        )
    }

    /// Whether the pointer is over the chat area rather than the caption.
    fn in_support_content(&self, x: f32, y: f32) -> bool {
        self.support_only && self.support_content().contains(x, y)
    }

    fn search_bounds(&self) -> Rect {
        if self.search_only {
            return Rect::new(0.0, 0.0, self.viewport.0, self.viewport.1);
        }
        search_modal_bounds(self.viewport)
    }

    fn search_point(&self, x: f32, y: f32) -> (f32, f32) {
        let bounds = self.search_bounds();
        (x - bounds.x, y - bounds.y)
    }

    /// Open the **Move to…** picker for one document.
    ///
    /// Subject comes from the explore selection, the row menu, or the active
    /// document tab. Returns false when there is nothing to move or the picker
    /// is already open.
    fn open_move_to(&mut self, ids: Vec<koru_core::DocumentId>) -> bool {
        if self.move_to.is_some() || self.search.is_some() || ids.is_empty() {
            return false;
        }
        let Some((_, _, workspaces, current)) = self.pane_context.clone() else {
            return false;
        };
        let Some(current) = current else {
            return false;
        };
        let entries = self.entries.clone().unwrap_or_default();
        // Keep only roots that are still in the live library listing.
        let ids: Vec<_> = ids
            .into_iter()
            .filter(|id| entries.iter().any(|e| e.id == *id))
            .collect();
        if ids.is_empty() {
            return false;
        }
        // Move only top-level roots of the selection (children ride with parents).
        let root_ids = move_roots(&ids, &entries);
        let title = if root_ids.len() == 1 {
            self.name_of_document(root_ids[0])
        } else {
            format!("{} documents", root_ids.len())
        };
        let mut surface = move_to::MoveToSurface::new(
            &mut self.engine,
            root_ids,
            title,
            &workspaces,
            current,
            &entries,
        );
        let bounds = move_to_modal_bounds(self.viewport);
        surface.set_viewport(bounds.w, bounds.h);
        self.move_to = Some(surface);
        self.hover = None;
        // Other workspace listings are loaded only when the person expands
        // one. Eagerly queueing every workspace here made opening Ctrl+M issue
        // a burst of synchronous Store requests before the picker had drawn.
        // Text search already uses `entity_search`'s reader thread and needs no
        // listing prefetch.
        true
    }

    /// Ctrl+M / menu: pick the subject from explore focus or the active tab.
    ///
    /// Prefer explore multi-selection when the tree is focused; otherwise the
    /// active tab's document, then the shell's active document id.
    fn open_move_to_here(&mut self) -> bool {
        if self.move_to.is_some() {
            return true;
        }
        if self.search.is_some() {
            return false;
        }
        let ids = self.move_subjects_here();
        if !ids.is_empty() && self.open_move_to(ids) {
            return true;
        }
        self.toast = Some((
            koru_ui::Toast::new("Select a document to move".into(), None, Instant::now()),
            ToastPayload::None,
        ));
        true
    }

    fn move_subjects_here(&self) -> Vec<koru_core::DocumentId> {
        // Explore multi-selection when the tree holds focus.
        if self.sidebar.is_open() && self.explore.has_focus() {
            let selected = self.explore_selected_documents();
            if !selected.is_empty() {
                return selected;
            }
            if let Some(id) = self.explore_focused_document() {
                return vec![id];
            }
        }
        // Active tab's document id (more reliable than the shell push alone).
        if let Some(id) = self.tabs().active_tab().document {
            return vec![id];
        }
        self.active_document.into_iter().collect()
    }

    fn explore_selected_documents(&self) -> Vec<koru_core::DocumentId> {
        let entries = match self.entries.as_ref() {
            Some(e) => e,
            None => return Vec::new(),
        };
        self.explore
            .selection_nodes()
            .into_iter()
            .filter_map(|n| {
                let id = koru_core::DocumentId::from_uuid(n.as_uuid());
                entries.iter().any(|e| e.id == id).then_some(id)
            })
            .collect()
    }

    fn explore_focused_document(&self) -> Option<koru_core::DocumentId> {
        let node = self.explore.focused()?;
        let entries = self.entries.as_ref()?;
        entries
            .iter()
            .find(|e| e.id.as_uuid() == node.as_uuid())
            .map(|e| e.id)
    }

    fn move_to_bounds(&self) -> Rect {
        move_to_modal_bounds(self.viewport)
    }

    fn apply_move_to_action(&mut self, action: move_to::Action) -> bool {
        match action {
            move_to::Action::Keep => true,
            move_to::Action::Cancel => {
                self.move_to = None;
                true
            }
            move_to::Action::NeedListing(ws) => {
                self.ask_pane(PaneRequest::ListWorkspaceDocuments(ws));
                true
            }
            move_to::Action::QueryChanged(q) => {
                self.request_move_to_search(q);
                true
            }
            move_to::Action::Confirm(dest) => self.confirm_move_to(dest),
        }
    }

    /// Hit the store search index for Move to… filter mode (same service as
    /// global search / entity picker — not a second matcher).
    fn request_move_to_search(&mut self, query: String) {
        let Some(surface) = self.move_to.as_ref() else {
            return;
        };
        let workspaces = surface.workspace_ids();
        // Convert to store ids for the search client.
        let store_ws: Vec<_> = workspaces
            .iter()
            .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()))
            .collect();
        self.entity_search.request(query, store_ws);
    }

    fn poll_move_to_search(&mut self) -> bool {
        if self.move_to.is_none() {
            return false;
        }
        let Some(update) = self.entity_search.poll() else {
            return false;
        };
        if update.unavailable {
            return false;
        }
        let hits: Vec<_> = update
            .documents
            .into_iter()
            .map(|d| {
                (
                    WorkspaceId::from_uuid(d.workspace.as_uuid()),
                    koru_core::DocumentId::from_uuid(d.document.as_uuid()),
                    d.title,
                    d.breadcrumb,
                )
            })
            .collect();
        let Some(surface) = self.move_to.as_mut() else {
            return false;
        };
        surface.set_entity_hits(hits);
        true
    }

    fn move_to_key(&mut self, key: &Key, text: Option<&str>, mods: ModifiersState) -> bool {
        let Some(surface) = self.move_to.as_mut() else {
            return false;
        };
        let action = surface.key(&mut self.engine, key, text, mods);
        self.apply_move_to_action(action)
    }

    fn move_to_mouse_down(&mut self, x: f32, y: f32) -> bool {
        let bounds = self.move_to_bounds();
        if !bounds.contains(x, y) {
            self.move_to = None;
            return true;
        }
        let Some(surface) = self.move_to.as_mut() else {
            return false;
        };
        let action = surface.mouse_down(&mut self.engine, x - bounds.x, y - bounds.y);
        self.apply_move_to_action(action)
    }

    fn confirm_move_to(&mut self, dest: move_to::Destination) -> bool {
        let Some(surface) = self.move_to.take() else {
            return false;
        };
        let subjects: Vec<_> = surface.subjects().to_vec();
        let Some(current) = self.current_workspace() else {
            return false;
        };
        let entries = self.entries.clone().unwrap_or_default();
        // Snapshot prior locations for **every** root so Undo reverses the
        // whole multi-move, not only the first.
        let mut undos = Vec::new();
        for id in &subjects {
            if let Some(e) = entries.iter().find(|e| e.id == *id) {
                undos.push(MoveUndo {
                    id: *id,
                    from_ws: current,
                    from_parent: e.parent,
                    from_index: e.ordinal as usize,
                    to_ws: dest.workspace,
                });
            }
        }
        if undos.is_empty() {
            return false;
        }

        if dest.workspace == current {
            // Place each root at the destination; subsequent roots append so
            // they land contiguous after the first.
            for (i, id) in subjects.iter().enumerate() {
                let index = if dest.index == usize::MAX {
                    usize::MAX
                } else {
                    dest.index.saturating_add(i)
                };
                self.ask_pane(PaneRequest::MoveDocument {
                    id: *id,
                    parent: dest.parent,
                    index,
                });
            }
            self.move_undo = Some(undos);
            if let Some(id) = subjects.first() {
                self.explore
                    .reveal(koru_core::NodeId::from_uuid(id.as_uuid()));
            }
            self.explore_stale = true;
            let msg = if subjects.len() == 1 {
                format!("Moved to {}", dest.path_label)
            } else {
                format!("Moved {} nodes to {}", subjects.len(), dest.path_label)
            };
            self.toast = Some((
                koru_ui::Toast::new(msg, Some("Undo"), Instant::now()),
                ToastPayload::None,
            ));
            return true;
        }

        // Cross-workspace: one transfer per root (subtree included by store).
        self.move_undo = Some(undos);
        for id in &subjects {
            self.close_tabs_showing_document(koru_core::NodeId::from_uuid(id.as_uuid()));
            self.ask_pane(PaneRequest::TransferDocument {
                id: *id,
                source: current,
                target: dest.workspace,
                parent: dest.parent,
                index: dest.index,
                follow: dest.follow && subjects.len() == 1,
                path_label: dest.path_label.clone(),
            });
        }
        let msg = if subjects.len() == 1 {
            format!("Moved to {}", dest.path_label)
        } else {
            format!("Moved {} nodes to {}", subjects.len(), dest.path_label)
        };
        self.toast = Some((
            koru_ui::Toast::new(msg, Some("Undo"), Instant::now()),
            ToastPayload::None,
        ));
        true
    }

    fn undo_move(&mut self) -> bool {
        let Some(undos) = self.move_undo.take() else {
            return false;
        };
        self.toast = None;
        // Reverse order so same-parent ordinals stay valid when several roots
        // were appended as a contiguous block.
        for u in undos.into_iter().rev() {
            if u.from_ws == u.to_ws {
                self.ask_pane(PaneRequest::MoveDocument {
                    id: u.id,
                    parent: u.from_parent,
                    index: u.from_index,
                });
                self.explore
                    .reveal(koru_core::NodeId::from_uuid(u.id.as_uuid()));
            } else {
                self.ask_pane(PaneRequest::TransferDocument {
                    id: u.id,
                    source: u.to_ws,
                    target: u.from_ws,
                    parent: u.from_parent,
                    index: u.from_index,
                    follow: false,
                    path_label: String::new(),
                });
            }
        }
        self.explore_stale = true;
        true
    }

    fn open_search(&mut self) -> bool {
        // `--no-search`: no surface, and so no store session opened for one.
        if !self.search_enabled || self.search.is_some() {
            return false;
        }
        let workspace_scope =
            self.pane_context
                .as_ref()
                .and_then(|(_, profile, workspaces, workspace)| {
                    let workspace = (*workspace)?;
                    workspaces
                        .iter()
                        .find(|entry| entry.id == workspace)
                        .map(|entry| (*profile, workspace, entry.name.clone()))
                });
        let mut search = match (self.retained_search.take(), workspace_scope) {
            (Some(mut search), Some((profile, workspace, name))) => {
                search.resume_in_workspace(profile, workspace, name);
                search
            }
            (Some(mut search), None) => {
                search.resume();
                search
            }
            (None, Some((profile, workspace, name))) => {
                crate::search::SearchSurface::for_workspace(profile, workspace, name)
            }
            (None, None) => crate::search::SearchSurface::new(),
        };
        let bounds = self.search_bounds();
        View::set_viewport(&mut search, bounds.w, bounds.h);
        search.configure_modal(Self::command_bar_chips());
        if let Some(workspace) = self.current_workspace() {
            let bots = crate::bots::shown()
                .then(|| {
                    self.explore
                        .bots()
                        .bots()
                        .iter()
                        .map(|bot| (bot.id.as_uuid(), bot.name.clone(), bot.avatar))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            search.offer_places(workspace, koru_features::tasks(), bots);
        }
        self.search = Some(search);
        // The observation, not the work: one channel send, a no-op under
        // `cargo test` (nothing starts the host there).
        koru_workspace_host::events_host::search_opened(
            koru_workspace_host::events_host::SearchSurface::InApp,
        );
        true
    }

    /// The footer's chips: ↑↓ move · ↵ open · Ctrl+↵ open in window. The `/`
    /// and `@` chips of the canvas wait for the keys they name (rung 7).
    fn command_bar_chips() -> Vec<koru_search_ui::FooterChip> {
        use koru_i18n::{Key, t};
        let lang = crate::format::lang();
        let chord = |id| koru_keys::show_hint(id, koru_keys::Section::Tooltip).unwrap_or_default();
        vec![
            koru_search_ui::FooterChip {
                key: "\u{2191}\u{2193}".to_owned(),
                label: t(lang, Key::ChipMove).to_owned(),
            },
            koru_search_ui::FooterChip {
                key: "\u{21b5}".to_owned(),
                label: t(lang, Key::ChipOpen).to_owned(),
            },
            koru_search_ui::FooterChip {
                key: {
                    let open = chord(koru_keys::ShortcutId::NewTab);
                    // The registry prints the platform's primary modifier
                    // for any container chord; the window's enter is that
                    // modifier with ↵.
                    let primary = open.split('+').next().unwrap_or("Ctrl").to_owned();
                    format!("{primary}+\u{21b5}")
                },
                label: t(lang, Key::ChipOpenInWindow).to_owned(),
            },
        ]
    }

    fn service_search_outputs(&mut self) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        // Drain first: recording a jump mutably borrows `self`, and cannot
        // overlap the search surface borrow.
        let mut requests = Vec::new();
        while let Some(request) = View::take_pane_request(search) {
            requests.push(request);
        }
        let bot = search.take_chosen_bot();
        let window_request = View::take_window_request(search);
        // Forwarded rather than replacing: the search panel's ask joins
        // whatever this view has already queued. A same-window target records
        // *here* — the shell landing that follows must not, or a workspace
        // switch would insert the destination's default document into Back.
        for request in requests {
            if matches!(
                &request,
                koru_workspace_host::PaneRequest::Navigate {
                    disposition: koru_workspace_host::SearchTargetDisposition::CurrentWindow,
                    ..
                }
            ) {
                self.record_jump();
            }
            self.pane_requests.push_back(request);
        }
        // A Bot chosen in search opens as its tab, as its link does.
        if let Some(bot) = bot {
            let opened = self.open_ai_document_link(
                koru_link::KoruLink::Bot {
                    bot,
                    name: String::new(),
                },
                false,
            );
            // **Choosing a result closes search** (Steven, 2026-11-29:
            // "close the search when I press enter"), as it does for a
            // document, a file and a task list: the surface is kept, not
            // dropped, so reopening it is where it was. A Bot was the one
            // result that opened behind a search still standing over it. A
            // Bot that is gone opens nothing, and the search stays to say
            // so by still being there. A search window has nothing under
            // it to show and is left as it is.
            if opened && !self.search_only {
                self.retained_search = self.search.take();
            }
        }
        if let Some(request) = window_request {
            if self.search_only {
                self.window_request = Some(request);
            } else {
                self.search = None;
            }
        }
    }

    // ------------------------------------------------------------------ tabs
    //
    // Opening, replacing and landing a document live in [`open`]. What remains
    // here is what a tab *means* once it is open.

    // ------------------------------------------------------ back and forward
    //
    // `here`, `record_jump`, `restore_spot`, `apply_spot_view` and
    // `step_history` live in [`nav`].

    /// Explore's image double-click is one action: open its document, reveal
    /// the picture, and focus the rename field.
    fn rename_image(&mut self, ws: &WorkspaceDoc, image: NodeId) -> bool {
        if !self.open_node(ws, image) {
            return false;
        }
        // The prompt that is about to open owns the keyboard; the tree letting
        // go here is what makes that unambiguous rather than relying on the
        // guard in `key` alone.
        self.explore.clear_focus();
        self.tabs_mut().active_view().start_image_rename(ws, image)
    }

    /// What `F2` renames: the tree row under the pointer, or — when the pointer
    /// is not on one — the document showing.
    ///
    /// **The pointer rather than a selection**, because the tree has no keyboard
    /// focus of its own: its highlight follows the *active tab*, so renaming
    /// "the selected row" would be an obscure way of spelling "the tab you are
    /// looking at". Pointing at a row is how you say which one you mean.
    fn rename_here(&mut self, ws: &mut WorkspaceDoc) -> bool {
        let (px, py) = self.pointer;
        // A Profile page first when it is the tab showing: `F2` there means
        // the workspace row you have selected, which is the only thing it
        // could mean.
        if let TabView::Settings(view) = &self.tabs().active_tab().view
            && view.manage_visible()
            && let Some(id) = view.manage.selected_workspace()
        {
            return self.start_workspace_rename(id);
        }
        if self.sidebar.is_open()
            && self.explore.navigator_mode() == crate::panes::explore::NavigatorMode::Files
        {
            if let Some(node) = self.explore.row_node_at(self.explore_area(), px, py) {
                return self.start_file_rename(node);
            }
            let selected = self.explore.selection_nodes();
            if selected.len() == 1 {
                return self.start_file_rename(selected[0]);
            }
            return false;
        }
        if self.sidebar.is_open()
            && self.explore.navigator_mode() == crate::panes::explore::NavigatorMode::Agents
            && let Some(node) = self.explore.row_node_at(self.explore_area(), px, py)
            && let Some(schedule) = self.explore.agent_schedule_at(node)
        {
            return self.start_schedule_rename(schedule);
        }
        // **A Bot tab's conversation list**: the row under the pointer, else
        // the one the keyboard is on while the list holds it — as the Chats
        // view chooses, below.
        if (self.focused_view_rect().contains(px, py) || self.bot_list_holds_keyboard())
            && let Some(started) = self.start_bot_chat_rename_here()
        {
            return started;
        }
        // The Chats view: the chat under the pointer, else the one the
        // keyboard is on while the view holds it.
        if self.sidebar.is_open()
            && self.explore.showing_chats()
            && let Some(chat) = self
                .explore
                .chat_at(self.explore_area(), px, py)
                .or_else(|| {
                    self.explore
                        .has_focus()
                        .then(|| self.explore.chats_mut().focused_chat())
                        .flatten()
                })
        {
            return self.start_chat_rename(chat);
        }
        if self.sidebar.is_open()
            && let Some(node) = self.explore.row_node_at(self.explore_area(), px, py)
        {
            return self.rename_node(ws, node);
        }
        self.tabs_mut().active_view().start_rename(ws)
    }

    /// Rename a file in its Explore row. The listing title is the name; there
    /// is no document to open.
    fn start_file_rename(&mut self, node: NodeId) -> bool {
        let id = koru_core::DocumentId::from_uuid(node.as_uuid());
        let Some(name) = self.entries.as_ref().and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| entry.title.clone())
        }) else {
            return false;
        };
        self.workspace_rename = Some(WorkspaceRename::for_file(&mut self.engine, id, &name));
        true
    }

    fn start_schedule_rename(&mut self, schedule: koru_delegate_core::ScheduleId) -> bool {
        let Some(subject) = self.schedule_index.subject(schedule) else {
            return false;
        };
        if Some(subject.owner) != self.this_device {
            let owner = self
                .device_names
                .get(&subject.owner)
                .map(String::as_str)
                .unwrap_or_else(|| {
                    koru_i18n::t(
                        crate::format::lang(),
                        koru_i18n::Key::ScheduleNavigatorOtherDevice,
                    )
                });
            return self.show_notice(koru_i18n::fill(
                koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::ScheduleManageOnDevice,
                ),
                &[owner],
            ));
        }
        self.workspace_rename = Some(WorkspaceRename::for_schedule(
            &mut self.engine,
            schedule,
            subject.name.as_str(),
        ));
        true
    }

    /// Rename one node, in whatever way that node is named.
    ///
    /// An image carries a display name of its own; everything else in the tree
    /// is a document, whose name is its title. Two prompts, one entry point —
    /// so the tree does not have to know which is which.
    fn rename_node(&mut self, ws: &mut WorkspaceDoc, node: NodeId) -> bool {
        self.pending_document_rename = None;
        // Explore's Store-backed document rows are manifest ids, not nodes in
        // `ws`. Load another document first and open its prompt only when the
        // shell pushes that document back through `show_active_document`.
        if let Some(document) = self.entries.as_ref().and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry.id.as_uuid() == node.as_uuid())
                .map(|entry| entry.id)
        }) {
            // A note has no title row to land in: its name is asked for.
            if self.is_page_document(document) {
                return self.prompt_rename_page(document);
            }
            if self.active_document != Some(document) {
                self.pending_document_rename = Some((document, Self::gesture_deadline()));
                // Pinned to this window: the prompt is owed to whoever pressed
                // F2 here. See [`request_store_document_here`].
                let asked = self.request_store_document_here(node, true);
                if !asked {
                    self.pending_document_rename = None;
                }
                return asked;
            }
            // The Store document is loaded, but a Welcome or manager tab may
            // be in front of it. Land on its real root before asking the active
            // view to open the title prompt.
            let Some(root) = koru_workspace::document_root(ws) else {
                return false;
            };
            if !self.open_node(ws, root) {
                return false;
            }
            self.explore.clear_focus();
            return self.tabs_mut().active_view().start_rename(ws);
        }
        let image = ws
            .read(node)
            .map(|n| n.kind == Kind::Image)
            .unwrap_or(false);
        if image {
            return self.rename_image(ws, node);
        }
        if !self.open_node(ws, node) {
            return false;
        }
        self.explore.clear_focus();
        self.tabs_mut().active_view().start_rename(ws)
    }

    /// Open a document the taskbar named, if this workspace still has it.
    ///
    /// **Silent when it does not.** A Recent entry outlives the document it
    /// names — deleted, or in a workspace this window is not on — and a dialog
    /// about a stale shortcut is worse than the shortcut quietly doing nothing.
    pub fn open_document_by_id(&mut self, ws: &WorkspaceDoc, node: NodeId) -> bool {
        if ws.read(node).is_err() {
            return false;
        }
        self.open_node(ws, node)
    }

    /// Remember a jump-list or global-search target until session restore finishes.
    ///
    /// Cold launches run `Host::initial` then `View::restore`. Opening in
    /// `initial` alone is overwritten by the previous session's tabs; this is
    /// drained at the end of restore instead. See `MainView::restore`.
    pub fn defer_search_target(
        &mut self,
        document: Option<DocumentId>,
        node: Option<NodeId>,
        trash_root: Option<NodeId>,
        match_text: Option<String>,
    ) {
        if let Some(document) = document {
            self.deferred_navigation = Some((document, node, match_text));
            return;
        }
        self.deferred_search_target = Some(DeferredTarget {
            document: None,
            node,
            trash_root,
            match_text,
            asked: true,
            // A cold launch has no deadline: `restore` drains it once, and
            // there is no round trip for it to outlive.
            until: None,
        });
    }

    /// Wait for a document so its **title row** can be landed on and flashed.
    ///
    /// The counterpart of [`defer_until_document_arrives`](Self::defer_until_document_arrives)
    /// for a hit on a document's own name, which names no node at all.
    fn defer_title_landing(&mut self, document: NodeId, match_text: Option<String>) {
        self.deferred_search_target = Some(DeferredTarget {
            document: Some(document),
            node: None,
            trash_root: None,
            match_text,
            asked: false,
            until: Some(Instant::now() + DEFERRED_TARGET_WAIT),
        });
    }

    /// The same, for a result whose document this window has just asked the
    /// shell to open — so the retry knows what it is waiting for and can
    /// reveal it in the tree when it arrives.
    fn defer_until_document_arrives(
        &mut self,
        document: NodeId,
        node: Option<NodeId>,
        match_text: Option<String>,
    ) {
        self.deferred_search_target = Some(DeferredTarget {
            document: Some(document),
            node,
            trash_root: None,
            match_text,
            asked: false,
            until: Some(Instant::now() + DEFERRED_TARGET_WAIT),
        });
    }

    /// Whether the Store room loaded as the workspace's active document is the
    /// one this row key names.
    ///
    /// The row key is a `DocumentId` wearing a `NodeId` — how the explore pane
    /// and `PaneRequest::Navigate` both spell a document — and
    /// `active_document` is the `DocumentId` itself, so the comparison has to
    /// be made in one spelling or the other. It is made here so the two places
    /// that ask cannot disagree about which.
    fn workspace_document_is_active(&self, document: Option<NodeId>) -> bool {
        match (document, self.active_document) {
            (Some(row), Some(active)) => row == NodeId::from_uuid(active.as_uuid()),
            _ => false,
        }
    }

    /// Finish an explore-row gesture that had to wait for its document — the
    /// context menu's *Rename* and its four *Attributes* rows.
    ///
    /// **Neither has a `&WorkspaceDoc` at the click**: `run_menu_action` holds
    /// none, so the row records what it wants in `pending_document_rename` /
    /// `pending_document_attrs` and the container completes it once the
    /// document is in hand. The trap is that *"in hand"* arrives two different
    /// ways. A document that has to be loaded comes back through
    /// `show_active_document`; one that is **already the active document never
    /// does**, because the workspace host's `navigate` only pushes that announcement
    /// when `workspace.active()` actually changes. It always calls
    /// `open_search_target` afterwards, though — so the drain lives here and is
    /// called from both, and the four rows work on the document you are looking
    /// at, which is the one you right-click most.
    ///
    /// **The guard is what the window is showing, not what `land_on`
    /// answered.** That was the other half of the same bug: `opened` is `true`
    /// for a landing that changed nothing and says nothing about *which*
    /// document the tab in front is over, and a picker drawn over the wrong
    /// page is worse than one that did not open.
    ///
    /// A request only completes on the arrival of the document it named: any
    /// other document landing first — a workspace switch's default — leaves it
    /// standing rather than dropping it. Once its own document has arrived it
    /// is cleared either way, so a gesture that cannot be honoured here does
    /// not fire later over something nobody asked about.
    ///
    /// **And it is this window's to complete.** The landing that carries the
    /// document is asked for with
    /// [`SourceWindow`](koru_workspace_host::SearchTargetDisposition::SourceWindow), so
    /// a second window on the same workspace — which under the ordinary
    /// preference order would take it, because it already holds the document —
    /// is never offered it. That was Q44: the picker opened in the window
    /// nobody had right-clicked in, and the one that asked went on waiting.
    ///
    /// The deadline is the backstop for the case no announcement ever arrives
    /// (the shell could not resolve the document, and said so in a dialog): the
    /// request is dropped at the next arrival of *anything* rather than firing
    /// minutes later over a page somebody opened for their own reasons.
    fn finish_explore_gesture(&mut self, ws: &WorkspaceDoc) -> bool {
        // **Ahead of the early return, because they are not explore
        // gestures.** *View in Tasks* from a document and the latched Tasks
        // reveal used to be drained below the check for a pending rename or
        // attribute picker — so they ran only while one of those happened to
        // be waiting, and a chip's *Go to task* pressed on its own did nothing
        // at all (finding 32).
        let mut acted = self.drain_task_view_request(ws);
        acted |= self.finish_task_reveal();
        if self.pending_document_rename.is_none() && self.pending_document_attrs.is_none() {
            return acted;
        }
        let now = Instant::now();
        let active = self.active_document;
        let root = koru_workspace::document_root(ws);
        // A Welcome, Trash or manager tab has no root node to rename or to hang
        // an attribute on, and `root()` answers `None` for all three.
        let landed = root.is_some() && self.tabs().active_tab().view.root() == root;
        let mut acted = false;
        if let Some((document, until)) = self.pending_document_rename {
            let arrived = active == Some(document);
            if arrived || now >= until {
                self.pending_document_rename = None;
                if arrived && landed {
                    self.explore.clear_focus();
                    acted |= self.tabs_mut().active_view().start_rename(ws);
                }
            }
        }
        if let Some((document, kind, until)) = self.pending_document_attrs {
            let arrived = active == Some(document);
            if arrived || now >= until {
                self.pending_document_attrs = None;
                if arrived && landed {
                    self.explore.clear_focus();
                    if let TabView::Leaf(leaf) = self.active_view() {
                        acted |= leaf.open_document_attr_picker(ws, kind.picker());
                    }
                }
            }
        }
        acted
    }

    /// When an explore-row gesture stops waiting for its document.
    ///
    /// The same bound a deferred search target gets, for the same reason: long
    /// enough for a workspace switch and a document open over a socket, short
    /// enough that nobody connects it to something they did next.
    fn gesture_deadline() -> Instant {
        Instant::now() + DEFERRED_TARGET_WAIT
    }

    /// Ask for a title before creating a document. Used both for a cold taskbar
    /// launch and for an activation handed over by a second short-lived exe.
    ///
    /// **A document prompt even with no workspace open.** This used to ask
    /// for a workspace's name instead, and committing it made only the
    /// workspace — the document asked for never appeared. The shell now makes
    /// a default workspace for a document that has nowhere to go
    /// (`ensure_live_workspace` in the host), so the prompt asks for what was
    /// asked for.
    pub fn prompt_new_document(&mut self) {
        self.menu = None;
        if self.new_document.is_none() {
            // A cancelled *New workspace in…* prompt leaves its owner behind.
            self.new_workspace_owner = None;
            self.new_document = Some(NewDocument::new(&mut self.engine));
        }
    }

    /// A sidebar row's `+`: make a draft that becomes the row's last child on
    /// promote, exactly as *New document* makes a plain draft. No name prompt
    /// — the name is typed in the draft's own title, and Escape cancels the
    /// whole thing.
    fn prompt_new_child_document(&mut self, parent: NodeId) -> bool {
        self.menu = None;
        // The `+` was pressed in the sidebar, which took the keyboard for the
        // tree (or the quick filter). The new draft is what you want to type
        // into, so give the keyboard to it.
        self.explore.clear_focus();
        // Unfold the row first, so the child shows where it lands.
        self.explore.expand(parent);
        let parent_id = koru_core::DocumentId::from_uuid(parent.as_uuid());
        self.record_jump();
        self.tabs_mut()
            .push(Tab::child_draft(Some(parent), parent_id).unwrap_or_else(Tab::welcome));
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        true
    }

    /// Ask for the workspace's name before creating any durable catalog row.
    /// The prompt is the same `NamePrompt` used for documents, so caret,
    /// selection, paste, undo, and platform editing keys do not fork here.
    fn prompt_new_workspace(&mut self) -> bool {
        self.menu = None;
        if self.new_document.is_none() {
            self.new_workspace_owner = None;
            self.new_document = Some(NewDocument::workspace(&mut self.engine));
        }
        true
    }

    /// The same prompt, for a workspace in another Profile. The window
    /// switches to that Profile once the workspace exists.
    fn prompt_new_workspace_in(&mut self, profile: ProfileId) -> bool {
        self.menu = None;
        if self.new_document.is_none() {
            self.new_workspace_owner = Some(profile);
            self.new_document = Some(NewDocument::workspace(&mut self.engine));
        }
        true
    }

    /// The Agents tree's `+`: ask for a name before creating a project. The
    /// same modal the taskbar's *New document* opens — one panel recipe, one
    /// routing layer — with the commit sent as the typed create verb.
    fn prompt_new_agent_project(&mut self) {
        self.menu = None;
        if self.new_document.is_none() {
            self.new_document = Some(NewDocument::new_agent_project(&mut self.engine));
        }
    }

    /// Whether a reference on a page's lane is a file, from the current
    /// listing or the metadata resolved for another workspace.
    pub(super) fn linked_is_file(&self, id: koru_core::DocumentId) -> bool {
        self.entries
            .as_ref()
            .and_then(|entries| entries.iter().find(|entry| entry.id == id))
            .map(|entry| entry.kind == koru_core::explore::KIND_FILE)
            .or_else(|| self.entity_file_kinds.get(&id).copied())
            .unwrap_or(true)
    }

    /// Note state only for files owned by the displayed workspace. Missing
    /// ownership never grants the attachment menu permission to mutate.
    pub(super) fn local_attachment_note(&self, id: koru_core::DocumentId) -> Option<bool> {
        self.entries
            .as_ref()?
            .iter()
            .find(|entry| entry.id == id && entry.kind == koru_core::explore::KIND_FILE)
            .map(|entry| entry.note.is_some())
    }

    /// A page's attachments as the lane shows them, including linked entries
    /// from other workspaces once their metadata has arrived.
    fn attachment_faces(
        &self,
        files: &[koru_core::DocumentId],
    ) -> Vec<crate::tasks_view::LaneItem> {
        files
            .iter()
            .map(|file| {
                let name = self
                    .entries
                    .as_ref()
                    .and_then(|entries| entries.iter().find(|entry| entry.id == *file))
                    .map(|entry| entry.title.clone())
                    .filter(|title| !title.is_empty())
                    .or_else(|| self.entity_titles.get(&file.to_storage()).cloned())
                    .unwrap_or_else(|| "File".to_owned());
                crate::tasks_view::LaneItem {
                    id: *file,
                    name,
                    is_file: self.linked_is_file(*file),
                }
            })
            .collect()
    }

    /// A Tasks tab is asking the shell to activate its note: remembered
    /// until the shell announces it, so the announcement opens no tab.
    /// Bounded — a shell that never answers (the open failed) must not
    /// leave the list growing — and never two of one document.
    fn note_tasks_activation(&mut self, doc: koru_core::DocumentId) {
        if !self.tasks_activation.contains(&doc) {
            self.tasks_activation.push(doc);
        }
        const OUTSTANDING: usize = 8;
        if self.tasks_activation.len() > OUTSTANDING {
            self.tasks_activation.remove(0);
        }
    }

    /// Whether `document` is a note above a Tasks page, as far as the shell
    /// has told this window.
    fn is_page_document(&self, document: koru_core::DocumentId) -> bool {
        matches!(self.page_of.get(&document), Some(Some(_)))
    }

    /// Ask for a note's new name, seeded with its resolved title (plan §6.6:
    /// a direct rename is the page's override, never root text).
    fn prompt_rename_page(&mut self, document: koru_core::DocumentId) -> bool {
        let name = self
            .entries
            .as_ref()
            .and_then(|entries| entries.iter().find(|e| e.id == document))
            .map(|entry| entry.title.clone())
            .unwrap_or_default();
        self.menu = None;
        if self.new_document.is_some() {
            return false;
        }
        self.new_document = Some(NewDocument::rename_page(&mut self.engine, document, &name));
        true
    }

    fn prompt_rename_agent_project(&mut self, id: koru_session_protocol::ProjectId) -> bool {
        let name = self
            .explore
            .agent_project_name(id)
            .unwrap_or_default()
            .to_owned();
        self.menu = None;
        if self.new_document.is_some() {
            return false;
        }
        self.new_document = Some(NewDocument::rename_agent_project(
            &mut self.engine,
            id,
            &name,
        ));
        true
    }

    /// Delete a project, behind Koru Terminal's own confirmation: the record
    /// and its folder setting go, nothing on disk does (ADR-264). The verb is
    /// sent by `settle_confirm` on a yes, so cancel costs nothing.
    fn confirm_delete_agent_project(&mut self, id: koru_session_protocol::ProjectId) -> bool {
        let lang = crate::format::lang();
        self.menu = None;
        self.confirm = Some((
            koru_ui::Confirm::new(
                koru_i18n::t(lang, koru_i18n::Key::TerminalDeleteProjectTitle),
                koru_i18n::t(lang, koru_i18n::Key::TerminalDeleteProjectBody),
                koru_i18n::t(lang, koru_i18n::Key::TerminalDeleteProject),
            ),
            crate::mainview::trash::ConfirmSubject::DeleteAgentProject(id),
        ));
        true
    }

    /// The `+` menu's *Agents* flyout on its own, at the pointer — what
    /// Welcome's *Run an agent in a terminal* opens. The same rows, off the
    /// same probe — the installed agents, then *Manage…* — and a pick opens
    /// the same session tab as it does from `+`. Nothing opens when this
    /// build shows no agents.
    fn open_agents_menu(&mut self) -> bool {
        self.profile_probe.refresh(self.agent.wake_proxy());
        self.snapshot_plus_menu();
        let items = context_menu::shown(context_menu::agent_plus_items());
        if items.is_empty() {
            return false;
        }
        let mut menu = ContextMenu::new(&mut self.engine, MenuSubject::NewTab, self.pointer, items);
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        self.menu = Some(menu);
        true
    }

    /// A right-click in the Agents tree, as the pane reported it: a project
    /// row's menu, or the launch-only menu for the bucket and empty space.
    /// The probe refresh is the `+` menu's own, so the profile rows dim off
    /// the same answer wherever they are opened from.
    fn open_agent_tree_menu(
        &mut self,
        project: Option<koru_session_protocol::ProjectId>,
        at: (f32, f32),
    ) -> bool {
        self.profile_probe.refresh(self.agent.wake_proxy());
        self.snapshot_plus_menu();
        let mut menu = ContextMenu::new(
            &mut self.engine,
            MenuSubject::AgentTree { project },
            at,
            context_menu::agent_tree_items(project.is_some()),
        );
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        self.menu = Some(menu);
        true
    }

    fn confirm_delete_schedules(&mut self, schedules: Vec<koru_delegate_core::ScheduleId>) -> bool {
        if schedules.is_empty() {
            return false;
        }
        if schedules.iter().any(|schedule| {
            self.schedule_index
                .subject(*schedule)
                .is_none_or(|subject| Some(subject.owner) != self.this_device)
        }) {
            return false;
        }
        let lang = crate::format::lang();
        let many = schedules.len() > 1;
        self.menu = None;
        self.confirm = Some((
            koru_ui::Confirm::localized(
                koru_i18n::t(
                    lang,
                    if many {
                        koru_i18n::Key::ScheduleDeleteManyTitle
                    } else {
                        koru_i18n::Key::ScheduleDeleteTitle
                    },
                ),
                koru_i18n::t(
                    lang,
                    if many {
                        koru_i18n::Key::ScheduleDeleteManyBody
                    } else {
                        koru_i18n::Key::ScheduleDeleteBody
                    },
                ),
                koru_i18n::t(lang, koru_i18n::Key::ScheduleDelete),
                koru_i18n::t(lang, koru_i18n::Key::DelegateCancel),
            ),
            crate::mainview::trash::ConfirmSubject::RetireSchedules(schedules),
        ));
        true
    }

    /// The running session whose row in an open *Active* flyout is under the
    /// pointer, if any.
    pub(super) fn running_session_under(
        &self,
        x: f32,
        y: f32,
    ) -> Option<koru_session_protocol::SessionId> {
        [self.nested.as_ref(), self.submenu.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|(_, menu)| {
                let row = menu.item_at(self.viewport, x, y)?;
                match menu.items().get(row)? {
                    MenuAction::OpenRunningSession(session) => Some(*session),
                    _ => None,
                }
            })
    }

    /// A right-click on a session row, as the pane reported it: Koru Terminal's
    /// session menu (Q-E7 P8). The project names for the *Move to project ▸*
    /// flyout and the *Terminate* refusal are snapshotted first — the two rows
    /// whose text is device state rather than a constant, reached by `label()`
    /// and `disabled_reason()` the way those already reach `format::lang()`.
    fn open_session_menu(
        &mut self,
        session: koru_session_protocol::SessionId,
        at: (f32, f32),
    ) -> bool {
        context_menu::set_session_project_names(self.explore.agent_menu_projects());
        context_menu::set_session_terminate_refusal(self.session_terminate_refusal(session));
        let mut menu = ContextMenu::new(
            &mut self.engine,
            MenuSubject::AgentSession { session },
            at,
            context_menu::session_items(),
        );
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        self.menu = Some(menu);
        true
    }

    /// **A run row's menu**: one row, and it deletes the runs the column has
    /// chosen — the right-clicked one, or the whole multi-selection when the
    /// click landed inside it (ADR-379).
    ///
    /// Why it may be refused is snapshotted first, the same way the session
    /// menu's *Terminate* refusal is and for the same reason — a run that is
    /// still working cannot be put away reversibly, and the row says so
    /// rather than disappearing or failing after the fact. Over a set the
    /// row is dimmed only when **every** one of them is working: one that is
    /// would otherwise take the verb away from the others, and the dialog is
    /// where a partial gesture says what it is leaving behind.
    fn open_run_menu(&mut self, runs: Vec<koru_delegate_core::RunId>, at: (f32, f32)) -> bool {
        let count = runs.len();
        let all_working = self.runs_still_working(&runs).len() == count;
        context_menu::set_run_delete_refusal(all_working.then(|| {
            koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::RunTrashRunningRefusal,
            )
        }));
        context_menu::set_run_delete_count(count);
        let mut menu = ContextMenu::new(
            &mut self.engine,
            MenuSubject::AgentRuns { runs },
            at,
            context_menu::agent_run_items(),
        );
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        self.menu = Some(menu);
        true
    }

    fn open_schedule_menu(
        &mut self,
        schedules: Vec<koru_delegate_core::ScheduleId>,
        at: (f32, f32),
    ) -> bool {
        if schedules.is_empty() {
            return false;
        }
        let subjects = schedules
            .iter()
            .filter_map(|schedule| self.schedule_index.subject(*schedule))
            .collect::<Vec<_>>();
        if subjects.len() != schedules.len() {
            return false;
        }
        let refusal_subject = subjects
            .iter()
            .find(|subject| Some(subject.owner) != self.this_device);
        let refusal = refusal_subject.map(|subject| {
            let owner = self
                .device_names
                .get(&subject.owner)
                .map(String::as_str)
                .unwrap_or_else(|| {
                    koru_i18n::t(
                        crate::format::lang(),
                        koru_i18n::Key::ScheduleNavigatorOtherDevice,
                    )
                });
            koru_i18n::fill(
                koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::ScheduleManageOnDevice,
                ),
                &[owner],
            )
        });
        context_menu::set_schedule_manage_refusal(refusal);
        let states = subjects
            .iter()
            .map(|subject| subject.state.clone())
            .collect::<Vec<_>>();
        let mut menu = ContextMenu::new(
            &mut self.engine,
            MenuSubject::AgentSchedules { schedules },
            at,
            context_menu::agent_schedule_items(&states),
        );
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        self.menu = Some(menu);
        true
    }

    /// Route one key through the modal, creating and opening the document only
    /// after a non-empty name is committed.
    /// The tab in front and `active_document` must name the same document —
    /// Ctrl+S snapshots what is showing, and the two disagree while a draft or
    /// the What's New tab (both leaves over a private in-memory workspace, both
    /// with `Tab::document == None`) sits in front of a strip whose
    /// `active_document` still names the last real document opened. Its own
    /// function so the two halves cannot drift apart from the prose that
    /// justifies them; the modal's scrim is what guarantees the tab in front
    /// cannot change between the press and the probe's answer.
    fn snapshot_target_agrees(&self) -> bool {
        let showing = self.tabs().active_tab().document;
        showing.is_some() && showing == self.active_document
    }

    /// The document History and Ctrl+S are both about, in the store's ids.
    ///
    /// One function because two callers must not disagree about it: the
    /// maintenance pass hands it to the panel as the target, and Ctrl+S hands
    /// it to the panel as the document its question is about.
    fn history_target(
        &self,
    ) -> Option<(
        koru_store_core::ids::WorkspaceId,
        koru_store_core::ids::DocumentId,
    )> {
        if !self.snapshot_target_agrees() {
            return None;
        }
        self.current_workspace()
            .zip(self.active_document)
            .map(|(workspace, document)| {
                (
                    koru_store_core::ids::WorkspaceId::from_uuid(workspace.as_uuid()),
                    koru_store_core::ids::DocumentId::from_uuid(document.as_uuid()),
                )
            })
    }

    /// Step the context column to its next section, opening the column first
    /// if it is shut.
    ///
    /// **The column's only keyboard door.** Its tabs are icons in a row with
    /// no focus ring and no traversal, so without this the Cloud tab — and
    /// Tasks, and Reminders — could be reached only with a pointer.
    pub(super) fn next_context_section(&mut self) -> bool {
        self.sync_bot_context();
        let visible = self.context_sections();
        if visible.is_empty() {
            return false;
        }
        if !self.context.is_open() {
            // A section asked for by name is one you meant to see; opening on
            // the way there is what `ShowNavigator` already does for the
            // explore column.
            self.toggle_context();
            if self.bot_context_stands() {
                self.focus_bot_context();
            }
            return true;
        }
        let current = self.context_view.section();
        let at = visible
            .iter()
            .position(|section| *section == current)
            .unwrap_or(0);
        let next = visible[(at + 1) % visible.len()];
        self.context_view.select(next);
        if self.bot_context_stands() {
            self.focus_bot_context();
        }
        true
    }

    /// Put the Cloud tab's facts on the clipboard, and say so under them.
    ///
    /// Reachable from the button and from the keyboard, through this one
    /// function — an action that means two things depending on how it was
    /// asked for is how the two drift apart.
    pub(super) fn copy_cloud_details(&mut self) -> bool {
        if !self.context_view.has_cloud_details() {
            return false;
        }
        koru_editor::clipboard::put_system_text(&self.context_view.cloud_details());
        if self.cloud_sync.acknowledge_copy() {
            self.push_cloud_lines();
        }
        true
    }

    /// Put one or more canonical `koru://doc/<id>` URLs on the system
    /// clipboard (one per line) and confirm with a brief toast.
    fn copy_document_urls(&mut self, documents: &[koru_core::DocumentId]) -> bool {
        if documents.is_empty() {
            return false;
        }
        let text = documents
            .iter()
            .map(|id| koru_link::document_link(id.as_uuid(), None))
            .collect::<Vec<_>>()
            .join("\n");
        #[cfg(test)]
        {
            self.last_copied_url = Some(text);
        }
        #[cfg(not(test))]
        {
            if !koru_editor::clipboard::put_system_text(&text) {
                return false;
            }
        }
        let notice = if documents.len() == 1 {
            "URL copied".to_owned()
        } else {
            format!("{} URLs copied", documents.len())
        };
        self.show_notice(notice)
    }

    /// Hand the Cloud section's lines to chrome. **One place**, because three
    /// call sites that each listed the things to push is three places for a
    /// new one to be forgotten.
    fn push_cloud_lines(&mut self) -> bool {
        self.context_view.set_cloud(
            self.cloud_sync.section_label(),
            self.cloud_sync.lines(),
            self.cloud_sync.note(),
            self.cloud_sync.copy_label(),
        )
    }

    /// What the Cloud tab needs from the rest of the window: what the linked
    /// devices are called, which images are not here, **which file is
    /// selected** (D259 §4), and the open Profile's Cloud connection. All four
    /// are already known somewhere else; none of them is a second request.
    fn cloud_context(&self, visible: bool) -> cloud_sync::CloudContext {
        cloud_sync::CloudContext {
            devices: self.agent.linked_device_names(),
            missing_images: self.cloud_images.0,
            missing_image_devices: self.cloud_images.1.clone(),
            // **Only while the section is on screen.** A node read per
            // maintenance tick for a pane nobody is looking at is exactly the
            // kind of standing cost every performance rule here exists to
            // refuse — and a hidden section makes no request either way.
            file: visible.then(|| self.selected_file()).flatten(),
            connection: self.current_profile_id().map(|profile| {
                cloud_sync::Connection::of(&self.account_state, &profile.to_string(), false)
            }),
        }
    }

    /// **The file a person has clicked**, from the row they clicked (D259 §4).
    ///
    /// **No document read at all.** Everything here is already on the explore
    /// row — its label, its id and the media type the manifest recorded — and
    /// everything about the *bytes* is the Store's to answer on the poll that
    /// was already going. Resolving the file's blob address here would mean
    /// fetching and decoding its snapshot per click, on the thread that has
    /// to stay ready, which is the exact shape `PRINCIPLES.md` refuses.
    fn selected_file(&self) -> Option<cloud_sync::SelectedFile> {
        let row = self.explore.selected_file()?;
        Some(cloud_sync::SelectedFile {
            name: row.label.clone(),
            document: koru_store_core::ids::DocumentId::from_uuid(row.node.as_uuid()),
            mime: row.mime.clone().unwrap_or_default(),
        })
    }

    /// Ctrl+S. Opens the snapshot prompt over the document showing — in Save
    /// mode immediately, while the history worker probes whether anything
    /// changed since the newest version; an unchanged answer morphs the open
    /// prompt into a rename (see [`snapshot_prompt`]). A tab that is not a
    /// document has no history to snapshot, and the chord does nothing.
    fn prompt_save_snapshot(&mut self) -> bool {
        // `TabView::Leaf` is *not* the gate. A draft and the What's New tab are
        // both leaves over a private in-memory workspace, and `Tab::document`
        // is `None` for both — while `active_document` keeps naming the last
        // real document opened. Requiring the two to agree is what stops a
        // snapshot being taken against a document other than the one showing.
        if self.current_workspace().is_none()
            || !self.snapshot_target_agrees()
            || self.snapshot_prompt.is_some()
        {
            return false;
        }
        self.menu = None;
        self.snapshot_prompt = Some(SnapshotPrompt::new(&mut self.engine));
        self.document_history.probe();
        true
    }

    fn snapshot_key(&mut self, key: &Key, text: Option<&str>, mods: ModifiersState) -> bool {
        let Some(dialog) = self.snapshot_prompt.as_mut() else {
            return false;
        };
        match dialog.key(&mut self.engine, key, text, mods) {
            SnapshotAction::Keep => true,
            SnapshotAction::Cancel => {
                self.snapshot_prompt = None;
                true
            }
            SnapshotAction::Save(label) => {
                let label = Some(label.trim().to_string()).filter(|l| !l.is_empty());
                self.document_history.save_with_label(label);
                self.snapshot_prompt = None;
                true
            }
            SnapshotAction::Rename { entry, label } => {
                let label = Some(label.trim().to_string()).filter(|l| !l.is_empty());
                self.document_history.relabel(entry, label);
                self.snapshot_prompt = None;
                true
            }
        }
    }

    fn new_document_key(
        &mut self,
        // Kept in the signature: the other arms still edit the open document,
        // and only `Create` moved to the shell.
        _ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        let Some(dialog) = self.new_document.as_mut() else {
            return false;
        };
        let purpose = dialog.purpose();
        let action = dialog.key(&mut self.engine, key, text, mods);
        match action {
            NewDocumentAction::Keep => true,
            NewDocumentAction::Cancel => {
                self.new_document = None;
                true
            }
            // The Agents tree's asks: the committed name becomes a typed
            // backend verb, and the tree reflects the `ProjectsChanged` that
            // answers — no local project row is written (ADR-264).
            NewDocumentAction::CreateDocument(name)
                if purpose == PromptPurpose::NewAgentProject =>
            {
                self.new_document = None;
                // The id is minted here, which is what makes `CreateProject`
                // replay-safe: the same id with the same content is the same
                // project, not a second one. The scope is the window's own
                // `(profile, workspace)` — Koru Terminal's creation rule — so
                // the new project appears in the tree that asked for it.
                let scope = self.explore.agent_creation_scope();
                if let Some(sender) = self.session_verbs() {
                    sender.create_project(
                        koru_session_protocol::ProjectId::mint(),
                        name.trim().to_owned(),
                        scope,
                    );
                }
                true
            }
            NewDocumentAction::CreateDocument(name)
                if matches!(purpose, PromptPurpose::RenameAgentProject(_)) =>
            {
                self.new_document = None;
                if let (PromptPurpose::RenameAgentProject(id), Some(sender)) =
                    (purpose, self.session_verbs())
                {
                    sender.rename_project(id, name.trim().to_owned());
                }
                true
            }
            NewDocumentAction::CreateDocument(name)
                if matches!(purpose, PromptPurpose::RenamePage(_)) =>
            {
                self.new_document = None;
                if let PromptPurpose::RenamePage(document) = purpose {
                    self.ask_pane(PaneRequest::RenameDocument {
                        document,
                        title: name.trim().to_owned(),
                    });
                }
                true
            }
            NewDocumentAction::CreateDocument(title) => {
                // **A document belongs to the workspace, not to the document in
                // hand.** `create_document_after` inserts a node into the
                // `WorkspaceDoc` this view holds — which is the *active
                // document* now, so a new page would land inside whatever is
                // open and look right in the sidebar until the next reopen.
                //
                // The shell owns the `Workspace` and the connection to the
                // store, so it is asked. `App::new` refuses to start without a
                // store, so there is no folder branch left to take here.
                self.new_document = None;
                self.ask_pane(koru_workspace_host::PaneRequest::CreateDocument(title));
                if self.account_state.cloud_note_limit_paused {
                    self.show_cloud_note_limit_notice();
                }
                return true;
            }
            NewDocumentAction::CreateWorkspace(name) => {
                self.new_document = None;
                match self.new_workspace_owner.take() {
                    Some(owner) => self.ask_pane(koru_workspace_host::PaneRequest::NewWorkspaceIn(
                        owner, name,
                    )),
                    None => self.ask_pane(koru_workspace_host::PaneRequest::NewWorkspace(name)),
                }
            }
        }
    }

    /// Adopt the exact document initialized from this private draft, after the
    /// synchronous source-qualified creation. Its content was planted before
    /// first publication; this callback never replaces a published seed.
    /// Keep the private source on every refusal or read error.
    fn flush_promoted_draft(
        &mut self,
        ws: &mut WorkspaceDoc,
        origin: DraftOrigin,
        document: koru_core::DocumentId,
    ) -> Result<bool, koru_core::StoreError> {
        let tab_id = origin.tab;
        if !ws.compatibility().writable()
            || ws.stamped_document_id() != Some(document)
            || origin.scope != self.draft_scope()
            || origin
                .scope
                .is_some_and(|(_, scope)| ws.id() != Some(scope))
        {
            return Ok(false);
        }
        let roots = ws.children(koru_core::schema::Parent::Root)?;
        if roots.len() != 1 || ws.kind_of(roots[0]) != Some(koru_core::Kind::Document) {
            return Ok(false);
        }
        let root = roots[0];
        let Some(tab) = self
            .panes
            .iter_groups()
            .flat_map(|(_, g)| g.iter_tabs())
            .find(|tab| tab.id == tab_id)
        else {
            return Ok(false);
        };
        let (Some(_), TabView::Leaf(old_leaf)) = (&tab.draft, &tab.view) else {
            return Ok(false);
        };
        if old_leaf.body().composition().is_some() {
            return Ok(false);
        }
        let caret = old_leaf.caret_spot();

        let home = self.current_workspace();
        let name = koru_workspace::name_of(ws, root);
        let mut leaf = Leaf::document(ws, root);
        leaf.view_mut().active = false;
        leaf.set_entity_titles(
            &self.entity_titles,
            &self.entity_trashed,
            &self.entity_live(),
        );
        leaf.set_schedule_pills(&self.schedule_pill_presentations());
        leaf.view_mut().active = true;
        // **Every row here is new**, over a different `LoroDoc` with different
        // ids, so nothing was reused and every caret is at 0. Putting the one
        // the person actually had back is the whole of the fix for `rstFi`.
        if let Some((row, at)) = caret {
            leaf.place_caret_at(row, at);
        }
        let tab = self
            .panes
            .iter_groups_mut()
            .flat_map(|(_, g)| g.iter_tabs_mut())
            .find(|tab| tab.id == tab_id)
            .expect("the draft was just read");
        tab.view = TabView::Leaf(leaf);
        // It is over a real document now, and the tab has to know which — that
        // is what makes selecting it open the right one and what stops the next
        // click on it in Explore opening a second tab.
        tab.document = Some(document);
        tab.home = home;
        tab.set_name(&name);
        tab.draft = None;
        tab.invalidate_size();
        self.finish_draft_file_paste();
        self.mark_tab_widths_stale();
        self.explore_stale = true;
        self.ensure_tab_visible(self.tabs().active());
        Ok(true)
    }

    /// **Ask the shell, and stay a draft until it answers.**
    ///
    /// A document belongs to the workspace and creating one is a round trip, so
    /// promotion cannot complete inside the keystroke that triggers it. The
    /// draft keeps taking keys meanwhile — it is a real editable document, just
    /// a private one. The queued intent is dispatched only after preedit ends;
    /// that synchronous dispatch reads its latest authored subtree, creates
    /// the real document and adopts it with the same caret before another
    /// input event can run. The swap is [`flush_promoted_draft`](Self::flush_promoted_draft).
    ///
    /// Returning `false` is not a failure: it says *this keystroke was not
    /// consumed by promotion*, and the draft handles it as usual.
    ///
    /// **`create_document`, never `document`.** The latter is find-or-create by
    /// title, which is right for a `/document` pill — a pill is a reference, so
    /// one name must mean one node — and catastrophic here: a second blank page
    /// would resolve to the *first* `Untitled`, show its contents, and take the
    /// keystroke that was meant for a new one. Two documents may share a name;
    /// identity is the uuid.
    ///
    /// The title is asked for **empty** — the row shows its "Title" placeholder
    /// and the display fallbacks read *Untitled* — so a name is something
    /// somebody wrote, never something they had to select and delete first.
    ///
    /// This used to insert a node into `ws` and swap the leaf here, which
    /// store-backed is the *active document*: the new page landed inside
    /// whatever was open, never reached the manifest, and disappeared from
    /// Explore the moment anything re-read it. That branch sat below an
    /// unconditional `return` for a while; it is deleted rather than kept,
    /// because dead code that still compiles is the kind that gets revived.
    fn promote_draft(&mut self) -> bool {
        if self.tabs().active_tab().draft.is_none() {
            return false;
        }
        let scope = self.draft_scope();
        let tab = self.tabs_mut().active_mut();
        let draft = tab.draft.as_mut().unwrap();
        if !draft.authored {
            draft.origin_scope = scope;
        }
        draft.authored = true;
        let origin = DraftOrigin {
            tab: tab.id,
            scope: draft.origin_scope,
        };
        let panes = &self.panes;
        self.queued_drafts.retain(|pending| {
            panes
                .iter_groups()
                .flat_map(|(_, group)| group.iter_tabs())
                .any(|tab| tab.id == pending.tab && tab.draft.is_some())
        });
        if self
            .promoting
            .is_none_or(|pending| pending.tab != origin.tab)
            && !self
                .queued_drafts
                .iter()
                .any(|pending| pending.tab == origin.tab)
        {
            self.queued_drafts.push_back(origin);
        }
        false
    }

    fn draft_scope(&self) -> Option<(ProfileId, WorkspaceId)> {
        self.pane_context
            .as_ref()
            .and_then(|(_, profile, _, workspace)| workspace.map(|workspace| (*profile, workspace)))
    }

    /// Explicit teardown cancels provisional text, then lets the ordinary
    /// creation dispatch secure authored edits before the user retries.
    fn guard_private_drafts(&mut self, selected: Option<&[u64]>) -> bool {
        let mut waiting = Vec::new();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.iter_tabs_mut() {
                if selected.is_some_and(|ids| !ids.contains(&tab.id)) {
                    continue;
                }
                let Some(draft) = tab.draft.as_mut() else {
                    continue;
                };
                if let TabView::Leaf(leaf) = &mut tab.view {
                    leaf.native_ime_cancel(&mut draft.workspace.ws);
                    koru_editor::dictation::cancel(leaf.body_mut(), &mut draft.workspace.ws);
                }
                if draft.authored {
                    waiting.push(DraftOrigin {
                        tab: tab.id,
                        scope: draft.origin_scope,
                    });
                }
            }
        }
        if waiting.is_empty() {
            return false;
        }
        for origin in waiting {
            if self
                .promoting
                .is_none_or(|pending| pending.tab != origin.tab)
                && !self
                    .queued_drafts
                    .iter()
                    .any(|pending| pending.tab == origin.tab)
            {
                self.queued_drafts.push_back(origin);
            }
        }
        self.show_notice(
            koru_i18n::t(
                crate::format::lang(),
                koru_i18n::Key::DocumentReplacementPending,
            )
            .into(),
        );
        true
    }

    fn draft_close_veto(&mut self, selected: impl Fn(usize) -> bool) -> bool {
        let ids: Vec<_> = self
            .tabs()
            .iter()
            .enumerate()
            .filter_map(|(index, tab)| selected(index).then_some(tab.id))
            .collect();
        self.mini_app_save_close_veto(Some(&ids)) || self.guard_private_drafts(Some(&ids))
    }

    /// Push the active document onto the recents, most recent first and without
    /// duplicates.
    ///
    /// Called at the one place the shell tells the container *which* document is
    /// now active — the store id, not a workspace node, so the recents survive a
    /// workspace switch and resolve through the store listing.
    fn remember(&mut self) {
        let Some(document) = self.active_document else {
            // A workspace with no manifest has no document id to record; the
            // harness that stands in for the store is exactly that case.
            return;
        };
        self.recents.retain(|&id| id != document);
        self.recents.insert(0, document);
        self.recents.truncate(koru_workspace_host::MAX_RECENTS);
        self.recents_stale = true;
    }

    /// Stamp the tab in front as used now.
    pub(super) fn mark_tab_used(&mut self) {
        self.use_clock += 1;
        let id = self.tabs().active_tab().id;
        self.tab_used.insert(id, self.use_clock);
        // Closed tabs leave their stamps behind; drop them once they
        // outnumber anything a window holds.
        if self.tab_used.len() > 512 {
            let open: std::collections::HashSet<u64> = self
                .panes
                .iter_groups()
                .flat_map(|(_, group)| group.tabs().iter().map(|tab| tab.id))
                .collect();
            self.tab_used.retain(|id, _| open.contains(id));
        }
    }

    /// Go to the tab the quick switch is on, and put the list away.
    fn finish_quick_switch(&mut self) -> bool {
        let Some(switch) = self.quick_switch.take() else {
            return false;
        };
        // By identity: a tab closed while the list stood is simply not there.
        // With no search there is always a highlighted tab to go to.
        let Some((group, chosen)) = switch.chosen() else {
            return true;
        };
        let found = self
            .panes
            .iter_groups()
            .find(|(path, _)| *path == group)
            .and_then(|(_, tabs)| tabs.tabs().position(|tab| tab.id == chosen));
        if let Some(i) = found {
            // The tab may be in another split: the keyboard goes there too.
            self.panes.set_focus(group);
            self.select(i);
            self.ensure_tab_visible(self.tabs().active());
            self.size_visible_groups();
            self.wake_workspaces_tab();
        }
        true
    }

    /// Every split's tabs: the focused split first, each in the order its
    /// tabs last showed. That is the order among tabs nobody has used. Most
    /// recent first; the sort is stable, so tabs never used keep the order.
    /// The tab in front leads whatever its stamp: the list starts from where
    /// you are.
    fn quick_switch_entries(&self) -> Vec<quick_switch::Entry> {
        let focused = self.panes.focused_path().clone();
        let current = self.tabs().active_tab().id;
        let mut groups: Vec<_> = self.panes.iter_groups().collect();
        groups.sort_by_key(|(path, _)| *path != focused);
        let mut entries: Vec<(u64, quick_switch::Entry)> = Vec::new();
        for (path, group) in groups {
            for i in group.tabs().by_recency() {
                let Some(tab) = group.tabs().get(i) else {
                    continue;
                };
                entries.push((
                    self.tab_used.get(&tab.id).copied().unwrap_or(0),
                    quick_switch::Entry {
                        tab: tab.id,
                        group: path.clone(),
                        label: tab.label.clone(),
                        glyph: tab.view.icon().unwrap_or(koru_draw::icons::DOCUMENT),
                        emoji: tab.icon.clone(),
                        face: tab.view.face().map(|(face, name)| (face, name.to_owned())),
                        current: tab.id == current,
                        status: tab.view.status_mark(),
                    },
                ));
            }
        }
        entries.sort_by(|a, b| b.1.current.cmp(&a.1.current).then(b.0.cmp(&a.0)));
        entries.into_iter().map(|(_, entry)| entry).collect()
    }

    /// Close the tab the list's `index` row is over — its ✕. The list is
    /// rebuilt afterwards, so it stays open (or closes, when that was the
    /// second-to-last tab).
    fn close_quick_switch_tab(&mut self, index: usize) {
        let Some((group, tab_id)) = self
            .quick_switch
            .as_ref()
            .and_then(|switch| switch.entry(index))
            .map(|entry| (entry.group.clone(), entry.tab))
        else {
            return;
        };
        let found = self
            .panes
            .iter_groups()
            .find(|(path, _)| *path == group)
            .and_then(|(_, tabs)| tabs.tabs().position(|candidate| candidate.id == tab_id));
        let Some(i) = found else {
            // The tab closed while the list stood: rebuild without it.
            self.rebuild_quick_switch();
            return;
        };
        self.panes.set_focus(group);
        self.close_requested(i);
        self.rebuild_quick_switch();
    }

    /// Stand the list back up from the tabs as they are now. The highlight
    /// lands on the tab used before this one; with fewer than two tabs open
    /// there is nothing to switch to and the list closes.
    fn rebuild_quick_switch(&mut self) {
        self.quick_switch = quick_switch::QuickSwitch::new(self.quick_switch_entries(), 1);
    }

    fn select(&mut self, i: usize) -> bool {
        if i != self.tabs().active()
            && let Some(surface) = self.bot_work_surface_mut()
        {
            surface.close_bot_work();
        }
        // Switching tabs is a jump like any other: Back after it should return
        // you to the tab you came from, which is what it does everywhere else
        // that has both tabs and a history.
        if i != self.tabs().active() {
            self.record_jump();
        }
        if !self.tabs_mut().select(i) {
            return false;
        }
        // The recorder's v1 set: a tab switch, kind only — which tab is
        // content, and content stays out.
        self.observe_recording_tab_switch();
        if let TabView::MiniApp(app) = &mut self.tabs_mut().active_mut().view {
            app.reactivate();
        }
        // **The window opens the document the tab is over — without moving
        // Explore.** ActivateDocument parks/opens the room in place; Navigate
        // would switch the active workspace whenever locate_document differed.
        if let Some(doc) = self.tabs().active_tab().edits()
            && !matches!(self.tabs().active_tab().view,TabView::MiniApp(_))
            && self.active_document != Some(doc)
            // A Tasks tab's ask already out is not made again: the shell
            // answers an ask for the document it has just activated with a
            // second announcement, which the first answer's consumed guard
            // would land as a document tab (acceptance round 2).
            && !self.tasks_activation.contains(&doc)
        {
            if matches!(self.tabs().active_tab().view, TabView::Tasks(_)) {
                self.note_tasks_activation(doc);
            }
            // Snapshot the tab being shown *before* catch_up can see the
            // stranger document. History's pending slot is a different waiter.
            if let Some(spot) = self.here_for_tab(i) {
                self.tab_pending = Some(spot);
            }
            let home = self.tabs().active_tab().home_workspace();
            crate::mainview::nav_debug::nav_debug!(
                "[koru:nav] tab-select to={} doc={} active={} needs_activate=true",
                self.tabs().active_tab().id,
                doc.to_storage(),
                self.active_document
                    .map(|id| id.to_storage())
                    .unwrap_or_default(),
            );
            self.ask_pane(koru_workspace_host::PaneRequest::ActivateDocument {
                document: doc,
                workspace: home,
            });
        }
        self.ensure_tab_visible(i);
        // The tab being shown may have been left stale by a resize or an adopt
        // it slept through, so it lays out now — once, on the way in.
        self.size_visible_groups();
        self.wake_workspaces_tab();
        self.sync_welcome_lists();
        true
    }

    /// Refresh the Manage tab's data exactly when it becomes visible.
    ///
    /// Tab selection has several entry points (pointer, keyboard cycling, and
    /// closing the tab in front of it). This hook avoids both hidden polling
    /// and stale data when a generic tab path brings Manage back: it asks
    /// for Cloud, and starts the Workspaces tick while Manage is in front.
    /// Every selection path already calls this, which is why it kept the
    /// hook rather than growing a second one.
    fn wake_workspaces_tab(&mut self) {
        if !matches!(self.tabs().active_tab().view, TabView::Settings(_)) {
            self.dismiss_settings_menus();
        }
        if let TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) =
            &mut self.tabs_mut().active_mut().view
        {
            view.refresh_cloud();
        }
        self.arm_workspaces_poll();
    }

    fn dismiss_settings_menus(&mut self) {
        self.each_tab_mut(|tab| {
            if let TabView::Settings(view) = &mut tab.view {
                view.dismiss_menu();
            }
            false
        });
    }

    /// Which documents the strip is showing, so a close can tell what it let go
    /// of. Duplicates included: what matters is what is left afterwards.
    fn shown_documents(&self) -> Vec<koru_core::DocumentId> {
        // Every group, and what each tab *edits*: a document shown in the
        // other pane, or above a Tasks page, is still open.
        self.panes
            .iter_groups()
            .flat_map(|(_, group)| group.iter_tabs())
            .flat_map(|tab| match &tab.view {
                TabView::MiniApp(app) => app.retained_documents().collect::<Vec<_>>(),
                _ => tab.edits().into_iter().collect(),
            })
            .collect()
    }

    /// Ask the shell to let go of every document no tab shows any more.
    ///
    /// **A tab is what keeps a document open**, and the workspace cannot see one
    /// close: an open document is a `LoroDoc`, a room and a socket thread, so a
    /// close that says nothing leaks all three for as long as the window is up.
    /// Paired with [`shown_documents`](Self::shown_documents) around every close,
    /// because a document may be in two tabs and the *last* one is what releases
    /// it.
    fn released(&mut self, before: Vec<koru_core::DocumentId>) {
        let retained = self.shown_documents();
        for id in before {
            if !retained.contains(&id) {
                self.ask_pane(koru_workspace_host::PaneRequest::CloseDocument(id));
            }
        }
    }

    fn close(&mut self, i: usize) -> bool {
        if self.draft_close_veto(|index| index == i) {
            return true;
        }
        if self.socials_close_veto(|index| index == i) {
            return true;
        }
        let before = self.shown_documents();
        if !self.tabs_mut().close(i) {
            return false;
        }
        self.released(before);
        self.flush_closed_tab_bursts();
        // Closing renumbers everything after `i`, and a slide is recorded
        // against an index — leave it and some *other* tab inherits the motion.
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        self.wake_workspaces_tab();
        true
    }

    /// Close tab `i` **because the user asked for this tab to go** — its ✕,
    /// `Ctrl+W`, or *Close* in its menu.
    ///
    /// **Closing the last one closes what contains it.** `TabSet` still refuses
    /// to be empty, and mints a welcome tab rather than leaving none; that is
    /// right for every other way a tab goes away — popping one out leaves the
    /// window you popped it from, and *Close All Tabs* means *start again*,
    /// which is why both keep going through [`close`](Self::close) directly. But
    /// ✕ on the only tab you have is the gesture every browser answers by going
    /// away — so the *pane* goes when the split has others, and only the last
    /// pane standing answers with the window close.
    fn close_requested(&mut self, i: usize) -> bool {
        if self.draft_close_veto(|index| index == i) {
            return true;
        }
        if self.tabs().get(i).is_some_and(|t| t.is_pinned()) {
            return false;
        }
        if self.socials_close_veto(|index| index == i) {
            return true;
        }
        self.remember_closed_tab(i);
        if self.tabs().pinned_count() == 0 && self.tabs().len() <= 1 {
            if self.panes.iter_groups().count() > 1 {
                // Take, not close: close floors at a welcome tab, and this pane
                // is meant to go away, not to start again.
                let before = self.shown_documents();
                if self.panes.focused_mut().take_tab(i).is_none() {
                    return false;
                }
                self.panes.collapse_empty_groups();
                self.released(before);
                self.flush_closed_tab_bursts();
                self.slides_mut().clear();
                self.mark_tab_widths_stale();
                self.relayout();
                self.wake_workspaces_tab();
                return true;
            }
            return self.ask_window(WindowRequest::Close);
        }
        self.close(i)
    }

    /// Whether tab `i` is a document that can be popped out into its own window.
    ///
    /// A popped-out tab becomes a document window, so only a real document tab
    /// qualifies: the welcome screen and the permanent workspace tab do not.
    /// Read off the tab's root rather than its kind so this stays a question
    /// about the tab, not about the document.
    fn is_poppable(&self, i: usize) -> bool {
        self.tabs()
            .get(i)
            .is_some_and(|t| t.draft.is_none() && t.view.pops_out())
    }

    /// Whether tab `i` travels between panes: torn off its strip, dropped into
    /// another group, or split out. Documents can also leave the window
    /// entirely (`is_poppable`); shell and agent tabs are views over live
    /// state, so they move and split but never pop out.
    /// Whether a carried tab has left its own strip: pulled down (or up) off
    /// it, or — when there is another group to go to — out past either end,
    /// which is where the next group's strip is when two groups sit side by
    /// side. With one group a sideways drag stays a reorder: there is nowhere
    /// out there to drop it.
    fn torn_off(&self, d: &panes::TabDrag) -> bool {
        if (d.y - d.origin_y).abs() >= panes::TEAR_OFF_PX {
            return true;
        }
        let strip = self.strip();
        let sideways = d.x < strip.x || d.x > strip.x + strip.w;
        sideways && self.panes.leaf_rects(self.content()).len() > 1
    }

    /// Whether tab `i` can be carried to another tab group, or split off
    /// into a new one.
    ///
    /// **Every tab.** Welcome, Settings, Home, Tasks and the other pages are
    /// tabs like a document's and belong wherever the person puts them.
    /// Leaving the *window* is a separate rule — only a document pops out
    /// ([`pane_drag_poppable`](Self::pane_drag_poppable)).
    fn is_pane_draggable(&self, i: usize) -> bool {
        self.tabs().get(i).is_some()
    }

    /// Whether the tab a cross-pane drag is carrying can pop out. Looked up in
    /// the source group, because the tab is still there until the drop lands.
    fn pane_drag_poppable(&self, drag: &panes::PaneDrag) -> bool {
        self.panes
            .group(&drag.source)
            .and_then(|g| g.iter_tabs().find(|t| t.id == drag.tab_id))
            .is_some_and(|t| t.draft.is_none() && t.view.pops_out())
    }

    /// Pop tab `i` out into its own window: close the tab here and ask the shell
    /// for a window over the same document. `false` if the tab cannot be popped.
    fn pin_tab(&mut self, i: usize) -> bool {
        let home = self
            .tabs()
            .get(i)
            .and_then(|t| t.home_workspace())
            .or_else(|| self.current_workspace());
        let Some(home) = home else {
            return false;
        };
        let show_title = self.preferences.pinned_show_title;
        if !self.tabs_mut().pin(i, home.as_uuid(), show_title) {
            return false;
        }
        inputdebug::write(format_args!(
            "[Koru][input] view pin-tab i={i} active={} pinned_count={}",
            self.tabs().active(),
            self.tabs().pinned_count(),
        ));
        self.recents_stale = true;
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        self.sync_welcome_lists();
        true
    }

    fn unpin_tab(&mut self, i: usize) -> bool {
        let before = self.shown_documents();
        let current = self.current_workspace();
        if !self.tabs_mut().unpin(i, current.map(|id| id.as_uuid())) {
            return false;
        }
        inputdebug::write(format_args!(
            "[Koru][input] view unpin-tab i={i} active={} pinned_count={}",
            self.tabs().active(),
            self.tabs().pinned_count(),
        ));
        self.recents_stale = true;
        self.released(before);
        self.flush_closed_tab_bursts();
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        self.sync_welcome_lists();
        true
    }

    fn unpin_live_document(&mut self, id: koru_core::DocumentId) -> bool {
        let keep_welcome = self.tabs().has_welcome();
        let Some(i) = self.tabs().showing_document(id) else {
            return false;
        };
        if !self.unpin_tab(i) {
            return false;
        }
        if keep_welcome {
            let welcome = self
                .tabs()
                .iter()
                .position(|t| matches!(t.view, TabView::Welcome(_)) && t.draft.is_none());
            if let Some(w) = welcome {
                let _ = self.select(w);
            }
        }
        true
    }

    fn set_pinned_title(&mut self, i: usize, show: bool) -> bool {
        if !self.tabs_mut().set_show_title(i, show) {
            return false;
        }
        self.mark_tab_widths_stale();
        self.ensure_tab_visible(self.tabs().active());
        true
    }

    /// A Settings choice applies to every open pin. A later per-tab menu
    /// choice can still override it until a Settings option is selected again.
    fn apply_pinned_title_preference(&mut self, show: bool) {
        self.preferences.pinned_show_title = show;
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            let mut group_changed = false;
            for i in 0..group.tabs().pinned_count() {
                group_changed |= group.tabs_mut().set_show_title(i, show);
            }
            if group_changed {
                group.mark_widths_stale();
            }
            changed |= group_changed;
        }
        if changed {
            self.mark_tab_widths_stale();
            self.ensure_tab_visible(self.tabs().active());
        }
    }

    /// **Link previews on or off, in every chat this window owns** — the
    /// side pane's, every chat tab's and every Bot tab's — in every Settings
    /// tab's switch, and for chats opened later. Held in the window's
    /// preferences, which `capture` hands to the authority. `true` when a
    /// chat moved and is owed a frame.
    fn apply_link_previews(&mut self, on: bool) -> bool {
        self.preferences.link_previews = on;
        crate::ai_chat_view::set_link_previews(on);
        let pane = self.ai_chat.set_link_previews(on);
        let tabs = self.each_tab_mut(|tab| match &mut tab.view {
            TabView::AiChat(view) => view.set_link_previews(on),
            TabView::Bot(view) => view.set_link_previews(on),
            TabView::Settings(view) => view.set_link_previews(on),
            _ => false,
        });
        pane || tabs
    }

    fn pop_out(&mut self, i: usize) -> bool {
        let Some(node) = self.tabs().get(i).and_then(|t| t.view.root()) else {
            return false;
        };
        if !self.is_poppable(i) {
            return false;
        }
        self.close(i);
        self.wants_popout = Some(node);
        true
    }

    /// The three context-menu bulk closes. Each shares `close`'s tail — a
    /// renumbered strip invalidates any slide in flight, and the now-active tab
    /// has to lay out — so the strip and the selection cannot disagree.
    fn close_others(&mut self, i: usize) -> bool {
        if self.draft_close_veto(|index| index != i) {
            return true;
        }
        if self.socials_close_veto(|index| index != i) {
            return true;
        }
        let before = self.shown_documents();
        if !self.tabs_mut().close_others(i) {
            return false;
        }
        self.released(before);
        self.flush_closed_tab_bursts();
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        self.wake_workspaces_tab();
        true
    }

    /// Close every tab, leaving the window on one fresh welcome tab.
    ///
    /// The same landing place closing the last tab by hand gives you — the list
    /// is never empty ([`TabSet`]) — so this is one action rather than a loop
    /// that has to stop before the end.
    fn close_all(&mut self) -> bool {
        if self.draft_close_veto(|_| true) {
            return true;
        }
        if self.socials_close_veto(|_| true) {
            return true;
        }
        let before = self.shown_documents();
        if !self.tabs_mut().close_all_unpinned() {
            return false;
        }
        self.released(before);
        self.flush_closed_tab_bursts();
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        true
    }

    fn close_left(&mut self, i: usize) -> bool {
        if self.draft_close_veto(|index| index < i) {
            return true;
        }
        if self.socials_close_veto(|index| index < i) {
            return true;
        }
        let before = self.shown_documents();
        if !self.tabs_mut().close_left(i) {
            return false;
        }
        self.released(before);
        self.flush_closed_tab_bursts();
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        self.wake_workspaces_tab();
        true
    }

    fn close_right(&mut self, i: usize) -> bool {
        if self.draft_close_veto(|index| index > i) {
            return true;
        }
        if self.socials_close_veto(|index| index > i) {
            return true;
        }
        let before = self.shown_documents();
        if !self.tabs_mut().close_right(i) {
            return false;
        }
        self.released(before);
        self.flush_closed_tab_bursts();
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        self.wake_workspaces_tab();
        true
    }

    /// Which menu items can be chosen right now, in the open menu's own order.
    /// Computed live so a menu left open through a change — a tab deleted in
    /// another window, a workspace archived in the other one — never offers
    /// something it cannot do.
    fn enabled_items(&self, menu: &ContextMenu) -> Vec<bool> {
        menu.items()
            .iter()
            .map(|a| self.item_is_enabled(menu, *a))
            .collect()
    }

    fn item_is_enabled(&self, menu: &ContextMenu, action: MenuAction) -> bool {
        match &menu.subject {
            // Delete as its page offers it; Run now and Instructions always,
            // the Bot's tab answering for what it cannot do.
            MenuSubject::Routine { schedule } => match action {
                MenuAction::RoutineDelete => matches!(
                    &self.tabs().active_tab().view,
                    TabView::Bot(view) if view.routines.deletable(*schedule)
                ),
                _ => true,
            },
            MenuSubject::RailOverflow => matches!(action, MenuAction::RailView { mode, .. }
                if self.explore.view_projection(self.rail_area().h).folded.contains(&mode)),
            MenuSubject::NewTab => match action {
                // A profile row reflects the off-thread presence probe: a
                // shell whose executable is not on this machine is dimmed
                // with its *Not installed* note. A missing agent is left out
                // of the *Agents* flyout altogether
                // (`context_menu::agent_missing`); the dim is what a row
                // fixed before the answer landed falls back to.
                MenuAction::TerminalProfile(index) => self.profile_probe.row_enabled(index),
                MenuAction::NewTaskIn(_) => true,
                MenuAction::TaskListRow(..) => true,
                // Move splits the focused pane; with one tab there is nothing
                // to split it away from.
                MenuAction::Move => self.tabs().len() > 1,
                // Dimmed, with its reason beside it, when this build carries
                // no configuration for the importer (C6) — never hidden.
                MenuAction::ImportFormat(id) => {
                    koru_workspace_host::formats::import_unavailable_reason(
                        id,
                        crate::format::lang(),
                    )
                    .is_none()
                }
                _ => matches!(
                    action,
                    MenuAction::Documents
                        | MenuAction::OpenWelcome
                        | MenuAction::ViewOpenTabs
                        | MenuAction::Socials
                        | MenuAction::Delegate
                        | MenuAction::NewDocument
                        | MenuAction::NewBot
                        | MenuAction::MiniApp
                        | MenuAction::OpenRecentDocument(_)
                        | MenuAction::Canvases
                        | MenuAction::NewCanvas
                        | MenuAction::NewShell
                        | MenuAction::NewAgent
                        | MenuAction::ManageAgents
                        | MenuAction::ActiveShells
                        | MenuAction::ActiveAgents
                        | MenuAction::OpenRunningSession(_)
                        | MenuAction::Chats
                        | MenuAction::NewAiChat
                        | MenuAction::Tasks
                        | MenuAction::NewList
                        | MenuAction::Move
                        | MenuAction::MoveToSplit(_)
                        | MenuAction::OpenRecentChat(_)
                        | MenuAction::ClearRecents
                        | MenuAction::ImportAs
                        | MenuAction::ImportFiles
                        | MenuAction::OcrSettings(_)
                        | MenuAction::RescanAllFiles
                ),
            },
            // No tab is special any more, so this is just counting. Closing the
            // last one is allowed and leaves a welcome tab, which is why `Close`
            // is unconditional rather than guarded by a count.
            MenuSubject::Tab(tab) => {
                let tab = *tab;
                let n = self.tabs().len();
                let in_range = tab < n;
                let document = self.tabs().get(tab).and_then(|tab| tab.document);
                let pinned = self.tabs().get(tab).is_some_and(|t| t.is_pinned());
                let show_title = self.tabs().get(tab).is_some_and(|t| t.show_title);
                match action {
                    MenuAction::PopOut => self.is_poppable(tab),
                    MenuAction::InstallMcp | MenuAction::UninstallMcp => {
                        self.agent_mcp_target(tab).is_some() && !self.agent_mcp_running()
                    }
                    MenuAction::SessionTerminate => self
                        .session_of_tab(tab)
                        .is_some_and(|session| self.session_terminate_refusal(session).is_none()),
                    MenuAction::TerminalTheme
                    | MenuAction::TerminalFont
                    | MenuAction::TerminalThemeIs(_)
                    | MenuAction::TerminalFontMore
                    | MenuAction::TerminalFontIs(_) => self.session_profile_of_tab(tab).is_some(),
                    MenuAction::PinTab => {
                        in_range
                            && self
                                .tabs()
                                .get(tab)
                                .is_some_and(koru_app_shell::TabElement::pinnable)
                            && !pinned
                    }
                    MenuAction::UnpinTab => in_range && pinned,
                    MenuAction::ShowTabTitle => in_range && pinned && !show_title,
                    MenuAction::HideTabTitle => in_range && pinned && show_title,
                    MenuAction::Close => in_range,
                    MenuAction::CloseOthers => {
                        in_range && self.tabs().main_count() > if pinned { 0 } else { 1 }
                    }
                    MenuAction::CloseLeft => {
                        in_range
                            && !pinned
                            && tab >= self.tabs().pinned_count()
                            && tab > self.tabs().pinned_count()
                    }
                    MenuAction::CloseRight => in_range && !pinned && tab + 1 < n,
                    // **Dimmed on a lone tab.** "Close everything" is a way of
                    // saying *start again*, and it still is — but with one tab
                    // open it starts you again where you already are, and an
                    // item that does nothing visible is an item that reads as
                    // broken. Closing that one tab is what ✕ is for, and that
                    // now closes the window.
                    MenuAction::CloseAll => {
                        self.tabs().main_count() > usize::from(self.tabs().pinned_count() == 0)
                    }
                    MenuAction::RevealInExplore
                    | MenuAction::CopyUrl
                    | MenuAction::Rename
                    | MenuAction::MoveToTrash => document.is_some(),
                    MenuAction::NewSocialPost => {
                        document.is_some_and(|id| self.social_source_title(id).is_some())
                    }
                    _ => false,
                }
            }
            // Computed live from the Manage tab's controller and this window
            // (`workspace_menu`): a workspace archived in another window while
            // the menu stands open dims what it can no longer do.
            MenuSubject::Workspace(id) => self.workspace_refusal(*id, action).is_none(),
            MenuSubject::AgentTree { project } => match action {
                MenuAction::NewShell
                | MenuAction::NewAgent
                | MenuAction::ManageAgents
                | MenuAction::ActiveShells
                | MenuAction::ActiveAgents
                | MenuAction::OpenRunningSession(_) => true,
                // The same presence probe and the same rule as the `+`
                // menu's rows: a missing shell dims, a missing agent is not
                // listed.
                MenuAction::TerminalProfile(index) => self.profile_probe.row_enabled(index),
                MenuAction::Rename => project.is_some(),
                // Koru Terminal's refusal, in this window's local answer: a
                // project with running sessions dims Delete and says why. The
                // host still refuses on the wire, and that refusal is
                // surfaced rather than swallowed.
                MenuAction::DeleteProject => {
                    project.is_some_and(|id| !self.explore.agent_project_has_running(id))
                }
                _ => false,
            },
            // Every row of a run pill's menu is one of its results, and a
            // result can always be opened: the tab says *the content is on
            // another device* itself rather than the row refusing (D27).
            // The *registered nothing* row is a statement, never an offer.
            MenuSubject::RunPill { .. } => matches!(action, MenuAction::OpenRunResult(_)),
            // A run that is still writing into a folder cannot be put away
            // reversibly; the row dims and says why. The worker refuses it
            // too — it is the party that knows — and this is the half that
            // stops the question being asked and then taken back.
            MenuSubject::AgentRuns { runs } => match action {
                MenuAction::DeleteRun => self.runs_still_working(runs).len() < runs.len(),
                _ => false,
            },
            MenuSubject::AiChat { chats } => match action {
                MenuAction::DeleteAiChat => true,
                MenuAction::RenameAiChat | MenuAction::PinAiChat | MenuAction::UnpinAiChat => {
                    chats.len() == 1
                }
                _ => false,
            },
            // A Bot's lifecycle rows (S14): the rows are only those its tab
            // offers; one conversation's Trash dims while another operation
            // of the Bot is on its way, saying so.
            // Archive and Move to Trash dim, not hide, while a change of
            // the Bot is still being delivered: the owner would refuse them
            // (`bot_operation_pending`), and the tab says which change.
            MenuSubject::BotRoster { bot } => match (bot, action) {
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                (
                    Some(bot),
                    MenuAction::RouteGrokChat | MenuAction::MoveLocal | MenuAction::ControlCloud,
                ) => {
                    (self.chat_connected(bot.as_uuid())
                        || self.explore.bots().row(*bot).is_some_and(|row| {
                            !row.archived && row.provider.as_str() == "agent-grok"
                        }))
                        && self.chat_move_enabled(bot.as_uuid(), action)
                }
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                (None, MenuAction::BotTeamPause(_)) if self.cloud_bot.is_some() => false,
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                (
                    Some(bot),
                    MenuAction::PauseBot
                    | MenuAction::ArchiveBot
                    | MenuAction::MoveBotFolder
                    | MenuAction::SwitchBotModel
                    | MenuAction::BotNewConversation,
                ) if self.chat_connected(bot.as_uuid()) => false,
                (None, MenuAction::BotTeamPause(_)) => self
                    .explore
                    .bots()
                    .team()
                    .control()
                    .is_some_and(|control| control.enabled),
                (None, MenuAction::BotArchived(_) | MenuAction::OpenTrash) => true,
                (
                    Some(bot),
                    MenuAction::ArchiveBot
                    | MenuAction::PauseBot
                    | MenuAction::ResumeBot
                    | MenuAction::EditBotIdentity
                    | MenuAction::EditBotRole
                    | MenuAction::MoveBotFolder
                    | MenuAction::SwitchBotModel
                    | MenuAction::BotNewConversation,
                ) => self
                    .explore
                    .bots()
                    .row(*bot)
                    .is_some_and(|row| !row.archived),
                (Some(bot), MenuAction::BotSettings | MenuAction::TrashBot) => {
                    self.explore.bots().menu_row(*bot).is_some()
                }
                (Some(bot), MenuAction::UnarchiveBot) => self.explore.bots().can_unarchive(*bot),
                _ => false,
            },
            MenuSubject::Bot { bot, tab } => match action {
                MenuAction::ArchiveBot | MenuAction::TrashBot => !self
                    .asking_bot_tab(*tab, *bot)
                    .is_some_and(|view| view.delivering()),
                MenuAction::UnarchiveBot => true,
                _ => false,
            },
            MenuSubject::Forward { .. } => matches!(
                action,
                MenuAction::ForwardToBot(_) | MenuAction::ForwardToChat(_)
            ),
            MenuSubject::BotConversation { bot, tab, chat } => match action {
                MenuAction::TrashBotConversation => {
                    self.asking_bot_tab(*tab, *bot).is_some_and(|view| {
                        !view.lifecycle_busy() && view.can_trash_conversation(*chat)
                    })
                }
                MenuAction::RenameAiChat => self
                    .asking_bot_tab(*tab, *bot)
                    .is_some_and(|view| view.rename_offered(*chat)),
                _ => false,
            },
            MenuSubject::AgentSchedules { schedules } => {
                let subjects = schedules
                    .iter()
                    .filter_map(|schedule| self.schedule_index.subject(*schedule))
                    .collect::<Vec<_>>();
                let complete = !subjects.is_empty() && subjects.len() == schedules.len();
                let local = complete
                    && subjects
                        .iter()
                        .all(|subject| Some(subject.owner) == self.this_device);
                match action {
                    MenuAction::ScheduleDelete => local,
                    MenuAction::ScheduleRename | MenuAction::ScheduleEdit => {
                        local
                            && subjects.len() == 1
                            && !matches!(
                                subjects[0].state,
                                koru_delegate_schedule::ScheduleState::HandoffPending { .. }
                                    | koru_delegate_schedule::ScheduleState::Retired
                            )
                    }
                    MenuAction::SchedulePause => {
                        local
                            && subjects.iter().all(|subject| {
                                matches!(
                                    subject.state,
                                    koru_delegate_schedule::ScheduleState::Active { .. }
                                )
                            })
                    }
                    MenuAction::ScheduleResume => {
                        local
                            && subjects.iter().all(|subject| {
                                matches!(
                                    subject.state,
                                    koru_delegate_schedule::ScheduleState::Paused { .. }
                                )
                            })
                    }
                    _ => false,
                }
            }
            MenuSubject::AgentSession { session } => match action {
                MenuAction::SessionOpenInNewTab
                | MenuAction::SessionMoveToNewWindow
                | MenuAction::SessionMoveToProject => true,
                // The project the session is already in is dimmed — the check
                // is the explanation (Koru Terminal's `destination_rows`).
                MenuAction::SessionAssignProject(target) => {
                    self.explore.agent_session_project_of(*session) != target
                }
                // Refused when the session exited or another window controls
                // it; the reason rides the snapshot the menu opened with.
                MenuAction::SessionTerminate => self.session_terminate_refusal(*session).is_none(),
                _ => false,
            },
            MenuSubject::Nodes(nodes) => {
                if action == MenuAction::NewSocialPost {
                    return nodes.len() == 1
                        && self
                            .social_source_title(koru_core::DocumentId::from_uuid(
                                nodes[0].as_uuid(),
                            ))
                            .is_some();
                }
                matches!(
                    action,
                    MenuAction::OpenInNewTab
                        | MenuAction::OpenDocumentInNewWindow
                        | MenuAction::CopyUrl
                        if !nodes.is_empty()
                ) || matches!(action, MenuAction::Rename if nodes.len() == 1)
                    || matches!(
                        action,
                        MenuAction::Attributes
                            | MenuAction::AttributeTags
                            | MenuAction::AttributeColor
                            | MenuAction::AttributeDue
                            | MenuAction::AttributePriority
                            if nodes.len() == 1
                    )
                    || matches!(action, MenuAction::MoveTo if nodes.len() == 1)
                    || matches!(
                        action,
                        MenuAction::MoveNodesTo(count) if count > 1 && count == nodes.len()
                    )
                    || matches!(action, MenuAction::ExportAs | MenuAction::ExportFormat(_))
                    || matches!(action, MenuAction::MoveToTrash if nodes.len() == 1)
                    || matches!(
                        action,
                        MenuAction::MoveNodesToTrash(count)
                            if count > 1 && count == nodes.len()
                    )
            }
            MenuSubject::Files(files) => {
                (!files.is_empty()
                    && matches!(action, MenuAction::OpenFileInApp | MenuAction::SaveFileAs))
                    || matches!(action, MenuAction::Rename if files.len() == 1)
                    || (matches!(action, MenuAction::AddNote | MenuAction::OpenNote)
                        && files.len() == 1)
                    || matches!(action, MenuAction::ViewExtractedText if files.len() == 1)
                    || matches!(
                        action,
                        MenuAction::ReadAllPages | MenuAction::ReadAgain | MenuAction::ForceOcr if files.len() == 1
                    )
                    || matches!(action, MenuAction::MoveToTrash if files.len() == 1)
                    || matches!(
                        action,
                        MenuAction::MoveFilesToTrash(count)
                            if count > 1 && count == files.len()
                    )
            }
            MenuSubject::Trashed(nodes) => {
                !nodes.is_empty()
                    && matches!(action, MenuAction::Restore | MenuAction::DeletePermanently)
            }
            // Every row of a task's menu is always available: the menu was
            // built from the row it opened on, and a row that has since gone
            // refuses at the command rather than by being dimmed here.
            // A selection's menu offers only what applies to every task
            // in it, so every row it holds is available.
            MenuSubject::Tasks { .. } => matches!(
                action,
                MenuAction::TaskCreateDocument
                    | MenuAction::TaskComplete
                    | MenuAction::TaskReopen
                    | MenuAction::TaskDue
                    | MenuAction::TaskPriority
                    | MenuAction::TaskList
                    | MenuAction::TaskRemove
            ),
            MenuSubject::Task { .. } => matches!(
                action,
                MenuAction::TaskGoToOrigin
                    | MenuAction::TaskGoToList
                    | MenuAction::TaskCreateDocument
                    | MenuAction::TaskComplete
                    | MenuAction::TaskReopen
                    | MenuAction::TaskPinToday
                    | MenuAction::TaskUnpinToday
                    | MenuAction::TaskDue
                    | MenuAction::TaskPriority
                    | MenuAction::TaskList
                    | MenuAction::TaskDelegate
                    | MenuAction::TaskRemove
            ),
            // A computed queue cannot go away while its menu is open, so its one
            // row needs no guard — which is the whole difference between it and
            // the list arm below.
            MenuSubject::RailTarget(_) => matches!(action, MenuAction::RailOpenInNewTab),
            // **Only while the list is still there.** The table is pushed from a
            // system document another window writes, so a list deleted next door
            // while this menu was open can no longer be renamed, recoloured or
            // deleted — the workspace menu's guard, one document along.
            //
            // *Open in new tab* is inside the guard for the same reason: a page
            // for a list that no longer exists is a page that would draw
            // "Nothing in this list yet." for ever.
            MenuSubject::List(id) => {
                self.list_table.iter().any(|node| node.entry.id == *id)
                    && matches!(
                        action,
                        MenuAction::RailOpenInNewTab
                            | MenuAction::ListNewInside
                            | MenuAction::ListMoveToTop
                            | MenuAction::ListRename
                            | MenuAction::ListColor
                            | MenuAction::ListSwatch(_)
                            | MenuAction::ListDelete
                    )
            }
            MenuSubject::Page(_) => matches!(
                action,
                MenuAction::PageDescription { .. }
                    | MenuAction::PageAttach
                    | MenuAction::PageAddExisting
            ),
            // A file's own rows, as its Files row offers them for one file,
            // and taking it off the page.
            MenuSubject::PageAttachment { file, .. } if self.linked_is_file(*file) => {
                context_menu::page_attachment_items(self.local_attachment_note(*file))
                    .contains(&action)
            }
            MenuSubject::PageAttachment { .. } => matches!(
                action,
                MenuAction::DetachFromPage
                    | MenuAction::OpenFileInApp
                    | MenuAction::SaveFileAs
                    | MenuAction::Rename
                    | MenuAction::AddNote
                    | MenuAction::OpenNote
                    | MenuAction::MoveToTrash
                    | MenuAction::OpenInNewTab
                    | MenuAction::OpenDocumentInNewWindow
                    | MenuAction::CopyUrl
            ),
            // Emptying nothing is not an action, it is a no-op wearing a label.
            // Bot rows count here too: emptying a Trash that holds only
            // them says they cannot be deleted for good yet (S14).
            MenuSubject::Trash => {
                matches!(action, MenuAction::EmptyTrash)
                    && (self.explore.trash_count() > 0 || self.trashed_bot_rows() > 0)
            }
            // *Invite people* waits for an invite flow (E60); the rest act.
            // The help popover's rows are always there. The card's Download
            // is a control, gated by its own `enabled` rather than here.
            MenuSubject::Help => matches!(
                action,
                MenuAction::HelpSendFeedback
                    | MenuAction::HelpStarOnGitHub
                    | MenuAction::HelpSocial(_)
            ),
            // Every window action is always available — the rows were built from
            // this window's state when the menu opened, and a window can always
            // be minimised, resized and closed.
            MenuSubject::Window => match action {
                MenuAction::WindowTheme(_) | MenuAction::HeaderTheme => true,
                // Dim while *another* window holds the process's one
                // recording — the flag is the enforcement's visible half.
                MenuAction::HeaderStartRecording => {
                    !koru_recording::RECORDING_ACTIVE.load(std::sync::atomic::Ordering::SeqCst)
                }
                // A stop in flight is already on its way out.
                MenuAction::HeaderStopRecording => !matches!(
                    self.recording_lifecycle,
                    Some(recording::Lifecycle::Stopping)
                ),
                _ => matches!(
                    action,
                    MenuAction::WindowAlwaysOnTop
                        | MenuAction::WindowUnpinTop
                        | MenuAction::HeaderSupport
                        | MenuAction::HeaderSettings
                        | MenuAction::HeaderUpdates
                        // The row is never *chosen* — its controls are pressed —
                        // but this is what colours the word "Zoom", and a live
                        // stepper under a dimmed label would be a lie.
                        | MenuAction::HeaderZoom
                        | MenuAction::WindowSnapLeft
                        | MenuAction::WindowArrange
                        | MenuAction::WindowSnapRight
                        | MenuAction::WindowResetPosition
                ),
            },
            // The page's `…`: opening it in a chat needs nothing but Koru AI,
            // which `shown_in_product` already answers.
            MenuSubject::Document { .. } => matches!(action, MenuAction::OpenInChat),
        }
    }

    /// Run the highlighted item. The one place a context-menu choice takes
    /// effect, so the mapping from item to action stays in one spot.
    /// [`run_menu_action`](Self::run_menu_action), for a suite that wants the
    /// verb without building the menu that raises it.
    #[cfg(test)]
    pub(super) fn run_menu_action_for_test(
        &mut self,
        subject: MenuSubject,
        action: MenuAction,
    ) -> bool {
        self.run_menu_action(subject, action)
    }

    fn run_menu_action(&mut self, subject: MenuSubject, action: MenuAction) -> bool {
        // A row this build hides is never built ([`context_menu::shown`]);
        // this is the same answer at the one place a choice takes effect, so
        // a stale index or a test cannot reach one either (koru-features).
        if !action.shown_in_product() {
            return false;
        }
        match subject {
            MenuSubject::RailOverflow => match action {
                MenuAction::RailView { mode, .. }
                    if self
                        .explore
                        .view_projection(self.rail_area().h)
                        .folded
                        .contains(&mode) =>
                {
                    self.show_navigator(mode)
                }
                _ => false,
            },
            MenuSubject::NewTab => match action {
                MenuAction::NewDocument => self.new_tab(),
                MenuAction::NewBot => self.open_new_bot_dialog(new_bot::Opener::Elsewhere),
                MenuAction::MiniApp => self.open_mini_app_fixture(),
                MenuAction::OpenWelcome => self.open_welcome_tab(),
                // The quick switch, for somebody who has not met its chord.
                MenuAction::ViewOpenTabs => self.cycle_tab(1),
                MenuAction::Socials => self.open_socials_tab(),
                MenuAction::Delegate => self.begin_delegation(delegate::DelegationOrigin::Blank),
                MenuAction::NewCanvas => self.new_canvas(),
                MenuAction::OpenRecentDocument(id) => self.open_recent_document(id),
                MenuAction::Documents
                | MenuAction::Canvases
                | MenuAction::NewShell
                | MenuAction::NewAgent
                | MenuAction::ActiveShells
                | MenuAction::ActiveAgents
                | MenuAction::Chats
                | MenuAction::Tasks
                | MenuAction::Move => false,
                MenuAction::MoveToSplit(side) => self.move_active_to_split(side),
                MenuAction::OpenRunningSession(session) => {
                    self.open_session_tab_for_existing(session)
                }
                // The chosen profile opens as a real, running session tab in
                // this window (TERMINATAB W4) — the separate Koru Terminal app
                // is no longer this row's answer.
                MenuAction::TerminalProfile(index) => {
                    // The `+` menu's session has no placement: Unassigned.
                    self.open_session_tab_for_profile(index, None)
                }
                // The launcher's Shift+T: that page, caret in Add a task.
                MenuAction::NewTaskIn(target) => self.new_task_in(target, None),
                // The `+` menu's Tasks flyout: a list row adds a task to it.
                MenuAction::TaskListRow(id, ..) => {
                    self.new_task_in(crate::panes::explore::rail::RailTarget::List(id), None)
                }
                // *New list*: make one where it lives — the rail's field.
                MenuAction::NewList => self.begin_new_list_from_plus(),
                MenuAction::NewAiChat => self.open_ai_chat_tab(),
                MenuAction::ManageAgents => {
                    self.open_settings_page(koru_settings_ui::PageId::AgentProviders)
                }
                MenuAction::OpenRecentChat(id) => self.open_ai_chat_tab_for(id),
                MenuAction::ClearRecents => self.clear_recents(),
                MenuAction::ImportFormat(format) => {
                    // The who/where page stayed under its format menu; a
                    // chosen format is the end of that interaction.
                    self.explore.close_popover();
                    self.ask_pane(PaneRequest::ImportContent {
                        format,
                        source: koru_workspace_host::ImportSourceSelection::Picker,
                    })
                }
                MenuAction::ImportFiles => self.ask_pane(PaneRequest::ImportFiles(
                    koru_workspace_host::ImportSourceSelection::Picker,
                )),
                MenuAction::OcrSettings(_) => self.open_reader_settings(),
                MenuAction::RescanAllFiles => self.current_workspace().is_some_and(|workspace| {
                    self.ask_pane(PaneRequest::RescanWorkspaceFiles(workspace))
                }),
                MenuAction::ImportAs => false,
                _ => false,
            },
            MenuSubject::Tab(tab) => match action {
                MenuAction::NewSocialPost => {
                    let Some(document) = self.tabs().get(tab).and_then(|tab| tab.document) else {
                        return false;
                    };
                    self.social_post_from_document(document)
                }
                MenuAction::PopOut => self.pop_out(tab),
                MenuAction::InstallMcp => self.install_agent_mcp(tab),
                MenuAction::UninstallMcp => self.remove_agent_mcp(tab),
                MenuAction::TerminalFontMore => self.open_font_picker(tab),
                MenuAction::SessionTerminate => self
                    .session_of_tab(tab)
                    .is_some_and(|session| self.begin_terminate_session(session)),
                MenuAction::TerminalThemeIs(token) => {
                    self.set_terminal_look(tab, Some(token), None)
                }
                MenuAction::TerminalFontIs(token) => self.set_terminal_look(tab, None, Some(token)),
                MenuAction::Close => {
                    if self.tabs().get(tab).is_some_and(|t| t.is_pinned()) {
                        self.close(tab)
                    } else {
                        self.close_requested(tab)
                    }
                }
                MenuAction::PinTab => self.pin_tab(tab),
                MenuAction::UnpinTab => self.unpin_tab(tab),
                MenuAction::ShowTabTitle => self.set_pinned_title(tab, true),
                MenuAction::HideTabTitle => self.set_pinned_title(tab, false),
                MenuAction::RevealInExplore => self.reveal_tab_in_explore(tab),
                MenuAction::CopyUrl => {
                    let Some(document) = self.tabs().get(tab).and_then(|tab| tab.document) else {
                        return false;
                    };
                    self.copy_document_urls(&[document])
                }
                MenuAction::CloseOthers => self.close_others(tab),
                MenuAction::CloseLeft => self.close_left(tab),
                MenuAction::CloseRight => self.close_right(tab),
                MenuAction::CloseAll => self.close_all(),
                MenuAction::Rename => {
                    let Some(document) = self.tabs().get(tab).and_then(|tab| tab.document) else {
                        return false;
                    };
                    if self.is_page_document(document) {
                        return self.prompt_rename_page(document);
                    }
                    self.pending_document_rename = Some((document, Self::gesture_deadline()));
                    let asked = self
                        .request_store_document_here(NodeId::from_uuid(document.as_uuid()), true);
                    if !asked {
                        self.pending_document_rename = None;
                    }
                    asked
                }
                MenuAction::MoveToTrash => {
                    let Some(document) = self.tabs().get(tab).and_then(|tab| tab.document) else {
                        return false;
                    };
                    self.queue_trash(vec![NodeId::from_uuid(document.as_uuid())])
                }
                _ => false,
            },
            MenuSubject::Workspace(id) => self.run_workspace_menu_action(id, action),
            // Every mutation is a typed backend verb; the tree only reflects
            // the `ProjectsChanged`/catalog that answers (ADR-264). *Shell*
            // and *Agents* act through their flyouts, so the parent rows
            // themselves do nothing.
            MenuSubject::AgentTree { project } => match action {
                MenuAction::TerminalProfile(index) => {
                    self.open_session_tab_for_profile(index, project)
                }
                MenuAction::ManageAgents => {
                    self.open_settings_page(koru_settings_ui::PageId::AgentProviders)
                }
                MenuAction::Rename => {
                    project.is_some_and(|id| self.prompt_rename_agent_project(id))
                }
                MenuAction::DeleteProject => {
                    project.is_some_and(|id| self.confirm_delete_agent_project(id))
                }
                MenuAction::NewShell
                | MenuAction::NewAgent
                | MenuAction::ActiveShells
                | MenuAction::ActiveAgents => false,
                MenuAction::OpenRunningSession(session) => {
                    self.open_session_tab_for_existing(session)
                }
                _ => false,
            },
            // The session menu (Q-E7 P8). Open/focus is the same attach the
            // row's click does; assign is the verb P5's drag already sends;
            // move-to-window and terminate are their own paths in
            // `session_backend`. *Move to project ▸* is a flyout parent — its
            // rows carry the verb, so the parent itself does nothing.
            // **What the maintainers asked for**: right-click a run's crumb, see what
            // it produced, and open the one you pick as a tab (ADR-369).
            MenuSubject::RunPill { document } => match action {
                MenuAction::OpenRunResult(index) => self.open_run_pill_result(document, index),
                _ => false,
            },
            MenuSubject::AgentRuns { runs } => match action {
                MenuAction::DeleteRun => self.queue_run_trash(runs),
                _ => false,
            },
            MenuSubject::BotRoster { bot } => self.choose_bot_roster_action(bot, action),
            MenuSubject::Routine { schedule } => {
                use crate::bots::view::context_routines::Action as Routine;
                let routine = match action {
                    MenuAction::RoutineRunNow => Routine::Test(schedule),
                    MenuAction::RoutineInstructions => Routine::Instructions(schedule),
                    MenuAction::RoutineDelete => Routine::Delete(schedule),
                    _ => return false,
                };
                self.apply_bot_context_action(crate::bots::view::context_library::Action::Routine(
                    routine,
                ))
            }
            MenuSubject::Bot { bot, tab } => self.choose_bot_lifecycle(bot, tab, action),
            MenuSubject::Forward { markdown } => self.forward_to(markdown, action),
            MenuSubject::BotConversation { bot, chat, tab } => match action {
                MenuAction::TrashBotConversation => self.ask_trash_bot_conversation(bot, tab, chat),
                MenuAction::RenameAiChat => self.start_bot_chat_rename(bot, tab, chat),
                _ => false,
            },
            MenuSubject::AiChat { chats } => match action {
                MenuAction::DeleteAiChat => self.ask_delete_chats(chats.clone()),
                MenuAction::RenameAiChat => match chats.as_slice() {
                    [chat] => self.start_chat_rename(*chat),
                    _ => false,
                },
                MenuAction::PinAiChat | MenuAction::UnpinAiChat => match chats.as_slice() {
                    [chat] => self.pin_ai_chat(*chat, action == MenuAction::PinAiChat),
                    _ => false,
                },
                _ => false,
            },
            MenuSubject::AgentSchedules { schedules } => match action {
                MenuAction::ScheduleRename => schedules
                    .first()
                    .copied()
                    .is_some_and(|schedule| self.start_schedule_rename(schedule)),
                MenuAction::ScheduleEdit => schedules
                    .first()
                    .copied()
                    .and_then(|schedule| self.schedule_index.subject(schedule))
                    .is_some_and(|subject| self.begin_schedule_edit(subject)),
                MenuAction::SchedulePause => {
                    let subjects = schedules
                        .iter()
                        .filter_map(|schedule| self.schedule_index.subject(*schedule))
                        .collect::<Vec<_>>();
                    let mut queued = false;
                    for subject in subjects {
                        queued |= self.schedule_index.pause(
                            koru_delegate_api::wire::PauseScheduleRequest {
                                schedule: subject.schedule,
                                workspace: subject.workspace,
                                expected_revision: subject.definition.revision,
                            },
                        );
                    }
                    queued
                }
                MenuAction::ScheduleResume => {
                    let subjects = schedules
                        .iter()
                        .filter_map(|schedule| self.schedule_index.subject(*schedule))
                        .collect::<Vec<_>>();
                    let mut queued = false;
                    for subject in subjects {
                        queued |= self.schedule_index.resume(
                            koru_delegate_api::wire::ResumeScheduleRequest {
                                schedule: subject.schedule,
                                workspace: subject.workspace,
                                expected_revision: subject.definition.revision,
                            },
                        );
                    }
                    queued
                }
                MenuAction::ScheduleDelete => self.confirm_delete_schedules(schedules),
                _ => false,
            },
            MenuSubject::AgentSession { session } => match action {
                MenuAction::SessionOpenInNewTab => self.open_session_tab_for_existing(session),
                MenuAction::SessionMoveToNewWindow => self.move_session_to_new_window(session),
                MenuAction::SessionAssignProject(project) => {
                    if let Some(sender) = self.session_verbs() {
                        sender.assign_project(session, project);
                    }
                    true
                }
                MenuAction::SessionTerminate => self.begin_terminate_session(session),
                MenuAction::SessionMoveToProject => false,
                _ => false,
            },
            // All four go through `pending_*`, because `run_menu_action` holds
            // no `&mut WorkspaceDoc` — and because routing every gesture through
            // one drain is what keeps the confirm and the toast unskippable.
            MenuSubject::Nodes(nodes) => match action {
                MenuAction::NewSocialPost if nodes.len() == 1 => self.social_post_from_document(
                    koru_core::DocumentId::from_uuid(nodes[0].as_uuid()),
                ),
                MenuAction::OpenInNewTab if !nodes.is_empty() => {
                    let mut any = false;
                    for node in nodes {
                        any |= self.request_new_tab_document(node);
                    }
                    any
                }
                MenuAction::OpenDocumentInNewWindow if !nodes.is_empty() => {
                    self.request_documents_in_new_window(nodes)
                }
                MenuAction::CopyUrl if !nodes.is_empty() => {
                    let ids: Vec<_> = nodes
                        .into_iter()
                        .map(|n| koru_core::DocumentId::from_uuid(n.as_uuid()))
                        .collect();
                    self.copy_document_urls(&ids)
                }
                MenuAction::Rename if nodes.len() == 1 => {
                    self.pending_document_rename = Some((
                        koru_core::DocumentId::from_uuid(nodes[0].as_uuid()),
                        Self::gesture_deadline(),
                    ));
                    let asked = self.request_store_document_here(nodes[0], true);
                    if !asked {
                        self.pending_document_rename = None;
                    }
                    asked
                }
                // Same asynchronous swap as Rename: the picker needs the
                // document's root node, which exists only once the shell has
                // loaded the document and pushed it back — and the swap is
                // drained by [`finish_explore_gesture`](Self::finish_explore_gesture),
                // which is where the answer to *"and if it is already open?"*
                // is written down.
                MenuAction::AttributeTags
                | MenuAction::AttributeColor
                | MenuAction::AttributeDue
                | MenuAction::AttributePriority
                    if nodes.len() == 1 =>
                {
                    let kind = match action {
                        MenuAction::AttributeTags => AttrPickerKind::Tags,
                        MenuAction::AttributeColor => AttrPickerKind::Color,
                        MenuAction::AttributeDue => AttrPickerKind::Due,
                        _ => AttrPickerKind::Priority,
                    };
                    self.pending_document_attrs = Some((
                        koru_core::DocumentId::from_uuid(nodes[0].as_uuid()),
                        kind,
                        Self::gesture_deadline(),
                    ));
                    let asked = self.request_store_document_here(nodes[0], true);
                    if !asked {
                        self.pending_document_attrs = None;
                    }
                    asked
                }
                MenuAction::MoveTo | MenuAction::MoveNodesTo(_) if !nodes.is_empty() => {
                    let ids = nodes
                        .into_iter()
                        .map(|n| koru_core::DocumentId::from_uuid(n.as_uuid()))
                        .collect();
                    self.open_move_to(ids)
                }
                MenuAction::ExportFormat(format) => {
                    let (documents, _) = self.split_documents(nodes);
                    if documents.is_empty() {
                        return false;
                    }
                    self.ask_pane(PaneRequest::ExportDocuments {
                        ids: documents,
                        format,
                    })
                }
                MenuAction::MoveToTrash if nodes.len() == 1 => self.queue_trash(nodes),
                MenuAction::MoveNodesToTrash(count) if count > 1 && count == nodes.len() => {
                    self.queue_trash(nodes)
                }
                _ => false,
            },
            MenuSubject::Files(files) => {
                if matches!(action, MenuAction::MoveToTrash if files.len() == 1)
                    || matches!(
                        action,
                        MenuAction::MoveFilesToTrash(count)
                            if count > 1 && count == files.len()
                    )
                {
                    return self.queue_trash(files);
                }
                if action == MenuAction::Rename && files.len() == 1 {
                    return self.start_file_rename(files[0]);
                }
                let files: Vec<_> = files
                    .into_iter()
                    .map(|id| koru_core::DocumentId::from_uuid(id.as_uuid()))
                    .collect();
                if files.is_empty() {
                    return false;
                }
                match action {
                    // *Add* and *Open* are the same ask: the store is
                    // idempotent, so a note another window made between the
                    // menu opening and the choice is simply opened.
                    MenuAction::AddNote | MenuAction::OpenNote if files.len() == 1 => {
                        self.ask_pane(PaneRequest::OpenFileNote(files[0]))
                    }
                    MenuAction::OpenFileInApp if files.len() == 1 => {
                        self.ask_pane(PaneRequest::OpenFile(files[0]))
                    }
                    MenuAction::OpenFileInApp => self.ask_pane(PaneRequest::OpenFiles(files)),
                    MenuAction::SaveFileAs if files.len() == 1 => {
                        self.ask_pane(PaneRequest::SaveFile(files[0]))
                    }
                    MenuAction::SaveFileAs => self.ask_pane(PaneRequest::SaveFiles(files)),
                    MenuAction::ViewExtractedText if files.len() == 1 => {
                        let workspace = self.current_workspace();
                        let existing = self.tabs().iter().position(|tab| {
                            matches!(&tab.view, TabView::Ocr(view) if view.file == files[0] && view.workspace == workspace)
                        });
                        if let Some(index) = existing {
                            self.select(index);
                        } else {
                            let tab = Tab::ocr(files[0], workspace);
                            self.tabs_mut().push(tab);
                            self.slides_mut().clear();
                            self.relayout();
                            self.select(self.tabs().len() - 1);
                        }
                        self.ask_pane(PaneRequest::InspectFileReading(files[0]))
                    }
                    // *Read all pages*, *Read again* (OCR Plan 3.2): the shell
                    // sends the request; the next menu does not offer it again
                    // until the Store says so.
                    MenuAction::ReadAllPages | MenuAction::ReadAgain | MenuAction::ForceOcr
                        if files.len() == 1 =>
                    {
                        use koru_workspace_host::reading_requests::{
                            ReadRequestKind, after_request,
                        };
                        let kind = if action == MenuAction::ReadAllPages {
                            ReadRequestKind::ReadAll
                        } else if action == MenuAction::ForceOcr {
                            ReadRequestKind::ForceOcr
                        } else {
                            ReadRequestKind::ReadAgain
                        };
                        if let Some(offers) = self.reading_offers.get_mut(&files[0]) {
                            *offers = after_request(*offers, kind);
                        }
                        self.ask_pane(PaneRequest::ReadRequest(
                            koru_workspace_host::reading_file::ReadingTarget::File(files[0]),
                            kind,
                        ))
                    }
                    _ => false,
                }
            }
            MenuSubject::Tasks { tasks, native } => match action {
                // A home each, opened by none: ten new tabs would bury the
                // page the gesture was made on. One alone opens, as one
                // task's own menu does.
                MenuAction::TaskCreateDocument => {
                    let landing = (native.len() > 1).then_some(Landing::Plain);
                    for (document, node) in native {
                        self.queue_task_command_landing(
                            koru_workspace_host::tasks::TaskCommand::CreateHome { document, node },
                            true,
                            landing.clone(),
                        );
                    }
                    true
                }
                MenuAction::TaskComplete | MenuAction::TaskReopen => {
                    let completed = matches!(action, MenuAction::TaskComplete);
                    for (document, node) in tasks {
                        self.queue_task_command(
                            koru_workspace_host::tasks::TaskCommand::Complete {
                                document,
                                node,
                                completed,
                            },
                            true,
                        );
                    }
                    true
                }
                MenuAction::TaskDue => self.each_tab_mut(|tab| match &mut tab.view {
                    TabView::Tasks(t) => t.open_due_picker_for(&tasks),
                    _ => false,
                }),
                MenuAction::TaskPriority => self.each_tab_mut(|tab| match &mut tab.view {
                    TabView::Tasks(t) => t.open_priority_picker_for(&tasks),
                    _ => false,
                }),
                MenuAction::TaskList => self.each_tab_mut(|tab| match &mut tab.view {
                    TabView::Tasks(t) => t.open_list_picker_for(&tasks),
                    _ => false,
                }),
                MenuAction::TaskRemove => self.ask_remove_tasks(tasks),
                _ => false,
            },
            MenuSubject::Task { document, node } => match action {
                MenuAction::TaskGoToOrigin => {
                    if let TabView::MiniApp(app) = self.active_view() {
                        app.request_document(document, Some(node));
                        true
                    } else {
                        self.open_task_node(document, node, true)
                    }
                }
                MenuAction::TaskGoToList => {
                    let list = self.task_row(document, node).and_then(|row| row.list);
                    list.is_some_and(|list| {
                        if let TabView::MiniApp(app) = self.active_view() {
                            app.select_tasks(crate::panes::explore::rail::RailTarget::List(list));
                            app.focus_region(crate::mini_app::Region::Tasks);
                            true
                        } else {
                            self.go_to_task_list(list)
                        }
                    })
                }
                MenuAction::TaskCreateDocument => {
                    self.queue_task_command(
                        koru_workspace_host::tasks::TaskCommand::CreateHome { document, node },
                        true,
                    );
                    true
                }
                MenuAction::TaskComplete | MenuAction::TaskReopen => {
                    // The row control's queue, so *Complete* from the menu and a
                    // click on the tick are one call rather than two that agree.
                    self.queue_task_command(
                        koru_workspace_host::tasks::TaskCommand::Complete {
                            document,
                            node,
                            completed: matches!(action, MenuAction::TaskComplete),
                        },
                        true,
                    );
                    true
                }
                // The seventh canonical command, through the one queue every
                // other Tasks write uses — so the row, the rail's numbers and
                // the wait all see it the way they see a tick.
                MenuAction::TaskPinToday | MenuAction::TaskUnpinToday => {
                    self.queue_task_command(
                        koru_workspace_host::tasks::TaskCommand::PinToday {
                            document,
                            node,
                            pinned: matches!(action, MenuAction::TaskPinToday),
                        },
                        true,
                    );
                    true
                }
                MenuAction::TaskDue => self.open_task_due_picker(document, node),
                MenuAction::TaskPriority => self.open_task_priority_picker(document, node),
                MenuAction::TaskList => self.open_task_list_picker(document, node),
                // The task's title becomes the objective's first line, and
                // the task's own row becomes the context.
                MenuAction::TaskDelegate => {
                    let title = self
                        .task_row(document, node)
                        .map(|row| row.title)
                        .unwrap_or_default();
                    self.begin_delegation(delegate::DelegationOrigin::TaskContextMenu {
                        task: delegate::TaskSubject {
                            document,
                            node,
                            title,
                        },
                    })
                }
                MenuAction::TaskRemove => self.ask_remove_from_tasks(document, node),
                _ => false,
            },
            // The rail's three verbs. Two of them are performed here and go up
            // to the shell on the next sweep; the third puts a question up and
            // performs nothing at all until it is answered.
            MenuSubject::RailTarget(target) => match action {
                MenuAction::RailOpenInNewTab => self.open_tasks_tab(target, true),
                _ => false,
            },
            // The page's `+`: both go up to the shell — the band's state is
            // the page record's, and files are the shell's to pick.
            MenuSubject::Page(page) => match action {
                MenuAction::PageDescription { shown } => {
                    self.list_edits
                        .push(koru_workspace_host::tasks::ListEdit::NoteShown {
                            page,
                            shown: !shown,
                        });
                    true
                }
                MenuAction::PageAttach => {
                    self.wants_page_attachment.push(page);
                    true
                }
                // The `@` list under the `+`, with a field of its own; its
                // pick is the page's request. Fed by `sync_link_picker`.
                MenuAction::PageAddExisting => {
                    let opened = match &mut self.tabs_mut().active_mut().view {
                        TabView::Tasks(t) => {
                            t.open_link_picker();
                            true
                        }
                        _ => false,
                    };
                    if opened {
                        self.sync_link_picker();
                    }
                    opened
                }
                _ => false,
            },
            // A file on a page: its own verbs are the Files row's, through
            // the same door; only *Remove attachment* is the page's.
            MenuSubject::PageAttachment { page, file } => match action {
                MenuAction::DetachFromPage => {
                    self.list_edits
                        .push(koru_workspace_host::tasks::ListEdit::Detach { page, file });
                    true
                }
                // A file's verbs are the Files row's, a document's the
                // library's: the kind is the listing's.
                other => {
                    let node = NodeId::from_uuid(file.as_uuid());
                    let subject = if self.linked_is_file(file) {
                        if !context_menu::page_attachment_items(self.local_attachment_note(file))
                            .contains(&other)
                        {
                            return false;
                        }
                        MenuSubject::Files(vec![node])
                    } else {
                        MenuSubject::Nodes(vec![node])
                    };
                    self.run_menu_action(subject, other)
                }
            },
            MenuSubject::List(id) => match action {
                MenuAction::RailOpenInNewTab => {
                    self.open_tasks_tab(crate::panes::explore::rail::RailTarget::List(id), true)
                }
                MenuAction::ListRename => self.begin_list_rename(id),
                MenuAction::ListNewInside => self.apply_tasks_rail(
                    crate::panes::explore::rail::TasksRailRequest::BeginNewList {
                        parent: Some(id),
                    },
                ),
                // Out to the top level, last: the menu's reading of dragging
                // the row between the top-level rows.
                MenuAction::ListMoveToTop => {
                    self.apply_tasks_rail(crate::panes::explore::rail::TasksRailRequest::MoveList {
                        ids: vec![id],
                        parent: None,
                        before: None,
                    })
                }
                MenuAction::ListSwatch(token) => self.apply_tasks_rail(
                    crate::panes::explore::rail::TasksRailRequest::RecolorList {
                        id,
                        color: token.to_owned(),
                    },
                ),
                MenuAction::ListDelete => self.ask_delete_list(id),
                // Opening a submenu is not an action; the hover path does it.
                MenuAction::ListColor => false,
                _ => false,
            },
            MenuSubject::Trashed(nodes) => match action {
                MenuAction::Restore => {
                    self.pending_restore = Some(nodes);
                    true
                }
                MenuAction::DeletePermanently => {
                    self.pending_delete_forever = Some((nodes, false));
                    true
                }
                _ => false,
            },
            MenuSubject::Trash => match action {
                MenuAction::EmptyTrash => {
                    self.pending_empty_trash = Some(false);
                    true
                }
                _ => false,
            },
            // The help popover (QUESTIONS.md E33). The card opens the What's
            // new tab; its button sends the update's first consent; the
            // changelog, the website and the socials open in the browser
            // through the shell's URI port, never from the view.
            MenuSubject::Help => match action {
                MenuAction::HelpSendFeedback => self.open_send_feedback_tab(),
                MenuAction::HelpStarOnGitHub => {
                    self.ask_pane(PaneRequest::OpenWebsite(crate::whatsnew::app_link(
                        "github", None,
                    )));
                    true
                }
                MenuAction::HelpSocial(social) => {
                    self.ask_pane(PaneRequest::OpenWebsite(crate::whatsnew::app_link(
                        match social {
                            context_menu::Social::X => "x",
                        },
                        None,
                    )));
                    true
                }
                _ => false,
            },
            // Straight to the shell, the same requests the four caption buttons
            // raised. A view holds no `Window`, so it asks and the shell performs
            // it inside this press — see [`ask_window`].
            MenuSubject::Window => match action {
                MenuAction::WindowAlwaysOnTop | MenuAction::WindowUnpinTop => {
                    self.ask_window(WindowRequest::TogglePin)
                }
                MenuAction::WindowTheme(preference) => {
                    theme::set_theme_preference(preference);
                    true
                }
                // Straight to the shell, which owns the transform, the step
                // and the bounds — the same line the Ctrl+= / Ctrl+- / Ctrl+0
                // chords reach.
                MenuAction::ZoomOut => self.ask_pane(PaneRequest::Zoom(ZoomIntent::Out)),
                MenuAction::ZoomIn => self.ask_pane(PaneRequest::Zoom(ZoomIntent::In)),
                MenuAction::ZoomActualSize => {
                    self.ask_pane(PaneRequest::Zoom(ZoomIntent::ActualSize))
                }
                MenuAction::HeaderSettings => self.open_settings_tab(),
                MenuAction::HeaderSupport => {
                    self.ask_pane(PaneRequest::OpenSupport);
                    true
                }
                MenuAction::HeaderUpdates => {
                    self.updates_modal = true;
                    self.updates_modal_outside_press = false;
                    true
                }
                MenuAction::HeaderStartRecording => self.open_recording_modal(),
                // Stop is the same toggle F9 is: one path, two gestures.
                MenuAction::HeaderStopRecording => self.toggle_recording(),
                MenuAction::WindowSnapLeft => self.ask_window(WindowRequest::Place(
                    snap::Placement::Half(snap::Side::Left),
                )),
                MenuAction::WindowSnapRight => self.ask_window(WindowRequest::Place(
                    snap::Placement::Half(snap::Side::Right),
                )),
                MenuAction::WindowResetPosition => {
                    self.ask_window(WindowRequest::Place(snap::Placement::Reset))
                }
                // Opening a submenu is not an action; the hover path does it.
                MenuAction::WindowArrange => false,
                _ => false,
            },
            MenuSubject::Document { document, title } => match action {
                MenuAction::OpenInChat => self.open_document_in_chat(document, title),
                _ => false,
            },
        }
    }

    /// **Open in chat**, from a page's `…`: a new Koru AI chat in a split
    /// to the right of the document's pane, the document already a chip in
    /// its composer, as `@` would put it there. The new pane takes the
    /// focus, so typing goes to the chat; the page stays open beside it.
    fn open_document_in_chat(&mut self, document: koru_core::DocumentId, title: String) -> bool {
        if !koru_features::ai() {
            return false;
        }
        let document = koru_store_core::DocumentId::from_uuid(document.as_uuid());
        let tab = Tab::ai_chat_on_document(document, title);
        let beside = self.panes.focused_path().clone();
        self.panes.split(&beside, panes::SplitDir::Right, tab);
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.slides_mut().clear();
        true
    }

    /// Open the window-menu button's menu, hanging from the button's bottom edge.
    ///
    /// [`MenuAnchor::ButtonRight`] rather than `Cursor`: the ⋮ button sits in
    /// the window's top-right corner, so a menu hanging right from it would
    /// immediately hit the edge and clamp to somewhere with no relationship to
    /// the button pressed. Its rows are built from this window's state now, and
    /// fixed — see `context_menu`'s header.
    fn open_window_menu(&mut self, button: Rect) -> bool {
        if self.support_only {
            // No menu in the support window; the slot is the pin, and the
            // press reaches it through `run_icon_action`. The hover path
            // lands here too and must open nothing.
            return false;
        }
        let mut m = ContextMenu::aligned(
            &mut self.engine,
            MenuSubject::Window,
            (button.x + button.w, button.y + button.h),
            context_menu::window_items(
                self.pinned,
                self.maximized,
                self.recording_lifecycle.is_some(),
            ),
            MenuAnchor::ButtonRight,
        );
        let enabled = self.enabled_items(&m);
        m.step(&enabled, 1);
        self.menu = Some(m);
        true
    }

    /// Keep an open window menu hanging off its `⋯` button after a zoom step.
    ///
    /// The anchor was captured in the viewport as it was, and zoom divides the
    /// viewport — so the button moves and a menu holding its old point walks
    /// away from it. Ordinarily that never happens while a menu is up; the
    /// menu's own zoom stepper is exactly the case where it does, on every
    /// press.
    fn follow_window_menu_button(&mut self) {
        if !self.window_menu_open() {
            return;
        }
        let Some(button) = self.window_menu_button().map(|control| control.rect()) else {
            return;
        };
        if let Some(menu) = self.menu.as_mut() {
            menu.set_anchor((button.x + button.w, button.y + button.h));
        }
    }

    /// Whether the caption's window-menu button is currently showing its menu.
    ///
    /// Asked by drawing (which glyph, and whether the hover is red) and by
    /// `mouse_down` (whether this press is a close rather than an open).
    fn window_menu_open(&self) -> bool {
        matches!(
            self.menu.as_ref().map(|m| &m.subject),
            Some(MenuSubject::Window)
        )
    }

    /// Open the submenu on row `i` of the open menu, if that row has one.
    ///
    /// **Prefer the right, fall back left.** Explore menus sit on the left of
    /// the window and need room to open outward; the caption window menu is
    /// often already against the right edge, where a right hang would clamp on
    /// top of the parent — so left is the fallback. See
    /// [`ContextMenu::as_submenu`].
    fn open_submenu(&mut self, i: usize) -> bool {
        if self.submenu.as_ref().is_some_and(|(at, _)| *at == i) {
            return false;
        }
        self.nested = None;
        let Some(parent) = self.menu.clone() else {
            return false;
        };
        let Some(items) = parent
            .items()
            .get(i)
            .copied()
            .and_then(context_menu::submenu)
        else {
            self.submenu = None;
            return true;
        };
        // Align the flyout with the row that owns it.  Aligning it with the
        // parent panel's top made a short submenu effectively unreachable when
        // it had to open to the left: the diagonal trip from a lower parent row
        // crossed an unrelated row first, which immediately closed the
        // flyout.  A row-aligned flyout has a continuous horizontal handoff on
        // either side of the parent.
        let row = parent.item_rect(self.viewport, i);
        // Same subject as the parent: the submenu only names the verb
        // (Markdown, Snap Left, …); the operands still live on the subject.
        let mut m = ContextMenu::as_submenu(
            &mut self.engine,
            parent.subject.clone(),
            row,
            items,
            self.viewport,
        );
        m.hover = None;
        self.submenu = Some((i, m));
        true
    }

    /// Open the nested flyout on row `i` of the open submenu, if that row has
    /// one — *Active ▸* under Shell or Agents.
    fn open_nested_submenu(&mut self, i: usize) -> bool {
        if self.nested.as_ref().is_some_and(|(at, _)| *at == i) {
            return false;
        }
        let Some((_, parent)) = self.submenu.clone() else {
            return false;
        };
        let Some(items) = parent
            .items()
            .get(i)
            .copied()
            .and_then(context_menu::submenu)
            .filter(|items| !items.is_empty())
        else {
            self.nested = None;
            return true;
        };
        let row = parent.item_rect(self.viewport, i);
        let mut m = ContextMenu::as_submenu(
            &mut self.engine,
            parent.subject.clone(),
            row,
            items,
            self.viewport,
        );
        m.hover = None;
        self.nested = Some((i, m));
        true
    }

    /// Whether a point is inside the open submenu's panel.
    fn in_submenu(&self, x: f32, y: f32) -> bool {
        self.submenu
            .as_ref()
            .is_some_and(|(_, m)| m.panel(self.viewport).contains(x, y))
    }

    /// Whether a point is inside the nested flyout hanging off the submenu.
    fn in_nested(&self, x: f32, y: f32) -> bool {
        self.nested
            .as_ref()
            .is_some_and(|(_, m)| m.panel(self.viewport).contains(x, y))
    }

    /// Whether nothing modal is up. **A hover must not open a menu over a dialog
    /// the user has been asked to answer** — a press cannot reach the button
    /// then, and hovering must not become the way round that.
    fn modal_free(&self) -> bool {
        self.error.is_none()
            && self.import_dialog.is_none()
            && self.confirm.is_none()
            && self.file_paste.is_none()
            && !self.workspace_controller.borrow().is_confirming()
            && self.new_document.is_none()
            && self.snapshot_prompt.is_none()
            && self.link_device.is_none()
            && self.workspace_icon.is_none()
            && self.workspace_rename.is_none()
            && !self.update_newer_modal_open()
            && !self.updates_modal
            && self.recording_modal.is_none()
            && !self.new_bot_open()
    }

    /// Open on hover, close when the pointer leaves both the button and the
    /// panel. Returns whether that changed anything.
    ///
    /// **The panel is not "outside".** It hangs directly under the button, so
    /// the walk from one to the other is continuous — a menu that closed the
    /// moment the pointer left the button would be unreachable.
    fn track_window_menu_hover(&mut self, x: f32, y: f32) -> bool {
        let button = self.window_menu_button();
        let on_button = button.is_some_and(|button| button.contains(x, y));
        // **The hover is recorded here, not by the general pass.** Both this
        // function and the "a menu is up, track its rows" branch return before
        // that pass runs, so leaving it to them meant the button never lit at
        // all — no neutral tint as a ⋮ button, and worse, **no red as an ✕**,
        // which is the one signal telling you the button now closes the window.
        let want = if on_button {
            Some(Hit::Window(CaptionAction::WindowMenu))
        } else if self.hover == Some(Hit::Window(CaptionAction::WindowMenu)) {
            // Onto a row, or away entirely: the ✕ stops promising a close that
            // is no longer what the pointer is standing on.
            None
        } else {
            self.hover
        };
        // Tracked as a change of its own, or the tint would not be painted
        // until something else happened to ask for a frame.
        let lit = self.hover != want;
        self.hover = want;
        if self.window_menu_open() {
            let panel = self.menu.as_ref().map(|m| m.panel(self.viewport));
            let in_panel = panel.is_some_and(|r| r.contains(x, y));
            // **The gap between the button and its panel is not "outside".**
            // The panel hangs a few pixels below the button, and crossing that
            // strip was closing the menu mid-reach — you had to be quick to get
            // there, which is not a thing an interface should ask. The corridor
            // spans both rects horizontally so a diagonal approach counts too.
            let in_corridor =
                panel
                    .zip(button.map(|button| button.rect()))
                    .is_some_and(|(p, b)| {
                        let left = p.x.min(b.x);
                        let right = (p.x + p.w).max(b.x + b.w);
                        let top = b.y + b.h;
                        x >= left && x <= right && y >= top && y <= p.y
                    });
            if !on_button
                && !in_panel
                && !in_corridor
                && !self.in_submenu(x, y)
                && !self.in_nested(x, y)
            {
                self.menu = None;
                self.submenu = None;
                self.nested = None;
                return true;
            }
            return lit;
        }
        if on_button && self.menu.is_none() && self.modal_free() {
            // **No pre-highlighted row.** `open_node_menu` steps to the first
            // enabled item because a keyboard user needs somewhere to start;
            // opening by hover, that would light a row the pointer is nowhere
            // near and hold it lit for as long as you stood still.
            self.open_window_menu(button.expect("on_button implies a button").rect());
            if let Some(m) = self.menu.as_mut() {
                m.hover = None;
            }
            return true;
        }
        lit
    }

    /// Open a library row's menu — from its `…`, or from a right-click.
    ///
    /// The `…` anchors the menu under the button; a right-click anchors it at
    /// the cursor. Same rule the workspace switcher's menu follows.
    fn open_node_menu(&mut self, nodes: Vec<NodeId>, at: (f32, f32), from_button: bool) -> bool {
        let align = if from_button {
            MenuAnchor::ButtonRight
        } else {
            MenuAnchor::Cursor
        };
        let count = nodes.len();
        let files = self.explore.navigator_mode() == crate::panes::explore::NavigatorMode::Files;
        // *Add note* versus *Open note* is decided now, once — the menu is
        // fixed at open time, so it reads the listing as it is this moment.
        // A multi-selection gets neither: a note attaches to one file.
        let note = if files && count == 1 {
            self.entries.as_ref().and_then(|entries| {
                entries
                    .iter()
                    .find(|entry| entry.id.as_uuid() == nodes[0].as_uuid())
                    .map(|entry| entry.note.is_some())
            })
        } else {
            None
        };
        // *Read all pages* and *Read again* (OCR Plan 3.2): from the Store's
        // last answer for the file, held here — nothing is fetched while the
        // menu opens. The shell is asked afresh, off this thread, and a
        // different answer corrects the menu in place (`set_reading_offers`).
        let single_file = (files && count == 1).then(|| nodes[0]);
        let offers = single_file.and_then(|node| {
            self.reading_offers
                .get(&koru_core::DocumentId::from_uuid(node.as_uuid()))
                .copied()
        });
        self.file_menu_opened = single_file.map(|node| (node, at, from_button));
        let mut m = ContextMenu::aligned(
            &mut self.engine,
            if files {
                MenuSubject::Files(nodes)
            } else {
                MenuSubject::Nodes(nodes)
            },
            at,
            if files {
                context_menu::explore_file_items(count, note, offers)
            } else {
                context_menu::node_items(count)
            },
            align,
        );
        let enabled = self.enabled_items(&m);
        m.step(&enabled, 1);
        self.menu = Some(m);
        if let Some(node) = single_file {
            self.ask_pane(PaneRequest::ReadingOffers(
                koru_workspace_host::reading_file::ReadingTarget::File(
                    koru_core::DocumentId::from_uuid(node.as_uuid()),
                ),
            ));
        }
        true
    }

    /// **The Store's answer for one file's reading** (OCR Plan 3.2): kept for
    /// the file's next menu, and — when a menu on that file is open and the
    /// answer changes what it offers — the menu is opened again where it was,
    /// with the corrected entries. They are the menu's last group, so every
    /// row above them stays where the pointer left it. Returns whether
    /// anything drawn changed.
    fn take_file_reading_offers(
        &mut self,
        file: koru_core::DocumentId,
        offers: Option<koru_workspace_host::reading_requests::ReadingOffers>,
    ) -> bool {
        let before = self.reading_offers.get(&file).copied();
        match offers {
            Some(offers) => {
                self.reading_offers.insert(file, offers);
            }
            None => {
                self.reading_offers.remove(&file);
            }
        }
        let entries = |offers| koru_workspace_host::reading_requests::entries(offers, false);
        if entries(before) == entries(offers) {
            return false;
        }
        let Some((node, at, from_button)) = self.file_menu_opened else {
            return false;
        };
        let open_on_it = node.as_uuid() == file.as_uuid()
            && self.submenu.is_none()
            && self
                .menu
                .as_ref()
                .is_some_and(|m| m.subject == MenuSubject::Files(vec![node]));
        if !open_on_it {
            return false;
        }
        // A row the pointer is on survives only when no row was taken away.
        let hover = self
            .menu
            .as_ref()
            .and_then(|m| m.hover)
            .filter(|_| entries(offers).len() >= entries(before).len());
        self.open_node_menu(vec![node], at, from_button);
        // The pointer's row is where it was: only rows below it can change.
        if let Some(m) = self.menu.as_mut() {
            m.hover = hover;
        }
        // Opening asked the shell again; one answer per opening is enough.
        self.pane_requests
            .retain(|request| !matches!(request, PaneRequest::ReadingOffers(_)));
        true
    }

    /// Record one or many explicit Trash requests in tree order. Menus and
    /// drag-to-Trash share this queue so confirmation, undo, tab closing and
    /// toasts still have one execution path in `drain_trash_all`.
    /// Route *Move to trash* to whichever bin the subject belongs in.
    ///
    /// **An Explore row's `NodeId` is a `DocumentId`'s bytes**, so the id alone
    /// cannot say which — the *list* can, and does: a row is a document exactly
    /// when it is one of `entries`. Exact rather than heuristic, since a
    /// colliding id would have to be a v4 uuid minted for a document in this
    /// very workspace.
    ///
    /// Getting this wrong is what made *Move to trash* do nothing: the ids went
    /// to `ws.trash(node)`, which looks for a node in the *open document*, found
    /// none, and failed in silence.
    ///
    /// A document goes to the shell, which owns the manifest. A node keeps the
    /// existing path, confirm and toast included. A mixed selection is not a
    /// thing the explore column can produce — its rows are all documents — so it
    /// is split rather than refused, and each half goes where it belongs.
    /// Split ids into the documents this workspace holds and everything else.
    ///
    /// **The library *and* the bin**, because a Trash row names a document that
    /// is by definition not in the library — a split that only consulted
    /// `entries` would call every trashed row an ordinary node and send it down
    /// a path that cannot find it.
    ///
    /// Exact rather than heuristic: a colliding id would have to be a v4 uuid
    /// minted for a document in this very workspace.
    pub(super) fn split_documents(
        &self,
        nodes: Vec<NodeId>,
    ) -> (Vec<koru_core::DocumentId>, Vec<NodeId>) {
        let known = |n: &NodeId| {
            let here = |list: &Option<Vec<koru_core::explore::ExploreEntry>>| {
                list.as_ref()
                    .is_some_and(|l| l.iter().any(|e| e.id.as_uuid() == n.as_uuid()))
            };
            here(&self.entries) || here(&self.trashed_documents)
        };
        let (documents, rest): (Vec<NodeId>, Vec<NodeId>) = nodes.into_iter().partition(known);
        (
            documents
                .into_iter()
                .map(|n| koru_core::DocumentId::from_uuid(n.as_uuid()))
                .collect(),
            rest,
        )
    }

    /// How many documents the armed drag is carrying, from the manifest when
    /// there is one.
    ///
    /// The explore column counts through the document *tree*, which store-backed
    /// holds no documents at all — so it answered for a shape that is not there.
    /// The count and the confirm come from one function so they cannot quote
    /// different numbers at each other.
    fn refresh_drag_item_count(&mut self, ws: &WorkspaceDoc) {
        let Some(entries) = self.entries.clone() else {
            self.explore.refresh_drag_item_count(ws);
            return;
        };
        let (roots, _) = self.split_documents(self.explore.dragged_roots());
        self.explore
            .set_drag_item_count(koru_core::explore::documents_moved(&roots, &entries));
    }

    fn queue_trash(&mut self, nodes: Vec<NodeId>) -> bool {
        // **One queue, whatever the subject is.** Documents used to be sent
        // straight to the shell from here, which skipped `drain_trash` — and
        // with it the undo toast that lives there. AGENTS.md already records why
        // every gesture goes through one drain; this is that rule, re-learned.
        // `drain_trash` decides which bin an id belongs in, because it is the
        // one that has the workspace.
        //
        // **The confirm is here, though, and asks once about the whole
        // gesture.** Per document it asked four times for one section with four
        // pages under it, and never at all for four pages selected side by side.
        // What somebody is agreeing to is how many documents are about to move.
        self.confirm_then_queue(nodes)
    }

    /// Ask before binning more than [`CONFIRM_ABOVE`] documents, then queue.
    ///
    /// [`CONFIRM_ABOVE`]: crate::mainview::trash::CONFIRM_ABOVE
    fn confirm_then_queue(&mut self, nodes: Vec<NodeId>) -> bool {
        let Some(entries) = self.entries.clone() else {
            return self.queue_trash_nodes(nodes);
        };
        let (documents, _) = self.split_documents(nodes.clone());
        let moving = koru_core::explore::documents_moved(&documents, &entries);
        if moving > crate::mainview::trash::CONFIRM_ABOVE {
            self.confirm = Some((
                koru_ui::Confirm::new(
                    format!("Move {moving} items to Trash?"),
                    "They will be moved together and can be restored from Trash.".to_owned(),
                    "Move to Trash",
                ),
                crate::mainview::trash::ConfirmSubject::TrashDocuments(nodes),
            ));
            return true;
        }
        self.trash_now(nodes)
    }

    /// Bin these, the question already settled.
    ///
    /// Documents go as a **set**; nodes keep the one-at-a-time queue, because a
    /// node's confirm is about that node while a document's was about the whole
    /// gesture.
    pub(super) fn trash_now(&mut self, nodes: Vec<NodeId>) -> bool {
        let (documents, rest) = self.split_documents(nodes);
        let mut acted = false;
        if !documents.is_empty() {
            acted |= self.trash_documents_now(documents);
        }
        if !rest.is_empty() {
            acted |= self.queue_trash_nodes(rest);
        }
        acted
    }

    /// Bin a whole set of documents: one ask, one toast, one Undo.
    ///
    /// **One of each, because the gesture was one.** Doing this per document
    /// gave each its own toast — so nine of them left an Undo that took back the
    /// last and abandoned eight — and, before `ask_pane` became a queue, nine
    /// asks of which only the last survived.
    fn trash_documents_now(&mut self, documents: Vec<koru_core::DocumentId>) -> bool {
        let entries = self.entries.clone().unwrap_or_default();
        let moving = koru_core::explore::documents_moved(&documents, &entries);
        let name = documents
            .first()
            .and_then(|id| entries.iter().find(|e| e.id == *id))
            .map(|e| {
                if e.title.is_empty() {
                    "Untitled".to_owned()
                } else {
                    e.title.clone()
                }
            })
            .unwrap_or_else(|| "Untitled".to_owned());

        let rows: Vec<NodeId> = documents
            .iter()
            .map(|id| NodeId::from_uuid(id.as_uuid()))
            .collect();
        self.ask_pane(koru_workspace_host::PaneRequest::TrashDocuments(documents));
        for node in &rows {
            // Remembered so the *In Trash* notice does not appear in the window
            // that did the binning (ADR-70). It is for a peer, not for you.
            self.trashed_here.insert(*node);
            self.close_tabs_showing_document(*node);
        }
        self.explore_stale = true;
        self.toast = Some((
            koru_ui::Toast::new(
                crate::mainview::trash::trashed_batch_message(&name, rows.len(), moving),
                Some("Undo"),
                std::time::Instant::now(),
            ),
            // **Every root, so Undo takes back everything it offered.** Only the
            // roots: a child restored on its own would come back beside its
            // parent rather than inside it, and restoring the parent brings it
            // anyway.
            ToastPayload::Restore(rows),
        ));
        true
    }

    /// Close tabs over a binned **document**, by its id rather than by a node.
    fn close_tabs_showing_document(&mut self, node: NodeId) {
        let id = koru_core::DocumentId::from_uuid(node.as_uuid());
        let doomed: Vec<usize> = (0..self.tabs().len())
            .rev()
            .filter(|&i| self.tabs().get(i).and_then(|t| t.document) == Some(id))
            .collect();
        for i in doomed {
            self.close(i);
        }
    }

    fn queue_trash_nodes(&mut self, nodes: Vec<NodeId>) -> bool {
        let mut nodes = nodes.into_iter();
        self.pending_trash = nodes.next().map(|id| (id, false));
        self.trash_queue.extend(nodes);
        self.pending_trash.is_some()
    }

    /// The keys an open context menu answers to. Only these four are taken; any
    /// other key is ignored here (returns `true`) but still swallowed by the
    /// guard in [`key`](View::key), so typing does not reach the view behind the
    /// menu. `Esc` always closes; the arrows move between enabled items,
    /// skipping dimmed ones and wrapping; `Enter` runs the highlighted one.
    fn menu_key(&mut self, key: &Key) -> bool {
        use winit::keyboard::NamedKey;
        let Some(menu) = self.menu.clone() else {
            return false;
        };
        // **While a nested flyout is open the keys are its own.** Esc/Left
        // back out one level, the same rule the first submenu follows.
        if let Some((at, nested)) = self.nested.clone() {
            let enabled = self.enabled_items(&nested);
            return match key {
                Key::Named(NamedKey::Escape) | Key::Named(NamedKey::ArrowLeft) => {
                    self.nested = None;
                    if let Some((_, m)) = self.submenu.as_mut() {
                        m.hover = Some(at);
                    }
                    true
                }
                Key::Named(NamedKey::ArrowDown) | Key::Named(NamedKey::ArrowUp) => {
                    let delta = if matches!(key, Key::Named(NamedKey::ArrowDown)) {
                        1
                    } else {
                        -1
                    };
                    if let Some((_, m)) = self.nested.as_mut() {
                        m.step(&enabled, delta);
                    }
                    true
                }
                Key::Named(NamedKey::Enter) => {
                    if let Some(i) = nested.hover.filter(|&i| enabled.get(i) == Some(&true)) {
                        let action = nested.items()[i];
                        self.nested = None;
                        self.submenu = None;
                        self.menu = None;
                        self.run_menu_action(nested.subject, action);
                    }
                    true
                }
                _ => true,
            };
        }
        // **While a submenu is open the keys are its own.** Anything else would
        // move the highlight in a list the pointer is no longer looking at.
        if let Some((at, sub)) = self.submenu.clone() {
            let enabled = self.enabled_items(&sub);
            // A directional submenu — Move's Top/Right/Bottom/Left — picks its
            // arm with the matching arrow, so the arrow that names a side
            // chooses it rather than stepping the highlight.
            if let Some(side) = match key {
                Key::Named(NamedKey::ArrowUp) => Some(koru_editor::SplitSide::Up),
                Key::Named(NamedKey::ArrowRight) => Some(koru_editor::SplitSide::Right),
                Key::Named(NamedKey::ArrowDown) => Some(koru_editor::SplitSide::Down),
                Key::Named(NamedKey::ArrowLeft) => Some(koru_editor::SplitSide::Left),
                _ => None,
            } && let Some(i) = sub
                .items()
                .iter()
                .position(|a| *a == MenuAction::MoveToSplit(side))
                .filter(|&i| enabled.get(i) == Some(&true))
            {
                let action = sub.items()[i];
                self.nested = None;
                self.submenu = None;
                self.menu = None;
                self.run_menu_action(sub.subject, action);
                return true;
            }
            return match key {
                // Esc and Left back out one level, leaving the parent standing
                // with its own row still highlighted — the same "one Esc, one
                // level" rule the menu already follows against the popover.
                Key::Named(NamedKey::Escape) | Key::Named(NamedKey::ArrowLeft) => {
                    self.nested = None;
                    self.submenu = None;
                    if let Some(m) = self.menu.as_mut() {
                        m.hover = Some(at);
                    }
                    true
                }
                Key::Named(NamedKey::ArrowDown) | Key::Named(NamedKey::ArrowUp) => {
                    let delta = if matches!(key, Key::Named(NamedKey::ArrowDown)) {
                        1
                    } else {
                        -1
                    };
                    self.nested = None;
                    if let Some((_, m)) = self.submenu.as_mut() {
                        m.step(&enabled, delta);
                    }
                    true
                }
                Key::Named(NamedKey::ArrowRight) => {
                    if let Some(i) = sub.hover {
                        self.open_nested_submenu(i);
                        if let Some((_, m)) = self.nested.as_mut() {
                            let inner: Vec<bool> =
                                m.items().iter().map(|a| a.selectable()).collect();
                            m.step(&inner, 1);
                        }
                    }
                    true
                }
                Key::Named(NamedKey::Enter) => {
                    if let Some(i) = sub.hover.filter(|&i| enabled.get(i) == Some(&true)) {
                        let action = sub.items()[i];
                        if context_menu::submenu(action).is_some() {
                            self.open_nested_submenu(i);
                            if let Some((_, m)) = self.nested.as_mut() {
                                let inner: Vec<bool> =
                                    m.items().iter().map(|a| a.selectable()).collect();
                                m.step(&inner, 1);
                            }
                            return true;
                        }
                        self.nested = None;
                        self.submenu = None;
                        self.menu = None;
                        self.run_menu_action(sub.subject, action);
                    }
                    true
                }
                _ => true,
            };
        }
        let enabled = self.enabled_items(&menu);
        // A plain letter chooses the row whose mnemonic it underlines, the way
        // the launcher's letters do — so Ctrl+T, then D, opens Documents.
        if let Key::Character(c) = key
            && let Some(letter) = c.chars().next().filter(|ch| ch.is_ascii_alphabetic())
        {
            let letter = letter.to_ascii_lowercase();
            let matched = menu
                .items()
                .iter()
                .position(|action| {
                    action
                        .mnemonic()
                        .is_some_and(|m| m.to_ascii_lowercase() == letter)
                })
                .filter(|&i| enabled.get(i).copied().unwrap_or(false));
            if let Some(i) = matched {
                let action = menu.items()[i];
                if context_menu::submenu(action).is_some() {
                    self.open_submenu(i);
                    if let Some((_, m)) = self.submenu.as_mut() {
                        let inner: Vec<bool> = m.items().iter().map(|a| a.selectable()).collect();
                        m.step(&inner, 1);
                    }
                    return true;
                }
                self.menu = None;
                self.run_menu_action(menu.subject, action);
            }
            return true;
        }
        match key {
            Key::Named(NamedKey::Escape) => {
                // **Only the menu.** A menu opened over the switcher leaves it
                // standing, so the first Esc puts you back where you were rather
                // than dismissing both and losing your place in the list.
                self.menu = None;
                self.submenu = None;
                self.nested = None;
                true
            }
            Key::Named(NamedKey::ArrowDown) | Key::Named(NamedKey::ArrowUp) => {
                let delta = if matches!(key, Key::Named(NamedKey::ArrowDown)) {
                    1
                } else {
                    -1
                };
                if let Some(m) = self.menu.as_mut() {
                    m.step(&enabled, delta);
                }
                true
            }
            // Right enters the submenu on the highlighted row, landing on its
            // first item — the mirror of Left backing out of one.
            Key::Named(NamedKey::ArrowRight) => {
                if let Some(i) = menu.hover {
                    self.open_submenu(i);
                    if let Some((_, m)) = self.submenu.as_mut() {
                        let inner: Vec<bool> = m.items().iter().map(|a| a.selectable()).collect();
                        m.step(&inner, 1);
                    }
                }
                true
            }
            Key::Named(NamedKey::Enter) => {
                // Enter on a row that owns a submenu opens it rather than doing
                // nothing, which is what "it has no action" would otherwise mean.
                if let Some(i) = menu.hover.filter(|&i| enabled.get(i) == Some(&true)) {
                    let action = menu.items()[i];
                    if context_menu::submenu(action).is_some() {
                        self.open_submenu(i);
                        if let Some((_, m)) = self.submenu.as_mut() {
                            let inner: Vec<bool> =
                                m.items().iter().map(|a| a.selectable()).collect();
                            m.step(&inner, 1);
                        }
                        return true;
                    }
                    self.menu = None;
                    self.run_menu_action(menu.subject, action);
                }
                true
            }
            _ => true,
        }
    }

    /// The workspaces this window knows about, as the shell last described them.
    ///
    /// A **cache** of a document another process also writes, refreshed on a
    /// poll — which is why anything derived from it is keyed by `WorkspaceId`
    /// and re-read rather than remembered.
    fn workspaces(&self) -> &[WorkspaceEntry] {
        self.pane_context.as_ref().map_or(&[], |(_, _, w, _)| w)
    }

    fn profiles(&self) -> &[ProfileSummary] {
        self.pane_context.as_ref().map_or(&[], |(p, _, _, _)| p)
    }

    /// The artifacts column's own pass: which workspace it is about, the
    /// clock its relative times read against, and whatever its reader
    /// answered.
    ///
    /// **Only while it is showing.** A column nobody is looking at asks the
    /// gateway for nothing and polls nothing — which is what *hidden and
    /// idle surfaces do no timer-driven work* means for a surface that owns
    /// a reader.
    fn maintain_artifacts(&mut self) -> bool {
        if !self.explore.showing_artifacts() {
            return false;
        }
        self.explore.start_artifacts(crate::search::gateway_root());
        let workspace = self
            .current_workspace()
            .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()));
        let now = epoch_millis();
        let surface = self.explore.artifacts_mut();
        surface.set_now(now);
        let asked = surface.set_workspace(workspace);
        let answered = surface.poll();
        // **The column asks; this window opens** (ADR-369). Which tab strip
        // a document lands in was never a column's to decide, and the tab it
        // lands in is the one primitive every surface that names a result
        // reaches.
        let opened = match self.explore.artifacts_mut().take_wants_open() {
            Some(artifact) => self.open_artifact_tab(artifact),
            None => false,
        };
        asked || answered || opened
    }

    /// **The Bots roster's own pass** (Bots P1.8): which workspace it is
    /// about and whatever its link answered.
    ///
    /// **Only while it is showing**, as the artifacts column's: a roster
    /// nobody is looking at asks the Bot service for nothing and folds
    /// nothing. Its link starts the first time it is shown.
    fn maintain_bots(&mut self) -> bool {
        let navigation_changed = self.maintain_bot_roster_actions();
        if !self.explore.showing_bots() {
            return navigation_changed;
        }
        self.explore.start_bots(crate::search::gateway_root());
        let workspace = self
            .current_workspace()
            .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()));
        let roster = self.explore.bots_mut();
        let moved = roster.set_workspace(workspace);
        let mut changed = roster.maintain() || moved;
        // **An Unarchive from the Archived filter** (S14): the Bot's tab
        // and the Trash read what holds it now.
        for done in self.explore.bots_mut().take_finished() {
            self.bot_trash.owe_refresh();
            // Every tab of the Bot, not only the one in front.
            self.bot_moved_elsewhere(done.bot);
            self.bot_routines_restored(done.bot, &done.routines);
            changed = true;
        }
        // **A Retry or an Abandon from the Unfinished group**: a create tab
        // holding that creation reads it again and follows what was done
        // here, rather than go on offering Retry and Abandon (the second
        // window run's finding 3d).
        for request in self.explore.bots_mut().take_creations_moved() {
            changed |= self.creation_moved_elsewhere(request);
        }
        // **The roster asks; this window opens** — the Bot's tab, or the one
        // already on its conversation (Bots P1.8 S4).
        let opened = match self.explore.bots_mut().take_wants_open() {
            Some(bot) => self.open_bot_tab(bot),
            None => false,
        };
        // A running or Needs-you sub-row (S10): that conversation, in its
        // Bot's tab. Every conversation the activity read names is the
        // Bot's, which the window now knows wherever else it is opened.
        let roster = self.explore.bots();
        for entry in roster.activity() {
            if let Some(bot) = roster.bots().iter().find(|b| b.id == entry.bot_id) {
                self.bot_labels
                    .learn_bot(entry.chat_id, entry.bot_id, &bot.name);
            }
        }
        // **Creating one** (S8): the empty state's *Create a bot*; an
        // Unfinished row's Abandon, asked first; a page an abandoned
        // creation left, opened as an ordinary page.
        let created = self.explore.bots_mut().take_wants_create()
            && self.open_new_bot_dialog(new_bot::Opener::Elsewhere);
        let asked = match self.explore.bots_mut().take_abandon_ask() {
            Some((request, name)) => {
                self.ask_abandon_creation(name, trash::AbandonFrom::Roster(request))
            }
            None => false,
        };
        // *Pause all Bots* (M8) asks first.
        let asked =
            asked || (self.explore.bots_mut().take_team_pause_ask() && self.ask_pause_all_bots());
        let page = match self.explore.bots_mut().take_open_page() {
            Some(page) => self.open_document_target(
                koru_editor::trigger::DocumentTarget {
                    document: koru_core::DocumentId::from_uuid(page.document.as_uuid()),
                    node: None,
                },
                koru_editor::OpenWhere::NewTab,
            ),
            None => false,
        };
        changed || opened || created || asked || page || navigation_changed
    }

    /// **The Chats view's own pass** (AGENTUX I5).
    ///
    /// Every chat surface in this window — the right-hand pane and each AI
    /// chat tab — says when the chat list changed (a chat made, renamed,
    /// deleted, re-pointed, answered). Draining them is a flag each, so it
    /// happens whether or not the view is showing, and the view is asked to
    /// refresh only when it is: **told, never polled**.
    fn maintain_chats(&mut self) -> (bool, bool) {
        // A completed reply may dispatch queued input during step_chats.
        self.sync_mini_app_refinement_target();
        // Which chats work, wait or hold something unseen (D83), before the
        // Chats view is asked again below.
        let (status_structural, status_frame_tick) = self.maintain_chat_status_detail();
        let step_changed = self.step_chats();
        let elsewhere = self.open_chats_elsewhere();
        let mini_apps_changed = self.open_pending_mini_apps();
        let mut list_changed = self.ai_chat.take_chat_list_changed();
        let mut relabeled = false;
        for (_, group) in self.panes.iter_groups_mut() {
            let mut group_relabeled = false;
            for tab in group.tabs_mut().iter_mut() {
                // **A chat tab wears its chat** (D22): the label and mark
                // follow a start, an automatic title, a rename and a reseat.
                // Read here, on the pass every chat's news already arrives
                // on, and a comparison of a few strings until one moves.
                group_relabeled |= tab.refresh_ai_chat_face();
                let moved = tab
                    .view
                    .chat_view_mut()
                    .is_some_and(|view| view.take_chat_list_changed());
                list_changed |= moved;
                // **A Bot's conversation renamed itself** — by hand, or from
                // its first message, as an ordinary chat does: its tab's
                // list reads again to show the title.
                if moved && let TabView::Bot(view) = &mut tab.view {
                    view.conversation_list_moved();
                }
            }
            // Its own strip, whichever column it is in: the window-level
            // `mark_tab_widths_stale` reaches only the focused one.
            if group_relabeled {
                group.mark_widths_stale();
                relabeled = true;
            }
        }
        // A Bot tab wears its Bot's name, and says its home by name.
        relabeled |= self.refresh_bot_tabs();
        let mut changed =
            relabeled || status_structural || step_changed || elsewhere || mini_apps_changed;
        if !self.explore.showing_chats() {
            return (changed, status_frame_tick);
        }
        self.explore.start_chats(crate::search::gateway_root());
        // The open chat wears the card: the AI chat tab in front, if one is.
        let current = self.tabs().active_tab().view.chat_id();
        let surface = self.explore.chats_mut();
        surface.set_now(epoch_millis());
        changed |= surface.set_current(current);
        if list_changed {
            surface.refresh();
        }
        changed |= surface.poll();
        // A chat this view deleted is gone from every tab that showed it:
        // a tab over a deleted chat would answer its next message with an
        // error about something the person already chose to remove.
        for chat in self.explore.chats_mut().take_deleted_chats() {
            changed |= self.close_ai_chat_tabs(chat);
            chat_status::forget(chat);
        }
        (changed, status_frame_tick)
    }

    /// **The window's profile reaches every chat surface it holds** (AI
    /// schema 13, koru-ai D120): the side pane, each chat tab, the Chats
    /// view, and — through [`crate::ai_chat_view::set_window_profile`] — a
    /// chat tab made later. Each lists that profile's chats alone, makes a
    /// new chat in it, and shows no chat of another; switching profile
    /// switches every list at once.
    fn adopt_chat_profile(&mut self, profile: ProfileId) {
        let profile = Some(koru_ai_ui::ProfileId::from_uuid(profile.as_uuid()));
        crate::ai_chat_view::set_window_profile(profile);
        self.ai_chat.set_profile(profile);
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let Some(view) = tab.view.chat_view_mut() {
                    view.set_profile(profile);
                }
            }
        }
        self.explore.chats_mut().set_profile(profile);
    }

    /// **A chat of another profile opens in a window of that profile** (AI
    /// schema 13): a link in a reply, a hit, or a tab saved before chats had
    /// a profile asked a surface here to show one, and it would not. The
    /// tab that was opened only for it closes, and the Agent is asked to
    /// open it in the most recent window of its profile — or a new one.
    fn open_chats_elsewhere(&mut self) -> bool {
        let mut asked = Vec::new();
        if let Some(chat) = self.ai_chat.take_wants_open_elsewhere() {
            asked.push(chat);
        }
        let mut emptied = Vec::new();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let Some(view) = tab.view.chat_view_mut()
                    && let Some(chat) = view.take_wants_open_elsewhere()
                {
                    asked.push(chat);
                    if view.chat_id().is_none() {
                        emptied.push(tab.id);
                    }
                }
            }
        }
        if asked.is_empty() {
            return false;
        }
        // In the group in front, where the open was asked; a tab elsewhere
        // stays, a new chat.
        let doomed: Vec<usize> = (0..self.tabs().len())
            .rev()
            .filter(|&i| {
                self.tabs()
                    .get(i)
                    .is_some_and(|tab| emptied.contains(&tab.id))
            })
            .collect();
        for i in doomed {
            self.close(i);
        }
        for chat in asked {
            self.ask_pane(PaneRequest::OpenChatElsewhere {
                chat: chat.chat.to_string(),
                block: chat.block.map(|block| block.to_string()),
                profile: chat.profile.to_storage(),
            });
        }
        true
    }

    /// **`Ctrl+Shift+↑`/`↓` in a chat** (koru-ai D87): the chat above or
    /// below in the Chats list as it is shown — Pinned first, then by
    /// activity — opened the way choosing its row opens it. The navigator's
    /// list when it has one; else the list the asking surface last read,
    /// in the same order. At either end nothing moves.
    fn step_chats(&mut self) -> bool {
        if let Some(stepped) = self.step_bots() {
            return stepped;
        }
        let mut asked: Option<(
            koru_ai_ui::ChatId,
            koru_chats_ui::ChatStep,
            Vec<koru_chats_ui::Chat>,
        )> = None;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::AiChat(view) = &mut tab.view
                    && let Some(step) = view.take_wants_chat_step()
                    && let Some(chat) = view.chat_id()
                {
                    asked = Some((chat, step, view.listed_chats().to_vec()));
                }
            }
        }
        if let Some(step) = self.ai_chat.take_wants_chat_step()
            && let Some(chat) = self.ai_chat.current_chat_id()
        {
            asked = Some((chat, step, self.ai_chat.listed_chats().to_vec()));
        }
        let Some((current, step, mut fallback)) = asked else {
            return false;
        };
        let shown = self.explore.chats_mut().chats();
        let target = if shown.iter().any(|chat| chat.id == current) {
            step.from(shown, current)
        } else {
            koru_chats_ui::sort_for_list(&mut fallback);
            step.from(&fallback, current)
        };
        target.is_some_and(|chat| self.open_ai_chat_tab_for(chat))
    }

    /// **`Ctrl+Shift+↑`/`↓` in a Bot's chat** (Steven, 2026-11-25:
    /// "ctrl + shift + up should allow me to move up and down between
    /// bots"): the Bot above or below in the Bots list, opened as pressing
    /// its row opens it. `None` when no Bot's chat asked; `Some(false)` at
    /// either end of the list.
    fn step_bots(&mut self) -> Option<bool> {
        let mut asked = None;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::Bot(view) = &mut tab.view
                    && let Some(bot) = view.bot()
                    && let Some(step) = view
                        .conversation_mut()
                        .and_then(|chat| chat.take_wants_chat_step())
                {
                    asked = Some((bot, step));
                }
            }
        }
        let (bot, step) = asked?;
        let roster = self.explore.bots_mut();
        let rows = roster.bots();
        let at = rows.iter().position(|row| row.id == bot)?;
        let target = match step {
            koru_chats_ui::ChatStep::Previous => at.checked_sub(1),
            koru_chats_ui::ChatStep::Next => Some(at + 1),
        }
        .and_then(|index| rows.get(index))
        .map(|row| row.id);
        Some(target.is_some_and(|target| roster.ask_open(target)))
    }

    /// Close every AI chat tab in this window seated on `chat`. Back to
    /// front, so closing one does not renumber the next.
    ///
    /// The `AiChat` arm only, not [`TabView::chat_view`]: this answers the
    /// Chats view's ordinary delete, and a chat a container embeds is
    /// removed through that container's own owner, never closed by it.
    fn close_ai_chat_tabs(&mut self, chat: koru_ai_ui::ChatId) -> bool {
        let doomed: Vec<usize> = (0..self.tabs().len())
            .rev()
            .filter(|&i| {
                matches!(&self.tabs().get(i).map(|tab| &tab.view),
                    Some(TabView::AiChat(view)) if view.chat_id() == Some(chat))
            })
            .collect();
        let closed = !doomed.is_empty();
        for i in doomed {
            self.close(i);
        }
        closed
    }

    /// Put the deletion question up for one chat. **Nothing is sent here** —
    /// the Chats view sends the delete on *yes*, through `settle_confirm`,
    /// which is what makes the dialog the one door. The title is the chat's
    /// own: shown, never logged.
    /// Ask before deleting one chat or the pick (the review's note): one is
    /// named, several are counted, and a yes deletes each.
    fn ask_delete_chats(&mut self, chats: Vec<koru_ai_ui::ChatId>) -> bool {
        let Some(&first) = chats.first() else {
            return false;
        };
        let lang = crate::format::lang();
        let (title, body, verb) = if chats.len() == 1 {
            let name = self
                .explore
                .chats_mut()
                .chats()
                .iter()
                .find(|candidate| candidate.id == first)
                .map(|candidate| koru_chats_ui::text::title(lang, candidate).to_owned())
                .unwrap_or_default();
            (
                koru_i18n::t(lang, koru_i18n::Key::ChatsDeleteTitle).to_owned(),
                koru_i18n::fill(
                    koru_i18n::t(lang, koru_i18n::Key::ChatsDeleteBody),
                    &[&name],
                ),
                koru_i18n::t(lang, koru_i18n::Key::ChatsDelete).to_owned(),
            )
        } else {
            let count = koru_i18n::number::decimal(lang, chats.len() as u64);
            let verb = koru_i18n::fill(
                koru_i18n::t(lang, koru_i18n::Key::ChatsDeleteMany),
                &[&count],
            );
            (
                format!("{verb}?"),
                koru_i18n::fill(
                    koru_i18n::t(lang, koru_i18n::Key::ChatsDeleteManyBody),
                    &[&count],
                ),
                verb,
            )
        };
        self.confirm = Some((
            koru_ui::Confirm::new(title, body, verb),
            trash::ConfirmSubject::DeleteChats(chats),
        ));
        true
    }

    /// A chat row's menu — its right-click and its ⋯ (D86): *Rename…* and
    /// *Pin* or *Unpin* for one chat, then *Delete chat*.
    fn open_chat_menu(&mut self, chats: Vec<koru_ai_ui::ChatId>, at: (f32, f32)) -> bool {
        // The row counts the pick, the way *Delete run* does.
        context_menu::set_chat_delete_count(chats.len());
        let pinned = match chats.as_slice() {
            [chat] => self.explore.chats_mut().is_pinned(*chat),
            _ => false,
        };
        let items = context_menu::ai_chat_items(chats.len(), pinned);
        let mut menu = ContextMenu::new(&mut self.engine, MenuSubject::AiChat { chats }, at, items);
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        self.menu = Some(menu);
        true
    }

    /// **Pin a chat, or unpin it** (D80, D86) — the row's pin and the menu's
    /// *Pin*/*Unpin*. The Chats view moves the row at once; the pin is sent
    /// through an AI chat tab on the chat, else the side pane's surface,
    /// the way a rename is, and the listing it changes confirms it.
    fn pin_ai_chat(&mut self, chat: koru_ai_ui::ChatId, pinned: bool) -> bool {
        self.explore
            .chats_mut()
            .set_pinned(chat, pinned, epoch_millis());
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::AiChat(view) = &mut tab.view
                    && view.chat_id() == Some(chat)
                {
                    view.pin_chat(chat, pinned);
                    return true;
                }
            }
        }
        self.ai_chat.activate();
        self.ai_chat.pin_chat(chat, pinned);
        true
    }

    /// **Rename a chat in its Chats row** — the menu's *Rename…* and `F2`.
    /// The same inline field a file or a schedule is renamed in, over the
    /// row's title (`workspace_rename_row`).
    fn start_chat_rename(&mut self, chat: koru_ai_ui::ChatId) -> bool {
        let Some(title) = self
            .explore
            .chats_mut()
            .chats()
            .iter()
            .find(|candidate| candidate.id == chat)
            .map(|candidate| candidate.title.clone())
        else {
            return false;
        };
        self.workspace_rename = Some(WorkspaceRename::for_chat(&mut self.engine, chat, &title));
        true
    }

    /// Whether the Bot tab in front has the keyboard in its conversation
    /// list.
    fn bot_list_holds_keyboard(&self) -> bool {
        matches!(&self.tabs().active_tab().view,
            TabView::Bot(view) if view.focus() == Some(crate::bots::view::list::CONVERSATION_LIST))
    }

    /// **`F2` over the Bot tab in front**: its row under the pointer, else
    /// the one its list's keyboard is on. `None` when there is no such row,
    /// so `F2` goes on to mean what it means elsewhere; `Some` when it was
    /// answered — the field opened, or the row's refusal said.
    fn start_bot_chat_rename_here(&mut self) -> Option<bool> {
        let at = self.focused_view_rect();
        let (px, py) = self.pointer;
        let pointer = at.contains(px, py).then(|| (px - at.x, py - at.y));
        let asking = self.tabs_mut().active_mut();
        let tab = asking.id;
        let TabView::Bot(view) = &mut asking.view else {
            return None;
        };
        let bot = view.bot()?;
        let chat = view.rename_target(pointer)?;
        Some(self.start_bot_chat_rename(bot, tab, chat))
    }

    /// **Rename a Bot's conversation in its row** — the row menu's
    /// *Rename…* and `F2`: the same inline field an ordinary chat is renamed
    /// in, over the row the Bot tab's list draws. Refused in the owner's own
    /// sentence, under the list, while the Bot is archived or in Trash, the
    /// conversation is in Trash, or an operation holds the Bot.
    fn start_bot_chat_rename(
        &mut self,
        bot: koru_ai_core::bots::BotId,
        tab: u64,
        chat: koru_ai_ui::ChatId,
    ) -> bool {
        let Some(view) = self.asking_bot_tab_mut(tab, bot) else {
            return self.say_asking_tab_gone();
        };
        if let Some(refused) = view.rename_refusal(chat) {
            view.say_list_notice(refused);
            return true;
        }
        let Some(title) = view.rename_start(chat) else {
            return false;
        };
        self.workspace_rename = Some(WorkspaceRename::for_bot_chat(
            &mut self.engine,
            tab,
            bot,
            chat,
            &title,
        ));
        true
    }

    /// Send a chat's new title through the chat surface's rename command —
    /// the one the chat's title row used. **An AI chat tab on the chat
    /// first**, so its tab takes the name; else the side pane's surface,
    /// started if it has not been, the way the `+` menu starts it to list
    /// chats. Either one tells the Chats view to refresh when it lands.
    /// An empty or unchanged title renames nothing.
    fn rename_ai_chat(&mut self, chat: koru_ai_ui::ChatId, title: &str) -> bool {
        let title = title.trim();
        let unchanged = self
            .explore
            .chats_mut()
            .chats()
            .iter()
            .any(|candidate| candidate.id == chat && candidate.title == title);
        if title.is_empty() || unchanged {
            return true;
        }
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::AiChat(view) = &mut tab.view
                    && view.chat_id() == Some(chat)
                {
                    return view.rename_chat(chat, title);
                }
            }
        }
        self.ai_chat.activate();
        self.ai_chat.rename_chat(chat, title)
    }

    /// The workspace this window is showing.
    fn current_workspace(&self) -> Option<WorkspaceId> {
        self.pane_context.as_ref().and_then(|(_, _, _, id)| *id)
    }

    /// Whether `(x, y)` is inside the switcher popover.
    ///
    /// Three call sites needed this — `mouse_down`, `mouse_move` and
    /// `context_menu` — and the third was written without it, which is exactly
    /// the drift a fourth hand-rolled copy would repeat.
    fn popover_hit(&self, x: f32, y: f32) -> bool {
        self.explore
            .popover_contains(self.explore_popover_area(), self.viewport, x, y)
    }

    /// Begin renaming a workspace in place — over its Manage row, where the
    /// field goes (`workspace_rename_row`).
    fn start_workspace_rename(&mut self, id: WorkspaceId) -> bool {
        let Some(facts) = self.workspace_facts(id) else {
            return false;
        };
        // The field is drawn over the row of whichever list shows the
        // workspace (`workspace_rename_row`). Started where no list does —
        // the floor chip's menu, a Manage tab on another Profile — it had
        // nowhere to go and nothing appeared (E41). So the Manage tab is
        // opened on the workspace's Profile first, scrolled to its
        // Workspaces, the way the lifecycle verbs reach their controller.
        let on_the_page = self
            .explore
            .popover_workspace_rect(self.explore_popover_area(), self.viewport, id)
            .is_some();
        let on_a_manage_row = matches!(
            &self.tabs().active_tab().view,
            TabView::Settings(view) if view.manage_visible() && view.manage.workspace_name_rect(id).is_some()
        );
        if !on_the_page && !on_a_manage_row {
            self.open_manage_workspaces(facts.owner);
        }
        self.workspace_rename = Some(WorkspaceRename::new(&mut self.engine, id, &facts.name));
        true
    }

    fn start_profile_rename(&mut self, id: ProfileId) -> bool {
        let Some(name) = self
            .profiles()
            .iter()
            .find(|profile| profile.id == id)
            .map(|profile| profile.name.clone())
        else {
            return false;
        };
        self.workspace_rename = Some(WorkspaceRename::for_profile(&mut self.engine, id, &name));
        true
    }

    /// Where the field is drawn, which is the row's name column — **in whichever
    /// list is showing that workspace**.
    ///
    /// The switcher first, because it floats over the manager; then the manager
    /// tab's own row, translated out of the view's coordinates into the window's.
    /// One field serving both is what stops the manager growing a second inline
    /// editor with its own idea of what an acceptable name is.
    fn workspace_rename_row(&self) -> Option<Rect> {
        let target = self.workspace_rename.as_ref()?.target;
        match target {
            RenameTarget::Workspace(id) => {
                if let Some(r) = self.explore.popover_workspace_rect(
                    self.explore_popover_area(),
                    self.viewport,
                    id,
                ) {
                    return Some(r);
                }
            }
            RenameTarget::Profile(id) => {
                if let Some(r) = self.explore.popover_profile_rect(
                    self.explore_popover_area(),
                    self.viewport,
                    id,
                ) {
                    return Some(r);
                }
                // The Manage tab's Profile header, out of the view's
                // coordinates into the window's.
                let TabView::Settings(crate::settings_view::SettingsView { manage, .. }) =
                    &self.tabs().active_tab().view
                else {
                    return None;
                };
                let local = manage.profile_name_rect(id)?;
                let view = self.focused_view_rect();
                return Some(Rect::new(
                    view.x + local.x,
                    view.y + local.y,
                    local.w,
                    local.h,
                ));
            }
            RenameTarget::File(id) => {
                return self
                    .explore
                    .row_label_rect(self.explore_area(), NodeId::from_uuid(id.as_uuid()));
            }
            RenameTarget::Chat(chat) => {
                return self.explore.chat_label_rect(self.explore_area(), chat);
            }
            // The Bot tab's row, out of the view's coordinates into the
            // window's — while that tab is the one in front.
            RenameTarget::BotChat { tab, bot, chat } => {
                let front = self.tabs().active_tab();
                if front.id != tab {
                    return None;
                }
                let TabView::Bot(view) = &front.view else {
                    return None;
                };
                if view.bot() != Some(bot) {
                    return None;
                }
                let local = view.rename_rect(chat)?;
                let at = self.focused_view_rect();
                return Some(Rect::new(at.x + local.x, at.y + local.y, local.w, local.h));
            }
            RenameTarget::Schedule(schedule) => {
                if let Some(row) = self
                    .explore
                    .agent_schedule_label_rect(self.explore_area(), schedule)
                {
                    return Some(row);
                }
                // A rename invoked from a schedule pill stays where it was
                // invoked. The same editor and mutation path are reused; only
                // its geometric anchor falls back from the hidden Agents row
                // to the active document's live pill.
                let local = match &self.tabs().active_tab().view {
                    TabView::Leaf(leaf) => leaf.schedule_pill_rect(&schedule.to_storage()),
                    _ => None,
                }?;
                let view = self.focused_view_rect();
                return Some(Rect::new(
                    view.x + local.x,
                    view.y + local.y,
                    local.w,
                    local.h,
                ));
            }
        }
        let RenameTarget::Workspace(id) = target else {
            return None;
        };
        // A Profile page's row, out of the view's coordinates into the
        // window's.
        let TabView::Settings(crate::settings_view::SettingsView { manage, .. }) =
            &self.tabs().active_tab().view
        else {
            return None;
        };
        let local = manage.workspace_name_rect(id)?;
        let view = self.focused_view_rect();
        Some(Rect::new(
            view.x + local.x,
            view.y + local.y,
            local.w,
            local.h,
        ))
    }

    /// Every *other* workspace's name **in the same Profile**, so a duplicate
    /// can be refused. Renaming a workspace to what it is already called is not
    /// a clash. A workspace of a Profile that is not open is compared with its
    /// own Profile's workspaces from the catalog, not with the open one's.
    fn other_workspace_names(&self, id: WorkspaceId) -> Vec<String> {
        let siblings = if self.workspaces().iter().any(|w| w.id == id) {
            self.workspaces()
        } else if let Some((owner, _)) = self.explore.catalog_workspace(id) {
            self.explore.catalog_workspaces_of(owner)
        } else {
            self.workspaces()
        };
        siblings
            .iter()
            .filter(|w| w.id != id)
            .map(|w| w.name.clone())
            .collect()
    }

    fn settle_rename(&mut self, outcome: RenameOutcome) -> bool {
        match outcome {
            RenameOutcome::Keep => true,
            RenameOutcome::Cancel => {
                self.workspace_rename = None;
                true
            }
            RenameOutcome::Commit(name) => {
                let target = self.workspace_rename.as_ref().map(|r| r.target);
                match target {
                    Some(RenameTarget::Workspace(id)) => {
                        self.workspace_rename = None;
                        self.ask_pane(PaneRequest::RenameWorkspace(id, name))
                    }
                    Some(RenameTarget::Profile(id)) => {
                        self.workspace_rename = None;
                        self.ask_pane(PaneRequest::RenameProfile(id, name))
                    }
                    Some(RenameTarget::File(id)) => {
                        self.workspace_rename = None;
                        self.ask_pane(PaneRequest::RenameFile(id, name))
                    }
                    Some(RenameTarget::Chat(chat)) => {
                        self.workspace_rename = None;
                        self.rename_ai_chat(chat, &name)
                    }
                    Some(RenameTarget::BotChat { tab, bot, chat }) => {
                        self.workspace_rename = None;
                        match self.asking_bot_tab_mut(tab, bot) {
                            Some(view) => view.rename_conversation(chat, &name),
                            None => self.say_asking_tab_gone(),
                        }
                    }
                    Some(RenameTarget::Schedule(schedule)) => {
                        let expected = self
                            .workspace_rename
                            .as_ref()
                            .and_then(WorkspaceRename::schedule_expected)
                            .cloned();
                        let subject = self.schedule_index.subject(schedule);
                        let name = koru_delegate_schedule::ScheduleName::new(name).ok();
                        let queued = match (expected, subject, name) {
                            (Some(expected_name), Some(subject), Some(name)) => self
                                .schedule_index
                                .rename(koru_delegate_api::wire::RenameScheduleRequest {
                                    schedule,
                                    workspace: subject.workspace,
                                    expected_name,
                                    name,
                                }),
                            _ => false,
                        };
                        if let Some(field) = self.workspace_rename.as_mut() {
                            if queued {
                                field.set_sending(true);
                            } else {
                                field.set_hint(koru_i18n::t(
                                    crate::format::lang(),
                                    koru_i18n::Key::ScheduleRenameFailed,
                                ));
                            }
                        }
                        true
                    }
                    None => true,
                }
            }
        }
    }

    /// Show this build's release notes after an update installed it.
    ///
    /// **One per window**, the rule the Trash and the workspace manager follow:
    /// there is one set of notes for one build, so a second tab would be the
    /// same page twice. The automatic path cannot ask twice anyway — the agent
    /// forgets the notice once a window has been told — so this is about the day
    /// somebody adds a menu row that opens it by hand.
    pub(crate) fn open_whats_new(&mut self, version: &str) -> bool {
        // The release notes only: the Sync settings page and the sample
        // document are private pages too, and are not these.
        let existing = self.tabs().iter().position(|t| {
            t.whats_new
                .as_ref()
                .is_some_and(|n| n.page == tab::PrivatePage::WhatsNew)
        });
        if let Some(i) = existing {
            self.help_notes_read = true;
            self.refresh_help();
            self.select(i);
            return true;
        }
        // The notes are read here rather than passed in because they are a fact
        // about this installation, not about the message: the agent says *which
        // build*, the file beside the exe says *what changed*.
        let notes = crate::whatsnew::notes_beside_the_exe();
        let Some(tab) = Tab::whats_new(version, notes.as_deref()) else {
            return false;
        };
        self.help_notes_read = true;
        self.refresh_help();
        self.tabs_mut().push(tab);
        // Pushing changes every tab's *width*. A slide left mid-flight would
        // finish at the old pitch and overshoot, so the animation is dropped
        // rather than retargeted — what `open_trash_tab` does, and why.
        self.slides_mut().clear();
        self.relayout();
        self.select(self.tabs().len() - 1);
        true
    }

    /// Show a finished comparison in the diff tab — one per window at most, a
    /// new comparison replacing what the existing tab shows, on the same
    /// find-or-push shape as [`open_trash_tab`](Self::open_trash_tab).
    fn open_diff_tab(&mut self, comparison: crate::diff::Comparison) -> bool {
        // The diff reads at the compared document's own measure, so capture
        // its page mode and canvas before the tab switch, from the tab the
        // compare was asked in. Anything that is not a document keeps the
        // diff view's previous (or default) style.
        let source_style = match &mut self.tabs_mut().active_mut().view {
            TabView::Leaf(l) => {
                let view = l.view();
                Some((view.view_mode, view.canvas_bg))
            }
            _ => None,
        };
        let existing = self
            .tabs()
            .iter()
            .position(|t| matches!(t.view, TabView::Diff(_)));
        match existing {
            Some(i) => {
                self.select(i);
            }
            None => {
                self.tabs_mut()
                    .push(Tab::diff(crate::diff::DiffView::new(crate::format::lang())));
                self.slides_mut().clear();
                self.relayout();
            }
        }
        if let TabView::Diff(d) = &mut self.tabs_mut().active_mut().view {
            if let Some((mode, canvas)) = source_style {
                d.set_source_style(mode, canvas);
            }
            d.set_comparison(comparison);
        }
        self.size_visible_groups();
        true
    }

    /// Show the Trash, bringing an existing tab forward rather than opening a
    /// second: there is only one bin, so there is only ever one view of it.
    fn open_trash_tab(&mut self) -> bool {
        // Tell it who this window is before it lists anything, so a row this
        // window binned reads "You" rather than repeating your own name at you.
        let actor = self.actor.clone();
        let existing = self
            .tabs()
            .iter()
            .position(|t| matches!(t.view, TabView::Trash(_)));
        match existing {
            Some(i) => {
                self.select(i);
            }
            None => {
                self.tabs_mut().push(Tab::trash());
                self.slides_mut().clear();
                self.relayout();
            }
        }
        let documents = self.trashed_documents.clone();
        let empties = self.trash_empties;
        if let TabView::Trash(t) = &mut self.tabs_mut().active_mut().view {
            t.set_actor(actor);
            t.set_empties(empties);
            // A tab opened now missed the last push, and nothing pushes again
            // until the manifest changes — so it would sit reading "The Trash is
            // empty" over a bin with things in it.
            if let Some(documents) = documents {
                t.set_documents(documents);
            }
        }
        self.size_visible_groups();
        true
    }

    /// What the Trash tab asked for.
    ///
    /// **One path per verb**, so Restore from the button and Restore from the
    /// menu are the same call — and so the confirmations cannot be skipped by
    /// coming in the other way.
    pub(super) fn drain_trash_request(&mut self) -> bool {
        let request = match &mut self.tabs_mut().active_mut().view {
            TabView::Trash(t) => t.take_request(),
            _ => None,
        };
        let Some(request) = request else {
            return false;
        };
        // **A tab reports in its own coordinates.** The container passes the
        // content rect's *size* as the viewport and subtracts its *origin* from
        // every pointer coordinate before delegating, so anything a view hands
        // back has to come the other way before a menu — which is drawn in
        // window space — can use it. Without this the row menu opened a sidebar
        // and a caption away from the `…` that asked for it.
        let view = self.focused_view_rect();
        let to_window = |at: (f32, f32)| (at.0 + view.x, at.1 + view.y);
        match request {
            crate::trash::Request::Restore(nodes) => {
                self.pending_restore = Some(nodes);
            }
            crate::trash::Request::RowMenu { nodes, at } => {
                let (subject, items) = crate::trash::row_menu_at(nodes);
                self.open_subject_menu(subject, items, to_window(at));
            }
            crate::trash::Request::HeaderMenu { at } => {
                let (subject, items) = crate::trash::header_menu_at();
                self.open_subject_menu(subject, items, to_window(at));
            }
        }
        true
    }

    /// Open a menu anchored under a button. The shape `open_workspace_menu` and
    /// `open_node_menu` both take, hoisted so a third caller cannot invent a
    /// fourth spelling of it.
    pub(super) fn open_subject_menu(
        &mut self,
        subject: MenuSubject,
        items: Vec<MenuAction>,
        at: (f32, f32),
    ) -> bool {
        self.open_subject_menu_hung(subject, items, at, MenuAnchor::ButtonRight)
    }

    /// [`Self::open_subject_menu`] with the corner pinned at `at` chosen:
    /// the Bots roster sits at the window's left, so its menus hang right.
    pub(super) fn open_subject_menu_hung(
        &mut self,
        subject: MenuSubject,
        items: Vec<MenuAction>,
        at: (f32, f32),
        anchor: MenuAnchor,
    ) -> bool {
        let mut m = ContextMenu::aligned(&mut self.engine, subject, at, items, anchor);
        let enabled = self.enabled_items(&m);
        m.step(&enabled, 1);
        self.menu = Some(m);
        true
    }

    /// Tell the user that Cloud sync is paused under the Free 100-note limit
    /// and new notes won't be synced, with a button to open *Koru Cloud*.
    fn show_cloud_note_limit_notice(&mut self) -> bool {
        let lang = crate::format::lang();
        self.toast = Some((
            koru_ui::Toast::new(
                koru_i18n::t(lang, koru_i18n::Key::CloudUploadNoteLimit).to_owned(),
                Some(koru_i18n::t(lang, koru_i18n::Key::CloudTabSection)),
                Instant::now(),
            ),
            ToastPayload::OpenCloud,
        ));
        true
    }

    /// The switcher's *New profile*: the Manage tab, on its New profile page.
    fn open_profile_creation(&mut self) -> bool {
        self.open_manage(crate::manage::Page::NewProfile)
    }

    /// Bring the Manage tab forward on `page`, opening it if there is none.
    ///
    /// A singleton: an existing one is selected rather than a second pushed,
    /// so only one `ProfilesController` is ever live — two would each answer
    /// the same account results and each drain their own Agent commands.
    pub(crate) fn open_manage(&mut self, page: crate::manage::Page) -> bool {
        self.open_settings_tab();
        self.push_manage_profiles_context();
        if let TabView::Settings(view) = &mut self.tabs_mut().active_mut().view {
            view.show_manage(page);
        }
        self.drain_manage_profiles_request();
        // A Profile's page lists its workspaces from the controller's link.
        self.arm_workspaces_poll();
        true
    }

    /// Hand the Manage tab what the window knows: the Profiles, the open one
    /// and its Workspaces, the account, the retained and hidden Profiles, the
    /// Workspace counts and how many devices are linked.
    fn push_manage_profiles_context(&mut self) -> bool {
        let Some((profiles, current, workspaces, open_workspace)) = self.pane_context.clone()
        else {
            return false;
        };
        let counts = self.profile_workspace_counts.clone();
        let account_state = self.account_state.clone();
        let retained_profiles = self.retained_profiles.clone();
        let hidden_profile_count = self.hidden_profile_count;
        let linked_devices = self.linked_devices.clone();
        let push = |c: &mut crate::manage::profiles::ProfilesController| {
            c.set_account(account_state.clone());
            c.set_retained_profiles(retained_profiles.clone());
            c.set_hidden_profile_count(hidden_profile_count);
            c.set_profiles(profiles.clone(), current, &workspaces)
                | c.set_workspace_counts(counts.clone())
        };
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.set_linked_devices(&linked_devices)
                    | view.set_current_workspace(open_workspace)
                    | view.set_workspace_profiles(&profiles)
                    | view.delegate(&push)
            }
            _ => false,
        })
    }

    /// Hand a Manage tab Agent's latest device snapshot, for its nav count
    /// and its *Linked devices* page.
    fn push_linked_devices(&mut self) -> bool {
        let devices = &self.linked_devices;
        // The summary's *Link a device* row counts the others.
        let mut changed = self.explore.set_linked_count(devices.devices().len());
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::Settings(crate::settings_view::SettingsView {
                    manage: view, ..
                }) = &mut tab.view
                {
                    changed |= view.set_linked_devices(devices);
                }
            }
        }
        changed
    }

    /// What the Manage tab asked of the window itself: the rename field over
    /// a Profile's name, or the icon and color panel. Neither is an account
    /// operation, so neither goes through the controller.
    fn drain_manage_requests(&mut self) -> bool {
        let requests: Vec<crate::manage::Request> = self
            .panes
            .iter_groups_mut()
            .flat_map(|(_, group)| group.tabs_mut().iter_mut())
            .filter_map(|tab| match &mut tab.view {
                TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                    Some(std::iter::from_fn(|| view.take_request()).collect::<Vec<_>>())
                }
                _ => None,
            })
            .flatten()
            .collect();
        let mut changed = false;
        for request in requests {
            changed |= match request {
                crate::manage::Request::Rename(id) => self.start_profile_rename(id),
                crate::manage::Request::ChangeIconAndColor(id) => self.start_profile_icon(id),
                crate::manage::Request::NewWorkspace(profile) => self.new_workspace_for(profile),
                crate::manage::Request::ImportContent => self.open_import_menu(),
                crate::manage::Request::OpenWorkspace(id) => self.open_workspace(id),
                // The button's corner, out of the tab's coordinates into the
                // window's.
                crate::manage::Request::WorkspaceMenu { workspace, at } => {
                    let view = self.focused_view_rect();
                    self.open_workspace_menu(workspace, (view.x + at.0, view.y + at.1), true)
                }
                crate::manage::Request::Device(request) => self.settle_device_request(request),
            };
        }
        changed
    }

    /// Carry out the next thing the Manage tab's controller asked of the
    /// window. One effect per drain, in the order the controller raises
    /// them; the callers drain again on the next turn of the same chain.
    fn drain_manage_profiles_request(&mut self) -> bool {
        let asked = self.drain_manage_requests();
        for (_, group) in self.panes.iter_groups_mut() {
            let active = group.tabs().active();
            for (index, tab) in group.tabs_mut().iter_mut().enumerate() {
                // Manage reads Cloud only for a page that shows it.
                match &mut tab.view {
                    TabView::Settings(view) => {
                        let visible = view.manage_visible();
                        view.manage.set_in_front(index == active && visible);
                    }
                    _ => {}
                }
            }
        }
        let effect = self
            .panes
            .iter_groups_mut()
            .flat_map(|(_, group)| group.tabs_mut().iter_mut())
            .find_map(|tab| match &mut tab.view {
                TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                    view.take_effect()
                }
                _ => None,
            });
        let Some(effect) = effect else {
            return asked;
        };
        self.ask_pane(profiles_effect_request(effect)) | asked
    }

    /// Open the emoji-and-colour modal for a workspace.
    fn start_workspace_icon(&mut self, id: WorkspaceId) -> bool {
        let Some(w) = self.workspace_facts(id) else {
            return false;
        };
        self.workspace_icon = Some(EmojiColorPanel::new(
            &mut self.engine,
            id,
            &w.name,
            w.icon,
            w.color,
        ));
        true
    }

    fn start_profile_icon(&mut self, id: ProfileId) -> bool {
        let Some(profile) = self
            .profiles()
            .iter()
            .find(|profile| profile.id == id)
            .cloned()
        else {
            return false;
        };
        self.workspace_icon = Some(EmojiColorPanel::for_profile(
            &mut self.engine,
            id,
            &profile.name,
            profile.icon,
            profile.color,
        ));
        true
    }

    fn settle_icon(&mut self, outcome: IconOutcome) -> bool {
        match outcome {
            IconOutcome::Keep => true,
            IconOutcome::Cancel => {
                self.workspace_icon = None;
                true
            }
            IconOutcome::Save { icon, color } => {
                let target = self.workspace_icon.take().map(|m| m.target);
                match target {
                    Some(IconTarget::Workspace(id)) => {
                        self.ask_pane(PaneRequest::SetWorkspaceIcon { id, icon, color })
                    }
                    Some(IconTarget::Profile(id)) => {
                        self.ask_pane(PaneRequest::SetProfileAppearance { id, icon, color })
                    }
                    Some(IconTarget::Draft | IconTarget::DraftProfile) => true,
                    None => true,
                }
            }
        }
    }

    /// The Link dialog, on its *New device* tab with a fresh code. The list
    /// of linked devices is Manage's page, not the dialog's, so nothing here
    /// asks for it.
    fn open_link_device(&mut self) -> bool {
        let mut dialog = LinkDevice::new(&mut self.engine);
        let problem = self.agent.identity_problem();
        // A device that cannot sync cannot pair either; the window shows the
        // problem and the way out instead of minting a code that would fail.
        if problem.is_none() {
            self.agent.start_pairing();
        }
        dialog.set_identity_problem(problem);
        self.link_device = Some(dialog);
        true
    }

    /// **Take the linked-device list whether or not anything is showing it.**
    ///
    /// The list is a single-consumer snapshot, so a window that drained it
    /// only while the Link-device dialog was open had no way to name the
    /// device a run pill points at (D16). This is the one drain; a Manage tab
    /// is handed the same answer for its *Linked devices* page.
    fn refresh_device_names(&mut self) {
        let Some((generation, this_device, devices, relay)) = self.agent.take_linked_devices()
        else {
            return;
        };
        self.device_names_acknowledged_generation = Some(generation);
        self.this_device = this_device
            .as_ref()
            .and_then(|device| koru_device::DeviceId::parse(&device.device_id));
        self.device_names = this_device
            .iter()
            .chain(devices.iter())
            .filter_map(|device| {
                koru_device::DeviceId::parse(&device.device_id)
                    .map(|id| (id, device.display_name.clone()))
            })
            .collect();
        self.linked_devices.set_linked(this_device, devices, relay);
        self.push_linked_devices();
        // A name that has just arrived changes what a pill says.
        self.recompose_run_pill_captions();
    }

    /// **Take the organization sync status** (root-catalog Plan 2.2) — the
    /// Agent's whole reading per Profile and Workspace per linked device —
    /// and hand it to the one surface that words it, the Explore pane's
    /// sync icon and Workspace menu. A single-consumer snapshot like the
    /// device list, drained here whether or not the switcher is open.
    fn refresh_root_sync(&mut self) -> bool {
        let Some(status) = self.agent.take_root_sync() else {
            return false;
        };
        self.explore.set_root_sync(&status)
    }

    /// Ask for device identity once on each live Agent connection until that
    /// generation answers. A dropped writer advances the generation, so the
    /// reconnect wake reissues naturally without a timer or polling.
    fn request_device_names_if_needed(&mut self) {
        let Some(generation) = self.agent.connected_generation() else {
            return;
        };
        if self.device_names_acknowledged_generation == Some(generation)
            || self.device_names_requested_generation == Some(generation)
        {
            return;
        }
        self.device_names_requested_generation = Some(generation);
        self.agent.refresh_linked_devices();
    }

    /// Take what Agent answered about devices: the list (always), a page of
    /// one device's history (for Manage's page, which is the only thing that
    /// asks for one), and the pairing state while the Link dialog is up.
    fn refresh_link_device(&mut self) {
        // Taken whether or not the window is still open: once the Agent has
        // stopped for a reset, this process must relaunch regardless.
        match self.agent.take_identity_reset() {
            Some(crate::agent::IdentityReset::Relaunch) => {
                self.ask_pane(PaneRequest::Relaunch);
            }
            Some(crate::agent::IdentityReset::Refused(code)) => {
                tracing::warn!(code = %code, "the Agent refused to start over as a new device");
                if let Some(dialog) = self.link_device.as_mut() {
                    dialog.start_over_refused();
                }
            }
            _ => {}
        }
        self.refresh_device_names();
        if let Some((device_id, events, next_before)) = self.agent.take_device_history() {
            self.each_tab_mut(|tab| match &mut tab.view {
                TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                    view.set_device_history(&device_id, events.clone(), next_before)
                }
                _ => false,
            });
        }
        let Some(dialog) = self.link_device.as_mut() else {
            return;
        };
        if let Some(pairing) = self.agent.take_pairing()
            && dialog.set_pairing(&mut self.engine, pairing)
        {
            self.agent.refresh_linked_devices();
        }
    }

    fn settle_link_device(&mut self, outcome: LinkDeviceOutcome) -> bool {
        match outcome {
            LinkDeviceOutcome::Keep => {}
            LinkDeviceOutcome::Close => {
                self.agent.cancel_pairing();
                self.link_device = None;
            }
            LinkDeviceOutcome::Copy(code) => {
                if koru_editor::clipboard::put_system_text(&code)
                    && let Some(dialog) = self.link_device.as_mut()
                {
                    dialog.mark_copied(Instant::now());
                }
            }
            LinkDeviceOutcome::Generate => self.agent.start_pairing(),
            LinkDeviceOutcome::Accept(code) => self.agent.accept_link_code(code),
            // maintainers' decision 12: the linked device is shown where it now lives.
            LinkDeviceOutcome::Done => {
                self.link_device = None;
                self.open_manage(crate::manage::Page::Devices);
            }
            LinkDeviceOutcome::StartOver => self.agent.reset_identity(),
        }
        true
    }

    /// What Manage's *Linked devices* page asked of Agent, or of the window.
    fn settle_device_request(&mut self, request: crate::manage::DeviceRequest) -> bool {
        use crate::manage::DeviceRequest;
        match request {
            DeviceRequest::Refresh => self.agent.refresh_linked_devices(),
            DeviceRequest::LoadHistory { device_id, before } => {
                self.agent.request_device_history(device_id, before);
            }
            DeviceRequest::Unlink(device_id) => {
                self.agent.unlink_device(device_id);
                self.agent.refresh_linked_devices();
            }
            // The response carries the refreshed list, so no extra refresh
            // is needed — and the presence refresh confirms it.
            DeviceRequest::RenameThisDevice(name) => self.agent.rename_device(name),
            DeviceRequest::SetRelay(enabled) => self.agent.set_relay_enabled(enabled),
            DeviceRequest::OpenDocument(document) => {
                self.record_jump();
                return self.ask_pane(PaneRequest::Navigate {
                    target: koru_workspace_host::NavigationTarget::Document {
                        document,
                        node: None,
                    },
                    match_text: None,
                    disposition: koru_workspace_host::SearchTargetDisposition::CurrentWindow,
                });
            }
            DeviceRequest::LinkDevice => return self.open_link_device(),
        }
        true
    }

    /// Put an error in front of the user. Replaces one already showing: the
    /// newer failure is the one they are in the middle of.
    fn show_error(&mut self, report: koru_workspace_host::ErrorReport) -> bool {
        self.error = Some(ErrorDialog::new(report));
        true
    }

    fn settle_import(&mut self, outcome: ImportOutcome) -> bool {
        match outcome {
            ImportOutcome::Keep => true,
            ImportOutcome::Choose(choice) => {
                self.import_dialog = None;
                self.ask_pane(PaneRequest::FinishWorkspaceImport(choice))
            }
        }
    }

    fn error_key(&mut self, key: &Key) -> bool {
        let Some(dialog) = self.error.as_mut() else {
            return false;
        };
        let outcome = dialog.key(key);
        self.settle_error(outcome);
        true
    }

    fn error_mouse_down(&mut self, x: f32, y: f32) -> bool {
        let Some(dialog) = self.error.as_mut() else {
            return false;
        };
        let outcome = dialog.mouse_down(&mut self.engine, self.viewport, x, y);
        self.settle_error(outcome);
        true
    }

    /// What the dialog decided. Kept in one place so *Try Again* and Enter
    /// cannot drift into meaning different things.
    fn settle_error(&mut self, outcome: ErrorOutcome) -> bool {
        match outcome {
            ErrorOutcome::Keep => true,
            ErrorOutcome::Close => {
                self.error = None;
                true
            }
            ErrorOutcome::Copy(details) => {
                // Stays open: copying the error is something you do *before*
                // dismissing it, usually on the way to reporting it.
                koru_editor::clipboard::put_system_text(&details);
                true
            }
            ErrorOutcome::Act(action) => {
                self.error = None;
                match action {
                    koru_workspace_host::ErrorAction::Reveal(dir) => {
                        self.ask_pane(PaneRequest::RevealPath(dir))
                    }
                    koru_workspace_host::ErrorAction::Retry(req) => self.ask_pane(req),
                    koru_workspace_host::ErrorAction::SendReport(message) => {
                        // An open feedback tab already holds its own copy of
                        // the draft, so it is closed first and reopened on
                        // the draft this writes.
                        let _ = koru_workspace_host::View::close_feedback_tab(self);
                        crate::feedback::draft::prefill_report(&message);
                        self.open_send_feedback_tab()
                    }
                }
            }
        }
    }

    /// `+` opens **a page you can type on**, not a welcome screen.
    ///
    /// The document behind it is not created until the first keystroke — see
    /// [`Draft`] for why that is worth the machinery, and [`promote_draft`] for
    /// where it happens. A welcome tab is the fallback if Loro cannot make the
    /// private document at all, because a tab you cannot type in is worse than
    /// the screen this replaced.
    ///
    /// [`Draft`]: tab::Draft
    /// [`promote_draft`]: Self::promote_draft
    fn new_tab(&mut self) -> bool {
        if self.current_workspace().is_none() {
            return self.show_notice(
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::TerminalNoWorkspace).into(),
            );
        }
        self.dismiss_settings_menus();
        // Capture before the draft becomes active — its root is not in the
        // library, and explore.selected would track that private id.
        let anchor = self.library_create_anchor_hint();
        self.record_jump();
        self.tabs_mut()
            .push(Tab::draft(anchor).unwrap_or_else(Tab::welcome));
        // Pushing renumbers nothing, but it does change every tab's *width*,
        // which is what a slide is measured in. Half a slide at the old pitch
        // finishing at the new one would overshoot.
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        true
    }

    /// Onboarding has created a Profile and Workspace: remember whom to greet
    /// and bring the Welcome tab forward.
    ///
    /// The owner's name is known only here — it is not stored on the Profile —
    /// so it is held for the rest of this window's life, **keyed by the
    /// Profile it was given for**: a window later switched to another Profile
    /// greets plainly rather than by somebody else's name.
    pub fn show_first_minutes(&mut self, owner: &str, profile: &str, workspace: &str) -> bool {
        // The manager is a utility used during creation. Once creation lands,
        // the Welcome page is the only onboarding destination it may leave
        // behind.
        self.tabs_mut().retain_main(|tab| {
            !matches!(
                &tab.view,
                TabView::Settings(view) if view.manage_visible()
                    && view.manage.current_page() == Some(crate::manage::Page::NewProfile)
            )
        });
        self.welcome_owner =
            (!owner.trim().is_empty()).then(|| (profile.to_owned(), owner.trim().to_owned()));
        self.welcome_workspace_hint = Some(workspace.to_owned());
        let existing = self
            .tabs()
            .iter()
            .position(|tab| matches!(&tab.view, TabView::Welcome(_)) && tab.draft.is_none());
        if let Some(index) = existing {
            let _ = self.select(index);
        } else {
            self.record_jump();
            self.tabs_mut().push(Tab::first_minutes(owner, workspace));
        }
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        self.sync_welcome_lists();
        true
    }

    /// Select the one Welcome tab, or reopen it from the `+` menu.
    fn open_welcome_tab(&mut self) -> bool {
        let existing = self
            .tabs()
            .iter()
            .position(|t| matches!(t.view, TabView::Welcome(_)) && t.draft.is_none());
        if let Some(i) = existing {
            return self.select(i);
        }
        self.record_jump();
        self.tabs_mut().push(Tab::welcome());
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        self.sync_welcome_lists();
        true
    }

    /// Who the Welcome page greets, from what this window knows now.
    fn welcome_identity(&self) -> crate::welcome::WelcomeIdentity {
        let (profile, workspace) = match self.pane_context.as_ref() {
            Some((profiles, profile, workspaces, workspace)) => {
                let profile = profiles.iter().find(|p| p.id == *profile);
                (
                    profile.map(|p| p.name.clone()).unwrap_or_default(),
                    workspaces
                        .iter()
                        .find(|w| Some(w.id) == *workspace)
                        .map(|w| w.name.clone()),
                )
            }
            None => (String::new(), None),
        };
        let workspace = workspace
            .or_else(|| self.welcome_workspace_hint.clone())
            .unwrap_or_default();
        // Before the window's context arrives the Profile is unnamed; the
        // name onboarding just gave is the best answer there is.
        let profile = if profile.is_empty() {
            self.welcome_owner
                .as_ref()
                .map(|(profile, _)| profile.clone())
                .unwrap_or_default()
        } else {
            profile
        };
        let owner = self
            .welcome_owner
            .as_ref()
            .filter(|(named, _)| *named == profile)
            .map(|(_, owner)| owner.clone());
        crate::welcome::WelcomeIdentity {
            owner,
            workspace,
            profile,
        }
    }

    /// Settings uses the same proven preference view as Welcome, but opens in
    /// its own singleton tab so the entry point is explicit and repeat clicks
    /// return to the same surface.
    fn open_settings_tab(&mut self) -> bool {
        let existing = self
            .tabs()
            .iter()
            .position(|t| matches!(&t.view, TabView::Settings(_)) && t.draft.is_none());
        if let Some(i) = existing {
            return self.select(i);
        }
        self.record_jump();
        let mut tab = Tab::manage_with_controller(self.workspace_controller.clone());
        // **Seed the values the page keeps a field of.** Most of what it draws
        // reads a process global, but these do not — and a Settings tab opened
        // an hour into a session would otherwise show the defaults rather than
        // what is stored. `restore` keeps this current.
        if let TabView::Settings(view) = &mut tab.view {
            View::adopt_preferences(view, &self.preferences);
        }
        self.tabs_mut().push(tab);
        self.push_manage_profiles_context();
        if let Some(cache) = self.cloud_cache.clone()
            && let TabView::Settings(view) = &mut self.tabs_mut().active_mut().view
        {
            view.seed_cloud_cache(&cache);
        }
        self.arm_workspaces_poll();
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        self.sync_reminder_settings_views();
        // *Agent providers* reads the presence probe and the session host's
        // readiness; ask for both now, off the loop thread.
        self.prepare_agent_providers();
        true
    }

    fn sync_cloud_cache(&mut self) {
        let latest = self
            .panes
            .iter_groups()
            .flat_map(|(_, group)| group.tabs().iter())
            .find_map(|tab| match &tab.view {
                TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                    view.cloud_cache()
                }
                _ => None,
            });
        if latest.is_some() {
            self.cloud_cache = latest;
        }
    }

    /// `Ctrl+,`: the Settings tab, with the keyboard in its search box. A
    /// chord is a keyboard's way in, and the box is what a person who came
    /// that way reaches for next — the query, not the mouse. The header's
    /// gear opens the same tab and leaves the keyboard where it was.
    fn open_settings_tab_to_search(&mut self) -> bool {
        self.open_settings_tab();
        if let TabView::Settings(view) = &mut self.tabs_mut().active_mut().view {
            view.focus_search();
        }
        true
    }

    /// The focused pane's rect while its document's diagram viewer is up.
    ///
    /// The viewer is the one modal a tab owns rather than this container.
    /// It is lifted to the whole window (`sync_viewer_lift`): its scrim
    /// covers the sidebar and the strip, its drawing may grow past the
    /// pane, and every press, move and wheel in the window is handed to it
    /// in the pane's coordinates, the way the container's own modals take
    /// the window.
    pub(super) fn diagram_viewer_pane(&self) -> Option<Rect> {
        let open = matches!(
            &self.panes.focused().active_tab().view,
            TabView::Leaf(leaf) if leaf.diagram_viewer_open()
        );
        open.then(|| self.focused_pane_rect()).flatten()
    }

    /// **Which surface's media viewer is lifted over the window**, if one
    /// is: the focused document's diagram viewer, a picture in the Koru AI
    /// column's chat, or one in the focused pane's AI chat tab (ADR-482).
    /// Each is modal over the whole window, and every press, move, wheel and
    /// key goes to its owner in the owner's own coordinates.
    pub(super) fn lifted_viewer(&self) -> Option<LiftedViewer> {
        if self.file_images.viewer.is_some() {
            return Some(LiftedViewer::FileImage);
        }
        if let Some(pane) = self.diagram_viewer_pane() {
            return Some(LiftedViewer::Document(pane));
        }
        if self.ai_visible() && self.ai_chat.viewer_open() {
            return Some(LiftedViewer::AiPane);
        }
        let open = self
            .panes
            .focused()
            .active_tab()
            .view
            .chat_view()
            .is_some_and(|view| view.viewer_open());
        open.then(|| self.focused_pane_rect())
            .flatten()
            .map(LiftedViewer::AiTab)
    }

    /// The standing media viewer's semantics, in window coordinates.
    pub(super) fn lifted_viewer_semantics(
        &self,
        lang: koru_i18n::Lang,
    ) -> Option<koru_ui::media_viewer::ViewerSemantics> {
        match self.lifted_viewer()? {
            LiftedViewer::FileImage => self
                .file_images
                .viewer
                .as_ref()
                .map(|viewer| viewer.semantics(lang)),
            LiftedViewer::AiPane => self.ai_chat.viewer_semantics(lang),
            LiftedViewer::Document(_) | LiftedViewer::AiTab(_) => {
                match &self.panes.focused().active_tab().view {
                    TabView::Leaf(leaf) => leaf.viewer_semantics(lang),
                    view => view
                        .chat_view()
                        .and_then(|chat| chat.viewer_semantics(lang)),
                }
            }
        }
    }

    /// Perform a viewer action a screen reader asked for on the standing
    /// viewer.
    pub(super) fn lifted_viewer_act(&mut self, action: koru_ui::media_viewer::Action) -> bool {
        match self.lifted_viewer() {
            None => false,
            Some(LiftedViewer::FileImage) => self.file_image_input(|viewer| viewer.act(action)),
            Some(LiftedViewer::AiPane) => self.ai_chat.viewer_act(action),
            Some(_) => match self.tabs_mut().active_view() {
                TabView::Leaf(leaf) => leaf.viewer_act(action),
                view => view
                    .chat_view_mut()
                    .is_some_and(|chat| chat.viewer_act(action)),
            },
        }
    }

    /// The display-zoom chords and `Ctrl`+wheel, claimed by a lifted viewer
    /// for its picture wherever the pointer and the keyboard are. `None`
    /// when no viewer is up.
    fn lifted_viewer_zoom(&mut self, zoom: ViewerZoom) -> Option<bool> {
        use koru_ui::media_viewer::ZoomKey;
        let key = |intent: ZoomIntent| match intent {
            ZoomIntent::In => ZoomKey::In,
            ZoomIntent::Out => ZoomKey::Out,
            ZoomIntent::ActualSize => ZoomKey::ActualSize,
        };
        Some(match (self.lifted_viewer()?, zoom) {
            (LiftedViewer::FileImage, zoom) => {
                let viewer = self.file_images.viewer.as_mut().unwrap();
                match zoom {
                    ViewerZoom::Key(intent) => viewer.zoom_key(key(intent)),
                    ViewerZoom::Wheel(delta, x, y) => viewer.zoom_wheel(delta, x, y),
                }
                true
            }
            (LiftedViewer::AiPane, ViewerZoom::Key(intent)) => {
                self.ai_chat.viewer_zoom_key(key(intent))
            }
            (LiftedViewer::AiPane, ViewerZoom::Wheel(delta, x, y)) => {
                self.ai_chat.viewer_zoom_wheel(delta, x, y)
            }
            (LiftedViewer::Document(pane) | LiftedViewer::AiTab(pane), zoom) => {
                match (self.tabs_mut().active_view(), zoom) {
                    (TabView::Leaf(leaf), ViewerZoom::Key(intent)) => View::zoom_key(leaf, intent),
                    (TabView::Leaf(leaf), ViewerZoom::Wheel(delta, x, y)) => {
                        View::zoom_wheel(leaf, delta, x - pane.x, y - pane.y)
                    }
                    (view, zoom) => match (view.chat_view_mut(), zoom) {
                        (Some(view), ViewerZoom::Key(intent)) => view.viewer_zoom_key(key(intent)),
                        (Some(view), ViewerZoom::Wheel(delta, x, y)) => {
                            view.viewer_zoom_wheel(delta, x - pane.x, y - pane.y)
                        }
                        (None, _) => false,
                    },
                }
            }
        })
    }

    /// The focused pane's view rect, in window coordinates.
    fn focused_pane_rect(&self) -> Option<Rect> {
        let content = self.content();
        let focused = self.panes.focused_path();
        self.panes
            .leaf_rects(content)
            .into_iter()
            .find(|(path, _)| path == focused)
            .map(|(_, rect)| panes::PaneTree::view_rect_in(content, rect))
    }

    /// Tell the focused leaf where its pane sits and how big the window is,
    /// so its diagram viewer lays itself out over the window. Before every
    /// frame and every press: both are cheap, and a viewer opened by the
    /// press itself must open at the window's size, not the pane's.
    pub(super) fn sync_viewer_lift(&mut self) {
        let size = self.viewport;
        if let Some(viewer) = self.file_images.viewer.as_mut() {
            viewer.set_viewport(size.0, size.1);
        }
        // The Koru AI column's chat is laid out in the window's coordinates.
        self.ai_chat.set_viewer_lift(Some(koru_ai_ui::ViewerLift {
            origin: (0.0, 0.0),
            size,
        }));
        let Some(pane) = self.focused_pane_rect() else {
            return;
        };
        match self.tabs_mut().active_view() {
            TabView::Leaf(leaf) => leaf.set_viewer_lift(Some(koru_document::ViewerLift {
                origin: (pane.x, pane.y),
                size,
            })),
            view => {
                if let Some(view) = view.chat_view_mut() {
                    view.set_viewer_lift(Some(koru_ai_ui::ViewerLift {
                        origin: (pane.x, pane.y),
                        size,
                    }));
                }
            }
        }
    }

    /// The one Settings tab, showing `page` from its top.
    fn open_settings_page(&mut self, page: koru_settings_ui::PageId) -> bool {
        let opened = self.open_settings_tab();
        let moved = match &mut self.tabs_mut().active_mut().view {
            TabView::Settings(view) => view.show_page(page),
            _ => false,
        };
        self.drain_settings_requests();
        opened || moved
    }

    fn open_voice_settings_tab(&mut self) -> bool {
        let opened = self.open_settings_tab();
        let moved = match &mut self.tabs_mut().active_mut().view {
            TabView::Settings(view) => view.scroll_to_voice(),
            _ => false,
        };
        self.drain_settings_requests();
        opened || moved
    }

    /// Open the one Settings tab, then target the profile field that the
    /// reminder editor says is missing. The destination supplies its own
    /// geometry, so this remains correct as sections above it change height.
    fn open_reminder_end_of_day_settings(&mut self) -> bool {
        let opened = self.open_settings_tab();
        let revealed = match &mut self.tabs_mut().active_mut().view {
            TabView::Settings(settings) => settings.reveal_reminder_end_of_day(),
            _ => false,
        };
        opened || revealed
    }

    pub(crate) fn open_send_feedback_tab(&mut self) -> bool {
        let existing = self
            .tabs()
            .iter()
            .position(|t| matches!(t.view, TabView::Feedback(_)) && t.draft.is_none());
        if let Some(i) = existing {
            let _ = self.select(i);
            return true;
        }
        self.record_jump();
        self.tabs_mut().push(Tab::feedback());
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        true
    }

    fn snapshot_plus_menu(&self) {
        use koru_session_protocol::{ProcessState, ProfileKind};
        let (canvases, recents) = self.split_canvas_recents(
            self.recent_documents()
                .into_iter()
                .take(context_menu::PLUS_RECENT_MAX)
                .map(|(title, id)| (id, title))
                .collect(),
        );
        // Kind comes from the launch profile, not from RawPty vs Managed:
        // Claude and OpenCode run as a PTY and would otherwise land under
        // Shell.
        let live = |want_agent: bool| {
            self.explore
                .agent_sessions()
                .iter()
                .filter(|session| {
                    matches!(
                        session.process,
                        ProcessState::Starting | ProcessState::Running
                    ) && match koru_session_profiles::resolve(&session.profile)
                        .map(|profile| profile.kind)
                    {
                        Ok(ProfileKind::Agent) => want_agent,
                        _ => !want_agent,
                    }
                })
                .map(|session| (session.id, session.display_name.clone()))
                .collect()
        };
        let shells = live(false);
        let agents = live(true);
        let chats = self.plus_recent_chats();
        context_menu::set_plus_snapshots(recents, shells, agents, chats);
        context_menu::set_plus_canvases(canvases);
        context_menu::set_task_lists(
            self.list_table
                .iter()
                .map(|node| {
                    (
                        node.entry.id,
                        node.entry.name.clone(),
                        context_menu::static_accent_token(node.entry.color.as_deref()),
                        node.depth,
                    )
                })
                .collect(),
        );
        context_menu::set_profile_presence(self.profile_probe.snapshot());
    }

    /// **The probe answered while an agent menu stands.** Hand the menus the
    /// new answer and rebuild an open *Agents* flyout — under `+` or the
    /// Agents tree — so the agents it leaves out leave now, rather than at
    /// the next open. The flyout's rows are fixed per opening, so this is a
    /// new opening, the way [`refresh_open_plus_chats`] rebuilds *Chats*.
    /// A menu that *is* the agent list (Welcome's *Run an agent*) keeps its
    /// rows; a row there whose program turned out missing dims with its note.
    fn refresh_open_agent_flyout(&mut self) -> bool {
        context_menu::set_profile_presence(self.profile_probe.snapshot());
        if !matches!(
            self.menu.as_ref().map(|m| &m.subject),
            Some(MenuSubject::NewTab | MenuSubject::AgentTree { .. })
        ) {
            return false;
        }
        self.rebuild_open_flyout(MenuAction::NewAgent)
    }

    /// Chats the `+` flyout can name. The right-hand pane is the usual source;
    /// a chat tab that has already booted is the fallback when the pane has
    /// never been opened.
    fn plus_recent_chats(&self) -> Vec<(koru_ai_ui::ChatId, String)> {
        let limit = context_menu::PLUS_RECENT_MAX;
        let pane = self.ai_chat.recent_chats(limit);
        if !pane.is_empty() {
            return pane;
        }
        self.panes
            .iter_groups()
            .find_map(|(_, group)| {
                group.tabs().iter().find_map(|tab| match &tab.view {
                    TabView::AiChat(view) => {
                        let chats = view.recent_chats(limit);
                        (!chats.is_empty()).then_some(chats)
                    }
                    _ => None,
                })
            })
            .unwrap_or_default()
    }

    /// Re-snapshot chats and rebuild the open Chats flyout if the list arrived
    /// while Add… was up. Rows are fixed at open, so a flyout built empty
    /// would otherwise stay empty until the next open.
    fn refresh_open_plus_chats(&mut self) {
        if !matches!(
            self.menu.as_ref().map(|m| &m.subject),
            Some(MenuSubject::NewTab)
        ) {
            return;
        }
        self.snapshot_plus_menu();
        self.rebuild_plus_chats_flyout();
    }

    fn rebuild_plus_chats_flyout(&mut self) {
        self.rebuild_open_flyout(MenuAction::Chats);
    }

    /// Reopen the flyout hanging off the open menu's `parent` row, if that
    /// flyout is the one showing, so it lists what is true now. Answers
    /// whether it did.
    fn rebuild_open_flyout(&mut self, parent: MenuAction) -> bool {
        let Some(i) = self
            .menu
            .as_ref()
            .and_then(|m| m.items().iter().position(|a| *a == parent))
        else {
            return false;
        };
        if !self.submenu.as_ref().is_some_and(|(at, _)| *at == i) {
            return false;
        }
        self.nested = None;
        self.submenu = None;
        let _ = self.open_submenu(i);
        true
    }

    /// Open the one Import list (files, then content) at the pointer — what
    /// the explore column's `…` *Import…* and the workspace manager's
    /// import open. Formerly the formats alone, used by *Import content…*
    /// entry. It shares the NewTab subject because those are the same import
    /// actions; only the parent menu's New document row is omitted here.
    fn open_import_menu(&mut self) -> bool {
        let at = self
            .explore
            .workspace_import_anchor(self.explore_popover_area(), self.viewport)
            .unwrap_or(self.pointer);
        let mut menu = ContextMenu::new(
            &mut self.engine,
            MenuSubject::NewTab,
            at,
            context_menu::import_menu_items(),
        );
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        self.menu = Some(menu);
        true
    }

    /// The who/where popover's heading import button: the formats, hanging
    /// off the panel's right edge level with the button, with the page
    /// still under it (the review's notes, QUESTIONS.md E29 and E37). A chosen
    /// format shuts the page, since it is the end of the interaction.
    /// The floor's `…` (the review's artboard, E60): New workspace, Import…
    /// with its formats as a flyout, Invite people, and Trash with its
    /// count. Beside the button to its right (the review's note), level with
    /// its top; the menu lifts itself to stay on screen at the window's
    /// foot.

    /// Help opens beside its Profile-menu row, or beside the rail when
    /// invoked independently. A keyboard-opened Profile menu also works
    /// while the navigation pane is folded.
    fn open_help_beside(&mut self) -> bool {
        use crate::panes::explore::PopoverKind;
        if self.support_only
            || (self.rail_area().w <= 0.0 && !self.explore.popover_is(PopoverKind::Profiles))
        {
            return false;
        }
        self.refresh_help();
        self.menu = None;
        if self.explore.popover_is(PopoverKind::Help) {
            self.explore.close_popover()
        } else {
            self.help_notes_read = true;
            if self.help_releases.is_none() && self.help_releases_rx.is_none() {
                self.help_releases_asked = false;
            }
            let opened =
                self.explore.open_help_flyout() || self.explore.open_popover(PopoverKind::Help);
            self.refresh_help();
            opened
        }
    }

    /// Global sync opens the existing device-management page.
    pub(crate) fn open_sync_settings_tab(&mut self) -> bool {
        self.open_manage(crate::manage::Page::Devices)
    }

    /// The library background's context menu. It deliberately keeps the
    /// `Import…` parent row so the formats open as a flyout at the pointer.
    fn open_library_menu(&mut self, at: (f32, f32)) -> bool {
        let files = self.explore.navigator_mode() == crate::panes::explore::NavigatorMode::Files;
        let items = self.files_reader.menu_items(files);
        let mut menu = ContextMenu::new(&mut self.engine, MenuSubject::NewTab, at, items);
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        if files {
            self.files_reader.opened(menu.instance, at);
        }
        self.menu = Some(menu);
        true
    }

    /// Fulfil the entity picker's create row. Once somebody has typed a name,
    /// there is no useful second prompt: create that page directly through the
    /// shell. With no query this remains the lazy draft, so merely opening the
    /// picker and choosing Add new page does not leave an empty document
    /// behind.
    fn new_page_from_entity(&mut self, title: String) -> bool {
        let title = title.trim();
        if title.is_empty() {
            return self.new_tab();
        }
        self.record_jump();
        self.ask_pane(koru_workspace_host::PaneRequest::CreateLinkedDocument(
            title.to_owned(),
        ));
        true
    }

    /// A workspace switch is a navigable jump, whether it came from the compact
    /// switcher, the manager, or a context menu.
    fn switch_workspace_here(&mut self, id: WorkspaceId) -> bool {
        self.record_jump();
        self.ask_pane(PaneRequest::Switch(id))
    }

    /// Best-effort library sibling anchor without a workspace check — used when
    /// opening a draft. Prefer the active real document, then explore highlight,
    /// then any other open real tab. Never a draft root.
    fn library_create_anchor_hint(&self) -> Option<NodeId> {
        if self.tabs().active_tab().draft.is_none() {
            if let Some(id) = self.document_root() {
                return Some(id);
            }
        }
        self.explore.selected().or_else(|| {
            self.tabs()
                .iter()
                .filter(|t| t.draft.is_none())
                .find_map(|t| t.view.root())
        })
    }

    // **`library_create_anchor` was here** — the anchor validated against the
    // live workspace, so a draft's private node id dropped out. Its only caller
    // was the branch of `promote_draft` that created the document itself, which
    // a store-backed workspace does not do: creation is the shell's, and where a
    // new document goes among its siblings is the manifest's business rather
    // than a node's. `library_create_anchor_hint` survives because the explore
    // pane still uses it.

    /// Move a tab along the strip, and start its neighbours sliding.
    ///
    /// The one place a reorder happens, so the order and the animation cannot
    /// disagree — and the drag follows the tab to its new index, or the next
    /// pointer move would swap a different one.
    fn move_tab(&mut self, from: usize, to: usize) -> bool {
        self.ensure_tab_widths();
        let strip = self.strip();
        let old_xs = tabs::slot_xs(strip, &self.tab_widths());
        // Widths travel with the tabs.
        if from < self.tab_widths().len() && to < self.tab_widths().len() {
            let w = self.tab_widths_mut().remove(from);
            self.tab_widths_mut().insert(to, w);
        }
        if !self.tabs_mut().move_tab(from, to) {
            // Undo width move if the tab set refused.
            if from < self.tab_widths().len() && to < self.tab_widths().len() {
                let w = self.tab_widths_mut().remove(to);
                self.tab_widths_mut().insert(from, w);
            }
            return false;
        }
        let new_xs = tabs::slot_xs(strip, &self.tab_widths());
        self.slides_mut()
            .moved(&old_xs, &new_xs, from, to, Instant::now());
        if let Some(d) = self.group_drag_mut() {
            d.index = to;
        }
        true
    }

    /// Where the carried tab's left edge is drawn, and how wide it is.
    ///
    /// Clamped to the strip: past either end there is nowhere to land, so a tab
    /// that kept following would only wander over the window buttons.
    fn carried(&mut self) -> Option<(usize, f32, f32)> {
        // A tear-off in progress is not a reorder: the tab stays in its slot and
        // a floating indicator follows the pointer instead.
        if self.drag_tearing() {
            return None;
        }
        self.ensure_tab_widths();
        let d = self.group_drag().as_ref()?;
        let strip = self.strip();
        let rect = tabs::layout(strip, &self.tab_widths(), self.tab_scroll())
            .get(d.index)
            .copied()?;
        let w = rect.body.w;
        let x = tabs::carry_x(strip, w, d.x - d.grab_dx);
        Some((d.index, x, w))
    }

    /// Whether the pointer has carried a tab far enough off the strip to tear it
    /// loose. Documents can leave the window entirely; shell and agent tabs tear
    /// loose for a move or a split but have nowhere to pop out *to*.
    fn drag_tearing(&self) -> bool {
        self.pane_drag.is_some()
            || self
                .group_drag()
                .as_ref()
                .is_some_and(|d| self.is_pane_draggable(d.index) && self.torn_off(d))
    }

    /// Which tab the pointer is carrying, and how far from its slot it is being
    /// drawn — the same number the reorder slide deals in, which is why
    /// `tabs::Tab` has one field for both.
    pub(super) fn carry_offset(&mut self) -> Option<(usize, f32)> {
        let (index, x, _) = self.carried()?;
        let slot = tabs::layout(self.strip(), &self.tab_widths(), self.tab_scroll())
            .get(index)?
            .body
            .x;
        Some((index, x - slot))
    }

    /// Perform what a piece of chrome asked for. The one place any of it
    /// happens, so the container's invariants stay in one file.
    fn apply(&mut self, ws: &WorkspaceDoc, out: Outcome) -> bool {
        match out {
            Outcome::Ignored => false,
            Outcome::Consumed => true,
            Outcome::SelectTab(i) => self.select(i),
            Outcome::CloseTab(i) => self.close_requested(i),
            Outcome::MoveTab { from, to } => self.move_tab(from, to),
            Outcome::NewTab => self.open_new_tab_menu(),
            Outcome::NewChildDocument(parent) => self.prompt_new_child_document(parent),
            Outcome::Search => self.open_search(),
            Outcome::OpenHelp => self.open_help_beside(),
            Outcome::Help(action) => self.help_action(action),
            Outcome::OpenRailOverflow => self.open_rail_overflow(),
            Outcome::OpenMiniAppPin(id) => self.open_mini_app_pin(id),
            Outcome::OpenMiniAppPins => self.open_mini_app_pins(None),
            Outcome::OpenNode(id)
                if self.explore.navigator_mode() == crate::panes::explore::NavigatorMode::Files =>
            {
                self.ask_pane(PaneRequest::SaveFile(koru_core::DocumentId::from_uuid(
                    id.as_uuid(),
                )))
            }
            Outcome::OpenNode(id) => self.open_from_explore(ws, id),
            // A note is a document: the ordinary open path, seeded on first
            // open by the shell. It only looks like a file row because the
            // glyph that offered it sits on one.
            Outcome::OpenNote(id) => self.open_from_explore(ws, id),
            // Alt+click on a document or chat row: the place chooser at the
            // press, answered through the same door a document's is.
            Outcome::ChoosePlace { reference, at } => self.open_place_chooser(reference, at),
            // The Agents navigator: focus the tab already on this session,
            // else open one bound to it (never a launch).
            //
            // **A session a run is driving opens read-only** (ADR-361). The
            // run holds its controller, so a tab that attached would be
            // asking for a lease the orchestrator has; the tab watches
            // instead, and the control at the foot of the chat is how a
            // person asks for it.
            Outcome::OpenSession(id) => {
                if self.explore.session_belongs_to_a_run(id) {
                    self.open_session_tab_watching(id)
                } else {
                    self.open_session_tab_for_existing(id)
                }
            }
            // A run row: focus the tab already showing it, else open one.
            Outcome::OpenRun(run) => self.open_run_tab(run),
            // The Chats view: a row focuses the tab already showing that chat
            // or opens one; *New chat* opens a fresh one; Delete and the row
            // menu ask first, through the one confirmation.
            Outcome::OpenAiChat(chat) => self.open_ai_chat_tab_for(chat),
            Outcome::OpenSocials => {
                self.show_navigator(crate::panes::explore::NavigatorMode::Socials)
            }
            Outcome::NewAiChat => self.open_ai_chat_tab(),
            // The Bots heading's `+`: the New bot dialog (O155).
            Outcome::CreateBot => self.open_new_bot_dialog(new_bot::Opener::Elsewhere),
            Outcome::DeleteAiChats(chats) => self.ask_delete_chats(chats),
            Outcome::AiChatMenu { chats, at } => self.open_chat_menu(chats, at),
            Outcome::PinAiChat(chat, pinned) => self.pin_ai_chat(chat, pinned),
            // The Agents tree's mutations: every one a typed verb to the
            // session host, with the tree reflecting the catalog that answers
            // — the container keeps no project truth (ADR-264, Q-E6).
            Outcome::NewAgentProject => {
                self.prompt_new_agent_project();
                true
            }
            Outcome::AgentTreeMenu { project, at } => self.open_agent_tree_menu(project, at),
            Outcome::AgentSessionMenu { session, at } => self.open_session_menu(session, at),
            Outcome::AgentRunMenu { runs, at } => self.open_run_menu(runs, at),
            Outcome::AgentScheduleMenu { schedules, at } => self.open_schedule_menu(schedules, at),
            // The drag's answer to the menu's Delete: same verb, same door,
            // same question.
            Outcome::TrashRuns(runs) => self.queue_run_trash(runs),
            Outcome::MoveSessionToProject { session, project } => {
                if let Some(sender) = self.session_verbs() {
                    sender.assign_project(session, project);
                }
                true
            }
            Outcome::DownloadFile(id) => {
                // Say so on the row before the request leaves: the fetch may wait
                // on a sleeping peer, and a press with no visible answer reads as
                // a press that missed.
                self.explore
                    .set_file_state(id, crate::panes::explore::FileState::Fetching);
                self.ask_pane(PaneRequest::DownloadFile(koru_core::DocumentId::from_uuid(
                    id.as_uuid(),
                )))
            }
            Outcome::OpenFile(id) => self.ask_pane(PaneRequest::OpenFile(
                koru_core::DocumentId::from_uuid(id.as_uuid()),
            )),
            Outcome::RenameImage(id) => self.rename_image(ws, id),
            Outcome::Tasks(request) => self.apply_tasks_rail(request),
            // A drag's commit needs `&mut ws`, which the release path holds; it
            // is handled directly in `mouse_up` rather than here, so this arm is
            // only here to keep the match exhaustive.
            Outcome::MoveNodes { .. } => false,
            Outcome::ToggleSidebar => self.toggle_sidebar(),
            Outcome::ToggleContext => self.toggle_context(),
            // Swapping the open document, picking a folder and starting a
            // process are all the shell's; a view has neither the data
            // directory nor a `Window`. So each is recorded and drained.
            Outcome::SwitchWorkspace(id) => self.open_workspace(id),
            Outcome::ToggleWorkspacePin(id) => {
                let handled = self
                    .act_on_listed(id, |controller, workspace| {
                        controller.perform(koru_workspaces_ui::Action::TogglePinned(workspace));
                    })
                    .is_some();
                self.arm_workspaces_poll();
                handled
            }
            Outcome::RetryWorkspaceOperation => {
                if let Some(owner) = self.current_profile_id() {
                    self.workspace_controller
                        .borrow_mut()
                        .retry_for(crate::manage::workspaces::catalog_profile(owner));
                }
                self.arm_workspaces_poll();
                true
            }
            Outcome::ReorderWorkspace { workspace, before } => {
                let handled = self
                    .act_on_listed(workspace, |controller, workspace| {
                        controller.reorder_before(
                            workspace,
                            before.map(crate::manage::workspaces::catalog_workspace),
                        )
                    })
                    .unwrap_or(false);
                self.arm_workspaces_poll();
                handled
            }
            // The popover stays open on its main page, and lists the new
            // Profile's workspaces once the switch has happened (the review's
            // artboard). The window lands on the workspace that Profile
            // last had open — each Profile keeps its own window settings.
            Outcome::SwitchProfile(id) => self.ask_pane(PaneRequest::SwitchProfile(id)),
            Outcome::OpenProfileInNewWindow(id) => {
                self.ask_pane(PaneRequest::OpenProfileInNewWindow(id))
            }
            Outcome::NewWorkspace => self.prompt_new_workspace(),
            Outcome::NewProfile => self.open_profile_creation(),
            Outcome::SubscribeCloud => {
                self.ask_pane(PaneRequest::OpenWebsite(crate::website::page_url(
                    &crate::website::origin(),
                    crate::format::lang(),
                    crate::website::Page::Pricing,
                )))
            }
            Outcome::ImportContent => self.open_import_menu(),
            Outcome::ManageWorkspace(id) => {
                let owner = self
                    .workspace_facts(id)
                    .and_then(|workspace| workspace.owner);
                self.workspace_controller
                    .borrow_mut()
                    .set_selected(Some(crate::manage::workspaces::catalog_workspace(id)));
                self.open_manage_workspaces(owner)
            }
            Outcome::ManageWorkspaces => self.open_manage_workspaces(None),
            // The Unassigned row's *Move to…*: the window's workspace menu,
            // whose *Move to Profile ▸* flyout is the destination picker,
            // anchored beside the row (root-catalog §3.6).
            Outcome::MoveUnassigned(id) => {
                let at = self
                    .explore
                    .unassigned_move_anchor(self.explore_popover_area(), self.viewport, id)
                    .unwrap_or(self.pointer);
                self.open_workspace_menu(id, at, true)
            }
            // *Restore Profile*: the batch restore, through the controller
            // that holds the vouched client; its outcome arrives as the
            // controller's notice (§3.7, §6.3).
            Outcome::RestoreProfile { profile, deletion } => {
                self.workspace_controller.borrow_mut().perform(
                    koru_workspaces_ui::Action::RestoreProfile(
                        crate::manage::workspaces::catalog_profile(profile),
                        deletion,
                    ),
                );
                self.arm_workspaces_poll();
                true
            }
            // *Restore to {Profile}*: the controller's own question, drawn
            // by this window like its other confirmations, then one Store
            // call; the outcome arrives as its notice. Not offered to the
            // controller at all while it would refuse.
            Outcome::RestoreWorkspaceTo { workspace, profile } => self.ask_restore_workspace_to(
                crate::manage::workspaces::catalog_workspace(workspace),
                crate::manage::workspaces::catalog_profile(profile),
            ),
            Outcome::OpenSyncSettings => self.open_sync_settings_tab(),
            Outcome::ReviewDocumentDeletions => {
                self.review_document_deletions = true;
                true
            }
            Outcome::ManageProfile(profile) => {
                self.open_manage(crate::manage::Page::Profile(profile))
            }
            Outcome::ManageCloud => self.open_manage(crate::manage::Page::Cloud),
            Outcome::WorkspaceMenu { workspace, at } => {
                self.open_workspace_menu(workspace, at, false)
            }
            Outcome::OpenSettings => self.open_settings_tab(),
            Outcome::OpenHome => self.open_home_tab(),
            Outcome::OpenRecentDocument(id) => self.open_recent_document(id),
            Outcome::NodeMenu {
                nodes,
                at,
                from_button,
            } => self.open_node_menu(nodes, at, from_button),
            Outcome::LibraryMenu { at } => self.open_library_menu(at),
            // **`queue_trash`, not `queue_trash_nodes`.** This is the drag onto
            // the Trash row — a second way in, and the one that carries several
            // rows at once. Routing it straight to the node path was why
            // *Move 2 items to trash* did nothing while the row menu worked:
            // the same fix has to answer every route, and there are two.
            Outcome::TrashNodes(ids) => self.queue_trash(ids),
            Outcome::OpenTrash => self.open_trash_tab(),
            Outcome::NewDocument => {
                // The same modal the taskbar's *New document* opens, rather than
                // a second way to make one. With no Store workspace the same
                // entry point asks for a workspace first; a document has
                // nowhere durable to belong yet.
                self.prompt_new_document();
                true
            }
            Outcome::NewCanvas => self.new_canvas(),
            // **Import is one choice everywhere**: files or content, from
            // the same list, whichever navigator mode the `…` was in.
            Outcome::ImportFiles => self.open_import_menu(),
            // **The task is in the document this column is about**, so this is
            // the ordinary navigation to a node, not an open — the same request
            // the Tasks tab's own row makes, through the same door.
            Outcome::RevealTask(node) => match self.active_document {
                Some(document) => self.open_task_node(document, node, false),
                None => false,
            },
            Outcome::SaveVersion => {
                // **The button is unchanged**, deliberately: it still takes the
                // unnamed snapshot it always took, and Ctrl+S is the way to name
                // one. Routing the button through the modal as well would put a
                // prompt in front of a control that has never had one — a
                // behavior change to something nobody asked to change. If the
                // two should agree, that is a decision to take on purpose.
                self.document_history.save_with_label(None);
                true
            }
            Outcome::CompareVersions(left, right) => {
                self.document_history.compare(left, right);
                true
            }
            Outcome::CompareWithCurrent(key) => {
                self.document_history.compare_with_current(key);
                true
            }
            // **The pane owns the text and the container owns the clipboard**,
            // the boundary every other copy in this app keeps — and the same
            // `put_system_text` the error dialog's *Copy* uses, so what lands
            // there pastes as plain text.
            Outcome::CopyCloudDetails => self.copy_cloud_details(),

            // A view cannot move or close its own window — it holds no `Window`
            // — so these are recorded and the shell drains them inside the same
            // press. Dragging in particular has to happen there: winit only
            // honours it while the button that asked is still down.
            Outcome::DragWindow => self.ask_window(WindowRequest::Drag),
            Outcome::Minimise => self.ask_window(WindowRequest::Minimise),
            Outcome::ToggleMaximise => self.ask_window(WindowRequest::ToggleMaximise),
            Outcome::CloseWindow => self.ask_window(WindowRequest::Close),
            Outcome::TogglePin => self.ask_window(WindowRequest::TogglePin),
            Outcome::HideToTray => self.ask_window(WindowRequest::HideToTray),
        }
    }

    fn ask_window(&mut self, req: WindowRequest) -> bool {
        self.window_request = Some(req);
        true
    }

    /// Commit an explore drag: move each carried node into a contiguous run at
    /// the resolved anchor, as one undo step.
    ///
    /// The cache already shows this landing — the drag animated to it — so this
    /// does not rebuild; [`refresh_explore`] holds the rebuild while the
    /// release slide plays out, then confirms it for free.
    ///
    /// Placing in increasing index order (`base`, `base + 1`, …) is what makes
    /// a multi-move land contiguous regardless of where each node came from:
    /// `mov_to` sets an absolute index, and a later insert at a higher index
    /// never disturbs an earlier one.
    fn move_nodes(
        &mut self,
        ws: &mut WorkspaceDoc,
        nodes: Vec<NodeId>,
        target: DropTarget,
    ) -> bool {
        // **An Explore row names a document**, so a drag there reorders the
        // *manifest*, not the tree of whatever document is open. Same reasoning
        // as opening one: the ids in these rows are `DocumentId`s, and the shell
        // owns the workspace.
        //
        if let Some(entries) = self.entries.clone() {
            let selected: HashSet<koru_core::DocumentId> = nodes
                .iter()
                .filter_map(|node| {
                    entries
                        .iter()
                        .find(|entry| entry.id.as_uuid() == node.as_uuid())
                        .map(|entry| entry.id)
                })
                .collect();
            // Only selected roots travel independently. A selected child of a
            // selected parent rides with that parent's manifest subtree.
            let roots: Vec<koru_core::DocumentId> = nodes
                .iter()
                .filter_map(|node| {
                    entries
                        .iter()
                        .find(|entry| entry.id.as_uuid() == node.as_uuid())
                        .map(|entry| entry.id)
                })
                .filter(|id| {
                    let mut parent = entries
                        .iter()
                        .find(|entry| entry.id == *id)
                        .and_then(|e| e.parent);
                    while let Some(ancestor) = parent {
                        if selected.contains(&ancestor) {
                            return false;
                        }
                        parent = entries
                            .iter()
                            .find(|entry| entry.id == ancestor)
                            .and_then(|entry| entry.parent);
                    }
                    true
                })
                .collect();
            if roots.is_empty() {
                return false;
            }

            let (parent, base, append) = match &target {
                // Onto the empty area below the tree: the top level, at the end.
                DropTarget::Library => (None, 0, true),
                DropTarget::Row { node, zone } if *zone == DropZone::Nest => (
                    entries
                        .iter()
                        .find(|e| e.id.as_uuid() == node.as_uuid())
                        .map(|e| e.id),
                    0,
                    true,
                ),
                DropTarget::Row { node, zone } => {
                    let onto = entries.iter().find(|e| e.id.as_uuid() == node.as_uuid());
                    let parent = onto.and_then(|e| e.parent);
                    // Count in the list after the carried roots have been
                    // lifted out, matching the manifest move coordinate.
                    let before = entries
                        .iter()
                        .filter(|entry| entry.parent == parent)
                        .filter(|entry| !roots.contains(&entry.id))
                        .take_while(|entry| Some(entry.id) != onto.map(|entry| entry.id))
                        .count();
                    let base = before + usize::from(*zone == DropZone::After);
                    (parent, base, false)
                }
            };
            // First gather the roots at the destination's end. Moving directly
            // to final indices is order-dependent when some selected rows sit
            // on each side of the target (A,C after D used to become A,D,C).
            // Once gathered, increasing final indices are stable and preserve
            // the visible selection order.
            for id in &roots {
                self.ask_pane(koru_workspace_host::PaneRequest::MoveDocument {
                    id: *id,
                    parent,
                    index: usize::MAX,
                });
            }
            if !append {
                for (offset, id) in roots.into_iter().enumerate() {
                    self.ask_pane(koru_workspace_host::PaneRequest::MoveDocument {
                        id,
                        parent,
                        index: base + offset,
                    });
                }
            }
            return true;
        }

        // A carried node nested under another carried one rides along with the
        // parent's subtree move; moving it again would fight that, so drop it.
        let carried: HashSet<NodeId> = nodes.iter().copied().collect();
        let roots: Vec<NodeId> = nodes
            .iter()
            .copied()
            .filter(|n| {
                !ws.ancestors(*n)
                    .map(|a| a.iter().any(|a| carried.contains(a)))
                    .unwrap_or(true)
            })
            .collect();

        // The anchor index is the target's place among its **non-carried**
        // siblings. `move_node` removes a node before inserting it, so an index
        // counted against the full list would be off by however many carried
        // nodes sat below it — counting only the non-carried is what makes a
        // multi-move land contiguous regardless of where each node came from.
        let (parent, base, append) = match target {
            DropTarget::Library => {
                let base = ws
                    .children(Parent::Root)
                    .unwrap_or_default()
                    .iter()
                    .filter(|n| !carried.contains(n))
                    .count();
                (Parent::Root, base, false)
            }
            DropTarget::Row {
                node,
                zone: DropZone::Nest,
            } => (Parent::Node(node), 0, true),
            DropTarget::Row { node, zone } => {
                let parent = match ws.parent(node) {
                    Ok(p) => p,
                    Err(_) => {
                        self.explore.clear_animation();
                        self.explore_stale = true;
                        return false;
                    }
                };
                let siblings = ws.children(parent).unwrap_or_default();
                let target_si = ws.sibling_index(node).unwrap_or(0);
                let non_carried_before = siblings[..target_si]
                    .iter()
                    .filter(|n| !carried.contains(n))
                    .count();
                let base = non_carried_before + usize::from(zone == DropZone::After);
                (parent, base, false)
            }
        };

        // One Ctrl+Z reverts the whole drag — the same bracket the editor uses
        // around a compound edit.
        ws.begin_group();
        for (k, node) in roots.iter().enumerate() {
            let parent_len = ws.children(parent).map(|c| c.len()).unwrap_or(0);
            // `move_node` errors on an out-of-range index, and a node already in
            // `parent` is removed before insert (so its reduced length is one
            // less). Account for both: append for Nest, clamp otherwise.
            let already_here = matches!(ws.parent(*node), Ok(p) if p == parent);
            let max_idx = if already_here {
                parent_len.saturating_sub(1)
            } else {
                parent_len
            };
            let idx = if append {
                max_idx
            } else {
                (base + k).min(max_idx)
            };
            let _ = ws.move_node(*node, parent, idx);
        }
        ws.checkpoint();
        true
    }

    /// Ask the shell for something.
    ///
    /// **Queued, not stored in a slot.** It was one `Option`, so a turn that
    /// asked twice kept only the *last* ask and dropped the rest without a word
    /// — six documents dragged to the Trash produced six requests and one
    /// binning. Anything that answers a gesture with several asks hits that, and
    /// it fails silently every time, so the container holds all of them and the
    /// shell drains them in order.
    fn ask_pane(&mut self, req: PaneRequest) -> bool {
        if matches!(req, PaneRequest::Switch(_) | PaneRequest::SwitchProfile(_))
            && self.socials_window_close_veto()
        {
            return true;
        }
        self.pane_requests.push_back(req);
        true
    }

    /// Turn a hit into what it means. Chrome reports; this decides.
    ///
    /// `(x, y)` is the press's own position. `x` is what the tab travels with
    /// once the pointer starts carrying it; `y` is where a tear-off is measured
    /// from.
    fn press(&mut self, hit: Hit, x: f32, y: f32, ctrl: bool) -> Outcome {
        // The offline chip is handled at the top of `mouse_down`, not here — it
        // is not a `Hit` variant, and dismissing it has to answer a press
        // anywhere at all rather than only the ones the caption claims.
        match hit {
            Hit::Tab(i) => {
                self.ensure_tab_widths();
                let slot = tabs::layout(self.strip(), &self.tab_widths(), self.tab_scroll())
                    .get(i)
                    .map_or(x, |t| t.body.x);
                *self.group_drag_mut() = Some(panes::TabDrag {
                    index: i,
                    grab_dx: x - slot,
                    x,
                    origin_y: y,
                    y,
                });
                Outcome::SelectTab(i)
            }
            Hit::TabClose(i) => Outcome::CloseTab(i),
            Hit::NewTab => Outcome::NewTab,
            Hit::TabScroll => {
                self.ensure_tab_widths();
                let strip = self.strip();
                if let Some(thumb) =
                    tabs::scroll_thumb(strip, &self.tab_widths(), self.tab_scroll())
                {
                    self.set_tab_scroll_drag(Some(x - thumb.x));
                } else {
                    self.set_tab_scroll(tabs::scroll_from_pointer(strip, &self.tab_widths(), x));
                }
                Outcome::Consumed
            }
            Hit::ToggleSidebar => {
                // The hint has been acted on; it must not sit there afterwards
                // re-explaining what just happened, with its verb flipped.
                self.toggle_tip_muted = true;
                Outcome::ToggleSidebar
            }
            // A dimmed toggle (the column has nothing to show) swallows the
            // press rather than opening an empty column.
            Hit::ToggleContext if !self.context_has_sections() => Outcome::Consumed,
            Hit::ToggleContext => Outcome::ToggleContext,
            // The lane's New opens the same launcher as Ctrl+N.
            Hit::New => {
                return if self.open_launcher() {
                    Outcome::Consumed
                } else {
                    Outcome::Ignored
                };
            }
            Hit::Search => {
                return if self.open_search() {
                    Outcome::Consumed
                } else {
                    Outcome::Ignored
                };
            }
            Hit::HostAction => Outcome::Consumed,
            Hit::Caption => Outcome::DragWindow,
            Hit::Window(CaptionAction::Minimise) => Outcome::Minimise,
            Hit::Window(CaptionAction::ToggleMaximise) => Outcome::ToggleMaximise,
            // **Ctrl and the ✕ puts Koru in the tray rather than quitting
            // it.** The plain ✕ still quits, so the ordinary gesture keeps its
            // ordinary meaning and going to the tray is something you have to
            // mean — the same modifier that means "somewhere else" everywhere
            // it already appears here.
            Hit::Window(CaptionAction::Close) if ctrl => Outcome::HideToTray,
            Hit::Window(CaptionAction::Close) => Outcome::CloseWindow,
            Hit::Window(CaptionAction::WindowMenu) => self
                .window_menu_button()
                .and_then(|button| button.action_at(x, y))
                .map_or(Outcome::Ignored, |action| {
                    self.run_icon_action(action, x, y)
                }),
            Hit::Sidebar | Hit::Context => Outcome::Consumed,
            Hit::Content => Outcome::Ignored,
        }
    }

    /// Bring the tab that is about to be drawn up to date with the document.
    ///
    /// Called from two places, and both are needed: `adopt`, so a change that
    /// has just landed is on screen in the frame it asks for; and `draw_frame`,
    /// so a tab that was in the background while the changes arrived settles
    /// the moment it is switched to. A no-op unless something is owed, which is
    /// almost every frame.
    ///
    /// A draft is skipped for the reason it is skipped in `adopt`: it is a view
    /// over its own private document, not this window's.
    ///
    /// **A leaf is not reflowed again here.** `TabView::catch_up` settles it
    /// through `Editing::catch_up`, which lays out as its fourth step — a caret
    /// re-anchored against the merged CRDT is only *queued* until it does, so
    /// the layout cannot be somebody else's to arrange. Reflowing again would be
    /// a second O(rows) pass on the path AGENTS.md's responsiveness rules are
    /// about ([ADR-343-overlaycatchup](../../../docs/decisions/README.md)).
    fn catch_up_active(&mut self, ws: &WorkspaceDoc) {
        // A note in a tab of its own shows no title row: its name is resolved
        // (plan A2), and a row holding its empty root text would invite
        // typing into a title nothing reads.
        if std::mem::take(&mut self.hide_page_title_rows) {
            let pages = &self.page_of;
            for (_, group) in self.panes.iter_groups_mut() {
                for tab in group.tabs_mut().iter_mut() {
                    if let Some(document) = tab.document
                        && matches!(pages.get(&document), Some(Some(_)))
                        && let TabView::Leaf(leaf) = &mut tab.view
                        && leaf.has_title_row()
                        && leaf.body().root.is_some_and(|root| ws.read(root).is_ok())
                    {
                        leaf.hide_title_row(ws);
                    }
                }
            }
        }
        // **The active tab of every pane**, because every visible pane draws
        // its active tab from the document as it now stands: a page beside the
        // focused terminal is on screen, and an edit that arrives from the
        // bridge or a peer has to reach it as much as one in the focused pane.
        let mut changed = false;
        let focused = self.panes.focused_path().clone();
        for (path, group) in self.panes.iter_groups_mut() {
            let tab = group.tabs_mut().active_mut();
            // Local input refreshes its own editor, and the host adopts into
            // other windows. A sibling split is neither: drain its tracker
            // before checking staleness. Hidden tabs still do no layout work.
            if path != focused
                && tab.draft.is_none()
                && tab.whats_new.is_none()
                && let Some(leaf) = tab.view.retained_leaf_mut()
                && leaf.body().root.is_some_and(|root| ws.read(root).is_ok())
            {
                leaf.body_mut().defer_pending(ws);
            }
            changed |= Self::catch_up_tab(tab, ws);
        }
        if changed {
            self.explore_stale = true;
        }
    }

    /// After a paste changed the document it landed in. **A draft's private
    /// document** asks for promotion; **the window's document** is shown by
    /// every other pane on it, which main's split-pane sync adopts at once.
    /// Never both: `ws` is the window's document, and handing it to the
    /// siblings after a write into a draft would adopt the wrong one.
    fn settle_paste(&mut self, ws: &WorkspaceDoc) {
        if self.tabs().active_tab().draft.is_some() {
            self.promote_draft();
        } else {
            self.adopt_siblings(ws);
        }
    }

    /// Bring every other tab in this window up to date after a local edit to `ws`.
    ///
    /// `App::adopt_others` notifies *other windows* when this window edits the
    /// workspace document, skipping this window so the editor that just typed
    /// does not rebuild over its own caret placement. Inside this window,
    /// however, another split pane (or a background tab) may be showing the
    /// same document. Each view owns its own [`ChangeTracker`]: a leaf that
    /// authored the edit has already settled its own tracker, so draining every
    /// tab here is a no-op for the author and queues the diff for every sibling
    /// tab; [`catch_up_active`](Self::catch_up_active) then settles the visible
    /// split panes immediately.
    pub(super) fn adopt_siblings(&mut self, ws: &WorkspaceDoc) {
        let focused_path = self.panes.focused_path().clone();
        let focused_active = self.panes.focused().tabs().active();
        for (path, group) in self.panes.iter_groups_mut() {
            let active = group.tabs().active();
            for (i, t) in group.tabs_mut().iter_mut().enumerate() {
                if t.draft.is_none() {
                    if path == focused_path
                        && i == focused_active
                        && let TabView::Tasks(tasks) = &mut t.view
                    {
                        if let Some(leaf) = tasks.body_leaf_in(ws) {
                            leaf.body_mut().defer_pending(ws);
                        }
                    } else {
                        t.view.adopt_cheap(ws);
                    }
                }
                if i != active {
                    t.invalidate_size();
                }
            }
        }
        self.catch_up_active(ws);
    }

    /// Settle one tab against the document; whether it had anything to take.
    fn catch_up_tab(tab: &mut Tab, ws: &WorkspaceDoc) -> bool {
        if tab.draft.is_some() {
            return false;
        }
        if let TabView::Leaf(l) = &tab.view
            && let Some(root) = l.body().root
            && ws.read(root).is_err()
        {
            crate::mainview::nav_debug::nav_debug!(
                "[koru:nav] catch-up skip root_in_ws=false rows={}",
                l.body().rows.len(),
            );
            return false;
        }
        let rows_before = match &tab.view {
            TabView::Leaf(l) => l.body().rows.len(),
            _ => 0,
        };
        let structural = match &tab.view {
            TabView::Leaf(l) => l.body().is_stale(),
            _ => false,
        };
        if !tab.view.catch_up(ws) {
            return false;
        }
        if let TabView::Leaf(l) = &tab.view {
            crate::mainview::nav_debug::nav_debug!(
                "[koru:nav] catch-up root_in_ws=true pending_structural={structural} rows_before={rows_before} rows_after={}",
                l.body().rows.len(),
            );
        }
        true
    }

    /// **The active tab asked to be shown on the Tasks page.**
    ///
    /// Drained where the container already sweeps the active leaf after a
    /// dispatch, and only from the active one: the ask comes from a menu, and
    /// a menu is only ever open over the tab in front.
    pub(crate) fn drain_task_view_request(&mut self, ws: &WorkspaceDoc) -> bool {
        let (node, list) = match &mut self.tabs_mut().active_mut().view {
            TabView::Leaf(l) => (View::take_wants_task_view(l), View::take_wants_task_list(l)),
            _ => (None, None),
        };
        // A title's list chip: the list's page, through the door *Go to list*
        // and the Tasks page's own list chip use.
        let listed = list.is_some_and(|list| self.go_to_task_list(list));
        let revealed = match node {
            Some(node) => self.reveal_task_in_tasks_view(ws, node),
            None => false,
        };
        listed || revealed
    }

    /// **The active document's page menu asked for *Global settings*.** The
    /// Settings tab — opened, or the one already open — on its Editor page,
    /// where the defaults that menu overrides per page live. From the active
    /// tab only, for the reason above: the menu was open over it.
    pub(crate) fn drain_global_settings_request(&mut self) -> bool {
        let wanted = match &mut self.tabs_mut().active_mut().view {
            TabView::Leaf(l) => View::take_wants_global_settings(l),
            _ => false,
        };
        wanted && self.open_settings_page(koru_settings_ui::PageId::Editor)
    }

    /// Take the task activity every open tab's editor owes, leaving none
    /// behind ([ADR-286]).
    ///
    /// **Every tab, not just the active one.** A tab that is not on screen is
    /// still a live `Body`, and a command applied from a menu or the explore
    /// column can land on a document another tab is rooted at; draining only
    /// what is in front would strand those intents until that tab happened to
    /// be clicked. The sweep costs a `mem::take` of an empty `Vec` per tab.
    ///
    /// [ADR-286]: ../../../docs/decisions/ADR-276-300.md#adr-286-taskboundary--six-canonical-commands-own-task-state-and-every-host-is-a-thin-wrapper-around-them
    pub fn take_task_activity(&mut self) -> Vec<koru_editor::tasks::TaskActivity> {
        let mut owed = Vec::new();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                let leaf = match &mut tab.view {
                    TabView::Leaf(leaf) => Some(leaf),
                    // The note above a Tasks page runs the same commands.
                    TabView::Tasks(t) => t.body_leaf_mut(),
                    _ => None,
                };
                if let Some(leaf) = leaf {
                    owed.extend(Editing::body_mut(leaf).take_task_activity());
                }
            }
        }
        // **A canonical command ran in an editor**, which is the one signal that
        // covers `/due`, the checkbox and every menu row that acts on a document
        // this window holds. Noticed here because this is the sweep that already
        // visits every tab after every dispatched event.
        //
        // **All three surfaces, not one.** Until this call it invalidated the
        // context column alone, and the Tasks page and the rail's numbers were
        // left on their own half-minute deadline — so typing `/task` put a row
        // in a document, and the queue it belonged to went on saying *Nothing
        // waiting* while the number beside it had already moved. Two readings
        // of one workspace, disagreeing on screen, for up to thirty seconds.
        //
        // The refresh is still gated where it was: `tasks_changed` marks, and
        // each surface pays only if it is visible. What changes is that the
        // marking is caused by the edit rather than by a clock.
        // **The invalidation that used to be here moved to
        // [`note_task_activity`](Self::note_task_activity)**, which the
        // dispatcher calls with the written document in hand — so the mark
        // can carry the write's version rather than only the fact of it.
        owed
    }

    /// The tasks every open tab's editor has changed the text of, taken.
    ///
    /// **Every tab, for the same reason [`take_task_activity`] sweeps them
    /// all** — a menu row or an explore-column action can edit a document
    /// another tab is rooted at. The boundary sorts out what that means: a task
    /// edited where the caret is not ends immediately, since there is no caret
    /// there to leave it later.
    ///
    /// [`take_task_activity`]: Self::take_task_activity
    fn take_task_text_edits(&mut self) -> Vec<koru_core::EntityRef> {
        let mut edited = Vec::new();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::Leaf(leaf) = &mut tab.view {
                    edited.extend(Editing::body_mut(leaf).take_task_text_edits());
                }
            }
        }
        edited
    }

    /// **One dispatched event's worth of editing, resolved into ended bursts**
    /// ([ADR-286]). The caller emits them.
    ///
    /// The caret is the *active* tab's, because that is where a window's caret
    /// is, and it is read behind a closure so an event that edited no task and
    /// left no burst open costs a `Vec::is_empty` per tab and nothing else.
    ///
    /// [ADR-286]: ../../../docs/decisions/ADR-276-300.md#adr-286-taskboundary--six-canonical-commands-own-task-state-and-every-host-is-a-thin-wrapper-around-them
    pub(crate) fn drain_content_bursts(&mut self, ws: &WorkspaceDoc) -> Vec<koru_core::EntityRef> {
        let edits = self.take_task_text_edits();
        let Self {
            panes, task_caret, ..
        } = self;
        task_caret.dispatched(edits, || match &panes.focused().tabs().active_tab().view {
            TabView::Leaf(leaf) => Editing::body(leaf).caret_task(ws),
            _ => None,
        })
    }

    /// **A close took the row this window's burst was open on** ([ADR-286]).
    ///
    /// Called from the tail every close path shares. It asks whether the task
    /// still has a row *anywhere* in the strip rather than whether the closed
    /// tab held it, because a document can be open in two tabs and the burst
    /// belongs to the caret, not to a tab index that has just been renumbered.
    ///
    /// At most one burst per window can be open (see [`TaskCaret`]), so this is
    /// a field test in the ordinary case and a walk of the remaining tabs' rows
    /// only when somebody was mid-edit as a tab went.
    ///
    /// [`TaskCaret`]: crate::tasks::TaskCaret
    /// [ADR-286]: ../../../docs/decisions/ADR-276-300.md#adr-286-taskboundary--six-canonical-commands-own-task-state-and-every-host-is-a-thin-wrapper-around-them
    fn flush_closed_tab_bursts(&mut self) {
        let Some(open) = self.task_caret.open() else {
            return;
        };
        let node = open.node_id();
        let still_shown = self.panes.iter_groups().any(|(_, g)| {
            g.iter_tabs().any(|tab| match &tab.view {
                TabView::Leaf(leaf) => Editing::body(leaf).row(node).is_some(),
                _ => false,
            })
        });
        if still_shown {
            return;
        }
        let ended = self.task_caret.gone();
        crate::tasks::content_changed(&ended);
    }

    /// `visible` is whether the column has any width to draw into. A shut
    /// sidebar still tracks that the tree is stale — it just does not pay to
    /// build rows nobody can see, and builds them when it opens.
    fn refresh_explore(&mut self, ws: &WorkspaceDoc, visible: bool) {
        self.sync_sidebar_mode_width();
        if self
            .document_appearances
            .set_workspace(self.current_workspace())
        {
            self.explore.set_document_appearances(Default::default());
        }
        if self.entries.is_some()
            && let Some(document) = self.active_document
            && ws.own_document_id() == Some(document)
            && let Some(root) = koru_workspace::document_root(ws)
            && let Ok(node) = ws.read(root)
        {
            let id = NodeId::from_uuid(document.as_uuid());
            let appearance = crate::panes::explore::DocumentAppearance::from_node(&node);
            self.document_appearances.observe(id, appearance.clone());
            self.explore.set_document_appearance(id, appearance);
        }
        // A structural change in the active tab — a row added, deleted or moved,
        // local or remote — changes what the explore tree shows. `rebuild` sets
        // the body's flag; drain it here so a deleted code block disappears from
        // the tree on the next frame rather than when something else happens.
        if let TabView::Leaf(l) = &mut self.tabs_mut().active_mut().view {
            if l.take_structure_dirty() {
                self.explore_stale = true;
                // A row deleted or moved changes which tasks this document
                // holds, and no task command ran to say so.
                self.context_tasks_stale = true;
            }
        }
        // Somebody else may have taken back something this window binned. Cheap
        // — the set is only what this session deleted — and this already runs
        // once per structural change.
        self.notice_restores(ws);
        if self.explore_stale
            && visible
            // While a drag is armed the cache is authoritative — rebuilding
            // would fight the in-flight reorder — and while the release slide
            // is settling the cache already matches the move, so a rebuild can
            // wait until the motion is done. Either way `explore_stale` stays
            // true so the rebuild happens the moment it can.
            && !self.explore.drag_armed()
            && !self.explore.slides_animating()
            // Held while a title is being typed, for the same reason the tab
            // label is: the tree shows that name too, and a row that changes
            // width and re-sorts on every keystroke is worse than one that
            // waits. The flag survives, so the rebuild lands the moment the
            // caret leaves.
            && self.naming.is_none()
        {
            // **From the manifest when there is one.** `rebuild(ws)` projects
            // from the document in hand, which store-backed is the *active
            // document* — so Explore listed that page's nested documents rather
            // than the workspace's, which is to say nothing at all.
            match &self.entries {
                Some(entries) => self.explore.rebuild_from_entries(entries),
                None => self.explore.rebuild(ws),
            }
            self.explore_stale = false;
        }
        // A row asked for by `ExploreView::reveal` — a search result's document
        // — brought into the band. Here rather than at the `reveal` call because
        // this is the first point after the rows are rebuilt, and the row it
        // wants may not have existed before that; the request survives a miss,
        // so it also covers the case where the column was shut or the window was
        // still swapping workspaces.
        if visible {
            self.explore.apply_reveal(self.explore_area());
        }
        self.sync_taskbar_recents();
        // Never highlight a draft's private root in the library tree.
        let selected =
            if self.explore.navigator_mode() == crate::panes::explore::NavigatorMode::Agents {
                // The Agents rows are keyed by the session's UUID bytes, so the
                // row to mark is the active session tab's session — a document id
                // could never match one, and the reverse also holds.
                //
                // **And a run's row the same way** (ADR-379). A run row is
                // keyed by the run's own uuid, so the tab showing a run cards
                // its row exactly as a session tab cards its session's — the
                // the maintainers' *active selection style background*, from the painter
                // the library already uses. Without this arm the reveal's own
                // `set_selected` was undone by the next frame.
                match &self.tabs().active_tab().view {
                    TabView::Session(view) => view.session.map(|s| NodeId::from_uuid(s.as_uuid())),
                    TabView::Run(view) => view.run().map(|r| NodeId::from_uuid(r.as_uuid())),
                    _ => None,
                }
            } else if self.explore.navigator_mode() == crate::panes::explore::NavigatorMode::Files {
                // Files use the explicit selection, independent of the open tab.
                None
            } else if self.tabs().active_tab().draft.is_some() {
                self.tabs()
                    .active_tab()
                    .draft
                    .as_ref()
                    .and_then(|d| d.library_anchor)
                    .filter(|&id| ws.read(id).is_ok())
            } else if self.entries.is_some() {
                // **From the manifest's coordinate system, matching the rows.**
                // `rebuild_from_entries` keys every row by `NodeId::from_uuid(
                // entry.id.as_uuid())`, so the row to mark is the *document's* id
                // spelled the same way. `document_root()` is a node inside that
                // document, which matches nothing here — the mismatch that left the
                // open document looking no different from the rest.
                self.active_document
                    .map(|id| NodeId::from_uuid(id.as_uuid()))
            } else {
                self.document_root()
            };
        // A pending Reveal wins over the active-document highlight once the
        // home workspace's tree actually holds the row — applying earlier
        // against the outgoing workspace would spend the pending and miss.
        let reveal_ready = self.pending_explore_reveal.is_some_and(|node| {
            self.entries.as_ref().is_some_and(|entries| {
                entries
                    .iter()
                    .any(|e| NodeId::from_uuid(e.id.as_uuid()) == node)
            })
        });
        if reveal_ready {
            self.apply_pending_explore_reveal();
            if visible {
                self.explore.apply_reveal(self.explore_area());
            }
        } else {
            self.explore.set_selected(selected);
        }
        self.explore.set_footer_active(
            matches!(self.tabs().active_tab().view, TabView::Trash(_))
                .then_some(crate::panes::explore::FooterRow::Trash),
        );
        // The rail cards the queue the Tasks tab is on, exactly as the footer
        // cards Trash — **and this is the half that runs when the tab was not
        // pressed for**: a session restore, or Ctrl+Tab back to it. The rail
        // records its own selection on a press, so `tasks_selection` is asked
        // first and nothing is written when the two already agree.
        let tasks_target = match &self.tabs().active_tab().view {
            TabView::Tasks(t) => Some(t.target()),
            // A Reminders page cards the Reminders row, the same rule.
            TabView::Reminders(_) => Some(crate::panes::explore::rail::RailTarget::Reminders),
            _ => None,
        };
        if let Some(target) = tasks_target
            && self.tasks_selection() != Some(target)
        {
            self.explore.rail_mut().set_selected(Some(target));
        }
        self.refresh_explore_context();
    }

    // ------------------------------------------------------- the tasks rail
    //
    // The rail is chrome: it reports a gesture and performs none of it. What
    // it needs from here is three things — the list table (names, swatches,
    // order), the counts, and somewhere for the selection to be read from —
    // and the container owes it one thing back: the inline field, because a
    // `TextInput` is the editor's and chrome cannot see one.

    /// What the rail is showing as selected.
    ///
    /// **The seam V-2 reads.** The Tasks tab does not exist yet; when it does,
    /// it is opened from here and pushes its own selection back with
    /// [`ExploreView::rail_mut`]`().set_selected(..)` — so the two never keep
    /// two answers to *which bucket am I looking at*.
    pub(crate) fn tasks_selection(&self) -> Option<crate::panes::explore::rail::RailTarget> {
        self.explore.rail().selected()
    }

    /// Turn the list table and the latest counts into the rail's rows.
    ///
    /// Names come from the workspace (the system document), counts from the
    /// store, and **a list with no group row counts zero** — the store omits a
    /// list nothing matches rather than sending it as a zero.
    fn refresh_rail_lists(&mut self) -> bool {
        let lists: Vec<crate::panes::explore::rail::RailList> = self
            .list_table
            .iter()
            .map(|node| {
                let (count, overdue) = self.task_counts.group(node.entry.id);
                crate::panes::explore::rail::RailList {
                    id: node.entry.id,
                    name: node.entry.name.clone(),
                    color: node.entry.color.clone(),
                    count,
                    overdue,
                    parent: node.parent,
                    depth: node.depth,
                    has_children: node.has_children,
                }
            })
            .collect();
        self.explore.rail_mut().set_lists(lists)
    }

    /// The lists drawn inside `id`, depth first, as the table stands: what a
    /// delete confirmation counts, and exactly what it then deletes.
    fn lists_inside(&self, id: koru_core::ids::ListId) -> Vec<koru_core::ids::ListId> {
        let Some(at) = self.list_table.iter().position(|node| node.entry.id == id) else {
            return Vec::new();
        };
        let depth = self.list_table[at].depth;
        self.list_table[at + 1..]
            .iter()
            .take_while(|node| node.depth > depth)
            .map(|node| node.entry.id)
            .collect()
    }

    /// The live list beside the others under `parent` that already carries
    /// `name`, folded the way the model folds it — the lowest id, the model's
    /// own tie-break. `except` leaves one list out: the one being renamed.
    fn sibling_named(
        &self,
        parent: Option<koru_core::ids::ListId>,
        name: &str,
        except: Option<koru_core::ids::ListId>,
    ) -> Option<koru_core::ids::ListId> {
        let key = koru_core::tags::fold_key(name);
        if key.is_empty() {
            return None;
        }
        self.list_table
            .iter()
            .filter(|node| node.parent == parent && Some(node.entry.id) != except)
            .filter(|node| node.entry.fold_key() == key)
            .map(|node| node.entry.id)
            .min()
    }

    /// A press the rail reported.
    fn apply_tasks_rail(&mut self, request: crate::panes::explore::rail::TasksRailRequest) -> bool {
        use crate::panes::explore::rail::TasksRailRequest as Request;
        match request {
            // V-2 owns the content column. Until it exists the rail records
            // the selection and the window redraws with the row carded — the
            // seam is `tasks_selection`, deliberately live now so that the tab
            // is wired to something that already works.
            // The rail records the selection as it is pressed; this opens the
            // tab on it, or re-points the one that is already there.
            Request::OpenBucket { bucket, new_tab } => {
                self.close_list_field();
                self.open_tasks_tab(
                    crate::panes::explore::rail::RailTarget::Bucket(bucket),
                    new_tab,
                )
            }
            Request::OpenList { id, new_tab } => {
                self.close_list_field();
                self.open_tasks_tab(crate::panes::explore::rail::RailTarget::List(id), new_tab)
            }
            // The rail's Reminders row opens the All Reminders *page*: the
            // same surface the bell hosts, shown as a tab — so it re-points
            // (or opens) exactly like a queue. The bell's compact popover is
            // the other host, and this request never goes near it.
            Request::OpenReminders { new_tab } => {
                self.close_list_field();
                self.open_tasks_tab(crate::panes::explore::rail::RailTarget::Reminders, new_tab)
            }
            // Alt+click on a queue, a list or Reminders: the place chooser at
            // the press, whose answer opens that page (ADR-58).
            Request::ChoosePlace { target, at } => {
                self.close_list_field();
                self.open_place_chooser(place_chooser::PlaceTarget::TasksPage(target), at)
            }
            // The field opens **where the list will be** — first under the
            // heading, or first under its parent — and that row is scrolled
            // into view. It used to hang off a row at the foot of the section,
            // which a long rail scrolls out of sight: the field held the
            // keyboard and drew nothing, and the `+` looked dead.
            Request::BeginNewList { parent } => self.begin_new_list(parent),
            Request::NewList {
                parent,
                name,
                color,
            } => {
                // **A sibling already has the name: that list is selected and
                // nothing is made** (nested-lists §3, D8) — no record, no
                // rank, no parent. The model keeps the same rule; asking here
                // is what lets the row be shown.
                if let Some(existing) = self.sibling_named(parent, &name, None) {
                    let area = self.explore_area();
                    let top = self.explore.rail_top(area);
                    let rail = self.explore.rail_mut();
                    rail.set_selected(Some(crate::panes::explore::rail::RailTarget::List(
                        existing,
                    )));
                    rail.reveal_list(area, top, existing);
                    return self.open_tasks_tab(
                        crate::panes::explore::rail::RailTarget::List(existing),
                        false,
                    );
                }
                self.wants_create_list = Some(koru_workspace_host::tasks::ListCreate {
                    parent,
                    name,
                    color,
                });
                true
            }
            // Where the row already is on the rail, written to the table so
            // every window and every peer agrees with it. No task moves.
            Request::MoveList {
                ids,
                parent,
                before,
            } => {
                crate::tasks::debug_line(format_args!(
                    "list move lists={} nested={} before={}",
                    ids.len(),
                    parent.is_some(),
                    before.is_some()
                ));
                // One edit per list, each before the same sibling and in the
                // order given, so a selection lands together.
                for id in ids {
                    self.list_edits
                        .push(koru_workspace_host::tasks::ListEdit::Move { id, parent, before });
                }
                // A parent's shut row shows what is inside it, so a move
                // changes numbers the table push alone would not redraw.
                self.refresh_rail_lists();
                true
            }
            Request::RowMenu { target, at } => self.open_rail_menu(target, at),
            // The swatch's press: the list's colour rows, at the press — the
            // same picker the Tasks page's heading swatch opens.
            Request::ListColor { id, at } => {
                self.close_list_field();
                let mut menu = ContextMenu::new(
                    &mut self.engine,
                    MenuSubject::List(id),
                    at,
                    context_menu::list_color_items(),
                );
                let enabled = self.enabled_items(&menu);
                menu.step(&enabled, 1);
                self.menu = Some(menu);
                self.submenu = None;
                self.nested = None;
                true
            }
            Request::RenameList { id, name } => {
                self.list_edits
                    .push(koru_workspace_host::tasks::ListEdit::Rename { id, name });
                true
            }
            Request::RecolorList { id, color } => {
                self.list_edits
                    .push(koru_workspace_host::tasks::ListEdit::Recolor {
                        id,
                        color: Some(color),
                    });
                true
            }
            Request::DeleteList { id, inside } => {
                // The keyboard goes to the row above the one that is leaving
                // (nested-lists §6), if the keyboard was in the rail at all.
                if self.explore.rail().focus().is_some() {
                    let area = self.explore_area();
                    let content = self.explore.content_area(area);
                    let top = self.explore.rail_top(area);
                    let above = self.explore.rail().focus_above(id);
                    self.explore.rail_mut().set_focus(content, top, above);
                }
                self.list_edits
                    .push(koru_workspace_host::tasks::ListEdit::DeleteTree { id, inside });
                // The counts are about to be wrong in two ways — a list's row
                // goes, and the tasks that were in it move — so the standing
                // invalidation is asked rather than waiting for the coarse tick.
                self.task_counts_invalidate();
                true
            }
        }
    }

    /// Open a rail row's menu at the cursor.
    ///
    /// **A queue's menu is one row and a list's is four**, which is the whole
    /// difference between them said in the only place it shows: there is
    /// nothing about a computed queue to rename, recolour or delete, and
    /// *Open in new tab* is a thing you can do to either. The Reminders row
    /// wears the queue's one row, for the queue's reason.
    fn open_rail_menu(
        &mut self,
        target: crate::panes::explore::rail::RailTarget,
        at: (f32, f32),
    ) -> bool {
        match target {
            crate::panes::explore::rail::RailTarget::List(id) => self.open_list_menu(id, at),
            bucket => {
                self.close_list_field();
                let mut m = ContextMenu::new(
                    &mut self.engine,
                    MenuSubject::RailTarget(bucket),
                    at,
                    context_menu::rail_bucket_items(),
                );
                let enabled = self.enabled_items(&m);
                m.step(&enabled, 1);
                self.menu = Some(m);
                self.submenu = None;
                self.nested = None;
                true
            }
        }
    }

    /// Open a list row's menu at the cursor.
    ///
    /// The rows are fixed here, from the list as it is now — `context_menu`'s
    /// rule, and it bites harder on a list than on a tab: the table is a cache
    /// of a system document another window writes.
    fn open_list_menu(&mut self, id: koru_core::ids::ListId, at: (f32, f32)) -> bool {
        // A field left open under a menu about the same row would take the
        // keystrokes the menu's own arrows are for.
        self.close_list_field();
        let nested = self
            .list_table
            .iter()
            .any(|node| node.entry.id == id && node.parent.is_some());
        let mut m = ContextMenu::new(
            &mut self.engine,
            MenuSubject::List(id),
            at,
            context_menu::list_items(nested),
        );
        let enabled = self.enabled_items(&m);
        m.step(&enabled, 1);
        self.menu = Some(m);
        self.submenu = None;
        self.nested = None;
        true
    }

    /// Open the rename field over a list's own row.
    ///
    /// Nothing is asked of the rail beyond reserving the row: the box, the
    /// keyboard and the duplicate check are the container's, exactly as they are
    /// for the `+` row — see [`new_list`].
    fn begin_list_rename(&mut self, id: koru_core::ids::ListId) -> bool {
        let Some(node) = self.list_table.iter().find(|node| node.entry.id == id) else {
            return false;
        };
        let (name, color) = (node.entry.name.clone(), node.entry.color.clone());
        let origin = self.explore.rail().focus();
        self.close_list_field();
        self.list_field_origin = origin;
        self.explore.rail_mut().begin_rename(id);
        self.new_list = Some(new_list::NewList::renaming(
            &mut self.engine,
            id,
            &name,
            color.as_deref(),
        ));
        // The row being renamed can be anywhere in a rail longer than the
        // column, or under a shut parent: bring it into view, as a new list's
        // row is.
        let area = self.explore_area();
        let content = self.explore.content_area(area);
        let top = self.explore.rail_top(area);
        self.explore.rail_mut().reveal_list(content, top, id);
        true
    }

    /// Put the deletion question up. **Nothing is queued here** — the edit is
    /// pushed by `settle_confirm` on *yes*, which is what makes the dialog the
    /// one door.
    ///
    /// The second sentence is the one that matters, and it is the reason there
    /// is a dialog at all: what a person is afraid of when they delete a list is
    /// losing the work in it, and the answer is that they do not. The list is
    /// what goes.
    fn ask_delete_list(&mut self, id: koru_core::ids::ListId) -> bool {
        let Some(node) = self.list_table.iter().find(|node| node.entry.id == id) else {
            return false;
        };
        let name = node.entry.name.clone();
        // **What the question counts is what the answer deletes**
        // (nested-lists D4): the lists inside this one as the table stands
        // now. One a peer nests in while the dialog is up is not among them
        // and is not deleted.
        let inside = self.lists_inside(id);
        let dialog = if inside.is_empty() {
            koru_ui::Confirm::new(
                "Delete this list?",
                format!(
                    "\u{201C}{name}\u{201D} will be removed from the sidebar. Tasks in it are not \
                     deleted \u{2014} they just leave the list."
                ),
                "Delete list",
            )
        } else {
            let lang = crate::format::lang();
            let count = koru_i18n::number::decimal(lang, inside.len() as u64);
            let title = if inside.len() == 1 {
                koru_i18n::fill(
                    koru_i18n::t(lang, koru_i18n::Key::TaskListDeleteNestedOne),
                    &[&name],
                )
            } else {
                koru_i18n::fill(
                    koru_i18n::t(lang, koru_i18n::Key::TaskListDeleteNestedMany),
                    &[&name, &count],
                )
            };
            koru_ui::Confirm::new(
                title,
                koru_i18n::t(lang, koru_i18n::Key::TaskListDeleteNestedBody),
                koru_i18n::t(lang, koru_i18n::Key::TaskListDeleteNestedConfirm),
            )
        };
        self.confirm = Some((dialog, trash::ConfirmSubject::DeleteList { id, inside }));
        true
    }

    /// Put away whichever inline list field is up — the `+` row's or a rename —
    /// and tell the rail, so the row it reserved comes back.
    ///
    /// **One function, because the two fields are one field.** Every path that
    /// used to clear `new_list` had to remember `end_new_list` beside it; a
    /// rename adds a third thing to remember, and a path that forgets leaves a
    /// row drawing no name at all.
    fn close_list_field(&mut self) -> bool {
        let had = self.new_list.is_some();
        self.new_list = None;
        self.explore.rail_mut().end_new_list();
        self.explore.rail_mut().end_rename();
        // The keyboard goes back to the row the field was opened from.
        if let Some(origin) = self.list_field_origin.take() {
            let area = self.explore_area();
            let content = self.explore.content_area(area);
            let top = self.explore.rail_top(area);
            self.explore.rail_mut().set_focus(content, top, origin);
        }
        had
    }

    /// Open the inline field over the rail's *+ New list* row, for `parent`
    /// (`None` is the top level). The rail's own request and the `+` menu's
    /// *New list* both reach here.
    fn begin_new_list(&mut self, parent: Option<koru_core::ids::ListId>) -> bool {
        let color = self.explore.rail().suggested_color().to_owned();
        let origin = self.explore.rail().focus();
        self.close_list_field();
        self.list_field_origin = origin;
        self.explore.rail_mut().begin_new_list(parent);
        self.new_list = Some(new_list::NewList::new(&mut self.engine, &color, parent));
        let area = self.explore_area();
        let content = self.explore.content_area(area);
        let top = self.explore.rail_top(area);
        self.explore.rail_mut().reveal_new_list(content, top);
        true
    }

    /// The `+` menu's *New list*: the field lives in the rail, so show the
    /// Tasks navigator first, then open the field.
    fn begin_new_list_from_plus(&mut self) -> bool {
        if !self.sidebar.is_open() {
            self.toggle_sidebar();
        }
        self.explore.show_tasks();
        self.begin_new_list(None)
    }

    /// The names the open field may not take, so it can refuse a duplicate
    /// without learning what a workspace is.
    ///
    /// **Only a rename is refused, and only among siblings** (nested-lists
    /// D8): a name is unique under one parent, not across the workspace. A
    /// new list refuses nothing — a sibling's name there selects that list.
    /// A rename does not clash with itself: the list being renamed is left
    /// out, or pressing Enter on a name you have not changed would be refused
    /// as a duplicate of the row you are standing on.
    fn list_names(&self) -> Vec<String> {
        let Some(new_list::Target::Existing(mine)) =
            self.new_list.as_ref().map(|field| field.target())
        else {
            return Vec::new();
        };
        let parent = self
            .list_table
            .iter()
            .find(|node| node.entry.id == mine)
            .and_then(|node| node.parent);
        self.list_table
            .iter()
            .filter(|node| node.parent == parent && node.entry.id != mine)
            .map(|node| node.entry.name.clone())
            .collect()
    }

    /// Where the field is drawn and where its presses are measured — one
    /// rectangle, from the rail's own geometry.
    ///
    /// Which row it is over is the field's own `target`, so the box that is
    /// drawn and the box clicks are measured against cannot end up on two
    /// different rows.
    fn new_list_field_rect(&self) -> Option<Rect> {
        let area = self.explore_area();
        let content = self.explore.content_area(area);
        let top = self.explore.rail_top(area);
        match self.new_list.as_ref()?.target() {
            new_list::Target::New(_) => self.explore.rail().new_list_field_rect(content, top),
            new_list::Target::Existing(id) => self.explore.rail().list_field_rect(content, top, id),
        }
    }

    /// Close the field, keeping whatever it decided.
    fn finish_new_list(&mut self, outcome: new_list::Outcome) -> bool {
        match outcome {
            new_list::Outcome::Keep => true,
            new_list::Outcome::Cancel => {
                self.close_list_field();
                true
            }
            new_list::Outcome::Commit(name) => {
                let field = self.new_list.as_ref();
                let color = field.map(|field| field.color().to_owned());
                let target = field.map(|field| field.target());
                self.close_list_field();
                // Through the same door a press on the rail uses, so a list has
                // one vocabulary from the gesture to the row that changes.
                let request = match target {
                    Some(new_list::Target::Existing(id)) => {
                        crate::panes::explore::rail::TasksRailRequest::RenameList { id, name }
                    }
                    Some(new_list::Target::New(parent)) => {
                        crate::panes::explore::rail::TasksRailRequest::NewList {
                            parent,
                            name,
                            color,
                        }
                    }
                    None => return true,
                };
                self.apply_tasks_rail(request)
            }
        }
    }

    /// A key while the inline field is up. `None` means there is no field, and
    /// the press belongs to whatever would have had it.
    fn new_list_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Option<bool> {
        let taken = self.list_names();
        let field = self.new_list.as_mut()?;
        let outcome = field.key(&mut self.engine, key, text, mods, &taken);
        Some(self.finish_new_list(outcome))
    }

    /// Offer the counts a reason to be refreshed now rather than on the next
    /// coarse tick: something in this window changed a task.
    pub(crate) fn task_counts_invalidate(&mut self) {
        self.task_counts.invalidate();
    }

    /// Offer the recents to the taskbar, so its Recent list is the same list the
    /// welcome tab shows.
    ///
    /// Guarded by a flag rather than run per frame: the names have to be looked
    /// up in the live listing, and `set_recents` compares before it does
    /// anything — but building ten strings sixty times a second to hand them to
    /// a comparison is work nobody asked for.
    fn sync_taskbar_recents(&mut self) {
        if !self.recents_stale {
            return;
        }
        self.recents_stale = false;
        // One source, every surface: the same resolved list the welcome tab
        // shows, handed to Explorer as stable document ids.
        let entries = self.recent_documents();
        crate::taskbar::set_recents(entries);
        crate::taskbar::set_pinned(self.pinned_documents());
    }

    fn pinned_rows(&self) -> Vec<(String, koru_core::DocumentId, koru_core::WorkspaceId, bool)> {
        self.panes
            .iter_groups()
            .flat_map(|(_, group)| group.tabs().iter())
            .filter(|t| t.is_pinned())
            .filter_map(|t| {
                let id = t.document?;
                let workspace = t.pinned?;
                let name = match t.icon.as_deref() {
                    Some(icon) => format!("{icon} {}", t.label),
                    None => t.label.clone(),
                };
                Some((name, id, workspace, t.show_title))
            })
            .collect()
    }

    fn pinned_documents(&self) -> Vec<(String, koru_core::DocumentId)> {
        self.pinned_rows()
            .into_iter()
            .map(|(name, id, _, _)| (name, id))
            .collect()
    }

    /// The recently opened documents this container can name, most recent first
    /// and with anything deleted or outside the current workspace dropped.
    ///
    /// **The one resolver** the welcome tab and the Jump List both draw from —
    /// see [`set_recents`](crate::welcome::Welcome::set_recents). Resolved
    /// against the live store listing (`self.entries`), never against whichever
    /// document happens to be under the caret, so a list of document ids means
    /// a list of documents, not a single active one.
    fn recent_documents(&self) -> Vec<(String, koru_core::DocumentId)> {
        let Some(entries) = self.entries.as_ref() else {
            return Vec::new();
        };
        self.recents
            .iter()
            .filter_map(|&id| {
                entries
                    .iter()
                    .find(|entry| entry.id == id)
                    .map(|entry| (entry.title.clone(), id))
            })
            .take(crate::taskbar::RECENT_MAX)
            .collect()
    }

    /// The active tab's editing leaf — a document tab's, or the note above
    /// a Tasks page — which is the one place an editor-raised request (a
    /// picker's search, a `/attach`, a toast) can have come from. Every
    /// drain that answers the active tab's editor asks here, so the note
    /// has the parity a document tab has without each drain naming it.
    fn active_editing_leaf(&mut self) -> Option<&mut Leaf> {
        match self.active_view() {
            TabView::MiniApp(app) => app.focused_leaf(),
            TabView::Leaf(leaf) => Some(leaf),
            TabView::Tasks(t) => t.body_leaf_mut(),
            _ => None,
        }
    }

    /// [`active_editing_leaf`](Self::active_editing_leaf), to read.
    fn active_editing_leaf_ref(&self) -> Option<&Leaf> {
        match &self.tabs().active_tab().view {
            TabView::MiniApp(app) if app.document_focused() => app.leaf(),
            TabView::Leaf(leaf) => Some(leaf),
            TabView::Tasks(t) => t.body_leaf(),
            _ => None,
        }
    }

    fn drain_editor_toast(&mut self) -> bool {
        let message = self
            .active_editing_leaf()
            .and_then(|leaf| leaf.take_wants_toast());
        let Some(message) = message else {
            return false;
        };
        self.toast = Some((
            koru_ui::Toast::new(message, None, Instant::now()),
            ToastPayload::None,
        ));
        true
    }

    /// The welcome page's *Apply to all* reaches every open document tab — the
    /// one place a tab can touch the others. Open tabs switch to the global
    /// mode now (the active one reflows; the rest reflow when shown); the
    /// per-document overrides are cleared at the next `capture` so documents
    /// not yet open follow it too.
    fn apply_layout_to_all_documents(&mut self) {
        let mode = theme::default_view_mode();
        let canvas = theme::default_canvas_bg();
        for (_, group) in self.panes.iter_groups_mut() {
            let active = group.active();
            for (i, t) in group.iter_tabs_mut().enumerate() {
                set_tab_layout(t, i == active, mode, canvas);
            }
        }
        self.clear_doc_view_prefs.set(true);
    }

    /// **+ → Documents → Clear recents.** The container owns the persisted
    /// list (`Settings::recents`), so the wipe happens here, and the Jump List
    /// follows on its next sync.
    fn clear_recents(&mut self) -> bool {
        if self.recents.is_empty() {
            return false;
        }
        self.recents.clear();
        self.recents_stale = true;
        true
    }

    /// Perform what the active Welcome tab asked for, and save the rows it
    /// ticked machine-wide. Every want is an existing command; the page only
    /// names it.
    fn drain_welcome(&mut self) {
        let (wants, ticked) = match &mut self.tabs_mut().active_mut().view {
            TabView::Welcome(view) => (view.take_wants(), view.take_newly_done()),
            _ => return,
        };
        if !ticked.is_empty() && self.welcome_progress.mark(ticked) {
            self.sync_welcome_lists();
        }
        use crate::welcome::WelcomeWant;
        for want in wants {
            match want {
                // Ctrl+T's own command: a page to type on at once, not the
                // name prompt.
                WelcomeWant::NewDocument => {
                    self.new_tab();
                }
                WelcomeWant::VoiceSettings => {
                    self.open_voice_settings_tab();
                }
                WelcomeWant::TerminalSettings => {
                    self.open_settings_tab();
                    if let TabView::Settings(view) = &mut self.tabs_mut().active_mut().view {
                        view.show_page(koru_settings_ui::PageId::Terminal);
                    }
                }
                WelcomeWant::SubscribeCloud => {
                    self.ask_pane(PaneRequest::OpenUri(crate::welcome::cloud_pricing_url()));
                }
                WelcomeWant::ReaderSettings => {
                    self.open_reader_settings();
                }
                WelcomeWant::Import(format) => {
                    self.ask_pane(PaneRequest::ImportContent {
                        format,
                        source: koru_workspace_host::ImportSourceSelection::Picker,
                    });
                }
                WelcomeWant::ImportFiles => {
                    self.ask_pane(PaneRequest::ImportFiles(
                        koru_workspace_host::ImportSourceSelection::Picker,
                    ));
                }
                WelcomeWant::Reminders => {
                    self.open_all_reminders();
                }
                WelcomeWant::Feedback => {
                    self.open_send_feedback_tab();
                }
                WelcomeWant::Email => {
                    self.ask_pane(PaneRequest::OpenUri(koru_ui::welcome::SUPPORT_MAILTO));
                }
                WelcomeWant::CopyMcpCommand(agent) => {
                    koru_editor::clipboard::put_system_text(&crate::welcome::mcp::command(agent));
                }
                WelcomeWant::LinkDevice => {
                    self.open_link_device();
                }
                WelcomeWant::Settings => {
                    self.open_settings_tab();
                }
                // The tab Settings → AI's *Providers and models* row opens.
                WelcomeWant::AiSetup => {
                    self.perform_settings_request(koru_settings_ui::Request::OpenAiSetup);
                }
                WelcomeWant::Agents => {
                    self.open_agents_menu();
                }
                WelcomeWant::AddToAppMenu => self.set_app_menu_entry(true),
            }
        }
    }

    /// Queue the desktop entry change; the UI only receives its result.
    fn set_app_menu_entry(&mut self, on: bool) {
        self.app_menu_changes.push((on, crate::app_menu::set(on)));
    }

    fn maintain_app_menu(&mut self) -> bool {
        let mut completed = Vec::new();
        self.app_menu_changes
            .retain(|(on, reply)| match reply.try_recv() {
                Ok(outcome) => {
                    completed.push((*on, outcome));
                    false
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => true,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    completed.push((
                        *on,
                        crate::app_menu::Outcome {
                            added: None,
                            error: Some("app menu worker disconnected".into()),
                        },
                    ));
                    false
                }
            });
        let changed = !completed.is_empty();
        for (on, outcome) in completed {
            if outcome.error.is_some() {
                let key = if on {
                    koru_i18n::Key::AppMenuAddFailed
                } else {
                    koru_i18n::Key::AppMenuRemoveFailed
                };
                self.toast = Some((
                    koru_ui::Toast::new(
                        koru_i18n::t(crate::format::lang(), key).to_owned(),
                        None,
                        Instant::now(),
                    ),
                    ToastPayload::None,
                ));
            }
            for (_, group) in self.panes.iter_groups_mut() {
                for tab in group.tabs_mut().iter_mut() {
                    if let TabView::Settings(settings) = &mut tab.view {
                        settings.set_app_menu_entry(outcome.added);
                    }
                }
            }
            if outcome.added == Some(true)
                && self
                    .welcome_progress
                    .mark(vec![crate::welcome::RowId::AppMenu.key()])
            {
                self.sync_welcome_lists();
            }
        }
        changed
    }

    /// **Perform what the Settings surface asked for.**
    ///
    /// Everything in this list is an effect that belongs to somebody else — the
    /// shell's live `DesktopPreferences`, `renderer.conf`, the voice worker's
    /// globals, a catalog and several hundred megabytes, every open document
    /// tab. The surface raises a request and this is where the vocabulary is
    /// translated back into Koru's. Each was its own `take_wants_*` before
    /// SP-7; one drain, because they arrive on one channel now.
    fn drain_settings_requests(&mut self) {
        let (requests, devices, reminder_intents) = match &mut self.tabs_mut().active_mut().view {
            TabView::Settings(s) => {
                let mut reminder_intents = Vec::new();
                while let Some(intent) = s.take_reminder_intent() {
                    reminder_intents.push(intent);
                }
                (
                    s.take_requests(),
                    s.take_wants_voice_devices(),
                    reminder_intents,
                )
            }
            _ => (Vec::new(), false, Vec::new()),
        };
        // It opens nothing, downloads nothing and starts no worker. What it
        // cannot be is a call from a view, because it blocks on a socket.
        if devices {
            self.ask_pane(PaneRequest::AskVoiceDevices);
        }
        for request in requests {
            self.perform_settings_request(request);
        }
        if !reminder_intents.is_empty() {
            for intent in reminder_intents {
                self.apply_reminder_settings_intent(intent);
            }
            self.sync_reminder_settings_views();
        }
    }

    /// **This device's telemetry answer, followed on the maintenance pass.**
    ///
    /// Every Settings tab's *Share anonymous usage data* switch shows what the
    /// shell's one reading of the record says
    /// (`koru_workspace_host::telemetry_consent`, which a worker thread keeps
    /// current — nothing here touches a socket), including after a write that
    /// did not land.
    ///
    /// **Nothing asks.** A device with no answer shares nothing, and the
    /// switch is where somebody opts in; the question that used to come up
    /// after Welcome on a first start is gone (maintainers, 2026-10-19).
    fn maintain_telemetry_consent(&mut self) -> bool {
        use koru_workspace_host::telemetry_consent;
        let reading = telemetry_consent::current().toggle();
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::Settings(s) = &mut tab.view {
                    changed |= s.set_telemetry_consent(reading);
                }
            }
        }
        changed
    }

    /// Take whatever the feedback outbox finished with.
    ///
    /// **Success says nothing.** The thank-you page already thanked them, and
    /// a toast arriving seconds later — possibly over a different tab — would
    /// only tell them something they were entitled to assume. A failure has to
    /// speak, because it is the one outcome that page got wrong: the draft
    /// goes back so the form refills, and the toast offers it.
    fn drain_feedback_outbox(&mut self, now: Instant) -> bool {
        match crate::feedback::outbox::poll(now) {
            Some(crate::feedback::outbox::Outcome::Sent) => false,
            Some(crate::feedback::outbox::Outcome::Failed { draft }) => {
                crate::feedback::draft::save(*draft);
                self.toast = Some((
                    koru_ui::Toast::new(
                        "Your feedback couldn't be sent. It's been kept — reopen Feedback to try again.".to_string(),
                        Some("Reopen"),
                        now,
                    ),
                    ToastPayload::ReopenFeedback,
                ));
                true
            }
            None => false,
        }
    }

    fn drain_feedback(&mut self) {
        let TabView::Feedback(view) = &mut self.tabs_mut().active_mut().view else {
            return;
        };
        if view.take_wants_close() {
            let i = self.tabs().active();
            self.close(i);
            return;
        }
        if !view.take_wants_pick() {
            return;
        }
        let Some(paths) = koru_workspace_host::dialogs::pick_open_files(
            "Add screenshot",
            &[koru_workspace_host::dialogs::FileFilter {
                name: "Images",
                extensions: &["png", "jpg", "jpeg", "gif", "webp"],
            }],
            None,
            None,
        ) else {
            return;
        };
        for path in paths {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("screenshot.png");
            if let TabView::Feedback(view) = &mut self.tabs_mut().active_mut().view {
                view.attach_bytes(name, &bytes);
            }
        }
    }

    fn perform_settings_request(&mut self, request: koru_settings_ui::Request) {
        use koru_settings_ui::Request;
        match request {
            Request::ApplyLayoutToAllDocuments => self.apply_layout_to_all_documents(),
            Request::SetPinnedShowTitle(show) => self.apply_pinned_title_preference(show),
            // The press redraws the window, so what moved needs no flag.
            Request::SetLinkPreviews(on) => {
                self.apply_link_previews(on);
            }
            Request::MoreFonts(role) => {
                self.open_role_font_picker(role);
            }
            Request::SetCanvasBackground(color) => {
                theme::set_default_canvas_bg(color);
                if let TabView::Settings(s) = &mut self.tabs_mut().active_mut().view {
                    s.set_canvas_background(color);
                }
            }
            // It cannot be written here: the shell holds the live
            // `DesktopPreferences` and saves it when the process exits, so a
            // file written from a view would be overwritten on the way out.
            Request::SetCloseBehavior(choice) => {
                self.window_request = Some(WindowRequest::SetCloseBehavior(
                    crate::settings_view::close_behavior_of(choice),
                ));
            }
            // The pick is a request, not the value: the row moves when the
            // file says so. Every Settings tab reads it back, so a write that
            // did not land is seen not to have switched rather than seeming to.
            Request::SetRenderer(token) => {
                let changed = crate::settings_view::set_renderer_backend(&token);
                for (_, group) in self.panes.iter_groups_mut() {
                    for tab in group.tabs_mut().iter_mut() {
                        if let TabView::Settings(s) = &mut tab.view {
                            s.refresh_renderer();
                        }
                    }
                }
                // **Ask whether to restart now** (Steven, 2026-12-03): the
                // pick only applies on the next start. Not destructive, so
                // the answer is accented; Enter is still *Later*.
                if changed {
                    let lang = crate::format::lang();
                    let words = |key| koru_i18n::t(lang, key);
                    self.confirm = Some((
                        koru_ui::Confirm::asking(
                            words(koru_i18n::Key::SettingsRendererRestartTitle),
                            words(koru_i18n::Key::SettingsRendererRestartBody),
                            words(koru_i18n::Key::SettingsRendererRestartNow),
                            words(koru_i18n::Key::SettingsRendererRestartLater),
                        ),
                        trash::ConfirmSubject::RestartForRenderer,
                    ));
                }
            }
            Request::SetVoiceLanguage(language) => {
                koru_workspace_host::voice_prefs::set_language(
                    crate::settings_view::language_from(&language),
                );
                self.push_voice_preferences();
            }
            Request::SetVoiceInput(input) => {
                koru_workspace_host::voice_prefs::set_input(crate::settings_view::input_from(
                    &input,
                ));
                self.push_voice_preferences();
            }
            Request::SetVoiceTier(tier) => {
                koru_workspace_host::voice_prefs::set_tier(crate::settings_view::tier_from(tier));
                self.push_voice_preferences();
            }
            Request::SetVoiceGesture(gesture) => {
                koru_workspace_host::voice_prefs::set_toggle(
                    gesture == koru_settings::DictationGesture::Toggle,
                );
                self.push_voice_preferences();
            }
            Request::SetSpellcheckEnabled(on) => {
                koru_workspace_host::spelling::set_enabled(on);
                self.push_spelling_preferences();
            }
            Request::SetSpellcheckLanguage(language) => {
                koru_workspace_host::spelling::set_preferred(
                    koru_workspace_host::spelling::parse_language(language.token()),
                );
                self.push_spelling_preferences();
            }
            // The download runs on its own thread; the Settings page follows
            // its progress through `maintain`.
            Request::DownloadDictionary => {
                if let Some(lang) = koru_workspace_host::spelling::effective_language() {
                    koru_workspace_host::spelling::download::start(lang);
                }
                self.push_spelling_preferences();
            }
            Request::ClearPersonalDictionary => {
                let lang = crate::format::lang();
                let label = koru_i18n::t(lang, koru_i18n::Key::SpellingClearPersonalDictionary);
                self.confirm = Some((
                    koru_ui::Confirm::new(
                        label,
                        koru_i18n::t(lang, koru_i18n::Key::SpellingClearPersonalDictionaryBody),
                        label,
                    ),
                    trash::ConfirmSubject::ClearPersonalDictionary,
                ));
            }
            // Neither is a view's to perform: *Install…* reaches a catalog and
            // then downloads several hundred megabytes, and *Remove* deletes
            // them. Both run on a worker thread in `koru-workspace-host`, and the
            // section takes a fresh reading when they finish.
            Request::InstallVoiceModels => {
                self.ask_pane(PaneRequest::SetUpVoice);
            }
            Request::RemoveVoiceModels => {
                self.ask_pane(PaneRequest::RemoveVoiceModels);
            }
            Request::AskVoiceDevices => {
                self.ask_pane(PaneRequest::AskVoiceDevices);
            }
            // Stopped short in SP-7: the record's directory is
            // `koru-workspace-host`'s and its reader is `pub(crate)` there, so
            // no Koru row raises this yet. See the packet report.
            Request::RevokeVoiceConsent => {}
            // Written off the event loop by the host's consent worker; the
            // record's own write deletes anything queued on a withdrawal.
            Request::SetTelemetryConsent(on) => {
                koru_workspace_host::telemetry_consent::set(on);
            }
            Request::SetProfiling(on) => {
                let now = crate::settings_view::set_profiling(on);
                for (_, group) in self.panes.iter_groups_mut() {
                    for tab in group.tabs_mut().iter_mut() {
                        if let TabView::Settings(view) = &mut tab.view {
                            view.set_profiling(now);
                        }
                    }
                }
            }
            Request::SetAppMenuEntry(on) => self.set_app_menu_entry(on),
            // **The way in, not a second copy of the rows.** The provider rows
            // are Koru AI's and stay there; Settings names the section and
            // opens the panel that owns them.
            // A tab of its own, beside Settings — not the side panel, which
            // is for chatting next to a document.
            //
            // **For now it opens a chat, not the setup**, which nothing
            // opens ([`koru_ai_ui::ChatSurface::open_setup`]): the model is
            // chosen in the chat's composer, so a fresh chat is where
            // setting Koru AI up starts. `Tab::ai_setup` is the door back.
            Request::OpenAiSetup if !koru_features::ai() => {}
            Request::OpenAiSetup => {
                self.record_jump();
                self.tabs_mut().push(Tab::ai_chat());
                self.slides_mut().clear();
                self.mark_tab_widths_stale();
                self.size_visible_groups();
                self.ensure_tab_visible(self.tabs().active());
            }
            Request::OpenSampleDocument => {
                self.open_sample_document();
            }
            Request::ZoomIn => {
                self.ask_pane(PaneRequest::Zoom(ZoomIntent::In));
            }
            Request::ZoomOut => {
                self.ask_pane(PaneRequest::Zoom(ZoomIntent::Out));
            }
            Request::SetAgentEnabled { key, on } => {
                self.set_agent_enabled(&key, on);
            }
            Request::RestoreAgentDefaults => {
                self.restore_agent_defaults();
            }
            Request::RefreshAgentStatus => {
                self.refresh_agent_status();
            }
            Request::OpenAgentGuide(url) => {
                self.ask_pane(PaneRequest::OpenUri(url));
            }
            Request::InstallAgent(key) => {
                self.install_agent(&key);
            }
            Request::UpdateAgent(key) => {
                self.update_agent_cli(&key);
            }
            Request::UseAgentAccount { key, account } => {
                self.use_agent_account(&key, account.as_deref());
            }
            Request::AddAgentAccount(key) => {
                self.add_agent_account(&key);
            }
            Request::SignInAgentAccount(id) => {
                self.sign_in_agent_account(&id);
            }
            Request::RemoveAgentAccount(id) => {
                self.remove_agent_account(&id);
            }
            Request::RenameAgentAccount { id, name } => {
                self.rename_agent_account(&id, &name);
            }
            Request::RemoveDefaultLogin(key) => {
                crate::agent_accounts::set_own_hidden(&key, true);
            }
            Request::ShowDefaultLogin(key) => {
                crate::agent_accounts::set_own_hidden(&key, false);
            }
            Request::SetAgentAccountColor { id, color } => {
                crate::agent_accounts::set_color(&id, &color);
            }
            Request::OpenAccountSignIn(id) => {
                crate::agent_accounts::open_sign_in_page(&id);
            }
            Request::CancelAccountSignIn(id) => {
                crate::agent_accounts::cancel_sign_in(&id);
            }
            Request::SetAgentPermission { other, permission } => {
                self.set_agent_permission(other, permission);
            }
            Request::SetDefaultAgent(agent) => {
                self.set_default_agent(agent);
            }
            Request::SetAgentOrder(keys) => {
                self.set_agent_order(keys);
            }
            Request::SetBotsCapacity(value) => {
                if value == Some(0) {
                    return;
                }
                self.delegate_folder.save(
                    koru_settings::GlobalPatch {
                        bots_session_capacity: value
                            .map_or(koru_settings::Field::Clear, koru_settings::Field::Set),
                        ..Default::default()
                    },
                    |patch, section| patch.clone().apply(section),
                );
                self.sync_agent_providers();
            }
            // The Settings page carries these out itself, on its own thread
            // to the Store (`settings_view::reader_link`); none reaches here
            // from it, and nothing else raises them.
            Request::TurnOnReader
            | Request::StopReaderInstall
            | Request::TurnOffReader
            | Request::RemoveReader
            | Request::ReadReaderItemAgain(_)
            | Request::ReadAllReaderPages(_) => {}
            // **The same navigation a search result takes** (OCR Plan 2.5):
            // the document route, which the shell resolves through the Store
            // to wherever the entry lives — Explore → Files with a file
            // selected, or the page holding the picture.
            Request::ShowReaderItem(key) => {
                if let Some(target) = crate::settings_view::reader_item_target(&key) {
                    self.ask_pane(PaneRequest::Navigate {
                        target,
                        match_text: None,
                        // Owed to this window, as every gesture raised in it.
                        disposition: koru_workspace_host::SearchTargetDisposition::SourceWindow,
                    });
                }
            }
        }
    }

    /// **The sample document, beside Settings.** *Preview in sample
    /// document* splits the pane Settings is in and puts the sample on the
    /// right, so fonts are chosen on the left and seen on the right — the
    /// shared `invalidate` already reaches a document in a group of its own.
    ///
    /// **One at a time.** A sample already open anywhere is brought to the
    /// front of its pane and focused instead of a second being made.
    fn open_sample_document(&mut self) -> bool {
        let existing = self.panes.iter_groups().find_map(|(path, group)| {
            group
                .iter_tabs()
                .position(Tab::is_sample_document)
                .map(|i| (path, i))
        });
        if let Some((path, i)) = existing {
            self.panes.set_focus(path);
            return self.select(i);
        }
        let Some(tab) = Tab::sample_document() else {
            return false;
        };
        let beside = self.panes.focused_path().clone();
        self.panes.split(&beside, panes::SplitDir::Right, tab);
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.slides_mut().clear();
        true
    }

    /// The voice globals moved; the Settings tabs' mirrors follow them rather
    /// than guessing what the write landed on.
    fn push_voice_preferences(&mut self) {
        for (_, group) in self.panes.iter_groups_mut() {
            for t in group.iter_tabs_mut() {
                if let TabView::Settings(s) = &mut t.view {
                    s.push_voice_preferences();
                }
            }
        }
    }

    /// The spelling globals moved — same rule as voice above.
    fn push_spelling_preferences(&mut self) {
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::Settings(s) = &mut tab.view {
                    s.push_spelling_preferences();
                }
            }
        }
    }

    /// Take the finished name into the tab strip and the tree, if a title has
    /// just stopped being edited.
    ///
    /// Returns whether anything was refreshed, so a caller can ask for the
    /// frame that shows it (ADR-26).
    fn settle_naming(&mut self, ws: &WorkspaceDoc) -> bool {
        let now = self.tabs().active_tab().view.editing_title();
        if now == self.naming {
            return false;
        }
        let was = std::mem::replace(&mut self.naming, now);
        // Only *leaving* one is a commit. Entering a title changes no name.
        if was.is_none() {
            return false;
        }
        self.refresh_labels(ws);
        self.explore_stale = true;
        true
    }

    /// Refresh every tab's label from the document, and every welcome tab's
    /// recents. Renaming a document in one tab retitles it everywhere.
    /// Take each **background** document tab's label from the manifest.
    ///
    /// `refresh_labels` reads the *active* document, which knows nothing about
    /// the others — so a tab over another document would be named `Untitled`,
    /// or keep whatever it opened with while a peer renamed it. The manifest is
    /// where a document's title is listed without opening it
    /// ([ADR-91](../../../../docs/decisions/ADR-076-100.md#adr-91-perdocument--a-document-keeps-a-root-node-for-its-title-and-the-manifest-mirrors-it)), and it is the
    /// only source a window not in that document has.
    fn relabel_background_tabs(&mut self) {
        let Some(entries) = &self.entries else {
            return;
        };
        let active = self.active_document;
        let entries: std::collections::HashMap<_, _> = entries
            .iter()
            .map(|e| {
                let title = if e.title.is_empty() {
                    "Untitled".to_owned()
                } else {
                    e.title.clone()
                };
                (e.id, title)
            })
            .collect();
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for t in group.tabs_mut().iter_mut() {
                if let Some(id) = t.document.filter(|id| Some(*id) != active)
                    && let Some(name) = entries.get(&id)
                {
                    t.set_name(name);
                    changed = true;
                }
            }
        }
        if changed {
            self.mark_tab_widths_stale();
        }
    }

    fn refresh_labels(&mut self, ws: &WorkspaceDoc) {
        let active_document = self.active_document;
        let naming = self.naming;
        // Each listed entry's name and whether it is a file, for the lanes.
        let mut titles: std::collections::HashMap<koru_core::DocumentId, (String, bool)> = self
            .entries
            .as_ref()
            .map(|entries| {
                entries
                    .iter()
                    .filter(|entry| !entry.title.is_empty())
                    .map(|entry| {
                        (
                            entry.id,
                            (
                                entry.title.clone(),
                                entry.kind == koru_core::explore::KIND_FILE,
                            ),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        for (id, is_file) in &self.entity_file_kinds {
            if !titles.contains_key(id)
                && let Some(title) = self.entity_titles.get(&id.to_storage())
            {
                titles.insert(*id, (title.clone(), *is_file));
            }
        }
        let page_names: Vec<(koru_core::DocumentId, String)> = self
            .page_of
            .iter()
            .filter(|(_, page)| page.is_some())
            .filter_map(|(id, _)| {
                let entries = self.entries.as_ref()?;
                let entry = entries.iter().find(|e| e.id == *id)?;
                let title = if entry.title.is_empty() {
                    "Untitled".to_owned()
                } else {
                    entry.title.clone()
                };
                Some((*id, title))
            })
            .collect();
        for (_, group) in self.panes.iter_groups_mut() {
            for t in group.tabs_mut().iter_mut() {
                // **The Tasks tab is named for what it is showing**, and it is the
                // one tab whose name can change without anybody pressing anything:
                // a peer renaming the list it is on moves it. So it is refreshed
                // here with the document tabs rather than written once where the
                // queue is pressed. It has no root, so every gate below would skip
                // it.
                if matches!(t.view, TabView::Tasks(_) | TabView::Reminders(_)) {
                    t.refresh_tasks_label();
                    // The lane's names follow the listing, as the tab's does.
                    if let TabView::Tasks(page) = &mut t.view {
                        let faces: Vec<crate::tasks_view::LaneItem> = page
                            .attachment_ids()
                            .into_iter()
                            .map(|file| {
                                let (name, is_file) = titles
                                    .get(&file)
                                    .cloned()
                                    .unwrap_or_else(|| ("File".to_owned(), true));
                                crate::tasks_view::LaneItem {
                                    id: file,
                                    name,
                                    is_file,
                                }
                            })
                            .collect();
                        page.set_attachment_faces(faces);
                    }
                    continue;
                }
                // **A note's resolved name stands where its title row would be**,
                // in every tab over it, active or not — the row holds the empty
                // root text nothing reads, and a person opening the note from
                // the library expects to see what the library called it.
                if let Some(document) = t.document
                    && let Some((_, name)) = page_names.iter().find(|(id, _)| *id == document)
                    && let TabView::Leaf(leaf) = &mut t.view
                {
                    leaf.set_title_display(Some(name.clone()));
                }
                // A draft's root names a node in its own throwaway document, not in
                // this one, so `name_of` here would be a lookup in the wrong place.
                // Its label is `DRAFT_NAME` until it is promoted.
                if t.draft.is_some() {
                    continue;
                }
                // **And the same is true of a tab over another document**, for the
                // same reason: `ws` is the *active* one, so `name_of` there finds
                // nothing and answers `Untitled` — which would rename every
                // background document tab to that the moment anything changed. Its
                // label follows the manifest instead, through `set_entries`.
                if t.document != active_document {
                    continue;
                }
                // A note's name is resolved, never its root text, so its tab is
                // named from the listing like a background tab — active or not.
                if let Some(document) = t.document
                    && let Some((_, name)) = page_names.iter().find(|(id, _)| *id == document)
                {
                    t.set_name(name);
                    continue;
                }
                // A title being typed into is held at the name it had when the
                // caret arrived — `settle_naming` releases it on the way out.
                if let Some(root) = t.view.root().filter(|r| Some(*r) != naming) {
                    t.set_name(&koru_workspace::name_of(ws, root));
                }
            }
        }
        self.mark_tab_widths_stale();
        self.sync_welcome_lists();
    }

    /// Push who the Welcome page greets and the machine-wide ticks to every
    /// Welcome tab in the window. Cheap: each tab compares before it
    /// re-measures.
    fn sync_welcome_lists(&mut self) {
        let identity = self.welcome_identity();
        let done: Vec<String> = self.welcome_progress.done().map(str::to_owned).collect();
        for (_, group) in self.panes.iter_groups_mut() {
            for t in group.iter_tabs_mut() {
                if let TabView::Welcome(w) = &mut t.view {
                    w.set_identity(identity.clone());
                    w.set_done(done.iter().map(String::as_str));
                }
            }
        }
    }
}
impl MainView {
    fn mouse_down(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        let before = ws.version();
        let handled = self.mouse_down_inner(ws, x, y, ctrl);
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
        handled
    }

    fn mouse_down_inner(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        if self.bot_work_pointer(x, y, true) {
            return true;
        }
        self.sync_mini_app_refinement_target();
        self.tooltip.clear();
        self.pointer = (x, y);
        if self.file_preview.is_some() {
            return self.file_preview_press(x, y);
        }
        // On a row of the quick switch: go there. On its ✕: close that tab and
        // keep the list up. Anywhere else: put it away, and the press is spent.
        if self.quick_switch.is_some() {
            if let Some(index) = self
                .quick_switch
                .as_ref()
                .and_then(|switch| switch.close_at(self.viewport, x, y))
            {
                self.close_quick_switch_tab(index);
                return true;
            }
            let mut go = false;
            if let Some(switch) = self.quick_switch.as_mut() {
                if switch.press(self.viewport, x, y) {
                    go = true;
                } else if !switch.contains(self.viewport, x, y) {
                    // Off the panel puts it away; on its padding is not a
                    // choice and not a dismissal.
                    self.quick_switch = None;
                }
            }
            if go {
                self.finish_quick_switch();
            }
            return true;
        }
        // A press anywhere moves the keyboard off the chrome stop it was on.
        self.chrome_focus = None;
        // ...and a press outside the tab in front off the tab's own header
        // stop (`F6`'s `Stop::Tab`); inside it, the tab decides.
        if self.tab_holds_keyboard()
            && !self
                .panes
                .view_rect_for(self.content(), self.panes.focused_path())
                .unwrap_or_else(|| self.content())
                .contains(x, y)
        {
            self.release_tab_keyboard();
        }
        // Keyboard focus also decides which surface receives the matching
        // release. Opening the AI pane gives it focus, but a later press in
        // Explore used to leave that bit set: Explore seeded a latent row drag
        // while mouse-up was routed to AI, so the tree kept following the
        // pointer until Escape cancelled it. Hand focus over at press time,
        // before any of the non-AI early-return paths can claim the click.
        let ai_hit = self.ai_visible() && self.ai_rect().contains(x, y);
        if !ai_hit {
            self.ai_focused = false;
        }
        // **The offline popover, before anything else.**
        //
        // Toggled by the chip, dismissed by a press anywhere else — and
        // "anywhere else" has to mean that literally, which is why it is here
        // rather than in `press`. That one is reached only by clicks the caption
        // hit test claims; a click in the sidebar, in the document, or on a
        // panel never arrives there, and the popover would sit open over
        // whatever happened next.
        //
        // The chip itself is checked here too, and for the same reason it is
        // checked before the shared hit test: it lives inside the caption band,
        // so letting the press through would drag the window.
        //
        // **On the inherent `mouse_down`, not the `View` one.** They resolve
        // differently — the inherent wins for every direct caller, tests
        // included — and putting this on the trait impl is exactly the mistake
        // AGENTS.md records about the pair of `key` methods. It was made here
        // first, and the popover simply never opened.
        if self.store_trouble.is_some() || self.offline_open {
            let on_chip = self.offline_chip().is_some_and(|c| c.contains(x, y));
            let was = self.offline_open;
            self.offline_open = on_chip && !was;
            if on_chip {
                return true;
            }
        }
        if self.error.is_some() {
            return self.error_mouse_down(x, y);
        }
        self.sync_viewer_lift();
        // A chat's picture viewer, lifted from the Koru AI column or an AI
        // chat tab, takes every press in the window, in its owner's
        // coordinates.
        match self.lifted_viewer() {
            Some(LiftedViewer::AiPane) => return self.ai_chat.mouse_down(x, y),
            Some(LiftedViewer::FileImage) => {
                return self.file_image_input(|viewer| viewer.mouse_down(x, y));
            }
            Some(LiftedViewer::AiTab(pane)) => {
                let mods = self.mods;
                let (view, doc) = self.tabs_mut().active_mut().doc(ws);
                if let Some(chat) = view.chat_view_mut() {
                    View::set_mods(chat, mods);
                    return View::mouse_down(chat, doc, x - pane.x, y - pane.y, ctrl);
                }
            }
            _ => {}
        }
        // A document's diagram viewer is modal over the window, not only
        // over its pane: a press on the dimmed chrome around that pane goes
        // to the viewer, in the pane's coordinates, so the scrim there
        // closes it the way the dimmed page does and a toolbar that has
        // grown past the pane still answers; nothing underneath is pressed.
        if let Some(pane) = self.diagram_viewer_pane()
            && !pane.contains(x, y)
        {
            let (lx, ly) = (x - pane.x, y - pane.y);
            let (view, doc) = self.tabs_mut().active_mut().doc(ws);
            if let TabView::Leaf(leaf) = view {
                return Leaf::mouse_down(leaf, doc, lx, ly, ctrl);
            }
        }
        // The delegation modal claims every press while it stands, and a press
        // outside its panel does **not** dismiss it: it holds an objective
        // somebody typed, and losing that to a stray click is the failure
        // `Confirm` refuses for the same reason.
        if self.delegation_open() {
            return self.delegation_mouse_down(x, y);
        }
        // The recording modal claims every press while it stands, and — the
        // delegation rule again — an outside press dismisses nothing: the
        // size somebody typed is not lost to a stray click.
        if self.recording_modal.is_some() {
            return self.recording_mouse_down(x, y);
        }
        // The New bot dialog, on the same terms: every press is its, and
        // one outside its panel dismisses nothing (a name somebody typed).
        if self.new_bot_open() {
            return self.new_bot_mouse_down(x, y);
        }
        if let Some(dialog) = self.import_dialog.as_mut() {
            let outcome = dialog.mouse_down(&mut self.engine, self.viewport, x, y);
            return self.settle_import(outcome);
        }
        if self.updates_modal {
            return self.updates_modal_mouse_down(x, y);
        }
        if self.update_newer_mouse_down(x, y) {
            return true;
        }
        if self.update_mouse_down(x, y) {
            return true;
        }
        if self.agent_cli_mouse_down(x, y) {
            return true;
        }
        if self.workspace_confirmation_mouse_down(x, y) {
            return true;
        }
        if let Some((dialog, _)) = self.confirm.as_mut() {
            let out = dialog.mouse_down(&mut self.engine, self.viewport, x, y);
            self.settle_confirm_outcome(out);
            self.drain_trash_all(ws);
            return true;
        }
        if let Some(offer) = self.file_paste.as_mut() {
            let out = offer
                .dialog
                .mouse_down(&mut self.engine, self.viewport, x, y);
            self.answer_file_paste(out);
            return true;
        }
        let has_optimistic = self.reminders.optimistic_creations().next().is_some();
        if self.reminder_creation.is_open() || has_optimistic {
            let outcome = self.reminder_creation.mouse_down(&mut self.engine, x, y);
            if outcome.handled {
                return self.settle_reminder_creation(ws, outcome);
            }
        }
        // The topmost non-modal thing in the window: a press on it must not
        // fall through to the document underneath.
        if self.toast_mouse_down(ws, x, y) {
            return true;
        }
        // The *In Trash* strip sits over the top of the content, so it is asked
        // before the tab it covers.
        if self.notice_mouse_down(ws, x, y) {
            self.drain_trash_all(ws);
            return true;
        }
        if let Some(dialog) = self.new_document.as_mut() {
            dialog.mouse_down(&mut self.engine, self.viewport, x, y);
            return true;
        }
        // A press outside dismisses nothing, in either direction — the same
        // rule the confirmation panel follows. The press is swallowed so it
        // cannot reach the document behind the scrim.
        if let Some(dialog) = self.snapshot_prompt.as_mut() {
            dialog.mouse_down(&mut self.engine, self.viewport, x, y);
            return true;
        }
        if let Some(dialog) = self.link_device.as_mut() {
            let outcome = dialog.mouse_down(&mut self.engine, self.viewport, x, y);
            return self.settle_link_device(outcome);
        }
        if self.workspace_icon.is_some() {
            let out = self
                .workspace_icon
                .as_mut()
                .map(|m| m.mouse_down(&mut self.engine, self.viewport, x, y));
            if let Some(out) = out {
                return self.settle_icon(out);
            }
        }
        // The active overflow button is checked before its modal menu so the
        // same control can dismiss that menu. A press elsewhere still follows
        // the ordinary modal dismissal path below.
        if self.window_menu_open()
            && self
                .window_menu_button()
                .is_some_and(|button| button.contains(x, y))
        {
            let out = self.press(Hit::Window(CaptionAction::WindowMenu), x, y, ctrl);
            return self.apply(ws, out);
        }
        // The place chooser is modal the way a menu is: a press on a target
        // opens the reference there, a press anywhere else closes it, and
        // neither reaches what is underneath.
        if let Some(handled) = self.place_chooser_mouse_down(ws, x, y) {
            return handled;
        }
        // The launcher, on the same terms: a tile is made, anywhere else
        // closes it.
        if let Some(handled) = self.launcher_mouse_down(x, y) {
            return handled;
        }
        // An open context menu is modal: the press either chooses an item or
        // dismisses it, and is consumed either way — it must not also hit
        // whatever happens to sit under the menu.
        // A press inside the nested flyout chooses from it, and takes every
        // menu down. A press on the submenu row that owns it is not a choice.
        if let Some((_, nested)) = self.nested.clone().filter(|_| self.in_nested(x, y)) {
            let hit = nested.item_at(self.viewport, x, y);
            let enabled = self.enabled_items(&nested);
            self.nested = None;
            self.submenu = None;
            self.menu = None;
            if let Some(i) = hit.filter(|&i| enabled.get(i) == Some(&true)) {
                let action = nested.items()[i];
                self.run_menu_action(nested.subject, action);
            }
            return true;
        }
        // A press inside the submenu chooses from it, and takes both menus down.
        if let Some((_, sub)) = self.submenu.clone().filter(|_| self.in_submenu(x, y)) {
            let hit = sub.item_at(self.viewport, x, y);
            let enabled = self.enabled_items(&sub);
            // Pressing the row that owns a nested flyout is not a choice — the
            // flyout is already open beside it.
            if hit.is_some_and(|i| {
                sub.items()
                    .get(i)
                    .copied()
                    .and_then(context_menu::submenu)
                    .is_some()
            }) {
                return true;
            }
            self.nested = None;
            self.submenu = None;
            self.menu = None;
            if let Some(i) = hit.filter(|&i| enabled.get(i) == Some(&true)) {
                let action = sub.items()[i];
                self.run_menu_action(sub.subject, action);
            }
            return true;
        }
        if self.pin_menu_press(x, y) {
            return true;
        }
        if let Some(menu) = self.menu.clone() {
            // **A stepper is pressed, not chosen, and the menu stays up.**
            // Zooming out from 100% to 70% is three presses of one button, so
            // dismissing on the first would make the row a worse Ctrl+-. The
            // dim end of a range answers here too, and swallows the press:
            // falling through would read as a click on the panel and take the
            // menu down for doing nothing.
            if menu.control_at(self.viewport, x, y).is_some() {
                let pressed =
                    menu.pressable_control_at(self.viewport, x, y)
                        .and_then(|(row, control)| {
                            context_menu::control_action(menu.items()[row], control)
                        });
                if let Some(action) = pressed {
                    self.run_menu_action(menu.subject, action);
                }
                return true;
            }
            let hit = menu.item_at(self.viewport, x, y);
            let enabled = self.enabled_items(&menu);
            // Pressing the row that owns a submenu is not a choice — the
            // submenu is already open beside it and the press must not take the
            // whole thing down on the way to it.
            if hit.is_some_and(|i| {
                menu.items()
                    .get(i)
                    .copied()
                    .and_then(context_menu::submenu)
                    .is_some()
            }) {
                return true;
            }
            self.nested = None;
            self.submenu = None;
            // A dismissing press only closes the menu. Choosing an action from
            // the workspace switcher's menu also closes the switcher, since the
            // action itself is the end of that interaction.
            self.menu = None;
            self.submenu = None;
            if let Some(i) = hit.filter(|&i| enabled.get(i) == Some(&true)) {
                let action = menu.items()[i];
                self.run_menu_action(menu.subject, action);
            }
            return true;
        }
        let bell = self.reminder_bell_rect();
        let (handled, intent) =
            self.reminder_shell
                .mouse_down(self.viewport, bell, x, y, Instant::now());
        if let Some(intent) = intent {
            self.apply_reminder_shell_intent(intent);
        }
        if handled {
            return true;
        }
        // The pane's resize grip, before the hit is resolved: it straddles the
        // pane's edge, so half of it is over the content and `regions::hit`
        // would answer for that half.
        if !self.popover_hit(x, y) && self.bot_context_press(x, y, ctrl) {
            return true;
        }
        if self.workspace_rename.is_none()
            && self.menu.is_none()
            && !self.popover_hit(x, y)
            && self.sidebar_grip().contains(x, y)
        {
            self.sidebar_drag = Some(x - self.sidebar_full_width());
            self.sidebar_drag_from_bots_rail = self.bots_rail_active();
            return true;
        }
        if self.workspace_rename.is_none()
            && self.menu.is_none()
            && !self.popover_hit(x, y)
            && self.ai_grip().contains(x, y)
        {
            self.ai_drag = Some(x - self.ai_rect().x);
            return true;
        }
        if self.workspace_rename.is_none()
            && self.menu.is_none()
            && !self.popover_hit(x, y)
            && self.context_grip().contains(x, y)
        {
            self.context_drag = Some(x - self.context_rect().x);
            return true;
        }
        // A divider's grip, on the same footing as the two pane edges above: it
        // straddles the hairline, so half of it is over content a pane hit
        // would answer for.
        if self.workspace_rename.is_none()
            && self.menu.is_none()
            && !self.popover_hit(x, y)
            && let Some((path, axis, rect)) = self
                .panes
                .dividers(self.content())
                .into_iter()
                .find(|(_, axis, rect)| panes::divider_grip(*rect, *axis).contains(x, y))
        {
            let pointer = match axis {
                panes::SplitAxis::Vertical => x,
                panes::SplitAxis::Horizontal => y,
            };
            let origin = match axis {
                panes::SplitAxis::Vertical => rect.x,
                panes::SplitAxis::Horizontal => rect.y,
            };
            self.divider_drag = Some(panes::DividerDrag {
                path,
                axis,
                grab: pointer - origin,
                moved: false,
            });
            return true;
        }
        // A rename field is modal over the popover it sits in: a press either
        // moves its caret or finishes it, and never also chooses a row.
        if self.workspace_rename.is_some() {
            // A row that is no longer there — the popover closed underneath —
            // reads as "outside", which commits, the same as clicking away.
            let row = self
                .workspace_rename_row()
                .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
            let taken = match self.workspace_rename.as_ref().map(|r| r.target) {
                Some(RenameTarget::Workspace(id)) => self.other_workspace_names(id),
                _ => Vec::new(),
            };
            let out = self
                .workspace_rename
                .as_mut()
                .map(|f| f.mouse_down(&mut self.engine, row, x, y, &taken));
            if let Some(out) = out {
                return self.settle_rename(out);
            }
        }
        // The rail's inline field, on the same footing as the rename field
        // above it: a press either moves its caret or finishes it, and a press
        // that finishes it does **not** also choose a rail row.
        if self.new_list.is_some() {
            let field = self
                .new_list_field_rect()
                .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
            let taken = self.list_names();
            let out = self
                .new_list
                .as_mut()
                .map(|f| f.mouse_down(&mut self.engine, field, x, y, &taken));
            if let Some(out) = out {
                return self.finish_new_list(out);
            }
        }
        // **The popover first, before the hit is even resolved.** It floats
        // over the active view, so `regions::hit` would answer `Content` for a
        // point on one of its rows and the press would go to the document
        // underneath. Same position the tab menu already occupies.
        if self.popover_hit(x, y) {
            // Its rows have to be current before they are hit-tested. The
            // anchor may be virtual while Explore itself is shut.
            self.refresh_explore(ws, true);
            let area = self.explore_popover_area();
            let out = self.explore.mouse_down_with(
                area,
                self.viewport,
                x,
                y,
                crate::panes::explore::PressMods {
                    ctrl,
                    shift: self.mods.shift_key(),
                    alt: self.mods.alt_key(),
                },
            );
            self.refresh_drag_item_count(ws);
            self.explore_stale = true;
            return self.apply(ws, out);
        }
        // An open AI picker is not modal, but a click outside the AI surface
        // should still close it before the press reaches the document.
        if self.ai_visible() && !ai_hit {
            let dismissed = self.ai_chat.dismiss_popovers();
            if dismissed {
                return true;
            }
        }
        if ai_hit {
            self.ai_focused = true;
            let changed = self.ai_chat.mouse_down(x, y);
            let microphones = self.serve_chat_microphones();
            return self.save_pending_ai_credential() || changed || microphones;
        }
        let hit = self.hit_at(x, y);
        inputdebug::write(format_args!(
            "[Koru][input] view press hit={hit:?} explore_focus={} ai_focused={}",
            self.explore.has_focus(),
            self.ai_focused,
        ));
        // A press anywhere else shuts the popover — but **does not eat the
        // click**. A panel hanging off a column is not a modal over the
        // document, so it must not cost you the press that dismissed it.
        // `handled` picks it up at the tail, so the frame still happens.
        let dismissed = hit != Hit::Sidebar && self.explore.close_popover();
        let preview_dismissed = hit != Hit::Sidebar && self.explore_preview;
        if preview_dismissed {
            self.dismiss_explore_preview(true);
        }
        // **A press anywhere else gives the tree's keyboard back.** Without
        // this, clicking a row and then clicking into the document would leave
        // the arrows moving through the tree while the caret sat still — a
        // window that has quietly stopped answering the keys you are pressing,
        // with nothing on screen to say why.
        let unfocused = hit != Hit::Sidebar && self.explore.clear_focus();
        let dismissed = dismissed || unfocused || preview_dismissed;
        // A rail view still held at a fresh press lost its release (the
        // button came up outside the window): it drops where it is, rather
        // than following the next gesture.
        if self.explore.rail_dragging() {
            self.explore.rail_drag_release(self.rail_area());
        }
        if hit == Hit::Sidebar && self.rail_area().contains(x, y) {
            if !self.sidebar.is_open()
                && matches!(
                    self.explore.rail_hit(self.rail_area(), x, y),
                    Some(crate::panes::sidebar::apps_rail::Hit::App(_))
                )
            {
                self.preview_pointer(x, y);
            }
            // The rail: an app, Settings, Help or the profile square. A press
            // on it is a press outside the popover, so the popover shuts
            // first (the review's note: the Profiles list stayed up beside the
            // help popover the `?` opened) — unless the press is a popover's
            // own door, which toggles it: the profile square, or the `…` and
            // the waiting square for the workspace menu. A workspace square
            // is not one any more; it switches (2026-11-10).
            let door = matches!(
                self.explore.rail_hit(self.rail_area(), x, y),
                Some(
                    crate::panes::sidebar::apps_rail::Hit::Profile
                        | crate::panes::sidebar::apps_rail::Hit::WorkspaceMenu
                        | crate::panes::sidebar::apps_rail::Hit::WaitingWorkspace
                )
            );
            let shut = !door && self.explore.close_popover();
            let out = self.explore.apps_rail_mouse_down(self.rail_area(), x, y);
            let applied = self.apply(ws, out);
            let resized = self.sync_sidebar_mode_width();
            return applied || shut || resized;
        }
        if hit == Hit::Sidebar {
            // Reached only by a press that landed in the column, so it is on
            // screen and its rows have to be current before they are hit-tested.
            self.refresh_explore(ws, true);
            let out = self.explore.mouse_down_with(
                self.explore_area(),
                self.viewport,
                x,
                y,
                crate::panes::explore::PressMods {
                    ctrl,
                    shift: self.mods.shift_key(),
                    alt: self.mods.alt_key(),
                },
            );
            self.refresh_drag_item_count(ws);
            // Expanding a row changes the tree, and the tree is a cache.
            self.explore_stale = true;
            let dismiss = self.explore_preview && outcome_picks_from_preview(&out);
            let applied = self.apply(ws, out);
            if dismiss {
                self.dismiss_explore_preview(true);
            }
            return applied || dismiss;
        }
        if hit == Hit::Context {
            if !self.snapshot_target_agrees() {
                return true;
            }
            let out = self.context_view.mouse_down(self.regions.context, x, y);
            return self.apply(ws, out) || dismissed;
        }
        if hit != Hit::Content {
            self.focus_pane_at(x, y);
            let out = self.press(hit, x, y, ctrl);
            return self.apply(ws, out) || dismissed;
        }
        if self.profile_wait_mouse_down(x, y) {
            return true;
        }
        if self.bots_empty_mouse_down(x, y) {
            return true;
        }
        // A press in the document area focuses the pane it landed in before the
        // active view sees it. Single-group builds are unaffected; this is the
        // hook multi-pane input will need.
        self.focus_pane_at(x, y);
        if let Some(action) = self
            .document_ai_button()
            .and_then(|button| button.action_at(x, y))
        {
            let outcome = self.run_icon_action(action, x, y);
            return self.apply(ws, outcome) || dismissed;
        }
        let (lx, ly) = self.to_leaf(x, y);
        let page_icon_commit = self.tabs().active_tab().view.is_setting_page_icon();
        // The keys held, pushed again to a page that reads Alt off them: the
        // press may have just focused its pane, and the keys only ever went
        // to the view that was in front then.
        let mods = self.mods;
        let (view, doc) = self.tabs_mut().active_mut().doc(ws);
        let handled = match view {
            TabView::Welcome(w) => w.mouse_down(doc, lx, ly, ctrl),
            TabView::Trash(t) => View::mouse_down(t, doc, lx, ly, ctrl),
            TabView::Tasks(t) => {
                View::set_mods(t, mods);
                View::mouse_down(t, doc, lx, ly, ctrl)
            }
            TabView::MiniApp(app) => {
                View::set_mods(app.as_mut(), mods);
                View::mouse_down(app.as_mut(), doc, lx, ly, ctrl)
            }
            TabView::Reminders(r) => View::mouse_down(r, doc, lx, ly, ctrl),
            TabView::Settings(s) => View::mouse_down(s, doc, lx, ly, ctrl),
            TabView::Home(h) => {
                View::set_mods(h, mods);
                View::mouse_down(h, doc, lx, ly, ctrl)
            }
            TabView::Feedback(f) => View::mouse_down(f, doc, lx, ly, ctrl),
            TabView::Diff(d) => View::mouse_down(d, doc, lx, ly, ctrl),
            TabView::AiChat(a) => {
                View::set_mods(a, mods);
                View::mouse_down(a, doc, lx, ly, ctrl)
            }
            TabView::Bot(b) => {
                View::set_mods(b, mods);
                View::mouse_down(b, doc, lx, ly, ctrl)
            }
            TabView::Socials(a) => View::mouse_down(a, doc, lx, ly, ctrl),
            TabView::Session(s) => View::mouse_down(s, doc, lx, ly, ctrl),
            TabView::Run(r) => View::mouse_down(r, doc, lx, ly, ctrl),
            TabView::Result(r) => View::mouse_down(r, doc, lx, ly, ctrl),
            TabView::RoutineNote(n) => View::mouse_down(n.as_mut(), doc, lx, ly, ctrl),
            TabView::Ocr(r) => View::mouse_down(r, doc, lx, ly, ctrl),
            TabView::Canvas(c) => View::mouse_down(c, doc, lx, ly, ctrl),
            TabView::Leaf(l) => Leaf::mouse_down(l, doc, lx, ly, ctrl),
        };
        let handled = handled || dismissed;
        if matches!(hit, Hit::Content) {
            self.trace_input_state("press-content");
            // A press that reached the document's content is the v1 set's
            // node click — the same observation, reclassified.
            if matches!(self.tabs().active_tab().view, TabView::Leaf(_)) {
                self.observe_recording_node_click();
            }
        }
        if handled && page_icon_commit && !self.tabs().active_tab().view.is_setting_page_icon() {
            self.explore_stale = true;
        }
        // Document-pill clicks set `wants_open` / `wants_entity_open` here; a
        // `koru://chat/…` link sets `wants_chat_open`, and an Alt+click on any
        // reference asks for the place chooser.
        let opened = self.drain_wants_open(ws);
        if opened {
            inputdebug::write(format_args!("[Koru][input] view press drained=wants-open"));
        }
        let opened = self.drain_wants_chat_open() | opened;
        let opened = self.drain_place_chooser() | opened;
        let toasted = self.drain_editor_toast();
        let entity_changed = self.sync_entity_picker();
        let asked = self.drain_manage_profiles_request();
        let binned = self.drain_trash_all(ws);
        self.drain_welcome();
        self.drain_home();
        self.drain_settings_requests();
        // A chat tab's microphone panel (D103), inside the input guard.
        let microphones = self.serve_chat_microphones();
        self.drain_feedback();
        handled || opened || toasted || asked || binned || entity_changed || microphones
    }
    fn mouse_up(&mut self, ws: &mut WorkspaceDoc) -> bool {
        let before = ws.version();
        let handled = self.mouse_up_inner(ws);
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
        handled
    }

    fn mouse_up_inner(&mut self, ws: &mut WorkspaceDoc) -> bool {
        let work_owns_release = self.bot_work_owns_input();
        if self
            .bot_work_surface_mut()
            .is_some_and(ChatSurface::bot_work_release)
            || work_owns_release
        {
            return true;
        }
        // A chat's lifted picture viewer takes the release of its own press.
        match self.lifted_viewer() {
            Some(LiftedViewer::AiPane) => return self.ai_chat.mouse_up(),
            Some(LiftedViewer::FileImage) => {
                return self.file_image_input(|viewer| viewer.mouse_up());
            }
            Some(LiftedViewer::AiTab(_)) => {
                let (view, doc) = self.tabs_mut().active_mut().doc(ws);
                if let Some(chat) = view.chat_view_mut() {
                    return View::mouse_up(chat, doc);
                }
            }
            _ => {}
        }
        if self.updates_modal {
            // The release of an outside press is where the modal closes, so
            // both halves of the click are consumed here and neither reaches
            // the document underneath (ADR-150).
            if std::mem::take(&mut self.updates_modal_outside_press) {
                self.updates_modal = false;
            }
            return true;
        }
        if self.error.is_some() {
            return true;
        }
        if self.import_dialog.is_some() {
            return true;
        }
        if self.file_paste.is_some()
            || self.confirm.is_some()
            || self.workspace_controller.borrow().is_confirming()
        {
            return true;
        }
        if self.reminder_creation.is_open() {
            let _ = self.reminder_creation.mouse_up();
            return true;
        }
        if let Some(dialog) = self.link_device.as_mut() {
            dialog.mouse_up();
            return true;
        }
        if let Some(m) = self.workspace_icon.as_mut() {
            let outcome = m.mouse_up();
            return self.settle_icon(outcome);
        }
        if let Some(f) = self.workspace_rename.as_mut() {
            f.mouse_up();
            return true;
        }
        if self.delegation_open() {
            return self.delegation_mouse_up();
        }
        if self.recording_modal.is_some() {
            return self.recording_mouse_up();
        }
        if self.new_bot_open() {
            return self.new_bot_mouse_up();
        }
        let reminder_blocked = self.reminder_shell.overlay_live();
        if self.reminder_shell.mouse_up() || reminder_blocked {
            return true;
        }
        if let Some(f) = self.new_list.as_mut() {
            f.mouse_up();
            return true;
        }
        if self.sidebar_drag.take().is_some() {
            self.sidebar_drag_from_bots_rail = false;
            // One reflow for the whole drag, here.
            // The width reaches disk on its own: `capture_geometry` runs in
            // `about_to_wait` and goes through `capture_session`, which records
            // it per workspace. Nothing to flag.
            self.commit_sidebar_width();
            return true;
        }
        if self.ai_drag.take().is_some() {
            self.commit_ai_width();
            return true;
        }
        if self.context_drag.take().is_some() {
            self.commit_context_width();
            return true;
        }
        if let Some(drag) = self.divider_drag.take() {
            // One reflow for the whole drag, like the pane's own width. The
            // ratio reaches disk on its own through the session capture.
            if drag.moved {
                self.relayout();
            }
            return true;
        }
        // A rail view drops into its slot wherever the pointer let go; its
        // order reaches the session file at the next capture.
        if let Some(outcome) = self.explore.release_workspace_drag(self.rail_area()) {
            return self.apply(ws, outcome);
        }
        if self.explore.rail_dragging() {
            return self.explore.rail_drag_release(self.rail_area());
        }
        if self.ai_visible() && self.ai_focused {
            return self.ai_chat.mouse_up();
        }
        // A read accessor returns a *copy* of the Option, so `.take()` on it
        // clears nothing — the field must go through the setter.
        if self.tab_scroll_drag().is_some() {
            self.set_tab_scroll_drag(None);
            return true;
        }
        if let Some(dialog) = self.new_document.as_mut() {
            return dialog.mouse_up();
        }
        if let Some(dialog) = self.snapshot_prompt.as_mut() {
            return dialog.mouse_up();
        }
        // A cross-pane drag commits on release: split, drop into another group,
        // or pop out if the pointer is outside the content area.
        if self.pane_drag.is_some() {
            let (x, y) = self.pointer;
            return self.commit_pane_drag(ws, x, y);
        }
        // A tear-off releases straight into a pop-out: the tab leaves the strip
        // for its own window rather than dropping back into a slot.
        let tearing = self.drag_tearing();
        let torn = tearing
            .then(|| self.group_drag().as_ref().map(|d| d.index))
            .flatten();
        let landing = self.carry_offset();
        let was_dragging_tab = self.group_drag_mut().take().is_some();
        if let Some(i) = torn {
            self.pop_out(i);
            return true;
        }
        // Let go of the tab where the pointer left it, and let it drop into its
        // slot rather than teleporting there — the same easing its neighbours
        // have been using, so the gesture ends the way it ran.
        if let Some((i, dx)) = landing {
            let tab_count = self.tabs().len();
            self.slides_mut()
                .settle(tab_count, i, dx, std::time::Instant::now());
        }
        // The context column's scrollbar drag ends on any release.
        if self.bot_context_release() {
            return true;
        }
        if self.context_view.mouse_up() {
            return true;
        }
        // An explore drag ends wherever the pointer released — including over
        // the chrome or outside the column, since it follows the pointer out.
        // It returns `MoveNodes` (the container is the one that can mutate the
        // document) or `OpenNode` for a click that never armed.
        if self.explore.pointer_active() {
            // A Bot carried out of the roster and released over a pane opens
            // there: the slot, the split, or the group (2026-11-24).
            if let Some(bot) = self.explore.bots().carried_bot() {
                let (x, y) = self.pointer;
                if self.pane_at(x, y).is_some()
                    && (self.content().contains(x, y) || self.drop_slot.is_some())
                {
                    let slot = self.drop_slot.take();
                    let intent = self.split_intent.take();
                    self.explore.bots_mut().cancel_drag();
                    self.drop_bot_into_pane(bot, x, y, slot, intent);
                    return true;
                }
            }
            let row_drag = self.explore.drag_active();
            let drag_armed = self.explore.drag_armed();
            // A document carried out of the column and released over a pane
            // opens there — the slot, the split, or the group — rather than
            // moving in the tree. The tree's move is an answer only inside
            // the column, and a multi-select drop keeps it.
            let roots = self.explore.dragged_roots();
            if drag_armed && roots.len() == 1 {
                let (x, y) = self.pointer;
                if self.pane_at(x, y).is_some()
                    && (self.content().contains(x, y) || self.drop_slot.is_some())
                {
                    let slot = self.drop_slot.take();
                    let intent = self.split_intent.take();
                    self.explore.cancel_drag();
                    // The cache still shows the drag's folded view; rebuild it.
                    self.explore_stale = true;
                    self.drop_document_into_pane(ws, roots[0], x, y, slot, intent);
                    if self.explore_preview {
                        self.dismiss_explore_preview(true);
                    }
                    return true;
                }
            }
            let out = self.explore.mouse_up();
            // A drag leaves the cache in its docs-only, folded view; clearing
            // `docs_only` (inside `mouse_up`) does not by itself rebuild, so the
            // full tree would stay hidden until something else touched the pane.
            // Mark it stale and let the release slide gate lift, then the next
            // frame rebuilds the whole library.
            self.explore_stale |= row_drag;
            return match out {
                Outcome::MoveNodes { nodes, target } => {
                    self.move_nodes(ws, nodes, target);
                    true
                }
                // `apply` handles `OpenNode` (and the no-op arms) the same way a
                // press would.
                other => {
                    let dismiss = self.explore_preview && outcome_picks_from_preview(&other);
                    let applied = self.apply(ws, other);
                    if dismiss {
                        self.dismiss_explore_preview(true);
                    }
                    applied || dismiss
                }
            };
        }
        // Tasks carried off a Tasks page onto a list in the sidebar join it.
        if self.drop_tasks_on_list() {
            return true;
        }
        // Always delegated: a drag has to end wherever it was released, even if
        // that is over the chrome or outside the window entirely.
        let (view, doc) = self.tabs_mut().active_mut().doc(ws);
        let handled = match view {
            TabView::Welcome(w) => w.mouse_up(doc),
            TabView::Trash(t) => View::mouse_up(t, doc),
            TabView::Tasks(t) => View::mouse_up(t, doc),
            TabView::MiniApp(app) => View::mouse_up(app.as_mut(), doc),
            TabView::Reminders(r) => View::mouse_up(r, doc),
            TabView::Settings(s) => View::mouse_up(s, doc),
            TabView::Home(h) => View::mouse_up(h, doc),
            TabView::Feedback(f) => View::mouse_up(f, doc),
            TabView::Diff(d) => View::mouse_up(d, doc),
            TabView::AiChat(a) => View::mouse_up(a, doc),
            TabView::Bot(b) => View::mouse_up(b, doc),
            TabView::Socials(a) => View::mouse_up(a, doc),
            TabView::Session(s) => View::mouse_up(s, doc),
            TabView::Run(r) => View::mouse_up(r, doc),
            TabView::Result(r) => View::mouse_up(r, doc),
            TabView::RoutineNote(n) => View::mouse_up(n.as_mut(), doc),
            TabView::Ocr(r) => View::mouse_up(r, doc),
            TabView::Canvas(c) => View::mouse_up(c, doc),
            TabView::Leaf(l) => Leaf::mouse_up(l, doc),
        };
        handled || was_dragging_tab
    }
}

/// Move one open document tab to `mode` and `canvas`; a tab that is not a
/// document, or already there, is left alone.
///
/// Only the shown tab reflows now: the others have their fields set and their
/// rows invalidated, and reflow when they are next shown. The invalidation is
/// not optional — the rows were laid out at the old mode's wrap width, and
/// without it the next `set_viewport` would see the new mode already in place,
/// compute the same effective width, skip its own invalidation and reflow
/// without rebuilding, leaving long lines overflowing (or, going to Full,
/// under-wrapped). `invalidate_size` then forces that reflow on show.
/// Mark a hidden tab's document for layout without laying it out, when it
/// has one. Answers whether it did; every other tab kind is cheap chrome and
/// takes its ordinary invalidation.
fn defer_layout(view: &mut TabView) -> bool {
    match view {
        TabView::Leaf(leaf) => {
            Editing::invalidate_deferred(leaf);
            true
        }
        TabView::Result(result) if result.has_document() => {
            result.invalidate_deferred();
            true
        }
        _ => false,
    }
}

fn set_tab_layout(t: &mut Tab, shown: bool, mode: theme::ViewMode, canvas: Option<[u8; 4]>) {
    let TabView::Leaf(l) = &mut t.view else {
        return;
    };
    {
        let v = Editing::view(l);
        if v.view_mode == mode && v.canvas_bg == canvas {
            return;
        }
    }
    if shown {
        Editing::set_view_mode(l, mode);
        Editing::view_mut(l).canvas_bg = canvas;
        return;
    }
    let (was, is) = {
        let v = Editing::view_mut(l);
        let was = v.view_mode.effective_w(v.viewport.0);
        v.view_mode = mode;
        v.content_x = mode.content_x(v.viewport.0);
        v.canvas_bg = canvas;
        (was, mode.effective_w(v.viewport.0))
    };
    if (was - is).abs() > 0.5 {
        Editing::body_mut(l).invalidate();
    }
    t.invalidate_size();
}

impl MainView {
    fn adopt_preferences_inner(&mut self, settings: &Settings, update_pins: bool) {
        koru_editor::emoji::restore_usage(&settings.emoji_recents);
        koru_editor::emoji::set_preferred_skin_tone(koru_editor::emoji::parse_skin_tone(
            &settings.emoji_skin_tone,
        ));
        if update_pins && self.preferences.pinned_show_title != settings.pinned_show_title {
            self.apply_pinned_title_preference(settings.pinned_show_title);
        }
        // Every chat, whatever the window last held: a chat made before the
        // first answer started from the default.
        self.link_previews_moved |= self.apply_link_previews(settings.link_previews);
        // Held as well as fanned out, because a Settings tab opened *later*
        // has to start from the same place the open ones were just moved to.
        self.preferences = settings.clone();
        self.each_tab_mut(|tab| {
            if let TabView::Settings(s) = &mut tab.view {
                View::adopt_preferences(s, settings);
            }
            false
        });
    }
}

impl View for MainView {
    fn child_document_request(&self) -> Option<koru_workspace_host::ChildDocumentRequest> {
        match &self.tabs().active_tab().view {
            TabView::MiniApp(app) => app.pending.map(|(request, _)| request),
            _ => None,
        }
    }

    fn editing_document(&self) -> Option<(WorkspaceId, koru_core::DocumentId)> {
        let tab = self.tabs().active_tab();
        Some((
            tab.home_workspace().or_else(|| self.current_workspace())?,
            tab.edits()?,
        ))
    }

    fn ime_target(&self) -> Option<koru_workspace_host::ImeTarget> {
        use koru_workspace_host::{ImeTarget, ImeTargetId};
        if self.blockers().is_blocking()
            || (self.ai_visible() && self.ai_focused)
            || (self.sidebar.is_open() && self.explore.has_focus())
            || self.chrome_focus.is_some()
            || self.reminder_shell.bell_is_focused()
            || self.reminder_creation.pill_focused()
        {
            return None;
        }
        let pane = self.focused_view_rect();
        let mut target = if let TabView::MiniApp(app) = &self.tabs().active_tab().view {
            View::ime_target(app.as_ref())?
        } else {
            let leaf = self.active_editing_leaf_ref()?;
            ImeTarget {
                id: ImeTargetId {
                    owner: leaf.native_ime_owner(),
                    control: leaf.native_ime_target()?,
                },
                cursor_area: leaf.native_ime_rect(),
            }
        };
        target.cursor_area = target
            .cursor_area
            .map(|rect| Rect::new(pane.x + rect.x, pane.y + rect.y, rect.w, rect.h));
        Some(target)
    }

    fn ime(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: koru_workspace_host::ImeTargetId,
        event: &winit::event::Ime,
    ) -> bool {
        if matches!(event, winit::event::Ime::Disabled) {
            for (_, group) in self.panes.iter_groups_mut() {
                for tab in group.iter_tabs_mut() {
                    let (view, doc) = tab.doc(ws);
                    match view {
                        TabView::MiniApp(app) => {
                            if View::ime(app.as_mut(), doc, target, event) {
                                return true;
                            }
                        }
                        TabView::Leaf(leaf) if leaf.native_ime_owner() == target.owner => {
                            return leaf.native_ime_cancel(doc);
                        }
                        TabView::Tasks(tasks) => {
                            if let Some(leaf) = tasks.body_leaf_mut()
                                && leaf.native_ime_owner() == target.owner
                            {
                                return leaf.native_ime_cancel(doc);
                            }
                        }
                        _ => {}
                    }
                }
            }
            return false;
        }
        if View::ime_target(self).is_none_or(|current| current.id != target) {
            return false;
        }
        // Promotion builds an unsized retained Leaf. An input event can beat
        // its first frame; apply its deferred caret before accepting input.
        self.size_focused_input();
        // A draft is a private document. Keep the event with that authority;
        // creation waits until this owner's preedit has ended.
        let (view, doc) = self.tabs_mut().active_mut().doc(ws);
        let before = doc.version();
        let handled = match view {
            TabView::MiniApp(app) => View::ime(app.as_mut(), doc, target, event),
            TabView::Leaf(leaf) => leaf.native_ime(doc, event),
            TabView::Tasks(tasks) => tasks
                .body_leaf_mut()
                .is_some_and(|leaf| leaf.native_ime(doc, event)),
            _ => false,
        };
        if handled && doc.version() != before {
            self.promote_draft();
        }
        handled
    }

    fn accept_child_document(
        &mut self,
        request: koru_workspace_host::ChildDocumentRequest,
        doc: &WorkspaceDoc,
    ) -> bool {
        self.accept_mini_app_document(request, doc)
    }

    fn child_document_loaded(
        &mut self,
        request: koru_workspace_host::ChildDocumentRequest,
        doc: &WorkspaceDoc,
    ) -> bool {
        self.land_mini_app_document(request, doc)
    }

    fn child_document_failed(&mut self, request: koru_workspace_host::ChildDocumentRequest) {
        self.fail_mini_app_document(request, koru_i18n::Key::MiniAppOpenFailed);
    }
    /// **A preference changed elsewhere.** Deliberately *not* `restore`, which
    /// reopens the session: a theme change in another window is not a reason to
    /// rebuild a tab strip. It updates open pins when their title preference
    /// changes and reaches the Settings tabs that hold their own copies.
    fn adopt_preferences(&mut self, settings: &Settings) {
        self.adopt_preferences_inner(settings, true);
    }

    /// **The authority's first answer.** `restore` laid every document out
    /// against the registry's default width, because the person's had not
    /// arrived yet. Resolve each document again by the rule `restore` uses —
    /// `Settings::doc_layout` — so one that follows the default now shows the
    /// person's default and one with an override of its own keeps it. Done
    /// here rather than through each leaf's own hook so that only the shown
    /// tab pays for a reflow.
    fn adopt_startup_preferences(&mut self, settings: &Settings) {
        // Restored pins carry individual title choices. The first preference
        // answer seeds the default for new pins without replacing those choices.
        self.adopt_preferences_inner(settings, false);
        for (_, group) in self.panes.iter_groups_mut() {
            let active = group.active();
            for (i, t) in group.iter_tabs_mut().enumerate() {
                // A draft or What's New page is rooted in a private workspace:
                // no override can be filed for it, so it follows the defaults
                // rather than risk a lookup that collides with a real node —
                // the same exclusion `restore` makes.
                let root = (t.draft.is_none() && t.whats_new.is_none())
                    .then(|| t.view.root())
                    .flatten();
                let (mode, canvas) = settings.doc_layout(root);
                set_tab_layout(t, i == active, mode, canvas);
            }
        }
    }

    fn open_all_reminders(&mut self) -> bool {
        // The tray's *All Reminders* and the Welcome row both come here; a
        // build that hides reminders opens nothing (koru-features).
        if !koru_features::reminders() {
            return false;
        }
        self.apply_reminder_shell_intent(reminder_shell::Intent::OpenAllReminders)
    }

    fn dictate(&mut self, ws: &mut WorkspaceDoc, action: &koru_dictation::DictationAction) -> bool {
        MainView::dictate(self, ws, action)
    }

    fn dictation_status(&mut self, status: Option<koru_dictation::Status>) -> bool {
        self.set_dictation_status(status)
    }

    fn dictation_hit(&self, x: f32, y: f32) -> bool {
        self.dictation_pressed(x, y)
    }

    fn dictation_cancel_hit(&self, x: f32, y: f32) -> bool {
        self.chat_dictation_press(x, y) == Some(koru_ai_ui::DictationPress::Cancel)
    }

    fn dictation_records(&self) -> bool {
        self.chat_dictation().is_some()
    }

    fn dictation_refused(&mut self, refusal: koru_dictation::Refusal) -> bool {
        // **The settings section is told as well as the toast.** A refusal that
        // says there is no worker is the one thing that page cannot ask for
        // itself — asking means starting one — so the answer arrives here or
        // not at all.
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.iter_tabs_mut() {
                if let TabView::Welcome(w) = &mut tab.view {
                    changed |= w.dictation_refused(refusal.clone());
                }
            }
        }
        MainView::report_dictation_refusal(self, refusal) || changed
    }

    /// A chat's microphone panel shows an input level (D103).
    fn voice_meter_wanted(&self) -> bool {
        self.chat_meter_wanted()
    }

    fn voice_meter_level(&mut self, level: u8) -> bool {
        self.push_chat_meter_level(level)
    }

    /// A model was installed or deleted (or live microphones changed), so every
    /// Settings and Welcome tab in this window takes another reading.
    fn voice_models_changed(&mut self) -> bool {
        // The devices the worker listed moved too: a chat's open
        // microphone panel shows them (D103).
        let mut changed = self.push_chat_microphones();
        changed |= self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Welcome(w) => w.voice_models_changed(),
            TabView::Settings(s) => View::voice_models_changed(s),
            _ => false,
        });
        changed
    }

    /// The workspace under this container was **replaced**.
    ///
    /// Every tab names a `NodeId` in the document that has just closed, and a
    /// `NodeId` is only meaningful inside the document that minted it — so they
    /// all go, and the window is left on a welcome tab.
    ///
    /// Required rather than defaulted (see [`View::reseat`]): forgetting it
    /// would leave every tab subscribed to a document nobody holds, rendering
    /// once and then going quiet with nothing to show for it.
    fn reseat(&mut self, _ws: &WorkspaceDoc) {
        self.review_document_deletions = false;
        self.explore.set_pending_document_deletions(0);
        // **The strip is left alone** (the user, 2026-11-10: "don't close
        // chats when I switch workspaces, leave them open"). This used to
        // reset the main strip to one Welcome tab, so a live workspace switch
        // — the one caller with no `restore` after it — closed every unpinned
        // tab: chats, sessions, documents. The shell keeps their rooms open
        // across the switch for exactly this ("a tab is what keeps a room
        // alive"), and `on_workspace_switched` reseats each tab against its
        // own document. The Profile switch and the empty workspace call
        // `restore` next, which rebuilds the whole pane tree from the saved
        // session, so they never needed the reset either.
        // **Recents survive a workspace switch.** They are store document ids,
        // so a list wiped here would throw away every document opened in the
        // workspace just left; unresolved ids are dropped on display instead.
        // History is window navigation, not workspace-owned session state. Its
        // spots carry their workspace route and survive this reseat so Back can
        // return from a cross-workspace pill or switcher jump.
        self.explore_stale = true;
        self.explore.close_popover();
        let _ = self.reminders.cancel_creation();
        self.reminder_shell.reset_profile();
        self.reminder_creation.reset_profile();
        self.menu = None;
        self.new_document = None;
        self.snapshot_prompt = None;
        self.error = None;
        self.workspace_rename = None;
        self.workspace_icon = None;
        self.link_device = None;
        self.sidebar_drag = None;
        self.sidebar_drag_from_bots_rail = false;
        self.mini_app_artifacts.invalidate_scope();
        self.invalidate_mini_app_pin_scope();
        self.pane_context = None;
        self.relayout();
    }

    // ---- the three that mutate the document
    //
    // **Thin wrappers over inherent methods of the same name**, the shape `Leaf`
    // uses. The bodies have ten early `return`s between them — a menu choice
    // returns the moment it runs an action, a tree key returns the moment it is
    // applied — so a drain written at their tails is a drain most gestures never
    // reach. That is not a hypothetical: it is how *every* route to the Trash
    // except the chord silently did nothing. Draining here instead makes "the
    // request is always served" a property of the shape rather than of
    // remembering.

    fn key(
        &mut self,
        ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if self.file_preview.is_some() {
            return self.file_preview_key(key);
        }
        if let Some(support) = self.support.as_mut()
            && support.key(key)
        {
            return true;
        }
        // **The surfaces the wrapper claims**, taken from the same table
        // the inherent `key` walks below — see `mainview::routing`. They are
        // here rather than in the container's own chain because they float
        // over the whole window: the inherent method is what the container's
        // tests drive, and it has never seen either.
        match self.blockers() {
            Blockers::Prompt(PromptKind::FontPicker) => {
                return self.font_picker_key(key, text, mods);
            }
            Blockers::Prompt(PromptKind::MoveTo) => {
                return self.move_to_key(key, text, mods);
            }
            Blockers::Prompt(PromptKind::Search) => {
                if let Some(search) = self.search.as_mut() {
                    let handled = View::key(search, ws, key, text, mods);
                    self.service_search_outputs();
                    return handled;
                }
            }
            _ => {}
        }
        let handled = MainView::key(self, ws, key, text, mods);
        let before = ws.version();
        let acted = self.drain_trash_all(ws);
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
        if handled || acted {}
        handled || acted
    }

    fn mouse_down(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        if self.file_preview.is_some() {
            return self.file_preview_press(x, y);
        }
        // The recorder sees every press, with its position — a no-op unless a
        // capture is live. A press that reaches the document's content is
        // reclassified a node click at the leaf dispatch below.
        self.observe_recording_click(x, y);
        if !self.focused_view_rect().contains(x, y) {
            self.dismiss_settings_menus();
        }
        if self.font_picker.is_some() {
            return self.font_picker_mouse_down(x, y);
        }
        if self.move_to.is_some() {
            return self.move_to_mouse_down(x, y);
        }
        // The support window: the dialog owns every press while it is up;
        // otherwise the chat area is the support view's and the caption stays
        // the container's (buttons, drag).
        if let Some(fab) = self.fab.as_mut() {
            let handled = fab.mouse_down(x, y);
            self.gather_support_intents();
            return handled;
        }
        let in_content = self.in_support_content(x, y);
        if self.support_only
            && let Some(support) = self.support.as_mut()
            && (support.dialog_open() || in_content)
        {
            let viewport = self.viewport;
            let handled = support.mouse_down(&mut self.engine, viewport, x, y);
            self.gather_support_intents();
            return handled;
        }
        if self.search.is_some() {
            let bounds = self.search_bounds();
            if !self.search_only && !bounds.contains(x, y) {
                self.search = None;
                return true;
            }
            let (x, y) = self.search_point(x, y);
            let handled = View::mouse_down(self.search.as_mut().unwrap(), ws, x, y, ctrl);
            self.service_search_outputs();
            return handled;
        }
        let handled = MainView::mouse_down(self, ws, x, y, ctrl);
        let attachment_opened = self.open_pending_ai_attachment();
        let before = ws.version();
        let acted = self.drain_trash_all(ws);
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
        if handled || acted {}
        handled || acted || attachment_opened
    }

    fn mouse_up(&mut self, ws: &mut WorkspaceDoc) -> bool {
        if self.file_preview.is_some() {
            return true;
        }
        if self.font_picker.is_some() {
            self.font_picker_mouse_up();
            return true;
        }
        if let Some(fab) = self.fab.as_mut() {
            let changed = fab.mouse_up();
            self.gather_support_intents();
            return changed;
        }
        if let Some(search) = self.search.as_mut() {
            return View::mouse_up(search, ws);
        }
        let handled = MainView::mouse_up(self, ws);
        let before = ws.version();
        let acted = self.drain_trash_all(ws);
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
        if handled || acted {}
        handled || acted
    }

    fn context_menu(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32) -> bool {
        // A context press replaces the existing group menu; two menus must
        // never compete for painting, native publication or keyboard input.
        self.mini_app_pins.menu = None;
        if self.file_preview.is_some() {
            return true;
        }
        if let Some(fab) = self.fab.as_mut() {
            return fab.context_menu();
        }
        self.pointer = (x, y);
        // A lifted media viewer owns the right-click as it owns every press:
        // on the picture it opens the viewer's copy-and-save menu, and
        // nothing under its scrim answers.
        self.sync_viewer_lift();
        match self.lifted_viewer() {
            Some(LiftedViewer::FileImage) => {
                if let Some(viewer) = self.file_images.viewer.as_mut() {
                    viewer.context_menu(&mut self.engine, x, y);
                }
                return true;
            }
            Some(LiftedViewer::AiPane) => {
                self.ai_chat.viewer_context_menu(x, y);
                return true;
            }
            Some(LiftedViewer::AiTab(pane)) => {
                if let Some(chat) = self.tabs_mut().active_view().chat_view_mut() {
                    chat.viewer_context_menu(x - pane.x, y - pane.y);
                }
                return true;
            }
            Some(LiftedViewer::Document(pane)) => {
                if let TabView::Leaf(leaf) = self.tabs_mut().active_view() {
                    leaf.viewer_context_menu(x - pane.x, y - pane.y);
                }
                return true;
            }
            None => {}
        }
        // A right press dismisses the place chooser the way any press outside
        // it does, and goes no further: a menu must not open beside it.
        if self.dismiss_place_chooser() | self.dismiss_launcher() {
            return true;
        }
        if self.error.is_some()
            || self.import_dialog.is_some()
            || self.confirm.is_some()
            || self.file_paste.is_some()
            || self.workspace_controller.borrow().is_confirming()
            || self.new_document.is_some()
            || self.snapshot_prompt.is_some()
            || self.link_device.is_some()
            || self.workspace_icon.is_some()
            || self.updates_modal
            || self.recording_modal.is_some()
            || self.new_bot_open()
        {
            return true;
        }
        // The empty Bots view covers the tab in front: no menu of a tab
        // nobody can see.
        if self.bots_empty_covers(x, y) {
            return true;
        }
        // **A right-click on a running session in the + menu's *Active* list**
        // is that session's own menu — Terminate among its rows, behind the
        // same confirmation the Agents navigator asks.
        if let Some(session) = self.running_session_under(x, y) {
            self.submenu = None;
            self.nested = None;
            return self.open_session_menu(session, (x, y));
        }
        // A context press outside the reminder editor dismisses it, then keeps
        // travelling so the object under the pointer can open its own menu.
        // Ordinary pointer dismissal consumes the press; doing that here was
        // why a reminder pill opened the document formatting menu only after a
        // second right-click.
        if self.reminder_creation.is_open() {
            if self.reminder_creation.contains(x, y) {
                return true;
            }
            if self.reminders.creation_owner().is_some() {
                if !self.reminders.cancel_creation() {
                    return true;
                }
            } else {
                self.reminders.close_management();
            }
            self.reminder_creation.close_context();
        }
        let bell = self.reminder_bell_rect();
        if self
            .reminder_shell
            .context_press(self.viewport, bell, x, y, Instant::now())
        {
            return true;
        }
        // **The popover first, before the hit is resolved** — the same guard
        // `mouse_down` and `mouse_move` carry, and for the same reason: a
        // switcher row that overhangs the content is answered `Hit::Content` by
        // `regions::hit`. Without this, a right-click on a workspace row fell
        // into the arm below and did nothing at all, not even close the popover.
        if self.popover_hit(x, y) {
            self.refresh_explore(ws, true);
            // A workspace row's menu — the same one its Manage row's `•••`
            // opens — at the pointer, over the page (the review's note). Any
            // other press on the switcher is swallowed rather than falling
            // through to the view underneath.
            let area = self.explore_popover_area();
            let out = self.explore.popover_context_menu(area, self.viewport, x, y);
            self.apply(ws, out);
            return true;
        }
        if self.ai_visible() && self.ai_rect().contains(x, y) {
            self.ai_focused = true;
            self.menu = None;
            self.submenu = None;
            self.nested = None;
            let handled = self.ai_chat.context_menu(x, y);
            let microphones = self.serve_chat_microphones();
            return handled || microphones;
        }
        self.sync_bot_context();
        if self.bot_context_current()
            && (self.bot_context.floating || self.bot_context.area.contains(x, y))
        {
            // A Routine's row has its own menu (2026-11-26): Run now, its
            // Instructions, Delete. Anywhere else in the panel, none.
            if let Some(schedule) = self.routine_row_at(x, y) {
                self.menu = None;
                self.submenu = None;
                self.nested = None;
                return self.open_subject_menu_hung(
                    MenuSubject::Routine { schedule },
                    vec![
                        MenuAction::RoutineRunNow,
                        MenuAction::RoutineInstructions,
                        MenuAction::Divider,
                        MenuAction::RoutineDelete,
                    ],
                    (x, y),
                    MenuAnchor::Cursor,
                );
            }
            return true;
        }
        let hit = self.hit_at(x, y);
        match hit {
            // A right-click on a tab (its close box is part of it) opens a menu
            // for that tab. It does **not** select the tab: the menu acts on the
            // tab under the cursor regardless of which is active.
            Hit::Tab(i) | Hit::TabClose(i) => {
                self.focus_pane_at(x, y);
                let tab = self.tabs().get(i);
                let document = tab.is_some_and(|tab| tab.document.is_some());
                let pinnable = tab.is_some_and(koru_app_shell::TabElement::pinnable);
                let pinned = tab.is_some_and(|tab| tab.is_pinned());
                let show_title = tab.is_some_and(|tab| tab.show_title);
                let mcp = self
                    .agent_mcp_target(i)
                    .map(|_| self.agent_mcp_registered(i));
                let session_profile = self.session_profile_of_tab(i);
                let terminal_look = session_profile.is_some();
                if terminal_look {
                    // The font picker lists every installed family; scanning
                    // them takes a moment, so it starts as the menu opens.
                    koru_draw::installed_fonts::warm();
                }
                context_menu::set_session_terminate_refusal(
                    self.session_of_tab(i)
                        .and_then(|session| self.session_terminate_refusal(session)),
                );
                if let Some(profile) = &session_profile {
                    context_menu::set_terminal_look_snapshot(crate::terminal_prefs::agent_look(
                        profile,
                    ));
                }
                let mut m = ContextMenu::for_tab(
                    &mut self.engine,
                    i,
                    document,
                    pinnable,
                    pinned,
                    show_title,
                    mcp,
                    terminal_look,
                    (x, y),
                );
                // Open with the first item already highlighted, the way a native
                // menu does, so the keyboard can drive it from the first press.
                let enabled = self.enabled_items(&m);
                m.step(&enabled, 1);
                self.menu = Some(m);
                true
            }
            // A library row's menu — the same one its `…` opens, anchored at
            // the cursor rather than under a button.
            Hit::Sidebar => {
                self.refresh_explore(ws, true);
                let out = self.explore.context_menu(self.explore_area(), x, y);
                self.apply(ws, out)
            }
            Hit::Content => {
                self.menu = None;
                self.submenu = None;
                self.nested = None;
                self.focus_pane_at(x, y);
                let (lx, ly) = self.to_leaf(x, y);
                // The manager's rows are workspace rows too. Resolve the
                // subject there, then open the container-owned menu used by the
                // switcher so the actions and enablement cannot drift apart.
                let manager_target = match &mut self.tabs_mut().active_mut().view {
                    // A Profile page's workspace row; anywhere else on the
                    // page falls through to the tab.
                    TabView::Settings(view) if view.manage_visible() => {
                        view.manage.workspace_menu_target_at(lx, ly).map(Some)
                    }
                    _ => None,
                };
                if let Some(target) = manager_target {
                    return target.is_some_and(|id| self.open_workspace_menu(id, (x, y), false));
                }
                let (view, doc) = self.tabs_mut().active_mut().doc(ws);
                let handled = match view {
                    TabView::Welcome(_) => false,
                    // Settings opens no context menu: every row is one press.
                    TabView::Settings(_) | TabView::Feedback(_) | TabView::Home(_) => false,
                    TabView::Diff(_) => false,
                    // The AI surface draws and handles its own popovers.
                    TabView::AiChat(chat) => chat.context_menu(lx, ly),
                    // A Bot tab's conversation row asks for the row menu its
                    // ⋯ opens (Rename, Move to Trash), drained just below; a
                    // right-click on its conversation opens the chat's own
                    // composer or selection popover.
                    TabView::Bot(bot) => bot.context_menu(lx, ly),
                    TabView::Socials(_) => false,
                    // A session grid opens no context menu in W4.1.
                    TabView::Session(_) => false,
                    // Every verb a run has is a control on its own surface,
                    // with the sentence saying what it would do beside it, and
                    // a result tab reads a version it cannot change.
                    TabView::Run(_)
                    | TabView::Result(_)
                    | TabView::RoutineNote(_)
                    | TabView::Ocr(_) => false,
                    // The canvas's own menu (Add card, Insert image…) is the
                    // surface's; the placeholder offers none.
                    TabView::Canvas(c) => View::context_menu(c, doc, lx, ly),
                    TabView::Trash(t) => View::context_menu(t, doc, lx, ly),
                    TabView::Tasks(t) => View::context_menu(t, doc, lx, ly),
                    TabView::MiniApp(app) => View::context_menu(app.as_mut(), doc, lx, ly),
                    TabView::Reminders(r) => View::context_menu(r, doc, lx, ly),
                    TabView::Leaf(l) => View::context_menu(l, doc, lx, ly),
                };
                // **A right-click is a tail too.** The Tasks and Trash tabs
                // answer a context menu by *asking* for one — the row is theirs,
                // the menu is the container's — and that ask sits in the view
                // until somebody drains it. `mouse_down`, `mouse_up` and `key`
                // all end in this call and this one did not, so a right-click on
                // a task row set the request and drew nothing; the menu appeared
                // on whatever key or click came next. Same call, same place as
                // the other three, for the reason `drain_trash_all` exists.
                //
                // **A run pill asks the same way** (ADR-369): the pill is the
                // document's, the menu is this window's, because what a run
                // produced is not something an editor can name.
                let before = ws.version();
                let acted = self.drain_trash_all(ws);
                if ws.version() != before {
                    self.adopt_siblings(ws);
                }
                handled
                    | acted
                    | self.serve_chat_microphones()
                    | self.drain_bot_lifecycle_asks()
                    | self.drain_run_pill_menu((x, y))
                    | self.drain_schedule_pill_menu((x, y))
            }
            // A right-click anywhere else dismisses a menu that was open, but
            // opens none.
            _ => {
                let was_open = self.menu.is_some();
                self.menu = None;
                self.submenu = None;
                self.nested = None;
                was_open
            }
        }
    }

    /// **The caption's window-menu button opens on hover**, and its menu closes when the
    /// pointer leaves both the button and the panel.
    ///
    /// It wraps the rest of the move rather than living inside it because a
    /// close has to happen *before* the "a menu is up, so track its rows" branch
    /// below — otherwise the menu would follow the pointer out of the window and
    /// never let go — while the redraw it earns has to survive whichever of that
    /// branch's several exits the move ends up taking.
    ///
    /// The pointer entering the panel is not "leaving": the panel hangs directly
    /// under the button, so the walk from one to the other is continuous, which
    /// is what makes a hover menu usable at all.
    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        if self.bot_work_pointer(x, y, false) {
            return true;
        }
        self.pointer = (x, y);
        if self.file_preview.is_some() {
            return true;
        }
        // The quick switch stands over everything: the pointer lights its
        // rows and nothing underneath it.
        if let Some(switch) = self.quick_switch.as_mut() {
            return switch.hover(self.viewport, x, y);
        }
        if let Some(fab) = self.fab.as_mut() {
            let viewport = self.viewport;
            let changed = fab.mouse_move(x, y, viewport);
            self.gather_support_intents();
            return changed;
        }
        let in_content = self.in_support_content(x, y);
        if self.support_only
            && let Some(support) = self.support.as_mut()
            && (support.dialog_open() || in_content)
        {
            let viewport = self.viewport;
            return support.mouse_move(&mut self.engine, viewport, x, y);
        }
        if self.updates_modal {
            self.tooltip.set_hover(None, Instant::now());
            return true;
        }
        // The delegation modal owns the pointer while it stands, for the same
        // reason every other modal here does: chrome under the scrim must not
        // light up or change the cursor.
        if self.delegation_open() {
            self.tooltip.set_hover(None, Instant::now());
            return self.delegation_mouse_move(x, y);
        }
        // The recording modal owns the pointer while it stands, for the same
        // reason: chrome under the scrim must not light up or change the
        // cursor.
        if self.recording_modal.is_some() {
            self.tooltip.set_hover(None, Instant::now());
            return self.recording_mouse_move(x, y);
        }
        // The New bot dialog, the same.
        if self.new_bot_open() {
            self.tooltip.set_hover(None, Instant::now());
            return self.new_bot_mouse_move(x, y);
        }
        // A document's lifted diagram viewer owns the pointer over the whole
        // window, for the same reason: a drag of the drawing must follow
        // the pointer past the pane, and chrome under its scrim stays quiet.
        match self.lifted_viewer() {
            Some(LiftedViewer::Document(pane)) => {
                self.tooltip.set_hover(None, Instant::now());
                let (lx, ly) = (x - pane.x, y - pane.y);
                if let TabView::Leaf(leaf) = self.tabs_mut().active_view() {
                    return Leaf::mouse_move(leaf, lx, ly);
                }
            }
            Some(LiftedViewer::AiPane) => {
                self.tooltip.set_hover(None, Instant::now());
                return self.ai_chat.mouse_move(x, y);
            }
            Some(LiftedViewer::FileImage) => {
                self.tooltip.set_hover(None, Instant::now());
                return self.file_images.viewer.as_mut().unwrap().mouse_move(x, y);
            }
            Some(LiftedViewer::AiTab(pane)) => {
                self.tooltip.set_hover(None, Instant::now());
                if let Some(chat) = self.tabs_mut().active_view().chat_view_mut() {
                    return View::mouse_move(chat, x - pane.x, y - pane.y);
                }
            }
            None => {}
        }
        // Modal: own the pointer so chrome under the scrim does not light up or
        // change the cursor (I-beam, sidebar ColResize).
        if self.font_picker.is_some() {
            self.tooltip.set_hover(None, Instant::now());
            self.font_picker_mouse_move(y);
            return true;
        }
        if self.move_to.is_some() {
            self.tooltip.set_hover(None, Instant::now());
            return true;
        }
        if self.search.is_some() {
            let bounds = self.search_bounds();
            let point = if self.search_only || bounds.contains(x, y) {
                self.search_point(x, y)
            } else {
                (-1.0, -1.0)
            };
            return View::mouse_move(self.search.as_mut().unwrap(), point.0, point.1);
        }
        // **Before the "a menu is up, track its rows" branch below**, or the
        // window menu would follow the pointer out of the caption and never let
        // go.
        let tracked = self.track_window_menu_hover(x, y);
        if tracked && self.hover == Some(Hit::Window(CaptionAction::WindowMenu)) {
            // The pointer is standing on the button. Nothing underneath needs a
            // hover update, and the branch below would only clear the row
            // highlight the menu has already replaced.
            self.pointer = (x, y);
            self.tooltip.set_hover(None, Instant::now());
            return true;
        }
        // Otherwise fall through, so a row or the leaf under it still gets its
        // hover — but keep the frame the tracker earned, whichever of the
        // several exits below this move ends up taking.
        if tracked {
            self.mouse_move_rest(x, y);
            return true;
        }
        self.mouse_move_rest(x, y)
    }

    fn mouse_double_click(&mut self, ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        if self.bot_work_owns_input() {
            return true;
        }
        if self.file_preview.is_some() {
            return true;
        }
        match self.lifted_viewer() {
            Some(LiftedViewer::AiPane) => return self.ai_chat.mouse_double_click(x, y),
            Some(LiftedViewer::FileImage) => {
                return self.file_image_input(|viewer| viewer.double_click(x, y));
            }
            Some(LiftedViewer::AiTab(pane)) => {
                if let Some(chat) = self.tabs_mut().active_view().chat_view_mut() {
                    return View::mouse_double_click(chat, ws, x - pane.x, y - pane.y);
                }
            }
            _ => {}
        }
        if self.updates_modal {
            return true;
        }
        if self.recording_modal.is_some() || self.new_bot_open() {
            return true;
        }
        if self.bots_empty_covers(x, y) {
            return true;
        }
        if self.font_picker.is_some() {
            return true;
        }
        if self.move_to.is_some() {
            let bounds = self.move_to_bounds();
            if !bounds.contains(x, y) {
                return true;
            }
            let Some(surface) = self.move_to.as_mut() else {
                return true;
            };
            let action = surface.mouse_double_click(&mut self.engine, x - bounds.x, y - bounds.y);
            return self.apply_move_to_action(action);
        }
        if self.search.is_some() {
            let bounds = self.search_bounds();
            if !self.search_only && !bounds.contains(x, y) {
                return true;
            }
            let (x, y) = self.search_point(x, y);
            return View::mouse_double_click(self.search.as_mut().unwrap(), ws, x, y);
        }
        if self.link_device.is_some() {
            return true;
        }
        if self.error.is_some()
            || self.import_dialog.is_some()
            || self.workspace_icon.is_some()
            || self.update_newer_modal_open()
        {
            return true;
        }
        let bell = self.reminder_bell_rect();
        if bell.contains(x, y)
            || self
                .reminder_shell
                .blocks_pointer(self.viewport, bell, x, y)
        {
            return true;
        }
        if self.workspace_rename.is_some() {
            // A row that is no longer there — the popover closed underneath —
            // reads as "outside", which commits, the same as clicking away.
            let row = self
                .workspace_rename_row()
                .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
            if let Some(f) = self.workspace_rename.as_mut() {
                f.double_click(&mut self.engine, row, x, y);
            }
            return true;
        }
        if let Some(dialog) = self.new_document.as_mut() {
            dialog.double_click(&mut self.engine, self.viewport, x, y);
            return true;
        }
        if let Some(dialog) = self.snapshot_prompt.as_mut() {
            dialog.double_click(&mut self.engine, self.viewport, x, y);
            return true;
        }
        if self.ai_visible() && self.ai_rect().contains(x, y) {
            self.ai_focused = true;
            return self.ai_chat.mouse_double_click(x, y);
        }
        let hit = self.hit_at(x, y);
        if hit == Hit::Sidebar {
            // Reached only by a press that landed in the column, so it is on
            // screen and its rows have to be current before they are hit-tested.
            self.refresh_explore(ws, true);
            // A row that holds rows opens or shuts on a double-click.
            if self
                .explore
                .toggle_fold_at(self.explore_area(), self.viewport, x, y)
            {
                self.explore_stale = true;
                return true;
            }
            let out = self
                .explore
                .mouse_double_click(self.explore_area(), self.viewport, x, y);
            let dismiss = self.explore_preview && outcome_picks_from_preview(&out);
            let applied = self.apply(ws, out);
            if dismiss {
                self.dismiss_explore_preview(true);
            }
            return applied || dismiss;
        }
        if hit != Hit::Content {
            return false;
        }
        self.focus_pane_at(x, y);
        let (lx, ly) = self.to_leaf(x, y);
        let (view, doc) = self.tabs_mut().active_mut().doc_ref(ws);
        let handled = match view {
            TabView::Welcome(w) => w.mouse_double_click(doc, lx, ly),
            TabView::Trash(t) => View::mouse_double_click(t, doc, lx, ly),
            TabView::Tasks(t) => View::mouse_double_click(t, doc, lx, ly),
            TabView::MiniApp(app) => View::mouse_double_click(app.as_mut(), doc, lx, ly),
            TabView::Reminders(r) => View::mouse_double_click(r, doc, lx, ly),
            TabView::Settings(s) => View::mouse_double_click(s, doc, lx, ly),
            TabView::Home(h) => View::mouse_double_click(h, doc, lx, ly),
            TabView::Feedback(f) => View::mouse_double_click(f, doc, lx, ly),
            TabView::Diff(d) => View::mouse_double_click(d, doc, lx, ly),
            TabView::AiChat(a) => View::mouse_double_click(a, doc, lx, ly),
            TabView::Bot(b) => View::mouse_double_click(b, doc, lx, ly),
            TabView::Socials(a) => View::mouse_double_click(a, doc, lx, ly),
            TabView::Session(s) => View::mouse_double_click(s, doc, lx, ly),
            TabView::Run(r) => View::mouse_double_click(r, doc, lx, ly),
            TabView::Result(r) => View::mouse_double_click(r, doc, lx, ly),
            TabView::RoutineNote(n) => View::mouse_double_click(n.as_mut(), doc, lx, ly),
            TabView::Ocr(r) => View::mouse_double_click(r, doc, lx, ly),
            TabView::Canvas(c) => View::mouse_double_click(c, doc, lx, ly),
            TabView::Leaf(l) => Leaf::mouse_double_click(l, doc, lx, ly),
        };
        // A Profile page's double-clicked workspace opens through the window.
        handled | self.drain_manage_requests()
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        if self.bot_work_owns_input() {
            if let Some(surface) = self.bot_work_surface_mut() {
                surface.bot_work_scroll(delta);
            }
            return;
        }
        if let Some(preview) = self.file_preview.as_mut() {
            preview.scroll_by(delta, self.viewport);
            return;
        }
        if self.updates_modal || self.support_only || self.fab_only {
            return;
        }
        // Nothing in the setup modal scrolls; the wheel goes no further.
        if self.recording_modal.is_some() {
            return;
        }
        // The New bot dialog's body scrolls when the window is short for
        // it; the wheel goes no further either way.
        if self.new_bot_open() {
            self.new_bot_scroll(-Self::wheel_lines(delta) * 32.0);
            return;
        }
        // Nothing in the empty Bots view scrolls, and the tab it covers
        // must not scroll unseen.
        if self.bots_empty_covers(self.pointer.0, self.pointer.1) {
            return;
        }
        if self.delegation_scroll(-Self::wheel_lines(delta) * 32.0) {
            return;
        }
        // The quick switch stands over everything, and the wheel is its
        // list's: a row a notch.
        if let Some(switch) = self.quick_switch.as_mut() {
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y.round() as i32,
                MouseScrollDelta::PixelDelta(p) => (-p.y / 38.0).round() as i32,
            };
            switch.scroll_rows(rows);
            return;
        }
        if self.reminder_creation.is_open() {
            let management = self.reminders.management.clone();
            self.reminder_creation.scroll_by(
                self.viewport,
                management.as_ref(),
                Self::wheel_lines(delta),
            );
            return;
        }
        if self.reminder_shell.overlay_live() {
            let dy = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 32.0,
                MouseScrollDelta::PixelDelta(p) => -p.y as f32,
            };
            self.reminder_shell.scroll_by(self.viewport, dy);
            return;
        }
        if self.font_picker.is_some() {
            let dy = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 32.0,
                MouseScrollDelta::PixelDelta(p) => -p.y as f32,
            };
            self.font_picker_scroll(dy);
            return;
        }
        if let Some(surface) = self.move_to.as_mut() {
            let dy = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 32.0,
                MouseScrollDelta::PixelDelta(p) => -p.y as f32,
            };
            surface.scroll_by(dy);
            return;
        }
        if self.search.is_some() {
            if self.search_only
                || self
                    .search_bounds()
                    .contains(self.pointer.0, self.pointer.1)
            {
                View::scroll_by(self.search.as_mut().unwrap(), delta);
            }
            return;
        }
        if let Some(dialog) = self.error.as_mut() {
            // The one thing a wheel can mean over a modal error: move the
            // details text inside its well.
            dialog.scroll_by(&mut self.engine, self.viewport, -Self::wheel_lines(delta));
            return;
        }
        if let Some(dialog) = self.workspace_icon.as_mut() {
            dialog.scroll_by(delta);
            return;
        }
        if self.link_device.is_some() {
            return;
        }
        if self.file_paste.is_some()
            || self.confirm.is_some()
            || self.workspace_controller.borrow().is_confirming()
            || self.new_document.is_some()
            || self.snapshot_prompt.is_some()
        {
            return;
        }
        let bell = self.reminder_bell_rect();
        if self
            .reminder_shell
            .blocks_pointer(self.viewport, bell, self.pointer.0, self.pointer.1)
        {
            return;
        }
        if self.update_contains_pointer() || self.agent_cli_contains_pointer() {
            return;
        }
        if let Some(dialog) = self.import_dialog.as_mut() {
            if dialog.preview_contains(self.viewport, self.pointer.0, self.pointer.1) {
                dialog.scroll_by(delta, self.viewport);
            }
            return;
        }
        if let Some(viewer) = self.file_images.viewer.as_mut() {
            viewer.pan_wheel(
                delta,
                koru_ui::media_viewer::WheelAxis::from_mods(self.mods),
            );
            return;
        }
        // The wheel arrives without coordinates, so it goes wherever the pointer
        // was last seen. This is the only container state the shell already has
        // and does not pass on.
        let (px, py) = self.pointer;
        if self.popover_hit(px, py) {
            let dy = Self::wheel_lines(delta);
            self.explore
                .scroll_popover(self.explore_popover_area(), self.viewport, dy);
            return;
        }
        self.sync_bot_context();
        if self.bot_context_current() && self.bot_context.area.contains(px, py) {
            self.bot_context
                .scroll_by(-Self::wheel_lines(delta) * theme::NAV_ROW_H);
            return;
        }
        if self.bot_context_current() && self.bot_context.floating {
            return;
        }
        if (self.regions.sidebar.w > 0.0 && self.regions.sidebar.contains(px, py))
            || (self.explore_preview && self.explore_preview_rect().contains(px, py))
        {
            let dy = Self::wheel_lines(delta);
            self.explore.scroll_by(self.explore_area(), dy);
            return;
        }
        if self.ai_visible() && self.ai_rect().contains(px, py) {
            self.ai_chat.scroll_by(delta);
            return;
        }
        if self.context.is_open()
            && self.snapshot_target_agrees()
            && self.regions.context.contains(px, py)
        {
            let dy = Self::wheel_lines(delta);
            self.context_view.scroll_by(self.regions.context, dy);
            return;
        }
        // Over the caption strip, vertical wheel scrolls tabs horizontally —
        // the browser convention. Shift+wheel / trackpad x also count.
        if self.regions.caption.contains(px, py) {
            self.ensure_tab_widths();
            let dx = match delta {
                MouseScrollDelta::LineDelta(x, y) => {
                    if x.abs() > y.abs() {
                        x * theme::NAV_ROW_H
                    } else {
                        y * theme::NAV_ROW_H
                    }
                }
                MouseScrollDelta::PixelDelta(p) => {
                    if p.x.abs() > p.y.abs() {
                        p.x as f32
                    } else {
                        p.y as f32
                    }
                }
            };
            // Positive wheel-up → scroll content left (reveal leftward tabs).
            self.set_tab_scroll(tabs::clamp_scroll(
                self.strip(),
                &self.tab_widths(),
                self.tab_scroll() - dx,
            ));
            return;
        }
        // The viewer takes the wheel wherever the pointer is: the window is
        // its while it is up, and neither the pane beside it nor the sidebar
        // scrolls under it.
        match self.lifted_viewer() {
            Some(LiftedViewer::Document(_)) => {
                if let TabView::Leaf(leaf) = self.tabs_mut().active_view() {
                    Leaf::scroll_by(leaf, delta);
                }
                return;
            }
            Some(LiftedViewer::AiPane) => {
                self.ai_chat.scroll_by(delta);
                return;
            }
            Some(LiftedViewer::FileImage) => {
                self.file_images.viewer.as_mut().unwrap().pan_wheel(
                    delta,
                    koru_ui::media_viewer::WheelAxis::from_mods(self.mods),
                );
                return;
            }
            Some(LiftedViewer::AiTab(_)) => {
                if let Some(chat) = self.tabs_mut().active_view().chat_view_mut() {
                    View::scroll_by(chat, delta);
                }
                return;
            }
            None => {}
        }
        if !self.content().contains(px, py) {
            return;
        }
        // The pane under the pointer, not the focused one: a split must not
        // keep scrolling the pane last clicked. See `wheel_pane` for why this
        // does not move focus with it.
        let path = self.wheel_pane(px, py);
        let local = self.pane_local(&path, px, py);
        let Some(group) = self.panes.group_mut(&path) else {
            return;
        };
        match group.active_view() {
            TabView::Welcome(w) => w.scroll_by(delta),
            TabView::Trash(t) => View::scroll_by(t, delta),
            TabView::Tasks(t) => View::scroll_by(t, delta),
            TabView::MiniApp(app) => View::scroll_by(app.as_mut(), delta),
            TabView::Reminders(r) => View::scroll_by(r, delta),
            TabView::Settings(s) => View::scroll_by(s, delta),
            TabView::Home(h) => View::scroll_by(h, delta),
            TabView::Feedback(f) => View::scroll_by(f, delta),
            TabView::Diff(d) => View::scroll_by(d, delta),
            TabView::AiChat(a) => View::scroll_by(a, delta),
            TabView::Bot(b) => View::scroll_by(b, delta),
            TabView::Socials(a) => View::scroll_by(a, delta),
            TabView::Session(s) => View::scroll_by(s, delta),
            TabView::Run(r) => View::scroll_by(r, delta),
            TabView::Result(r) => View::scroll_by(r, delta),
            TabView::RoutineNote(n) => View::scroll_by(n.as_mut(), delta),
            TabView::Ocr(r) => View::scroll_by(r, delta),
            TabView::Canvas(c) => c.wheel(delta, local.0, local.1),
            TabView::Leaf(l) => Leaf::scroll_by(l, delta),
        }
    }

    fn zoom_wheel(&mut self, delta: MouseScrollDelta, x: f32, y: f32) -> bool {
        if self.bot_work_owns_input() {
            return true;
        }
        if let Some(claimed) = self.lifted_viewer_zoom(ViewerZoom::Wheel(delta, x, y)) {
            return claimed;
        }
        self.canvas_zoom_wheel(delta, x, y)
    }

    fn zoom_key(&mut self, intent: ZoomIntent) -> bool {
        if self.bot_work_owns_input() {
            return true;
        }
        if let Some(claimed) = self.lifted_viewer_zoom(ViewerZoom::Key(intent)) {
            return claimed;
        }
        self.canvas_zoom_key(intent)
    }

    fn key_up(&mut self, ws: &mut WorkspaceDoc, key: &Key) -> bool {
        if self.bot_work_owns_input() {
            return true;
        }
        let before = ws.version();
        let handled = self.canvas_key_up(ws, key);
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
        handled
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        let rail_focus = self.focused_rail_identity();
        if self.viewport != (w, h) {
            self.explore.cancel_rail_drag(self.rail_area());
        }
        self.viewport = (w, h);
        let bounds = self.search_bounds();
        if let Some(search) = self.search.as_mut() {
            View::set_viewport(search, bounds.w, bounds.h);
        }
        // Only the tab being looked at lays out; see `relayout`.
        self.relayout();
        self.retain_rail_focus(rail_focus);
        let bell = self.reminder_bell_rect();
        self.reminder_shell.maintain_geometry(self.viewport, bell);
        self.sync_bot_context();
    }

    fn set_maximized(&mut self, maximized: bool) {
        self.maximized = maximized;
    }

    fn set_pinned(&mut self, pinned: bool) {
        self.pinned = pinned;
        if let Some(menu) = self
            .menu
            .as_mut()
            .filter(|menu| menu.subject == MenuSubject::Window)
        {
            for action in menu.items_mut() {
                if matches!(
                    action,
                    MenuAction::WindowAlwaysOnTop | MenuAction::WindowUnpinTop
                ) {
                    *action = if pinned {
                        MenuAction::WindowUnpinTop
                    } else {
                        MenuAction::WindowAlwaysOnTop
                    };
                }
            }
        }
    }

    fn set_mods(&mut self, mods: ModifiersState) {
        // Ctrl+Tab is hold-to-cycle, release-to-switch: when Control lifts
        // while the list stands, go to the highlighted tab and put it away.
        let control_lifted = self.mods.control_key() && !mods.control_key();
        self.mods = mods;
        if control_lifted && self.quick_switch.is_some() {
            self.finish_quick_switch();
        }
        self.ai_chat.set_mods(mods);
        match self.active_view() {
            TabView::Trash(t) => View::set_mods(t, mods),
            TabView::Tasks(t) => View::set_mods(t, mods),
            TabView::MiniApp(app) => View::set_mods(app.as_mut(), mods),
            TabView::Home(h) => View::set_mods(h, mods),
            TabView::Reminders(r) => View::set_mods(r, mods),
            TabView::Leaf(l) => View::set_mods(l, mods),
            TabView::Canvas(c) => View::set_mods(c, mods),
            TabView::AiChat(a) => View::set_mods(a, mods),
            TabView::Bot(b) => View::set_mods(b, mods),
            _ => {}
        }
    }

    fn cursor_icon(&self) -> CursorIcon {
        if self.bot_work_owns_input() {
            return CursorIcon::Default;
        }
        if self.file_preview.is_some() {
            return CursorIcon::Default;
        }
        // Over the quick switch the pointer is the plain arrow, whatever is
        // underneath: a text caret over a list of rows says the wrong thing.
        if self.quick_switch.is_some() {
            return CursorIcon::Default;
        }
        match self.lifted_viewer() {
            Some(LiftedViewer::AiPane) => return self.ai_chat.cursor_icon(),
            Some(LiftedViewer::FileImage) => {
                return self.file_images.viewer.as_ref().unwrap().cursor();
            }
            Some(LiftedViewer::AiTab(_)) => {
                if let Some(chat) = self.panes.focused().active_tab().view.chat_view() {
                    return View::cursor_icon(chat);
                }
            }
            _ => {}
        }
        if self.updates_modal {
            return CursorIcon::Default;
        }
        if self.in_support_content(self.pointer.0, self.pointer.1)
            && let Some(support) = self.support.as_ref()
        {
            return support.cursor_icon();
        }
        // The delegation modal owns the pointer while it stands — `mouse_move`
        // answers it before `move_to` and `search`, so theirs is stale — and it
        // draws a scrim, so the tab underneath must not be asked. Without this
        // the cursor fell through to the document and the row behind the
        // *Cancel* / *Delegate* pair made the pointer an I-beam.
        if let Some(modal) = &self.delegation {
            return modal.cursor();
        }
        // The recording modal's own table: text over a field, press over a
        // control, and never the document's cursor leaking through the scrim.
        if let Some(modal) = &self.recording_modal {
            return modal.cursor_icon();
        }
        if let Some(cursor) = self.new_bot_cursor() {
            return cursor;
        }
        if self.font_picker.is_some() || self.move_to.is_some() {
            return CursorIcon::Default;
        }
        if let Some(search) = &self.search {
            return if self.search_only
                || self
                    .search_bounds()
                    .contains(self.pointer.0, self.pointer.1)
            {
                View::cursor_icon(search)
            } else {
                CursorIcon::Default
            };
        }
        if let Some(dialog) = &self.error {
            return dialog.cursor();
        }
        if let Some(dialog) = &self.import_dialog {
            return dialog.cursor();
        }
        if let Some(dialog) = self.workspace_controller.borrow().dialog() {
            return dialog.cursor();
        }
        if let Some((dialog, _)) = &self.confirm {
            return dialog.cursor();
        }
        if let Some(offer) = &self.file_paste {
            return offer.dialog.cursor();
        }
        if let Some(icon) = self.agent_cli_cursor() {
            return icon;
        }
        if let Some(icon) = self.update_newer_cursor() {
            return icon;
        }
        if let Some(icon) = self.update_cursor() {
            return icon;
        }
        if self
            .document_ai_button()
            .is_some_and(|button| button.contains(self.pointer.0, self.pointer.1))
        {
            return koru_ui::cursor::PRESS;
        }
        if let Some(dialog) = &self.new_document {
            return dialog.cursor(self.viewport, self.pointer.0, self.pointer.1);
        }
        if let Some(dialog) = &self.snapshot_prompt {
            return dialog.cursor(self.viewport, self.pointer.0, self.pointer.1);
        }
        if let Some(dialog) = &self.link_device {
            return dialog.cursor();
        }
        if let Some(m) = &self.workspace_icon {
            return m.cursor();
        }
        if let Some(icon) = self.place_chooser_cursor() {
            return icon;
        }
        if let Some(icon) = self.launcher_cursor() {
            return icon;
        }
        if let Some(menu) = &self.menu {
            let i = menu.item_at(self.viewport, self.pointer.0, self.pointer.1);
            let enabled = self.enabled_items(menu);
            return match i {
                Some(i) if enabled.get(i) == Some(&true) => koru_ui::cursor::PRESS,
                _ => CursorIcon::Default,
            };
        }
        // The toast sits over the document: the plain arrow across the whole
        // chip — never the I-beam the row underneath would earn.
        if let Some((toast, _)) = &self.toast
            && toast.over_chip()
        {
            return toast.cursor();
        }
        // The *In Trash* band sits over the document, so without this the
        // editor underneath answers and the pointer becomes an I-beam over a
        // strip there is nothing to type in.
        if self.notice_showing && self.notice_rect().contains(self.pointer.0, self.pointer.1) {
            let on_button = self
                .notice_buttons
                .iter()
                .any(|b| b.contains(self.pointer.0, self.pointer.1));
            return if on_button {
                koru_ui::cursor::PRESS
            } else {
                CursorIcon::Default
            };
        }
        if let Some(cursor) = self
            .reminder_creation
            .cursor(self.pointer.0, self.pointer.1)
        {
            return cursor;
        }
        if self.reminder_creation.is_open() {
            return CursorIcon::Default;
        }
        let bell = self.reminder_bell_rect();
        if self
            .reminder_shell
            .blocks_pointer(self.viewport, bell, self.pointer.0, self.pointer.1)
        {
            return if self.reminder_shell.cursor_press(
                self.viewport,
                bell,
                self.pointer.0,
                self.pointer.1,
            ) {
                koru_ui::cursor::PRESS
            } else {
                CursorIcon::Default
            };
        }
        // The workspace switcher can overlap the pane's resize grip. It is a
        // floating surface above the pane, so its row/pin/menu cursor owns that
        // overlap rather than the column edge underneath it.
        if self.popover_hit(self.pointer.0, self.pointer.1) {
            return self.explore.cursor_icon();
        }
        // A library thumb keeps its vertical-resize cursor while captured,
        // including when the pointer has left the sidebar's narrow hit region.
        if self.bot_context_current()
            && self
                .bot_context
                .area
                .contains(self.pointer.0, self.pointer.1)
        {
            return CursorIcon::Default;
        }
        if self.explore.pointer_active() && !self.explore.drag_active() {
            return self.explore.cursor_icon();
        }
        if self.sidebar_drag.is_some()
            || self.sidebar_grip().contains(self.pointer.0, self.pointer.1)
        {
            return CursorIcon::ColResize;
        }
        if self.ai_drag.is_some() || self.ai_grip().contains(self.pointer.0, self.pointer.1) {
            return CursorIcon::ColResize;
        }
        if self.context_drag.is_some()
            || self.context_grip().contains(self.pointer.0, self.pointer.1)
        {
            return CursorIcon::ColResize;
        }
        let divider_axis = match self.divider_drag.as_ref() {
            Some(d) => Some(d.axis),
            // A tab drag owns the pointer wherever it goes; the resize cursor
            // must not surface under it.
            None if self.pane_drag.is_some() || self.group_drag().is_some() => None,
            None => self
                .panes
                .dividers(self.content())
                .into_iter()
                .find(|(_, axis, rect)| {
                    panes::divider_grip(*rect, *axis).contains(self.pointer.0, self.pointer.1)
                })
                .map(|(_, axis, _)| axis),
        };
        if let Some(axis) = divider_axis {
            return match axis {
                panes::SplitAxis::Vertical => CursorIcon::ColResize,
                panes::SplitAxis::Horizontal => CursorIcon::RowResize,
            };
        }
        if self.ai_visible() && self.ai_rect().contains(self.pointer.0, self.pointer.1) {
            return self.ai_chat.cursor_icon();
        }
        // A tree drag in flight is grabbing wherever the pointer is — it
        // follows the pointer out of the column, so the cursor must too.
        if self.explore.drag_armed() {
            return CursorIcon::Grabbing;
        }
        match self.hover {
            // The empty Bots view covers the tab in front: the cursor is
            // its own, never the covered tab's.
            Some(Hit::Content) | None if self.bots_empty_visible() => {
                self.bots_empty_cursor().unwrap_or(CursorIcon::Default)
            }
            Some(Hit::Content) | None => match &self.tabs().active_tab().view {
                TabView::Welcome(w) => w.cursor_icon(),
                TabView::Trash(t) => View::cursor_icon(t),
                TabView::Tasks(t) => View::cursor_icon(t),
                TabView::MiniApp(app) => View::cursor_icon(app.as_ref()),
                TabView::Reminders(r) => View::cursor_icon(r),
                TabView::Settings(s) => View::cursor_icon(s),
                TabView::Home(h) => View::cursor_icon(h),
                TabView::Feedback(f) => View::cursor_icon(f),
                TabView::Diff(d) => View::cursor_icon(d),
                TabView::AiChat(a) => View::cursor_icon(a),
                TabView::Bot(b) => View::cursor_icon(b),
                TabView::Socials(a) => View::cursor_icon(a),
                TabView::Session(s) => View::cursor_icon(s),
                TabView::Run(r) => View::cursor_icon(r),
                TabView::Result(r) => View::cursor_icon(r),
                TabView::RoutineNote(n) => View::cursor_icon(n.as_ref()),
                TabView::Ocr(r) => View::cursor_icon(r),
                TabView::Canvas(c) => View::cursor_icon(c),
                TabView::Leaf(l) => View::cursor_icon(l),
            },
            Some(Hit::Sidebar) => self.explore.cursor_icon(),
            Some(Hit::Context) if self.bot_context_current() => CursorIcon::Default,
            Some(Hit::Context) => self.context_view.cursor_icon(),
            // Over any chrome the pointer is never the I-beam the row scrolled
            // behind it would otherwise earn. Beyond that it does not change:
            // Koru does not use the hand cursor (`docs/features/design/DESIGN.md`), so a tab, a
            // window button and a column toggle all keep the plain arrow and
            // say they are pressable by lighting up under the pointer. The
            // arms are kept apart because they are the register of what is
            // pressable here, not because they answer differently.
            Some(Hit::TabScroll) => CursorIcon::Default,
            Some(Hit::Tab(_))
            | Some(Hit::TabClose(_))
            | Some(Hit::NewTab)
            | Some(Hit::ToggleSidebar)
            | Some(Hit::ToggleContext)
            | Some(Hit::Search)
            | Some(Hit::New)
            | Some(Hit::HostAction)
            | Some(Hit::Window(_)) => koru_ui::cursor::PRESS,
            // The caption is the part with no furniture on it: you drag the
            // window by it rather than pressing it.
            Some(Hit::Caption) => CursorIcon::Default,
        }
    }

    fn adopt(&mut self, ws: &WorkspaceDoc) {
        // Every tab drains its pending changes — a tab that never adopts shows
        // deleted rows the moment you switch to it, and its Loro subscription
        // queues without bound. But only the active one *acts on* them: see
        // `TabView::adopt_cheap`.
        //
        // **Every pane's tabs, not only the focused pane's.** `tabs()` is the
        // focused group, so with a document in one pane and a terminal focused
        // in the next, an edit from the MCP bridge or a peer drained nothing
        // for the document: its tracker filled up unread and the page showed
        // the old rows until the document was switched away from and back.
        let live = self.entity_live();
        let entity_titles = self.entity_titles.clone();
        let entity_trashed = self.entity_trashed.clone();
        let schedule_pills = self.schedule_pill_presentations();
        for (_, group) in self.panes.iter_groups_mut() {
            let active = group.tabs().active();
            for (i, t) in group.tabs_mut().iter_mut().enumerate() {
                // A draft drains its *own* document. Handing it the workspace
                // here would apply the window's changes to a leaf that is not
                // over the window's document at all.
                if t.draft.is_none() {
                    t.view.adopt_cheap(ws);
                }
                // A note built since the last turn is fed what `document_leaf`
                // gives every new leaf: the captions and pills that otherwise
                // arrive only when the library next moves.
                if let TabView::Tasks(tasks) = &mut t.view
                    && let Some(leaf) = tasks.fresh_body_leaf()
                {
                    leaf.set_entity_titles(&entity_titles, &entity_trashed, &live);
                    leaf.set_schedule_pills(&schedule_pills);
                }
                if i != active {
                    t.invalidate_size();
                }
            }
        }
        // ...and each pane's active tab settles what it just noted, then lays
        // out.
        self.catch_up_active(ws);
        if let TabView::Leaf(l) = self.active_view() {
            l.reflow();
        }
        let active_document = self.active_document;
        if self.tabs_mut().retain_live(ws, active_document) {
            // A tab deleted in another window renumbers the strip, so any slide
            // in flight now belongs to the wrong tab.
            self.slides_mut().clear();
            self.size_visible_groups();
        }
        if let Some(entries) = self.entries.clone() {
            let current = self.current_workspace();
            let foreign: std::collections::HashSet<_> = self
                .tabs()
                .iter()
                .filter_map(|t| {
                    let id = t.document?;
                    let home = t.pinned?;
                    (Some(home) != current).then_some(id)
                })
                .collect();
            let live: std::collections::HashSet<_> = entries.iter().map(|e| e.id).collect();
            if self
                .tabs_mut()
                .retain_pinned(|id| live.contains(&id) || foreign.contains(&id))
            {
                self.slides_mut().clear();
                self.size_visible_groups();
            }
        }
        self.refresh_labels(ws);
        // **A search target waiting for its document.** A result in a document
        // this window did not have open asks the shell for that document and
        // leaves the node here; this is the moment the document arrives, so it
        // is the moment to look for it.
        //
        // **It waits rather than being dropped on the first look**, which is
        // the bug this shape exists to prevent: the target used to be `take`n
        // and *then* asked whether it resolved, so the first `adopt` after the
        // request threw it away — and a workspace switch fires several before
        // the document is anywhere near open. The result was a hit in another
        // workspace opening nothing at all, reproducibly. The deadline is what
        // keeps "waits" from meaning "forever".
        if let Some(mut target) = self.deferred_search_target.take() {
            // **Ask again if the first ask could not be made.** `open_node`
            // answers `false` while the manifest has not caught up with a
            // workspace just switched to, and a target waiting for a document
            // nobody requested waits for ever. Asking once *successfully* is
            // what `asked` bounds — not asking once.
            if !target.asked
                && let Some(document) = target.document
            {
                // No history: the pill/search gesture that deferred this already
                // recorded the place the person left.
                target.asked = self.request_store_document(document, false)
                    || self.land_on(ws, document, false, None);
            }
            let expired = target.until.is_some_and(|until| Instant::now() >= until);
            match target.node {
                Some(node) if ws.read(node).is_ok() => {
                    View::open_search_target(
                        self,
                        ws,
                        target.document,
                        Some(node),
                        target.trash_root,
                        target.match_text.as_deref(),
                    );
                }
                // A title hit: it lands when the document it names is the one
                // showing, and the row to land on is that document's root —
                // its title is row 0 of its own body. Handled here rather than
                // by re-entering `open_search_target`, which would take the
                // no-node arm again and defer it a second time, for ever.
                None if target.document.is_some()
                    && self.workspace_document_is_active(target.document) =>
                {
                    if let Some(root) = koru_workspace::document_root(ws) {
                        self.open_node_with_centering(ws, root, true, target.match_text.as_deref());
                    }
                    if let Some(document) = target.document
                        && self.explore.reveal(document)
                    {
                        self.explore_stale = true;
                    }
                    self.retained_search = self.search.take();
                }
                _ if !expired => self.deferred_search_target = Some(target),
                _ => {}
            }
        }
        // The tree is a cache over the library, so a node added or renamed
        // anywhere invalidates it. Rebuilt lazily, at the next draw.
        self.explore_stale = true;
    }

    /// True only while a column or a tab is mid-slide, or the active view is
    /// smooth-scrolling, so the shell's fast wake-up is the exception it is
    /// meant to be. Each must return to `false` on its own (ADR-26).
    fn animating(&self) -> bool {
        if self.profile_wait_animating() {
            return true;
        }
        // **Only while the toast is fading or showing indeterminate progress.**
        // Holding a message or a determinate bar still is not an animation; see
        // `koru_ui::toast`.
        if self.toast_animating(Instant::now()) {
            return true;
        }
        // An agent CLI card with a moving bar, or one waiting out its
        // auto-dismiss, needs frames nobody else is asking for.
        if self.agent_cli_animating() || self.agent_mcp_running() {
            return true;
        }
        // **A deletion verb is in flight.** Its answer comes back on the run
        // index's own thread, which cannot ask for a frame; without this the
        // receipt would wait for the pointer to move. It stops the moment the
        // answer lands.
        if self.run_index.awaiting_deletion() {
            return true;
        }
        // **The releases list is on its way** from another thread, which
        // cannot ask for a frame. Each of the two sources has an 8 s timeout.
        if self.help_releases_rx.is_some() {
            return true;
        }
        self.tooltip.animating(Instant::now())
            || self.reminder_shell.animating()
            || self.sidebar.animating()
            || self.explore_preview_open.is_some()
            || self.explore_preview_fade.is_some()
            || self.ai_panel.animating()
            || (self.ai_visible() && self.ai_chat.animating())
            || self
                .file_images
                .viewer
                .as_ref()
                .is_some_and(|viewer| viewer.animating(Instant::now()))
            || self.context.animating()
            || self.slides().animating()
            || self.zoom_label.animating()
            || self.explore.animating()
            || self.workspace_icon.as_ref().is_some_and(|m| m.animating())
            || crate::taskbar::new_document_pending()
            || crate::taskbar::open_pending()
            || crate::taskbar::open_document_pending()
            || self
                .panes
                .iter_groups()
                .any(|(_, group)| group.tabs().active_tab().view.is_animating())
    }

    fn invalidate(&mut self) {
        if let Some(search) = self.search.as_mut() {
            View::invalidate(search);
        }
        self.ai_chat.invalidate();
        self.engine.clear_pill_cache();
        self.mark_tab_widths_stale();
        self.reminder_shell.invalidate_metrics();
        // The indicator's widths are measured once, when its word changes — so
        // a theme, font-role or density change is the one other thing that has
        // to re-measure them, or the chip keeps the size of a face nobody is
        // drawing in any more.
        self.remeasure_dictation();
        // **Every pane group, not only the focused one.** A document split
        // beside the Settings page is in a group of its own; walking only the
        // focused group left it shaped in the old face, so a font preview or
        // choice never reached it (a size did, by its own metrics check).
        // Each group's shown tab lays out now; its hidden tabs are marked.
        for (_, group) in self.panes.iter_groups_mut() {
            let shown = group.active();
            for (i, t) in group.iter_tabs_mut().enumerate() {
                // **A document nobody is looking at lays out when it is shown.**
                // Pointing through a font or size list invalidates on every step;
                // laying out every open document each time is the cost the
                // preview must not have. The tab is marked, and `ensure_sized`
                // lays it out once before its first frame, hit-test or publish.
                if i != shown && defer_layout(&mut t.view) {
                    t.invalidate_size();
                    continue;
                }
                match &mut t.view {
                    TabView::Welcome(w) => w.invalidate(),
                    TabView::Trash(t) => View::invalidate(t),
                    TabView::Tasks(t) => View::invalidate(t),
                    TabView::MiniApp(app) => View::invalidate(app.as_mut()),
                    TabView::Reminders(r) => View::invalidate(r),
                    TabView::Settings(s) => View::invalidate(s),
                    TabView::Home(h) => View::invalidate(h),
                    TabView::Feedback(f) => View::invalidate(f),
                    TabView::Diff(d) => View::invalidate(d),
                    TabView::AiChat(a) => View::invalidate(a),
                    TabView::Bot(b) => View::invalidate(b),
                    TabView::Socials(a) => View::invalidate(a),
                    TabView::Session(s) => View::invalidate(s),
                    TabView::Run(r) => View::invalidate(r),
                    TabView::Result(r) => View::invalidate(r),
                    TabView::RoutineNote(n) => View::invalidate(n.as_mut()),
                    TabView::Ocr(r) => View::invalidate(r),
                    TabView::Canvas(c) => View::invalidate(c),
                    TabView::Leaf(l) => View::invalidate(l),
                }
            }
        }
    }

    // ------------------------------------------- accessibility (1a.2, 1b.4)
    //
    // Seven small methods, each one line of delegation into
    // `mainview/accessibility`. The subsystem lives there; this file is a call
    // site (§7.10).

    fn seat_accessibility(
        &mut self,
        window: koru_workspace_host::accessibility::WindowSlot,
        _view: koru_workspace_host::accessibility::ViewSlot,
    ) {
        MainView::seat_accessibility(self, window);
    }

    fn semantics(
        &self,
        view: koru_workspace_host::accessibility::ViewSlot,
        scope: koru_workspace_host::accessibility::Scope,
    ) -> Vec<koru_workspace_host::accessibility::SemanticNode> {
        MainView::semantics(self, view, scope)
    }

    fn accessibility_retired(&self) -> Vec<koru_workspace_host::accessibility::Occurrence> {
        MainView::accessibility_retired(self)
    }

    fn accessibility_focus(
        &self,
        view: koru_workspace_host::accessibility::ViewSlot,
    ) -> Option<koru_workspace_host::accessibility::Occurrence> {
        MainView::accessibility_focus(self, view)
    }

    fn window_command_bounds(&self) -> koru_workspace_host::accessibility::CaptionGeometry {
        MainView::window_command_bounds(self)
    }

    fn semantics_revision(&self) -> u64 {
        MainView::semantics_revision(self)
    }

    fn set_durability(&mut self, durability: &koru_workspace::durability::Durability) {
        self.save_status.observe(durability);
    }

    fn accessibility_action(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: koru_workspace_host::accessibility::Occurrence,
        action: accesskit::Action,
        data: Option<&accesskit::ActionData>,
    ) -> bool {
        let before = ws.version();
        let handled = MainView::accessibility_action(self, ws, target, action, data);
        // **A request from a screen reader is a gesture, and every gesture ends
        // here.** `key`, `mouse_down` and `mouse_up` each finish with this call,
        // and `drain_trash_all` exists so that a new gesture cannot be wired to
        // some of the drains and quietly miss the rest. This one was wired to
        // none of them, which nothing noticed until the Tasks page gave an AT
        // action something to ask the container for.
        let acted = self.drain_trash_all(ws);
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
        handled || acted
    }

    fn draw(
        &mut self,
        scene: &mut Scene,
        workspace: &Workspace,
        images: &ImageCache,
        root: Affine,
        caret_on: bool,
        pointer: (f32, f32),
    ) {
        if self.fab_only {
            let viewport = self.viewport;
            if let Some(fab) = self.fab.as_mut() {
                fab.draw(scene, root, &mut self.engine, viewport);
            }
            return;
        }
        if self.support_only {
            self.draw_support_frame(scene, root);
            return;
        }
        if self.search_only {
            if let Some(search) = self.search.as_mut() {
                View::draw(search, scene, workspace, images, root, caret_on, pointer);
            }
            // A dedicated search window is still a place somebody dictates
            // into, and a chip that silently did not appear there would be
            // worse than one drawn over a full-window surface.
            self.draw_dictation(scene, root);
            return;
        }
        self.draw_frame(scene, workspace, images, root, caret_on, pointer);
        self.draw_update_banner(scene, root);
        self.draw_agent_cli_cards(scene, root);
        self.poll_agent_mcp();
        if let Some(search) = self.search.as_mut() {
            search.draw_modal(scene, root, self.viewport, caret_on, pointer);
        }
        self.draw_font_picker(scene, root);
        if self.move_to.is_some() {
            let bounds = self.move_to_bounds();
            draw_scene::fill(
                scene,
                root,
                theme::p().scrim,
                &draw_scene::rect(0.0, 0.0, self.viewport.0, self.viewport.1),
            );
            draw_scene::floating_panel(
                scene,
                root,
                bounds.x,
                bounds.y,
                bounds.w,
                bounds.h,
                &draw_scene::Panel::popover(move_to::SURFACE_RADIUS),
            );
            let modal_root = root * Affine::translate((f64::from(bounds.x), f64::from(bounds.y)));
            scene.push_clip_layer(
                Fill::NonZero,
                modal_root,
                &draw_scene::rrect(0.0, 0.0, bounds.w, bounds.h, move_to::SURFACE_RADIUS),
            );
            if let Some(surface) = self.move_to.as_mut() {
                surface.draw(scene, &mut self.engine, modal_root);
            }
            scene.pop_layer();
            draw_scene::stroke(
                scene,
                root,
                theme::p().panel_border,
                theme::BORDER_W,
                &draw_scene::rrect(
                    bounds.x,
                    bounds.y,
                    bounds.w,
                    bounds.h,
                    move_to::SURFACE_RADIUS,
                ),
            );
        }
        self.reminder_creation
            .draw(scene, root, &mut self.engine, crate::format::lang());
        // **Last, and above the two modals this method draws.** The composition
        // it describes may be *inside* one of them — the search box, the *Move
        // to…* filter — so an indicator painted earlier would be hidden by the
        // thing it is about. It exists only while somebody is speaking.
        self.draw_dictation(scene, root);
        if let Some(preview) = &self.file_preview {
            preview.draw(scene, root, &mut self.engine, self.viewport, pointer);
        }
    }

    fn document_root(&self) -> Option<NodeId> {
        self.tabs().active_tab().view.root()
    }

    fn active_tab_title(&self) -> Option<String> {
        Some(self.tabs().active_tab().label.clone())
    }

    fn delegate_folder_chosen(&mut self, chosen: koru_workspace_host::DelegateFolder) -> bool {
        MainView::delegate_folder_chosen(self, chosen)
    }

    fn ai_chat_folder_chosen(&mut self, chosen: std::path::PathBuf) -> bool {
        // A create form's folder (Bots P1.8 S8), by its draft.
        if let Some(draft) = self.bot_create_folder_ask.take() {
            // The New bot dialog's draft first (O155): it is in no tab.
            if let Some(done) = self.new_bot_folder_chosen(draft, &chosen) {
                return done;
            }
            return self.bot_create_folder_chosen(draft, &chosen);
        }
        let Some((source, chat)) = self.ai_chat_folder_ask.take() else {
            return false;
        };
        match source {
            AiChatFolderSource::Pane => self.ai_chat.working_folder_chosen(chat, chosen),
            AiChatFolderSource::AiChatTab => {
                if let TabView::AiChat(view) = self.tabs_mut().active_view() {
                    view.working_folder_chosen(chat, chosen)
                } else {
                    false
                }
            }
            AiChatFolderSource::BotTab => self.bot_folder_chosen(chat, &chosen),
        }
    }

    fn ai_computer_path_chosen(&mut self, chosen: std::path::PathBuf) -> bool {
        let Some((source, kind)) = self.ai_computer_ask.take() else {
            return false;
        };
        match source {
            AiChatFolderSource::Pane => self.ai_chat.computer_path_chosen(kind, chosen),
            // A Bot tab's embedded chat answers as an agent chat tab's does.
            AiChatFolderSource::AiChatTab | AiChatFolderSource::BotTab => {
                if let Some(view) = self.tabs_mut().active_view().chat_view_mut() {
                    view.computer_path_chosen(kind, chosen)
                } else {
                    false
                }
            }
        }
    }

    fn ai_workspace_file_imported(
        &mut self,
        op: uuid::Uuid,
        result: Result<koru_core::DocumentId, String>,
    ) -> bool {
        let Some((source, chat)) = self.ai_import_asks.remove(&op) else {
            return false;
        };
        let result = result.map(|document| koru_ai_ui::DocumentId::from_uuid(document.as_uuid()));
        match source {
            AiChatFolderSource::Pane => self.ai_chat.workspace_file_imported(op, result),
            AiChatFolderSource::AiChatTab | AiChatFolderSource::BotTab => {
                for (_, group) in self.panes.iter_groups_mut() {
                    for tab in group.tabs_mut().iter_mut() {
                        if let Some(view) = tab.view.chat_view_mut()
                            && view.chat_id() == Some(chat)
                        {
                            return view.workspace_file_imported(op, result);
                        }
                    }
                }
                false
            }
        }
    }

    fn recording_path_chosen(&mut self, chosen: std::path::PathBuf) -> bool {
        self.recording_path_chosen_impl(chosen)
    }

    fn recording_event(&mut self, event: koru_workspace_host::RecordingEvent) -> bool {
        self.recording_event_impl(event)
    }

    fn take_recording_telemetry(&mut self) -> Option<koru_recording::SessionTelemetry> {
        self.take_recording_telemetry_impl()
    }

    fn tab_presence(&self, document: koru_core::DocumentId) -> koru_workspace_host::TabPresence {
        match self.tabs().showing_document(document) {
            Some(i) if self.tabs().get(i).is_some_and(|t| t.is_pinned()) => {
                koru_workspace_host::TabPresence::Pinned
            }
            Some(_) => koru_workspace_host::TabPresence::Open,
            None => koru_workspace_host::TabPresence::Absent,
        }
    }

    fn unpin_document(&mut self, document: koru_core::DocumentId) -> bool {
        self.unpin_live_document(document)
    }

    fn quiesce_purged_document(
        &mut self,
        document: koru_core::DocumentId,
        _root: Option<NodeId>,
    ) -> bool {
        let before = self.shown_documents();
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            let doomed: Vec<_> = group
                .iter_tabs()
                .enumerate()
                .filter(|(_, tab)| tab.edits() == Some(document))
                .map(|(index, _)| index)
                .collect();
            for index in doomed.into_iter().rev() {
                changed |= group.close_tab(index);
            }
        }
        if changed {
            self.released(before);
            self.flush_closed_tab_bursts();
            self.size_visible_groups();
        }
        changed
    }

    fn pinned_search_rows(
        &self,
    ) -> Vec<(String, koru_core::DocumentId, koru_core::WorkspaceId, bool)> {
        self.pinned_rows()
    }

    /// Always `None`: a document opens as a **tab** here, drained in
    /// `mouse_down` and `key` where a document is in hand. Only Ctrl+N, which
    /// the shell owns, still opens a window.
    fn take_wants_open(&mut self) -> Option<NodeId> {
        None
    }

    fn set_window_focused(&mut self, focused: bool) {
        self.window_focused = focused;
        self.first_bot.faces.set_window_focused(focused);
        self.ai_chat.set_window_focused(focused);
        if focused {
            self.refresh_mini_app_pins();
        }
        self.each_tab_mut(|tab| {
            match &mut tab.view {
                TabView::MiniApp(app) => View::set_window_focused(app.as_mut(), focused),
                TabView::AiChat(chat) => chat.set_window_focused(focused),
                TabView::Bot(bot) => bot.set_window_focused(focused),
                _ => {}
            }
            false
        });
        if !focused {
            self.canvas_focus_lost();
            self.dismiss_settings_menus();
        }
        if focused {
            match &mut self.tabs_mut().active_mut().view {
                TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                    view.refresh_cloud()
                }
                _ => {}
            }
            self.drain_manage_profiles_request();
            // A chat link held while Koru AI is off whose read went
            // unanswered is asked about again (Bots P1.8, `bots.rs`).
            self.ask_held_chats_again();
            if self.explore.showing_bots() {
                self.explore.bots_mut().owe_lifecycle_refresh();
            }
        }
    }
    fn take_wants_stay_focused(&mut self) -> bool {
        self.active_editing_leaf()
            .is_some_and(|leaf| leaf.take_wants_stay_focused())
    }

    fn open_background_tab(
        &mut self,
        ws: &WorkspaceDoc,
        document: koru_core::DocumentId,
        home: Option<koru_core::WorkspaceId>,
    ) -> bool {
        if self.canvas_hidden(Some(document)) {
            return false;
        }
        let home = home.or_else(|| self.current_workspace());
        if let Some(i) = self.tabs().showing_document(document).or_else(|| {
            self.tabs()
                .showing(koru_core::NodeId::from_uuid(document.as_uuid()))
        }) {
            inputdebug::write(format_args!(
                "[Koru][input] view open-background-tab already-showing i={i}"
            ));
            if let Some(tab) = self.tabs_mut().get_mut(i) {
                if tab.home.is_none() {
                    tab.home = home;
                }
            }
            self.ensure_tab_visible(i);
            return true;
        }
        let Some(root) = koru_workspace::document_root(ws) else {
            return false;
        };
        let name = koru_workspace::name_of(ws, root);
        let view = self.document_view(ws, root, Some(document));
        let tab = Tab::document_at(view, &name, Some(document), home);
        let i = self.tabs_mut().insert_inactive(tab);
        inputdebug::write(format_args!(
            "[Koru][input] view open-background-tab inserted i={i} pinned_showing={}",
            self.tabs().active_tab().is_pinned(),
        ));
        self.mark_tab_widths_stale();
        self.ensure_tab_visible(i);
        true
    }

    /// Alt+Arrow and the mouse's thumb buttons, resolved by the shell into a
    /// direction. The container is the one thing here with somewhere to go back
    /// *to*, which is why no other view implements this.
    fn navigate_history(&mut self, ws: &WorkspaceDoc, delta: i32) -> bool {
        self.step_history(ws, delta)
    }

    fn take_window_request(&mut self) -> Option<WindowRequest> {
        self.window_request.take()
    }

    fn set_pending_document_deletions(&mut self, count: usize) -> bool {
        self.explore.set_pending_document_deletions(count)
    }

    fn take_review_document_deletions(&mut self) -> bool {
        std::mem::take(&mut self.review_document_deletions)
    }

    fn take_pane_request(&mut self) -> Option<PaneRequest> {
        if let Some(request) = self.pane_requests.pop_front() {
            return Some(request);
        }
        if let TabView::Ocr(view) = &mut self.tabs_mut().active_mut().view
            && let Some(request) = View::take_pane_request(view)
        {
            return Some(request);
        }
        if self.promoting.is_some() {
            return None;
        }
        loop {
            let origin = *self.queued_drafts.front()?;
            let tab = self
                .panes
                .iter_groups()
                .flat_map(|(_, group)| group.iter_tabs())
                .find(|tab| tab.id == origin.tab && tab.draft.is_some());
            let Some(tab) = tab else {
                self.queued_drafts.pop_front();
                continue;
            };
            if origin.scope != self.draft_scope() {
                return None;
            }
            if matches!(&tab.view, TabView::Leaf(leaf) if leaf.body().composition().is_some()) {
                return None;
            }
            // A row's `+` draft is placed as that row's last child; any other
            // draft as the next sibling of the open document.
            let child_of = tab.draft.as_ref().and_then(|draft| draft.child_of);
            // This latch names the exact request being returned, never an
            // earlier queued intent. The host completes this creation
            // synchronously before taking another request (including Agent's).
            self.queued_drafts.pop_front();
            self.promoting = Some(origin);
            if self.account_state.cloud_note_limit_paused {
                self.show_cloud_note_limit_notice();
            }
            return Some(match child_of {
                Some(parent) => PaneRequest::CreateDocumentIn {
                    parent,
                    title: String::new(),
                },
                None => PaneRequest::CreateDocument(String::new()),
            });
        }
    }

    fn create_document_failed(&mut self) {
        self.pending_file_paste_draft = None;
        // The draft's promotion latch. `promote_draft` asks exactly once per
        // latch, so a failed create must hand the latch back or the draft
        // types forever and never becomes real — found live, against a store
        // that went away between the app opening and the first keystroke.
        self.promoting = None;
    }

    fn draft_document_content(
        &self,
        profile: koru_core::ProfileId,
        workspace: Option<koru_core::WorkspaceId>,
    ) -> Option<Result<koru_core::schema::Cutting, koru_core::StoreError>> {
        let origin = self.promoting?;
        Some((|| {
            let refused =
                || koru_core::StoreError::Malformed("private draft creation ownership changed");
            if origin.scope.is_none()
                || origin.scope != self.draft_scope()
                || origin.scope != workspace.map(|workspace| (profile, workspace))
            {
                return Err(refused());
            }
            let tab = self
                .panes
                .iter_groups()
                .flat_map(|(_, g)| g.iter_tabs())
                .find(|tab| tab.id == origin.tab)
                .ok_or_else(refused)?;
            let (Some(draft), TabView::Leaf(leaf)) = (&tab.draft, &tab.view) else {
                return Err(refused());
            };
            if leaf.body().composition().is_some() {
                return Err(refused());
            }
            draft
                .workspace
                .ws
                .cutting(leaf.document_root().ok_or_else(refused)?)
        })())
    }

    fn created_document(&mut self, ws: &mut WorkspaceDoc, document: koru_core::DocumentId) -> bool {
        let Some(origin) = self.promoting.take() else {
            return false;
        };
        if !matches!(self.flush_promoted_draft(ws, origin, document), Ok(true)) {
            // The files pasted into this draft wait on its adoption
            // (`finish_draft_file_paste` runs at the end of a successful one).
            // A refused adoption has no document to attach them to.
            self.pending_file_paste_draft = None;
            self.show_notice(
                koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::DocumentReplacementUnsafe,
                )
                .into(),
            );
        }
        // Even a failed transfer belongs to this source. Do not broadcast a
        // replacement over its retained private editor or automatically retry.
        true
    }

    fn prepare_document_creation_close(&mut self) -> bool {
        !self.mini_app_save_close_veto(None) && !self.guard_private_drafts(None)
    }

    fn request_close(&mut self) -> bool {
        if !self.prepare_document_creation_close() {
            return true;
        }
        // **A window never dies holding a capture.** The veto drives the
        // lifecycle to its end — stop and finalize a recording, abort a
        // countdown — and the close is re-asked when it lands.
        if self.recording_lifecycle.is_some() {
            return self.recording_close_veto();
        }
        if self.socials_window_close_veto() {
            return true;
        }
        if self.fab_only {
            // The icon's ✕ does not exist; a close from the OS just hides it.
            self.background_intents.push_back(
                koru_workspace_host::native_surface::BackgroundIntent::SetVisible(false),
            );
            return true;
        }
        if let Some(support) = self.support.as_mut() {
            return support.request_close();
        }
        if self.import_dialog.is_some() {
            self.import_dialog = None;
            self.ask_pane(PaneRequest::FinishWorkspaceImport(
                koru_workspace_host::ImportChoice::Cancel,
            ));
            return true;
        }
        false
    }

    fn is_global_search(&self) -> bool {
        self.search_only
    }

    fn is_feedback_window(&self) -> bool {
        self.feedback_only
    }

    fn is_support_window(&self) -> bool {
        self.support_only
    }

    fn is_auxiliary(&self) -> bool {
        self.support_only || self.fab_only
    }

    fn floating_window(&self) -> bool {
        self.fab_only
    }

    fn preferred_window_size(&self) -> Option<((f32, f32), (f32, f32))> {
        if self.fab_only {
            let s = crate::support::fab::SIZE;
            return Some(((s, s), (s, s)));
        }
        // The Messenger's own width, the way the web draws it; the minimum
        // width is the width because `fixed_width` holds it there.
        self.support_only
            .then_some(((440.0, 720.0), (440.0, 480.0)))
    }

    fn fixed_width(&self) -> bool {
        self.support_only
    }

    fn attach_surface_host(&mut self, host: koru_workspace_host::native_surface::SurfaceHost) {
        if let Some(support) = self.support.as_mut() {
            support.attach_host(host.clone());
        }
        if let Some(fab) = self.fab.as_mut() {
            fab.attach_host(host);
        }
    }

    fn background_deadline(&self) -> Option<Instant> {
        [
            self.support.as_ref().and_then(|s| s.maintenance_deadline()),
            (!self.app_menu_changes.is_empty())
                .then(|| Instant::now() + std::time::Duration::from_millis(50)),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn background_maintain(&mut self, now: Instant, app_hidden: bool) -> bool {
        let mut changed = self.maintain_app_menu();
        if let Some(support) = self.support.as_mut() {
            changed |= support.background_maintain(now, app_hidden);
        }
        if let Some(fab) = self.fab.as_mut() {
            changed |= fab.background_maintain(now, app_hidden);
        }
        self.gather_support_intents();
        changed
    }

    fn visible_after_restore(&self) -> bool {
        if let Some(support) = self.support.as_ref() {
            return support.visible_after_restore();
        }
        if let Some(fab) = self.fab.as_ref() {
            return fab.visible_after_restore();
        }
        true
    }

    fn window_shown(&mut self) {
        if let Some(support) = self.support.as_mut() {
            support.shown();
        }
    }

    fn popup_chosen(&mut self, id: &str) -> bool {
        let claimed = self.fab.as_mut().is_some_and(|fab| fab.popup_chosen(id));
        if claimed {
            self.gather_support_intents();
        }
        claimed
    }

    fn show_support_reply(&mut self) -> bool {
        if self.support_only || self.fab_only {
            return false;
        }
        let lang = crate::format::lang();
        self.toast = Some((
            koru_ui::Toast::new(
                koru_i18n::t(lang, koru_i18n::Key::SupportReplied).to_string(),
                Some(koru_i18n::t(lang, koru_i18n::Key::SupportOpen)),
                Instant::now(),
            ),
            ToastPayload::OpenSupport,
        ));
        true
    }

    fn native_surface(
        &mut self,
    ) -> Option<(
        koru_workspace_host::native_surface::SharedSurface,
        koru_workspace_host::native_surface::Placement,
    )> {
        let content = self.support_content();
        self.support.as_mut()?.native_surface(content)
    }

    fn native_surface_failed(&mut self, error: koru_workspace_host::native_surface::SurfaceError) {
        if let Some(support) = self.support.as_mut() {
            support.native_surface_failed(error);
        }
    }

    fn take_background_intent(
        &mut self,
    ) -> Option<koru_workspace_host::native_surface::BackgroundIntent> {
        self.background_intents.pop_front()
    }

    fn open_feedback_tab(&mut self) -> bool {
        if self.search_only {
            return false;
        }
        self.open_send_feedback_tab()
    }

    fn close_feedback_tab(&mut self) -> bool {
        let Some(i) = self
            .tabs()
            .iter()
            .position(|t| matches!(t.view, TabView::Feedback(_)))
        else {
            return false;
        };
        self.close(i)
    }

    /// **Refused by a search-only window**, the same answer
    /// [`Self::open_search_target`] gives it and for the same reason: it hosts
    /// no tabs, so there is nowhere for a page to go.
    fn open_whats_new(&mut self, version: &str) -> bool {
        if self.search_only {
            return false;
        }
        MainView::open_whats_new(self, version)
    }

    fn open_tasks_target(
        &mut self,
        target: koru_workspace_host::TasksTarget,
        match_text: Option<&str>,
    ) -> bool {
        MainView::open_tasks_from_search(self, target, match_text)
    }

    fn open_search_target(
        &mut self,
        ws: &WorkspaceDoc,
        document: Option<NodeId>,
        node: Option<NodeId>,
        trash_root: Option<NodeId>,
        match_text: Option<&str>,
    ) -> bool {
        // Any navigation retires a task landing still in flight: the person
        // has gone somewhere, and its late answer must not take them away.
        self.search_landing.retire();
        let started = Instant::now();
        tracing::info!(
            target: "koru::navigation",
            document = %trace_navigation_node(document),
            node = %trace_navigation_node(node),
            active_document = self.active_document.map(|id| id.to_storage()).as_deref().unwrap_or("none"),
            "document view began applying a routed target"
        );
        if self.search_only {
            tracing::warn!(
                target: "koru::navigation",
                document = %trace_navigation_node(document),
                node = %trace_navigation_node(node),
                "search-only window declined the routed target"
            );
            return false;
        }
        // **Opening a page leaves the sidebar's view alone** (the user's
        // call): a file's note opened from Files, a task's document from
        // Tasks, a search hit — each opens in a tab, and the person stays
        // where they were looking. Only the explicit *show me where this tab
        // lives* switches the view (`reveal_tab_in_explore`).
        let completing_history_route = self.history_pending_routed && self.restoring;
        if completing_history_route && self.history_pending.is_none() {
            // `show_active_document` already restored the spot. Landing again
            // rebuilds the leaf and drops the caret and scroll.
            self.history_pending_routed = false;
            self.restoring = false;
            return true;
        }
        // A document pill carries a stable document route, not a snapshot of
        // lifecycle state. Once the target workspace is loaded its manifest is
        // authoritative: if the document has moved to Trash, open the Trash tab
        // even when the source pill had not learned that yet.
        let trash_root = trash_root.or_else(|| {
            document.filter(|document| {
                self.trashed_documents.as_ref().is_some_and(|entries| {
                    entries
                        .iter()
                        .any(|entry| entry.id.as_uuid() == document.as_uuid())
                })
            })
        });
        let opened = if let Some(root) = trash_root {
            self.open_trash_tab();
            if let TabView::Trash(trash) = &mut self.tabs_mut().active_mut().view {
                trash.reveal(root);
            }
            true
        } else {
            match node {
                Some(node) => {
                    // **The node may be in a document this window does not have
                    // open.** One `LoroDoc` is one document, so `ws` is the
                    // active one and `read` answers no for anything else —
                    // which used to make a result from elsewhere silently open
                    // nothing at all. Ask for its document first, and let the
                    // deferred target find the node once the swap lands.
                    if ws.read(node).is_err() {
                        match document {
                            Some(document) if document != node => {
                                self.defer_until_document_arrives(
                                    document,
                                    Some(node),
                                    match_text.map(str::to_owned),
                                );
                                // **Asked for either way.** `open_node` answers
                                // `false` when the manifest has not caught up
                                // with the document yet — a workspace this
                                // window switched to a moment ago — and that is
                                // precisely when the deferred target matters.
                                // Reporting it as a failure would tell the
                                // surface nothing happened, when what is
                                // happening is a round trip.
                                // History already recorded at the pill/search
                                // gesture — do not record the workspace's
                                // intermediate active document as a stop.
                                let asked = self.request_store_document(document, false)
                                    || self.land_on(ws, document, false, None);
                                if let Some(target) = self.deferred_search_target.as_mut() {
                                    target.asked = asked;
                                }
                                true
                            }
                            _ => false,
                        }
                    } else if self.refuse_stale_task_open(ws, node) {
                        // **The one landing that is refused rather than made**
                        // (SPEC §3): a Tasks row whose task was unmarked since
                        // the page was fetched. Everything else about the
                        // navigation is unchanged, which is why the check sits
                        // here — this is the line that would open the paragraph.
                        false
                    } else {
                        // Gesture already recorded (pill / search / Back).
                        self.land_on(ws, node, true, match_text)
                    }
                }
                // **A document's own title is a hit with no node**, and that is
                // not the same thing as a workspace hit. The index stores a
                // title as a fragment with a null `node_id` — it comes from the
                // manifest's listing, not from a node in anybody's tree — so a
                // title match arrived here indistinguishable from a
                // workspace-level one and was answered "nothing more to do".
                // Searching a page by its name found it and refused to open it,
                // while the same page found by a word in its body opened.
                //
                // The landing is deferred like the body case, because there is
                // no node to aim at until the document is open: its title *is*
                // row 0 of its own body, so the row to flash is the root, and
                // the root is only knowable from the opened document.
                None => match document {
                    Some(document) => {
                        if self.workspace_document_is_active(Some(document)) {
                            // `active_document` says which Store room the
                            // workspace has loaded, not which tab is in front.
                            // A cold restore may deliberately put Welcome over
                            // that already-loaded room. Asking the active tab
                            // for its root then declines the first Explore
                            // click, and the shell misreports the valid document
                            // as unavailable. The loaded workspace is the
                            // authority for the root we are about to show.
                            let Some(root) = koru_workspace::document_root(ws) else {
                                return false;
                            };
                            self.land_on(ws, root, true, match_text)
                        } else {
                            self.defer_title_landing(document, match_text.map(str::to_owned));
                            let asked = self.request_store_document(document, false)
                                || self.land_on(ws, document, false, None);
                            if let Some(target) = self.deferred_search_target.as_mut() {
                                target.asked = asked;
                            }
                            true
                        }
                    }
                    // A workspace-level hit names neither: opening the workspace
                    // is the whole of what was asked for.
                    None => true,
                },
            }
        };
        if opened {
            self.retained_search = self.search.take();
            // **Show the result where it lives, not just in a tab.** A hit names
            // a document anywhere in the library and the branch above it is very
            // often shut, so the tree highlighted a row that was three collapsed
            // carets from anything on screen — which reads as the tree ignoring
            // the result. Binned hits are excluded: their rows are in the Trash
            // tab, and the library does not list them at all.
            //
            // `document` is already the row's key. `rebuild_from_entries` keys
            // every row `NodeId::from_uuid(entry.id.as_uuid())`, and that is what
            // the search surface puts in this field.
            //
            // Only while Documents is the view showing: the view is not
            // switched to it (above), and another view has no row to show.
            if trash_root.is_none()
                && self.explore.navigator_mode() == crate::panes::explore::NavigatorMode::Documents
                && let Some(document) = document
            {
                if self.explore.reveal(document) {
                    // A fold changed, so the rows are wrong until they are
                    // walked again; the scroll waits for that walk.
                    self.explore_stale = true;
                }
            }
        }
        let caret = match &self.tabs().active_tab().view {
            TabView::Leaf(leaf) => leaf.caret_spot(),
            _ => None,
        };
        tracing::info!(
            target: "koru::navigation",
            document = %trace_navigation_node(document),
            node = %trace_navigation_node(node),
            opened,
            deferred = self.deferred_search_target.is_some(),
            caret_row = ?caret.map(|spot| spot.0),
            caret_offset = ?caret.map(|spot| spot.1),
            elapsed_ms = started.elapsed().as_millis(),
            "document view finished applying the routed target"
        );
        // **The only announcement an already-active document gets.** The shell
        // skips `show_active_document` when `workspace.active()` does not move,
        // so this is where a *Rename* or an *Attributes* row aimed at the
        // document already in front is completed.
        //
        // Not gated on `opened`, for the same reason `show_active_document`
        // does not gate it: the question is *which document is in front*, not
        // *did anything change* — and a landing this window could not take is
        // the one case where a pending request has to be dropped rather than
        // left for a later arrival, because with
        // [`SourceWindow`](koru_workspace_host::SearchTargetDisposition::SourceWindow)
        // no other window is going to be offered it.
        self.finish_explore_gesture(ws);
        if completing_history_route {
            self.history_pending_routed = false;
            self.restoring = false;
        }
        opened
    }

    fn open_file_search_target(&mut self, file: NodeId) -> bool {
        if self.search_only {
            return false;
        }
        if !self.sidebar.is_open() {
            self.toggle_sidebar();
        }
        self.explore.show_files();
        self.explore.reveal(file);
        self.explore.select_only(file);
        self.retained_search = self.search.take();
        if self.entries.as_ref().is_some_and(|entries| {
            entries.iter().any(|entry| {
                NodeId::from_uuid(entry.id.as_uuid()) == file
                    && entry
                        .mime
                        .as_deref()
                        .is_some_and(|mime| mime.starts_with("image/"))
            })
        }) {
            self.ask_pane(PaneRequest::OpenFile(koru_core::DocumentId::from_uuid(
                file.as_uuid(),
            )));
        }
        true
    }

    /// Tell the pane which profile and workspaces it is showing.
    ///
    /// Pushed by the shell, which owns the profile document — a view holds no
    /// such thing. Idempotent, and it reports whether anything changed so an
    /// unchanged call costs no frame (ADR-26).
    fn show_active_document(
        &mut self,
        ws: &WorkspaceDoc,
        active: Option<koru_core::DocumentId>,
    ) -> bool {
        // **Which document `ws` now is, before anything asks.**
        // `open_node_with_centering` decides "is this already in a tab?" from
        // this field, and it used to arrive later, through `set_entries` — so
        // the first click on a document matched the tab of the *previous* one,
        // selected that, and opened nothing. The second click worked, because
        // by then the push had landed.
        let was = self.active_document;
        self.active_document = active;
        // A broadcast is not the answer to this window's creation request.
        // Only source-qualified created_document may bind a private draft.
        if self.promoting.is_some() || !self.queued_drafts.is_empty() {
            return false;
        }
        // A shell announcement is not a request to replace this composition.
        // Explicit navigation still reaches its normal open_search_target route.
        if matches!(self.tabs().active_tab().view, TabView::MiniApp(_)) {
            return true;
        }
        // **Recents are recorded here**, the one place the shell tells the
        // container which document is active — store ids that survive a
        // workspace switch, not nodes minted in whichever document happens to
        // be under the caret.
        if active.is_some() {
            self.remember();
        }
        // The document's own root node — its title row, and what a tab is over.
        // A document with none is one the store made and nothing has seeded, so
        // there is nothing to show and no tab to open.
        let Some(root) = ws
            .children(koru_core::schema::Parent::Root)
            .ok()
            .and_then(|kids| {
                kids.into_iter()
                    .find(|&id| ws.kind_of(id) == Some(koru_core::Kind::Document))
            })
        else {
            self.history_pending = None;
            self.history_pending_routed = false;
            self.restoring = false;
            return false;
        };
        self.explore_stale = true;

        if let Some(spot) = self.history_pending {
            // A document may have moved since this history stop was recorded.
            // Once its stable id is active, the Store-resolved destination is
            // authoritative; the remembered profile/workspace is display
            // history, not a condition for completing the landing.
            let route_arrived = spot.document.is_some()
                || spot.profile.zip(spot.workspace).is_none_or(|route| {
                    self.pane_context
                        .as_ref()
                        .is_some_and(|(_, profile, _, workspace)| {
                            workspace.is_some_and(|workspace| route == (*profile, workspace))
                        })
                });
            let arrived = route_arrived
                && match spot.document {
                    Some(document) => active == Some(document),
                    None => active.is_some_and(|document| document.as_uuid() == spot.doc.as_uuid()),
                };
            if arrived {
                self.history_pending = None;
                let routed = self.history_pending_routed;
                // No history: Back is what asked for this landing.
                let opened = self.land_on(ws, root, false, None);
                if opened {
                    self.apply_spot_view(spot);
                }
                // A routed history request resumes in the shell after the
                // workspace switch. Keep suppression until that duplicate
                // `open_search_target` phase has run, or it records this arrival
                // as a new jump and drops Forward.
                if !routed {
                    self.restoring = false;
                }
                return opened;
            }
            // The workspace default (or another document) landed first.
            // Keep the pending spot — scroll and caret included — until the
            // document we asked for arrives. Dropping it here is how Back
            // across a workspace forgot where you were.
            return false;
        }

        // A Tasks tab activated its own note: it is showing it already, and
        // a document tab over it would be a second view of the page. Any
        // other activation of the same document lands as every document does.
        //
        // **An ask the tab has since moved past lands nowhere either.** A
        // re-pointed or quickly re-pressed Tasks tab can have two asks out;
        // the first answer is still the tab's own and not a document anybody
        // asked to see in a tab. The ask it made since is on its way.
        if let Some(active) = active
            && let Some(i) = self.tasks_activation.iter().position(|d| *d == active)
        {
            self.tasks_activation.remove(i);
            self.finish_explore_gesture(ws);
            return true;
        }
        // **The document already in front, announced again** — the shell
        // says so after any request for a document it already has active —
        // while the Tasks tab in front is showing it: nothing to land. A
        // person opening the note from the library while on its page takes
        // `open_search_target`'s route (the shell navigates nowhere for an
        // active document), never this one; so this announcement is nobody's
        // ask for a document tab, and landing it made the untitled tabs of
        // acceptance round 2.
        if let Some(active) = active
            && was == Some(active)
            && let TabView::Tasks(t) = &self.tabs().active_tab().view
            && t.page_document() == Some(active)
        {
            self.finish_explore_gesture(ws);
            return true;
        }
        // Shell announcement, not a user gesture — history was recorded when
        // the person asked to leave where they were (explore click, pill, Back).
        let opened = self.land_on(ws, root, false, None);
        if opened {
            self.apply_tab_pending(ws);
            // A drop dragged out of the explore column may have parked its
            // split or lane slot waiting for exactly this document.
            self.settle_pending_pane_drop();
        }
        // Self-guarding, so it is not gated on `opened`: see
        // [`finish_explore_gesture`](Self::finish_explore_gesture) for why the
        // question it asks is *which document is in front*, not *did anything
        // change*.
        self.finish_explore_gesture(ws);
        opened
    }

    fn set_store_trouble(&mut self, trouble: Option<koru_workspace::StoreTrouble>) -> bool {
        // **Compared on what is drawn, not on the whole value.** `since` is an
        // `Instant` that never stops moving, so comparing the struct would
        // report a change on every tick and redraw the window forever.
        let shown = |t: &Option<koru_workspace::StoreTrouble>| {
            t.as_ref().map(|t| (t.owed, t.fatal, t.unconfirmed.clone()))
        };
        let changed = shown(&self.store_trouble) != shown(&trouble);
        let offline = trouble.is_some();
        self.store_trouble = trouble;

        // **Every tab, every tick — outside the changed-check on purpose.** An
        // image's bytes go to the store, so with it unreachable `/image` and an
        // image paste have nowhere to put them; they go dim with a reason rather
        // than failing after the fact. Pushing this only on a *change* would
        // leave any tab opened since the last one believing images were fine,
        // and a tab is opened far more often than the store goes away. A few
        // bools a tick is not a cost worth being clever about.
        //
        // Background tabs too, because one is typed into the moment it is shown
        // and nothing pushes this again in between. A draft needs no arm of its
        // own: `Draft` holds the private *workspace* its leaf edits, and the
        // leaf itself is the tab's ordinary view.
        for tab in self.tabs_mut().iter_mut() {
            let leaf = match &mut tab.view {
                TabView::Leaf(l) => Some(l),
                TabView::Tasks(t) => t.body_leaf_mut(),
                TabView::MiniApp(app) => app.leaf_mut(),
                _ => None,
            };
            if let Some(l) = leaf {
                l.set_images_offline(offline);
            }
        }

        if !changed {
            return false;
        }
        // The tab strip is narrower or wider now, so the tabs have to be laid
        // out again against it.
        self.mark_tab_widths_stale();
        self.relayout();
        true
    }

    fn set_trashed(&mut self, trashed: Vec<koru_core::explore::ExploreEntry>) -> bool {
        // The count under the pinned Trash row, and the listing the Trash tab
        // draws. Kept here as well as pushed, because a Trash tab opened *later*
        // has to be given it and nothing pushes again in between.
        let changed = self.trashed_documents.as_ref() != Some(&trashed);
        // Rebuild from the current trash list — do not accumulate. A permanent
        // delete leaves the list without the id; leaving it in `entity_trashed`
        // kept the pill looking "in trash" and offered Restore against a
        // document the manifest no longer holds.
        let mut next_trashed = std::collections::HashSet::new();
        for entry in &trashed {
            let key = entry.id.to_storage();
            self.entity_titles.insert(key.clone(), entry.title.clone());
            next_trashed.insert(key);
        }
        self.entity_trashed = next_trashed;
        self.trashed_documents = Some(trashed.clone());
        self.recompose_deep_link_captions();
        let live = self.entity_live();
        let entity_titles = self.entity_titles.clone();
        let entity_trashed = self.entity_trashed.clone();
        // **Every group, not the focused one.** A Trash tab in the other half
        // of a split kept the list it opened with: moving a file to the Trash
        // from the Files column, with focus beside it, never reached it.
        let mut acted = self.each_tab_mut(|tab| {
            let mut acted = false;
            if let TabView::Trash(t) = &mut tab.view {
                acted |= t.set_documents(trashed.clone());
            }
            let leaf = match &mut tab.view {
                TabView::Leaf(leaf) => Some(leaf),
                // The note above a Tasks page is a document leaf too.
                TabView::Tasks(t) => t.body_leaf_mut(),
                TabView::MiniApp(app) => app.leaf_mut(),
                _ => None,
            };
            if let Some(leaf) = leaf {
                acted |= leaf.set_entity_titles(&entity_titles, &entity_trashed, &live);
            }
            acted
        });
        if changed {
            self.sync_trash_count();
            acted = true;
        }
        acted
    }

    fn set_trash_empties(&mut self, empties: bool) -> bool {
        if self.trash_empties == empties {
            return false;
        }
        self.trash_empties = empties;
        // Every group, as for the list itself.
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Trash(t) => t.set_empties(empties),
            _ => false,
        })
    }

    fn set_remote_files(&mut self, remote: Vec<koru_core::DocumentId>) -> bool {
        let states = remote
            .into_iter()
            .map(|id| {
                (
                    koru_core::NodeId::from_uuid(id.as_uuid()),
                    crate::panes::explore::FileState::Remote,
                )
            })
            .collect();
        self.explore.set_file_states(states)
    }

    fn set_file_fetching(&mut self, file: koru_core::DocumentId, fetching: bool) {
        let node = koru_core::NodeId::from_uuid(file.as_uuid());
        // A finished fetch falls back to `Remote` rather than `Present`: the
        // sweep that follows is what promotes it, and a failed fetch has to land
        // back on the placeholder it started from.
        let state = if fetching {
            crate::panes::explore::FileState::Fetching
        } else {
            crate::panes::explore::FileState::Remote
        };
        self.explore.set_file_state(node, state);
    }

    fn set_entries(
        &mut self,
        entries: Vec<koru_core::explore::ExploreEntry>,
        active: Option<koru_core::DocumentId>,
    ) -> bool {
        if self.entries.as_ref() == Some(&entries) && self.active_document == active {
            return false;
        }
        let catalog_changed = self.entries.as_ref().is_some_and(|was| was != &entries);
        self.active_document = active;
        // A document the shell said was nobody's note is asked about again
        // when the library moves: the answer is read off the page records,
        // and a note that arrived from a peer may have been asked before its
        // page's record did. *Is* a note never changes back, so those stay.
        self.page_of.retain(|_, page| page.is_some());
        for entry in &entries {
            let key = entry.id.to_storage();
            self.entity_titles.insert(key.clone(), entry.title.clone());
            self.entity_trashed.remove(&key);
        }
        self.entries = Some(entries);
        self.adopt_canvas_kinds();
        self.recompose_deep_link_captions();
        // Which documents are notes decides a tab's glyph, and the glyph is
        // part of the tab's width — so a change here is a remeasure, not just
        // a repaint.
        let notes: std::collections::HashSet<koru_core::DocumentId> = self
            .entries
            .as_ref()
            .map(|entries| {
                entries
                    .iter()
                    .filter(|entry| entry.kind == koru_core::explore::KIND_NOTE)
                    .map(|entry| entry.id)
                    .collect()
            })
            .unwrap_or_default();
        if notes != self.note_documents {
            self.note_documents = notes;
            self.mark_tab_widths_stale();
        }
        let live = self.entity_live();
        let entity_titles = self.entity_titles.clone();
        let entity_trashed = self.entity_trashed.clone();
        // Every group, as `set_trashed` does: a link in the other half of a
        // split names the document as it is now too.
        self.each_tab_mut(|tab| {
            let leaf = match &mut tab.view {
                TabView::Leaf(leaf) => Some(leaf),
                // The note above a Tasks page is a document leaf too.
                TabView::Tasks(t) => t.body_leaf_mut(),
                TabView::MiniApp(app) => app.leaf_mut(),
                _ => None,
            };
            if let Some(leaf) = leaf {
                leaf.set_entity_titles(&entity_titles, &entity_trashed, &live);
            }
            false
        });
        self.relabel_background_tabs();
        // **The parent chains now, the rows at the next draw.** A reveal — a
        // search result unfolding the branch it lives in — runs *before* that
        // rebuild, so a pane whose parent map is a rebuild behind is a pane
        // that unfolds nothing on the switch that needed it most. Pushing it
        // here costs one pass over a list already in hand.
        if let Some(entries) = &self.entries {
            self.explore.note_parents(entries);
        }
        // The tree is what changed, so the tree is what rebuilds — the flag the
        // draw path already consults, rather than a rebuild from here where
        // there is no `WorkspaceDoc` in hand.
        self.explore_stale = true;
        // Welcome may have been restored before the Store listing arrived.
        // The ids were already present, but could not be resolved to titles;
        // waiting for a tab switch to call this made Recent appear late.
        self.sync_welcome_lists();
        // External Bot creation seeds the Bot's Role page in this workspace;
        // refresh an open Bots roster when the document catalog changes.
        if catalog_changed && self.explore.showing_bots() {
            self.explore.bots_mut().owe_lifecycle_refresh();
        }
        true
    }

    fn complete_new_page_link(
        &mut self,
        ws: &mut WorkspaceDoc,
        _profile: ProfileId,
        _workspace: WorkspaceId,
        document: koru_core::DocumentId,
        title: String,
    ) -> bool {
        let Some(leaf) = self.active_editing_leaf() else {
            return false;
        };
        let before = ws.version();
        let done = leaf.complete_new_page_link(
            ws,
            title,
            koru_editor::trigger::DocumentTarget {
                document,
                node: None,
            },
        );
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
        done
    }

    fn complete_selection_move(
        &mut self,
        ws: &mut WorkspaceDoc,
        document: koru_core::DocumentId,
        node: Option<koru_core::NodeId>,
        title: String,
    ) -> bool {
        let TabView::Leaf(leaf) = self.active_view() else {
            return false;
        };
        let before = ws.version();
        let toast = title.clone();
        let done = leaf.complete_selection_move(
            ws,
            title,
            koru_editor::trigger::DocumentTarget { document, node },
        );
        if done {
            self.show_notice(format!("Moved to {toast}"));
        }
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
        done
    }

    fn cancel_selection_move(&mut self) -> bool {
        let TabView::Leaf(leaf) = self.active_view() else {
            return false;
        };
        leaf.cancel_selection_move()
    }

    fn set_pane_context(
        &mut self,
        profiles: Vec<ProfileSummary>,
        current_profile: ProfileId,
        workspaces: Vec<WorkspaceEntry>,
        current: Option<WorkspaceId>,
    ) -> bool {
        let next = (profiles, current_profile, workspaces, current);
        let changed = self.pane_context.as_ref() != Some(&next);
        if changed {
            if self.current_workspace() != current {
                self.file_images = file_images::FileImages::default();
            }
            if self
                .pane_context
                .as_ref()
                .is_none_or(|(_, profile, _, workspace)| *profile != next.1 || *workspace != next.3)
            {
                self.mini_app_artifacts.invalidate_scope();
                self.invalidate_mini_app_pin_scope();
            }
            if self
                .pane_context
                .as_ref()
                .is_none_or(|(_, _, rows, _)| *rows != next.2)
            {
                self.workspace_controller.borrow().invalidate();
            }
            // A profile switch in place invalidates the store-terms recents:
            // a recents row from the old profile would offer a destination
            // the shell must refuse (a move never crosses a profile).
            if self
                .pane_context
                .as_ref()
                .is_some_and(|(_, profile, _, _)| *profile != next.1)
            {
                self.recent_documents.clear();
                self.reminder_shell.reset_profile();
                self.reminder_creation.reset_profile();
            }
            self.pane_context = Some(next);
            self.adopt_chat_profile(current_profile);
            self.reminder_preferences
                .select_profile(koru_store_core::ids::ProfileId::from_uuid(
                    current_profile.as_uuid(),
                ));
            // Who this window is, for anything it writes into a document. The
            // profile is where a person has already told us their name, and this
            // is the only place the container hears about it.
            self.actor = self
                .pane_context
                .as_ref()
                .and_then(|(profiles, id, _, _)| profiles.iter().find(|p| p.id == *id))
                .and_then(|p| koru_workspace::actor_label(Some(&p.name), Some(&p.email), None));
            // The explore column keeps its own copy, and `refresh_explore` only
            // hands one over when this says there is a new one to hand.
            self.context_stale = true;
            self.refresh_explore_context();
            self.push_manage_profiles_context();
        }
        changed
    }

    /// Hand the measurements to whichever tabs are showing them.
    ///
    /// The shell pushes to the *pane*, which is this container — so a container
    /// that did not forward this would leave the manager showing a dash for
    /// everything, which is exactly what it did the first time.
    fn set_reminder_startup(&mut self, facts: koru_window::ReminderStartupFacts) -> bool {
        let changed = self.routine_startup.observe(facts.start_on_login);
        self.reminder_preferences
            .set_startup_facts(crate::reminder_settings::StartupFacts {
                start_on_login: facts.start_on_login,
                reminder_explained: facts.explained,
            })
            | changed
    }

    fn reminder_startup_result(
        &mut self,
        result: koru_workspace_host::ReminderStartupResult,
    ) -> bool {
        self.reminder_preferences.finish_startup(result)
    }

    fn reminder_snooze(&mut self, intent: koru_workspace_host::ReminderSnoozeIntent) -> bool {
        tracing::info!(
            target: "koru::notification_activation",
            profile = %intent.profile.to_storage(),
            workspace = %intent.entity.workspace().to_storage(),
            document = %intent.entity.document().to_storage(),
            node = %intent.entity.node(),
            reminder = %intent.reminder.to_storage(),
            occurrence = %intent.occurrence.to_storage(),
            "Koru reminder controller began native Snooze management"
        );
        self.reminders.open_snooze(
            reminders::Target {
                profile: intent.profile,
                entity: intent.entity,
            },
            intent.reminder,
            intent.occurrence,
        );
        true
    }

    fn set_profile_workspace_counts(
        &mut self,
        counts: std::collections::HashMap<ProfileId, usize>,
    ) -> bool {
        self.profile_workspace_counts = counts.clone();
        let changed = self.explore.set_profile_workspace_counts(counts.clone());
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.set_workspace_counts(counts.clone()))
            }
            _ => false,
        }) | changed
    }
    fn set_profile_workspaces(
        &mut self,
        workspaces: std::collections::HashMap<ProfileId, Vec<koru_core::WorkspaceEntry>>,
    ) -> bool {
        let changed = self.explore.set_profile_workspaces(workspaces);
        if changed {
            self.workspace_controller.borrow().invalidate();
        }
        changed
    }
    fn show_first_minutes(&mut self, owner: &str, profile: &str, workspace: &str) -> bool {
        MainView::show_first_minutes(self, owner, profile, workspace)
    }

    fn set_retained_profiles(&mut self, profiles: Vec<ProfileSummary>) -> bool {
        if self.retained_profiles == profiles {
            return false;
        }
        self.retained_profiles = profiles;
        self.push_manage_profiles_context();
        true
    }

    fn set_hidden_profile_count(&mut self, count: usize) -> bool {
        if self.hidden_profile_count == count {
            return false;
        }
        self.hidden_profile_count = count;
        self.push_manage_profiles_context();
        true
    }

    fn account_scoped_result(
        &mut self,
        owner_scope: u64,
        generation: u64,
        result: koru_agent_wire::AccountOperationResult,
    ) -> bool {
        // The first local Profile the reconciliation says was deleted, which
        // is the one the controller blocks on: its page carries the choice.
        let deleted_local = match &result {
            koru_agent_wire::AccountOperationResult::ProfileLifecycleReconciliation {
                profiles,
            } => self.pane_context.as_ref().and_then(|(local, _, _, _)| {
                profiles.iter().find_map(|lifecycle| {
                    if lifecycle.lifecycle_state
                        != koru_agent_wire::AccountProfileLifecycleState::Deleted
                    {
                        return None;
                    }
                    local
                        .iter()
                        .find(|profile| {
                            profile.id.to_storage() == lifecycle.profile_id
                                && profile
                                    .account
                                    .as_deref()
                                    .is_some_and(|account| account.starts_with("koru:"))
                        })
                        .map(|profile| profile.id)
                })
            }),
            _ => None,
        };
        let opened = owner_scope == self.account_scope
            && deleted_local
                .is_some_and(|profile| self.open_manage(crate::manage::Page::Profile(profile)));
        let changed = self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.complete_scoped(owner_scope, generation, result.clone()))
            }
            _ => false,
        });
        // Targeted results intentionally chain (Status -> Inspect -> Profiles
        // -> local CAS). Each link leaves through the ordinary PaneRequest
        // queue in this same event-loop turn, never through an idle poll.
        self.sync_cloud_cache();
        opened | changed | self.drain_manage_profiles_request()
    }

    fn account_command_failed(
        &mut self,
        failure: koru_workspace_host::account_ui::CommandFailure,
    ) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.account_command_failed(failure))
            }
            _ => false,
        })
    }

    fn account_command_admitted(
        &mut self,
        admission: koru_workspace_host::account_ui::CommandAdmission,
    ) -> bool {
        let changed = self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.account_command_admitted(admission))
            }
            _ => false,
        });
        changed | self.drain_manage_profiles_request()
    }

    fn connected_profile_connection_paused(
        &mut self,
        owner_scope: u64,
        profile: ProfileId,
        retry: koru_agent_wire::AccountCommand,
    ) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.connection_paused(owner_scope, profile, retry.clone()))
            }
            _ => false,
        })
    }

    fn connected_profile_ready(&mut self, owner_scope: u64, profile: ProfileId) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.connection_ready(owner_scope, profile))
            }
            _ => false,
        })
    }

    fn set_account_state(&mut self, state: koru_agent_wire::AccountState) -> bool {
        if self.account_state == state {
            return false;
        }
        let was_note_limit_paused = self.account_state.cloud_note_limit_paused;
        let account_changed = self.account_state.active_scope != state.active_scope
            || self.account_state.active_account_id != state.active_account_id;
        self.account_state = state.clone();
        let note_limit_notice = state.cloud_note_limit_paused
            && !was_note_limit_paused
            && self.show_cloud_note_limit_notice();
        if account_changed
            || matches!(
                state.stage,
                koru_agent_wire::AccountStage::SignedOut
                    | koru_agent_wire::AccountStage::Cancelled
                    | koru_agent_wire::AccountStage::Failed
                    | koru_agent_wire::AccountStage::Unavailable
            )
        {
            self.cloud_cache = None;
        }
        let explore_changed = self.explore.set_account_state(&state);
        let scope_changed = self.account_scope != state.active_scope;
        self.account_scope = state.active_scope;
        if scope_changed {
            self.profile_lifecycle_reconciled_generation = None;
        }
        let should_reconcile = state.stage == koru_agent_wire::AccountStage::SignedIn
            && self.profile_lifecycle_reconciled_generation.is_none();
        // A command result advances generation too. Reconciliation must not
        // enqueue another reconciliation in response to its own completion.
        if !matches!(
            state.stage,
            koru_agent_wire::AccountStage::SignedIn
                | koru_agent_wire::AccountStage::Refreshing
                | koru_agent_wire::AccountStage::Restoring
        ) {
            self.profile_lifecycle_reconciled_generation = None;
        } else if should_reconcile {
            self.profile_lifecycle_reconciled_generation = Some(state.generation);
        }
        let changed = self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.set_account(state.clone()))
            }
            _ => false,
        });
        // Account state can enqueue a targeted session inspection. Promote it
        // immediately so the maintenance pass that delivered the state also
        // drains the request; no extra click or key press is required.
        let reconciled = should_reconcile
            && self.ask_pane(PaneRequest::AccountOwned {
                owner_scope: self.account_scope,
                command: koru_agent_wire::AccountCommand::ReconcileProfileLifecycles,
            });
        changed
            | explore_changed
            | reconciled
            | note_limit_notice
            | self.drain_manage_profiles_request()
    }

    fn account_result(
        &mut self,
        generation: u64,
        result: koru_agent_wire::AccountOperationResult,
    ) -> bool {
        self.account_scoped_result(self.account_scope, generation, result)
    }
    fn local_profile_account_bound(&mut self, profile: ProfileId) -> bool {
        let changed = self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.local_profile_account_bound(profile))
            }
            _ => false,
        });
        changed | self.drain_manage_profiles_request()
    }

    fn connected_profile_creation_failed(&mut self, message: &str) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.connected_profile_creation_failed(message))
            }
            _ => false,
        })
    }

    fn connected_profile_creation_conflict(&mut self) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.connected_profile_creation_conflict())
            }
            _ => false,
        })
    }

    fn show_profile_manager(&mut self, profile: ProfileId) -> bool {
        self.open_manage(crate::manage::Page::Profile(profile))
    }

    fn create_profile_with_workspace(
        &mut self,
        request: koru_api_client::CreateProfileWithWorkspace,
        reply: std::sync::mpsc::Sender<
            koru_store_core::errors::Result<koru_api_client::CreatedProfile>,
        >,
    ) -> bool {
        self.workspace_controller
            .borrow_mut()
            .create_profile(request, reply);
        self.arm_workspaces_poll();
        true
    }

    fn ensure_live_workspace(
        &mut self,
        owner: koru_store_core::ProfileId,
        name: String,
        attempt: u64,
        reply: std::sync::mpsc::Sender<
            koru_store_core::errors::Result<koru_api_client::EnsuredWorkspace>,
        >,
    ) -> bool {
        self.workspace_controller
            .borrow_mut()
            .ensure_live(owner, name, attempt, reply);
        self.arm_workspaces_poll();
        true
    }

    fn workspace_retired(&self, profile: ProfileId, workspace: WorkspaceId) -> bool {
        self.workspace_controller
            .borrow()
            .row(crate::manage::workspaces::catalog_workspace(workspace))
            .is_some_and(|row| {
                row.authority == koru_workspaces_ui::Authority::Verified
                    && (row.archived
                        || row.deleted
                        || row.owner != crate::manage::workspaces::catalog_profile(profile))
            })
    }

    fn profile_has_live_content(&self, profile: ProfileId) -> bool {
        self.workspace_controller
            .borrow()
            .catalog_rows()
            .is_some_and(|rows| {
                rows.iter().any(|row| {
                    row.owner == crate::manage::workspaces::catalog_profile(profile)
                        && row.verified_live()
                })
            })
    }

    fn profile_removal(
        &self,
        profile: ProfileId,
    ) -> Option<Option<koru_store_core::profile_removal::RemovalMark>> {
        self.workspace_controller
            .borrow()
            .profile_removal_state(crate::manage::workspaces::catalog_profile(profile))
    }

    fn set_profile_wait(
        &mut self,
        waiting: Option<koru_workspace_host::profile_wait::ProfileWait>,
    ) -> bool {
        if self.search_only || self.feedback_only || self.support_only || self.fab_only {
            return false;
        }
        if !self.profile_wait.set(waiting) {
            return false;
        }
        let label = self
            .profile_wait
            .waiting
            .as_ref()
            .map(|wait| profile_wait::message(&wait.reading, crate::format::lang()));
        self.explore.set_workspace_waiting(label);
        self.context_stale = true;
        self.refresh_explore_context();
        true
    }

    fn local_profile_restored(&mut self, profile: ProfileId) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.local_profile_restored(profile))
            }
            _ => false,
        })
    }

    fn local_profile_restore_failed(&mut self, message: &str) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.local_profile_restore_failed(message))
            }
            _ => false,
        })
    }

    fn local_profile_account_bind_failed(&mut self, profile: ProfileId, code: &str) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.local_profile_account_bind_failed(profile, code))
            }
            _ => false,
        })
    }

    fn local_profile_removed(&mut self, profile: ProfileId) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.local_profile_removed(profile))
            }
            _ => false,
        })
    }

    fn local_profile_remove_failed(&mut self, profile: ProfileId, code: &str) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.local_profile_remove_failed_for(profile, code))
            }
            _ => false,
        })
    }

    fn deleted_profile_continued_offline(&mut self, profile: ProfileId) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.deleted_profile_continued_offline(profile))
            }
            _ => false,
        })
    }

    fn deleted_profile_continue_offline_failed(&mut self, profile: ProfileId) -> bool {
        self.each_tab_mut(|tab| match &mut tab.view {
            TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) => {
                view.delegate(|c| c.deleted_profile_continue_offline_failed(profile))
            }
            _ => false,
        })
    }
    /// **Nothing shows these any more.**
    ///
    /// The manager's table carried per-workspace documents, files, storage,
    /// backups and index figures, and the shell pushed them here in a
    /// profile-wide batch. The shared surface draws none of them: a
    /// `WorkspaceStat` is `koru-workspace-host`'s type, and a surface Koru
    /// Terminal and Koru AI also host may not name it (SP-8b). The hook stays
    /// because the shell's side of it does; it forwards to nobody, and the
    /// container stops asking for a refresh.
    fn set_workspace_stats(&mut self, _stats: Vec<koru_workspace_host::WorkspaceStat>) -> bool {
        false
    }

    fn report_error(&mut self, error: koru_workspace_host::ErrorReport) -> bool {
        self.show_error(error)
    }

    fn show_notice(&mut self, message: String) -> bool {
        self.toast = Some((
            koru_ui::Toast::new(message, None, Instant::now()),
            ToastPayload::None,
        ));
        true
    }

    fn show_notice_open_another_profile(&mut self, message: String) -> bool {
        self.toast = Some((
            koru_ui::Toast::new(message, Some("Open another Profile"), Instant::now()),
            ToastPayload::OpenProfiles,
        ));
        true
    }

    fn show_notice_reveal(&mut self, message: String, path: PathBuf) -> bool {
        let action = koru_workspace_host::reveal::is_supported().then_some("Show");
        self.toast = Some((
            koru_ui::Toast::new(message, action, Instant::now()),
            if action.is_some() {
                ToastPayload::Reveal(path)
            } else {
                ToastPayload::None
            },
        ));
        true
    }

    /// **The consent step**, and the one place a download can be agreed to.
    ///
    /// A `Confirm` rather than a fourth copy of the panel recipe, and
    /// `Confirm::asking` rather than `Confirm::new` because downloading a model
    /// destroys nothing — what it keeps from that type is the half that
    /// matters here: **Enter is Cancel**, so a modal appearing under somebody's
    /// hands cannot be agreed to by a keystroke they had already begun.
    ///
    /// The list names each model's size, licence and who to credit, and all
    /// three come off the *signed* descriptor by way of
    /// `koru_voice_consent::Terms` — so what is on the screen is exactly what
    /// is written into the record afterwards.
    fn show_voice_consent(
        &mut self,
        offer: koru_workspace_host::voice_install::VoiceOffer,
    ) -> bool {
        // A question already on the screen is not replaced by another: the one
        // that is up is the one somebody is reading.
        if let Some((_, subject)) = self.confirm.as_ref() {
            // **Name the dialog that is in the way.** "A question is already
            // up" was true and useless: the whole difficulty of a stuck
            // confirm is that nothing on screen says which one it is.
            tracing::info!(
                target: "koru::voice",
                subject = ?subject,
                "a voice consent step was refused by a question already up"
            );
            return false;
        }
        let lang = crate::format::lang();
        self.confirm = Some((
            koru_ui::Confirm::asking(
                koru_i18n::t(lang, koru_i18n::Key::VoiceConsentTitle),
                // One line per model, not a paragraph of joined licences:
                // with two models the sentence had stopped being readable.
                offer.consent_body(lang),
                koru_i18n::t(lang, koru_i18n::Key::VoiceConsentAccept),
                koru_i18n::t(lang, koru_i18n::Key::VoiceConsentCancel),
            ),
            ConfirmSubject::VoiceConsent,
        ));
        // **Success was silent, and that hid the shape of the failure.** Two
        // offers arriving a millisecond apart look identical in the log to one
        // offer meeting a dialog somebody left open, and only the first is a
        // bug in this code.
        tracing::info!(
            target: "koru::voice",
            "a voice consent step is now on screen"
        );
        true
    }

    fn show_voice_download(&mut self, message: String, fraction: Option<f32>) -> bool {
        self.toast = Some((
            koru_ui::Toast::new(
                message,
                Some(koru_i18n::t(
                    crate::format::lang(),
                    koru_i18n::Key::VoiceStop,
                )),
                Instant::now(),
            )
            .with_progress(voice_progress(fraction))
            .with_monospace_digits(),
            ToastPayload::VoiceDownload,
        ));
        true
    }

    fn update_voice_download(&mut self, message: String, fraction: Option<f32>) -> bool {
        if let Some((toast, ToastPayload::VoiceDownload)) = self.toast.as_mut() {
            toast.set_progress(message, voice_progress(fraction), Instant::now());
        }
        // Consumed even when the toast is gone: this container owns the
        // download's feedback, and recreating a surface somebody closed would
        // make the × mean nothing.
        true
    }

    fn cancel_voice_download(&mut self, message: String) -> bool {
        if let Some((toast, ToastPayload::VoiceDownload)) = self.toast.as_mut() {
            toast.set_progress(
                message,
                koru_ui::ProgressMode::Indeterminate,
                Instant::now(),
            );
            // **The action goes immediately**, which is DESIGN's contract: an
            // accepted Stop cannot be asked for twice.
            toast.set_action(None);
        }
        true
    }

    fn clear_voice_download(&mut self) -> bool {
        if matches!(
            self.toast.as_ref().map(|(_, payload)| payload),
            Some(ToastPayload::VoiceDownload)
        ) {
            self.toast = None;
            return true;
        }
        false
    }

    fn show_import_progress(
        &mut self,
        message: String,
        progress: koru_workspace_host::ImportNoticeProgress,
    ) -> bool {
        let progress = match progress {
            koru_workspace_host::ImportNoticeProgress::Indeterminate => {
                koru_ui::ProgressMode::Indeterminate
            }
            koru_workspace_host::ImportNoticeProgress::Determinate(fraction) => {
                koru_ui::ProgressMode::Determinate(fraction)
            }
        };
        self.toast = Some((
            koru_ui::Toast::new(message, Some("Stop"), Instant::now()).with_progress(progress),
            ToastPayload::ImportProgress,
        ));
        true
    }

    fn cancel_import_progress(&mut self, message: String) -> bool {
        if let Some((toast, ToastPayload::ImportProgress)) = self.toast.as_mut() {
            toast.set_progress(
                message,
                koru_ui::ProgressMode::Indeterminate,
                Instant::now(),
            );
            toast.set_action(None);
        }
        true
    }

    fn update_import_progress(
        &mut self,
        message: String,
        progress: koru_workspace_host::ImportNoticeProgress,
    ) -> bool {
        let progress = match progress {
            koru_workspace_host::ImportNoticeProgress::Indeterminate => {
                koru_ui::ProgressMode::Indeterminate
            }
            koru_workspace_host::ImportNoticeProgress::Determinate(fraction) => {
                koru_ui::ProgressMode::Determinate(fraction)
            }
        };
        if let Some((toast, ToastPayload::ImportProgress)) = self.toast.as_mut() {
            toast.set_progress(message, progress, Instant::now());
        }
        // This container owns import feedback even when the person dismissed
        // it. Consuming an update without recreating the toast is intentional.
        true
    }

    fn clear_import_progress(&mut self) -> bool {
        if matches!(
            self.toast.as_ref().map(|(_, payload)| payload),
            Some(ToastPayload::ImportProgress)
        ) {
            self.toast = None;
            return true;
        }
        false
    }

    fn show_import_notice(
        &mut self,
        message: String,
        target: koru_workspace_host::ImportNoticeTarget,
    ) -> bool {
        let (action, payload) = reader_offer::import_notice_action(target);
        self.toast = Some((
            koru_ui::Toast::new(message, Some(action), Instant::now()),
            payload,
        ));
        true
    }

    fn show_import_notice_reading(
        &mut self,
        message: String,
        target: koru_workspace_host::ImportNoticeTarget,
        reading: koru_workspace_host::reader_offer::ImportReading,
    ) -> bool {
        self.show_import_reading(message, target, reading)
    }

    fn reader_answered(&mut self, state: Option<&koru_store_wire::reader::ReaderState>) -> bool {
        self.reader_answered_toast(state)
    }

    fn show_import_preview(&mut self, preview: koru_workspace_host::ImportPreview) -> bool {
        self.import_dialog = Some(ImportDialog::new(preview));
        true
    }

    /// A document tab asked to pop out into its own window. Drained by the
    /// shell, which is the only thing that can open one.
    fn take_wants_popout(&mut self) -> Option<NodeId> {
        self.wants_popout.take()
    }

    /// A session the Agents navigator asked to move to a new window (Q-E7 P8).
    /// Drained by the shell, which duplicates a container and seats it there.
    fn take_wants_session_popout(&mut self) -> Option<koru_session_protocol::SessionId> {
        self.wants_session_popout.take()
    }

    /// Seat `session` as a tab in this (freshly duplicated) container — the
    /// receiving end of another window's *Move to new window*, and of the
    /// notification area's Agents rows. Attaches by id, never launches, the
    /// same open-or-focus the navigator's click takes.
    fn open_session_tab(&mut self, session: koru_session_protocol::SessionId) -> bool {
        self.open_session_tab_for_existing(session)
    }

    /// Whether a tab here is bound to `session` — the shell's routing fact
    /// for a tray Agents click: the pane already showing it is the one asked.
    fn shows_session(&self, session: koru_session_protocol::SessionId) -> bool {
        self.session_tab_for(session).is_some()
    }

    /// The tray's Agents ▸ New: the agent profiles, centred — which one to
    /// start stays the person's choice.
    fn open_new_session_chooser(&mut self) -> bool {
        self.open_agent_profiles()
    }

    /// A chat to open as a tab — a search hit, a `koru://chat/…` link, an
    /// overlay hit. Ids that are not uuids are refused rather than guessed at.
    fn open_chat_tab(&mut self, chat: &str, block: Option<&str>) -> bool {
        let Ok(chat) = uuid::Uuid::parse_str(chat) else {
            return false;
        };
        let block = match block.map(uuid::Uuid::parse_str) {
            None => None,
            Some(Ok(block)) => Some(koru_ai_ui::MessageBlockId::from_uuid(block)),
            Some(Err(_)) => return false,
        };
        self.open_ai_chat_tab_at(koru_ai_ui::ChatId::from_uuid(chat), block)
    }

    /// Open `doc` as a tab — the receiving end of a popped-out window's "restore
    /// as a tab". The same path a document pill takes, so a restored tab lands
    /// exactly where opening it fresh would.
    fn restore_tab(&mut self, ws: &WorkspaceDoc, doc: NodeId) {
        self.open_node(ws, doc);
    }

    /// This is the tab container — the thing a popped-out window restores into.
    fn is_container(&self) -> bool {
        true
    }

    fn take_wants_sharing_toggle(&mut self) -> bool {
        self.active_editing_leaf()
            .is_some_and(|leaf| View::take_wants_sharing_toggle(leaf))
    }

    fn take_wants_image(&mut self) -> Option<NodeId> {
        if let Some(root) = self.canvas_wants_image() {
            return Some(root);
        }
        let active = self.tabs().active();
        let want = self
            .active_editing_leaf()
            .and_then(|leaf| View::take_wants_image(leaf));
        if want.is_some() {
            // Remembered so the file the shell comes back with lands in
            // the tab that asked, not wherever the focus went while the
            // picker was open — it is a blocking dialog.
            self.image_request = Some(active);
        }
        want
    }

    fn take_wants_attachment(&mut self) -> Option<NodeId> {
        let active = self.tabs().active();
        let want = self
            .active_editing_leaf()
            .and_then(|leaf| View::take_wants_attachment(leaf));
        if want.is_some() {
            koru_workspace_host::attach_debug!(
                "mainview take_wants_attachment tab={active} node={want:?}"
            );
            self.attachment_request = Some(active);
        }
        want
    }

    fn take_wants_create_tag(&mut self) -> Option<(Vec<NodeId>, String)> {
        // Only the active tab can have asked — the chooser is modal to it.
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_create_tag(leaf))
    }

    fn take_wants_join_new_list(&mut self) -> Option<(Vec<NodeId>, String, Option<String>)> {
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_join_new_list(leaf))
    }

    fn take_wants_workspace_word(&mut self) -> Option<(String, String)> {
        // Likewise: the context menu that raised it was the active tab's.
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_workspace_word(leaf))
    }

    /// **No tab is remembered**, unlike the image and attachment requests
    /// above. Those cross a blocking file dialog, so the tab that asked has to
    /// be recorded before the focus can move; a dictation is begun in the same
    /// pass and routed by [`View::dictate`], which asks where a typed character
    /// would go *now*.
    fn take_wants_dictation(&mut self) -> bool {
        // A chat's microphone, in the pane or in a chat tab (D103).
        if self.take_chat_wants_dictation() {
            return true;
        }
        self.active_editing_leaf()
            .is_some_and(|leaf| View::take_wants_dictation(leaf))
    }

    fn set_tag_table(&mut self, tags: &[koru_core::system::TagEntry]) -> bool {
        // Kept for tabs opened later, and forwarded to every leaf on every
        // push — each leaf compares against its own copy, so an unchanged
        // push costs a Vec compare per tab and no work. Forwarding only on a
        // container-level change was the tempting shape, and it starves a tab
        // opened after the last change.
        self.tag_table = tags.to_vec();
        let mut changed = false;
        for tab in self.tabs_mut().iter_mut() {
            if let Some(l) = tab.view.retained_leaf_mut() {
                changed |= View::set_tag_table(l, tags);
            }
        }
        changed
    }

    /// The list table, pushed into the rail **and** into the leaves.
    ///
    /// It used to stop at the rail, on the reasoning that a list is only ever
    /// drawn there while a tag resolves inside a document. The due chip is what
    /// changed that: a task in a list wears its list's colour, so a document
    /// now has to resolve a `ListId` too, and the leaves are forwarded to on
    /// every push for the reason [`set_tag_table`](Self::set_tag_table) gives
    /// — a tab opened since the last change still has to be told, and a leaf
    /// that already has the table answers the compare and no work.
    fn set_list_table(&mut self, lists: &[koru_core::system::ListNode]) -> bool {
        let moved = self.list_table != lists;
        if moved {
            self.list_table = lists.to_vec();
        }
        let mut changed = false;
        for tab in self.tabs_mut().iter_mut() {
            if let Some(l) = tab.view.retained_leaf_mut() {
                changed |= View::set_list_table(l, lists);
            }
        }
        // The Tasks tab needs the table too — a membership chip draws the
        // list's *name* — but it is given it in `refresh_tasks_context`, which
        // runs whether or not the table moved. A tab opened since the last
        // change would never be told from here.
        if moved {
            changed |= self.refresh_rail_lists();
        }
        changed
    }

    /// The rail's "+ New list", on its way to the workspace's system document.
    /// Taken rather than read, the tag request's contract exactly.
    fn take_wants_create_list(&mut self) -> Option<koru_workspace_host::tasks::ListCreate> {
        self.wants_create_list.take()
    }

    /// The rail's renames, recolours and deletions, on the same journey. Taken
    /// rather than read, and drained whole: two of them can have happened
    /// between two turns.
    fn take_wants_list_edits(&mut self) -> Vec<koru_workspace_host::tasks::ListEdit> {
        std::mem::take(&mut self.list_edits)
    }

    /// Every Tasks page this window shows, so the shell makes its document
    /// exist and says where it stands.
    fn take_wants_page_documents(&mut self) -> Vec<koru_core::ids::PageKey> {
        let mut pages = Vec::new();
        self.each_tab_mut(|tab| {
            if let TabView::Tasks(t) = &tab.view
                && let Some(page) = t.page_key()
                && !pages.contains(&page)
            {
                pages.push(page);
            }
            false
        });
        pages
    }

    /// The shell's answer for one page, to every Tasks tab on it — and the
    /// activation a Tasks tab in front owes once it knows its document, the
    /// same request selecting it would make.
    fn set_page_state(&mut self, state: &koru_workspace::pages::PageState) -> bool {
        let mut changed = false;
        let unresolved: Vec<_> = state
            .attachments
            .iter()
            .copied()
            .filter(|id| {
                !self.entity_file_kinds.contains_key(id)
                    && !self
                        .entries
                        .as_ref()
                        .is_some_and(|entries| entries.iter().any(|entry| entry.id == *id))
                    && self.entity_faces_requested.insert(*id)
            })
            .map(|id| koru_store_core::ids::DocumentId::from_uuid(id.as_uuid()))
            .collect();
        if !unresolved.is_empty() {
            self.entity_search.request_document_faces(unresolved);
        }
        let faces = self.attachment_faces(&state.attachments);
        self.each_tab_mut(|tab| {
            if let TabView::Tasks(t) = &mut tab.view {
                changed |= t.set_page_state(state);
                if t.page_key() == Some(state.page) {
                    changed |= t.set_attachment_faces(faces.clone());
                }
            }
            false
        });
        let front = self.tabs().active_tab();
        if matches!(front.view, TabView::Tasks(_))
            && let Some(doc) = front.edits()
            && self.active_document != Some(doc)
            // Asked once, not once per sweep: this runs every turn until the
            // shell's announcement lands, and a second ask for a document
            // the shell has by then activated is answered with a second
            // announcement — which landed as an untitled tab (round 2).
            && !self.tasks_activation.contains(&doc)
        {
            let home = front.home_workspace();
            self.note_tasks_activation(doc);
            self.ask_pane(koru_workspace_host::PaneRequest::ActivateDocument {
                document: doc,
                workspace: home,
            });
        }
        changed
    }

    fn take_wants_page_attachments(&mut self) -> Vec<koru_core::ids::PageKey> {
        std::mem::take(&mut self.wants_page_attachment)
    }

    /// Documents open in a tab of their own that the window has not yet
    /// been told the page of.
    fn take_wants_page_of(&mut self) -> Vec<koru_core::DocumentId> {
        let known = &self.page_of;
        let mut wanted: Vec<koru_core::DocumentId> = self
            .panes
            .iter_groups()
            .flat_map(|(_, group)| group.iter_tabs())
            .filter(|tab| matches!(tab.view, TabView::Leaf(_)))
            .filter_map(|tab| tab.document)
            .filter(|id| !known.contains_key(id))
            .collect();
        wanted.sort();
        wanted.dedup();
        wanted
    }

    /// The shell's answer: a document is a list's note, a bucket's, or
    /// nobody's. Every leaf over it learns its default list.
    fn set_page_of(
        &mut self,
        document: koru_core::DocumentId,
        page: Option<koru_core::ids::PageKey>,
    ) -> bool {
        self.page_of.insert(document, page);
        let default_list = match page {
            Some(koru_core::ids::PageKey::List(list)) => Some(list),
            _ => None,
        };
        let mut changed = false;
        self.each_tab_mut(|tab| {
            if tab.document == Some(document)
                && let TabView::Leaf(leaf) = &mut tab.view
                && Editing::view(leaf).default_list != default_list
            {
                Editing::view_mut(leaf).default_list = default_list;
                changed = true;
            }
            false
        });
        if page.is_some() {
            // Its title is resolved, never its root text: the row that would
            // show the root text goes, at the next catch-up, where the
            // document is in hand.
            self.hide_page_title_rows = true;
        }
        changed
    }

    fn take_wants_page_retry(&mut self) -> Vec<koru_core::ids::PageKey> {
        let mut pages = Vec::new();
        self.each_tab_mut(|tab| {
            if let TabView::Tasks(t) = &mut tab.view
                && t.take_wants_retry()
                && let Some(page) = t.page_key()
            {
                pages.push(page);
            }
            false
        });
        pages
    }

    fn take_wants_page_decisions(
        &mut self,
    ) -> Vec<(koru_core::ids::PageKey, koru_workspace::pages::PageDecision)> {
        let mut out = Vec::new();
        self.each_tab_mut(|tab| {
            if let TabView::Tasks(t) = &mut tab.view
                && let Some(decision) = t.take_wants_decision()
                && let Some(page) = t.page_key()
            {
                out.push((page, decision));
            }
            false
        });
        out
    }

    /// The Tasks tab's ticks, removals and captures, on their way to the
    /// workspace. The list request's contract exactly, one layer along.
    fn take_wants_run_pills(&mut self) -> Vec<koru_workspace_host::runpill::RunPill> {
        std::mem::take(&mut self.pending_run_pills)
    }

    fn take_wants_schedule_pills(
        &mut self,
    ) -> Vec<koru_workspace_host::schedulepill::SchedulePill> {
        std::mem::take(&mut self.pending_schedule_pills)
    }

    fn take_wants_task_commands(&mut self) -> Vec<koru_workspace_host::tasks::TaskCommand> {
        MainView::take_wants_task_commands(self)
    }

    fn task_command_failed(
        &mut self,
        command: &koru_workspace_host::tasks::TaskCommand,
        error: &str,
    ) -> bool {
        MainView::task_command_failed(self, command, error)
    }

    fn task_command_landed(&mut self, landed: &koru_workspace_host::tasks::Landed) -> bool {
        MainView::task_command_landed(self, landed)
    }

    fn task_command_rejected(
        &mut self,
        command: &koru_workspace_host::tasks::TaskCommand,
        error: &str,
    ) -> bool {
        self.task_command_failed_at(command, error, true)
    }

    fn task_command_observed(&mut self, landed: &koru_workspace_host::tasks::Landed) -> bool {
        self.tasks_changed_with(crate::tasks_view::query::WriteRequirement::of_landed(
            landed,
        ));
        true
    }

    /// Forwarded to every leaf on every push, exactly as the tag table is — a
    /// tab opened after the last workspace switch has to be told too, or a
    /// copy made in it would say it came from nowhere.
    fn set_workspace(&mut self, workspace: Option<koru_core::WorkspaceId>) -> bool {
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let Some(l) = tab.view.retained_leaf_mut() {
                    changed |= View::set_workspace(l, workspace);
                }
            }
        }
        changed
    }

    fn insert_attachment(
        &mut self,
        ws: &mut WorkspaceDoc,
        node: NodeId,
        files: &[(koru_core::DocumentId, String)],
    ) {
        let before = ws.version();
        let i = self
            .attachment_request
            .take()
            .unwrap_or(self.tabs().active());
        koru_workspace_host::attach_debug!(
            "mainview insert_attachment tab={i} node={node:?} n={}",
            files.len()
        );
        let leaf = match self.tabs_mut().get_mut(i).map(|tab| &mut tab.view) {
            Some(TabView::Leaf(l)) => Some(l),
            // The note above a Tasks page asked, through the same `/attach`.
            Some(TabView::Tasks(t)) => t.body_leaf_mut(),
            Some(TabView::MiniApp(app)) if app.owns(ws) => app.leaf_mut(),
            _ => None,
        };
        if let Some(l) = leaf {
            View::insert_attachment(l, ws, node, files);
        }
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
    }

    fn attachment_cancelled(&mut self, ws: &mut WorkspaceDoc, node: NodeId) {
        let i = self
            .attachment_request
            .take()
            .unwrap_or(self.tabs().active());
        koru_workspace_host::attach_debug!("mainview attachment_cancelled tab={i} node={node:?}");
        let leaf = match self.tabs_mut().get_mut(i).map(|tab| &mut tab.view) {
            Some(TabView::Leaf(l)) => Some(l),
            Some(TabView::Tasks(t)) => t.body_leaf_mut(),
            Some(TabView::MiniApp(app)) if app.owns(ws) => app.leaf_mut(),
            _ => None,
        };
        if let Some(l) = leaf {
            View::attachment_cancelled(l, ws, node);
        }
    }

    fn take_wants_save_diagram_as(
        &mut self,
        ws: &WorkspaceDoc,
    ) -> Option<koru_workspace_host::SaveDiagram> {
        let request = self
            .ai_chat
            .take_diagram_save()
            .map(|prepared| koru_workspace_host::SaveDiagram {
                title: prepared.scene().acc_title.clone().unwrap_or_default(),
                prepared,
            })
            .or_else(|| match self.active_view() {
                TabView::MiniApp(app) if app.owns(ws) => app
                    .focused_leaf()
                    .and_then(|leaf| View::take_wants_save_diagram_as(leaf, ws)),
                TabView::Leaf(l) => View::take_wants_save_diagram_as(l, ws),
                TabView::AiChat(chat) => View::take_wants_save_diagram_as(chat, ws),
                _ => None,
            })?;
        // The route a file's Save takes: a pane request the shell serves
        // against this window, whose device rasterises the PNG. Converted
        // here and `None` returned, so the shell's own drain finds nothing.
        self.ask_pane(PaneRequest::SaveDiagram(request));
        None
    }

    fn take_wants_copy_diagram(&mut self) -> Option<koru_workspace_host::CopyDiagram> {
        let request = self
            .ai_chat
            .take_diagram_copy()
            .map(|prepared| koru_workspace_host::CopyDiagram { prepared })
            .or_else(|| match self.active_view() {
                TabView::MiniApp(app) => app.focused_leaf().and_then(View::take_wants_copy_diagram),
                TabView::Leaf(l) => View::take_wants_copy_diagram(l),
                TabView::AiChat(chat) => View::take_wants_copy_diagram(chat),
                _ => None,
            })?;
        // The save's route, for the same reason: this window's device
        // rasterises the bitmap.
        self.ask_pane(PaneRequest::CopyDiagram(request));
        None
    }

    fn take_wants_file_action(
        &mut self,
    ) -> Option<(koru_core::DocumentId, koru_workspace_host::FileAction)> {
        let action = self
            .active_editing_leaf()
            .and_then(|leaf| View::take_wants_file_action(leaf));
        // Handle every action here and return None so the shell's service_images
        // path does not also try. Open/Save use the same PaneRequest path as the
        // Explore Files menu (which already works); Reveal stays local.
        match action {
            Some((file, koru_workspace_host::FileAction::Open)) => {
                koru_workspace_host::attach_debug!(
                    "mainview Open → PaneRequest::OpenFile file={}",
                    file.to_storage()
                );
                self.ask_pane(PaneRequest::OpenFile(file));
                None
            }
            Some((file, koru_workspace_host::FileAction::Save)) => {
                koru_workspace_host::attach_debug!(
                    "mainview Save → PaneRequest::SaveFile file={}",
                    file.to_storage()
                );
                self.ask_pane(PaneRequest::SaveFile(file));
                None
            }
            Some((file, koru_workspace_host::FileAction::Reveal)) => {
                koru_workspace_host::attach_debug!(
                    "mainview Reveal → explore Files file={}",
                    file.to_storage()
                );
                self.reveal_file_in_explorer(file);
                None
            }
            Some((file, koru_workspace_host::FileAction::Restore)) => {
                koru_workspace_host::attach_debug!(
                    "mainview Restore → PaneRequest::RestoreDocuments file={}",
                    file.to_storage()
                );
                self.ask_pane(PaneRequest::RestoreDocuments(vec![file]));
                None
            }
            None => None,
        }
    }

    fn begin_file_image_open(&mut self, file: koru_core::DocumentId) -> bool {
        self.begin_file_image(file)
    }

    fn show_file_image(
        &mut self,
        file: koru_core::DocumentId,
        name: String,
        image: std::sync::Arc<koru_ui::media_viewer::ViewerImage>,
    ) -> bool {
        self.receive_file_image(file, name, image)
    }

    fn take_wants_copy_image(&mut self) -> Option<String> {
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_copy_image(leaf))
    }

    fn take_wants_open_image(
        &mut self,
        ws: &WorkspaceDoc,
    ) -> Option<koru_workspace_host::OpenDocumentImage> {
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_open_image(leaf, ws))
    }

    fn show_document_image(
        &mut self,
        node: NodeId,
        title: String,
        image: std::sync::Arc<koru_ui::media_viewer::ViewerImage>,
    ) -> bool {
        let Some(leaf) = self.active_editing_leaf() else {
            return false;
        };
        View::show_document_image(leaf, node, title, image)
    }

    fn take_wants_save_image_as(&mut self) -> Option<koru_workspace_host::SaveDocumentImage> {
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_save_image_as(leaf))
    }

    fn take_wants_save_reading(&mut self) -> Option<String> {
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_save_reading(leaf))
    }

    fn show_file_reading(
        &mut self,
        file: koru_core::DocumentId,
        details: Result<koru_workspace_host::reading_details::ReadingDetails, String>,
    ) -> bool {
        let current = self.current_workspace();
        for (_, group) in self.panes.iter_groups_mut() {
            let found = group.tabs().iter().position(|tab| {
                matches!(&tab.view,
                TabView::Ocr(view) if view.file == file && view.workspace == current)
            });
            if let Some(index) = found {
                let tab = group.tabs_mut().get_mut(index).expect("existing OCR tab");
                if let Ok(details) = &details {
                    tab.label = format!("ocr:{}", details.name);
                }
                if let TabView::Ocr(view) = &mut tab.view {
                    view.receive(details);
                }
                group.widths_stale = true;
                return true;
            }
        }
        false
    }

    fn take_wants_reading_offers(&mut self) -> Option<String> {
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_reading_offers(leaf))
    }

    fn take_wants_read_again(&mut self) -> Option<String> {
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_read_again(leaf))
    }

    /// A file's answer is this view's own (the Files menu); a picture's goes
    /// to the document whose menu asked.
    fn set_reading_offers(
        &mut self,
        target: &koru_workspace_host::reading_file::ReadingTarget,
        offers: Option<koru_workspace_host::reading_requests::ReadingOffers>,
    ) -> bool {
        match target {
            koru_workspace_host::reading_file::ReadingTarget::File(file) => {
                self.take_file_reading_offers(*file, offers)
            }
            koru_workspace_host::reading_file::ReadingTarget::Picture { .. } => self
                .active_editing_leaf()
                .is_some_and(|leaf| View::set_reading_offers(leaf, target, offers)),
        }
    }

    fn take_wants_copy_html(&mut self) -> Option<(String, String)> {
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_copy_html(leaf))
    }

    /// A picture's read words are the document's that shows it, as its
    /// menu's offers are.
    fn take_wants_picture_texts(&mut self) -> Vec<String> {
        self.active_editing_leaf()
            .map(|leaf| View::take_wants_picture_texts(leaf))
            .unwrap_or_default()
    }

    fn set_picture_text(&mut self, hash: &str, text: Option<&str>) -> bool {
        self.active_editing_leaf()
            .is_some_and(|leaf| View::set_picture_text(leaf, hash, text))
    }

    fn apply_pending_image_cut(&mut self, ws: &mut WorkspaceDoc) -> bool {
        let before = ws.version();
        let done = self
            .active_editing_leaf()
            .is_some_and(|leaf| View::apply_pending_image_cut(leaf, ws));
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
        done
    }

    fn take_wants_paste_image(&mut self) -> Option<koru_workspace_host::PasteTarget> {
        if let Some(target) = self.canvas_wants_paste() {
            return Some(target);
        }
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_paste_image(leaf))
    }

    fn take_wants_paste_rich(&mut self) -> Option<(koru_workspace_host::PasteTarget, String)> {
        self.active_editing_leaf()
            .and_then(|leaf| View::take_wants_paste_rich(leaf))
    }

    fn insert_image(
        &mut self,
        ws: &mut WorkspaceDoc,
        node: NodeId,
        hash: &str,
        mime: &str,
        width: Option<u32>,
        height: Option<u32>,
    ) {
        if self.canvas_insert_image(ws, node, (hash, mime), width, height) {
            return;
        }
        let before = ws.version();
        let i = self.image_request.take().unwrap_or(self.tabs().active());
        match self.tabs_mut().get_mut(i).map(|t| &mut t.view) {
            Some(TabView::MiniApp(app)) if app.owns(ws) => {
                if let Some(leaf) = app.leaf_mut() {
                    View::insert_image(leaf, ws, node, hash, mime, width, height);
                }
            }
            Some(TabView::Leaf(l)) => View::insert_image(l, ws, node, hash, mime, width, height),
            Some(TabView::Tasks(t)) => {
                if let Some(l) = t.body_leaf_mut() {
                    View::insert_image(l, ws, node, hash, mime, width, height);
                }
            }
            _ => {}
        }
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
    }

    fn append_image(
        &mut self,
        ws: &mut WorkspaceDoc,
        hash: &str,
        mime: &str,
        width: Option<u32>,
        height: Option<u32>,
    ) {
        if self.canvas_append_image(ws, (hash, mime), width, height) {
            return;
        }
        let before = ws.version();
        match self.active_view() {
            TabView::MiniApp(app) if app.owns(ws) => {
                if let Some(leaf) = app.focused_leaf() {
                    View::append_image(leaf, ws, hash, mime, width, height);
                }
            }
            TabView::Leaf(l) => View::append_image(l, ws, hash, mime, width, height),
            TabView::Tasks(t) => {
                if let Some(l) = t.body_leaf_in(ws) {
                    View::append_image(l, ws, hash, mime, width, height);
                }
            }
            _ => {}
        }
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
    }

    fn paste_images(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: Option<koru_workspace_host::PasteTarget>,
        images: &[koru_workspace_host::PastedImage],
    ) {
        if self.canvas_insert_images(ws, images) {
            return;
        }
        let before = ws.version();
        let landed = match self.active_view() {
            TabView::MiniApp(app) if app.owns(ws) => {
                if let Some(leaf) = app.focused_leaf() {
                    View::paste_images(leaf, ws, target, images);
                    true
                } else {
                    false
                }
            }
            TabView::Leaf(l) => {
                View::paste_images(l, ws, target, images);
                true
            }
            // The note above a Tasks page, while it has the keyboard and
            // `ws` is its document — the paired boundary's substitution.
            TabView::Tasks(t) => match t.body_leaf_in(ws) {
                Some(l) => {
                    View::paste_images(l, ws, target, images);
                    true
                }
                None => false,
            },
            _ => false,
        };
        if landed {
            // New image children just landed under the active document — the
            // explore column's cache of the library is stale. The per-frame
            // `adopt` would catch it next frame; this makes it immediate.
            self.explore_stale = true;
        }
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
    }

    fn paste_text(&mut self, ws: &mut WorkspaceDoc, text: &str) {
        self.size_focused_input();
        let (view, doc) = self.tabs_mut().active_mut().doc(ws);
        let before = doc.version();
        match view {
            TabView::MiniApp(app) if app.owns(doc) => {
                if let Some(leaf) = app.focused_leaf() {
                    View::paste_text(leaf, doc, text);
                }
            }
            TabView::Leaf(l) => View::paste_text(l, doc, text),
            TabView::Tasks(t) => {
                if let Some(l) = t.body_leaf_in(doc) {
                    View::paste_text(l, doc, text);
                }
            }
            _ => {}
        }
        let changed = doc.version() != before;
        if changed {
            self.settle_paste(ws);
        }
    }

    /// The placeholder belongs to the document tab that asked. A canvas draws
    /// none: its image still arrives, through `finish_image_import`'s default
    /// route below.
    fn begin_image_import(
        &mut self,
        ws: &WorkspaceDoc,
        ticket: koru_workspace_host::ImageTicket,
        place: &koru_workspace_host::ImagePlace,
    ) {
        // `/image` names the tab that asked; the blocking picker may have let
        // the focus wander.
        let i = match place {
            koru_workspace_host::ImagePlace::Convert(_) => {
                self.image_request.unwrap_or(self.tabs().active())
            }
            _ => self.tabs().active(),
        };
        let leaf = match self.tabs_mut().get_mut(i).map(|t| &mut t.view) {
            Some(TabView::Leaf(l)) => Some(l),
            // The note above a Tasks page imports the same way.
            Some(TabView::Tasks(t)) => t.body_leaf_mut(),
            Some(TabView::MiniApp(app)) if app.owns(ws) => app.leaf_mut(),
            _ => None,
        };
        if let Some(l) = leaf {
            View::begin_image_import(l, ws, ticket, place);
        }
    }

    fn size_image_import(
        &mut self,
        ticket: koru_workspace_host::ImageTicket,
        sizes: &[(u32, u32)],
    ) {
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.iter_tabs_mut() {
                let leaf = match &mut tab.view {
                    TabView::Leaf(l) => Some(l),
                    TabView::Tasks(t) => t.body_leaf_mut(),
                    TabView::MiniApp(app) => app.leaf_mut(),
                    _ => None,
                };
                if let Some(l) = leaf
                    && l.holds_image_import(ticket)
                {
                    View::size_image_import(l, ticket, sizes);
                }
            }
        }
    }

    /// To the tab drawing the placeholder, whichever pane it is in. The shell
    /// only finishes an import while its document is the one in front, so
    /// that tab's document is `ws`. With no tab holding it — a canvas asked,
    /// or the tab was closed — the routes these images always took.
    fn finish_image_import(
        &mut self,
        ws: &mut WorkspaceDoc,
        ticket: koru_workspace_host::ImageTicket,
        place: koru_workspace_host::ImagePlace,
        images: &[koru_workspace_host::PastedImage],
    ) {
        let before = ws.version();
        let mut place = Some(place);
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.iter_tabs_mut() {
                let leaf = match &mut tab.view {
                    TabView::Leaf(l) => Some(l),
                    TabView::Tasks(t) => t.body_leaf_mut(),
                    TabView::MiniApp(app) if app.owns(ws) => app.leaf_mut(),
                    _ => None,
                };
                if let Some(l) = leaf
                    && l.holds_image_import(ticket)
                    && let Some(place) = place.take()
                {
                    View::finish_image_import(l, ws, ticket, place, images);
                }
            }
        }
        match place {
            None => {
                // The `/image` ask, if this was one, is answered.
                self.image_request = None;
                self.explore_stale = true;
                if ws.version() != before {
                    self.adopt_siblings(ws);
                }
            }
            Some(koru_workspace_host::ImagePlace::Paste(target)) => {
                View::paste_images(self, ws, target, images)
            }
            Some(koru_workspace_host::ImagePlace::Append) => {
                for image in images {
                    View::append_image(
                        self,
                        ws,
                        &image.hash,
                        &image.mime,
                        image.width,
                        image.height,
                    );
                }
            }
            Some(koru_workspace_host::ImagePlace::Convert(node)) => {
                if let Some(image) = images.first() {
                    View::insert_image(
                        self,
                        ws,
                        node,
                        &image.hash,
                        &image.mime,
                        image.width,
                        image.height,
                    );
                }
            }
        }
    }

    fn end_image_import(&mut self, ticket: koru_workspace_host::ImageTicket) -> bool {
        let mut drawn = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.iter_tabs_mut() {
                if let Some(l) = tab.view.retained_leaf_mut() {
                    drawn |= View::end_image_import(l, ticket);
                }
            }
        }
        drawn
    }

    fn image_mip_side(&self) -> Option<koru_workspace_host::ImageMipSide> {
        self.active_editing_leaf_ref()
            .and_then(|leaf| View::image_mip_side(leaf))
    }

    fn paste_rich(
        &mut self,
        ws: &mut WorkspaceDoc,
        target: Option<koru_workspace_host::PasteTarget>,
        blocks: &[koru_workspace_host::RichBlock],
    ) {
        self.size_focused_input();
        let (view, doc) = self.tabs_mut().active_mut().doc(ws);
        let before = doc.version();
        let landed = match view {
            TabView::MiniApp(app) if app.owns(doc) => {
                if let Some(leaf) = app.focused_leaf() {
                    View::paste_rich(leaf, doc, target, blocks);
                    true
                } else {
                    false
                }
            }
            TabView::Leaf(l) => {
                View::paste_rich(l, doc, target, blocks);
                true
            }
            TabView::Tasks(t) => match t.body_leaf_in(doc) {
                Some(l) => {
                    View::paste_rich(l, doc, target, blocks);
                    true
                }
                None => false,
            },
            _ => false,
        };
        let changed = doc.version() != before;
        if landed {
            // Like `paste_images`: image blocks landed under the active document,
            // so the explore column's library cache is stale.
            self.explore_stale = true;
        }
        if changed {
            self.settle_paste(ws);
        }
    }

    fn open_move_to(&mut self) -> bool {
        self.open_move_to_here()
    }

    fn set_move_to_workspace_entries(
        &mut self,
        workspace: WorkspaceId,
        entries: Vec<koru_core::explore::ExploreEntry>,
    ) -> bool {
        let Some(surface) = self.move_to.as_mut() else {
            return false;
        };
        surface.set_workspace_entries(workspace, entries);
        true
    }

    fn transfer_failed(&mut self) -> bool {
        let had = self.move_undo.is_some() || self.toast.is_some();
        self.move_undo = None;
        self.toast = None;
        had
    }

    /// **Ctrl+Tab is the quick switch, hold-to-cycle.** The first press stands
    /// the list up on the tab used before this one; each further press moves
    /// the highlight. Letting go of Control goes (see [`set_mods`]); Enter or
    /// a click on a row goes, Escape or a click elsewhere puts it away.
    fn cycle_tab(&mut self, delta: i32) -> bool {
        if let Some(switch) = self.quick_switch.as_mut() {
            switch.step(delta);
            return true;
        }
        self.quick_switch = quick_switch::QuickSwitch::new(self.quick_switch_entries(), delta);
        self.quick_switch.is_some()
    }

    fn restore(&mut self, ws: &Workspace, settings: &Settings) {
        koru_editor::emoji::restore_usage(&settings.emoji_recents);
        chat_status::restore(&settings.chat_seen);
        bot_onboard::restore(&settings.bot_setup);
        self.explore.restore_rail_order(&settings.rail_order);
        koru_editor::emoji::set_preferred_skin_tone(koru_editor::emoji::parse_skin_tone(
            &settings.emoji_skin_tone,
        ));
        self.preferences = settings.clone();
        // Before the tabs are rebuilt, which read it as each chat is made.
        self.link_previews_moved |= self.apply_link_previews(settings.link_previews);
        // A token, so a third mode is a name rather than a second flag. One
        // this build does not know reopens on Documents.
        match crate::panes::explore::NavigatorMode::parse(&settings.navigator_mode) {
            Some(crate::panes::explore::NavigatorMode::Home) => self.explore.show_home(),
            Some(crate::panes::explore::NavigatorMode::Files) => self.explore.show_files(),
            Some(crate::panes::explore::NavigatorMode::Tasks) => self.explore.show_tasks(),
            Some(crate::panes::explore::NavigatorMode::Artifacts) => self.explore.show_artifacts(),
            Some(crate::panes::explore::NavigatorMode::Chats) => self.explore.show_chats(),
            Some(crate::panes::explore::NavigatorMode::Canvases) => self.explore.show_canvases(),
            Some(crate::panes::explore::NavigatorMode::Socials) => self.explore.show_socials(),
            Some(crate::panes::explore::NavigatorMode::Bots) => self.explore.show_bots(),
            _ => self.explore.show_documents(),
        }
        self.restore_session(ws, settings);
        if let Some((document, node, match_text)) = self.deferred_navigation.take() {
            self.pane_requests.push_back(PaneRequest::Navigate {
                target: koru_workspace_host::NavigationTarget::Document { document, node },
                match_text,
                disposition: koru_workspace_host::SearchTargetDisposition::CurrentWindow,
            });
        }
        // After the session tabs, not before: a cold `--open`, pinned jump-list,
        // or global-search target must win over the last active session tab.
        if let Some(target) = self.deferred_search_target.take() {
            View::open_search_target(
                self,
                &ws.ws,
                target.document,
                target.node,
                target.trash_root,
                target.match_text.as_deref(),
            );
        }
        self.wake_workspaces_tab();
    }

    fn on_workspace_switched(&mut self, ws: &Workspace, settings: &Settings) {
        // **Workspace tabs: per workspace** — this workspace's own tabs, which
        // the shell has adopted into `tabs`, replace the focused column's
        // Main strip. Pins stay. With *Shared* tabs the strip stays.
        if settings.tabs_per_workspace {
            self.adopt_workspace_strip(ws, settings);
        }
        // What is collapsed is per workspace. **The pane's width is not**: it
        // is left exactly as it is across a switch.
        // Nor is the quick filter: it was typed over the other workspace.
        self.explore.clear_all_quick_filters();
        let collapsed = settings
            .workspace
            .map(|id| settings.collapsed_in(id).to_vec())
            .unwrap_or_default();
        self.explore.set_collapsed(collapsed);
        let shut = settings
            .workspace
            .map(|id| settings.collapsed_lists_in(id).to_vec())
            .unwrap_or_default();
        self.explore.rail_mut().set_collapsed(shut);
        self.explore_stale = true;
        self.entries = None;
        // Reseat each open leaf against its document room when it is still
        // parked; the active tab is reseated by the shell before this call.
        for t in self.tabs_mut().iter_mut() {
            if t.draft.is_some() || t.whats_new.is_some() {
                continue;
            }
            if let Some(doc_id) = t.document
                && let Some(doc) = ws.document(doc_id)
            {
                t.view.reseat(doc);
                continue;
            }
            t.view.reseat(&ws.ws);
        }
        self.relayout();
        self.wake_workspaces_tab();
    }

    fn capture(&self, settings: &mut Settings) {
        settings.emoji_recents = koru_editor::emoji::recent_usage();
        settings.emoji_skin_tone =
            koru_editor::emoji::skin_tone_token(koru_editor::emoji::preferred_skin_tone())
                .to_owned();
        settings.navigator_mode = self.explore.navigator_mode().token().to_owned();
        settings.chat_seen = chat_status::capture();
        settings.bot_setup = bot_onboard::capture();
        settings.rail_order = self.explore.rail_order_storage();
        self.capture_session(settings);
    }

    fn maintenance_deadline(&self) -> Option<Instant> {
        self.maintenance_clock().map(|(at, _)| at)
    }

    fn maintenance_clock(&self) -> Option<(Instant, &'static str)> {
        let active_tab = self
            .panes
            .iter_groups()
            .filter_map(|(_, group)| group.tabs().active_tab().view.maintenance_clock())
            .min_by_key(|(at, _)| *at);
        let ai_chat = if self.ai_visible() {
            self.ai_chat.maintenance_clock()
        } else {
            self.ai_chat
                .listing_deadline()
                .map(|at| (at, "view:ai_listing"))
        };
        let clocks: [Option<(Instant, &'static str)>; 39] = [
            self.files_reader
                .pending
                .then(|| (Instant::now() + Duration::from_millis(50), "view:files")),
            self.file_preview
                .as_ref()
                .and_then(file_preview::FilePreview::maintenance_deadline)
                .map(|at| (at, "view:file_preview")),
            self.file_images
                .viewer
                .as_ref()
                .and_then(koru_ui::media_viewer::MediaViewer::maintenance_deadline)
                .map(|at| (at, "view:media")),
            self.profile_wait_deadline()
                .map(|at| (at, "view:profile_wait")),
            self.support
                .as_ref()
                .and_then(|s| s.maintenance_deadline())
                .map(|at| (at, "view:support")),
            self.tooltip
                .maintenance_deadline()
                .map(|at| (at, "view:tooltip")),
            self.explore_preview_deadline
                .map(|at| (at, "view:explore_preview")),
            self.entity_search.pending().then(|| {
                (
                    Instant::now() + std::time::Duration::from_millis(16),
                    "view:entity_search",
                )
            }),
            self.search
                .as_ref()
                .and_then(koru_workspace_host::View::maintenance_deadline)
                .map(|at| (at, "view:search")),
            active_tab,
            // A Routine's note saves by itself, in front or not.
            self.panes
                .iter_groups()
                .flat_map(|(_, group)| group.iter_tabs())
                .filter_map(|tab| match &tab.view {
                    TabView::RoutineNote(note) => note.deadline(),
                    _ => None,
                })
                .min()
                .map(|at| (at, "view:routine_note")),
            // An open font picker waiting for the scan looks again soon.
            self.font_picker_waiting().then(|| {
                (
                    Instant::now() + std::time::Duration::from_millis(100),
                    "view:font_picker",
                )
            }),
            self.socials_navigation_deadline()
                .map(|at| (at, "view:socials")),
            self.document_history
                .deadline()
                .map(|at| (at, "view:history")),
            // Only while the Cloud tab is the section showing — a hidden one
            // has no clock, which is the same bargain History keeps.
            self.cloud_sync.deadline().map(|at| (at, "view:cloud_sync")),
            self.task_counts
                .deadline()
                .map(|at| (at, "view:task_counts")),
            // A task from search is being read off-thread: look again soon.
            self.search_landing.pending().then(|| {
                (
                    Instant::now() + std::time::Duration::from_millis(16),
                    "view:search_landing",
                )
            }),
            self.document_appearances
                .deadline()
                .map(|at| (at, "view:appearances")),
            self.welcome_progress
                .deadline()
                .map(|at| (at, "view:welcome")),
            self.task_pages_deadline().map(|at| (at, "view:task_pages")),
            self.reminders.deadline().map(|at| (at, "view:reminders")),
            self.reminder_shell
                .maintenance_deadline()
                .map(|at| (at, "view:reminder_shell")),
            self.routine_startup
                .deadline()
                .map(|at| (at, "view:routine_startup")),
            ai_chat,
            self.link_device
                .as_ref()
                .and_then(LinkDevice::maintenance_deadline)
                .map(|at| (at, "view:link_device")),
            self.workspaces_poll_due
                .map(|at| (at, "view:workspaces_poll")),
            self.run_pill_deadline().map(|at| (at, "view:run_pill")),
            // **Only while an answer is owed** to a Chats view that is
            // showing: an idle list is never a reason to wake.
            (self.explore.showing_chats() && self.explore.chats_awaiting()).then(|| {
                (
                    Instant::now() + std::time::Duration::from_millis(50),
                    "view:explore_chats",
                )
            }),
            // The same for the Bots roster: only while an answer is owed to
            // a roster that is showing.
            (self.explore.showing_bots() && self.explore.bots_awaiting()).then(|| {
                (
                    Instant::now() + std::time::Duration::from_millis(50),
                    "view:explore_bots",
                )
            }),
            // While the shown roster holds a running Bot (e.g. a Routine whose
            // tab is not open), re-read activity on a slow cadence so finished
            // work clears instead of animating forever.
            self.explore
                .showing_bots()
                .then(|| self.explore.bots().activity_deadline())
                .flatten()
                .map(|at| (at, "view:explore_bots_activity")),
            // And while the window waits to learn whose a conversation it
            // was asked to open is (Bots P1.8, B1).
            self.bot_labels.awaiting().then(|| {
                (
                    Instant::now() + std::time::Duration::from_millis(50),
                    "view:bot_labels",
                )
            }),
            // And while the Trash in front waits for the Bot owner (S14).
            self.bot_trash.awaiting().then(|| {
                (
                    Instant::now() + std::time::Duration::from_millis(50),
                    "view:bot_trash",
                )
            }),
            // The New bot dialog's creation and agent reads, only while it
            // stands and one is on its way (O155).
            self.new_bot_deadline().map(|at| (at, "view:new_bot")),
            // **Every moving Bot face, at the one clock's next step**, and
            // `None` while no working Bot's face is on screen.
            self.bot_faces_deadline().map(|at| (at, "view:bot_faces")),
            // **Not `tabs().active_tab()`, deliberately.** A feedback report is
            // sent by a worker that outlives the tab that wrote it, so the
            // window keeps ticking for it whatever is in front — otherwise a
            // failure would wait for the next click to be noticed, which is
            // exactly what the old in-view receiver did.
            crate::feedback::outbox::deadline().map(|at| (at, "view:feedback_outbox")),
            // **The meter's 10 Hz tick, and `None` whenever nothing is being
            // said.** Deliberately here and not in `animating`: that one is the
            // shell's 8 ms wake, and a level meter does not need 125 frames a
            // second — see `mainview::dictation`.
            self.dictation_deadline().map(|at| (at, "view:dictation")),
            // **The countdown's four wakes, and `None` everywhere else** — an
            // idle window is never woken by the recorder.
            self.recording_deadline().map(|at| (at, "view:recording")),
            // **A chat's ring, at the status frame, only while one turns on
            // screen** — and a background chat tab's news only while its
            // reply is on its way (D83). An idle window asks for nothing.
            self.chat_status_deadline()
                .map(|at| (at, "view:chat_status")),
            // An account's usage reading, sign-in or its check on its way.
            crate::agent_accounts::deadline().map(|at| (at, "view:agent_accounts")),
        ];
        clocks.into_iter().flatten().min_by_key(|(at, _)| *at)
    }

    fn maintain(&mut self, ws: &mut WorkspaceDoc, now: Instant) -> bool {
        self.last_maintain_ambient_only = false;
        let link_previews_moved = std::mem::take(&mut self.link_previews_moved);
        let preview_changed = self.maintain_explore_preview(now);
        let files_reader_changed = self.maintain_files_reader();
        self.drain_settings_requests();
        self.refresh_help();
        if self.support.is_some() || self.fab.is_some() {
            // Serviced by the background pass, which runs in both loop paths.
            return false;
        }
        // Refresh OS locale/timezone at most every 5 s; update `now_ms` every
        // tick so reminder parsing stays accurate without paying Win32 locale
        // and IANA zone syscalls on every maintenance pass.
        if now.saturating_duration_since(self.reminder_env_refreshed_at) >= Duration::from_secs(5) {
            self.reminder_environment = reminder_environment();
            self.reminder_env_refreshed_at = now;
        } else {
            self.reminder_environment.resolution.now_ms = chrono::Utc::now().timestamp_millis();
        }
        poll_terminal_prefs();
        let fonts_arrived = self.font_picker_fill();
        // **Where a delegated run's own folder goes** (ADR-365). Polled here
        // rather than read when the modal opens, because opening the modal may
        // touch no disk and this is the only thread that could.
        let delegate_folder = self.maintain_delegate_folder();
        let delegation_requested = self.drain_delegate_request();
        let delegation_answered = self.maintain_delegation() | self.maintain_routine_timing();
        self.refresh_device_names();
        let root_sync_changed = self.refresh_root_sync();
        let welcome_ticks = self.welcome_progress.maintain(now);
        if welcome_ticks {
            self.sync_welcome_lists();
        }
        let run_pills = self.maintain_run_pills(now)
            | self.maintain_canvas_runs()
            | self.maintain_canvas(ws)
            | self.drain_run_pill_open()
            | self.drain_schedule_pill_open();
        let reminder_requested = self.drain_reminder_request();
        let reminder_management_requested = self.drain_reminder_management_request(ws);
        let reminder_context_requested = self.drain_reminder_context_request(ws);
        let reminder_profile = self.ensure_reminder_profile();
        let reminder_global_handoff = self.drain_global_reminder_handoff(ws);
        let reminder_inspector_labels = self.context_view.set_reminder_label(
            koru_i18n::t(crate::format::lang(), koru_i18n::Key::Reminder).to_owned(),
        );
        let reminder_context_lost = self
            .reminders
            .creation_owner()
            .is_some_and(|(target, identity)| !self.reminder_target_is_active(&target, identity))
            && self.reminders.cancel_creation();
        let reminder_surface_context_lost = self.reminder_creation.is_open()
            && self.reminders.creation_owner().is_none()
            && self
                .reminders
                .current_target()
                .zip(self.reminder_creation.node())
                .is_none_or(|(target, node)| !self.reminder_target_node_is_active(target, node));
        if reminder_surface_context_lost {
            self.reminders.close_management();
            self.reminder_creation.close_context();
        }
        let reminder_due_changed =
            self.reminders
                .creation_owner()
                .is_some_and(|(target, identity)| {
                    if !self.reminder_target_is_active(&target, identity) {
                        return false;
                    }
                    let due = koru_editor::reminders::due_anchor(ws, identity.node);
                    self.reminders.refresh_due_anchor(&target, identity, due)
                });
        let reminder_changed = self.reminders.maintain();
        if self
            .reminders
            .take_settings_change(self.reminder_preferences.model.profile())
        {
            self.reminder_preferences.refresh_selected_settings();
        }
        let reminder_surface_changed = self.sync_reminder_creation_surface(ws);
        let reminder_presence = self.reminders.has_reminders();
        let reminder_presence_changed =
            reminder_presence.is_some_and(|any| self.observe_reminders(any));
        while let Some(resolution) = self.reminders.take_submitted_request() {
            self.pending_reminder_submissions.push_back(resolution);
        }
        // Submission is the document-mutating maintenance event. The exact
        // command text leaves immediately; Store completion updates only the
        // temporary pill carrying this request token.
        let reminder_submitted = self.apply_pending_reminder_submissions(ws);
        while let Some(resolution) = self.reminders.take_cancelled_request() {
            self.pending_reminder_cancels.push_back(resolution);
        }
        let reminder_cancelled = self.apply_pending_reminder_cancels(ws);
        // Worker completions and catalog events wake every window. Drain the
        // owning controller even when Manage is closed or in the background.
        let refresh_stats = self.poll_manage_workspaces()
            | self.drain_workspace_requests()
            | self.maintain_profile_wait(now);
        if self.workspaces_poll_due.is_some_and(|due| now >= due) {
            self.workspaces_poll_due = None;
        }
        self.arm_workspaces_poll_at(now);
        // A deep-link caption follows a heading nobody here is editing, and
        // nothing announces that. Two seconds is the same tick the pane context
        // already runs on, and the work is one indexed query per linked
        // document -- which is a handful, not a workspace.
        if self
            .deep_links_polled
            .is_none_or(|last| now.duration_since(last) >= DEEP_LINK_POLL)
        {
            self.deep_links_polled = Some(now);
            self.refresh_deep_link_outlines();
        }
        let feedback_failed = self.drain_feedback_outbox(now);
        let telemetry_changed = self.maintain_telemetry_consent();
        let tooltip_changed = self.tooltip.maintain(now);
        let link_device_changed = self
            .link_device
            .as_mut()
            .is_some_and(|dialog| dialog.maintain(now));
        let search_changed = self
            .search
            .as_mut()
            .is_some_and(|search| search.maintain(ws, now));
        // Move to… and the @ entity picker share EntitySearch; only one is
        // open at a time, and both must not drain the same poll.
        let faces_changed = self.poll_entity_faces(ws);
        let entity_changed = if self.move_to.is_some() {
            self.poll_move_to_search()
        } else {
            // Both, and in this order: an outline is a separate answer on the
            // same reader, and the picker's query answer must not swallow the
            // maintenance pass that would have delivered it.
            let headings = self.poll_entity_headings();
            self.poll_entity_picker() || headings
        };
        let entity_changed = entity_changed || faces_changed;
        let history_target = self.history_target();
        let history_visible = self.snapshot_target_agrees()
            && self.context.is_open()
            && self.context_view.section() == Section::History;
        let history_changed = self
            .document_history
            .maintain(history_target, history_visible, now);
        if history_changed {
            self.context_view
                .set_history(self.document_history.rows(), self.document_history.status());
        }
        // **The Cloud tab, on the same terms as History**: one target, visible
        // only while its own section is showing, and a push into chrome only
        // when the lines actually moved.
        let cloud_visible = self.snapshot_target_agrees()
            && self.context.is_open()
            && self.context_view.section() == Section::CloudSync;
        let cloud_context = self.cloud_context(cloud_visible);
        let cloud_changed =
            self.cloud_sync
                .maintain(history_target, cloud_visible, &cloud_context, now);
        if cloud_changed {
            // The sweep is owed again whenever the lines moved: that is the
            // tick the poll landed on, and it is cheaper than a second clock.
            self.cloud_images_due |= cloud_visible;
            self.push_cloud_lines();
        }
        // **Midnight, once, before either panel is asked anything.** One clock
        // read on the tick this window already runs, compared against the day
        // the watch last saw; on a move, both surfaces are invalidated through
        // the door a mutation already uses, so the next refresh recomputes
        // `windows_now()` and every bucket edge with it. A tab in the background
        // is invalidated by the visibility change when it comes forward, which
        // is what `TaskListPanel::maintain` has always done.
        let rolled = self.day_rolled(chrono::Local::now().date_naive());
        // The rail's numbers. Visible means *the tasks mode is on screen*: a
        // sidebar showing documents, or shut, makes no task traffic at all.
        let rail_visible = self.sidebar.is_open() && self.explore.showing_tasks();
        // The Store said this workspace's attributed nodes changed: a task
        // moved on another device, a colour set in another window. Read once
        // here, because two readers hang off it — the tasks surfaces below
        // and the navigator's colours and priority flags, which have no
        // clock of their own.
        let store_said_changed = self.task_events.take_changed(self.current_workspace());
        if store_said_changed {
            self.document_appearances.changed(now);
        }
        let appearances_changed = self.document_appearances.maintain(
            self.sidebar.is_open()
                && self.explore.navigator_mode() == crate::panes::explore::NavigatorMode::Documents,
            self.task_events.live(),
            now,
        );
        if appearances_changed {
            self.explore
                .set_document_appearances(self.document_appearances.rows.clone());
        }
        // The Store said this workspace's tasks changed — a move on another
        // device, a tick in another window. The same door a write from this
        // window uses, so the rail and the page ask now rather than on their
        // half-minute timers.
        if store_said_changed {
            self.tasks_changed();
        }
        let told = self.task_events.live();
        self.task_counts.set_event_driven(told);
        let counts_changed = self
            .task_counts
            .maintain(self.current_workspace(), rail_visible, now);
        if counts_changed {
            // **The rail's numbers go to the rail and nowhere else.** The Tasks
            // page used to be handed them too, for the teaching state's gate;
            // with that state gone the page is drawn entirely from its own
            // answer, which is what stops it disagreeing with the number beside
            // the queue it is showing.
            self.explore
                .rail_mut()
                .set_counts(self.task_counts.counts());
            self.refresh_rail_lists();
        }
        // *Search everywhere for …* under a quick filter that found nothing.
        if let Some(text) = self.explore.take_wants_search() {
            self.open_search();
            if let Some(search) = self.search.as_mut() {
                search.type_query(&text);
            }
        }
        if self.explore.take_quick_filter_stale() {
            self.explore_stale = true;
        }
        let landing_changed = self.finish_search_landing(now);
        let context_tasks_changed = self.refresh_context_tasks(ws) | landing_changed;
        let workspace = self.current_workspace();
        let mut page_changed = self.maintain_task_pages(now, told);
        // Home's Today page, fed the same way: its panel asks only while the
        // tab is in front, and the facts it draws from are compared before
        // they are stored, so a frame with nothing new costs the compares.
        let home_recents = self.recent_documents();
        let home_runs: Vec<koru_runs_ui::RunRow> = if koru_features::agent_views() {
            self.run_index.rows().to_vec()
        } else {
            Vec::new()
        };
        let home_name = self
            .explore
            .profile()
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let home_offline = self.store_trouble.is_some();
        for (_, group) in self.panes.iter_groups_mut() {
            let group_active = group.active();
            for (i, tab) in group.tabs_mut().iter_mut().enumerate() {
                if let TabView::Home(page) = &mut tab.view {
                    let in_front = i == group_active;
                    if page.feed(
                        &home_name,
                        home_recents.clone(),
                        home_runs.clone(),
                        home_offline,
                    ) {
                        page_changed = true;
                    }
                    let today = crate::panes::explore::rail::RailTarget::Bucket(
                        koru_core::tasks::Bucket::Today,
                    );
                    if page
                        .panel_mut()
                        .maintain(workspace, Some(today), in_front, now)
                    {
                        page_changed = true;
                    }
                }
            }
        }
        if self.explore.home_nav_mut().set_recents(home_recents) {
            page_changed = true;
        }
        // A finished comparison opens (or refreshes) the diff tab, once.
        let mut history_extras = false;
        if let Some(comparison) = self.document_history.take_new_comparison() {
            self.open_diff_tab(comparison);
            history_extras = true;
        }
        // An "unchanged" probe answer turns the open snapshot prompt into a
        // rename of the entry nothing diverged from. A prompt already closed
        // (or a "changed" answer) leaves everything as it is.
        if let Some(probe) = self.document_history.take_probe()
            && let Some(target) = probe
            && let Some(prompt) = self.snapshot_prompt.as_mut()
        {
            prompt.become_rename(&mut self.engine, target.key, target.label);
            history_extras = true;
        }
        // The session tabs' pass: reconcile which tab holds the controller,
        // then drain what the backend queued (`Wake::Session` woke this loop;
        // nothing here touches the session socket).
        let session_changed = self.maintain_sessions();
        // The run tabs' pass: tell each run view the things only a window
        // knows, take what its worker said, and perform the verbs it cannot
        // send itself — the session handover, *Re-run*, and opening a result
        // as a tab. Nothing here reaches a run: that is another thread's,
        // and it is the only one there is. The result tabs are folded in on
        // the same pass, for the same reason.
        let runs_changed = self.maintain_runs()
            | self.maintain_mini_app_artifacts()
            | self.maintain_mini_app_pins();
        // Schedule invalidations are pushed by the gateway watch. This pass
        // joins their fired RunIds against the run index just maintained above;
        // it starts no poll and performs no I/O on the window thread.
        let schedules_changed = self.maintain_schedules(runs_changed);
        // The artifacts column's reader answered: fold it in on the pass
        // that is already running, never on a timer of its own.
        let artifacts_changed = self.maintain_artifacts();
        // The presence probe answered since the last pass: the `+` menu's
        // profile rows may dim (or undim) without the pointer moving.
        let probe_changed = self.profile_probe.take_dirty();
        // Not short-circuited: the report is taken note of either way, or
        // the next pass would find it moved again.
        let clis_moved = self.agent_cli_report_moved();
        let agent_rows_changed = (probe_changed || clis_moved) && self.sync_agent_providers();
        // Agent accounts moved — a reading, a sign-in checked, a switch.
        let accounts_changed = self.maintain_agent_accounts();
        // An open *Agents* flyout drops the agents the answer says are not
        // here (`refresh_open_agent_flyout`); the repaint is `probe_changed`'s.
        if probe_changed {
            self.refresh_open_agent_flyout();
        }
        // **Only while Add… is standing.** This snapshot exists to notice the
        // chat list arriving under an open flyout, and `recent_chats` clones
        // its titles — a tick with no menu up must not pay for an answer
        // nobody is waiting on. `refresh_open_plus_chats` asks the same
        // question again; it is the precondition of the operation, this is the
        // guard on the work.
        let plus_menu_open = matches!(
            self.menu.as_ref().map(|m| &m.subject),
            Some(MenuSubject::NewTab)
        );
        let chats_before =
            plus_menu_open.then(|| self.ai_chat.recent_chats(context_menu::PLUS_RECENT_MAX));
        let ai_changed = if self.ai_visible() {
            let changed = self.ai_chat.maintain(now);
            self.ai_diagrams.maintain(&mut self.ai_chat) || changed
        } else {
            self.ai_chat.drain_updates()
        };
        if ai_changed
            && let Some(before) = chats_before
            && before != self.ai_chat.recent_chats(context_menu::PLUS_RECENT_MAX)
        {
            self.refresh_open_plus_chats();
        }
        let ai_credential_saved = self.save_pending_ai_credential();
        // The Chats view's pass, **after** the pane's updates were drained so
        // news it just heard is acted on this pass: told by every chat surface
        // when the list changed, and folding in its reader's answer — never
        // on a timer.
        let (chats_changed, chat_status_ambient_tick) = self.maintain_chats();
        let bots_changed = self.maintain_bots();
        // The New bot dialog's pass, then every Bot face's pose: after the
        // chat statuses and the roster's activity, which say who works.
        let (faces_structural, bot_faces_ambient_tick) = self.sync_bot_faces_detail(now);
        let first_bot_changed = self.maintain_new_bot()
            | faces_structural
            | self.maintain_bot_setup()
            | self.maintain_document_previews();
        let socials_changed = self.maintain_socials_navigation(now);
        let ai_document_opened = self.open_pending_ai_document()
            | self.open_pending_terminal()
            | self.open_pending_forward()
            | self.deliver_pending_forward()
            | self.open_pending_routine_edit()
            | self.open_pending_bot_role()
            | self.drain_bot_lifecycle_asks()
            | self.drain_bot_create_asks()
            | self.drain_bot_child_open()
            | self.drain_bot_routine_open()
            | self.maintain_bot_trash();
        let ai_attachment_opened = self.open_pending_ai_attachment();
        let file_preview_changed = self
            .file_preview
            .as_mut()
            .is_some_and(file_preview::FilePreview::maintain);
        let file_image_changed = self
            .file_images
            .viewer
            .as_mut()
            .is_some_and(|viewer| viewer.maintain(now));
        let agent_settings_opened = self.open_agent_settings_from_chat();
        self.reveal_paths_from_chat();
        self.save_pictures_from_chat();
        // A star pressed in a chat's model picker: stored, roaming, and
        // handed to every other chat.
        let favorites_saved = self.save_favorite_models_from_chat();
        // An account chosen in a chat's picker, and the usage it shows.
        let chat_accounts_changed = self.maintain_chat_accounts();
        self.ask_pending_ai_chat_folder();
        self.ask_pending_ai_computer();
        self.ask_pending_ai_import();
        // The level meter's tick. `false` the moment the session ends, because
        // there is no `Listening` left to ask.
        let meter_changed = self.tick_dictation(now);
        // The recorder's clock: the countdown's numerals, the clean-present
        // handshake, and the abort path's close re-ask.
        let recording_changed = self.maintain_recording(now);
        // The recorder's menu-open observation is a rising edge, not fourteen
        // hooks: one detector covers every menu and every gesture.
        let menu_open = self.menu.is_some();
        if menu_open && !self.recording_menu_was_open {
            self.observe_recording_menu_open();
        }
        self.recording_menu_was_open = menu_open;
        let reminder_diagnostics_changed =
            self.agent
                .take_reminder_diagnostics()
                .is_some_and(|diagnostics| {
                    self.reminder_preferences
                        .set_pushed_diagnostics(diagnostics)
                });
        let reminder_preferences_changed = {
            let agent = self.agent.clone();
            self.reminder_preferences.maintain(&agent)
        };
        let reminder_settings_view_changed = self.sync_reminder_settings_views();
        let reminder_health_changed = self.reminder_shell.set_health(
            self.reminder_preferences
                .health_presentation(crate::format::lang()),
        );
        let reminder_failure_changed = self
            .reminder_shell
            .set_mutation_failure(self.reminders.failed_owner().is_some());
        let reminder_attention_changed = self
            .reminders
            .set_global_attention(self.reminder_preferences.attention());
        // Publish pills after both Store rows and device attention have settled
        // so this frame does not need another event to reflect either update.
        let chip_changed = self.push_reminder_chip();
        let reminder_shell_changed = self.reminder_shell.set_global(
            self.reminders.global(),
            reminder_shell::PresentationEnvironment::new(
                self.reminder_environment.locale.clone(),
                self.reminder_environment.display_rules.clone(),
            ),
        );
        let reminder_action_geometry_changed = self
            .reminder_shell
            .prepare_action_widths(&mut self.engine, crate::format::lang());
        // The rail's Reminders row carries the bell badge's number. Pushed
        // every turn rather than only when the shell reports a change — the
        // rail compares inside, the same contract `set_counts` keeps.
        let rail_reminders_changed = self
            .explore
            .rail_mut()
            .set_reminder_attention(self.reminder_shell.attention_count());
        let pending_snooze = self.reminders.pending_snooze().cloned();
        let reminder_snooze_opened = self
            .reminder_shell
            .open_pending_snooze(pending_snooze.as_ref(), now);
        let reminder_bell = self.reminder_bell_rect();
        let reminder_geometry_changed = self
            .reminder_shell
            .maintain_geometry(self.viewport, reminder_bell);
        let reminder_clock_changed = self
            .reminder_shell
            .maintain_clock(now, chrono::Utc::now().timestamp_millis());
        // **The Reminders page is fed beside the shell**, with the same
        // inputs in the same order — but only while its tab is in front.
        // Visible means in front: a background Reminders tab makes no request
        // and answers no clock, the other half of the rule the Tasks page
        // keeps above. The geometry rebuild itself runs on the tab's ordinary
        // `maintain` below, after this block.
        let reminders_page_changed =
            if matches!(self.tabs().active_tab().view, TabView::Reminders(_)) {
                let health = self
                    .reminder_preferences
                    .health_presentation(crate::format::lang());
                let failed = self.reminders.failed_owner().is_some();
                // Borrow the settled projection across the disjoint `panes`
                // mutation. Cloning here made every idle settle copy every
                // reminder before `RemindersView::set_global` could discover
                // that nothing had changed.
                let global = self.reminders.global();
                let environment = reminder_shell::PresentationEnvironment::new(
                    self.reminder_environment.locale.clone(),
                    self.reminder_environment.display_rules.clone(),
                );
                let now_ms = chrono::Utc::now().timestamp_millis();
                // Field-disjoint borrows: the tab strip lives under `panes`, the
                // measuring engine beside it.
                let panes = &mut self.panes;
                let engine = &mut self.engine;
                let TabView::Reminders(view) =
                    &mut panes.focused_mut().tabs_mut().active_mut().view
                else {
                    unreachable!("the matches! above just answered Reminders");
                };
                let mut changed = view.set_health(health);
                changed |= view.set_mutation_failure(failed);
                changed |= view.set_global(global, environment);
                changed |= view.prepare_action_widths(engine, crate::format::lang());
                changed |= view.maintain_clock(now, now_ms);
                changed
            } else {
                false
            };
        while let Some(request) = self.reminder_preferences.take_startup_request() {
            self.ask_pane(PaneRequest::AnswerReminderStartup(request));
        }
        let mut view_changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            let (view, doc) = group.tabs_mut().active_mut().doc(ws);
            view_changed |= view.maintain(doc, now);
        }
        view_changed |= self.serve_chat_microphones();
        // A Routine's note saves by itself, in front or not: one left right
        // after typing still saves (2026-11-24).
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::RoutineNote(note) = &mut tab.view {
                    view_changed |= note.background(now);
                }
            }
        }
        view_changed |= self.maintain_routine_startup();
        if reminder_submitted || reminder_cancelled {
            self.adopt_siblings(ws);
        }
        // The Manage tab's *Linked devices* page re-asks for presence on its
        // deadline; the ask leaves as a request for Agent.
        let manage_asked = matches!(
            self.tabs().active_tab().view,
            TabView::Settings(crate::settings_view::SettingsView { manage: _, .. })
        ) && self.drain_manage_requests();
        let structural_changed = files_reader_changed
            || view_changed
            || manage_asked
            || session_changed
            || runs_changed
            || schedules_changed
            || artifacts_changed
            || chats_changed
            || bots_changed
            || first_bot_changed
            || socials_changed
            || probe_changed
            || search_changed
            || entity_changed
            || history_changed
            || counts_changed
            || appearances_changed
            || context_tasks_changed
            || rolled
            || page_changed
            || history_extras
            || ai_changed
            || ai_credential_saved
            || ai_document_opened
            || ai_attachment_opened
            || file_preview_changed
            || file_image_changed
            || link_device_changed
            || tooltip_changed
            || meter_changed
            || recording_changed
            || reminder_preferences_changed
            || reminder_settings_view_changed
            || welcome_ticks
            || preview_changed
            || reminder_clock_changed
            || reminder_health_changed
            || reminder_failure_changed
            || reminder_diagnostics_changed
            || reminder_attention_changed
            || reminder_snooze_opened
            || reminder_geometry_changed
            || delegate_folder
            || agent_rows_changed
            || accounts_changed
            || agent_settings_opened
            || favorites_saved
            || chat_accounts_changed
            || fonts_arrived
            || delegation_requested
            || delegation_answered
            || run_pills
            || reminder_requested
            || reminder_management_requested
            || reminder_context_requested
            || reminder_global_handoff
            || reminder_profile
            || reminder_inspector_labels
            || reminder_context_lost
            || reminder_surface_context_lost
            || reminder_due_changed
            || reminder_changed
            || reminder_surface_changed
            || reminder_shell_changed
            || reminder_action_geometry_changed
            || rail_reminders_changed
            || reminders_page_changed
            || reminder_presence_changed
            || reminder_submitted
            || reminder_cancelled
            || chip_changed
            || feedback_failed
            || telemetry_changed
            || refresh_stats
            || root_sync_changed
            || link_previews_moved;
        let ambient_tick = chat_status_ambient_tick || bot_faces_ambient_tick;
        self.last_maintain_ambient_only = !structural_changed && ambient_tick;
        structural_changed || ambient_tick
    }

    fn last_maintain_was_ambient_only(&self) -> bool {
        self.last_maintain_ambient_only
    }

    fn ambient_dirty_patches(
        &mut self,
        scale_zoom: f64,
        viewport_w: u32,
        viewport_h: u32,
    ) -> Option<Vec<koru_workspace_host::AmbientPatch>> {
        if self.fab_only
            || self.support_only
            || self.search_only
            || self.blockers() != Blockers::None
            || self.explore.popover_visible()
            || self.explore_preview
            || self.quick_switch.is_some()
            || self.tooltip.is_present()
            || self.toast.is_some()
            || self.split_intent.is_some()
            || self.divider_drag.is_some()
            || self.sidebar_drag.is_some()
            || self.drop_slot.is_some()
            || self.drag_tearing()
            || self.profile_wait_visible()
            || self.bots_empty_visible()
            || self.ai_visible()
            || theme::zoom() != self.last_zoom
            || self.animating()
            || (self.sidebar.is_open() && self.fold_content_alpha() < 1.0)
            || (self.sidebar.is_open()
                && self.explore.showing_chats()
                && self.explore.chats_turning())
        {
            return None;
        }
        let c = self.content();
        if c.w <= 0.0 || c.h <= 0.0 {
            return None;
        }
        let mut patches = Vec::new();
        // 1. Working Bot faces in the shown Bots sidebar.
        let sb = self.sidebar_rect();
        if sb.w > 0.0 && self.sidebar.is_open() && self.explore.showing_bots() {
            let pane = Self::pane_of(sb);
            if pane.w > 0.0 {
                let face_patches = self.explore.ambient_bots_face_patches(
                    pane,
                    &mut self.engine,
                    scale_zoom,
                    viewport_w,
                    viewport_h,
                )?;
                patches.extend(face_patches);
            }
        }
        // 2. Spinning tab status rings in visible tab strips.
        let leaves = self.panes.leaf_rects(c);
        let multi_pane = leaves.len() > 1;
        if multi_pane && matches!(self.hover, Some(Hit::Tab(_) | Hit::TabClose(_))) {
            return None;
        }
        let hovered_tab = match self.hover {
            Some(Hit::Tab(i)) | Some(Hit::TabClose(i)) => Some(i),
            _ => None,
        };
        let strip_base = theme::base_fill();
        for (path, _) in leaves {
            let Some(lane) = self.lane_rect_for(&path) else {
                continue;
            };
            if lane.w <= 0.0 {
                continue;
            }
            let Some(group) = self.panes.group(&path) else {
                continue;
            };
            let slots = group.ambient_spinner_slots(lane, hovered_tab)?;
            for slot in slots {
                let patch = koru_workspace_host::AmbientPatch::from_logical(
                    slot.patch_rect,
                    scale_zoom,
                    viewport_w,
                    viewport_h,
                    strip_base,
                    |scene, patch_root| {
                        if let Some(tint) = slot.fill_tint {
                            koru_draw::scene::fill(
                                scene,
                                patch_root,
                                tint,
                                &koru_draw::scene::rect(
                                    slot.patch_rect.x,
                                    slot.patch_rect.y,
                                    slot.patch_rect.w,
                                    slot.patch_rect.h,
                                ),
                            );
                        }
                        koru_shell_chrome::status_mark::draw(
                            scene,
                            patch_root,
                            &mut self.engine,
                            slot.slot,
                            slot.mark,
                        );
                    },
                )?;
                patches.push(patch);
            }
        }
        if patches.is_empty() {
            None
        } else {
            Some(patches)
        }
    }
}
impl MainView {
    /// Only the input-owning tab needs layout if an event arrives before its
    /// first visible frame. Tab's size cache makes ordinary input a no-op.
    fn size_focused_input(&mut self) {
        let rect = self.focused_view_rect();
        self.tabs_mut().active_mut().ensure_sized(rect.w, rect.h);
    }

    fn key(
        &mut self,
        ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        let before = ws.version();
        let handled = self.key_inner(ws, key, text, mods);
        if ws.version() != before {
            self.adopt_siblings(ws);
        }
        handled
    }

    fn key_inner(
        &mut self,
        ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        self.sync_mini_app_refinement_target();
        if self.file_preview.is_some() {
            return self.file_preview_key(key);
        }
        // The quick switch holds the keyboard while it stands: Escape puts
        // it away, Enter goes, the arrows move. Tab itself arrives through
        // `cycle_tab`.
        if let Some(switch) = self.quick_switch.as_mut() {
            match key {
                Key::Named(winit::keyboard::NamedKey::Escape) => self.quick_switch = None,
                Key::Named(winit::keyboard::NamedKey::Enter) => {
                    self.finish_quick_switch();
                }
                Key::Named(winit::keyboard::NamedKey::Tab) => {
                    switch.step(if mods.shift_key() { -1 } else { 1 })
                }
                Key::Named(winit::keyboard::NamedKey::ArrowDown) => switch.step(1),
                Key::Named(winit::keyboard::NamedKey::ArrowUp) => switch.step(-1),
                // Anything else is consumed while the list stands, and does
                // nothing — there is no field to type into.
                _ => {}
            }
            return true;
        }
        // **Ctrl+T while the + menu stands moves it to the next pane's `+`**,
        // so the chord cycles the split panes' create points rather than being
        // swallowed by the open menu.
        if self.menu.is_some() && keys::resolve(key, text, mods) == Some(Chord::NewTab) {
            self.menu = None;
            self.submenu = None;
            self.nested = None;
            self.focus_next_pane();
            self.open_new_tab_menu();
            return true;
        }
        // **Writing is using.** A key that types, with nothing standing over
        // the page to take it, stamps the tab in front as the one last used:
        // what the quick switch orders by.
        let types = !mods.control_key()
            && !mods.alt_key()
            && !mods.super_key()
            && (text.is_some_and(|t| t.chars().any(|ch| !ch.is_control()))
                || matches!(
                    key,
                    Key::Named(
                        winit::keyboard::NamedKey::Enter
                            | winit::keyboard::NamedKey::Backspace
                            | winit::keyboard::NamedKey::Delete
                    )
                ));
        if types && self.search.is_none() && self.menu.is_none() {
            self.mark_tab_used();
        }
        self.trace_input_state("key");
        // **The blocking prefix, in an order this function no longer owns.**
        //
        // Every arm below is a surface that takes the key and lets nothing
        // reach the view underneath; which of them wins is
        // [`routing::Layer`]'s answer, and it is the same table
        // [`MainView::editable_target`] walks. Two chains — one for keys and
        // one for dictation — would drift the first time a panel was added,
        // and the drift is silent: a dictation landing behind a modal, or in
        // the document under a prompt.
        //
        // It starts at `Layer::Error` because the `View::key` wrapper above
        // has already claimed *Move to…* and the search overlay. Those two
        // arms are therefore unreachable from here, and are spelled out rather
        // than caught by a wildcard so that adding a layer is a compile error
        // in this match.
        match self.blockers_from(routing::Layer::Error) {
            Blockers::Modal(ModalKind::Error) => return self.error_key(key),
            Blockers::Modal(ModalKind::Import) => {
                if let Some(dialog) = self.import_dialog.as_mut() {
                    let outcome = dialog.key(key, self.viewport);
                    return self.settle_import(outcome);
                }
            }
            Blockers::Modal(ModalKind::Updates) => return self.updates_modal_key(key),
            Blockers::Modal(ModalKind::UpdateNewer) => return self.update_newer_key(key),
            // Modal, and it swallows everything: a dialog that let keystrokes
            // through would take dictation into the document behind it.
            Blockers::Modal(ModalKind::Confirm) => {
                if let Some(offer) = self.file_paste.as_mut() {
                    let out = offer.dialog.key(key);
                    self.answer_file_paste(out);
                    return true;
                }
                if self.workspace_confirmation_key(key) {
                    return true;
                }
                if let Some((dialog, _)) = self.confirm.as_mut() {
                    let out = dialog.key(key);
                    self.settle_confirm_outcome(out);
                    self.drain_trash_all(ws);
                    // **Always handled**, whatever the key was: a modal that
                    // let keystrokes through would take dictation into the
                    // document behind it. The dialog's own `Outcome::Keep`
                    // says the same thing.
                    return true;
                }
            }
            Blockers::Prompt(PromptKind::NewDocument) => {
                return self.new_document_key(ws, key, text, mods);
            }
            Blockers::Prompt(PromptKind::Snapshot) => {
                return self.snapshot_key(key, text, mods);
            }
            Blockers::Prompt(PromptKind::LinkDevice) => {
                if let Some(dialog) = self.link_device.as_mut() {
                    let outcome = dialog.key(&mut self.engine, key, text, mods);
                    return self.settle_link_device(outcome);
                }
            }
            Blockers::Prompt(PromptKind::Appearance) => {
                if let Some(m) = self.workspace_icon.as_mut() {
                    let out = m.key(&mut self.engine, key, text, mods);
                    return self.settle_icon(out);
                }
            }
            // A rename field owns the keyboard while it is open — including Esc
            // and Enter, which the popover under it would otherwise take.
            Blockers::Prompt(PromptKind::Rename) => {
                if let Some(field) = self.workspace_rename.as_mut() {
                    let taken = self
                        .pane_context
                        .as_ref()
                        .map(|(_, _, w, _)| match field.target {
                            RenameTarget::Workspace(id) => w
                                .iter()
                                .filter(|w| w.id != id)
                                .map(|w| w.name.clone())
                                .collect::<Vec<_>>(),
                            RenameTarget::Profile(_)
                            | RenameTarget::File(_)
                            | RenameTarget::Schedule(_)
                            | RenameTarget::Chat(_)
                            | RenameTarget::BotChat { .. } => Vec::new(),
                        })
                        .unwrap_or_default();
                    let out = field.key(&mut self.engine, key, text, mods, &taken);
                    return self.settle_rename(out);
                }
            }
            // The rail's inline "+ New list" field owns the keyboard for the
            // same reason the rename field above it does: Enter and Esc are
            // its, and the column under it would otherwise take them.
            Blockers::Prompt(PromptKind::NewList) => {
                return self.new_list_key(key, text, mods).unwrap_or(false);
            }
            // The delegation modal answers **every** key while it stands: it
            // holds an objective somebody is typing, and a chord reaching the
            // document under it would edit a page nobody can see.
            Blockers::Prompt(PromptKind::Delegate) => {
                return self.delegation_key(key, text, mods);
            }
            // The recording setup modal answers **every** key while it stands,
            // the delegation rule: a chord reaching the document under it
            // would edit a page nobody can see.
            Blockers::Modal(ModalKind::Recording) => {
                return self.recording_key(key, text, mods);
            }
            // The New bot dialog answers every key while it stands, for the
            // same reason: a chord reaching what is under its scrim would
            // act on something nobody can see.
            Blockers::Modal(ModalKind::NewBot) => {
                return self.new_bot_key(key, text, mods);
            }
            // An open context menu takes the keys it cares about (Esc, the
            // arrows, Enter) and lets nothing else through — a chord must not,
            // say, close a tab under a menu that is itself about to dismiss.
            Blockers::Modal(ModalKind::ContextMenu) => {
                return if self.mini_app_pins.menu.is_some() {
                    self.pin_menu_key(key, text, mods)
                } else {
                    self.menu_key(key)
                };
            }
            // The place chooser, on the menu's terms: its arrows, Enter and
            // Escape, and nothing else gets past it.
            Blockers::Modal(ModalKind::PlaceChooser) => return self.place_chooser_key(ws, key),
            // The launcher: its letters, arrows, Enter and Escape, with the
            // modifiers the key came with (Alt asks where, Shift which).
            Blockers::Modal(ModalKind::Launcher) => return self.launcher_key(key, mods),
            Blockers::Modal(ModalKind::ReminderOverlay) => {
                let bell = self.reminder_bell_rect();
                let (handled, intent) =
                    self.reminder_shell
                        .key(self.viewport, bell, key, Instant::now());
                if let Some(intent) = intent {
                    self.apply_reminder_shell_intent(intent);
                }
                return handled;
            }
            Blockers::Modal(ModalKind::ReminderManagement)
            | Blockers::Prompt(PromptKind::ReminderCreation) => {
                return self.reminder_creation_key(ws, key, text, mods);
            }
            // Claimed by `View::key`, above; see `blockers_from`.
            Blockers::Prompt(PromptKind::FontPicker | PromptKind::MoveTo | PromptKind::Search) => {}
            // A document's own modal, never a layer of this container's: the
            // leaf answers it inside its own `key`, which the fall-through
            // below reaches. Named so adding a kind stays a compile error.
            // A chat's picture viewer answers every key while it stands; a
            // document's is answered by the leaf in its own `key`.
            Blockers::Modal(ModalKind::BotWork) => return self.bot_work_key(key, mods),
            Blockers::Modal(ModalKind::MediaViewer) => match self.lifted_viewer() {
                Some(LiftedViewer::FileImage) => {
                    return self.file_image_input(|viewer| viewer.key(key, text, mods));
                }
                Some(LiftedViewer::AiPane) => return self.ai_chat.key(key, text, mods),
                Some(LiftedViewer::AiTab(_)) => {
                    let (view, doc) = self.tabs_mut().active_mut().doc(ws);
                    if let Some(chat) = view.chat_view_mut() {
                        return View::key(chat, doc, key, text, mods);
                    }
                }
                _ => {}
            },
            Blockers::None => {}
        }
        // **Escape during the countdown aborts.** Every other key keeps
        // working — the window is about to be recorded exactly as it is used
        // — but Escape is the take-back the modal taught, and it must not
        // leak to the draft-close or the tab drag underneath while the
        // countdown stands. (F9 needs no arm: it is a chord, and the toggle
        // knows the lifecycle.)
        if matches!(
            self.recording_lifecycle,
            Some(recording::Lifecycle::Countdown { .. } | recording::Lifecycle::CleanPresent)
        ) && matches!(key, Key::Named(winit::keyboard::NamedKey::Escape))
        {
            return self.toggle_recording();
        }
        // Escape cancels an in-flight tab drag before anything else claims it.
        if matches!(key, Key::Named(winit::keyboard::NamedKey::Escape))
            && (self.pane_drag.is_some() || self.group_drag().is_some())
        {
            self.pane_drag = None;
            *self.group_drag_mut() = None;
            self.split_intent = None;
            self.drop_slot = None;
            return true;
        }
        // ...and a rail view's, which puts it back where the press found it.
        if matches!(key, Key::Named(winit::keyboard::NamedKey::Escape))
            && self.explore.rail_dragging()
        {
            return self.explore.cancel_rail_drag(self.rail_area());
        }
        if matches!(key, Key::Named(winit::keyboard::NamedKey::Escape))
            && self.explore_preview
            && self.menu.is_none()
            && !self.explore.popover_open()
        {
            self.dismiss_explore_preview(false);
            return true;
        }
        // **A recovery pill that `F6` has landed on**, asked beside the bell
        // because it is the same kind of thing: window chrome that owns no
        // blocker, standing while the document still has everything else. The
        // gate is the focus itself, so an unfocused pill claims nothing at all
        // — and the surface answers only Escape, Tab, the arrows and an
        // activation, letting every other key fall through the way the bell
        // does. Reached through `reminder_creation_key`, so a Try again from
        // the keyboard settles exactly as a press on it settles.
        if self.reminder_creation.pill_focused() && self.reminder_creation_key(ws, key, text, mods)
        {
            return true;
        }
        let bell = self.reminder_bell_rect();
        let (handled, intent) = self
            .reminder_shell
            .key(self.viewport, bell, key, Instant::now());
        if let Some(intent) = intent {
            self.apply_reminder_shell_intent(intent);
        }
        if handled {
            return true;
        }
        // A sidebar chrome stop `F6` has landed on — lane, apps row or floor —
        // answers the arrows, an activation and Escape, and lets everything
        // else through, the way the bell does (`chrome_focus.rs`). On a rail
        // view the move chords move it; asked here, they are answered before
        // the chat's *Previous / Next chat* or an editor's line move is
        // reached, and only while `F6` has put the keyboard on the rail.
        if self.bot_context_key(key, text, mods) {
            return true;
        }
        if self.chrome_focus.is_some() && self.chrome_focus_key(ws, key, text, mods) {
            return true;
        }
        // An open popover takes Esc, the arrows and Enter — and **lets
        // everything else through**. A panel hanging off a column is not a
        // modal over the document, so Ctrl+E must still shut the pane under it
        // and typing must still reach the view.
        // **The quick switcher's field takes the typing**; Escape, Enter,
        // Tab and Up/Down still drive the list, so Enter opens the match.
        if self.explore.workspace_filter_active()
            && filter_field_takes(key, mods)
            && !matches!(
                key,
                Key::Named(
                    winit::keyboard::NamedKey::Escape
                        | winit::keyboard::NamedKey::Enter
                        | winit::keyboard::NamedKey::Tab
                        | winit::keyboard::NamedKey::ArrowUp
                        | winit::keyboard::NamedKey::ArrowDown
                )
            )
        {
            return self
                .explore
                .workspace_filter_key(&mut self.engine, key, text, mods);
        }
        if self.explore.popover_open()
            && let Some(out) = self.explore.popover_key(key)
        {
            let area = self.explore_popover_area();
            self.explore.reveal_popover_hover(area, self.viewport);
            return self.apply(ws, out);
        }
        // Esc cancels an explore drag before anything else claims the key —
        // including nav_key, which only clears focus and would leave the cache
        // reordered until mouse-up committed the move.
        if matches!(key, Key::Named(winit::keyboard::NamedKey::Escape))
            && self.explore.pointer_active()
        {
            let row_drag = self.explore.drag_active();
            let _ = self.explore.cancel_pointer();
            self.explore_stale |= row_drag;
            return true;
        }
        // Question navigation belongs to an open AI pane, even when the
        // document or Explore last held focus. Route it before Explore's
        // modifier-agnostic arrow handling can claim the key.
        if self.ai_visible() && ChatSurface::is_question_navigation_chord(key, mods) {
            self.ai_focused = true;
            let _ = self.ai_chat.key(key, text, mods);
            let _ = self.save_pending_ai_credential();
            // The open pane owns this chord even when it has no authored
            // questions yet (including first-run setup). Reporting it as
            // unhandled lets the shell/OS reinterpret a shortcut whose
            // destination is already unambiguous.
            return true;
        }
        // **The quick filter, while the sidebar holds the keyboard**: what
        // types narrows its rows (`explore/quick_filter.rs`). Ahead of the
        // navigation keys, which it leaves alone.
        if (self.sidebar.is_open() || self.explore_preview)
            && self.explore.has_focus()
            && !self.tabs().active_tab().view.is_prompting()
            && self
                .explore
                .quick_filter_key(&mut self.engine, key, text, mods)
        {
            inputdebug::write(format_args!(
                "[Koru][input] view key claimed=explore-filter"
            ));
            if self.explore.take_quick_filter_stale() {
                self.explore_stale = true;
            }
            self.preview_keyboard_activity(Instant::now());
            return true;
        }
        // **The tree, while it holds the keyboard.** Only the navigation keys —
        // everything else falls through, so typing still reaches the document
        // you are writing in. It is checked before the chords only in the sense
        // of being checked at all: `keys::resolve` claims no arrow, so Ctrl+E
        // still shuts the pane out from under it.
        if (self.sidebar.is_open() || self.explore_preview)
            && self.explore.has_focus()
            // ...but never over a prompt. A panel asking a question owns Enter,
            // whoever else has the arrows.
            && !self.tabs().active_tab().view.is_prompting()
            && let Some(out) = self.explore.nav_key_with_modifiers(self.explore_area(), key, mods)
        {
            inputdebug::write(format_args!("[Koru][input] view key claimed=explore-nav"));
            // An expand or a collapse changed which rows there are.
            self.explore_stale = true;
            self.preview_keyboard_activity(Instant::now());
            let dismiss = self.explore_preview
                && (matches!(key, Key::Named(winit::keyboard::NamedKey::Enter))
                    || outcome_picks_from_preview(&out));
            let applied = self.apply(ws, out);
            if dismiss {
                self.dismiss_explore_preview(false);
            }
            return applied || dismiss;
        }
        // The editor owns the prompt and its write, while the container owns two
        // caches of the resulting name: the **tab's label** and the explore
        // row. Remembered before routing Enter, because by the time the key has
        // been handled the prompt has closed and there is nothing left to ask.
        //
        // A *local* edit never comes back round through `adopt` the way a peer's
        // does, so nothing else would notice. This was already done for an image
        // rename and not for a document's title, which is why one updated
        // immediately and the other did not update until something unrelated
        // happened to invalidate the cache.
        let rename_commit = matches!(key, Key::Named(winit::keyboard::NamedKey::Enter))
            && self.tabs().active_tab().view.is_renaming();
        let page_icon_commit = matches!(key, Key::Named(winit::keyboard::NamedKey::Enter))
            && self.tabs().active_tab().view.is_setting_page_icon();
        // **Ctrl+Z, while a delete is still offering to be taken back.** Before
        // the chords and before the tab, because the tab that would have handled
        // it is the one the delete just closed. See the method's own note.
        if self.undo_key_takes_back_a_trash(key, mods) {
            return true;
        }
        // Container chords first: a tab is not the active view's to close.
        if let Some(chord) = keys::resolve(key, text, mods).filter(|chord| {
            // A rail digit with no view in its slot is nobody's: it falls
            // through to the tab, exactly as an unbound key would.
            !matches!(chord, Chord::ShowRailSlot(slot)
                if self.explore.rail_mode_at(*slot).is_none())
        }) {
            if self.profile_wait_visible() && matches!(chord, Chord::Rename | Chord::SaveSnapshot) {
                return true;
            }
            return match chord {
                // Ctrl+T is the tab strip's `+`: the New menu, not a document.
                Chord::NewTab => self.open_new_tab_menu(),
                Chord::New => self.open_launcher(),
                Chord::CloseTab => self.close_requested(self.tabs().active()),
                Chord::ReopenClosedTab => self.reopen_closed_tab(),
                Chord::CloseAllTabs => self.close_all(),
                Chord::Search => self.open_search(),
                Chord::SelectWorkspace(i) => self
                    .explore
                    .rail_workspace_ids()
                    .get(i)
                    .copied()
                    .is_some_and(|id| self.open_workspace(id)),
                Chord::ToggleSidebar => self.focus_or_toggle_sidebar(ws),
                Chord::ToggleContext => self.toggle_context(),
                Chord::ToggleAi => self.toggle_ai(),
                Chord::OpenSettings => self.open_settings_tab_to_search(),
                Chord::Rename => self.rename_here(ws),
                Chord::ShowNavigator(mode) => self.show_navigator(mode),
                Chord::ShowRailSlot(slot) => self.show_rail_slot(slot),
                Chord::ManageWorkspaces => self.open_manage_workspaces(None),
                Chord::WorkspacesPopover => self.open_workspace_switcher(),
                Chord::ProfilesPopover => self.open_profiles_popover(),
                Chord::NextContextSection => self.next_context_section(),
                Chord::CopyCloudDetails => self.copy_cloud_details(),
                Chord::SaveSnapshot => {
                    if let TabView::Socials(view) = self.tabs_mut().active_view() {
                        view.save_draft()
                    } else {
                        self.prompt_save_snapshot()
                    }
                }
                Chord::FocusChrome => self.focus_chrome(),
                Chord::FocusChromeBack => self.focus_chrome_back(),
                Chord::ToggleRecording => self.toggle_recording(),
                Chord::Reminders => self.open_reminders_here(ws),
            };
        }
        if self.profile_wait_key(key, mods) {
            return true;
        }
        if self.ai_visible() && self.ai_focused {
            inputdebug::write(format_args!("[Koru][input] view key claimed=ai"));
            let changed = self.ai_chat.key(key, text, mods);
            let microphones = self.serve_chat_microphones();
            return self.save_pending_ai_credential() || changed || microphones;
        }
        // The empty Bots view covers the tab in front (O155): what would
        // have reached that tab is the view's, or nobody's.
        if let Some(handled) = self.bots_empty_key(key, mods) {
            return handled;
        }
        if self.offer_file_paste(key, text, mods) {
            return true;
        }
        // **Escape on a draft is "nothing happened".** Nothing was ever
        // written, so closing the tab is the whole of it — the trip Back
        // (Alt+Left, mouse back) would make if a draft had a history entry to
        // leave. Guarded against a prompt: an open panel owns Escape first.
        if matches!(key, Key::Named(winit::keyboard::NamedKey::Escape))
            && self.tabs().active_tab().draft.is_some()
            && !self.tabs().active_tab().view.is_prompting()
        {
            return self.close(self.tabs().active());
        }
        // **The keystroke that makes a draft real.** It only *asks*: creating a
        // document is a round trip to the store, so this key and the next few
        // still land in the draft, and `flush_promoted_draft` carries their text
        // and the caret across at the swap. The comment here used to say the
        // draft never accumulated content, which stopped being true the day
        // promotion stopped being synchronous.
        if would_type(key, text, mods) {
            self.promote_draft();
            // The recorder hears that a character landed, never which one —
            // the kind is the whole observation.
            self.observe_recording_text_input();
        }
        // A draft is talked to through its own document, never the window's —
        // see `Tab::doc`. Everything below this line is the same for both.
        self.size_focused_input();
        let (view, doc) = self.tabs_mut().active_mut().doc(ws);
        let handled = match view {
            TabView::Welcome(w) => w.key(doc, key, text, mods),
            TabView::Trash(t) => View::key(t, doc, key, text, mods),
            TabView::Tasks(t) => View::key(t, doc, key, text, mods),
            TabView::MiniApp(app) => View::key(app.as_mut(), doc, key, text, mods),
            TabView::Reminders(r) => View::key(r, doc, key, text, mods),
            TabView::Settings(s) => View::key(s, doc, key, text, mods),
            TabView::Home(h) => View::key(h, doc, key, text, mods),
            TabView::Feedback(f) => View::key(f, doc, key, text, mods),
            TabView::Diff(d) => View::key(d, doc, key, text, mods),
            TabView::AiChat(a) => View::key(a, doc, key, text, mods),
            TabView::Bot(b) => View::key(b, doc, key, text, mods),
            TabView::Socials(a) => View::key(a, doc, key, text, mods),
            TabView::Session(s) => View::key(s, doc, key, text, mods),
            TabView::Run(r) => View::key(r, doc, key, text, mods),
            TabView::Result(r) => View::key(r, doc, key, text, mods),
            TabView::RoutineNote(n) => View::key(n.as_mut(), doc, key, text, mods),
            TabView::Ocr(r) => View::key(r, doc, key, text, mods),
            TabView::Canvas(c) => View::key(c, doc, key, text, mods),
            TabView::Leaf(l) => Leaf::key(l, doc, key, text, mods),
        };
        inputdebug::write(format_args!("[Koru][input] view key tab handled={handled}"));
        if handled {
            let entity_changed = self.sync_entity_picker();
            if rename_commit {
                self.explore_stale = true;
                // The tab strip is not rebuilt from the document per frame —
                // the label is a cache — so it is refreshed here rather than
                // waiting for whatever would have done it next.
                self.refresh_labels(ws);
            }
            if page_icon_commit {
                self.explore_stale = true;
            }
            // Drained here rather than by the shell: `take_wants_open` has no
            // document, and this is the nearest point that does.
            self.drain_wants_open(ws);
            self.drain_wants_chat_open();
            self.drain_manage_profiles_request();
            self.drain_trash_all(ws);
            self.drain_welcome();
            self.drain_home();
            self.drain_settings_requests();
            let microphones = self.serve_chat_microphones();
            self.drain_feedback();
            return handled || entity_changed || microphones;
        }
        handled
    }
}

impl MainView {
    fn reminder_target(&self, node: NodeId) -> Option<reminders::Target> {
        let root = self.document_root();
        let document = self.active_document?;
        let (_, profile, _, workspace) = self.pane_context.as_ref()?;
        let workspace = (*workspace)?;
        let entity = koru_store_core::EntityRef::new(
            if root == Some(node) {
                "document"
            } else {
                "block"
            },
            koru_store_core::WorkspaceId::from_uuid(workspace.as_uuid()),
            koru_store_core::DocumentId::from_uuid(document.as_uuid()),
            node.as_uuid(),
        )
        .ok()?;
        Some(reminders::Target {
            profile: koru_store_core::ProfileId::from_uuid(profile.as_uuid()),
            entity,
        })
    }

    fn reminder_anchor(&mut self, node: NodeId, reminder_id: Option<&str>) -> Option<Rect> {
        let local = match &mut self.tabs_mut().active_mut().view {
            TabView::Leaf(leaf) => leaf.reminder_anchor(node, reminder_id),
            _ => None,
        }?;
        let content = self.content();
        Some(Rect::new(
            local.x + content.x,
            local.y + content.y,
            local.w,
            local.h,
        ))
    }

    fn reminder_context(
        &self,
        ws: &WorkspaceDoc,
        node: NodeId,
    ) -> koru_editor::utils::when::ResolutionContext {
        let mut context = self.reminder_environment.resolution.clone();
        context.due_anchor = koru_editor::reminders::due_anchor(ws, node);
        context
    }

    /// **The item a reminder set from the keyboard is about** — the row the
    /// caret is in.
    ///
    /// `Body::focus` is the row the caret is drawn in and the row
    /// `document_focus` publishes to a screen reader, so the three cannot
    /// disagree about which item a person means. `None` for a tab that is not a
    /// document, which is what makes the shortcut answer nothing there rather
    /// than reaching for a neighbour.
    fn reminder_subject(&self) -> Option<NodeId> {
        self.active_editing_leaf_ref()
            .and_then(|leaf| leaf.caret_node())
    }

    /// `Ctrl+Shift+R` — the reminders on the item the caret is in.
    ///
    /// **Reopen what is saved, or start what is not**, and the first half is
    /// the point: reminder *creation* already had a keyboard route through the
    /// `/remind` command, and *revisiting a saved one* had none at all — a
    /// pill hanging off a row is opened by pressing it, and `press` was the
    /// only caller that ever asked. This is that route, and it performs the
    /// same request the press performs.
    ///
    /// **What counts as "saved" is `Controller::global`'s rows**, which are the
    /// reconciliation snapshot the Store answered with. A submission that has
    /// not turned up among them yet is not in that list, so this cannot reopen
    /// an optimistic pill and call it the schedule; it opens a new reminder
    /// instead, which is the honest offer while nothing is stored.
    ///
    /// **The first reminder on the item**, when there is more than one. Which
    /// of several a chord should mean is a question with no obvious answer and
    /// nobody has asked it; the pill's own press picks the exact one, and the
    /// *Reminders on this item* group reads them all. If somebody asks for a
    /// way to cycle, that is the thing to build rather than a second chord.
    fn open_reminders_here(&mut self, ws: &WorkspaceDoc) -> bool {
        let Some(node) = self.reminder_subject() else {
            return false;
        };
        let saved = self
            .reminder_target(node)
            .map(|target| target.entity.to_storage())
            .and_then(|key| {
                self.reminders
                    .global()
                    .rows
                    .iter()
                    .find(|row| row.target == key)
                    .map(|row| row.reminder_id.clone())
            });
        match saved {
            Some(id) => self.open_reminder_edit(ws, node, &id),
            None => self.open_reminder_creation(ws, node),
        }
    }

    fn open_reminder_creation(&mut self, ws: &WorkspaceDoc, node: NodeId) -> bool {
        let Some(target) = self.reminder_target(node) else {
            return false;
        };
        let context = self.reminder_context(ws, node);
        self.reminders.open(
            target,
            koru_editor::reminders::Request {
                identity: koru_editor::reminders::RequestIdentity {
                    token: koru_editor::reminders::RequestToken::new(),
                    node,
                },
                phrase: String::new(),
                due_anchor: context.due_anchor.clone(),
            },
            context,
        );
        true
    }

    fn open_reminder_recreate(
        &mut self,
        ws: &WorkspaceDoc,
        node: NodeId,
        source: koru_editor::reminders::Draft,
    ) -> bool {
        let Some(target) = self.reminder_target(node) else {
            return false;
        };
        let context = self.reminder_context(ws, node);
        self.reminders.open_recreate(target, node, source, context);
        true
    }

    fn settle_reminder_creation(
        &mut self,
        ws: &WorkspaceDoc,
        outcome: reminder_creation::Outcome,
    ) -> bool {
        use reminder_creation::Action;
        let changed = match outcome.action {
            Some(Action::Cancel) => self.reminders.cancel_creation(),
            Some(Action::Confirm(draft)) => {
                self.reminders.confirm_creation(draft);
                // The Store projection is deliberately asynchronous. Publish
                // the controller-owned optimistic reminder in this input turn
                // so closing the creation surface cannot leave a bare row
                // until that projection catches up.
                self.push_reminder_chip();
                true
            }
            Some(Action::Phrase(phrase)) => self.reminders.update_creation_phrase(phrase),
            Some(Action::Schedule(schedule)) => self.reminders.replace_creation_schedule(schedule),
            Some(Action::Add(node)) => self.open_reminder_creation(ws, node),
            Some(Action::Recreate(source)) => self
                .reminder_creation
                .node()
                .is_some_and(|node| self.open_reminder_recreate(ws, node, source)),
            Some(Action::Management(intent)) => {
                let updates_chip = matches!(
                    &intent,
                    koru_editor::reminders::ManagementIntent::Snooze { .. }
                );
                self.reminders.apply_management(intent);
                if updates_chip {
                    self.push_reminder_chip();
                }
                true
            }
            Some(Action::ToggleHistory) => {
                if let Some(management) = self.reminders.management.as_mut() {
                    management.toggle_history();
                    true
                } else {
                    false
                }
            }
            Some(Action::Retry(token)) => self.reminders.retry_creation(token),
            Some(Action::EditFailed(token)) => self.reminders.edit_failed_creation(token),
            Some(Action::Dismiss(token)) => self.reminders.dismiss_failed_creation(token),
            Some(Action::RetryCurrent) => self
                .reminders
                .failed_owner()
                .is_some_and(|(owner, _)| self.reminders.retry_failed(&owner)),
            Some(Action::DiscardCurrent) => self
                .reminders
                .failed_owner()
                .is_some_and(|(owner, _)| self.reminders.discard_failed(&owner)),
            Some(Action::OpenEndOfDaySettings) => {
                let cancelled = self.reminders.cancel_creation();
                let opened = self.open_reminder_end_of_day_settings();
                cancelled || opened
            }
            None => false,
        };
        outcome.handled || changed
    }

    fn reminder_creation_key(
        &mut self,
        ws: &WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        let outcome = self
            .reminder_creation
            .key(&mut self.engine, key, text, mods);
        self.settle_reminder_creation(ws, outcome)
    }

    fn drain_reminder_management_request(&mut self, ws: &WorkspaceDoc) -> bool {
        let request = match self.active_view() {
            TabView::Leaf(leaf) => leaf.take_reminder_management_request(),
            _ => None,
        };
        let Some((node, reminder_id)) = request else {
            return false;
        };
        if !koru_features::reminders() {
            return false;
        }
        self.open_reminder_edit(ws, node, &reminder_id)
    }

    fn open_reminder_edit(&mut self, ws: &WorkspaceDoc, node: NodeId, reminder_id: &str) -> bool {
        let Some(target) = self.reminder_target(node) else {
            return false;
        };
        let Some(anchor) = self.reminder_anchor(node, Some(reminder_id)) else {
            return false;
        };
        let Some(row) = self
            .reminders
            .global()
            .rows
            .iter()
            .find(|row| row.reminder_id == reminder_id && row.target == target.entity.to_storage())
            .cloned()
        else {
            return false;
        };
        let context = self.reminder_context(ws, node);
        self.reminders.open_management(target, context.clone());
        let (context, default_tone) = self.reminders.editor_context(context);
        self.reminder_creation.update_context(
            context,
            self.reminder_environment.locale.clone(),
            default_tone,
        );
        self.reminder_creation.open_existing_edit(
            &mut self.engine,
            node,
            anchor,
            row.reminder_id,
            row.draft,
            row.rule_paused,
        );
        true
    }

    fn drain_reminder_context_request(&mut self, ws: &WorkspaceDoc) -> bool {
        let request = match self.active_view() {
            TabView::Leaf(leaf) => leaf.take_reminder_context_request(),
            _ => None,
        };
        let Some(request) = request else {
            return false;
        };
        if !koru_features::reminders() {
            return false;
        }
        if request.action == koru_editor::reminders::ContextAction::Edit {
            return self.open_reminder_edit(ws, request.node, &request.reminder_id);
        }
        let Some(target) = self.reminder_target(request.node) else {
            return false;
        };
        let Some(row) = self
            .reminders
            .global()
            .rows
            .iter()
            .find(|row| {
                row.reminder_id == request.reminder_id && row.target == target.entity.to_storage()
            })
            .cloned()
        else {
            return false;
        };
        let action = match request.action {
            koru_editor::reminders::ContextAction::Pause => reminders::GlobalAction::Pause,
            koru_editor::reminders::ContextAction::Resume => reminders::GlobalAction::Resume,
            koru_editor::reminders::ContextAction::Delete => reminders::GlobalAction::Delete,
            koru_editor::reminders::ContextAction::Edit => unreachable!(),
        };
        self.reminders.apply_global(&row, action)
    }

    fn global_reminder_landing(&mut self, target: &reminders::Target) -> Option<(NodeId, Rect)> {
        let node = NodeId::from_uuid(target.entity.node());
        (self.reminder_target(node).as_ref() == Some(target))
            .then(|| {
                self.reminder_anchor(node, None)
                    .map(|anchor| (node, anchor))
            })
            .flatten()
    }

    /// Consume a global Edit/Recreate handoff only after navigation has landed
    /// on its exact profile/workspace/document/kind/node and layout has
    /// published the target anchor. Until then the controller retains it.
    fn drain_global_reminder_handoff(&mut self, ws: &WorkspaceDoc) -> bool {
        if let Some(target) = self.reminders.pending_global_edit_target().cloned()
            && let Some((node, anchor)) = self.global_reminder_landing(&target)
            && let Some(request) = self.reminders.take_global_edit()
        {
            let context = self.reminder_context(ws, node);
            self.reminders
                .open_management(request.target, context.clone());
            let (context, default_tone) = self.reminders.editor_context(context);
            self.reminder_creation.update_context(
                context,
                self.reminder_environment.locale.clone(),
                default_tone,
            );
            self.reminder_creation.open_existing_edit(
                &mut self.engine,
                node,
                anchor,
                request.row.reminder_id,
                request.row.draft,
                request.row.rule_paused,
            );
            return true;
        }
        if let Some(target) = self.reminders.pending_global_recreate_target().cloned()
            && let Some((node, _)) = self.global_reminder_landing(&target)
            && let Some(request) = self.reminders.take_global_recreate()
        {
            let context = self.reminder_context(ws, node);
            self.reminders
                .open_recreate(request.target, node, request.source, context);
            return true;
        }
        false
    }

    fn sync_reminder_creation_surface(&mut self, ws: &WorkspaceDoc) -> bool {
        let node = self
            .reminders
            .creation
            .as_ref()
            .map(|creation| creation.request.identity.node)
            .or_else(|| self.reminder_creation.node());
        let anchor = node.and_then(|node| self.reminder_anchor(node, None));
        if let Some(node) = node {
            let context = self.reminder_context(ws, node);
            let (context, default_tone) = self.reminders.editor_context(context);
            self.reminders
                .refresh_creation_context(context.clone(), default_tone);
            self.reminder_creation.update_context(
                context,
                self.reminder_environment.locale.clone(),
                default_tone,
            );
        }
        let creation = self.reminders.creation.clone();
        let management = self.reminders.management.clone();
        let optimistic = self
            .reminders
            .optimistic_creations()
            .cloned()
            .collect::<Vec<_>>();
        // **Where the announcement is decided.** An announcement is a claim
        // about a *change*, and `View::semantics` is handed `&self`; this is
        // the pass that has both `&mut self` and the facts, and the list it
        // reads is the one it just built. See `accessibility/reminders.rs`.
        let submissions: Vec<_> = optimistic.iter().map(|item| item.state).collect();
        self.reminder_news.observe(&submissions);
        let mut changed =
            self.reminder_creation
                .sync_creation(&mut self.engine, creation.as_ref(), anchor);
        changed |= self.reminder_creation.maintain_projection(
            &mut self.engine,
            self.viewport,
            crate::format::lang(),
            creation.as_ref(),
            management.as_ref(),
            &optimistic,
        );
        if let Some(schedule) = self.reminder_creation.take_pending_schedule() {
            changed |= self.settle_reminder_creation(
                ws,
                reminder_creation::Outcome {
                    handled: true,
                    action: Some(reminder_creation::Action::Schedule(schedule)),
                },
            );
        }
        changed
    }

    fn apply_reminder_shell_intent(&mut self, intent: reminder_shell::Intent) -> bool {
        // Every reminders surface — the bell's popover, the All Reminders
        // page — speaks through here; none is shown with reminders hidden
        // (koru-features).
        if !koru_features::reminders() {
            return false;
        }
        let now = Instant::now();
        let updates_chip = matches!(&intent, reminder_shell::Intent::Snooze(_, _));
        let changed = match &intent {
            reminder_shell::Intent::OpenAllReminders => true,
            reminder_shell::Intent::SetFilter(filter) => self.reminders.set_global_filter(*filter),
            reminder_shell::Intent::Open(row) => koru_store_core::EntityRef::parse(&row.target)
                .is_some_and(|entity| {
                    self.ask_pane(PaneRequest::Navigate {
                        target: koru_workspace_host::NavigationTarget::Document {
                            document: koru_core::DocumentId::from_uuid(entity.document().as_uuid()),
                            node: Some(NodeId::from_uuid(entity.node())),
                        },
                        match_text: None,
                        disposition: koru_workspace_host::SearchTargetDisposition::CurrentWindow,
                    })
                }),
            reminder_shell::Intent::Edit(row) => {
                let handed_off = self.reminders.begin_global_edit(row);
                handed_off
                    && koru_store_core::EntityRef::parse(&row.target).is_some_and(|entity| {
                        self.ask_pane(PaneRequest::Navigate {
                            target: koru_workspace_host::NavigationTarget::Document {
                                document: koru_core::DocumentId::from_uuid(
                                    entity.document().as_uuid(),
                                ),
                                node: Some(NodeId::from_uuid(entity.node())),
                            },
                            match_text: None,
                            disposition:
                                koru_workspace_host::SearchTargetDisposition::CurrentWindow,
                        })
                    })
            }
            reminder_shell::Intent::Recreate(row) => {
                let handed_off = self.reminders.begin_global_recreate(row);
                handed_off
                    && koru_store_core::EntityRef::parse(&row.target).is_some_and(|entity| {
                        self.ask_pane(PaneRequest::Navigate {
                            target: koru_workspace_host::NavigationTarget::Document {
                                document: koru_core::DocumentId::from_uuid(
                                    entity.document().as_uuid(),
                                ),
                                node: Some(NodeId::from_uuid(entity.node())),
                            },
                            match_text: None,
                            disposition:
                                koru_workspace_host::SearchTargetDisposition::CurrentWindow,
                        })
                    })
            }
            reminder_shell::Intent::Snooze(row, until_ms) => self.reminders.apply_global(
                row,
                reminders::GlobalAction::Snooze {
                    until_ms: *until_ms,
                },
            ),
            reminder_shell::Intent::Handled(row) => self
                .reminders
                .apply_global(row, reminders::GlobalAction::Handled),
            reminder_shell::Intent::Pause(row) => self
                .reminders
                .apply_global(row, reminders::GlobalAction::Pause),
            reminder_shell::Intent::Resume(row) => self
                .reminders
                .apply_global(row, reminders::GlobalAction::Resume),
            reminder_shell::Intent::Delete(row) => self
                .reminders
                .apply_global(row, reminders::GlobalAction::Delete),
            reminder_shell::Intent::ClearAllHistory => {
                self.reminders.clear_all_history();
                true
            }
            reminder_shell::Intent::CancelSnooze => self.reminders.cancel_snooze(),
            reminder_shell::Intent::Health(action) => {
                match action {
                    crate::reminder_settings::HealthAction::Refresh => {
                        self.reminder_preferences.refresh_notification_status()
                    }
                    crate::reminder_settings::HealthAction::Repair => {
                        self.reminder_preferences.repair_delivery()
                    }
                    crate::reminder_settings::HealthAction::OpenNotificationSettings => {
                        self.reminder_preferences.open_notification_settings()
                    }
                    crate::reminder_settings::HealthAction::EnableDelivery => {
                        self.reminder_preferences.set_delivery_enabled(true)
                    }
                }
                true
            }
            reminder_shell::Intent::RetryFailed => self
                .reminders
                .failed_owner()
                .map(|(owner, _)| self.reminders.retry_failed(&owner))
                .unwrap_or(false),
            reminder_shell::Intent::DiscardFailed => self
                .reminders
                .failed_owner()
                .map(|(owner, _)| self.reminders.discard_failed(&owner))
                .unwrap_or(false),
        };
        let shell_changed = updates_chip
            && self.reminder_shell.set_global(
                self.reminders.global(),
                reminder_shell::PresentationEnvironment::new(
                    self.reminder_environment.locale.clone(),
                    self.reminder_environment.display_rules.clone(),
                ),
            );
        self.reminder_shell.apply(intent, now);
        changed | shell_changed | (updates_chip && self.push_reminder_chip())
    }

    /// Integration hook for the expanded reminder editor branch. Until that
    /// host registers, the shell does not expose Edit as an enabled action.
    #[allow(dead_code)]
    pub(crate) fn set_global_reminder_edit_host_available(&mut self, available: bool) -> bool {
        let shell = self.reminder_shell.set_edit_available(available);
        let page = match &mut self.tabs_mut().active_mut().view {
            TabView::Reminders(r) => r.set_edit_available(available),
            _ => false,
        };
        shell || page
    }

    /// Consume exactly one durable edit handoff after navigation has landed.
    /// The target and projected draft remain paired until this call.
    #[allow(dead_code)]
    pub(crate) fn take_global_reminder_edit(&mut self) -> Option<reminders::GlobalEditRequest> {
        self.reminders.take_global_edit()
    }

    /// Register the shared creation host only when it can resolve an old
    /// History schedule through the ordinary passed-time proposal/editor flow.
    /// Until then Recreate is absent rather than an enabled immediate insert.
    #[allow(dead_code)]
    pub(crate) fn set_global_reminder_recreate_host_available(&mut self, available: bool) -> bool {
        let shell = self.reminder_shell.set_recreate_available(available);
        let page = match &mut self.tabs_mut().active_mut().view {
            TabView::Reminders(r) => r.set_recreate_available(available),
            _ => false,
        };
        shell || page
    }

    /// Consume exactly one durable History handoff after navigation. The
    /// original draft is still unmodified and must be resolved by creation.
    #[allow(dead_code)]
    pub(crate) fn take_global_reminder_recreate(
        &mut self,
    ) -> Option<reminders::GlobalRecreateRequest> {
        self.reminders.take_global_recreate()
    }

    fn ensure_reminder_profile(&mut self) -> bool {
        let Some(root) = self.document_root() else {
            return false;
        };
        let Some(document) = self.active_document else {
            return false;
        };
        let Some((_, profile, _, Some(workspace))) = self.pane_context.as_ref() else {
            return false;
        };
        let Ok(entity) = koru_store_core::EntityRef::new(
            "document",
            koru_store_core::WorkspaceId::from_uuid(workspace.as_uuid()),
            koru_store_core::DocumentId::from_uuid(document.as_uuid()),
            root.as_uuid(),
        ) else {
            return false;
        };
        self.reminders.ensure_profile(reminders::Target {
            profile: koru_store_core::ProfileId::from_uuid(profile.as_uuid()),
            entity,
        })
    }

    /// Remove exact submitted text during the submission maintenance pass.
    fn apply_pending_reminder_submissions(&mut self, ws: &mut WorkspaceDoc) -> bool {
        let mut changed = false;
        let mut keep = std::collections::VecDeque::new();
        while let Some((target, identity)) = self.pending_reminder_submissions.pop_front() {
            if self.reminder_target_is_active(&target, identity) {
                match self.active_view() {
                    TabView::Leaf(leaf) => changed |= leaf.reminder_submitted(ws, identity),
                    _ => keep.push_back((target, identity)),
                }
            } else {
                keep.push_back((target, identity));
            }
        }
        self.pending_reminder_submissions = keep;
        changed
    }

    fn apply_pending_reminder_cancels(&mut self, ws: &mut WorkspaceDoc) -> bool {
        let mut changed = false;
        let mut keep = std::collections::VecDeque::new();
        while let Some((target, identity)) = self.pending_reminder_cancels.pop_front() {
            if self.reminder_target_is_active(&target, identity) {
                match self.active_view() {
                    TabView::Leaf(leaf) => changed |= leaf.cancel_reminder(ws, identity),
                    _ => keep.push_back((target, identity)),
                }
            } else {
                keep.push_back((target, identity));
            }
        }
        self.pending_reminder_cancels = keep;
        changed
    }

    fn reminder_target_is_active(
        &self,
        target: &reminders::Target,
        identity: koru_editor::reminders::RequestIdentity,
    ) -> bool {
        self.reminder_target_node_is_active(target, identity.node)
    }

    fn reminder_target_node_is_active(&self, target: &reminders::Target, node: NodeId) -> bool {
        let Some((_, profile, _, Some(workspace))) = self.pane_context.as_ref() else {
            return false;
        };
        self.active_document.is_some_and(|document| {
            target.profile.as_uuid() == profile.as_uuid()
                && target.entity.workspace().as_uuid() == workspace.as_uuid()
                && target.entity.document().as_uuid() == document.as_uuid()
                && target.entity.node() == node.as_uuid()
        })
    }

    /// Drain `/remind` after an input gesture without doing Store work. One
    /// background reconciliation later supplies both settings and entity rows.
    fn drain_reminder_request(&mut self) -> bool {
        let root = self.document_root();
        let request = self
            .active_editing_leaf()
            .and_then(|leaf| leaf.take_reminder_request());
        let Some(request) = request else {
            return false;
        };
        // `/remind` is not offered with reminders hidden; a request that
        // arrives anyway is dropped here rather than written (koru-features).
        if !koru_features::reminders() {
            return false;
        }
        let Some((_, profile, _, Some(workspace))) = self.pane_context.as_ref() else {
            return false;
        };
        let Some(document) = self.active_document else {
            return false;
        };
        let entity = koru_store_core::EntityRef::new(
            if root == Some(request.identity.node) {
                "document"
            } else {
                "block"
            },
            koru_store_core::WorkspaceId::from_uuid(workspace.as_uuid()),
            koru_store_core::DocumentId::from_uuid(document.as_uuid()),
            request.identity.node.as_uuid(),
        );
        let Ok(entity) = entity else {
            return false;
        };
        let mut context = self.reminder_environment.resolution.clone();
        context.due_anchor = request.due_anchor.clone();
        self.reminders.open(
            reminders::Target {
                profile: koru_store_core::ProfileId::from_uuid(profile.as_uuid()),
                entity,
            },
            request,
            context,
        );
        true
    }

    fn push_reminder_chip(&mut self) -> bool {
        let Some(document) = self.active_document else {
            return false;
        };
        let Some(workspace) = self.current_workspace() else {
            return false;
        };
        let store_document = koru_store_core::DocumentId::from_uuid(document.as_uuid());
        let store_workspace = koru_store_core::WorkspaceId::from_uuid(workspace.as_uuid());
        let lang = crate::format::lang();
        let mut reminders = HashMap::<NodeId, Vec<koru_editor::reminders::InlineChip>>::new();
        let mut authoritative_ids = HashSet::new();
        for row in &self.reminders.global().rows {
            let Some(entity) = koru_store_core::EntityRef::parse(&row.target) else {
                continue;
            };
            if entity.workspace() != store_workspace || entity.document() != store_document {
                continue;
            }
            authoritative_ids.insert(row.reminder_id.clone());
            let snoozed = row.snoozed;
            let label = if snoozed {
                row.sort_at_ms.map_or_else(
                    || {
                        reminder_creation::format_draft_label_during_maintenance(
                            lang,
                            &self.reminder_environment.locale,
                            &self.reminder_environment.resolution.current_zone,
                            &row.draft,
                        )
                    },
                    |until_ms| {
                        reminder_creation::format_instant_label_during_maintenance(
                            &self.reminder_environment.locale,
                            &self.reminder_environment.display_rules,
                            until_ms,
                        )
                    },
                )
            } else {
                reminder_creation::format_draft_label_during_maintenance(
                    lang,
                    &self.reminder_environment.locale,
                    &self.reminder_environment.resolution.current_zone,
                    &row.draft,
                )
            };
            reminders
                .entry(NodeId::from_uuid(entity.node()))
                .or_default()
                .push(koru_editor::reminders::InlineChip {
                    reminder_id: row.reminder_id.clone(),
                    label,
                    paused: row.rule_paused,
                    snoozed,
                    attention: row.state == koru_editor::reminders::GlobalItemState::NeedsAttention,
                    handled: row.state == koru_editor::reminders::GlobalItemState::History,
                });
        }
        // A successful create reaches the Store before the projection snapshot
        // necessarily contains it. Pending and acknowledged records therefore
        // remain the inline source of truth until their client-minted ids show
        // up authoritatively. Failed records stay in the recovery surface,
        // where Retry/Edit/Dismiss are available, rather than masquerading as
        // live reminders in the document.
        for optimistic in self.reminders.optimistic_creations() {
            if matches!(
                optimistic.state,
                koru_editor::reminders::OptimisticState::Failed { .. }
            ) || authoritative_ids.contains(&optimistic.reminder_id)
            {
                continue;
            }
            let Some(entity) = koru_store_core::EntityRef::parse(&optimistic.target) else {
                continue;
            };
            if entity.workspace() != store_workspace || entity.document() != store_document {
                continue;
            }
            reminders
                .entry(NodeId::from_uuid(entity.node()))
                .or_default()
                .push(koru_editor::reminders::InlineChip {
                    reminder_id: optimistic.reminder_id.clone(),
                    label: reminder_creation::format_draft_label_during_maintenance(
                        lang,
                        &self.reminder_environment.locale,
                        &self.reminder_environment.resolution.current_zone,
                        &optimistic.draft,
                    ),
                    paused: false,
                    snoozed: false,
                    attention: false,
                    handled: false,
                });
        }
        // A build that hides reminders draws no reminder pills in the
        // document either (koru-features): an empty map clears any standing.
        if !koru_features::reminders() {
            reminders.clear();
        }
        match self.active_view() {
            TabView::Leaf(leaf) => leaf.set_reminder_chips(reminders),
            TabView::Tasks(t) => t
                .body_leaf_mut()
                .is_some_and(|leaf| leaf.set_reminder_chips(reminders)),
            _ => false,
        }
    }

    fn ai_visible(&self) -> bool {
        self.ai_panel.is_open()
    }

    /// **A message the person asked to forward** (2026-11-30): a menu of
    /// where to — the Bots on the roster, then the recent chats — at the
    /// pointer. Nothing is sent: the chosen conversation opens with the
    /// message in its bar, for a note and a send.
    fn open_pending_forward(&mut self) -> bool {
        let mut request = self.ai_chat.take_forward_request();
        if request.is_none() {
            self.each_tab_mut(|tab| {
                if request.is_none()
                    && let Some(view) = tab.view.chat_view_mut()
                {
                    request = view.take_forward_request();
                }
                false
            });
        }
        let Some(markdown) = request else {
            return false;
        };
        let mut names = Vec::new();
        let mut items = Vec::new();
        if crate::bots::shown() {
            for bot in self.explore.bots().bots() {
                names.push((bot.id.as_uuid(), bot.name.clone()));
                items.push(MenuAction::ForwardToBot(bot.id));
            }
        }
        let bots: std::collections::HashSet<_> = self
            .explore
            .bots()
            .bots()
            .iter()
            .map(|bot| bot.main_chat)
            .collect();
        let chats: Vec<_> = self
            .plus_recent_chats()
            .into_iter()
            .filter(|(chat, _)| !bots.contains(chat))
            .collect();
        if !items.is_empty() && !chats.is_empty() {
            items.push(MenuAction::Divider);
        }
        for (chat, title) in chats {
            names.push((chat.as_uuid(), title));
            items.push(MenuAction::ForwardToChat(chat));
        }
        if items.is_empty() {
            return false;
        }
        context_menu::set_forward_names(names);
        self.open_subject_menu(MenuSubject::Forward { markdown }, items, self.pointer)
    }

    /// **Forward to a Bot or a chat, chosen**: it opens, and once its chat
    /// is on screen the message is in its bar ([`Self::deliver_pending_forward`]).
    fn forward_to(&mut self, markdown: String, action: MenuAction) -> bool {
        let (opened, chat) = match action {
            MenuAction::ForwardToBot(bot) => {
                let Some(row) = self.explore.bots().menu_row(bot) else {
                    return false;
                };
                let chat = row.main_chat;
                (self.open_bot_tab(row), chat)
            }
            MenuAction::ForwardToChat(chat) => (self.open_ai_chat_tab_for(chat), chat),
            _ => return false,
        };
        if opened {
            self.pending_forward = Some((chat, markdown));
        }
        opened
    }

    /// The forwarded message reaches its chat's bar as soon as that chat's
    /// view is there — a Bot's conversation is built when its tab shows.
    fn deliver_pending_forward(&mut self) -> bool {
        let Some((chat, markdown)) = self.pending_forward.take() else {
            return false;
        };
        let mut delivered = false;
        self.each_tab_mut(|tab| {
            if !delivered
                && tab.view.chat_id() == Some(chat)
                && let Some(view) = tab.view.chat_view_mut()
            {
                view.forward_here(Some(chat), markdown.clone());
                delivered = true;
            }
            delivered
        });
        if !delivered {
            self.pending_forward = Some((chat, markdown));
        }
        delivered
    }

    /// **A terminal a Bot opened in a folder** (2026-11-30), or a terminal
    /// link a Bot wrote that the person clicked: from the pane's chat or
    /// any chat tab, a Bot's conversation included.
    fn open_pending_terminal(&mut self) -> bool {
        let mut request = self.ai_chat.take_open_terminal_request();
        if request.is_none() {
            self.each_tab_mut(|tab| {
                if request.is_none()
                    && let Some(view) = tab.view.chat_view_mut()
                {
                    request = view.take_open_terminal_request();
                }
                false
            });
        }
        let Some(request) = request else {
            return false;
        };
        self.open_terminal_in(&request.directory, &request.program)
    }

    /// **Open `program` in `directory`**, beside what is on screen: a shell
    /// or an agent's CLI from the window's own profiles — never anything
    /// else — in a folder that exists. The program's key as the Bots
    /// engine's `open_terminal` names it; empty is the person's usual shell.
    /// A pane of one group splits to the right, so the conversation stays
    /// in view; otherwise the tab joins the group in focus.
    pub(super) fn open_terminal_in(&mut self, directory: &std::path::Path, program: &str) -> bool {
        use koru_session_protocol::SessionProfileKey;
        if !directory.is_absolute() || !directory.is_dir() {
            tracing::warn!(target: "koru::terminal", "a Bot asked for a terminal in a folder that does not exist");
            return false;
        }
        let key = match koru_bots_engine_program(program) {
            Some(key) => key,
            None => {
                tracing::warn!(target: "koru::terminal", "a Bot asked for a program Koru does not open");
                return false;
            }
        };
        let Some(profile) =
            koru_session_profiles::built_in_profiles()
                .into_iter()
                .find(|profile| {
                    matches!(&profile.id, SessionProfileKey::BuiltIn(id) if id.as_str() == key)
                        && profile.label != koru_session_profiles::ProfileLabel::CodexEmbedded
                })
        else {
            return false;
        };
        let split =
            (self.panes.iter_groups().count() == 1).then_some(koru_editor::SplitSide::Right);
        tracing::info!(target: "koru::terminal", program = key, "a Bot opened a terminal in a folder");
        self.open_launch_tab_in(profile, None, split, Some(directory.to_path_buf()));
        true
    }

    /// A document chip in the AI chat opens a fresh tab, preserving the chat.
    /// Alt+click asks the same place chooser used by document references.
    fn open_pending_ai_document(&mut self) -> bool {
        let place = self.ai_chat.take_place_document_request().or_else(|| {
            self.tabs_mut()
                .active_view()
                .chat_view_mut()
                .and_then(|view| view.take_place_document_request())
        });
        if let Some(link) = place {
            return self.open_ai_document_link(link, true);
        }
        let link = self.ai_chat.take_open_document_request().or_else(|| {
            self.tabs_mut()
                .active_view()
                .chat_view_mut()
                .and_then(|view| view.take_open_document_request())
        });
        let Some(link) = link else {
            return false;
        };
        self.open_ai_document_link(link, false)
    }

    fn open_ai_document_link(&mut self, link: koru_link::KoruLink, choose_place: bool) -> bool {
        if let koru_link::KoruLink::Bot { bot, .. } = &link {
            let Some(row) = self
                .explore
                .bots()
                .menu_row(koru_ai_core::bots::BotId::from_uuid(*bot))
            else {
                return false;
            };
            self.open_bot_tab(row);
            return true;
        }
        let koru_link::KoruLink::Document { document, node } = link else {
            return false;
        };
        let target = koru_editor::trigger::DocumentTarget {
            document: koru_core::DocumentId::from_uuid(document),
            node: node.map(koru_core::NodeId::from_uuid),
        };
        if choose_place {
            self.open_place_chooser(
                koru_editor::view_state::Reference::Document(target),
                self.pointer,
            )
        } else {
            self.open_document_target(target, OpenWhere::NewTab)
        }
    }

    /// A sent file opens over this window whether the click came from the AI
    /// column or an AI chat tab. Preparation is a worker's; this records the
    /// loading preview now so the click has an immediate visible answer.
    fn open_pending_ai_attachment(&mut self) -> bool {
        let request = self.ai_chat.take_attachment_open_request().or_else(|| {
            self.tabs_mut()
                .active_view()
                .chat_view_mut()
                .and_then(|view| view.take_attachment_open_request())
        });
        let Some(request) = request else {
            return false;
        };
        self.file_preview = Some(file_preview::FilePreview::open(request));
        true
    }

    fn file_preview_press(&mut self, x: f32, y: f32) -> bool {
        let stays_open = self
            .file_preview
            .as_mut()
            .is_some_and(|preview| preview.press(x, y, self.viewport));
        if !stays_open {
            self.file_preview = None;
        }
        true
    }

    fn file_preview_key(&mut self, key: &Key) -> bool {
        if matches!(key, Key::Named(winit::keyboard::NamedKey::Escape)) {
            self.file_preview = None;
        } else if let Some(preview) = self.file_preview.as_mut() {
            preview.key(key, self.viewport);
        }
        true
    }

    /// **A changed file's path was pressed in a chat** (D62) — in the pane
    /// or in the active chat tab — for a file that is not opened directly:
    /// show it in Explorer or Finder through the shell's one seam, the same
    /// `PaneRequest::RevealPath` Runs' *Open location* sends.
    /// *Save as…* was chosen in a chat's picture viewer — the Koru AI
    /// column's or the active chat tab's: the shell raises the dialog and
    /// writes the file as it was sent.
    fn save_pictures_from_chat(&mut self) {
        let pane = self
            .ai_chat
            .take_picture_save()
            .map(|(name, bytes)| (name, std::sync::Arc::from(&bytes[..])));
        let tab = self
            .tabs_mut()
            .active_view()
            .chat_view_mut()
            .and_then(|view| view.take_picture_save());
        for (name, bytes) in pane.into_iter().chain(tab) {
            self.ask_pane(koru_workspace_host::PaneRequest::SavePicture { name, bytes });
        }
    }

    fn reveal_paths_from_chat(&mut self) {
        let pane = self.ai_chat.take_reveal_path_request();
        let tab = self
            .tabs_mut()
            .active_view()
            .chat_view_mut()
            .and_then(|view| view.take_reveal_path_request());
        for path in pane.into_iter().chain(tab) {
            self.ask_pane(koru_workspace_host::PaneRequest::RevealPath(path));
        }
    }

    /// The **+** at the end of a chat picker's agent rail was pressed — in
    /// the pane or in the active chat tab: open Settings on Coding → Agent
    /// providers, the same page *Agents › Manage…* opens.
    fn open_agent_settings_from_chat(&mut self) -> bool {
        let pane = self.ai_chat.take_agent_settings_request();
        let tab = self
            .tabs_mut()
            .active_view()
            .chat_view_mut()
            .is_some_and(|view| view.take_agent_settings_request());
        (pane || tab) && self.open_settings_page(koru_settings_ui::PageId::AgentProviders)
    }

    /// Consume the one secret-bearing handoff immediately into the provider's
    /// zeroizing vault type. No gateway request, log, or persisted UI setting
    /// ever carries the key.
    ///
    /// An agent chat asked for its working folder: hand the native picker to
    /// the shell and remember who asked, so the answer returns to the same
    /// surface. Either the pane's surface or the active AI chat tab may ask.
    /// The `AiChat` arm only: a chat a container embeds works in a folder
    /// that container's owner sets, so it never asks here.
    fn ask_pending_ai_chat_folder(&mut self) {
        let (request, source) = if let Some(request) = self.ai_chat.take_working_folder_request() {
            (Some(request), AiChatFolderSource::Pane)
        } else if let TabView::AiChat(view) = self.tabs_mut().active_view() {
            (
                view.take_working_folder_request(),
                AiChatFolderSource::AiChatTab,
            )
        } else {
            (None, AiChatFolderSource::Pane)
        };
        let Some(request) = request else {
            self.ask_pending_bot_folder();
            return;
        };
        self.ai_chat_folder_ask = Some((source, request.chat));
        self.bot_create_folder_ask = None;
        self.ask_pane(koru_workspace_host::PaneRequest::ChooseAiChatFolder {
            title: koru_i18n::t(crate::format::lang(), koru_i18n::Key::AiAgentChooseFolder)
                .to_owned(),
            start: request.start,
        });
    }

    /// Route This computer to the same native picker for either chat host.
    fn ask_pending_ai_computer(&mut self) {
        let (request, source) = if let Some(request) = self.ai_chat.take_computer_picker_request() {
            (Some(request), AiChatFolderSource::Pane)
        } else if let Some(view) = self.tabs_mut().active_view().chat_view_mut() {
            (
                view.take_computer_picker_request(),
                AiChatFolderSource::AiChatTab,
            )
        } else {
            (None, AiChatFolderSource::Pane)
        };
        let Some(kind) = request else {
            return;
        };
        self.ai_computer_ask = Some((source, kind));
        let key = match kind {
            koru_ai_ui::ComputerPickerKind::File
            | koru_ai_ui::ComputerPickerKind::WorkspaceFile => {
                koru_i18n::Key::AiComputerFileChoiceTitle
            }
            koru_ai_ui::ComputerPickerKind::Folder => koru_i18n::Key::AiComposerComputerFolder,
        };
        self.ask_pane(koru_workspace_host::PaneRequest::ChooseAiComputer {
            title: koru_i18n::t(crate::format::lang(), key).to_owned(),
            folder: kind == koru_ai_ui::ComputerPickerKind::Folder,
        });
    }

    fn ask_pending_ai_import(&mut self) {
        let (request, source) = if let Some(request) = self.ai_chat.take_workspace_import_request()
        {
            (Some(request), AiChatFolderSource::Pane)
        } else if let Some(view) = self.tabs_mut().active_view().chat_view_mut() {
            (
                view.take_workspace_import_request(),
                AiChatFolderSource::AiChatTab,
            )
        } else {
            (None, AiChatFolderSource::Pane)
        };
        let Some(request) = request else {
            return;
        };
        self.ai_import_asks
            .insert(request.op, (source, request.chat));
        self.ask_pane(koru_workspace_host::PaneRequest::ImportAiWorkspaceFile {
            op: request.op,
            workspace: koru_core::WorkspaceId::from_uuid(request.workspace.as_uuid()),
            path: request.path,
        });
    }

    /// The handoff can come from either the right-hand pane's shared surface or
    /// from an active Koru AI tab; both use the same vault entry.
    fn save_pending_ai_credential(&mut self) -> bool {
        enum Source {
            Pane,
            AiChatTab,
        }
        let (request, source) = if let Some(request) = self.ai_chat.take_openai_credential_request()
        {
            (Some(request), Source::Pane)
        } else if let TabView::AiChat(view) = self.tabs_mut().active_view() {
            (view.take_openai_credential_request(), Source::AiChatTab)
        } else {
            (None, Source::Pane)
        };
        let Some(request) = request else {
            return false;
        };
        let account = format!("koru-{}", koru_channel::segment());
        let result = match request.into_secret() {
            Some(secret) => SecretString::new(secret)
                .and_then(|secret| OsCredentialStore.save_openai(&account, secret)),
            None => OsCredentialStore.remove_openai(&account),
        }
        .map_err(|error| error.public_message);
        match source {
            Source::Pane => self.ai_chat.openai_credential_saved(result),
            Source::AiChatTab => {
                if let TabView::AiChat(view) = self.tabs_mut().active_view() {
                    view.openai_credential_saved(result)
                } else {
                    false
                }
            }
        }
    }
}

/// Whether this key is somebody **starting to write**, which is the moment a
/// draft becomes a real document.
///
/// Deliberately narrow. Everything a person does while deciding *whether* to
/// write — arrows, Escape, Home, a click, the wheel, even Ctrl+B on an empty
/// line — leaves the draft a draft, because none of it puts a character
/// anywhere. What counts is a printable character, Enter, or a paste.
///
/// **Control codes are not characters.** Ctrl+letter arrives as one on Windows
/// (Ctrl+K is `0x0B`, not `Character("k")`), so `is_control` is what keeps every
/// chord in the key map from creating a document as a side effect.
fn would_type(key: &Key, text: Option<&str>, mods: ModifiersState) -> bool {
    use winit::keyboard::NamedKey;
    if matches!(key, Key::Named(NamedKey::Enter)) {
        return true;
    }
    // Paste, in both spellings — the character never arrives, so nothing below
    // would catch it.
    if koru_keys::has_primary(mods)
        && koru_editor::input::keymap::ctrl_letter(key, text) == Some('v')
    {
        return true;
    }
    if koru_keys::has_primary(mods) || koru_keys::has_foreign_primary(mods) || mods.alt_key() {
        return false;
    }
    text.is_some_and(|t| t.chars().any(|c| !c.is_control()))
}

#[cfg(test)]
impl MainView {
    /// Let a wheel notch arrive in every shown document, as the frames
    /// after it do: a notch glides, so a test that reads where the page
    /// went has to let it get there first.
    pub(crate) fn settle_scroll(&mut self) {
        for (_, group) in self.panes.iter_groups_mut() {
            if let TabView::Leaf(leaf) = group.active_view() {
                Editing::view_mut(leaf).finish_scroll();
            }
        }
    }
}

#[cfg(test)]
mod account_startup_tests;
#[cfg(test)]
mod manage_tests;
#[cfg(test)]
mod product_flags_tests;

/// **Which keys the quick switcher's field takes** (2026-11-10): typing, and
/// the editing chords a field claims — select all, copy, cut, paste, undo,
/// and the word moves and deletes. Anything with Alt held (Ctrl+Alt+W again,
/// Alt+digit) and every other chord goes on to the window, so the chord that
/// opened the switcher still shuts it.
fn filter_field_takes(key: &Key, mods: ModifiersState) -> bool {
    use winit::keyboard::NamedKey;
    if mods.alt_key() {
        return false;
    }
    if !koru_keys::is_chord(mods) {
        return true;
    }
    match key {
        Key::Named(
            NamedKey::Backspace | NamedKey::Delete | NamedKey::ArrowLeft | NamedKey::ArrowRight,
        ) => true,
        Key::Character(c) => matches!(c.to_lowercase().as_str(), "a" | "c" | "v" | "x" | "z"),
        _ => false,
    }
}

#[cfg(test)]
mod tests;

/// The real dispatch for the three entry points that can mutate the document.
///
/// Inherent rather than on the trait, and **named the same**, so `impl View`
/// can delegate and the drain that follows every one of them cannot be skipped
/// by an early return. See the note on the trait impl.
impl MainView {
    /// Document ids still reachable in this workspace — live entries and the
    /// trash. A file pill whose entity is absent from this set is gone.
    fn entity_live(&self) -> std::collections::HashSet<String> {
        let mut live = self.entity_trashed.clone();
        if let Some(entries) = &self.entries {
            for entry in entries {
                live.insert(entry.id.to_storage());
            }
        }
        live
    }

    /// Open a document leaf and apply the explore caption/trash/live cache.
    ///
    /// Unlabelled `AttrValue::Document` pills (Notion MD import) paint as
    /// "unavailable" until `set_entity_titles` runs. `set_entries` only pushes
    /// when the listing *changes*, so a tab opened after entries are stable
    /// would keep that fallback forever without this.
    pub(super) fn document_leaf(&self, ws: &WorkspaceDoc, root: NodeId) -> Leaf {
        let mut leaf = Leaf::document(ws, root);
        let live = self.entity_live();
        leaf.set_entity_titles(&self.entity_titles, &self.entity_trashed, &live);
        leaf.set_schedule_pills(&self.schedule_pill_presentations());
        leaf
    }

    /// Switch the explore pane to Files mode, select the file, and scroll it into view.
    fn reveal_file_in_explorer(&mut self, file: koru_core::DocumentId) {
        if !self.sidebar.is_open() {
            koru_workspace_host::attach_debug!("reveal_file_in_explorer opening sidebar");
            self.toggle_sidebar();
        }
        let node = koru_core::NodeId::from_uuid(file.as_uuid());
        self.explore.show_files();
        self.explore_stale |= self.explore.reveal(node);
        self.explore.select_only(node);
        koru_workspace_host::attach_debug!(
            "reveal_file_in_explorer done file={} node={} mode={:?} selected={:?}",
            file.to_storage(),
            node.to_storage(),
            self.explore.navigator_mode(),
            self.explore.selected().map(|n| n.to_storage())
        );
    }

    /// Rebuild every composite caption from its two live halves.
    ///
    /// Cheap by construction: it walks `entity_headings`, which holds one entry
    /// per distinct deep link on screen rather than one per document in the
    /// workspace. A composite key whose document half is not known yet is
    /// skipped rather than half-rendered — the pill keeps the caption it was
    /// authored with, which already reads `page#heading`.
    fn recompose_deep_link_captions(&mut self) {
        let composed: Vec<(String, String)> = self
            .entity_headings
            .iter()
            .filter_map(|(key, heading)| {
                let title = self
                    .entity_titles
                    .get(koru_editor::pillinfo::document_of(key))?;
                Some((key.clone(), format!("{title}#{heading}")))
            })
            .collect();
        for (key, caption) in composed {
            self.entity_titles.insert(key, caption);
        }
    }

    /// Ask for an outline for every document an open tab links into.
    ///
    /// On the two-second context tick rather than on a change notification,
    /// because there is no notification to have: the app hears about manifest
    /// changes, not about a heading being retyped, and a target in another
    /// workspace says nothing at all. One indexed query per linked document is
    /// the price of the caption being right.
    fn refresh_deep_link_outlines(&mut self) {
        let mut wanted = std::collections::HashSet::new();
        for tab in self.tabs_mut().iter_mut() {
            if let TabView::Leaf(leaf) = &mut tab.view {
                wanted.extend(leaf.deep_link_documents());
            }
        }
        self.deep_link_documents = wanted;
        for document in &self.deep_link_documents {
            self.entity_search
                .request_outline(koru_store_core::ids::DocumentId::from_uuid(
                    document.as_uuid(),
                ));
        }
    }

    /// Push context into an open `@` picker and send its newest query to the
    /// shared search worker. Called after every editor gesture; it is a no-op
    /// when no entity picker is open.
    /// Feed the Tasks page's *Add existing* picker: the scope, the window's
    /// recents while nothing is typed, and the search it owes — the same
    /// service the `@` list in a document asks. Nothing when it is not up.
    fn sync_link_picker(&mut self) -> bool {
        let Some((_, _, _, Some(current))) = self.pane_context.clone() else {
            return false;
        };
        if !matches!(&self.tabs().active_tab().view, TabView::Tasks(t) if t.link_open()) {
            return false;
        }
        let workspaces = self.entity_workspaces.clone();
        let recents = self.recent_document_choices();
        let TabView::Tasks(t) = self.active_view() else {
            return false;
        };
        let mut changed = t.set_link_context(current, workspaces);
        // Recents first, so an empty query's owed search is answered by them
        // and the picker is not left on *Searching…*.
        changed |= t.feed_link_recents(recents);
        let Some(request) = t.take_link_request() else {
            return changed;
        };
        if request.query.trim().is_empty() {
            return changed;
        }
        let scope = request
            .workspaces
            .into_iter()
            .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()))
            .collect();
        self.entity_search.request(request.query, scope);
        true
    }

    fn sync_entity_picker(&mut self) -> bool {
        let link = self.sync_link_picker() | self.sync_bot_page_picker();
        let Some((_, _, _, current)) = self.pane_context.as_ref() else {
            return link;
        };
        let Some(current) = *current else {
            return false;
        };
        let workspaces = self.entity_workspaces.clone();
        // What a bare `@#` links into: this page's own headings. Named here
        // rather than inside the picker because the picker knows nothing about
        // tabs or manifests.
        let here = self.active_document.map(|document| {
            koru_editor::components::entity_picker::DocumentChoice {
                target: koru_editor::trigger::DocumentTarget {
                    document,
                    node: None,
                },
                title: self
                    .entries
                    .as_ref()
                    .and_then(|entries| entries.iter().find(|entry| entry.id == document))
                    .map(|entry| entry.title.clone())
                    .unwrap_or_default(),
                breadcrumb: String::new(),
                is_file: false,
            }
        });
        // A document tab's leaf or the note above a Tasks page: the `@`
        // picker's search and its answers are the leaf's either way.
        let (request, outline, new_page, open, move_selection, changed) =
            match self.active_editing_leaf() {
                Some(leaf) => {
                    let mut changed = leaf.set_entity_context(current, workspaces);
                    changed |= leaf.set_entity_current_document(here);
                    let request = leaf.take_entity_search_request();
                    let outline = leaf.take_heading_request();
                    let new_page = leaf.take_wants_new_page();
                    let open = leaf.take_wants_entity_open();
                    let move_selection = leaf.take_wants_move_selection();
                    (request, outline, new_page, open, move_selection, changed)
                }
                None => (None, None, None, None, None, false),
            };
        let moved = move_selection.is_some();
        if let Some((destination, payload)) = move_selection {
            self.request_selection_move(destination, payload);
        }
        if let Some(document) = outline {
            self.entity_search
                .request_outline(koru_store_core::ids::DocumentId::from_uuid(
                    document.as_uuid(),
                ));
        }
        let opened = open.is_some();
        if let Some((target, where_)) = open {
            self.open_document_target(target, where_);
        }
        // Window recents lead an empty picker. When there are none, ask the
        // shared search index for document titles in the selected scope.
        let recents_mode = self
            .active_editing_leaf()
            .is_some_and(|leaf| leaf.entity_wants_recents());
        let mut fed = false;
        let mut have_recents = false;
        if recents_mode {
            let hits = self.recent_document_choices();
            have_recents = !hits.is_empty();
            let leaf = match self.active_view() {
                TabView::Leaf(leaf) => Some(leaf),
                TabView::Tasks(t) => t.body_leaf_mut(),
                TabView::MiniApp(app) => app.leaf_mut(),
                _ => None,
            };
            if let Some(leaf) = leaf.filter(|_| have_recents) {
                // Compare-first, or this per-gesture sync would report a
                // change every time and pin the redraw loop.
                fed = leaf.set_entity_recents(hits);
            }
        }
        let sent = request.is_some();
        if let Some(request) =
            request.and_then(|r| r.with_document_fallback(recents_mode && have_recents))
        {
            let scope = request
                .workspaces
                .into_iter()
                .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()))
                .collect();
            self.entity_search.request(request.query, scope);
        }
        if let Some(title) = new_page {
            return self.new_page_from_entity(title) || changed;
        }
        changed || sent || opened || moved || fed
    }

    /// The window's recents as picker rows — most recent first, without the
    /// document the picker is open over (moving a selection into the page it
    /// is already on is a reorder, not a move worth offering first).
    fn recent_document_choices(
        &self,
    ) -> Vec<koru_editor::components::entity_picker::DocumentChoice> {
        self.recent_documents
            .iter()
            .filter(|(id, _)| Some(*id) != self.active_document)
            .map(
                |(id, title)| koru_editor::components::entity_picker::DocumentChoice {
                    target: koru_editor::trigger::DocumentTarget {
                        document: *id,
                        node: None,
                    },
                    title: title.clone(),
                    breadcrumb: String::new(),
                    is_file: false,
                },
            )
            .collect()
    }

    /// Forward a committed selection move to the shell, in koru-core terms.
    fn request_selection_move(
        &mut self,
        destination: koru_editor::view_state::MoveSelectionDestination,
        payload: koru_editor::view_state::MoveSelectionPayload,
    ) {
        use koru_editor::view_state::{MoveSelectionDestination, MoveSelectionPayload};
        let payload = match payload {
            MoveSelectionPayload::Rows(ids) => koru_workspace_host::MoveSelectionPayload::Rows(ids),
            MoveSelectionPayload::Inline { runs, attrs } => {
                koru_workspace_host::MoveSelectionPayload::Inline { runs, attrs }
            }
        };
        match destination {
            MoveSelectionDestination::NewPage {
                title,
                follow,
                child,
            } => {
                // The shell will land this window on the new page, and a
                // shell-announced landing records nothing — so the step Back
                // returns to is taken here, at the gesture, the same moment
                // `new_page_from_entity` takes its. The spot's caret row is
                // about to be moved away with the selection; `restore_spot`
                // still lands on the document and reapplies the scroll.
                // A Ctrl+Enter move stays put, so there is no jump to record.
                if follow {
                    self.record_jump();
                }
                self.ask_pane(
                    koru_workspace_host::PaneRequest::MoveSelectionToNewDocument {
                        title,
                        payload,
                        follow,
                        child,
                    },
                );
            }
            MoveSelectionDestination::Existing { target, title } => {
                self.ask_pane(koru_workspace_host::PaneRequest::MoveSelectionToDocument {
                    document: target.document,
                    node: target.node,
                    title,
                    payload,
                });
            }
        }
    }

    /// Hand any arrived outline to the picker waiting for it.
    fn poll_entity_headings(&mut self) -> bool {
        let mut changed = false;
        while let Some(outline) = self.entity_search.poll_outline() {
            let document = koru_core::DocumentId::from_uuid(outline.document.as_uuid());
            let headings: Vec<koru_editor::components::entity_picker::HeadingChoice> = outline
                .headings
                .into_iter()
                .filter_map(|heading| {
                    Some(koru_editor::components::entity_picker::HeadingChoice {
                        // A node id the app cannot parse names nothing it can
                        // land on, so it is dropped rather than offered.
                        node: koru_core::NodeId::parse(&heading.node)?,
                        level: heading.level,
                        text: heading.text,
                    })
                })
                .collect();
            // The cache first: an outline asked for by the caption refresh has
            // no picker waiting for it, and the picker's answer is equally good
            // for the captions.
            let document_key = document.to_storage();
            let mut fresh: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            for heading in &headings {
                fresh.insert(
                    koru_editor::pillinfo::entity_key(
                        &document_key,
                        Some(&heading.node.to_storage()),
                    ),
                    heading.text.clone(),
                );
            }
            // Drop what this document no longer has, so a deleted heading falls
            // back to its authored caption rather than staying stale forever.
            self.entity_headings.retain(|key, _| {
                koru_editor::pillinfo::document_of(key) != document_key || fresh.contains_key(key)
            });
            let moved = fresh.iter().any(|(key, text)| {
                self.entity_headings.get(key).map(String::as_str) != Some(text.as_str())
            });
            self.entity_headings.extend(fresh);
            if moved {
                self.recompose_deep_link_captions();
                let live = self.entity_live();
                let entity_titles = self.entity_titles.clone();
                let entity_trashed = self.entity_trashed.clone();
                for tab in self.tabs_mut().iter_mut() {
                    let leaf = match &mut tab.view {
                        TabView::Leaf(leaf) => Some(leaf),
                        // The note above a Tasks page is a document leaf too.
                        TabView::Tasks(t) => t.body_leaf_mut(),
                        TabView::MiniApp(app) => app.leaf_mut(),
                        _ => None,
                    };
                    if let Some(leaf) = leaf {
                        changed |= leaf.set_entity_titles(&entity_titles, &entity_trashed, &live);
                    }
                }
            }
            let leaf = match self.active_view() {
                TabView::Leaf(leaf) => Some(leaf),
                TabView::Tasks(t) => t.body_leaf_mut(),
                TabView::MiniApp(app) => app.leaf_mut(),
                _ => None,
            };
            if let Some(leaf) = leaf {
                changed |= leaf.set_headings(document, headings, outline.projected);
            }
        }
        changed
    }

    /// Apply metadata for saved links after the store has resolved their ids.
    fn poll_entity_faces(&mut self, ws: &WorkspaceDoc) -> bool {
        let faces = self.entity_search.poll_document_faces();
        if faces.is_empty() {
            return false;
        }
        for face in faces {
            let id = koru_core::DocumentId::from_uuid(face.document.as_uuid());
            self.entity_titles.insert(id.to_storage(), face.title);
            self.entity_file_kinds.insert(id, face.is_file);
        }
        self.refresh_labels(ws);
        true
    }

    /// Apply the newest versioned entity-search answer to the active picker.
    fn poll_entity_picker(&mut self) -> bool {
        let Some(update) = self.entity_search.poll() else {
            return false;
        };
        self.entity_workspaces = update
            .workspaces
            .into_iter()
            .map(
                |workspace| koru_editor::components::entity_picker::WorkspaceChoice {
                    profile: koru_core::ProfileId::from_uuid(workspace.profile.as_uuid()),
                    profile_name: workspace.profile_name,
                    id: koru_core::WorkspaceId::from_uuid(workspace.id.as_uuid()),
                    name: workspace.name,
                },
            )
            .collect();
        for document in &update.documents {
            let key = document.document.to_storage();
            self.entity_titles
                .insert(key.clone(), document.title.clone());
            self.entity_file_kinds.insert(
                koru_core::DocumentId::from_uuid(document.document.as_uuid()),
                document.kind == "file" || document.kind == koru_core::explore::KIND_FILE,
            );
            self.entity_trashed.remove(&key);
        }
        // A Bot tab's *Add a page…* asked: it takes the documents (S5).
        if matches!(&self.tabs().active_tab().view, TabView::Bot(b) if b.page_picker_open()) {
            let hits = update
                .documents
                .iter()
                .filter(|document| {
                    document.kind != "file" && document.kind != koru_core::explore::KIND_FILE
                })
                .map(
                    |document| koru_editor::components::entity_picker::DocumentChoice {
                        target: koru_editor::trigger::DocumentTarget {
                            document: koru_core::DocumentId::from_uuid(document.document.as_uuid()),
                            node: None,
                        },
                        title: document.title.clone(),
                        breadcrumb: document.breadcrumb.clone(),
                        is_file: false,
                    },
                )
                .collect();
            if let TabView::Bot(view) = self.active_view() {
                view.set_picker_results(hits, update.unavailable);
            }
            self.sync_bot_page_picker();
            return true;
        }
        // The Tasks page's *Add existing* picker asked: it takes the answer,
        // documents and files together.
        if matches!(&self.tabs().active_tab().view, TabView::Tasks(t) if t.link_open()) {
            let hits: Vec<_> = update
                .documents
                .iter()
                .map(
                    |document| koru_editor::components::entity_picker::DocumentChoice {
                        target: koru_editor::trigger::DocumentTarget {
                            document: koru_core::DocumentId::from_uuid(document.document.as_uuid()),
                            node: None,
                        },
                        title: document.title.clone(),
                        breadcrumb: document.breadcrumb.clone(),
                        is_file: document.kind == "file"
                            || document.kind == koru_core::explore::KIND_FILE,
                    },
                )
                .collect();
            if let TabView::Tasks(t) = self.active_view() {
                t.set_link_results(hits, update.unavailable);
            }
            let ids = match &self.tabs().active_tab().view {
                TabView::Tasks(page) => page.attachment_ids(),
                _ => Vec::new(),
            };
            let faces = self.attachment_faces(&ids);
            if let TabView::Tasks(page) = self.active_view() {
                page.set_attachment_faces(faces);
            }
            self.sync_link_picker();
            return true;
        }
        let hits = update
            .documents
            .into_iter()
            .filter(|document| {
                self.active_document
                    != Some(koru_core::DocumentId::from_uuid(
                        document.document.as_uuid(),
                    ))
            })
            .map(
                |document| koru_editor::components::entity_picker::DocumentChoice {
                    target: koru_editor::trigger::DocumentTarget {
                        document: koru_core::DocumentId::from_uuid(document.document.as_uuid()),
                        node: document.node.as_deref().and_then(koru_core::NodeId::parse),
                    },
                    title: document.title,
                    breadcrumb: document.breadcrumb,
                    is_file: document.kind == "file"
                        || document.kind == koru_core::explore::KIND_FILE,
                },
            )
            .collect();
        let current = self
            .pane_context
            .as_ref()
            .and_then(|(_, _, _, current)| *current);
        let choices = self.entity_workspaces.clone();
        let have_recents = !self.recent_document_choices().is_empty();
        // The picker that asked is the active tab's editor — a document
        // tab's, or the note above a Tasks page. Answering only a document
        // tab left the note's picker on *Searching…* for ever.
        let applied = match self.active_editing_leaf() {
            Some(leaf) => {
                let context =
                    current.is_some_and(|current| leaf.set_entity_context(current, choices));
                if leaf.entity_wants_recents() && have_recents {
                    context
                } else {
                    leaf.set_entity_search_results(hits, update.unavailable) || context
                }
            }
            None => false,
        };
        let titles = self.entity_titles.clone();
        let trashed = self.entity_trashed.clone();
        let live = self.entity_live();
        for tab in self.tabs_mut().iter_mut() {
            let leaf = match &mut tab.view {
                TabView::Leaf(leaf) => Some(leaf),
                // The note above a Tasks page is a document leaf too.
                TabView::Tasks(t) => t.body_leaf_mut(),
                TabView::MiniApp(app) => app.leaf_mut(),
                _ => None,
            };
            if let Some(leaf) = leaf {
                leaf.set_entity_titles(&titles, &trashed, &live);
            }
        }
        // A catalog may have arrived with the result and initialized the
        // default scope; send the resulting request if so.
        self.sync_entity_picker() || applied
    }

    /// The caption buttons' chips, each teaching the chord that does the same
    /// thing.
    ///
    /// **Every chord here comes from the registry**, through
    /// `koru_keys::show_hint`. They were four `"Ctrl+…"` literals, which is the
    /// mistake the document's menus had already been swept for: on macOS all
    /// four taught a modifier this app does not use. Going through the seam also
    /// means tooltips can stop teaching chords without touching these rows.
    /// Which lane controls this window offers, and where they are right now:
    /// in the lane while the pane is open, folded into the caption's left end
    /// while it is shut (`docs/features/workspace-foundation/TECHNICAL.final.md`
    /// §5.1). The mark leads on Windows and Linux; on a Mac the slot is the
    /// room the traffic lights take, which AppKit draws and
    /// `koru_window::traffic_lights` seats there. New opens the Add… menu
    /// (QUESTIONS.md E21).
    pub(crate) fn leading(&self) -> koru_shell_chrome::lane::Leading {
        koru_shell_chrome::lane::Leading {
            mark: if cfg!(target_os = "macos") {
                koru_shell_chrome::lane::Mark::Lights(koru_window::traffic_lights::LANE_W)
            } else {
                koru_shell_chrome::lane::Mark::Mark
            },
            search: true,
            // No New in the lane (the review's note, E44): the tab strip's `+`
            // is the Add… menu's one door. E21's lane `+` is superseded.
            new: false,
            folded: !self.sidebar.is_open(),
        }
    }

    /// The Tasks page on Today with the caret in its *Add a task…* row —
    /// where a task is typed today. Home's *Add task*.
    pub(crate) fn open_task_capture(&mut self) -> bool {
        let opened = self.open_tasks_tab(
            crate::panes::explore::rail::RailTarget::Bucket(koru_core::tasks::Bucket::Today),
            false,
        );
        if let TabView::Tasks(tasks) = self.active_view() {
            tasks.begin_capture();
        }
        opened
    }

    /// The Home tab — Today — as a singleton, on the Settings tab's pattern.
    pub(super) fn open_home_tab(&mut self) -> bool {
        // Home is hidden for now (`koru_features::HOME_SHOWN`): nothing opens
        // its tab, whoever asks.
        if !koru_features::home() {
            return false;
        }
        let existing = self
            .tabs()
            .iter()
            .position(|t| matches!(&t.view, TabView::Home(_)) && t.draft.is_none());
        if let Some(i) = existing {
            // Handled either way: a press on Today with Today in front is
            // not a press that fell through.
            self.select(i);
            return true;
        }
        self.record_jump();
        self.tabs_mut().push(Tab::home());
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        chrome_debug::chrome_debug!("home tab opened");
        true
    }

    /// Perform what the Home page asked for. Every want is an existing
    /// command; the page only names it.
    fn drain_home(&mut self) {
        let wants = match &mut self.tabs_mut().active_mut().view {
            TabView::Home(page) => page.take_wants(),
            _ => return,
        };
        use crate::panes::home::HomeWant;
        for want in wants {
            match want {
                HomeWant::AddTask => {
                    self.open_task_capture();
                }
                HomeWant::OpenDocument(id) => {
                    self.open_recent_document(id);
                }
                HomeWant::OpenTask { document, node } => {
                    self.open_document_at(document, node);
                }
                // Alt+click on a Due today row: the place chooser at the
                // press, over Home's pane, whose answer opens the task.
                HomeWant::ChooseTaskPlace { document, node, at } => {
                    let page = self.focused_view_rect();
                    self.open_place_chooser(
                        place_chooser::PlaceTarget::Task { document, node },
                        (at.0 + page.x, at.1 + page.y),
                    );
                }
                HomeWant::OpenRun(run) => {
                    self.open_run_tab(run);
                }
            }
        }
    }

    /// The lane's controls where they are **drawn** this frame: in the drawn
    /// pane's top band, or in the drawn caption's leading chain. At rest the
    /// drawn rects are the settled ones, which is what the hit test reads.
    pub(crate) fn lane_controls(&self) -> koru_shell_chrome::lane::LaneRects {
        self.lane_controls_in(self.drawn_caption(), self.sidebar_rect())
    }

    /// The same controls on the **settled** rects — where the hit test reads
    /// them, where accessibility publishes them, where a menu opened from one
    /// of them hangs, and what a test asks mid-slide.
    pub(crate) fn settled_lane_controls(&self) -> koru_shell_chrome::lane::LaneRects {
        self.lane_controls_in(self.regions.caption, self.regions.sidebar)
    }

    fn lane_controls_in(&self, caption: Rect, pane: Rect) -> koru_shell_chrome::lane::LaneRects {
        let leading = self.leading();
        let lane = Rect::new(pane.x, pane.y, pane.w, theme::CAPTION_H.min(pane.h));
        if leading.folded {
            let chain = koru_shell_chrome::caption::leading_chain(caption, leading);
            let leading_rect = if chain.leading.w > 0.0 || pane.w <= 0.0 {
                chain.leading
            } else {
                koru_shell_chrome::lane::solve(lane, leading).leading
            };
            koru_shell_chrome::lane::LaneRects {
                leading: leading_rect,
                toggle: chain.toggle,
                search: chain.search,
                new: chain.new,
                divider: chain.divider,
            }
        } else {
            koru_shell_chrome::lane::solve(lane, leading)
        }
    }

    /// The Search tooltip's chord: this window's, then the agent's global one
    /// when it has registered one, so the button teaches both ways in. Only
    /// when tooltips teach chords at all: `None` in stays `None`.
    fn search_chords(&self, here: Option<String>) -> Option<String> {
        let here = here?;
        Some(match self.global_search_chord.as_deref() {
            Some(anywhere) => koru_i18n::fill(
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::SearchChordsAnywhere),
                &[&here, anywhere],
            ),
            None => here,
        })
    }

    /// The hovered tab's full title tooltip, wrapped at most 400 px wide,
    /// anchored to that tab in whichever pane the pointer is over.
    fn hovered_tab_tooltip(&self, index: usize) -> Option<TooltipContent> {
        const TAB_TOOLTIP_KEY: u64 = 0x5441_4200_0000_0000;
        const TAB_TOOLTIP_MAX_W: f32 = 400.0;
        for (path, _) in self.panes.leaf_rects(self.content()) {
            let Some(header) = self.lane_rect_for(&path) else {
                continue;
            };
            if !header.contains(self.pointer.0, self.pointer.1) {
                continue;
            }
            let group = self.panes.group(&path)?;
            let rect = tabs::layout(header, &group.widths, group.scroll)
                .get(index)?
                .body;
            let tab = group.tabs().get(index)?;
            let title = tab.tooltip();
            if title.trim().is_empty() {
                return None;
            }
            return Some(
                TooltipContent::new(TAB_TOOLTIP_KEY ^ tab.id, rect, title)
                    .wrapped_at(TAB_TOOLTIP_MAX_W),
            );
        }
        None
    }

    /// The `+` button the pointer is over, whichever pane it belongs to — the
    /// New-tab tooltip anchors to this, not to the focused pane's `+`.
    fn hovered_new_tab_rect(&self) -> Option<Rect> {
        for (path, _) in self.panes.leaf_rects(self.content()) {
            let Some(header) = self.lane_rect_for(&path) else {
                continue;
            };
            if !header.contains(self.pointer.0, self.pointer.1) {
                continue;
            }
            let group = self.panes.group(&path)?;
            let button = tabs::new_tab(header, &group.widths, group.scroll);
            if button.w > 0.0 {
                return Some(button);
            }
        }
        None
    }

    fn caption_tooltip(&self, hit: Hit) -> Option<TooltipContent> {
        if self.carrying() || self.sidebar.animating() {
            return None;
        }
        let cap = self.drawn_caption();
        let hint = |id| koru_keys::show_hint(id, koru_keys::Section::Tooltip);
        match hit {
            Hit::ToggleSidebar if !self.toggle_tip_muted => {
                let lang = crate::format::lang();
                let label = if self.sidebar.is_open() {
                    koru_i18n::t(lang, koru_i18n::Key::HideSidebar)
                } else {
                    koru_i18n::t(lang, koru_i18n::Key::ShowSidebar)
                };
                Some(
                    TooltipContent::new(1, self.lane_controls().toggle, label)
                        .with_optional_shortcut(hint(koru_keys::ShortcutId::ToggleExplore)),
                )
            }
            Hit::ToggleContext if CONTEXT_TOGGLE => Some(
                TooltipContent::new(
                    2,
                    koru_shell_chrome::caption::context_toggle_with_host_action(
                        cap,
                        WINDOW_BUTTONS,
                        CONTEXT_TOGGLE,
                        reminder_bell(),
                    ),
                    "Toggle context",
                )
                .with_optional_shortcut(hint(koru_keys::ShortcutId::ToggleContext)),
            ),
            Hit::Search => Some(
                TooltipContent::new(
                    3,
                    self.lane_controls().search,
                    koru_i18n::t(crate::format::lang(), koru_i18n::Key::SearchOrTypeACommand),
                )
                .with_optional_shortcut(self.search_chords(hint(koru_keys::ShortcutId::Search))),
            ),
            // The strip's `+` words: one menu, two doors.
            Hit::New => {
                let square = self.lane_controls().new;
                (square.w > 0.0).then(|| {
                    TooltipContent::new(
                        5,
                        square,
                        koru_i18n::t(crate::format::lang(), koru_i18n::Key::LauncherTooltip),
                    )
                    .with_optional_shortcut(koru_keys::show_hint(
                        koru_keys::ShortcutId::New,
                        koru_keys::Section::Tooltip,
                    ))
                })
            }
            Hit::HostAction if reminder_bell() => Some(TooltipContent::new(
                6,
                koru_shell_chrome::caption::host_action_with_context(
                    cap,
                    WINDOW_BUTTONS,
                    CONTEXT_TOGGLE,
                    reminder_bell(),
                ),
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::ReminderAttention),
            )),
            Hit::Tab(i) => self.hovered_tab_tooltip(i),
            Hit::NewTab => self.hovered_new_tab_rect().map(|slot| {
                TooltipContent::new(
                    4,
                    slot,
                    koru_keys::registry::get(koru_keys::ShortcutId::NewTab).label,
                )
                .with_optional_shortcut(hint(koru_keys::ShortcutId::NewTab))
            }),
            // A hovered history row answers with the exact moment behind its
            // relative time. Keys sit past the caption buttons' 1..4 so a
            // pointer sliding between rows re-anchors while staying warm.
            Hit::Context if self.snapshot_target_agrees() => self
                .context_view
                .history_tooltip(self.regions.context)
                .map(|(row, anchor, detail)| TooltipContent::new(100 + row as u64, anchor, detail)),
            _ => None,
        }
    }

    /// The tooltip for the view icon under the pointer, if one is: its name
    /// and its **slot's** `Alt+digit`, from the registry
    /// (`ExploreView::rail_shortcut`). Keys past the caption's and well
    /// short of the history rows' 100+.
    fn navigator_mode_tooltip(&self, x: f32, y: f32) -> Option<TooltipContent> {
        if self.carrying() || self.sidebar.animating() {
            return None;
        }
        self.explore
            .navigator_mode_rects(self.rail_area())
            .into_iter()
            .enumerate()
            .find(|(_, (_, rect))| rect.w > 0.0 && rect.contains(x, y))
            .map(|(i, (mode, rect))| {
                TooltipContent::new(40 + i as u64, rect, mode.label()).with_optional_shortcut(
                    self.explore
                        .rail_shortcut(mode)
                        .and_then(|id| koru_keys::show_hint(id, koru_keys::Section::Tooltip)),
                )
            })
    }

    /// `Alt+1..8`: the view in that slot down the rail, or nothing — `false`,
    /// and the key falls through — for a slot with no view in it.
    pub(super) fn show_rail_slot(&mut self, slot: usize) -> bool {
        match self.explore.rail_mode_at(slot) {
            Some(mode) => self.show_navigator(mode),
            None => false,
        }
    }

    /// Select an app without changing whether its explorer is docked.
    /// A collapsed explorer presents the requested view as a floating preview.
    pub(super) fn show_navigator(&mut self, mode: crate::panes::explore::NavigatorMode) -> bool {
        let rail_focus = self.focused_rail_identity();
        chrome_debug::chrome_debug!("app switch by chord to {}", mode.token());
        if !self.sidebar.is_open() {
            self.open_explore_preview();
        }
        match mode {
            crate::panes::explore::NavigatorMode::Documents => self.explore.show_documents(),
            crate::panes::explore::NavigatorMode::Files => self.explore.show_files(),
            crate::panes::explore::NavigatorMode::Tasks => {
                self.explore.show_tasks();
                self.explore.focus_tree(self.explore_area());
            }
            // **Focus enters on open**: the chords that show a list put the
            // keyboard in it, on the chat in front of you when it is there.
            crate::panes::explore::NavigatorMode::Chats => {
                self.explore.show_chats();
                self.explore.focus_tree(self.explore_area());
            }
            crate::panes::explore::NavigatorMode::Home => self.explore.show_home(),
            crate::panes::explore::NavigatorMode::Agents => self.explore.show_agents(),
            crate::panes::explore::NavigatorMode::Artifacts => self.explore.show_artifacts(),
            crate::panes::explore::NavigatorMode::Canvases => self.explore.show_canvases(),
            crate::panes::explore::NavigatorMode::Socials => {
                self.open_socials_tab();
                self.explore.focus_tree(self.explore_area());
            }
            crate::panes::explore::NavigatorMode::Bots => {
                self.explore.show_bots();
                self.explore.focus_tree(self.explore_area());
            }
        }
        self.retain_rail_focus(rail_focus);
        self.explore_stale = true;
        self.sync_sidebar_mode_width();
        if self.explore_preview {
            self.explore.focus_tree(self.explore_area());
            self.preview_keyboard_activity(Instant::now());
        }
        true
    }

    fn reminder_bell_rect(&self) -> Rect {
        koru_shell_chrome::caption::host_action_with_context(
            self.drawn_caption(),
            WINDOW_BUTTONS,
            CONTEXT_TOGGLE,
            reminder_bell(),
        )
    }

    fn mouse_move_rest(&mut self, x: f32, y: f32) -> bool {
        // Tab overflow thumb darkens only on the pill — entering/leaving it is a
        // paint change even when `Hit` stays Tab/TabScroll.
        let thumb_tone = self.tab_scrollbar_active_at(self.pointer.0, self.pointer.1)
            != self.tab_scrollbar_active_at(x, y);
        self.pointer = (x, y);
        // **Nothing is explained while something is carried** (the user's
        // screenshot, 2026-11-03: *Chats* hanging over the rail while a
        // view's square was dragged). The press dismissed whatever was
        // showing; this keeps every move of a rail or tab drag from leaving
        // one up, whatever raised it. None returns until the pointer is let
        // go and moves again: the release itself asks nothing.
        if self.carrying() {
            self.tooltip.clear();
        }
        if let Some(dialog) = self.error.as_mut() {
            return dialog.mouse_move(&mut self.engine, self.viewport, x, y);
        }
        if let Some(dialog) = self.import_dialog.as_mut() {
            return dialog.mouse_move(&mut self.engine, self.viewport, x, y);
        }
        if self.workspace_confirmation_mouse_move(x, y) {
            return true;
        }
        if self.profile_wait_mouse_move(x, y) {
            return true;
        }
        // The empty Bots view covers the tab in front: the pointer over
        // the content area is its own.
        let empty_moved = self.bots_empty_mouse_move(x, y);
        if self.bots_empty_covers(x, y) {
            return empty_moved;
        }
        if let Some((dialog, _)) = self.confirm.as_mut() {
            // The scrim is modal over the entire window. Update button hover,
            // then claim even its empty area so the editor underneath neither
            // keeps an I-beam nor receives a hover/mouse transition.
            dialog.mouse_move(&mut self.engine, self.viewport, x, y);
            return true;
        }
        if let Some(offer) = self.file_paste.as_mut() {
            offer
                .dialog
                .mouse_move(&mut self.engine, self.viewport, x, y);
            return true;
        }
        // Before content: the chip sits over the document, and without this the
        // leaf keeps an I-beam and its own hover under a surface you cannot type
        // in. Same reason the *In Trash* band claims the pointer below.
        if self.toast_mouse_move(x, y) {
            return true;
        }
        if self.update_newer_modal_open() {
            return self.update_newer_mouse_move(x, y);
        }
        if self.update_mouse_move(x, y) {
            return true;
        }
        if self.agent_cli_mouse_move(x, y) {
            return true;
        }
        if let Some(dialog) = self.new_document.as_mut() {
            return dialog.mouse_move(&mut self.engine, self.viewport, x);
        }
        if let Some(dialog) = self.snapshot_prompt.as_mut() {
            return dialog.mouse_move(&mut self.engine, self.viewport, x);
        }
        if let Some(dialog) = self.link_device.as_mut() {
            return dialog.mouse_move(&mut self.engine, self.viewport, x, y);
        }
        if let Some(m) = self.workspace_icon.as_mut() {
            return m.mouse_move(&mut self.engine, self.viewport, x, y);
        }
        // **`set_sidebar_width` only — never `relayout`.** That calls
        // `invalidate_size` on every other tab, and per mouse-move it is exactly
        // the O(tabs) cost the responsiveness rules forbid. The content catches
        // up once, on release.
        if let Some(grab) = self.sidebar_drag {
            return self.set_sidebar_width(x - grab);
        }
        if let Some(grab) = self.ai_drag {
            return self.set_ai_width(self.regions.edge.x - (x - grab));
        }
        if let Some(grab) = self.context_drag {
            return self.set_context_width(self.regions.edge.x - (x - grab));
        }
        // The same contract as the two pane edges above: the ratio is cheap
        // geometry, so the hairline and the strips follow the pointer live;
        // the views keep their layout until mouse-up pays one reflow.
        if self.divider_drag.is_some() {
            let content = self.content();
            let d = self.divider_drag.as_mut().unwrap();
            let pos = match d.axis {
                panes::SplitAxis::Vertical => x - d.grab,
                panes::SplitAxis::Horizontal => y - d.grab,
            };
            let moved = self.panes.drag_divider(content, &d.path, pos);
            d.moved |= moved;
            return true;
        }
        // A view's square held on the rail follows the pointer wherever it
        // goes, the way a carried tab does (`explore::apps_rail_drag`).
        if self.explore.rail_dragging() {
            return self.explore.rail_drag_move(self.rail_area(), y);
        }
        if self.workspace_rename.is_some() {
            // A row that is no longer there — the popover closed underneath —
            // reads as "outside", which commits, the same as clicking away.
            let row = self
                .workspace_rename_row()
                .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
            if let Some(f) = self.workspace_rename.as_mut()
                && f.mouse_move(&mut self.engine, row, x)
            {
                return true;
            }
        }
        if self.new_list.is_some() {
            let field = self
                .new_list_field_rect()
                .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
            if let Some(f) = self.new_list.as_mut()
                && f.mouse_move(&mut self.engine, field, x)
            {
                return true;
            }
        }
        // The place chooser tracks its own hover while it stands, the way the
        // menu below does; nothing under it is hovered.
        if let Some(changed) = self.place_chooser_mouse_move(x, y) {
            return changed;
        }
        if let Some(changed) = self.launcher_mouse_move(x, y) {
            return changed;
        }
        // **Innermost flyout first.** Nested overlaps the submenu, the submenu
        // overlaps the parent; asking the parent first would track a row under
        // the flyout and close it by hovering the row that opened it.
        if self.in_nested(x, y) {
            let vp = self.viewport;
            if let Some((_, m)) = self.nested.as_mut() {
                let new = m.item_at(vp, x, y);
                let changed = new != m.hover;
                m.hover = new;
                return changed;
            }
        }
        if self.in_submenu(x, y) {
            let vp = self.viewport;
            let new = self
                .submenu
                .as_ref()
                .map(|(_, m)| m.item_at(vp, x, y))
                .unwrap_or(None);
            let changed = self.submenu.as_ref().is_some_and(|(_, m)| new != m.hover);
            if let Some((_, m)) = self.submenu.as_mut() {
                m.hover = new;
            }
            let opened = match new {
                Some(i) => self.open_nested_submenu(i),
                None => self.nested.take().is_some(),
            };
            return changed || opened;
        }
        // While the context menu is up it tracks its own hover; nothing under it
        // is hovered, so a row does not stay lit behind the menu.
        if self.pin_menu_move(x, y) {
            return true;
        }
        if let Some(menu) = self.menu.as_mut() {
            let new = menu.item_at(self.viewport, x, y);
            // A stepper's cells light one at a time, so the control under the
            // pointer is tracked beside the row under it rather than instead
            // of it: the row a control belongs to is never itself hoverable.
            let control = menu.control_at(self.viewport, x, y);
            let changed = new != menu.hover || control != menu.control_hover;
            menu.hover = new;
            menu.control_hover = control;
            // A glyph is a good button and a poor label: the chip says what the
            // control does and which chord does the same thing. Built here,
            // while `menu` is still borrowed, so the rest of this arm is free to
            // reach for `self` again.
            let tip = control.and_then(|(row, c)| {
                let action = *menu.items().get(row)?;
                let (label, chord) = context_menu::control_tooltip(action, c)?;
                let anchor = menu.control_rect(self.viewport, row, c)?;
                Some(
                    TooltipContent::new(MENU_CONTROL_TIP + c as u64, anchor, label)
                        .with_optional_shortcut(chord),
                )
            });
            let row = new;
            // Also what takes the `⋯` button's own chip down as the pointer
            // crosses into the menu it opened — this arm used to return without
            // touching the tooltip at all, leaving that one hanging under the
            // panel.
            let tip_changed = self.tooltip.set_hover(tip, Instant::now());
            let changed = changed || tip_changed;
            // Hovering a row with a submenu opens it; hovering any other row
            // closes whatever was open. A menu where the flyout lingered over an
            // unrelated row would cover the row you moved to.
            self.nested = None;
            let opened = match row {
                Some(i) => self.open_submenu(i),
                None => self.submenu.take().is_some(),
            };
            return changed || opened;
        }
        let _ = self.reminder_creation.pointer_move(&mut self.engine, x, y);
        if self.reminder_creation.is_open() || self.reminder_creation.cursor(x, y).is_some() {
            self.active_view().clear_hover();
            self.pointer_in_content = false;
            self.tooltip.clear();
            return true;
        }
        let bell = self.reminder_bell_rect();
        let reminder_moved = self.reminder_shell.pointer_move(self.viewport, bell, x, y);
        if bell.contains(x, y) {
            self.active_view().clear_hover();
            self.pointer_in_content = false;
            let changed = self.hover != Some(Hit::HostAction);
            self.hover = Some(Hit::HostAction);
            let tooltip = self.caption_tooltip(Hit::HostAction);
            let tooltip_changed = self.tooltip.set_hover(tooltip, Instant::now());
            return changed || tooltip_changed || reminder_moved;
        }
        if self
            .reminder_shell
            .blocks_pointer(self.viewport, bell, x, y)
        {
            self.active_view().clear_hover();
            self.pointer_in_content = false;
            self.hover = if bell.contains(x, y) {
                Some(Hit::HostAction)
            } else {
                None
            };
            self.tooltip.clear();
            return true;
        }
        // A tree drag follows the pointer wherever it goes — out of the column,
        // the way a leaf row-drag does — so it is settled before anything that
        // would move a highlight under it.
        if self.explore.pointer_active() {
            // A document carried into the pane area gets the pane answers a
            // dragged tab would: the slot marker over a lane, the split
            // preview at an edge.
            self.update_explore_drop(x, y);
            return reminder_moved
                || self
                    .explore
                    .mouse_move(self.explore_area(), self.viewport, x, y);
        }
        // **The popover first, for the same reason `mouse_down` asks first.** It
        // is wider than the column it hangs off, so `regions::hit` answers
        // `Content` for its right-hand half — and the branch below would then
        // call `explore.clear_hover()` and drop the highlight off the row the
        // pointer is actually on. That is what made a profile's remove box
        // vanish as you moved towards it: the ✕ only draws on the hovered row,
        // and the hover was being cleared by the very move that approached it.
        if self.popover_hit(x, y) {
            // The leaf under it must let go too, or a row stays lit behind a
            // menu — the same rule the tab menu follows a few lines above.
            let left_content = self.pointer_in_content;
            if left_content {
                self.active_view().clear_hover();
                self.pointer_in_content = false;
            }
            // The popover belongs to the pane wherever it happens to overhang,
            // so the cursor comes from the pane rather than from the document
            // it is floating over.
            self.hover = Some(Hit::Sidebar);
            let area = self.explore_popover_area();
            let moved = self.explore.mouse_move(area, self.viewport, x, y);
            let opened_help = self.explore.hovering_profile_help() && self.open_help_beside();
            let tip = self.explore.menu_tooltip(area, self.viewport, x, y).map(
                |(rect, text, shortcut)| {
                    TooltipContent::new(38, rect, text).with_optional_shortcut(
                        shortcut
                            .and_then(|id| koru_keys::show_hint(id, koru_keys::Section::Tooltip)),
                    )
                },
            );
            let tip_changed = self.tooltip.set_hover(tip, Instant::now());
            return moved || opened_help || left_content || reminder_moved || tip_changed;
        }

        let preview_changed = self.preview_pointer(x, y);
        let hit = self.hit_at(x, y);
        if !self.carrying() && !self.popover_hit(x, y) {
            if let Some(changed) = self.bot_context_hover(x, y) {
                self.hover = Some(Hit::Context);
                return changed;
            }
        }
        let hover_changed = preview_changed || self.hover != Some(hit);
        self.hover = Some(hit);
        // Leaving the toggle re-arms its hint: pointing at it again is a fresh
        // question, and deserves a fresh answer.
        if hit != Hit::ToggleSidebar {
            self.toggle_tip_muted = false;
        }
        // The carried tab travels with the pointer, and swaps once *it* — not
        // the pointer — is past the middle of a neighbour. The two are only the
        // same when the tab happened to be grabbed dead centre, and it is the
        // tab the eye is judging against.
        if self.group_drag().is_some() {
            if let Some(d) = self.group_drag_mut().as_mut() {
                d.x = x;
                d.y = y;
            }
            // A tear-off freezes the reorder: the tab is on its way out, not to
            // a new slot, so the neighbours stop shuffling around it.
            if !self.drag_tearing() {
                let from = self.group_drag().as_ref().unwrap().index;
                if let Some((_, cx, w)) = self.carried() {
                    let to = tabs::drop_index(
                        self.strip(),
                        &self.tab_widths(),
                        self.tab_scroll(),
                        from,
                        cx + w * 0.5,
                    );
                    if to != from {
                        self.move_tab(from, to);
                    }
                }
            }
            // Once a draggable tab has torn far enough off its strip, switch to
            // the cross-pane drag mode that can split or — documents only —
            // pop out.
            if self
                .group_drag()
                .as_ref()
                .is_some_and(|d| self.is_pane_draggable(d.index) && self.torn_off(d))
            {
                if let Some(d) = self.group_drag().clone() {
                    let source = self.panes.focused_path().clone();
                    let tab_id = self.tabs().get(d.index).map(|t| t.id);
                    if let Some(tab_id) = tab_id {
                        *self.group_drag_mut() = None;
                        self.pane_drag = Some(panes::PaneDrag {
                            source,
                            tab_id,
                            grab_dx: d.grab_dx,
                            origin_y: d.origin_y,
                            x,
                            y,
                        });
                        let _ = self.update_split_intent(x, y);
                    }
                }
            }
            // Always a repaint: the tab moved, or the tear indicator follows.
            return true;
        }

        if let Some(d) = self.pane_drag.as_mut() {
            d.x = x;
            d.y = y;
            let _ = self.update_split_intent(x, y);
            self.update_drop_slot(x, y);
            return true;
        }

        if let Some(grab) = self.tab_scroll_drag() {
            self.ensure_tab_widths();
            let strip = self.strip();
            if let Some(thumb) = tabs::scroll_thumb(strip, &self.tab_widths(), self.tab_scroll()) {
                let pointer = x - grab + thumb.w * 0.5;
                self.set_tab_scroll(tabs::scroll_from_pointer(
                    strip,
                    &self.tab_widths(),
                    pointer,
                ));
            }
            return true;
        }

        // Each column has its own hover, and a pointer that has left one must
        // not leave a row or a section lit behind.
        let explore_moved = if hit == Hit::Sidebar && self.rail_area().contains(x, y) {
            self.explore.clear_hover() | self.explore.apps_rail_mouse_move(self.rail_area(), x, y)
        } else if hit == Hit::Sidebar {
            self.explore.clear_rail_hover()
                | self
                    .explore
                    .mouse_move(self.explore_area(), self.viewport, x, y)
        } else {
            self.explore.clear_hover()
        };
        // A document dragged out of the column gets the pane answers a dragged
        // tab would: the slot marker over a lane, the split preview at an edge.
        self.update_explore_drop(x, y);
        let ai_moved = if self.ai_visible() && self.ai_rect().contains(x, y) {
            self.ai_chat.mouse_move(x, y)
        } else {
            false
        };
        // A live scrollbar drag follows the pointer out of the column, the
        // way every other drag in the app does.
        let context_moved = if self.snapshot_target_agrees()
            && (hit == Hit::Context || self.context_view.is_dragging())
        {
            self.context_view.mouse_move(self.regions.context, x, y)
        } else {
            self.context_view.clear_hover()
        };
        let chrome_moved = explore_moved || ai_moved || context_moved;

        // After the chrome hovers, deliberately: a history row's tooltip is
        // read from the context column's fresh hover, and asking before the
        // update would anchor it one row behind the pointer.
        // The page-furniture AI button is not a caption hit — check it
        // before the caption table, or a pointer on the title icon is
        // `Hit::Content` and teaches nothing.
        let tooltip = if let Some(content) = self.document_ai_tooltip() {
            Some(content)
        } else if hit == Hit::Sidebar {
            // Rail controls share their names with the element projection.
            let rail = self.explore.apps_rail_rects(self.rail_area());
            let lang = crate::format::lang();
            let on = |r: Rect| r.w > 0.0 && r.contains(x, y);
            if let Some((id, square)) = rail.workspaces.iter().find(|(_, rect)| on(*rect)) {
                use crate::panes::sidebar::apps_rail::Hit as RailHit;
                let hit = id.map_or(RailHit::WaitingWorkspace, RailHit::Workspace);
                let name = self
                    .explore
                    .rail_model()
                    .workspaces
                    .into_iter()
                    .find(|item| item.hit == hit)
                    .map(|item| item.name)
                    .unwrap_or_default();
                let shortcut = id.and_then(|id| {
                    self.explore
                        .rail_workspace_ids()
                        .iter()
                        .position(|candidate| *candidate == id)
                        .and_then(koru_keys::registry::workspace_slot)
                        .and_then(|key| koru_keys::show_hint(key, koru_keys::Section::Tooltip))
                });
                Some(TooltipContent::new(5, *square, name).with_optional_shortcut(shortcut))
            } else if on(rail.workspace_menu) {
                // The chord that opens the menu, on the control that does.
                Some(
                    TooltipContent::new(
                        4,
                        rail.workspace_menu,
                        koru_i18n::t(lang, koru_i18n::Key::RailWorkspaceMenu),
                    )
                    .with_optional_shortcut(koru_keys::show_hint(
                        koru_keys::ShortcutId::SwitchWorkspace,
                        koru_keys::Section::Tooltip,
                    )),
                )
            } else if on(rail.overflow) {
                Some(TooltipContent::new(
                    39,
                    rail.overflow,
                    koru_i18n::t(lang, koru_i18n::Key::RailMoreViews),
                ))
            } else if on(rail.help) {
                Some(TooltipContent::new(
                    6,
                    rail.help,
                    koru_i18n::t(lang, koru_i18n::Key::Help),
                ))
            } else if on(rail.settings) {
                // The name and the Settings chord, which the Profile menu's
                // row carried before this square took its place.
                Some(
                    TooltipContent::new(
                        7,
                        rail.settings,
                        koru_i18n::t(lang, koru_i18n::Key::ProfileAppSettings),
                    )
                    .with_optional_shortcut(koru_keys::show_hint(
                        koru_keys::ShortcutId::Settings,
                        koru_keys::Section::Tooltip,
                    )),
                )
            } else if on(rail.profile) {
                koru_keys::show_hint(
                    koru_keys::ShortcutId::SwitchProfile,
                    koru_keys::Section::Tooltip,
                )
                .map(|hint| TooltipContent::new(10, rail.profile, hint))
            } else {
                self.navigator_mode_tooltip(x, y).or_else(|| {
                    self.explore
                        .bots_rail_tooltip(self.explore_area(), x, y)
                        .map(|(id, rect, name)| TooltipContent::new(id, rect, name))
                })
            }
        } else {
            self.caption_tooltip(hit)
        };
        let tooltip_changed = self.tooltip.set_hover(tooltip, Instant::now());

        let inside = hit == Hit::Content && !self.ai_rect().contains(x, y);
        let dragging = self.tabs().active_tab().view.is_dragging();
        let drop_moved = self.track_task_drop(x, y);
        // Leaving the content rect drops the leaf's hover exactly once — its
        // `hover_at` ignores `x`, so a row would otherwise stay lit under a
        // pointer parked over the chrome.
        if !inside && self.pointer_in_content && !dragging {
            self.active_view().clear_hover();
            self.pointer_in_content = false;
            return true;
        }
        self.pointer_in_content = inside;

        // A drag deliberately follows the pointer outside the band: a text
        // selection, a row reorder, a thumb and an image resize all do.
        if !inside && !dragging {
            return reminder_moved
                || hover_changed
                || chrome_moved
                || thumb_tone
                || tooltip_changed
                || drop_moved;
        }
        let (lx, ly) = self.to_leaf(x, y);
        let moved = match self.active_view() {
            TabView::Welcome(w) => w.mouse_move(lx, ly),
            TabView::Trash(t) => View::mouse_move(t, lx, ly),
            TabView::Tasks(t) => View::mouse_move(t, lx, ly),
            TabView::MiniApp(app) => View::mouse_move(app.as_mut(), lx, ly),
            TabView::Reminders(r) => View::mouse_move(r, lx, ly),
            TabView::Settings(s) => View::mouse_move(s, lx, ly),
            TabView::Home(h) => View::mouse_move(h, lx, ly),
            TabView::Feedback(f) => View::mouse_move(f, lx, ly),
            TabView::Diff(d) => View::mouse_move(d, lx, ly),
            TabView::AiChat(a) => View::mouse_move(a, lx, ly),
            TabView::Bot(b) => View::mouse_move(b, lx, ly),
            TabView::Socials(a) => View::mouse_move(a, lx, ly),
            TabView::Session(s) => View::mouse_move(s, lx, ly),
            TabView::Run(r) => View::mouse_move(r, lx, ly),
            TabView::Result(r) => View::mouse_move(r, lx, ly),
            TabView::RoutineNote(n) => View::mouse_move(n.as_mut(), lx, ly),
            TabView::Ocr(r) => View::mouse_move(r, lx, ly),
            TabView::Canvas(c) => View::mouse_move(c, lx, ly),
            TabView::Leaf(l) => Leaf::mouse_move(l, lx, ly),
        };
        reminder_moved
            || moved
            || hover_changed
            || chrome_moved
            || thumb_tone
            || tooltip_changed
            || drop_moved
    }
}

/// One reader of the Terminal settings for the whole process, started by the
/// first window's maintenance pass — so a terminal tab opened before anybody
/// visits Settings still draws the stored cursor. Never blocks.
fn poll_terminal_prefs() {
    static READER: std::sync::Mutex<Option<crate::terminal_prefs::Reader>> =
        std::sync::Mutex::new(None);
    let mut reader = READER.lock().unwrap_or_else(|held| held.into_inner());
    reader
        .get_or_insert_with(crate::terminal_prefs::Reader::new)
        .poll();
}

/// **The window's profile key for a program a Bot named**: the Bots
/// engine's `open_terminal` keys and the aliases an agent may write, and
/// nothing else.
fn koru_bots_engine_program(program: &str) -> Option<&'static str> {
    let wanted = program.trim().to_ascii_lowercase();
    let key = match wanted.as_str() {
        "" | "shell" | "terminal" | "cmd" | "command-prompt" | "platform-shell" => "platform-shell",
        "pwsh" | "powershell" => "powershell",
        "bash" | "git-bash" | "gitbash" | "sh" => "bash",
        "codex" | "codex-cli" => "codex-cli",
        "claude" | "claude-code" => "claude",
        "opencode" => "opencode",
        "grok" => "grok",
        "kimi" => "kimi",
        "copilot" | "github-copilot" => "copilot",
        "qwen" => "qwen",
        "antigravity" => "antigravity",
        "muse" => "muse",
        "devin" => "devin",
        _ => return None,
    };
    Some(key)
}
