// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::mainview::{LiftedViewer, MenuAction, MenuSubject};
use koru_core::NodeId;
use koru_ui::media_viewer::Action;
use koru_workspace_host::View;
use winit::keyboard::{Key, ModifiersState, NamedKey};

fn picture() -> Arc<ViewerImage> {
    Arc::new(ViewerImage::from_rgba(image::RgbaImage::new(16, 8), (16, 8)).unwrap())
}

#[test]
fn artifact_image_save_reports_once_even_after_close_without_leaking_the_path() {
    use koru_i18n::{Key as Words, t};
    let (mut v, _) = crate::mainview::harness::container();
    for (result, key) in [
        (Ok(()), Words::BotsSaved),
        (
            Err(String::from("sensitive path")),
            Words::AssignmentArtifactSaveFailed,
        ),
    ] {
        v.open_artifact_image("image.png".into(), Arc::new(vec![]), picture());
        let (tx, rx) = std::sync::mpsc::channel();
        v.file_images.saving = Some(rx);
        assert!(v.file_images.save_deadline().is_some());
        assert!(!v.maintain_artifact_image_save());
        assert!(v.file_image_input(|_| Outcome::Close));
        tx.send(result).unwrap();
        assert!(v.maintain_artifact_image_save());
        assert_eq!(
            v.toast.as_ref().unwrap().0.message(),
            t(crate::format::lang(), key)
        );
        assert!(v.file_images.save_deadline().is_none());
        assert!(!v.maintain_artifact_image_save());
    }
}

#[test]
fn workspace_image_viewer_search_selects_opens_and_closes_without_losing_selection() {
    let (mut view, mut workspace) = crate::mainview::harness::container();
    let file = DocumentId::new();
    let node = NodeId::from_uuid(file.as_uuid());
    View::set_entries(
        &mut view,
        vec![koru_core::explore::ExploreEntry {
            id: file,
            parent: None,
            ordinal: 0,
            title: "Picture.png".into(),
            kind: koru_core::explore::KIND_FILE.into(),
            mime: Some("image/png".into()),
            note: None,
            trashed_at: None,
            trashed_by: None,
        }],
        None,
    );
    while View::take_pane_request(&mut view).is_some() {}
    assert!(View::open_file_search_target(&mut view, node));
    assert_eq!(
        View::take_pane_request(&mut view),
        Some(PaneRequest::OpenFile(file))
    );
    // The shipping host sees ManagerView, whose defaults must not swallow
    // the asynchronous image delivery before it reaches this container.
    let mut hosted = crate::manager_view::ManagerView::Container(Box::new(view));
    assert!(View::begin_file_image_open(&mut hosted, file));
    assert!(View::show_file_image(
        &mut hosted,
        file,
        "Picture.png".into(),
        picture()
    ));
    let crate::manager_view::ManagerView::Container(view) = hosted else {
        panic!("container")
    };
    let mut view = *view;
    view.refresh_explore(&workspace.ws, true);
    assert_eq!(
        view.explore.navigator_mode(),
        crate::panes::explore::NavigatorMode::Library
    );
    assert_eq!(view.explore.selection_nodes(), vec![node]);
    assert_eq!(view.lifted_viewer(), Some(LiftedViewer::FileImage));
    assert!(view.lifted_viewer_semantics(koru_i18n::Lang::En).is_some());
    assert!(view.lifted_viewer_act(Action::ZoomIn));
    assert!(view.lifted_viewer_act(Action::SaveAs));
    assert_eq!(
        View::take_pane_request(&mut view),
        Some(PaneRequest::SaveFile(file))
    );
    assert!(view.lifted_viewer_act(Action::OpenExternally));
    assert_eq!(
        View::take_pane_request(&mut view),
        Some(PaneRequest::OpenFileExternally(file))
    );
    assert!(View::key(
        &mut view,
        &mut workspace.ws,
        &Key::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(view.lifted_viewer().is_none());
    assert_eq!(view.explore.selection_nodes(), vec![node]);
}

#[test]
fn workspace_image_viewer_ignores_a_superseded_or_other_workspace_delivery() {
    let (mut view, _) = crate::mainview::harness::container();
    let first = DocumentId::new();
    let second = DocumentId::new();
    view.begin_file_image(first);
    view.begin_file_image(second);
    assert!(!view.receive_file_image(first, "first".into(), picture()));
    view.set_pane_context(
        Vec::new(),
        koru_core::ProfileId::new(),
        Vec::new(),
        Some(WorkspaceId::new()),
    );
    assert!(!view.receive_file_image(second, "second".into(), picture()));
    assert!(view.file_images.viewer.is_none());
    // A Files row's ordinary open still reaches the same host operation.
    while View::take_pane_request(&mut view).is_some() {}
    view.run_menu_action(
        MenuSubject::Files(vec![NodeId::from_uuid(first.as_uuid())]),
        MenuAction::OpenFileInApp,
    );
    assert_eq!(
        View::take_pane_request(&mut view),
        Some(PaneRequest::OpenFile(first))
    );
}

/// The second press of a double-click grabs the row, and the picture the first
/// click asked for arrives before the release. The viewer takes that release.
#[test]
fn a_row_pressed_before_the_viewer_opened_is_let_go_by_the_release_the_viewer_takes() {
    let (mut view, mut workspace) = crate::mainview::harness::container();
    let file = DocumentId::new();
    let node = NodeId::from_uuid(file.as_uuid());
    View::set_entries(
        &mut view,
        vec![koru_core::explore::ExploreEntry {
            id: file,
            parent: None,
            ordinal: 0,
            title: "Picture.png".into(),
            kind: koru_core::explore::KIND_FILE.into(),
            mime: Some("image/png".into()),
            note: None,
            trashed_at: None,
            trashed_by: None,
        }],
        None,
    );
    assert!(View::open_file_search_target(&mut view, node));
    view.refresh_explore(&workspace.ws, true);
    let (_, row) = view
        .explore
        .row_rects(view.explore_area())
        .into_iter()
        .find(|(i, _)| view.explore.row_node(*i) == Some(node))
        .expect("the picture has a row");
    let (x, y) = (row.x + row.w * 0.4, row.centre().1);

    for drag_first in [false, true] {
        assert!(view.begin_file_image(file));
        View::mouse_down(&mut view, &mut workspace.ws, x, y, false);
        assert!(view.explore.drag_active(), "the press grabs the row");
        if drag_first {
            View::mouse_move(&mut view, x, y + 40.0);
            assert!(view.explore.drag_armed());
        }
        assert!(view.receive_file_image(file, "Picture.png".into(), picture()));
        assert!(View::mouse_up(&mut view, &mut workspace.ws));
        assert!(!view.explore.pointer_active(), "the release lets it go");
        assert!(view.lifted_viewer().is_some(), "and the viewer stays open");

        assert!(view.file_image_input(|_| Outcome::Close));
        View::mouse_move(&mut view, x, y + 80.0);
        assert!(!view.explore.drag_active(), "nothing follows the pointer");
        view.refresh_explore(&workspace.ws, true);
    }
}
