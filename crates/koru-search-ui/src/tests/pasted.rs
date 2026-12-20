// SPDX-License-Identifier: MPL-2.0

//! What is pasted into the Launcher and is no word to search for.

use koru_clipboard::{AttachmentPayload, PngBitmap};

use super::everywhere::everywhere;
use super::*;
use crate::pasted::PastedRow;
use crate::view::Press;

pub(crate) fn a_picture() -> Pasted {
    Pasted::Picture(PngBitmap {
        width: 4,
        height: 3,
        bytes: b"a picture".to_vec(),
    })
}

pub(crate) fn files(names: &[&str]) -> Pasted {
    Pasted::Files(names.iter().map(std::path::PathBuf::from).collect())
}

pub(crate) const LONG: &str = "## Launch plan\n\nFirst the site.\nThen the mail.";

fn holding(pasted: Pasted) -> LauncherSurface {
    let mut surface = in_app(LauncherFrame::Compact);
    surface.attach(pasted);
    surface
}

/// `Enter`, and what the host is asked for.
fn run(surface: &mut LauncherSurface) -> (PastedUse, String) {
    press(surface, NamedKey::Enter);
    match surface.take_action() {
        Some(LauncherAction::Pasted { into, note, .. }) => (into, note),
        other => panic!("not what was pasted: {other:?}"),
    }
}

#[test]
fn a_picture_starts_a_chat_and_a_file_is_saved() {
    for (pasted, rows) in [
        (
            a_picture(),
            vec![
                PastedRow::Chat,
                PastedRow::Document,
                PastedRow::Task,
                PastedRow::Files,
            ],
        ),
        (
            files(&["contract.pdf"]),
            vec![
                PastedRow::Files,
                PastedRow::Chat,
                PastedRow::Document,
                PastedRow::Task,
            ],
        ),
        (
            Pasted::Text(LONG.into()),
            vec![PastedRow::Chat, PastedRow::Document, PastedRow::Task],
        ),
    ] {
        let mut surface = holding(pasted);
        assert_eq!(surface.view_mode(), ViewMode::PastedAttachment);
        assert_eq!(surface.pasted_rows(), rows);
        assert_eq!(surface.current_stop(), Some(Stop::Pasted(rows[0])));
        for row in rows {
            assert!(is_drawn(&mut surface, Press::Stop(Stop::Pasted(row))));
        }
    }
}

/// An agent cannot open every file; the other rows are still there.
#[test]
fn a_file_no_agent_reads_offers_no_chat() {
    let surface = holding(files(&["movie.mkv", "notes.txt"]));
    assert!(!surface.pasted_rows().contains(&PastedRow::Chat));
    assert_eq!(surface.attached().unwrap().name(), "2 files");
}

/// **The words are a note**: nothing is searched for, and a date at the end
/// is read as it is for a typed task.
#[test]
fn what_is_typed_beside_it_is_a_note() {
    let mut surface = holding(a_picture());
    let asked = surface.request_seq;
    type_str(&mut surface, "fix the logo #tag tomorrow");
    assert_eq!(surface.request_seq, asked, "a note is no search");
    assert_eq!(surface.popover_mode(), None);
    assert_eq!(surface.view_mode(), ViewMode::PastedAttachment);

    let (into, note) = run(&mut surface);
    assert_eq!(into, PastedUse::Chat);
    assert_eq!(note, "fix the logo #tag tomorrow");

    surface.select(Stop::Pasted(PastedRow::Task));
    let (into, _) = run(&mut surface);
    let PastedUse::Task { title, due } = into else {
        panic!("not a task");
    };
    assert_eq!(title, "fix the logo #tag");
    assert!(due.is_some());
}

#[test]
fn without_a_note_it_is_called_after_what_it_is() {
    for (pasted, title) in [
        (a_picture(), "Pasted image"),
        (files(&["contract.pdf"]), "contract.pdf"),
        (Pasted::Text(LONG.into()), "Launch plan"),
    ] {
        let mut surface = holding(pasted);
        surface.select(Stop::Pasted(PastedRow::Document));
        let title = title.to_owned();
        assert_eq!(run(&mut surface).0, PastedUse::Document { title });
    }
}

/// The same chords as on the tiles and the Create rows.
#[test]
fn the_chords_act_on_what_was_pasted() {
    let mut surface = holding(a_picture());
    for (letter, row) in [
        ("c", PastedRow::Chat),
        ("d", PastedRow::Document),
        ("t", PastedRow::Task),
        ("f", PastedRow::Files),
    ] {
        assert!(chord(&mut surface, letter));
        let expected = surface.pasted_use(row);
        let Some(LauncherAction::Pasted { into, .. }) = surface.take_action() else {
            panic!("{letter} left the picture behind");
        };
        assert_eq!(into, expected);
    }
}

/// Text is no file, and with nothing held there is nothing to save.
#[test]
fn the_chord_for_files_is_free_where_no_row_has_it() {
    for mut surface in [
        holding(Pasted::Text(LONG.into())),
        in_app(LauncherFrame::Compact),
    ] {
        chord(&mut surface, "f");
        assert!(surface.take_action().is_none());
    }
}

/// **Taking it out asks the host for nothing**, and keeps the words.
#[test]
fn escape_the_cross_and_backspace_take_it_out() {
    type Way = fn(&mut LauncherSurface);
    let ways: [Way; 3] = [
        |surface| {
            press(surface, NamedKey::Escape);
        },
        |surface| {
            press(surface, NamedKey::Home);
            press(surface, NamedKey::Backspace);
        },
        |surface| {
            let (x, y) = middle_of(surface, Press::RemovePasted);
            surface.mouse_down(x, y, false);
        },
    ];
    for way in ways {
        let mut surface = holding(a_picture());
        type_str(&mut surface, "roof");
        way(&mut surface);
        assert!(surface.attached().is_none());
        assert!(surface.take_action().is_none());
        assert!(surface.take_window_request().is_none());
        assert_eq!(surface.query.raw_text(), "roof");
        assert_eq!(surface.view_mode(), ViewMode::Results);
    }
}

/// Backspace inside the note is for the note.
#[test]
fn backspace_in_the_note_edits_the_note() {
    let mut surface = holding(a_picture());
    type_str(&mut surface, "roof");
    press(&mut surface, NamedKey::Backspace);
    assert_eq!(surface.query.raw_text(), "roo");
    assert!(surface.attached().is_some());
}

#[test]
fn it_stays_until_the_host_is_done_with_it() {
    let mut surface = holding(a_picture());
    run(&mut surface);
    assert!(surface.attached().is_some(), "a save may still fail");
    surface.clear_words();
    assert!(surface.attached().is_none());
    assert_eq!(surface.view_mode(), ViewMode::Home);
}

#[test]
fn only_more_than_a_line_is_kept_out_of_the_box() {
    let mut surface = in_app(LauncherFrame::NewTab);
    assert!(!surface.paste_text("one line\n".into()));
    assert!(surface.attached().is_none());
    assert!(surface.paste_text("two\nlines".into()));
    surface.clear_words();
    assert!(surface.paste_text(LONG.into()));
    assert_eq!(**surface.attached().unwrap(), Pasted::Text(LONG.into()));
}

/// What the clipboard thread answers, and the words written before.
#[test]
fn the_clipboard_answer_is_held_and_the_words_become_its_note() {
    let mut surface = in_app(LauncherFrame::Compact);
    type_str(&mut surface, "roof");
    assert!(!surface.take_clipboard(Ok(AttachmentPayload::Empty)));
    assert!(surface.take_clipboard(Ok(AttachmentPayload::Files(vec!["plan.pdf".into()]))));
    assert_eq!(run(&mut surface), (PastedUse::Files, "roof".into()));

    let mut surface = in_app(LauncherFrame::Compact);
    surface.last_query = "roof".into();
    surface.offer_last_query();
    let failed = koru_clipboard::Error::new(koru_clipboard::ErrorCode::CorruptImage);
    assert!(surface.take_clipboard(Err(failed)));
    assert!(surface.warning_message().is_some());
    let Pasted::Picture(picture) = a_picture() else {
        unreachable!()
    };
    assert!(surface.take_clipboard(Ok(AttachmentPayload::Bitmap(picture))));
    assert!(surface.warning_message().is_none());
    assert_eq!(surface.note(), "", "an old search is no note");
}

/// The chip stands between the glass and the words, in the middle of the line,
/// and a click beside it is still a click into the words.
#[test]
fn the_chip_and_the_words_share_the_line() {
    for mut surface in [holding(a_picture()), everywhere().0] {
        surface.attach(files(&[
            "A contract with quite a long name, version seven.pdf",
        ]));
        type_str(&mut surface, "roof");
        surface.lay_out();
        let chip = surface.rect_of(elements::CHIP_KEY);
        let field = surface.query_rect();
        let cross = surface.rect_of(elements::REMOVE_KEY);
        assert!(chip.w > 40.0 && chip.x + chip.w <= field.x);
        assert!(field.w > 200.0);
        assert!((chip.y + chip.h * 0.5 - field.y - field.h * 0.5).abs() < 1.0);
        assert!(cross.x > chip.x && cross.x + cross.w <= chip.x + chip.w);
        surface.mouse_down(field.x + field.w - 4.0, field.y + field.h * 0.5, false);
        assert!(surface.attached().is_some());
        assert_eq!(surface.query.caret(), 4);
        surface.mouse_up();
        surface.mouse_down(field.x + 0.5, field.y + field.h * 0.5, false);
        assert_eq!(surface.query.caret(), 0);
    }
}
