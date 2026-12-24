// SPDX-License-Identifier: MPL-2.0

use super::*;

#[test]
fn unicode_hard_breaks_cannot_bypass_the_line_limit() {
    for separator in ['\u{000b}', '\u{000c}', '\u{0085}', '\u{2028}', '\u{2029}'] {
        let text = separator.to_string().repeat(MAX_EDIT_LINES);
        assert!(matches!(
            FileText::decode(text.as_bytes()),
            Err(TextError::TooManyLines { .. })
        ));
    }
    assert_eq!(logical_lines_in(&["a\u{2028}b\u{2029}c\r\nd"]), 4);
}

#[test]
fn opening_and_saving_preserves_every_byte() {
    for bytes in [
        b"".as_slice(),
        b"\xef\xbb\xbf",
        b" first \r\nsecond\nthird\rfourth\r\n\t ",
        b"\xef\xbb\xbf first \r\nsecond\nthird\rfourth\r\n\t ",
        "한글 e\u{301} 😀\r\nمرحبا\n".as_bytes(),
    ] {
        let file = FileText::decode(bytes).unwrap();
        assert_eq!(file.encode(file.text()).unwrap(), bytes);
    }
}

#[test]
fn editing_does_not_normalize_untouched_mixed_endings() {
    let file = FileText::decode(b"\xef\xbb\xbfalpha\r\nbeta\ngamma\r").unwrap();
    let current = file.text().replacen("beta", "changed", 1);
    assert_eq!(
        file.encode(&current).unwrap(),
        b"\xef\xbb\xbfalpha\r\nchanged\ngamma\r"
    );
    assert_eq!(
        file.encode(file.text()).unwrap(),
        b"\xef\xbb\xbfalpha\r\nbeta\ngamma\r"
    );
}

#[test]
fn new_enter_uses_the_first_existing_separator() {
    for (text, newline) in [
        ("no separator", "\n"),
        ("", "\n"),
        ("first\r\nsecond\n", "\r\n"),
        ("first\nsecond\r\n", "\n"),
        ("first\rsecond\r\n", "\r"),
    ] {
        assert_eq!(
            FileText::decode(text.as_bytes())
                .unwrap()
                .preferred_newline(),
            newline
        );
    }
}

#[test]
fn invalid_encoding_and_nul_are_not_editable() {
    assert_eq!(FileText::decode(&[0xff]), Err(TextError::InvalidUtf8));
    assert_eq!(FileText::decode(&[0xc3]), Err(TextError::InvalidUtf8));
    assert_eq!(FileText::decode(b"a\0b"), Err(TextError::NulByte));
    let file = FileText::decode(b"ok").unwrap();
    assert_eq!(file.encode("a\0b"), Err(TextError::NulByte));
    assert_eq!(
        file.validate_edit("ok", 0..2, "\0"),
        Err(TextError::NulByte)
    );
}

#[test]
fn byte_limit_includes_the_bom_and_utf8_bytes() {
    let text = "x".repeat(MAX_EDIT_BYTES);
    let file = FileText::decode(text.as_bytes()).unwrap();
    assert_eq!(file.encode(&text).unwrap().len(), MAX_EDIT_BYTES);
    assert_eq!(
        file.validate_edit(&text, text.len()..text.len(), "x"),
        Err(TextError::TooManyBytes {
            bytes: MAX_EDIT_BYTES + 1,
            limit: MAX_EDIT_BYTES
        })
    );
    let bom_file = FileText::decode(UTF8_BOM).unwrap();
    assert!(
        bom_file
            .encode(&"x".repeat(MAX_EDIT_BYTES - UTF8_BOM.len()))
            .is_ok()
    );
    assert_eq!(
        bom_file.encode(&"x".repeat(MAX_EDIT_BYTES - 2)),
        Err(TextError::TooManyBytes {
            bytes: MAX_EDIT_BYTES + 1,
            limit: MAX_EDIT_BYTES
        })
    );
    assert_eq!(
        file.encode(&"é".repeat(MAX_EDIT_BYTES / 2 + 1)),
        Err(TextError::TooManyBytes {
            bytes: MAX_EDIT_BYTES + 2,
            limit: MAX_EDIT_BYTES
        })
    );
    assert!(matches!(
        FileText::decode(&vec![b'x'; MAX_EDIT_BYTES + 1]),
        Err(TextError::TooManyBytes { .. })
    ));
}

#[test]
fn line_limit_counts_crlf_once_and_empty_last_lines() {
    assert_eq!(logical_lines_in(&[""]), 1);
    assert_eq!(logical_lines_in(&["a\r\nb\rc\nd"]), 4);
    assert_eq!(logical_lines_in(&["\r\n"]), 2);
    let file = FileText::decode(b"").unwrap();
    for separator in ["\r\n", "\r", "\n"] {
        let allowed = separator.repeat(MAX_EDIT_LINES - 1);
        assert!(file.encode(&allowed).is_ok());
        assert_eq!(
            file.validate_edit(&allowed, allowed.len()..allowed.len(), separator),
            Err(TextError::TooManyLines {
                lines: MAX_EDIT_LINES + 1,
                limit: MAX_EDIT_LINES
            })
        );
    }
}

#[test]
fn replacement_budget_accounts_for_removed_selection() {
    let file = FileText::decode(b"").unwrap();
    let full = "x".repeat(MAX_EDIT_BYTES);
    assert!(file.validate_edit(&full, 0..4, "😀").is_ok());
    assert!(matches!(
        file.validate_edit(&full, 0..3, "😀"),
        Err(TextError::TooManyBytes { .. })
    ));
    assert!(file.validate_edit(&full, 0..full.len(), "small").is_ok());
}

#[test]
fn line_budget_accounts_for_crlf_splice_boundaries() {
    let file = FileText::decode(b"").unwrap();
    let text = "\n".repeat(MAX_EDIT_LINES - 1);
    // Inserting CR before LF makes one CRLF, not another line.
    assert!(file.validate_edit(&text, 0..0, "\r").is_ok());
    let joined = format!("\r{}", "\n".repeat(MAX_EDIT_LINES - 1));
    // Splitting that CRLF adds a line and must be refused.
    assert_eq!(
        file.validate_edit(&joined, 1..1, "x"),
        Err(TextError::TooManyLines {
            lines: MAX_EDIT_LINES + 1,
            limit: MAX_EDIT_LINES
        })
    );
}

#[test]
// The backwards range is one of the cases under test.
#[allow(clippy::reversed_empty_ranges)]
fn ranges_must_be_ordered_in_bounds_and_at_utf8_boundaries() {
    let file = FileText::decode("a😀b".as_bytes()).unwrap();
    for range in [2..2, 1..3, 5..4, 0..7] {
        assert_eq!(
            file.validate_edit(file.text(), range, ""),
            Err(TextError::InvalidRange)
        );
    }
    assert!(file.validate_edit(file.text(), 1..5, "é").is_ok());
}

#[test]
fn validation_uses_current_text_not_the_original_buffer() {
    let file = FileText::decode(b"original").unwrap();
    let current = "x".repeat(MAX_EDIT_BYTES);
    assert!(matches!(
        file.validate_edit(&current, current.len()..current.len(), "x"),
        Err(TextError::TooManyBytes { .. })
    ));
    assert_eq!(file.text(), "original");
}

/// **Lines are counted across an edit's pieces** as across the text they
/// make: a CR and an LF either side of the splice are one separator.
#[test]
fn lines_are_counted_across_the_splice() {
    assert_eq!(logical_lines_in(&["a\r", "\nb"]), 2);
    assert_eq!(logical_lines_in(&["a\r", "", "\nb"]), 2);
    assert_eq!(logical_lines_in(&["a\n", "\rb"]), 3);
    assert_eq!(
        logical_lines_in(&["\u{0085}", "\u{2028}", "\u{2029}\u{000b}\u{000c}"]),
        6
    );
    let file = FileText::decode(b"a\rb").unwrap();
    // Deleting the "b" between them leaves "a\r" + "\n": still two lines.
    assert!(file.validate_edit("a\rb\nc", 2..3, "").is_ok());
    assert!(matches!(
        file.validate_edit("a", 1..1, "\0"),
        Err(TextError::NulByte)
    ));
}
