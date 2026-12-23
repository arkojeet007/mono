// SPDX-License-Identifier: MPL-2.0

//! Pure projection of projects, worktrees, sessions and chat status into Code
//! navigator rows (TECHNICAL.final C3, C13, C14, C21).

use std::collections::{HashMap, HashSet};

use koru_chats_ui::ChatStatus;
use koru_git::{most_specific_containing_path, normalize_path_for_compare};
use koru_session_protocol::{
    ManagedState, ProcessState, ProjectId, ProjectSummary, SessionId, SessionOrigin,
    SessionSummary, WorktreeHead, WorktreeListOutcome, WorktreeStatus, WorktreeSummary,
    WorktreeTaskState,
};

/// Live chat status facts supplied by the window for a recorded chat id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChatActivity {
    /// Open chat view reports a reply running.
    pub open_working: bool,
    /// Open chat view reports waiting on the user.
    pub open_needs_you: bool,
    /// Existing unread book reports unseen reply.
    pub unread: bool,
    /// Last activity timestamp (ms) for sorting worktrees (C14).
    pub last_activity_ms: i64,
}

/// One projected worktree row with its nested terminal sessions and live status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectedWorktree {
    pub project_id: ProjectId,
    pub summary: WorktreeSummary,
    pub status: Option<WorktreeStatus>,
    /// Live agent status derived from the session catalog + open chat view + unread book (§7).
    pub agent_status: ChatStatus,
    /// Trailing summary badge (`+12 −3 · ↑2`, or `—` when unknown per C21).
    pub metrics_label: String,
    /// Secondary state label (*Not started*, *Task unreadable*, *Folder missing*,
    /// wrong-profile notice, or inline error).
    pub state_note: Option<String>,
    /// Non-chat, non-run terminal sessions running inside this worktree (C13).
    pub sessions: Vec<SessionSummary>,
    /// True when the worktree belongs to another Profile and cannot start here (Q3).
    pub wrong_profile: Option<String>,
}

/// What sits under one project in the Code navigator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectedProjectBody {
    /// A Git repository: worktree rows (each with its child terminal sessions).
    Worktrees(Vec<ProjectedWorktree>),
    /// Not a Git repository: local folder with its sessions directly underneath.
    LocalFolder(Vec<SessionSummary>),
    /// Git is missing or older than 2.36: shows the needs-Git banner plus any sessions.
    GitUnavailable {
        found_version: Option<String>,
        sessions: Vec<SessionSummary>,
    },
}

/// One project group in the Code navigator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectedProject {
    pub project: ProjectSummary,
    pub body: ProjectedProjectBody,
}

/// Complete projection for the Projects & Worktrees section of the Code navigator.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeProjection {
    pub projects: Vec<ProjectedProject>,
    /// Sessions belonging to no visible project (*Other sessions*, C13).
    pub other_sessions: Vec<SessionSummary>,
}

/// Inputs to [`project_code`], keeping the projection pure and unit-testable.
pub struct ProjectionInput<'a> {
    pub visible_projects: &'a [&'a ProjectSummary],
    pub all_known_project_ids: &'a HashSet<ProjectId>,
    pub worktrees_by_project: &'a HashMap<ProjectId, WorktreeListOutcome>,
    pub statuses_by_path: &'a HashMap<String, WorktreeStatus>,
    pub sessions: &'a [SessionSummary],
    pub run_claimed_sessions: &'a HashSet<SessionId>,
    pub chat_activity: &'a HashMap<String, ChatActivity>,
    pub row_errors: &'a HashMap<String, String>,
    pub current_profile_id: Option<&'a str>,
    pub profile_names: &'a HashMap<String, String>,
    pub case_insensitive: bool,
}

/// Compute live `(working, needs_you)` for a chat id from the session catalog (§7).
pub fn catalog_agent_state(sessions: &[SessionSummary], chat_id: &str) -> (bool, bool) {
    let mut working = false;
    let mut needs_you = false;
    for session in sessions {
        let SessionOrigin::Chat {
            chat_id: origin_chat,
        } = &session.origin
        else {
            continue;
        };
        if origin_chat.to_string() != chat_id {
            continue;
        }
        if !matches!(session.process, ProcessState::Running) {
            continue;
        }
        match session.managed {
            Some(ManagedState::Running) => working = true,
            Some(ManagedState::WaitingForApproval | ManagedState::WaitingForInput) => {
                needs_you = true;
            }
            _ => {}
        }
    }
    (working, needs_you)
}

/// Format `+/−` and unpushed commits according to C21 ("Unknown is not zero").
pub fn format_worktree_metrics(status: Option<&WorktreeStatus>) -> String {
    let Some(status) = status else {
        return "—".to_owned();
    };
    let mut parts = Vec::new();
    match &status.changes {
        Some(ch) => {
            if ch.added > 0 || ch.removed > 0 || ch.files > 0 || ch.untracked > 0 {
                parts.push(format!("+{} −{}", ch.added, ch.removed));
                if ch.not_measured > 0 {
                    parts.push(format!("{} binary", ch.not_measured));
                }
            }
        }
        None if status.base.is_some() => {
            parts.push("—".to_owned());
        }
        None => {}
    }
    match status.unpushed {
        Some(n) if n > 0 => parts.push(format!("↑{n}")),
        Some(_) => {}
        None => parts.push("↑—".to_owned()),
    }
    parts.join(" · ")
}

/// **Whether a session is a terminal a person can go to** — the one test the
/// Projects navigator, the launcher and the `@` picker share, so none of them
/// can offer a session the others would not (ADR-000-objectlinks):
///
/// - its process is alive. An ended or failed session is gone (matching tab
///   reconciliation) and must never linger under a project or fall into
///   Unassigned when a project is deleted;
/// - it is not the back end of an AI chat, whose own process is its chat and
///   stays hidden as a terminal row (C13);
/// - no Run has claimed it, **where the caller says which Runs have**: a
///   Run's session stays under its Run (C13) in the navigator and is not
///   offered to link. The launcher passes none and lists a Run's terminal,
///   as it always has.
pub fn terminal_to_go_to(
    session: &SessionSummary,
    run_claimed: Option<&HashSet<SessionId>>,
) -> bool {
    matches!(
        session.process,
        ProcessState::Starting | ProcessState::Running
    ) && !matches!(session.origin, SessionOrigin::Chat { .. })
        && !run_claimed.is_some_and(|claimed| claimed.contains(&session.id))
}

/// Build the Code navigator projection from fixed inputs.
pub fn project_code(input: &ProjectionInput<'_>) -> CodeProjection {
    // Partition non-run, non-chat sessions by project id (C13).
    let mut sessions_by_project: HashMap<Option<ProjectId>, Vec<SessionSummary>> = HashMap::new();
    for session in input.sessions {
        if !terminal_to_go_to(session, Some(input.run_claimed_sessions)) {
            continue;
        }
        let group = match session.project_id {
            Some(id) if input.all_known_project_ids.contains(&id) => Some(id),
            _ => None,
        };
        sessions_by_project
            .entry(group)
            .or_default()
            .push(session.clone());
    }
    for list in sessions_by_project.values_mut() {
        list.sort_by_key(|s| (s.created_at_ms, s.id));
    }

    let mut projected_projects = Vec::with_capacity(input.visible_projects.len());
    for project in input.visible_projects {
        let project_sessions = sessions_by_project
            .remove(&Some(project.id))
            .unwrap_or_default();

        let body = match input.worktrees_by_project.get(&project.id) {
            Some(WorktreeListOutcome::Worktrees { worktrees, .. }) if !worktrees.is_empty() => {
                let projected =
                    project_project_worktrees(project.id, worktrees, project_sessions, input);
                ProjectedProjectBody::Worktrees(projected)
            }
            Some(WorktreeListOutcome::GitUnavailable { found_version }) => {
                ProjectedProjectBody::GitUnavailable {
                    found_version: found_version.clone(),
                    sessions: project_sessions,
                }
            }
            _ => ProjectedProjectBody::LocalFolder(project_sessions),
        };

        projected_projects.push(ProjectedProject {
            project: (*project).clone(),
            body,
        });
    }

    let other_sessions = sessions_by_project.remove(&None).unwrap_or_default();

    CodeProjection {
        projects: projected_projects,
        other_sessions,
    }
}

fn project_project_worktrees(
    project_id: ProjectId,
    worktrees: &[WorktreeSummary],
    sessions: Vec<SessionSummary>,
    input: &ProjectionInput<'_>,
) -> Vec<ProjectedWorktree> {
    let wt_paths: Vec<&str> = worktrees.iter().map(|w| w.path.as_str()).collect();
    let home_idx = worktrees.iter().position(|w| w.home).unwrap_or(0);
    let mut bucketed: Vec<Vec<SessionSummary>> = vec![Vec::new(); worktrees.len()];

    // Assign each terminal session to the most specific worktree containing its cwd,
    // falling back to the project's home row (C13).
    for session in sessions {
        let target_idx = session
            .working_directory
            .as_deref()
            .and_then(|cwd| most_specific_containing_path(cwd, &wt_paths, input.case_insensitive))
            .unwrap_or(home_idx);
        bucketed[target_idx].push(session);
    }

    let mut rows: Vec<(i64, ProjectedWorktree)> = worktrees
        .iter()
        .zip(bucketed)
        .map(|(wt, child_sessions)| {
            let norm_path = normalize_path_for_compare(&wt.path, input.case_insensitive);
            let status = input.statuses_by_path.get(&norm_path).cloned();

            let chat_id = wt.koru.as_ref().and_then(|k| k.chat.as_deref());
            let (cat_working, cat_needs_you) = chat_id
                .map(|cid| catalog_agent_state(input.sessions, cid))
                .unwrap_or((false, false));
            let open_act = chat_id
                .and_then(|cid| input.chat_activity.get(cid))
                .copied()
                .unwrap_or_default();

            let agent_status = ChatStatus::of(
                cat_working || open_act.open_working,
                cat_needs_you || open_act.open_needs_you,
                open_act.unread,
            );

            // Profile check for pending tasks (Q3, 2026-11-30).
            let wrong_profile = wt
                .koru
                .as_ref()
                .and_then(|k| k.profile.as_deref())
                .and_then(|rec_profile| {
                    if input.current_profile_id == Some(rec_profile) {
                        None
                    } else {
                        Some(
                            input
                                .profile_names
                                .get(rec_profile)
                                .cloned()
                                .unwrap_or_else(|| rec_profile.to_owned()),
                        )
                    }
                });

            let state_note = if wt.missing {
                Some("Folder missing".to_owned())
            } else if let Some(err) = input.row_errors.get(&norm_path) {
                Some(err.clone())
            } else if let Some(k) = &wt.koru {
                match k.task {
                    WorktreeTaskState::Unreadable => Some("Task unreadable".to_owned()),
                    WorktreeTaskState::Pending => match &wrong_profile {
                        Some(prof_name) => Some(format!("Not started · switch to {prof_name}")),
                        None => Some("Not started".to_owned()),
                    },
                    WorktreeTaskState::None => None,
                }
            } else {
                None
            };

            let metrics_label = if wt.missing {
                String::new()
            } else {
                format_worktree_metrics(status.as_ref())
            };

            let sort_activity = open_act
                .last_activity_ms
                .max(wt.koru.as_ref().and_then(|k| k.created_ms).unwrap_or(0));

            (
                sort_activity,
                ProjectedWorktree {
                    project_id,
                    summary: wt.clone(),
                    status,
                    agent_status,
                    metrics_label,
                    state_note,
                    sessions: child_sessions,
                    wrong_profile,
                },
            )
        })
        .collect();

    // Sort: home worktree first, then by last agent activity descending, then name ascending (C14).
    rows.sort_by(|(act_a, a), (act_b, b)| {
        b.summary
            .home
            .cmp(&a.summary.home)
            .then_with(|| act_b.cmp(act_a))
            .then_with(|| {
                a.summary
                    .name
                    .to_ascii_lowercase()
                    .cmp(&b.summary.name.to_ascii_lowercase())
            })
    });

    rows.into_iter().map(|(_, row)| row).collect()
}

/// Concise branch label for a worktree row or header.
pub fn format_head_label(head: &WorktreeHead) -> String {
    match head {
        WorktreeHead::Branch { name } => name.clone(),
        WorktreeHead::Detached { oid } => {
            let short = &oid[..oid.len().min(7)];
            format!("detached ({short})")
        }
        WorktreeHead::Unborn => "unborn".to_owned(),
    }
}
