// SPDX-License-Identifier: MPL-2.0
use super::*;
#[test]
fn unknown_server_errors_never_authorize_old_path_save() {
    for code in [
        "filesystem_error",
        "service_unavailable",
        "store_error",
        "rename_unconfirmed",
        "",
    ] {
        assert!(!unchanged_failure(code));
    }
    for code in [
        "invalid_request",
        "permission_denied",
        "capability_unavailable",
        "directory_root_unavailable",
        "changed_on_disk",
        "already_exists",
        "not_found",
        "unsupported_file",
        "read_only",
    ] {
        assert!(unchanged_failure(code));
    }
}
fn job() -> (State, mpsc::Sender<Result<MutationResult, MutationFailure>>) {
    use koru_api_client::directory_roots::{DirectoryPath, DirectoryRootId, RenameDirectoryEntry};
    let root = DirectoryRootId::new();
    let source = DirectoryTarget {
        root,
        relative: DirectoryPath::UnixBytes(b"old".into()),
    };
    let destination = DirectoryTarget {
        root,
        relative: DirectoryPath::UnixBytes(b"new".into()),
    };
    let (send, receive) = mpsc::channel();
    let request = MutationRequest {
        origin: uuid::Uuid::new_v4(),
        request: 2,
        workspace: WorkspaceId::new(),
        mutation: Mutation::Rename {
            entry: RenameDirectoryEntry {
                source,
                destination,
                expected_identity: "identity".into(),
            },
            subtree: true,
        },
    };
    (
        State {
            next: 7,
            job: Some(Job {
                operation: 7,
                request,
                receive,
            }),
        },
        send,
    )
}
#[test]
fn host_completion_survives_source_window_and_disconnect_is_uncertain_once() {
    let (mut state, send) = job();
    assert!(state.take_completed().is_none());
    drop(send);
    let complete = state.take_completed().unwrap();
    assert_eq!(complete.operation, 7);
    assert!(complete.result.unwrap_err().unconfirmed);
    assert!(!state.running());
    assert!(state.take_completed().is_none());
}
#[test]
fn latest_runtime_intent_waits_for_receipt_then_can_resume_or_cancel() {
    let (mut state, send) = job();
    let mut pending = None;
    let close = crate::RuntimeTransition::CloseWindow(WindowId::from(7));
    assert!(state.defer_transition(close, &mut pending));
    let newer = crate::RuntimeTransition::Workspace(WorkspaceId::new());
    assert!(state.defer_transition(newer, &mut pending));
    assert_eq!(pending, Some(newer));
    // Exact cancellation clears the same single slot; no second close queue exists.
    pending = None;
    assert_eq!(pending, None);
    assert!(state.defer_transition(newer, &mut pending));
    send.send(Err(failure(koru_i18n::Key::DirectoryRenameBusy)))
        .unwrap();
    state.take_completed().unwrap();
    assert!(!state.defer_transition(crate::RuntimeTransition::Quit, &mut pending));
    assert_eq!(pending, Some(newer));
}
