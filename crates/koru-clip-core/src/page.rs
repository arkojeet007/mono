// SPDX-License-Identifier: MPL-2.0

//! The two pages a save may publish: the clip, and its Web clips page.

use std::collections::BTreeMap;

use koru_core::ids::{DocumentId, WorkspaceId, web_clips_document_id};
use koru_core::schema::{WorkspaceDoc, genesis_root_id};

use crate::assembly::Capture;
use crate::contract::Kind;

/// The kind token every clip and Web clips page is listed with: each is an
/// ordinary page (TECHNICAL §7).
pub const PAGE_KIND: &str = "page";

/// A page ready to publish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub id: DocumentId,
    pub title: String,
    pub snapshot: Vec<u8>,
}

/// The clip's page, and what became of its pictures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub page: Page,
    /// The pictures the article had: the count the page gave in `begin`,
    /// or the references the Markdown made if that is more.
    pub pictures_total: u32,
    /// How many were not kept. In slice 1, every one (D29).
    pub pictures_missing: u32,
}

#[derive(Debug)]
pub struct BuildError(pub String);

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BuildError {}

/// Build the clip's page from what the browser sent, through the reader's
/// web entry, which reads nothing but its arguments (D29).
///
/// **The id is the clip's own**, minted by the browser at the click, so a
/// second try publishes the same page and never a second one (P1).
pub fn build_clip(workspace: WorkspaceId, capture: &Capture) -> Result<Clip, BuildError> {
    let begin = &capture.begin;
    let title = if begin.title.trim().is_empty() {
        begin.url.clone()
    } else {
        begin.title.clone()
    };
    let markdown = match begin.kind {
        Kind::Article => capture.markdown.clone(),
        // A link keeps its address as the page's one line.
        Kind::Link => link_markdown(&title, &begin.url),
    };
    let listed: BTreeMap<u32, String> = capture
        .listed
        .iter()
        .map(|(index, picture)| (*index, picture.url.clone()))
        .collect();
    let built = koru_import_markdown::build_web_document(workspace, &title, &markdown, &listed)
        .map_err(|error| BuildError(error.to_string()))?;
    let referenced = u32::try_from(built.pictures.total).unwrap_or(u32::MAX);
    let pictures_total = begin.picture_count.max(referenced);
    Ok(Clip {
        page: Page {
            id: DocumentId::from_uuid(begin.clip_id),
            title,
            snapshot: built.snapshot,
        },
        pictures_total,
        // Slice 1 keeps no picture: every one the article had is missing,
        // whether it became a link or nothing (D29).
        pictures_missing: pictures_total,
    })
}

/// `[title](address)`, with the title's Markdown escaped so a headline
/// cannot become markup.
fn link_markdown(title: &str, address: &str) -> String {
    let mut escaped = String::with_capacity(title.len());
    for character in title.chars() {
        if "\\`*_{}[]()#+-.!<>|".contains(character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    format!("[{escaped}](<{}>)\n", address.replace(['<', '>', '\n'], ""))
}

/// Generation `generation` of `workspace`'s Web clips page, as it is first
/// published: the shared genesis, which carries no language, then the title
/// as an ordinary edit in the language Koru is using on this device
/// (TECHNICAL §7).
pub fn web_clips(workspace: WorkspaceId, generation: u64, title: &str) -> Result<Page, BuildError> {
    let id = web_clips_document_id(workspace, generation);
    let failed = |error: koru_core::StoreError| BuildError(error.to_string());
    let mut doc = WorkspaceDoc::page_genesis(workspace, id).map_err(failed)?;
    doc.set_text(genesis_root_id(id), title).map_err(failed)?;
    Ok(Page {
        id,
        title: title.to_owned(),
        snapshot: doc.export_snapshot().map_err(failed)?,
    })
}
