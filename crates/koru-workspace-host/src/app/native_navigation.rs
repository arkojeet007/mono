// SPDX-License-Identifier: MPL-2.0

//! Preserve the entire native navigation gesture while file-close consent is
//! pending. Stable document identities are resolved again after consent.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Navigation {
    pub source: WindowId,
    pub target: crate::NavigationTarget,
    pub match_text: Option<String>,
    pub disposition: SearchTargetDisposition,
    pub retry_moved_document: bool,
}

#[derive(Default)]
pub(super) struct PendingNavigation {
    sequence: u64,
    pending: Option<(u64, Navigation)>,
}

#[derive(Default)]
pub(super) struct RetirementConsent {
    cancelled: Option<(koru_core::ProfileId, WorkspaceId)>,
}

impl RetirementConsent {
    pub fn cancel(&mut self, profile: koru_core::ProfileId, workspace: WorkspaceId) {
        self.cancelled = Some((profile, workspace));
    }

    pub fn allows_prompt(&mut self, profile: koru_core::ProfileId, workspace: WorkspaceId) -> bool {
        if self.cancelled == Some((profile, workspace)) {
            return false;
        }
        self.cancelled = None;
        true
    }
}

impl PendingNavigation {
    pub fn retain_intent(&mut self, resumed: Option<u64>, navigation: Navigation) -> u64 {
        let intent = resumed.unwrap_or_else(|| {
            self.sequence = self
                .sequence
                .checked_add(1)
                .expect("navigation intent exhausted");
            self.sequence
        });
        self.pending = Some((intent, navigation));
        intent
    }

    pub fn take(&mut self, intent: u64) -> Option<Navigation> {
        if self
            .pending
            .as_ref()
            .is_some_and(|(current, _)| *current == intent)
        {
            self.pending.take().map(|(_, navigation)| navigation)
        } else {
            None
        }
    }
}

impl<H: Host> App<H> {
    pub(super) fn land_in_profile_workspace(
        &mut self,
        workspace: WorkspaceId,
        attempt: crate::profile_wait::WaitAttempt,
    ) {
        let transition = crate::RuntimeTransition::ProfileLanding { workspace, attempt };
        if self.runtime.profile.id() != Some(attempt.profile)
            || !self.panes.contains_key(&attempt.window)
            || !self.profile_waits.is_current(attempt)
        {
            if self.pending_runtime_transition == Some(transition) {
                self.pending_runtime_transition = None;
            }
            return;
        }
        self.switch_workspace_with_transition(workspace, transition);
        if self.pending_runtime_transition == Some(transition) {
            return;
        }
        if !self.runtime.live_workspace || self.runtime.current != workspace {
            self.profile_waits.landing_failed(attempt);
        }
    }

    pub(super) fn resume_native_navigation(&mut self, intent: u64, event_loop: &ActiveEventLoop) {
        let Some(navigation) = self.native_navigation.take(intent) else {
            return;
        };
        if !self.panes.contains_key(&navigation.source) {
            self.pending_runtime_transition = None;
            return;
        }
        self.navigate_with_retry(
            event_loop,
            navigation.source,
            navigation.target,
            navigation.match_text,
            navigation.disposition,
            navigation.retry_moved_document,
            Some(intent),
        );
        // A resolver failure, cross-profile handoff, or already-current target
        // also settles this gesture; only a new consent wait keeps it pending.
        if self.native_navigation.pending.is_none()
            && self.pending_runtime_transition
                == Some(crate::RuntimeTransition::NativeNavigation(intent))
        {
            self.pending_runtime_transition = None;
        }
    }

    pub(super) fn cancel_native_navigation(&mut self, transition: crate::RuntimeTransition) {
        if let crate::RuntimeTransition::NativeNavigation(intent) = transition {
            self.native_navigation.take(intent);
        }
        if let crate::RuntimeTransition::ProfileLanding { attempt, .. } = transition
            && self.profile_waits.is_current(attempt)
        {
            self.profile_waits.leave(attempt.window);
            if let Some(pane) = self.panes.get_mut(&attempt.window) {
                pane.view.set_profile_wait(None);
                pane.window.request_redraw();
            }
        }
    }
}

#[cfg(test)]
mod tests;
