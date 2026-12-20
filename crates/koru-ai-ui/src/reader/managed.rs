// SPDX-License-Identifier: MPL-2.0
//! Blocking carrier work for the owned conversation, outside the UI thread.
use super::*;
use crate::managed::{Feed, Opened, Poll, Refreshed};
use crate::managed_navigation::timeline;
use koru_ai_wire::bot_threads::{Command as C, Response as R};
mod rename;

fn malformed() -> koru_ai_wire::Failure {
    koru_ai_wire::Failure {
        code: "invalid_response".into(),
        message: "The conversation response was invalid.".into(),
        retryable: true,
        details: Default::default(),
    }
}
fn navigation(
    client: &koru_api_client::Client,
    snapshot: &koru_ai_wire::bot_threads::Snapshot,
    after: Option<uuid::Uuid>,
    previous: Option<timeline::Stamp>,
    stamp: Option<timeline::Stamp>,
) -> Result<crate::managed_navigation::Page, koru_ai_wire::Failure> {
    let thread = snapshot.conversation.chat.id;
    let R::Cards { items, next } = client.ai().bot_thread(&C::Cards { thread, after })? else {
        return Err(malformed());
    };
    // Read the opening page's statuses on the same worker as later pages.
    // The first Observe establishes the revision for subsequent reuse.
    let references =
        if snapshot.conversation.label.purpose == koru_ai_core::bots::BotChatPurpose::Main {
            timeline::read(&items, previous, stamp, |targets| {
                match client
                    .ai()
                    .bot_thread(&C::ReferenceSummaries {
                        include_global: false,
                        targets,
                        workspace: None,
                    })
                    .ok()?
                {
                    R::ReferenceSummaries { items, .. } => Some(items),
                    _ => None,
                }
            })
        } else {
            timeline::Batch::default()
        };
    Ok(crate::managed_navigation::Page {
        after,
        items,
        next,
        references,
    })
}
fn read(
    client: &koru_api_client::Client,
    thread: ChatId,
) -> Result<koru_ai_wire::bot_threads::Snapshot, koru_ai_wire::Failure> {
    match client.ai().bot_thread(&C::Read { thread })? {
        R::Read { snapshot } if snapshot.conversation.chat.id == thread => Ok(snapshot),
        _ => Err(malformed()),
    }
}
fn attention(
    client: &koru_api_client::Client,
    thread: ChatId,
    after: Option<koru_ai_wire::bot_threads::OperationRef>,
) -> Result<crate::managed_attention::Page, koru_ai_wire::Failure> {
    match client.ai().bot_thread(&C::Attention {
        thread,
        after: after.clone(),
    })? {
        R::Attention { items, next } => Ok(crate::managed_attention::Page { after, items, next }),
        _ => Err(malformed()),
    }
}
enum PollOutcome {
    Refreshed(Box<Refreshed>),
    Observed(Feed),
}

/// True when an observation batch includes a gap or turn/prompt boundary that
/// needs a full snapshot/history/questions refresh right away instead of the
/// lightweight `Observe`-only streaming path.
fn needs_full_refresh(gap: bool, entries: &[koru_ai_wire::bot_threads::Event]) -> bool {
    use koru_ai_wire::bot_threads::AgentEvent as E;
    gap || entries.iter().any(|entry| {
        matches!(
            entry.observation.event,
            E::TurnStarted { .. }
                | E::TurnCompleted { .. }
                | E::TurnCancelled { .. }
                | E::TurnFailed { .. }
                | E::ApprovalRequired { .. }
                | E::ApprovalResolved { .. }
                | E::ApprovalExpired { .. }
                | E::QuestionsRequired { .. }
                | E::QuestionsResolved { .. }
        )
    })
}

fn refreshed(
    client: &koru_api_client::Client,
    poll: Poll,
) -> Result<PollOutcome, koru_ai_wire::Failure> {
    // Read observations first, then their turn identities, then committed
    // messages. A newly started turn is present in the snapshot or has already
    // published into history; events never outrun the snapshot we send.
    let R::Observed {
        boot,
        assign_summary_rev,
        cursor,
        gap,
        entries,
        ..
    } = client.ai().bot_thread(&C::Observe {
        thread: poll.thread,
        boot: poll.boot,
        after: poll.cursor,
    })?
    else {
        return Err(malformed());
    };
    if !poll.full && !needs_full_refresh(gap, &entries) {
        return Ok(PollOutcome::Observed(Feed {
            summary_rev: assign_summary_rev,
            boot,
            cursor,
            gap,
            entries,
        }));
    }
    let snapshot = read(client, poll.thread)?;
    let R::History {
        messages, after, ..
    } = client.ai().bot_thread(&C::Since {
        thread: poll.thread,
        after: poll.after,
    })?
    else {
        return Err(malformed());
    };
    let R::Questions { questions } = client.ai().bot_thread(&C::Questions {
        thread: poll.thread,
    })?
    else {
        return Err(malformed());
    };
    let navigation = navigation(
        client,
        &snapshot,
        poll.navigation_after,
        poll.reference_stamp,
        Some((boot, assign_summary_rev)),
    )?;
    Ok(PollOutcome::Refreshed(Box::new(Refreshed {
        navigation,
        attention: attention(client, poll.thread, poll.attention_after)?,
        snapshot,
        messages,
        after,
        questions,
        feed: Feed {
            summary_rev: assign_summary_rev,
            boot,
            cursor,
            gap,
            entries,
        },
    })))
}

/// Reusable worker thread for `Command::EnginePoll` jobs so a running or idle
/// Bot tab never spawns a new OS thread per poll while still keeping catalog
/// reads off the `Send`/`Stop` command thread.
#[derive(Default)]
pub(super) struct PollWorker {
    tx: Option<SyncSender<Poll>>,
}

impl PollWorker {
    pub(super) fn reset(&mut self) {
        self.tx = None;
    }

    fn dispatch(
        &mut self,
        client: &koru_api_client::Client,
        updates: &UpdateTx,
        alive: &std::sync::Arc<()>,
        poll: Poll,
    ) -> Result<(), ()> {
        if let Some(tx) = &self.tx {
            match tx.try_send(poll) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Full(_)) => return Err(()),
                Err(TrySendError::Disconnected(poll)) => {
                    self.tx = None;
                    return self.spawn_and_send(client, updates, alive, poll);
                }
            }
        }
        self.spawn_and_send(client, updates, alive, poll)
    }

    fn spawn_and_send(
        &mut self,
        client: &koru_api_client::Client,
        updates: &UpdateTx,
        alive: &std::sync::Arc<()>,
        poll: Poll,
    ) -> Result<(), ()> {
        let (tx, rx) = sync_channel::<Poll>(2);
        let client = client.clone();
        let updates = updates.clone();
        let alive = std::sync::Arc::downgrade(alive);
        let started = std::thread::Builder::new()
            .name("koru-owned-conversation-read".into())
            .spawn(move || {
                while let Ok(poll) = rx.recv() {
                    if alive.upgrade().is_none() {
                        return;
                    }
                    let thread = poll.thread;
                    let result = refreshed(&client, poll);
                    if alive.upgrade().is_none() {
                        return;
                    }
                    let update = match result {
                        Ok(PollOutcome::Refreshed(value)) => Update::EngineRefreshed(value),
                        Ok(PollOutcome::Observed(feed)) => Update::EngineObserved { thread, feed },
                        Err(failure) => Update::EnginePollFailed { thread, failure },
                    };
                    let _ = updates.send(update);
                }
            });
        match started {
            Ok(_) => {
                let sent = tx.try_send(poll).is_ok();
                self.tx = Some(tx);
                if sent { Ok(()) } else { Err(()) }
            }
            Err(_) => Err(()),
        }
    }
}

pub(super) fn handle(
    client: &koru_api_client::Client,
    updates: &UpdateTx,
    alive: &std::sync::Arc<()>,
    poll_worker: &mut PollWorker,
    command: &Command,
) -> bool {
    match command {
        Command::RoutineReview {
            thread,
            request,
            command,
        } => {
            let _ = updates.send(Update::RoutineReview {
                thread: *thread,
                request: *request,
                result: client.ai().bot_routine(command),
            });
            true
        }
        Command::Boot(Some(thread), _) | Command::Read(thread) => {
            let snapshot = match read(client, *thread) {
                Ok(snapshot) => snapshot,
                Err(_) => {
                    let _ = updates.send(Update::Unavailable {
                        chat: Some(*thread),
                        reason: crate::owned::Unavailable::Unreachable,
                    });
                    return true;
                }
            };
            let opened = (|| {
                let settings = if matches!(command, Command::Boot(..)) {
                    Some(client.ai().provider_settings()?)
                } else {
                    None
                };
                let R::History {
                    messages,
                    before,
                    after,
                } = client.ai().bot_thread(&C::History {
                    thread: *thread,
                    before: None,
                })?
                else {
                    return Err(malformed());
                };
                let R::Questions { questions } =
                    client.ai().bot_thread(&C::Questions { thread: *thread })?
                else {
                    return Err(malformed());
                };
                Ok(Opened {
                    navigation: navigation(client, &snapshot, None, None, None)?,
                    attention: attention(client, *thread, None)?,
                    snapshot,
                    messages,
                    before,
                    after,
                    settings,
                    questions,
                })
            })();
            let update = match opened {
                Ok(opened) => Update::EngineOpened(Box::new(opened)),
                Err(_) => Update::Unavailable {
                    chat: Some(*thread),
                    reason: crate::owned::Unavailable::Unreachable,
                },
            };
            let _ = updates.send(update);
            true
        }
        Command::Rename(thread, request) => {
            let update = match rename::run(*thread, &request.title, |command| {
                client.ai().bot_thread(&command)
            }) {
                Ok(chat) => Update::Renamed(chat),
                Err(failure) => Update::RenameFailed(*thread, failure),
            };
            let _ = updates.send(update);
            true
        }
        Command::Engine { thread, command } => {
            let update = match client.ai().bot_thread(command) {
                Ok(reply) => Update::EngineReply {
                    thread: *thread,
                    reply,
                },
                Err(failure) => Update::EngineFailed {
                    thread: *thread,
                    command: command.clone(),
                    failure,
                },
            };
            let _ = updates.send(update);
            true
        }
        Command::EnginePoll(poll) => {
            let poll = Poll {
                reference_stamp: poll.reference_stamp,
                navigation_after: poll.navigation_after,
                attention_after: poll.attention_after.clone(),
                thread: poll.thread,
                after: poll.after,
                boot: poll.boot,
                cursor: poll.cursor,
                full: poll.full,
            };
            // The surface admits only one observation job. A slow catalog read
            // cannot hold its Send/Stop command thread behind that job.
            let thread = poll.thread;
            if poll_worker.dispatch(client, updates, alive, poll).is_err() {
                let _ = updates.send(Update::EnginePollFailed {
                    thread,
                    failure: unreachable_failure("The conversation could not be refreshed.".into()),
                });
            }
            true
        }
        // A command whose ownership was not translated is never sent to the
        // ordinary AI repository: every owned conversation belongs to the engine.
        Command::Boot(None, _)
        | Command::Create(_)
        | Command::ListChats(_)
        | Command::Usage(_)
        | Command::ClearHistory(_)
        | Command::ClearUsage(_)
        | Command::Send(_)
        | Command::ObserveAttempt(..)
        | Command::StopObserving(..)
        | Command::Cancel(_)
        | Command::Steer(..)
        | Command::Retry(..)
        | Command::Branch(..)
        | Command::Pin(..)
        | Command::UpdateModel(..)
        | Command::UpdateAgentSettings(..)
        | Command::UpdatePrivacy(..)
        | Command::UpdateFolder(..)
        | Command::UpdateToolPolicy(..)
        | Command::AddGrants(..)
        | Command::Restage(..)
        | Command::CopyWorkspaceFile(..)
        | Command::ApproveTool(_)
        | Command::DenyTool(_)
        | Command::DecideTool(..)
        | Command::AnswerQuestions(..)
        | Command::Export(..) => {
            let failure = koru_ai_wire::Failure {
                code: "not_supported".into(),
                message: "The conversation owner does not offer this action.".into(),
                retryable: false,
                details: Default::default(),
            };
            let update = if matches!(command, Command::Send(_)) {
                Update::SendFailed(failure)
            } else {
                Update::Failure(failure.message)
            };
            let _ = updates.send(update);
            true
        }
        _ => false,
    }
}
