// SPDX-License-Identifier: MPL-2.0

//! **How each folder page is looked at, and when things were last opened** —
//! the Library's two device-local records (Library PLAN.final §5.3 and §5.5).
//!
//! Both live in the local settings file, beside the recents, and neither
//! syncs: a view is how this person looks at a folder on this device, and
//! *last opened* is this device's own history.
//!
//! - [`LibraryViews`] remembers, **per folder**, whether its page is a grid or
//!   a list and what it is sorted by (the user, 2026-12-21: "Per folder").
//!   A folder is a Koru folder, a workspace's Home, or a folder on disk.
//!   Only a choice that differs from the place's default is kept, so a file
//!   that has never changed a view holds no line.
//! - [`LastOpened`] remembers when a page, a canvas or a file was last opened
//!   here (the user, 2026-12-21: "Yes, add it"). Folders are places, not
//!   things opened, and are never recorded (Library Q13).
//!
//! This module owns the two tables and their lines. It reads no disk and
//! opens nothing.

use koru_api_client::directory_roots::{DirectoryRootId, DirectoryTarget};
use koru_core::{DocumentId, WorkspaceId};

use crate::directory_roots::session::{folder_token, parse_folder_token};

/// How many folders' view choices the device remembers. A bound so the
/// settings line cannot grow without one; the oldest choice gives way.
pub const MAX_LIBRARY_VIEWS: usize = 512;

/// How many items' last-opened times the device remembers, newest first.
pub const MAX_LIBRARY_OPENED: usize = 1024;

/// A folder page as cards or as rows.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum LibraryLayout {
    #[default]
    Grid,
    List,
}

impl LibraryLayout {
    /// The other one: what the header's button switches to.
    pub fn other(self) -> Self {
        match self {
            Self::Grid => Self::List,
            Self::List => Self::Grid,
        }
    }

    fn token(self) -> &'static str {
        match self {
            Self::Grid => "grid",
            Self::List => "list",
        }
    }

    fn parse(token: &str) -> Option<Self> {
        match token {
            "grid" => Some(Self::Grid),
            "list" => Some(Self::List),
            _ => None,
        }
    }
}

/// What a folder page is sorted by. Folders always come first; the sort
/// orders the folders among themselves and everything else among itself.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum LibrarySort {
    /// The order the person arranged in the sidebar's tree.
    Manual,
    /// By name, A to Z.
    Name,
    /// Most recently changed first.
    Modified,
    /// Most recently opened on this device first; what was never opened
    /// follows, most recently changed first.
    Opened,
    /// Largest first: a folder on disk only.
    Size,
}

impl LibrarySort {
    fn token(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Name => "name",
            Self::Modified => "modified",
            Self::Opened => "opened",
            Self::Size => "size",
        }
    }

    fn parse(token: &str) -> Option<Self> {
        match token {
            "manual" => Some(Self::Manual),
            "name" => Some(Self::Name),
            "modified" => Some(Self::Modified),
            "opened" => Some(Self::Opened),
            "size" => Some(Self::Size),
            _ => None,
        }
    }
}

/// One folder page's view: its layout and its sort.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct LibraryChoice {
    pub layout: LibraryLayout,
    pub sort: LibrarySort,
}

/// The folder a view choice belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LibraryPlace {
    /// A workspace's Home: its top level.
    Home(WorkspaceId),
    /// A Koru folder.
    Folder(DocumentId),
    /// A folder on disk: an attached folder, or one inside it.
    Disk(DirectoryTarget),
}

impl LibraryPlace {
    /// **The sorts this place offers**, in the order its menu lists them.
    /// Koru's own items have a manual order and a last-opened time; a folder
    /// on disk has neither, and has sizes instead.
    pub fn sorts(&self) -> &'static [LibrarySort] {
        match self {
            Self::Home(_) | Self::Folder(_) => &[
                LibrarySort::Opened,
                LibrarySort::Modified,
                LibrarySort::Name,
                LibrarySort::Manual,
            ],
            Self::Disk(_) => &[LibrarySort::Modified, LibrarySort::Name, LibrarySort::Size],
        }
    }

    /// **What this place opens as until the person chooses** (PLAN.final
    /// §5.3): a grid everywhere; Home by last opened, a Koru folder in the
    /// tree's own order, a folder on disk by name.
    pub fn default_choice(&self) -> LibraryChoice {
        LibraryChoice {
            layout: LibraryLayout::Grid,
            sort: match self {
                Self::Home(_) => LibrarySort::Opened,
                Self::Folder(_) => LibrarySort::Manual,
                Self::Disk(_) => LibrarySort::Name,
            },
        }
    }

    fn token(&self) -> String {
        match self {
            Self::Home(workspace) => format!("home:{}", workspace.to_storage()),
            Self::Folder(folder) => format!("folder:{}", folder.to_storage()),
            Self::Disk(folder) => folder_token(folder),
        }
    }

    fn parse(token: &str) -> Option<Self> {
        if let Some(workspace) = token.strip_prefix("home:") {
            return WorkspaceId::parse(workspace).map(Self::Home);
        }
        if let Some(folder) = token.strip_prefix("folder:") {
            return DocumentId::parse(folder).map(Self::Folder);
        }
        parse_folder_token(token).map(Self::Disk)
    }
}

/// **Each folder's remembered view**, newest choice first.
///
/// A row is `<layout>.<sort>=<place>`: the choice first, because a folder on
/// disk's token carries an `=` of its own and a row is split at its first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryViews(Vec<(LibraryPlace, LibraryChoice)>);

impl LibraryViews {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// How `place` is looked at: the choice made for it, or its default. A
    /// stored sort the place does not offer reads as the default sort.
    pub fn get(&self, place: &LibraryPlace) -> LibraryChoice {
        let default = place.default_choice();
        self.0
            .iter()
            .find_map(|(known, choice)| (known == place).then_some(*choice))
            .map_or(default, |choice| LibraryChoice {
                layout: choice.layout,
                sort: if place.sorts().contains(&choice.sort) {
                    choice.sort
                } else {
                    default.sort
                },
            })
    }

    /// Remember `choice` for `place`. A choice that is the place's default
    /// forgets the row instead. Answers whether anything changed.
    pub fn set(&mut self, place: LibraryPlace, choice: LibraryChoice) -> bool {
        if self.get(&place) == choice {
            return false;
        }
        self.0.retain(|(known, _)| known != &place);
        if choice != place.default_choice() {
            self.0.insert(0, (place, choice));
            self.0.truncate(MAX_LIBRARY_VIEWS);
        }
        true
    }

    /// An attached folder was removed: its folders' views go with it.
    pub fn remove_root(&mut self, root: DirectoryRootId) {
        self.0.retain(
            |(place, _)| !matches!(place, LibraryPlace::Disk(folder) if folder.root == root),
        );
    }

    pub fn retain_known_roots(&mut self, mut known: impl FnMut(DirectoryRootId) -> bool) {
        self.0.retain(|(place, _)| match place {
            LibraryPlace::Disk(folder) => known(folder.root),
            _ => true,
        });
    }

    /// A folder on disk was renamed or moved in Koru: its view, and those of
    /// the folders inside it, follow it.
    pub fn remap(
        &mut self,
        source: &DirectoryTarget,
        destination: &DirectoryTarget,
        subtree: bool,
    ) {
        for (place, _) in &mut self.0 {
            if let LibraryPlace::Disk(folder) = place
                && let Some(mapped) =
                    crate::directory_roots::rename::remap(folder, source, destination, subtree)
            {
                *folder = mapped;
            }
        }
    }

    pub fn to_storage(&self) -> String {
        self.0
            .iter()
            .map(|(place, choice)| {
                format!(
                    "{}.{}={}",
                    choice.layout.token(),
                    choice.sort.token(),
                    place.token()
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Read the line back. A row this build cannot read is dropped, and the
    /// folder it named opens as its default.
    pub fn parse(value: &str) -> Self {
        let mut views = Vec::new();
        for row in value.split(',') {
            let Some((choice, place)) = row.trim().split_once('=') else {
                continue;
            };
            let Some((layout, sort)) = choice.split_once('.') else {
                continue;
            };
            let (Some(layout), Some(sort), Some(place)) = (
                LibraryLayout::parse(layout),
                LibrarySort::parse(sort),
                LibraryPlace::parse(place),
            ) else {
                continue;
            };
            if views.iter().any(|(known, _)| known == &place) {
                continue;
            }
            views.push((place, LibraryChoice { layout, sort }));
            if views.len() == MAX_LIBRARY_VIEWS {
                break;
            }
        }
        Self(views)
    }
}

/// **When each item was last opened on this device**, newest first, in
/// milliseconds since the epoch. A row is `<document>=<milliseconds>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LastOpened(Vec<(DocumentId, i64)>);

impl LastOpened {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Every remembered item with its time, newest first.
    pub fn iter(&self) -> impl Iterator<Item = (DocumentId, i64)> + '_ {
        self.0.iter().copied()
    }

    /// When `document` was last opened here, if it is remembered.
    pub fn get(&self, document: DocumentId) -> Option<i64> {
        self.0
            .iter()
            .find_map(|(known, at)| (*known == document).then_some(*at))
    }

    /// `document` was opened at `at_ms`. It becomes the newest row; the
    /// oldest gives way once the table is full.
    pub fn record(&mut self, document: DocumentId, at_ms: i64) {
        self.0.retain(|(known, _)| *known != document);
        self.0.insert(0, (document, at_ms));
        self.0.truncate(MAX_LIBRARY_OPENED);
    }

    pub fn to_storage(&self) -> String {
        self.0
            .iter()
            .map(|(document, at)| format!("{}={at}", document.to_storage()))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Read the line back, newest first as it was written. A row this build
    /// cannot read is dropped.
    pub fn parse(value: &str) -> Self {
        let mut opened: Vec<(DocumentId, i64)> = Vec::new();
        for row in value.split(',') {
            let Some((document, at)) = row.trim().split_once('=') else {
                continue;
            };
            let (Some(document), Ok(at)) = (DocumentId::parse(document), at.parse::<i64>()) else {
                continue;
            };
            if opened.iter().any(|(known, _)| *known == document) {
                continue;
            }
            opened.push((document, at));
            if opened.len() == MAX_LIBRARY_OPENED {
                break;
            }
        }
        Self(opened)
    }
}

#[cfg(test)]
mod tests;
