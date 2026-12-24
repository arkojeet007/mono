// SPDX-License-Identifier: MPL-2.0

//! Coordinator between `MainView`, live Cloud Pod inventory (`Routes::pods`),
//! Bots sidebar indicators (`☁` header button & quiet live statuses), and the
//! unified `CloudPodsView` tab (`07` + `05`).
//!
//! All 24-hour routine overlap detection, timezone lookups, and snapshot
//! construction are memoized in [`SyncCache`] so idle poll frames do zero
//! cron walks and zero allocations.

use super::*;
use crate::bots::cloud_pods::CloudPodsView;
use crate::bots::cloud_pods::overlap::{
    OverlapWarning, PodRoutine, detect_overlap, format_disk_gb, pod_active_limit, pod_hosted_count,
    pod_is_full, pod_low_disk,
};
use crate::bots::cloud_pods::state::{
    BotLiveState, CloudPodsAction, CloudPodsSnapshot, HostedBotRow,
};
use crate::bots::roster::{BotCloudStatus, CloudPodsIndicator, CloudPodsTone};
use koru_agent_wire::BotPod;
use koru_ai_core::bots::BotId;
use koru_i18n::{Key as Words, Lang, fill, t};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Clone, PartialEq, Eq)]
struct BotLiveKey {
    id: BotId,
    name: String,
    avatar: u8,
    paused: bool,
    archived: bool,
    working: bool,
    light: bool,
    queued: Option<u32>,
}

#[derive(Clone, PartialEq, Eq)]
struct OverlapKey {
    lang: Lang,
    utc_minute: i64,
    pods: Vec<BotPod>,
    routines_rev: u64,
    bot_states: Vec<(BotId, String, bool, bool)>,
}

#[derive(Clone, PartialEq, Eq)]
struct SyncKey {
    lang: Lang,
    utc_minute: i64,
    pods: Vec<BotPod>,
    routines_rev: u64,
    can_billing: bool,
    tab_ids: Vec<u64>,
    bot_live: Vec<BotLiveKey>,
}

#[derive(Default)]
pub(super) struct SyncCache {
    zone: Option<koru_time_zone::SystemZone>,
    last_overlap: Option<OverlapKey>,
    overlaps: HashMap<String, OverlapWarning>,
    last_sync: Option<SyncKey>,
    #[cfg(test)]
    overlap_recomputes: usize,
    #[cfg(test)]
    snapshot_rebuilds: usize,
}

impl MainView {
    /// Focus an already-open Cloud Pods Manager tab, or open a new one.
    pub(super) fn open_cloud_pods(&mut self) -> bool {
        let existing = self.panes.iter_groups().find_map(|(path, g)| {
            g.tabs()
                .iter()
                .position(|t| matches!(t.view, TabView::CloudPods(_)))
                .map(|i| (path, i))
        });
        if let Some((path, index)) = existing {
            self.panes.set_focus(path);
            self.select(index);
        } else {
            self.record_jump();
            let mut tab = Tab::welcome();
            tab.label = t(crate::format::lang(), Words::CloudPodsTitle).to_owned();
            tab.view = TabView::CloudPods(Box::new(CloudPodsView::new()));
            self.tabs_mut().push(tab);
            self.slides_mut().clear();
            self.mark_tab_widths_stale();
            self.size_visible_groups();
            self.ensure_tab_visible(self.tabs().active());
        }
        // Re-read enabled routines for hosted bots so newly added or edited
        // single-bot routines are reflected immediately when opening the tab.
        self.explore.bots_mut().invalidate_pod_routines();
        self.cloud_pods_sync.last_sync = None;
        self.sync_cloud_pods();
        true
    }

    /// Open Pod subscription plans in the browser when configured; otherwise
    /// show an honest localized notice (`AGENTS.md`).
    pub(in crate::mainview) fn open_pod_plans_or_notice(&mut self, bot: Option<BotId>) -> bool {
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        {
            if self.offers_pod_plans() {
                let _ = self.open_pod_plans(bot);
                return true;
            }
        }
        #[cfg(not(all(windows, feature = "cloud-bot-preview")))]
        let _ = bot;
        let msg = t(crate::format::lang(), Words::CloudPodsNotConfigured).to_owned();
        self.toast = Some((
            koru_ui::Toast::new(msg, None, Instant::now()),
            ToastPayload::None,
        ));
        true
    }

    /// Open the Cloud Bots subscriptions dashboard in the browser when
    /// configured; otherwise surface an honest localized notice.
    pub(super) fn open_manage_subscriptions(&mut self) -> bool {
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        {
            if self.offers_pod_plans() {
                let url = format!(
                    "{}/en/dashboard/cloud-bots",
                    super::cloud_setup::billing::checkout_origin()
                );
                if koru_editor::browser::open(&url).is_ok() {
                    return true;
                }
            }
        }
        let msg = t(crate::format::lang(), Words::CloudPodsNotConfigured).to_owned();
        self.toast = Some((
            koru_ui::Toast::new(msg, None, Instant::now()),
            ToastPayload::None,
        ));
        true
    }

    fn current_cloud_pods(&self) -> &[BotPod] {
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        {
            self.cloud_watch.routes.pods(&self.account_state)
        }
        #[cfg(not(all(windows, feature = "cloud-bot-preview")))]
        {
            &[]
        }
    }

    fn can_manage_cloud_billing(&self) -> bool {
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        {
            self.offers_pod_plans()
        }
        #[cfg(not(all(windows, feature = "cloud-bot-preview")))]
        {
            false
        }
    }

    fn bot_is_light_hosted(&self, bot: Uuid) -> bool {
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        {
            !self.cloud_watch.routes.can_view(bot)
        }
        #[cfg(not(all(windows, feature = "cloud-bot-preview")))]
        {
            let _ = bot;
            true
        }
    }

    fn open_bot_queue_positions(&self) -> HashMap<BotId, u32> {
        let mut out = HashMap::new();
        for (_, group) in self.panes.iter_groups() {
            for tab in group.tabs().iter() {
                if let TabView::Bot(view) = &tab.view
                    && let Some(bot_id) = view.bot()
                    && let Some(pos) = view.conversation().and_then(|c| c.queued_position())
                {
                    out.insert(bot_id, pos);
                }
            }
        }
        out
    }

    /// Synchronize Pod inventory, pure-local 24h routine overlap checks, the
    /// Bots header `☁` button state, quiet roster statuses, and any open
    /// `CloudPodsView` tab.
    pub(super) fn sync_cloud_pods(&mut self) -> bool {
        // Always drain any pending UI click action from an open CloudPodsView
        // first, independent of the input cache.
        let mut tab_ids = Vec::new();
        let mut pending_action = None;
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::CloudPods(view) = &mut tab.view {
                    tab_ids.push(tab.id);
                    if pending_action.is_none() {
                        pending_action = view.take_action();
                    }
                }
            }
        }
        let mut changed = false;
        if let Some(action) = pending_action {
            changed |= self.handle_cloud_pods_action(action);
        }

        let lang = crate::format::lang();
        let can_billing = self.can_manage_cloud_billing();
        let routines_rev = self.explore.bots().pod_routines_revision();
        let has_routines = !self.explore.bots().pod_routines_map().is_empty();

        // Fast path when 0 Pods are configured: zero heap/cron/timezone work on idle polls.
        if self.current_cloud_pods().is_empty() {
            if let Some(prev) = &self.cloud_pods_sync.last_sync
                && prev.pods.is_empty()
                && prev.lang == lang
                && prev.routines_rev == routines_rev
                && prev.can_billing == can_billing
                && prev.tab_ids == tab_ids
            {
                return changed;
            }
            self.explore.bots_mut().request_pod_routines(&[]);
            self.cloud_pods_sync.last_overlap = None;
            self.cloud_pods_sync.overlaps.clear();
            let indicator = CloudPodsIndicator {
                pod_count: 0,
                tone: CloudPodsTone::Empty,
                tooltip: t(lang, Words::CloudPodsNoneTooltip).to_owned(),
            };
            changed |= self.explore.bots_mut().set_cloud_pods_indicator(indicator);
            changed |= self
                .explore
                .bots_mut()
                .set_bot_cloud_statuses(HashMap::new());
            if !tab_ids.is_empty() {
                #[cfg(test)]
                {
                    self.cloud_pods_sync.snapshot_rebuilds += 1;
                }
                let snapshot = CloudPodsSnapshot {
                    pods: Vec::new(),
                    bots: Vec::new(),
                    overlaps: HashMap::new(),
                    loading: false,
                    can_subscribe: true,
                    can_manage_subscriptions: can_billing,
                };
                for (_, group) in self.panes.iter_groups_mut() {
                    for tab in group.tabs_mut().iter_mut() {
                        if let TabView::CloudPods(view) = &mut tab.view {
                            changed |= view.sync(snapshot.clone());
                        }
                    }
                }
            }
            self.cloud_pods_sync.last_sync = Some(SyncKey {
                lang,
                utc_minute: 0,
                pods: Vec::new(),
                routines_rev,
                can_billing,
                tab_ids,
                bot_live: Vec::new(),
            });
            return changed;
        }

        // Only advance the time key once per UTC minute when routines exist.
        let now_ms = if has_routines {
            chrono::Utc::now().timestamp_millis()
        } else {
            0
        };
        let utc_minute = now_ms / 60_000;
        let queued_by_bot = self.open_bot_queue_positions();

        let mut bot_live: Vec<BotLiveKey> = Vec::new();
        {
            let pods = self.current_cloud_pods();
            let roster = self.explore.bots();
            for pod in pods {
                for raw in &pod.bots {
                    let Ok(uuid) = Uuid::parse_str(raw) else {
                        continue;
                    };
                    let bot_id = BotId::from_uuid(uuid);
                    let Some(row) = roster.row(bot_id) else {
                        continue;
                    };
                    bot_live.push(BotLiveKey {
                        id: bot_id,
                        name: row.name.clone(),
                        avatar: row.avatar,
                        paused: row.paused,
                        archived: row.archived,
                        working: roster.is_bot_working(bot_id),
                        light: self.bot_is_light_hosted(uuid),
                        queued: queued_by_bot.get(&bot_id).copied(),
                    });
                }
            }
        }

        // Compare against last sync key before cloning pods or rebuilding maps/snapshots.
        if let Some(prev) = &self.cloud_pods_sync.last_sync
            && prev.lang == lang
            && prev.utc_minute == utc_minute
            && prev.routines_rev == routines_rev
            && prev.can_billing == can_billing
            && prev.tab_ids == tab_ids
            && prev.bot_live == bot_live
            && prev.pods.as_slice() == self.current_cloud_pods()
        {
            return changed;
        }

        let pods = self.current_cloud_pods().to_vec();
        let hosted_bot_ids: Vec<BotId> = bot_live.iter().map(|b| b.id).collect();
        self.explore
            .bots_mut()
            .request_pod_routines(&hosted_bot_ids);

        // Build quiet roster status map (`Pod A`, `Pod A · Working`, `Pod A · Queued (#n)`, `Pod A · Paused`).
        let mut roster_statuses: HashMap<BotId, BotCloudStatus> = HashMap::new();
        for pod in &pods {
            for raw in &pod.bots {
                if let Ok(uuid) = Uuid::parse_str(raw) {
                    let bot_id = BotId::from_uuid(uuid);
                    roster_statuses.insert(
                        bot_id,
                        BotCloudStatus {
                            pod_name: pod.name.clone(),
                            queued: queued_by_bot.get(&bot_id).copied(),
                        },
                    );
                }
            }
        }

        // Memoized pure-local 24h routine overlap detection per Pod.
        let bot_states: Vec<(BotId, String, bool, bool)> = bot_live
            .iter()
            .map(|b| (b.id, b.name.clone(), b.paused, b.archived))
            .collect();
        let overlap_key = OverlapKey {
            lang,
            utc_minute,
            pods: pods.clone(),
            routines_rev,
            bot_states,
        };
        if self.cloud_pods_sync.last_overlap.as_ref() != Some(&overlap_key) {
            self.cloud_pods_sync.overlaps.clear();
            if has_routines {
                let zone = self
                    .cloud_pods_sync
                    .zone
                    .get_or_insert_with(koru_time_zone::SystemZone::detect);
                let routines_map = self.explore.bots().pod_routines_map();
                for pod in &pods {
                    let mut pod_routines: Vec<PodRoutine> = Vec::new();
                    for raw in &pod.bots {
                        let Ok(uuid) = Uuid::parse_str(raw) else {
                            continue;
                        };
                        let bot_id = BotId::from_uuid(uuid);
                        let Some(bot_row) = self.explore.bots().row(bot_id) else {
                            continue;
                        };
                        if bot_row.paused || bot_row.archived {
                            continue;
                        }
                        if let Some(entries) = routines_map.get(&bot_id) {
                            for entry in entries {
                                pod_routines.push(PodRoutine {
                                    bot_id,
                                    bot_name: bot_row.name.clone(),
                                    schedule_id: entry.schedule_id,
                                    routine_name: entry.name.clone(),
                                    recurrence: entry.recurrence.clone(),
                                });
                            }
                        }
                    }
                    if let Some(warning) =
                        detect_overlap(&pod_routines, pod_active_limit(pod), now_ms, zone, lang)
                    {
                        self.cloud_pods_sync
                            .overlaps
                            .insert(pod.id.clone(), warning);
                    }
                }
                #[cfg(test)]
                {
                    self.cloud_pods_sync.overlap_recomputes += 1;
                }
            }
            self.cloud_pods_sync.last_overlap = Some(overlap_key);
        }

        // Build Bots header `☁` button state (Empty / Ready / Working / Queued / Warning) + tooltip.
        let indicator = build_cloud_pods_indicator(
            lang,
            &pods,
            &self.cloud_pods_sync.overlaps,
            &queued_by_bot,
            self.explore.bots(),
        );

        changed |= self.explore.bots_mut().set_cloud_pods_indicator(indicator);
        changed |= self
            .explore
            .bots_mut()
            .set_bot_cloud_statuses(roster_statuses);

        if !tab_ids.is_empty() {
            #[cfg(test)]
            {
                self.cloud_pods_sync.snapshot_rebuilds += 1;
            }
            let live_by_id: HashMap<BotId, &BotLiveKey> =
                bot_live.iter().map(|b| (b.id, b)).collect();
            let mut hosted_rows: Vec<HostedBotRow> = Vec::new();
            for pod in &pods {
                for raw in &pod.bots {
                    let Ok(uuid) = Uuid::parse_str(raw) else {
                        continue;
                    };
                    let bot_id = BotId::from_uuid(uuid);
                    let Some(live) = live_by_id.get(&bot_id) else {
                        continue;
                    };
                    let enabled_routines = self
                        .explore
                        .bots()
                        .pod_routines_map()
                        .get(&bot_id)
                        .map_or(0, Vec::len);
                    let state = if let Some(pos) = live.queued.filter(|p| *p > 0) {
                        BotLiveState::Queued(pos.min(u16::MAX as u32) as u16)
                    } else if live.working {
                        BotLiveState::Working
                    } else if live.paused {
                        BotLiveState::Paused
                    } else {
                        BotLiveState::Ready
                    };
                    hosted_rows.push(HostedBotRow {
                        id: bot_id,
                        name: live.name.clone(),
                        avatar: live.avatar,
                        pod_id: pod.id.clone(),
                        light: live.light,
                        state,
                        enabled_routines,
                    });
                }
            }

            let snapshot = CloudPodsSnapshot {
                pods: pods.clone(),
                bots: hosted_rows,
                overlaps: self.cloud_pods_sync.overlaps.clone(),
                loading: false,
                can_subscribe: true,
                can_manage_subscriptions: can_billing,
            };

            for (_, group) in self.panes.iter_groups_mut() {
                for tab in group.tabs_mut().iter_mut() {
                    if let TabView::CloudPods(view) = &mut tab.view {
                        changed |= view.sync(snapshot.clone());
                    }
                }
            }
        }

        self.cloud_pods_sync.last_sync = Some(SyncKey {
            lang,
            utc_minute,
            pods,
            routines_rev,
            can_billing,
            tab_ids,
            bot_live,
        });
        changed
    }

    fn handle_cloud_pods_action(&mut self, action: CloudPodsAction) -> bool {
        match action {
            CloudPodsAction::AddPod | CloudPodsAction::UpgradePod(_) => {
                self.open_pod_plans_or_notice(None)
            }
            CloudPodsAction::ManageSubscriptions => self.open_manage_subscriptions(),
            CloudPodsAction::OpenBot(bot_id) => {
                if let Some(row) = self.explore.bots().row(bot_id).cloned() {
                    self.open_bot_tab(row)
                } else {
                    false
                }
            }
            CloudPodsAction::MoveBotLocal(bot_id) => {
                #[cfg(all(windows, feature = "cloud-bot-preview"))]
                {
                    self.move_chat_local(bot_id.as_uuid())
                }
                #[cfg(not(all(windows, feature = "cloud-bot-preview")))]
                {
                    let _ = bot_id;
                    false
                }
            }
            CloudPodsAction::ToggleBotPause { bot, pause } => self.choose_bot_roster_action(
                Some(bot),
                if pause {
                    MenuAction::PauseBot
                } else {
                    MenuAction::ResumeBot
                },
            ),
        }
    }
}

fn build_cloud_pods_indicator(
    lang: Lang,
    pods: &[BotPod],
    overlaps: &HashMap<String, OverlapWarning>,
    queued_by_bot: &HashMap<BotId, u32>,
    roster: &crate::bots::BotsRoster,
) -> CloudPodsIndicator {
    if pods.is_empty() {
        return CloudPodsIndicator {
            pod_count: 0,
            tone: CloudPodsTone::Empty,
            tooltip: t(lang, Words::CloudPodsNoneTooltip).to_owned(),
        };
    }

    let online_pods = pods.iter().filter(|p| p.status == "online").count();
    let total_hosted: usize = pods.iter().map(|p| pod_hosted_count(p) as usize).sum();
    let mut total_active: usize = pods
        .iter()
        .map(|p| p.active_now.unwrap_or(0) as usize)
        .sum();
    let mut total_queued: usize = pods
        .iter()
        .map(|p| p.queued_now.unwrap_or(0) as usize)
        .sum();

    if total_active == 0 {
        for pod in pods {
            for raw in &pod.bots {
                if let Ok(uuid) = Uuid::parse_str(raw)
                    && roster.is_bot_working(BotId::from_uuid(uuid))
                {
                    total_active += 1;
                }
            }
        }
    }
    if total_queued == 0 {
        for pod in pods {
            for raw in &pod.bots {
                if let Ok(uuid) = Uuid::parse_str(raw)
                    && queued_by_bot
                        .get(&BotId::from_uuid(uuid))
                        .is_some_and(|p| *p > 0)
                {
                    total_queued += 1;
                }
            }
        }
    }

    let summary = fill(
        t(lang, Words::CloudPodsSummary),
        &[
            &online_pods.to_string(),
            &total_hosted.to_string(),
            &total_active.to_string(),
            &total_queued.to_string(),
        ],
    );

    // Walk `pods` in stable display order so the tooltip never flickers across HashMap iteration.
    if let Some((pod, warning)) = pods
        .iter()
        .find_map(|p| overlaps.get(&p.id).map(|w| (p, w)))
    {
        let title = fill(
            t(lang, Words::CloudPodsNotEnoughCapacityAt),
            &[&warning.time_label],
        );
        return CloudPodsIndicator {
            pod_count: pods.len(),
            tone: CloudPodsTone::Warning,
            tooltip: format!("{} · {title}", pod.name),
        };
    }
    if let Some(full) = pods.iter().find(|p| pod_is_full(p)) {
        let detail = if pod_low_disk(full) {
            let free = full.disk_free_mb.map(format_disk_gb).unwrap_or_default();
            let free_label = fill(t(lang, Words::CloudPodsDiskFree), &[&free]);
            format!("{} · {free_label}", full.name)
        } else {
            fill(t(lang, Words::CloudPodsPodFullWarning), &[&full.name])
        };
        return CloudPodsIndicator {
            pod_count: pods.len(),
            tone: CloudPodsTone::Warning,
            tooltip: detail,
        };
    }
    if total_queued > 0 {
        return CloudPodsIndicator {
            pod_count: pods.len(),
            tone: CloudPodsTone::Queued,
            tooltip: summary,
        };
    }
    if total_active > 0 {
        return CloudPodsIndicator {
            pod_count: pods.len(),
            tone: CloudPodsTone::Working,
            tooltip: summary,
        };
    }
    CloudPodsIndicator {
        pod_count: pods.len(),
        tone: CloudPodsTone::Ready,
        tooltip: summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    use crate::bots::link::PodRoutineRecord;
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    use koru_delegate_core::ScheduleId;
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    use koru_recurrence::RecurrenceRule;

    #[test]
    fn cloud_pods_entry_points_open_and_reuse_single_tab_and_handle_unconfigured_billing() {
        let (mut view, _) = crate::mainview::harness::on_document();
        let before_tabs = view.tabs().len();

        // Entry point 1: Bots → … → Cloud Pods menu action
        assert!(view.choose_bot_roster_action(None, MenuAction::CloudPods { count: 0 }));
        assert_eq!(view.tabs().len(), before_tabs + 1);
        assert!(matches!(
            view.tabs().active_tab().view,
            TabView::CloudPods(_)
        ));

        // Entry point 2: Bots header `☁` icon button focuses the same tab instead of duplicating
        assert!(view.open_cloud_pods());
        assert_eq!(view.tabs().len(), before_tabs + 1);

        // Clicking Add Pod / Manage Subscriptions without configured billing gives a clean notice
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        {
            view.cloud_watch.clear_billing_for_test();
        }
        assert!(view.open_pod_plans_or_notice(None));
        assert!(view.toast.is_some());
        view.toast = None;
        assert!(view.open_manage_subscriptions());
        assert!(view.toast.is_some());
    }

    #[test]
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    fn sync_cloud_pods_computes_all_four_header_states_caches_overlaps_and_orders_deterministically()
     {
        let (mut view, _) = crate::mainview::harness::on_document();
        let ws = view.current_workspace().unwrap();
        let home = koru_store_core::ids::WorkspaceId::from_uuid(ws.as_uuid());

        view.account_state.stage = koru_agent_wire::AccountStage::SignedIn;
        view.account_state.active_scope = 7;
        view.account_state.active_account_id = Some(Uuid::new_v4().to_string());

        // 1. 0 Pods -> Empty muted state
        view.cloud_watch
            .routes
            .set_pods_for_test(&view.account_state, vec![]);
        view.sync_cloud_pods();
        let ind = view.explore.bots().cloud_pods_indicator();
        assert_eq!(ind.tone, CloudPodsTone::Empty);
        assert_eq!(ind.pod_count, 0);

        // 2. 1 Pod online idle -> Ready
        let bot1 = crate::bots::tests::bot(BotId::mint(), home, "Claudio", false);
        let bot2 = crate::bots::tests::bot(BotId::mint(), home, "Tres", false);
        view.explore
            .bots_mut()
            .listed_for_test(vec![bot1.clone().into(), bot2.clone().into()]);

        let mut pod = BotPod {
            id: Uuid::new_v4().to_string(),
            name: "Pod A".into(),
            status: "online".into(),
            region: "us".into(),
            desktop: true,
            bots: vec![bot1.id.as_uuid().to_string(), bot2.id.as_uuid().to_string()],
            hosted_count: Some(2),
            hosted_limit: Some(30),
            active_limit: Some(1),
            active_now: Some(0),
            queued_now: Some(0),
            desktop_count: Some(0),
            desktop_limit: Some(1),
            disk_gb: Some(20),
            disk_free_mb: Some(10_240),
        };
        view.cloud_watch
            .routes
            .set_pods_for_test(&view.account_state, vec![pod.clone()]);
        view.sync_cloud_pods();
        assert_eq!(
            view.explore.bots().cloud_pods_indicator().tone,
            CloudPodsTone::Ready
        );
        assert_eq!(
            view.explore
                .bots()
                .bot_cloud_status(bot1.id)
                .map(|s| s.pod_name.as_str()),
            Some("Pod A")
        );

        // 3. Active working -> Working (green dot)
        pod.active_now = Some(1);
        view.cloud_watch
            .routes
            .set_pods_for_test(&view.account_state, vec![pod.clone()]);
        view.sync_cloud_pods();
        assert_eq!(
            view.explore.bots().cloud_pods_indicator().tone,
            CloudPodsTone::Working
        );

        // 4. Queued turn -> Queued (amber dot)
        pod.queued_now = Some(2);
        view.cloud_watch
            .routes
            .set_pods_for_test(&view.account_state, vec![pod.clone()]);
        view.sync_cloud_pods();
        assert_eq!(
            view.explore.bots().cloud_pods_indicator().tone,
            CloudPodsTone::Queued
        );

        // 5. Routine schedule overlap (> active_limit = 1) -> Warning plate + memoized across polls
        pod.queued_now = Some(0);
        pod.active_now = Some(0);
        let rule = RecurrenceRule::zoned("0 9 * * *".parse().unwrap(), "UTC").unwrap();
        view.explore.bots_mut().set_pod_routines_for_test(vec![
            (
                bot1.id,
                vec![PodRoutineRecord {
                    schedule_id: ScheduleId::mint(),
                    name: "Morning digest".into(),
                    recurrence: rule.clone(),
                }],
            ),
            (
                bot2.id,
                vec![PodRoutineRecord {
                    schedule_id: ScheduleId::mint(),
                    name: "News scan".into(),
                    recurrence: rule.clone(),
                }],
            ),
        ]);
        view.cloud_watch
            .routes
            .set_pods_for_test(&view.account_state, vec![pod.clone()]);
        assert!(view.open_cloud_pods());
        let recomputes_after_open = view.cloud_pods_sync.overlap_recomputes;
        let snapshots_after_open = view.cloud_pods_sync.snapshot_rebuilds;
        assert_eq!(recomputes_after_open, 1);
        assert_eq!(snapshots_after_open, 1);

        // Repeated poll ticks with unchanged inputs do ZERO overlap recomputes and ZERO snapshot rebuilds.
        for _ in 0..5 {
            assert!(!view.sync_cloud_pods());
        }
        assert_eq!(
            view.cloud_pods_sync.overlap_recomputes,
            recomputes_after_open
        );
        assert_eq!(view.cloud_pods_sync.snapshot_rebuilds, snapshots_after_open);

        let warn = view.explore.bots().cloud_pods_indicator();
        assert_eq!(warn.tone, CloudPodsTone::Warning);
        assert!(warn.tooltip.contains("Pod A"), "tooltip={}", warn.tooltip);

        // 6. Multiple overlapping Pods pick the first Pod in stable display order (never HashMap order).
        let bot3 = crate::bots::tests::bot(BotId::mint(), home, "Dos", false);
        let bot4 = crate::bots::tests::bot(BotId::mint(), home, "Agy", false);
        view.explore.bots_mut().listed_for_test(vec![
            bot1.clone().into(),
            bot2.clone().into(),
            bot3.clone().into(),
            bot4.clone().into(),
        ]);
        view.explore.bots_mut().set_pod_routines_for_test(vec![
            (
                bot1.id,
                vec![PodRoutineRecord {
                    schedule_id: ScheduleId::mint(),
                    name: "Morning digest".into(),
                    recurrence: rule.clone(),
                }],
            ),
            (
                bot2.id,
                vec![PodRoutineRecord {
                    schedule_id: ScheduleId::mint(),
                    name: "News scan".into(),
                    recurrence: rule.clone(),
                }],
            ),
            (
                bot3.id,
                vec![PodRoutineRecord {
                    schedule_id: ScheduleId::mint(),
                    name: "Trend scan".into(),
                    recurrence: rule.clone(),
                }],
            ),
            (
                bot4.id,
                vec![PodRoutineRecord {
                    schedule_id: ScheduleId::mint(),
                    name: "Watch".into(),
                    recurrence: rule,
                }],
            ),
        ]);
        let pod_b = BotPod {
            id: Uuid::new_v4().to_string(),
            name: "Pod B".into(),
            bots: vec![bot3.id.as_uuid().to_string(), bot4.id.as_uuid().to_string()],
            ..pod.clone()
        };
        view.cloud_watch
            .routes
            .set_pods_for_test(&view.account_state, vec![pod.clone(), pod_b]);
        view.sync_cloud_pods();
        assert!(
            view.explore
                .bots()
                .cloud_pods_indicator()
                .tooltip
                .starts_with("Pod A · "),
            "tooltip={}",
            view.explore.bots().cloud_pods_indicator().tooltip
        );
        assert_eq!(
            view.cloud_pods_sync.overlap_recomputes,
            recomputes_after_open + 1
        );

        // 7. Low disk (< 512 MiB) without overlaps -> Warning with localized free disk tooltip
        view.explore.bots_mut().set_pod_routines_for_test(vec![]);
        pod.disk_free_mb = Some(256);
        view.cloud_watch
            .routes
            .set_pods_for_test(&view.account_state, vec![pod]);
        view.sync_cloud_pods();
        let disk_warn = view.explore.bots().cloud_pods_indicator();
        assert_eq!(disk_warn.tone, CloudPodsTone::Warning);
        assert!(disk_warn.tooltip.contains("Pod A · 0.2 GB free"));
    }
}
