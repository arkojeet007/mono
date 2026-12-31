// SPDX-License-Identifier: MPL-2.0
//! A purge waits for final worker reports without blocking the actor. The
//! connection and the actor share one deadline, including time in the queue.

use super::{ActorCommand, Arc, Database, Duration, Error, Reply, TIMEOUT, Uuid, mpsc, now_ms};
use crate::{
    capacity::Admission,
    messages::Person,
    person::{self, Purge},
};
use std::{sync::Mutex, time::Instant};

const WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Pending,
    Expired,
    Executing,
}

struct Budget {
    deadline: Instant,
    phase: Mutex<Phase>,
}

impl Budget {
    /// Sample inside the lock. A timed out client must never be told it
    /// cancelled a deletion whose execution the actor already claimed.
    fn check(&self, now: &impl Fn() -> Instant, begin: bool) -> Phase {
        let mut phase = self
            .phase
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *phase == Phase::Pending {
            if now() >= self.deadline {
                *phase = Phase::Expired;
            } else if begin {
                *phase = Phase::Executing;
            }
        }
        *phase
    }

    fn wait(&self, answer: mpsc::Receiver<Reply>, now: &impl Fn() -> Instant) -> Reply {
        let mut deadline = self.deadline;
        loop {
            match answer.recv_timeout(deadline.saturating_duration_since(now())) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Reply::Refused(Error::EngineUnavailable);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => match self.check(now, false) {
                    Phase::Expired => return Reply::Refused(Error::TurnRunning),
                    Phase::Executing => {
                        // Execution is irrevocable. A transport timeout is an
                        // unknown outcome, recoverable by receipt only.
                        if deadline != self.deadline {
                            return Reply::Refused(Error::EngineUnavailable);
                        }
                        deadline += TIMEOUT - WAIT;
                    }
                    Phase::Pending => continue,
                },
            }
        }
    }
}

pub(super) struct Request {
    who: Person,
    purge: Purge,
    budget: Arc<Budget>,
    reply: mpsc::SyncSender<Reply>,
    parked: bool,
}

pub(super) fn submit(
    request: person::Request,
    actor: &mpsc::SyncSender<ActorCommand>,
    now: impl Fn() -> Instant,
) -> Reply {
    let budget = Arc::new(Budget {
        deadline: now() + WAIT,
        phase: Mutex::new(Phase::Pending),
    });
    if let Err(error) = request.validate() {
        return Reply::Refused(error);
    }
    let Some(purge) = request.command.purge() else {
        return Reply::Refused(Error::InvalidRequest);
    };
    let (reply, answer) = mpsc::sync_channel(1);
    let job = Request {
        who: Person {
            owner: request.owner,
            sender: request.sender,
        },
        purge,
        budget: budget.clone(),
        reply,
        parked: false,
    };
    if actor.try_send(ActorCommand::Purge(job)).is_err() {
        return Reply::Refused(Error::EngineUnavailable);
    }
    budget.wait(answer, &now)
}

#[derive(Default)]
pub(super) struct Pending(Vec<Request>);

impl Pending {
    pub(super) fn push(&mut self, request: Request) {
        self.0.push(request);
    }

    /// Check the in-memory reservations on every wake. No open transaction
    /// or database polling while parked. Returning true requests dispatch,
    /// which refreshes stops on the still-open worker connection.
    pub(super) fn poll(
        &mut self,
        database: &mut Database,
        admission: &Admission,
        stop: impl Fn(Uuid) -> Result<(), Error>,
        now: impl Fn() -> Instant,
    ) -> bool {
        let mut dispatch = false;
        self.0.retain_mut(|request| {
            if request.budget.check(&now, false) == Phase::Expired {
                let _ = request.reply.try_send(Reply::Refused(Error::TurnRunning));
                return false;
            }
            let occupied = admission.any_session(|key| match request.purge {
                Purge::Bot { bot, .. } => key.bot == bot,
                Purge::Thread { thread, .. } => key.thread == thread,
            });
            if request.parked && occupied {
                return true;
            }
            #[cfg(all(windows, feature = "cloud-bot-preview", not(test)))]
            let _placement = match request.purge {
                Purge::Bot { bot, id }
                | Purge::Thread {
                    bot: Some(bot), id, ..
                } => match crate::cloud_route::local(database.root.as_deref(), bot, id) {
                    Ok(guard) => Some(guard),
                    Err(error) => {
                        let _ = request.reply.try_send(Reply::Refused(error));
                        return false;
                    }
                },
                _ => None,
            };
            let result = request.purge.attempt(
                database,
                &request.who,
                now_ms(),
                || {
                    if request.budget.check(&now, !occupied) == Phase::Expired {
                        return Err(Error::TurnRunning);
                    }
                    dispatch = true;
                    Ok(!occupied)
                },
                &stop,
            );
            let reply = match result {
                Ok(None) => {
                    request.parked = true;
                    return true;
                }
                Ok(Some(receipt)) => {
                    if !receipt.replayed {
                        let _ = database.prune_receipt_answers(now_ms());
                    }
                    serde_json::to_value(receipt)
                        .map_err(|_| Error::InvalidRequest)
                        .and_then(person::Reply::checked)
                        .map(Reply::Person)
                        .unwrap_or_else(Reply::Refused)
                }
                Err(error) => Reply::Refused(error),
            };
            let _ = request.reply.try_send(reply);
            false
        });
        dispatch
    }
}

#[cfg(test)]
mod tests;
