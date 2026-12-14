// SPDX-License-Identifier: MPL-2.0

//! The idempotent 5-step **Start agent** procedure (TECHNICAL.final §7, §13).
//!
//! Pure over [`AiGatewayPort`] and [`WorktreeHostPort`] so every custody edge
//! case (interrupted create, folder/mode setter failure, chat with other
//! messages, wrong folder, wrong Profile, lost send ack, first start on a
//! worktree with no recorded chat) is tested without network or disk.

use koru_git::paths_equal;
use koru_session_protocol::{PendingTaskResult, ProjectId, WorktreeSummary};

/// Recorded or chosen agent settings for starting a worktree chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentStartChoices {
    pub profile: String,
    pub agent: String,
    pub model: String,
    pub mode: String,
}

/// Snapshot of a Koru AI chat returned by reading it from the gateway.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatSnapshot {
    pub chat_id: String,
    pub title: String,
    pub agent_working_folder: Option<String>,
    pub agent_mode: Option<String>,
    /// User message bodies currently stored in the chat's history.
    pub user_messages: Vec<String>,
    /// Total message count (user + assistant + system).
    pub total_messages: usize,
}

/// Gateway seam for Koru AI chat operations (existing routes only, §8).
pub trait AiGatewayPort {
    /// Read a chat and its messages; returns `Ok(None)` when the chat does not exist.
    fn read_chat(&self, chat_id: &str) -> Result<Option<ChatSnapshot>, String>;
    /// Create a chat with a client-supplied `chat_id` (idempotent on replay).
    fn create_chat(
        &self,
        chat_id: &str,
        title: &str,
        profile: &str,
        agent: &str,
        model: &str,
    ) -> Result<ChatSnapshot, String>;
    /// Set the chat's working folder (existing setter; only valid before first message).
    fn set_chat_folder(&self, chat_id: &str, folder: &str) -> Result<(), String>;
    /// Set the chat's agent approval mode (existing setter).
    fn set_chat_mode(&self, chat_id: &str, mode: &str) -> Result<(), String>;
    /// Send the task as a user message; returns `Ok(())` once the chat accepts it into history.
    fn send_message(&self, chat_id: &str, text: &str) -> Result<(), String>;
}

/// Session-host seam for task custody and first-chat recording.
pub trait WorktreeHostPort {
    fn pending_task(&self, project: ProjectId, path: &str) -> Result<PendingTaskResult, String>;
    fn task_delivered(&self, project: ProjectId, path: &str) -> Result<(), String>;
    #[allow(clippy::too_many_arguments)]
    fn set_worktree_chat(
        &self,
        project: ProjectId,
        path: &str,
        chat: &str,
        profile: &str,
        agent: &str,
        model: &str,
        mode: &str,
    ) -> Result<(), String>;
}

/// Result of running [`start_agent`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartAgentOutcome {
    /// Chat is ready and open; if there was a pending task it is now in the
    /// chat and `koru-task` has been cleared.
    Ready {
        chat_id: String,
        /// `true` if this call sent the task; `false` if no task or already delivered.
        sent_task: bool,
    },
    /// The chat already has other messages (e.g. typed from Chats): open the
    /// chat and show the task above the composer with *Send task* (§7 step 4).
    NeedsManualSend { chat_id: String, task: String },
    /// Worktree belongs to another Profile; window must ask the person to switch (Q3).
    WrongProfile { required_profile: String },
    /// Chat already has messages and runs in another folder or none; nothing sent (§7 step 2).
    FolderMismatch { chat_id: String },
    /// `koru-task` exists on disk but could not be read (§6).
    TaskUnreadable { message: String },
    /// A step failed (e.g. create/folder/mode/send); task is kept untouched (§7, §9).
    Failed { message: String },
}

/// Execute the 5-step **Start agent** custody procedure (§7).
#[allow(clippy::too_many_arguments)]
pub fn start_agent(
    project: ProjectId,
    worktree: &WorktreeSummary,
    window_profile: &str,
    window_choices: &AgentStartChoices,
    mint_chat_id: impl FnOnce() -> String,
    ai: &dyn AiGatewayPort,
    host: &dyn WorktreeHostPort,
    case_insensitive: bool,
) -> StartAgentOutcome {
    // Profile check (Q3, 2026-11-30):
    // - Recorded Profile must match the window's Profile.
    // - Worktree with no chat yet records the window's Profile + choices + minted chat id.
    let (chat_id, choices) = if let Some(koru) = &worktree.koru
        && let Some(rec_chat) = &koru.chat
    {
        if let Some(rec_profile) = &koru.profile
            && rec_profile != window_profile
        {
            return StartAgentOutcome::WrongProfile {
                required_profile: rec_profile.clone(),
            };
        }
        (
            rec_chat.clone(),
            AgentStartChoices {
                profile: koru
                    .profile
                    .clone()
                    .unwrap_or_else(|| window_profile.to_owned()),
                agent: koru
                    .agent
                    .clone()
                    .unwrap_or_else(|| window_choices.agent.clone()),
                model: koru
                    .model
                    .clone()
                    .unwrap_or_else(|| window_choices.model.clone()),
                mode: koru
                    .mode
                    .clone()
                    .unwrap_or_else(|| window_choices.mode.clone()),
            },
        )
    } else {
        // No recorded chat yet: mint chat id and record the four keys first, `chat` last (§6, §7).
        let minted = mint_chat_id();
        if let Err(message) = host.set_worktree_chat(
            project,
            &worktree.path,
            &minted,
            &window_choices.profile,
            &window_choices.agent,
            &window_choices.model,
            &window_choices.mode,
        ) {
            return StartAgentOutcome::Failed { message };
        }
        (minted, window_choices.clone())
    };

    // Read pending task first so an unreadable task surfaces honestly (§6).
    let pending_task = match host.pending_task(project, &worktree.path) {
        Ok(PendingTaskResult::Task { text }) => Some(text),
        Ok(PendingTaskResult::None) => None,
        Ok(PendingTaskResult::Unreadable { message }) => {
            return StartAgentOutcome::TaskUnreadable { message };
        }
        Err(message) => return StartAgentOutcome::Failed { message },
    };

    // Step 1: Read the recorded chat; create it only if it does not exist.
    let chat = match ai.read_chat(&chat_id) {
        Ok(Some(existing)) => existing,
        Ok(None) => match ai.create_chat(
            &chat_id,
            &worktree.name,
            &choices.profile,
            &choices.agent,
            &choices.model,
        ) {
            Ok(created) => created,
            Err(message) => return StartAgentOutcome::Failed { message },
        },
        Err(message) => return StartAgentOutcome::Failed { message },
    };

    // Step 2: Make the chat ready.
    if chat.total_messages == 0 {
        let folder_matches = chat
            .agent_working_folder
            .as_deref()
            .is_some_and(|f| paths_equal(f, &worktree.path, case_insensitive));
        if !folder_matches {
            if let Err(message) = ai.set_chat_folder(&chat_id, &worktree.path) {
                return StartAgentOutcome::Failed { message };
            }
        }
        if !choices.mode.is_empty() && chat.agent_mode.as_deref() != Some(choices.mode.as_str()) {
            if let Err(message) = ai.set_chat_mode(&chat_id, &choices.mode) {
                return StartAgentOutcome::Failed { message };
            }
        }
    } else {
        // Chat already has messages: leave title/model/mode/folder alone,
        // but verify it actually runs in this worktree before sending anything!
        let folder_matches = chat
            .agent_working_folder
            .as_deref()
            .is_some_and(|f| paths_equal(f, &worktree.path, case_insensitive));
        if !folder_matches {
            return StartAgentOutcome::FolderMismatch { chat_id };
        }
    }

    // No pending task -> chat is ready and open.
    let Some(task) = pending_task else {
        return StartAgentOutcome::Ready {
            chat_id,
            sent_task: false,
        };
    };

    // Step 3: Look for the exact task text in the chat's user messages.
    if chat.user_messages.iter().any(|m| m == &task) {
        // Already delivered: go directly to step 5 (clear `koru-task`).
        if let Err(message) = host.task_delivered(project, &worktree.path) {
            return StartAgentOutcome::Failed { message };
        }
        return StartAgentOutcome::Ready {
            chat_id,
            sent_task: false,
        };
    }

    // Step 4: Send the task.
    if chat.total_messages > 0 {
        // Chat already has other messages (person typed from Chats): show above composer
        // with *Send task* and never clear unsent (§7 step 4).
        return StartAgentOutcome::NeedsManualSend { chat_id, task };
    }

    if let Err(message) = ai.send_message(&chat_id, &task) {
        return StartAgentOutcome::Failed { message };
    }

    // Step 5: Clear `koru-task` ONLY after the send was acknowledged.
    if let Err(message) = host.task_delivered(project, &worktree.path) {
        return StartAgentOutcome::Failed { message };
    }

    StartAgentOutcome::Ready {
        chat_id,
        sent_task: true,
    }
}

/// Explicit send triggered by the person clicking *Send task* on a chat that
/// already had other messages (§7 step 4).
pub fn send_pending_task_manually(
    project: ProjectId,
    worktree_path: &str,
    chat_id: &str,
    task: &str,
    ai: &dyn AiGatewayPort,
    host: &dyn WorktreeHostPort,
) -> Result<(), String> {
    ai.send_message(chat_id, task)?;
    host.task_delivered(project, worktree_path)?;
    Ok(())
}
