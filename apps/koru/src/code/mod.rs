// SPDX-License-Identifier: MPL-2.0

//! Feature-owned window state and UI for **Koru Code** (TECHNICAL.final §5).
//!
//! Coordinates:
//! - worktree listings and on-demand status per project, fed by `koru-session-backend`;
//! - bounded per-window refresh scheduling (`refresh.rs`);
//! - pure row projection for `ExploreView` (`projection.rs`);
//! - idempotent 5-step *Start agent* custody (`start_agent.rs`);
//! - the worktree header on ordinary `TabView::AiChat` tabs (`header.rs`);
//! - the Project Git Settings and Remove confirmation dialogs
//!   (`dialog.rs`, `remove.rs`).

pub mod agent_picker;
pub mod dialog;
pub mod file_view;
pub mod files_pane;
pub mod header;
pub mod home;
pub mod projection;
pub mod refresh;
pub mod remove;
pub mod sessions;
pub mod start_agent;
pub mod worktree_view;

/// Resolve the `https://github.com/<owner>/<repo>` URL for a local Git
/// repository or worktree by reading its Git config file directly (no
/// subprocess spawn).
fn read_github_url_from_repo_dir(dir: &std::path::Path) -> Option<String> {
    let dot_git = dir.join(".git");
    let config_path = if dot_git.is_dir() {
        dot_git.join("config")
    } else if dot_git.is_file() {
        let pointer = std::fs::read_to_string(&dot_git).ok()?;
        let gitdir_raw = pointer
            .lines()
            .find_map(|line| line.trim().strip_prefix("gitdir:"))?
            .trim();
        let gitdir = {
            let p = PathBuf::from(gitdir_raw);
            if p.is_absolute() { p } else { dir.join(p) }
        };
        let commondir_file = gitdir.join("commondir");
        if let Ok(common_raw) = std::fs::read_to_string(&commondir_file) {
            let trimmed = common_raw.trim();
            if !trimmed.is_empty() {
                let common = PathBuf::from(trimmed);
                let common_dir = if common.is_absolute() {
                    common
                } else {
                    gitdir.join(common)
                };
                common_dir.join("config")
            } else {
                gitdir.join("config")
            }
        } else {
            gitdir.join("config")
        }
    } else {
        return None;
    };
    let text = std::fs::read_to_string(config_path).ok()?;
    koru_git::parse_git_config_github_url(&text)
}

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;

use koru_ai_core::{
    AiProviderId, AiSurface, ChatId, ChatRole, ModelSelection, ProfileId, ReasoningChoice,
};
use koru_ai_wire::{
    CreateChatRequest, SendTurnRequest, UpdateChatAgentSettingsRequest, UpdateChatFolderRequest,
};
use koru_git::{normalize_path_for_compare, paths_equal, platform_case_insensitive};
use koru_session_backend::{CodeRequest, CodeResponse, InteractionSender, code_call_blocking};
use koru_session_protocol::{
    PendingTaskResult, ProjectGitSettings, ProjectId, RemoveWorktreeOutcome, SessionFailure,
    SessionId, WorktreeListOutcome, WorktreeStartSpec, WorktreeStatus, WorktreeSummary,
};
use koru_workspace_host::app::Wake;

use self::dialog::{AgentOption, ProjectGitSettingsDialog};
use self::header::{SessionHeaderMode, WorktreeHeaderData};
use self::home::StartSurface;
use self::refresh::RefreshCoordinator;
use self::remove::RemoveWorktreeDialog;
use self::sessions::{
    KoruChatCandidate, SessionDiscoveryStats, WorktreeSessionItem, discover_worktree_sessions,
};
use self::start_agent::{
    AgentStartChoices, AiGatewayPort, ChatSnapshot, StartAgentOutcome, WorktreeHostPort,
    send_pending_task_manually, start_agent,
};

/// Launch preferences carried across an async `CreateWorktree` call from the
/// simplified **New worktree** page.
#[derive(Clone, Debug)]
pub struct PendingWorktreeLaunch {
    pub start_in: home::StartSurface,
    pub agent: Option<AgentOption>,
}

/// Tracked Setup terminal waiting to exit 0 (auto-start agent) or non-zero
/// (*Setup failed* + *Start agent anyway*, C7, §7).
#[derive(Clone, Debug)]
pub struct PendingSetup {
    pub project_id: ProjectId,
    pub worktree: WorktreeSummary,
    pub failed_exit_code: Option<i32>,
    pub launch: Option<PendingWorktreeLaunch>,
}

/// Result delivered from the background *Start agent* worker thread.
#[derive(Clone, Debug)]
pub struct StartAgentFinished {
    pub project_id: ProjectId,
    pub worktree_path: String,
    pub outcome: StartAgentOutcome,
}

/// Result delivered from the background manual *Send task* thread.
#[derive(Clone, Debug)]
pub struct ManualSendFinished {
    pub chat_id: String,
    pub worktree_path: String,
    pub result: Result<(), String>,
}

/// How long cached discovered worktree sessions stay fresh before triggering a
/// background refresh on the next click.
pub const WORKTREE_SESSIONS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// Cached non-live sessions discovered for one worktree.
#[derive(Clone, Debug)]
pub struct CachedWorktreeSessions {
    pub items: Vec<WorktreeSessionItem>,
    pub collected_at: Instant,
}

/// Result delivered from the background worktree session discovery worker.
#[derive(Clone, Debug)]
pub struct SessionDiscoveryFinished {
    pub worktree_path: String,
    pub items: Vec<WorktreeSessionItem>,
    pub stats: SessionDiscoveryStats,
}

/// Result delivered from the background *Create project* flow from `CodeHomeView`.
#[derive(Clone, Debug)]
pub struct HomeCreateFinished {
    pub project_id: ProjectId,
    pub project_name: String,
    pub folder: PathBuf,
    pub start_in: StartSurface,
    pub agent: Option<AgentOption>,
    pub chat_id: Option<String>,
    pub error: Option<String>,
}

/// Window-owned state for Koru Code, held by `MainView`.
pub struct CodeState {
    pub worktrees: HashMap<ProjectId, WorktreeListOutcome>,
    pub statuses: HashMap<String, WorktreeStatus>,
    pub project_settings: HashMap<ProjectId, ProjectGitSettings>,
    pub refresh: RefreshCoordinator,
    pub fetch_fallback_paths: HashSet<String>,
    pub pending_setups: HashMap<SessionId, PendingSetup>,
    pub pending_manual_tasks: HashMap<String, (ProjectId, String, String)>, // chat_id -> (project, path, task)
    /// Chats directly associated with a Code project folder (for projects
    /// created from `CodeHome` or switched from Terminal → Chat, including
    /// non-Git folders and before `ListWorktrees` links `koru.chat`).
    pub project_chats: HashMap<String, (ProjectId, String)>,
    /// Preferred agent id per project (e.g. `"agent-codex"`, `"agent-claude"`),
    /// used when launching the project's terminal CLI or switching Chat → Terminal.
    pub project_agents: HashMap<ProjectId, String>,
    /// Cached GitHub HTTPS repository URL per project `(root_path, Option<url>)`,
    /// resolved lazily from `.git/config` so drawing never hits disk.
    pub project_github_urls: HashMap<ProjectId, (String, Option<String>)>,
    /// Whether the right-hand Files explorer pane is shown on Code session tabs.
    pub files_pane_open: bool,
    /// User-resized width of the right-hand Files explorer pane.
    pub files_pane_width: f32,
    pub row_errors: HashMap<String, String>,
    pub remove_dialog: Option<RemoveWorktreeDialog>,
    pub settings_dialog: Option<ProjectGitSettingsDialog>,
    /// Per-worktree (normalized path) cache of discovered sessions (Koru chats +
    /// external CLI sessions) so reopening a worktree's picker is instant.
    pub worktree_sessions_cache: HashMap<String, CachedWorktreeSessions>,
    /// Map of live Koru terminal `SessionId`s that were launched to resume an
    /// external CLI `(ProfileLabel, session_id)`, so the session picker still
    /// hides them even if the tab is closed (detached) while the process runs.
    pub resumed_external_sessions:
        HashMap<koru_session_protocol::SessionId, (koru_session_profiles::ProfileLabel, String)>,
    /// Standalone request ids mapped to what triggered them.
    pub pending_create_req: Option<u64>,
    pub pending_create_launch: Option<PendingWorktreeLaunch>,
    pub pending_check_req: Option<u64>,
    pub pending_remove_req: Option<u64>,
    pub pending_settings_req: Option<(u64, ProjectId, String)>,
    pub pending_rename_worktree: Option<String>,
    start_agent_rx: Option<mpsc::Receiver<StartAgentFinished>>,
    manual_send_rx: Option<mpsc::Receiver<ManualSendFinished>>,
    home_create_rx: Option<mpsc::Receiver<HomeCreateFinished>>,
    session_discovery_rx: Option<mpsc::Receiver<SessionDiscoveryFinished>>,
}

impl Default for CodeState {
    fn default() -> Self {
        Self {
            worktrees: HashMap::new(),
            statuses: HashMap::new(),
            project_settings: HashMap::new(),
            refresh: RefreshCoordinator::new(),
            fetch_fallback_paths: HashSet::new(),
            pending_setups: HashMap::new(),
            pending_manual_tasks: HashMap::new(),
            project_chats: HashMap::new(),
            project_agents: HashMap::new(),
            project_github_urls: HashMap::new(),
            files_pane_open: true,
            files_pane_width: files_pane::FILES_PANE_WIDTH,
            row_errors: HashMap::new(),
            remove_dialog: None,
            settings_dialog: None,
            worktree_sessions_cache: HashMap::new(),
            resumed_external_sessions: HashMap::new(),
            pending_create_req: None,
            pending_create_launch: None,
            pending_check_req: None,
            pending_remove_req: None,
            pending_settings_req: None,
            pending_rename_worktree: None,
            start_agent_rx: None,
            manual_send_rx: None,
            home_create_rx: None,
            session_discovery_rx: None,
        }
    }
}

impl CodeState {
    /// Drop cached per-project state and modals for projects removed from the
    /// session host's registry. Returns true if anything changed.
    pub fn prune_deleted_projects(&mut self, live: &HashSet<ProjectId>) -> bool {
        let mut changed = false;
        let before = self.worktrees.len();
        self.worktrees.retain(|pid, _| live.contains(pid));
        changed |= self.worktrees.len() != before;

        let before = self.project_settings.len();
        self.project_settings.retain(|pid, _| live.contains(pid));
        changed |= self.project_settings.len() != before;

        let before = self.project_agents.len();
        self.project_agents.retain(|pid, _| live.contains(pid));
        changed |= self.project_agents.len() != before;

        let before = self.project_github_urls.len();
        self.project_github_urls.retain(|pid, _| live.contains(pid));
        changed |= self.project_github_urls.len() != before;

        let before = self.project_chats.len();
        self.project_chats.retain(|_, (pid, _)| live.contains(pid));
        changed |= self.project_chats.len() != before;

        if self
            .remove_dialog
            .as_ref()
            .is_some_and(|d| !live.contains(&d.project_id))
        {
            self.remove_dialog = None;
            changed = true;
        }
        if self
            .settings_dialog
            .as_ref()
            .is_some_and(|d| !live.contains(&d.project_id))
        {
            self.settings_dialog = None;
            changed = true;
        }
        changed
    }

    /// Cached GitHub repository URL (`https://github.com/<owner>/<repo>`) for
    /// `project_id` rooted at `root`. Reads `.git/config` at most once per
    /// `(project_id, root)` pair and never touches disk in unit tests.
    pub fn resolve_project_github_url(
        &mut self,
        project_id: ProjectId,
        root: Option<&str>,
    ) -> Option<String> {
        let root = root.filter(|r| !r.trim().is_empty())?;
        if let Some((cached_root, url)) = self.project_github_urls.get(&project_id)
            && cached_root == root
        {
            return url.clone();
        }
        let resolved = if cfg!(test) {
            None
        } else {
            read_github_url_from_repo_dir(std::path::Path::new(root))
        };
        self.project_github_urls
            .insert(project_id, (root.to_owned(), resolved.clone()));
        resolved
    }

    /// Start a bounded refresh across all visible Git-candidate projects (§5).
    pub fn trigger_refresh(&mut self, sender: &InteractionSender, project_ids: &[ProjectId]) {
        if self.refresh.trigger().is_none() {
            return;
        }
        if project_ids.is_empty() {
            let _ = self.refresh.finish_if_empty(Instant::now());
            return;
        }
        for &project in project_ids {
            let req_id = self.refresh.alloc_request_id();
            sender.code_request(req_id, CodeRequest::ListWorktrees { project });
        }
    }

    /// Dispatch a `CreateWorktree` request.
    pub fn submit_create(
        &mut self,
        sender: &InteractionSender,
        project: ProjectId,
        name: String,
        base: String,
        folder: Option<String>,
        start: Option<WorktreeStartSpec>,
    ) {
        let req_id = self.refresh.alloc_standalone_id();
        self.pending_create_req = Some(req_id);
        sender.code_request(
            req_id,
            CodeRequest::CreateWorktree {
                project,
                name,
                base,
                folder,
                start,
            },
        );
    }

    /// Dispatch a read-only `CheckRemoval` request and open the Remove dialog in loading state.
    pub fn open_remove_dialog(
        &mut self,
        sender: &InteractionSender,
        project: ProjectId,
        worktree_name: String,
        worktree_path: String,
    ) {
        self.remove_dialog = Some(RemoveWorktreeDialog::loading(
            project,
            worktree_name,
            worktree_path.clone(),
        ));
        let req_id = self.refresh.alloc_standalone_id();
        self.pending_check_req = Some(req_id);
        sender.code_request(
            req_id,
            CodeRequest::CheckRemoval {
                project,
                path: worktree_path,
            },
        );
    }

    /// Dispatch `RemoveWorktree` after the person confirms in the Remove dialog.
    pub fn submit_remove(
        &mut self,
        sender: &InteractionSender,
        project: ProjectId,
        path: String,
        anyway: bool,
        delete_branch: bool,
    ) {
        let req_id = self.refresh.alloc_standalone_id();
        self.pending_remove_req = Some(req_id);
        sender.code_request(
            req_id,
            CodeRequest::RemoveWorktree {
                project,
                path,
                anyway,
                delete_branch,
            },
        );
    }

    /// Request project Git settings before opening the settings dialog.
    pub fn request_project_settings(
        &mut self,
        sender: &InteractionSender,
        project: ProjectId,
        project_name: String,
    ) {
        let req_id = self.refresh.alloc_standalone_id();
        self.pending_settings_req = Some((req_id, project, project_name));
        sender.code_request(req_id, CodeRequest::ProjectGitSettings { project });
    }

    /// Persist project Git settings.
    pub fn save_project_settings(
        &mut self,
        sender: &InteractionSender,
        project: ProjectId,
        settings: ProjectGitSettings,
    ) {
        self.project_settings.insert(project, settings.clone());
        let req_id = self.refresh.alloc_standalone_id();
        sender.code_request(
            req_id,
            CodeRequest::SetProjectGitSettings { project, settings },
        );
    }

    /// Spawn the off-thread 5-step **Start agent** custody flow (§7).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_start_agent(
        &mut self,
        project_id: ProjectId,
        worktree: WorktreeSummary,
        window_profile: String,
        window_choices: AgentStartChoices,
        gateway: koru_api_client::Client,
        root: Option<PathBuf>,
        wake: Option<winit::event_loop::EventLoopProxy<Wake>>,
    ) {
        let (tx, rx) = mpsc::channel();
        self.start_agent_rx = Some(rx);
        let path_for_result = worktree.path.clone();
        std::thread::Builder::new()
            .name("koru-code-start-agent".into())
            .spawn(move || {
                let ai = RealAiGatewayPort { client: gateway };
                let host = RealWorktreeHostPort { root };
                let outcome = start_agent(
                    project_id,
                    &worktree,
                    &window_profile,
                    &window_choices,
                    || ChatId::new().to_string(),
                    &ai,
                    &host,
                    platform_case_insensitive(),
                );
                let _ = tx.send(StartAgentFinished {
                    project_id,
                    worktree_path: path_for_result,
                    outcome,
                });
                if let Some(proxy) = wake {
                    let _ = proxy.send_event(Wake::Session);
                }
            })
            .ok();
    }

    /// Spawn manual send for *Send task* button when chat already had other messages.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_manual_send(
        &mut self,
        project_id: ProjectId,
        worktree_path: String,
        chat_id: String,
        task: String,
        gateway: koru_api_client::Client,
        root: Option<PathBuf>,
        wake: Option<winit::event_loop::EventLoopProxy<Wake>>,
    ) {
        let (tx, rx) = mpsc::channel();
        self.manual_send_rx = Some(rx);
        std::thread::Builder::new()
            .name("koru-code-send-task".into())
            .spawn(move || {
                let ai = RealAiGatewayPort { client: gateway };
                let host = RealWorktreeHostPort { root };
                let result = send_pending_task_manually(
                    project_id,
                    &worktree_path,
                    &chat_id,
                    &task,
                    &ai,
                    &host,
                );
                let _ = tx.send(ManualSendFinished {
                    chat_id,
                    worktree_path,
                    result,
                });
                if let Some(proxy) = wake {
                    let _ = proxy.send_event(Wake::Session);
                }
            })
            .ok();
    }

    /// Spawn off-thread project folder creation (+ `git init` when `create_new_folder`)
    /// and optional initial AI chat creation for [`home::CodeHomeView`].
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_home_create(
        &mut self,
        project_id: ProjectId,
        project_name: String,
        folder: PathBuf,
        create_new_folder: bool,
        task: Option<String>,
        agent: Option<AgentOption>,
        start_in: StartSurface,
        window_profile: String,
        gateway: Option<koru_api_client::Client>,
        wake: Option<winit::event_loop::EventLoopProxy<Wake>>,
    ) {
        let (tx, rx) = mpsc::channel();
        self.home_create_rx = Some(rx);
        std::thread::Builder::new()
            .name("koru-code-home-create".into())
            .spawn(move || {
                let mut error: Option<String> = None;
                let mut chat_id: Option<String> = None;

                if create_new_folder {
                    if let Err(err) = std::fs::create_dir_all(&folder) {
                        error = Some(format!("Could not create folder: {err}"));
                    } else if !folder.join(".git").exists() {
                        // Best-effort `git init`; failure does not block project creation.
                        let mut cmd = std::process::Command::new("git");
                        cmd.arg("init").current_dir(&folder);
                        #[cfg(windows)]
                        {
                            use std::os::windows::process::CommandExt;
                            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                            cmd.creation_flags(CREATE_NO_WINDOW);
                        }
                        let _ = cmd.output();
                    }
                } else if !folder.is_dir() {
                    error = Some(format!("Folder does not exist: {}", folder.display()));
                }

                // Only persist a chat eagerly when an initial task prompt is
                // being sent immediately; otherwise `MainView` opens a stand-in
                // (unmade) chat that writes nothing to `ai.db` until the first
                // message is sent.
                let initial_task = task.as_deref().map(str::trim).filter(|t| !t.is_empty());
                if error.is_none()
                    && start_in == StartSurface::Chat
                    && let Some(task_text) = initial_task
                    && let Some(client) = gateway
                {
                    let ai = RealAiGatewayPort { client };
                    let cid = ChatId::new().to_string();
                    let picked = agent.clone().unwrap_or(AgentOption {
                        id: "agent-claude".to_owned(),
                        label: "Claude".to_owned(),
                        model: "default".to_owned(),
                        mode: String::new(),
                        ready: true,
                        readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
                        reasoning: ReasoningChoice::Default,
                        fast: None,
                    });
                    let folder_str = folder.to_string_lossy().into_owned();
                    match ai.create_chat_with_reasoning(
                        &cid,
                        &project_name,
                        &window_profile,
                        &picked.id,
                        &picked.model,
                        picked.reasoning,
                    ) {
                        Ok(_) => {
                            let _ = ai.set_chat_folder(&cid, &folder_str);
                            let mode_opt =
                                (!picked.mode.is_empty()).then_some(picked.mode.as_str());
                            if mode_opt.is_some() || picked.fast.is_some() {
                                let _ = ai.set_chat_agent_settings(&cid, mode_opt, picked.fast);
                            }
                            let _ = ai.send_message(&cid, task_text);
                            chat_id = Some(cid);
                        }
                        Err(err) => {
                            error = Some(format!("Could not start agent chat: {err}"));
                        }
                    }
                }

                let _ = tx.send(HomeCreateFinished {
                    project_id,
                    project_name,
                    folder,
                    start_in,
                    agent,
                    chat_id,
                    error,
                });
                if let Some(proxy) = wake {
                    let _ = proxy.send_event(Wake::Session);
                }
            })
            .ok();
    }

    pub fn poll_home_create(&mut self) -> Option<HomeCreateFinished> {
        let rx = self.home_create_rx.as_ref()?;
        match rx.try_recv() {
            Ok(finished) => {
                self.home_create_rx = None;
                Some(finished)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.home_create_rx = None;
                None
            }
        }
    }

    /// Read cached discovered sessions for `worktree_path`, returning
    /// `(items, is_fresh, age_ms)` when present.
    pub fn cached_worktree_sessions(
        &self,
        worktree_path: &str,
    ) -> Option<(Vec<WorktreeSessionItem>, bool, u128)> {
        let key = normalize_path_for_compare(worktree_path, platform_case_insensitive());
        let entry = self.worktree_sessions_cache.get(&key)?;
        let age = entry.collected_at.elapsed();
        Some((
            entry.items.clone(),
            age < WORKTREE_SESSIONS_CACHE_TTL,
            age.as_millis(),
        ))
    }

    /// Store discovered non-live sessions for `worktree_path` in the per-worktree cache.
    pub fn cache_worktree_sessions(&mut self, worktree_path: &str, items: &[WorktreeSessionItem]) {
        let key = normalize_path_for_compare(worktree_path, platform_case_insensitive());
        let cached: Vec<WorktreeSessionItem> =
            items.iter().filter(|item| !item.is_live).cloned().collect();
        self.worktree_sessions_cache.insert(
            key,
            CachedWorktreeSessions {
                items: cached,
                collected_at: Instant::now(),
            },
        );
    }

    /// Drop cached sessions for `worktree_path` (e.g. after starting or resuming a session).
    pub fn invalidate_worktree_sessions(&mut self, worktree_path: &str) {
        let key = normalize_path_for_compare(worktree_path, platform_case_insensitive());
        self.worktree_sessions_cache.remove(&key);
    }

    pub fn spawn_session_discovery(
        &mut self,
        worktree_path: String,
        live_sessions: Vec<WorktreeSessionItem>,
        koru_chats: Vec<KoruChatCandidate>,
        gateway: Option<koru_api_client::Client>,
        wake: Option<winit::event_loop::EventLoopProxy<Wake>>,
    ) {
        let (tx, rx) = mpsc::channel();
        self.session_discovery_rx = Some(rx);
        let _ = std::thread::Builder::new()
            .name("koru-code-sessions".into())
            .spawn(move || {
                let (items, stats) =
                    discover_worktree_sessions(&worktree_path, live_sessions, koru_chats, gateway);
                let _ = tx.send(SessionDiscoveryFinished {
                    worktree_path,
                    items,
                    stats,
                });
                if let Some(proxy) = wake {
                    let _ = proxy.send_event(Wake::Session);
                }
            });
    }

    pub fn session_discovery_in_flight(&self) -> bool {
        self.session_discovery_rx.is_some()
    }

    pub fn poll_session_discovery(&mut self) -> Option<SessionDiscoveryFinished> {
        let rx = self.session_discovery_rx.as_ref()?;
        match rx.try_recv() {
            Ok(finished) => {
                self.session_discovery_rx = None;
                Some(finished)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.session_discovery_rx = None;
                None
            }
        }
    }

    pub fn poll_start_agent(&mut self) -> Option<StartAgentFinished> {
        let rx = self.start_agent_rx.as_ref()?;
        match rx.try_recv() {
            Ok(finished) => {
                self.start_agent_rx = None;
                Some(finished)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.start_agent_rx = None;
                None
            }
        }
    }

    pub fn poll_manual_send(&mut self) -> Option<ManualSendFinished> {
        let rx = self.manual_send_rx.as_ref()?;
        match rx.try_recv() {
            Ok(finished) => {
                self.manual_send_rx = None;
                Some(finished)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.manual_send_rx = None;
                None
            }
        }
    }

    /// Return `(ProjectId, folder_path)` if `chat_id` is linked to a project
    /// worktree or non-Git project folder.
    pub fn project_and_folder_for_chat(&self, chat_id: &str) -> Option<(ProjectId, String)> {
        for (&project_id, outcome) in &self.worktrees {
            let WorktreeListOutcome::Worktrees { worktrees, .. } = outcome else {
                continue;
            };
            for wt in worktrees {
                if wt.koru.as_ref().and_then(|k| k.chat.as_deref()) == Some(chat_id) {
                    return Some((project_id, wt.path.clone()));
                }
            }
        }
        self.project_chats.get(chat_id).cloned()
    }

    /// Find the session header data for a chat tab, if that chat belongs to any
    /// worktree's recorded chat (C1, §5) or a Koru Code project folder.
    pub fn header_for_chat(
        &self,
        chat_id: &str,
        project_name_of: impl Fn(ProjectId) -> Option<String>,
    ) -> Option<WorktreeHeaderData> {
        let ci = platform_case_insensitive();
        for (&project_id, outcome) in &self.worktrees {
            let WorktreeListOutcome::Worktrees { worktrees, .. } = outcome else {
                continue;
            };
            for wt in worktrees {
                if wt.koru.as_ref().and_then(|k| k.chat.as_deref()) == Some(chat_id) {
                    let norm = normalize_path_for_compare(&wt.path, ci);
                    let status = self.statuses.get(&norm).cloned();
                    let fetch_failed = self.fetch_fallback_paths.contains(&norm);
                    let pending_manual_task = self
                        .pending_manual_tasks
                        .get(chat_id)
                        .map(|(_, _, task)| task.clone());
                    let project_name =
                        project_name_of(project_id).unwrap_or_else(|| "Project".to_owned());
                    return Some(WorktreeHeaderData {
                        mode: SessionHeaderMode::Chat,
                        project_id,
                        project_name,
                        session_name: wt.name.clone(),
                        folder_path: wt.path.clone(),
                        worktree: Some(wt.clone()),
                        status,
                        fetch_failed,
                        pending_manual_task,
                        files_pane_open: self.files_pane_open,
                    });
                }
            }
        }

        if let Some((project_id, folder_path)) = self.project_chats.get(chat_id) {
            let project_name = project_name_of(*project_id).unwrap_or_else(|| "Project".to_owned());
            let wt = self.find_worktree(*project_id, folder_path).cloned();
            let norm = normalize_path_for_compare(folder_path, ci);
            let status = self.statuses.get(&norm).cloned();
            let fetch_failed = self.fetch_fallback_paths.contains(&norm);
            let session_name = wt
                .as_ref()
                .map(|w| w.name.clone())
                .unwrap_or_else(|| project_name.clone());
            return Some(WorktreeHeaderData {
                mode: SessionHeaderMode::Chat,
                project_id: *project_id,
                project_name,
                session_name,
                folder_path: folder_path.clone(),
                worktree: wt,
                status,
                fetch_failed,
                pending_manual_task: None,
                files_pane_open: self.files_pane_open,
            });
        }
        None
    }

    /// Build session header data for a terminal tab belonging to a project folder.
    pub fn header_for_session(
        &self,
        project_id: ProjectId,
        project_name: String,
        folder_path: &str,
    ) -> WorktreeHeaderData {
        let ci = platform_case_insensitive();
        let wt = self.find_worktree(project_id, folder_path).cloned();
        let norm = normalize_path_for_compare(folder_path, ci);
        let status = self.statuses.get(&norm).cloned();
        let fetch_failed = self.fetch_fallback_paths.contains(&norm);
        let session_name = wt
            .as_ref()
            .map(|w| w.name.clone())
            .unwrap_or_else(|| project_name.clone());
        WorktreeHeaderData {
            mode: SessionHeaderMode::Terminal,
            project_id,
            project_name,
            session_name,
            folder_path: folder_path.to_owned(),
            worktree: wt,
            status,
            fetch_failed,
            pending_manual_task: None,
            files_pane_open: self.files_pane_open,
        }
    }

    /// Find a worktree summary by project and path.
    pub fn find_worktree(&self, project: ProjectId, path: &str) -> Option<&WorktreeSummary> {
        let ci = platform_case_insensitive();
        let WorktreeListOutcome::Worktrees { worktrees, .. } = self.worktrees.get(&project)? else {
            return None;
        };
        worktrees.iter().find(|w| paths_equal(&w.path, path, ci))
    }

    /// Handle an incoming `BackendEvent::Code` response. Returns a follow-up action
    /// the container (`MainView`) should take.
    pub fn handle_code_event(
        &mut self,
        request_id: u64,
        result: Result<CodeResponse, SessionFailure>,
        sender: Option<&InteractionSender>,
        known_projects: &[ProjectId],
    ) -> CodeEventAction {
        // Check standalone mutation requests first.
        if self.pending_create_req == Some(request_id) {
            self.pending_create_req = None;
            let launch = self.pending_create_launch.take();
            match result {
                Ok(CodeResponse::WorktreeCreated { project, created }) => {
                    let norm = normalize_path_for_compare(
                        &created.worktree.path,
                        platform_case_insensitive(),
                    );
                    if created.fetch_failed {
                        self.fetch_fallback_paths.insert(norm);
                    }
                    if let Some(setup) = created.setup_session.clone() {
                        self.pending_setups.insert(
                            setup.id,
                            PendingSetup {
                                project_id: project,
                                worktree: created.worktree.clone(),
                                failed_exit_code: None,
                                launch,
                            },
                        );
                        return CodeEventAction::CreatedWithSetup {
                            setup_session_id: setup.id,
                        };
                    }
                    return CodeEventAction::CreatedReadyToStart {
                        project_id: project,
                        worktree: created.worktree,
                        launch,
                    };
                }
                Err(failure) => {
                    return CodeEventAction::CreateFailed {
                        message: failure.message,
                    };
                }
                _ => return CodeEventAction::None,
            }
        }

        if self.pending_check_req == Some(request_id) {
            self.pending_check_req = None;
            match result {
                Ok(CodeResponse::RemovalCheck { check, .. }) => {
                    if let Some(dlg) = self.remove_dialog.as_mut() {
                        dlg.apply_check(check);
                    }
                    return CodeEventAction::Redraw;
                }
                Err(failure) => {
                    if let Some(dlg) = self.remove_dialog.as_mut() {
                        dlg.apply_failure(failure.message, false);
                    }
                    return CodeEventAction::Redraw;
                }
                _ => return CodeEventAction::None,
            }
        }

        if self.pending_remove_req == Some(request_id) {
            self.pending_remove_req = None;
            match result {
                Ok(CodeResponse::WorktreeRemoved { outcome, .. }) => match outcome {
                    RemoveWorktreeOutcome::Removed { .. } => {
                        self.remove_dialog = None;
                        return CodeEventAction::NeedsRefresh;
                    }
                    RemoveWorktreeOutcome::Refused { check } => {
                        if let Some(dlg) = self.remove_dialog.as_mut() {
                            dlg.apply_check(check);
                        }
                        return CodeEventAction::Redraw;
                    }
                    RemoveWorktreeOutcome::Failed {
                        message,
                        files_remain,
                    } => {
                        if let Some(dlg) = self.remove_dialog.as_mut() {
                            dlg.apply_failure(message, files_remain);
                        }
                        return CodeEventAction::NeedsRefresh;
                    }
                },
                Err(failure) => {
                    if let Some(dlg) = self.remove_dialog.as_mut() {
                        dlg.apply_failure(failure.message, false);
                    }
                    return CodeEventAction::Redraw;
                }
                _ => return CodeEventAction::None,
            }
        }

        if let Some((req_id, project, name)) = self.pending_settings_req.clone()
            && req_id == request_id
        {
            self.pending_settings_req = None;
            if let Ok(CodeResponse::ProjectGitSettings { settings, .. }) = result {
                self.project_settings.insert(project, settings.clone());
                return CodeEventAction::OpenProjectSettings {
                    project_id: project,
                    project_name: name,
                    settings,
                };
            }
            return CodeEventAction::None;
        }

        // Otherwise this is a refresh read (`ListWorktrees` or `WorktreeStatus`).
        let (accepted, follow_up) = self.refresh.finish_request(request_id, Instant::now());
        if !accepted {
            return CodeEventAction::None;
        }

        match result {
            Ok(CodeResponse::Worktrees { project, outcome }) => {
                if !RefreshCoordinator::project_is_known(project, known_projects) {
                    return if follow_up {
                        CodeEventAction::NeedsRefresh
                    } else {
                        CodeEventAction::None
                    };
                }
                // Queue on-demand status reads for each live worktree in this project.
                if let WorktreeListOutcome::Worktrees { ref worktrees, .. } = outcome
                    && let Some(sender) = sender
                {
                    for wt in worktrees {
                        if !wt.missing {
                            let status_id = self.refresh.alloc_request_id();
                            sender.code_request(
                                status_id,
                                CodeRequest::WorktreeStatus {
                                    project,
                                    path: wt.path.clone(),
                                },
                            );
                        }
                    }
                }
                self.worktrees.insert(project, outcome);
            }
            Ok(CodeResponse::WorktreeStatus {
                project,
                path,
                status,
            }) => {
                if RefreshCoordinator::project_is_known(project, known_projects) {
                    let norm = normalize_path_for_compare(&path, platform_case_insensitive());
                    self.statuses.insert(norm, status);
                }
            }
            _ => {}
        }

        if follow_up {
            CodeEventAction::NeedsRefresh
        } else {
            CodeEventAction::Redraw
        }
    }
}

/// Container-level action returned by [`CodeState::handle_code_event`].
#[derive(Clone, Debug)]
pub enum CodeEventAction {
    None,
    Redraw,
    NeedsRefresh,
    CreatedWithSetup {
        setup_session_id: SessionId,
    },
    CreatedReadyToStart {
        project_id: ProjectId,
        worktree: WorktreeSummary,
        launch: Option<PendingWorktreeLaunch>,
    },
    CreateFailed {
        message: String,
    },
    OpenProjectSettings {
        project_id: ProjectId,
        project_name: String,
        settings: ProjectGitSettings,
    },
}

// ---------------------------------------------------------------------------
// Production adapters for `Start agent`
// ---------------------------------------------------------------------------

struct RealAiGatewayPort {
    client: koru_api_client::Client,
}

impl RealAiGatewayPort {
    fn create_chat_with_reasoning(
        &self,
        chat_id: &str,
        title: &str,
        profile: &str,
        agent: &str,
        model: &str,
        reasoning: ReasoningChoice,
    ) -> Result<ChatSnapshot, String> {
        let id = ChatId::parse(chat_id).ok_or_else(|| format!("invalid chat id: {chat_id}"))?;
        let profile_id = ProfileId::parse(profile);
        let provider = parse_agent_provider(agent);
        let req = CreateChatRequest {
            chat_id: id,
            title: title.to_owned(),
            model: ModelSelection {
                provider,
                requested_model: model.to_owned(),
                default_reasoning: reasoning,
            },
            profile_id,
        };
        let resp = self
            .client
            .ai()
            .create_chat(&req)
            .map_err(|e| format!("{}: {}", e.code, e.message))?;
        Ok(ChatSnapshot {
            chat_id: resp.chat.id.to_string(),
            title: resp.chat.title,
            agent_working_folder: resp.chat.agent_working_folder,
            agent_mode: resp.chat.agent_mode,
            user_messages: Vec::new(),
            total_messages: 0,
        })
    }

    fn set_chat_agent_settings(
        &self,
        chat_id: &str,
        mode: Option<&str>,
        fast: Option<bool>,
    ) -> Result<(), String> {
        let id = ChatId::parse(chat_id).ok_or_else(|| format!("invalid chat id: {chat_id}"))?;
        self.client
            .ai()
            .update_chat_agent_settings(
                id,
                &UpdateChatAgentSettingsRequest {
                    mode: mode.map(str::to_owned),
                    fast,
                },
            )
            .map(|_| ())
            .map_err(|e| format!("{}: {}", e.code, e.message))
    }
}

impl AiGatewayPort for RealAiGatewayPort {
    fn read_chat(&self, chat_id: &str) -> Result<Option<ChatSnapshot>, String> {
        let id = ChatId::parse(chat_id).ok_or_else(|| format!("invalid chat id: {chat_id}"))?;
        match self.client.ai().read_chat(id) {
            Ok(transcript) => {
                let user_messages = transcript
                    .messages
                    .iter()
                    .filter(|m| m.role == ChatRole::User)
                    .map(|m| m.markdown.clone())
                    .collect();
                Ok(Some(ChatSnapshot {
                    chat_id: transcript.chat.id.to_string(),
                    title: transcript.chat.title,
                    agent_working_folder: transcript.chat.agent_working_folder,
                    agent_mode: transcript.chat.agent_mode,
                    user_messages,
                    total_messages: transcript.messages.len(),
                }))
            }
            Err(err) => {
                let msg = format!("{}: {}", err.code, err.message);
                if err.code.contains("not_found")
                    || msg.contains("404")
                    || msg.to_ascii_lowercase().contains("not found")
                {
                    Ok(None)
                } else {
                    Err(msg)
                }
            }
        }
    }

    fn create_chat(
        &self,
        chat_id: &str,
        title: &str,
        profile: &str,
        agent: &str,
        model: &str,
    ) -> Result<ChatSnapshot, String> {
        let id = ChatId::parse(chat_id).ok_or_else(|| format!("invalid chat id: {chat_id}"))?;
        let profile_id = ProfileId::parse(profile);
        let provider = parse_agent_provider(agent);
        let req = CreateChatRequest {
            chat_id: id,
            title: title.to_owned(),
            model: ModelSelection {
                provider,
                requested_model: model.to_owned(),
                default_reasoning: ReasoningChoice::Default,
            },
            profile_id,
        };
        let resp = self
            .client
            .ai()
            .create_chat(&req)
            .map_err(|e| format!("{}: {}", e.code, e.message))?;
        Ok(ChatSnapshot {
            chat_id: resp.chat.id.to_string(),
            title: resp.chat.title,
            agent_working_folder: resp.chat.agent_working_folder,
            agent_mode: resp.chat.agent_mode,
            user_messages: Vec::new(),
            total_messages: 0,
        })
    }

    fn set_chat_folder(&self, chat_id: &str, folder: &str) -> Result<(), String> {
        let id = ChatId::parse(chat_id).ok_or_else(|| format!("invalid chat id: {chat_id}"))?;
        self.client
            .ai()
            .update_chat_folder(
                id,
                &UpdateChatFolderRequest {
                    folder: Some(folder.to_owned()),
                },
            )
            .map(|_| ())
            .map_err(|e| format!("{}: {}", e.code, e.message))
    }

    fn set_chat_mode(&self, chat_id: &str, mode: &str) -> Result<(), String> {
        let id = ChatId::parse(chat_id).ok_or_else(|| format!("invalid chat id: {chat_id}"))?;
        self.client
            .ai()
            .update_chat_agent_settings(
                id,
                &UpdateChatAgentSettingsRequest {
                    mode: Some(mode.to_owned()),
                    fast: None,
                },
            )
            .map(|_| ())
            .map_err(|e| format!("{}: {}", e.code, e.message))
    }

    fn send_message(&self, chat_id: &str, text: &str) -> Result<(), String> {
        let id = ChatId::parse(chat_id).ok_or_else(|| format!("invalid chat id: {chat_id}"))?;
        let req = SendTurnRequest {
            mini_app_host: None,
            mini_app_refinement: None,
            operation_id: uuid::Uuid::new_v4(),
            chat_id: id,
            surface: AiSurface::Standalone,
            markdown: text.to_owned(),
            explicit_refs: Vec::new(),
            reasoning_override: None,
            web_search: false,
            system_prompt_override: None,
            replace_pinned_documents: false,
            attachment_ids: Vec::new(),
            answers: None,
            skills: Vec::new(),
            destination_workspace: None,
        };
        // `send_turn` returns once the chat accepted the user message into its
        // history (TECHNICAL.final §7: *Delivered* means accepted into history).
        let _stream = self
            .client
            .ai()
            .send_turn(&req)
            .map_err(|e| format!("{}: {}", e.code, e.message))?;
        Ok(())
    }
}

struct RealWorktreeHostPort {
    root: Option<PathBuf>,
}

impl WorktreeHostPort for RealWorktreeHostPort {
    fn pending_task(&self, project: ProjectId, path: &str) -> Result<PendingTaskResult, String> {
        match code_call_blocking(
            self.root.as_deref(),
            CodeRequest::PendingTask {
                project,
                path: path.to_owned(),
            },
        ) {
            Ok(CodeResponse::PendingTask { result, .. }) => Ok(result),
            Ok(_) => Err("unexpected response from session host".to_owned()),
            Err(err) => Err(err.message),
        }
    }

    fn task_delivered(&self, project: ProjectId, path: &str) -> Result<(), String> {
        code_call_blocking(
            self.root.as_deref(),
            CodeRequest::TaskDelivered {
                project,
                path: path.to_owned(),
            },
        )
        .map(|_| ())
        .map_err(|err| err.message)
    }

    fn set_worktree_chat(
        &self,
        project: ProjectId,
        path: &str,
        chat: &str,
        profile: &str,
        agent: &str,
        model: &str,
        mode: &str,
    ) -> Result<(), String> {
        code_call_blocking(
            self.root.as_deref(),
            CodeRequest::SetWorktreeChat {
                project,
                path: path.to_owned(),
                chat: chat.to_owned(),
                profile: profile.to_owned(),
                agent: agent.to_owned(),
                model: model.to_owned(),
                mode: mode.to_owned(),
            },
        )
        .map(|_| ())
        .map_err(|err| err.message)
    }
}

fn parse_agent_provider(agent: &str) -> AiProviderId {
    AiProviderId::parse(agent)
        .unwrap_or_else(|_| AiProviderId::parse("agent-claude").expect("valid provider token"))
}
