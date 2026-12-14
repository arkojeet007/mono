// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn permission_failures_never_display_as_offline() {
    assert_eq!(failure(Key::AssignDenied), Key::AssignmentArtifactDenied);
    assert_eq!(failure(Key::AssignOffline), Key::AssignOffline);
}

use super::super::{
    header::Control,
    tests::{fixture, mount},
};
use crate::mainview::{accessibility::Shell, harness::container};
use koru_workspace_host::accessibility::{ViewSlot, WindowSlot};
use vello::{Scene, kurbo::Affine};
use winit::keyboard::{Key as Input, ModifiersState, NamedKey};

fn channel<T>(value: Result<T, Key>) -> Pending<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    assert!(tx.send(value).is_ok());
    Some(rx)
}

fn make(count: u64) -> (RosterBot, ReferenceSummary) {
    let (bot, mut s) = fixture();
    s.artifact_count = count;
    s.primary_artifact = Some(Artifact {
        id: Uuid::new_v4(),
        kind: ArtifactKind::Document,
        title: "Investor brief".into(),
        workspace_id: Some(bot.home.as_uuid()),
        document_id: Some(Uuid::new_v4()),
        attachment_id: None,
    });
    s.status = ReferenceStatus::Replied;
    (bot, s)
}

fn page(count: usize, next: bool) -> Page {
    let items = (0..count)
        .map(|i| ThreadArtifact {
            bot: None,
            bot_name_snapshot: String::new(),
            id: Uuid::new_v4(),
            kind: if i == 0 {
                ArtifactKind::Document
            } else {
                ArtifactKind::File
            },
            title: format!("Result {i}"),
            document_id: (i == 0).then(Uuid::new_v4),
            workspace_id: Some(Uuid::new_v4()),
            attachment_id: (i > 0).then(Uuid::new_v4),
            mime_type: None,
            byte_count: None,
            updated_at_ms: 0,
        })
        .collect();
    Page {
        items,
        next: next.then(|| ArtifactCursor {
            document: false,
            id: Uuid::new_v4(),
            updated_at_ms: 1,
        }),
    }
}

fn paint(v: &mut MainView, popup: bool) {
    let mut canvas = Scene::new();
    if popup {
        v.draw_artifact_popup(&mut canvas, Affine::IDENTITY);
    } else {
        v.draw_assignment_pane(
            &mut canvas,
            Affine::IDENTITY,
            Rect::new(20., 32., 320., 540.),
            true,
        );
    }
}

#[test]
fn assignment_context_menu_uses_visible_occurrences_before_and_after_artifacts_arrive() {
    use crate::mainview::{MenuSubject, harness::on_document};
    use accesskit::Action;
    if !crate::bots::shown() {
        return;
    }
    let (mut v, mut w) = on_document();
    let (bot, mut summary) = make(1);
    let document = DocumentId::new();
    let tab = v.tabs_mut().active_mut();
    tab.document = Some(document);
    tab.home = Some(WorkspaceId::from_uuid(bot.home.as_uuid()));
    let root = v.assignment_document_root(document).unwrap();
    let origin = summary.origin.as_mut().unwrap();
    origin.document_id = Some(document.as_uuid());
    origin.node_id = None;
    origin.entity_kind = "document".into();
    let thread = summary.target.thread().as_uuid();
    w.ws.insert_pill(
        root,
        0,
        &koru_core::attributes::bot_assignment(thread, "Scout"),
    )
    .unwrap();
    let leaf = v.active_editing_leaf().unwrap();
    leaf.body_mut().rebuild(&w.ws);
    leaf.reflow();
    let cx = Shell {
        window: WindowSlot::from_raw(7),
        view: ViewSlot::from_raw(3),
        lang: Lang::En,
        viewport: v.viewport,
    };
    let before = v.assignment_half_semantics(&cx);
    assert_eq!(before.len(), 1);
    let single = before[0].occurrence;
    assert!(before[0].actions.contains(&Action::ShowContextMenu));
    assert!(v.artifact_action(single, Action::Focus));
    assert!(v.artifact_action(single, Action::ShowContextMenu));
    assert!(matches!(
        v.menu.take().unwrap().subject,
        MenuSubject::Assignment(_)
    ));
    assert!(v.artifact_half_key(
        &Input::Named(NamedKey::ContextMenu),
        ModifiersState::empty()
    ));
    v.menu = None;
    v.set_assignment_summaries(&[summary]);
    assert!(
        !v.artifact_action(single, Action::ShowContextMenu),
        "old single control retired"
    );
    let halves = v.assignment_half_semantics(&cx);
    assert_eq!(halves.len(), 2);
    let mut subjects = Vec::new();
    for half in halves {
        assert!(half.actions.contains(&Action::ShowContextMenu));
        assert!(v.artifact_action(half.occurrence, Action::Focus));
        assert!(v.artifact_action(half.occurrence, Action::ShowContextMenu));
        let MenuSubject::Assignment(target) = v.menu.take().unwrap().subject else {
            panic!()
        };
        subjects.push(target);
        assert!(!v.assignment_slot.artifact_popup());
    }
    assert_eq!(subjects.len(), 2);
}

#[test]
fn split_popover_pages_and_focus_are_addressed_to_the_opening() {
    let (mut v, _) = container();
    let (_, summary) = make(34);
    let tid = summary.target.thread().as_uuid();
    v.viewport = (500., 410.);
    v.set_assignment_summaries(&[summary.clone()]);
    let anchor = Rect::new(460., 383., 36., 22.);
    assert!(v.request_artifact(tid, Some(anchor)));
    let list = v.assignment_slot.list_mut(true).unwrap();
    assert!(list.page.is_some());
    list.page = channel(Ok(page(32, true)));
    assert!(v.maintain_assignment_pane());
    let frame = koru_draw::inspect::Frame::begin(
        1,
        Affine::IDENTITY,
        koru_draw::scene::rect(0., 0., 500., 410.),
    );
    paint(&mut v, true);
    let records = frame.finish().records;
    let root = records
        .iter()
        .position(|r| r.name == "Thread artifacts")
        .unwrap();
    assert!(records.iter().any(|r| r.parent == Some(root)));
    let l = v.assignment_slot.list(true).unwrap();
    assert_eq!(l.items.len(), 32);
    let first = l.hits.first().unwrap();
    assert_eq!(first.0, Row::Thread);
    assert!(first.2.contains("Scout"));
    for lang in Lang::ALL {
        let bounds = l.popup_area(anchor, (300., 410.), lang.is_rtl());
        assert!(
            bounds.x >= 0.
                && bounds.y >= 0.
                && bounds.x + bounds.w <= 300.
                && bounds.y + bounds.h <= 410.
        );
    }
    let bounds = l.area.unwrap();
    assert!(l.hits.iter().all(|(_, r, _)| r.w > 0.
        && r.h > 0.
        && r.x >= bounds.x
        && r.y + r.h <= bounds.y + bounds.h + 0.1));
    let cx = Shell {
        window: WindowSlot::from_raw(4),
        view: ViewSlot::from_raw(9),
        lang: Lang::En,
        viewport: v.viewport,
    };
    let node = v.artifact_semantics(&cx, true).unwrap();
    assert_eq!(node.children.len(), l.hits.len());
    let stale = node.children[0].occurrence;
    assert_eq!(v.artifact_focus(&cx, true), Some(stale));
    assert!(v.artifact_scroll(true, 3000.));
    paint(&mut v, true);
    let l = v.assignment_slot.list(true).unwrap();
    let (a, r, _) = l.hits.last().unwrap();
    assert_eq!(*a, Row::More);
    let (x, y) = r.centre();
    assert!(v.artifact_press(true, x, y));
    let l = v.assignment_slot.list_mut(true).unwrap();
    assert!(l.page.is_some());
    l.page = channel(Ok(page(2, false)));
    assert!(v.maintain_assignment_pane());
    assert_eq!(v.assignment_slot.list(true).unwrap().items.len(), 34);
    assert!(v.artifact_key(
        true,
        &Input::Named(NamedKey::Escape),
        ModifiersState::empty()
    ));
    assert!(!v.assignment_slot.artifact_popup());
    assert!(v.request_artifact(tid, Some(anchor)));
    paint(&mut v, true);
    assert!(!v.artifact_action(stale, accesskit::Action::Click));
    assert!(v.artifact_key(
        true,
        &Input::Named(NamedKey::Enter),
        ModifiersState::empty()
    ));
    assert!(!v.assignment_slot.artifact_popup());
    assert_eq!(
        v.assignment_slot.current.as_ref().unwrap().thread,
        Some(summary.target.thread())
    );
}

#[test]
fn only_selecting_artifacts_loads_a_page_and_leaving_drops_the_receiver() {
    let (mut v, _) = container();
    let (bot, summary) = make(2);
    mount(&mut v, &bot, &summary);
    assert!(!v.assignment_slot.artifact_pending());
    for lang in Lang::ALL {
        let p = v.assignment_slot.current.as_mut().unwrap();
        p.measure(
            &mut v.engine,
            lang,
            Rect::new(20., 32., 320., 540.),
            true,
            true,
        );
        let segments: Vec<_> = p
            .header
            .controls()
            .filter(|(c, _)| matches!(c, Control::Thread | Control::Artifacts))
            .collect();
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].0 == Control::Artifacts, lang.is_rtl());
        assert!(
            segments
                .iter()
                .all(|(_, r)| r.w > 0. && r.h > 0. && r.x + r.w <= 340.1)
        );
    }
    paint(&mut v, false);
    let (_, r) = v
        .assignment_slot
        .current
        .as_ref()
        .unwrap()
        .header
        .controls()
        .find(|(c, _)| *c == Control::Artifacts)
        .unwrap();
    let (x, y) = r.centre();
    assert!(v.assignment_pane_press(x, y));
    assert!(v.assignment_slot.showing_artifacts());
    let l = v.assignment_slot.list_mut(false).unwrap();
    assert!(l.page.is_some());
    let mut records = page(2, false);
    records.items[0].bot_name_snapshot = "Former author".into();
    records.items[1].bot = Some(bot.id.as_uuid());
    records.items[1].bot_name_snapshot = "Current author".into();
    l.page = channel(Ok(records));
    assert!(v.maintain_assignment_pane());
    paint(&mut v, false);
    let l = v.assignment_slot.list(false).unwrap();
    assert_eq!(l.hits.len(), 2);
    assert!(l.hits[0].2.contains(
        &t(crate::format::lang(), Key::RoomChatRemoved).replace("{name}", "Former author")
    ));
    assert!(l.hits[1].2.contains("Current author"));
    assert!(
        l.hits[0]
            .2
            .contains(t(crate::format::lang(), Key::AssignmentArtifactPrimary))
    );
    assert!(
        !l.hits[1]
            .2
            .contains(t(crate::format::lang(), Key::AssignmentArtifactPrimary))
    );
    let (x, y) = l.hits[1].1.centre();
    assert!(v.assignment_pane_press(x, y));
    let l = v.assignment_slot.list_mut(false).unwrap();
    assert!(l.open.is_some());
    let (tx, rx) = std::sync::mpsc::channel();
    l.open = Some(rx);
    assert!(v.show_assignment_thread());
    assert!(tx.send(Err(Key::AssignDenied)).is_err());
    assert!(!v.assignment_slot.artifact_pending());
}

#[test]
fn single_result_pill_also_offers_the_thread_before_opening_the_document() {
    let (mut view, _) = container();
    let (_, summary) = make(1);
    let thread = summary.target.thread().as_uuid();
    view.viewport = (720., 450.);
    view.set_assignment_summaries(&[summary]);
    assert!(view.request_artifact(thread, Some(Rect::new(30., 40., 80., 24.))));
    let list = view.assignment_slot.list_mut(true).unwrap();
    list.page = channel(Ok(page(1, false)));
    assert!(view.maintain_assignment_pane());
    paint(&mut view, true);
    let list = view.assignment_slot.list(true).unwrap();
    assert_eq!(
        list.hits.iter().map(|(r, _, _)| *r).collect::<Vec<_>>(),
        [Row::Thread, Row::Item(0)]
    );
    let (x, y) = list.hits[1].1.centre();
    let target = list.items[0].document_id.unwrap();
    assert!(view.artifact_press(true, x, y));
    assert_eq!(view.pending_lands.back().unwrap().0.as_uuid(), target);
    assert!(!view.assignment_slot.artifact_popup());
}

#[test]
fn direct_document_skips_listing_and_downloads_keep_bytes_inside_koru() {
    let (mut v, _) = container();
    let (_, mut summary) = make(1);
    let tid = summary.target.thread().as_uuid();
    v.set_assignment_summaries(&[summary.clone()]);
    assert!(v.open_assignment_artifact(tid));
    assert!(!v.assignment_slot.artifact_popup());
    assert_eq!(
        v.pending_lands.back().unwrap().0.as_uuid(),
        summary
            .primary_artifact
            .as_ref()
            .unwrap()
            .document_id
            .unwrap()
    );
    let target = summary.primary_artifact.as_mut().unwrap();
    target.kind = ArtifactKind::File;
    target.title = "untrusted.exe".into();
    target.attachment_id = Some(Uuid::new_v4());
    target.document_id = None;
    let artifact = target.clone();
    v.set_assignment_summaries(&[summary]);
    assert!(v.open_assignment_artifact(tid));
    let l = v.assignment_slot.list_mut(true).unwrap();
    assert!(l.page.is_none() && l.open.is_some());
    let data = Download::prepare(artifact.clone(), vec![0, 1, 2]);
    assert!(data.preview.is_none() && data.lines.is_none());
    l.open = channel(Ok(data));
    assert!(v.maintain_assignment_pane());
    assert!(
        v.file_preview
            .as_ref()
            .unwrap()
            .maintenance_deadline()
            .is_none()
    );
    assert!(v.file_images.viewer.is_none());
    let mut image = artifact;
    image.kind = ArtifactKind::Image;
    image.title = "chart.png".into();
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(5, 5)
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
    let data = Download::prepare(image, buf.into_inner());
    assert!(data.preview.is_some());
}
