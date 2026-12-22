// SPDX-License-Identifier: MPL-2.0
//! Routine creation retains one exact command across uncertain delivery. The
//! existing delegation host supplies the modal/input and recurrence editor;
//! this module owns the Bot form and its native creation lifecycle.
use super::BotView;
use crate::bots::link::{Command, Failure};
use crate::bots::routines::control::{Refusal, refusal_words};
use koru_ai_core::bots::BotId;
use koru_api_client::bot_routines as wire;
use koru_i18n::Key as Words;
use uuid::Uuid;

pub(crate) mod form;
use crate::bots::routines::control::TimingAnswer;
pub(crate) use koru_ai_core::bots::queue::Level as Importance;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Fields {
    pub name: koru_delegate_schedule::ScheduleName,
    pub recurrence: koru_recurrence::RecurrenceRule,
    pub objective: Option<String>,
    pub run: Option<koru_ai_core::bots::routines::RoutineRun>,
}

#[derive(Clone, Copy)]
pub(crate) struct Choice {
    id: Uuid,
    level: Importance,
    refresh_detail: bool,
}

/// A definition has a revision. A level has a separate receipt and no
/// definition revision. In particular a field edit never echoes an old level.
#[derive(Default)]
pub(crate) struct Edit {
    pub baseline: Importance,
    pub saved: Option<Fields>,
    submitted: Option<Fields>,
    after_level: Option<Fields>,
    fields_error: Option<Words>,
    outstanding: Option<Choice>,
    retry: Option<Choice>,
    level_error: Option<Words>,
    pub error: Option<Words>,
}

impl Edit {
    pub fn failed(&self) -> bool {
        self.fields_error.is_some() || self.level_error.is_some()
    }

    pub fn begin(
        &mut self,
        fields: Fields,
        level: Importance,
        supported: bool,
    ) -> (bool, Option<Choice>) {
        self.fields_error = None;
        self.level_error = None;
        self.error = None;
        self.submitted = (self.saved.as_ref() != Some(&fields)).then_some(fields);
        self.after_level = None;
        self.outstanding = None;
        if self.baseline != level || self.retry.is_some() {
            if supported {
                let id = self
                    .retry
                    .filter(|r| r.level == level)
                    .map(|r| r.id)
                    .unwrap_or_else(Uuid::new_v4);
                self.after_level = self.submitted.take();
                let choice = Choice {
                    id,
                    level,
                    refresh_detail: self.after_level.is_none(),
                };
                self.outstanding = Some(choice);
                self.retry = Some(choice);
            } else {
                self.submitted = None;
                self.level_error = Some(Words::ImportanceRejected);
            }
        }
        (self.submitted.is_some(), self.outstanding)
    }

    pub fn fields_refused(&mut self, words: Words) {
        self.submitted = None;
        self.fields_error = Some(words);
    }

    /// The owner confirmed priority. Send the rest of this Save once.
    pub fn next_fields(&mut self) -> Option<Fields> {
        let fields = self.after_level.take()?;
        self.submitted = Some(fields.clone());
        Some(fields)
    }

    pub fn finish(
        &mut self,
        fields: Option<TimingAnswer>,
        busy: bool,
        level: Option<(Uuid, Result<(), Words>)>,
    ) -> Option<Result<(), Words>> {
        if self.submitted.is_some() {
            match fields {
                Some(TimingAnswer::Applied) => self.saved = self.submitted.take(),
                Some(TimingAnswer::Problem(words)) => self.fields_refused(words),
                None if !busy => self.fields_refused(Words::BotsRoutineChecking),
                None => {}
            }
        }
        if let Some((request, result)) = level
            && let Some(choice) = self.outstanding.filter(|c| c.id == request)
        {
            self.outstanding = None;
            match result {
                Ok(()) => {
                    self.baseline = choice.level;
                    self.retry = None;
                }
                Err(words) => {
                    self.level_error = Some(words);
                    if words == Words::ImportanceRejected {
                        self.retry = None;
                    }
                }
            }
        }
        if self.submitted.is_some() || self.outstanding.is_some() {
            return None;
        }
        self.error = self.fields_error.and(self.level_error);
        Some(if let Some(words) = self.fields_error {
            Err(if words == Words::BotsRoutineChecking {
                words
            } else {
                Words::RoutineFieldsFailed
            })
        } else if let Some(words) = self.level_error {
            Err(words)
        } else {
            Ok(())
        })
    }
}

#[derive(Default)]
pub(crate) struct Creation {
    pending: Option<wire::Command>,
    pub level_pending: Option<(Uuid, Choice)>,
    pub level_answer: Option<(Uuid, Result<(), Words>)>,
    pub(crate) busy: bool,
    pub(crate) answer: Option<Result<(), Words>>,
}
impl Creation {
    pub(crate) fn draft(&self) -> Option<&wire::Command> {
        self.pending.as_ref()
    }
    fn request(&self) -> Option<Uuid> {
        match &self.pending {
            Some(wire::Command::Create { id, .. }) => Some(*id),
            _ => None,
        }
    }
    fn begin(&mut self, command: wire::Command) -> Option<(Uuid, wire::Command)> {
        if self.busy {
            return None;
        }
        // After uncertainty a changed form cannot replace the accepted request.
        // Its exact receipt is resolved first; the modal keeps those fields locked.
        self.pending.get_or_insert(command);
        self.answer = None;
        self.busy = true;
        Some((self.request()?, self.pending.as_ref()?.clone()))
    }
    fn received(&mut self, request: Uuid, result: Result<wire::Response, Refusal>) -> bool {
        if self.request() != Some(request) || !self.busy {
            return false;
        }
        self.busy = false;
        match result {
            Ok(wire::Response::Created {
                request: echoed,
                item,
                ..
            }) if echoed == request && item.creation.request_id.as_uuid() == request => {
                self.pending = None;
                self.answer = Some(Ok(()));
            }
            Err(Refusal {
                failure: Failure::Refused(code),
                ..
            }) if code == "expired" || code == "conflict" => {
                // An expired receipt or identity conflict does not prove the
                // original create failed. Never mint a replacement implicitly.
                self.answer = Some(Err(refusal_words(&code)));
            }
            Err(Refusal {
                failure: Failure::Refused(code),
                ..
            }) => {
                let chosen = matches!(self.pending,Some(wire::Command::Create{importance,..}) if !importance.is_normal());
                self.pending = None;
                self.answer = Some(Err(
                    if chosen
                        && !matches!(
                            code.as_str(),
                            "revision_conflict" | "forbidden" | "schema_too_new"
                        )
                    {
                        Words::ImportanceRejected
                    } else {
                        refusal_words(&code)
                    },
                ));
            }
            _ => self.answer = Some(Err(Words::BotsRoutineChecking)),
        }
        true
    }
}

impl BotView {
    pub(crate) fn routine_importance_support(
        &self,
        bot: BotId,
    ) -> Option<std::sync::mpsc::Receiver<bool>> {
        let (reply, rx) = std::sync::mpsc::sync_channel(1);
        self.link
            .as_ref()?
            .send(Command::RoutineImportanceSupport { bot, reply })
            .then_some(rx)
    }

    /// Drive the editor's owner without activating its conversation, opening
    /// any panel or reading the Bot's other conversations and routines.
    pub(crate) fn editor_pass(&mut self, root: Option<std::path::PathBuf>) -> bool {
        if !self.started_link {
            self.started_link = true;
            self.link = crate::bots::link::BotsLink::start(root.clone());
        }
        let asked = !self.asked && !self.in_flight && self.ask();
        let answered = self.poll();
        let routine = self.routines_pass();
        let catalog = self.routine_catalog_open && self.catalog.pass(root);
        self.routine_catalog_changed |= catalog;
        asked || answered || routine || catalog
    }

    pub(crate) fn can_create_routine(&self) -> bool {
        self.settings.bot().is_some_and(|b| {
            b.lifecycle == koru_ai_core::bots::BotLifecycle::Active && b.open_operation.is_none()
        })
    }
    pub(crate) fn take_routine_create_request(&mut self) -> bool {
        std::mem::take(&mut self.routine_create_request)
    }
    pub(crate) fn create_routine(
        &mut self,
        name: String,
        objective: String,
        recurrence: koru_recurrence::RecurrenceRule,
        run: koru_ai_core::bots::routines::RoutineRun,
        importance: Importance,
    ) -> Result<(), Words> {
        let bot = self.settings.bot().ok_or(Words::BotsUnavailable)?;
        if !self.can_create_routine() && self.routine_creation.draft().is_none() {
            return Err(Words::BotsErrPending);
        }
        let command = wire::Command::Create {
            importance,
            id: Uuid::new_v4(),
            bot: bot.id,
            expected_bot_revision: bot.revision,
            name,
            objective,
            recurrence,
            run,
        };
        let bot = bot.id;
        let Some((request, command)) = self.routine_creation.begin(command) else {
            return Err(Words::BotsRoutineChecking);
        };
        if !self.link.as_ref().is_some_and(|link| {
            link.send(Command::CreateRoutine {
                bot,
                request,
                command: Box::new(command),
            })
        }) {
            self.routine_creation
                .received(request, Err(Refusal::unanswered()));
        }
        Ok(())
    }
    pub(crate) fn save_importance(&mut self, bot: BotId, routine: Uuid, choice: Choice) {
        let request = choice.id;
        let command = wire::Command::SetImportance {
            id: request,
            bot,
            routine,
            level: choice.level,
        };
        self.routine_creation.level_pending = Some((routine, choice));
        self.routine_creation.level_answer = None;
        if !self.link.as_ref().is_some_and(|link| {
            link.send(Command::CreateRoutine {
                bot,
                request,
                command: Box::new(command),
            })
        }) {
            self.routine_created(bot, request, Err(Refusal::unanswered()));
        }
    }

    pub(super) fn routine_created(
        &mut self,
        bot: BotId,
        request: Uuid,
        result: Result<wire::Response, Refusal>,
    ) -> bool {
        if self.bot() != Some(bot) {
            return false;
        }
        if let Some((routine, choice)) = self
            .routine_creation
            .level_pending
            .filter(|(_, c)| c.id == request)
        {
            self.routine_creation.level_pending = None;
            let answer = match result {
                Ok(wire::Response::ImportanceSet {
                    request: echo,
                    item,
                    ..
                }) if request == echo
                    && item.schedule_id.as_uuid() == routine
                    && item.importance == choice.level =>
                {
                    // A level-only save carries no EditRoutine reply to
                    // refresh the open detail. Re-read even on replay, as
                    // another window may have chosen a newer level.
                    if choice.refresh_detail && self.routines.expanded == Some(item.schedule_id) {
                        self.routines.detail_refresh(false);
                    }
                    Ok(())
                }
                Err(Refusal {
                    failure: Failure::Refused(code),
                    ..
                }) => Err(if code == "invalid_request" {
                    Words::ImportanceRejected
                } else {
                    refusal_words(&code)
                }),
                _ => Err(Words::ImportanceFailed),
            };
            self.routine_creation.level_answer = Some((request, answer));
            return true;
        }
        if !self.routine_creation.received(request, result) {
            return false;
        }
        if self.routine_creation.answer == Some(Ok(())) {
            // Re-read confirmed data, then use the existing first-enabled
            // startup claim. A created routine never creates a fake Run.
            self.routines.creation_accepted();
        } else {
            // A revision/lifecycle refusal refreshes the known Bot before retry.
            self.asked = false;
        }
        true
    }
}

#[cfg(test)]
mod tests;
