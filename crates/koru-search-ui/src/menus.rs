// SPDX-License-Identifier: MPL-2.0

//! The popovers: sort, profiles, `#tag` and `/key`.

use koru_i18n::{Key as Word, t};

use crate::*;

/// The sort menu, in the order it is shown: the variant, the row's label, and
/// the initials the chip shows — the chip is a control beside the query, and a
/// spelled-out order took a third of the field's width to say what the menu
/// and the tooltip already say in full.
///
/// **One table.** The rows were built in one `match`, the click on row *n* was
/// resolved in another, and the chip's label in a third — three places agreeing
/// by hand about an order none of them named. The same idiom as `cli.rs`'s
/// `FLAGS` and `koru-i18n`'s `ROWS`.
///
/// The third column is the header chip's glyph: the chip is an icon and
/// nothing else, and its tooltip and the menu say the name.
pub(crate) const SORTS: [(SearchSort, Word, char); 3] = [
    (SearchSort::Relevance, Word::LchSortRelevance, icons::STAR),
    (
        SearchSort::ObservedModified,
        Word::LchSortModified,
        icons::DATE,
    ),
    (
        SearchSort::LastUsedWorkspace,
        Word::LchSortWorkspace,
        icons::CLOCK,
    ),
];

/// A sort's full name, as its menu row says it: what the chip's tooltip adds
/// to its initials.
pub(crate) fn sort_name(sort: SearchSort) -> &'static str {
    SORTS
        .iter()
        .find(|(candidate, ..)| *candidate == sort)
        .map(|(_, name, _)| t(koru_i18n::current(), *name))
        .unwrap_or_default()
}

pub(crate) fn sort_glyph(sort: SearchSort) -> char {
    SORTS
        .iter()
        .find(|(candidate, ..)| *candidate == sort)
        .map(|(_, _, chip)| *chip)
        .unwrap_or_default()
}

/// How many completion rows are shown at once. Beyond this the list is
/// narrowed by typing another character, which is faster than scrolling one.
pub(crate) const TAG_ROWS: usize = 8;

/// The same ceiling for the `/key` chooser, and the same reason.
pub(crate) const FILTER_ROWS: usize = 8;

/// **Profile selection is off for now** (owner, 2026-11-16): search looks in
/// the profile it was opened in, and widening the scope changes which
/// workspaces of that profile are searched, never the profile. The picker,
/// its menu and its key are kept behind this, so turning it back on is one
/// word; nothing draws or answers for it while it is false.
pub(crate) const PROFILE_PICKER: bool = false;

impl LauncherSurface {
    pub(crate) fn popover(&self) -> Option<PopoverShell> {
        let viewport = Rect::new(0.0, 0.0, self.viewport.0, self.viewport.1 - FOOTER_H);
        // **The calendar's shell is the calendar's size, and the step does not
        // change it.** That is what "content-only" means: the rect is settled
        // when the picker opens, so the slide reflows nothing and the panel
        // does not move under the pointer halfway through the gesture.
        if self.menu == SearchMenu::Filters
            && let Some(picker) = &self.temporal
        {
            let (w, h) = picker.size();
            return Some(PopoverShell::anchored(
                self.query_rect(),
                viewport,
                w,
                h.min(viewport.h - 16.0),
                PopoverAlign::Start,
            ));
        }
        let (anchor, height, align) = match self.menu {
            SearchMenu::None => return None,
            SearchMenu::Sort => (
                self.sort_rect(),
                16.0 + SORTS.len() as f32 * 32.0,
                PopoverAlign::End,
            ),
            SearchMenu::Profiles => (
                self.profiles_chip_rect(),
                profile_picker::content_height(self.catalog.profiles().len())
                    .min(profile_picker::MAX_H),
                PopoverAlign::Start,
            ),
            SearchMenu::Workspaces => (
                self.scope_chip_rect(),
                16.0 + (self.workspace_facets().count() + 1) as f32 * 32.0,
                PopoverAlign::Start,
            ),
            SearchMenu::Destinations => (
                self.rect_of(elements::DESTINATION_KEY),
                12.0 + self.menu_row_count() as f32 * 32.0,
                PopoverAlign::End,
            ),
            SearchMenu::Tags => (
                self.query_rect(),
                16.0 + self.tag_hits.len().min(TAG_ROWS) as f32 * 32.0,
                PopoverAlign::Start,
            ),
            SearchMenu::Filters => (
                self.query_rect(),
                16.0 + self.menu_row_count() as f32 * 32.0,
                PopoverAlign::Start,
            ),
        };
        Some(PopoverShell::anchored(
            anchor,
            viewport,
            if self.menu == SearchMenu::Profiles {
                theme::PANEL_W
            } else {
                230.0
            },
            height.min(viewport.h - 16.0),
            align,
        ))
    }

    pub(crate) fn menu_row_count(&self) -> usize {
        match self.menu {
            SearchMenu::None => 0,
            SearchMenu::Sort => SORTS.len(),
            SearchMenu::Profiles => self.catalog.profiles().len(),
            SearchMenu::Workspaces => self.workspace_facets().count() + 1,
            SearchMenu::Destinations => self.destination_choices().len(),
            SearchMenu::Tags => self.tag_hits.len().min(TAG_ROWS),
            // A calendar has no 32px rows; its own hit test answers.
            SearchMenu::Filters if self.temporal.is_some() => 0,
            SearchMenu::Filters if self.filter_is_hint() => 1,
            SearchMenu::Filters => self.filter_hits.len().min(FILTER_ROWS),
        }
    }

    /// Whether the open chooser is showing a line of guidance rather than a
    /// list of choices.
    ///
    /// **One predicate, asked in four places** — the row count, the painter,
    /// what the arrow keys do, and whether anything is highlighted. Spelling it
    /// out at each of them is how a `select`'s value list would quietly become
    /// unpickable the first time somebody wrote `filter_editor().is_some()` and
    /// meant this.
    pub(crate) fn filter_is_hint(&self) -> bool {
        match self.filter_editor() {
            Some(filters::FilterEditor::Field) => true,
            // A temporal key gets the calendar while its value is empty and
            // the one line of guidance once a date is being spelled by hand —
            // the panel must not take the keyboard away from somebody halfway
            // through typing `2026-09-10`.
            Some(filters::FilterEditor::Temporal) => self.temporal.is_none(),
            _ => false,
        }
    }

    /// Which editor the open chooser is showing, or `None` while it is still
    /// choosing a key.
    ///
    /// **Derived from the caret, never stored.** A second field would let a
    /// stale editor outlive the key it belonged to — the popover is one
    /// gesture, and the text under the caret is the only record of where in it
    /// somebody is.
    pub(crate) fn filter_editor(&self) -> Option<filters::FilterEditor> {
        match &self.filter_context {
            Some(filters::Context::Value { def, .. }) => {
                self.definitions.get(*def).map(|def| def.editor)
            }
            _ => None,
        }
    }

    /// The one line a [`filters::FilterEditor::Field`] shows instead of a list.
    pub(crate) fn filter_hint(&self) -> Option<String> {
        let filters::Context::Value { def, .. } = self.filter_context.as_ref()? else {
            return None;
        };
        let def = self.definitions.get(*def)?;
        Some(match def.editor {
            filters::FilterEditor::Field if def.kinds.iter().any(|kind| kind == "number") => {
                format!("{} — a number; > and < compare", def.label)
            }
            filters::FilterEditor::Field => format!("{} — type a word, or \"a phrase\"", def.label),
            // Only reached once a date is being typed by hand: while the value
            // is empty this key shows the calendar instead.
            filters::FilterEditor::Temporal => format!("{} — a date, as 2026-09-10", def.label),
            // Neither shows a hint line: one has a list under it, and the
            // other is complete the moment the key is typed.
            filters::FilterEditor::Options | filters::FilterEditor::Presence => return None,
        })
    }

    /// The `#tag` completion's rows: a colour dot, the path in two weights,
    /// and how many blocks carry it.
    ///
    /// **Its own painter rather than the generic `(label, checked)` list**, for
    /// the same reason the profile picker has one: these rows say three things
    /// and that list draws one. The parent path is drawn dim and the leaf
    /// normal — the treatment the editor's chooser already uses — because two
    /// `home`s under different parents are two tags and a leaf-only row would
    /// make them look like one.
    pub(crate) fn paint_tag_popover(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        shell: PopoverShell,
    ) {
        let p = theme::p();
        let rows: Vec<(Option<String>, String, String, usize)> = self
            .tag_hits
            .iter()
            .take(TAG_ROWS)
            .filter_map(|&i| self.tags.get(i))
            .map(|tag| {
                let leaf = koru_tagname::leaf(&tag.name).to_owned();
                let parent = koru_tagname::parent(&tag.name)
                    .map(|path| format!("{path}/"))
                    .unwrap_or_default();
                (tag.color.clone(), parent, leaf, tag.uses)
            })
            .collect();

        for (index, (color, parent, leaf, uses)) in rows.iter().enumerate() {
            let row = Rect::new(
                shell.rect.x + 6.0,
                shell.rect.y + 6.0 + index as f32 * 32.0,
                shell.rect.w - 12.0,
                30.0,
            );
            let hovered = row.contains(self.pointer.0, self.pointer.1);
            if hovered || self.menu_selected == Some(index) {
                scene::fill(
                    canvas,
                    root,
                    p.hover_tint,
                    &scene::rrect(row.x, row.y, row.w, row.h, 7.0),
                );
            }
            // The dot, in the tag's own accent or the neutral one.
            let tone = color
                .as_deref()
                .and_then(theme::accent_tone)
                .map(|tone| tone.swatch)
                .unwrap_or(p.text_dim);
            scene::fill(
                canvas,
                root,
                tone,
                &scene::rrect(row.x + 8.0, row.y + 12.0, 6.0, 6.0, 3.0),
            );
            // The count first, so the name knows how much room is left.
            let count = self
                .engine
                .simple_layout(&uses.to_string(), theme::role::meta());
            let count_w = count.width();
            scene::draw_layout_first_line(
                canvas,
                root,
                &count,
                row.x + row.w - 8.0 - count_w,
                row.y + 8.0,
                Some(p.text_dim),
            );
            let mut x = row.x + 22.0;
            let room = row.w - 30.0 - count_w - 8.0;
            if !parent.is_empty() {
                let text = self.engine.elided(parent, theme::role::row(), room);
                let layout = self.engine.simple_layout(&text, theme::role::row());
                let w = layout.width();
                scene::draw_layout_first_line(
                    canvas,
                    root,
                    &layout,
                    x,
                    row.y + 6.0,
                    Some(p.text_dim),
                );
                x += w;
            }
            let text = self.engine.elided(
                leaf,
                theme::role::row(),
                (row.x + row.w - 8.0 - count_w - x).max(1.0),
            );
            let layout = self.engine.simple_layout(&text, theme::role::row());
            scene::draw_layout_first_line(canvas, root, &layout, x, row.y + 6.0, Some(p.text));
        }
    }

    /// The `/key` chooser's rows: an attribute and its key while a key is being
    /// chosen, one of its tokens while a value is, and a single line of
    /// guidance where the type implies a field rather than a list.
    ///
    /// **Its own painter rather than the generic `(label, checked)` list**, for
    /// the same reason the tag completion has one: a key row says two things —
    /// what it is called and what it is stored as — and nothing here is ever
    /// checked.
    pub(crate) fn paint_filter_popover(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        shell: PopoverShell,
    ) {
        let p = theme::p();
        // `(label, trailing)` — the trailing half is drawn dim and elided
        // first, because the name is what somebody is reading for.
        let rows: Vec<(String, String)> = match (&self.filter_context, self.filter_hint()) {
            (_, Some(hint)) => vec![(hint, String::new())],
            (Some(filters::Context::Key { .. }), None) => self
                .filter_hits
                .iter()
                .take(FILTER_ROWS)
                .filter_map(|&index| self.definitions.get(index))
                .map(|def| (def.label.clone(), def.key.clone()))
                .collect(),
            (Some(filters::Context::Value { def, .. }), None) => {
                let Some(def) = self.definitions.get(*def) else {
                    return;
                };
                self.filter_hits
                    .iter()
                    .take(FILTER_ROWS)
                    .filter_map(|&index| def.options.get(index))
                    .map(|option| (option.clone(), String::new()))
                    .collect()
            }
            (None, None) => return,
        };
        let hint_only = self.filter_is_hint();

        for (index, (label, trailing)) in rows.iter().enumerate() {
            let row = Rect::new(
                shell.rect.x + 6.0,
                shell.rect.y + 6.0 + index as f32 * 32.0,
                shell.rect.w - 12.0,
                30.0,
            );
            let hovered = !hint_only && row.contains(self.pointer.0, self.pointer.1);
            if hovered || (!hint_only && self.menu_selected == Some(index)) {
                scene::fill(
                    canvas,
                    root,
                    p.hover_tint,
                    &scene::rrect(row.x, row.y, row.w, row.h, 7.0),
                );
            }
            // The stored key first, so the label knows how much room is left.
            let mut room = row.w - 20.0;
            if !trailing.is_empty() {
                let text = self
                    .engine
                    .elided(trailing, theme::role::meta(), row.w * 0.5);
                let layout = self.engine.simple_layout(&text, theme::role::meta());
                let width = layout.width();
                scene::draw_layout_first_line(
                    canvas,
                    root,
                    &layout,
                    row.x + row.w - 10.0 - width,
                    row.y + 8.0,
                    Some(p.text_dim),
                );
                room -= width + 8.0;
            }
            let text = self.engine.elided(label, theme::role::row(), room.max(1.0));
            let layout = self.engine.simple_layout(&text, theme::role::row());
            scene::draw_layout_first_line(
                canvas,
                root,
                &layout,
                row.x + 10.0,
                row.y + 6.0,
                Some(if hint_only { p.text_dim } else { p.text }),
            );
        }
    }

    pub(crate) fn popover_row_at(&self, x: f32, y: f32) -> Option<usize> {
        // The calendar hit-tests itself, in panel-local coordinates.
        if self.temporal.is_some() {
            return None;
        }
        let shell = self.popover()?;
        if self.menu == SearchMenu::Profiles {
            return profile_picker::row_at(
                shell.rect,
                x,
                y,
                self.menu_row_count(),
                self.menu_scroll,
            );
        }
        if !shell.contains(x, y) || y < shell.rect.y + 6.0 {
            return None;
        }
        let row = ((y - shell.rect.y - 6.0 + self.menu_scroll) / 32.0).floor() as usize;
        (row < self.menu_row_count()).then_some(row)
    }

    pub(crate) fn open_menu(&mut self, menu: SearchMenu) {
        self.menu_scroll = 0.0;
        self.menu_selected = if menu == SearchMenu::Profiles {
            let selected = self.selected_profile;
            let profiles = self.catalog.profiles();
            profiles
                .iter()
                .position(|(id, _)| Some(*id) == selected)
                .or_else(|| (!profiles.is_empty()).then_some(0))
        } else if menu == SearchMenu::Sort {
            // The keyboard is in the menu the moment it opens, on the
            // ordering that is on.
            SORTS.iter().position(|(sort, ..)| *sort == self.sort)
        } else if menu == SearchMenu::Destinations {
            let current = self.destination().map(|(_, workspace)| workspace);
            self.destination_choices()
                .iter()
                .position(|id| Some(*id) == current)
        } else {
            None
        };
        self.menu = menu;
    }

    pub(crate) fn step_profile_menu(&mut self, delta: isize) {
        let rows = self.catalog.profiles().len();
        if rows == 0 {
            self.menu_selected = None;
            return;
        }
        let current = self
            .menu_selected
            .unwrap_or_else(|| if delta < 0 { 0 } else { rows - 1 });
        let next = (current as isize + delta).rem_euclid(rows as isize) as usize;
        self.menu_selected = Some(next);

        let Some(shell) = self.popover() else {
            return;
        };
        let top = shell.rect.y + profile_picker::PAD + profile_picker::HEADING_H;
        let bottom = shell.rect.y + shell.rect.h - profile_picker::PAD;
        let row = profile_picker::row_rect(shell.rect, next, self.menu_scroll);
        if row.y < top {
            self.menu_scroll -= top - row.y;
        } else if row.y + row.h > bottom {
            self.menu_scroll += row.y + row.h - bottom;
        }
        let content = profile_picker::content_height(rows);
        self.menu_scroll = self
            .menu_scroll
            .clamp(0.0, (content - shell.rect.h).max(0.0));
    }

    pub(crate) fn activate_popover_row(&mut self, row: usize) {
        match self.menu {
            SearchMenu::Tags => self.apply_tag_completion(row),
            SearchMenu::Filters => self.apply_filter_completion(row),
            SearchMenu::Sort => {
                if let Some(&(sort, ..)) = SORTS.get(row) {
                    self.sort = sort;
                    remember_session_sort(sort);
                    self.menu = SearchMenu::None;
                    self.refresh();
                }
            }
            SearchMenu::Profiles => {
                if let Some((profile, _)) = self.catalog.profiles().into_iter().nth(row) {
                    self.select_profile(profile);
                    self.menu = SearchMenu::None;
                    self.page.hits.clear();
                    self.reset_selection();
                    self.clear_selection_memory();
                    self.refresh();
                }
            }
            SearchMenu::Workspaces => {
                if row == 0 {
                    self.include_ai = !self.include_ai;
                    remember_session_include_ai(self.include_ai);
                    if !self.include_ai {
                        self.page
                            .hits
                            .retain(|hit| !self.ai_targets.contains_key(&hit_key(hit)));
                        self.ai_targets.clear();
                    }
                    self.next_cursor = None;
                    self.refresh();
                    return;
                }
                let facet = { self.workspace_facets().nth(row - 1).cloned() };
                if let Some(facet) = facet {
                    self.filters.toggle_workspace(&facet);
                    self.refresh_after_filter_change();
                }
            }
            SearchMenu::Destinations => {
                self.choose_destination(row);
                self.menu = SearchMenu::None;
            }
            SearchMenu::None => {}
        }
    }

    pub(crate) fn paint_popover(&mut self, canvas: &mut Scene, root: Affine) {
        let Some(shell) = self.popover() else { return };
        shell.draw(canvas, root);
        if self.menu == SearchMenu::Profiles {
            self.paint_profile_popover(canvas, root, shell);
            return;
        }
        if self.menu == SearchMenu::Tags {
            self.paint_tag_popover(canvas, root, shell);
            return;
        }
        if self.menu == SearchMenu::Filters {
            // Two disjoint fields, taken as fields so the borrow checker can
            // see they are disjoint — a method on `self` could not draw the
            // grid with `self.engine`.
            if let Some(picker) = &mut self.temporal {
                picker.draw(
                    canvas,
                    root,
                    &mut self.engine,
                    shell.rect,
                    shell.radius,
                    Instant::now(),
                );
                return;
            }
            self.paint_filter_popover(canvas, root, shell);
            return;
        }
        let p = theme::p();
        let mut rows: Vec<(String, bool)> = Vec::new();
        let mut tiles = Vec::new();
        match self.menu {
            SearchMenu::Sort => {
                rows.extend(
                    SORTS
                        .iter()
                        .map(|&(sort, ..)| (sort_name(sort).to_owned(), self.sort == sort)),
                );
            }
            SearchMenu::Profiles => {
                rows.extend(
                    self.catalog
                        .profiles()
                        .into_iter()
                        .map(|(id, name)| (name, self.profile_selected(id))),
                );
            }
            SearchMenu::Workspaces => {
                let excluded = self.excluded_workspace_ids();
                rows.push(("Include AI chats".into(), self.include_ai));
                rows.extend(self.workspace_facets().map(|facet| {
                    let id = WorkspaceId::parse(&facet.workspace);
                    // **The workspace's name alone.** It used to read
                    // "Roadmap · Steven — Work", which named the profile on
                    // every row of a list the profile menu already groups.
                    (
                        facet.workspace_name.clone(),
                        id.is_none_or(|id| !excluded.contains(&id)),
                    )
                }));
            }
            SearchMenu::Destinations => {
                let current = self.destination().map(|(_, workspace)| workspace);
                for id in self.destination_choices() {
                    if let Some(entry) = self.catalog.entry(id) {
                        rows.push((entry.name.clone(), Some(id) == current));
                        tiles.push((entry.icon.clone(), entry.color.clone()));
                    }
                }
            }
            // Each painted by its own function, above.
            SearchMenu::Tags | SearchMenu::Filters | SearchMenu::None => return,
        }
        canvas.push_clip_layer(
            Fill::NonZero,
            root,
            &scene::rrect(
                shell.rect.x,
                shell.rect.y,
                shell.rect.w,
                shell.rect.h,
                shell.radius,
            ),
        );
        for (index, (label, checked)) in rows.iter().enumerate() {
            let row = Rect::new(
                shell.rect.x + 6.0,
                shell.rect.y + 6.0 + index as f32 * 32.0 - self.menu_scroll,
                shell.rect.w - 12.0,
                30.0,
            );
            if row.contains(self.pointer.0, self.pointer.1) || self.menu_selected == Some(index) {
                scene::fill(
                    canvas,
                    root,
                    p.hover_tint,
                    &scene::rrect(row.x, row.y, row.w, row.h, 7.0),
                );
            }
            // **The row's own glyph leads, the check trails**: the glyph
            // is what the header chip shows for that ordering, so the menu
            // teaches the chip.
            if self.menu == SearchMenu::Sort
                && let Some(&(_, _, glyph)) = SORTS.get(index)
            {
                let icon = self.engine.icon_layout(glyph, 14.0);
                scene::draw_layout_first_line(
                    canvas,
                    root,
                    &icon,
                    row.x + 7.0,
                    row.y + 8.0,
                    Some(p.text_dim),
                );
            }
            if let Some((icon, color)) = tiles.get(index) {
                koru_draw::tile::Tile {
                    icon: icon.as_deref(),
                    color: color.as_deref(),
                    name: label,
                }
                .draw(
                    canvas,
                    root,
                    &mut self.engine,
                    Rect::new(row.x + 6.0, row.y + 7.0, 16.0, 16.0),
                );
            }
            let lead = matches!(self.menu, SearchMenu::Sort | SearchMenu::Destinations);
            if *checked {
                let check = self.engine.icon_layout(icons::CHECK, 13.0);
                scene::draw_layout_first_line(
                    canvas,
                    root,
                    &check,
                    if lead {
                        row.x + row.w - 22.0
                    } else {
                        row.x + 7.0
                    },
                    row.y + 8.0,
                    Some(p.text),
                );
            }
            let text = self.engine.elided(label, theme::role::row(), row.w - 58.0);
            let text = self.engine.simple_layout(&text, theme::role::row());
            scene::draw_layout_first_line(
                canvas,
                root,
                &text,
                row.x + 28.0,
                row.y + 6.0,
                Some(p.text),
            );
        }
        let content_h = 12.0 + rows.len() as f32 * 32.0;
        if content_h > shell.rect.h {
            let track_h = shell.rect.h - 12.0;
            let thumb_h = (track_h * track_h / content_h).max(24.0);
            let max_scroll = content_h - shell.rect.h;
            let travel = track_h - thumb_h;
            let thumb_y =
                shell.rect.y + 6.0 + travel * (self.menu_scroll / max_scroll).clamp(0.0, 1.0);
            scene::fill(
                canvas,
                root,
                p.scrollbar_thumb,
                &scene::rrect(
                    shell.rect.x + shell.rect.w - 6.0,
                    thumb_y,
                    3.0,
                    thumb_h,
                    1.5,
                ),
            );
        }
        canvas.pop_layer();
    }

    pub(crate) fn paint_profile_popover(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        shell: PopoverShell,
    ) {
        let profiles = self.catalog.profiles();
        let rows_top = shell.rect.y + profile_picker::PAD + profile_picker::HEADING_H;
        canvas.push_clip_layer(
            Fill::NonZero,
            root,
            &scene::rect(
                shell.rect.x,
                rows_top,
                shell.rect.w,
                (shell.rect.y + shell.rect.h - rows_top).max(0.0),
            ),
        );
        for (index, (id, name)) in profiles.iter().enumerate() {
            let rect = profile_picker::row_rect(shell.rect, index, self.menu_scroll);
            if rect.y + rect.h <= rows_top || rect.y >= shell.rect.y + shell.rect.h {
                continue;
            }
            let detail = self.catalog.profile_detail(*id);
            let palette_key = if detail.is_empty() {
                id.to_storage()
            } else {
                detail.to_owned()
            };
            let selected = self.selected_profile == Some(*id);
            profile_picker::draw_row(
                canvas,
                root,
                &mut self.engine,
                rect,
                profile_picker::ProfileRow {
                    name,
                    detail,
                    palette_key: &palette_key,
                    selected,
                    removable: false,
                    menu: false,
                    avatar: None,
                    icon: self.catalog.profile_icon(*id),
                    color: self.catalog.profile_color(*id),
                },
                rect.contains(self.pointer.0, self.pointer.1) || self.menu_selected == Some(index),
            );
        }
        canvas.pop_layer();

        profile_picker::draw_heading(canvas, root, &mut self.engine, shell.rect);
        let content_h = profile_picker::content_height(profiles.len());
        if content_h > shell.rect.h {
            let p = theme::p();
            let track_h = shell.rect.h - 12.0;
            let thumb_h = (track_h * track_h / content_h).max(24.0);
            let max_scroll = content_h - shell.rect.h;
            let travel = track_h - thumb_h;
            let thumb_y =
                shell.rect.y + 6.0 + travel * (self.menu_scroll / max_scroll).clamp(0.0, 1.0);
            scene::fill(
                canvas,
                root,
                p.scrollbar_thumb,
                &scene::rrect(
                    shell.rect.x + shell.rect.w - 6.0,
                    thumb_y,
                    3.0,
                    thumb_h,
                    1.5,
                ),
            );
        }
    }
}
