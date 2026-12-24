// SPDX-License-Identifier: MPL-2.0

//! Pure pruning of the existing session file, never native document history.
use super::*;
use koru_api_client::directory_roots::DirectoryRootId;

fn keep(tab: &TabRef, root: DirectoryRootId) -> bool {
    !matches!(tab, TabRef::DirectoryFile { root: id, .. } if *id == root)
}
fn prune<T>(rows: &mut Vec<T>, active: &mut usize, keep: impl Fn(&T) -> bool) {
    let before = rows.iter().take(*active).filter(|row| keep(row)).count();
    rows.retain(keep);
    *active = before.min(rows.len().saturating_sub(1));
}
fn tree(node: &mut PaneNodeState, keep: &impl Fn(&TabRef) -> bool) {
    match node {
        PaneNodeState::Split { left, right, .. } => {
            tree(left, keep);
            tree(right, keep);
        }
        PaneNodeState::Group {
            main,
            pinned,
            active,
        } => {
            let mut main_index = if let GroupActiveState::Main(index) = active {
                *index
            } else {
                0
            };
            let mut pin_index = if let GroupActiveState::Pinned(index) = active {
                *index
            } else {
                0
            };
            prune(main, &mut main_index, |(tab, _)| keep(tab));
            prune(pinned, &mut pin_index, |pin| keep(&pin.target));
            *active = match *active {
                GroupActiveState::Pinned(_) if !pinned.is_empty() => {
                    GroupActiveState::Pinned(pin_index)
                }
                _ => GroupActiveState::Main(main_index),
            };
        }
    }
}
impl Settings {
    pub fn forget_directory_root(&mut self, root: DirectoryRootId) {
        self.forget_directory_matching(|tab| keep(tab, root));
        self.directory_recents.remove_root(root);
        self.directory_mentions.remove_root(root);
        self.library_views.remove_root(root);
    }
    pub fn forget_directory_entry(
        &mut self,
        source: &koru_api_client::directory_roots::DirectoryTarget,
        subtree: bool,
    ) {
        self.forget_directory_matching(|tab| match tab {
            TabRef::DirectoryFile {
                root,
                relative_path,
            } => crate::directory_roots::rename::remap(
                &koru_api_client::directory_roots::DirectoryTarget {
                    root: *root,
                    relative: relative_path.clone(),
                },
                source,
                source,
                subtree,
            )
            .is_none(),
            _ => true,
        });
        self.directory_recents.forget_entry(source, subtree);
    }
    fn forget_directory_matching(&mut self, keep: impl Fn(&TabRef) -> bool) {
        prune(&mut self.tabs, &mut self.tab, |(tab, _)| keep(tab));
        let mut pinned = self.pinned_tab.unwrap_or(0);
        let was_removed = self
            .pinned_tab
            .and_then(|i| self.pinned_tabs.get(i))
            .is_some_and(|pin| !keep(&pin.target));
        prune(&mut self.pinned_tabs, &mut pinned, |pin| keep(&pin.target));
        self.pinned_tab = self
            .pinned_tab
            .and_then(|_| (!was_removed && !self.pinned_tabs.is_empty()).then_some(pinned));
        if let Some(state) = &mut self.pane_tree {
            tree(&mut state.root, &keep);
        }
        for (_, tabs, active) in &mut self.sessions {
            prune(tabs, active, |(tab, _)| keep(tab));
        }
    }
}

#[cfg(test)]
mod tests;
