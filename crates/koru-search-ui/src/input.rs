// SPDX-License-Identifier: MPL-2.0

//! Keys and the pointer.

use crate::view::{Elsewhere, Press};
use crate::*;

/// What one notch of a wheel scrolls.
const WHEEL_NOTCH: f32 = 49.0;

impl LauncherSurface {
    pub(crate) fn edit_query(&mut self, key: &Key, text: Option<&str>, mods: ModifiersState) {
        let before = self.query.raw_text().to_owned();
        let debug_input = koru_ui::keys::debug::enabled();
        if debug_input {
            koru_ui::keys::debug::write(format_args!(
                "[Koru][input][pid={}] search input begin key={} text={} mods={} bytes_before={}",
                std::process::id(),
                koru_ui::keys::debug::key_of(key),
                koru_ui::keys::debug::text_of(text),
                koru_ui::keys::debug::mods_of(mods),
                before.len(),
            ));
        }
        self.query.key(&mut self.engine, key, text, mods);
        // Whatever the key did, the words are the person's own now.
        self.remembered = false;
        self.paste_failed = false;
        let changed = self.query.raw_text() != before;
        if debug_input {
            koru_ui::keys::debug::write(format_args!(
                "[Koru][input][pid={}] search input complete changed={} bytes_after={} byte_delta={}",
                std::process::id(),
                changed,
                self.query.raw_text().len(),
                self.query.raw_text().len() as isize - before.len() as isize,
            ));
        }
        if changed {
            self.query_changed(&before);
        }
        // **After the close above, not before it.** A keystroke closes any
        // open menu; the completion then decides for itself whether the caret
        // is still in a `#tag`. It also runs when the text did *not* change,
        // because an arrow key moves the caret out of one token and into
        // another without touching a character.
        self.refresh_completions();
    }

    /// Everything an authored query edit invalidates, whether it came from a
    /// key, paste, completion, or a final dictation transcript.
    pub(crate) fn query_changed(&mut self, before: &str) {
        self.remembered = false;
        // The words are a note about something pasted, and no search.
        if self.pasted.is_some() {
            return;
        }
        self.note_query(before);
        self.match_offers();
        self.reset_selection();
        self.clear_selection_memory();
        self.menu = SearchMenu::None;
        self.refresh();
    }

    pub(crate) fn set_query_text(&mut self, text: &str) {
        let before = self.query.raw_text().to_owned();
        self.query.set_text(&mut self.engine, text);
        self.remembered = false;
        self.reset_selection();
        self.clear_selection_memory();
        self.note_query(&before);
        self.match_offers();
    }

    pub fn key(&mut self, key: &Key, text: Option<&str>, mods: ModifiersState) -> bool {
        if self.progress_key(key) {
            return true;
        }
        let command_modifier = mods.control_key() || mods.super_key() || mods.alt_key();
        // Recover modified editing keys before interpreting Ctrl+letter
        // shortcuts: ASCII Backspace is U+0008 and must remain an editing key.
        let recovered_editing_key = koru_ui::keys::recover_modified_editing_key(key, mods);
        let key = recovered_editing_key.as_ref().unwrap_or(key);
        // A recovered U+0008/U+007F belongs to Backspace, not shortcut text.
        // Passing that original text to `ctrl_letter` would classify the edit
        // as a letter shortcut before the shared input sees it.
        let named_modified_editing_key = (mods.control_key() || mods.super_key())
            && matches!(key, Key::Named(NamedKey::Backspace | NamedKey::Delete));
        let shortcut_text = if recovered_editing_key.is_some() || named_modified_editing_key {
            None
        } else {
            text
        };
        let control_letter = if mods.control_key() || mods.super_key() {
            koru_ui::keys::ctrl_letter(key, shortcut_text)
        } else {
            None
        };
        if koru_ui::keys::debug::enabled() {
            koru_ui::keys::debug::write(format_args!(
                "[Koru][input][pid={}] search receive key={} text={} mods={} recovered_editing={} shortcut_text={} control_letter={:?} bytes={}",
                std::process::id(),
                koru_ui::keys::debug::key_of(key),
                koru_ui::keys::debug::text_of(text),
                koru_ui::keys::debug::mods_of(mods),
                recovered_editing_key.is_some(),
                koru_ui::keys::debug::text_of(shortcut_text),
                control_letter,
                self.query.raw_text().len(),
            ));
        }
        // **The line's keys while the keyboard is on it** — before Escape's
        // usual meaning, which would clear the query instead of leaving the
        // line.
        if self.menu == SearchMenu::None
            && let Some(handled) = self.offer_key(key, mods)
        {
            return handled;
        }
        if matches!(key, Key::Named(NamedKey::Escape)) {
            if self.menu == SearchMenu::Tags {
                // Its own close, so the token and the hits go with the panel.
                self.close_tag_completion();
            } else if self.menu == SearchMenu::Filters {
                self.close_filter_completion();
            } else if self.menu != SearchMenu::None {
                self.menu = SearchMenu::None;
            } else if self.pasted.is_some() {
                self.detach();
            } else if !self.query.is_empty() {
                self.settle_query();
                self.set_query_text("");
                self.refresh();
            } else if self.frame == LauncherFrame::Compact {
                self.window_request = Some(WindowRequest::Close);
            }
            return true;
        }
        // **The calendar owns the keyboard while it is open**, every key of
        // it. That is what makes `2w`, `+3d` and `sept 10` typable into its
        // phrase box — a chord left to the surface would be a character the
        // box never receives, and the field's own Ctrl+A and Ctrl+V belong to
        // whoever has the caret. Escape, above, is the way out.
        if self.temporal.is_some() {
            let now = Instant::now();
            let outcome = self.temporal.as_mut().expect("just checked").key(
                &mut self.engine,
                key,
                text,
                mods,
                now,
            );
            match outcome {
                due_picker::Picked::Consumed => {}
                due_picker::Picked::Commit(written) => self.commit_temporal(written),
                // Backspacing out of `/due ` is editing the query, not driving
                // a calendar: the picker closes and the box gets the key.
                due_picker::Picked::Released => {
                    self.close_filter_completion();
                    self.edit_query(key, text, mods);
                }
            }
            return true;
        }
        if let Some(row) = self.chord_row(key, text, mods) {
            self.menu = SearchMenu::None;
            self.use_pasted(row, Disposition::CurrentWindow);
            return true;
        }
        if let Some(item) = self.chord_item(key, text, mods) {
            self.menu = SearchMenu::None;
            // Not what is held: that would be left behind.
            if self.pasted.is_none() {
                self.start(item, Disposition::CurrentWindow);
            }
            return true;
        }
        if koru_keys::registry::get(koru_keys::ShortcutId::Paste)
            .chord
            .matches(key, text, mods)
            && self.paste()
        {
            return true;
        }
        if matches!(key, Key::Named(NamedKey::Backspace))
            && self.pasted.is_some()
            && self.query.caret() == 0
            && !self.query.has_selection()
        {
            self.detach();
            return true;
        }
        if (mods.control_key() || mods.super_key())
            && !mods.shift_key()
            && !mods.alt_key()
            && matches!(key, Key::Named(NamedKey::Space))
            && self.toggle_scope()
        {
            return true;
        }
        // **Before the results list sees any of these.** While the completion
        // is up it owns Up, Down, Enter, Tab and Escape; the hit the results
        // list has selected must not move underneath it.
        if matches!(self.menu, SearchMenu::Tags | SearchMenu::Filters) {
            let rows = self.menu_row_count();
            // A hint row is not a choice, so the arrows have nothing to move
            // and Enter accepts what is already typed.
            let selectable = self.menu != SearchMenu::Filters || !self.filter_is_hint();
            match key {
                Key::Named(NamedKey::ArrowDown) if rows > 0 && selectable => {
                    let current = self.menu_selected.unwrap_or(rows - 1);
                    self.menu_selected = Some((current + 1) % rows);
                    return true;
                }
                Key::Named(NamedKey::ArrowUp) if rows > 0 && selectable => {
                    let current = self.menu_selected.unwrap_or(0);
                    self.menu_selected = Some((current + rows - 1) % rows);
                    return true;
                }
                Key::Named(NamedKey::Enter) | Key::Named(NamedKey::Tab) => {
                    match self.menu_selected {
                        Some(row) => self.activate_popover_row(row),
                        // Nothing highlighted means a field: accepting is
                        // simply getting the panel out of the way.
                        None => self.close_filter_completion(),
                    }
                    return true;
                }
                Key::Named(NamedKey::Escape) => {
                    // Closes the list and changes **no text** — there is
                    // nothing to undo, because nothing was written.
                    self.close_tag_completion();
                    self.close_filter_completion();
                    return true;
                }
                _ => {}
            }
        }
        // **The sort and workspaces menus take the keyboard while open**:
        // the arrows move, round the ends, and Enter chooses. They used to
        // answer the pointer only, so Ctrl+O opened a menu the keyboard
        // could not use.
        if matches!(
            self.menu,
            SearchMenu::Sort | SearchMenu::Workspaces | SearchMenu::Destinations
        ) {
            let rows = self.menu_row_count();
            match key {
                Key::Named(NamedKey::ArrowDown) if rows > 0 => {
                    let current = self.menu_selected.unwrap_or(rows - 1);
                    self.menu_selected = Some((current + 1) % rows);
                    return true;
                }
                Key::Named(NamedKey::ArrowUp) if rows > 0 => {
                    let current = self.menu_selected.unwrap_or(0);
                    self.menu_selected = Some((current + rows - 1) % rows);
                    return true;
                }
                Key::Named(NamedKey::Enter) => {
                    if let Some(row) = self.menu_selected {
                        self.activate_popover_row(row);
                    }
                    return true;
                }
                _ => {}
            }
        }
        if self.menu == SearchMenu::Profiles {
            match key {
                Key::Named(NamedKey::ArrowDown) => {
                    self.step_profile_menu(1);
                    return true;
                }
                Key::Named(NamedKey::ArrowUp) => {
                    self.step_profile_menu(-1);
                    return true;
                }
                Key::Named(NamedKey::Enter) => {
                    if let Some(row) = self.menu_selected {
                        self.activate_popover_row(row);
                    }
                    return true;
                }
                _ => {}
            }
        }
        if control_letter == Some('o') {
            if self.menu == SearchMenu::Sort {
                self.menu = SearchMenu::None;
            } else {
                self.open_menu(SearchMenu::Sort);
            }
            return true;
        }
        // The workspaces filter, where there is one to open: a search in one
        // workspace has nothing to filter until it is widened.
        if control_letter == Some('f') && !mods.shift_key() {
            if matches!(self.scope, SearchScope::Global) {
                self.open_menu(SearchMenu::Workspaces);
            }
            return true;
        }
        if control_letter == Some('p') && mods.alt_key() && !mods.shift_key() {
            if !PROFILE_PICKER {
                return true;
            }
            self.open_menu(SearchMenu::Profiles);
            return true;
        }
        match key {
            Key::Named(NamedKey::ArrowDown) => self.move_selection(1),
            Key::Named(NamedKey::ArrowUp) => self.move_selection(-1),
            Key::Named(NamedKey::ArrowLeft) if self.query.is_empty() => {
                self.move_along_line(-1);
                true
            }
            Key::Named(NamedKey::ArrowRight) if self.query.is_empty() => {
                self.move_along_line(1);
                true
            }
            Key::Named(NamedKey::Delete) if self.query.is_empty() => {
                if let Some(Stop::NotSent(at)) = self.current_stop() {
                    self.act_on_not_sent(at, false);
                }
                true
            }
            Key::Named(NamedKey::PageDown) => self.move_selection(8),
            Key::Named(NamedKey::PageUp) => self.move_selection(-8),
            Key::Named(NamedKey::Enter) => {
                let disposition = if mods.control_key() || mods.super_key() {
                    Disposition::NewWindow
                } else if mods.shift_key() && self.in_app() {
                    Disposition::Split
                } else {
                    Disposition::CurrentWindow
                };
                self.request_open(disposition);
                true
            }
            // Tab reaches the line's actions, the surface's only buttons a
            // keyboard has to get to; with no line it changes nothing.
            Key::Named(NamedKey::Tab) if !command_modifier => {
                self.enter_offer(mods.shift_key());
                true
            }
            _ => {
                self.edit_query(key, text, mods);
                true
            }
        }
    }

    pub fn mouse_down(&mut self, x: f32, y: f32, ctrl: bool) -> bool {
        self.pointer = (x, y);
        self.tooltip.clear();
        if self.menu != SearchMenu::None {
            // The calendar first: its rows are cells, not a 32px list, and its
            // own hit test is the only one that knows where a day is drawn.
            if self.temporal.is_some() {
                let shell = self.popover().map(|shell| shell.rect);
                match shell.filter(|rect| rect.contains(x, y)) {
                    Some(rect) => {
                        let now = Instant::now();
                        let outcome = self.temporal.as_mut().expect("just checked").click(
                            &mut self.engine,
                            x - rect.x,
                            y - rect.y,
                            now,
                        );
                        if let due_picker::Picked::Commit(written) = outcome {
                            self.commit_temporal(written);
                        }
                    }
                    // A press outside closes it and writes nothing, the same
                    // dismissal every other popover here has.
                    None => self.close_filter_completion(),
                }
                return true;
            }
            if let Some(row) = self.popover_row_at(x, y) {
                self.activate_popover_row(row);
            } else if self.menu == SearchMenu::Tags {
                // A press outside closes it and writes nothing — the same
                // dismissal every other popover here has, and the same one the
                // editor's tag chooser has.
                self.close_tag_completion();
            } else if self.menu == SearchMenu::Filters {
                self.close_filter_completion();
            } else {
                self.menu = SearchMenu::None;
            }
            return true;
        }
        self.lay_out();
        match self.progress {
            Some(Progress::Said { .. }) => {
                self.window_request = Some(WindowRequest::Close);
                return true;
            }
            Some(Progress::Saving { .. }) => {
                let stops = self.target_at(x, y).and_then(|key| self.press_of(key));
                return stops == Some(Press::StopSaving)
                    && self.perform(Press::StopSaving, Disposition::CurrentWindow);
            }
            None => {}
        }
        if self.grab_scrollbar(x, y) {
            return true;
        }
        let Some(key) = self.target_at(x, y) else {
            return false;
        };
        if key == elements::QUERY_KEY {
            let field = self.query_rect();
            self.remembered = false;
            return self.query.click(&mut self.engine, field, x, y);
        }
        let Some(press) = self.press_of(key) else {
            return false;
        };
        self.perform(
            press,
            if ctrl {
                Disposition::NewWindow
            } else {
                Disposition::CurrentWindow
            },
        )
    }

    /// What pressing a target does, however it was pressed.
    pub(crate) fn perform(&mut self, press: Press, disposition: Disposition) -> bool {
        if self.progress.is_some() && press != Press::StopSaving {
            return false;
        }
        match press {
            Press::Sort => self.open_menu(SearchMenu::Sort),
            // The chip is Ctrl+Space under the pointer: this workspace only, or
            // every workspace, and back. A search that was opened wide has
            // nowhere to narrow to, and the chip is its workspaces filter.
            Press::Scope => {
                if !self.toggle_scope() {
                    self.open_menu(SearchMenu::Workspaces);
                }
            }
            Press::Destination => self.open_menu(SearchMenu::Destinations),
            Press::ThrowAway(at) => self.act_on_not_sent(at, false),
            Press::RemovePasted => self.detach(),
            Press::StopSaving => self.action = Some(LauncherAction::StopSaving),
            Press::SetUp => self.action = Some(LauncherAction::SetUp),
            Press::Reset => self.reset_filters(),
            Press::Elsewhere(Elsewhere::AllWorkspaces) => {
                self.switch_to_profile_scope();
            }
            Press::Elsewhere(Elsewhere::Archived) => self.search_archived_workspaces(),
            Press::Elsewhere(Elsewhere::Deleted) => self.toggle_deleted_pages(),
            Press::Offer(action) => {
                self.offer.focus = None;
                return self.press_offer(action);
            }
            Press::ClearRecent => self.clear_recent(),
            Press::RefreshFolders => {
                self.refresh_directory_index();
            }
            Press::Command(command) => {
                self.action = Some(LauncherAction::Command {
                    command,
                    disposition,
                });
            }
            Press::OpenTabs => self.action = Some(LauncherAction::OpenTabs),
            Press::Stop(stop) => {
                // An older answer's row: see `open_selected`.
                if (matches!(stop, Stop::Hit(_)) && self.replacing_results())
                    || matches!(stop, Stop::Folder(at) if !self.directory_openable(at))
                {
                    return true;
                }
                self.select(stop);
                self.request_open(disposition);
            }
        }
        true
    }

    /// Take hold of the scrollbar, or bring its thumb under a press beside it.
    /// It is above every row, whose wide targets reach into its gutter.
    fn grab_scrollbar(&mut self, x: f32, y: f32) -> bool {
        let Some(bar) = self.scrollbar().filter(|bar| bar.in_gutter(x, y)) else {
            return false;
        };
        let grab = bar.grab_at(x, y);
        self.scroll = bar.scroll_for_pointer(y, grab);
        self.scroll_drag = Some(grab);
        true
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        self.pointer = (x, y);
        // A popover is modal to this surface. Its rows do their own hit test;
        // the result list underneath must not react merely because the picker
        // happens to cover it.
        if self.menu != SearchMenu::None {
            if self.menu == SearchMenu::Profiles {
                let next = self.popover_row_at(x, y);
                let changed = next != self.menu_selected;
                self.menu_selected = next;
                return changed | self.hot.take().is_some() | self.tooltip.clear();
            } else if self.temporal.is_some() {
                let rect = self.popover().map(|shell| shell.rect);
                let changed = match (rect, &mut self.temporal) {
                    (Some(rect), Some(picker)) => picker.hover(x - rect.x, y - rect.y),
                    _ => false,
                };
                return changed | self.hot.take().is_some() | self.tooltip.clear();
            }
            let changed = self.hot.take().is_some();
            return changed | self.tooltip.clear();
        }
        let tooltip_changed = self
            .tooltip
            .set_hover(self.tooltip_at(x, y), Instant::now());
        let field = self.query_rect();
        if self.query.drag(&mut self.engine, field, x) {
            return true;
        }
        if let Some(grab) = self.scroll_drag
            && let Some(bar) = self.scrollbar()
        {
            let next = bar.scroll_for_pointer(y, grab);
            let changed = (next - self.scroll).abs() > f32::EPSILON;
            self.scroll = next;
            return changed || tooltip_changed;
        }
        let hot = self
            .target_at(x, y)
            .filter(|_| !self.scrollbar().is_some_and(|bar| bar.in_gutter(x, y)));
        let changed = hot != self.hot;
        self.hot = hot;
        changed || tooltip_changed
    }

    pub fn mouse_up(&mut self) -> bool {
        self.query.release();
        self.scroll_drag = None;
        // View's mouse-up boolean tells the shell that customer state changed.
        // Scrolling is local presentation state and must never touch Loro.
        false
    }

    pub fn mouse_double_click(&mut self, x: f32, y: f32) -> bool {
        if self.progress.is_some() {
            return true;
        }
        // **The second press of a double click is not a second answer.** The
        // first one names a day and raises the step *under the pointer*, so
        // replaying it would commit whichever side happened to be drawn there.
        if self.temporal.is_some() {
            return true;
        }
        if self.menu != SearchMenu::None {
            return self.mouse_down(x, y, false);
        }
        let field = self.query_rect();
        if self.query.double_click(&mut self.engine, field, x, y) {
            return true;
        }
        let on_row = self
            .target_at(x, y)
            .and_then(|key| self.press_of(key))
            .is_some_and(|press| matches!(press, Press::Stop(_)));
        if on_row {
            self.request_open(Disposition::CurrentWindow);
        }
        on_row
    }

    pub fn scroll_by(&mut self, delta: MouseScrollDelta) {
        let amount = match delta {
            MouseScrollDelta::LineDelta(_, y) => -y * WHEEL_NOTCH,
            MouseScrollDelta::PixelDelta(pos) => -pos.y as f32,
        };
        if self.menu != SearchMenu::None {
            // A calendar is a fixed panel: there is nothing under it to reach.
            if self.temporal.is_some() {
                return;
            }
            if let Some(shell) = self.popover() {
                let content = if self.menu == SearchMenu::Profiles {
                    profile_picker::content_height(self.menu_row_count())
                } else {
                    12.0 + self.menu_row_count() as f32 * 32.0
                };
                self.menu_scroll =
                    (self.menu_scroll + amount).clamp(0.0, (content - shell.rect.h).max(0.0));
            }
            return;
        }
        self.scroll = (self.scroll + amount).max(0.0);
        self.lay_out();
        if self.query.is_empty() {
            return;
        }
        if self.list_left_below() <= Self::row_height() * 5.0 {
            self.load_more();
            self.load_more_directories();
        }
    }

    pub fn cursor_icon(&self) -> CursorIcon {
        let (x, y) = self.pointer;
        // Whole hit lane (wider than the drawn pill), and while a drag is held
        // even if the pointer leaves it.
        if self.scroll_drag.is_some() || self.scrollbar().is_some_and(|bar| bar.in_gutter(x, y)) {
            return CursorIcon::NsResize;
        }
        if self.popover().is_some_and(|popover| popover.contains(x, y)) {
            return koru_ui::cursor::PRESS;
        }
        match self.target_at(x, y) {
            Some(elements::QUERY_KEY) => CursorIcon::Text,
            Some(_) => koru_ui::cursor::PRESS,
            None => CursorIcon::Default,
        }
    }
}
