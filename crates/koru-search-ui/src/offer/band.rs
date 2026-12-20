// SPDX-License-Identifier: MPL-2.0

//! Where the line about pictures and scans sits, and its keys and presses.

use crate::*;

/// The primary answer filled, the others quiet — the dialog convention.
pub(crate) fn offer_style(action: offer::LineAction) -> koru_ui::ActionStyle {
    if action.primary() {
        koru_ui::ActionStyle::Primary
    } else if action == offer::LineAction::Stop {
        koru_ui::ActionStyle::Secondary
    } else {
        koru_ui::ActionStyle::Ghost
    }
}

/// **The one line in search about pictures and scans** (OCR Plan 2.5): which
/// line, and what pressing it asks. What it says is [`offer::view`]'s; it
/// stands directly above the footer whatever the page holds
/// ([`elements`]'s tree).
impl LauncherSurface {
    /// The line this page shows, or `None`. Never over the landing page,
    /// a warning, or before the first answer; below *No results* only on the
    /// real verdict, not while a workspace is still indexing.
    pub(crate) fn offer_view(&self) -> Option<offer::LineView> {
        if self.query.is_empty() || self.warning_message().is_some() || self.first_answer_pending()
        {
            return None;
        }
        let with_results = !self.page.hits.is_empty();
        if !with_results && self.indexing_heading().is_some() {
            return None;
        }
        offer::view(
            koru_i18n::current(),
            self.page.reading.as_ref(),
            self.offer.reader.as_ref(),
            with_results,
        )
    }

    /// The keyboard's action on the line, while it is one the line still has.
    pub(crate) fn offer_focus(&self) -> Option<usize> {
        let focus = self.offer.focus?;
        let count = self.offer_view().map_or(0, |view| view.actions.len());
        (focus < count).then_some(focus)
    }

    /// **Press an action.** *Not now* takes the line away in both positions at
    /// once; the Store's answer keeps it away. Everything goes to the Store on
    /// the background channel and comes back as the reader's state.
    pub(crate) fn press_offer(&mut self, index: usize) -> bool {
        let Some(view) = self.offer_view() else {
            return false;
        };
        let Some(&action) = view.actions.get(index) else {
            return false;
        };
        if action == offer::LineAction::NotNow {
            if let Some(reading) = self.page.reading.as_mut() {
                reading.offer = false;
            }
            self.offer.focus = None;
        }
        if let Some(command) = self.offer.command(action)
            && self
                .reader
                .as_ref()
                .is_some_and(|reader| reader.request_reader(command))
        {
            self.offer.asked();
        }
        true
    }

    /// Ask for the reader's state when the last answer could put the line on
    /// screen and none is in hand. Never on the frame loop's time: a send on
    /// an unbounded channel.
    pub(crate) fn ask_reader_state(&mut self) {
        if !self
            .offer
            .wants_state(self.page.reading.as_ref(), Instant::now())
        {
            return;
        }
        if self
            .reader
            .as_ref()
            .is_some_and(|reader| reader.request_reader(offer::ReaderCommand::Read))
        {
            self.offer.asked();
        }
    }

    /// The Store answered about the reader. Returns whether the search should
    /// be asked again, because a download just finished and the counts it
    /// carried are no longer true.
    pub(crate) fn reader_answered(
        &mut self,
        result: koru_store_core::errors::Result<koru_store_wire::reader::ReaderState>,
    ) -> bool {
        match result {
            Ok(state) => self.offer.answered(state, Instant::now()),
            Err(error) => {
                self.offer.failed();
                crate::search_debug!(
                    "[Koru][search-reader][pid={}] the reader did not answer: {}",
                    std::process::id(),
                    error.code().as_str(),
                );
                // The terms changed under the line, or the reader cannot be
                // used after all: read the state again and draw what it says.
                if matches!(
                    error.code(),
                    koru_store_core::errors::Code::ReaderTermsChanged
                        | koru_store_core::errors::Code::ReaderUnavailable
                ) && self
                    .reader
                    .as_ref()
                    .is_some_and(|reader| reader.request_reader(offer::ReaderCommand::Read))
                {
                    self.offer.asked();
                }
                false
            }
        }
    }

    /// The line's keys while the keyboard is on it. `None` hands the key
    /// back to the surface, having left the line.
    pub(crate) fn offer_key(&mut self, key: &Key, mods: ModifiersState) -> Option<bool> {
        let focus = self.offer_focus()?;
        let count = self.offer_view().map_or(0, |view| view.actions.len());
        match key {
            Key::Named(NamedKey::Tab) => {
                let next = if mods.shift_key() {
                    focus.checked_sub(1)
                } else {
                    Some(focus + 1).filter(|next| *next < count)
                };
                self.offer.focus = next;
                Some(true)
            }
            Key::Named(NamedKey::ArrowRight) => {
                self.offer.focus = Some((focus + 1).min(count - 1));
                Some(true)
            }
            Key::Named(NamedKey::ArrowLeft) => {
                self.offer.focus = Some(focus.saturating_sub(1));
                Some(true)
            }
            Key::Named(NamedKey::Enter | NamedKey::Space) => Some(self.press_offer(focus)),
            Key::Named(NamedKey::Escape) => {
                self.offer.focus = None;
                Some(true)
            }
            _ => {
                self.offer.focus = None;
                None
            }
        }
    }

    /// Tab from the results reaches the line's first action (Shift+Tab its
    /// last), when the line has any.
    pub(crate) fn enter_offer(&mut self, backwards: bool) -> bool {
        let count = self.offer_view().map_or(0, |view| view.actions.len());
        if count == 0 {
            return false;
        }
        self.offer.focus = Some(if backwards { count - 1 } else { 0 });
        true
    }
}
