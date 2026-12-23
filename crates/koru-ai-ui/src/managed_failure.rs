// SPDX-License-Identifier: MPL-2.0
//! **A Bot turn that could not start** (Steven, 2026-11-23): the line above
//! the composer says so, followed by *Retry* (which tries to resume the saved
//! provider session and automatically falls back to a fresh provider session
//! rebuilt from Koru's history if resume fails) and *Stop*, which ends the
//! attempt and cancels what was waiting behind it. What the person sent after
//! the failure waits until they choose; nothing retries for ever.
use super::*;
use koru_ai_wire::bot_threads::{self as wire, Command as C};

/// Host action requested from the trashed-Memory failure bar.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MemoryTrashAction {
    Restore,
    ChooseAnother,
}

/// One of the line's actions.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum FailureAction {
    Retry,
    Stop,
    SignIn,
    RestoreMemory,
    ChooseMemory,
}

impl FailureAction {
    pub(crate) const ALL: [Self; 2] = [Self::Retry, Self::Stop];
    pub(crate) const AUTH_REQUIRED: [Self; 3] = [Self::SignIn, Self::Retry, Self::Stop];
    pub(crate) const MEMORY_IN_TRASH: [Self; 2] = [Self::RestoreMemory, Self::ChooseMemory];

    pub(crate) fn words(self) -> koru_i18n::Key {
        match self {
            Self::Retry => koru_i18n::Key::BotsRetry,
            Self::Stop => koru_i18n::Key::BotsEngineStopWaiting,
            Self::SignIn => koru_i18n::Key::BotsEngineSignIn,
            Self::RestoreMemory => koru_i18n::Key::BotsEngineRestoreMemory,
            Self::ChooseMemory => koru_i18n::Key::BotsEngineChooseAnotherMemory,
        }
    }
}

impl ChatSurface {
    /// The host asks only for an assigned conversation with a terminal
    /// reference. Check that the live snapshot still agrees before offering
    /// or sending Retry. A setup failure keeps its existing footer instead.
    pub fn assignment_retry(
        &self,
        thread: ChatId,
        status: koru_ai_core::bots::references::ReferenceStatus,
    ) -> Option<uuid::Uuid> {
        use koru_ai_core::bots::references::ReferenceStatus;
        let state = self.managed.as_ref()?;
        let snapshot = &state.snapshot;
        if state.thread() != thread || snapshot.waiting_messages != 0 || state.gap {
            return None;
        }
        let turn = snapshot
            .turns
            .iter()
            .filter(|t| t.bot == snapshot.conversation.label.bot_id.as_uuid())
            .max_by_key(|t| t.generation)?;
        matches!(
            (status, turn.state.as_str()),
            (ReferenceStatus::Failed, "interrupted") | (ReferenceStatus::Stopped, "stopped")
        )
        .then_some(turn.id)
    }

    pub fn retry_assignment(
        &mut self,
        thread: ChatId,
        status: koru_ai_core::bots::references::ReferenceStatus,
        turn: uuid::Uuid,
    ) -> bool {
        if self.assignment_retry(thread, status) != Some(turn) {
            return false;
        }
        self.queue_command(Command::Engine {
            thread,
            command: C::Retry {
                expected_generation: None,
                id: uuid::Uuid::new_v4(),
                thread,
                turn,
                fresh: false,
            },
        })
    }

    // The engine reports the latest turn per speaker. Generations are
    // local to one Bot, and any member can hold the Room's queue.
    fn blocked_turn(&self) -> Option<&wire::ActiveTurn> {
        let snapshot = &self.managed.as_ref()?.snapshot;
        let turn = if let Some(room) = &snapshot.room {
            snapshot
                .turns
                .iter()
                .filter(|turn| {
                    room.participants
                        .iter()
                        .any(|p| p.bot_id == turn.bot && !p.deleted)
                        && turn.state == "needs_you"
                        && turn.details.get("setup_failure").is_some()
                })
                .max_by_key(|turn| (turn.created_at_ms, turn.id))?
        } else {
            let bot = snapshot.conversation.label.bot_id.as_uuid();
            snapshot
                .turns
                .iter()
                .filter(|turn| turn.bot == bot)
                .max_by_key(|turn| turn.generation)?
        };
        (turn.state == "needs_you" && turn.details.get("setup_failure").is_some()).then_some(turn)
    }

    pub(super) fn room_failure_name(&self) -> Option<&str> {
        let room = self.room_info()?;
        let turn = self.blocked_turn()?;
        room.participants
            .iter()
            .find(|p| p.bot_id == turn.bot)
            .map(|p| p.name.as_str())
    }

    fn latest_setup_failure(&self) -> Option<(wire::Turn, Option<&str>)> {
        let turn = self.blocked_turn()?;
        Some((
            wire::Turn {
                id: turn.id,
                generation: turn.generation,
                worker: turn.worker?,
                // A start that failed before it was granted a session has
                // none, and is named by the nil one (2026-11-25: "CFO is
                // blocked" — its line never showed, so its Retry never could).
                session: turn.session.unwrap_or_default(),
            },
            turn.details["setup_failure"].as_str(),
        ))
    }

    /// The conversation's Bot's newest turn, when it could not start or
    /// stopped unexpectedly mid-turn and waits for the person.
    pub(crate) fn failed_start(&self) -> Option<wire::Turn> {
        let (turn, reason) = self.latest_setup_failure()?;
        if matches!(
            reason,
            Some("unsupported" | "memory_in_trash" | "authentication_required")
        ) {
            return None;
        }
        Some(turn)
    }

    /// The footer copy key for [`Self::failed_start`]: maps closed engine
    /// failure categories to actionable localized copy instead of collapsing
    /// known provider issues into a generic fallback.
    pub(crate) fn failed_start_line_key(&self) -> Option<koru_i18n::Key> {
        let (_, reason) = self.latest_setup_failure()?;
        if matches!(
            reason,
            Some("unsupported" | "memory_in_trash" | "authentication_required")
        ) {
            return None;
        }
        Some(match reason {
            Some("run_ended" | "provider_exited") => koru_i18n::Key::BotsEngineRunEnded,
            Some("rate_limited") => koru_i18n::Key::BotsFailureRateLimited,
            Some("quota_exceeded") => koru_i18n::Key::BotsFailureQuotaExceeded,
            Some("provider_overloaded") => koru_i18n::Key::BotsFailureOverloaded,
            Some("provider_timeout") => koru_i18n::Key::RunFailureTimedOut,
            Some("model_unavailable") => koru_i18n::Key::AiFailureModelUnavailable,
            Some("reasoning_rejected") => koru_i18n::Key::AiAgentReasoningRejected,
            Some("missing_executable") => koru_i18n::Key::TerminalManagedInstallRequired,
            Some("provider_version") => koru_i18n::Key::TerminalManagedProviderIncompatible,
            Some("provider_handshake") => koru_i18n::Key::BotsRoutineFailureHandshake,
            Some("configuration") => koru_i18n::Key::AiFailureConfiguration,
            _ => koru_i18n::Key::BotsEngineCouldNotStart,
        })
    }

    /// **The conversation's Bot's selected account needs sign-in**: offers
    /// *Sign in* (opens Agent providers settings), *Retry*, and *Stop*.
    pub(crate) fn auth_required_start(&self) -> Option<wire::Turn> {
        let (turn, reason) = self.latest_setup_failure()?;
        (reason == Some("authentication_required")).then_some(turn)
    }

    /// **The conversation's Bot's Memory page is in the Trash**: the Bot stops
    /// rather than running without memory, and offers Restore and Choose another.
    pub(crate) fn memory_in_trash_start(&self) -> Option<wire::Turn> {
        let (turn, reason) = self.latest_setup_failure()?;
        (reason == Some("memory_in_trash")).then_some(turn)
    }

    /// **The conversation's Bot's agent cannot run as a Bot** (2026-11-24):
    /// its newest turn was refused for that. The line says so, with Stop
    /// alone, since no retry can start it.
    pub(crate) fn unsupported_start(&self) -> Option<wire::Turn> {
        let (turn, reason) = self.latest_setup_failure()?;
        (reason == Some("unsupported")).then_some(turn)
    }

    /// Retry a turn that stopped because the Bot's Memory page was in the
    /// Trash, once the host has restored the page or bound another.
    pub fn retry_memory_in_trash(&mut self) -> bool {
        let Some(turn) = self.memory_in_trash_start() else {
            return false;
        };
        let thread = self.managed.as_ref().expect("a failed turn").thread();
        let command = C::Retry {
            expected_generation: None,
            id: uuid::Uuid::new_v4(),
            thread,
            turn: turn.id,
            fresh: false,
        };
        self.queue_command(Command::Engine { thread, command })
    }

    /// **Do `action` for the turn that could not start.** `false` when no
    /// turn waits.
    pub(crate) fn run_failure_action(&mut self, action: FailureAction) -> bool {
        match action {
            FailureAction::SignIn => {
                if self.auth_required_start().is_none() {
                    return false;
                }
                self.agent_settings_request = true;
                return true;
            }
            FailureAction::RestoreMemory => {
                if self.memory_in_trash_start().is_none() {
                    return false;
                }
                self.pending_memory_trash_action = Some(MemoryTrashAction::Restore);
                return true;
            }
            FailureAction::ChooseMemory => {
                if self.memory_in_trash_start().is_none() {
                    return false;
                }
                self.pending_memory_trash_action = Some(MemoryTrashAction::ChooseAnother);
                return true;
            }
            _ => {}
        }
        let Some(turn) = self
            .failed_start()
            .or_else(|| {
                self.auth_required_start()
                    .filter(|_| matches!(action, FailureAction::Retry | FailureAction::Stop))
            })
            .or_else(|| {
                self.unsupported_start()
                    .filter(|_| action == FailureAction::Stop)
            })
        else {
            return false;
        };
        let thread = self.managed.as_ref().expect("a failed turn").thread();
        let id = uuid::Uuid::new_v4();
        let command = match action {
            FailureAction::Retry => C::Retry {
                expected_generation: None,
                id,
                thread,
                turn: turn.id,
                fresh: false,
            },
            FailureAction::Stop if self.room_info().is_some() => C::StopRoom {
                id,
                thread,
                target: turn.id,
            },
            FailureAction::Stop => C::Stop { id, turn },
            FailureAction::SignIn | FailureAction::RestoreMemory | FailureAction::ChooseMemory => {
                unreachable!()
            }
        };
        self.queue_command(Command::Engine { thread, command })
    }
}

#[cfg(test)]
mod tests;
