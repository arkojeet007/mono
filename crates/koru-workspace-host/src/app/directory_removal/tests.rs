// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::settings::{Settings, TabRef};
use koru_api_client::directory_roots::DirectoryPath;

fn queued() -> (
    State,
    mpsc::Sender<Result<DirectoryRootsSnapshot, String>>,
    DirectoryRootId,
) {
    let root = DirectoryRootId::new();
    let (send, receive) = mpsc::channel();
    let request = Request {
        operation: 17,
        source: WindowId::from(99),
        workspace: WorkspaceId::new(),
        root,
        revision: 3,
    };
    (
        State {
            next: 17,
            pending: None,
            job: Some(Job { request, receive }),
        },
        send,
        root,
    )
}
fn settings(root: DirectoryRootId) -> Settings {
    let mut settings = Settings::default();
    settings.tabs = vec![
        (
            TabRef::DirectoryFile {
                root,
                relative_path: DirectoryPath::UnixBytes(b"keep.txt".to_vec()),
            },
            12.,
        ),
        (TabRef::Welcome, 0.),
    ];
    settings
}

#[test]
fn completion_needs_no_source_window_and_is_consumed_once() {
    let (mut state, send, root) = queued();
    assert!(state.take_completed().is_none());
    assert!(state.running());
    send.send(Ok(DirectoryRootsSnapshot {
        revision: 4,
        roots: vec![],
    }))
    .unwrap();
    // No pane map/App/window is constructed: the host-owned receiver must
    // deliver even if the originating WindowId has already disappeared.
    let completed = state.take_completed().unwrap();
    assert_eq!(completed.request.source, WindowId::from(99));
    assert_eq!(completed.request.operation, 17);
    let mut settings = settings(root);
    completed.apply_settings(&mut settings);
    assert_eq!(settings.tabs, vec![(TabRef::Welcome, 0.)]);
    assert!(!state.running());
    assert!(state.take_completed().is_none());
}

#[test]
fn disconnected_receiver_finishes_without_pruning_session() {
    let (mut state, send, root) = queued();
    drop(send);
    let completed = state.take_completed().unwrap();
    assert!(completed.result.is_err());
    let mut settings = settings(root);
    let before = settings.tabs.clone();
    completed.apply_settings(&mut settings);
    assert_eq!(settings.tabs, before);
    assert!(!state.running());
    assert!(state.take_completed().is_none());
}

#[test]
fn failed_mutation_retains_session_and_releases_busy_state() {
    let (mut state, send, root) = queued();
    send.send(Err("stale revision".into())).unwrap();
    let completed = state.take_completed().unwrap();
    assert_eq!(completed.result.as_ref().unwrap_err(), "stale revision");
    let mut settings = settings(root);
    let before = settings.tabs.clone();
    completed.apply_settings(&mut settings);
    assert_eq!(settings.tabs, before);
    assert!(!state.running());
}

#[test]
fn removal_consent_is_scoped_to_operation_root_and_current_workspace() {
    let (state, _, _) = queued();
    let request = state.job.as_ref().unwrap().request;
    assert!(request.matches_workspace(Some(request.workspace)));
    assert!(!request.matches_workspace(None));
    assert!(!request.matches_workspace(Some(WorkspaceId::new())));
    let newer = Request {
        operation: request.operation + 1,
        ..request
    };
    assert_ne!(request.transition(), newer.transition());
    let another_root = Request {
        root: DirectoryRootId::new(),
        ..request
    };
    assert_ne!(request.transition(), another_root.transition());
}
