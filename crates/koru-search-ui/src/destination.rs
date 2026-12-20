// SPDX-License-Identifier: MPL-2.0

//! **Where new things go when no window of Koru's says**: the workspace the
//! Launcher names in its footer while it is over the whole screen.

use crate::*;

impl LauncherSurface {
    /// The workspaces new things may go to, the likeliest first: the one the
    /// person chose, then the one they used last. Ones that are gone, put away
    /// or another profile's are passed over.
    pub fn set_destinations(&mut self, preferred: Vec<WorkspaceId>) {
        self.destinations = preferred;
    }

    /// The workspace new things go to, and whose it is. `None` while the
    /// surface is inside a window, which has a workspace of its own, and until
    /// it is known which ones there are.
    pub fn destination(&self) -> Option<(ProfileId, WorkspaceId)> {
        if self.hosted != mode::Hosted::Everywhere {
            return None;
        }
        let profile = self.selected_profile?;
        let open = self.destination_choices();
        let preferred = self.destinations.iter().find(|id| open.contains(id));
        Some((profile, *preferred.or(open.first())?))
    }

    /// What a workspace is called, once it is known which ones there are.
    pub fn workspace_name(&self, workspace: WorkspaceId) -> Option<String> {
        self.catalog.workspace_name(workspace).map(str::to_owned)
    }

    /// What its menu lists: the profile's workspaces, by name.
    pub(crate) fn destination_choices(&self) -> Vec<WorkspaceId> {
        let Some(profile) = self.selected_profile else {
            return Vec::new();
        };
        let mut open = self.catalog.active_workspaces_of(profile);
        open.sort_by_cached_key(|id| {
            let name = self.catalog.workspace_name(*id).unwrap_or_default();
            (name.to_lowercase(), id.to_storage())
        });
        open
    }

    pub(crate) fn choose_destination(&mut self, row: usize) {
        let Some(profile) = self.selected_profile else {
            return;
        };
        if let Some(&workspace) = self.destination_choices().get(row) {
            self.destinations.retain(|id| *id != workspace);
            self.destinations.insert(0, workspace);
            self.action = Some(LauncherAction::Destination { profile, workspace });
        }
    }

    /// Koru has nobody's work in it yet: there is nothing to search and nowhere
    /// to put anything until it is set up.
    pub(crate) fn needs_profile(&self) -> bool {
        self.hosted == mode::Hosted::Everywhere
            && self.catalog.ready()
            && self.catalog.profiles().is_empty()
    }
}
