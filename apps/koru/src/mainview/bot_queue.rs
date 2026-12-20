// SPDX-License-Identifier: MPL-2.0
//! Desktop owns tab navigation. The composer can request a queue but cannot
//! redirect its actions into whichever chat happens to be active later.
use super::*;
use crate::bots::queue::{Open, QueueView, Sessions, Target};
use crate::bots_hub::{Interest, Listener, Scope, Snapshot};
use koru_ai_core::bots::MetricsScope;
use koru_ai_ui::QueuePill;
use koru_delegate_core::ScheduleId;

#[derive(Default)]
pub(super) struct QueueHost {
    pub(super) sessions: Sessions,
    origin: Option<(Scope, u64)>,
    listener: Option<Listener>,
    interest: Option<Interest>,
    importance: bool,
    snapshot: Option<std::sync::Arc<Snapshot>>,
    pub(super) deadline: Option<Instant>,
}

impl QueueHost {
    pub(super) fn poll(&mut self, scope: Option<Scope>, interest: Interest) -> bool {
        let mut changed = false;
        if self.listener.as_ref().map(|l| l.scope) != scope || self.interest != Some(interest) {
            self.listener = scope.and_then(|s| Listener::listen(s, interest));
            self.interest = Some(interest);
            self.importance = false;
            self.snapshot = None;
            changed = true;
        }
        self.deadline = self
            .listener
            .as_ref()
            .map(|_| Instant::now() + Duration::from_millis(400));
        if let Some(update) = self.listener.as_ref().and_then(Listener::take) {
            if update.problem != Some(crate::bots_hub::Problem::Offline) {
                self.importance = update.features.importance;
            }
            self.snapshot = update.snapshot;
            changed = true;
        }
        changed
    }
    pub(super) fn pill(&self, id: uuid::Uuid) -> QueuePill {
        let Some(rows) = self.snapshot.as_ref().and_then(|s| s.waiting.as_ref()) else {
            return QueuePill::default();
        };
        let Some(group) = rows.groups.iter().find(|g| g.bot == Some(id)) else {
            return QueuePill::default();
        };
        QueuePill {
            count: group.count.to_read + group.count.to_answer,
            through: group.through_sequence,
            results: group.count.to_read,
            routines: rows
                .routines
                .iter()
                .filter(|r| r.bot == id)
                .map(|r| r.share.clone())
                .collect(),
            more: rows.next.is_some(),
        }
    }
}

impl MainView {
    pub(super) fn open_queue(&mut self, open: Open) -> bool {
        let Some(scope) = self.current_workspace().and_then(|w| self.bots_scope(w)) else {
            return false;
        };
        if !matches!(self.tabs().active_tab().view, TabView::BotQueue(_)) {
            self.queue.origin = Some((scope, self.tabs().active_tab().id));
        }
        let existing = self.panes.iter_groups().find_map(|(path, g)| {
            g.tabs()
                .iter()
                .position(|t| matches!(t.view, TabView::BotQueue(_)))
                .map(|i| (path, i))
        });
        if let Some((path, index)) = existing {
            self.panes.set_focus(path);
            self.select(index);
            if let TabView::BotQueue(view) = self.active_view() {
                view.open(scope, open);
            }
        } else {
            self.record_jump();
            let mut tab = Tab::welcome();
            tab.label = koru_i18n::t(crate::format::lang(), koru_i18n::Key::QueueInbox).to_owned();
            tab.view = TabView::BotQueue(Box::new(QueueView::new(
                scope,
                self.queue.sessions.clone(),
                open,
            )));
            self.tabs_mut().push(tab);
            self.slides_mut().clear();
            self.mark_tab_widths_stale();
            self.size_visible_groups();
            self.ensure_tab_visible(self.tabs().active());
        }
        self.sync_queue();
        true
    }

    pub(super) fn sync_queue(&mut self) -> bool {
        let scope = self.current_workspace().and_then(|w| self.bots_scope(w));
        let active = self.tabs().active_tab().id;
        let mut target = None;
        let mut changed = false;
        let mut shows_pill = false;
        // Every split pane paints its front tab, including in a window
        // without keyboard focus. A hidden tab owns no subscription.
        for (_, group) in self.panes.iter_groups_mut() {
            let front = group.active_tab().id;
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::BotQueue(view) = &mut tab.view {
                    changed |= view.visibility(scope, tab.id == front);
                    if tab.id == active && scope.is_some() {
                        target = view.take_target();
                    }
                }
            }
            if let TabView::Bot(view) = &group.active_tab().view {
                shows_pill |= view.conversation_visible()
                    && view
                        .conversation()
                        .is_some_and(|c| c.dictation_surface().queue_bot().is_some());
            }
        }
        let form = self
            .delegation
            .as_mut()
            .and_then(|m| m.routine_creation.as_mut());
        self.queue.poll(
            scope.filter(|_| shows_pill || form.is_some()),
            if shows_pill {
                Interest::List
            } else {
                Interest::Clock
            },
        );
        if let Some(form) = form {
            changed |= form.set_support(self.queue.importance);
        }
        let mut opening = None;
        if shows_pill {
            for (_, group) in self.panes.iter_groups_mut() {
                let tab = group.active_mut();
                if let TabView::Bot(view) = &mut tab.view
                    && view.conversation_visible()
                    && let Some(chat) = view.conversation_mut()
                {
                    let surface = chat.dictation_surface_mut();
                    let Some(bot) = surface.queue_bot() else {
                        continue;
                    };
                    let id = bot.as_uuid();
                    changed |= surface.set_queue_pill(Some(self.queue.pill(id)));
                    if tab.id == active
                        && let Some(request) = surface.take_queue_request()
                    {
                        opening = Some((id, request));
                    }
                }
            }
        }
        if let Some((id, request)) = opening {
            return self.open_queue(Open::pill(id, request));
        }
        match target {
            Some(Target::Return) => {
                let origin = self.queue.origin.filter(|(s, _)| Some(*s) == scope);
                let tab = self.panes.iter_groups().find_map(|(path, group)| {
                    group
                        .tabs()
                        .iter()
                        .position(|tab| origin.is_some_and(|(_, id)| id == tab.id))
                        .map(|index| (path, index))
                });
                if let Some((path, index)) = tab {
                    self.panes.set_focus(path);
                    self.select(index);
                    return true;
                }
                false
            }
            Some(Target::Room(chat)) => self.open_workspace_room(chat),
            Some(Target::Thread(row, chat)) => self.open_bot_conversation(row, chat),
            Some(Target::Edit(bot, id, name)) => self.open_routine_note(
                bot,
                crate::bots::routine_note::NoteSource::Instructions(ScheduleId::from_uuid(id)),
                &name,
            ),
            Some(Target::Metrics(id)) => {
                self.open_metrics(MetricsScope::Routine(ScheduleId::from_uuid(id)))
            }
            Some(Target::Document(id)) => self.open_document_target(
                koru_editor::trigger::DocumentTarget {
                    document: koru_core::DocumentId::from_uuid(id),
                    node: None,
                },
                koru_editor::OpenWhere::NewTab,
            ),
            None => changed,
        }
    }
}

#[cfg(test)]
mod tests;
