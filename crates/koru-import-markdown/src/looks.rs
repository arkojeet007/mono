// SPDX-License-Identifier: MPL-2.0

//! Whether plain text was written as Markdown.

/// Conservative compatibility gate for producers that expose Markdown as
/// plain text only. One structural construct or two inline constructs keep an
/// ordinary asterisk in prose from changing paste behavior.
pub fn looks_like_markdown(text: &str) -> bool {
    let mut structural = 0_u8;
    let mut inline = 0_u8;
    let mut in_fence = false;
    for line in text.lines() {
        let line = line.trim_start();
        if line.starts_with("```") || line.starts_with("~~~") {
            in_fence = !in_fence;
            structural = structural.saturating_add(2);
        }
        if line.starts_with('#') && {
            let count = line.chars().take_while(|ch| *ch == '#').count();
            (1..=6).contains(&count) && line.as_bytes().get(count) == Some(&b' ')
        } {
            structural = structural.saturating_add(2);
        }
        if line.starts_with("> ")
            || line.starts_with("- ")
            || line.starts_with("* ")
            || line.starts_with("+ ")
            || ordered_list_prefix(line)
        {
            structural = structural.saturating_add(2);
        }
        if reference_definition(line) || markdown_link_syntax(line) || table_delimiter_line(line) {
            structural = structural.saturating_add(2);
        }
        inline = inline.saturating_add((line.matches("**").count() >= 2) as u8);
        inline = inline.saturating_add((line.matches("__").count() >= 2) as u8);
        inline = inline.saturating_add((line.matches('`').count() >= 2) as u8);
        inline = inline.saturating_add((line.matches("~~").count() >= 2) as u8);
    }
    structural >= 2 || inline >= 2 || (structural >= 1 && inline >= 1) || in_fence
}

fn table_delimiter_line(line: &str) -> bool {
    let cells: Vec<_> = line.trim().trim_matches('|').split('|').collect();
    cells.len() >= 2
        && cells.iter().all(|cell| {
            let dashes = cell.trim().trim_matches(':');
            !dashes.is_empty() && dashes.bytes().all(|byte| byte == b'-')
        })
}

fn ordered_list_prefix(line: &str) -> bool {
    let digits = line
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    digits > 0
        && matches!(line.as_bytes().get(digits), Some(b'.' | b')'))
        && line.as_bytes().get(digits + 1) == Some(&b' ')
}

fn markdown_link_syntax(line: &str) -> bool {
    line.find('[').is_some_and(|open| {
        line[open + 1..]
            .find(']')
            .is_some_and(|close| matches!(line.as_bytes().get(open + close + 2), Some(b'(' | b'[')))
    })
}

fn reference_definition(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with('[')
        && line
            .find("]: ")
            .or_else(|| line.find("]:"))
            .is_some_and(|close| close > 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conservative_detection_needs_real_markdown_evidence() {
        assert!(!looks_like_markdown("ordinary prose * with punctuation"));
        assert!(!looks_like_markdown("one **bold** phrase"));
        assert!(looks_like_markdown("# Heading"));
        assert!(looks_like_markdown("See [Koru](https://example.com)."));
        assert!(looks_like_markdown("**one** and `two`"));
        assert!(looks_like_markdown("[1]: https://example.com \"Source\""));
        assert!(looks_like_markdown("| --- | ---: |"));
    }
}
