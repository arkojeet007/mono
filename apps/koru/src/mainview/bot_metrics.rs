// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::bots::metrics::MetricsView;
use koru_ai_core::bots::MetricsScope;

impl MainView {
    pub(super) fn open_metrics(&mut self, scope: MetricsScope) -> bool {
        self.open_metrics_at(None, scope)
    }

    /// A page in another workspace keeps its authorized thread scope when
    /// promoted to Metrics. All other entries continue to follow Explore.
    pub(super) fn open_metrics_at(
        &mut self,
        home: Option<WorkspaceId>,
        scope: MetricsScope,
    ) -> bool {
        let Some(ws) = home.or_else(|| self.current_workspace()) else {
            return false;
        };
        let workspace = koru_ai_core::WorkspaceId::from_uuid(ws.as_uuid());
        let existing = self.panes.iter_groups().find_map(|(path, g)| {
            g.tabs()
                .iter()
                .position(|t| matches!(t.view, TabView::BotMetrics(_)))
                .map(|i| (path, i))
        });
        if let Some((path, index)) = existing {
            self.panes.set_focus(path);
            self.select(index);
            self.tabs_mut().active_mut().home = home;
            if let TabView::BotMetrics(v) = self.active_view() {
                v.open(workspace, scope);
            }
        } else {
            self.record_jump();
            let mut tab = Tab::welcome();
            tab.home = home;
            tab.label =
                koru_i18n::t(crate::format::lang(), koru_i18n::Key::MetricsTitle).to_owned();
            tab.view = TabView::BotMetrics(Box::new(MetricsView::new(workspace, scope)));
            self.tabs_mut().push(tab);
            self.slides_mut().clear();
            self.mark_tab_widths_stale();
            self.size_visible_groups();
            self.ensure_tab_visible(self.tabs().active());
        }
        self.sync_metrics();
        true
    }

    pub(super) fn sync_metrics(&mut self) -> bool {
        let ws = self
            .current_workspace()
            .map(|id| koru_ai_core::WorkspaceId::from_uuid(id.as_uuid()));
        let active = self.tabs().active_tab().id;
        let focused = self.window_focused;
        let mut target = None;
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::BotMetrics(view) = &mut tab.view {
                    let effective = ws.map(|w| {
                        tab.home.map_or(w, |home| {
                            koru_ai_core::WorkspaceId::from_uuid(home.as_uuid())
                        })
                    });
                    changed |= view.visibility(effective, focused && tab.id == active);
                    #[cfg(all(windows, feature = "cloud-bot-preview"))]
                    {
                        changed |= view.set_cloud_bots(self.cloud_watch.routes.ids());
                    }
                    if focused && tab.id == active {
                        target = view.take_target();
                    }
                }
            }
        }
        if let Some((row, chat)) =
            target.filter(|(row, _)| ws.is_some_and(|id| row.home.as_uuid() == id.as_uuid()))
        {
            if let Some(chat) = chat {
                return self.open_metrics_routine(row, chat);
            }
            return self.open_bot_tab(row);
        }
        changed
    }
    fn open_metrics_routine(
        &mut self,
        row: crate::bots::roster::RosterBot,
        chat: koru_ai_core::ChatId,
    ) -> bool {
        if !matches!(self.active_view(), TabView::BotMetrics(_))
            || self.current_workspace().map(|id| id.as_uuid()) != Some(row.home.as_uuid())
        {
            return false;
        }
        if self.panes.iter_groups().any(|(_, g)| {
            g.tabs().iter().any(|t| {
                t.view.chat_id() == Some(chat)
                    && !matches!(&t.view,TabView::Bot(v) if v.bot()==Some(row.id))
            })
        }) {
            return false;
        }
        self.open_bot_conversation(row, chat)
    }
}

#[cfg(test)]
mod tests;
