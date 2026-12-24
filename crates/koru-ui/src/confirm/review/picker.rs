// SPDX-License-Identifier: MPL-2.0
//! A required, paged choice in an existing review detail. The popup owns
//! input until dismissed. Its indices never map into the optional checklist.
use super::*;
use crate::{
    dropdown::{Dropdown, DropdownOption},
    menu::{Anchor, Menu},
};

const PAGE: usize = 6;
pub(super) struct Picker {
    pub(super) detail: usize,
    // Number of mode choices available for each destination.
    pub(super) items: Vec<(String, usize)>,
    previous: String,
    next: String,
    footer_action: Option<String>,
    footer_triggered: bool,
    selected: Option<usize>,
    start: usize,
    pub(super) open: bool,
}

impl Picker {
    pub(super) fn has_dropdown(&self) -> bool {
        self.items.len() > 1 || self.footer_action.is_some()
    }

    fn footer_row_index(&self) -> Option<usize> {
        self.footer_action.as_ref()?;
        let back = usize::from(self.start > 0);
        let page_items = self.items.len().saturating_sub(self.start).min(PAGE);
        let next = usize::from(self.start + PAGE < self.items.len());
        Some(back + page_items + next)
    }

    // Page navigation and any footer action remain available even on a page of unavailable rows.
    fn enabled(&self, row: usize) -> bool {
        if self.footer_row_index() == Some(row) {
            return true;
        }
        let back = usize::from(self.start > 0);
        if row < back {
            return true;
        }
        let offset = row - back;
        let item = self.items.get(self.start + offset);
        match offset {
            PAGE => item.is_some(),
            n if n < PAGE => item.is_some_and(|(_, modes)| *modes > 0),
            _ => false,
        }
    }

    pub(super) fn rows(&self) -> Vec<(&str, Option<bool>)> {
        let mut rows = Vec::new();
        if self.start > 0 {
            rows.push((self.previous.as_str(), None));
        }
        rows.extend(
            self.items
                .iter()
                .enumerate()
                .skip(self.start)
                .take(PAGE)
                .map(|(i, (name, _))| (name.as_str(), Some(Some(i) == self.selected))),
        );
        if self.start + PAGE < self.items.len() {
            rows.push((&self.next, None));
        }
        if let Some(action) = self.footer_action.as_deref() {
            rows.push((action, None));
        }
        rows
    }
    fn menu(&self, field: Rect) -> Menu<DropdownOption> {
        let options = self
            .rows()
            .into_iter()
            .map(|(name, on)| DropdownOption::new(name, on == Some(true)))
            .collect();
        Menu::at_width(
            (field.x, field.y + field.h + 4.),
            options,
            Anchor::Cursor,
            field.w,
        )
    }
    pub(super) fn field(&self, body: Rect) -> Rect {
        Rect::new(
            body.x + 8.,
            body.y + body.h + GAP + ROW * self.detail as f32 + 23.,
            (body.w - 16.).max(1.),
            Dropdown::H,
        )
    }
}

impl Confirm {
    /// Turn one review detail into a required dropdown. Each row supplies
    /// its label and the available prefix of the review's mode choices.
    /// Zero modes keeps the explanation visible without allowing selection.
    pub fn with_review_picker(
        mut self,
        detail: usize,
        items: Vec<(String, usize)>,
        previous: &str,
        next: &str,
    ) -> Self {
        let r = self
            .review
            .as_mut()
            .expect("with_review must precede the picker");
        assert!(
            detail < r.details.len()
                && !items.is_empty()
                && items.iter().all(|(_, n)| *n <= r.choices.len())
        );
        let selected = (items.len() == 1 && items[0].1 > 0).then_some(0);
        if items.len() == 1 {
            r.details[detail].1 = items[0].0.clone();
            r.selected = r.selected.min(items[0].1.saturating_sub(1));
        }
        r.picker = Some(Picker {
            detail,
            items,
            previous: previous.into(),
            next: next.into(),
            footer_action: None,
            footer_triggered: false,
            selected,
            start: 0,
            open: false,
        });
        self
    }

    /// Append an always-enabled footer action (such as "+ Add another Pod")
    /// to the review picker dropdown. Activating it yields [`Outcome::Alternative`].
    pub fn with_review_picker_action(mut self, label: impl Into<String>) -> Self {
        if let Some(p) = self.review.as_mut().and_then(|r| r.picker.as_mut()) {
            let label = label.into();
            if !label.trim().is_empty() {
                p.footer_action = Some(label);
            }
        }
        self
    }

    pub(in crate::confirm) fn take_picker_action(&mut self) -> bool {
        self.review
            .as_mut()
            .and_then(|r| r.picker.as_mut())
            .is_some_and(|p| std::mem::take(&mut p.footer_triggered))
    }
    fn picker(&self) -> Option<&Picker> {
        self.review.as_ref()?.picker.as_ref()
    }
    pub fn review_destination(&self) -> Option<usize> {
        self.picker()?.selected
    }
    pub fn picker_page(&self) -> Option<usize> {
        self.picker().filter(|p| p.open).map(|p| p.start / PAGE)
    }
    pub fn confirm_enabled(&self) -> bool {
        !self.confirm_label.is_empty()
            && self
                .picker()
                .is_none_or(|p| !p.open && p.selected.is_some())
    }
    pub(in crate::confirm) fn picker_controls(
        &self,
        body: Rect,
        viewport: (f32, f32),
    ) -> Option<Vec<(&str, Option<bool>, Rect)>> {
        let p = self.picker().filter(|p| p.open)?;
        let menu = p.menu(p.field(body));
        Some(
            p.rows()
                .into_iter()
                .enumerate()
                .map(|(i, (label, on))| (label, on, menu.item_rect(viewport, i)))
                .collect(),
        )
    }
    pub(in crate::confirm) fn activate_picker(&mut self, i: Option<usize>) {
        let field_index = self.review_count() - 1;
        let r = self.review.as_mut().unwrap();
        let p = r.picker.as_mut().unwrap();
        let mut focus = field_index;
        if !p.open {
            r.expanded = false;
            p.open = true;
            let selected = p.selected.unwrap_or(0);
            p.start = selected / PAGE * PAGE;
            focus = selected - p.start + usize::from(p.start > 0);
        } else if let Some(row) = i {
            if !p.enabled(row) {
                return;
            }
            if p.footer_row_index() == Some(row) {
                p.open = false;
                p.footer_triggered = true;
            } else if row == 0 && p.start > 0 {
                p.start -= PAGE;
                focus = PAGE - 1 + usize::from(p.start > 0);
            } else {
                let index = p.start + row - usize::from(p.start > 0);
                if index == p.start + PAGE && index < p.items.len() {
                    p.start = index;
                    focus = 1;
                } else if let Some((label, modes)) = p.items.get(index) {
                    r.details[p.detail].1 = label.clone();
                    r.selected = r.selected.min(modes - 1);
                    p.selected = Some(index);
                    p.open = false;
                }
            }
        } else {
            p.open = false;
        }
        self.hover = None;
        self.focus = Hit::Option(focus);
        self.focus_moved = true;
    }
    pub(in crate::confirm) fn picker_key(&mut self, key: &Key) -> bool {
        let Some(p) = self.picker().filter(|p| p.open) else {
            return false;
        };
        let n = p.rows().len();
        let row = self.focused_option().unwrap_or(0).min(n - 1);
        match key {
            Key::Named(NamedKey::Escape) => self.activate_picker(None),
            Key::Named(NamedKey::Enter | NamedKey::Space) => self.activate_picker(Some(row)),
            Key::Named(NamedKey::ArrowDown | NamedKey::Tab) => {
                self.focus = Hit::Option((row + 1) % n)
            }
            Key::Named(NamedKey::ArrowUp) => self.focus = Hit::Option((row + n - 1) % n),
            _ => {}
        }
        self.hover = None;
        true
    }
    pub(in crate::confirm) fn draw_picker(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        viewport: (f32, f32),
    ) {
        let Some(p) = self.picker().filter(|p| p.open) else {
            return;
        };
        let mut menu = p.menu(p.field(self.body_rect(engine, viewport)));
        menu.hover = match self.hover {
            Some(Hit::Option(i)) => Some(i),
            _ => self.focused_option(),
        };
        let enabled: Vec<_> = (0..p.rows().len()).map(|i| p.enabled(i)).collect();
        menu.draw(scene, root, engine, viewport, &enabled);
    }
    pub(in crate::confirm) fn review_enabled(&self, i: usize) -> bool {
        if let Some(p) = self.picker() {
            if p.open {
                return p.enabled(i);
            }
            if self.is_choice(i) && p.items.iter().all(|(_, modes)| *modes == 0) {
                return false;
            }
            if self.is_choice(i)
                && let Some(index) = p.selected
            {
                return i < p.items[index].1;
            }
        }
        i < self.review_count()
    }
}
