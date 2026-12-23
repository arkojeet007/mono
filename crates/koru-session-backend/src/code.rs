// SPDX-License-Identifier: MPL-2.0

//! Off-thread worker for Koru Projects worktree requests.
//!
//! Runs on its own independent `SessionClient` connections (one lane for reads,
//! one lane for mutations) so Git latency never holds the backend command
//! connection that carries terminal input, resize, or approval answers.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

use koru_session_client::{ClientError, SessionClient};
use koru_session_protocol::{
    ErrorCode, PendingTaskResult, ProjectGitSettings, ProjectId, RemovalCheck,
    RemoveWorktreeOutcome, SessionFailure, WorktreeCreateProgress, WorktreeCreated,
    WorktreeListOutcome, WorktreeStartSpec, WorktreeStatus,
};

use super::{BackendEvent, BackendSink, protocol_offer, send};

/// A Koru Projects request dispatched through `InteractionSender::code_request`.
#[derive(Clone, Debug)]
pub enum CodeRequest {
    ListWorktrees {
        project: ProjectId,
    },
    WorktreeStatus {
        project: ProjectId,
        path: String,
    },
    CreateWorktree {
        project: ProjectId,
        name: String,
        base: String,
        folder: Option<String>,
        start: Option<WorktreeStartSpec>,
    },
    /// How far the running creation of `name` has got. A read, so it travels
    /// on the other connection from the creation it asks about.
    CreateProgress {
        project: ProjectId,
        name: String,
    },
    PendingTask {
        project: ProjectId,
        path: String,
    },
    TaskDelivered {
        project: ProjectId,
        path: String,
    },
    SetWorktreeChat {
        project: ProjectId,
        path: String,
        chat: String,
        profile: String,
        agent: String,
        model: String,
        mode: String,
    },
    CheckRemoval {
        project: ProjectId,
        path: String,
    },
    RemoveWorktree {
        project: ProjectId,
        path: String,
        anyway: bool,
        delete_branch: bool,
    },
    ProjectGitSettings {
        project: ProjectId,
    },
    SetProjectGitSettings {
        project: ProjectId,
        settings: ProjectGitSettings,
    },
}

impl CodeRequest {
    fn is_mutation(&self) -> bool {
        matches!(
            self,
            Self::CreateWorktree { .. }
                | Self::TaskDelivered { .. }
                | Self::SetWorktreeChat { .. }
                | Self::RemoveWorktree { .. }
                | Self::SetProjectGitSettings { .. }
        )
    }
}

/// Answer delivered back to the window via `BackendEvent::Code`.
#[derive(Clone, Debug)]
pub enum CodeResponse {
    Worktrees {
        project: ProjectId,
        outcome: WorktreeListOutcome,
    },
    WorktreeStatus {
        project: ProjectId,
        path: String,
        status: WorktreeStatus,
    },
    WorktreeCreated {
        project: ProjectId,
        created: WorktreeCreated,
    },
    /// `None` when the creation has ended, never started, or the host is
    /// too old to say.
    CreateProgress {
        project: ProjectId,
        name: String,
        progress: Option<WorktreeCreateProgress>,
    },
    PendingTask {
        project: ProjectId,
        path: String,
        result: PendingTaskResult,
    },
    TaskDelivered {
        project: ProjectId,
        path: String,
    },
    WorktreeChatSet {
        project: ProjectId,
        path: String,
    },
    RemovalCheck {
        project: ProjectId,
        path: String,
        check: RemovalCheck,
    },
    WorktreeRemoved {
        project: ProjectId,
        path: String,
        outcome: RemoveWorktreeOutcome,
    },
    ProjectGitSettings {
        project: ProjectId,
        settings: ProjectGitSettings,
    },
    ProjectGitSettingsSaved {
        project: ProjectId,
    },
}

struct Job {
    request_id: u64,
    request: CodeRequest,
}

#[derive(Default)]
struct LaneState {
    queue: VecDeque<Job>,
    stopped: bool,
}

struct Lane {
    shared: Arc<(Mutex<LaneState>, Condvar)>,
}

impl Lane {
    fn spawn<S: BackendSink>(name: &'static str, endpoint: koru_ipc::Endpoint, sink: S) -> Self {
        let shared = Arc::new((Mutex::new(LaneState::default()), Condvar::new()));
        let worker = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name(name.into())
            .stack_size(512 * 1024)
            .spawn(move || {
                let mut client: Option<SessionClient> = None;
                loop {
                    let job = {
                        let (lock, ready) = &*worker;
                        let mut state = lock.lock().unwrap_or_else(|held| held.into_inner());
                        while !state.stopped && state.queue.is_empty() {
                            state = ready.wait(state).unwrap_or_else(|held| held.into_inner());
                        }
                        if state.stopped {
                            break;
                        }
                        match state.queue.pop_front() {
                            Some(job) => job,
                            None => continue,
                        }
                    };

                    let result = execute_on_client(&endpoint, &mut client, job.request);
                    send(
                        &sink,
                        BackendEvent::Code {
                            request_id: job.request_id,
                            result,
                        },
                    );
                }
            });
        if spawned.is_err() {
            shared
                .0
                .lock()
                .unwrap_or_else(|held| held.into_inner())
                .stopped = true;
        }
        Self { shared }
    }

    fn enqueue(&self, request_id: u64, request: CodeRequest) -> bool {
        let mut state = self
            .shared
            .0
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        if state.stopped || state.queue.len() >= 64 {
            return false;
        }
        state.queue.push_back(Job {
            request_id,
            request,
        });
        self.shared.1.notify_one();
        true
    }
}

impl Drop for Lane {
    fn drop(&mut self) {
        let mut state = self
            .shared
            .0
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        state.stopped = true;
        state.queue.clear();
        self.shared.1.notify_all();
    }
}

pub(crate) struct Worker {
    reads: Lane,
    mutations: Lane,
}

impl Worker {
    pub fn spawn<S: BackendSink>(endpoint: koru_ipc::Endpoint, sink: S) -> Self {
        Self {
            reads: Lane::spawn("koru-code-reads", endpoint.clone(), sink.clone()),
            mutations: Lane::spawn("koru-code-mutations", endpoint, sink),
        }
    }

    pub fn submit(&self, request_id: u64, request: CodeRequest) -> bool {
        if request.is_mutation() {
            self.mutations.enqueue(request_id, request)
        } else {
            self.reads.enqueue(request_id, request)
        }
    }
}

/// Execute one Koru Projects request synchronously on a fresh session-host
/// connection. Intended for dedicated background worker threads (such as the
/// *Start agent* custody flow), never the window thread.
pub fn code_call_blocking(
    root: Option<&std::path::Path>,
    request: CodeRequest,
) -> Result<CodeResponse, SessionFailure> {
    let endpoint = super::direct_endpoint(root).map_err(|err| SessionFailure {
        code: ErrorCode::HostUnavailable,
        message: err.to_string(),
    })?;
    let mut slot = None;
    execute_on_client(&endpoint, &mut slot, request)
}

fn execute_on_client(
    endpoint: &koru_ipc::Endpoint,
    slot: &mut Option<SessionClient>,
    request: CodeRequest,
) -> Result<CodeResponse, SessionFailure> {
    if slot.is_none() {
        *slot = Some(
            SessionClient::connect(endpoint, "koru-code-worker", protocol_offer())
                .map_err(map_client_error)?,
        );
    }
    let Some(client) = slot.as_ref() else {
        return Err(SessionFailure {
            code: ErrorCode::HostUnavailable,
            message: "session host unavailable".to_owned(),
        });
    };
    let outcome = run_once(client, request.clone());
    match outcome {
        Ok(resp) => Ok(resp),
        Err(ClientError::Disconnected | ClientError::Ipc(_)) => {
            // Reconnect once on a stale connection, then retry read-only requests.
            *slot = None;
            if request.is_mutation() {
                return Err(SessionFailure {
                    code: ErrorCode::HostUnavailable,
                    message: "session host disconnected".to_owned(),
                });
            }
            let fresh = SessionClient::connect(endpoint, "koru-code-worker", protocol_offer())
                .map_err(map_client_error)?;
            let retry = run_once(&fresh, request).map_err(map_client_error);
            if retry.is_ok() {
                *slot = Some(fresh);
            }
            retry
        }
        Err(error) => Err(map_client_error(error)),
    }
}

fn run_once(client: &SessionClient, request: CodeRequest) -> Result<CodeResponse, ClientError> {
    match request {
        CodeRequest::ListWorktrees { project } => Ok(CodeResponse::Worktrees {
            project,
            outcome: client.list_worktrees(project)?,
        }),
        CodeRequest::WorktreeStatus { project, path } => {
            let status = client.worktree_status(project, path.clone())?;
            Ok(CodeResponse::WorktreeStatus {
                project,
                path,
                status,
            })
        }
        CodeRequest::CreateWorktree {
            project,
            name,
            base,
            folder,
            start,
        } => {
            let created = client.create_worktree(project, name, base, folder, start)?;
            Ok(CodeResponse::WorktreeCreated { project, created })
        }
        CodeRequest::CreateProgress { project, name } => {
            let progress = client.create_worktree_progress(project, name.clone())?;
            Ok(CodeResponse::CreateProgress {
                project,
                name,
                progress,
            })
        }
        CodeRequest::PendingTask { project, path } => {
            let result = client.pending_task(project, path.clone())?;
            Ok(CodeResponse::PendingTask {
                project,
                path,
                result,
            })
        }
        CodeRequest::TaskDelivered { project, path } => {
            client.task_delivered(project, path.clone())?;
            Ok(CodeResponse::TaskDelivered { project, path })
        }
        CodeRequest::SetWorktreeChat {
            project,
            path,
            chat,
            profile,
            agent,
            model,
            mode,
        } => {
            client.set_worktree_chat(project, path.clone(), chat, profile, agent, model, mode)?;
            Ok(CodeResponse::WorktreeChatSet { project, path })
        }
        CodeRequest::CheckRemoval { project, path } => {
            let check = client.check_removal(project, path.clone())?;
            Ok(CodeResponse::RemovalCheck {
                project,
                path,
                check,
            })
        }
        CodeRequest::RemoveWorktree {
            project,
            path,
            anyway,
            delete_branch,
        } => {
            let outcome = client.remove_worktree(project, path.clone(), anyway, delete_branch)?;
            Ok(CodeResponse::WorktreeRemoved {
                project,
                path,
                outcome,
            })
        }
        CodeRequest::ProjectGitSettings { project } => {
            let settings = client.project_git_settings(project)?;
            Ok(CodeResponse::ProjectGitSettings { project, settings })
        }
        CodeRequest::SetProjectGitSettings { project, settings } => {
            client.set_project_git_settings(project, settings)?;
            Ok(CodeResponse::ProjectGitSettingsSaved { project })
        }
    }
}

fn map_client_error(error: ClientError) -> SessionFailure {
    match error {
        ClientError::Session(failure) => failure,
        ClientError::Protocol(refusal) => refusal.error,
        ClientError::TimedOut => SessionFailure {
            code: ErrorCode::HostUnavailable,
            message: "session host request timed out".to_owned(),
        },
        ClientError::Ipc(message) | ClientError::Handshake(message) => SessionFailure {
            code: ErrorCode::HostUnavailable,
            message,
        },
        ClientError::Disconnected => SessionFailure {
            code: ErrorCode::HostUnavailable,
            message: "session host disconnected".to_owned(),
        },
        ClientError::UnexpectedResponse => SessionFailure {
            code: ErrorCode::Internal,
            message: "unexpected response from session host".to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **The progress question is a read.** Mutations travel one at a time on
    /// their own connection, and the creation it asks about is holding that
    /// connection for as long as it runs: a question queued behind it would be
    /// answered only once there was nothing left to ask.
    #[test]
    fn a_progress_question_does_not_wait_behind_the_creation_it_asks_about() {
        let project = ProjectId::mint();
        let create = CodeRequest::CreateWorktree {
            project,
            name: "evernote".into(),
            base: "origin/main".into(),
            folder: None,
            start: None,
        };
        let ask = CodeRequest::CreateProgress {
            project,
            name: "evernote".into(),
        };
        assert!(create.is_mutation());
        assert!(!ask.is_mutation());
    }
}
