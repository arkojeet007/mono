// SPDX-License-Identifier: MPL-2.0

use super::*;

fn navigation(value: u128) -> Navigation {
    Navigation {
        source: WindowId::from(3),
        target: crate::NavigationTarget::Document {
            document: koru_core::DocumentId::from_uuid(uuid::Uuid::from_u128(value)),
            node: Some(NodeId::from_uuid(uuid::Uuid::from_u128(19))),
        },
        match_text: Some("the selected match".into()),
        disposition: SearchTargetDisposition::SourceWindow,
        retry_moved_document: false,
    }
}

#[test]
fn consent_keeps_the_document_node_match_and_origin_gesture() {
    let mut pending = PendingNavigation::default();
    let original = navigation(7);
    let intent = pending.retain_intent(None, original.clone());
    assert_eq!(pending.take(intent), Some(original));
    assert_eq!(pending.take(intent), None);
}

#[test]
fn stale_resume_or_cancel_cannot_consume_a_newer_navigation() {
    let mut pending = PendingNavigation::default();
    let old = pending.retain_intent(None, navigation(7));
    let latest = pending.retain_intent(None, navigation(8));
    assert_ne!(old, latest);
    assert_eq!(pending.take(old), None);
    assert_eq!(pending.take(latest), Some(navigation(8)));
}

#[test]
fn second_window_consent_preserves_the_same_intent() {
    let mut pending = PendingNavigation::default();
    let intent = pending.retain_intent(None, navigation(7));
    let gesture = pending.take(intent).unwrap();
    assert_eq!(pending.retain_intent(Some(intent), gesture), intent);
    assert_eq!(pending.take(intent), Some(navigation(7)));
}

#[test]
fn cancelled_retirement_does_not_reprompt_on_every_maintenance_pass() {
    let profile = koru_core::ProfileId::from_uuid(uuid::Uuid::from_u128(1));
    let workspace = WorkspaceId::from_uuid(uuid::Uuid::from_u128(2));
    let mut consent = RetirementConsent::default();
    assert!(consent.allows_prompt(profile, workspace));
    consent.cancel(profile, workspace);
    for _ in 0..10 {
        assert!(!consent.allows_prompt(profile, workspace));
    }
    let other = WorkspaceId::from_uuid(uuid::Uuid::from_u128(3));
    assert!(consent.allows_prompt(profile, other));
    assert!(consent.allows_prompt(profile, workspace));
}
