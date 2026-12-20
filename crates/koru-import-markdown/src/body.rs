// SPDX-License-Identifier: MPL-2.0

//! Pasted text as rows of a document that exists already.

use koru_core::NodeId;
use koru_core::node::Node;
use koru_core::schema::{Parent, WorkspaceDoc};
use koru_import::{ImportError, NoProgress};

use crate::{import_failed, insert_blocks, looks_like_markdown, parse_body};

/// Write `text` at the end of `parent`: as Markdown when it was written as
/// that, else one row per line. **Nothing but the text is read**: a picture it
/// names stays a link, so pasted words cannot pull in a file of this computer.
pub fn insert_pasted(
    doc: &mut WorkspaceDoc,
    parent: NodeId,
    text: &str,
) -> Result<(), ImportError> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if looks_like_markdown(&text) {
        return insert_blocks(doc, parent, parse_body(&text), None, &NoProgress);
    }
    for line in text.trim_matches('\n').split('\n') {
        doc.insert(
            Parent::Node(parent),
            Node::paragraph(line.trim_end()).map_err(import_failed)?,
        )
        .map_err(import_failed)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use koru_core::Kind;

    fn rows(text: &str) -> Vec<(Kind, String)> {
        let mut doc = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "page").unwrap();
        let root = doc
            .insert(Parent::Root, Node::document("page").unwrap())
            .unwrap();
        insert_pasted(&mut doc, root, text).unwrap();
        doc.children(Parent::Node(root))
            .unwrap()
            .into_iter()
            .map(|row| {
                let row = doc.read(row).unwrap();
                let words = row.content.as_text().unwrap_or_default().to_owned();
                (row.kind, words)
            })
            .collect()
    }

    #[test]
    fn plain_lines_stay_lines() {
        let words: Vec<String> = rows("one\r\ntwo\n\nthree\n")
            .into_iter()
            .map(|(_, words)| words)
            .collect();
        assert_eq!(words, ["one", "two", "", "three"]);
    }

    #[test]
    fn markdown_becomes_what_it_says() {
        let rows = rows("# Plan\n\nFirst\nline\n\n- one\n- two\n");
        assert_eq!(rows[0].1, "Plan");
        assert_eq!(rows[1].1, "First line");
        assert_eq!(rows[2].0, Kind::ListBlock);
        assert_eq!(rows.len(), 3);
    }

    /// Words from anywhere may name a file that is here.
    #[test]
    fn a_picture_in_the_text_is_never_read_from_this_computer() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("secret.png");
        std::fs::write(&path, b"not for pasting").unwrap();
        let rows = rows(&format!(
            "# Plan\n\n![a picture]({})\n",
            path.to_string_lossy().replace('\\', "/")
        ));
        assert!(rows.iter().all(|(kind, _)| *kind == Kind::Paragraph));
    }
}
