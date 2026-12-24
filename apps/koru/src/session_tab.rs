// SPDX-License-Identifier: MPL-2.0

//! A running shell or agent session, hosted as a main-window tab.
//!
//! The presentation is `koru_agents_ui::SessionSurface` — the surface Koru
//! Terminal hosted before it — and this module is koru.exe's adapter over it: the
//! [`View`] methods translated into surface calls, and [`SessionSender`], this
//! app's path from the surface to the per-window session backend
//! (`mainview/session_backend.rs` owns that backend and routes its events back
//! here).
//!
//! Follows the AI-chat-tab precedent (`ai_chat_view.rs`): the `&mut
//! WorkspaceDoc` argument is ignored on every method, because a session has no
//! document. The controller lease, the launch and every stream event are the
//! container's business — a tab only presents.
//!
//! ## What this adapter's boundary cannot carry (Koru Terminal's could)
//!
//! `View::key` speaks `(&Key, Option<&str>, ModifiersState)` with no physical
//! key, no release phase and no repeat flag, and the trait has no IME hook. So
//! a session tab in koru.exe sends every key as a non-repeating press, cannot
//! tell Ctrl+I from Ctrl+Tab on Windows (both arrive as logical Tab), and does
//! no preedit composition. Raw shells work fully on that vocabulary; the gaps
//! are recorded rather than papered over.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;

use koru_agents_ui::{PaneStatus, SessionSurface, SurfaceFocus};
use koru_core::schema::WorkspaceDoc;
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::theme;
use koru_i18n::t;
use koru_session_backend::InteractionSender;
use koru_session_profiles::LaunchProfile;
use koru_session_protocol::{
    GridSize, KeyModifiers, KeyStroke, MouseButton as ProtocolButton, ProjectId, SessionId,
    SessionProfileKey, TerminalKey,
};
use koru_session_view::{
    CellPoint, ClipboardAction, KeyPhase, ManagedKey, PointerModifiers, SessionSurfaceIntent,
    SessionSurfaceInteraction, TerminalKeyEvent, TerminalKeyInput, TerminalShortcut,
};
use koru_workspace::Workspace;
use koru_workspace_host::View;
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::CursorIcon;

/// Koru's path from the surface to the session backend — a newtype over the
/// backend crate's [`InteractionSender`], the same seam Koru Terminal's
/// `TerminalSender` is.
#[derive(Clone)]
pub struct SessionSender(pub InteractionSender);

impl SessionSurfaceInteraction for SessionSender {
    fn dispatch(&mut self, intent: SessionSurfaceIntent) {
        self.0.dispatch(intent);
    }
}

impl koru_agents_ui::SurfaceInteraction for SessionSender {
    fn resize(&self, size: GridSize) {
        self.0.resize(size);
    }

    fn clipboard(&self, action: ClipboardAction) {
        self.0.terminal_clipboard(action);
    }
}

/// A launch this tab was opened for, sent when the tab first becomes active —
/// only then has the surface been measured, and a grid asked for before that
/// is a resize the person watches happen.
#[derive(Clone)]
pub struct PendingLaunch {
    pub profile: LaunchProfile,
    pub raw_fallback: bool,
    /// The project this session starts in, riding the creation request
    /// (ADR-264: placement travels inside creation, never a follow-up
    /// assign). `None` is the Unassigned bucket — the session menu's case.
    pub project: Option<ProjectId>,
    /// Where the session's process starts, when the launch names one: a
    /// recovered tab starts where the lost session was. `None` keeps the
    /// project's folder, then the home folder.
    pub working_directory: Option<std::path::PathBuf>,
    /// Continue the agent's most recent conversation in that folder rather
    /// than start a fresh one (`launch-resume`). Raw agents only.
    pub resume: bool,
    /// Optional explicit external session/conversation id to resume (e.g.
    /// `claude --resume <id>`, `codex resume <id>`, `agy --resume <id>`).
    pub resume_session_id: Option<String>,
    /// Optional agent config/home dir where `resume_session_id` was discovered.
    pub resume_config_dir: Option<std::path::PathBuf>,
    /// Optional custom initial display name (e.g. a resumed conversation's title)
    /// sent to the session host instead of the generic profile name.
    pub display_name: Option<String>,
}

pub struct SessionView {
    pub surface: SessionSurface<SessionSender>,
    /// The session this tab is for, or `None` while its launch has not come
    /// back named. The surface's own `session` field is presentation identity
    /// (set when a frame may land); this is the tab's.
    pub session: Option<SessionId>,
    /// The stable key of the profile this tab's session was launched from —
    /// identity, never a translated label. It is what capture writes beside
    /// the session id, so a restored tab can be labeled before the catalog
    /// answers.
    pub profile_key: Option<SessionProfileKey>,
    pub pending_launch: Option<PendingLaunch>,
    /// One fresh attempt if a resume launch fails before attachment. Taken
    /// when retried and cleared on attachment, so a later exit never restarts.
    pub resume_fallback: Option<PendingLaunch>,
    /// External CLI `(profile, session_id)` resumed by this tab, preserved
    /// after `pending_launch` is taken so the worktree session picker can hide
    /// sessions that are already running in Koru.
    pub resumed_external: Option<(koru_session_profiles::ProfileLabel, String)>,
    /// What this tab was when it was saved — its folder, its project, whether
    /// it was a raw terminal — kept from a restore until the Agent's first
    /// catalog says the session is still alive (then it is dropped) or is not
    /// (then the tab offers a replacement instead of closing; ADR-474).
    pub recovery: Option<koru_workspace_host::SessionRecovery>,
    /// The panel a recovered tab shows in place of a terminal.
    pub offer: Option<crate::session_offer::Offer>,
    /// A recovered shell answers its own offer: a fresh prompt in the same
    /// folder asks nothing of the person.
    pub offer_auto_start: bool,
    /// The Terminal settings' version this tab last applied its cursor from.
    cursor_version: u64,
    /// **This tab was opened to watch a delegated run's session.**
    ///
    /// Distinct from [`SessionSurface::watching`], which is where the tab is
    /// *now*: a person who takes the session is driving it and the surface
    /// says so, and when they give it back this is what says the tab goes
    /// back to reading rather than sitting on a session it no longer holds.
    ///
    /// [`SessionSurface::watching`]: koru_agents_ui::SessionSurface::watching
    pub watches_run: bool,
    /// The tab's own fonts. `View::draw` carries no text engine, so the view
    /// owns one — the same shape `ChatSurface` uses inside the AI chat tab.
    engine: TextEngine,
    /// Where the pointer last was, in this view's own space. `mouse_up` and
    /// `cursor_icon` arrive without coordinates.
    pointer: (f32, f32),
    /// Whether a press is held, so `mouse_move` can be a drag.
    pressed: bool,
    /// Current keyboard modifiers pushed by the shell.
    mods: ModifiersState,
    /// In-app `koru://` reference clicked in the terminal grid, drained by
    /// `MainView` after `mouse_up`.
    pending_open_reference: Option<koru_editor::view_state::Reference>,
    /// Full tab viewport before carving out the optional Koru Projects header & Files pane.
    viewport: (f32, f32),
    /// Session header shown when this terminal belongs to a Koru Projects project (Frame 4).
    code_header: crate::code::header::WorktreeHeader,
    code_header_data: Option<crate::code::header::WorktreeHeaderData>,
    pending_header_action: Option<crate::code::header::HeaderAction>,
    /// Right-hand Files explorer pane (Frame 4).
    files_pane: crate::code::files_pane::FilesPane,
    files_pane_width: f32,
    resizing_files_pane: bool,
    hover_files_divider: bool,
    pending_files_pane_width: Option<f32>,
    pending_files_action: Option<crate::code::files_pane::FilesPaneAction>,
    /// Project + folder remembered from `pending_launch` so the Code session
    /// header never flickers away while the launch IPC is in flight.
    pub code_project: Option<(ProjectId, String)>,
    /// Live status derived from the session catalog, surfaced on the tab strip
    /// (spinner while working, question while waiting, done checkmark when
    /// finished in the background, and back to the provider logo when idle).
    session_state: crate::code::worktree_view::WorktreeSessionState,
    reduced_motion: bool,
}

impl SessionView {
    pub fn new(sender: &SessionSender, pending_launch: Option<PendingLaunch>) -> Self {
        let mut surface = SessionSurface::new(
            sender,
            std::sync::Arc::new(koru_session_observability::SessionStats::from_env()),
            crate::format::lang(),
            // Hidden by default (Q-E6 P1): a raw shell rarely wants the
            // pending-input band, so a session tab opens without it. The
            // toggle chord brings it up on demand, and a managed attach
            // reveals it — a managed agent's input *is* the composer. This is
            // koru.exe's choice only; Koru Terminal kept passing its own
            // `composer_default`.
            false,
            // The stored cursor, not the built-in one; `maintain` follows it
            // when Settings changes it.
            crate::terminal_prefs::cursor(),
        );
        // The workspace-host `View` boundary has no window-focus push, so the
        // surface treats the window as focused; `active` (only the shown tab)
        // still gates every blink deadline and every draw.
        surface.window_focused = true;
        surface
            .view
            .set_appearance(crate::terminal_prefs::appearance_for(
                pending_launch.as_ref().map(|launch| &launch.profile.id),
            ));
        let code_project = pending_launch.as_ref().and_then(|launch| {
            let pid = launch.project?;
            let folder = launch
                .working_directory
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())?;
            Some((pid, folder))
        });
        let resumed_external = pending_launch.as_ref().and_then(|launch| {
            launch
                .resume_session_id
                .as_ref()
                .map(|id| (launch.profile.label, id.clone()))
        });
        Self {
            surface,
            session: None,
            cursor_version: crate::terminal_prefs::version(),
            profile_key: pending_launch
                .as_ref()
                .map(|launch| launch.profile.id.clone()),
            pending_launch,
            resume_fallback: None,
            resumed_external,
            recovery: None,
            offer: None,
            offer_auto_start: false,
            watches_run: false,
            engine: TextEngine::new(),
            pointer: (0.0, 0.0),
            pressed: false,
            mods: ModifiersState::empty(),
            pending_open_reference: None,
            viewport: (0.0, 0.0),
            code_header: Default::default(),
            code_header_data: None,
            pending_header_action: None,
            files_pane: Default::default(),
            files_pane_width: crate::code::files_pane::FILES_PANE_WIDTH,
            resizing_files_pane: false,
            hover_files_divider: false,
            pending_files_pane_width: None,
            pending_files_action: None,
            code_project,
            session_state: crate::code::worktree_view::WorktreeSessionState::Idle,
            reduced_motion: false,
        }
    }

    /// Update the tab's live session state from the session catalog.
    pub fn set_session_state(
        &mut self,
        state: crate::code::worktree_view::WorktreeSessionState,
    ) -> bool {
        let changed = self.session_state != state;
        self.session_state = state;
        changed
    }

    /// Clear a background `Done` mark as soon as the user selects/attaches this tab.
    pub fn clear_done_state(&mut self) -> bool {
        if self.session_state == crate::code::worktree_view::WorktreeSessionState::Done {
            self.session_state = crate::code::worktree_view::WorktreeSessionState::Idle;
            true
        } else {
            false
        }
    }

    pub fn set_reduced_motion(&mut self, reduced: bool) -> bool {
        let changed = self.reduced_motion != reduced;
        self.reduced_motion = reduced;
        changed
    }

    pub fn status_animating(&self, reduced: bool) -> bool {
        self.session_state == crate::code::worktree_view::WorktreeSessionState::Working && !reduced
    }

    /// The tab strip mark for this session: spinner while working, question
    /// while waiting on the user, done checkmark when background work finishes,
    /// and `None` (provider logo) when idle or viewed.
    pub fn status_mark(&self) -> Option<koru_shell_chrome::status_mark::StatusMark> {
        use crate::code::worktree_view::{WorktreeSessionState, done_state_color};
        use koru_shell_chrome::status_mark::{self, StatusMark};
        let p = theme::p();
        match self.session_state {
            WorktreeSessionState::Working => Some(StatusMark::Spinner {
                phase: (!self.reduced_motion).then(|| status_mark::spin_phase(Instant::now())),
                color: p.accent,
            }),
            WorktreeSessionState::NeedsYou => {
                let color = theme::accent_tone("orange")
                    .map(|tone| tone.swatch)
                    .unwrap_or(p.notice_fg);
                Some(StatusMark::Question(color))
            }
            WorktreeSessionState::Done => Some(StatusMark::Done(done_state_color())),
            WorktreeSessionState::Idle | WorktreeSessionState::Ended => None,
        }
    }

    pub fn is_resizing_files_pane(&self) -> bool {
        self.resizing_files_pane
    }

    /// The external CLI `(profile, session_id)` this tab is currently running
    /// or launching, if any. Returns `None` once the session exits, fails, or
    /// falls back to a recovery offer.
    pub fn running_external_session(&self) -> Option<(koru_session_profiles::ProfileLabel, &str)> {
        if self.offer.is_some()
            || matches!(
                self.surface.status,
                koru_agents_ui::PaneStatus::Exited
                    | koru_agents_ui::PaneStatus::Failed
                    | koru_agents_ui::PaneStatus::AgentUnavailable
            )
        {
            return None;
        }
        if let Some((profile, id)) = self.resumed_external.as_ref() {
            return Some((*profile, id.as_str()));
        }
        self.pending_launch.as_ref().and_then(|launch| {
            launch
                .resume_session_id
                .as_deref()
                .map(|id| (launch.profile.label, id))
        })
    }

    pub fn set_files_pane_width(&mut self, width: f32) -> bool {
        let clamped = width.clamp(
            crate::code::files_pane::FILES_PANE_MIN_WIDTH,
            crate::code::files_pane::FILES_PANE_MAX_WIDTH,
        );
        if (self.files_pane_width - clamped).abs() < 0.5 || self.resizing_files_pane {
            return false;
        }
        self.files_pane_width = clamped;
        let (w, h) = self.viewport;
        if w > 0.0 && h > 0.0 {
            self.apply_surface_bounds(w, h);
        }
        true
    }

    pub fn take_files_pane_width(&mut self) -> Option<f32> {
        self.pending_files_pane_width.take()
    }

    pub fn set_files_wake(
        &mut self,
        wake: Option<winit::event_loop::EventLoopProxy<koru_workspace_host::app::Wake>>,
    ) {
        self.files_pane.set_wake(wake);
    }

    /// Update the Koru Projects session header and Files pane root for this terminal tab.
    pub fn set_code_header(
        &mut self,
        data: Option<crate::code::header::WorktreeHeaderData>,
    ) -> bool {
        let folder = data
            .as_ref()
            .filter(|d| !d.folder_path.is_empty())
            .map(|d| std::path::PathBuf::from(&d.folder_path));
        let root_changed = self.files_pane.set_root(folder);
        if self.code_header_data == data {
            return root_changed;
        }
        self.code_header_data = data;
        let (w, h) = self.viewport;
        if w > 0.0 && h > 0.0 {
            self.apply_surface_bounds(w, h);
        }
        true
    }

    pub fn take_code_header_action(&mut self) -> Option<crate::code::header::HeaderAction> {
        self.pending_header_action.take()
    }

    pub fn take_files_pane_action(&mut self) -> Option<crate::code::files_pane::FilesPaneAction> {
        self.pending_files_action.take()
    }

    pub fn take_open_reference(&mut self) -> Option<koru_editor::view_state::Reference> {
        self.pending_open_reference.take()
    }

    /// Clear any terminal link hover highlight and URL tooltip (e.g. when the
    /// pointer leaves this tab).
    pub fn clear_hover(&mut self) {
        let _ = self.clear_link_hover();
    }

    fn header_height(&self) -> f32 {
        self.code_header_data
            .as_ref()
            .map(crate::code::header::WorktreeHeader::total_height)
            .unwrap_or(0.0)
    }

    fn files_pane_width(&self, total_w: f32) -> f32 {
        let open = self
            .code_header_data
            .as_ref()
            .is_some_and(|d| d.files_pane_open);
        if !open || total_w < 460.0 {
            return 0.0;
        }
        let max_w = (total_w - 240.0)
            .max(crate::code::files_pane::FILES_PANE_MIN_WIDTH)
            .min(crate::code::files_pane::FILES_PANE_MAX_WIDTH);
        self.files_pane_width
            .clamp(crate::code::files_pane::FILES_PANE_MIN_WIDTH, max_w)
            .min((total_w - 240.0).max(0.0))
    }

    fn on_files_divider(&self, x: f32) -> bool {
        let files_w = self.files_pane_width(self.viewport.0);
        if files_w <= 0.0 {
            return false;
        }
        let divider_x = self.viewport.0 - files_w;
        (x - divider_x).abs() <= crate::code::files_pane::DIVIDER_HIT_HALF_W
    }

    fn apply_surface_bounds(&mut self, w: f32, h: f32) {
        let top = self.header_height();
        let right = self.files_pane_width(w);
        self.surface.bounds = Rect::new(0.0, top, (w - right).max(0.0), (h - top).max(0.0));
        let _ = self.surface.renegotiate_grid();
    }

    /// Show or hide the pending-input composer — koru.exe's spelling of
    /// Koru Terminal's window-menu "Input area" toggle, and the same path:
    /// flip the flag, pull focus out of a band that is no longer there, and
    /// renegotiate the grid the band was carved from (a switch in flight
    /// retargets — `renegotiate_grid` makes that choice).
    pub fn toggle_composer(&mut self) -> bool {
        self.surface.composer_visible = !self.surface.composer_visible;
        if !self.surface.composer_visible && self.surface.focus == SurfaceFocus::Composer {
            self.surface.focus = SurfaceFocus::Terminal;
            self.surface.pending.set_focused(false);
        }
        let _ = self.surface.renegotiate_grid();
        true
    }

    /// The composer's reveal chord: primary+Shift+U. A letter chord because
    /// the `View` boundary cannot tell Ctrl+I from Ctrl+Tab (see the module
    /// docs), and one no shell or registry entry claims — checked before the
    /// composer's own keys so it can also put the band away while focused.
    fn composer_toggle_chord(key: &Key, mods: ModifiersState) -> bool {
        koru_keys::has_primary(mods)
            && mods.shift_key()
            && !mods.alt_key()
            && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("u"))
    }

    /// This tab became the one showing. Mirrors Koru Terminal's
    /// `Surface::activated`: the surface re-enters the sized-snapshot wait
    /// showing its own previous frame — it does not clear the view.
    pub fn activated(&mut self) {
        self.surface.active = true;
        self.surface.view.set_visible(true);
        let managed = self.surface.session_is_managed;
        self.surface.managed.set_visible(managed);
        let eligible = self.surface.blink_eligible();
        let _ = self.surface.reset_cursor_blink(eligible, Instant::now());
    }

    /// This tab stopped being the one showing. No caret, no deadline, no
    /// wakeups — the inactive-tab rule, enforced where the surface enforces it.
    pub fn deactivated(&mut self) {
        self.surface.active = false;
        self.surface.view.set_visible(false);
        self.surface.managed.set_visible(false);
        let _ = self.clear_link_hover();
        let _ = self.surface.sync_cursor_blink(false, Instant::now());
    }

    /// The cell under a point in this view's own coordinates.
    fn cell_at(&self, x: f32, y: f32) -> Option<CellPoint> {
        self.surface.terminal_point(self.surface.split().0, x, y)
    }

    fn update_link_hover(&mut self, point: Option<CellPoint>) -> bool {
        let link_changed = self.surface.view.pointer_hover(point);
        let terminal = self.surface.split().0;
        let tooltip_content = self.surface.view.hovered_link().and_then(|link| {
            let anchor_span = point
                .and_then(|cell| link.span_for_row(cell.row))
                .or_else(|| link.spans.first())?;
            let anchor = self.surface.terminal_span_rect(
                terminal,
                anchor_span.row,
                anchor_span.first_column,
                anchor_span.columns,
            )?;
            let first = link.spans.first().unwrap_or(anchor_span);
            let mut hasher = DefaultHasher::new();
            first.row.0.hash(&mut hasher);
            first.first_column.hash(&mut hasher);
            link.url.hash(&mut hasher);
            Some(koru_ui::tooltip::TooltipContent::new(
                hasher.finish(),
                anchor,
                link.url.clone(),
            ))
        });
        let tooltip_changed = self
            .surface
            .tooltip
            .set_hover(tooltip_content, Instant::now());
        link_changed || tooltip_changed
    }

    fn clear_link_hover(&mut self) -> bool {
        let link = self.surface.view.clear_hover();
        let tooltip = self.surface.tooltip.clear();
        link || tooltip
    }

    fn open_terminal_url(&mut self, url: &str) -> bool {
        let _ = self.surface.tooltip.clear();
        if let Some(reference) = koru_editor::view_state::Reference::of_link(url) {
            self.pending_open_reference = Some(reference);
            return true;
        }
        let lower = url.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            if let Err(_error) = koru_editor::browser::open(url) {
                // Never log the URL itself: it came from terminal output.
                tracing::warn!(target: "koru::terminal", "could not open terminal web link");
            }
            return true;
        }
        false
    }

    /// A shortcut the terminal layer owns, resolved through the shared
    /// registry — after the container has declined the key, which is the
    /// precedence ADR-263 keeps.
    fn shortcut(key: &Key, text: Option<&str>, mods: ModifiersState) -> Option<TerminalShortcut> {
        koru_keys::REGISTRY
            .iter()
            .find(|entry| {
                entry.layer == koru_keys::Layer::Terminal && entry.chord.matches(key, text, mods)
            })
            .and_then(|entry| match entry.id {
                koru_keys::ShortcutId::TerminalCopyOrInterrupt => {
                    Some(TerminalShortcut::CopyOrInterrupt)
                }
                koru_keys::ShortcutId::TerminalCopySelection => {
                    Some(TerminalShortcut::CopySelection)
                }
                koru_keys::ShortcutId::TerminalPaste => Some(TerminalShortcut::Paste),
                koru_keys::ShortcutId::TerminalPasteAlternate => {
                    Some(TerminalShortcut::PasteAlternate)
                }
                _ => None,
            })
    }

    /// The composer's keys. `None` when the composer does not have the
    /// keyboard, so the caller falls through to the grid.
    fn composer_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Option<bool> {
        if self.surface.focus != SurfaceFocus::Composer {
            return None;
        }
        if matches!(
            Self::shortcut(key, text, mods),
            Some(TerminalShortcut::Paste | TerminalShortcut::PasteAlternate)
        ) {
            return Some(self.surface.pending.paste_clipboard());
        }
        match key {
            Key::Named(NamedKey::Escape) => {
                self.surface.focus = SurfaceFocus::Terminal;
                self.surface.pending.set_focused(false);
                return Some(true);
            }
            Key::Named(NamedKey::Backspace) => return Some(self.surface.pending.backspace()),
            Key::Named(NamedKey::Enter) if mods.shift_key() || mods.alt_key() => {
                return Some(self.surface.pending.insert_text("\n"));
            }
            Key::Named(NamedKey::Enter) => {
                let composer = self.surface.split().1;
                let (x, y) = self.surface.pending.layout(composer).send.centre();
                return Some(self.surface.pending.click(composer, x, y));
            }
            _ => {}
        }
        if !mods.control_key()
            && !mods.alt_key()
            && !mods.super_key()
            && let Some(text) = text
        {
            return Some(self.surface.pending.insert_text(text));
        }
        Some(false)
    }

    /// **The keys of a session this window is only reading.**
    ///
    /// There is nothing to type into, so nothing is sent: what is left is the
    /// one control at the foot of the chat and the way to reach it. Tab moves
    /// between the transcript and that control, Enter or Space presses it,
    /// Escape leaves it. Everything else is declined so the container's own
    /// shortcuts still work — a watched tab is still a tab.
    fn watch_key(&mut self, key: &Key, mods: ModifiersState) -> bool {
        match key {
            Key::Named(NamedKey::Tab) if mods.is_empty() || mods.shift_key() => {
                let focused = self.surface.watch_focused();
                self.surface.set_watch_focused(!focused)
            }
            Key::Named(NamedKey::Enter) | Key::Named(NamedKey::Space)
                if self.surface.watch_focused() =>
            {
                self.surface.activate_watch_control()
            }
            Key::Named(NamedKey::Escape) if self.surface.watch_focused() => {
                self.surface.set_watch_focused(false)
            }
            _ => false,
        }
    }

    /// A managed session's keys — approvals and a cancel, never raw bytes.
    fn managed_key(&mut self, key: &Key, mods: ModifiersState) -> bool {
        let key = if koru_keys::has_primary(mods)
            && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("c"))
        {
            Some(ManagedKey::CancelTurn)
        } else {
            match key {
                Key::Named(NamedKey::Tab) if !mods.control_key() => Some(ManagedKey::Tab {
                    reverse: mods.shift_key(),
                }),
                Key::Named(NamedKey::Enter) => Some(ManagedKey::Enter),
                Key::Named(NamedKey::Space) => Some(ManagedKey::Space),
                Key::Named(NamedKey::Escape) => Some(ManagedKey::Escape),
                _ => None,
            }
        };
        key.is_some_and(|key| {
            let outcome = self.surface.managed.handle_key(key);
            outcome.handled || outcome.redraw
        })
    }

    /// The logical key as a terminal key. The `View` boundary carries no
    /// physical key, so the Ctrl+I/Ctrl+Tab distinction Koru Terminal repairs
    /// is not repairable here — Windows reports both as logical Tab.
    fn terminal_key(key: &Key, text: Option<&str>) -> Option<TerminalKey> {
        match key {
            Key::Named(NamedKey::Enter) => Some(TerminalKey::Enter),
            Key::Named(NamedKey::Tab) => Some(TerminalKey::Tab),
            Key::Named(NamedKey::Backspace) => Some(TerminalKey::Backspace),
            Key::Named(NamedKey::Escape) => Some(TerminalKey::Escape),
            Key::Named(NamedKey::ArrowUp) => Some(TerminalKey::ArrowUp),
            Key::Named(NamedKey::ArrowDown) => Some(TerminalKey::ArrowDown),
            Key::Named(NamedKey::ArrowLeft) => Some(TerminalKey::ArrowLeft),
            Key::Named(NamedKey::ArrowRight) => Some(TerminalKey::ArrowRight),
            Key::Named(NamedKey::Home) => Some(TerminalKey::Home),
            Key::Named(NamedKey::End) => Some(TerminalKey::End),
            Key::Named(NamedKey::PageUp) => Some(TerminalKey::PageUp),
            Key::Named(NamedKey::PageDown) => Some(TerminalKey::PageDown),
            Key::Named(NamedKey::Insert) => Some(TerminalKey::Insert),
            Key::Named(NamedKey::Delete) => Some(TerminalKey::Delete),
            Key::Named(NamedKey::Space) => Some(TerminalKey::Character {
                text: " ".to_owned(),
            }),
            Key::Named(named) if let Some(number) = Self::function_key_number(*named) => {
                Some(TerminalKey::Function { number })
            }
            Key::Character(character) => Some(TerminalKey::Character {
                text: character.to_string(),
            }),
            _ => text.map(|text| TerminalKey::Character {
                text: text.to_owned(),
            }),
        }
    }

    fn function_key_number(key: NamedKey) -> Option<u8> {
        match key {
            NamedKey::F1 => Some(1),
            NamedKey::F2 => Some(2),
            NamedKey::F3 => Some(3),
            NamedKey::F4 => Some(4),
            NamedKey::F5 => Some(5),
            NamedKey::F6 => Some(6),
            NamedKey::F7 => Some(7),
            NamedKey::F8 => Some(8),
            NamedKey::F9 => Some(9),
            NamedKey::F10 => Some(10),
            NamedKey::F11 => Some(11),
            NamedKey::F12 => Some(12),
            NamedKey::F13 => Some(13),
            NamedKey::F14 => Some(14),
            NamedKey::F15 => Some(15),
            NamedKey::F16 => Some(16),
            NamedKey::F17 => Some(17),
            NamedKey::F18 => Some(18),
            NamedKey::F19 => Some(19),
            NamedKey::F20 => Some(20),
            NamedKey::F21 => Some(21),
            NamedKey::F22 => Some(22),
            NamedKey::F23 => Some(23),
            NamedKey::F24 => Some(24),
            _ => None,
        }
    }

    fn pointer_modifiers(&self, ctrl: bool) -> PointerModifiers {
        PointerModifiers {
            shift: self.mods.shift_key(),
            control: ctrl || self.mods.control_key(),
            alt: self.mods.alt_key(),
            primary: ctrl || koru_keys::has_primary(self.mods),
        }
    }

    /// A press in the terminal grid at `click_count` clicks. Shared by
    /// `mouse_down` (one) and `mouse_double_click` (two).
    fn grid_press(&mut self, x: f32, y: f32, ctrl: bool, click_count: u8) -> bool {
        let terminal = self.surface.split().0;
        if !terminal.contains(x, y) {
            return false;
        }
        self.surface.focus = SurfaceFocus::Terminal;
        self.surface.pending.set_focused(false);
        if self.surface.session_is_managed {
            let outcome = self.surface.managed.pointer_press(x, y);
            return outcome.handled || outcome.redraw;
        }
        let Some(point) = self.cell_at(x, y) else {
            return true;
        };
        let modifiers = self.pointer_modifiers(ctrl);
        let outcome =
            self.surface
                .view
                .pointer_press(point, ProtocolButton::Left, modifiers, click_count);
        let eligible = self.surface.blink_eligible();
        let blink = outcome.handled && self.surface.reset_cursor_blink(eligible, Instant::now());
        outcome.handled || outcome.redraw || blink
    }
}

impl View for SessionView {
    fn key(
        &mut self,
        _ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if self.files_pane_width(self.viewport.0) > 0.0 && self.files_pane.is_focused() {
            let (handled, action) = self.files_pane.key(&mut self.engine, key, text, mods);
            if let Some(act) = action {
                self.pending_files_action = Some(act);
            }
            if handled {
                return true;
            }
        }
        // A recovered tab has no terminal behind it to type into.
        if let Some(offer) = self.offer.as_mut() {
            return offer.key(key);
        }
        // **Before every other key.** A watched session has no composer to
        // toggle, no grid to type into and no approval to answer; the only
        // keys it has are the ones that reach the control at its foot.
        if self.surface.watching().watching() {
            return self.watch_key(key, mods);
        }
        // Before the composer's own keys, so the chord can put the band away
        // even while it holds the keyboard.
        if Self::composer_toggle_chord(key, mods) && self.surface.status == PaneStatus::Running {
            return self.toggle_composer();
        }
        if let Some(handled) = self.composer_key(key, text, mods) {
            return handled;
        }
        if mods.is_empty()
            && matches!(key, Key::Named(NamedKey::Tab))
            && self.surface.composer_visible
            && self.surface.status == PaneStatus::Running
        {
            self.surface.focus = SurfaceFocus::Composer;
            self.surface.pending.set_focused(true);
            return true;
        }
        if self.surface.status != PaneStatus::Running {
            return false;
        }
        if self.surface.session_is_managed {
            return self.managed_key(key, mods);
        }
        if self.surface.raw_switch_pending {
            return false;
        }
        let input = if let Some(shortcut) = Self::shortcut(key, text, mods) {
            TerminalKeyInput::Shortcut(shortcut)
        } else {
            let Some(key) = Self::terminal_key(key, text) else {
                return false;
            };
            TerminalKeyInput::Stroke(KeyStroke {
                key,
                modifiers: KeyModifiers {
                    shift: mods.shift_key(),
                    control: mods.control_key(),
                    alt: mods.alt_key(),
                    primary: koru_keys::has_primary(mods),
                },
            })
        };
        let outcome = self.surface.view.handle_key(TerminalKeyEvent {
            input,
            // The `View` boundary reports presses only; a release never
            // reaches this adapter.
            phase: KeyPhase::Pressed,
            repeat: false,
        });
        let tip_cleared = outcome.handled && self.surface.tooltip.clear();
        if let Some(action) = outcome.clipboard {
            self.surface.clipboard(action);
        }
        let eligible = self.surface.blink_eligible();
        let blink = outcome.handled && self.surface.reset_cursor_blink(eligible, Instant::now());
        outcome.handled || outcome.redraw || blink || tip_cleared
    }

    fn set_mods(&mut self, mods: ModifiersState) {
        self.mods = mods;
    }

    fn mouse_down(&mut self, _ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        self.pointer = (x, y);
        let _ = self.surface.tooltip.clear();
        if self.on_files_divider(x) {
            let _ = self.surface.view.clear_hover();
            self.resizing_files_pane = true;
            self.hover_files_divider = true;
            return true;
        }
        let files_w = self.files_pane_width(self.viewport.0);
        let main_w = (self.viewport.0 - files_w).max(0.0);
        if files_w > 0.0 && x >= main_w {
            let _ = self.surface.view.clear_hover();
            let (handled, action) = self.files_pane.pointer_press(&mut self.engine, x, y);
            if let Some(act) = action {
                self.pending_files_action = Some(act);
            }
            return handled;
        }
        self.files_pane.blur();
        if let Some(data) = &self.code_header_data {
            let h = crate::code::header::WorktreeHeader::total_height(data);
            if y < h && x < main_w {
                let _ = self.surface.view.clear_hover();
                if let Some(action) = self.code_header.pointer_press(x, y, data) {
                    self.pending_header_action = Some(action);
                }
                return true;
            }
        }
        if let Some(offer) = self.offer.as_mut() {
            let _ = self.surface.view.clear_hover();
            return offer.mouse_down(
                &mut self.engine,
                self.surface.lang,
                self.surface.bounds,
                x,
                y,
            );
        }
        self.pressed = true;
        let composer = self.surface.split().1;
        // The same band, read two ways: the composer when this window drives
        // the session, the read-only footer when it is watching one.
        if self.surface.watching().watching() {
            self.pressed = false;
            let _ = self.surface.view.clear_hover();
            if composer.h > 0.0 && composer.contains(x, y) {
                return self.surface.press_watch_band(x, y);
            }
            return self.surface.set_watch_focused(false);
        }
        if composer.h > 0.0 && composer.contains(x, y) {
            let _ = self.surface.view.clear_hover();
            let handled = self.surface.pending.click(composer, x, y);
            if handled {
                self.surface.focus = if self.surface.pending.focused() {
                    SurfaceFocus::Composer
                } else {
                    SurfaceFocus::Terminal
                };
            }
            return handled;
        }
        self.grid_press(x, y, ctrl, 1)
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        self.pointer = (x, y);
        if self.resizing_files_pane {
            let cleared = self.clear_link_hover();
            let max_w = (self.viewport.0 - 240.0)
                .max(crate::code::files_pane::FILES_PANE_MIN_WIDTH)
                .min(crate::code::files_pane::FILES_PANE_MAX_WIDTH);
            let next =
                (self.viewport.0 - x).clamp(crate::code::files_pane::FILES_PANE_MIN_WIDTH, max_w);
            if (next - self.files_pane_width).abs() >= 0.5 {
                self.files_pane_width = next;
                let (w, h) = self.viewport;
                self.apply_surface_bounds(w, h);
                return true;
            }
            return cleared;
        }
        let on_div = self.on_files_divider(x);
        let mut chrome_changed = on_div != self.hover_files_divider;
        self.hover_files_divider = on_div;
        if self.code_header_data.is_some() {
            chrome_changed |= self.code_header.pointer_move(x, y);
        }
        let files_w = self.files_pane_width(self.viewport.0);
        if files_w > 0.0 {
            chrome_changed |= self.files_pane.pointer_move(x, y);
        }
        let main_w = (self.viewport.0 - files_w).max(0.0);
        if (files_w > 0.0 && x >= main_w) || y < self.header_height() {
            let cleared = self.clear_link_hover();
            return chrome_changed || cleared;
        }
        if self.offer.is_some() {
            let cleared = self.clear_link_hover();
            let offer = self.offer.as_mut().expect("checked above");
            return offer.mouse_move(
                &mut self.engine,
                self.surface.lang,
                self.surface.bounds,
                x,
                y,
            ) || chrome_changed
                || cleared;
        }
        let composer = self.surface.split().1;
        if self.surface.watching().watching() {
            let cleared = self.clear_link_hover();
            return self.surface.hover_watch_band(x, y) || chrome_changed || cleared;
        }
        if composer.h > 0.0 && composer.contains(x, y) {
            let cleared = self.clear_link_hover();
            return self.surface.pending.pointer_moved(composer, x, y) || chrome_changed || cleared;
        }
        let left_composer = self.surface.pending.pointer_moved(composer, -1.0, -1.0);
        if self.surface.session_is_managed {
            let cleared = self.clear_link_hover();
            return left_composer || chrome_changed || cleared;
        }
        if !self.pressed {
            let hovered = self.update_link_hover(self.cell_at(x, y));
            return hovered || left_composer || chrome_changed;
        }
        let Some(point) = self.cell_at(x, y) else {
            return left_composer || chrome_changed;
        };
        let outcome = self
            .surface
            .view
            .pointer_drag(point, self.pointer_modifiers(false));
        outcome.handled || outcome.redraw || left_composer || chrome_changed
    }

    fn mouse_up(&mut self, _ws: &mut WorkspaceDoc) -> bool {
        if self.resizing_files_pane {
            self.resizing_files_pane = false;
            self.pending_files_pane_width = Some(self.files_pane_width);
            return true;
        }
        if !std::mem::take(&mut self.pressed) {
            return false;
        }
        if self.surface.watching().watching() {
            return false;
        }
        if self.surface.session_is_managed {
            return false;
        }
        let (x, y) = self.pointer;
        let terminal = self.surface.split().0;
        let Some(point) = self.cell_at(x, y).or_else(|| {
            let cx = x.clamp(terminal.x, (terminal.x + terminal.w - 1.0).max(terminal.x));
            let cy = y.clamp(terminal.y, (terminal.y + terminal.h - 1.0).max(terminal.y));
            self.cell_at(cx, cy)
        }) else {
            return false;
        };
        let outcome = self.surface.view.pointer_release(
            point,
            ProtocolButton::Left,
            self.pointer_modifiers(false),
        );
        let opened = outcome
            .open_url
            .as_deref()
            .is_some_and(|url| self.open_terminal_url(url));
        let hover_changed = self.surface.view.pointer_hover(self.cell_at(x, y));
        outcome.handled || outcome.redraw || opened || hover_changed
    }

    fn mouse_double_click(&mut self, _ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        self.pointer = (x, y);
        let files_w = self.files_pane_width(self.viewport.0);
        if files_w > 0.0 && x >= self.viewport.0 - files_w {
            if let Some(action) = self.files_pane.pointer_double_click(x, y) {
                self.pending_files_action = Some(action);
                return true;
            }
            return false;
        }
        // A double click selects a word; the click count is the container's
        // timing, and the surface must never do it twice.
        self.grid_press(x, y, false, 2)
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        let files_w = self.files_pane_width(self.viewport.0);
        if files_w > 0.0 && self.files_pane.contains(self.pointer.0, self.pointer.1) {
            self.files_pane.scroll_by(delta);
            return;
        }
        if self.offer.is_some() {
            return;
        }
        let lines = match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(p) => p.y as f32,
        };
        if lines == 0.0 {
            return;
        }
        if self.surface.session_is_managed {
            let line = theme::role::ui().metrics.line_height.max(1.0);
            let next = self.surface.managed.scroll_offset()
                + if lines > 0.0 { -line * 3.0 } else { line * 3.0 };
            self.surface.managed.set_scroll_offset(next);
            return;
        }
        let (x, y) = self.pointer;
        let Some(point) = self.cell_at(x, y) else {
            return;
        };
        let step = if lines > 0.0 { 3 } else { -3 };
        let _ = self
            .surface
            .view
            .wheel(point, step, self.pointer_modifiers(false));
        let _ = self.update_link_hover(self.cell_at(x, y));
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = (w, h);
        self.apply_surface_bounds(w, h);
    }

    fn cursor_icon(&self) -> CursorIcon {
        if self.resizing_files_pane || self.hover_files_divider {
            return CursorIcon::ColResize;
        }
        let files_w = self.files_pane_width(self.viewport.0);
        if files_w > 0.0 && self.files_pane.contains(self.pointer.0, self.pointer.1) {
            return self.files_pane.cursor_icon();
        }
        if let Some(data) = &self.code_header_data {
            let h = crate::code::header::WorktreeHeader::total_height(data);
            if self.pointer.1 < h {
                return self.code_header.cursor_icon();
            }
        }
        if let Some(offer) = self.offer.as_ref() {
            return offer.cursor();
        }
        let composer = self.surface.split().1;
        let (x, y) = self.pointer;
        if composer.h <= 0.0 || !composer.contains(x, y) {
            // Bare URLs in a terminal grid have no button chrome of their own,
            // so hovered terminal links wear the pointer cursor.
            if !self.surface.session_is_managed
                && !self.surface.watching().watching()
                && self.surface.view.hovered_link().is_some()
            {
                return CursorIcon::Pointer;
            }
            return CursorIcon::Default;
        }
        if self.surface.watching().watching() {
            // The band holds one control and a sentence; the hover the
            // surface already tracks is the same question this is.
            return match self.surface.watch_hovered() {
                true => koru_ui::cursor::PRESS,
                false => CursorIcon::Default,
            };
        }
        match self.surface.pending.layout(composer).hit(
            x,
            y,
            self.surface.pending.model().has_retry(),
        ) {
            Some(koru_session_view::PendingInputHit::Draft) => CursorIcon::Text,
            Some(_) => koru_ui::cursor::PRESS,
            None => CursorIcon::Default,
        }
    }

    fn adopt(&mut self, _ws: &WorkspaceDoc) {}

    fn reseat(&mut self, _ws: &WorkspaceDoc) {}

    fn invalidate(&mut self) {
        // A theme or font change invalidates every shaped row; the style is
        // re-prepared on the next draw, which is the first thing with an
        // engine in hand.
        let active = self.surface.active;
        self.surface.view.set_visible(active);
    }

    fn draw(
        &mut self,
        scene: &mut Scene,
        _workspace: &Workspace,
        _images: &koru_draw::ImageCache,
        root: Affine,
        caret_on: bool,
        _pointer: (f32, f32),
    ) {
        // **`scale` is the factor the window appends *after* the scene — and
        // this host appends none.** The surface API's `scale` exists because
        // Koru Terminal's window renders the drawn scene under one more DPI
        // transform (`cx.scale`), and `DeviceGrid` — the thing that snaps every
        // cell edge onto a device pixel — multiplies `root` by it to reach the
        // glass. koru-workspace-host composes the *whole* glass transform into
        // `root` (DPI × display zoom × the tab's origin) and renders the scene
        // 1:1, so the append factor here is exactly 1.
        //
        // This used to pass `root.as_coeffs()[0]` — the DPI×zoom already inside
        // `root` — which made the snapping grid `(dpi·zoom)²` while the frame
        // was drawn under `dpi·zoom`. At 100%/1.0 the square is the same number
        // and every edge landed; at 90%/110% every snapped edge missed the
        // device pixel and the ground antialiased through between cells — the
        // seams in the maintainers' OpenCode block-art screenshot (Q-E8 P10). Proven
        // by rasterization in `koru-session-view/tests/raster.rs`
        // (`the_workspace_host_chain_has_no_seams_at_fractional_zoom`).
        let scale = 1.0;
        self.surface.scale = scale;

        let files_w = self.files_pane_width(self.viewport.0);
        let main_w = (self.viewport.0 - files_w).max(0.0);
        if let Some(data) = self.code_header_data.clone() {
            let h = crate::code::header::WorktreeHeader::total_height(&data);
            if h > 0.0 {
                self.code_header.draw(
                    scene,
                    root,
                    &mut self.engine,
                    Rect::new(0.0, 0.0, main_w, h),
                    &data,
                );
            }
        }

        // A recovered tab paints its offer over the terminal's own ground and
        // nothing else: there is no grid, no composer and no status.
        if let Some(offer) = self.offer.as_ref() {
            let bounds = self.surface.bounds;
            koru_draw::scene::fill(
                scene,
                root,
                self.surface.view.background(),
                &koru_draw::scene::rect(bounds.x, bounds.y, bounds.w, bounds.h),
            );
            let dark = crate::terminal_prefs::appearance_for(self.profile_key.as_ref()).dark;
            let runs_start = scene.encoding().resources.glyph_runs.len();
            offer.draw(
                scene,
                root,
                &mut self.engine,
                self.surface.lang,
                bounds,
                dark,
            );
            let runs_end = scene.encoding().resources.glyph_runs.len();
            koru_draw::text_rendering::record_surface_theme(scene, runs_start..runs_end, dark);
            if files_w > 0.0 {
                self.files_pane.draw(
                    scene,
                    root,
                    &mut self.engine,
                    Rect::new(main_w, 0.0, files_w, self.viewport.1),
                    caret_on,
                );
            }
            return;
        }
        let appearance = crate::terminal_prefs::appearance_for(self.profile_key.as_ref());
        self.surface.view.set_appearance(appearance);
        if self.surface.view.prepare_style(&mut self.engine, scale) {
            // Font/terminal text zoom changes the PTY's cell count as well as
            // its paint. Reuse the same resize path as viewport changes.
            let _ = self.surface.renegotiate_grid();
        }
        // The grid paints whole cells, so what is left over at the right and
        // bottom edge (up to a cell wide or tall, and the content inset) would
        // show the page behind it. The ground goes under the whole pane first.
        let bounds = self.surface.bounds;
        koru_draw::scene::fill(
            scene,
            root,
            self.surface.view.background(),
            &koru_draw::scene::rect(bounds.x, bounds.y, bounds.w, bounds.h),
        );
        let now = Instant::now();
        let eligible = self.surface.blink_eligible();
        let _ = self.surface.sync_cursor_blink(eligible, now);
        let (terminal, composer) = self.surface.split();
        let managed = self.surface.session_is_managed;
        let frame = self
            .surface
            .draw_pane(scene, &mut self.engine, root, terminal, scale, managed);
        let p = theme::p();
        if self.surface.shows_status(&frame, managed) {
            let runs_start = scene.encoding().resources.glyph_runs.len();
            draw_label(
                scene,
                root,
                &mut self.engine,
                t(self.surface.lang, self.surface.status_key()),
                terminal,
                theme::role::ui(),
                p.placeholder,
            );
            let runs_end = scene.encoding().resources.glyph_runs.len();
            if !managed {
                koru_draw::text_rendering::record_surface_theme(
                    scene,
                    runs_start..runs_end,
                    appearance.dark,
                );
            }
        }
        if composer.h > 0.0 {
            if self.surface.watching().watching() {
                self.surface
                    .draw_watch_band(scene, &mut self.engine, root, composer);
            } else {
                self.surface
                    .pending
                    .draw(scene, root, &mut self.engine, composer);
            }
        }
        if let Some(notice) = self.surface.notice.as_deref() {
            draw_label(
                scene,
                root,
                &mut self.engine,
                notice,
                Rect::new(terminal.x, terminal.y + 8.0, terminal.w, 28.0),
                theme::role::meta(),
                p.text_dim,
            );
        }
        if let Some(link) = self.surface.view.hovered_link() {
            if self.surface.tooltip.label() != Some(link.url.as_str()) {
                let _ = self.surface.tooltip.clear();
            }
        } else {
            let _ = self.surface.tooltip.clear();
        }
        self.surface
            .tooltip
            .draw(scene, root, &mut self.engine, terminal, now);
        // The `View` boundary has no presented hook; a drawn frame is the
        // closest moment to acknowledge the transcript the person saw.
        self.surface.presented_managed();
        if files_w > 0.0 {
            self.files_pane.draw(
                scene,
                root,
                &mut self.engine,
                Rect::new(main_w, 0.0, files_w, self.viewport.1),
                caret_on,
            );
            if self.resizing_files_pane || self.hover_files_divider {
                let p = theme::p();
                let color = if self.resizing_files_pane {
                    p.accent
                } else {
                    p.accent.multiply_alpha(0.5)
                };
                koru_draw::scene::fill(
                    scene,
                    root,
                    color,
                    &koru_draw::scene::rect(main_w - 0.5, 0.0, 2.0, self.viewport.1),
                );
            }
        }
    }

    fn animating(&self) -> bool {
        self.surface.active && self.surface.tooltip.animating(Instant::now())
    }

    fn maintenance_deadline(&self) -> Option<Instant> {
        // The caret's quiet interval and the link tooltip's hover delay — only
        // while this surface is the active tab, so an inactive session tab
        // costs no timer wake at all.
        let blink = self
            .surface
            .cursor_blink_active(self.surface.blink_eligible())
            .then_some(self.surface.cursor_blink_deadline)
            .flatten();
        let tooltip = self
            .surface
            .active
            .then(|| self.surface.tooltip.maintenance_deadline())
            .flatten();
        match (blink, tooltip) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn maintain(&mut self, _ws: &mut WorkspaceDoc, now: Instant) -> bool {
        let version = crate::terminal_prefs::version();
        let restyled = version != self.cursor_version;
        if restyled {
            self.cursor_version = version;
            self.surface
                .view
                .set_cursor_preferences(crate::terminal_prefs::cursor());
        }
        let eligible = self.surface.blink_eligible();
        let blinked = self.surface.maintain_cursor_blink(eligible, now);
        let tooltip = self.surface.active && self.surface.tooltip.maintain(now);
        let polled = self.files_pane.poll();
        blinked || restyled || tooltip || polled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **A color chosen in Settings reaches an open terminal.** The Terminal
    /// section was patched and never read back in Koru, so every tab drew the
    /// built-in cursor whatever was picked.
    #[test]
    fn a_cursor_chosen_in_settings_reaches_an_open_terminal() {
        let mut tab = view();
        let mut ws =
            koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();
        // Its own shape, so its own colour: a cursor matching the editor
        // caret takes the caret's colour instead.
        crate::terminal_prefs::adopt(&koru_settings::TerminalSettings {
            cursor_color: koru_settings::CaretColorChoice::Amber,
            cursor_width: koru_settings::TerminalCursorWidth::Thin,
            ..koru_settings::TerminalSettings::default()
        });
        assert!(View::maintain(&mut tab, &mut ws, Instant::now()));
        assert_eq!(
            tab.surface.view.cursor_preferences().color,
            koru_draw::theme::CaretColor::Amber
        );
        assert!(
            !View::maintain(&mut tab, &mut ws, Instant::now()) || tab.surface.blink_eligible(),
            "applied once, not every pass"
        );
    }

    fn view() -> SessionView {
        // A dead channel: the receiver is dropped, so every command the
        // surface sends is discarded — the same affordance the surface crate's
        // own tests use.
        let (sender, _commands) = koru_session_backend::channel();
        SessionView::new(&SessionSender(sender), None)
    }

    /// The inactive-tab rule at the adapter's boundary: a session tab that is
    /// not the one showing is ineligible to blink and sets no timer deadline;
    /// activation makes it eligible again.
    #[test]
    fn activation_gates_blinking_and_the_maintenance_deadline() {
        let mut v = view();
        v.surface.status = PaneStatus::Running;
        assert!(!v.surface.blink_eligible(), "not shown, not eligible");
        assert_eq!(View::maintenance_deadline(&v), None);

        v.activated();
        assert!(v.surface.blink_eligible(), "the shown running tab blinks");

        v.deactivated();
        assert!(!v.surface.blink_eligible());
        assert_eq!(
            View::maintenance_deadline(&v),
            None,
            "deactivation clears every timer wake"
        );
    }

    /// The composer opens hidden (Q-E6 P1) — a raw shell rarely wants the
    /// band — and the reveal chord brings it up and puts it away again,
    /// returning focus to the grid when it takes the band out from under it.
    #[test]
    fn the_composer_is_hidden_by_default_and_the_chord_toggles_it() {
        let mut v = view();
        assert!(!v.surface.composer_visible, "hidden on a fresh session tab");
        v.surface.status = PaneStatus::Running;
        let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
            .expect("create");
        assert!(View::key(
            &mut v,
            &mut ws,
            &Key::Character("u".into()),
            Some("U"),
            koru_keys::PRIMARY_SHIFT,
        ));
        assert!(v.surface.composer_visible, "the chord revealed it");

        // Hide it again while it holds the keyboard: focus must come back to
        // the grid rather than pointing at a band that is no longer there.
        v.surface.focus = SurfaceFocus::Composer;
        v.surface.pending.set_focused(true);
        assert!(View::key(
            &mut v,
            &mut ws,
            &Key::Character("u".into()),
            Some("U"),
            koru_keys::PRIMARY_SHIFT,
        ));
        assert!(!v.surface.composer_visible, "and away again");
        assert_eq!(v.surface.focus, SurfaceFocus::Terminal);
    }

    /// **A watched session's keys reach the one control it has, and nothing
    /// else** (ADR-361). Tab moves to the button at the foot of the chat,
    /// Enter presses it, Escape leaves it — and no key is ever sent to a
    /// session this window is only reading.
    #[test]
    fn a_watched_session_routes_its_keys_to_the_one_control_it_has() {
        let mut v = view();
        v.surface.bounds = Rect::new(0.0, 0.0, 800.0, 600.0);
        v.surface.status = PaneStatus::Running;
        v.surface.set_watching(koru_agents_ui::Watching::Yes);
        let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
            .expect("create");

        // Ordinary typing reaches nothing: there is nowhere for it to go.
        assert!(!View::key(
            &mut v,
            &mut ws,
            &Key::Character("x".into()),
            Some("x"),
            ModifiersState::empty(),
        ));
        assert!(!v.surface.take_takeover_request());

        // Tab reaches the control, Enter presses it.
        assert!(View::key(
            &mut v,
            &mut ws,
            &Key::Named(NamedKey::Tab),
            None,
            ModifiersState::empty(),
        ));
        assert!(v.surface.watch_focused());
        assert!(View::key(
            &mut v,
            &mut ws,
            &Key::Named(NamedKey::Enter),
            None,
            ModifiersState::empty(),
        ));
        assert!(
            v.surface.take_takeover_request(),
            "the host drains the ask; the surface claims nothing"
        );

        // Escape gives the keyboard back to the transcript.
        assert!(View::key(
            &mut v,
            &mut ws,
            &Key::Named(NamedKey::Escape),
            None,
            ModifiersState::empty(),
        ));
        assert!(!v.surface.watch_focused());

        // And the composer's reveal chord does nothing: there is no composer
        // on a session this window cannot type into.
        assert!(!View::key(
            &mut v,
            &mut ws,
            &Key::Character("u".into()),
            Some("U"),
            koru_keys::PRIMARY_SHIFT,
        ));
        assert!(!v.surface.composer_visible);
    }

    /// The viewport reaches the surface's bounds — what every grid measurement
    /// is made from.
    #[test]
    fn the_viewport_reaches_the_surface_bounds() {
        let mut v = view();
        let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
            .expect("create");
        View::set_viewport(&mut v, 640.0, 480.0);
        assert_eq!((v.surface.bounds.w, v.surface.bounds.h), (640.0, 480.0));
        // And the document argument is ignored, the AI-chat precedent: a
        // session has no document, so a key changes nothing in the workspace.
        let _ = View::key(
            &mut v,
            &mut ws,
            &Key::Character("x".into()),
            Some("x"),
            ModifiersState::empty(),
        );
    }

    #[test]
    fn navigation_and_function_keys_reach_the_running_terminal() {
        let mut v = view();
        v.surface.status = PaneStatus::Running;
        let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
            .expect("create");
        assert!(
            View::key(
                &mut v,
                &mut ws,
                &Key::Named(NamedKey::End),
                None,
                ModifiersState::CONTROL,
            ),
            "Ctrl+End reaches the terminal (e.g. Claude Code's Jump to bottom)"
        );
        for (named, expected) in [
            (NamedKey::Home, TerminalKey::Home),
            (NamedKey::End, TerminalKey::End),
            (NamedKey::PageUp, TerminalKey::PageUp),
            (NamedKey::PageDown, TerminalKey::PageDown),
            (NamedKey::Insert, TerminalKey::Insert),
            (NamedKey::Delete, TerminalKey::Delete),
            (
                NamedKey::Space,
                TerminalKey::Character {
                    text: " ".to_owned(),
                },
            ),
            (NamedKey::F1, TerminalKey::Function { number: 1 }),
            (NamedKey::F12, TerminalKey::Function { number: 12 }),
            (NamedKey::F24, TerminalKey::Function { number: 24 }),
        ] {
            assert_eq!(
                SessionView::terminal_key(&Key::Named(named), None),
                Some(expected)
            );
        }
    }

    #[test]
    fn ctrl_c_sends_interrupt_after_focus_click_in_running_terminal() {
        use koru_session_backend::BackendCommand;
        use koru_session_protocol::{
            AttentionState, CellWidth, ColumnIndex, CursorShape, CursorState, RawCommand,
            RenderSnapshot, RenderUpdate, RowIndex, RowRange, SessionId, StreamSequence,
            TerminalCell, TerminalGeneration, TerminalModes, TerminalRow, ViewportGeneration,
        };
        use koru_session_view::TerminalIntent;

        let (sender, commands) = koru_session_backend::channel();
        let mut v = SessionView::new(&SessionSender(sender), None);
        v.surface.status = PaneStatus::Running;
        v.surface.bounds = Rect::new(0.0, 0.0, 640.0, 320.0);
        v.surface.view.prepare_style(&mut v.engine, 1.0);
        let row = TerminalRow {
            index: RowIndex(0),
            wrapped_to_next: false,
            hyperlinks: Vec::new(),
            cells: "D:\\build>tube.bat run"
                .chars()
                .enumerate()
                .map(|(col, ch)| TerminalCell {
                    column: ColumnIndex(col as u16),
                    text: ch.to_string(),
                    width: CellWidth::One,
                    style: Default::default(),
                })
                .collect(),
        };
        v.surface
            .view
            .apply(RenderUpdate::Snapshot {
                snapshot: RenderSnapshot {
                    session_id: SessionId::mint(),
                    terminal_generation: TerminalGeneration::new(1).unwrap(),
                    viewport_generation: ViewportGeneration::new(1).unwrap(),
                    sequence: StreamSequence::new(1).unwrap(),
                    size: GridSize::new(80, 24).unwrap(),
                    viewport: RowRange {
                        first: RowIndex(0),
                        count: 1,
                    },
                    rows: vec![row],
                    cursor: CursorState {
                        row: RowIndex(0),
                        column: ColumnIndex(0),
                        shape: CursorShape::Block,
                        blinking: false,
                    },
                    modes: TerminalModes::default(),
                    attention: AttentionState::default(),
                },
            })
            .expect("apply snapshot");

        let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
            .expect("create");
        // Single-click directly on a character in the terminal to focus it.
        View::mouse_down(&mut v, &mut ws, 40.0, 12.0, false);
        View::mouse_up(&mut v, &mut ws);

        // Ctrl+C must interrupt the foreground process rather than copying 1 cell.
        assert!(View::key(
            &mut v,
            &mut ws,
            &Key::Character("c".into()),
            Some("\u{3}"),
            koru_keys::PRIMARY,
        ));
        assert!(matches!(
            commands.try_recv(),
            Ok(BackendCommand::Intent(TerminalIntent::Raw(
                RawCommand::Interrupt
            )))
        ));
    }

    #[test]
    fn shift_enter_and_alt_enter_insert_newline_in_terminal_and_composer() {
        use koru_session_backend::BackendCommand;
        use koru_session_protocol::RawCommand;
        use koru_session_view::TerminalIntent;

        let (sender, commands) = koru_session_backend::channel();
        let mut v = SessionView::new(&SessionSender(sender), None);
        v.surface.status = PaneStatus::Running;
        v.surface.bounds = Rect::new(0.0, 0.0, 640.0, 320.0);
        let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
            .expect("create");

        // In the running terminal, Shift+Enter and Alt+Enter both reach the
        // runtime as Enter with their modifiers intact so encode_key turns
        // them into ESC+CR without submitting.
        assert!(View::key(
            &mut v,
            &mut ws,
            &Key::Named(NamedKey::Enter),
            Some("\r"),
            ModifiersState::SHIFT,
        ));
        match commands.try_recv() {
            Ok(BackendCommand::Intent(TerminalIntent::Raw(RawCommand::SendKey { key }))) => {
                assert_eq!(key.key, TerminalKey::Enter);
                assert!(key.modifiers.shift);
                assert!(!key.modifiers.alt);
            }
            other => panic!("expected Shift+Enter SendKey, got {other:?}"),
        }

        assert!(View::key(
            &mut v,
            &mut ws,
            &Key::Named(NamedKey::Enter),
            Some("\r"),
            ModifiersState::ALT,
        ));
        match commands.try_recv() {
            Ok(BackendCommand::Intent(TerminalIntent::Raw(RawCommand::SendKey { key }))) => {
                assert_eq!(key.key, TerminalKey::Enter);
                assert!(key.modifiers.alt);
                assert!(!key.modifiers.shift);
            }
            other => panic!("expected Alt+Enter SendKey, got {other:?}"),
        }

        // In the pending-input composer, both Shift+Enter and Alt+Enter append
        // a newline to the draft without submitting.
        v.surface.composer_visible = true;
        v.surface.focus = SurfaceFocus::Composer;
        v.surface.pending.set_focused(true);
        v.surface.pending.insert_text("line1");
        assert!(View::key(
            &mut v,
            &mut ws,
            &Key::Named(NamedKey::Enter),
            Some("\r"),
            ModifiersState::SHIFT,
        ));
        v.surface.pending.insert_text("line2");
        assert!(View::key(
            &mut v,
            &mut ws,
            &Key::Named(NamedKey::Enter),
            Some("\r"),
            ModifiersState::ALT,
        ));
        v.surface.pending.insert_text("line3");
        assert_eq!(v.surface.pending.model().draft(), "line1\nline2\nline3");
        assert!(
            commands.try_recv().is_err(),
            "modified Enter must not submit the composer draft"
        );
    }

    #[test]
    fn session_tab_status_mark_shows_done_and_returns_to_provider_logo_on_clear() {
        use crate::code::worktree_view::WorktreeSessionState;
        use koru_shell_chrome::status_mark::StatusMark;

        let (sender, _commands) = koru_session_backend::channel();
        let mut v = SessionView::new(&SessionSender(sender), None);
        assert_eq!(v.status_mark(), None, "idle wears default provider logo");

        assert!(v.set_session_state(WorktreeSessionState::Working));
        assert!(matches!(v.status_mark(), Some(StatusMark::Spinner { .. })));
        assert!(v.status_animating(false));
        assert!(!v.status_animating(true));

        assert!(v.set_session_state(WorktreeSessionState::Done));
        assert!(matches!(v.status_mark(), Some(StatusMark::Done(_))));
        assert!(!v.status_animating(false));

        assert!(v.clear_done_state());
        assert_eq!(
            v.status_mark(),
            None,
            "clicking/attaching restores the default provider logo"
        );
        assert!(!v.clear_done_state());
    }

    #[test]
    fn hovering_and_clicking_terminal_links_shows_pointer_tooltip_and_opens_targets() {
        use koru_session_protocol::{
            AttentionState, CellWidth, ColumnIndex, CursorShape, CursorState, RenderSnapshot,
            RenderUpdate, RowIndex, RowRange, SessionId, StreamSequence, TerminalCell,
            TerminalGeneration, TerminalModes, TerminalRow, ViewportGeneration,
        };

        let doc_id = koru_core::DocumentId::new();
        let web_url = "https://github.com/koruworks/mono/actions/runs/50962780850";
        let koru_url = koru_link::document_link(doc_id.as_uuid(), None);
        let line0 = format!("Watching CI run {web_url} on main.");
        let line1 = format!("Note: {koru_url}");

        let make_row = |idx: u64, text: &str| TerminalRow {
            index: RowIndex(idx),
            wrapped_to_next: false,
            hyperlinks: Vec::new(),
            cells: text
                .chars()
                .enumerate()
                .map(|(col, ch)| TerminalCell {
                    column: ColumnIndex(col as u16),
                    text: ch.to_string(),
                    width: CellWidth::One,
                    style: Default::default(),
                })
                .collect(),
        };

        let (sender, _commands) = koru_session_backend::channel();
        let mut v = SessionView::new(&SessionSender(sender), None);
        v.surface.status = PaneStatus::Running;
        v.activated();
        View::set_viewport(&mut v, 900.0, 320.0);
        v.surface.view.prepare_style(&mut v.engine, 1.0);
        let (cell_w, cell_h) = v.surface.view.cell_size().expect("measured cell");
        v.surface
            .view
            .apply(RenderUpdate::Snapshot {
                snapshot: RenderSnapshot {
                    session_id: SessionId::mint(),
                    terminal_generation: TerminalGeneration::new(1).unwrap(),
                    viewport_generation: ViewportGeneration::new(1).unwrap(),
                    sequence: StreamSequence::new(1).unwrap(),
                    size: GridSize::new(100, 10).unwrap(),
                    viewport: RowRange {
                        first: RowIndex(0),
                        count: 2,
                    },
                    rows: vec![make_row(0, &line0), make_row(1, &line1)],
                    cursor: CursorState {
                        row: RowIndex(1),
                        column: ColumnIndex(0),
                        shape: CursorShape::Block,
                        blinking: false,
                    },
                    modes: TerminalModes::default(),
                    attention: AttentionState::default(),
                },
            })
            .expect("apply snapshot");

        let cell_center = |row: u64, col: u16| {
            (
                koru_session_view::CONTENT_INSET_X + (f32::from(col) + 0.5) * cell_w,
                (row as f32 + 0.5) * cell_h,
            )
        };

        let mut ws = koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t")
            .expect("create");

        // Hover plain text -> default cursor, no tooltip.
        let (px, py) = cell_center(0, 2);
        View::mouse_move(&mut v, px, py);
        assert_eq!(View::cursor_icon(&v), CursorIcon::Default);
        assert!(!v.surface.tooltip.is_present());

        // Hover web URL -> pointer cursor and armed tooltip carrying the URL.
        let (ux, uy) = cell_center(0, 24);
        assert!(View::mouse_move(&mut v, ux, uy));
        assert_eq!(View::cursor_icon(&v), CursorIcon::Pointer);
        assert!(v.surface.tooltip.is_present());
        assert_eq!(v.surface.tooltip.label(), Some(web_url));
        assert!(View::maintenance_deadline(&v).is_some());

        // Plain click opens the web URL through the guarded browser opener.
        koru_editor::browser::clear_last_launch();
        View::mouse_down(&mut v, &mut ws, ux, uy, false);
        assert!(!v.surface.tooltip.is_present(), "press dismisses tooltip");
        assert!(View::mouse_up(&mut v, &mut ws));
        assert_eq!(
            koru_editor::browser::last_launch(),
            Some((web_url.to_owned(), true))
        );

        // Dragging across the URL selects text instead of launching the browser.
        koru_editor::browser::clear_last_launch();
        let (dx, dy) = cell_center(0, 32);
        View::mouse_down(&mut v, &mut ws, ux, uy, false);
        View::mouse_move(&mut v, dx, dy);
        View::mouse_up(&mut v, &mut ws);
        assert_eq!(koru_editor::browser::last_launch(), None);
        assert!(v.surface.view.selected_text().is_some());

        // Clicking a `koru://doc/...` link queues an in-app navigation reference
        // rather than launching the OS browser.
        koru_editor::browser::clear_last_launch();
        let (kx, ky) = cell_center(1, 10);
        View::mouse_move(&mut v, kx, ky);
        assert_eq!(View::cursor_icon(&v), CursorIcon::Pointer);
        View::mouse_down(&mut v, &mut ws, kx, ky, false);
        assert!(View::mouse_up(&mut v, &mut ws));
        assert_eq!(koru_editor::browser::last_launch(), None);
        assert_eq!(
            v.take_open_reference(),
            Some(koru_editor::view_state::Reference::Document(
                koru_editor::trigger::DocumentTarget {
                    document: doc_id,
                    node: None,
                }
            ))
        );

        // Deactivating clears hover and leaves no tooltip maintenance wake.
        v.deactivated();
        assert_eq!(View::cursor_icon(&v), CursorIcon::Default);
        assert_eq!(View::maintenance_deadline(&v), None);
    }
}

/// A label, vertically centred and inset by the pane's own content inset — the
/// same placement Koru Terminal's shell adapter gives the status placeholder
/// and the notice.
fn draw_label(
    scene: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    text: &str,
    rect: Rect,
    style: theme::TextStyle,
    colour: vello::peniko::Color,
) {
    let layout = engine.simple_layout(text, style);
    koru_draw::scene::draw_layout_first_line(
        scene,
        root,
        &layout,
        rect.x + koru_session_view::CONTENT_INSET_X,
        rect.y + (rect.h - layout.height()) * 0.5,
        Some(colour),
    );
}
