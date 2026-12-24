// SPDX-License-Identifier: MPL-2.0

use super::blocks::{Blocks, LONG_LINE, TARGET};
use super::*;
use koru_draw::geometry::Rect as Area;
use koru_keys::{NONE, PRIMARY};

fn area(text: &str) -> (BlockTextArea, TextEngine) {
    let mut engine = TextEngine::new();
    let mut area = BlockTextArea::new(&mut engine, theme::role::body());
    area.set_text(&mut engine, text);
    (area, engine)
}

fn press(area: &mut BlockTextArea, engine: &mut TextEngine, named: NamedKey, mods: ModifiersState) {
    area.key(engine, &Key::Named(named), None, mods);
}

fn typed(area: &mut BlockTextArea, engine: &mut TextEngine, text: &str) {
    for c in text.chars() {
        let s = c.to_string();
        area.key(engine, &Key::Character(s.as_str().into()), Some(&s), NONE);
    }
}

fn undo(area: &mut BlockTextArea, engine: &mut TextEngine, redo: bool) {
    let mods = if redo {
        PRIMARY | ModifiersState::SHIFT
    } else {
        PRIMARY
    };
    area.key(engine, &Key::Character("z".into()), Some("z"), mods);
}

const VIEW: Area = Area {
    x: 0.0,
    y: 0.0,
    w: 800.0,
    h: 600.0,
};

fn draw(area: &mut BlockTextArea, engine: &mut TextEngine) {
    let mut scene = Scene::new();
    area.draw(&mut scene, Affine::IDENTITY, engine, VIEW, None, true);
}

/// Lines of `width` bytes each ending in `sep`, numbered so no two match.
fn lines(count: usize, width: usize, sep: &str) -> String {
    (0..count)
        .map(|i| format!("{i:06} {}{sep}", "x".repeat(width.saturating_sub(7))))
        .collect()
}

/// **The blocks tile the text**: no gap, no overlap, each separator whole
/// and at a block's end, and the empty last line exactly when there is one.
fn assert_tiled(blocks: &Blocks) {
    let text = blocks.text.as_bytes();
    let list = &blocks.list;
    assert_eq!(list[0].start, 0);
    for pair in list.windows(2) {
        assert_eq!(pair[0].end(), pair[1].start, "blocks are contiguous");
    }
    let last = list.last().unwrap();
    assert_eq!(last.end(), text.len());
    assert_eq!(last.sep, 0, "the last block has no separator");
    for block in list {
        let separator = &text[block.text_end()..block.end()];
        assert!(
            matches!(separator, b"" | b"\n" | b"\r" | b"\r\n"),
            "{separator:?}"
        );
        if separator == b"\r" {
            assert_ne!(text.get(block.end()), Some(&b'\n'), "a CRLF is never split");
        }
        if block.sep == 0 && block.end() < text.len() {
            assert!(block.len >= TARGET / 2, "only a long line is cut softly");
        }
        assert!(block.len <= TARGET + LONG_LINE + 4, "{}", block.len);
    }
    let ends_with_separator = text.last().is_some_and(|b| *b == b'\n' || *b == b'\r');
    assert_eq!(
        last.len == 0,
        ends_with_separator || text.is_empty(),
        "the empty last line"
    );
}

#[test]
fn every_kind_of_text_is_tiled() {
    for text in [
        String::new(),
        "one line".into(),
        "ends\n".into(),
        "a\r\nb\rc\nd".into(),
        lines(4_000, 40, "\n"),
        lines(3_000, 50, "\r\n"),
        lines(2_000, 60, "\r"),
        "z".repeat(5 * LONG_LINE),
        format!("{}\n{}", "w ".repeat(3 * LONG_LINE), lines(100, 30, "\n")),
    ] {
        assert_tiled(&Blocks::new(&text, 20.0));
    }
}

/// **Any edit keeps the tiling**, and the text is the text a plain string
/// would hold after the same edits — CRs and LFs joined and split at block
/// edges included.
#[test]
fn edits_keep_the_tiling_and_the_text() {
    let mut text = lines(1_500, 30, "\r\n");
    let mut blocks = Blocks::new(&text, 20.0);
    let mut seed = 0x2545_f491_u64;
    let mut next = |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % bound.max(1) as u64) as usize
    };
    let pieces = ["", "\n", "\r", "\r\n", "abc", "\n\n", "line\r\nline", "é"];
    for _ in 0..2_000 {
        let mut start = next(text.len() + 1);
        while !text.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = (start + next(40)).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let with = pieces[next(pieces.len())];
        text.replace_range(start..end, with);
        blocks.replace(start..end, with);
        assert_eq!(blocks.text, text);
        assert_tiled(&blocks);
    }
}

/// **An edit lays out only the block it lands in**: every other block keeps
/// its layout, which is what makes a keystroke cost the same in any size of
/// file.
#[test]
fn typing_lays_out_one_block_whatever_the_size() {
    let (mut area, mut engine) = area(&lines(20_000, 50, "\n"));
    for i in 0..area.blocks.list.len() {
        area.lay(&mut engine, i);
    }
    assert!(area.blocks.list.len() > 100);
    let middle = area.blocks.text.len() / 2;
    assert!(area.select_byte_range(&mut engine, middle, middle));
    typed(&mut area, &mut engine, "q");
    let stale = area.blocks.list.iter().filter(|b| !b.fresh).count();
    assert!(stale <= 2, "{stale} blocks to lay out again");
}

/// **The caret walks across blocks** as it walks across lines: Right from
/// the end of a block is the next one's start, Left comes back, and walking
/// the whole text visits every character once.
#[test]
fn the_caret_walks_every_character_across_blocks() {
    let text = lines(600, 40, "\n");
    let (mut area, mut engine) = area(&text);
    assert!(area.blocks.list.len() > 2);
    let mut steps = 0;
    while area.caret() < text.len() {
        press(&mut area, &mut engine, NamedKey::ArrowRight, NONE);
        steps += 1;
        assert!(steps <= text.len(), "stuck at {}", area.caret());
    }
    assert_eq!(steps, text.len());
    let boundary = area.blocks.list[1].start;
    assert!(area.select_byte_range(&mut engine, boundary, boundary));
    press(&mut area, &mut engine, NamedKey::ArrowLeft, NONE);
    assert_eq!(area.caret(), boundary - 1, "back over the separator");
    press(&mut area, &mut engine, NamedKey::ArrowRight, NONE);
    assert_eq!(area.caret(), boundary);
}

#[test]
fn up_and_down_cross_blocks_in_the_same_column() {
    let text = lines(600, 40, "\n");
    let (mut area, mut engine) = area(&text);
    let boundary = area.blocks.list[1].start;
    // Five characters into the last line of the first block.
    let line_start = text[..boundary - 1].rfind('\n').map_or(0, |i| i + 1);
    assert!(area.select_byte_range(&mut engine, line_start + 5, line_start + 5));
    press(&mut area, &mut engine, NamedKey::ArrowDown, NONE);
    assert_eq!(area.caret(), boundary + 5);
    press(&mut area, &mut engine, NamedKey::ArrowUp, NONE);
    assert_eq!(area.caret(), line_start + 5);
    press(&mut area, &mut engine, NamedKey::End, PRIMARY);
    assert_eq!(area.caret(), text.len());
    press(
        &mut area,
        &mut engine,
        NamedKey::Home,
        PRIMARY | ModifiersState::SHIFT,
    );
    assert_eq!(area.selection(), (text.len(), 0));
}

/// **A long line is cut softly, and the cut is invisible to the caret**:
/// one Right is one character across it, and typing there edits the line.
#[test]
fn a_soft_cut_is_one_character_to_the_caret() {
    let text = "word ".repeat(LONG_LINE);
    let (mut area, mut engine) = area(&text);
    assert!(area.blocks.list.len() > 2);
    let cut = area.blocks.list[1].start;
    assert_eq!(area.blocks.list[0].sep, 0);
    assert!(area.select_byte_range(&mut engine, cut - 1, cut - 1));
    press(&mut area, &mut engine, NamedKey::ArrowRight, NONE);
    assert_eq!(area.caret(), cut);
    press(&mut area, &mut engine, NamedKey::ArrowRight, NONE);
    assert_eq!(area.caret(), cut + 1);
    press(&mut area, &mut engine, NamedKey::Backspace, NONE);
    press(&mut area, &mut engine, NamedKey::Backspace, NONE);
    assert_eq!(area.caret(), cut - 1);
    let mut expected = text.clone();
    expected.replace_range(cut - 1..cut + 1, "");
    assert_eq!(area.raw_text(), expected);
}

/// **CRLF is one character**: the caret never stands between its bytes,
/// and Backspace, Delete and the arrows take it whole.
#[test]
fn crlf_is_one_character() {
    let (mut area, mut engine) = area("a\r\nb");
    assert!(area.select_byte_range(&mut engine, 2, 2));
    assert_eq!(area.caret(), 1, "snapped before the pair");
    assert!(area.select_byte_range(&mut engine, 3, 3));
    press(&mut area, &mut engine, NamedKey::Backspace, NONE);
    assert_eq!(area.raw_text(), "ab");
    undo(&mut area, &mut engine, false);
    assert_eq!(area.raw_text(), "a\r\nb");
    assert_eq!(area.caret(), 3);
    press(&mut area, &mut engine, NamedKey::ArrowLeft, NONE);
    assert_eq!(area.caret(), 1);
    press(&mut area, &mut engine, NamedKey::Delete, NONE);
    assert_eq!(area.raw_text(), "ab");
}

/// **A run of typing is one undo step**, whitespace closes it, a run of
/// Backspace is another, and undo puts the caret back where it was.
#[test]
fn undo_takes_back_runs_of_typing_and_deleting() {
    let (mut area, mut engine) = area(&lines(2_000, 40, "\n"));
    let original = area.raw_text().to_owned();
    let middle = original.len() / 2;
    assert!(area.select_byte_range(&mut engine, middle, middle));
    typed(&mut area, &mut engine, "hello world");
    assert_eq!(area.history.steps(), 2, "\"hello \" and \"world\"");
    press(&mut area, &mut engine, NamedKey::Backspace, NONE);
    press(&mut area, &mut engine, NamedKey::Backspace, NONE);
    assert_eq!(area.history.steps(), 3);
    undo(&mut area, &mut engine, false);
    undo(&mut area, &mut engine, false);
    assert_eq!(&area.raw_text()[middle..middle + 6], "hello ");
    undo(&mut area, &mut engine, false);
    assert_eq!(area.raw_text(), original);
    assert_eq!(area.caret(), middle);
    undo(&mut area, &mut engine, true);
    assert_eq!(&area.raw_text()[middle..middle + 6], "hello ");
}

#[test]
fn undo_of_a_whole_replacement_restores_the_file() {
    let text = lines(5_000, 40, "\r\n");
    let (mut area, mut engine) = area(&text);
    let end = text.len();
    assert!(area.select_byte_range(&mut engine, 0, end));
    assert!(area.insert_text(&mut engine, "short"));
    assert_eq!(area.raw_text(), "short");
    undo(&mut area, &mut engine, false);
    assert_eq!(area.raw_text(), text);
    assert_eq!(area.selection(), (0, end));
    assert_tiled(&area.blocks);
}

/// **A dictation is provisional**: drawn, never authored, until committed
/// as one step; cancelled, it leaves the text and selection as they were.
#[test]
fn a_dictation_is_provisional_until_committed() {
    let mixed = "a\r\nb\nc\rd";
    let (mut area, mut engine) = area(mixed);
    assert!(area.select_byte_range(&mut engine, 3, 4));
    assert!(area.begin_composition(&mut engine));
    area.update_composition(&mut engine, "\u{6f22}");
    assert_eq!(area.raw_text(), mixed);
    assert_eq!(area.visible_text(), "a\r\n\u{6f22}\nc\rd");
    area.commit_composition(&mut engine, "\u{6f22}\u{5b57}");
    assert_eq!(area.raw_text(), "a\r\n\u{6f22}\u{5b57}\nc\rd");
    undo(&mut area, &mut engine, false);
    assert_eq!(area.raw_text(), mixed);
    assert_eq!(area.selection(), (3, 4));
    undo(&mut area, &mut engine, true);
    assert_eq!(area.raw_text(), "a\r\n\u{6f22}\u{5b57}\nc\rd");

    assert!(area.begin_composition(&mut engine));
    area.update_composition(&mut engine, "gone");
    area.cancel_composition(&mut engine);
    assert_eq!(area.visible_text(), area.raw_text());
}

#[test]
fn a_refused_edit_changes_nothing() {
    let (mut area, mut engine) = area("abc");
    area.set_edit_validator(Some(Box::new(|current, range, replacement| {
        current.len() - range.len() + replacement.len() <= 4
    })));
    assert!(area.insert_text(&mut engine, "d"));
    assert!(!area.insert_text(&mut engine, "e"));
    assert!(area.take_edit_rejected());
    assert_eq!(area.raw_text(), "dabc");
}

/// **Drawing lays out what shows, then the rest a little a frame**, and asks
/// for frames only until it is done.
#[test]
fn off_screen_blocks_are_laid_out_over_frames() {
    let (mut area, mut engine) = area(&lines(20_000, 50, "\n"));
    assert!(area.layout_pending());
    draw(&mut area, &mut engine);
    let mut frames = 1;
    while area.layout_pending() {
        draw(&mut area, &mut engine);
        frames += 1;
        assert!(frames < 10_000);
    }
    assert!(!area.layout_pending());
    assert!(area.blocks.list.iter().all(|b| b.fresh));
}

/// **What shows stays put while the blocks above it are measured**: their
/// estimated heights become real ones without moving the view's text.
#[test]
fn measuring_blocks_above_does_not_move_the_view() {
    let (mut area, mut engine) = area(&format!(
        "{}\n{}",
        "long ".repeat(4_000),
        lines(5_000, 30, "\n")
    ));
    draw(&mut area, &mut engine);
    area.scroll_by(40_000.0);
    draw(&mut area, &mut engine);
    let shown = |area: &mut BlockTextArea, engine: &mut TextEngine| {
        let (x, y) = area.layout_origin(VIEW);
        area.hit(engine, PAD - x + VIEW.x, PAD - y + VIEW.y + 30.0)
            .0
    };
    let before = shown(&mut area, &mut engine);
    while area.layout_pending() {
        draw(&mut area, &mut engine);
    }
    let after = shown(&mut area, &mut engine);
    let line = |at: usize| area.blocks.text[..at].matches('\n').count();
    assert!(
        line(before).abs_diff(line(after)) <= 1,
        "{before} -> {after}"
    );
}

#[test]
fn an_empty_file_has_a_caret_with_height() {
    let (mut area, mut engine) = area("");
    draw(&mut area, &mut engine);
    let caret = area.caret_rect_in(VIEW).expect("laid out");
    assert!(caret.h > 0.0);
    let (mut area, mut engine) = self::area("ends\n");
    let end = area.raw_text().len();
    assert!(area.select_byte_range(&mut engine, end, end));
    draw(&mut area, &mut engine);
    let last = area.caret_rect_in(VIEW).unwrap();
    assert!(area.select_byte_range(&mut engine, 0, 0));
    let first = area.caret_rect_in(VIEW).unwrap();
    assert!(last.y > first.y, "the empty last line is below the first");
}
