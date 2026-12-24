// SPDX-License-Identifier: MPL-2.0
use super::*;

fn file(root: DirectoryRootId) -> TabRef {
    TabRef::DirectoryFile {
        root,
        relative_path: koru_api_client::directory_roots::DirectoryPath::UnixBytes(
            b"same-name.txt".to_vec(),
        ),
    }
}
fn pin(root: DirectoryRootId) -> PinnedTabRef {
    PinnedTabRef {
        target: file(root),
        workspace: WorkspaceId::new(),
        scroll: 37.,
        show_title: false,
    }
}
#[test]
fn only_removed_root_tokens_leave_flat_nested_and_legacy_sessions() {
    let removed = DirectoryRootId::new();
    let kept = DirectoryRootId::new();
    let file = |root| TabRef::DirectoryFile {
        root,
        relative_path: koru_api_client::directory_roots::DirectoryPath::UnixBytes(
            b"note.txt".to_vec(),
        ),
    };
    let rows = vec![(file(removed), 1.), (file(kept), 2.), (TabRef::Welcome, 0.)];
    let mut settings = Settings::default();
    settings.tabs = rows.clone();
    settings.tab = 1;
    settings
        .sessions
        .push((WorkspaceId::new(), rows.clone(), 1));
    settings.pane_tree = Some(PaneTreeState {
        root: PaneNodeState::Group {
            main: rows,
            pinned: vec![],
            active: GroupActiveState::Main(1),
        },
        focused: vec![],
    });
    settings.directory_recents.record(
        FileTabRef::new(
            removed,
            koru_api_client::directory_roots::DirectoryPath::UnixBytes(b"note.txt".to_vec()),
        )
        .unwrap(),
    );
    settings.directory_recents.record(
        FileTabRef::new(
            kept,
            koru_api_client::directory_roots::DirectoryPath::UnixBytes(b"note.txt".to_vec()),
        )
        .unwrap(),
    );
    settings.forget_directory_root(removed);
    assert_eq!(settings.tabs, vec![(file(kept), 2.), (TabRef::Welcome, 0.)]);
    assert_eq!(settings.tab, 0);
    assert_eq!(settings.sessions[0].1, settings.tabs);
    assert_eq!(settings.directory_recents.as_slice().len(), 1);
    assert_eq!(settings.directory_recents.as_slice()[0].root(), kept);
    let PaneNodeState::Group { main, active, .. } = &settings.pane_tree.unwrap().root else {
        panic!();
    };
    assert_eq!(main, &settings.tabs);
    assert_eq!(*active, GroupActiveState::Main(0));
}

#[test]
fn nested_pinned_groups_preserve_layout_and_adjust_surviving_active_indexes() {
    let removed = DirectoryRootId::new();
    let kept = DirectoryRootId::new();
    let kept_pin = pin(kept);
    let mut settings = Settings::default();
    settings.pinned_tabs = vec![pin(removed), kept_pin.clone()];
    settings.pinned_tab = Some(1);
    settings.pane_tree = Some(PaneTreeState {
        focused: vec![1, 0],
        root: PaneNodeState::Split {
            axis: SplitAxisState::Horizontal,
            ratio: 0.3,
            left: Box::new(PaneNodeState::Group {
                main: vec![(file(removed), 0.), (TabRef::Welcome, 9.)],
                pinned: vec![pin(removed), kept_pin.clone()],
                active: GroupActiveState::Pinned(1),
            }),
            right: Box::new(PaneNodeState::Split {
                axis: SplitAxisState::Vertical,
                ratio: 0.7,
                left: Box::new(PaneNodeState::Group {
                    main: vec![(file(kept), 5.)],
                    pinned: vec![pin(removed)],
                    active: GroupActiveState::Pinned(0),
                }),
                right: Box::new(PaneNodeState::Group {
                    main: vec![(TabRef::Welcome, 2.), (file(removed), 3.), (file(kept), 4.)],
                    pinned: vec![],
                    active: GroupActiveState::Main(2),
                }),
            }),
        },
    });
    settings.forget_directory_root(removed);
    assert_eq!(settings.pinned_tabs, vec![kept_pin.clone()]);
    assert_eq!(settings.pinned_tab, Some(0));
    let pane = settings.pane_tree.as_ref().unwrap();
    assert_eq!(pane.focused, vec![1, 0]);
    let PaneNodeState::Split {
        axis,
        ratio,
        left,
        right,
    } = &pane.root
    else {
        panic!()
    };
    assert_eq!(*axis, SplitAxisState::Horizontal);
    assert_eq!(*ratio, 0.3);
    assert_eq!(
        **left,
        PaneNodeState::Group {
            main: vec![(TabRef::Welcome, 9.)],
            pinned: vec![kept_pin],
            active: GroupActiveState::Pinned(0),
        }
    );
    let PaneNodeState::Split {
        ratio, left, right, ..
    } = &**right
    else {
        panic!()
    };
    assert_eq!(*ratio, 0.7);
    assert_eq!(
        **left,
        PaneNodeState::Group {
            main: vec![(file(kept), 5.)],
            pinned: vec![],
            active: GroupActiveState::Main(0),
        }
    );
    assert_eq!(
        **right,
        PaneNodeState::Group {
            main: vec![(TabRef::Welcome, 2.), (file(kept), 4.)],
            pinned: vec![],
            active: GroupActiveState::Main(1),
        }
    );
}

#[test]
fn removed_active_pin_and_empty_strips_have_safe_fallback_without_touching_native_recents() {
    let removed = DirectoryRootId::new();
    let native = DocumentId::new();
    let mut settings = Settings::default();
    settings.tabs = vec![(file(removed), 8.)];
    settings.tab = 50;
    settings.pinned_tabs = vec![pin(removed)];
    settings.pinned_tab = Some(0);
    settings.recents = vec![native];
    settings.sessions = vec![(WorkspaceId::new(), vec![(file(removed), 6.)], 4)];
    settings.forget_directory_root(removed);
    assert!(settings.tabs.is_empty());
    assert_eq!(settings.tab, 0);
    assert!(settings.pinned_tabs.is_empty());
    assert_eq!(settings.pinned_tab, None);
    assert!(settings.sessions[0].1.is_empty());
    assert_eq!(settings.sessions[0].2, 0);
    assert_eq!(settings.recents, vec![native]);
    // Idempotent completion cannot shift a neighboring entry twice.
    settings.forget_directory_root(removed);
    assert_eq!(settings.recents, vec![native]);
    assert_eq!(settings.tab, 0);
}
