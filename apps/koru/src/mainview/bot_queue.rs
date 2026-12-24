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
    pub(super) editor: Option<Box<CardEditor>>,
    pub(super) sessions: Sessions,
    origin: Option<(Scope, u64)>,
    listener: Option<Listener>,
    interest: Option<Interest>,
    snapshot: Option<std::sync::Arc<Snapshot>>,
    instruction_scope: Option<Scope>,
    instruction_pages: Option<std::sync::Arc<std::collections::HashSet<uuid::Uuid>>>,
    pub(super) deadline: Option<Instant>,
}

/// The current card's edit dialog owns a Bot reader for exactly its lifetime.
/// The Inbox and the chat behind the dialog keep their own selection.
pub(super) struct CardEditor {
    pub(super) view: crate::bots::BotView,
    pub(super) tab: u64,
    scope: Scope,
    loading: Option<ScheduleId>,
    thread_lookup: Option<RoutineThreadLookup>,
}

struct RoutineThreadLookup {
    thread: koru_ai_core::ChatId,
    remaining: Option<std::collections::VecDeque<ScheduleId>>,
}

impl QueueHost {
    pub(super) fn poll(&mut self, scope: Option<Scope>, interest: Interest) -> bool {
        let mut changed = false;
        if self.listener.as_ref().map(|l| l.scope) != scope || self.interest != Some(interest) {
            self.listener = scope.and_then(|s| Listener::listen(s, interest));
            self.interest = Some(interest);
            self.snapshot = None;
            changed = true;
        }
        self.deadline = self
            .listener
            .as_ref()
            .map(|_| Instant::now() + Duration::from_millis(400));
        if let Some(update) = self.listener.as_ref().and_then(Listener::take) {
            self.snapshot = update.snapshot;
            if update.instruction_pages.is_some()
                || matches!(
                    update.problem,
                    Some(crate::bots_hub::Problem::Denied | crate::bots_hub::Problem::Update)
                )
            {
                self.instruction_pages = update.instruction_pages;
            }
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
    pub(super) fn request_routine_editor(
        &mut self,
        bot: koru_ai_core::bots::BotId,
        schedule: ScheduleId,
    ) -> bool {
        let row = match &self.tabs().active_tab().view {
            TabView::BotQueue(view) => view.bot_row(bot),
            _ => None,
        };
        self.request_routine_editor_with_row(bot, schedule, row)
    }

    pub(super) fn request_routine_editor_with_row(
        &mut self,
        bot: koru_ai_core::bots::BotId,
        schedule: ScheduleId,
        row: Option<crate::bots::roster::RosterBot>,
    ) -> bool {
        if self.delegation.is_some() {
            return false;
        }
        let tab = self.tabs().active_tab().id;
        if let Some(seed) = self
            .routine_context_tab_mut(tab, bot)
            .filter(|view| view.bot() == Some(bot))
            .and_then(|view| view.routines.timing_seed())
            .filter(|seed| seed.schedule == schedule)
        {
            return self.begin_routine_timing(bot, tab, seed);
        }
        let Some(scope) = self
            .current_workspace()
            .and_then(|workspace| self.bots_scope(workspace))
        else {
            return false;
        };
        let row = row
            .or_else(|| self.explore.bots().menu_row(bot))
            .or_else(|| {
                self.queue
                    .snapshot
                    .as_ref()?
                    .bots
                    .iter()
                    .find(|row| row.id == bot)
                    .cloned()
                    .map(Into::into)
            });
        let Some(row) = row else {
            return self.show_notice(
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::BotsUnavailable).into(),
            );
        };
        let view = crate::bots::BotView::opened_on(&row, row.main_chat, None);
        self.start_card_editor(view, bot, schedule, tab, scope)
    }

    pub(super) fn request_thread_routine_editor(
        &mut self,
        row: crate::bots::roster::RosterBot,
        thread: koru_ai_core::ChatId,
    ) -> bool {
        if self.delegation.is_some() {
            return false;
        }
        let Some(scope) = self.current_workspace().and_then(|w| self.bots_scope(w)) else {
            return false;
        };
        let mut view = crate::bots::BotView::opened_on(&row, row.main_chat, None);
        view.set_agent_settings(&self.bot_agent_settings());
        view.routines.show(Some(row.id), true);
        self.queue.editor = Some(Box::new(CardEditor {
            view,
            tab: self.tabs().active_tab().id,
            scope,
            loading: None,
            thread_lookup: Some(RoutineThreadLookup {
                thread,
                remaining: None,
            }),
        }));
        self.sync_queue();
        true
    }

    pub(super) fn start_card_editor(
        &mut self,
        mut view: crate::bots::BotView,
        bot: koru_ai_core::bots::BotId,
        schedule: ScheduleId,
        tab: u64,
        scope: Scope,
    ) -> bool {
        view.set_agent_settings(&self.bot_agent_settings());
        view.routines.show_editor(bot, schedule);
        self.queue.editor = Some(Box::new(CardEditor {
            view,
            tab,
            scope,
            loading: Some(schedule),
            thread_lookup: None,
        }));
        self.sync_queue();
        true
    }

    fn poll_card_editor(&mut self, scope: Option<Scope>, tab: u64) -> bool {
        let Some(editor) = self.queue.editor.as_mut() else {
            return false;
        };
        let loading = editor.loading.is_some() || editor.thread_lookup.is_some();
        if Some(editor.scope) != scope || editor.tab != tab {
            if !loading
                && self
                    .delegation
                    .as_ref()
                    .and_then(|modal| modal.routine.as_ref())
                    .is_some_and(|target| {
                        target.tab == editor.tab && Some(target.bot) == editor.view.bot()
                    })
            {
                self.delegation = None;
            }
            self.queue.editor = None;
            return true;
        }
        if (!loading && self.delegation.is_none()) || (loading && self.delegation.is_some()) {
            self.queue.editor = None;
            return false;
        }
        let mut changed = editor.view.editor_pass(crate::search::gateway_root());
        if let Some(host) = self
            .delegation
            .as_mut()
            .and_then(|m| m.routine_creation.as_mut())
        {
            changed |= editor.view.update_routine_catalog(host);
        }
        if let Some(lookup) = editor.thread_lookup.as_mut() {
            let bot = editor.view.bot().expect("routine editor owner");
            let routines = &mut editor.view.routines;
            // A picker identifies a conversation. The owner's snapshot binds that
            // conversation to its revisioned schedule, including on a remote Pod.
            let matched = routines.detail.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.thread == lookup.thread
                    && snapshot.detail.bot_id == bot
                    && Some(snapshot.detail.schedule_id) == editor.loading
            });
            if matched {
                editor.thread_lookup = None;
            } else {
                if routines.loading() || routines.detail.loading() {
                    return changed;
                }
                if lookup.remaining.is_none() {
                    lookup.remaining = routines
                        .held
                        .as_ref()
                        .filter(|page| page.bot_id == bot)
                        .map(|page| page.items.iter().map(|item| item.schedule_id).collect());
                }
                if let Some(next) = lookup.remaining.as_mut().and_then(|ids| ids.pop_front()) {
                    routines.show_editor(bot, next);
                    editor.loading = Some(next);
                    return true;
                }
                let reason = routines
                    .notice
                    .or(routines.detail.notice)
                    .unwrap_or(koru_i18n::Key::BotsRoutinesUnavailable);
                self.queue.editor = None;
                return self.show_notice(koru_i18n::t(crate::format::lang(), reason).into());
            }
        }
        let Some(schedule) = editor.loading else {
            return changed;
        };
        if let Some(seed) = editor
            .view
            .routines
            .timing_seed()
            .filter(|seed| seed.schedule == schedule)
        {
            editor.loading = None;
            let bot = editor.view.bot().expect("routine editor owner");
            return self.begin_routine_timing(bot, tab, seed);
        }
        if !editor.view.routines.detail.loading() {
            let reason = editor
                .view
                .routines
                .detail
                .notice
                .unwrap_or(koru_i18n::Key::BotsRoutinesUnavailable);
            self.queue.editor = None;
            return self.show_notice(koru_i18n::t(crate::format::lang(), reason).into());
        }
        changed
    }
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
        let queue_open = matches!(self.tabs().active_tab().view, TabView::BotQueue(_));
        let mut target = None;
        let mut changed = self.poll_card_editor(scope, active)
            | self.explore.bots_mut().set_queue_open(queue_open);
        if self.queue.instruction_scope != scope {
            self.queue.instruction_scope = scope;
            self.queue.instruction_pages = None;
            changed |= self.explore.set_bot_instruction_pages(None);
        }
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
        let documents_visible = self.sidebar.is_open()
            && self.explore.navigator_mode() == crate::panes::explore::NavigatorMode::Documents
            && self
                .entries
                .as_ref()
                .is_some_and(|entries| !entries.is_empty())
            && koru_features::bots();
        if self.queue.poll(
            scope.filter(|_| {
                shows_pill || documents_visible || form.is_some() || self.queue.editor.is_some()
            }),
            if shows_pill {
                Interest::List
            } else if documents_visible {
                Interest::Instructions
            } else {
                Interest::Clock
            },
        ) {
            changed |= self
                .explore
                .set_bot_instruction_pages(self.queue.instruction_pages.clone());
        }
        if let Some(form) = form {
            changed |= form.poll_importance_support();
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
                    surface.set_review_profile(scope.map(|scope| scope.profile));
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
            Some(Target::Quote(row, passage)) => {
                let chat = row.main_chat;
                self.open_bot_conversation(row, chat)
                    && super::chat_requests::ChatHost::active_chat(self)
                        .is_some_and(|surface| surface.insert_result_quote(&passage))
            }
            Some(Target::Thread(row, chat)) => self.open_bot_conversation(row, chat),
            Some(Target::Edit(bot, id)) => {
                self.request_routine_editor(bot, ScheduleId::from_uuid(id))
            }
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
