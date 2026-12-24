// SPDX-License-Identifier: MPL-2.0

//! Registry removal closes only exact revisions approved before dispatch.
use super::*;
use koru_api_client::directory_roots::{DirectoryRootId, DirectoryRootsSnapshot};
mod receipt;
use receipt::RemovalReceipt;

#[derive(Default)]
pub(super) struct State {
    pending: Option<(DirectoryRootId, RemovalReceipt)>,
    removed: std::collections::HashSet<DirectoryRootId>,
}

impl MainView {
    pub(super) fn directory_root_was_removed(&self, root: DirectoryRootId) -> bool {
        self.directory_removal.removed.contains(&root)
    }

    pub(super) fn prepare_root_removal(&mut self, operation: u64, root: DirectoryRootId) {
        let revisions = self
            .panes
            .iter_groups()
            .flat_map(|(_, group)| group.tabs().iter())
            .filter_map(|tab| {
                tab.notepad_view()
                    .filter(|view| view.target().root == root)
                    .map(|view| (tab.id, view.revision().unwrap_or(0)))
            });
        self.directory_removal.pending =
            Some((root, RemovalReceipt::capture(operation, revisions)));
    }

    pub(super) fn finish_root_removal(
        &mut self,
        operation: u64,
        root: DirectoryRootId,
        snapshot: Option<DirectoryRootsSnapshot>,
    ) {
        let matching = self
            .directory_removal
            .pending
            .as_ref()
            .is_some_and(|(id, receipt)| *id == root && receipt.operation() == operation);
        let receipt = matching.then(|| self.directory_removal.pending.take().unwrap().1);
        let Some(snapshot) = snapshot else {
            self.directory_ui.refresh_requested.set(true);
            return;
        };
        let folder = self.directory_root_name(root);
        self.directory_removal.removed.insert(root);
        self.directory_files.recents.remove_root(root);
        self.directory_files.mentions.remove_root(root);
        self.library_views.remove_root(root);
        // Its pills are no longer vouched for, whatever else is mentioned.
        self.refresh_entity_folders();
        self.recents_stale = true;
        for (_, group) in self.panes.iter_groups_mut() {
            let mut close = Vec::new();
            for (index, tab) in group.tabs_mut().iter_mut().enumerate() {
                let id = tab.id;
                // A page over the folder, or over one inside it, holds
                // nothing that could be lost: it closes with the folder.
                if matches!(&tab.view, TabView::Library(page)
                    if page.disk.as_ref().is_some_and(|folder| folder.root == root))
                {
                    close.push(index);
                    continue;
                }
                let Some(file) = tab
                    .notepad_view_mut()
                    .filter(|file| file.target().root == root)
                else {
                    continue;
                };
                if receipt.as_ref().is_some_and(|receipt| {
                    receipt.may_close(
                        operation,
                        id,
                        file.revision().unwrap_or(0),
                        file.is_saving(),
                    )
                }) {
                    close.push(index);
                } else {
                    file.folder_removed(folder.clone());
                }
            }
            let changed = !close.is_empty();
            for index in close.into_iter().rev() {
                group.take_tab(index);
            }
            if group.is_empty() {
                *group = panes::TabGroup::new(tab::Tab::welcome());
            }
            if changed {
                group.slides.clear();
            }
        }
        self.apply_removed_root_snapshot(root, snapshot);
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.ensure_tab_visible(self.tabs().active());
    }
}

#[cfg(test)]
mod tests;
