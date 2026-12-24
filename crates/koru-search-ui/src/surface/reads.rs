// SPDX-License-Identifier: MPL-2.0

//! What is asked of the Store and what arrives, all of it off the frame loop.

use crate::*;

impl LauncherSurface {
    /// What to send the store.
    ///
    /// **Scope is a set of workspace ids, not a profile and a workspace.** That
    /// is the shape the store's search takes, and the resolution it asks its
    /// caller to do: a workspace-scoped search names one, while a global search
    /// names every eligible workspace owned by its selected profile. Archived
    /// search names only that profile's live archived workspaces.
    /// The workspaces a query — or a tag fetch — is scoped to.
    ///
    /// Shared so the completion list cannot offer tags from workspaces the
    /// search itself would not look in.
    pub(crate) fn scoped_workspaces(&self) -> Vec<WorkspaceId> {
        match &self.scope {
            SearchScope::Global if self.archived_only => self
                .selected_profile
                .map(|profile| self.catalog.archived_workspaces_of(profile))
                .unwrap_or_default(),
            SearchScope::Global => self
                .selected_profile
                .map(|profile| self.catalog.active_workspaces_of(profile))
                .unwrap_or_default(),
            SearchScope::Workspace { workspace, .. } => vec![*workspace],
        }
    }

    pub(crate) fn search_query(&self, offset: usize) -> SearchQuery {
        let workspaces = match &self.scope {
            SearchScope::Global if self.archived_only => self
                .selected_profile
                .map(|profile| self.catalog.archived_workspaces_of(profile))
                .unwrap_or_default(),
            SearchScope::Global => self
                .selected_profile
                .map(|profile| self.catalog.active_workspaces_of(profile))
                .unwrap_or_default(),
            SearchScope::Workspace { workspace, .. } => {
                vec![*workspace]
            }
        };
        let excluded_workspaces = self.excluded_workspace_ids();
        // **The surface parses `/key` and the store does not.** `attributes`
        // already carries a typed filter, so a second text grammar there would
        // make one filter expressible two ways on the wire
        // ([ADR-218](../../../docs/decisions/ADR-201-225.md#adr-218-filterchooser--the-search-box-parses-its-own-key-filters-and-the-chooser-is-built-from-the-definitions)). `#tag`
        // is the exception and still travels inside `text`, because the store
        // has lifted it out since ADR-184.
        let (text, attributes) = filters::split(&self.query.value(), &self.definitions);
        SearchQuery {
            text,
            entity_picker: false,
            workspaces,
            excluded_workspaces,
            lifecycle: self.lifecycle,
            kinds: Vec::new(),
            // Empty on purpose: a `#tag` the person typed travels inside
            // `text` and is split out into this filter by the store
            // (`koru_search::query`), so the surface stays a text box and
            // the grammar has one home. A chip UI that filters without the
            // person typing `#` is what would fill this in.
            tags: Vec::new(),
            attributes,
            // **This surface asks for both.** A list is a result of its own,
            // above everything, and a task is a task. Agents and the entity
            // picker ask for neither and are answered as they always were.
            include_lists: true,
            task_results: true,
            sort: self.sort,
            page_size: if self.query.is_empty() { 3 } else { 50 },
            offset,
            request_seq: self.request_seq,
        }
    }

    /// Facets eligible for the ordinary workspace filter.
    ///
    /// The store may calculate facets across every indexed partition even
    /// when the result query excludes some partitions. The lifecycle catalog
    /// is authoritative here too: one projection feeds geometry, input and
    /// painting so a hidden row cannot remain keyboard- or click-actionable.
    pub(crate) fn workspace_facets(&self) -> impl Iterator<Item = &SearchFacet> {
        self.facets.workspaces.iter().filter(|facet| {
            WorkspaceId::parse(&facet.workspace).is_some_and(|id| {
                self.catalog.is_active(id)
                    && self
                        .selected_profile
                        .is_none_or(|profile| self.catalog.owner_of(id) == Some(profile))
            })
        })
    }

    /// The scope decides which tag tables and which attribute definitions are
    /// on offer, so a change to it throws the cached lists away rather than
    /// completing against workspaces the search itself would no longer look in.
    pub(crate) fn invalidate_scope_tables(&mut self) {
        self.tags.clear();
        self.definitions.clear();
        self.scope_tables_requested = false;
        self.close_tag_completion();
        self.close_filter_completion();
    }

    pub(crate) fn select_profile(&mut self, profile: ProfileId) {
        self.selected_profile = Some(profile);
        self.scope = SearchScope::Global;
        self.archived_only = false;
        self.filters.clear();
        self.invalidate_scope_tables();
        remember_session_profile(Some(profile));
    }

    pub(crate) fn profile_selected(&self, profile: ProfileId) -> bool {
        self.selected_profile == Some(profile)
    }

    /// Every workspace this session has been told to leave out directly.
    pub(crate) fn excluded_workspace_ids(&self) -> Vec<WorkspaceId> {
        let mut excluded: Vec<WorkspaceId> = self
            .filters
            .excluded_workspaces()
            .iter()
            .filter_map(|id| WorkspaceId::parse(id))
            .collect();
        excluded.sort_by_key(|id| id.to_storage());
        excluded.dedup();
        excluded
    }

    pub(crate) fn refresh(&mut self) {
        self.refresh_directory_results();
        // The words are a note about something pasted: nothing is looked for.
        if self.pasted.is_some() {
            return;
        }
        self.request_seq = self.request_seq.wrapping_add(1);
        // Empty workspace scope means *every partition the index knows*. Do
        // not issue that query before the catalog can name archived and softly
        // deleted workspaces for exclusion.
        if matches!(self.scope, SearchScope::Global) && !self.catalog_ready && self.reader.is_some()
        {
            self.pending_read = None;
            self.answered = None;
            self.set_replacing(Some(self.request_seq));
            return;
        }
        if matches!(self.scope, SearchScope::Global) {
            let searchable = self.selected_profile.map(|profile| {
                if self.archived_only {
                    self.catalog.archived_workspaces_of(profile)
                } else {
                    self.catalog.active_workspaces_of(profile)
                }
            });
            // Empty workspace scope means every indexed partition. Until a
            // profile is selected, or when it owns no eligible workspace, the
            // safe query is no query at all.
            if searchable.as_ref().is_none_or(Vec::is_empty) {
                self.pending_read = None;
                self.set_replacing(None);
                self.page.hits.clear();
                self.page.next_offset = None;
                self.next_cursor = None;
                self.ai_targets.clear();
                return;
            }
        }
        let query = self.search_query(0);
        // Keep the last complete page mounted while the newest query runs. A
        // replacement read disables activation until its matching response is
        // applied, so stable painting never makes an old result actionable for
        // new query text.
        self.page.next_offset = None;
        self.next_cursor = None;
        self.page.corrected_query = None;
        // What the page says besides its rows stays too, while only the words
        // changed: taken away and put back on every key, it flickers. An
        // answer about another place says nothing about this one.
        let looked = without_words(query.clone());
        if self
            .answered
            .as_ref()
            .is_none_or(|old| old.looked != looked)
        {
            self.answered = None;
            self.page.updating_workspaces.clear();
        }
        self.request_read(SearchReadKind::FederatedPage {
            query,
            append: false,
            include_ai: self.include_ai,
            cursor: None,
            profile: self.selected_profile,
            recents: self.wants_recents(),
        });
    }

    pub(crate) fn request_read(&mut self, kind: SearchReadKind) {
        let seq = self.request_seq;
        let replaces = matches!(
            &kind,
            SearchReadKind::Page { append: false, .. }
                | SearchReadKind::FederatedPage { append: false, .. }
        );
        let sent = self
            .reader
            .as_ref()
            .is_some_and(|reader| reader.request(seq, kind));
        self.pending_read = sent.then_some(seq);
        if replaces {
            self.set_replacing(sent.then_some(seq));
            if !sent {
                self.page.hits.clear();
            }
        }
    }

    /// A read is replacing the list, or no longer is. The wait is counted from
    /// the first of several in a row: typing on does not start it again.
    pub(crate) fn set_replacing(&mut self, seq: Option<u64>) {
        self.pending_replace = seq;
        self.replacing_since = seq.map(|_| self.replacing_since.unwrap_or_else(Instant::now));
        if seq.is_none() {
            // Every edit asks again, so the answer is to the words there now.
            self.answered = Some(Answered {
                words: self.query.raw_text().trim().to_owned(),
                looked: without_words(self.search_query(0)),
            });
        }
    }

    /// Nothing on screen answers the question being asked: the first one, or
    /// one about another place.
    pub(crate) fn first_answer_pending(&self) -> bool {
        self.replacing_results() && self.answered.is_none()
    }

    pub(crate) fn replacing_results(&self) -> bool {
        self.pending_replace.is_some()
    }

    pub(crate) fn apply_ready_reads(&mut self) -> bool {
        let mut changed = false;
        let mut continue_selection_restore = false;
        let mut refresh_after_catalog = false;
        let mut refresh_after_install = false;
        let Some(reader) = &self.reader else {
            return false;
        };
        let responses = reader.drain();
        for response in responses {
            // The catalog answers no query, so it is not matched against the
            // one in flight — it simply arrives.
            if let SearchReadResult::ScopeTables { tags, definitions } = response.result {
                let filters_changed = self.definitions != definitions;
                self.tags = tags;
                self.definitions = definitions;
                // The token under the caret may already be waiting on this.
                self.refresh_completions();
                // **And so may the query already in flight.** Until the
                // definitions arrived, `/priority high` was ordinary text and
                // was searched for as such; now it is a filter, and nothing
                // else will ask again.
                if filters_changed && !self.query.is_empty() {
                    changed = true;
                    self.refresh();
                }
                continue;
            }
            if let SearchReadResult::RecentsCleared { profile, result } = response.result {
                match result {
                    Ok(cleared_at_ms) => self.recents_cleared = Some((profile, cleared_at_ms)),
                    // Nothing was forgotten, so what was there is shown again.
                    Err(error) => {
                        crate::search_debug!(
                            "[Koru][search-recent][pid={}] not cleared: {error}",
                            std::process::id(),
                        );
                        self.refresh();
                    }
                }
                changed = true;
                continue;
            }
            if let SearchReadResult::Reader(result) = response.result {
                refresh_after_install |= self.reader_answered(result);
                changed = true;
                continue;
            }
            if let SearchReadResult::Catalog(catalog) = response.result {
                self.pending_catalog = false;
                let was_ready = self.catalog_ready;
                self.catalog_ready = catalog.ready();
                self.catalog = catalog;
                if self.catalog_ready {
                    let selected = match &self.scope {
                        SearchScope::Workspace { profile, .. } => Some(*profile),
                        SearchScope::Global => self
                            .selected_profile
                            .filter(|profile| self.catalog.has_profile(*profile))
                            .or_else(|| self.catalog.profiles().first().map(|(id, _)| *id)),
                    };
                    if self.selected_profile != selected {
                        self.selected_profile = selected;
                        remember_session_profile(selected);
                    }
                    self.unavailable = None;
                    refresh_after_catalog = !was_ready && matches!(self.scope, SearchScope::Global);
                } else if matches!(self.scope, SearchScope::Global) {
                    self.unavailable = Some(
                        koru_i18n::t(koru_i18n::current(), koru_i18n::Key::LchCatalogDown)
                            .to_owned(),
                    );
                    self.page.hits.clear();
                    self.set_replacing(None);
                }
                changed = true;
                continue;
            }
            if self.pending_read != Some(response.seq) {
                continue;
            }
            self.pending_read = None;
            match response.result {
                SearchReadResult::Page {
                    append,
                    result: Ok(answer),
                } if answer.page.request_seq == response.seq => {
                    let mut page = answer.page;
                    // The store answered, so whatever it was refusing before is
                    // over.
                    self.unavailable = None;
                    if let Some(facets) = answer.facets {
                        self.facets = facets;
                    }
                    if let Some(recent_queries) = answer.recent_queries {
                        self.recent_queries = recent_queries;
                    }
                    if append {
                        self.page.hits.append(&mut page.hits);
                        self.page.next_offset = page.next_offset;
                        self.page.updating_workspaces = page.updating_workspaces;
                        self.page.reading = page.reading;
                        self.page.request_seq = response.seq;
                    } else {
                        self.page = page;
                        self.set_replacing(None);
                    }
                    keep_top_hit_per_target(&mut self.page.hits);
                    drop_hidden_kinds(&mut self.page.hits);
                    if self.selection_restore.is_some() {
                        continue_selection_restore = self.apply_selection_restore();
                    } else {
                        self.reveal_selected();
                        self.remember_current_selection();
                    }
                    changed = true;
                }
                SearchReadResult::Page {
                    append: false,
                    result: Err(error),
                    ..
                } => {
                    // **A store that is down is not an empty page.** Clearing
                    // the hits and saying nothing paints "No results", which is
                    // a claim about somebody's writing; this is a fact about
                    // ours, and the surface says which.
                    if store::unavailable(&error) {
                        self.unavailable = Some(
                            koru_i18n::t(koru_i18n::current(), koru_i18n::Key::LchStoreDown)
                                .to_owned(),
                        );
                    } else {
                        crate::search_debug!(
                            "[Koru][search-read][pid={}] query failed: {error}",
                            std::process::id(),
                        );
                        self.unavailable = None;
                    }
                    self.page.hits.clear();
                    self.set_replacing(None);
                    changed = true;
                }
                SearchReadResult::Page { .. } => {}
                SearchReadResult::FederatedPage {
                    append,
                    result: Ok(answer),
                } if answer.page.request_seq == response.seq => {
                    let mut converted = Vec::with_capacity(answer.page.hits.len());
                    let mut targets = HashMap::new();
                    for hit in answer.page.hits {
                        match hit {
                            koru_api_client::FederatedSearchHit::Store { hit } => {
                                converted.push(hit);
                            }
                            koru_api_client::FederatedSearchHit::Ai { hit } => {
                                let display = ai_display_hit(&hit);
                                targets.insert(
                                    hit_key(&display),
                                    (hit.chat_id, hit.message_id, hit.block_id, hit.profile_id),
                                );
                                converted.push(display);
                            }
                        }
                    }
                    self.unavailable = None;
                    if let Some(facets) = answer.facets {
                        self.facets = facets;
                    }
                    if let Some(recent_queries) = answer.recent_queries {
                        self.recent_queries = recent_queries;
                    }
                    if let Some(recents) = answer.recents {
                        self.recents = Some(recents);
                        // No mark at all says nothing was ever cleared, which
                        // is nothing to act on.
                        if let (Some(profile), Some(at)) =
                            (self.selected_profile, answer.recents_cleared_at_ms)
                        {
                            self.recents_cleared = Some((profile, at));
                        }
                    }
                    if append {
                        self.page.hits.append(&mut converted);
                        self.ai_targets.extend(targets);
                    } else {
                        self.page.hits = converted;
                        self.ai_targets = targets;
                        self.set_replacing(None);
                    }
                    self.next_cursor = answer.page.next_cursor;
                    self.page.next_offset = None;
                    self.page.updating_workspaces = answer.page.updating_workspaces;
                    self.page.corrected_query = answer.page.corrected_query;
                    // The counts are about the workspaces this query named:
                    // the profile's, or the one workspace (OCR Plan 2.4).
                    self.page.reading = answer.page.reading;
                    self.page.request_seq = response.seq;
                    keep_top_hit_per_target(&mut self.page.hits);
                    drop_hidden_kinds(&mut self.page.hits);
                    if self.selection_restore.is_some() {
                        continue_selection_restore = self.apply_selection_restore();
                    } else {
                        self.reveal_selected();
                        self.remember_current_selection();
                    }
                    changed = true;
                }
                SearchReadResult::FederatedPage {
                    append: false,
                    result: Err(error),
                } => {
                    if store::unavailable(&error) {
                        self.unavailable = Some(
                            koru_i18n::t(koru_i18n::current(), koru_i18n::Key::LchStoreDown)
                                .to_owned(),
                        );
                    } else {
                        crate::search_debug!(
                            "[Koru][search-read][pid={}] federated query failed: {error}",
                            std::process::id(),
                        );
                        self.unavailable = None;
                    }
                    self.page.hits.clear();
                    self.ai_targets.clear();
                    self.next_cursor = None;
                    self.set_replacing(None);
                    changed = true;
                }
                SearchReadResult::FederatedPage { .. } => {}
                // Handled above, before the `seq` match.
                SearchReadResult::Catalog(_) => {}
                // This surface asks for no outline. An entity picker does, and
                // it drains its own reader.
                SearchReadResult::Outline { .. } => {}
                SearchReadResult::DocumentFaces(_) => {}
                // Handled above, before the `seq` match, for the same reason
                // the catalog is: it answers no query.
                SearchReadResult::ScopeTables { .. } => {}
                // Handled above, before the `seq` match: it answers no query.
                SearchReadResult::Reader(_) => {}
                SearchReadResult::RecentsCleared { .. } => {}
            }
        }
        if continue_selection_restore && self.pending_read.is_none() {
            self.load_more();
        }
        if refresh_after_catalog || refresh_after_install {
            self.refresh();
        }
        // A new answer's counts may put the line on screen; it needs the
        // reader's state to say what (its size, a download's progress).
        self.ask_reader_state();
        changed
    }

    /// Refresh a retained in-app search before showing it again. The query,
    /// selection, and lifecycle stay local to this reusable surface, while the
    /// result page is rebuilt from the latest committed index generation.
    pub fn resume(&mut self) {
        self.prepare_selection_restore();
        self.offer_last_query();
        if let Some(reader) = &self.reader {
            reader.request_catalog();
            self.pending_catalog = true;
            if matches!(self.scope, SearchScope::Global) {
                self.catalog_ready = false;
            }
        }
        self.refresh();
    }

    pub(crate) fn search_archived_workspaces(&mut self) {
        self.scope = SearchScope::Global;
        self.archived_only = true;
        self.reset_selection();
        self.clear_selection_memory();
        self.filters.clear();
        self.menu = SearchMenu::None;
        self.refresh();
    }

    /// Whether this surface will talk to a store at all.
    ///
    /// Exists so a **host's** tests can assert they are not about to query a
    /// developer's real index — see [`start_reader`](Self::start_reader) for why
    /// the host cannot check that any other way.
    pub fn has_reader(&self) -> bool {
        self.reader.is_some()
    }

    /// Which workspace this surface is scoped to, if it is scoped to one.
    ///
    /// **Public, and it used to be `#[cfg(test)]`.** A host's tests ask it —
    /// `mainview/tests.rs` checks that reopening a search window keeps its
    /// scope — and that worked only while the surface and those tests were one
    /// crate. A `#[cfg(test)]` item does not exist for anybody else, which is
    /// the kind of thing an extraction finds and nothing else does.
    pub(crate) fn load_more(&mut self) {
        let Some(cursor) = self.next_cursor.clone() else {
            return;
        };
        self.request_seq = self.request_seq.wrapping_add(1);
        let query = self.search_query(0);
        self.request_read(SearchReadKind::FederatedPage {
            query,
            append: true,
            include_ai: self.include_ai,
            cursor: Some(cursor),
            profile: self.selected_profile,
            recents: false,
        });
    }

    pub(crate) fn refresh_after_filter_change(&mut self) {
        let before = std::mem::take(&mut self.page.hits);
        let remaining: Vec<_> = before
            .iter()
            .filter(|hit| self.filters.allows(hit))
            .cloned()
            .collect();
        let remaining_keys: Vec<_> = remaining.iter().map(hit_key).collect();
        self.exiting
            .begin(before.iter().map(hit_key), &remaining_keys, Instant::now());
        self.exiting_hits = before
            .into_iter()
            .enumerate()
            .filter(|(_, hit)| !self.filters.allows(hit))
            .collect();
        self.page.hits = remaining;
        self.request_seq = self.request_seq.wrapping_add(1);
        let query = self.search_query(0);
        self.page.next_offset = None;
        self.next_cursor = None;
        self.request_read(SearchReadKind::FederatedPage {
            query,
            append: false,
            include_ai: self.include_ai,
            cursor: None,
            profile: self.selected_profile,
            recents: self.wants_recents(),
        });
    }

    pub(crate) fn reset_filters(&mut self) {
        self.filters.clear();
        self.archived_only = false;
        self.lifecycle = LifecycleFilter::Live;
        self.menu = SearchMenu::None;
        self.refresh();
    }

    pub(crate) fn toggle_deleted_pages(&mut self) {
        self.lifecycle = match self.lifecycle {
            LifecycleFilter::Live => LifecycleFilter::Trash,
            LifecycleFilter::Trash | LifecycleFilter::All => LifecycleFilter::Live,
        };
        self.reset_selection();
        self.clear_selection_memory();
        self.menu = SearchMenu::None;
        self.refresh();
    }

    pub(crate) fn filters_resettable(&self) -> bool {
        self.filters.active() || self.archived_only || self.lifecycle != LifecycleFilter::Live
    }
}

/// `query` as it would be with any other words.
fn without_words(query: SearchQuery) -> SearchQuery {
    SearchQuery {
        text: String::new(),
        request_seq: 0,
        ..query
    }
}
