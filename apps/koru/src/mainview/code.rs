// SPDX-License-Identifier: MPL-2.0

//! MainView integration for **Koru Projects** (TECHNICAL.final §§5–9).
//!
//! Connects `MainView::code` (`crate::code::CodeState`) to:
//! - the session backend (`BackendEvent::Code`, setup terminal exit watching,
//!   *Open terminal* in a worktree);
//! - the Koru AI gateway (off-thread 5-step *Start agent* and manual *Send task*);
//! - ordinary `TabView::AiChat` tabs (worktree header + *Send task* banner);
//! - `ExploreView` (Code projection sync and context menus);
//! - the Code modals (Project Git Settings, Remove confirmation).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use koru_ai_ui::ChatId;
use koru_git::{normalize_path_for_compare, platform_case_insensitive};
use koru_session_backend::CodeResponse;
use koru_session_profiles::built_in_profiles;
use koru_session_protocol::{
    ProcessState, ProfileKind, ProjectId, SessionFailure, SessionOrigin, SessionSummary,
    WorktreeListOutcome, WorktreeSummary, WorktreeTaskState,
};
use vello::Scene;
use vello::kurbo::Affine;
use winit::keyboard::{Key, ModifiersState};

use super::context_menu::{self, ContextMenu, MenuSubject};
use super::tab::{Tab, TabPlace, TabView};
use super::{MainView, ProjectFolderAsk};
use crate::code::agent_option::AgentOption;
use crate::code::files_pane::FilesPaneAction;
use crate::code::header::HeaderAction;
use crate::code::home::{CodeHomeAction, NewSessionContext, NewWorktreeContext, StartSurface};
use crate::code::projection::ChatActivity;
use crate::code::remove::RemoveDialogAction;
use crate::code::sessions::{
    KoruChatCandidate, WorktreeSessionItem, WorktreeSessionTarget, filter_running_in_koru,
    same_worktree_path,
};
use crate::code::start_agent::{AgentStartChoices, StartAgentOutcome};
use crate::code::worktree_view::{
    RunningSessionRow, WorktreeOverviewAction, WorktreeOverviewData, WorktreeSessionState,
    provider_for_session_summary, session_state_of,
};
use crate::code::{CodeEventAction, PendingWorktreeLaunch};
use crate::panes::explore::NavigatorMode;

impl MainView {
    /// Whether any Koru Projects modal dialog is currently open.
    pub(super) fn code_modal_open(&self) -> bool {
        self.code.remove_dialog.is_some()
    }

    /// Update Code navigator visibility and trigger a refresh when opening Code (§5).
    pub(super) fn sync_code_visibility(&mut self) {
        if !koru_features::code() {
            self.code.refresh.set_visible(false);
            return;
        }
        let visible = self.explore.navigator_mode() == NavigatorMode::Code;
        let was_visible = self.code.refresh.is_visible();
        self.code.refresh.set_visible(visible);
        if visible && !was_visible {
            self.trigger_code_refresh();
        }
    }

    /// Trigger a single-flight Code refresh across visible projects (§5).
    pub(super) fn trigger_code_refresh(&mut self) {
        if !koru_features::code() || self.explore.navigator_mode() != NavigatorMode::Code {
            return;
        }
        self.code.refresh.set_visible(true);
        let project_ids = self.explore.visible_code_project_ids();
        if let Some(sender) = self.session_verbs() {
            self.code.trigger_refresh(&sender, &project_ids);
        }
    }

    /// Handle a `BackendEvent::Code` response delivered on the wake path.
    pub(super) fn handle_code_backend_event(
        &mut self,
        request_id: u64,
        result: Result<CodeResponse, SessionFailure>,
    ) -> bool {
        let known_projects = self.explore.visible_code_project_ids();
        let sender = self.session_verbs();
        let action =
            self.code
                .handle_code_event(request_id, result, sender.as_ref(), &known_projects);
        match action {
            CodeEventAction::None => false,
            CodeEventAction::Redraw => {
                self.sync_code_surfaces();
                true
            }
            CodeEventAction::NeedsRefresh => {
                self.sync_code_surfaces();
                self.trigger_code_refresh();
                true
            }
            CodeEventAction::CreatedWithSetup { setup_session_id } => {
                // Q1 (2026-11-30): open the Setup terminal; no chat exists yet.
                self.close_code_home_tab_if_not_last();
                self.open_session_tab_for_existing(setup_session_id);
                self.sync_code_surfaces();
                self.trigger_code_refresh();
                true
            }
            CodeEventAction::CreatedReadyToStart {
                project_id,
                worktree,
                launch,
            } => {
                self.close_code_home_tab_if_not_last();
                self.sync_code_surfaces();
                self.trigger_code_refresh();
                if let Some(launch) = launch {
                    if let Some(ref agent) = launch.agent {
                        self.code
                            .project_agents
                            .insert(project_id, agent.id.clone());
                    }
                    match launch.start_in {
                        StartSurface::Chat => {
                            if worktree
                                .koru
                                .as_ref()
                                .and_then(|k| k.chat.as_ref())
                                .is_some()
                            {
                                self.start_worktree_agent_with(project_id, worktree, launch.agent);
                            } else {
                                self.open_seeded_worktree_chat(
                                    project_id,
                                    &worktree.path,
                                    &worktree.name,
                                    launch.agent,
                                );
                            }
                        }
                        StartSurface::Terminal => {
                            let agent_id = launch.agent.as_ref().map(|a| a.id.as_str());
                            self.open_agent_terminal_in_worktree(
                                project_id,
                                &worktree.path,
                                agent_id,
                            );
                        }
                    }
                } else if worktree
                    .koru
                    .as_ref()
                    .and_then(|k| k.chat.as_ref())
                    .is_some()
                {
                    self.start_worktree_agent(project_id, worktree);
                }
                true
            }
            CodeEventAction::CreateFailed { message } => {
                self.deliver_code_home_error(message);
                self.sync_code_surfaces();
                true
            }
            CodeEventAction::CreateProgress { progress } => {
                let mut changed = false;
                for (_, group) in self.panes.iter_groups_mut() {
                    for tab in group.tabs_mut().iter_mut() {
                        if let TabView::CodeHome(home) = &mut tab.view {
                            changed |= home.set_create_progress(progress.clone());
                        }
                    }
                }
                changed
            }
        }
    }

    /// Observe session catalog updates for Setup terminal completion (C7, §7)
    /// and worktree refresh triggers (terminal closed / agent turn ended, §5).
    pub(super) fn on_code_sessions_updated(&mut self, sessions: &[SessionSummary]) {
        let mut to_auto_start = Vec::new();
        let mut setup_failed_any = false;

        for session in sessions {
            if let Some(pending) = self.code.pending_setups.get_mut(&session.id) {
                if let ProcessState::Exited { code } = session.process {
                    if code == Some(0) {
                        to_auto_start.push(session.id);
                    } else if pending.failed_exit_code.is_none() {
                        let exit = code.unwrap_or(-1);
                        pending.failed_exit_code = Some(exit);
                        let norm = normalize_path_for_compare(
                            &pending.worktree.path,
                            platform_case_insensitive(),
                        );
                        let msg = koru_i18n::code::t(
                            crate::format::lang(),
                            koru_i18n::code::Key::SetupFailed,
                        );
                        self.code
                            .row_errors
                            .insert(norm, format!("{msg} (exit {exit})"));
                        setup_failed_any = true;
                    }
                }
            }
        }

        for id in to_auto_start {
            if let Some(pending) = self.code.pending_setups.remove(&id) {
                let norm =
                    normalize_path_for_compare(&pending.worktree.path, platform_case_insensitive());
                self.code.row_errors.remove(&norm);
                match pending.launch {
                    Some(launch) if launch.start_in == StartSurface::Terminal => {
                        let agent_id = launch.agent.as_ref().map(|a| a.id.as_str());
                        self.open_agent_terminal_in_worktree(
                            pending.project_id,
                            &pending.worktree.path,
                            agent_id,
                        );
                    }
                    Some(launch) => {
                        self.start_worktree_agent_with(
                            pending.project_id,
                            pending.worktree,
                            launch.agent,
                        );
                    }
                    None => {
                        self.start_worktree_agent(pending.project_id, pending.worktree);
                    }
                }
            }
        }

        if setup_failed_any {
            self.sync_code_surfaces();
        }

        // Refresh Code status if a worktree session exited or a chat session completed a turn.
        let any_exited_or_completed = sessions.iter().any(|s| {
            matches!(s.process, ProcessState::Exited { .. })
                || matches!(
                    (&s.origin, s.managed),
                    (
                        SessionOrigin::Chat { .. },
                        Some(koru_session_protocol::ManagedState::Completed)
                    )
                )
        });
        if any_exited_or_completed && self.explore.navigator_mode() == NavigatorMode::Code {
            self.trigger_code_refresh();
        }
    }

    /// Periodic maintenance called from `MainView::maintain`.
    pub(super) fn maintain_code(&mut self, now: Instant) -> bool {
        if !koru_features::code() {
            self.code.refresh.set_visible(false);
            return false;
        }
        let mut changed = false;
        self.sync_code_visibility();
        self.code.refresh.mark_slow(now);

        // 1. Poll off-thread *Start agent* completion.
        if let Some(finished) = self.code.poll_start_agent() {
            let norm =
                normalize_path_for_compare(&finished.worktree_path, platform_case_insensitive());
            match finished.outcome {
                StartAgentOutcome::Ready { chat_id, .. } => {
                    self.code.row_errors.remove(&norm);
                    self.code.pending_manual_tasks.remove(&chat_id);
                    if let Some(id) = ChatId::parse(&chat_id) {
                        self.open_ai_chat_tab_for(id);
                    }
                    self.explore.chats_mut().refresh();
                    self.trigger_code_refresh();
                }
                StartAgentOutcome::NeedsManualSend { chat_id, task } => {
                    self.code.row_errors.remove(&norm);
                    self.code.pending_manual_tasks.insert(
                        chat_id.clone(),
                        (finished.project_id, finished.worktree_path.clone(), task),
                    );
                    if let Some(id) = ChatId::parse(&chat_id) {
                        self.open_ai_chat_tab_for(id);
                    }
                    self.explore.chats_mut().refresh();
                }
                StartAgentOutcome::WrongProfile { required_profile } => {
                    self.code.row_errors.insert(
                        norm,
                        format!("Switch to profile {required_profile} to start"),
                    );
                }
                StartAgentOutcome::FolderMismatch { .. } => {
                    self.code.row_errors.insert(
                        norm,
                        koru_i18n::code::t(
                            crate::format::lang(),
                            koru_i18n::code::Key::ChatRunsInAnotherFolder,
                        )
                        .to_owned(),
                    );
                }
                StartAgentOutcome::TaskUnreadable { message } => {
                    self.code.row_errors.insert(norm, message);
                }
                StartAgentOutcome::Failed { message } => {
                    self.code.row_errors.insert(norm, message);
                    self.trigger_code_refresh();
                }
            }
            changed = true;
        }

        // 2. Poll manual *Send task* completion.
        if let Some(finished) = self.code.poll_manual_send() {
            let norm =
                normalize_path_for_compare(&finished.worktree_path, platform_case_insensitive());
            match finished.result {
                Ok(()) => {
                    self.code.pending_manual_tasks.remove(&finished.chat_id);
                    self.code.row_errors.remove(&norm);
                    self.trigger_code_refresh();
                }
                Err(err) => {
                    self.code.row_errors.insert(norm, err);
                }
            }
            changed = true;
        }

        // 2c. Poll off-thread worktree session discovery (feeds Worktree Overview tabs
        // and any cached ended counts in the Code sidebar).
        if let Some(finished) = self.code.poll_session_discovery() {
            self.code
                .cache_worktree_sessions(&finished.worktree_path, &finished.items);
            let _ = &finished.stats;
            self.sync_code_surfaces();
            changed = true;
        }

        // 2b. The page of a project whose folder was just opened.
        if self.show_opened_project() {
            changed = true;
        }

        // 3. Drain actions from CodeHome, Session Headers, and Files panes.
        if self.drain_code_surface_actions() {
            changed = true;
        }

        // 3b. Ask how far a creation in flight has got.
        if self
            .code
            .create_poll_deadline()
            .is_some_and(|due| now >= due)
            && let Some(sender) = self.session_verbs()
        {
            self.code.poll_create_progress(&sender, now);
        }

        // 4. Periodic 60 s refresh while Code view is visible (§5).
        if let Some(deadline) = self.code.refresh.next_deadline()
            && now >= deadline
        {
            self.trigger_code_refresh();
        }

        // 5. Sync Code state to ExploreView, AiChatView, SessionView, and CodeHomeView.
        if self.sync_code_surfaces() {
            changed = true;
        }

        changed
    }

    /// Ask the shell for a folder to open as a project — the single action
    /// behind *Open a folder*, the `Projects` heading's `+`, and the empty
    /// `No projects yet` card.
    pub(super) fn request_open_project_folder(&mut self) -> bool {
        if !koru_features::code() {
            return false;
        }
        self.project_folder_ask = Some(ProjectFolderAsk::OpenProject);
        self.ask_pane(koru_workspace_host::PaneRequest::ChooseProjectFolder {
            title: koru_i18n::code::t(crate::format::lang(), koru_i18n::code::Key::OpenFolder)
                .to_owned(),
            start: None,
        });
        true
    }

    /// Open or focus the singleton **Open project** (`CodeHomeView`) tab.
    pub(super) fn open_code_home_tab(&mut self, reset: bool) -> bool {
        if !koru_features::code() {
            return false;
        }
        self.ensure_provider_readiness();
        let existing = self
            .tabs()
            .iter()
            .position(|t| matches!(t.view, TabView::CodeHome(_)) && t.draft.is_none());
        if let Some(i) = existing {
            let _ = self.select(i);
            if reset {
                let tab = self.tabs_mut().active_mut();
                if let TabView::CodeHome(home) = &mut tab.view {
                    home.reset_to_start();
                    tab.label = home.tab_title();
                }
                self.mark_tab_widths_stale();
            }
            return true;
        }
        let agents = self.available_code_agents();
        let wake = self.agent.wake_proxy();
        self.record_jump();
        let mut tab = Tab::code_home(agents);
        if let TabView::CodeHome(home) = &mut tab.view {
            home.set_wake(wake);
        }
        self.tabs_mut().push(tab);
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        true
    }

    /// Open or focus the simplified **New worktree** page for `project_id`.
    pub(super) fn open_new_worktree_tab(&mut self, project_id: ProjectId) -> bool {
        if !koru_features::code() {
            return false;
        }
        self.ensure_provider_readiness();
        let project_name = self
            .explore
            .agent_project_name(project_id)
            .unwrap_or("Project")
            .to_owned();
        let Some(root_str) = self
            .explore
            .agent_project_root(project_id)
            .map(str::to_owned)
        else {
            return false;
        };
        let project_root = PathBuf::from(&root_str);
        let base = match self.code.worktrees.get(&project_id) {
            Some(WorktreeListOutcome::Worktrees {
                branches,
                default_base,
                ..
            }) => default_base
                .clone()
                .or_else(|| branches.first().cloned())
                .unwrap_or_else(|| "HEAD".to_owned()),
            _ => "HEAD".to_owned(),
        };
        let parent_folder = project_root.join(".wt");
        let ctx = NewWorktreeContext {
            project_id,
            project_name,
            project_root,
            base,
            parent_folder,
            custom_folder: false,
        };
        let default_agent = self.code.project_agents.get(&project_id).cloned();

        let existing = self
            .tabs()
            .iter()
            .position(|t| matches!(t.view, TabView::CodeHome(_)) && t.draft.is_none());
        let agents = self.available_code_agents();
        let wake = self.agent.wake_proxy();
        if let Some(i) = existing {
            let _ = self.select(i);
            let tab = self.tabs_mut().active_mut();
            if let TabView::CodeHome(home) = &mut tab.view {
                home.set_wake(wake);
                home.set_agents(agents);
                home.enter_new_worktree(ctx, default_agent.as_deref());
                tab.label = home.tab_title();
            }
            self.mark_tab_widths_stale();
            self.size_visible_groups();
            self.ensure_tab_visible(self.tabs().active());
            return true;
        }
        self.record_jump();
        let mut tab = Tab::code_home(agents);
        if let TabView::CodeHome(home) = &mut tab.view {
            home.set_wake(wake);
            home.enter_new_worktree(ctx, default_agent.as_deref());
            tab.label = home.tab_title();
        }
        self.tabs_mut().push(tab);
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        true
    }

    /// Open (or focus) the **New session** form (`Runs on`, `Agent`,
    /// `Chat | Terminal`, `Start session`) for an existing worktree.
    pub(super) fn open_code_home_for_new_session(
        &mut self,
        project_id: ProjectId,
        worktree_path: &str,
        worktree_name: &str,
        agent_override: Option<&str>,
    ) -> bool {
        if !koru_features::code() {
            return false;
        }
        self.ensure_provider_readiness();
        let project_name = self
            .explore
            .agent_project_name(project_id)
            .unwrap_or("Project")
            .to_owned();
        let ctx = NewSessionContext {
            project_id,
            project_name,
            worktree_path: PathBuf::from(worktree_path),
            worktree_name: worktree_name.to_owned(),
        };
        let default_agent = agent_override
            .map(str::to_owned)
            .or_else(|| self.code.project_agents.get(&project_id).cloned());

        let existing = self
            .tabs()
            .iter()
            .position(|t| matches!(t.view, TabView::CodeHome(_)) && t.draft.is_none());
        let agents = self.available_code_agents();
        let wake = self.agent.wake_proxy();
        if let Some(i) = existing {
            let _ = self.select(i);
            let tab = self.tabs_mut().active_mut();
            if let TabView::CodeHome(home) = &mut tab.view {
                home.set_wake(wake);
                home.set_agents(agents);
                home.enter_new_session(ctx, default_agent.as_deref());
                tab.label = home.tab_title();
            }
            self.mark_tab_widths_stale();
            self.size_visible_groups();
            self.ensure_tab_visible(self.tabs().active());
            return true;
        }
        self.record_jump();
        let mut tab = Tab::code_home(agents);
        if let TabView::CodeHome(home) = &mut tab.view {
            home.set_wake(wake);
            home.enter_new_session(ctx, default_agent.as_deref());
            tab.label = home.tab_title();
        }
        self.tabs_mut().push(tab);
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        true
    }

    /// Open or focus a read-only [`TabView::CodeFile`] tab for `path`.
    pub(super) fn open_code_file_tab(&mut self, path: PathBuf) -> bool {
        if !koru_features::code() {
            return false;
        }
        let ci = platform_case_insensitive();
        let target = path.to_string_lossy().into_owned();
        let existing = self.tabs().iter().position(|t| {
            if let TabView::CodeFile(view) = &t.view {
                koru_git::paths_equal(&view.path().to_string_lossy(), &target, ci)
            } else {
                false
            }
        });
        if let Some(i) = existing {
            let _ = self.select(i);
            return true;
        }
        let wake = self.agent.wake_proxy();
        self.record_jump();
        self.tabs_mut().push(Tab::code_file(path, wake));
        self.slides_mut().clear();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
        true
    }

    /// The folder chosen for a new worktree, to the form that asked.
    pub(super) fn deliver_worktree_folder(&mut self, chosen: PathBuf) -> bool {
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::CodeHome(home) = &mut tab.view {
                    home.set_worktree_folder(chosen);
                    return true;
                }
            }
        }
        false
    }

    /// **Open `folder` as a project**: what *Open a folder* ends in. A folder
    /// that is already a project here is that project; any other becomes
    /// one, named after the folder. There is no form in between: its page
    /// opens as soon as Git has said what the folder holds
    /// ([`Self::show_opened_project`]).
    pub(super) fn open_project_folder(&mut self, folder: PathBuf) -> bool {
        let root = folder.to_string_lossy().into_owned();
        let ci = platform_case_insensitive();
        let known = self
            .explore
            .visible_code_project_ids()
            .into_iter()
            .find(|id| {
                self.explore
                    .agent_project_root(*id)
                    .is_some_and(|have| koru_git::paths_equal(have, &root, ci))
            });
        let project = match known {
            Some(id) => id,
            None => {
                let Some(sender) = self.session_verbs() else {
                    if !self.panes.iter_groups().any(|(_, group)| {
                        group
                            .tabs()
                            .iter()
                            .any(|tab| matches!(tab.view, TabView::CodeHome(_)))
                    }) {
                        self.open_code_home_tab(true);
                    }
                    self.deliver_code_home_error(
                        koru_i18n::code::t(
                            crate::format::lang(),
                            koru_i18n::code::Key::SessionsUnavailable,
                        )
                        .to_owned(),
                    );
                    return true;
                };
                let id = ProjectId::mint();
                let name: String = folder
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(&root)
                    .chars()
                    .take(koru_session_protocol::MAX_PROJECT_NAME_CHARS)
                    .collect();
                sender.create_project(id, name, self.explore.agent_creation_scope());
                sender.set_project_root(id, Some(root));
                id
            }
        };
        self.close_code_home_tab_if_not_last();
        if self.explore.navigator_mode() != NavigatorMode::Code {
            self.show_navigator(NavigatorMode::Code);
        }
        self.code.opening_project = Some(project);
        self.code.opening_from_link = false;
        self.explore.reveal_code_item(project, None, None);
        if known.is_some() {
            self.refresh_opened_project(project);
        }
        true
    }

    pub(super) fn refresh_opened_project(&mut self, project: ProjectId) -> bool {
        self.code.refresh.set_visible(true);
        self.code.refresh.schedule(project, true, Instant::now());
        let sender = self.session_verbs();
        self.code.refresh.dispatch(sender.as_ref());
        self.sync_code_surfaces();
        true
    }

    /// **Open the project a link in a page names** (ADR-000-objectlinks):
    /// the navigator turns to Projects, which is where the project is, and
    /// its page is shown once Git has said what its folder holds — at once
    /// when it already has. The pattern of [`Self::open_project_folder`]
    /// without its two side effects: nothing Git said is thrown away, and
    /// **no agent is started**, whatever task the worktree has waiting.
    ///
    /// A project with no folder has no page to show; the navigator showing
    /// it is the whole of opening it.
    pub(super) fn open_project_link(&mut self, project: ProjectId) -> bool {
        if !koru_features::code() {
            return false;
        }
        if self.explore.navigator_mode() != NavigatorMode::Code {
            self.show_navigator(NavigatorMode::Code);
        }
        if self.explore.agent_project_root(project).is_none() {
            return true;
        }
        self.code.opening_project = Some(project);
        self.code.opening_from_link = true;
        self.explore.reveal_code_item(project, None, None);
        self.refresh_opened_project(project);
        let _ = self.show_opened_project();
        true
    }

    /// Show the project that was just opened, once it is known here and Git
    /// has answered for its folder: the page of the worktree at its root,
    /// or, for a folder Git does not manage, the *New session* form on it.
    fn show_opened_project(&mut self) -> bool {
        let Some(project) = self.code.opening_project else {
            return false;
        };
        if !self.code.refresh.is_visible() {
            return false;
        }
        let Some(root) = self.explore.agent_project_root(project).map(str::to_owned) else {
            // Not in the catalog yet: the session service has not answered.
            return false;
        };
        // Cached rows are usable while refreshing. Don't auto-start a task
        // based on stale folder metadata, or retry a failed read every frame.
        if self.code.refresh.discovery.contains_key(&project)
            && (!self.code.opening_from_link || !self.code.worktrees.contains_key(&project))
        {
            return false;
        }
        let home = match self.code.worktrees.get(&project) {
            None => {
                // Known, and not asked about: a refresh that left before the
                // project existed did not include it.
                self.refresh_opened_project(project);
                return false;
            }
            Some(WorktreeListOutcome::Worktrees { worktrees, .. }) => worktrees
                .iter()
                .find(|worktree| worktree.home)
                .or_else(|| worktrees.first())
                .map(|worktree| worktree.path.clone()),
            Some(_) => None,
        };
        self.code.opening_project = None;
        let from_link = std::mem::take(&mut self.code.opening_from_link);
        match home {
            // A link shows the page and starts nothing; the *Open project*
            // invitation did not lead here, and stays.
            Some(path) if from_link => self.show_worktree_overview(project, path),
            Some(path) => {
                let opened = self.open_worktree_row(project, path);
                if opened {
                    self.close_open_project_tab();
                }
                opened
            }
            None => {
                let name = self
                    .explore
                    .agent_project_name(project)
                    .unwrap_or(&root)
                    .to_owned();
                self.open_code_home_for_new_session(project, &root, &name, None)
            }
        }
    }

    /// Close the *Open project* invitation once what it led to is showing.
    /// It stays when it is the only tab, and a form on that tab is not it.
    fn close_open_project_tab(&mut self) {
        let invitation = self.tabs().iter().position(|tab| {
            matches!(&tab.view, TabView::CodeHome(home) if home.target_project_id().is_none())
        });
        if let Some(index) = invitation
            && self.tabs().len() > 1
        {
            let _ = self.close(index);
        }
    }

    fn deliver_code_home_error(&mut self, message: String) {
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::CodeHome(home) = &mut tab.view {
                    home.set_error(message);
                    return;
                }
            }
        }
    }

    fn close_code_home_tab_if_not_last(&mut self) {
        if self.tabs().len() <= 1 {
            let tab = self.tabs_mut().active_mut();
            if let TabView::CodeHome(home) = &mut tab.view {
                home.reset_to_start();
                tab.label = home.tab_title();
            }
            self.mark_tab_widths_stale();
            return;
        }
        let idx = self
            .tabs()
            .iter()
            .position(|t| matches!(t.view, TabView::CodeHome(_)));
        if let Some(i) = idx {
            let _ = self.close(i);
        }
    }

    /// Drain actions from `CodeHomeView`, `WorktreeHeader` (Chat & Terminal), and `FilesPane`.
    pub(super) fn drain_code_surface_actions(&mut self) -> bool {
        let mut changed = false;

        // 1. CodeHome actions
        let mut home_actions = Vec::new();
        // The tab is named for what its page is doing — the form, the
        // worktree being made, the one that failed — and a key or a click
        // moves between those without asking anything of the host.
        let mut home_renamed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::CodeHome(home) = &mut tab.view {
                    if let Some(action) = home.take_action() {
                        home_actions.push(action);
                    }
                    let title = home.tab_title();
                    if tab.label != title {
                        tab.label = title;
                        home_renamed = true;
                    }
                }
            }
        }
        if home_renamed {
            self.mark_tab_widths_stale();
            changed = true;
        }
        for action in home_actions {
            changed = true;
            match action {
                CodeHomeAction::OpenFolder => {
                    self.request_open_project_folder();
                }
                CodeHomeAction::ChangeWorktreeFolder { start } => {
                    self.project_folder_ask = Some(ProjectFolderAsk::WorktreeFolder);
                    self.ask_pane(koru_workspace_host::PaneRequest::ChooseProjectFolder {
                        title: koru_i18n::t(
                            crate::format::lang(),
                            koru_i18n::Key::TerminalChangeFolder,
                        )
                        .to_owned(),
                        start,
                    });
                }
                CodeHomeAction::CreateWorktree {
                    project_id,
                    name,
                    base,
                    folder,
                    agent,
                    start_in,
                } => {
                    if let Some(sender) = self.session_verbs() {
                        self.code.pending_create_launch =
                            Some(PendingWorktreeLaunch { start_in, agent });
                        self.code.submit_create(
                            &sender,
                            project_id,
                            name,
                            base,
                            folder.map(|p| p.to_string_lossy().into_owned()),
                            None,
                        );
                    } else {
                        self.deliver_code_home_error(
                            koru_i18n::code::t(
                                crate::format::lang(),
                                koru_i18n::code::Key::SessionsUnavailable,
                            )
                            .to_owned(),
                        );
                    }
                }
                CodeHomeAction::StartSession {
                    project_id,
                    worktree_path,
                    worktree_name,
                    agent,
                    start_in,
                } => {
                    let wt_path = worktree_path.to_string_lossy().into_owned();
                    self.code.invalidate_worktree_sessions(&wt_path);
                    self.close_code_home_tab_if_not_last();
                    let agent_id = agent.as_ref().map(|a| a.id.as_str());
                    match start_in {
                        StartSurface::Chat if koru_features::ai() => {
                            self.start_fresh_worktree_chat_with_option(
                                project_id,
                                &wt_path,
                                &worktree_name,
                                agent,
                            );
                        }
                        StartSurface::Chat | StartSurface::Terminal => {
                            self.open_agent_terminal_in_worktree(project_id, &wt_path, agent_id);
                        }
                    }
                }
                CodeHomeAction::OpenAgentSettings => {
                    self.open_settings_page(koru_settings_ui::PageId::AgentProviders);
                }
                CodeHomeAction::Cancel => {
                    self.close_code_home_tab_if_not_last();
                }
            }
        }

        // 2. Session Header, Files Pane, and Worktree Overview actions + resize updates.
        let mut header_actions = Vec::new();
        let mut file_actions = Vec::new();
        let mut worktree_actions = Vec::new();
        let mut new_pane_width: Option<f32> = None;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                match &mut tab.view {
                    TabView::AiChat(chat) => {
                        if let Some(action) = chat.take_worktree_header_action() {
                            let chat_id = chat.chat_id().map(|id| id.to_string());
                            header_actions.push((chat_id, action));
                        }
                        if let Some(action) = chat.take_files_pane_action() {
                            file_actions.push(action);
                        }
                        if let Some(w) = chat.take_files_pane_width() {
                            new_pane_width = Some(w);
                        }
                    }
                    TabView::Session(sess) => {
                        if let Some(action) = sess.take_code_header_action() {
                            header_actions.push((None, action));
                        }
                        if let Some(action) = sess.take_files_pane_action() {
                            file_actions.push(action);
                        }
                        if let Some(w) = sess.take_files_pane_width() {
                            new_pane_width = Some(w);
                        }
                    }
                    TabView::CodeWorktree(wt) => {
                        if let Some(action) = wt.take_action() {
                            worktree_actions.push(action);
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(w) = new_pane_width {
            self.code.files_pane_width = w;
            self.sync_code_surfaces();
            changed = true;
        }

        for (chat_id, action) in header_actions {
            changed = true;
            match action {
                HeaderAction::SendPendingTask {
                    project_id,
                    worktree_path,
                    task,
                } => {
                    if let Some(cid) = chat_id
                        && let Some(client) = self.open_code_gateway_client()
                    {
                        self.code.spawn_manual_send(
                            project_id,
                            worktree_path,
                            cid,
                            task,
                            client,
                            koru_workspace_host::cli::root_from_args(),
                            self.agent.wake_proxy(),
                        );
                    }
                }
                HeaderAction::OpenFolder { path } => {
                    let _ = koru_workspace_host::reveal::reveal(std::path::Path::new(&path));
                }
            }
        }

        for action in file_actions {
            changed = true;
            match action {
                FilesPaneAction::OpenFile(path) => {
                    self.open_code_file_tab(path);
                }
            }
        }

        for action in worktree_actions {
            changed = true;
            match action {
                WorktreeOverviewAction::NewSession {
                    project_id,
                    worktree_path,
                    worktree_name,
                    agent_id,
                } => {
                    self.open_code_home_for_new_session(
                        project_id,
                        &worktree_path,
                        &worktree_name,
                        agent_id.as_deref(),
                    );
                }
                WorktreeOverviewAction::OpenMenu {
                    project_id,
                    worktree_path,
                    at,
                } => {
                    let c = self.focused_view_rect();
                    self.open_worktree_menu(project_id, worktree_path, (c.x + at.0, c.y + at.1));
                }
                WorktreeOverviewAction::OpenRunning { target, .. } => match target {
                    WorktreeSessionTarget::LiveSession(session_id) => {
                        self.open_session_tab_for_existing(session_id);
                    }
                    WorktreeSessionTarget::KoruChat(chat_id) => {
                        self.open_ai_chat_tab_for(chat_id);
                    }
                    WorktreeSessionTarget::ExternalCli { .. } => {}
                },
                WorktreeOverviewAction::ResumeEnded {
                    project_id,
                    worktree_path,
                    item,
                } => match item.target {
                    WorktreeSessionTarget::LiveSession(session_id) => {
                        self.open_session_tab_for_existing(session_id);
                    }
                    WorktreeSessionTarget::KoruChat(chat_id) => {
                        self.open_ai_chat_tab_for(chat_id);
                    }
                    WorktreeSessionTarget::ExternalCli {
                        profile,
                        session_id,
                        config_dir,
                    } => {
                        let profiles = built_in_profiles();
                        if let Some(launch_profile) =
                            profiles.into_iter().find(|p| p.label == profile)
                        {
                            self.open_resumed_session_tab_in(
                                launch_profile,
                                Some(item.title),
                                Some(project_id),
                                PathBuf::from(worktree_path),
                                session_id,
                                config_dir,
                            );
                            self.sync_code_surfaces();
                        }
                    }
                },
                WorktreeOverviewAction::RemoveWorktree {
                    project_id,
                    worktree_name,
                    worktree_path,
                } => {
                    if let Some(sender) = self.session_verbs() {
                        self.code.open_remove_dialog(
                            &sender,
                            project_id,
                            worktree_name,
                            worktree_path,
                        );
                    }
                }
            }
        }

        changed
    }

    /// Switch from a project/worktree terminal to its AI chat (focusing if open,
    /// starting the worktree agent if Git-backed, or creating a project chat).
    pub(super) fn switch_to_project_chat(&mut self, project_id: ProjectId, folder_path: &str) {
        let ci = platform_case_insensitive();
        // 1. Check if a Git worktree matches this folder.
        if let Some(wt) = self.code.find_worktree(project_id, folder_path).cloned() {
            if let Some(chat_str) = wt.koru.as_ref().and_then(|k| k.chat.clone())
                && let Some(cid) = ChatId::parse(&chat_str)
            {
                self.open_ai_chat_tab_for(cid);
                return;
            }
            if koru_features::ai() {
                self.start_worktree_agent(project_id, wt);
                return;
            }
        }
        // 2. Check if we already created a direct project chat for this folder.
        if let Some((cid_str, _)) = self.code.project_chats.iter().find(|(_, (pid, path))| {
            *pid == project_id && koru_git::paths_equal(path, folder_path, ci)
        }) && let Some(cid) = ChatId::parse(cid_str)
        {
            self.open_ai_chat_tab_for(cid);
            return;
        }
        // 3. Otherwise create a fresh AI chat scoped to this project folder.
        let project_name = self
            .explore
            .agent_project_name(project_id)
            .unwrap_or("Project")
            .to_owned();
        self.start_fresh_worktree_chat(project_id, folder_path, &project_name);
    }

    /// Create and open a brand-new AI chat scoped to `(project_id, folder_path)`
    /// without colliding with any chat id already recorded in `.git/config`.
    pub(super) fn start_fresh_worktree_chat(
        &mut self,
        project_id: ProjectId,
        folder_path: &str,
        title: &str,
    ) {
        self.start_fresh_worktree_chat_with_agent(project_id, folder_path, title, None);
    }

    pub(super) fn start_fresh_worktree_chat_with_agent(
        &mut self,
        project_id: ProjectId,
        folder_path: &str,
        title: &str,
        preferred_agent: Option<&str>,
    ) {
        let agents = self.available_code_agents();
        let agent = preferred_agent
            .and_then(|id| agents.iter().find(|a| a.id == id))
            .or_else(|| agents.iter().find(|a| a.ready))
            .or_else(|| agents.first())
            .cloned();
        self.start_fresh_worktree_chat_with_option(project_id, folder_path, title, agent);
    }

    pub(super) fn start_fresh_worktree_chat_with_option(
        &mut self,
        project_id: ProjectId,
        folder_path: &str,
        title: &str,
        agent: Option<AgentOption>,
    ) {
        self.open_seeded_worktree_chat(project_id, folder_path, title, agent);
    }

    /// Open a stand-in (unmade) AI chat tab scoped to `(project_id, folder_path)`
    /// without persisting a 0-message row to `ai.db`. The chat is created in
    /// SQLite only when the person sends its first message.
    pub(super) fn open_seeded_worktree_chat(
        &mut self,
        project_id: ProjectId,
        folder_path: &str,
        title: &str,
        agent: Option<AgentOption>,
    ) {
        if !koru_features::ai() {
            return;
        }
        let picked = agent
            .or_else(|| {
                let agents = self.available_code_agents();
                agents
                    .iter()
                    .find(|a| a.ready)
                    .or_else(|| agents.first())
                    .cloned()
            })
            .unwrap_or(AgentOption {
                id: "agent-claude".to_owned(),
                label: "Claude".to_owned(),
                model: koru_ai_core::AGENT_DEFAULT_MODEL.to_owned(),
                mode: String::new(),
                ready: true,
                readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
                reasoning: koru_ai_core::ReasoningChoice::Default,
                fast: None,
            });
        let provider = koru_ai_core::AiProviderId::parse(&picked.id).unwrap_or_else(|_| {
            koru_ai_core::AiProviderId::parse("agent-claude").expect("valid built-in provider")
        });
        let model = if picked.model.trim().is_empty() {
            koru_ai_core::AGENT_DEFAULT_MODEL.to_owned()
        } else {
            picked.model.clone()
        };
        let seed = koru_ai_ui::UnmadeChatSeed {
            title: (!title.trim().is_empty()).then(|| title.to_owned()),
            model: koru_ai_core::ModelSelection {
                provider,
                requested_model: model,
                default_reasoning: picked.reasoning,
            },
            working_folder: (!folder_path.trim().is_empty()).then(|| folder_path.to_owned()),
            agent_mode: (!picked.mode.trim().is_empty()).then(|| picked.mode.clone()),
            agent_fast: picked.fast,
        };
        self.code
            .project_agents
            .insert(project_id, picked.id.clone());
        let (tab, chat_id) = Tab::ai_chat_seeded(seed);
        self.code
            .project_chats
            .insert(chat_id.to_string(), (project_id, folder_path.to_owned()));
        self.record_jump();
        self.tabs_mut().push(tab);
        self.sync_code_surfaces();
    }

    fn is_chat_tab_open(&self, chat_id: ChatId) -> bool {
        self.panes.iter_groups().any(|(_, group)| {
            group.tabs().iter().any(
                |tab| matches!(&tab.view, TabView::AiChat(view) if view.chat_id() == Some(chat_id)),
            )
        })
    }

    /// Switch from a project/worktree chat to a terminal in that folder
    /// (focusing an existing running terminal tab if one is open, else launching one).
    pub(super) fn switch_to_project_terminal(&mut self, project_id: ProjectId, folder_path: &str) {
        let ci = platform_case_insensitive();
        let existing = self.tabs().iter().position(|tab| {
            if let TabView::Session(sess) = &tab.view
                && let Some((pid, path)) = self.session_project_and_folder(sess)
            {
                pid == project_id && koru_git::paths_equal(&path, folder_path, ci)
            } else {
                false
            }
        });
        if let Some(i) = existing {
            let _ = self.select(i);
            return;
        }
        let preferred_agent = self.code.project_agents.get(&project_id).cloned();
        self.open_agent_terminal_in_worktree(project_id, folder_path, preferred_agent.as_deref());
    }

    /// True when the active tab is a Koru Projects project Chat or Terminal tab that
    /// hosts the right-hand Files pane (toggled via `Ctrl+J` or the header icon).
    pub(super) fn active_tab_has_code_files_pane(&self) -> bool {
        if !koru_features::code() {
            return false;
        }
        let Some(tab) = self.tabs().get(self.tabs().active()) else {
            return false;
        };
        match &tab.view {
            TabView::AiChat(view) => view.worktree_header_data().is_some(),
            TabView::Session(sess) => self.session_project_and_folder(sess).is_some(),
            _ => false,
        }
    }

    /// Resolve whether tab `index` can switch between Chat UI and Terminal UI
    /// from its tab context menu.
    pub(super) fn tab_code_switch_target(
        &self,
        index: usize,
    ) -> Option<(context_menu::MenuAction, ProjectId, String)> {
        if !koru_features::code() {
            return None;
        }
        let tab = self.tabs().get(index)?;
        match &tab.view {
            TabView::AiChat(view) => {
                let data = view.worktree_header_data()?;
                Some((
                    context_menu::MenuAction::SwitchToTerminalUi,
                    data.project_id,
                    data.folder_path.clone(),
                ))
            }
            TabView::Session(sess) => {
                let (pid, folder) = self.session_project_and_folder(sess)?;
                Some((context_menu::MenuAction::SwitchToChatUi, pid, folder))
            }
            _ => None,
        }
    }

    /// Resolve `(project, worktree_path, session)` if `view` is a session or
    /// chat connected to a Koru Projects project, so `Ctrl+Shift+E` switches the
    /// sidebar to **Code** and selects it in the Code tree.
    pub(super) fn code_place_of_tab(
        &self,
        view: &TabView,
    ) -> Option<(
        ProjectId,
        Option<String>,
        Option<koru_session_protocol::SessionId>,
    )> {
        if !koru_features::code() {
            return None;
        }
        match view {
            TabView::CodeWorktree(wt) => {
                Some((wt.project_id(), Some(wt.worktree_path().to_owned()), None))
            }
            TabView::Session(sess) => {
                if let Some((pid, folder)) = self.session_project_and_folder(sess) {
                    return Some((pid, Some(folder), sess.session));
                }
                if let Some(sid) = sess.session
                    && let Some(summary) = self.explore.agent_session(sid)
                    && let Some(pid) = summary.project_id
                {
                    return Some((pid, summary.working_directory.clone(), Some(sid)));
                }
                if let Some(pending) = &sess.pending_launch
                    && let Some(pid) = pending.project
                {
                    let folder = pending
                        .working_directory
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned())
                        .filter(|s| !s.is_empty());
                    return Some((pid, folder, sess.session));
                }
                None
            }
            TabView::AiChat(chat) => {
                let cid = chat.chat_id()?;
                if let Some((pid, folder)) = self.code.project_and_folder_for_chat(&cid.to_string())
                {
                    return Some((pid, Some(folder), None));
                }
                // Fall back to matching the chat's working folder against known
                // Code worktrees or project roots.
                let folder = self
                    .explore
                    .chats()
                    .chats()
                    .iter()
                    .find(|c| c.id == cid)
                    .and_then(|c| c.agent_working_folder.as_deref())?;
                let ci = platform_case_insensitive();
                for (&pid, outcome) in &self.code.worktrees {
                    if let WorktreeListOutcome::Worktrees { worktrees, .. } = outcome {
                        let wt_paths: Vec<&str> =
                            worktrees.iter().map(|w| w.path.as_str()).collect();
                        if let Some(idx) =
                            koru_git::most_specific_containing_path(folder, &wt_paths, ci)
                        {
                            return Some((pid, Some(worktrees[idx].path.clone()), None));
                        }
                    }
                }
                for project in self.explore.agent_projects() {
                    if let Some(root) = project.root_directory.as_deref()
                        && same_worktree_path(root, folder, ci)
                    {
                        return Some((project.id, Some(root.to_owned()), None));
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// Resolve `(ProjectId, folder_path)` for a `SessionView` tab if it belongs to a project.
    fn session_project_and_folder(
        &self,
        sess: &crate::session_tab::SessionView,
    ) -> Option<(ProjectId, String)> {
        if let Some(id) = sess.session
            && let Some(summary) = self.explore.agent_session(id)
            && let Some(pid) = summary.project_id
        {
            let folder = summary
                .working_directory
                .clone()
                .or_else(|| self.explore.agent_project_root(pid).map(str::to_owned))
                .or_else(|| {
                    sess.code_project
                        .as_ref()
                        .filter(|(p, _)| *p == pid)
                        .map(|(_, f)| f.clone())
                })
                .unwrap_or_default();
            if !folder.is_empty() {
                return Some((pid, folder));
            }
        }
        if let Some(pending) = &sess.pending_launch
            && let Some(pid) = pending.project
        {
            let folder = pending
                .working_directory
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .or_else(|| self.explore.agent_project_root(pid).map(str::to_owned))
                .unwrap_or_default();
            if !folder.is_empty() {
                return Some((pid, folder));
            }
        }
        sess.code_project.clone()
    }

    pub(super) fn code_maintenance_deadline(&self) -> Option<Instant> {
        if !koru_features::code() {
            return None;
        }
        // A creation in flight is asked about sooner than the list is reread.
        [
            self.code.refresh.next_deadline(),
            self.code.refresh.slow_deadline(),
            self.code.create_poll_deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Push Code worktrees, statuses and open-chat activity to `ExploreView` and
    /// update the session header + Files pane on open `AiChat`, `Session`, and `CodeHome` tabs.
    pub(super) fn sync_code_surfaces(&mut self) -> bool {
        if !koru_features::code() {
            return false;
        }
        let mut changed = false;

        let project_names: HashMap<ProjectId, String> = self
            .explore
            .visible_code_project_ids()
            .into_iter()
            .filter_map(|pid| {
                self.explore
                    .agent_project_name(pid)
                    .map(|n| (pid, n.to_owned()))
            })
            .collect();
        let agents = self.available_code_agents();
        let wake = self.agent.wake_proxy();

        // Precompute session headers for every open SessionView tab so we don't
        // borrow `self.explore` while iterating `self.panes` mutably.
        let mut session_headers = HashMap::new();
        for (_, group) in self.panes.iter_groups() {
            for tab in group.tabs().iter() {
                if let TabView::Session(sess) = &tab.view
                    && let Some((pid, folder)) = self.session_project_and_folder(sess)
                {
                    let proj_name = self
                        .explore
                        .agent_project_name(pid)
                        .unwrap_or("Project")
                        .to_owned();
                    let header = self.code.header_for_session(pid, proj_name, &folder);
                    session_headers.insert(tab.id, header);
                }
            }
        }

        // Precompute WorktreeOverviewData snapshots for any open CodeWorktree tabs
        // so we don't borrow `self` while mutating tabs below.
        let mut overview_updates: Vec<(u64, WorktreeOverviewData)> = Vec::new();
        for (_, group) in self.panes.iter_groups() {
            for tab in group.tabs().iter() {
                if let TabView::CodeWorktree(view) = &tab.view {
                    let loading_ended = self
                        .code
                        .cached_worktree_sessions(view.worktree_path())
                        .is_none()
                        && self.code.session_discovery_in_flight();
                    if let Some(data) = self.build_worktree_overview_data(
                        view.project_id(),
                        view.worktree_path(),
                        loading_ended,
                    ) {
                        overview_updates.push((tab.id, data));
                    }
                }
            }
        }
        let mut overview_map: HashMap<u64, WorktreeOverviewData> =
            overview_updates.into_iter().collect();

        // Collect live open-chat working/needs_you state across open AiChat tabs,
        // then merge with all persisted project/worktree chats so closing a chat
        // tab keeps its row in the Projects sidebar just like terminal sessions.
        let ci = platform_case_insensitive();
        let files_pane_width = self.code.files_pane_width;
        struct OpenChatTabInfo {
            working: bool,
            needs_you: bool,
            folder: Option<String>,
            label: String,
        }
        let mut chat_activity: HashMap<String, ChatActivity> = HashMap::new();
        let mut open_chat_tabs: HashMap<ChatId, OpenChatTabInfo> = HashMap::new();
        let mut tab_label_changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                match &mut tab.view {
                    TabView::AiChat(chat) => {
                        chat.set_files_wake(wake.clone());
                        if chat.set_files_pane_width(files_pane_width) {
                            changed = true;
                        }
                        let shown_cid = chat.shown_chat_id();
                        let persisted_cid = chat.chat_id();
                        let folder_for_tree = if let Some(cid) = shown_cid {
                            let cid_str = cid.to_string();
                            let header_data = self
                                .code
                                .header_for_chat(&cid_str, |pid| project_names.get(&pid).cloned());
                            let folder = header_data.as_ref().map(|h| h.folder_path.clone());
                            let place = header_data.as_ref().map(tab_place);
                            if TabPlace::set(&mut tab.place, &tab.label, place) {
                                tab_label_changed = true;
                                changed = true;
                            }
                            if chat.set_worktree_header(header_data) {
                                changed = true;
                            }
                            folder
                        } else {
                            if TabPlace::set(&mut tab.place, &tab.label, None) {
                                tab_label_changed = true;
                                changed = true;
                            }
                            None
                        };
                        if let Some(cid) = persisted_cid {
                            let cid_str = cid.to_string();
                            let working = chat.is_working();
                            let needs_you = chat.needs_you();
                            let entry = chat_activity.entry(cid_str).or_default();
                            entry.open_working |= working;
                            entry.open_needs_you |= needs_you;
                            open_chat_tabs
                                .entry(cid)
                                .and_modify(|info| {
                                    info.working |= working;
                                    info.needs_you |= needs_you;
                                    if info.folder.is_none() {
                                        info.folder = folder_for_tree.clone();
                                    }
                                })
                                .or_insert_with(|| OpenChatTabInfo {
                                    working,
                                    needs_you,
                                    folder: folder_for_tree,
                                    label: tab.label.clone(),
                                });
                        }
                    }
                    TabView::Session(sess) => {
                        sess.set_files_wake(wake.clone());
                        if sess.set_files_pane_width(files_pane_width) {
                            changed = true;
                        }
                        let header_data = session_headers.remove(&tab.id);
                        let place = header_data.as_ref().map(tab_place);
                        if TabPlace::set(&mut tab.place, &tab.label, place) {
                            tab_label_changed = true;
                            changed = true;
                        }
                        if sess.set_code_header(header_data) {
                            changed = true;
                        }
                    }
                    TabView::CodeHome(home) => {
                        home.set_wake(wake.clone());
                        home.set_agents(agents.clone());
                        let title = home.tab_title();
                        if tab.label != title {
                            tab.label = title;
                            tab_label_changed = true;
                            changed = true;
                        }
                    }
                    TabView::CodeWorktree(wt_view) => {
                        if let Some(data) = overview_map.remove(&tab.id) {
                            if tab.label != data.worktree_name {
                                tab.label = data.worktree_name.clone();
                                tab_label_changed = true;
                                changed = true;
                            }
                            if wt_view.update_data(data) {
                                changed = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if tab_label_changed {
            self.mark_tab_widths_stale();
        }

        // Build folder-to-worktree / non-Git project bucket resolver across
        // visible Code projects so both open and closed persisted chats land in
        // the exact same sidebar row.
        let visible_project_ids: std::collections::HashSet<ProjectId> =
            project_names.keys().copied().collect();
        let mut worktree_paths: Vec<String> = Vec::new();
        let mut recorded_chat_to_wt: HashMap<String, String> = HashMap::new();
        for (&pid, outcome) in &self.code.worktrees {
            if !visible_project_ids.contains(&pid) {
                continue;
            }
            if let WorktreeListOutcome::Worktrees { worktrees, .. } = outcome {
                for wt in worktrees {
                    worktree_paths.push(wt.path.clone());
                    if let Some(cid) = wt.koru.as_ref().and_then(|k| k.chat.as_deref()) {
                        recorded_chat_to_wt
                            .insert(cid.to_owned(), normalize_path_for_compare(&wt.path, ci));
                    }
                }
            }
        }
        let mut non_git_roots: Vec<String> = Vec::new();
        for project in self.explore.agent_projects() {
            if !visible_project_ids.contains(&project.id) {
                continue;
            }
            let has_worktrees = matches!(
                self.code.worktrees.get(&project.id),
                Some(WorktreeListOutcome::Worktrees { worktrees, .. }) if !worktrees.is_empty()
            );
            if !has_worktrees && let Some(root) = project.root_directory.as_deref() {
                non_git_roots.push(root.to_owned());
            }
        }
        let wt_path_refs: Vec<&str> = worktree_paths.iter().map(String::as_str).collect();
        let non_git_root_refs: Vec<&str> = non_git_roots.iter().map(String::as_str).collect();
        let bucket_for_folder = |folder: &str| -> Option<String> {
            if let Some(idx) = koru_git::most_specific_containing_path(folder, &wt_path_refs, ci) {
                return Some(normalize_path_for_compare(&worktree_paths[idx], ci));
            }
            if let Some(idx) =
                koru_git::most_specific_containing_path(folder, &non_git_root_refs, ci)
            {
                return Some(normalize_path_for_compare(&non_git_roots[idx], ci));
            }
            None
        };
        let bucket_for_chat =
            |cid: ChatId, open_folder: Option<&str>, meta_folder: Option<&str>| -> Option<String> {
                let cid_str = cid.to_string();
                if let Some(norm) = recorded_chat_to_wt.get(&cid_str) {
                    return Some(norm.clone());
                }
                if let Some((pid, folder)) = self.code.project_chats.get(&cid_str)
                    && visible_project_ids.contains(pid)
                {
                    return bucket_for_folder(folder)
                        .or_else(|| Some(normalize_path_for_compare(folder, ci)));
                }
                if let Some(folder) = open_folder
                    && let Some(norm) = bucket_for_folder(folder)
                {
                    return Some(norm);
                }
                meta_folder.and_then(&bucket_for_folder)
            };

        let mut chats_with_order: HashMap<
            String,
            Vec<(i64, ChatId, crate::panes::explore::CodeWorktreeChatEntry)>,
        > = HashMap::new();
        let mut seen_chat_entries = std::collections::HashSet::new();
        for meta in self.explore.chats().chats() {
            if meta.bot.is_some() {
                continue;
            }
            let open_info = open_chat_tabs.get(&meta.id);
            let Some(norm) = bucket_for_chat(
                meta.id,
                open_info.and_then(|o| o.folder.as_deref()),
                meta.agent_working_folder.as_deref(),
            ) else {
                continue;
            };
            if !seen_chat_entries.insert(meta.id) {
                continue;
            }
            let cid_str = meta.id.to_string();
            let (cat_working, cat_needs_you) = crate::code::projection::catalog_agent_state(
                self.explore.agent_sessions(),
                &cid_str,
            );
            let chat_status = self.explore.chats().status(meta.id);
            let needs_you = open_info.is_some_and(|o| o.needs_you)
                || cat_needs_you
                || chat_status == koru_chats_ui::ChatStatus::NeedsYou;
            let working = open_info.is_some_and(|o| o.working)
                || cat_working
                || chat_status == koru_chats_ui::ChatStatus::Working;
            let unread = chat_status == koru_chats_ui::ChatStatus::Unread;
            if unread {
                chat_activity.entry(cid_str).or_default().unread = true;
            }
            let state = if needs_you {
                WorktreeSessionState::NeedsYou
            } else if working {
                WorktreeSessionState::Working
            } else if unread {
                WorktreeSessionState::Done
            } else {
                WorktreeSessionState::Idle
            };
            let provider_id = meta.current_model.provider.as_str().to_owned();
            let title = if !meta.title.trim().is_empty() {
                meta.title.clone()
            } else if let Some(label) = open_info
                .map(|o| o.label.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                label.to_owned()
            } else {
                crate::code::agent_picker::friendly_agent_name(&provider_id)
            };
            chats_with_order.entry(norm).or_default().push((
                meta.created_at.millis(),
                meta.id,
                crate::panes::explore::CodeWorktreeChatEntry {
                    chat_id: meta.id,
                    title,
                    provider_id,
                    state,
                },
            ));
        }
        for (cid, open_info) in &open_chat_tabs {
            if !seen_chat_entries.insert(*cid) {
                continue;
            }
            let Some(norm) =
                bucket_for_chat(*cid, open_info.folder.as_deref(), None).or_else(|| {
                    open_info
                        .folder
                        .as_deref()
                        .map(|f| normalize_path_for_compare(f, ci))
                })
            else {
                continue;
            };
            let cid_str = cid.to_string();
            let (cat_working, cat_needs_you) = crate::code::projection::catalog_agent_state(
                self.explore.agent_sessions(),
                &cid_str,
            );
            let chat_status = self.explore.chats().status(*cid);
            let needs_you = open_info.needs_you
                || cat_needs_you
                || chat_status == koru_chats_ui::ChatStatus::NeedsYou;
            let working = open_info.working
                || cat_working
                || chat_status == koru_chats_ui::ChatStatus::Working;
            let unread = chat_status == koru_chats_ui::ChatStatus::Unread;
            let state = if needs_you {
                WorktreeSessionState::NeedsYou
            } else if working {
                WorktreeSessionState::Working
            } else if unread {
                WorktreeSessionState::Done
            } else {
                WorktreeSessionState::Idle
            };
            chats_with_order.entry(norm).or_default().push((
                i64::MAX,
                *cid,
                crate::panes::explore::CodeWorktreeChatEntry {
                    chat_id: *cid,
                    title: open_info.label.clone(),
                    provider_id: "agent-claude".to_owned(),
                    state,
                },
            ));
        }
        let open_chats_by_wt: HashMap<String, Vec<crate::panes::explore::CodeWorktreeChatEntry>> =
            chats_with_order
                .into_iter()
                .map(|(norm, mut entries)| {
                    entries.sort_by_key(|(created_at, cid, _)| (*created_at, *cid));
                    (
                        norm,
                        entries.into_iter().map(|(_, _, entry)| entry).collect(),
                    )
                })
                .collect();

        let mut ended_counts: HashMap<String, usize> = HashMap::new();
        for (norm_path, entry) in &self.code.worktree_sessions_cache {
            let visible = self.filter_out_running_in_koru(entry.items.clone());
            let extra = visible
                .iter()
                .filter(|item| match item.target {
                    WorktreeSessionTarget::KoruChat(cid) => !seen_chat_entries.contains(&cid),
                    _ => true,
                })
                .count();
            if extra > 0 {
                ended_counts.insert(norm_path.clone(), extra);
            }
        }
        if self
            .explore
            .set_code_worktree_sessions_summary(open_chats_by_wt, ended_counts)
        {
            changed = true;
        }
        if self.sync_code_project_github_icons() {
            changed = true;
        }
        if self.explore.set_code_projection_inputs(
            self.code.worktrees.clone(),
            self.code.refresh.discovery.clone(),
            self.code.statuses.clone(),
            chat_activity,
            self.code.row_errors.clone(),
        ) {
            changed = true;
        }

        changed
    }

    /// Resolve and push the set of projects whose Git remote targets GitHub so
    /// the Code navigator renders their GitHub icon.
    pub(super) fn sync_code_project_github_icons(&mut self) -> bool {
        let projects: Vec<(ProjectId, Option<String>)> = self
            .explore
            .agent_projects()
            .iter()
            .map(|p| (p.id, p.root_directory.clone()))
            .collect();
        let mut github_ids = std::collections::HashSet::new();
        for (pid, root) in projects {
            if self
                .code
                .resolve_project_github_url(pid, root.as_deref())
                .is_some()
            {
                github_ids.insert(pid);
            }
        }
        self.explore.set_code_github_projects(github_ids)
    }

    /// Cached `https://github.com/<owner>/<repo>` URL for `project_id`, if its
    /// local folder is a Git repository with a GitHub remote.
    pub(super) fn project_github_url(&mut self, project_id: ProjectId) -> Option<String> {
        let root = self
            .explore
            .agent_project_root(project_id)
            .map(str::to_owned);
        self.code
            .resolve_project_github_url(project_id, root.as_deref())
    }

    /// Build the GitHub browser URL for a worktree — linking to `/tree/<branch>`
    /// when the worktree is on a branch, or the repository root otherwise.
    pub(super) fn worktree_github_url(
        &mut self,
        project_id: ProjectId,
        worktree_path: &str,
    ) -> Option<String> {
        let repo_url = self.project_github_url(project_id)?;
        if let Some(wt) = self.code.find_worktree(project_id, worktree_path)
            && let koru_session_protocol::WorktreeHead::Branch { ref name } = wt.head
            && !name.trim().is_empty()
        {
            return Some(format!("{repo_url}/tree/{name}"));
        }
        Some(repo_url)
    }

    /// Clicking a worktree row in the Code navigator.
    ///
    /// Hide sessions that are already open or running inside Koru (live Koru
    /// terminals, open AI chat tabs, and external CLI sessions currently
    /// resumed in Koru tabs or still running detached in Koru Agent).
    fn filter_out_running_in_koru(
        &self,
        items: Vec<WorktreeSessionItem>,
    ) -> Vec<WorktreeSessionItem> {
        let mut open_chats = std::collections::HashSet::new();
        let mut running_external = Vec::new();
        for (_, group) in self.panes.iter_groups() {
            for tab in group.tabs().iter() {
                match &tab.view {
                    TabView::AiChat(chat) => {
                        if let Some(cid) = chat.chat_id() {
                            open_chats.insert(cid);
                        }
                    }
                    TabView::Session(sess) => {
                        if let Some((profile, session_id)) = sess.running_external_session() {
                            running_external.push((profile, session_id.to_owned()));
                        }
                    }
                    _ => {}
                }
            }
        }
        for s in self.explore.agent_sessions() {
            if matches!(
                s.process,
                koru_session_protocol::ProcessState::Exited { .. }
            ) {
                continue;
            }
            if let Some((profile, session_id)) = self.code.resumed_external_sessions.get(&s.id)
                && !running_external
                    .iter()
                    .any(|(p, id)| p == profile && id == session_id)
            {
                running_external.push((*profile, session_id.clone()));
            }
        }
        filter_running_in_koru(items, &open_chats, &running_external)
    }

    /// Build the authoritative [`WorktreeOverviewData`] snapshot for `(project_id, path)`.
    fn build_worktree_overview_data(
        &self,
        project_id: ProjectId,
        path: &str,
        loading_ended: bool,
    ) -> Option<WorktreeOverviewData> {
        let wt = self.code.find_worktree(project_id, path)?;
        let ci = platform_case_insensitive();
        let project_name = self
            .explore
            .agent_project_name(project_id)
            .unwrap_or("Project")
            .to_owned();
        let norm = normalize_path_for_compare(&wt.path, ci);
        let diff_label = match self
            .code
            .statuses
            .get(&norm)
            .and_then(|st| st.changes.as_ref())
        {
            Some(ch) if ch.added > 0 || ch.removed > 0 => {
                format!("+{} \u{2212}{}", ch.added, ch.removed)
            }
            _ => "No changes".to_owned(),
        };

        // 1. Running sessions in this worktree: live Koru terminal sessions +
        // open Koru AI chat tabs bound to this worktree.
        let mut running: Vec<RunningSessionRow> = Vec::new();
        for s in self.explore.agent_sessions() {
            if matches!(
                s.process,
                koru_session_protocol::ProcessState::Exited { .. }
                    | koru_session_protocol::ProcessState::Failed { .. }
            ) {
                continue;
            }
            if matches!(s.origin, koru_session_protocol::SessionOrigin::Chat { .. }) {
                continue;
            }
            if self.explore.session_belongs_to_a_run(s.id) {
                continue;
            }
            let Some(wd) = s.working_directory.as_deref() else {
                continue;
            };
            if !same_worktree_path(wd, &wt.path, ci) {
                continue;
            }
            let (provider_id, provider_label) = provider_for_session_summary(s);
            let state = session_state_of(s);
            running.push(RunningSessionRow {
                title: s.display_name.clone(),
                provider_id,
                provider_label,
                surface_label: "Terminal".to_owned(),
                detail: None,
                state,
                updated_at_ms: s.created_at_ms,
                target: WorktreeSessionTarget::LiveSession(s.id),
            });
        }

        let recorded_chat_id = wt
            .koru
            .as_ref()
            .and_then(|k| k.chat.as_deref())
            .and_then(ChatId::parse);
        let mut seen_open_chats = std::collections::HashSet::new();
        for (_, group) in self.panes.iter_groups() {
            for tab in group.tabs().iter() {
                let TabView::AiChat(chat) = &tab.view else {
                    continue;
                };
                let Some(cid) = chat.chat_id() else {
                    continue;
                };
                if !seen_open_chats.insert(cid) {
                    continue;
                }
                let belongs = recorded_chat_id == Some(cid)
                    || self
                        .code
                        .project_and_folder_for_chat(&cid.to_string())
                        .is_some_and(|(pid, f)| {
                            pid == project_id && same_worktree_path(&f, &wt.path, ci)
                        })
                    || self
                        .explore
                        .chats()
                        .chats()
                        .iter()
                        .find(|c| c.id == cid)
                        .and_then(|c| c.agent_working_folder.as_deref())
                        .is_some_and(|f| same_worktree_path(f, &wt.path, ci));
                if !belongs {
                    continue;
                }
                let meta = self.explore.chats().chats().iter().find(|c| c.id == cid);
                let title = meta
                    .map(|c| c.title.clone())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| tab.label.clone());
                let provider_id = meta
                    .map(|c| c.current_model.provider.as_str().to_owned())
                    .unwrap_or_else(|| "agent-claude".to_owned());
                let provider_label = crate::code::agent_picker::friendly_agent_name(&provider_id);
                let state = if chat.needs_you() {
                    WorktreeSessionState::NeedsYou
                } else if chat.is_working() {
                    WorktreeSessionState::Working
                } else {
                    WorktreeSessionState::Idle
                };
                let updated_at_ms = meta.map(|c| c.updated_at.millis()).unwrap_or(0);
                running.push(RunningSessionRow {
                    title,
                    provider_id,
                    provider_label,
                    surface_label: "Chat".to_owned(),
                    detail: None,
                    state,
                    updated_at_ms,
                    target: WorktreeSessionTarget::KoruChat(cid),
                });
            }
        }
        // NeedsYou first, then Working, then Done, then Idle, newest first within each tier.
        fn rank(s: WorktreeSessionState) -> u8 {
            match s {
                WorktreeSessionState::NeedsYou => 0,
                WorktreeSessionState::Working => 1,
                WorktreeSessionState::Done => 2,
                WorktreeSessionState::Idle => 3,
                WorktreeSessionState::Ended => 4,
            }
        }
        running.sort_by(|a, b| {
            rank(a.state)
                .cmp(&rank(b.state))
                .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
                .then_with(|| a.title.cmp(&b.title))
        });

        // 2. Ended/resumable sessions from per-worktree cache, excluding anything
        // currently running or open in Koru.
        let mut ended = self
            .code
            .cached_worktree_sessions(&wt.path)
            .map(|(items, _, _)| self.filter_out_running_in_koru(items))
            .unwrap_or_default();
        ended.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.title.cmp(&b.title))
        });

        Some(WorktreeOverviewData {
            project_id,
            project_name,
            worktree_name: wt.name.clone(),
            worktree_path: wt.path.clone(),
            is_home: wt.home,
            can_remove: !wt.home && !wt.locked,
            diff_label,
            running,
            ended,
            loading_ended,
            agents: self.available_code_agents(),
        })
    }

    /// Clicking a worktree row in the Code sidebar opens or focuses its
    /// **Worktree Overview** tab (Frame 5 `Worktree · Sessions` when sessions
    /// exist, Frame 6 `Worktree · No sessions` when empty) and refreshes ended
    /// CLI/chat sessions in the background when the cache is absent or stale.
    pub(super) fn open_worktree_row(&mut self, project_id: ProjectId, path: String) -> bool {
        if !koru_features::code() {
            return false;
        }
        let Some(wt) = self.code.find_worktree(project_id, &path).cloned() else {
            return false;
        };
        if wt.missing {
            return false;
        }
        let has_pending = wt
            .koru
            .as_ref()
            .is_some_and(|k| !matches!(k.task, WorktreeTaskState::None));
        if has_pending && koru_features::ai() {
            self.start_worktree_agent(project_id, wt);
            return true;
        }
        self.show_worktree_overview(project_id, path)
    }

    /// **Show a worktree's page, and start nothing.** The opening half of
    /// [`Self::open_worktree_row`], which a press on the row follows with
    /// the worktree's waiting task. A link in a page calls this half alone:
    /// following a link never starts an agent (ADR-000-objectlinks).
    pub(super) fn show_worktree_overview(&mut self, project_id: ProjectId, path: String) -> bool {
        if !koru_features::code() {
            return false;
        }
        let Some(wt) = self.code.find_worktree(project_id, &path).cloned() else {
            return false;
        };
        if wt.missing {
            return false;
        }

        let ci = platform_case_insensitive();
        let cached = self.code.cached_worktree_sessions(&path);
        let needs_discovery = match &cached {
            Some((_, is_fresh, cache_age_ms)) => {
                tracing::info!(
                    target: "koru::code_sessions",
                    worktree = %path,
                    cache_hit = true,
                    fresh = *is_fresh,
                    cache_age_ms = *cache_age_ms,
                    "worktree overview opened from cache"
                );
                !*is_fresh
            }
            None => true,
        };
        let loading_ended = cached.is_none();

        let Some(data) = self.build_worktree_overview_data(project_id, &path, loading_ended) else {
            return false;
        };

        self.menu = None;

        // Focus existing Worktree Overview tab for this worktree if already open.
        let already_active = matches!(
            &self.tabs().active_tab().view,
            TabView::CodeWorktree(view)
                if view.project_id() == project_id
                    && same_worktree_path(view.worktree_path(), &path, ci)
        );
        if already_active {
            if let TabView::CodeWorktree(view) = &mut self.tabs_mut().active_mut().view {
                view.update_data(data);
            }
        } else {
            let existing = self.panes.iter_groups().find_map(|(pane_path, group)| {
                group
                    .tabs()
                    .iter()
                    .position(|t| {
                        matches!(
                            &t.view,
                            TabView::CodeWorktree(view)
                                if view.project_id() == project_id
                                    && same_worktree_path(view.worktree_path(), &path, ci)
                        )
                    })
                    .map(|idx| (pane_path, idx))
            });
            if let Some((pane_path, idx)) = existing {
                self.record_jump();
                self.panes.set_focus(pane_path);
                let _ = self.select(idx);
                if let TabView::CodeWorktree(view) = &mut self.tabs_mut().active_mut().view {
                    view.update_data(data);
                }
                self.ensure_tab_visible(idx);
                self.size_visible_groups();
            } else {
                self.record_jump();
                let tab = Tab::code_worktree(data);
                let idx = self.tabs_mut().push(tab);
                self.tabs_mut().select(idx);
                self.mark_tab_widths_stale();
                self.ensure_tab_visible(idx);
                self.size_visible_groups();
            }
        }

        if !needs_discovery {
            return true;
        }

        self.spawn_worktree_session_discovery(&wt, path);
        true
    }

    /// Drop cached discovered worktree sessions (for example, after accounts
    /// are added, removed, or renamed) and refresh any active Worktree
    /// Overview tab in the background without disturbing open menus or focus.
    pub(super) fn invalidate_code_worktree_sessions(&mut self) {
        self.code.worktree_sessions_cache.clear();
        let active_target = match &self.tabs().active_tab().view {
            TabView::CodeWorktree(view) => {
                Some((view.project_id(), view.worktree_path().to_owned()))
            }
            _ => None,
        };
        if let Some((project_id, path)) = active_target
            && let Some(wt) = self.code.find_worktree(project_id, &path).cloned()
            && !wt.missing
        {
            self.spawn_worktree_session_discovery(&wt, path);
        }
    }

    fn spawn_worktree_session_discovery(&mut self, wt: &WorktreeSummary, path: String) {
        let ci = platform_case_insensitive();
        let recorded_chat_id = wt
            .koru
            .as_ref()
            .and_then(|k| k.chat.as_deref())
            .and_then(ChatId::parse);

        let mut seen_chats = std::collections::HashSet::new();
        let mut koru_chats = Vec::new();
        for chat in self.explore.chats().chats() {
            let folder_matches = chat
                .agent_working_folder
                .as_deref()
                .is_some_and(|folder| same_worktree_path(folder, &path, ci));
            let is_recorded = recorded_chat_id == Some(chat.id);
            if (folder_matches || is_recorded) && seen_chats.insert(chat.id) {
                koru_chats.push(KoruChatCandidate {
                    id: chat.id,
                    title: chat.title.clone(),
                    provider_id: chat.current_model.provider.as_str().to_owned(),
                    updated_at_ms: chat.updated_at.millis(),
                    already_open: self.is_chat_tab_open(chat.id),
                });
            }
        }
        if let Some(cid) = recorded_chat_id
            && seen_chats.insert(cid)
        {
            koru_chats.push(KoruChatCandidate {
                id: cid,
                title: wt.name.clone(),
                provider_id: wt
                    .koru
                    .as_ref()
                    .and_then(|k| k.agent.clone())
                    .unwrap_or_else(|| "agent-claude".to_owned()),
                updated_at_ms: wt.koru.as_ref().and_then(|k| k.created_ms).unwrap_or(0),
                already_open: self.is_chat_tab_open(cid),
            });
        }

        let gateway = self.open_code_gateway_client();
        let wake = self.agent.wake_proxy();
        self.code
            .spawn_session_discovery(path, Vec::new(), koru_chats, gateway, wake);
    }

    /// Open right-click context menu on a worktree row.
    pub(super) fn open_worktree_menu(
        &mut self,
        project_id: ProjectId,
        path: String,
        at: (f32, f32),
    ) -> bool {
        if !koru_features::code() {
            return false;
        }
        let Some(wt) = self.code.find_worktree(project_id, &path).cloned() else {
            return false;
        };
        self.profile_probe.refresh(self.agent.wake_proxy());
        self.snapshot_session_menus();
        let can_rename = !wt.home
            && !wt.missing
            && matches!(wt.head, koru_session_protocol::WorktreeHead::Branch { .. });
        let can_remove = !wt.home && !wt.locked;
        let has_github = self.project_github_url(project_id).is_some();
        let can_reset_sessions = self
            .explore
            .has_custom_code_worktree_session_order(project_id, &path);
        let items = context_menu::worktree_items(
            !wt.missing,
            can_rename,
            can_remove,
            has_github,
            can_reset_sessions,
        );
        if items.is_empty() {
            return false;
        }
        let mut menu = ContextMenu::new(
            &mut self.engine,
            MenuSubject::Worktree {
                project: project_id,
                path,
            },
            at,
            items,
        );
        let enabled = self.enabled_items(&menu);
        menu.step(&enabled, 1);
        self.menu = Some(menu);
        true
    }

    /// Open a terminal tab for `agent_id` (e.g. `"agent-codex"` → Codex CLI,
    /// `"agent-claude"` → Claude CLI, `"agent-opencode"` → OpenCode CLI), or
    /// the platform shell when `agent_id` is `None` or has no matching profile.
    pub(super) fn open_agent_terminal_in_worktree(
        &mut self,
        project_id: ProjectId,
        worktree_path: &str,
        agent_id: Option<&str>,
    ) -> bool {
        let profiles = built_in_profiles();
        let picked = agent_id
            .and_then(|raw| {
                let key = raw
                    .strip_prefix("agent-")
                    .unwrap_or(raw)
                    .to_ascii_lowercase();
                // For Codex, prefer the interactive `codex-cli` raw PTY profile over
                // `codex` (CodexEmbedded) so "Start in Terminal" opens the real CLI.
                if key == "codex" {
                    profiles.iter().find(|p| {
                        matches!(
                            &p.id,
                            koru_session_protocol::SessionProfileKey::BuiltIn(k)
                                if k.as_str() == koru_session_protocol::built_in_profile::CODEX_CLI
                        )
                    })
                } else {
                    profiles.iter().find(|p| {
                        p.kind == ProfileKind::Agent
                            && (matches!(
                                &p.id,
                                koru_session_protocol::SessionProfileKey::BuiltIn(k)
                                    if k.as_str().eq_ignore_ascii_case(&key)
                            ) || p
                                .provider
                                .as_ref()
                                .is_some_and(|pk| pk.as_str().eq_ignore_ascii_case(&key)))
                    })
                }
            })
            .cloned()
            .or_else(|| {
                let preferred = crate::terminal_prefs::default_shell();
                preferred
                    .as_deref()
                    .and_then(|key| {
                        profiles.iter().find(|p| {
                            p.kind == ProfileKind::Shell
                                && matches!(
                                    &p.id,
                                    koru_session_protocol::SessionProfileKey::BuiltIn(k)
                                        if k.as_str().eq_ignore_ascii_case(key)
                                )
                        })
                    })
                    .cloned()
                    .or_else(|| profiles.into_iter().find(|p| p.kind == ProfileKind::Shell))
            });
        let Some(profile) = picked else {
            return false;
        };
        self.open_launch_tab_in(
            profile,
            Some(project_id),
            None,
            Some(PathBuf::from(worktree_path)),
        );
        self.sync_code_surfaces();
        true
    }

    /// Open a raw terminal tab in `worktree_path`, placed under `project_id` (§7).
    pub(super) fn open_terminal_in_worktree(
        &mut self,
        project_id: ProjectId,
        worktree_path: &str,
    ) -> bool {
        self.open_agent_terminal_in_worktree(project_id, worktree_path, None)
    }

    /// Start (or resume) the worktree's agent chat via the 5-step custody flow (§7).
    pub(super) fn start_worktree_agent(
        &mut self,
        project_id: ProjectId,
        worktree: WorktreeSummary,
    ) {
        self.start_worktree_agent_with(project_id, worktree, None);
    }

    pub(super) fn start_worktree_agent_with(
        &mut self,
        project_id: ProjectId,
        worktree: WorktreeSummary,
        agent_override: Option<AgentOption>,
    ) {
        let Some(client) = self.open_code_gateway_client() else {
            return;
        };
        let window_profile = self
            .current_profile_id()
            .map(|p| p.as_uuid().hyphenated().to_string())
            .unwrap_or_default();
        let agents = self.available_code_agents();
        let picked = agent_override
            .or_else(|| agents.iter().find(|a| a.ready).cloned())
            .or_else(|| agents.first().cloned())
            .unwrap_or(AgentOption {
                id: "agent-claude".to_owned(),
                label: "Claude".to_owned(),
                model: "default".to_owned(),
                mode: String::new(),
                ready: true,
                readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
                reasoning: koru_ai_core::ReasoningChoice::Default,
                fast: None,
            });
        let choices = AgentStartChoices {
            profile: window_profile.clone(),
            agent: picked.id,
            model: picked.model,
            mode: picked.mode,
        };
        self.code.spawn_start_agent(
            project_id,
            worktree,
            window_profile,
            choices,
            client,
            koru_workspace_host::cli::root_from_args(),
            self.agent.wake_proxy(),
        );
    }

    fn available_code_agents(&self) -> Vec<AgentOption> {
        use koru_ai_ui::agent_catalog::config::picker::Readiness;
        use koru_session_protocol::ExecutableAvailability;

        let mut out = Vec::new();
        for prov in self.provider_readiness.as_deref().unwrap_or(&[]) {
            let readiness = match &prov.availability {
                ExecutableAvailability::Available { .. } => Readiness::Ready,
                ExecutableAvailability::Checking => Readiness::Checking,
                ExecutableAvailability::Missing => Readiness::NotInstalled,
                ExecutableAvailability::SignedOut { .. } => Readiness::SignedOut,
                ExecutableAvailability::Incompatible { .. } => Readiness::UnsupportedVersion,
                ExecutableAvailability::Failed { .. } => Readiness::CheckFailed,
            };
            let ready = readiness == Readiness::Ready;
            let id = format!("agent-{}", prov.kind.as_str());
            out.push(AgentOption {
                id,
                label: crate::code::agent_picker::friendly_agent_name(prov.kind.as_str()),
                model: koru_ai_core::AGENT_DEFAULT_MODEL.to_owned(),
                mode: String::new(),
                ready,
                readiness,
                reasoning: koru_ai_core::ReasoningChoice::Default,
                fast: None,
            });
        }
        // Ready/installed agents lead the rail so the picker opens on usable agents first.
        out.sort_by_key(|a| !a.ready);
        if out.is_empty() {
            out.push(AgentOption {
                id: "agent-claude".to_owned(),
                label: "Claude".to_owned(),
                model: "default".to_owned(),
                mode: String::new(),
                ready: true,
                readiness: Readiness::Ready,
                reasoning: koru_ai_core::ReasoningChoice::Default,
                fast: None,
            });
        }
        out
    }

    fn open_code_gateway_client(&self) -> Option<koru_api_client::Client> {
        #[cfg(not(test))]
        {
            crate::code::agent_picker::connect_ai_gateway_client().ok()
        }
        #[cfg(test)]
        {
            None
        }
    }

    // --------------------------------------------------------- Code modals

    pub(super) fn code_modal_key(&mut self, key: &Key, mods: ModifiersState) -> bool {
        if let Some(dialog) = self.code.remove_dialog.as_mut() {
            let action = dialog.key(key, mods);
            self.settle_remove_action(action);
            return true;
        }
        false
    }

    pub(super) fn code_modal_mouse_move(&mut self, x: f32, y: f32) -> Option<bool> {
        if let Some(dialog) = self.code.remove_dialog.as_mut() {
            return Some(dialog.pointer_move(x, y));
        }
        None
    }

    pub(super) fn code_modal_mouse_down(&mut self, x: f32, y: f32) -> bool {
        let viewport = self.viewport;
        if let Some(dialog) = self.code.remove_dialog.as_mut() {
            let action = dialog.pointer_press(&mut self.engine, x, y, viewport);
            self.settle_remove_action(action);
            return true;
        }
        false
    }

    pub(super) fn draw_code_modals(&mut self, scene: &mut Scene, root: Affine) {
        let viewport = self.viewport;
        if let Some(dialog) = self.code.remove_dialog.as_mut() {
            dialog.draw(scene, root, &mut self.engine, viewport);
        }
    }

    fn settle_remove_action(&mut self, action: RemoveDialogAction) {
        match action {
            RemoveDialogAction::Keep => {}
            RemoveDialogAction::Cancel => {
                self.code.remove_dialog = None;
            }
            RemoveDialogAction::Confirm {
                project_id,
                worktree_path,
                anyway,
                delete_branch,
            } => {
                if let Some(sender) = self.session_verbs() {
                    self.code.submit_remove(
                        &sender,
                        project_id,
                        worktree_path,
                        anyway,
                        delete_branch,
                    );
                }
            }
            RemoveDialogAction::ShowInFolder { path } => {
                let _ = koru_workspace_host::reveal::reveal(std::path::Path::new(&path));
                self.code.remove_dialog = None;
            }
        }
    }
}

/// What a tab's worktree is called beside its label: the worktree's name,
/// or the project's for the main checkout and for a folder that is not a
/// worktree at all.
fn tab_place(header: &crate::code::header::WorktreeHeaderData) -> (&str, &str) {
    let name = match &header.worktree {
        Some(worktree) if !worktree.home => &worktree.name,
        _ => &header.project_name,
    };
    (name, &header.folder_path)
}
