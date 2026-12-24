// SPDX-License-Identifier: MPL-2.0

//! **An external folder is a row like any other** (the user's 2026-12-02
//! note): a disk folder attached to the workspace, and what is inside it, are
//! rows of the Library's one tree, the same height, chevron and keyboard as a
//! page or a Koru folder. Only colour says it lives on disk:
//! [`EXTERNAL_FOLDER_ACCENT`].
//!
//! This module holds what the window knows about those rows — the flattened
//! listing [`Tree::rows`], whether this build can attach folders at all, and
//! what a press on one means ([`action_for`], [`menu_for`]). The tree draws
//! them (`ExploreView`), and the window performs every [`Action`] on a worker.
//! A row's target is never a document node.
use koru_api_client::directory_roots::{DirectoryEntryKind, DirectoryTarget};

/// The accent an external folder wears — its row's folder glyph in the tree
/// and its entry in the Library's `+` — so a folder on disk reads apart from a
/// Koru folder by colour alone (the user's 2026-12-02 note).
pub const EXTERNAL_FOLDER_ACCENT: &str = "blue";

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Add,
    Toggle(DirectoryTarget),
    /// A folder's row was pressed: show its page, and open its row. The
    /// chevron alone is [`Toggle`](Self::Toggle).
    OpenFolder(DirectoryTarget),
    Open(DirectoryTarget),
    /// Open in the tab in front, as a click on a page does.
    OpenHere(DirectoryTarget),
    OpenInApp(DirectoryTarget),
    RootMenu(DirectoryTarget, (f32, f32)),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub target: DirectoryTarget,
    pub name: String,
    pub depth: usize,
    pub kind: DirectoryEntryKind,
    pub expanded: bool,
    pub available: bool,
}

/// The attached folders of the workspace in front, flattened in tree order
/// (each expanded folder followed by its listing).
#[derive(Default)]
pub struct Tree {
    /// Whether the folder's entries may be renamed, moved or removed.
    pub can_mutate: bool,
    /// A workspace is in front.
    pub enabled: bool,
    /// This build can attach disk folders (the Library's `+` offers it).
    pub available: bool,
    pub rows: Vec<Row>,
}

impl Tree {
    pub fn set_rows(&mut self, rows: Vec<Row>) {
        self.rows = rows;
    }
}

/// What a press, Enter or a screen reader's invoke on `row` does: a folder
/// shows its page and opens its row, as a Koru folder does (the user,
/// 2026-12-20); a file opens; a link — and anything inside a folder that is
/// no longer there — opens in the system's own app.
pub fn action_for(row: &Row) -> Option<Action> {
    if !row.available {
        return (row.kind != DirectoryEntryKind::Directory)
            .then(|| Action::OpenInApp(row.target.clone()));
    }
    Some(match row.kind {
        DirectoryEntryKind::Directory => Action::OpenFolder(row.target.clone()),
        DirectoryEntryKind::File if opens_as_text(&row.name) => Action::Open(row.target.clone()),
        DirectoryEntryKind::File | DirectoryEntryKind::Link => {
            Action::OpenInApp(row.target.clone())
        }
    })
}

/// **What a click on a file means** (the user's note of 2026-12-03): a text
/// file — Markdown, code, notes, anything Koru reads as text — opens in the
/// tab in front, as a page does. Anything else is only chosen; its
/// double-click ([`double_click_for`]) opens it in its own app.
pub fn click_for(row: &Row) -> Option<Action> {
    (row.available && row.kind == DirectoryEntryKind::File && opens_as_text(&row.name))
        .then(|| Action::OpenHere(row.target.clone()))
}

/// What a double-click on a file means: a text file opens in front (its
/// first click already did), anything else in the system's app for it.
pub fn double_click_for(row: &Row) -> Option<Action> {
    match row.kind {
        DirectoryEntryKind::Directory => None,
        _ => click_for(row).or_else(|| Some(Action::OpenInApp(row.target.clone()))),
    }
}

/// Whether a file named `name` is one Koru opens as text.
///
/// By name, because a click cannot wait for the disk: the extensions of
/// pictures, documents, archives, programs, media, fonts and databases are
/// not; everything else is — `.md`, `.txt`, source code, `.json`, a
/// `Makefile` or `.gitignore` with no extension at all. A file that turns out
/// not to be text says so in its tab, which still offers *Open in app*.
pub fn opens_as_text(name: &str) -> bool {
    const BINARY: &[&str] = &[
        // Pictures.
        "png",
        "jpg",
        "jpeg",
        "gif",
        "webp",
        "bmp",
        "ico",
        "tif",
        "tiff",
        "heic",
        "heif",
        "avif",
        "psd",
        "raw",
        "cr2",
        "nef",
        "dng",
        "xcf",
        "ai",
        "eps",
        // Documents and books.
        "pdf",
        "doc",
        "docx",
        "xls",
        "xlsx",
        "ppt",
        "pptx",
        "odt",
        "ods",
        "odp",
        "rtf",
        "epub",
        "pages",
        "numbers",
        "key",
        "one",
        "pen",
        // Archives and disk images.
        "zip",
        "7z",
        "rar",
        "tar",
        "gz",
        "tgz",
        "bz2",
        "xz",
        "zst",
        "jar",
        "war",
        "apk",
        "ipa",
        "aab",
        "dmg",
        "iso",
        "img",
        "msi",
        "msix",
        "appx",
        "cab",
        "deb",
        "rpm",
        "nupkg",
        "vsix",
        // Programs and their pieces.
        "exe",
        "dll",
        "so",
        "dylib",
        "bin",
        "o",
        "obj",
        "a",
        "lib",
        "pdb",
        "class",
        "pyc",
        "pyd",
        "wasm",
        "node",
        "sys",
        "rlib",
        "rmeta",
        // Sound and video.
        "mp3",
        "wav",
        "flac",
        "ogg",
        "m4a",
        "aac",
        "opus",
        "wma",
        "aiff",
        "mid",
        "midi",
        "mp4",
        "mov",
        "avi",
        "mkv",
        "webm",
        "wmv",
        "m4v",
        "flv",
        "mpg",
        "mpeg",
        "3gp",
        // Fonts.
        "ttf",
        "otf",
        "woff",
        "woff2",
        "eot",
        // Databases, models and other containers.
        "db",
        "sqlite",
        "sqlite3",
        "mdb",
        "accdb",
        "pak",
        "lnk",
        "dat",
        "blend",
        "fbx",
        "glb",
        "3ds",
        "stl",
        "unity",
        "uasset",
        "sketch",
        "fig",
        "onnx",
        "pt",
        "safetensors",
        "gguf",
    ];
    std::path::Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_none_or(|extension| {
            !BINARY
                .iter()
                .any(|binary| extension.eq_ignore_ascii_case(binary))
        })
}

/// The menu `row` raises at `at`, if it has one: an attached folder always
/// does (remove it, open it in the system's app); an entry inside one only
/// where its files may be changed and the folder is reachable.
pub fn menu_for(row: &Row, can_mutate: bool, at: (f32, f32)) -> Option<Action> {
    (row.depth == 0 || (can_mutate && row.available))
        .then(|| Action::RootMenu(row.target.clone(), at))
}

#[cfg(test)]
mod tests;
