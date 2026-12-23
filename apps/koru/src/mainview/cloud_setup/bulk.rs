// SPDX-License-Identifier: MPL-2.0
//! A workspace move takes a snapshot of its members before asking for consent.
use super::{CloudEntry, MainView, Stage, can_move};
use crate::mainview::{MenuAction, ToastPayload, trash::ConfirmSubject};
use koru_ai_core::bots::BotId;
use koru_core::WorkspaceId;
use std::time::Instant;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::mainview) struct Batch {
    workspace: WorkspaceId,
    account: Option<(u64, String)>,
    local: bool,
    bots: Vec<BotId>,
    done: usize,
    current: Option<BotId>,
    stage: Option<Stage>,
    destination: Option<(Uuid, bool)>,
}

impl Batch {
    pub(super) fn cloud_review(&self, id: BotId) -> Option<(usize, Option<(Uuid, bool)>)> {
        (!self.local && self.current == Some(id)).then_some((self.bots.len(), self.destination))
    }

    pub(super) fn receipt(&mut self, id: Uuid, stage: Stage) {
        if self.current == Some(BotId::from_uuid(id)) {
            self.stage = Some(stage);
        }
    }
}

impl MainView {
    fn bulk_candidates(
        &self,
        workspace: WorkspaceId,
        local: bool,
    ) -> impl Iterator<Item = BotId> + '_ {
        self.explore
            .bots()
            .bots()
            .iter()
            .filter(move |row| {
                row.home.as_uuid() == workspace.as_uuid()
                    && !row.archived
                    && self.chat_connected(row.id.as_uuid()) == local
                    && (local || can_move(row.provider.as_str()))
            })
            .map(|row| row.id)
    }

    pub(in crate::mainview) fn bulk_move_candidates_for(
        &self,
        selected: &[BotId],
        local: bool,
    ) -> Vec<BotId> {
        let Some(workspace) = self.current_workspace() else {
            return Vec::new();
        };
        let eligible: std::collections::HashSet<BotId> =
            self.bulk_candidates(workspace, local).collect();
        let mut seen = std::collections::HashSet::new();
        selected
            .iter()
            .copied()
            .filter(|id| eligible.contains(id) && seen.insert(*id))
            .collect()
    }

    pub(in crate::mainview) fn bulk_move_available_for(
        &self,
        selected: &[BotId],
        local: bool,
    ) -> bool {
        self.cloud_watch.ready
            && self.cloud_watch.batch.is_none()
            && self.cloud_check.is_none()
            && self.cloud_watch.moves.is_empty()
            && self.bot_roster_action.is_none()
            && !self.explore.bots().writes_blocked()
            && !self.bulk_move_candidates_for(selected, local).is_empty()
    }

    pub(in crate::mainview) fn bulk_move_available(&self, local: bool) -> bool {
        self.cloud_watch.ready
            && self.cloud_watch.batch.is_none()
            && self.cloud_check.is_none()
            && self.cloud_watch.moves.is_empty()
            && self.bot_roster_action.is_none()
            && !self.explore.bots().writes_blocked()
            && self
                .current_workspace()
                .is_some_and(|w| self.bulk_candidates(w, local).next().is_some())
    }

    pub(in crate::mainview) fn ask_bulk_move_for(
        &mut self,
        selected: &[BotId],
        local: bool,
    ) -> bool {
        if !self.bulk_move_available_for(selected, local) || self.confirm.is_some() {
            return false;
        }
        let bots = self.bulk_move_candidates_for(selected, local);
        if !local && !self.cloud_choice_signed_in(CloudEntry::BulkSelected(bots.clone())) {
            return true;
        }
        let Some(workspace) = self.current_workspace() else {
            return false;
        };
        let count = bots.len();
        let batch = Batch {
            workspace,
            account: self.move_account(),
            local,
            bots,
            done: 0,
            current: None,
            stage: None,
            destination: None,
        };
        if local {
            self.confirm = Some((
                koru_ui::Confirm::asking(
                    format!("Move {} to this device?", bot_count(count)),
                    "Koru will return the selected eligible bots one at a time.",
                    "Move to this device",
                    "Cancel",
                ),
                ConfirmSubject::ReturnAllBots(batch),
            ));
        } else {
            self.start_bulk_move(batch);
        }
        true
    }

    pub(in crate::mainview) fn ask_bulk_move(&mut self, local: bool) -> bool {
        if !self.bulk_move_available(local) || self.confirm.is_some() {
            return false;
        }
        if !local && !self.cloud_choice_signed_in(CloudEntry::Bulk) {
            return true;
        }
        let Some(workspace) = self.current_workspace() else {
            return false;
        };
        let bots: Vec<_> = self.bulk_candidates(workspace, local).collect();
        let count = bots.len();
        let batch = Batch {
            workspace,
            account: self.move_account(),
            local,
            bots,
            done: 0,
            current: None,
            stage: None,
            destination: None,
        };
        if local {
            self.confirm = Some((
                koru_ui::Confirm::asking(
                    format!("Move {} to this device?", bot_count(count)),
                    "Koru will return the eligible bots in this workspace one at a time.",
                    "Move to this device",
                    "Cancel",
                ),
                ConfirmSubject::ReturnAllBots(batch),
            ));
        } else {
            self.start_bulk_move(batch);
        }
        true
    }

    pub(in crate::mainview) fn start_bulk_move(&mut self, batch: Batch) {
        if self.cloud_watch.batch.is_none() {
            self.cloud_watch.batch = Some(batch);
            self.advance_bulk_move();
        }
    }

    pub(in crate::mainview) fn remember_bulk_destination(
        &mut self,
        bot: BotId,
        pod: Option<Uuid>,
        selection: &str,
    ) {
        if let Some(batch) = &mut self.cloud_watch.batch
            && batch.cloud_review(bot).is_some()
        {
            batch.destination = pod.map(|id| (id, selection.ends_with(".light")));
        }
    }

    pub(super) fn advance_bulk_move(&mut self) -> bool {
        if self.cloud_check.is_some()
            || !self.cloud_watch.moves.is_empty()
            || self.bot_roster_action.is_some()
            || self.confirm.is_some()
        {
            return false;
        }
        let Some(mut batch) = self.cloud_watch.batch.take() else {
            return false;
        };
        let total = batch.bots.len();
        let moved = matches!(
            (batch.local, batch.stage),
            (true, Some(Stage::ChatStopped)) | (false, Some(Stage::ChatReady))
        );
        if self.current_workspace() != Some(batch.workspace)
            || self.move_account() != batch.account
            || self.explore.bots().writes_blocked()
        {
            let done = batch.done + usize::from(moved);
            return self.bulk_notice(format!(
                "Workspace or account changed. {done} of {total} moved."
            ));
        }
        if let Some(id) = batch.current {
            // A cloud receipt can precede the route watcher. Wait for the
            // actual stamp before checking capacity for the following bot.
            if (batch.local && batch.stage == Some(Stage::ChatClosing))
                || (moved
                    && !batch.local
                    && batch.done + 1 < total
                    && self.cloud_watch.routes.awaiting_stamp(id.as_uuid()))
            {
                self.cloud_watch.batch = Some(batch);
                return false;
            } else if moved {
                batch.done += 1;
                batch.current = None;
                batch.stage = None;
            } else {
                let name = self
                    .explore
                    .bots()
                    .row(id)
                    .map_or("this bot", |row| row.name.as_str());
                let reason = self
                    .toast
                    .as_ref()
                    .map(|(toast, _)| toast.message())
                    .or_else(|| batch.stage.filter(|s| !s.running()).map(|s| s.text()))
                    .unwrap_or("");
                return self.bulk_notice(
                    format!(
                        "Stopped at {name}. {} of {total} moved. {reason}",
                        batch.done
                    )
                    .trim_end()
                    .to_owned(),
                );
            }
        }
        if batch.done == total {
            let destination = if batch.local {
                "to this device"
            } else {
                "to the cloud"
            };
            return self.bulk_notice(format!("Moved {} {destination}.", bot_count(total)));
        }
        let id = batch.bots[batch.done];
        let action = if batch.local {
            MenuAction::MoveLocal
        } else {
            MenuAction::RouteGrokChat
        };
        if !self
            .bulk_candidates(batch.workspace, batch.local)
            .any(|candidate| candidate == id)
            || !self.chat_move_enabled(id.as_uuid(), action)
        {
            let name = self
                .explore
                .bots()
                .row(id)
                .map_or("the next bot", |row| row.name.as_str());
            return self.bulk_notice(format!("Couldn’t move {name}. {} of {total} moved. Check its location and available capacity.", batch.done));
        }
        let done = batch.done;
        batch.current = Some(id);
        self.cloud_watch.batch = Some(batch);
        self.toast = None;
        if !self.choose_bot_roster_action(Some(id), action) {
            self.cloud_watch.batch = None;
            return self.bulk_notice(format!(
                "Couldn’t start the next move. {done} of {total} moved."
            ));
        }
        true
    }

    fn bulk_notice(&mut self, message: String) -> bool {
        self.toast = Some((
            koru_ui::Toast::new(message, None, Instant::now()),
            ToastPayload::None,
        ));
        true
    }
}

fn bot_count(n: usize) -> String {
    format!("{n} {}", if n == 1 { "bot" } else { "bots" })
}
