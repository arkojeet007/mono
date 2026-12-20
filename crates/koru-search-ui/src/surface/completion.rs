// SPDX-License-Identifier: MPL-2.0

//! What the caret is in the middle of: a `#tag`, a `/key`, or a date.

use crate::*;

impl LauncherSurface {
    /// Recompute the `#tag` completion from the query box, and open or close
    /// the popover to match. Called after anything that can move the caret or
    /// change the text.
    ///
    /// **The token rule is `koru-tagname`'s**, the same function the store's
    /// query parser uses to decide what is a filter — so the box never offers
    /// a completion that would not become one.
    pub(crate) fn refresh_tag_completion(&mut self) {
        // **`raw_text`, never `value`.** `value` trims, and the caret is an
        // offset into the untrimmed buffer — so on `#fu ` the trimmed text is
        // shorter than the caret, which clamps back inside the token and holds
        // the panel open over a token the person has already typed past.
        let text = self.query.raw_text().to_owned();
        let token = koru_tagname::hash_token_at(&text, self.query.caret());
        let Some(range) = token else {
            self.close_tag_completion();
            return;
        };
        // Ask for the table the first time one is wanted, not on open: a
        // surface nobody types a `#` into never pays for it.
        if !self.scope_tables_requested {
            self.request_scope_tables();
        }
        let typed = &text[range.start + 1..range.end];
        let query = koru_tagname::fold_segments(typed);
        self.tag_hits = self
            .tags
            .iter()
            .enumerate()
            .filter(|(_, tag)| koru_tagname::matches_query(&query, &tag.folded))
            .map(|(i, _)| i)
            .collect();
        if self.tag_hits.is_empty() {
            self.close_tag_completion();
            return;
        }
        self.tag_token = Some(range);
        // Only this popover may be open, and opening it must not disturb a
        // selection the results list is holding.
        if self.menu != SearchMenu::Tags {
            self.menu = SearchMenu::Tags;
            self.menu_scroll = 0.0;
        }
        self.menu_selected = Some(0);
    }

    pub(crate) fn close_tag_completion(&mut self) {
        self.tag_hits.clear();
        self.tag_token = None;
        if self.menu == SearchMenu::Tags {
            self.menu = SearchMenu::None;
            self.menu_selected = None;
        }
    }

    /// Replace the token under the caret with the chosen tag and close.
    ///
    /// A trailing space is written with it, so the next word starts cleanly and
    /// a second `#` reopens the list for another facet. Choosing commits and
    /// closes for the same reason the editor's `#tag` grammar does: the panel
    /// sits over the results, and one token is one answer.
    pub(crate) fn apply_tag_completion(&mut self, row: usize) {
        let (Some(range), Some(&index)) = (self.tag_token.clone(), self.tag_hits.get(row)) else {
            return;
        };
        let Some(tag) = self.tags.get(index) else {
            return;
        };
        // Raw, for the same reason `refresh_tag_completion` reads raw: the
        // range came from the untrimmed buffer, and the trailing space this
        // writes is exactly what `value` would take away.
        let mut text = self.query.raw_text().to_owned();
        text.replace_range(range.clone(), &format!("#{} ", tag.name));
        let caret = range.start + tag.name.len() + 2;
        self.query.set_text(&mut self.engine, &text);
        self.query.select_range(&mut self.engine, caret..caret);
        remember_session_query(self.query.raw_text());
        self.close_tag_completion();
        // **The text changed, so the answer has to** — the same rule
        // `apply_filter_completion` states, and for the same reason: a chosen
        // tag is not a typing aid that waits for the next keystroke to take
        // effect. Without this the page under the panel is the *previous*
        // query's, which reads as a filter that found the wrong rows rather
        // than as one that never ran.
        self.reset_selection();
        self.clear_selection_memory();
        self.refresh();
    }

    /// Ask the reader for the scoped workspaces' tag table and attribute
    /// definitions.
    pub(crate) fn request_scope_tables(&mut self) {
        self.scope_tables_requested = true;
        let workspaces = self.scoped_workspaces();
        if let Some(reader) = self.reader.as_ref() {
            reader.request_scope_tables(workspaces);
        }
    }

    /// Recompute both of the query box's completions, in the order that keeps
    /// them exclusive.
    ///
    /// **Only one popover is ever open**, and a caret can only be in one token.
    /// The tag rule runs first because `#` is the older grammar and the one the
    /// *store* also reads; the filter chooser then asks about a caret the tag
    /// completion has already declined.
    pub(crate) fn refresh_completions(&mut self) {
        // A note is words, not a filter.
        if self.pasted.is_some() {
            return;
        }
        self.refresh_tag_completion();
        if self.menu == SearchMenu::Tags {
            self.close_filter_completion();
            return;
        }
        self.refresh_filter_completion();
    }

    /// Recompute the `/key` chooser from the query box, and open or close the
    /// popover to match.
    ///
    /// **Nothing here touches the store.** The definitions were fetched once
    /// per scope beside the tag table; narrowing them is a fold and a
    /// `contains` over a handful of rows.
    pub(crate) fn refresh_filter_completion(&mut self) {
        // `raw_text`, for the reason `refresh_tag_completion` gives: the caret
        // indexes the untrimmed buffer, and trimming it moves every offset.
        let text = self.query.raw_text().to_owned();
        let Some(context) = filters::context_at(&text, self.query.caret(), &self.definitions)
        else {
            self.close_filter_completion();
            return;
        };
        // Asked for the first time one is wanted, not on open: a surface
        // nobody types a `/` into never pays for it.
        if !self.scope_tables_requested {
            self.request_scope_tables();
        }
        self.filter_hits = match &context {
            filters::Context::Key { typed, .. } => {
                let folded = koru_tagname::fold_segment(typed);
                self.definitions
                    .iter()
                    .enumerate()
                    .filter(|(_, def)| def.matches(&folded))
                    .map(|(index, _)| index)
                    .collect()
            }
            filters::Context::Value { def, typed, .. } => {
                let folded = koru_tagname::fold_segment(typed);
                self.definitions
                    .get(*def)
                    .map(|def| {
                        def.options
                            .iter()
                            .enumerate()
                            .filter(|(_, option)| {
                                koru_tagname::fold_segment(option).contains(&folded)
                            })
                            .map(|(index, _)| index)
                            .collect()
                    })
                    .unwrap_or_default()
            }
        };
        self.filter_context = Some(context);
        // **An empty temporal value is the calendar**, not a list and not a
        // line of guidance. It is opened from the caret like everything else
        // here, so `/due ` typed by hand and *Due* chosen from the chooser
        // reach it by one path rather than two.
        //
        // **Empty, and only empty.** The picker takes every key while it is up,
        // so opening it over a value somebody is already spelling — or has
        // clicked back into to correct — would take the keyboard away
        // mid-word. A date being typed by hand keeps the one line of guidance
        // it had, and `Escape` on the calendar is what hands the box back.
        let empty_value = matches!(
            &self.filter_context,
            Some(filters::Context::Value { typed, .. }) if typed.trim().is_empty()
        );
        if empty_value && matches!(self.filter_editor(), Some(filters::FilterEditor::Temporal)) {
            self.open_temporal_picker(&text);
            return;
        }
        self.temporal = None;
        // A field says one line whatever the value is; a list with nothing left
        // in it says nothing at all, and closes rather than hanging empty.
        if self.filter_hits.is_empty() && !self.filter_is_hint() {
            self.close_filter_completion();
            return;
        }
        if self.menu != SearchMenu::Filters {
            self.menu = SearchMenu::Filters;
            self.menu_scroll = 0.0;
        }
        // A hint row is not a choice, so nothing is highlighted over it.
        self.menu_selected = (!self.filter_is_hint()).then_some(0);
    }

    /// Open the calendar over the `/key` span the caret is in, or leave the one
    /// that is already open alone.
    ///
    /// **Kept rather than rebuilt** while the caret stays in the same span: the
    /// picker holds a phrase halfway typed and a day the arrows have moved to,
    /// and rebuilding it on a refresh would throw both away. The span is
    /// re-read every time, because the text before it can have moved.
    pub(crate) fn open_temporal_picker(&mut self, text: &str) {
        let Some(edit) = filters::span_edit_at(text, self.query.caret(), &self.definitions) else {
            self.close_filter_completion();
            return;
        };
        let Some(def) = self.definitions.get(edit.def) else {
            self.close_filter_completion();
            return;
        };
        match &mut self.temporal {
            Some(picker) if picker.def == edit.def => picker.span = edit.range,
            _ => {
                let now = chrono::Local::now().naive_local();
                self.temporal = Some(due_picker::DueFilterPicker::open(
                    &mut self.engine,
                    edit.def,
                    &def.segment,
                    edit.range,
                    edit.op.and_then(due_picker::Side::of_op),
                    now,
                ));
            }
        }
        if self.menu != SearchMenu::Filters {
            self.menu = SearchMenu::Filters;
            self.menu_scroll = 0.0;
        }
        // The picker keeps its own highlight. `menu_selected` stays `None` so
        // the hit `Enter` would open in the results list cannot move while a
        // calendar is on screen — the rule every popover here follows.
        self.menu_selected = None;
    }

    pub(crate) fn close_filter_completion(&mut self) {
        self.filter_hits.clear();
        self.filter_context = None;
        self.temporal = None;
        if self.menu == SearchMenu::Filters {
            self.menu = SearchMenu::None;
            self.menu_selected = None;
        }
    }

    /// Write what the picker committed over the whole `/key…` span, and run it.
    ///
    /// **The text is the commit.** Nothing is held beside the box — the filter
    /// is re-read out of it by `filters::split` on every request, so it can be
    /// edited by hand, replayed from the recents list, and read back by the
    /// person who wrote it ([ADR-195] §5).
    ///
    /// [ADR-195]: ../../../docs/decisions/ADR-201-225.md#adr-218-filterchooser--the-search-box-parses-its-own-key-filters-and-the-chooser-is-built-from-the-definitions
    pub(crate) fn commit_temporal(&mut self, written: String) {
        let Some(picker) = self.temporal.take() else {
            return;
        };
        let mut text = self.query.raw_text().to_owned();
        let span = picker.span.clone();
        if span.end > text.len() {
            self.close_filter_completion();
            return;
        }
        let replacement = format!("{written} ");
        let caret = span.start + replacement.len();
        text.replace_range(span, &replacement);
        self.query.set_text(&mut self.engine, &text);
        self.query.select_range(&mut self.engine, caret..caret);
        remember_session_query(self.query.raw_text());
        self.close_filter_completion();
        self.reset_selection();
        self.clear_selection_memory();
        self.refresh();
        self.refresh_completions();
    }

    /// Choose a row of the `/key` chooser: an attribute, or one of its values.
    ///
    /// The text is written back into the box both times, because the box is the
    /// model — a filter you can see is one you can edit and re-run, and
    /// [`filters::split`] reads it again on every request.
    pub(crate) fn apply_filter_completion(&mut self, row: usize) {
        let Some(context) = self.filter_context.clone() else {
            return;
        };
        let (token, replacement) = match context {
            filters::Context::Key { token, .. } => {
                let Some(def) = self
                    .filter_hits
                    .get(row)
                    .and_then(|&index| self.definitions.get(index))
                else {
                    return;
                };
                let written = match def.editor {
                    // The value follows in the same popover: a space moves the
                    // caret into it, and the chooser reopens on the values.
                    filters::FilterEditor::Options | filters::FilterEditor::Field => {
                        format!("{}{} ", filters::SIGIL, def.segment)
                    }
                    // **The calendar follows in the same popover**, by the
                    // same route `/due ` typed by hand takes: the space moves
                    // the caret into the value, and a temporal value *is* the
                    // picker. Nothing here opens it — `refresh_completions`
                    // below does, from the caret.
                    filters::FilterEditor::Temporal => {
                        format!("{}{} ", filters::SIGIL, def.segment)
                    }
                    // **No trailing space, because nothing follows.** The key
                    // is the whole filter, and a space would put the caret in
                    // a value the chooser has nothing to offer for — which is
                    // exactly the dead end `/task` used to open.
                    filters::FilterEditor::Presence => {
                        format!("{}{}", filters::SIGIL, def.segment)
                    }
                };
                (token, written)
            }
            filters::Context::Value { def, token, .. } => {
                let Some(option) = self
                    .definitions
                    .get(def)
                    .filter(|def| def.editor == filters::FilterEditor::Options)
                    .and_then(|def| {
                        self.filter_hits
                            .get(row)
                            .and_then(|&index| def.options.get(index))
                    })
                else {
                    // A field has nothing to choose; Enter simply accepts what
                    // is typed and gets out of the way.
                    self.close_filter_completion();
                    return;
                };
                let option = if option.contains(char::is_whitespace) {
                    format!("\"{option}\" ")
                } else {
                    format!("{option} ")
                };
                (token, option)
            }
        };
        let mut text = self.query.raw_text().to_owned();
        let caret = token.start + replacement.len();
        text.replace_range(token, &replacement);
        self.query.set_text(&mut self.engine, &text);
        self.query.select_range(&mut self.engine, caret..caret);
        remember_session_query(self.query.raw_text());
        self.close_filter_completion();
        // **The text changed, so the answer has to.** A chosen filter is not a
        // typing aid that waits for the next keystroke to take effect.
        self.reset_selection();
        self.clear_selection_memory();
        self.refresh();
        // And the value list opens on the key that was just chosen, in the
        // same gesture.
        self.refresh_completions();
    }
}
