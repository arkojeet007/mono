// SPDX-License-Identifier: MPL-2.0

//! The `Import report` note an import leaves beside what it brought in.
//!
//! A reason that belongs to one source item (a note, a page) is listed under
//! that item's title, because the title is the one thing a person can search
//! for in the application the export came from:
//!
//! ```text
//! Notes from this import that were adjusted or could not be imported in full.
//! A reason about the file as a whole.
//!
//! Title of a note
//!   • Reason A
//!   • Reason B
//! Title of another note
//!   • Reason A
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use koru_core::node::{Heading, ListStyle, Node};
use koru_core::schema::Parent;

/// What one source could not bring in, in the order it was met.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Failed {
    /// Reasons about the source as a whole, or about an item with no title.
    general: Vec<String>,
    /// Each titled item with its reasons. Two items with the same title share
    /// one entry: the title is all the reader has to tell them apart by.
    items: Vec<(String, Vec<String>)>,
}

impl Failed {
    pub(crate) fn push(&mut self, subject: Option<&str>, reason: String) {
        let subject = subject.map(str::trim).filter(|subject| !subject.is_empty());
        let Some(subject) = subject else {
            self.general.push(reason);
            return;
        };
        match self.items.iter_mut().find(|(title, _)| title == subject) {
            Some((_, reasons)) => reasons.push(reason),
            None => self.items.push((subject.to_owned(), vec![reason])),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.general.is_empty() && self.items.is_empty()
    }

    /// Every reason as one line, an item's prefixed with its title. For the
    /// message of an import that brought in nothing, which has no note to
    /// lay them out in.
    pub(crate) fn lines(&self) -> Vec<String> {
        let mut lines = self.general.clone();
        for (title, reasons) in &self.items {
            lines.extend(reasons.iter().map(|reason| format!("{title}: {reason}")));
        }
        lines
    }
}

/// One line per distinct reason, in first-seen order. A reason met more than
/// once says how often (`×3`), so forty missing attachments in one note are
/// one line and not forty.
fn counted(reasons: &[String]) -> Vec<String> {
    let mut distinct: Vec<(&str, usize)> = Vec::new();
    for reason in reasons
        .iter()
        .flat_map(|reason| reason.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        match distinct.iter_mut().find(|(seen, _)| *seen == reason) {
            Some((_, count)) => *count += 1,
            None => distinct.push((reason, 1)),
        }
    }
    distinct
        .into_iter()
        .map(|(reason, count)| match count {
            1 => reason.to_owned(),
            count => format!("{reason} (×{count})"),
        })
        .collect()
}

/// High-level counts shown at the top of an `Import report` note.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ImportReportSummary {
    pub notes_imported: usize,
    pub attachments_stored: usize,
    pub already_known: usize,
}

#[cfg(test)]
pub(crate) fn document(
    workspace: koru_store_core::ids::WorkspaceId,
    parent: koru_store_core::ids::DocumentId,
    source: &Path,
    intro: &str,
    failed: &Failed,
) -> Result<koru_import::ImportedDocument, String> {
    document_with_summary(workspace, parent, source, intro, failed, None)
}

pub(crate) fn document_with_summary(
    workspace: koru_store_core::ids::WorkspaceId,
    parent: koru_store_core::ids::DocumentId,
    source: &Path,
    intro: &str,
    failed: &Failed,
    summary: Option<&ImportReportSummary>,
) -> Result<koru_import::ImportedDocument, String> {
    let text = |error: koru_core::node::ShapeError| error.to_string();
    let mut doc = koru_core::WorkspaceDoc::create(
        koru_core::WorkspaceId::from_uuid(workspace.as_uuid()),
        "Import report",
    )
    .map_err(|error| error.to_string())?;
    let root = doc
        .insert(Parent::Root, Node::document("Import report").map_err(text)?)
        .map_err(|error| error.to_string())?;
    if let Some(summary) = summary {
        let list = doc
            .insert(Parent::Node(root), Node::list_block().map_err(text)?)
            .map_err(|error| error.to_string())?;
        doc.set_list_style(list, Some(ListStyle::Bullet))
            .map_err(|error| error.to_string())?;
        doc.insert(
            Parent::Node(list),
            Node::paragraph(format!("Notes imported: {}", summary.notes_imported)).map_err(text)?,
        )
        .map_err(|error| error.to_string())?;
        if summary.attachments_stored > 0 {
            doc.insert(
                Parent::Node(list),
                Node::paragraph(format!(
                    "Attachments stored: {}",
                    summary.attachments_stored
                ))
                .map_err(text)?,
            )
            .map_err(|error| error.to_string())?;
        }
        if summary.already_known > 0 {
            doc.insert(
                Parent::Node(list),
                Node::paragraph(format!(
                    "Already in this workspace (skipped): {}",
                    summary.already_known
                ))
                .map_err(text)?,
            )
            .map_err(|error| error.to_string())?;
        }
    }
    if failed.is_empty() {
        doc.insert(
            Parent::Node(root),
            Node::paragraph("All items from this import were brought in cleanly.").map_err(text)?,
        )
        .map_err(|error| error.to_string())?;
    } else {
        doc.insert(Parent::Node(root), Node::paragraph(intro).map_err(text)?)
            .map_err(|error| error.to_string())?;
    }
    for line in counted(&failed.general) {
        doc.insert(Parent::Node(root), Node::paragraph(line).map_err(text)?)
            .map_err(|error| error.to_string())?;
    }
    for (title, reasons) in &failed.items {
        // A title is one line in its source too, but it came from a file.
        let title = title.replace(['\n', '\r'], " ");
        let heading = doc
            .insert(Parent::Node(root), Node::paragraph(title).map_err(text)?)
            .map_err(|error| error.to_string())?;
        doc.set_heading(heading, Some(Heading::H3))
            .map_err(|error| error.to_string())?;
        let list = doc
            .insert(Parent::Node(root), Node::list_block().map_err(text)?)
            .map_err(|error| error.to_string())?;
        doc.set_list_style(list, Some(ListStyle::Bullet))
            .map_err(|error| error.to_string())?;
        for line in counted(reasons) {
            doc.insert(Parent::Node(list), Node::paragraph(line).map_err(text)?)
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(koru_import::ImportedDocument {
        id: koru_store_core::ids::DocumentId::new(),
        source: source.to_path_buf(),
        title: "Import report".into(),
        kind: koru_core::explore::KIND_DOCUMENT.into(),
        mime: None,
        parent: Some(parent),
        trashed: false,
        trashed_at: None,
        snapshot: doc.export_snapshot().map_err(|error| error.to_string())?,
    })
}

/// One `Import report` note per source, each under the container that source made.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn documents(
    workspace: koru_store_core::ids::WorkspaceId,
    fallback_parent: koru_store_core::ids::DocumentId,
    source_roots: &BTreeMap<PathBuf, koru_core::DocumentId>,
    failed: BTreeMap<PathBuf, Failed>,
    lang: koru_i18n::Lang,
) -> Vec<Result<koru_import::ImportedDocument, String>> {
    documents_with_summary(
        workspace,
        fallback_parent,
        source_roots,
        failed,
        &BTreeMap::new(),
        false,
        lang,
    )
}

/// One `Import report` note per source. When `include_clean_sources` is true,
/// every source in `source_roots` gets a report summarizing what was imported
/// even when there were no warnings or failures.
pub(crate) fn documents_with_summary(
    workspace: koru_store_core::ids::WorkspaceId,
    fallback_parent: koru_store_core::ids::DocumentId,
    source_roots: &BTreeMap<PathBuf, koru_core::DocumentId>,
    mut failed: BTreeMap<PathBuf, Failed>,
    summaries: &BTreeMap<PathBuf, ImportReportSummary>,
    include_clean_sources: bool,
    lang: koru_i18n::Lang,
) -> Vec<Result<koru_import::ImportedDocument, String>> {
    let intro = koru_i18n::t(lang, koru_i18n::Key::ImportFailedIntro);
    if include_clean_sources {
        for source in source_roots.keys() {
            failed.entry(source.clone()).or_default();
        }
    }
    failed
        .into_iter()
        .map(|(source, failed)| {
            let parent = source_roots
                .get(&source)
                .copied()
                .map(|id| koru_store_core::ids::DocumentId::from_uuid(id.as_uuid()))
                .unwrap_or(fallback_parent);
            document_with_summary(
                workspace,
                parent,
                &source,
                intro,
                &failed,
                summaries.get(&source),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The note's rows as text, an item's reasons indented under its title.
    fn rows(imported: &koru_import::ImportedDocument) -> Vec<String> {
        let doc = koru_core::WorkspaceDoc::from_snapshot(&imported.snapshot).unwrap();
        let root = doc.children(Parent::Root).unwrap()[0];
        assert_eq!(
            doc.read(root).unwrap().content.as_text(),
            Some("Import report")
        );
        let mut rows = Vec::new();
        for id in doc.children(Parent::Node(root)).unwrap() {
            let node = doc.read(id).unwrap();
            if node.kind == koru_core::node::Kind::ListBlock {
                assert_eq!(node.meta.list_style, Some(ListStyle::Bullet));
                for item in doc.children(Parent::Node(id)).unwrap() {
                    let item = doc.read(item).unwrap();
                    rows.push(format!("- {}", item.content.as_text().unwrap()));
                }
            } else if node.meta.heading == Some(Heading::H3) {
                rows.push(format!("# {}", node.content.as_text().unwrap()));
            } else {
                rows.push(node.content.as_text().unwrap().to_owned());
            }
        }
        rows
    }

    fn intro() -> &'static str {
        koru_i18n::t(koru_i18n::Lang::En, koru_i18n::Key::ImportFailedIntro)
    }

    #[test]
    fn reasons_are_listed_under_the_title_of_their_note() {
        let mut failed = Failed::default();
        failed.push(Some("Smart Shades"), "Failed A".into());
        failed.push(None, "The export ended early.".into());
        failed.push(Some("Frozen Foods"), "Failed A".into());
        failed.push(Some("Smart Shades"), "Failed B".into());
        let imported = document_with_summary(
            koru_store_core::ids::WorkspaceId::new(),
            koru_store_core::ids::DocumentId::new(),
            Path::new("INFA.enex"),
            intro(),
            &failed,
            None,
        )
        .unwrap();

        assert_eq!(
            rows(&imported),
            [
                "Notes from this import that were adjusted or could not be imported in full.",
                "The export ended early.",
                "# Smart Shades",
                "- Failed A",
                "- Failed B",
                "# Frozen Foods",
                "- Failed A",
            ]
        );
    }

    #[test]
    fn a_reason_met_again_in_one_note_is_one_line_with_its_count() {
        let mut failed = Failed::default();
        for _ in 0..3 {
            failed.push(Some("Clipped page"), "An attachment was missing.".into());
        }
        failed.push(Some("Clipped page"), "Merged cells were flattened.".into());
        failed.push(Some("  "), "No title to list it under.".into());
        let imported = document_with_summary(
            koru_store_core::ids::WorkspaceId::new(),
            koru_store_core::ids::DocumentId::new(),
            Path::new("INFA.enex"),
            intro(),
            &failed,
            None,
        )
        .unwrap();

        assert_eq!(
            rows(&imported)[1..],
            [
                "No title to list it under.",
                "# Clipped page",
                "- An attachment was missing. (×3)",
                "- Merged cells were flattened.",
            ]
        );
        assert_eq!(
            failed.lines()[1],
            "Clipped page: An attachment was missing."
        );
    }

    #[test]
    fn a_reason_without_a_note_keeps_each_of_its_lines() {
        let parent = koru_store_core::ids::DocumentId::new();
        let mut failed = Failed::default();
        failed.push(None, "Notebook.one: page 3 could not be decoded".into());
        failed.push(
            None,
            "Archive.one: attachment missing\nsecond detail".into(),
        );
        let imported = document_with_summary(
            koru_store_core::ids::WorkspaceId::new(),
            parent,
            Path::new("Notebook.one"),
            intro(),
            &failed,
            None,
        )
        .unwrap();

        assert_eq!(imported.title, "Import report");
        assert_eq!(imported.parent, Some(parent));
        assert_eq!(
            rows(&imported),
            [
                "Notes from this import that were adjusted or could not be imported in full.",
                "Notebook.one: page 3 could not be decoded",
                "Archive.one: attachment missing",
                "second detail",
            ]
        );
    }

    #[test]
    fn there_is_one_failed_note_per_source_container() {
        let workspace = koru_store_core::ids::WorkspaceId::new();
        let fallback = koru_store_core::ids::DocumentId::new();
        let a = koru_core::DocumentId::new();
        let b = koru_core::DocumentId::new();
        let roots = BTreeMap::from([(PathBuf::from("a.enex"), a), (PathBuf::from("b.enex"), b)]);
        let mut first = Failed::default();
        first.push(None, "first".into());
        let mut second = Failed::default();
        second.push(None, "second".into());
        let groups = BTreeMap::from([
            (PathBuf::from("a.enex"), first),
            (PathBuf::from("b.enex"), second),
        ]);
        let failed = documents(workspace, fallback, &roots, groups, koru_i18n::Lang::En)
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();

        assert_eq!(failed.len(), 2);
        assert_eq!(failed[0].source, PathBuf::from("a.enex"));
        assert_eq!(
            failed[0].parent,
            Some(koru_store_core::ids::DocumentId::from_uuid(a.as_uuid()))
        );
        assert_eq!(failed[1].source, PathBuf::from("b.enex"));
        assert_eq!(
            failed[1].parent,
            Some(koru_store_core::ids::DocumentId::from_uuid(b.as_uuid()))
        );
    }
}
