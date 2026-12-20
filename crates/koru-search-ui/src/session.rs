// SPDX-License-Identifier: MPL-2.0

//! What a search remembers until Koru is closed.

use crate::*;

pub(crate) fn initial_session_state() -> state::SearchSessionState {
    // Unit tests construct many independent surfaces on reused worker threads;
    // keep those fixtures isolated while the production app restores the
    // process-local session state.
    #[cfg(test)]
    {
        state::SearchSessionState::default()
    }
    #[cfg(not(test))]
    {
        state::search_session()
    }
}

/// The last search any surface of this process made; `None` in a unit test,
/// whose surfaces share no session.
pub(crate) fn session_query() -> Option<String> {
    #[cfg(not(test))]
    {
        Some(state::search_session().query)
    }
    #[cfg(test)]
    {
        None
    }
}

pub(crate) fn remember_session_query(query: &str) {
    #[cfg(not(test))]
    state::remember_query(query);
    #[cfg(test)]
    let _ = query;
}

pub(crate) fn remember_session_sort(sort: SearchSort) {
    #[cfg(not(test))]
    state::remember_sort(sort);
    #[cfg(test)]
    let _ = sort;
}

pub(crate) fn remember_session_profile(profile: Option<ProfileId>) {
    #[cfg(not(test))]
    state::remember_profile(profile.map(|id| id.to_storage()).as_deref());
    #[cfg(test)]
    let _ = profile;
}

pub(crate) fn remember_session_selection(selection: Option<state::SearchSessionSelection>) {
    #[cfg(not(test))]
    state::remember_selection(selection);
    #[cfg(test)]
    let _ = selection;
}

pub(crate) fn remember_session_include_ai(include_ai: bool) {
    state::remember_include_ai(include_ai);
}

/// **The last search, kept the way a find bar keeps it**: clearing the field
/// or closing the surface forgets nothing, and the next opening offers the
/// words again, selected.
impl LauncherSurface {
    /// The text was edited from `before` to what it is now.
    pub(crate) fn note_query(&mut self, before: &str) {
        let text = self.query.raw_text().to_owned();
        // Backspacing out of a search is leaving it, one letter at a time.
        let leaving = text.len() < before.len() && self.last_query.starts_with(&text);
        if !leaving {
            self.set_last_query(text);
        }
    }

    fn set_last_query(&mut self, text: String) {
        remember_session_query(&text);
        self.last_query = text;
    }

    /// The text in the field was searched for: a result was opened from it, or
    /// it was cleared.
    pub(crate) fn settle_query(&mut self) {
        let text = self.query.raw_text().to_owned();
        if !text.trim().is_empty() {
            self.set_last_query(text);
        }
        self.settled_query = self.last_query.clone();
    }

    /// The text became a task, a document or a message: it was no search.
    pub(crate) fn forget_captured(&mut self) {
        let before = self.settled_query.clone();
        self.set_last_query(before);
    }

    /// Put the last search back in the field, selected: typing replaces it and
    /// moving the caret goes on with it. A new tab starts empty.
    pub(crate) fn offer_last_query(&mut self) {
        // What is in the field is a note about something pasted.
        if self.pasted.is_some() {
            return;
        }
        if let Some(query) = session_query() {
            self.last_query = query;
        }
        self.settled_query = self.last_query.clone();
        let words = match self.frame {
            LauncherFrame::Compact => self.last_query.clone(),
            LauncherFrame::NewTab => String::new(),
        };
        self.query.set_text(&mut self.engine, &words);
        self.query.select_all(&mut self.engine);
        self.remembered = !words.is_empty();
        self.match_offers();
    }
}
