// SPDX-License-Identifier: MPL-2.0

//! Directory launches retain their native path across asynchronous profile
//! adoption. A fallback workspace is never success for an explicit path.
use super::*;
use crate::profile_wait::WaitAttempt;

pub(super) struct Pending {
    source: WindowId,
    origin: uuid::Uuid,
    intent: u64,
    path: std::path::PathBuf,
    profile: koru_core::ProfileId,
    workspace: WorkspaceId,
    attempt: Option<WaitAttempt>,
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Waiting,
    Ready,
    Failed,
}

impl Pending {
    fn matches_transition(
        &self,
        target: crate::RuntimeTransition,
        current_profile: Option<koru_core::ProfileId>,
    ) -> bool {
        match target {
            crate::RuntimeTransition::Workspace(workspace) => {
                current_profile == Some(self.profile) && workspace == self.workspace
            }
            crate::RuntimeTransition::Profile {
                profile, workspace, ..
            } => profile == self.profile && workspace == Some(self.workspace),
            _ => false,
        }
    }
    fn outcome(
        &self,
        profile: Option<koru_core::ProfileId>,
        workspace: Option<WorkspaceId>,
        opening: Option<WaitAttempt>,
    ) -> Outcome {
        if opening.is_some() {
            return if opening == self.attempt {
                Outcome::Waiting
            } else {
                Outcome::Failed
            };
        }
        if profile == Some(self.profile) && workspace == Some(self.workspace) {
            Outcome::Ready
        } else {
            Outcome::Failed
        }
    }
}

impl<H: Host> App<H> {
    pub(super) fn begin_directory_navigation(
        &mut self,
        source: WindowId,
        origin: uuid::Uuid,
        intent: u64,
        path: std::path::PathBuf,
        profile: koru_core::ProfileId,
        workspace: WorkspaceId,
    ) {
        if self.runtime.profile.id() == Some(profile) {
            self.switch_workspace(workspace);
        } else {
            self.begin_profile_switch(source, profile, Some(workspace));
        }
        self.directory_navigation
            .retain(|pending| pending.source != source);
        self.directory_navigation.push(Pending {
            source,
            origin,
            intent,
            path,
            profile,
            workspace,
            attempt: self.profile_opening.as_ref().map(|opening| opening.attempt),
        });
    }

    pub(super) fn service_directory_navigation(&mut self) {
        let opening = self.profile_opening.as_ref().map(|opening| opening.attempt);
        let profile = self.runtime.profile.id();
        let workspace = self.runtime.live_workspace.then_some(self.runtime.current);
        self.directory_navigation.retain(|pending| {
            let Some(pane) = self.panes.get_mut(&pending.source) else {
                return false;
            };
            if self
                .pending_runtime_transition
                .is_some_and(|transition| pending.matches_transition(transition, profile))
            {
                return true;
            }
            let result = match pending.outcome(profile, workspace, opening) {
                Outcome::Waiting => return true,
                Outcome::Ready => Ok(()),
                Outcome::Failed => Err("Koru could not open the requested workspace.".into()),
            };
            let consumed = pane.view.directory_navigation_finished(
                pending.origin,
                pending.intent,
                pending.path.clone(),
                result,
            );
            pane.window.request_redraw();
            !consumed
        });
    }

    pub(super) fn cancel_directory_transition(&mut self, transition: crate::RuntimeTransition) {
        let profile = self.runtime.profile.id();
        self.directory_navigation.retain(|pending| {
            if !pending.matches_transition(transition, profile) {
                return true;
            }
            if let Some(pane) = self.panes.get_mut(&pending.source) {
                pane.view
                    .directory_navigation_cancelled(pending.origin, pending.intent);
                pane.window.request_redraw();
            }
            false
        });
    }
}

#[cfg(test)]
mod tests;
