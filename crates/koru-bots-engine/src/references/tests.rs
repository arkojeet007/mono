// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::ChatId;

#[test]
fn max_escaped_summary_and_framed_batch_fit() {
    let cap = |bytes: usize| {
        let mut s = bounded("\"\u{1f}📎".repeat(bytes), bytes);
        let size = serde_json::to_vec(&s).unwrap().len() - 2;
        assert!(size <= bytes);
        s.push_str(&"x".repeat(bytes - size));
        assert_eq!(serde_json::to_vec(&s).unwrap().len(), bytes + 2);
        s
    };
    let id = Uuid::new_v4();
    let item = ReferenceSummary {
        newest_reply: Some(koru_ai_core::bots::threads::ReplyPosition {
            id,
            position: u64::MAX,
        }),
        target: ReferenceTarget::RoutineOccurrence {
            thread: ChatId::from_uuid(id),
            occurrence: id,
        },
        status: ReferenceStatus::NeedsYou,
        duration_ms: Some(u64::MAX),
        updated_at_ms: i64::MIN,
        artifact_count: u64::MAX,
        reply: Some(id),
        participants: vec![
            ReferenceParticipant {
                bot_id: id,
                name: cap(48),
                avatar: None,
                active: false,
                deleted: true,
            };
            8
        ],
        origin: Some(ReferenceOrigin {
            entity_kind: cap(24),
            workspace_id: id,
            document_id: Some(id),
            node_id: Some(id),
            title_snapshot: cap(120),
        }),
        primary_artifact: Some(ReferenceArtifact {
            id,
            kind: ArtifactKind::Document,
            title: cap(120),
            workspace_id: Some(id),
            document_id: Some(id),
            attachment_id: None,
        }),
        title: cap(160),
        link_state: Some(LinkState::Unlinked),
    };
    assert!(serde_json::to_vec(&item).unwrap().len() <= MAX_REFERENCE_BYTES);
    let batch = serde_json::json!({
        "kind":"reference_summaries",
        "stamp":{"engine_boot":id,"assign_summary_rev":u64::MAX},
        "items":vec![item;MAX_REFERENCE_TARGETS]
    });
    let size = serde_json::to_vec(&batch).unwrap().len();
    assert!(size <= 165 * 1024);
    assert!(size < crate::limits::MAX_PAGE_BYTES / 3);
}
