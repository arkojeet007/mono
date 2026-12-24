// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_keys::{NONE, PRIMARY};

#[test]
fn typography_refresh_preserves_authored_text_and_undo() {
    let (mut a, mut e) = area("before", 100);
    assert!(a.insert_text(&mut e, " after"));
    let current = a.raw_text().to_owned();
    a.set_style(theme::role::hint());
    a.prepare(&mut e, 800.0);
    assert_eq!(a.raw_text(), current);
    undo(&mut a, &mut e, false);
    assert_eq!(a.raw_text(), "before");
    undo(&mut a, &mut e, true);
    assert_eq!(a.raw_text(), current);
}

#[test]
fn viewport_origin_includes_padding_and_manual_scroll() {
    let (mut a, _e) = area("", 100);
    let rect = koru_draw::geometry::Rect::new(25.0, 50.0, 800.0, 600.0);
    let before = a.layout_origin(rect);
    a.scroll_by(30.0);
    let after = a.layout_origin(rect);
    assert_eq!(before.0, rect.x + PAD);
    assert_eq!(before.1, rect.y + PAD);
    assert_eq!(after, (before.0, before.1 - 30.0));
}

#[test]
fn unchanged_width_does_not_rebuild_the_layout() {
    let (mut a, mut e) = area("line one\nline two", 100);
    a.prepare(&mut e, 800.0);
    let generation = a.field.editor.generation();
    a.prepare(&mut e, 800.0);
    assert_eq!(a.field.editor.generation(), generation);
    a.prepare(&mut e, 400.0);
    assert_ne!(a.field.editor.generation(), generation);
}

// No system-font discovery or font-file reads in these boundary tests. The
// opt-in example probe exercises the real bundled/system fonts separately.
fn area(text: &str, limit: usize) -> (TextArea, TextEngine) {
    let mut engine = TextEngine::from_font_cx(parley::FontContext {
        collection: parley::fontique::Collection::new(parley::fontique::CollectionOptions {
            system_fonts: false,
            ..Default::default()
        }),
        source_cache: Default::default(),
    });
    let mut area = TextArea::new(&mut engine, theme::role::body());
    area.set_text(&mut engine, text);
    area.set_edit_validator(Some(byte_limit(limit)));
    (area, engine)
}

fn byte_limit(limit: usize) -> EditValidator {
    Box::new(move |current, range, inserted| {
        current.len() - range.len() + inserted.len() <= limit && !inserted.contains('\0')
    })
}

fn undo(area: &mut TextArea, engine: &mut TextEngine, redo: bool) {
    area.key(
        engine,
        &Key::Character("z".into()),
        Some("z"),
        if redo {
            PRIMARY | ModifiersState::SHIFT
        } else {
            PRIMARY
        },
    );
}

#[test]
fn refused_insertions_preserve_text_selection_and_undo() {
    let (mut a, mut e) = area("ab", 3);
    assert!(a.insert_text(&mut e, "c"));
    let selection = a.selection_range();
    assert!(!a.insert_text(&mut e, "overflow"));
    assert_eq!(a.raw_text(), "abc");
    assert_eq!(a.selection_range(), selection);
    assert!(a.take_edit_rejected());
    assert!(!a.take_edit_rejected());
    undo(&mut a, &mut e, false);
    assert_eq!(a.raw_text(), "ab");
    undo(&mut a, &mut e, true);
    assert_eq!(a.raw_text(), "abc");
    assert!(a.field.accepts_edit(0..3, "xy"));
}

#[test]
fn typing_space_enter_and_plain_tab_obey_the_same_gate() {
    let (mut a, mut e) = area("ab", 2);
    a.set_multiline_navigation(true);
    for key in [NamedKey::Space, NamedKey::Enter, NamedKey::Tab] {
        a.key(&mut e, &Key::Named(key), None, NONE);
        assert!(a.take_edit_rejected(), "{key:?}");
        assert_eq!(a.raw_text(), "ab");
    }
    a.key(&mut e, &Key::Character("x".into()), Some("x"), NONE);
    assert!(a.take_edit_rejected());
    assert_eq!(a.raw_text(), "ab");
    assert!(!a.insert_text(&mut e, "\0"));
}

#[test]
fn final_composition_is_bounded_and_preserves_prior_undo() {
    let (mut a, mut e) = area("a", 4);
    a.insert_text(&mut e, "b");
    a.begin_composition(&mut e);
    a.update_composition(&mut e, "cd");
    assert_eq!(a.raw_text(), "ab", "provisional text is not authored");
    a.update_composition(&mut e, "too large");
    assert!(a.take_edit_rejected());
    a.commit_composition(&mut e, "too large");
    assert!(a.take_edit_rejected());
    assert_eq!(a.raw_text(), "ab");
    assert!(!a.is_composing());
    undo(&mut a, &mut e, false);
    assert_eq!(a.raw_text(), "a");
}

#[test]
fn native_ime_validates_against_authored_text_and_preserves_undo() {
    use winit::event::Ime;

    let (mut a, mut e) = area("ab", 5);
    assert!(a.insert_text(&mut e, "c"));
    let selection = 3..3;
    assert_eq!(a.selection_range(), selection);

    assert!(
        a.field
            .ime(&mut e, &Ime::Preedit("xy".into(), Some((2, 2))))
    );
    assert_eq!(a.field.editor.raw_text(), "abcxy");
    assert_eq!(a.raw_text(), "abc");
    assert!(!a.take_edit_rejected());

    assert!(a.field.ime(&mut e, &Ime::Preedit("xyz".into(), None)));
    assert!(a.take_edit_rejected());
    assert_eq!(a.field.editor.raw_text(), "abcxy");

    assert!(a.field.ime(&mut e, &Ime::Commit("xyz".into())));
    assert!(a.take_edit_rejected());
    assert!(!a.is_composing());
    assert_eq!(a.raw_text(), "abc");
    assert_eq!(a.selection_range(), selection);

    assert!(a.field.ime(&mut e, &Ime::Preedit("xy".into(), None)));
    // The displayed text is already at the limit. The new commit fits
    // because it replaces the preedit and is measured from the original.
    assert!(a.field.ime(&mut e, &Ime::Commit("uv".into())));
    assert!(!a.take_edit_rejected());
    assert_eq!(a.raw_text(), "abcuv");
    undo(&mut a, &mut e, false);
    assert_eq!(a.raw_text(), "abc");
    assert_eq!(a.selection_range(), selection);
    undo(&mut a, &mut e, false);
    assert_eq!(a.raw_text(), "ab");
}

#[test]
fn refused_redo_keeps_history_for_a_later_allowed_redo() {
    let (mut a, mut e) = area("ab", 3);
    a.insert_text(&mut e, "c");
    undo(&mut a, &mut e, false);
    a.set_edit_validator(Some(byte_limit(2)));
    undo(&mut a, &mut e, true);
    assert_eq!(a.raw_text(), "ab");
    assert!(a.take_edit_rejected());
    a.set_edit_validator(Some(byte_limit(3)));
    undo(&mut a, &mut e, true);
    assert_eq!(a.raw_text(), "abc");
}

#[test]
fn raw_separators_survive_load_insert_undo_and_redo() {
    let original = "a\r\nb\nc\rd";
    let (mut a, mut e) = area(original, 100);
    assert_eq!(a.raw_text(), original);
    a.insert_text(&mut e, "B");
    assert_eq!(a.raw_text(), "a\r\nb\nc\rdB");
    undo(&mut a, &mut e, false);
    assert_eq!(a.raw_text(), original);
    undo(&mut a, &mut e, true);
    assert_eq!(a.raw_text(), "a\r\nb\nc\rdB");
    a.set_newline("\r\n");
    a.insert_newline(&mut e);
    assert_eq!(a.raw_text(), "a\r\nb\nc\rdB\r\n");
}

#[test]
fn invalid_utf8_selection_leaves_the_existing_selection() {
    let (mut a, mut e) = area("a😀b", 100);
    let selection = a.selection_range();
    assert!(!a.select_byte_range(&mut e, 2, 3));
    assert!(!a.select_byte_range(&mut e, 0, 100));
    assert_eq!(a.selection_range(), selection);
}

#[test]
fn navigation_is_opt_in_and_plain_tab_is_not_ctrl_i() {
    let (mut a, mut e) = area("a\nb", 100);
    assert_eq!(
        a.key(&mut e, &Key::Named(NamedKey::ArrowUp), None, NONE),
        Typed::Passed
    );
    a.set_multiline_navigation(true);
    assert_eq!(
        a.key(&mut e, &Key::Named(NamedKey::ArrowUp), None, NONE),
        Typed::Handled
    );
    a.key(&mut e, &Key::Named(NamedKey::Tab), None, PRIMARY);
    assert_eq!(a.raw_text(), "a\nb");
}
