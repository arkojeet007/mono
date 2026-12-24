// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_api_client::directory_roots::{DirectoryPath, DirectoryRootId};
fn target(root: DirectoryRootId, path: &[u8]) -> DirectoryTarget {
    DirectoryTarget {
        root,
        relative: DirectoryPath::UnixBytes(path.into()),
    }
}
fn file(target: &DirectoryTarget) -> TabRef {
    TabRef::DirectoryFile {
        root: target.root,
        relative_path: target.relative.clone(),
    }
}
#[test]
fn acknowledged_subtree_updates_existing_sessions_pins_and_recents_only() {
    let root = DirectoryRootId::new();
    let from = target(root, b"old");
    let to = target(root, b"new");
    let child = target(root, b"old/\xff.txt");
    let mapped = target(root, b"new/\xff.txt");
    let neighbor = target(root, b"old-neighbor");
    let mut settings = Settings::default();
    settings.tabs = vec![
        (file(&child), 12.),
        (file(&neighbor), 8.),
        (TabRef::Welcome, 0.),
    ];
    settings.tab = 1;
    settings
        .sessions
        .push((WorkspaceId::new(), settings.tabs.clone(), 1));
    let pin = PinnedTabRef {
        target: file(&child),
        workspace: WorkspaceId::new(),
        scroll: 37.,
        show_title: false,
    };
    settings.pinned_tabs.push(pin.clone());
    settings.pinned_tab = Some(0);
    settings.pane_tree = Some(PaneTreeState {
        root: PaneNodeState::Split {
            axis: SplitAxisState::Horizontal,
            ratio: 0.4,
            left: Box::new(PaneNodeState::Group {
                main: settings.tabs.clone(),
                pinned: vec![pin],
                active: GroupActiveState::Pinned(0),
            }),
            right: Box::new(PaneNodeState::Group {
                main: vec![(file(&neighbor), 8.)],
                pinned: vec![],
                active: GroupActiveState::Main(0),
            }),
        },
        focused: vec![1],
    });
    settings
        .directory_recents
        .record(FileTabRef::new(child.root, child.relative.clone()).unwrap());
    let native = settings.recents.clone();
    settings.remap_directory_entry(&from, &to, true);
    assert_eq!(settings.tabs[0], (file(&mapped), 12.));
    assert_eq!(settings.tabs[1], (file(&neighbor), 8.));
    assert_eq!(settings.tab, 1);
    assert_eq!(settings.sessions[0].1, settings.tabs);
    assert_eq!(settings.pinned_tabs[0].target, file(&mapped));
    assert_eq!(settings.pinned_tabs[0].scroll, 37.);
    assert_eq!(settings.recents, native);
    assert_eq!(
        settings.directory_recents.as_slice()[0].relative_path(),
        &mapped.relative
    );
    let PaneNodeState::Split { left, right, .. } = &settings.pane_tree.as_ref().unwrap().root
    else {
        panic!()
    };
    let PaneNodeState::Group {
        main,
        pinned,
        active,
    } = left.as_ref()
    else {
        panic!()
    };
    assert_eq!(main, &settings.tabs);
    assert_eq!(pinned[0].target, file(&mapped));
    assert_eq!(*active, GroupActiveState::Pinned(0));
    let PaneNodeState::Group { main, .. } = right.as_ref() else {
        panic!()
    };
    assert_eq!(main[0].0, file(&neighbor));
}
#[test]
fn unconfirmed_rename_prunes_closed_pane_tokens_without_affecting_neighbor_or_native_history() {
    let root = DirectoryRootId::new();
    let source = target(root, b"old");
    let child = target(root, b"old/note.txt");
    let other = target(root, b"old-neighbor");
    let mut settings = Settings::default();
    settings.tabs = vec![
        (file(&child), 0.),
        (file(&other), 0.),
        (TabRef::Welcome, 0.),
    ];
    settings.tab = 1;
    settings
        .sessions
        .push((WorkspaceId::new(), settings.tabs.clone(), 1));
    settings
        .directory_recents
        .record(FileTabRef::new(root, child.relative).unwrap());
    let native = settings.recents.clone();
    settings.forget_directory_entry(&source, true);
    assert_eq!(settings.tabs[0].0, file(&other));
    assert_eq!(settings.tab, 0);
    assert_eq!(settings.sessions[0].1, settings.tabs);
    assert!(settings.directory_recents.as_slice().is_empty());
    assert_eq!(settings.recents, native);
}
