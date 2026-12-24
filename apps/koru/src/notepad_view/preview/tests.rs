// SPDX-License-Identifier: MPL-2.0

//! A file opened from outside the workspace: read, never written, and
//! offered as what it can become.

use super::super::*;
use winit::keyboard::{Key, ModifiersState, NamedKey};

const FILE: &str = "# Notes\n\nA line.\n";

/// A preview of `name`, read: the container's disk read, answered here.
fn previewed(name: &str, convert: bool) -> NotepadView {
    let mut view = NotepadView::preview(std::path::PathBuf::from(format!("D:/{name}")), convert)
        .expect("a file name");
    let ticket = view
        .take_requests()
        .into_iter()
        .find_map(|request| match request {
            NotepadRequest::Read { ticket, .. } => Some(ticket),
            _ => None,
        })
        .expect("read requested");
    assert!(view.apply_read(
        ticket,
        DirectoryFile {
            bytes: FILE.as_bytes().to_vec(),
            fingerprint: "1".into(),
        }
    ));
    view.set_viewport(1200.0, 700.0);
    view
}

fn press(view: &mut NotepadView, key: Key, text: Option<&str>, mods: ModifiersState) -> bool {
    let mut window =
        WorkspaceDoc::create(koru_core::WorkspaceId::new(), "window").expect("a workspace");
    View::key(view, &mut window, &key, text, mods)
}

#[test]
fn a_preview_reads_but_never_changes_or_saves() {
    let mut view = previewed("notes.txt", false);
    assert!(view.is_preview());
    assert!(!view.can_restore_target(), "never saved with the session");
    assert!(!press(
        &mut view,
        Key::Character("x".into()),
        Some("x"),
        ModifiersState::empty()
    ));
    assert!(!press(
        &mut view,
        Key::Named(NamedKey::Backspace),
        None,
        ModifiersState::empty()
    ));
    assert!(!view.paste_text("pasted"));
    assert_eq!(view.raw_text(), Some(FILE));
    assert!(!view.is_dirty());
    assert!(!view.editor_input_active(), "no native input either");
    assert!(press(
        &mut view,
        Key::Named(NamedKey::ArrowDown),
        None,
        ModifiersState::empty()
    ));
    assert!(!view.enabled(Action::SaveCopy));
    assert!(view.enabled(Action::OpenInApp));
}

#[test]
fn the_banner_offers_what_the_file_can_become() {
    let mut view = previewed("notes.txt", false);
    assert_eq!(
        view.preview_actions(),
        [Action::ImportFile],
        "no importer, no folder"
    );
    assert!(view.set_preview_folders(true));
    assert!(!view.set_preview_folders(true), "only a change is news");
    assert_eq!(
        view.preview_actions(),
        [Action::AddToFolder, Action::ImportFile]
    );
    let view = previewed("notes.md", true);
    assert_eq!(view.preview_actions()[0], Action::Convert);
}

#[test]
fn its_actions_ask_the_container_and_add_to_folder_copies_the_bytes() {
    let mut view = previewed("notes.txt", true);
    view.set_preview_folders(true);
    view.action(Action::ImportFile);
    view.action(Action::Convert);
    view.action(Action::AddToFolder);
    let requests = view.take_requests();
    assert!(matches!(
        requests[0],
        NotepadRequest::Run(Action::ImportFile)
    ));
    assert!(matches!(requests[1], NotepadRequest::Run(Action::Convert)));
    assert!(
        matches!(&requests[2], NotepadRequest::SaveCopy { bytes, .. } if bytes == FILE.as_bytes())
    );
}

#[test]
fn a_press_on_a_banner_button_runs_it() {
    let mut view = previewed("notes.txt", false);
    let mut scene = vello::Scene::new();
    let workspace = koru_workspace::Workspace::new(
        WorkspaceDoc::create(koru_core::WorkspaceId::new(), "window").expect("a workspace"),
    );
    View::draw(
        &mut view,
        &mut scene,
        &workspace,
        &koru_draw::ImageCache::default(),
        vello::kurbo::Affine::IDENTITY,
        false,
        (0.0, 0.0),
    );
    let (rect, action) = view.surface_buttons[0];
    assert_eq!(action, Action::ImportFile);
    assert!(
        view.menu_rect().y >= rect.y + rect.h,
        "the … sits below the banner"
    );
    let mut window =
        WorkspaceDoc::create(koru_core::WorkspaceId::new(), "window").expect("a workspace");
    assert!(View::mouse_down(
        &mut view,
        &mut window,
        rect.x + 2.0,
        rect.y + 2.0,
        false
    ));
    assert!(matches!(
        view.take_requests()[..],
        [NotepadRequest::Run(Action::ImportFile)]
    ));
}
