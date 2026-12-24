// SPDX-License-Identifier: MPL-2.0

use super::*;

fn loading() -> NotepadView {
    // No system font discovery, file read, Store, or telemetry in these tests.
    let engine = TextEngine::from_font_cx(parley::FontContext {
        collection: parley::fontique::Collection::new(parley::fontique::CollectionOptions {
            system_fonts: false,
            ..Default::default()
        }),
        source_cache: Default::default(),
    });
    let target = DirectoryTarget {
        root: koru_api_client::directory_roots::DirectoryRootId::from_uuid(uuid::Uuid::nil()),
        relative: DirectoryPath::from_path(std::path::Path::new("note.txt")),
    };
    NotepadView::loading_with_engine(target, "note.txt".into(), engine)
}

fn read_ticket(view: &mut NotepadView) -> ReadTicket {
    view.take_requests()
        .into_iter()
        .find_map(|r| match r {
            NotepadRequest::Read { ticket, .. } => Some(ticket),
            _ => None,
        })
        .expect("read requested")
}

fn file(bytes: &[u8], fingerprint: &str) -> DirectoryFile {
    DirectoryFile {
        bytes: bytes.to_vec(),
        fingerprint: fingerprint.into(),
    }
}

fn loaded() -> NotepadView {
    let mut view = loading();
    let ticket = read_ticket(&mut view);
    assert!(view.apply_read(ticket, file(b"\xef\xbb\xbf\r\noriginal\n", "original")));
    view
}

fn type_text(view: &mut NotepadView, text: &str) {
    let b = view.buffer.as_mut().unwrap();
    assert!(b.editor.insert_text(&mut view.engine, text));
    view.changed();
}

#[test]
fn loading_and_failed_open_have_no_authored_empty_buffer() {
    let mut view = loading();
    assert_eq!(view.status(), FileStatus::Loading);
    assert_eq!(view.raw_text(), None);
    let ticket = read_ticket(&mut view);
    assert!(view.apply_read_error(ticket, FileFailure::Unavailable("missing".into())));
    assert_eq!(view.raw_text(), None);
    assert_eq!(view.status(), FileStatus::Unavailable);
    assert!(!view.is_dirty());
}

#[test]
fn initial_unsupported_file_never_enters_the_text_engine() {
    let mut view = loading();
    let ticket = read_ticket(&mut view);
    assert!(view.apply_read(ticket, file(&[0xff, 0xfe], "not utf8")));
    assert_eq!(view.status(), FileStatus::Unsupported);
    assert_eq!(view.raw_text(), None);
}

#[test]
fn a_superseded_load_cannot_install_the_old_file() {
    let mut view = loading();
    let old = read_ticket(&mut view);
    view.request_reload(false);
    let new = read_ticket(&mut view);
    assert!(!view.apply_read(old, file(b"old", "old")));
    assert_eq!(view.raw_text(), None);
    assert!(view.apply_read(new, file(b"new", "new")));
    assert_eq!(view.raw_text(), Some("new"));
}

#[test]
fn slow_check_preserves_typing_and_reports_oversized_replacement() {
    let mut view = loaded();
    view.request_check();
    let ticket = read_ticket(&mut view);
    type_text(&mut view, "typed while checking");
    let authored = view.raw_text().unwrap().to_owned();
    let oversized = vec![b'a'; koru_workspace_host::directory_roots::text::MAX_EDIT_BYTES + 1];
    assert!(view.apply_read(ticket, file(&oversized, "external")));
    assert_eq!(view.raw_text(), Some(authored.as_str()));
    assert_eq!(view.status(), FileStatus::Unsupported);
    assert!(view.is_dirty());
}

#[test]
fn save_serializes_original_bom_and_only_acknowledges_the_submitted_edit() {
    let mut view = loaded();
    type_text(&mut view, "submitted");
    let submitted = view.raw_text().unwrap().to_owned();
    view.request_save();
    let (id, bytes) = view
        .take_requests()
        .into_iter()
        .find_map(|r| match r {
            NotepadRequest::Save {
                request_id,
                bytes,
                expected_fingerprint,
                ..
            } => {
                assert_eq!(expected_fingerprint, "original");
                Some((request_id, bytes))
            }
            _ => None,
        })
        .unwrap();
    assert!(bytes.starts_with(b"\xef\xbb\xbf"));
    assert_eq!(&bytes[3..], submitted.as_bytes());
    type_text(&mut view, "later typing");
    let current = view.raw_text().unwrap().to_owned();
    assert!(view.apply_saved(id, "saved".into(), Vec::new()));
    assert_eq!(view.raw_text(), Some(current.as_str()));
    assert!(view.is_dirty());
    assert!(!view.is_saving());
}

#[test]
fn unavailable_source_can_copy_held_text_without_retargeting_or_marking_saved() {
    let mut view = loaded();
    type_text(&mut view, "still here");
    let target = view.target().clone();
    let baseline = view.fingerprint().unwrap().to_owned();
    view.request_check();
    let ticket = read_ticket(&mut view);
    assert!(view.apply_read_error(ticket, FileFailure::Unavailable("drive missing".into())));
    view.request_save_copy();
    let id = view
        .take_requests()
        .into_iter()
        .find_map(|r| match r {
            NotepadRequest::SaveCopy { request_id, bytes } => {
                assert!(bytes.starts_with(b"\xef\xbb\xbf"));
                Some(request_id)
            }
            _ => None,
        })
        .unwrap();
    let recovery = DirectoryPath::from_path(std::path::Path::new("retained-original"));
    assert!(view.apply_copy_result(id, Some(Ok(())), vec![recovery.clone()]));
    assert_eq!(view.target(), &target);
    assert_eq!(view.fingerprint(), Some(baseline.as_str()));
    assert!(view.is_dirty());
    assert_eq!(view.recovery_paths(), &[recovery]);
    assert!(!view.apply_copy_result(id, Some(Ok(())), Vec::new()));
}

#[test]
fn dirty_reload_requires_confirmation_and_rechecks_the_captured_revision() {
    let mut view = loaded();
    type_text(&mut view, "dirty");
    view.request_reload(false);
    assert!(matches!(
        view.take_requests().as_slice(),
        [NotepadRequest::ConfirmReload]
    ));
    view.request_reload(true);
    let ticket = read_ticket(&mut view);
    type_text(&mut view, "newer change");
    let current = view.raw_text().unwrap().to_owned();
    assert!(view.apply_read(ticket, file(b"external", "external")));
    assert_eq!(view.raw_text(), Some(current.as_str()));
    assert_eq!(view.status(), FileStatus::ChangedOnDisk);
}

#[test]
fn accessibility_does_not_cache_old_width_under_a_new_viewport_revision() {
    use koru_workspace_host::accessibility::{Scope, Slots};
    let mut view = loaded();
    let mut slots = Slots::default();
    let context = accessibility::Context {
        window: slots.window(),
        view: slots.view(),
        tab: 1,
        pane: Rect::new(0.0, 0.0, 400.0, 300.0),
        scope: Scope::Whole,
        active: true,
    };
    let has_text = |view: &NotepadView| {
        view.semantics_at(&context)
            .children
            .iter()
            .any(|node| node.role == accesskit::Role::MultilineTextInput && node.text.is_some())
    };
    View::set_viewport(&mut view, 400.0, 300.0);
    assert!(!has_text(&view), "no geometry before the first paint");
    let workspace =
        Workspace::new(WorkspaceDoc::create(koru_core::WorkspaceId::new(), "test").unwrap());
    let images = ImageCache::new();
    View::draw(
        &mut view,
        &mut Scene::new(),
        &workspace,
        &images,
        Affine::IDENTITY,
        true,
        (0.0, 0.0),
    );
    assert!(has_text(&view));
    View::set_viewport(&mut view, 200.0, 300.0);
    assert!(
        !has_text(&view),
        "previous-width layout must not be published at a new revision"
    );
    View::draw(
        &mut view,
        &mut Scene::new(),
        &workspace,
        &images,
        Affine::IDENTITY,
        true,
        (0.0, 0.0),
    );
    assert!(has_text(&view));
}

fn save_request(view: &mut NotepadView) -> u64 {
    view.request_save();
    view.take_requests()
        .into_iter()
        .find_map(|request| match request {
            NotepadRequest::Save { request_id, .. } => Some(request_id),
            _ => None,
        })
        .expect("save requested")
}

#[test]
fn repeated_saves_keep_latest_recovery_status_and_leave_editor_height_stable() {
    use koru_workspace_host::accessibility::{ControlPart, Scope, Slots};
    let mut view = loaded();
    View::set_viewport(&mut view, 800.0, 600.0);
    let workspace =
        Workspace::new(WorkspaceDoc::create(koru_core::WorkspaceId::new(), "test").unwrap());
    let images = ImageCache::new();
    let mut slots = Slots::default();
    let context = accessibility::Context {
        window: slots.window(),
        view: slots.view(),
        tab: 1,
        pane: Rect::new(0.0, 0.0, 800.0, 600.0),
        scope: Scope::Whole,
        active: true,
    };
    let mut first_height = None;
    let mut first_request = None;
    for index in 0..32 {
        type_text(&mut view, "x");
        let request = save_request(&mut view);
        first_request.get_or_insert(request);
        let name = format!(".koru-original-{index:02}.tmp");
        let path = DirectoryPath::from_path(std::path::Path::new(&name));
        assert!(view.apply_saved(request, format!("save-{index}"), vec![path.clone()]));
        assert_eq!(view.recovery_paths(), &[path]);
        View::draw(
            &mut view,
            &mut Scene::new(),
            &workspace,
            &images,
            Affine::IDENTITY,
            true,
            (0.0, 0.0),
        );
        let height = view.text_rect().h;
        assert!(
            height > 200.0,
            "repeated saves must leave the editor usable"
        );
        assert_eq!(
            height,
            *first_height.get_or_insert(height),
            "status height cannot grow with save count"
        );
        let semantics = view.semantics_at(&context);
        let recovery = semantics
            .children
            .iter()
            .find(|node| node.occurrence.part == ControlPart::new("recovery"))
            .unwrap();
        assert_eq!(
            recovery.label.as_deref(),
            Some(format!("{}\n{name}", label(koru_i18n::Key::DirectoryRecoveryFiles)).as_str())
        );
    }
    let latest = view.recovery_paths().to_vec();
    assert!(!view.apply_saved(first_request.unwrap(), "stale".into(), vec![]));
    assert_eq!(view.recovery_paths(), latest);
}

#[test]
fn latest_failed_operation_retains_all_its_paths_and_picker_cancel_keeps_them() {
    let mut view = loaded();
    type_text(&mut view, "first");
    let first = save_request(&mut view);
    let previous = DirectoryPath::from_path(std::path::Path::new("previous.tmp"));
    assert!(view.apply_saved(first, "first".into(), vec![previous]));
    type_text(&mut view, "second");
    let next = save_request(&mut view);
    let original = DirectoryPath::from_path(std::path::Path::new("latest-original.tmp"));
    let stage = DirectoryPath::from_path(std::path::Path::new("latest-stage.tmp"));
    assert!(view.apply_save_error(
        next,
        FileFailure::Other("write refused".into()),
        vec![original.clone(), stage.clone(), original.clone()]
    ));
    assert_eq!(view.recovery_paths(), &[original.clone(), stage.clone()]);
    let problem = view.problem().cloned();
    view.request_save_copy();
    let copy = view
        .take_requests()
        .into_iter()
        .find_map(|request| match request {
            NotepadRequest::SaveCopy { request_id, .. } => Some(request_id),
            _ => None,
        })
        .unwrap();
    assert!(view.apply_copy_result(copy, None, vec![]));
    assert_eq!(view.recovery_paths(), &[original, stage]);
    assert_eq!(view.problem(), problem.as_ref());
    assert!(view.is_dirty());
}

#[test]
fn recovery_location_changes_accessibility_revision_even_with_same_status() {
    use koru_workspace_host::accessibility::Revision;
    fn revision(view: &NotepadView) -> u64 {
        let mut revision = Revision::new();
        view.revise_accessibility(&mut revision);
        revision.finish()
    }
    let mut view = loaded();
    view.record_recovery(vec![DirectoryPath::from_path(std::path::Path::new(
        "first.tmp",
    ))]);
    let before = revision(&view);
    view.record_recovery(vec![DirectoryPath::from_path(std::path::Path::new(
        "other.tmp",
    ))]);
    assert_ne!(revision(&view), before);
}

// ---- The koru-file-status design: autosave, the quiet retry, banners ----

fn later(secs: f32) -> std::time::Instant {
    std::time::Instant::now() + std::time::Duration::from_secs_f32(secs)
}

fn saves(view: &mut NotepadView) -> Vec<(u64, String)> {
    view.take_requests()
        .into_iter()
        .filter_map(|r| match r {
            NotepadRequest::Save {
                request_id,
                expected_fingerprint,
                ..
            } => Some((request_id, expected_fingerprint)),
            _ => None,
        })
        .collect()
}

#[test]
fn an_edit_saves_itself_after_a_pause_and_typing_during_a_write_follows_it() {
    let mut view = loaded();
    type_text(&mut view, "a");
    assert!(
        view.wake_at().is_some(),
        "the window is told when to come back"
    );
    view.tick(std::time::Instant::now());
    assert!(saves(&mut view).is_empty(), "not on the keystroke");
    view.tick(later(1.5));
    let [(first, _)] = saves(&mut view)[..] else {
        panic!("one write after the pause")
    };
    assert_eq!(
        view.status_label(later(1.5)),
        None,
        "no label while it is quick"
    );
    assert_eq!(
        view.status_label(later(2.5)).map(|(t, _)| t),
        Some("Saving…"),
        "a slow write says so after half a second"
    );
    type_text(&mut view, "b");
    view.tick(later(3.0));
    assert!(saves(&mut view).is_empty(), "one write at a time");
    assert!(view.apply_saved(first, "first".into(), vec![]));
    assert!(view.is_dirty(), "the later typing is still to write");
    view.tick(later(3.0));
    assert_eq!(
        saves(&mut view).len(),
        1,
        "and goes out once the first lands"
    );
}

#[test]
fn a_failed_write_retries_quietly_once_then_says_why() {
    let mut view = loaded();
    type_text(&mut view, "edit");
    view.request_save();
    let [(first, _)] = saves(&mut view)[..] else {
        panic!()
    };
    assert!(view.apply_save_error(
        first,
        FileFailure::Other("Access is denied.".into()),
        vec![]
    ));
    assert_eq!(view.problem(), None, "no banner for the first failure");
    assert_eq!(
        view.status_label(later(0.0)),
        Some(("Not saved, retrying…", true))
    );
    view.tick(later(1.5));
    assert!(
        saves(&mut view).is_empty(),
        "the autosave waits for the retry"
    );
    view.tick(later(3.5));
    let [(second, _)] = saves(&mut view)[..] else {
        panic!("the retry")
    };
    assert!(view.apply_save_error(
        second,
        FileFailure::Other("Access is denied.".into()),
        vec![]
    ));
    assert_eq!(
        view.problem(),
        Some(&Problem::SaveFailed("Access is denied.".into()))
    );
    let banner = view.banner().unwrap();
    assert_eq!(banner.tone, status::Tone::Error);
    assert_eq!(banner.reason.as_deref(), Some("Access is denied."));
    assert_eq!(banner.actions, [Action::TryAgain, Action::SaveCopy]);
    assert!(!view.can_flush(), "a close asks now");
    view.action(Action::TryAgain);
    assert_eq!(view.problem(), None);
    assert_eq!(saves(&mut view).len(), 1);
}

#[test]
fn a_conflict_pauses_autosave_until_keep_mine_writes_over_the_disk() {
    let mut view = loaded();
    type_text(&mut view, "mine");
    view.request_save();
    let [(first, _)] = saves(&mut view)[..] else {
        panic!()
    };
    assert!(view.apply_save_error(first, FileFailure::ChangedOnDisk, vec![]));
    assert_eq!(view.problem(), Some(&Problem::Conflict));
    assert_eq!(
        view.status_label(later(0.0)),
        Some(("Changed outside Koru", true))
    );
    let banner = view.banner().unwrap();
    assert_eq!(banner.tone, status::Tone::Warning);
    assert_eq!(banner.actions, [Action::Reload, Action::KeepMine]);
    type_text(&mut view, " more");
    view.tick(later(5.0));
    assert!(saves(&mut view).is_empty(), "nothing is overwritten");

    view.action(Action::KeepMine);
    let ticket = read_ticket(&mut view);
    assert!(view.apply_read(ticket, file(b"theirs", "theirs")));
    assert_eq!(view.problem(), None);
    let [(_, expected)] = &saves(&mut view)[..] else {
        panic!("mine is written at once")
    };
    assert_eq!(expected, "theirs", "over the disk's version, knowingly");
}

#[test]
fn a_disconnected_tab_keeps_its_text_and_offers_a_copy() {
    let mut view = loaded();
    type_text(&mut view, "held");
    view.request_save();
    let [(first, _)] = saves(&mut view)[..] else {
        panic!()
    };
    assert!(view.apply_save_error(first, FileFailure::Unavailable("gone".into()), vec![]));
    let banner = view.banner().unwrap();
    assert_eq!(
        banner.title,
        "This tab is no longer connected to its file. Your edits are still here."
    );
    assert_eq!(
        banner.reason.as_deref(),
        Some("The file is unavailable: gone")
    );
    assert_eq!(banner.actions, [Action::SaveCopy, Action::TryAgain]);
    assert!(view.banner_text().unwrap().ends_with("unavailable: gone"));
    view.folder_removed(Some("Notes".into()));
    assert_eq!(
        view.banner().unwrap().reason.as_deref(),
        Some("The folder Notes was removed from the workspace.")
    );
    assert_eq!(view.banner().unwrap().actions, [Action::SaveCopy]);
    assert!(view.is_dirty());
}

#[test]
fn a_failure_with_nothing_to_say_has_no_reason_line() {
    let mut view = loaded();
    view.problem = Some(Problem::Broken(String::new()));
    let banner = view.banner().unwrap();
    assert_eq!(banner.reason, None);
    assert!(!view.enabled(Action::CopyDetails), "no details to copy");
}

/// **A search hit opens the file at its words**, as a document's hit does:
/// asked before the text is read, it lands once the text arrives — the
/// file's own spelling, whatever the case typed.
#[test]
fn a_search_hit_lands_on_its_words_once_the_text_is_read() {
    // A real text engine: selecting needs a laid-out line, and the font-less
    // one the other tests use lays out none.
    let fonted = || {
        NotepadView::loading_with_engine(
            loading().target().clone(),
            "note.txt".into(),
            TextEngine::new(),
        )
    };
    let mut view = fonted();
    view.land_on_text("feature flags");
    let ticket = read_ticket(&mut view);
    let text = "# Notes\n\nSee Feature Flags below.\n";
    assert!(view.apply_read(ticket, file(text.as_bytes(), "f")));
    let selected = view.buffer.as_ref().unwrap().editor.selection_range();
    let start = text.find("Feature Flags").unwrap();
    assert_eq!(selected, start..start + "Feature Flags".len());

    // Words the file does not hold leave it at the top.
    let mut view = fonted();
    view.land_on_text("absent");
    let ticket = read_ticket(&mut view);
    assert!(view.apply_read(ticket, file(b"nothing here", "f")));
    assert_eq!(view.buffer.as_ref().unwrap().editor.selection_range(), 0..0);
}

/// **Plain text is read where the page is, and set as the page is** (the
/// user, 2026-12-20: *Open as plain text* "should still follow the content
/// page width, font size and font family"). The text starts at the page
/// column's left edge and wraps inside it, at the document text size, in the
/// document body font — and the status line above it starts there too.
#[test]
fn plain_text_is_set_in_the_page_column_at_the_document_size() {
    let mut view = loaded();
    type_text(&mut view, &"a long line of plain text ".repeat(40));
    let workspace =
        Workspace::new(WorkspaceDoc::create(koru_core::WorkspaceId::new(), "test").unwrap());
    let images = ImageCache::new();
    let draw = |view: &mut NotepadView, width: f32| {
        View::set_viewport(view, width, 600.0);
        View::draw(
            view,
            &mut Scene::new(),
            &workspace,
            &images,
            Affine::IDENTITY,
            true,
            (0.0, 0.0),
        );
    };
    for width in [1600.0, 900.0] {
        draw(&mut view, width);
        let (x, column) = crate::result_document::ResultDocument::text_column(width);
        assert!(x > 12.0, "a wide pane leaves the page its margins");
        let rect = view.text_rect();
        let editor = &view.buffer.as_ref().unwrap().editor;
        assert_eq!(editor.layout_origin(rect).0, x, "at {width}");
        assert_eq!(editor.wrap_width(), Some(column), "wrapped at {width}");
        assert_eq!(view.chrome_column().0, x, "the status line starts there");
    }

    // The document's own size and font, not the app's.
    let (style, face) = view.plain_look.expect("set when drawn");
    assert_eq!(style.metrics.size, theme::doc_text_size());
    assert_eq!(face.0, theme::body_stack());
    assert_eq!(face.1, theme::body_font().weight());
}
