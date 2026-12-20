// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::mainview::harness::on_document;
use koru_ai_core::bots::references::{ArtifactKind, ReferenceArtifact, ReferenceTarget};
use winit::keyboard::{Key as Input, NamedKey};

fn page() -> (MainView, koru_workspace::Workspace, DocumentId, NodeId) {
    let (mut v, w) = on_document();
    let document = DocumentId::new();
    let tab = v.tabs_mut().active_mut();
    tab.document = Some(document);
    tab.home = Some(WorkspaceId::new());
    let root = v.assignment_document_root(document).unwrap();
    (v, w, document, root)
}

#[test]
fn assignment_document_menu_stores_whole_document_and_writes_only_on_acceptance() {
    if !koru_features::bots() {
        return;
    }
    let (mut v, _w, document, root) = page();
    let rect = v.document_ai_button().unwrap().rect();
    assert!(v.open_document_menu(rect));
    let menu = v.menu.take().unwrap();
    assert!(v.item_is_enabled(&menu, MenuAction::AssignDocument));
    assert!(v.run_menu_action_for_test(menu.subject, MenuAction::AssignDocument));
    assert!(v.pending_assignment_pills.is_empty());
    let modal = v.assignments.modal.as_mut().unwrap();
    assert_eq!(modal.node, root);
    assert_eq!(modal.draft.entity.entity_kind, "document");
    assert_eq!(modal.draft.entity.document_id, document.as_uuid());
    assert_eq!(modal.draft.entity.node_id, None);
    assert_eq!(modal.draft.entity.excerpt_snapshot, "Notes");
    assert_eq!(modal.draft.context[0].document_id, document.as_uuid());
    let thread = Uuid::new_v4();
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(tx.send(Ok((modal.draft.clone(), Ok(Some(thread))))).is_ok());
    modal.job = Some(rx);
    assert!(v.maintain_assignments());
    let [pill] = v.pending_assignment_pills.as_slice() else {
        panic!()
    };
    assert_eq!(
        (pill.document, pill.node, pill.thread, pill.remove),
        (document, root, thread, None)
    );
}

#[test]
fn assignment_menu_has_ordered_actions_per_state_and_copy_scope() {
    use MenuAction::{Assignment as A, Divider};
    use Verb::*;
    let thread = Uuid::new_v4();
    let mut target = Target {
        thread,
        workspace: WorkspaceId::new(),
        document: DocumentId::new(),
        node: NodeId::new(),
        attr: Some(AttrId::new()),
        projected: false,
        remove: RemoveParagraph,
        artifact: None,
        active: None,
        opened_at_ms: 3,
    };
    let mut summary = ReferenceSummary {
        newest_reply: None,
        target: ReferenceTarget::Conversation {
            thread: ChatId::from_uuid(thread),
        },
        status: ReferenceStatus::Working,
        duration_ms: None,
        reply: None,
        artifact_count: 0,
        primary_artifact: None,
        title: "Research".into(),
        participants: vec![],
        origin: None,
        link_state: None,
        updated_at_ms: 1,
    };
    target.project(Some(&summary));
    assert_eq!(
        target.items(),
        [
            A(Open),
            A(Tab),
            A(FollowUp),
            A(Stop),
            Divider,
            MenuAction::ViewMetrics,
            A(Copy),
            A(RemoveParagraph)
        ]
    );
    assert!(A(Stop).destructive() && A(RemoveParagraph).destructive());
    summary.status = ReferenceStatus::Stopped;
    target.remove = RemoveTask;
    target.project(Some(&summary));
    assert_eq!(
        target.items(),
        [
            A(Open),
            A(Tab),
            A(FollowUp),
            Divider,
            MenuAction::ViewMetrics,
            A(Copy),
            A(RemoveTask)
        ]
    );
    summary.status = ReferenceStatus::Replied;
    summary.artifact_count = 1;
    summary.primary_artifact = Some(ReferenceArtifact {
        id: Uuid::new_v4(),
        kind: ArtifactKind::Document,
        title: "Proposal".into(),
        workspace_id: None,
        document_id: Some(Uuid::new_v4()),
        attachment_id: None,
    });
    target.project(Some(&summary));
    PRIMARY.with(|label| *label.borrow_mut() = "Proposal".into());
    assert_eq!(
        target.items(),
        [
            A(Open),
            A(Tab),
            A(Artifact),
            A(FollowUp),
            Divider,
            MenuAction::ViewMetrics,
            A(Copy),
            A(RemoveTask)
        ]
    );
    assert!(A(Artifact).label().contains("Proposal"));
    let (mut v, _, _, _) = page();
    if crate::bots::shown() {
        assert!(!v.assignment_action_enabled(target, MenuAction::ViewMetrics));
        target.workspace = v.current_workspace().unwrap();
        assert!(v.assignment_action_enabled(target, MenuAction::ViewMetrics));
        summary
            .participants
            .push(koru_ai_core::bots::references::ReferenceParticipant {
                bot_id: Uuid::new_v4(),
                name: "Former lead".into(),
                avatar: Some(7),
                active: false,
                deleted: true,
            });
        v.remember_assignment_summaries(&[summary]);
        assert!(v.run_assignment_menu(target, A(Tab)));
        assert!(
            v.assignment_slot.open(),
            "retained Room resolves in the history pane"
        );
        v.close_assignment_chat();
    }
    target.projected = true;
    // Wrong-surface or stale actions must not reach either writer.
    assert!(!v.run_assignment_menu(target, A(RemoveParagraph)));
    assert!(v.run_assignment_menu(target, A(RemoveTask)));
    let [write] = v.pending_assignment_pills.as_slice() else {
        panic!()
    };
    assert_eq!(
        (
            write.workspace,
            write.document,
            write.node,
            write.thread,
            write.remove
        ),
        (
            target.workspace,
            target.document,
            target.node,
            thread,
            target.attr
        )
    );
}

#[test]
fn assignment_menu_keyboard_and_pointer_remove_the_selected_reference() {
    if !crate::bots::shown() {
        return;
    }
    let (mut v, mut w, _document, root) = page();
    let thread = Uuid::new_v4();
    let attr =
        w.ws.insert_pill(
            root,
            0,
            &koru_core::attributes::bot_assignment(thread, "Scout"),
        )
        .unwrap();
    let leaf = v.active_editing_leaf().unwrap();
    leaf.body_mut().rebuild(&w.ws);
    leaf.reflow();
    leaf.view_mut().selected_pill = Some((0, attr));
    let rect = leaf.pill_viewport_rect(0, attr).unwrap();
    assert!(v.open_assignment_menu(None));
    assert!(v.menu_key(&Input::Named(NamedKey::Escape)));
    assert!(v.menu.is_none());
    assert!(v.open_assignment_menu(Some((rect.x + rect.w / 2., rect.y + rect.h / 2.))));
    let menu = v.menu.take().unwrap();
    assert_eq!(
        menu.items().last(),
        Some(&MenuAction::Assignment(Verb::RemoveDocument))
    );
    assert!(v.run_menu_action_for_test(menu.subject, MenuAction::Assignment(Verb::RemoveDocument)));
    assert!(v.maintain_assignment_actions(&mut w.ws));
    assert!(w.ws.read(root).unwrap().content.attrs().is_empty());
    assert_eq!(w.ws.read(root).unwrap().content.as_text().unwrap(), "Notes");
    assert!(v.pending_assignment_pills.is_empty());
}

#[test]
fn assignment_menu_on_a_task_page_note_uses_editor_coordinates_and_undo() {
    use crate::panes::explore::rail::RailTarget;
    use koru_core::{
        ids::{ListId, PageKey, page_document_id},
        schema::genesis_seed_id,
    };
    use koru_workspace::pages::{PagePhase, PageState};
    use koru_workspace_host::View;
    if !crate::bots::shown() {
        return;
    }
    let (mut v, _) = on_document();
    let list = ListId::new();
    let home = WorkspaceId::new();
    let page = PageKey::List(list);
    let document = page_document_id(home, page, 0);
    let mut doc = WorkspaceDoc::page_genesis(home, document).unwrap();
    doc.stamp_document_id(document).unwrap();
    let node = genesis_seed_id(document);
    let thread = Uuid::new_v4();
    let attr = doc
        .insert_pill(
            node,
            0,
            &koru_core::attributes::bot_assignment(thread, "Scout"),
        )
        .unwrap();
    doc.enable_undo();
    assert!(v.open_tasks_tab(RailTarget::List(list), false));
    v.tabs_mut().active_mut().home = Some(home);
    let TabView::Tasks(tasks) = v.active_view() else {
        panic!()
    };
    tasks.set_viewport(900., 600.);
    tasks.set_page_state(&PageState {
        page,
        document,
        generation: 0,
        phase: PagePhase::Empty,
        conflict: false,
        note_shown: true,
        attachments: vec![],
    });
    tasks.catch_up(&doc);
    tasks.layout_note_for_test();
    let (leaf, band, (ox, oy), _) = tasks.assignment_note().unwrap();
    let (x, y) = leaf.assignment_controls()[0].bot.centre();
    let point = (x + ox, y + oy);
    assert!(band.contains(point.0, point.1));
    assert!(v.open_assignment_menu(Some(point)));
    let menu = v.menu.take().unwrap();
    let MenuSubject::Assignment(target) = menu.subject else {
        panic!()
    };
    assert_eq!(
        (target.node, target.thread, target.attr, target.projected),
        (node, thread, Some(attr), false)
    );
    assert!(v.run_assignment_menu(target, MenuAction::Assignment(target.remove)));
    assert!(v.maintain_assignment_actions(&mut doc));
    assert!(doc.read(node).unwrap().content.attrs().is_empty());
    assert!(doc.undo().unwrap());
    assert_eq!(doc.read(node).unwrap().content.attrs()[0].id, attr);
}

#[test]
fn room_stop_uses_the_active_speaker_or_head_without_cancelling_an_unclaimed_person() {
    let thread = ChatId::new();
    let request = Uuid::new_v4();
    let mut room = RoomInfo {
        workspace_id: Uuid::new_v4(),
        lead_bot: None,
        last_active_bot: None,
        hop_limit: 4,
        hop_count: 4,
        paused_reason: Some("hop_limit".into()),
        pause_target: Some(Uuid::new_v4()),
        queue_target: None,
        participants: vec![],
    };
    let mut speaker = ActiveTurn {
        id: Uuid::new_v4(),
        bot: Uuid::new_v4(),
        state: "needs_you".into(),
        generation: 1,
        session: None,
        worker: None,
        reply_message: None,
        created_at_ms: 11,
        details: Default::default(),
    };
    let check = |room: &RoomInfo, turns: &[ActiveTurn], expected| {
        assert!(matches!(room_stop(request, thread, room, turns, 11, 9),
            Ok(Command::StopRoom{id,thread:chat,target}) if id==request && chat==thread && target==expected));
    };
    check(&room, &[], room.pause_target.unwrap());
    assert!(matches!(
        room_stop(request, thread, &room, &[], 11, 12),
        Err(Key::AssignUnavailable)
    ));
    room.paused_reason = None;
    room.pause_target = None;
    assert!(matches!(
        room_stop(request, thread, &room, &[], 11, 9),
        Err(Key::AssignStopWaiting)
    ));
    room.queue_target = Some(Uuid::new_v4());
    check(&room, &[], room.queue_target.unwrap());
    for state in ["running", "needs_you", "parked"] {
        speaker.state = state.into();
        check(&room, std::slice::from_ref(&speaker), speaker.id);
    }
    speaker.created_at_ms = 12;
    assert!(matches!(
        room_stop(request, thread, &room, &[speaker], 11, 9),
        Err(Key::AssignUnavailable)
    ));
}

#[test]
fn assignment_stop_accepts_only_a_claimed_generation_visible_at_the_gesture() {
    assert!(matches!(
        stop_target(&[], 1, 10),
        Err(Key::AssignStopWaiting)
    ));
    assert!(matches!(
        stop_target(&[], 0, 10),
        Err(Key::AssignUnavailable)
    ));
    let mut claimed = ActiveTurn {
        id: Uuid::new_v4(),
        bot: Uuid::new_v4(),
        state: "running".into(),
        generation: 4,
        worker: Some(Uuid::new_v4()),
        session: Some(Uuid::new_v4()),
        reply_message: None,
        created_at_ms: 10,
        details: Default::default(),
    };
    let turn = stop_target(&[claimed.clone()], 0, 10).unwrap();
    assert_eq!(
        (
            turn.id,
            turn.generation,
            Some(turn.worker),
            Some(turn.session)
        ),
        (claimed.id, 4, claimed.worker, claimed.session)
    );
    claimed.id = Uuid::new_v4();
    claimed.generation = 5;
    claimed.created_at_ms = 11;
    assert!(matches!(
        stop_target(&[claimed], 0, 10),
        Err(Key::AssignUnavailable)
    ));
}
