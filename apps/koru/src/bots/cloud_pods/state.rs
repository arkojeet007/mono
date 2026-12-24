// SPDX-License-Identifier: MPL-2.0

//! Snapshot and intent model for the unified Cloud Pods Manager tab (`07` + `05`).

use super::overlap::{OverlapWarning, WarningFingerprint, pod_warning_fingerprint};
use koru_agent_wire::BotPod;
use koru_ai_core::bots::BotId;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BotLiveState {
    Working,
    Queued(u16),
    Ready,
    Paused,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HostedBotRow {
    pub id: BotId,
    pub name: String,
    pub avatar: u8,
    pub pod_id: String,
    pub light: bool,
    pub state: BotLiveState,
    pub enabled_routines: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CloudPodsAction {
    AddPod,
    ManageSubscriptions,
    UpgradePod(String),
    DismissWarning(WarningFingerprint),
    RenamePod { pod_id: String, name: String },
    OpenBot(BotId),
    MoveBotLocal(BotId),
    ToggleBotPause { bot: BotId, pause: bool },
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct CloudPodsSnapshot {
    pub pods: Vec<BotPod>,
    pub bots: Vec<HostedBotRow>,
    pub overlaps: HashMap<String, OverlapWarning>,
    pub dismissed_warnings: HashSet<WarningFingerprint>,
    pub loading: bool,
    pub can_subscribe: bool,
    pub can_manage_subscriptions: bool,
}

impl CloudPodsSnapshot {
    /// Active, undismissed warning fingerprint for `pod`, if any.
    pub(crate) fn active_warning(&self, pod: &BotPod) -> Option<WarningFingerprint> {
        let fp = pod_warning_fingerprint(pod, self.overlaps.get(&pod.id))?;
        (!self.dismissed_warnings.contains(&fp)).then_some(fp)
    }
}

#[derive(Default)]
pub(crate) struct State {
    pub snapshot: CloudPodsSnapshot,
    pub selected_pod: Option<String>,
    pub pending: Option<CloudPodsAction>,
    pub generation: u64,
}

impl State {
    pub(crate) fn apply(&mut self, snapshot: CloudPodsSnapshot) -> bool {
        if self.snapshot == snapshot {
            return false;
        }
        self.snapshot = snapshot;
        let still_present = self
            .selected_pod
            .as_ref()
            .is_some_and(|id| self.snapshot.pods.iter().any(|p| &p.id == id));
        if !still_present {
            // Prefer selecting a Pod that currently has an undismissed
            // overlap/capacity warning so clicking the amber header indicator
            // lands directly on it.
            self.selected_pod = self
                .snapshot
                .pods
                .iter()
                .find(|p| self.snapshot.active_warning(p).is_some())
                .or_else(|| self.snapshot.pods.first())
                .map(|p| p.id.clone());
        }
        self.generation = self.generation.wrapping_add(1);
        true
    }

    pub(crate) fn select_pod(&mut self, pod_id: String) -> bool {
        if self.selected_pod.as_deref() == Some(pod_id.as_str()) {
            return false;
        }
        if !self.snapshot.pods.iter().any(|p| p.id == pod_id) {
            return false;
        }
        self.selected_pod = Some(pod_id);
        self.generation = self.generation.wrapping_add(1);
        true
    }

    pub(crate) fn selected_pod(&self) -> Option<&BotPod> {
        let id = self.selected_pod.as_deref()?;
        self.snapshot.pods.iter().find(|p| p.id == id)
    }
}
