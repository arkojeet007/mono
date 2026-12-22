// SPDX-License-Identifier: MPL-2.0
//! One visible owner overview. Retained observations never authorize opening.
use super::link::{Command, Failure, Said};
use koru_ai_core::{
    ChatId,
    bots::{BotChatLabel, BotId, BotResponse, routines::*},
};
use koru_i18n::Key as Words;
use std::rc::Rc;
pub(crate) mod control;
pub(crate) mod detail;
pub(crate) mod seen;
mod startup;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReadFailure {
    TransportOnly,
    Other(Failure),
}
pub(crate) fn connection_failure(code: koru_store_core::Code) -> ReadFailure {
    // api-client discovery maps only NotRunning to this typed code; handshake,
    // version and authentication uncertainty must clear the old page.
    if code == koru_store_core::Code::StoreUnreachable {
        ReadFailure::TransportOnly
    } else {
        ReadFailure::Other(Failure::Unanswered)
    }
}
pub(crate) fn listed(reply: Result<BotResponse, Said>) -> Result<BotRoutineListPage, ReadFailure> {
    match reply {
        Ok(BotResponse::Routines { page })
            if page.items.len() <= 16
                && page.bot_revision > 0
                && page.bot_revision <= i64::MAX as u64
                && page
                    .items
                    .iter()
                    .all(|item| match &item.local_conversations {
                        BotRoutineLocalConversations::Available { items, .. } => items.len() <= 4,
                        _ => true,
                    }) =>
        {
            Ok(page)
        }
        // Even gateway_unavailable can wrap a renewal error here. Only the
        // separately typed initial discovery failure is positive transport proof.
        Err(said) => Err(ReadFailure::Other(Failure::of(said))),
        _ => Err(ReadFailure::Other(Failure::Unanswered)),
    }
}

#[derive(Default)]
pub(crate) struct Routines {
    pub startup_offer: bool,
    startup: startup::Startup,
    pub detail: detail::Detail,
    /// The owner controls of the Routines shown (P4.3 piece 4).
    pub(crate) controls: control::Controls,
    bot: Option<BotId>,
    pub held: Option<Rc<BotRoutineListPage>>,
    pub notice: Option<Words>,
    pub stale: bool,
    pub revision: u64,
    pub expanded: Option<koru_delegate_core::ScheduleId>,
    pub(crate) showing_access: bool,
    visible: bool,
    seq: u64,
    epoch: u64,
    asking: Option<(u64, u64)>,
    owed: bool,
    // Assemble bounded reads off-screen. Only a complete list replaces the
    // previous one, so counts, next-run order and open details stay coherent.
    pending_list: Option<BotRoutineListPage>,
    opening: Option<(u64, ChatId)>,
    opened: Option<ChatId>,
    /// The Bot's seen lists, read with the list (2026-11-25).
    pub(crate) seen: seen::Seen,
}
impl Routines {
    /// An Inbox card already identifies the exact routine. Its editor needs
    /// one revisioned detail read, independent of the context pane's list.
    pub(crate) fn show_editor(&mut self, bot: BotId, schedule: koru_delegate_core::ScheduleId) {
        self.show(Some(bot), true);
        self.owed = false;
        self.showing_access = false;
        self.expanded = Some(schedule);
        self.detail.select(Some(bot), Some(schedule), true);
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn show(&mut self, bot: Option<BotId>, visible: bool) -> bool {
        if self.bot != bot {
            let detail = self.detail.retired();
            *self = Self {
                detail,
                // Another Bot: no control, note or Restore list of the last.
                controls: self.controls.retired(false),
                bot,
                revision: self.revision.wrapping_add(1),
                seq: self.seq,
                epoch: self.epoch.wrapping_add(1),
                ..Self::default()
            };
        }
        let visible = visible && bot.is_some();
        if self.visible == visible {
            return false;
        }
        self.visible = visible;
        self.pending_list = None;
        if visible {
            self.startup.reopen();
        }
        // **Hidden is cancelled**: what was pending is dropped, its answer
        // is ignored, and nothing waits on a clock. Shown again, the list is
        // read and says what is true.
        self.controls = self.controls.retired(true);
        self.detail.select(self.bot, self.expanded, visible);
        self.epoch = self.epoch.wrapping_add(1);
        self.stale = self.held.is_some();
        self.opening = None;
        self.opened = None;
        if visible {
            self.owed = true;
        }
        self.changed();
        true
    }
    #[track_caller]
    pub fn invalidate(&mut self) {
        // Why the list was let go (2026-11-26): its caller, for the log.
        tracing::info!(
            target: "koru::bots",
            event = "routines.invalidated",
            at = %std::panic::Location::caller(),
        );
        self.detail = self.detail.retired();
        self.controls = self.controls.retired(true);
        self.held = None;
        self.pending_list = None;
        self.expanded = None;
        self.opening = None;
        self.opened = None;
        self.notice = Some(Words::BotsRoutinesUnavailable);
        self.epoch = self.epoch.wrapping_add(1);
        self.changed();
    }
    pub fn loading(&self) -> bool {
        self.asking.is_some() || self.owed
    }
    pub fn visible(&self) -> bool {
        self.visible
    }
    pub fn read(&mut self) -> Option<Command> {
        if !self.visible || !self.owed || self.asking.is_some() {
            return None;
        }
        self.seq = self.seq.wrapping_add(1);
        self.asking = Some((self.seq, self.epoch));
        self.owed = false;
        // The seen lists are read again with the Routines.
        self.seen.owe();
        Some(Command::ReadRoutines {
            seq: self.seq,
            bot: self.bot?,
            after: self.pending_list.as_ref().and_then(|p| p.next_schedule),
        })
    }
    /// The seen lists' read, once the list's is on its way.
    pub(crate) fn seen_read(&mut self) -> Option<Command> {
        if !self.visible || self.asking.is_some() {
            return None;
        }
        self.seen.read(self.bot?)
    }
    /// The owner's answer to the seen lists' read.
    pub(crate) fn seen_answer(
        &mut self,
        seq: u64,
        bot: BotId,
        result: Result<koru_api_client::bot_routines::Response, control::Refusal>,
    ) -> bool {
        if self.bot != Some(bot) || !self.seen.answer(seq, result) {
            return false;
        }
        self.changed();
        true
    }
    pub fn unsent(&mut self) {
        tracing::warn!(target: "koru::bots", event = "routines.read_unsent");
        self.asking = None;
        self.pending_list = None;
        self.notice = Some(Words::BotsRoutinesUnavailable);
        self.held = None;
        self.changed();
    }
    pub fn refresh(&mut self) -> bool {
        if self.loading() || !self.visible {
            return false;
        }
        self.pending_list = None;
        self.owed = true;
        self.expanded = None;
        self.detail = self.detail.retired();
        self.controls.refreshed();
        self.controls.close_forms();
        self.stale = self.held.is_some();
        self.notice = None;
        self.opening = None;
        self.opened = None;
        self.changed();
        true
    }
    /// A creation can finish while the preceding list read is still in flight
    /// or the modal has hidden the pane. Retire that read and owe confirmed data.
    pub(crate) fn creation_accepted(&mut self) {
        self.asking = None;
        self.owed = false;
        self.startup.reopen();
        if !self.refresh() {
            self.owed = true;
            self.pending_list = None;
            self.changed();
        }
    }
    pub fn answer(
        &mut self,
        seq: u64,
        bot: BotId,
        result: Result<BotRoutineListPage, ReadFailure>,
    ) -> bool {
        if self.bot != Some(bot) || self.asking.map(|v| v.0) != Some(seq) {
            return false;
        }
        let (_, epoch) = self.asking.take().unwrap();
        if !self.visible || epoch != self.epoch {
            return true;
        }
        let pending = self.pending_list.take();
        let result = result.and_then(|page| {
            let invalid = ReadFailure::Other(Failure::Unanswered);
            if page.bot_id != bot
                || page.next_schedule.is_some_and(|cursor| {
                    page.items.last().map(|item| item.schedule_id) != Some(cursor)
                })
            {
                return Err(invalid);
            }
            let Some(mut list) = pending else {
                return Ok(page);
            };
            let after = list.next_schedule.expect("pending list has a cursor");
            if list.bot_revision != page.bot_revision
                || list.effective_model != page.effective_model
                || page
                    .items
                    .iter()
                    .any(|item| item.schedule_id.as_uuid() <= after.as_uuid())
            {
                return Err(invalid);
            }
            list.items.extend(page.items);
            list.next_schedule = page.next_schedule;
            Ok(list)
        });
        if matches!(&result, Ok(page) if page.next_schedule.is_some()) {
            self.pending_list = result.ok();
            self.owed = true;
            return true;
        }
        self.opening = None;
        self.opened = None;
        self.controls.listed();
        // A read the pane asked for by itself (after a control, a lost
        // answer or a Restore) keeps the Routine a person has open.
        let own = self.controls.take_keep_open();
        let keep = self.expanded.filter(|open| {
            own && matches!(&result, Ok(page) if page.bot_id == bot
                    && page.items.iter().any(|item| item.schedule_id == *open))
        });
        if keep.is_none() {
            self.expanded = None;
            self.detail = self.detail.retired();
            self.controls.close_forms();
        }
        match result {
            Ok(page) if page.bot_id == bot => {
                self.held = Some(Rc::new(page));
                self.stale = false;
                self.notice = None;
            }
            Err(ReadFailure::TransportOnly) => {
                self.stale = self.held.is_some();
                self.notice = Some(Words::BotsRoutinesStale);
            }
            Err(ReadFailure::Other(Failure::Refused(code))) => {
                self.held = None;
                self.stale = false;
                self.notice = Some(super::settings::general_refusal_words(&code));
            }
            _ => {
                self.held = None;
                self.stale = false;
                self.notice = Some(Words::BotsRoutinesUnavailable);
            }
        }
        self.changed();
        true
    }
    pub(crate) fn set_access_page(
        &mut self,
        schedule: koru_delegate_core::ScheduleId,
        open: bool,
    ) -> bool {
        if self.expanded != Some(schedule) || !self.visible || self.showing_access == open {
            return false;
        }
        if !open && !self.control_busy() {
            self.cancel_access();
        }
        self.showing_access = open;
        self.changed();
        true
    }
    pub fn toggle(&mut self, schedule: koru_delegate_core::ScheduleId) -> bool {
        if self
            .held
            .as_ref()
            .is_none_or(|p| !p.items.iter().any(|i| i.schedule_id == schedule))
        {
            return false;
        }
        self.showing_access = false;
        self.expanded = if self.expanded == Some(schedule) {
            None
        } else {
            Some(schedule)
        };
        self.detail.select(self.bot, self.expanded, self.visible);
        self.changed();
        true
    }
    pub fn can_open(&self, chat: ChatId) -> bool {
        self.visible
            && ((self.expanded.is_some() && self.detail.can_open(chat))
                // A row's *Open to decide*: the fresh list read names it.
                || (self.controls.deciding == Some(chat)
                    && !self.stale
                    && !self.loading()
                    && self.row_holds(chat)))
    }
    pub fn native_detail_answer(
        &mut self,
        seq: u64,
        bot: BotId,
        schedule: koru_delegate_core::ScheduleId,
        result: Result<koru_api_client::bot_routines::Snapshot, ReadFailure>,
    ) -> bool {
        if !self.detail.native_answer(seq, bot, schedule, result) {
            return false;
        }
        self.opening = None;
        self.opened = None;
        self.changed();
        true
    }
    pub fn detail_refresh(&mut self, next: bool) -> bool {
        if !self.detail.refresh(next) {
            return false;
        }
        if !next {
            self.controls.refreshed();
        }
        self.opening = None;
        self.opened = None;
        self.changed();
        true
    }
    pub fn detail_unsent(&mut self) {
        self.detail.unsent();
        self.changed();
    }
    pub fn open(&mut self, chat: ChatId) -> Option<Command> {
        if !self.can_open(chat) || self.opening.is_some() {
            return None;
        }
        let seq = self.revision;
        self.opening = Some((seq, chat));
        Some(Command::RoutineLabel {
            seq,
            bot: self.bot?,
            chat,
        })
    }
    pub fn labelled(
        &mut self,
        seq: u64,
        bot: BotId,
        chat: ChatId,
        result: Result<Option<BotChatLabel>, Failure>,
    ) -> bool {
        if self.bot != Some(bot) || self.opening != Some((seq, chat)) {
            return false;
        }
        self.opening = None;
        // A late waiter cannot revoke or reopen a newer projection. The
        // original command still completed physically, but its view is gone.
        if seq != self.revision {
            return true;
        }
        if self.can_open(chat)
            && result
                .as_ref()
                .ok()
                .and_then(|v| v.as_ref())
                .is_some_and(|label| label.bot_id == bot)
        {
            self.opened = Some(chat);
        } else {
            // The label lane's Failure erases transport/authority provenance.
            // Missing, foreign and unanswered are therefore all fail-closed.
            self.invalidate();
            self.notice = Some(Words::BotsConversationUnavailable);
        }
        true
    }
    pub fn take_open(&mut self) -> Option<(BotId, ChatId)> {
        let chat = self.opened.take()?;
        let open = self.can_open(chat).then(|| (self.bot.unwrap(), chat));
        self.controls.deciding = None;
        open
    }
    /// The older page of the selected Routine's history.
    pub fn history_older(&mut self) -> bool {
        if !self.detail.older() {
            return false;
        }
        self.opening = None;
        self.opened = None;
        self.changed();
        true
    }
}
