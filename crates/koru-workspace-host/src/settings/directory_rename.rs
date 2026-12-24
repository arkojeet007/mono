// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::directory_roots::rename::remap;
use koru_api_client::directory_roots::DirectoryTarget;

fn tab(value: &mut TabRef, source: &DirectoryTarget, destination: &DirectoryTarget, subtree: bool) {
    if let TabRef::DirectoryFile {
        root,
        relative_path,
    } = value
    {
        if let Some(mapped) = remap(
            &DirectoryTarget {
                root: *root,
                relative: relative_path.clone(),
            },
            source,
            destination,
            subtree,
        ) {
            *relative_path = mapped.relative;
        }
    }
}

#[cfg(test)]
mod tests;
fn tree(
    node: &mut PaneNodeState,
    source: &DirectoryTarget,
    destination: &DirectoryTarget,
    subtree: bool,
) {
    match node {
        PaneNodeState::Split { left, right, .. } => {
            tree(left, source, destination, subtree);
            tree(right, source, destination, subtree);
        }
        PaneNodeState::Group { main, pinned, .. } => {
            for (item, _) in main {
                tab(item, source, destination, subtree);
            }
            for item in pinned {
                tab(&mut item.target, source, destination, subtree);
            }
        }
    }
}
impl Settings {
    pub fn remap_directory_entry(
        &mut self,
        source: &DirectoryTarget,
        destination: &DirectoryTarget,
        subtree: bool,
    ) {
        for (item, _) in &mut self.tabs {
            tab(item, source, destination, subtree);
        }
        for item in &mut self.pinned_tabs {
            tab(&mut item.target, source, destination, subtree);
        }
        if let Some(state) = &mut self.pane_tree {
            tree(&mut state.root, source, destination, subtree);
        }
        for (_, tabs, _) in &mut self.sessions {
            for (item, _) in tabs {
                tab(item, source, destination, subtree);
            }
        }
        self.directory_recents.remap(source, destination, subtree);
        self.directory_mentions.remap(source, destination, subtree);
        self.library_views.remap(source, destination, subtree);
    }
}
