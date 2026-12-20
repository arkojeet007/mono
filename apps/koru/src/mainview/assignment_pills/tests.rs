// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_ai_core::bots::references::{
    ArtifactKind, ReferenceArtifact, ReferenceOrigin, ReferenceParticipant, ReferenceTarget,
};

#[test]
fn assignment_caption_distinguishes_origin_from_thread_link_and_resolves_artifact_title() {
    let node = koru_core::NodeId::new();
    let workspace = Uuid::new_v4();
    let mut summary = ReferenceSummary {
        newest_reply: None,
        target: ReferenceTarget::Conversation {
            thread: koru_ai_core::ChatId::new(),
        },
        participants: vec![ReferenceParticipant {
            bot_id: Uuid::new_v4(),
            name: "CFO".into(),
            avatar: Some(1),
            active: true,
            deleted: false,
        }],
        status: ReferenceStatus::Working,
        title: "Capital plan".into(),
        duration_ms: None,
        reply: None,
        artifact_count: 0,
        primary_artifact: None,
        origin: Some(ReferenceOrigin {
            workspace_id: workspace,
            entity_kind: "task".into(),
            document_id: Some(Uuid::new_v4()),
            node_id: Some(node.as_uuid()),
            title_snapshot: String::new(),
        }),
        updated_at_ms: 0,
        link_state: None,
    };
    for (status, key) in [
        (ReferenceStatus::Working, Key::AssignmentWorking),
        (ReferenceStatus::NeedsYou, Key::AssignmentNeedsYou),
        (ReferenceStatus::Replied, Key::AssignmentReplied),
        (ReferenceStatus::Failed, Key::AssignmentFailed),
        (ReferenceStatus::Stopped, Key::AssignmentStopped),
    ] {
        summary.status = status;
        let reading = caption_on(&summary, &HashMap::new(), None);
        assert!(reading.on(node).contains(t(crate::format::lang(), key)));
        assert!(!reading.on(node).contains("Capital plan"));
        assert!(
            reading
                .on(koru_core::NodeId::new())
                .contains("Capital plan")
        );
    }
    let doc = Uuid::new_v4();
    let origin = summary.origin.as_mut().unwrap();
    origin.node_id = None;
    origin.entity_kind = "document".into();
    origin.document_id = Some(doc);
    summary.status = ReferenceStatus::NeedsYou;
    let here = caption_on(&summary, &HashMap::new(), Some((doc, node)));
    assert!(!here.on(node).contains("Capital plan"));
    assert!(
        here.on(node)
            .contains(t(crate::format::lang(), Key::AssignmentNeedsYou))
    );
    let copy = caption_on(&summary, &HashMap::new(), Some((Uuid::new_v4(), node)));
    assert!(copy.on(node).contains("Capital plan"));
    summary.status = ReferenceStatus::Replied;
    summary.artifact_count = 3;
    summary.primary_artifact = Some(ReferenceArtifact {
        id: Uuid::new_v4(),
        kind: ArtifactKind::Document,
        title: String::new(),
        workspace_id: Some(workspace),
        document_id: Some(doc),
        attachment_id: None,
    });
    let fallback = caption_on(&summary, &HashMap::new(), None);
    assert!(
        fallback
            .label
            .contains(t(crate::format::lang(), Key::AssignmentUntitledDocument))
    );
    let live = caption_on(
        &summary,
        &HashMap::from([(doc.to_string(), "Investors".into())]),
        None,
    );
    assert_eq!(live.label, "CFO | Investors +2");
    for (avatar, name) in [(2, "Engineer"), (3, "Designer"), (4, "Writer")] {
        summary.participants.push(ReferenceParticipant {
            bot_id: Uuid::new_v4(),
            name: name.into(),
            avatar: Some(avatar),
            active: true,
            deleted: false,
        });
    }
    let room = caption_on(&summary, &HashMap::new(), None);
    assert!(
        room.label
            .starts_with(&super::super::assignment::room_bot_count(
                4,
                crate::format::lang()
            ))
    );
    assert!(room.label.ends_with(" +2"));
    assert_eq!(
        room.avatar,
        [(1, 'C'), (2, 'E'), (3, 'D')].into_iter().collect()
    );
    summary.participants[0].deleted = true;
    summary.participants[0].active = false;
    let room = caption_on(&summary, &HashMap::new(), None);
    assert_eq!(
        room.avatar,
        [(2, 'E'), (3, 'D'), (4, 'W')].into_iter().collect()
    );
    assert!(
        room.label
            .starts_with(&super::super::assignment::room_bot_count(
                3,
                crate::format::lang()
            ))
    );
    for bot in &mut summary.participants {
        bot.deleted = true;
        bot.active = false;
    }
    let retained = caption_on(&summary, &HashMap::new(), None);
    assert!(
        retained
            .label
            .starts_with(t(crate::format::lang(), Key::RoomPaneHistory))
    );
}
