// SPDX-License-Identifier: MPL-2.0

//! Unit tests on fixed inputs for the Koru Projects window module (TECHNICAL.final §13):
//! - projection (most-specific session placement, run sessions, chat-origin hidden,
//!   Not started, Task unreadable, unknown as dashes, binary not_measured);
//! - Start agent (every custody scenario in §13);
//! - refresh (single in-flight + single follow-up + stale answers dropped).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Instant;

use koru_chats_ui::ChatStatus;
use koru_session_protocol::{
    AttentionState, BuiltInProfileKey, CapabilitySet, ChatOriginId, ControllerState, HandoverState,
    ManagedState, PendingTaskResult, ProcessState, ProjectId, ProjectSummary, SessionId,
    SessionMode, SessionOrigin, SessionProfileKey, SessionSummary, WorktreeBaseInfo,
    WorktreeBaseSource, WorktreeChanges, WorktreeHead, WorktreeKoruMeta, WorktreeListOutcome,
    WorktreeStatus, WorktreeSummary, WorktreeTaskState,
};

use super::projection::{
    ProjectedProjectBody, ProjectionInput, format_worktree_metrics, project_code,
};
use super::refresh::RefreshCoordinator;
use super::start_agent::{
    AgentStartChoices, AiGatewayPort, ChatSnapshot, StartAgentOutcome, WorktreeHostPort,
    send_pending_task_manually, start_agent,
};

fn sample_project(name: &str, root: &str) -> ProjectSummary {
    ProjectSummary {
        id: ProjectId::mint(),
        name: name.to_owned(),
        root_directory: Some(root.to_owned()),
        workspace_scope: None,
        created_at_ms: 1,
    }
}

fn sample_session(
    name: &str,
    project: Option<ProjectId>,
    cwd: Option<&str>,
    origin: SessionOrigin,
    managed: Option<ManagedState>,
) -> SessionSummary {
    use std::str::FromStr as _;
    SessionSummary {
        id: SessionId::mint(),
        parent_session_id: None,
        project_id: project,
        profile: SessionProfileKey::BuiltIn(BuiltInProfileKey::from_str("shell").unwrap()),
        display_name: name.to_owned(),
        working_directory: cwd.map(str::to_owned),
        mode: SessionMode::RawPty,
        process: ProcessState::Running,
        controller: ControllerState::Detached,
        managed,
        active_turn_id: None,
        attention: AttentionState::default(),
        pending_attachment_count: 0,
        handover: HandoverState::Idle,
        model: None,
        origin,
        raw_working: false,
        capabilities: CapabilitySet::default(),
        created_at_ms: 10,
    }
}

fn sample_worktree(
    name: &str,
    path: &str,
    home: bool,
    chat: Option<&str>,
    profile: Option<&str>,
    task: WorktreeTaskState,
) -> WorktreeSummary {
    WorktreeSummary {
        path: path.to_owned(),
        name: name.to_owned(),
        home,
        locked: false,
        missing: false,
        head: WorktreeHead::Branch {
            name: name.to_owned(),
        },
        koru: Some(WorktreeKoruMeta {
            created_ms: Some(100),
            base_ref: Some("origin/main".to_owned()),
            chat: chat.map(str::to_owned),
            profile: profile.map(str::to_owned),
            agent: Some("agent-claude".to_owned()),
            model: Some("sonnet".to_owned()),
            mode: Some("agent".to_owned()),
            task,
        }),
    }
}

#[test]
fn projection_places_sessions_most_specifically_hides_chat_and_run_sessions_and_shows_states() {
    let proj = sample_project("koru", "D:/repo");
    let wt_home = sample_worktree("main", "D:/repo", true, None, None, WorktreeTaskState::None);
    let feat_chat_id = ChatOriginId::mint();
    let feat_chat_str = feat_chat_id.to_string();
    let wt_feat = sample_worktree(
        "feat",
        "D:/repo/.wt/feat",
        false,
        Some(&feat_chat_str),
        Some("prof-a"),
        WorktreeTaskState::Pending,
    );
    let wt_bad = sample_worktree(
        "bad-task",
        "D:/repo/.wt/bad",
        false,
        Some("chat-bad"),
        Some("prof-a"),
        WorktreeTaskState::Unreadable,
    );

    let term_home = sample_session(
        "Home term",
        Some(proj.id),
        Some("D:/repo/crates"),
        SessionOrigin::Manual,
        None,
    );
    let term_feat = sample_session(
        "Feat term",
        Some(proj.id),
        Some(r"d:\repo\.wt\feat\src"),
        SessionOrigin::Manual,
        None,
    );
    let run_session = sample_session(
        "Run term",
        Some(proj.id),
        Some("D:/repo"),
        SessionOrigin::Manual,
        None,
    );
    let chat_session = sample_session(
        "Chat agent",
        Some(proj.id),
        Some("D:/repo/.wt/feat"),
        SessionOrigin::Chat {
            chat_id: feat_chat_id,
        },
        Some(ManagedState::WaitingForApproval),
    );
    let other_session = sample_session(
        "Unassigned",
        None,
        Some("C:/Users/me"),
        SessionOrigin::Manual,
        None,
    );

    let run_claimed = HashSet::from([run_session.id]);
    let known = HashSet::from([proj.id]);
    let worktrees_by_project = HashMap::from([(
        proj.id,
        WorktreeListOutcome::Worktrees {
            worktrees: vec![wt_home, wt_feat, wt_bad],
            branches: vec!["origin/main".to_owned()],
            default_base: Some("origin/main".to_owned()),
        },
    )]);
    let statuses = HashMap::from([(
        "d:/repo/.wt/feat".to_owned(),
        WorktreeStatus {
            read_at_ms: 500,
            base: Some(WorktreeBaseInfo {
                ref_name: "origin/main".to_owned(),
                source: WorktreeBaseSource::Recorded,
            }),
            changes: Some(WorktreeChanges {
                files: 2,
                added: 14,
                removed: 3,
                untracked: 0,
                not_measured: 1,
            }),
            unpushed: Some(2),
        },
    )]);
    let sessions = vec![
        term_home,
        term_feat,
        run_session,
        chat_session,
        other_session,
    ];
    let visible = vec![&proj];
    let chat_act = HashMap::new();
    let row_errors = HashMap::new();
    let profile_names = HashMap::from([("prof-a".to_owned(), "Work".to_owned())]);

    let projection = project_code(&ProjectionInput {
        visible_projects: &visible,
        all_known_project_ids: &known,
        worktrees_by_project: &worktrees_by_project,
        statuses_by_path: &statuses,
        sessions: &sessions,
        run_claimed_sessions: &run_claimed,
        chat_activity: &chat_act,
        row_errors: &row_errors,
        current_profile_id: Some("prof-a"),
        profile_names: &profile_names,
        case_insensitive: true,
    });

    assert_eq!(projection.other_sessions.len(), 1);
    assert_eq!(projection.other_sessions[0].display_name, "Unassigned");

    let ProjectedProjectBody::Worktrees(rows) = &projection.projects[0].body else {
        panic!("expected worktrees");
    };
    let home_row = rows.iter().find(|r| r.summary.home).unwrap();
    assert_eq!(home_row.sessions.len(), 1);
    assert_eq!(home_row.sessions[0].display_name, "Home term");

    let feat_row = rows.iter().find(|r| r.summary.name == "feat").unwrap();
    // Chat-origin session is hidden from child terminal rows, but drives `NeedsYou` status!
    assert_eq!(feat_row.sessions.len(), 1);
    assert_eq!(feat_row.sessions[0].display_name, "Feat term");
    assert_eq!(feat_row.agent_status, ChatStatus::NeedsYou);
    assert_eq!(feat_row.state_note.as_deref(), Some("Not started"));
    assert_eq!(feat_row.metrics_label, "+14 −3 · 1 binary · ↑2");

    let bad_row = rows.iter().find(|r| r.summary.name == "bad-task").unwrap();
    assert_eq!(bad_row.state_note.as_deref(), Some("Task unreadable"));
    // Unknown status is drawn as a dash, never 0 (C21).
    assert_eq!(bad_row.metrics_label, "—");
    assert_eq!(format_worktree_metrics(None), "—");
}

#[test]
fn worktree_discovery_has_a_single_slow_deadline_and_recovers_from_send_failure() {
    use super::refresh::Discovery;
    let mut refresh = RefreshCoordinator::new();
    refresh.set_visible(true);
    let project = ProjectId::mint();
    let now = Instant::now();
    refresh.schedule(project, true, now);
    let due = now + std::time::Duration::from_secs(5);
    assert_eq!(refresh.slow_deadline(), Some(due));
    refresh.mark_slow(due);
    assert_eq!(refresh.discovery[&project], Discovery::Slow(now));
    assert_eq!(refresh.slow_deadline(), None);
    refresh.dispatch(None);
    assert_eq!(refresh.discovery[&project], Discovery::Failed);
    assert!(!refresh.is_in_flight());
    refresh.schedule(project, true, due);
    assert_eq!(refresh.discovery[&project], Discovery::Loading(due));
    refresh.set_visible(false);
    assert!(refresh.discovery.is_empty());
}

#[test]
fn refresh_coordinator_coalesces_triggers_and_drops_stale_answers() {
    let mut rc = RefreshCoordinator::new();
    rc.set_visible(true);
    let now = Instant::now();

    assert!(rc.trigger().is_some());
    let req1 = rc.alloc_request_id();
    // Multiple triggers during in-flight read collapse into a single follow-up.
    assert!(rc.trigger().is_none());
    assert!(rc.trigger().is_none());

    // Older / unknown id is dropped.
    assert_eq!(rc.finish_request(999, now), (false, false));

    // Finishing req1 accepts and asks for exactly one follow-up.
    assert_eq!(rc.finish_request(req1, now), (true, true));
    assert!(!rc.is_in_flight());

    // Start follow-up, then close the view before it finishes: late reply must be dropped!
    assert!(rc.trigger().is_some());
    let req2 = rc.alloc_request_id();
    rc.set_visible(false);
    assert_eq!(rc.finish_request(req2, now), (false, false));
}

// ---------------------------------------------------------------------------
// Start agent tests (every §13 custody scenario)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct FakeAi {
    chats: Mutex<HashMap<String, ChatSnapshot>>,
    fail_folder: Mutex<bool>,
    fail_mode: Mutex<bool>,
    fail_send_after_recording: Mutex<bool>,
    sent_calls: Mutex<Vec<(String, String)>>,
    create_calls: Mutex<usize>,
}

impl AiGatewayPort for FakeAi {
    fn read_chat(&self, chat_id: &str) -> Result<Option<ChatSnapshot>, String> {
        Ok(self.chats.lock().unwrap().get(chat_id).cloned())
    }

    fn create_chat(
        &self,
        chat_id: &str,
        title: &str,
        _profile: &str,
        _agent: &str,
        _model: &str,
    ) -> Result<ChatSnapshot, String> {
        *self.create_calls.lock().unwrap() += 1;
        let snap = ChatSnapshot {
            chat_id: chat_id.to_owned(),
            title: title.to_owned(),
            agent_working_folder: None,
            agent_mode: None,
            user_messages: Vec::new(),
            total_messages: 0,
        };
        self.chats
            .lock()
            .unwrap()
            .insert(chat_id.to_owned(), snap.clone());
        Ok(snap)
    }

    fn set_chat_folder(&self, chat_id: &str, folder: &str) -> Result<(), String> {
        if *self.fail_folder.lock().unwrap() {
            return Err("folder setter failed".to_owned());
        }
        if let Some(c) = self.chats.lock().unwrap().get_mut(chat_id) {
            c.agent_working_folder = Some(folder.to_owned());
        }
        Ok(())
    }

    fn set_chat_mode(&self, chat_id: &str, mode: &str) -> Result<(), String> {
        if *self.fail_mode.lock().unwrap() {
            return Err("mode setter failed".to_owned());
        }
        if let Some(c) = self.chats.lock().unwrap().get_mut(chat_id) {
            c.agent_mode = Some(mode.to_owned());
        }
        Ok(())
    }

    fn send_message(&self, chat_id: &str, text: &str) -> Result<(), String> {
        self.sent_calls
            .lock()
            .unwrap()
            .push((chat_id.to_owned(), text.to_owned()));
        if let Some(c) = self.chats.lock().unwrap().get_mut(chat_id) {
            c.user_messages.push(text.to_owned());
            c.total_messages += 1;
        }
        if *self.fail_send_after_recording.lock().unwrap() {
            return Err("connection dropped after server stored message".to_owned());
        }
        Ok(())
    }
}

struct FakeHost {
    pending: Mutex<PendingTaskResult>,
    delivered_calls: Mutex<usize>,
    recorded: Mutex<Option<(String, String, String, String, String)>>,
}

impl Default for FakeHost {
    fn default() -> Self {
        Self {
            pending: Mutex::new(PendingTaskResult::None),
            delivered_calls: Mutex::new(0),
            recorded: Mutex::new(None),
        }
    }
}

impl FakeHost {
    fn with_task(task: &str) -> Self {
        Self {
            pending: Mutex::new(PendingTaskResult::Task {
                text: task.to_owned(),
            }),
            delivered_calls: Mutex::new(0),
            recorded: Mutex::new(None),
        }
    }

    fn empty() -> Self {
        Self {
            pending: Mutex::new(PendingTaskResult::None),
            delivered_calls: Mutex::new(0),
            recorded: Mutex::new(None),
        }
    }
}

impl WorktreeHostPort for FakeHost {
    fn pending_task(&self, _project: ProjectId, _path: &str) -> Result<PendingTaskResult, String> {
        Ok(self.pending.lock().unwrap().clone())
    }

    fn task_delivered(&self, _project: ProjectId, _path: &str) -> Result<(), String> {
        *self.delivered_calls.lock().unwrap() += 1;
        *self.pending.lock().unwrap() = PendingTaskResult::None;
        Ok(())
    }

    fn set_worktree_chat(
        &self,
        _project: ProjectId,
        _path: &str,
        chat: &str,
        profile: &str,
        agent: &str,
        model: &str,
        mode: &str,
    ) -> Result<(), String> {
        *self.recorded.lock().unwrap() = Some((
            chat.to_owned(),
            profile.to_owned(),
            agent.to_owned(),
            model.to_owned(),
            mode.to_owned(),
        ));
        Ok(())
    }
}

fn default_choices(profile: &str) -> AgentStartChoices {
    AgentStartChoices {
        profile: profile.to_owned(),
        agent: "agent-claude".to_owned(),
        model: "sonnet".to_owned(),
        mode: "agent".to_owned(),
    }
}

#[test]
fn start_agent_handles_absent_empty_renamed_already_delivered_and_lost_ack() {
    let project = ProjectId::mint();
    let wt = sample_worktree(
        "fix-rail",
        "D:/repo/.wt/fix-rail",
        false,
        Some("chat-1"),
        Some("prof-a"),
        WorktreeTaskState::Pending,
    );

    // 1. Absent chat: creates, sets folder & mode, sends once, clears task.
    let ai = FakeAi::default();
    let host = FakeHost::with_task("Fix the rail");
    let out = start_agent(
        project,
        &wt,
        "prof-a",
        &default_choices("prof-a"),
        || "unused".to_owned(),
        &ai,
        &host,
        true,
    );
    assert_eq!(
        out,
        StartAgentOutcome::Ready {
            chat_id: "chat-1".to_owned(),
            sent_task: true
        }
    );
    assert_eq!(*ai.create_calls.lock().unwrap(), 1);
    assert_eq!(ai.sent_calls.lock().unwrap().len(), 1);
    assert_eq!(*host.delivered_calls.lock().unwrap(), 1);

    // 2. Lost send ack: send actually stored message, then failed before ack.
    //    Retrying Start agent finds the task already in chat and ONLY clears it!
    let ai2 = FakeAi::default();
    *ai2.fail_send_after_recording.lock().unwrap() = true;
    let host2 = FakeHost::with_task("Fix the rail");
    let first = start_agent(
        project,
        &wt,
        "prof-a",
        &default_choices("prof-a"),
        || "unused".to_owned(),
        &ai2,
        &host2,
        true,
    );
    assert!(matches!(first, StartAgentOutcome::Failed { .. }));
    assert_eq!(*host2.delivered_calls.lock().unwrap(), 0);
    // Rename the chat in between to also verify renamed chats are read, not recreated.
    ai2.chats.lock().unwrap().get_mut("chat-1").unwrap().title = "Renamed by user".to_owned();
    *ai2.fail_send_after_recording.lock().unwrap() = false;

    let retry = start_agent(
        project,
        &wt,
        "prof-a",
        &default_choices("prof-a"),
        || "unused".to_owned(),
        &ai2,
        &host2,
        true,
    );
    assert_eq!(
        retry,
        StartAgentOutcome::Ready {
            chat_id: "chat-1".to_owned(),
            sent_task: false
        }
    );
    assert_eq!(*ai2.create_calls.lock().unwrap(), 1);
    assert_eq!(ai2.sent_calls.lock().unwrap().len(), 1); // NOT sent a second time!
    assert_eq!(*host2.delivered_calls.lock().unwrap(), 1);
}

#[test]
fn start_agent_handles_folder_and_mode_setter_failures_and_interrupted_create() {
    let project = ProjectId::mint();
    let wt = sample_worktree(
        "fix-rail",
        "D:/repo/.wt/fix-rail",
        false,
        Some("chat-2"),
        Some("prof-a"),
        WorktreeTaskState::Pending,
    );

    // Folder setter fails after create -> nothing sent, task kept.
    let ai = FakeAi::default();
    *ai.fail_folder.lock().unwrap() = true;
    let host = FakeHost::with_task("Do thing");
    let out = start_agent(
        project,
        &wt,
        "prof-a",
        &default_choices("prof-a"),
        || "unused".to_owned(),
        &ai,
        &host,
        true,
    );
    assert!(matches!(out, StartAgentOutcome::Failed { .. }));
    assert!(ai.sent_calls.lock().unwrap().is_empty());
    assert_eq!(*host.delivered_calls.lock().unwrap(), 0);

    // Retry when folder works but mode setter fails -> folder is set, nothing sent, task kept.
    *ai.fail_folder.lock().unwrap() = false;
    *ai.fail_mode.lock().unwrap() = true;
    let out2 = start_agent(
        project,
        &wt,
        "prof-a",
        &default_choices("prof-a"),
        || "unused".to_owned(),
        &ai,
        &host,
        true,
    );
    assert!(matches!(out2, StartAgentOutcome::Failed { .. }));
    assert!(ai.sent_calls.lock().unwrap().is_empty());
    assert_eq!(
        ai.chats
            .lock()
            .unwrap()
            .get("chat-2")
            .unwrap()
            .agent_working_folder
            .as_deref(),
        Some("D:/repo/.wt/fix-rail")
    );

    // Final retry succeeds with one send.
    *ai.fail_mode.lock().unwrap() = false;
    let out3 = start_agent(
        project,
        &wt,
        "prof-a",
        &default_choices("prof-a"),
        || "unused".to_owned(),
        &ai,
        &host,
        true,
    );
    assert_eq!(
        out3,
        StartAgentOutcome::Ready {
            chat_id: "chat-2".to_owned(),
            sent_task: true
        }
    );
    assert_eq!(ai.sent_calls.lock().unwrap().len(), 1);
}

#[test]
fn start_agent_handles_other_messages_folder_mismatch_wrong_profile_and_first_start() {
    let project = ProjectId::mint();
    let wt = sample_worktree(
        "fix-rail",
        "D:/repo/.wt/fix-rail",
        false,
        Some("chat-3"),
        Some("prof-a"),
        WorktreeTaskState::Pending,
    );

    // 1. Wrong profile -> refused before reading or creating chat.
    let ai = FakeAi::default();
    let host = FakeHost::with_task("Original task");
    let wrong = start_agent(
        project,
        &wt,
        "prof-b",
        &default_choices("prof-b"),
        || "unused".to_owned(),
        &ai,
        &host,
        true,
    );
    assert_eq!(
        wrong,
        StartAgentOutcome::WrongProfile {
            required_profile: "prof-a".to_owned()
        }
    );

    // 2. Chat has other messages and runs in the worktree -> NeedsManualSend, task kept.
    ai.chats.lock().unwrap().insert(
        "chat-3".to_owned(),
        ChatSnapshot {
            chat_id: "chat-3".to_owned(),
            title: "fix-rail".to_owned(),
            agent_working_folder: Some("D:/repo/.wt/fix-rail".to_owned()),
            agent_mode: Some("agent".to_owned()),
            user_messages: vec!["Hello from Chats".to_owned()],
            total_messages: 2,
        },
    );
    let manual = start_agent(
        project,
        &wt,
        "prof-a",
        &default_choices("prof-a"),
        || "unused".to_owned(),
        &ai,
        &host,
        true,
    );
    assert_eq!(
        manual,
        StartAgentOutcome::NeedsManualSend {
            chat_id: "chat-3".to_owned(),
            task: "Original task".to_owned()
        }
    );
    assert_eq!(*host.delivered_calls.lock().unwrap(), 0);

    // Clicking *Send task* sends and clears.
    send_pending_task_manually(project, &wt.path, "chat-3", "Original task", &ai, &host).unwrap();
    assert_eq!(*host.delivered_calls.lock().unwrap(), 1);

    // 3. Chat has messages and runs in ANOTHER folder -> FolderMismatch, nothing sent, task kept!
    let host_m = FakeHost::with_task("Original task");
    ai.chats.lock().unwrap().insert(
        "chat-3".to_owned(),
        ChatSnapshot {
            chat_id: "chat-3".to_owned(),
            title: "fix-rail".to_owned(),
            agent_working_folder: Some("D:/elsewhere".to_owned()),
            agent_mode: Some("agent".to_owned()),
            user_messages: vec!["Elsewhere".to_owned()],
            total_messages: 1,
        },
    );
    let mismatch = start_agent(
        project,
        &wt,
        "prof-a",
        &default_choices("prof-a"),
        || "unused".to_owned(),
        &ai,
        &host_m,
        true,
    );
    assert_eq!(
        mismatch,
        StartAgentOutcome::FolderMismatch {
            chat_id: "chat-3".to_owned()
        }
    );
    assert_eq!(*host_m.delivered_calls.lock().unwrap(), 0);

    // 4. First start on a worktree with no recorded chat records window's Profile + choices.
    let wt_plain = sample_worktree(
        "plain",
        "D:/repo/.wt/plain",
        false,
        None,
        None,
        WorktreeTaskState::None,
    );
    let ai_p = FakeAi::default();
    let host_p = FakeHost::empty();
    let first = start_agent(
        project,
        &wt_plain,
        "prof-a",
        &default_choices("prof-a"),
        || "minted-chat".to_owned(),
        &ai_p,
        &host_p,
        true,
    );
    assert_eq!(
        first,
        StartAgentOutcome::Ready {
            chat_id: "minted-chat".to_owned(),
            sent_task: false
        }
    );
    let rec = host_p.recorded.lock().unwrap().clone().unwrap();
    assert_eq!(rec.0, "minted-chat");
    assert_eq!(rec.1, "prof-a");
}

#[test]
fn navigator_mode_code_token_and_legacy_agents_alias() {
    use crate::panes::explore::NavigatorMode;

    assert_eq!(NavigatorMode::Code.token(), "code");
    assert_eq!(NavigatorMode::parse("code"), Some(NavigatorMode::Code));
    assert_eq!(NavigatorMode::parse("agents"), Some(NavigatorMode::Code));
}

#[test]
fn exited_and_failed_sessions_never_linger_in_code_projection() {
    let proj = sample_project("repo", "D:/repo");
    let mut exited = sample_session(
        "Old shell",
        Some(proj.id),
        Some("D:/repo"),
        SessionOrigin::Manual,
        None,
    );
    exited.process = ProcessState::Exited { code: Some(0) };

    let mut orphaned_exited = sample_session(
        "Deleted project shell",
        None,
        Some("D:/gone"),
        SessionOrigin::Manual,
        None,
    );
    orphaned_exited.process = ProcessState::Exited { code: Some(0) };

    let live = sample_session(
        "Live shell",
        Some(proj.id),
        Some("D:/repo"),
        SessionOrigin::Manual,
        None,
    );

    let known = HashSet::from([proj.id]);
    let projected = project_code(&ProjectionInput {
        visible_projects: &[&proj],
        all_known_project_ids: &known,
        worktrees_by_project: &HashMap::new(),
        statuses_by_path: &HashMap::new(),
        sessions: &[exited, orphaned_exited, live.clone()],
        run_claimed_sessions: &HashSet::new(),
        chat_activity: &HashMap::new(),
        row_errors: &HashMap::new(),
        current_profile_id: None,
        profile_names: &HashMap::new(),
        case_insensitive: true,
    });

    assert!(projected.other_sessions.is_empty());
    let ProjectedProjectBody::LocalFolder(sessions) = &projected.projects[0].body else {
        panic!("expected local folder");
    };
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, live.id);
}

/// **Open project is one button, and it leads to no form.** Pressing it, or
/// Enter, asks for a folder; what the shell does with the folder is its own
/// (`open_project_folder`), and this page has no second step to go to.
#[test]
fn open_project_asks_for_a_folder_and_has_no_form() {
    use koru_workspace_host::View;
    use vello::Scene;
    use vello::kurbo::Affine;
    use winit::keyboard::{Key, ModifiersState, NamedKey};

    use super::agent_option::AgentOption;
    use super::home::{CodeHomeAction, CodeHomeStep, CodeHomeView, StartSurface};

    let agents = vec![AgentOption {
        id: "agent-claude".to_owned(),
        label: "Claude".to_owned(),
        model: "default".to_owned(),
        mode: "agent".to_owned(),
        ready: true,
        readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
        reasoning: koru_ai_core::ReasoningChoice::Default,
        fast: None,
    }];
    let mut home = CodeHomeView::new(agents);
    let mut ws =
        koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap();
    let workspace = koru_workspace::Workspace::new(
        koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap(),
    );
    let images = koru_draw::ImageCache::new();
    home.set_viewport(1100.0, 800.0);

    assert_eq!(home.step(), CodeHomeStep::Start);
    assert_eq!(home.tab_title(), "Open project");
    assert_eq!(home.start_in(), StartSurface::Chat);

    // The standard primary button, centred.
    let mut scene = Scene::new();
    home.draw(
        &mut scene,
        &workspace,
        &images,
        Affine::IDENTITY,
        false,
        (0.0, 0.0),
    );
    let open_rect = home.start_open_folder_rect();
    assert!(open_rect.w >= koru_ui::button::MIN_W && open_rect.h == koru_ui::button::H);
    assert!(((open_rect.x + open_rect.w * 0.5) - 550.0).abs() < 1.0);

    assert!(home.mouse_down(
        &mut ws,
        open_rect.x + open_rect.w * 0.5,
        open_rect.y + open_rect.h * 0.5,
        false,
    ));
    assert_eq!(home.take_action(), Some(CodeHomeAction::OpenFolder));

    assert!(home.key(
        &mut ws,
        &Key::Named(NamedKey::Enter),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(home.take_action(), Some(CodeHomeAction::OpenFolder));
    assert_eq!(
        home.step(),
        CodeHomeStep::Start,
        "the page stays where it is"
    );
}

/// **The New worktree form is the library's controls on one grid.** The name
/// field and the buttons are a button's height; the agent field and the
/// *Start in* track are one height, start on one line, share the column in
/// two halves and end at its edges; and the folder button and the last
/// button end where the name field ends.
#[test]
fn the_new_worktree_form_lines_its_controls_up() {
    use std::path::PathBuf;

    use koru_workspace_host::View;
    use vello::Scene;
    use vello::kurbo::Affine;

    use super::agent_option::AgentOption;
    use super::home::{CodeHomeView, NewWorktreeContext};

    let agents = vec![AgentOption {
        id: "agent-claude".into(),
        label: "Claude".into(),
        model: "default".into(),
        mode: String::new(),
        ready: true,
        readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
        reasoning: koru_ai_core::ReasoningChoice::Default,
        fast: None,
    }];
    let mut home = CodeHomeView::new(agents);
    let workspace = koru_workspace::Workspace::new(
        koru_core::schema::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap(),
    );
    let images = koru_draw::ImageCache::new();
    home.set_viewport(1100.0, 800.0);
    home.enter_new_worktree(
        NewWorktreeContext {
            project_id: ProjectId::mint(),
            project_name: "Koru".into(),
            project_root: PathBuf::from("D:/work/koru-mono"),
            base: "origin/main".into(),
            parent_folder: PathBuf::from("D:/work/koru-mono/.wt"),
            custom_folder: false,
        },
        None,
    );
    let mut scene = Scene::new();
    home.draw(
        &mut scene,
        &workspace,
        &images,
        Affine::IDENTITY,
        false,
        (0.0, 0.0),
    );
    let form = home.form_rects();
    let name = form.name.expect("a worktree has a name field");
    let change = form.change_folder.expect("and a folder button");
    let right = name.x + name.w;
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;

    assert_eq!(name.h, koru_ui::button::H);
    assert_eq!(change.h, koru_ui::button::H);
    assert_eq!(form.agent.h, koru_ui::dropdown::Dropdown::H);
    assert_eq!(form.start_in.h, koru_ui::segmented::Segmented::H);
    assert_eq!(form.agent.h, form.start_in.h, "one height side by side");
    assert_eq!(form.agent.y, form.start_in.y, "and one line");
    assert!(near(form.agent.x, name.x), "the column's left edge");
    assert!(near(form.agent.w, form.start_in.w), "two equal halves");
    assert!(near(form.start_in.x + form.start_in.w, right));
    assert!(near(change.x + change.w, right));
    assert!(near(form.submit.x + form.submit.w, right));
    assert_eq!(form.cancel.y, form.submit.y);
    assert!(
        form.cancel.x + form.cancel.w < form.submit.x,
        "Cancel first"
    );
}

#[test]
fn code_home_new_worktree_defaults_to_dot_wt_and_accepts_custom_location() {
    use std::path::PathBuf;

    use koru_core::schema::WorkspaceDoc;
    use koru_workspace_host::View;
    use winit::keyboard::{Key, ModifiersState, NamedKey};

    use super::agent_option::AgentOption;
    use super::home::{
        CodeHomeAction, CodeHomeStep, CodeHomeView, NewWorktreeContext, StartSurface,
    };

    let agents = vec![AgentOption {
        id: "agent-claude".into(),
        label: "Claude".into(),
        model: "default".into(),
        mode: String::new(),
        ready: true,
        readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
        reasoning: koru_ai_core::ReasoningChoice::Default,
        fast: None,
    }];
    let project_id = ProjectId::mint();
    let mut home = CodeHomeView::new(agents);
    let mut ws = WorkspaceDoc::create(koru_core::ids::WorkspaceId::new(), "test").unwrap();
    home.set_viewport(960.0, 720.0);

    home.enter_new_worktree(
        NewWorktreeContext {
            project_id,
            project_name: "Koru".into(),
            project_root: PathBuf::from("D:/work/koru-mono"),
            base: "origin/main".into(),
            parent_folder: PathBuf::from("D:/work/koru-mono/.wt"),
            custom_folder: false,
        },
        None,
    );
    assert_eq!(home.step(), CodeHomeStep::NewWorktree);
    assert_eq!(home.tab_title(), "New worktree");

    // Type worktree name and submit with default `.wt` folder (folder == None).
    for ch in "fix-rail".chars() {
        let s = ch.to_string();
        home.key(
            &mut ws,
            &Key::Character(s.as_str().into()),
            Some(&s),
            ModifiersState::empty(),
        );
    }
    home.key(
        &mut ws,
        &Key::Named(NamedKey::Enter),
        None,
        ModifiersState::empty(),
    );
    match home.take_action().expect("expected CreateWorktree") {
        CodeHomeAction::CreateWorktree {
            project_id: pid,
            name,
            base,
            folder,
            start_in,
            ..
        } => {
            assert_eq!(pid, project_id);
            assert_eq!(name, "fix-rail");
            assert_eq!(base, "origin/main");
            assert_eq!(folder, None);
            assert_eq!(start_in, StartSurface::Chat);
        }
        other => panic!("unexpected action: {other:?}"),
    }

    // The creation fails; Escape brings the form back as it was filled in.
    // Pick a custom location there and resubmit.
    home.set_error("name taken".into());
    home.key(
        &mut ws,
        &Key::Named(NamedKey::Escape),
        None,
        ModifiersState::empty(),
    );
    assert_eq!(home.take_action(), None);
    assert_eq!(home.tab_title(), "New worktree");
    home.set_worktree_folder(PathBuf::from("D:/custom-wt"));
    home.key(
        &mut ws,
        &Key::Named(NamedKey::Enter),
        None,
        ModifiersState::empty(),
    );
    match home
        .take_action()
        .expect("expected CreateWorktree with custom folder")
    {
        CodeHomeAction::CreateWorktree { folder, .. } => {
            assert_eq!(folder, Some(PathBuf::from("D:/custom-wt")));
        }
        other => panic!("unexpected action: {other:?}"),
    }

    // Escape leaves the failed creation for the form, then cancels the form.
    home.set_error("retry".into());
    for expected in [None, Some(CodeHomeAction::Cancel)] {
        home.key(
            &mut ws,
            &Key::Named(NamedKey::Escape),
            None,
            ModifiersState::empty(),
        );
        assert_eq!(home.take_action(), expected);
    }
}

/// **Pressing *Create worktree* turns the form into the list of what Koru is
/// doing**, and the list is the host's own: a step is done, running or still
/// to come by where the host says it is, a fetch appears only for a remote
/// base, and the files being checked out are counted. A failure stops on the
/// step it reached with Git's words under it, and *Retry* asks for exactly
/// the same worktree again.
#[test]
fn creating_a_worktree_shows_the_hosts_steps_and_a_failure_can_be_retried() {
    use std::path::PathBuf;

    use koru_core::schema::WorkspaceDoc;
    use koru_session_protocol::{WorktreeCreateProgress, WorktreeCreateStep};
    use koru_ui::progress_bar::ProgressMode;
    use koru_workspace_host::View;
    use vello::Scene;
    use vello::kurbo::Affine;
    use winit::keyboard::{Key, ModifiersState, NamedKey};

    use super::agent_option::AgentOption;
    use super::home::{CodeHomeAction, CodeHomeView, NewWorktreeContext, StepState};

    let agents = vec![AgentOption {
        id: "agent-claude".into(),
        label: "Claude".into(),
        model: "default".into(),
        mode: String::new(),
        ready: true,
        readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
        reasoning: koru_ai_core::ReasoningChoice::Default,
        fast: None,
    }];
    let mut home = CodeHomeView::new(agents);
    let mut ws = WorkspaceDoc::create(koru_core::ids::WorkspaceId::new(), "test").unwrap();
    home.set_viewport(960.0, 720.0);
    home.enter_new_worktree(
        NewWorktreeContext {
            project_id: ProjectId::mint(),
            project_name: "koru-mono".into(),
            project_root: PathBuf::from("D:/work/koru-mono"),
            base: "origin/main".into(),
            parent_folder: PathBuf::from("D:/work/koru-mono/.wt"),
            custom_folder: false,
        },
        None,
    );
    for ch in "evernote".chars() {
        let s = ch.to_string();
        home.key(
            &mut ws,
            &Key::Character(s.as_str().into()),
            Some(&s),
            ModifiersState::empty(),
        );
    }
    assert_eq!(home.create_rows(), None);
    let enter = Key::Named(NamedKey::Enter);
    home.key(&mut ws, &enter, None, ModifiersState::empty());
    let asked = home.take_action().expect("the creation was asked for");

    // The tab names the worktree from the first frame, and nothing is
    // placed on a step until the host has said where it is.
    assert_eq!(home.tab_title(), "evernote · Creating…");
    let labels = |home: &CodeHomeView| -> Vec<(StepState, String)> {
        home.create_rows()
            .unwrap()
            .into_iter()
            .map(|row| (row.state, row.label))
            .collect()
    };
    assert_eq!(
        labels(&home),
        [
            (StepState::Waiting, "Check the name".to_owned()),
            (StepState::Waiting, "Check out files".to_owned()),
            (StepState::Waiting, "Save the worktree".to_owned()),
            (StepState::Waiting, "Start Claude".to_owned()),
        ]
    );
    // Keys are swallowed while it runs: nothing can be asked twice.
    home.key(&mut ws, &enter, None, ModifiersState::empty());
    assert_eq!(home.take_action(), None);

    let progress = |step, files_done| WorktreeCreateProgress {
        step,
        fetch_ref: Some("origin/main".into()),
        fetch_failed: true,
        setup: Some("cargo fetch".into()),
        files_done,
        files_total: Some(6210),
    };
    // No word from the host changes nothing; the same word twice asks for
    // no second frame.
    assert!(!home.set_create_progress(None));
    assert!(home.set_create_progress(Some(progress(WorktreeCreateStep::Checkout, Some(1840)))));
    assert!(!home.set_create_progress(Some(progress(WorktreeCreateStep::Checkout, Some(1840)))));

    let rows = home.create_rows().unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| (row.state, row.label.as_str()))
            .collect::<Vec<_>>(),
        [
            (StepState::Done, "Check the name"),
            (StepState::Done, "Fetch origin/main"),
            (StepState::Running, "Check out files"),
            (StepState::Waiting, "Save the worktree"),
            (StepState::Waiting, "Run setup"),
            (StepState::Waiting, "Start Claude"),
        ]
    );
    assert_eq!(
        rows[1].note.as_deref(),
        Some("Couldn’t reach the remote; used the local copy")
    );
    assert_eq!(rows[2].note.as_deref(), Some("1840 of 6210 files"));
    match rows[2].bar {
        Some(ProgressMode::Determinate(fraction)) => {
            assert!((fraction - 1840.0 / 6210.0).abs() < 1e-6);
        }
        other => panic!("the checkout is measured: {other:?}"),
    }
    assert_eq!(rows[4].aside.as_deref(), Some("cargo fetch"));

    // It fails where it was: the step carries Git's words, and the page
    // offers the form or the same request.
    home.set_error("error: unable to create file: Filename too long".into());
    assert_eq!(home.tab_title(), "evernote · Failed");
    let rows = home.create_rows().unwrap();
    assert_eq!(rows[2].state, StepState::Failed);
    assert_eq!(
        rows[2].error.as_deref(),
        Some("error: unable to create file: Filename too long")
    );
    assert_eq!((rows[2].bar, rows[2].note.as_deref()), (None, None));
    // A late answer about the creation that failed is not a new step.
    assert!(!home.set_create_progress(Some(progress(WorktreeCreateStep::Save, None))));

    // Drawn, the two answers are where the form's buttons were.
    let mut scene = Scene::new();
    let workspace = koru_workspace::Workspace::new(
        WorkspaceDoc::create(koru_core::WorkspaceId::new(), "t").unwrap(),
    );
    let images = koru_draw::ImageCache::new();
    home.draw(
        &mut scene,
        &workspace,
        &images,
        Affine::IDENTITY,
        false,
        (0.0, 0.0),
    );
    let (back, retry) = home.failed_rects().expect("a failure offers two answers");
    assert!(back.x + back.w <= retry.x);

    // Retry is the default answer, and asks for exactly what was asked.
    home.key(&mut ws, &enter, None, ModifiersState::empty());
    assert_eq!(home.take_action(), Some(asked));
    assert_eq!(home.tab_title(), "evernote · Creating…");
    assert!(
        home.create_rows()
            .unwrap()
            .iter()
            .all(|row| row.state == StepState::Waiting && row.error.is_none())
    );

    // Back to form, by the pointer this time: the name is still there.
    home.set_error("name taken".into());
    home.draw(
        &mut scene,
        &workspace,
        &images,
        Affine::IDENTITY,
        false,
        (0.0, 0.0),
    );
    let (back, _) = home.failed_rects().unwrap();
    home.mouse_down(&mut ws, back.x + 4.0, back.y + 4.0, false);
    assert_eq!(home.create_rows(), None);
    assert_eq!(home.tab_title(), "New worktree");
    home.key(&mut ws, &enter, None, ModifiersState::empty());
    assert!(matches!(
        home.take_action(),
        Some(CodeHomeAction::CreateWorktree { name, .. }) if name == "evernote"
    ));
}

#[test]
fn worktree_session_discovery_helpers_and_cache() {
    use koru_session_profiles::{
        ProfileLabel, is_valid_resume_session_id, resume_session_arguments,
    };

    use super::sessions::{
        WorktreeSessionItem, WorktreeSessionTarget, dedup_external_sessions,
        encode_claude_project_dir, file_uri_to_path, is_claude_project_own_bucket,
        same_worktree_path, unique_agent_dirs,
    };

    // Path normalization strips Windows verbatim prefixes and matches file:/// URIs.
    assert!(same_worktree_path(
        r"\\?\D:\work\orca-workspaces\koru-mono\drive",
        "D:/work/orca-workspaces/koru-mono/drive",
        true,
    ));
    assert_eq!(
        file_uri_to_path("file:///D:/work/orca-workspaces/koru-mono/drive").as_deref(),
        Some("D:/work/orca-workspaces/koru-mono/drive")
    );
    assert_eq!(
        encode_claude_project_dir(r"D:\work\orca-workspaces\koru-mono\drive"),
        "D--work-orca-workspaces-koru-mono-drive"
    );
    // Long paths match both full bucket names and Claude's `<first 200 chars>-<hash>` cut.
    let long_encoded = "a".repeat(220);
    let truncated_bucket = format!("{}-deadbeef", &long_encoded[..200]);
    assert!(is_claude_project_own_bucket(
        &truncated_bucket,
        &long_encoded,
        false
    ));
    assert!(!is_claude_project_own_bucket("other", &long_encoded, false));

    // Resume CLI argument formatting & safety validation.
    assert_eq!(
        resume_session_arguments(ProfileLabel::Claude, "a8e2e3cd-70b1-4487-8511-819268c1ae7f"),
        Some(vec![
            "--resume".into(),
            "a8e2e3cd-70b1-4487-8511-819268c1ae7f".into()
        ])
    );
    assert_eq!(
        resume_session_arguments(
            ProfileLabel::CodexCli,
            "01a23e12-3575-7e80-b778-e6ff3c68b194"
        ),
        Some(vec![
            "resume".into(),
            "01a23e12-3575-7e80-b778-e6ff3c68b194".into()
        ])
    );
    assert_eq!(
        resume_session_arguments(
            ProfileLabel::Antigravity,
            "c0a54371-dae7-414b-b7d5-191dc61cc732"
        ),
        Some(vec![
            "--resume".into(),
            "c0a54371-dae7-414b-b7d5-191dc61cc732".into()
        ])
    );
    assert!(!is_valid_resume_session_id("--evil-flag"));
    assert!(!is_valid_resume_session_id("has space"));

    let codex_for_cache = WorktreeSessionItem {
        title: "Summarize AGENTS.md".into(),
        provider_id: "agent-codex".into(),
        provider_label: "Codex".into(),
        surface_label: "CLI".into(),
        account_label: None,
        updated_at_ms: 200,
        is_live: false,
        target: WorktreeSessionTarget::ExternalCli {
            profile: ProfileLabel::CodexCli,
            session_id: "01a23e12-3575-7e80-b778-e6ff3c68b194".into(),
            config_dir: None,
        },
    };

    // Per-worktree cache stores non-live sessions, stays fresh, and invalidates cleanly.
    let mut state = super::CodeState::default();
    let wt = "D:/work/orca-workspaces/koru-mono/drive";
    assert!(state.cached_worktree_sessions(wt).is_none());
    state.cache_worktree_sessions(wt, &[codex_for_cache]);
    let (cached, fresh, _age) = state
        .cached_worktree_sessions(r"D:\work\orca-workspaces\koru-mono\drive")
        .expect("cache hit across separator normalization");
    assert!(fresh);
    assert_eq!(cached.len(), 1);
    state.invalidate_worktree_sessions(wt);
    assert!(state.cached_worktree_sessions(wt).is_none());

    // Scanning includes both an env-var override dir AND the default ~/.codex dir,
    // deduplicating when they point to the same location.
    let dirs = unique_agent_dirs(
        Some(std::path::PathBuf::from("C:/profiles/codex-home")),
        std::path::PathBuf::from("C:/Users/me/.codex"),
        true,
    );
    assert_eq!(dirs.len(), 2);
    let same_dirs = unique_agent_dirs(
        Some(std::path::PathBuf::from(r"C:\Users\me\.codex")),
        std::path::PathBuf::from("C:/Users/me/.codex"),
        true,
    );
    assert_eq!(same_dirs.len(), 1);
    let dup1 = WorktreeSessionItem {
        title: "Old".into(),
        provider_id: "agent-codex".into(),
        provider_label: "Codex".into(),
        surface_label: "CLI".into(),
        account_label: None,
        updated_at_ms: 100,
        is_live: false,
        target: WorktreeSessionTarget::ExternalCli {
            profile: ProfileLabel::CodexCli,
            session_id: "abc-123".into(),
            config_dir: None,
        },
    };
    let mut dup2 = dup1.clone();
    dup2.title = "New".into();
    dup2.updated_at_ms = 200;
    let deduped = dedup_external_sessions(vec![dup1, dup2]);
    assert_eq!(deduped.len(), 1);
    assert_eq!(deduped[0].title, "New");
}

#[test]
fn files_pane_tree_expand_collapse_filtering_and_skip_rules() {
    use std::path::PathBuf;

    use super::files_pane::{FileEntry, FilesPane, file_icon_for_name, should_skip_entry};

    assert!(should_skip_entry(".git"));
    assert!(should_skip_entry("node_modules"));
    assert!(should_skip_entry("target"));
    assert!(!should_skip_entry("src"));
    assert!(!should_skip_entry("Cargo.toml"));

    assert_eq!(file_icon_for_name("main.rs"), koru_draw::icons::FILE_CODE);
    assert_eq!(file_icon_for_name("README.md"), koru_draw::icons::FILE_MD);
    assert_eq!(file_icon_for_name("logo.png"), koru_draw::icons::FILE_IMAGE);

    let root = PathBuf::from("/virtual/project");
    let src_dir = root.join("src");
    let main_rs = src_dir.join("main.rs");
    let cargo_toml = root.join("Cargo.toml");

    let mut entries = HashMap::new();
    entries.insert(
        root.clone(),
        vec![
            FileEntry {
                name: "src".to_owned(),
                path: src_dir.clone(),
                is_dir: true,
            },
            FileEntry {
                name: "Cargo.toml".to_owned(),
                path: cargo_toml.clone(),
                is_dir: false,
            },
        ],
    );
    entries.insert(
        src_dir.clone(),
        vec![FileEntry {
            name: "main.rs".to_owned(),
            path: main_rs.clone(),
            is_dir: false,
        }],
    );

    let mut pane = FilesPane::default();
    pane.set_fixture_for_test(root, entries, vec![cargo_toml.clone(), main_rs.clone()]);

    // Collapsed: top-level entries only.
    assert_eq!(pane.visible_rows_for_test().len(), 2);
    assert_eq!(pane.visible_rows_for_test()[0].label, "src");
    assert!(!pane.visible_rows_for_test()[0].expanded);

    // Expanding `src` reveals `main.rs` at depth 1.
    pane.toggle_dir(&src_dir);
    let rows = pane.visible_rows_for_test();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].label, "main.rs");
    assert_eq!(rows[1].depth, 1);

    // Filtering matches by relative path.
    let mut engine = koru_draw::text::TextEngine::new();
    pane.set_filter_for_test(&mut engine, "main");
    let filtered = pane.visible_rows_for_test();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].label, "src/main.rs");

    // Draw once so hit rects are populated, then verify single-click selects
    // without opening, typing auto-filters, and Enter/double-click opens.
    pane.set_filter_for_test(&mut engine, "");
    let mut scene = vello::Scene::new();
    let pane_rect = koru_draw::geometry::Rect::new(600.0, 0.0, 300.0, 500.0);
    pane.draw(
        &mut scene,
        vello::kurbo::Affine::IDENTITY,
        &mut engine,
        pane_rect,
        true,
    );

    // Row 2 (index 2, after `src` and `main.rs`) is `Cargo.toml`.
    // List starts at y = 44 (header) + 10 + 30 (search) + 8 = 92.
    let cargo_y = 92.0 + 2.0 * 26.0 + 13.0;
    let (handled, open_act) = pane.pointer_press(&mut engine, 700.0, cargo_y);
    assert!(handled);
    assert!(open_act.is_none(), "single-click selects without opening");
    assert_eq!(pane.selected_path(), Some(cargo_toml.as_path()));
    assert!(pane.is_focused());

    // Typing immediately filters without clicking the search box first.
    let (key_handled, key_act) = pane.key(
        &mut engine,
        &winit::keyboard::Key::Character("main".into()),
        Some("main"),
        winit::keyboard::ModifiersState::empty(),
    );
    assert!(key_handled);
    assert!(key_act.is_none());
    assert_eq!(pane.visible_rows_for_test().len(), 1);
    assert_eq!(pane.visible_rows_for_test()[0].label, "src/main.rs");

    // Enter opens the selected file.
    let (enter_handled, enter_act) = pane.key(
        &mut engine,
        &winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter),
        None,
        winit::keyboard::ModifiersState::empty(),
    );
    assert!(enter_handled);
    assert_eq!(
        enter_act,
        Some(super::files_pane::FilesPaneAction::OpenFile(
            main_rs.clone()
        ))
    );

    // Double-click opens the file under the pointer.
    let first_row_y = 92.0 + 13.0;
    assert_eq!(
        pane.pointer_double_click(700.0, first_row_y),
        Some(super::files_pane::FilesPaneAction::OpenFile(main_rs))
    );
}

#[test]
fn worktree_composer_footer_and_pending_task_banner() {
    use koru_draw::geometry::Rect;
    use koru_draw::text::TextEngine;
    use vello::Scene;
    use vello::kurbo::Affine;

    use super::header::{
        BANNER_HEIGHT, FOOTER_HEIGHT, HeaderAction, SessionHeaderMode, WorktreeHeader,
        WorktreeHeaderData,
    };

    let pid = ProjectId::mint();
    let wt = sample_worktree("main", "D:/repo", true, None, None, WorktreeTaskState::None);
    let data = WorktreeHeaderData {
        mode: SessionHeaderMode::Chat,
        project_id: pid,
        project_name: "koru".to_owned(),
        session_name: "main".to_owned(),
        folder_path: "D:/repo".to_owned(),
        worktree: Some(wt),
        status: None,
        fetch_failed: false,
        pending_manual_task: None,
        files_pane_open: true,
    };

    // No top header when there is no pending manual task; footer sits below the chat composer.
    assert_eq!(WorktreeHeader::total_height(&data), 0.0);
    assert_eq!(WorktreeHeader::footer_height(&data), FOOTER_HEIGHT);

    // Terminal tabs reserve neither top header nor composer footer.
    let mut term_data = data.clone();
    term_data.mode = SessionHeaderMode::Terminal;
    assert_eq!(WorktreeHeader::total_height(&term_data), 0.0);
    assert_eq!(WorktreeHeader::footer_height(&term_data), 0.0);

    // Pending manual task displays the top Send task banner and handles its click.
    let mut pending_data = data.clone();
    pending_data.pending_manual_task = Some("Implement the thing".to_owned());
    assert_eq!(WorktreeHeader::total_height(&pending_data), BANNER_HEIGHT);

    let mut header = WorktreeHeader::default();
    let mut engine = TextEngine::new();
    let mut scene = Scene::new();
    header.draw(
        &mut scene,
        Affine::IDENTITY,
        &mut engine,
        Rect::new(0.0, 0.0, 900.0, BANNER_HEIGHT),
        &pending_data,
    );
    header.draw_composer_footer(
        &mut scene,
        Affine::IDENTITY,
        &mut engine,
        Rect::new(0.0, 600.0, 900.0, FOOTER_HEIGHT),
        false,
        &pending_data,
    );

    // Clicking the right-hand Send task button emits SendPendingTask.
    assert_eq!(
        header.pointer_press(900.0 - 24.0, BANNER_HEIGHT * 0.5, &pending_data),
        Some(HeaderAction::SendPendingTask {
            project_id: pid,
            worktree_path: "D:/repo".to_owned(),
            task: "Implement the thing".to_owned(),
        })
    );

    // Clicking the shortened folder pill emits OpenFolder.
    let col_x = (900.0 - 800.0) * 0.5;
    assert_eq!(
        header.pointer_press(col_x + 20.0, 600.0 + FOOTER_HEIGHT * 0.5, &pending_data),
        Some(HeaderAction::OpenFolder {
            path: "D:/repo".to_owned(),
        })
    );
}

#[test]
fn footer_folder_path_abbreviates_in_middle_to_20_chars() {
    use crate::code::header::abbreviate_middle;

    assert_eq!(abbreviate_middle("D:/repo", 20), "D:/repo");
    let long = "D:/work/orca-workspaces/koru-mono/bots";
    let short = abbreviate_middle(long, 20);
    assert_eq!(short.chars().count(), 20);
    assert!(short.starts_with("D:/wor"), "{short}");
    assert!(short.contains('…'), "{short}");
    assert!(
        short.ends_with("koru-mono/bots") || short.ends_with("oru-mono/bots"),
        "{short}"
    );
}

#[test]
fn agent_model_popover_opens_searches_across_agents_and_selects_model() {
    use koru_ai_wire::AgentModelView;
    use koru_draw::geometry::Rect;
    use koru_draw::text::TextEngine;
    use vello::Scene;
    use vello::kurbo::Affine;
    use winit::keyboard::{Key, ModifiersState, NamedKey};

    use super::agent_option::AgentOption;
    use super::agent_picker::{AgentModelPopover, friendly_agent_name};

    assert_eq!(friendly_agent_name("opencode"), "OpenCode");
    assert_eq!(friendly_agent_name("claude"), "Claude");
    assert_eq!(friendly_agent_name("agent-codex"), "Codex");

    let agents = vec![
        AgentOption {
            id: "agent-claude".to_owned(),
            label: "Claude".to_owned(),
            model: koru_ai_core::AGENT_DEFAULT_MODEL.to_owned(),
            mode: "agent".to_owned(),
            ready: true,
            readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
            reasoning: koru_ai_core::ReasoningChoice::Default,
            fast: None,
        },
        AgentOption {
            id: "agent-codex".to_owned(),
            label: "Codex".to_owned(),
            model: koru_ai_core::AGENT_DEFAULT_MODEL.to_owned(),
            mode: "agent".to_owned(),
            ready: true,
            readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
            reasoning: koru_ai_core::ReasoningChoice::Default,
            fast: None,
        },
    ];

    let mut popover = AgentModelPopover::default();
    popover.set_models_for_test(
        "agent-claude",
        vec![AgentModelView {
            id: "claude-opus-4-7".to_owned(),
            group: "claude".to_owned(),
            name: Some("Claude Opus 4.7".to_owned()),
            description: None,
            group_name: None,
            legacy: false,
            reasoning: None,
            context: None,
            fast: None,
        }],
    );
    popover.set_models_for_test(
        "agent-codex",
        vec![AgentModelView {
            id: "gpt-6.2-sol".to_owned(),
            group: "codex".to_owned(),
            name: Some("GPT-6.2-Sol".to_owned()),
            description: None,
            group_name: None,
            legacy: false,
            reasoning: None,
            context: None,
            fast: None,
        }],
    );

    let mut engine = TextEngine::new();
    let mut scene = Scene::new();
    popover.open_for(&mut engine, &agents, 0);
    assert!(popover.is_open());

    let anchor = Rect::new(200.0, 480.0, 310.0, 32.0);
    popover.draw(
        &mut scene,
        Affine::IDENTITY,
        &mut engine,
        anchor,
        (1100.0, 760.0),
        &agents,
        0,
        koru_ai_core::AGENT_DEFAULT_MODEL,
        true,
    );

    // Search for a Codex model while Claude is active -> cross-agent search finds it!
    let (handled, _) = popover.key(
        &mut engine,
        &agents,
        0,
        &Key::Character("sol".into()),
        Some("sol"),
        ModifiersState::empty(),
    );
    assert!(handled);

    let (handled, choice) = popover.key(
        &mut engine,
        &agents,
        0,
        &Key::Named(NamedKey::Enter),
        None,
        ModifiersState::empty(),
    );
    assert!(handled);
    // Shared ModelPicker keeps the popover open on model choice (D66) so the
    // person can still adjust effort/fast before dismissing with Escape.
    assert!(popover.is_open());
    let picked = choice.expect("Enter selects the matching model");
    assert_eq!(picked.agent_index, 1);
    assert_eq!(picked.agent_id, "agent-codex");
    assert_eq!(picked.model_id, "gpt-6.2-sol");
    assert_eq!(picked.model_label, "GPT-6.2-Sol");
}

#[test]
fn agent_model_popover_exposes_effort_and_fast_controls() {
    use koru_ai_core::{ReasoningChoice, ReasoningControl, ReasoningLevel};
    use koru_ai_wire::{AgentModelFast, AgentModelView};
    use koru_draw::geometry::Rect;
    use koru_draw::text::TextEngine;
    use vello::Scene;
    use vello::kurbo::Affine;

    use super::agent_option::AgentOption;
    use super::agent_picker::AgentModelPopover;

    let mut agents = vec![AgentOption {
        id: "agent-codex".to_owned(),
        label: "Codex".to_owned(),
        model: "gpt-6.2-astra".to_owned(),
        mode: "agent".to_owned(),
        ready: true,
        readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
        reasoning: ReasoningChoice::Default,
        fast: None,
    }];

    let mut popover = AgentModelPopover::default();
    popover.set_models_for_test(
        "agent-codex",
        vec![AgentModelView {
            id: "gpt-6.2-astra".to_owned(),
            group: "codex".to_owned(),
            name: Some("GPT-6.2-Astra".to_owned()),
            description: None,
            group_name: None,
            legacy: false,
            reasoning: Some(ReasoningControl::Levels {
                values: vec![
                    ReasoningLevel::Low,
                    ReasoningLevel::Medium,
                    ReasoningLevel::High,
                ],
                default: Some(ReasoningLevel::Medium),
                supports_off: false,
            }),
            context: None,
            fast: Some(AgentModelFast {
                on_by_default: false,
            }),
        }],
    );

    let mut engine = TextEngine::new();
    let mut scene = Scene::new();
    popover.open_for(&mut engine, &agents, 0);
    let anchor = Rect::new(200.0, 200.0, 310.0, 32.0);
    popover.draw(
        &mut scene,
        Affine::IDENTITY,
        &mut engine,
        anchor,
        (1100.0, 760.0),
        &agents,
        0,
        "gpt-6.2-astra",
        true,
    );

    let geom = popover
        .geometry_for_test(&agents, 0)
        .expect("open picker computes geometry");
    let strip = geom
        .strip
        .expect("effort strip present for model with levels");
    let high_x = strip.x + strip.w * 0.85;
    let effort_y = strip.y + strip.h * 0.5;
    let (consumed, choice) = popover.pointer_press(&mut engine, &agents, 0, high_x, effort_y);
    assert!(consumed);
    assert!(popover.is_open(), "adjusting effort keeps popover open");
    let picked = choice.expect("clicking High effort emits updated choice");
    assert_eq!(
        picked.reasoning,
        ReasoningChoice::Level(ReasoningLevel::High)
    );
    agents[0].reasoning = picked.reasoning;

    // Click the Fast toggle pill in the second footer row.
    popover.draw(
        &mut scene,
        Affine::IDENTITY,
        &mut engine,
        anchor,
        (1100.0, 760.0),
        &agents,
        0,
        "gpt-6.2-astra",
        true,
    );
    let geom = popover
        .geometry_for_test(&agents, 0)
        .expect("open picker computes geometry");
    let fast = geom
        .fast
        .expect("fast pill present for model offering fast");
    let (consumed, choice) = popover.pointer_press(
        &mut engine,
        &agents,
        0,
        fast.x + fast.w * 0.5,
        fast.y + fast.h * 0.5,
    );
    assert!(consumed);
    assert!(popover.is_open(), "toggling fast keeps popover open");
    let picked = choice.expect("clicking Fast toggles fast mode on");
    assert_eq!(
        picked.reasoning,
        ReasoningChoice::Level(ReasoningLevel::High)
    );
    assert_eq!(picked.fast, Some(true));
}

#[test]
fn filter_running_in_koru_hides_live_open_chats_and_resumed_cli_sessions() {
    use std::collections::HashSet;

    use koru_ai_ui::ChatId;
    use koru_session_profiles::ProfileLabel;
    use koru_session_protocol::SessionId;

    use super::sessions::{WorktreeSessionItem, WorktreeSessionTarget, filter_running_in_koru};

    let open_chat_id = ChatId::new();
    let closed_chat_id = ChatId::new();
    let items = vec![
        WorktreeSessionItem {
            title: "Codex CLI".to_owned(),
            provider_id: "agent-codex".to_owned(),
            provider_label: "Codex".to_owned(),
            surface_label: "Running in Koru".to_owned(),
            account_label: None,
            updated_at_ms: 500,
            is_live: true,
            target: WorktreeSessionTarget::LiveSession(SessionId::mint()),
        },
        WorktreeSessionItem {
            title: "summarize the agents.md file for me".to_owned(),
            provider_id: "agent-codex".to_owned(),
            provider_label: "Codex".to_owned(),
            surface_label: "CLI".to_owned(),
            account_label: None,
            updated_at_ms: 400,
            is_live: false,
            target: WorktreeSessionTarget::ExternalCli {
                profile: ProfileLabel::CodexCli,
                session_id: "019da5cf-250f-7a50-98a5-ba0e0bd416be".to_owned(),
                config_dir: None,
            },
        },
        WorktreeSessionItem {
            title: "Koru drive mapping".to_owned(),
            provider_id: "agent-claude".to_owned(),
            provider_label: "Claude".to_owned(),
            surface_label: "CLI".to_owned(),
            account_label: None,
            updated_at_ms: 300,
            is_live: false,
            target: WorktreeSessionTarget::ExternalCli {
                profile: ProfileLabel::Claude,
                session_id: "claude-session-1".to_owned(),
                config_dir: None,
            },
        },
        WorktreeSessionItem {
            title: "Already open Koru chat".to_owned(),
            provider_id: "agent-claude".to_owned(),
            provider_label: "Claude".to_owned(),
            surface_label: "Koru Chat".to_owned(),
            account_label: None,
            updated_at_ms: 200,
            is_live: false,
            target: WorktreeSessionTarget::KoruChat(open_chat_id),
        },
        WorktreeSessionItem {
            title: "Closed Koru chat".to_owned(),
            provider_id: "agent-claude".to_owned(),
            provider_label: "Claude".to_owned(),
            surface_label: "Koru Chat".to_owned(),
            account_label: None,
            updated_at_ms: 100,
            is_live: false,
            target: WorktreeSessionTarget::KoruChat(closed_chat_id),
        },
    ];

    let open_chats = HashSet::from([open_chat_id]);
    let running_external = vec![(
        ProfileLabel::CodexCli,
        "019da5cf-250f-7a50-98a5-ba0e0bd416be".to_owned(),
    )];

    let visible = filter_running_in_koru(items, &open_chats, &running_external);
    let titles: Vec<&str> = visible.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, vec!["Koru drive mapping", "Closed Koru chat"]);
}

#[test]
fn worktree_overview_empty_and_sessions_actions_and_state_mapping() {
    use koru_core::schema::WorkspaceDoc;
    use koru_session_profiles::ProfileLabel;
    use koru_session_protocol::{
        AttentionState, BuiltInProfileKey, CapabilitySet, ControllerState, ManagedState,
        ProcessState, SessionId, SessionMode, SessionProfileKey, SessionSummary,
    };
    use koru_workspace::Workspace;
    use koru_workspace_host::View;
    use vello::Scene;
    use vello::kurbo::Affine;

    use super::agent_option::AgentOption;
    use super::sessions::{WorktreeSessionItem, WorktreeSessionTarget};
    use super::worktree_view::{
        RunningSessionRow, WorktreeOverviewAction, WorktreeOverviewData, WorktreeOverviewView,
        WorktreeSessionState, session_state_of,
    };

    // 1. State mapping: NeedsYou / Working / Idle / Ended.
    let mut summary = SessionSummary {
        id: SessionId::mint(),
        parent_session_id: None,
        profile: SessionProfileKey::BuiltIn("codex".parse::<BuiltInProfileKey>().unwrap()),
        display_name: "Review styles".into(),
        working_directory: Some("D:/repo/wt".into()),
        mode: SessionMode::RawPty,
        process: ProcessState::Running,
        controller: ControllerState::Detached,
        managed: Some(ManagedState::Idle),
        active_turn_id: None,
        attention: AttentionState::default(),
        pending_attachment_count: 0,
        capabilities: CapabilitySet::default(),
        project_id: None,
        handover: Default::default(),
        model: None,
        origin: Default::default(),
        raw_working: false,
        created_at_ms: 100,
    };
    assert_eq!(session_state_of(&summary), WorktreeSessionState::Idle);
    summary.managed = Some(ManagedState::Running);
    assert_eq!(session_state_of(&summary), WorktreeSessionState::Working);
    summary.managed = Some(ManagedState::WaitingForApproval);
    assert_eq!(session_state_of(&summary), WorktreeSessionState::NeedsYou);

    // Raw PTY session states: BackgroundOutput alone is not Working, raw_working
    // drives Working, Completed drives Done, and clearing attention returns to Idle.
    summary.managed = None;
    summary.attention.reason = Some(koru_session_protocol::AttentionReason::BackgroundOutput);
    summary.attention.unread_count = 3;
    assert_eq!(session_state_of(&summary), WorktreeSessionState::Idle);
    summary.raw_working = true;
    assert_eq!(session_state_of(&summary), WorktreeSessionState::Working);
    summary.raw_working = false;
    summary.attention.reason = Some(koru_session_protocol::AttentionReason::Completed);
    assert_eq!(session_state_of(&summary), WorktreeSessionState::Done);
    summary.attention = AttentionState::default();
    assert_eq!(session_state_of(&summary), WorktreeSessionState::Idle);

    summary.process = ProcessState::Exited { code: Some(0) };
    assert_eq!(session_state_of(&summary), WorktreeSessionState::Ended);

    // 2. Empty state (Frame 6) renders cleanly without panicking and supports + New session.
    let pid = ProjectId::mint();
    let empty_data = WorktreeOverviewData {
        project_id: pid,
        project_name: "Koru".into(),
        worktree_name: "contact-form".into(),
        worktree_path: "D:/repo/contact-form".into(),
        is_home: false,
        can_remove: true,
        diff_label: "No changes".into(),
        running: Vec::new(),
        ended: Vec::new(),
        loading_ended: false,
        agents: vec![
            AgentOption {
                id: "agent-claude".into(),
                label: "Claude".into(),
                model: "default".into(),
                mode: "agent".into(),
                ready: true,
                readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
                reasoning: koru_ai_core::ReasoningChoice::Default,
                fast: None,
            },
            AgentOption {
                id: "agent-codex".into(),
                label: "Codex".into(),
                model: "default".into(),
                mode: "agent".into(),
                ready: true,
                readiness: koru_ai_ui::agent_catalog::config::picker::Readiness::Ready,
                reasoning: koru_ai_core::ReasoningChoice::Default,
                fast: None,
            },
        ],
    };
    let mut view = WorktreeOverviewView::new(empty_data.clone());
    view.set_viewport(1100.0, 760.0);
    let mut doc = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "test").unwrap();
    let ws = Workspace::new(WorkspaceDoc::create(koru_core::WorkspaceId::new(), "test").unwrap());
    let images = koru_draw::ImageCache::new();
    let mut scene = Scene::new();
    view.draw(
        &mut scene,
        &ws,
        &images,
        Affine::IDENTITY,
        false,
        (0.0, 0.0),
    );

    // Clicking the header menu button (top-right 28×28) emits OpenMenu.
    assert!(view.mouse_down(&mut doc, 1100.0 - 20.0, 22.0, false));
    assert!(matches!(
        view.take_action(),
        Some(WorktreeOverviewAction::OpenMenu { .. })
    ));

    // 3. Sessions state (Frame 5) renders Running + Ended lists cleanly.
    let mut with_sessions = empty_data;
    with_sessions.diff_label = "+128 \u{2212}12".into();
    with_sessions.running.push(RunningSessionRow {
        title: "Schedule page".into(),
        provider_id: "agent-claude".into(),
        provider_label: "Claude".into(),
        surface_label: "Chat".into(),
        detail: Some("wants to run cargo test".into()),
        state: WorktreeSessionState::NeedsYou,
        updated_at_ms: 500,
        target: WorktreeSessionTarget::LiveSession(summary.id),
    });
    with_sessions.ended.push(WorktreeSessionItem {
        title: "Initial scaffold".into(),
        provider_id: "agent-codex".into(),
        provider_label: "Codex".into(),
        surface_label: "CLI".into(),
        account_label: None,
        updated_at_ms: 200,
        is_live: false,
        target: WorktreeSessionTarget::ExternalCli {
            profile: ProfileLabel::CodexCli,
            session_id: "sess-abc".into(),
            config_dir: None,
        },
    });
    assert!(view.update_data(with_sessions));
    let mut scene2 = Scene::new();
    view.draw(
        &mut scene2,
        &ws,
        &images,
        Affine::IDENTITY,
        false,
        (0.0, 0.0),
    );
}

#[test]
fn worktree_session_sources_cover_all_accounts_and_label_when_multiple() {
    use koru_agent_accounts::{Accounts, CLAUDE, CODEX, State};

    use super::sessions::{
        WorktreeSessionItem, WorktreeSessionTarget, collect_agent_session_sources,
        discover_claude_sessions, encode_claude_project_dir,
    };
    use super::worktree_view::ended_session_subtitle;

    let dir = tempfile::tempdir().unwrap();
    let person = dir.path().join("person");
    std::fs::create_dir_all(person.join(CLAUDE)).unwrap();
    std::fs::create_dir_all(person.join(CODEX)).unwrap();
    let accounts = Accounts::in_root(&dir.path().join("root")).with_person_homes(person.clone());

    // 1. Single account (no managed accounts): no account_label suffix.
    let single = collect_agent_session_sources(
        CLAUDE,
        None,
        person.join(CLAUDE),
        Some(&accounts),
        "Default",
        "Account",
        true,
    );
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].dir, person.join(CLAUDE));
    assert_eq!(single[0].account_label, None);

    // 2. Add Ready ("SL"), NeedsSignIn (email fallback), SigningIn (ignored), Removing (ignored).
    let sl = accounts.add(CLAUDE).unwrap();
    let expired = accounts.add(CLAUDE).unwrap();
    let pending = accounts.add(CLAUDE).unwrap();
    let removing = accounts.add(CLAUDE).unwrap();
    accounts
        .update(|reg| {
            for acc in &mut reg.accounts {
                if acc.id == sl.id {
                    acc.state = State::Ready;
                    acc.name = Some("SL".into());
                } else if acc.id == expired.id {
                    acc.state = State::NeedsSignIn;
                    acc.identity.email = Some("koru@example.com".into());
                } else if acc.id == pending.id {
                    acc.state = State::SigningIn;
                } else if acc.id == removing.id {
                    acc.state = State::Removing;
                }
            }
        })
        .unwrap();

    let multi = collect_agent_session_sources(
        CLAUDE,
        None,
        person.join(CLAUDE),
        Some(&accounts),
        "Default",
        "Account",
        true,
    );
    assert_eq!(multi.len(), 3);
    assert_eq!(multi[0].dir, person.join(CLAUDE));
    assert_eq!(multi[0].account_label.as_deref(), Some("Default"));
    assert_eq!(multi[1].dir, accounts.home(CLAUDE, &sl.id));
    assert_eq!(multi[1].account_label.as_deref(), Some("SL"));
    assert_eq!(multi[2].dir, accounts.home(CLAUDE, &expired.id));
    assert_eq!(multi[2].account_label.as_deref(), Some("koru@example.com"));

    // 3. Respects custom default account name (e.g. Codex default renamed to "SL").
    let codex_koru = accounts.add(CODEX).unwrap();
    accounts
        .update(|reg| {
            reg.default_names.insert(CODEX.into(), "SL".into());
            let acc = reg
                .accounts
                .iter_mut()
                .find(|a| a.id == codex_koru.id)
                .unwrap();
            acc.state = State::Ready;
            acc.name = Some("Koru".into());
        })
        .unwrap();
    let codex_sources = collect_agent_session_sources(
        CODEX,
        Some(person.join(CODEX)),
        person.join(CODEX),
        Some(&accounts),
        "Default",
        "Account",
        true,
    );
    assert_eq!(
        codex_sources.len(),
        2,
        "deduplicates env override == default"
    );
    assert_eq!(codex_sources[0].account_label.as_deref(), Some("SL"));
    assert_eq!(codex_sources[1].account_label.as_deref(), Some("Koru"));

    // 4. Discovering across System default + managed account finds sessions in both homes
    //    and labels their subtitles cleanly.
    let wt_path = r"D:\work\demo\launcher";
    let bucket = encode_claude_project_dir(wt_path);
    let default_bucket = person.join(CLAUDE).join("projects").join(&bucket);
    let sl_bucket = accounts.home(CLAUDE, &sl.id).join("projects").join(&bucket);
    std::fs::create_dir_all(&default_bucket).unwrap();
    std::fs::create_dir_all(&sl_bucket).unwrap();
    std::fs::write(
        default_bucket.join("1452ac5b-17eb-4cc2-a74e-487b9f36f238.jsonl"),
        "{\"type\":\"custom-title\",\"customTitle\":\"From default\"}\n",
    )
    .unwrap();
    std::fs::write(
        sl_bucket.join("99999999-17eb-4cc2-a74e-487b9f36f238.jsonl"),
        "{\"type\":\"custom-title\",\"customTitle\":\"From SL\"}\n",
    )
    .unwrap();

    let mut discovered = Vec::new();
    for src in &multi {
        let (mut found, _, _) = discover_claude_sessions(&src.dir, wt_path, true);
        for item in &mut found {
            item.account_label = src.account_label.clone();
        }
        discovered.extend(found);
    }
    assert_eq!(discovered.len(), 2);
    let by_title = |title: &str| {
        discovered
            .iter()
            .find(|item| item.title == title)
            .expect(title)
    };
    let from_default = by_title("From default");
    assert_eq!(
        ended_session_subtitle(from_default),
        "Claude · CLI · Default"
    );
    assert!(matches!(
        &from_default.target,
        WorktreeSessionTarget::ExternalCli { config_dir: Some(dir), .. } if *dir == person.join(CLAUDE)
    ));
    let from_sl = by_title("From SL");
    assert_eq!(ended_session_subtitle(from_sl), "Claude · CLI · SL");
    assert!(matches!(
        &from_sl.target,
        WorktreeSessionTarget::ExternalCli { config_dir: Some(dir), .. } if *dir == accounts.home(CLAUDE, &sl.id)
    ));

    // Single-account item omits the account suffix.
    let single_item = WorktreeSessionItem {
        account_label: None,
        ..from_default.clone()
    };
    assert_eq!(ended_session_subtitle(&single_item), "Claude · CLI");
}
