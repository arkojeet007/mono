// SPDX-License-Identifier: MPL-2.0

//! The page before anything is typed: the pins, what can be started, what was
//! opened, what was searched for.

use koru_i18n::{Key as Word, t};

use crate::*;

/// Something opened before, ready to be shown.
pub(crate) struct ShownRecent {
    pub item: RecentItem,
    pub title: String,
    /// Where it is and what it is, after its title.
    pub place: String,
    pub glyph: char,
}

/// What one is called, and the icon it wears.
fn kind_of(kind: RecentKind) -> (Word, char) {
    match kind {
        RecentKind::Document => (Word::LauncherDocument, icons::DOCUMENT),
        RecentKind::Canvas => (Word::LchCanvas, icons::CANVAS),
        RecentKind::TaskList => (Word::LchTaskList, icons::LIST_CHECKS),
        RecentKind::Task => (Word::LauncherTask, icons::CHECK_SQUARE_OFFSET),
        RecentKind::Chat => (Word::LauncherChat, icons::CHAT_CIRCLE),
        RecentKind::Bot => (Word::LchBot, icons::ROBOT),
        RecentKind::Shell => (Word::LchShell, icons::TERMINAL),
        RecentKind::AgentTerminal => (Word::LchAgentTerminal, icons::CODE),
        RecentKind::Settings => (Word::LchSettings, icons::GEAR),
    }
}

/// Same split tabs and Welcome use: a leading emoji is the icon, not extra text.
pub(crate) fn pin_parts(title: &str) -> (Option<&str>, &str) {
    match split_leading_emoji(title) {
        (Some(emoji), rest) => (Some(emoji), rest),
        (None, _) => (None, title),
    }
}

impl LauncherSurface {
    pub(crate) fn shows_recent_queries(&self) -> bool {
        self.launches() || matches!(self.scope, SearchScope::Global)
    }

    /// Whether this is the Launcher, and not a search box alone.
    pub(crate) fn launches(&self) -> bool {
        self.hosted != mode::Hosted::Plain
    }

    pub(crate) fn in_app(&self) -> bool {
        self.hosted == mode::Hosted::InApp
    }

    /// Whether to ask for what was opened lately: only the Launcher's start
    /// page shows it.
    pub(crate) fn wants_recents(&self) -> bool {
        self.launches() && self.query.is_empty()
    }

    /// What this device opened lately, as many as the page has room for. In a
    /// workspace, only what is in it, and what belongs to none.
    pub(crate) fn shown_recents(&self) -> Vec<ShownRecent> {
        let Some(recents) = self.recents.as_ref().filter(|_| self.launches()) else {
            return Vec::new();
        };
        let scope = match &self.scope {
            SearchScope::Workspace { workspace, .. } => Some(*workspace),
            SearchScope::Global => None,
        };
        recents
            .iter()
            .filter(|item| {
                scope.is_none() || item.workspace_id.is_none() || item.workspace_id == scope
            })
            .filter_map(|item| self.shown_recent(item, scope.is_some()))
            .take(RECENT_LIMIT)
            .collect()
    }

    /// `None` for something whose name nobody knows any more.
    fn shown_recent(&self, item: &RecentItem, in_workspace: bool) -> Option<ShownRecent> {
        let lang = koru_i18n::current();
        let title = match item.title.as_deref() {
            Some("") => t(lang, Word::LchUntitled).to_owned(),
            Some(title) => title.to_owned(),
            None if item.kind == RecentKind::TaskList && item.target_id == "inbox" => {
                t(lang, Word::HomeInbox).to_owned()
            }
            None => self.host.as_ref()?.recent_name(item)?,
        };
        let (kind, glyph) = kind_of(item.kind);
        let terminal = matches!(item.kind, RecentKind::Shell | RecentKind::AgentTerminal);
        let place = if terminal {
            item.sub_id.clone()
        } else if in_workspace {
            None
        } else {
            item.workspace_id
                .and_then(|workspace| self.catalog.workspace_name(workspace))
                .map(str::to_owned)
        };
        let kind = t(lang, kind);
        Some(ShownRecent {
            title,
            place: match place.filter(|place| !place.is_empty()) {
                Some(place) => format!("{place} \u{b7} {kind}"),
                None => kind.to_owned(),
            },
            glyph,
            item: item.clone(),
        })
    }

    /// Forget everything in Recent, here and in the gateway.
    pub(crate) fn clear_recent(&mut self) {
        self.recents = Some(Vec::new());
        // The host forgets its own once the gateway says Recent was cleared.
        self.directory.recents.clear();
        self.selected = None;
        if let (Some(reader), Some(profile)) = (&self.reader, self.selected_profile) {
            reader.clear_recents(profile);
        }
    }

    pub(crate) fn landing_opened_count(&self) -> usize {
        // The Launcher's Recent is everything the device opened.
        if self.launches() {
            return 0;
        }
        self.page.hits.len().min(LANDING_OPENED_LIMIT)
    }

    pub fn set_pinned(&mut self, rows: &[(String, DocumentId, WorkspaceId, bool)]) {
        self.pinned = rows.to_vec();
        if let Some(Stop::Pin(at)) = self.selected
            && at >= rows.len()
        {
            self.selected = rows.len().checked_sub(1).map(Stop::Pin);
        }
    }

    pub(crate) fn recent_query_count(&self) -> usize {
        if self.query.is_empty() && self.shows_recent_queries() {
            self.recent_queries.len().min(RECENT_QUERY_LIMIT)
        } else {
            0
        }
    }

    pub(crate) fn activate_recent_query(&mut self, index: usize) -> bool {
        let Some(text) = self
            .recent_queries
            .get(index)
            .map(|recent| recent.text.clone())
        else {
            return false;
        };
        self.set_query_text(&text);
        self.reset_selection();
        self.refresh();
        true
    }

    pub(crate) fn activate_pin(&mut self, index: usize, disposition: Disposition) {
        let Some((_, document, workspace, _)) = self.pinned.get(index) else {
            return;
        };
        let document = *document;
        let workspace = *workspace;
        let profile = self.catalog.owner_of(workspace).or(match &self.scope {
            SearchScope::Global => self.selected_profile,
            SearchScope::Workspace { profile, .. } => Some(*profile),
        });
        let Some(profile) = profile else {
            return;
        };
        self.target = Some(Target::Store {
            profile,
            workspace,
            document: Some(document),
            node: None,
            trashed: false,
            match_text: None,
            disposition,
        });
    }
}
