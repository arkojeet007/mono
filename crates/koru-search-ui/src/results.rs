// SPDX-License-Identifier: MPL-2.0

//! The results list, and what stands in its place when there is none.

use koru_i18n::{Key as Word, fill, number, t};

use crate::*;

pub(crate) fn ai_display_hit(hit: &koru_ai_core::AiSearchHit) -> SearchHit {
    SearchHit {
        workspace: format!("ai:chat:{}", hit.chat_id),
        workspace_name: "Koru AI".into(),
        document: Some(hit.chat_id.to_string()),
        node: Some(hit.block_id.to_string()),
        document_kind: "ai_chat".into(),
        mime: None,
        kind: "ai_chat".into(),
        field: if hit.block_id.as_uuid().is_nil() {
            field::TITLE.into()
        } else {
            field::BODY.into()
        },
        title: hit.chat_title.clone(),
        breadcrumb: "Koru AI".into(),
        breadcrumb_spans: Vec::new(),
        snippet: hit.snippet.clone(),
        spans: hit
            .spans
            .iter()
            .map(|span| koru_store_wire::search::MatchSpan {
                start: span.start,
                end: span.end,
            })
            .collect(),
        lifecycle: Lifecycle::Live,
        trashed_at: None,
        trashed_by: None,
        score: f64::from(hit.score),
        observed_modified_at_ms: None,
        workspace_last_used_at_ms: None,
        page: None,
        picture_name: None,
        list: None,
        task: None,
    }
}

/// How long ago `timestamp_ms` was, in the fewest characters.
pub(crate) fn relative_age(timestamp_ms: i64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    koru_i18n::time::relative_narrow(koru_i18n::current(), timestamp_ms, now)
}

impl LauncherSurface {
    pub(crate) fn is_title_match(hit: &SearchHit) -> bool {
        // Compared against the constants, not literals: a token renamed in the
        // wire crate is then a compile error here rather than a row that
        // silently stops rendering as a title.
        //
        // A list's name is its title. So is a task's own text: the store
        // titles a task hit with it, and when that is also what matched, one
        // highlighted line says it rather than two lines saying it twice.
        matches!(
            hit.field.as_str(),
            field::TITLE | field::WORKSPACE | field::TASK_LIST
        ) || (hit.task.is_some() && hit.snippet == hit.title)
    }

    /// **What a screen reader should hear for result `index`**: its title,
    /// where it is, and for a match inside, the words — with the page they
    /// were read from said in words. `None` past the end.
    ///
    /// The row's own name in [`semantics`](Self::semantics).
    pub fn result_accessible_name(&self, index: usize) -> Option<String> {
        let hit = self.page.hits.get(index)?;
        Some(row_text::spoken(
            koru_i18n::current(),
            hit,
            Self::is_title_match(hit),
        ))
    }

    /// **The one empty page that is not an answer.**
    ///
    /// While a workspace this query covers is still being indexed, no hits is a
    /// progress report rather than a verdict. It used to be drawn as *No
    /// current matches. Updating 15 workspace(s)…* — one line, and the half a
    /// person reads first is the half that says there is nothing. Reported as
    /// "searching by hashtag is not working" against a store that had restarted
    /// onto a schema bump: the whole index was being rebuilt, and the document
    /// carrying the tag was not reached for another two minutes.
    ///
    /// `None` once every workspace in scope is current — which is when the real
    /// verdict, with the places left to look, takes over.
    pub(crate) fn indexing_heading(&self) -> Option<String> {
        let lang = koru_i18n::current();
        match self.page.updating_workspaces.len() {
            0 => None,
            1 => Some(t(lang, Word::LchIndexingOne).to_owned()),
            many => Some(fill(
                t(lang, Word::LchIndexingMany),
                &[&number::decimal(lang, many as u64)],
            )),
        }
    }

    /// **The other empty page that is not an answer** (OCR Plan 3.3): while
    /// pictures and PDFs in this query's scope are still being read on this
    /// computer, no hits is *Still reading N of M pictures and PDFs. Results
    /// appear as they are read.* — the same rule as
    /// [`indexing_heading`](Self::indexing_heading), for the same reason. The
    /// heading and the line under it, in the surface's language; `None` once
    /// nothing in scope is left to read here, which is when the real verdict
    /// takes over. What `N` counts is [`offer::left`].
    pub(crate) fn reading_heading(&self) -> Option<(String, String)> {
        if self.query.is_empty() || self.warning_message().is_some() {
            return None;
        }
        offer::empty_progress(
            koru_i18n::current(),
            self.page.reading.as_ref(),
            self.offer.reader.as_ref(),
        )
    }

    /// Whether an empty page is the verdict, with its places left to look —
    /// and so whether those links are there to be pressed. Not while a
    /// workspace is indexing or something is still being read.
    pub(crate) fn empty_page_is_verdict(&self) -> bool {
        self.indexing_heading().is_none() && self.reading_heading().is_none()
    }
}
