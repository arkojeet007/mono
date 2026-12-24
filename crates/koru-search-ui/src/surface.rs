// SPDX-License-Identifier: MPL-2.0

//! The surface as a host drives it: built, sized, woken, drawn, and asked what
//! the person chose.

mod completion;
mod reads;
mod selection;

use crate::*;

/// What a host drives, and what it gets back.
///
/// **Inherent, not a trait.** These were `koru_workspace_host::View`'s until stage 5,
/// and seven of them took a `&mut WorkspaceDoc` or a `&Workspace` that this
/// surface never read — it is a list of results over an HTTP query, and the
/// document under the window is nothing to do with it. Each host writes the
/// adapter its own loop wants: `apps/koru` an `impl View`, the agent a
/// `WindowApp`. Every method still answers **whether anything changed**, so a
/// host redraws only when it must.
impl LauncherSurface {
    /// **The query box and the engine that lays it out**, for a host routing a
    /// dictation into it.
    ///
    /// Two `&mut` borrows of disjoint fields, which is why this answers a pair
    /// rather than `&mut self` — the field cannot lay itself out, and this
    /// surface owns its own [`TextEngine`] rather than borrowing the
    /// container's.
    pub fn dictation_field(&mut self) -> (&mut TextInput, &mut TextEngine) {
        (&mut self.query, &mut self.engine)
    }

    /// Open a provisional dictation in the query box.
    pub fn begin_dictation(&mut self) -> bool {
        if self.progress.is_some() {
            return false;
        }
        self.query.begin_composition(&mut self.engine)
    }

    /// Replace the provisional query without searching every intermediate
    /// recognition hypothesis.
    pub fn update_dictation(&mut self, text: &str) {
        self.query.update_composition(&mut self.engine, text);
    }

    /// Commit the final query and run the same refresh as a keyboard edit.
    pub fn commit_dictation(&mut self, text: &str) {
        let before = self.query.raw_text().to_owned();
        self.query.commit_composition(&mut self.engine, text);
        if self.query.raw_text() != before {
            self.query_changed(&before);
        }
        self.refresh_completions();
    }

    /// Discard the provisional query without changing the result set.
    pub fn cancel_dictation(&mut self) {
        self.query.cancel_composition(&mut self.engine);
    }

    pub fn new() -> Self {
        Self::new_at(None)
    }

    /// Show or clear a host-detected Store availability warning.
    ///
    /// `true` means the visible surface changed. Results are cleared while the
    /// Store is unavailable so an old page cannot look current beneath the
    /// warning.
    pub fn set_availability_warning(&mut self, warning: Option<String>) -> bool {
        if self.unavailable == warning {
            return false;
        }
        self.unavailable = warning;
        if self.unavailable.is_some() {
            self.page.hits.clear();
            self.set_replacing(None);
        }
        true
    }

    pub fn availability_warning(&self) -> Option<&str> {
        self.unavailable.as_deref()
    }

    /// Show or clear a warning owned by the embedding host.
    pub fn set_host_warning(&mut self, warning: Option<String>) -> bool {
        if self.host_warning == warning {
            return false;
        }
        self.host_warning = warning;
        true
    }

    pub fn host_warning(&self) -> Option<&str> {
        self.host_warning.as_deref()
    }

    pub(crate) fn warning_message(&self) -> Option<&str> {
        self.host_warning
            .as_deref()
            .or_else(|| self.unavailable.as_deref())
            .or_else(|| {
                self.paste_failed
                    .then(|| koru_i18n::t(koru_i18n::current(), koru_i18n::Key::LchPasteFailed))
            })
    }

    /// A surface that queries the store at `root`, which is what a host launched
    /// with `--root` passes.
    ///
    /// **Separate from [`new`](Self::new) rather than a parameter on it**, so
    /// the thirty-odd tests that build a surface say nothing about roots and
    /// only the two real hosts — the app's adapter and the agent's overlay —
    /// carry one. `new()` is `new_at(None)`, which is the shared store: the
    /// answer every caller had before this existed.
    pub fn new_at(root: Option<std::path::PathBuf>) -> Self {
        Self::with_scope_at(SearchScope::Global, root)
    }

    /// **No reader under test, and the reason is not tidiness.**
    ///
    /// `SearchReader::start` spawns two threads that dial whatever store is
    /// listening on this channel — and on a developer's machine that is their
    /// *real* store, with their real documents in it. Thirty-odd unit tests
    /// build a surface, so a `cargo test` run was issuing a landing-page query
    /// against it and could record a navigation in its history. The tests that
    /// need a reader install one with `SearchReader::test_pair`, which is what
    /// makes this safe as well as correct.
    ///
    /// ## `cfg(test)` alone stopped being enough when this became a crate
    ///
    /// **A dependency is never compiled with `cfg(test)`.** It is set for the
    /// crate cargo is testing and for nothing it links, so the moment the
    /// surface moved out of `apps/koru` this guard silently stopped covering
    /// that app's tests — which are most of the thirty-odd. The behaviour would
    /// have come back exactly as it was, and only on a machine with a store
    /// running, which is every developer's.
    ///
    /// Hence the feature. `apps/koru` turns `no-reader` on as a
    /// **dev-dependency**, and resolver 2+ keeps a dev-only feature out of the
    /// normal build — so its tests get no reader and its binary is unchanged.
    /// A host that forgets is not silently unsafe: its own tests are, which is
    /// what `a_surface_built_under_test_dials_nothing` exists to catch.
    /// **`cfg!`, not `#[cfg]`.** Two bodies would delete the only caller of
    /// `SearchReader::start` under the feature, and every function it reaches
    /// would warn as dead — so the guard would arrive with a page of noise for
    /// somebody to silence with `allow(dead_code)`, which is how a real one
    /// gets hidden later. This compiles both paths and folds the constant.
    pub(crate) fn start_reader(root: Option<std::path::PathBuf>) -> Option<SearchReader> {
        if cfg!(any(test, feature = "no-reader")) {
            return None;
        }
        SearchReader::start(root)
            .map_err(|error| {
                eprintln!("warning: search reader could not start: {error}");
                error
            })
            .ok()
    }

    pub(crate) fn with_scope_at(scope: SearchScope, root: Option<std::path::PathBuf>) -> Self {
        let mut engine = TextEngine::new();
        let session = initial_session_state();
        let query = TextInput::with_text(&mut engine, theme::role::ui(), &session.query);
        let reader = Self::start_reader(root.clone());
        let catalog_ready = reader.is_none();
        let selected_profile = match &scope {
            SearchScope::Workspace { profile, .. } => Some(*profile),
            SearchScope::Global => session.profile.as_deref().and_then(ProfileId::parse),
        };
        let mut surface = Self {
            directory: directory_search::DirectoryResults::new(root),
            query,
            page: SearchPage {
                hits: Vec::new(),
                next_offset: None,
                updating_workspaces: Vec::new(),
                corrected_query: None,
                reading: None,
                request_seq: 0,
            },
            next_cursor: None,
            include_ai: session.include_ai,
            ai_targets: HashMap::new(),
            selected: None,
            column: 0,
            scroll: 0.0,
            hot: None,
            laid: view::Laid::default(),
            viewport: (860.0, 620.0),
            engine,
            pointer: (0.0, 0.0),
            scope,
            lifecycle: LifecycleFilter::Live,
            archived_only: false,
            scope_home: None,
            facets: SearchFacets::default(),
            catalog: Catalog::default(),
            catalog_ready,
            selected_profile,
            unavailable: None,
            host_warning: None,
            not_sent: Vec::new(),
            progress: None,
            recent_queries: Vec::new(),
            pinned: Vec::new(),
            filters: FilterState::default(),
            sort: session.sort,
            menu: SearchMenu::None,
            tags: Vec::new(),
            definitions: Vec::new(),
            scope_tables_requested: false,
            tag_hits: Vec::new(),
            tag_token: None,
            filter_context: None,
            filter_hits: Vec::new(),
            menu_scroll: 0.0,
            temporal: None,
            menu_selected: None,
            frame: LauncherFrame::default(),
            hosted: mode::Hosted::default(),
            destinations: Vec::new(),
            new_defaults: None,
            host: None,
            places: Vec::new(),
            leading: Vec::new(),
            trailing: Vec::new(),
            recents: None,
            recents_cleared: None,
            remembered: false,
            last_query: session.query.clone(),
            settled_query: String::new(),
            clock: || chrono::Local::now().naive_local(),
            action: None,
            pasted: None,
            reading_clipboard: None,
            paste_failed: false,
            placeholder: None,
            tooltip: Tooltip::default(),
            exiting: ExitList::new(),
            exiting_hits: Vec::new(),
            scroll_drag: None,
            request_seq: 0,
            pending_read: None,
            pending_replace: None,
            replacing_since: None,
            answered: None,
            said_searching: false,
            pending_catalog: reader.is_some(),
            selection_restore: session.selection,
            reader,
            offer: offer::Offer::default(),
            target: None,
            window_request: None,
        };
        // Asked once, up front: the filter menus need it and nothing else does.
        if let Some(reader) = &surface.reader {
            reader.request_catalog();
        }
        surface.selection_restore = surface
            .selection_restore
            .take()
            .filter(|selection| selection.context == surface.selection_context());
        surface.offer_last_query();
        surface.refresh();
        surface.lay_out();
        surface
    }

    pub fn for_workspace(profile: ProfileId, workspace: WorkspaceId, name: String) -> Self {
        Self::for_workspace_at(profile, workspace, name, None)
    }

    /// [`for_workspace`](Self::for_workspace) against the store at `root`. The
    /// scoped twin of [`new_at`](Self::new_at); see it for why the root is a
    /// second constructor rather than a parameter on the first.
    pub fn for_workspace_at(
        profile: ProfileId,
        workspace: WorkspaceId,
        name: String,
        root: Option<std::path::PathBuf>,
    ) -> Self {
        Self::with_scope_at(
            SearchScope::Workspace {
                profile,
                workspace,
                name,
            },
            root,
        )
    }

    /// **This surface is inside Koru's window**: as the page of a new tab, or
    /// as the panel over it. `Shift+↵` opens beside what is open, and Recent
    /// holds everything the device opened.
    pub fn host_in_app(&mut self, frame: LauncherFrame) {
        self.host_as(mode::Hosted::InApp, frame);
    }

    /// **This surface is over the whole screen**, with no window of Koru's
    /// behind it: it lists what was opened in every workspace, and asks which
    /// one new things go to ([`destination`](Self::destination)).
    pub fn host_everywhere(&mut self) {
        self.host_as(mode::Hosted::Everywhere, LauncherFrame::Compact);
    }

    fn host_as(&mut self, hosted: mode::Hosted, frame: LauncherFrame) {
        self.hosted = hosted;
        self.frame = frame;
        self.offer_last_query();
        self.reset_selection();
        self.refresh();
        self.lay_out();
    }

    /// What the New tiles start by default. Until this is said there are no
    /// tiles, no commands, and nothing the typed words can become.
    pub fn set_new_defaults(&mut self, defaults: Option<NewDefaults>) {
        self.new_defaults = defaults;
        self.match_offers();
    }

    /// Who answers for what this surface cannot know ([`LauncherHost`]).
    pub fn set_host(&mut self, host: Box<dyn LauncherHost>) {
        self.host = Some(host);
        self.match_offers();
    }

    /// The host's places: listed first among the results while the query
    /// spells their name. See [`Place`].
    pub fn set_places(&mut self, places: Vec<Place>) {
        self.places = places;
        self.match_offers();
    }

    /// When Recent was last cleared, as the gateway marks it, and for which
    /// profile. **Compare it for difference, never for order.** A host that
    /// remembers opened things itself forgets them when this changes.
    pub fn recents_cleared(&self) -> Option<(ProfileId, i64)> {
        self.recents_cleared
    }

    /// The page is in front again: ask once more for what it lists. Words
    /// being typed are left alone.
    pub fn revisit(&mut self) {
        if self.query.is_empty() {
            self.refresh();
        }
    }

    /// Whether nothing is typed.
    pub fn query_is_empty(&self) -> bool {
        self.query.is_empty()
    }

    /// What was typed has been made into something here: the box is empty
    /// again, and the words are not offered as the last search.
    /// Nothing pasted is held any more either.
    pub fn clear_words(&mut self) {
        self.pasted = None;
        self.forget_captured();
        self.set_query_text("");
        self.refresh();
    }

    /// The host's words in the empty box (*Search or type a command*), in
    /// place of the surface's scope-shaped ones.
    pub fn set_placeholder(&mut self, placeholder: Option<String>) {
        self.placeholder = placeholder;
    }

    /// What the person asked for that is no search result, once.
    pub fn take_action(&mut self) -> Option<LauncherAction> {
        self.action.take()
    }

    pub(crate) fn paint(&mut self, canvas: &mut Scene, root: Affine, caret_on: bool) {
        scene::fill(
            canvas,
            root,
            theme::p().bg,
            &scene::rect(0.0, 0.0, self.viewport.0, self.viewport.1),
        );
        self.paint_tree(canvas, root, caret_on);
        self.paint_exiting(canvas, root);
        if self.menu != SearchMenu::None {
            self.paint_popover(canvas, root);
        }
        self.tooltip.draw(
            canvas,
            root,
            &mut self.engine,
            Rect::new(0.0, 0.0, self.viewport.0, self.viewport.1),
            Instant::now(),
        );
    }

    pub fn set_viewport(&mut self, w: f32, h: f32) {
        self.viewport = (w, h);
        self.lay_out();
    }

    pub fn invalidate(&mut self) {
        self.engine.clear_pill_cache();
    }

    pub fn maintenance_deadline(&self) -> Option<Instant> {
        let now = Instant::now();
        let read = (self.pending_read.is_some() || self.pending_catalog || self.reads_clipboard())
            .then(|| now + READ_POLL);
        // **The slide needs a wake as well as an `animating`.** One host reads
        // `animating`, the other only asks for a deadline — so a step that
        // announced itself in one place and not the other would slide in
        // `apps/koru` and jump in the agent's overlay.
        let sliding = self
            .temporal
            .as_ref()
            .is_some_and(|picker| picker.animating(now))
            .then(|| now + READ_POLL);
        [
            self.directory_deadline(),
            read,
            sliding,
            self.exiting.deadline(),
            self.tooltip.maintenance_deadline(),
            // A download's progress, or a catalog being read; nothing else
            // about the line is polled.
            self.offer.poll_deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    pub fn maintain(&mut self, now: Instant) -> bool {
        let sliding = self
            .temporal
            .as_ref()
            .is_some_and(|picker| picker.animating(now));
        if self.offer.poll_deadline().is_some_and(|due| due <= now) {
            self.offer.poll_taken();
            if self
                .reader
                .as_ref()
                .is_some_and(|reader| reader.request_reader(offer::ReaderCommand::Read))
            {
                self.offer.asked();
            }
        }
        let mut changed = self.poll_clipboard();
        changed |= self.apply_ready_reads() || self.tooltip.maintain(now) || sliding;
        changed |= self.maintain_directory_results(now);
        let searching = self.searching_for_long();
        changed |= searching != self.said_searching;
        self.said_searching = searching;
        if self.exiting.maintain(now) {
            self.exiting_hits.clear();
            return true;
        }
        changed
    }

    pub fn animating(&self) -> bool {
        let now = Instant::now();
        self.exiting.animating()
            || self.tooltip.animating(now)
            // **Returns to `false` when the step lands.** ADR-26 makes this the
            // one exception to drawing only on change, and a surface that never
            // stops asking burns a core.
            || self
                .temporal
                .as_ref()
                .is_some_and(|picker| picker.animating(now))
    }

    pub fn draw(&mut self, canvas: &mut Scene, root: Affine, caret_on: bool, pointer: (f32, f32)) {
        self.pointer = pointer;
        self.paint(canvas, root, caret_on);
    }

    pub fn is_global_search(&self) -> bool {
        true
    }

    /// A result the person chose, taken by the asking. The host opens it.
    pub fn take_target(&mut self) -> Option<Target> {
        self.target.take()
    }

    pub fn take_window_request(&mut self) -> Option<WindowRequest> {
        self.window_request.take()
    }
}
