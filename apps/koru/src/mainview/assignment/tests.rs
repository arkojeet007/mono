// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_ai_core::{ChatId, bots::BotId};
use koru_api_client::bot_threads::Command;

#[test]
fn assign_and_add_to_room_include_only_eligible_profile_choices_on_opt_in() {
    use crate::bots::tests::bot;
    use koru_ai_core::{
        WorkspaceId,
        bots::{BotLifecycle, BotScope, BotSummary},
    };
    let here = WorkspaceId::new();
    let other = WorkspaceId::new();
    let local = bot(BotId::mint(), here, "Local", false);
    let mut global = bot(BotId::mint(), other, "Global", false);
    global.summary = Some(BotSummary {
        scope: BotScope::Profile,
        ..Default::default()
    });
    let mut archived = global.clone();
    archived.lifecycle = BotLifecycle::Archived;
    let mut paused = global.clone();
    paused.paused = true;
    let rows = vec![
        local.clone(),
        global.clone(),
        archived,
        paused,
        bot(BotId::mint(), other, "Elsewhere", false),
    ];
    let ids = |include| {
        work::choices(rows.clone(), here.as_uuid(), include)
            .into_iter()
            .map(|b| b.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(false), [local.id]);
    assert_eq!(ids(true), [local.id, global.id]);
}

fn draft() -> Draft {
    let workspace_id = Uuid::new_v4();
    let document_id = Uuid::new_v4();
    Draft {
        id: Uuid::new_v4(),
        preparation: Uuid::new_v4(),
        thread: None,
        files: Vec::new(),
        mentions: vec![],
        bots: vec![Bot {
            id: BotId::mint(),
            name: "Research".into(),
            avatar: 1,
        }],
        entity: EntityOrigin {
            workspace_id,
            document_id,
            node_id: Some(Uuid::new_v4()),
            entity_kind: "paragraph".into(),
            title_snapshot: "Seed investors".into(),
            excerpt_snapshot: "Research this".into(),
        },
        context: vec![SuppliedContextRef {
            workspace_id,
            document_id,
            title: "Seed investors".into(),
        }],
    }
}

#[test]
fn room_reserves_the_same_ordered_members_and_requires_cancel_before_reselection() {
    use koru_api_client::bot_threads::Response;
    let mut room = draft();
    room.bots.extend(draft().bots);
    room.bots.extend(draft().bots);
    let members: Vec<_> = room.bots.iter().map(|b| b.id).collect();
    let request = room.id;
    let preparation = room.preparation;
    let thread = ChatId::new();
    let id = koru_ai_core::ChatAttachmentId::new();
    room.files.push(work::File {
        id,
        name: "brief".into(),
        pending: Some("brief".into()),
    });
    let failed = room.stage_with(
        |command| {
            assert!(matches!(command, Command::PrepareAssignment{id,assignees,..} if id == preparation && assignees==members));
            Ok(thread)
        },
        |_,_,_|Err(Key::AssignOffline)
    );
    assert_eq!(failed, Err(Key::AssignOffline));
    let replacement = room.bots[1..].to_vec();
    assert_eq!(
        room.switch_with(replacement.clone(), |_| panic!("pending upload")),
        Err(Key::AssignRoomFiles)
    );
    room.stage_with(
        |_| panic!("retry must reuse the reservation"),
        |held, file, _| {
            assert_eq!((held, file.id), (thread, id));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(
        room.switch_with(replacement.clone(), |_| panic!("staged upload")),
        Err(Key::AssignRoomFiles)
    );
    room.address(2);
    room.address(0);
    let Command::Assign {
        id: sent,
        thread: held,
        assignees,
        mentions,
        attachments,
        ..
    } = room.submit("Ask @somebody".into()).unwrap()
    else {
        panic!()
    };
    assert_eq!((sent, held), (request, Some(thread)));
    assert_eq!(assignees, members);
    assert_eq!(mentions, [members[2], members[0]]);
    assert_eq!(attachments, [id.as_uuid()]);
    room.files.clear();
    assert_eq!(
        room.switch_with(replacement.clone(), |_| Err(Key::AssignDenied)),
        Err(Key::AssignDenied)
    );
    assert_eq!(
        room.switch_with(replacement.clone(), |_| Ok(
            Response::CancelledPreparedAssignment {
                thread: ChatId::new()
            }
        )),
        Err(Key::AssignUnavailable)
    );
    assert_eq!((room.id, room.thread), (request, Some(thread)));
    room.switch_with(replacement, |command|{
        assert!(matches!(command,Command::CancelPreparedAssignment{thread:cancelled} if cancelled==thread));
        Ok(Response::CancelledPreparedAssignment{thread})
    }).unwrap();
    assert_eq!(
        room.id, request,
        "an unknown Assign receipt must remain deduplicated"
    );
    assert_ne!(room.preparation, preparation);
    assert_eq!(room.thread, None);
    assert_eq!(room.bots[0].id, members[1]);
    assert_eq!(room.mentions, [members[2]]);
    let mut duplicates = room.bots.clone();
    duplicates.push(duplicates[0].clone());
    assert_eq!(
        room.switch_with(duplicates, |_| panic!()),
        Err(Key::AssignUnavailable)
    );
}

#[test]
fn page_mentions_draw_the_matching_bots_faces_and_keep_the_link_targets_face() {
    use koru_draw::{inspect, scene};
    use koru_editor::components::{
        draw::draw_standalone_entity_picker, entity_picker::EntityPicker,
    };
    use koru_editor::trigger::{Anchor, Trigger, TriggerKind};
    use vello::kurbo::Affine;

    koru_features::testing::with(koru_features::Features::ALL_ON, || {
        let (mut view, _workspace) = super::super::harness::container();
        view.assignments.scope = view.assignment_home();
        view.assignments.bots = [("Design", 3), ("Growth", 9), ("Grok", 4)]
            .into_iter()
            .map(|(name, avatar)| Bot {
                id: BotId::mint(),
                name: name.into(),
                avatar,
            })
            .collect();
        let trigger = Trigger {
            kind: TriggerKind::At,
            node: NodeId::new(),
            start: 0,
            anchor: Anchor::TriggerText,
            stable: None,
        };
        let mut picker = EntityPicker::new(trigger.clone());
        picker.set_extras(view.assignment_picker_section().unwrap());
        let mut faces = |query: &str| {
            picker.refilter(trigger.clone(), query);
            let root = Affine::IDENTITY;
            let frame = inspect::Frame::begin(1, root, scene::rect(0., 0., 600., 600.));
            draw_standalone_entity_picker(
                &mut vello::Scene::new(),
                root,
                &mut view.engine,
                &mut picker,
                (12., 20.),
                None,
            );
            frame
                .finish()
                .records
                .into_iter()
                .filter(|record| record.name == "face")
                .map(|record| {
                    record
                        .properties
                        .into_iter()
                        .find(|p| p.name == "face")
                        .unwrap()
                        .value
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(faces("gro"), ["9", "4"]);
        assert_eq!(faces("grok"), ["4"]);
        assert_eq!(faces("grok#"), ["4"]);
    });
}

#[test]
fn assignment_picker_follows_wheel_and_trackpad_direction() {
    use koru_workspace_host::View;
    use winit::event::MouseScrollDelta::{LineDelta, PixelDelta};

    let (mut view, _workspace) = super::super::harness::container();
    view.viewport = (840., 640.);
    assert!(view.begin_assignment(DocumentId::new(), NodeId::new(), "Plan".into(), None, false));
    view.assignments.listing = None;
    view.assignments.bots = (0..15)
        .map(|i| Bot {
            id: BotId::mint(),
            name: format!("Bot{i}"),
            avatar: i,
        })
        .collect();
    view.draw_assignment(&mut vello::Scene::new(), vello::kurbo::Affine::IDENTITY);
    view.pointer = view
        .assignments
        .modal
        .as_ref()
        .unwrap()
        .bounds
        .unwrap()
        .centre();
    for (delta, expected) in [
        (LineDelta(0., -1.), 1),
        (LineDelta(1., 0.), 1),
        (LineDelta(0., 1.), 0),
        (PixelDelta((0., -12.).into()), 1),
        (PixelDelta((0., 12.).into()), 0),
        (LineDelta(0., 1.), 0),
    ] {
        View::scroll_by(&mut view, delta);
        view.draw_assignment(&mut vello::Scene::new(), vello::kurbo::Affine::IDENTITY);
        assert_eq!(
            view.assignments.modal.as_ref().unwrap().offset,
            expected,
            "{delta:?}"
        );
    }
}

#[test]
fn room_chips_route_only_explicit_choices_in_order_and_reflow_for_rtl() {
    use crate::mainview::accessibility::Shell;
    use accesskit::Action as Request;
    use koru_workspace_host::accessibility::{ViewSlot, WindowSlot};
    use winit::keyboard::{Key as Input, ModifiersState, NamedKey};
    let (mut view, mut workspace) = super::super::harness::container();
    view.viewport = (840., 640.);
    let cx = Shell {
        window: WindowSlot::from_raw(9),
        view: ViewSlot::from_raw(3),
        viewport: view.viewport,
        lang: koru_i18n::Lang::En,
    };
    view.seat_accessibility(cx.window);
    assert!(view.begin_assignment(DocumentId::new(), NodeId::new(), "Plan".into(), None, false));
    view.assignments.listing = None;
    view.assignments.bots = (0..9)
        .map(|i| Bot {
            id: BotId::mint(),
            name: format!("Bot{i}"),
            avatar: i,
        })
        .collect();
    let ids: Vec<_> = view.assignments.bots.iter().map(|b| b.id).collect();
    view.assignment_action(Action::Choose(0));
    view.assignment_action(Action::Go(Page::Bots));
    assert_eq!(
        view.assignments.modal.as_ref().unwrap().focus,
        Action::Choose(1)
    );
    view.assignment_key(
        &Input::Named(NamedKey::Enter),
        None,
        ModifiersState::empty(),
    );
    let m = view.assignments.modal.as_ref().unwrap();
    let Command::Assign {
        assignees,
        mentions,
        ..
    } = m.draft.submit("@Bot1 @Bot8".into()).unwrap()
    else {
        panic!()
    };
    assert_eq!(assignees, ids[..2]);
    assert!(mentions.is_empty());
    let dialog = view.assignment_semantics(&cx).unwrap();
    assert_eq!(dialog.bounds.unwrap().w, 580.);
    let mut chips = dialog.children.iter().filter(|n| n.selected == Some(false));
    let lead = chips.next().unwrap();
    let other = chips.next().unwrap();
    assert!(
        lead.label
            .as_ref()
            .unwrap()
            .contains(t(cx.lang, Key::RoomPaneLead))
    );
    assert!(lead.bounds.unwrap().x < other.bounds.unwrap().x);
    assert_eq!(lead.bounds.unwrap().y, other.bounds.unwrap().y);
    assert!(view.accessibility_action(&mut workspace.ws, other.occurrence, Request::Click, None));
    assert!(view.accessibility_action(&mut workspace.ws, lead.occurrence, Request::Click, None));
    let m = view.assignments.modal.as_ref().unwrap();
    assert_eq!(m.draft.mentions, [ids[1], ids[0]]);
    view.assignment_key(
        &Input::Named(NamedKey::Space),
        None,
        ModifiersState::empty(),
    );
    assert_eq!(
        view.assignments.modal.as_ref().unwrap().draft.mentions,
        [ids[1]]
    );
    let rtl = view
        .assignment_semantics(&Shell {
            lang: koru_i18n::Lang::Ar,
            ..cx
        })
        .unwrap();
    let mut chips = rtl.children.iter().filter(|n| n.selected.is_some());
    assert!(chips.next().unwrap().bounds.unwrap().x > chips.next().unwrap().bounds.unwrap().x);
    view.draw_assignment(&mut vello::Scene::new(), vello::kurbo::Affine::IDENTITY);
    let m = view.assignments.modal.as_ref().unwrap();
    let (x, y) = m
        .hits
        .iter()
        .find(|(a, _)| *a == Action::Go(Page::Bots))
        .unwrap()
        .1
        .centre();
    view.assignment_click(x, y);
    assert_eq!(view.assignments.modal.as_ref().unwrap().page, Page::Bots);
    for i in 2..9 {
        view.assignment_action(Action::Choose(i));
        if i < 7 {
            view.assignment_action(Action::Go(Page::Bots));
        }
    }
    let m = view.assignments.modal.as_ref().unwrap();
    assert_eq!(m.draft.bots.len(), work::MAX_BOTS);
    let Command::Assign {
        assignees,
        mentions,
        ..
    } = m.draft.submit("@Bot8".into()).unwrap()
    else {
        panic!()
    };
    assert_eq!(assignees, ids[..8]);
    assert_eq!(mentions, [ids[1]]);
    for lang in koru_i18n::Lang::ALL {
        let node = view
            .assignment_semantics(&Shell {
                lang,
                viewport: (278., 280.),
                ..cx
            })
            .unwrap();
        assert!(
            node.children
                .iter()
                .any(|c| c.label.as_deref() == Some(t(lang, Key::AssignRoomStart)))
        );
        for rect in node.children.iter().filter_map(|n| n.bounds) {
            assert!(
                rect.x >= 0. && rect.x + rect.w <= 278. && rect.y >= 0. && rect.y + rect.h <= 280.
            );
        }
    }
    view.assignment_action(Action::RemoveBot(0));
    let m = view.assignments.modal.as_ref().unwrap();
    assert_eq!(m.draft.bots[0].id, ids[1]);
    assert!(!view.accessibility_action(&mut workspace.ws, lead.occurrence, Request::Click, None));
    view.assignment_action(Action::RemoveBot(0));
    assert!(
        view.assignments
            .modal
            .as_ref()
            .unwrap()
            .draft
            .mentions
            .is_empty()
    );
}

#[test]
fn assignment_chips_are_removable_and_blank_instructions_keep_the_origin() {
    let mut draft = draft();
    let parent = draft.context[0].clone();
    draft.toggle(parent.clone());
    assert!(draft.context.is_empty());
    draft.toggle(parent.clone());
    draft.toggle(SuppliedContextRef {
        document_id: Uuid::new_v4(),
        ..parent.clone()
    });
    let Command::Assign {
        thread,
        instructions,
        entity,
        supplied_context,
        ..
    } = draft.submit(String::new()).unwrap()
    else {
        panic!()
    };
    assert!(thread.is_none() && instructions.is_empty());
    assert!(entity == draft.entity);
    assert_eq!(supplied_context.len(), 2);
    assert!(supplied_context[0] == parent);
    assert!(draft.cancel().is_none());
}

#[test]
fn assignment_forbidden_and_offline_keep_staged_ids_for_retry_or_cancel() {
    let mut draft = draft();
    let thread = ChatId::new();
    let request = draft.preparation;
    let mut uploads = Vec::new();
    for name in ["brief.png", "budget.pdf"] {
        draft.files.push(work::File {
            id: koru_ai_core::ChatAttachmentId::new(),
            name: name.into(),
            pending: Some(name.into()),
        });
    }
    let result = draft.stage_with(
        |command| {
            assert!(matches!(command,Command::PrepareAssignment{id,..} if id==request));
            Ok(thread)
        },
        |chat, file, _| {
            assert_eq!(chat, thread);
            uploads.push(file.id);
            if uploads.len() == 2 {
                Err(Key::AssignOffline)
            } else {
                Ok(())
            }
        },
    );
    assert_eq!(result, Err(Key::AssignOffline));
    assert!(draft.submit(String::new()).is_err());
    draft
        .stage_with(
            |_| panic!("duplicate prepare"),
            |chat, file, _| {
                assert_eq!(chat, thread);
                assert_eq!(file.id, uploads[1]);
                Ok(())
            },
        )
        .unwrap();
    for (code, key) in [
        ("forbidden", Key::AssignDenied),
        ("unauthenticated", Key::AssignDenied),
        ("wrong_owner", Key::AssignDenied),
        ("gateway_unavailable", Key::AssignOffline),
        ("busy", Key::AssignUnavailable),
    ] {
        assert_eq!(work::failure(code), key);
        let Command::Assign {
            id,
            thread: held,
            attachments,
            ..
        } = draft.submit(String::new()).unwrap()
        else {
            panic!()
        };
        assert_eq!(held, Some(thread));
        assert_eq!(id, draft.id);
        assert_eq!(
            attachments,
            uploads.iter().map(|id| id.as_uuid()).collect::<Vec<_>>()
        );
    }
    assert!(
        matches!(draft.cancel(),Some(Command::CancelPreparedAssignment{thread:held}) if held==thread)
    );
}

#[test]
fn assignment_uses_the_pinned_tab_home_and_the_task_rows_own_home() {
    use crate::panes::explore::rail::{Bucket, RailTarget};
    let (mut view, _) = super::super::harness::on_document();
    let index = view.tabs().active();
    let other = WorkspaceId::new();
    let document = DocumentId::new();
    let tab = view.tabs_mut().get_mut(index).unwrap();
    tab.document = Some(document);
    tab.home = Some(other);
    assert_ne!(view.current_workspace(), Some(other));
    assert_eq!(view.assignment_home(), Some(other));
    assert!(view.begin_assignment(document, NodeId::new(), "Research".into(), None, false));
    let modal = view.assignments.modal.take().unwrap();
    assert_eq!(modal.workspace, other);
    assert_eq!(modal.draft.entity.workspace_id, other.as_uuid());
    assert_eq!(modal.draft.context[0].workspace_id, other.as_uuid());
    assert!(modal.pages.is_empty());

    assert!(view.open_tasks_tab(RailTarget::Bucket(Bucket::Today), false));
    let today = chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    let node = NodeId::new();
    let row = crate::tasks_view::TaskEntry::of(
        &koru_store_wire::tasks::TaskRow {
            workspace: koru_store_core::ids::WorkspaceId::new(),
            document: koru_store_core::ids::DocumentId::new(),
            node: node.to_storage(),
            task: "task".into(),
            node_kind: "paragraph".into(),
            lifecycle: "open".into(),
            document_trashed: false,
            in_trash: false,
            breadcrumb: String::new(),
            title: "Research".into(),
            attributes: Vec::new(),
            bucket: None,
        },
        today,
        0,
    )
    .unwrap();
    let (document, home) = (row.document, row.workspace);
    let super::super::TabView::Tasks(page) = view.active_view() else {
        panic!()
    };
    page.seed_for_test(vec![row], today);
    assert_ne!(view.current_workspace(), Some(home));
    assert!(view.begin_assignment(document, node, "Research".into(), None, true));
    let modal = view.assignments.modal.take().unwrap();
    assert_eq!(modal.workspace, home);
    assert_eq!(modal.draft.entity.workspace_id, home.as_uuid());
    assert_eq!(modal.draft.context[0].workspace_id, home.as_uuid());
    assert!(modal.pages.is_empty());
}

#[test]
fn task_picker_is_bounded_and_multiline_composer_groups_context_and_actions() {
    use winit::keyboard::{Key as Input, ModifiersState, NamedKey};
    let (mut view, _) = super::super::harness::container();
    view.viewport = (980., 720.);
    assert!(view.begin_assignment(
        DocumentId::new(),
        NodeId::new(),
        "Find investors".into(),
        None,
        true
    ));
    view.assignments.listing = None;
    view.assignments.bots = (0..24)
        .map(|n| Bot {
            id: koru_ai_core::bots::BotId::mint(),
            name: format!("Research {n}"),
            avatar: n,
        })
        .collect();
    let draw = |v: &mut MainView| {
        v.draw_assignment(&mut vello::Scene::new(), vello::kurbo::Affine::IDENTITY)
    };
    draw(&mut view);
    let m = view.assignments.modal.as_ref().unwrap();
    assert_eq!(m.bounds.unwrap().w, 276.);
    assert!(m.bounds.unwrap().h < 500.);
    assert!(m.hits.iter().all(|(_, rect)| rect.h == theme::ROW_H));
    assert_eq!(m.hits[1].1.y - m.hits[0].1.y, theme::ROW_H);
    assert!(m.hits.len() < 24);
    for _ in 0..23 {
        view.assignment_key(
            &Input::Named(NamedKey::ArrowDown),
            None,
            ModifiersState::empty(),
        );
    }
    draw(&mut view);
    assert!(
        view.assignments
            .modal
            .as_ref()
            .unwrap()
            .hits
            .iter()
            .any(|(a, _)| *a == Action::Choose(23))
    );
    view.assignment_action(Action::Choose(23));
    view.assignment_key(
        &Input::Named(NamedKey::Enter),
        None,
        ModifiersState::empty(),
    );
    draw(&mut view);
    let m = view.assignments.modal.as_ref().unwrap();
    let rect = |a| m.hits.iter().find(|(action, _)| *action == a).unwrap().1;
    assert!(m.input.raw_text().contains('\n'));
    assert!(rect(Action::Input).h > 80.);
    assert_eq!(rect(Action::Remove(0)).y, rect(Action::Go(Page::Context)).y);
    assert_eq!(rect(Action::Cancel).y, rect(Action::Submit).y);
    assert!(rect(Action::Submit).w < m.bounds.unwrap().w / 2.);
}

#[test]
fn assignment_box_keeps_instructions_on_refusal_and_escape_does_not_write() {
    use winit::keyboard::{Key as Input, ModifiersState, NamedKey};
    let (mut view, _) = super::super::harness::container();
    assert!(view.begin_assignment(
        DocumentId::new(),
        NodeId::new(),
        "Research this".into(),
        None,
        true
    ));
    view.assignments.bots = draft().bots;
    view.assignment_action(Action::Choose(0));
    assert!(view.delegation_open());
    let id = view.assignments.modal.as_ref().unwrap().draft.id;
    view.assignment_key(
        &Input::Character("Check".into()),
        Some("Check"),
        ModifiersState::empty(),
    );
    view.draw_assignment(&mut vello::Scene::new(), vello::kurbo::Affine::IDENTITY);
    assert!(view.assignments.modal.as_ref().unwrap().bounds.is_some());
    assert!(view.pending_assignment_pills.is_empty());
    view.assignment_key(
        &Input::Named(NamedKey::Enter),
        None,
        ModifiersState::CONTROL,
    );
    assert!(view.assignments.modal.as_ref().unwrap().job.is_some());
    if koru_features::bots() {
        view.maintain_assignments();
        let m = view.assignments.modal.as_ref().unwrap();
        assert_eq!(m.input.value(), "Check");
        assert_eq!(m.draft.entity.entity_kind, "task");
        assert_eq!(m.error, Some(Key::AssignOffline));
        assert_eq!(m.draft.id, id);
        view.assignment_key(
            &Input::Named(NamedKey::Escape),
            None,
            ModifiersState::empty(),
        );
        assert!(!view.delegation_open());
    }
    assert!(view.pending_assignment_pills.is_empty());
}

#[test]
fn assignment_modal_publishes_controls_focus_and_errors_and_rejects_stale_actions() {
    use crate::mainview::accessibility::Shell;
    use accesskit::{Action as Request, ActionData, Role};
    use koru_workspace_host::accessibility::{ViewSlot, WindowSlot};
    let (mut view, mut workspace) = super::super::harness::container();
    view.viewport = (280., 460.);
    view.pointer = (260., 400.);
    let cx = Shell {
        window: WindowSlot::from_raw(9),
        view: ViewSlot::from_raw(3),
        viewport: view.viewport,
        lang: koru_i18n::Lang::En,
    };
    view.seat_accessibility(cx.window);
    let open = |view: &mut MainView| {
        assert!(view.begin_assignment(
            DocumentId::new(),
            NodeId::new(),
            "Research this".into(),
            None,
            false
        ));
        view.assignments.bots = draft().bots;
        view.assignments.listing = None;
    };
    open(&mut view);
    let menu = view.assignment_semantics(&cx).unwrap();
    let choice = menu
        .children
        .iter()
        .find(|n| n.label.as_deref() == Some("Research"))
        .unwrap()
        .occurrence;
    assert!(view.accessibility_action(&mut workspace.ws, choice, Request::Click, None));
    let dialog = view.assignment_semantics(&cx).unwrap();
    assert!(dialog.modal && dialog.role == Role::Dialog);
    let input = dialog
        .children
        .iter()
        .find(|n| n.role == Role::TextInput)
        .unwrap()
        .occurrence;
    let cancel = dialog
        .children
        .iter()
        .find(|n| n.label.as_deref() == Some(t(cx.lang, Key::DelegateCancel)))
        .unwrap()
        .occurrence;
    assert_eq!(view.accessibility_focus(cx.view), Some(input));
    let before = view.semantics_revision();
    assert!(view.accessibility_action(
        &mut workspace.ws,
        input,
        Request::SetValue,
        Some(&ActionData::Value("Check".into()))
    ));
    assert_ne!(before, view.semantics_revision());
    let before = view.semantics_revision();
    view.assignments.modal.as_mut().unwrap().error = Some(Key::AssignDenied);
    assert_ne!(before, view.semantics_revision());
    for lang in koru_i18n::Lang::ALL {
        let node = view.assignment_semantics(&Shell { lang, ..cx }).unwrap();
        assert!(node.label.unwrap().contains(t(lang, Key::AssignDenied)));
        assert!(
            node.children
                .iter()
                .any(|c| c.occurrence == input && c.value.as_deref() == Some("Check"))
        );
        for bounds in node.children.iter().filter_map(|c| c.bounds) {
            assert!(bounds.x >= 0. && bounds.x + bounds.w <= view.viewport.0);
        }
    }
    let root = vello::kurbo::Affine::IDENTITY;
    let frame =
        koru_draw::inspect::Frame::begin(1, root, koru_draw::scene::rect(0., 0., 280., 460.));
    view.draw_assignment(&mut vello::Scene::new(), root);
    let records = frame.finish().records;
    let column = records
        .iter()
        .position(|entry| entry.name == "Assignment composer")
        .unwrap();
    assert!(records[column].parent.is_some());
    assert!(
        records
            .iter()
            .any(|entry| entry.name == "Assignment control" && entry.parent == Some(column))
    );
    assert!(view.accessibility_action(&mut workspace.ws, cancel, Request::Focus, None));
    assert_eq!(view.accessibility_focus(cx.view), Some(cancel));
    assert!(view.accessibility_action(&mut workspace.ws, cancel, Request::Click, None));
    assert!(!view.delegation_open());
    open(&mut view);
    assert!(!view.accessibility_action(&mut workspace.ws, choice, Request::Click, None));
    assert!(view.pending_assignment_pills.is_empty());
}

#[test]
fn ctrl_shift_a_assigns_document_paragraph_title_and_selected_task() {
    use crate::panes::explore::rail::{Bucket, RailTarget};
    use koru_core::node::Node;
    use koru_core::schema::Parent;
    use koru_workspace_host::View;
    use winit::keyboard::{Key as Input, ModifiersState};

    let primary_shift = ModifiersState::from_bits_truncate(
        koru_keys::PRIMARY.bits() | ModifiersState::SHIFT.bits(),
    );

    // 1. Document body paragraph & title row.
    koru_features::testing::with(koru_features::Features::ALL_ON, || {
        let (mut view, mut workspace) = super::super::harness::on_document();
        view.viewport = (980., 720.);
        view.pointer = (900., 680.);
        let document = DocumentId::new();
        let tab = view.tabs_mut().active_mut();
        tab.document = Some(document);
        tab.home = Some(WorkspaceId::new());

        let root = view.assignment_document_root(document).unwrap();
        let para = workspace
            .ws
            .insert(
                Parent::Node(root),
                Node::paragraph("Draft the rollout plan").unwrap(),
            )
            .unwrap();
        let para_row = if let super::super::TabView::Leaf(leaf) = view.active_view() {
            leaf.set_viewport(900., 640.);
            View::adopt(leaf, &workspace.ws);
            leaf.view_mut().active = true;
            let row = leaf
                .body()
                .rows
                .iter()
                .position(|r| r.id == para)
                .expect("inserted paragraph row");
            leaf.place_caret_at(row, 5);
            row
        } else {
            panic!("expected document leaf");
        };

        // Caret in paragraph -> paragraph assignment anchored near caret, not stale pointer.
        assert!(view.key(
            &mut workspace.ws,
            &Input::Character("a".into()),
            Some("a"),
            primary_shift
        ));
        let modal = view.assignments.modal.take().expect("picker opened");
        assert_eq!(modal.page, Page::Bots);
        assert_eq!(modal.node, para);
        assert_eq!(modal.draft.entity.entity_kind, "paragraph");
        assert_eq!(modal.draft.entity.node_id, Some(para.as_uuid()));
        assert_eq!(
            modal.draft.entity.excerpt_snapshot,
            "Draft the rollout plan"
        );
        assert_ne!(modal.anchor, (900., 680.));

        // Caret on title row with no multi-row selection -> whole-document assignment.
        if let super::super::TabView::Leaf(leaf) = view.active_view() {
            leaf.place_caret_at(0, 0);
        }
        assert!(view.key(
            &mut workspace.ws,
            &Input::Character("a".into()),
            Some("a"),
            primary_shift
        ));
        let modal = view
            .assignments
            .modal
            .take()
            .expect("document picker opened");
        assert_eq!(modal.page, Page::Bots);
        assert_eq!(modal.node, root);
        assert_eq!(modal.draft.entity.entity_kind, "document");
        assert_eq!(modal.draft.entity.node_id, None);
        assert_eq!(modal.draft.entity.excerpt_snapshot, "Notes");

        // Open right-click context menu is dismissed and replaced by the picker.
        if let super::super::TabView::Leaf(leaf) = view.active_view() {
            leaf.place_caret_at(para_row, 0);
            let y = leaf.body().rows[para_row].y + 2.0;
            assert!(View::context_menu(leaf, &mut workspace.ws, 200.0, y));
            assert!(leaf.menu_open());
        }
        assert!(view.key(
            &mut workspace.ws,
            &Input::Character("a".into()),
            Some("a"),
            primary_shift
        ));
        assert!(view.assignments.modal.take().is_some());
        if let super::super::TabView::Leaf(leaf) = view.active_view() {
            assert!(!leaf.menu_open(), "context menu dismissed when chord fires");
        }

        // Read-only document refuses keyboard assignment.
        if let super::super::TabView::Leaf(leaf) = view.active_view() {
            leaf.view_mut().read_only = true;
        }
        assert!(!view.key(
            &mut workspace.ws,
            &Input::Character("a".into()),
            Some("a"),
            primary_shift
        ));
        assert!(!view.assignments.open());

        // 2. Tasks view: single selected task opens task assignment; capture blocks it.
        assert!(view.open_tasks_tab(RailTarget::Bucket(Bucket::Today), false));
        let today = chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let node = NodeId::new();
        let row = crate::tasks_view::TaskEntry::of(
            &koru_store_wire::tasks::TaskRow {
                workspace: koru_store_core::ids::WorkspaceId::new(),
                document: koru_store_core::ids::DocumentId::new(),
                node: node.to_storage(),
                task: "task".into(),
                node_kind: "paragraph".into(),
                lifecycle: "open".into(),
                document_trashed: false,
                in_trash: false,
                breadcrumb: String::new(),
                title: "Ship keyboard shortcut".into(),
                attributes: Vec::new(),
                bucket: None,
            },
            today,
            0,
        )
        .unwrap();
        let task_doc = row.document;
        let super::super::TabView::Tasks(page) = view.active_view() else {
            panic!()
        };
        page.seed_for_test(vec![row], today);
        assert!(page.select_task(task_doc, node));
        assert!(view.key(
            &mut workspace.ws,
            &Input::Character("a".into()),
            Some("a"),
            primary_shift
        ));
        let modal = view.assignments.modal.take().expect("task picker opened");
        assert_eq!(modal.page, Page::Bots);
        assert_eq!(modal.document, task_doc);
        assert_eq!(modal.node, node);
        assert_eq!(modal.draft.entity.entity_kind, "task");
        assert_eq!(
            modal.draft.entity.excerpt_snapshot,
            "Ship keyboard shortcut"
        );

        // While quick capture has focus, Ctrl+Shift+A does not open assignment.
        if let super::super::TabView::Tasks(page) = view.active_view() {
            page.begin_capture();
        }
        assert!(!view.key(
            &mut workspace.ws,
            &Input::Character("a".into()),
            Some("a"),
            primary_shift
        ));
        assert!(!view.assignments.open());
    });

    // 3. Choosing + New bot from the Assign to Bot picker opens the New bot
    // modal (never the retired full-tab create screen), for that workspace.
    koru_features::testing::with(koru_features::Features::ALL_ON, || {
        let (mut view, _) = super::super::harness::on_document();
        let document = DocumentId::new();
        let home = WorkspaceId::new();
        let tab = view.tabs_mut().active_mut();
        tab.document = Some(document);
        tab.home = Some(home);
        let tabs_before = view.tabs().len();
        assert!(view.begin_assignment(document, NodeId::new(), "Draft".into(), None, false));
        view.assignment_action(Action::New);
        assert!(!view.assignments.open(), "assignment picker dismissed");
        assert!(view.new_bot_open(), "New bot modal opened");
        assert_eq!(view.tabs().len(), tabs_before, "no create tab was pushed");
        assert_eq!(
            view.first_bot.dialog.as_ref().and_then(|d| d.home()),
            Some(koru_store_core::ids::WorkspaceId::from_uuid(home.as_uuid()))
        );
    });

    // 4. When bots are hidden by feature flag, Ctrl+Shift+A does not open assignment.
    koru_features::testing::with(
        koru_features::Features {
            agents: false,
            ..koru_features::Features::ALL_ON
        },
        || {
            let (mut view, mut workspace) = super::super::harness::on_document();
            let document = DocumentId::new();
            let tab = view.tabs_mut().active_mut();
            tab.document = Some(document);
            tab.home = Some(WorkspaceId::new());
            assert!(!view.key(
                &mut workspace.ws,
                &Input::Character("a".into()),
                Some("a"),
                primary_shift
            ));
            assert!(!view.assignments.open());
        },
    );
}

#[test]
fn assignment_composer_shows_text_cursor_only_over_input_and_arrow_elsewhere() {
    use koru_workspace_host::View;
    use winit::window::CursorIcon;

    let (mut view, mut workspace) = super::super::harness::on_document();
    super::super::harness::fill(&view, &mut workspace.ws, 60);
    View::adopt(&mut view, &workspace.ws);

    let document = view
        .tabs()
        .active_tab()
        .document
        .unwrap_or_else(DocumentId::new);
    assert!(view.begin_assignment(document, NodeId::new(), "Rail design".into(), None, false));
    view.assignments.listing = None;
    view.assignments.bots = vec![Bot {
        id: BotId::mint(),
        name: "Designer".into(),
        avatar: 1,
    }];
    view.assignment_action(Action::Choose(0));
    view.draw_assignment(&mut vello::Scene::new(), vello::kurbo::Affine::IDENTITY);

    let modal = view.assignments.modal.as_ref().expect("composer open");
    assert_eq!(modal.page, Page::Compose);
    let bounds = modal.bounds.expect("composer bounds");
    let hits = modal.hits.clone();
    assert!(
        hits.iter().any(|(a, _)| *a == Action::Input),
        "input hit is present"
    );
    assert!(
        hits.iter().any(|(a, _)| *a == Action::Submit),
        "submit hit is present"
    );
    assert!(
        hits.iter().any(|(a, _)| *a == Action::Cancel),
        "cancel hit is present"
    );

    for (action, rect) in &hits {
        let (x, y) = rect.centre();
        View::mouse_move(&mut view, x, y);
        let expected = if *action == Action::Input {
            CursorIcon::Text
        } else {
            koru_ui::cursor::PRESS
        };
        assert_eq!(
            View::cursor_icon(&view),
            expected,
            "{action:?} must have {expected:?}"
        );
    }

    // Panel margin / non-interactive chrome never borrows the document's I-beam.
    View::mouse_move(&mut view, bounds.x + 2.0, bounds.y + 2.0);
    assert_eq!(View::cursor_icon(&view), koru_ui::cursor::IDLE);

    // Outside the panel while the modal owns input: also IDLE, never the document underneath.
    let viewport_h = view.viewport.1;
    View::mouse_move(&mut view, 4.0, viewport_h - 4.0);
    assert_eq!(View::cursor_icon(&view), koru_ui::cursor::IDLE);

    // Pin the underlying document leak: once the composer closes, the same point
    // over the document rows under the panel answers `CursorIcon::Text`.
    let (submit_x, submit_y) = hits
        .iter()
        .find(|(a, _)| *a == Action::Submit)
        .unwrap()
        .1
        .centre();
    view.assignments.modal = None;
    View::mouse_move(&mut view, submit_x, submit_y);
    assert_eq!(
        View::cursor_icon(&view),
        CursorIcon::Text,
        "document underneath must be text so the test proves the modal blocked it"
    );
}
