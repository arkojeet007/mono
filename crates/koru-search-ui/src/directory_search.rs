// SPDX-License-Identifier: MPL-2.0

//! **Matches in the workspace's folders on disk**, under what the Store found.
//!
//! Explicit workspace-host opt-in ([`LauncherSurface::enable_directory_results`]):
//! native pages, the agent's overlay, navigation history and entity pickers
//! never contain these rows or issue these requests. A folder match is a
//! [`Stop::Folder`] like any other line, so the keyboard, the pointer and a
//! screen reader reach it the way they reach a result.
use super::*;
use koru_api_client::directory_roots::{
    DirectoryEntryKind, DirectoryIndexPhase, DirectoryMatchedField, DirectorySearchHit,
    DirectorySearchPage, DirectoryTarget,
};
use koru_i18n::{Key as Word, current, t};

mod reader;
use reader::{Read, Reader};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectorySelection {
    pub workspace: WorkspaceId,
    pub target: DirectoryTarget,
    pub kind: DirectoryEntryKind,
    /// What was searched for, so the file opens at it as a document's hit
    /// does. `None` when the query is blank.
    pub match_text: Option<String>,
}

/// A file in a workspace's folders on disk that this window opened lately,
/// for the Launcher's Recent. The host keeps the list; the Launcher only
/// shows it, after what the gateway remembers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryRecent {
    pub workspace: WorkspaceId,
    pub target: DirectoryTarget,
    /// The file's own name.
    pub name: String,
    /// The folder on disk it is in, by name.
    pub place: String,
}

#[derive(Default)]
pub(crate) struct DirectoryResults {
    /// Files opened lately, most recent first, as the host said.
    pub recents: Vec<DirectoryRecent>,
    pub enabled: bool,
    pub root: Option<std::path::PathBuf>,
    reader: Option<Reader>,
    sequence: u64,
    request: Option<Read>,
    pub page: Option<DirectorySearchPage>,
    pub pending: bool,
    pub replacing: bool,
    pub filtered: bool,
    pub error: Option<String>,
    pub host_warning: Option<String>,
    unsupported: bool,
    poll: Option<Instant>,
    selection: Option<DirectorySelection>,
}

impl DirectoryResults {
    pub(crate) fn new(root: Option<std::path::PathBuf>) -> Self {
        Self {
            root,
            ..Default::default()
        }
    }
}

impl LauncherSurface {
    /// The host's own reason folder search cannot answer, such as an index
    /// that failed to start; said in the section's status line.
    pub fn set_directory_warning(&mut self, warning: Option<String>) {
        self.directory.host_warning = warning;
    }

    /// The files on disk this window opened lately, most recent first. Shown
    /// in Recent, under what the gateway remembers; whether anything changed.
    pub fn set_directory_recents(&mut self, recents: Vec<DirectoryRecent>) -> bool {
        if self.directory.recents == recents {
            return false;
        }
        self.directory.recents = recents;
        if let Some(Stop::RecentFile(at)) = self.selected
            && at >= self.shown_directory_recents().len()
        {
            self.selected = None;
        }
        self.lay_out();
        true
    }

    /// The recent files Recent lists: on the Launcher only, in the workspace
    /// it is in, as many as the page has room for.
    pub(crate) fn shown_directory_recents(&self) -> Vec<&DirectoryRecent> {
        if !self.launches() || self.recents.is_none() {
            return Vec::new();
        }
        let scope = self.workspace_scope().map(|(_, workspace)| workspace);
        self.directory
            .recents
            .iter()
            .filter(|recent| scope.is_none_or(|workspace| recent.workspace == workspace))
            .take(RECENT_LIMIT)
            .collect()
    }

    /// Open recent file `index`, as a folder match opens.
    pub(crate) fn open_directory_recent(&mut self, index: usize) {
        let Some(recent) = self.shown_directory_recents().get(index).copied().cloned() else {
            return;
        };
        self.directory.selection = Some(DirectorySelection {
            workspace: recent.workspace,
            target: recent.target,
            kind: DirectoryEntryKind::File,
            match_text: None,
        });
    }

    /// A folder match the person chose, taken by the asking. The host opens it.
    pub fn take_directory_target(&mut self) -> Option<DirectorySelection> {
        self.directory.selection.take()
    }

    /// Only the desktop workspace host enables local results. In global scope
    /// the worker is never queried and all previously local rows are hidden.
    pub fn enable_directory_results(&mut self) {
        if self.directory.enabled {
            return;
        }
        self.directory.enabled = true;
        if !cfg!(any(test, feature = "no-reader")) {
            match Reader::start(self.directory.root.clone()) {
                Ok(reader) => self.directory.reader = Some(reader),
                Err(error) => self.directory.error = Some(error.to_string()),
            }
        }
        self.refresh_directory_results();
    }

    /// Whether the folder section is on the page: asked for, words typed, one
    /// workspace in scope.
    pub(crate) fn directory_shown(&self) -> bool {
        self.directory.enabled
            && self.pasted.is_none()
            && !self.query.is_empty()
            && self.workspace_scope().is_some()
    }

    /// The folder matches on the page now.
    pub(crate) fn directory_hits(&self) -> &[DirectorySearchHit] {
        if !self.directory_shown() || self.directory.filtered {
            return &[];
        }
        self.directory
            .page
            .as_ref()
            .map_or(&[], |page| page.hits.as_slice())
    }

    pub(crate) fn refresh_directory_results(&mut self) {
        self.directory.selection = None;
        self.directory.sequence = self.directory.sequence.wrapping_add(1);
        self.directory.request = None;
        self.directory.pending = false;
        self.directory.replacing = false;
        self.directory.poll = None;
        if !self.directory_shown() {
            self.directory.page = None;
            return;
        }
        let query = self.search_query(0);
        // Native tag grammar starts a filter only at a word boundary.
        let tags = query
            .text
            .split_whitespace()
            .any(|word| word.starts_with('#'));
        self.directory.filtered = self.filters.active()
            || self.lifecycle != LifecycleFilter::Live
            || self.archived_only
            || !query.attributes.is_empty()
            || tags;
        if self.directory.filtered {
            self.directory.page = None;
            return;
        }
        self.request_directory_page(0, false);
    }

    fn request_directory_page(&mut self, offset: u32, refresh: bool) {
        let Some((_, workspace)) = self.workspace_scope() else {
            return;
        };
        if !self.directory_shown()
            || self.directory.filtered
            || self.directory.pending
            || (self.directory.unsupported && !refresh)
        {
            return;
        }
        self.directory.sequence = self.directory.sequence.wrapping_add(1);
        let request = Read {
            sequence: self.directory.sequence,
            workspace,
            query: self.query.value(),
            offset,
            refresh,
        };
        let sent = self
            .directory
            .reader
            .as_ref()
            .is_some_and(|reader| reader.request(request.clone()));
        self.directory.pending = sent;
        self.directory.replacing = sent && offset == 0;
        self.directory.request = Some(request);
        if sent {
            self.directory.error = None;
        } else if self.directory.reader.is_some() {
            self.directory.page = None;
            self.directory.poll = None;
            self.directory.error = Some(t(current(), Word::DirectoryUnavailable).into());
        }
    }

    pub(crate) fn load_more_directories(&mut self) {
        if let Some(offset) = self
            .directory
            .page
            .as_ref()
            .and_then(|page| page.next_offset)
        {
            self.request_directory_page(offset, false);
        }
    }

    /// The section's *Refresh index*: read the folders again, then ask.
    pub(crate) fn refresh_directory_index(&mut self) -> bool {
        if !self.directory_shown() || self.directory.filtered || self.directory.pending {
            return false;
        }
        self.directory.unsupported = false;
        self.request_directory_page(0, true);
        true
    }

    /// Whether the section's *Refresh index* can be pressed now.
    pub(crate) fn directory_refreshable(&self) -> bool {
        self.directory_shown() && !self.directory.filtered && !self.directory.pending
    }

    pub(crate) fn maintain_directory_results(&mut self, now: Instant) -> bool {
        let (replies, disconnected) = self
            .directory
            .reader
            .as_ref()
            .map_or_else(|| (Vec::new(), false), Reader::drain);
        let mut changed = false;
        for answer in replies {
            if self.directory.request.as_ref() != Some(&answer.request) || !self.directory_shown() {
                continue;
            }
            let selected = self.selected_directory();
            self.directory.pending = false;
            self.directory.replacing = false;
            self.directory.poll = None;
            match answer.result {
                Ok(mut page) => {
                    if answer.request.refresh {
                        self.directory.host_warning = None;
                    }
                    if answer.request.offset > 0
                        && let Some(previous) = self.directory.page.take()
                    {
                        let mut hits = previous.hits;
                        for hit in page.hits {
                            if !hits.iter().any(|old| old.target == hit.target) {
                                hits.push(hit);
                            }
                        }
                        page.hits = hits;
                    }
                    self.directory.poll = page
                        .roots
                        .iter()
                        .any(|root| root.phase == DirectoryIndexPhase::Indexing)
                        .then(|| now + Duration::from_millis(500));
                    self.directory.page = Some(page);
                    self.directory.error = None;
                }
                Err(error) => {
                    self.directory.unsupported = error.unsupported;
                    self.directory.error = Some(error.message);
                    self.directory.page = None;
                }
            }
            self.restore_directory_selection(selected);
            changed = true;
        }
        if disconnected && self.directory.pending {
            self.directory.pending = false;
            self.directory.replacing = false;
            self.directory.page = None;
            self.directory.poll = None;
            self.directory.error = Some(t(current(), Word::DirectoryUnavailable).into());
            changed = true;
        }
        if self.directory.poll.is_some_and(|deadline| now >= deadline) && !self.directory.pending {
            self.directory.poll = None;
            self.request_directory_page(0, false);
        }
        if changed {
            self.lay_out();
        }
        changed
    }

    pub(crate) fn directory_deadline(&self) -> Option<Instant> {
        if !self.directory_shown() {
            return None;
        }
        if self.directory.pending {
            Some(Instant::now() + READ_POLL)
        } else {
            self.directory.poll
        }
    }

    /// The folder match the keyboard is on.
    fn selected_directory(&self) -> Option<DirectoryTarget> {
        let Some(Stop::Folder(index)) = self.selected else {
            return None;
        };
        self.directory_hits()
            .get(index)
            .map(|hit| hit.target.clone())
    }

    /// Keep the keyboard on the same file when a newer page reorders them.
    fn restore_directory_selection(&mut self, target: Option<DirectoryTarget>) {
        if let Some(target) = target
            && let Some(index) = self
                .directory_hits()
                .iter()
                .position(|hit| hit.target == target)
        {
            self.selected = Some(Stop::Folder(index));
        }
    }

    /// Whether a match's folder is missing from disk, which no press can open.
    fn directory_unavailable(&self, hit: &DirectorySearchHit) -> bool {
        self.directory.page.as_ref().is_some_and(|page| {
            page.roots.iter().any(|root| {
                root.root == hit.target.root && root.phase == DirectoryIndexPhase::Unavailable
            })
        })
    }

    pub(crate) fn open_directory_result(&mut self, index: usize, disposition: Disposition) {
        if disposition == Disposition::NewWindow
            || self.directory.replacing
            || self.directory.filtered
        {
            return;
        }
        let Some((_, workspace)) = self.workspace_scope() else {
            return;
        };
        let Some(hit) = self.directory_hits().get(index).cloned() else {
            return;
        };
        if self.directory_unavailable(&hit) {
            return;
        }
        let query = self.query.value();
        let query = query.trim();
        self.directory.selection = Some(DirectorySelection {
            workspace,
            target: hit.target,
            kind: hit.kind,
            match_text: (!query.is_empty()).then(|| query.to_owned()),
        });
    }

    /// The line under the section's heading: why there is nothing yet, or
    /// what is still being read. Empty once there are matches to show.
    pub(crate) fn directory_status(&self) -> String {
        let lang = current();
        if self.directory.filtered {
            return t(lang, Word::DirectorySearchFiltered).into();
        }
        if self.directory.pending {
            return t(lang, Word::DirectorySearchPending).into();
        }
        if let Some(error) = self
            .directory
            .error
            .as_ref()
            .or(self.directory.host_warning.as_ref())
        {
            return format!("{}: {error}", t(lang, Word::DirectorySearchFailed));
        }
        if let Some(page) = &self.directory.page {
            if page
                .roots
                .iter()
                .any(|root| root.phase == DirectoryIndexPhase::Indexing)
            {
                return t(lang, Word::DirectorySearchIndexing).into();
            }
            if page.roots.iter().any(|root| {
                matches!(
                    root.phase,
                    DirectoryIndexPhase::Failed | DirectoryIndexPhase::Unavailable
                )
            }) {
                return t(lang, Word::DirectorySearchFailed).into();
            }
            if page
                .roots
                .iter()
                .any(|root| root.phase == DirectoryIndexPhase::NotIndexed)
            {
                return t(lang, Word::DirectorySearchNotIndexed).into();
            }
            if !page.hits.is_empty() {
                return String::new();
            }
        }
        t(lang, Word::DirectorySearchEmpty).into()
    }

    /// A folder match's words: its name, then where it sits inside its folder
    /// and what matched, then the matching line. Never the folder's own path
    /// on disk (the user, 2026-12-03).
    pub(crate) fn directory_row_words(hit: &DirectorySearchHit) -> (String, String) {
        let field = match hit.matched_field {
            DirectoryMatchedField::Name => Word::DirectorySearchName,
            DirectoryMatchedField::Contents => Word::DirectorySearchContents,
        };
        let place = format!("{} · {}", hit.path_label, t(current(), field));
        (hit.name.clone(), place)
    }

    /// The glyph before a folder match: a folder, or the file's own icon.
    pub(crate) fn directory_glyph(hit: &DirectorySearchHit) -> char {
        match hit.kind {
            DirectoryEntryKind::Directory => icons::FOLDER,
            _ => koru_ui::file_icon::FileIcon::new(None, Some(&hit.name)).glyph(),
        }
    }

    /// Whether the keyboard on `index` could open it: not while an older
    /// answer is on screen, and not when its folder is gone.
    pub(crate) fn directory_openable(&self, index: usize) -> bool {
        !self.directory.replacing
            && self
                .directory_hits()
                .get(index)
                .is_some_and(|hit| !self.directory_unavailable(hit))
    }
}

#[cfg(test)]
mod tests;
