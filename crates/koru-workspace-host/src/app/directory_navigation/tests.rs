// SPDX-License-Identifier: MPL-2.0

use super::*;

fn pending() -> Pending {
    Pending {
        source: WindowId::from(7),
        origin: uuid::Uuid::nil(),
        intent: 9,
        path: std::path::PathBuf::from("folder/file.txt"),
        profile: koru_core::ProfileId::from_uuid(uuid::Uuid::from_u128(1)),
        workspace: WorkspaceId::from_uuid(uuid::Uuid::from_u128(2)),
        attempt: None,
    }
}

#[test]
fn cross_profile_completion_preserves_path_until_exact_workspace_ready() {
    let mut pending = pending();
    let original = pending.path.clone();
    let attempt = WaitAttempt {
        window: pending.source,
        profile: pending.profile,
        sequence: 1,
    };
    pending.attempt = Some(attempt);
    assert_eq!(pending.outcome(None, None, Some(attempt)), Outcome::Waiting);
    assert_eq!(
        pending.outcome(Some(pending.profile), Some(pending.workspace), None),
        Outcome::Ready
    );
    assert_eq!(pending.path, original);
}

#[test]
fn fallback_or_failed_navigation_is_terminal() {
    let pending = pending();
    assert_eq!(
        pending.outcome(Some(pending.profile), None, None),
        Outcome::Failed
    );
    assert_eq!(
        pending.outcome(None, Some(pending.workspace), None),
        Outcome::Failed
    );
}

#[test]
fn another_profile_intent_cannot_complete_the_directory_launch() {
    let pending = pending();
    let other = WaitAttempt {
        window: pending.source,
        profile: pending.profile,
        sequence: 10,
    };
    assert_eq!(
        pending.outcome(Some(pending.profile), Some(pending.workspace), Some(other)),
        Outcome::Failed
    );
}

#[test]
fn dirty_close_preflight_waits_only_for_the_matching_directory_target() {
    let pending = pending();
    assert!(pending.matches_transition(
        crate::RuntimeTransition::Workspace(pending.workspace),
        Some(pending.profile)
    ));
    assert!(
        !pending.matches_transition(crate::RuntimeTransition::Workspace(pending.workspace), None)
    );
    assert!(pending.matches_transition(
        crate::RuntimeTransition::Profile {
            profile: pending.profile,
            workspace: Some(pending.workspace),
            persist_outgoing: true
        },
        None
    ));
    assert!(!pending.matches_transition(
        crate::RuntimeTransition::Profile {
            profile: pending.profile,
            workspace: None,
            persist_outgoing: true
        },
        None
    ));
    assert!(!pending.matches_transition(crate::RuntimeTransition::Quit, Some(pending.profile)));
    assert!(!pending.matches_transition(
        crate::RuntimeTransition::Workspace(WorkspaceId::new()),
        Some(pending.profile)
    ));
}

#[test]
fn deferred_directory_navigation_keeps_exact_path_and_finishes_after_consent() {
    let pending = pending();
    let transition = crate::RuntimeTransition::Workspace(pending.workspace);
    let original = pending.path.clone();
    // The host retains matching preflights instead of interpreting the still-
    // open outgoing workspace as a failed navigation.
    assert!(pending.matches_transition(transition, Some(pending.profile)));
    assert_eq!(pending.path, original);
    assert_eq!(
        pending.outcome(Some(pending.profile), Some(pending.workspace), None),
        Outcome::Ready
    );
}

#[test]
fn cross_profile_open_then_dirty_consent_preserves_the_original_attempt_and_file() {
    let mut pending = pending();
    let original = pending.path.clone();
    let attempt = WaitAttempt {
        window: pending.source,
        profile: pending.profile,
        sequence: 42,
    };
    // begin_profile_switch starts the asynchronous open before adoption asks
    // dirty panes for consent. The launch captures this actual attempt.
    pending.attempt = Some(attempt);
    assert_eq!(pending.outcome(None, None, Some(attempt)), Outcome::Waiting);
    let transition = crate::RuntimeTransition::Profile {
        profile: pending.profile,
        workspace: Some(pending.workspace),
        persist_outgoing: true,
    };
    // The opening is consumed at adoption, but the exact pending transition
    // keeps the launch waiting while its old workspace is still on screen.
    assert!(pending.matches_transition(transition, None));
    assert_eq!(pending.attempt, Some(attempt));
    // Resume uses synchronous switch_profile_inner; it creates no new attempt.
    assert_eq!(
        pending.outcome(Some(pending.profile), Some(pending.workspace), None),
        Outcome::Ready
    );
    assert_eq!(pending.path, original);
    let unrelated = WaitAttempt {
        sequence: 43,
        ..attempt
    };
    assert_eq!(
        pending.outcome(
            Some(pending.profile),
            Some(pending.workspace),
            Some(unrelated)
        ),
        Outcome::Failed
    );
}
