// SPDX-License-Identifier: MPL-2.0

//! The frame around the results: the search box, the warning, the footer.

use koru_i18n::{Key as Word, fill, t};

use crate::*;

/// The chips' places, read from the frame that was drawn.
impl LauncherSurface {
    pub(crate) fn query_rect(&self) -> Rect {
        self.rect_of(elements::QUERY_KEY)
    }

    pub(crate) fn sort_rect(&self) -> Rect {
        self.rect_of(elements::SORT_KEY)
    }

    /// **Where the search is looking**, at the footer's left. In one place
    /// whatever the scope, so pressing it changes its words and nothing else.
    pub(crate) fn scope_chip_rect(&self) -> Rect {
        self.rect_of(elements::SCOPE_KEY)
    }

    /// Where the profile picker hangs from, while it is off.
    pub(crate) fn profiles_chip_rect(&self) -> Rect {
        let footer = self.viewport.1 - FOOTER_H;
        Rect::new(8.0, footer + 5.0, 180.0, 28.0)
    }

    /// The header buttons' chips.
    ///
    /// **`Literal`, and both are this surface's own bindings** — resolved
    /// by hand in [`LauncherSurface::key`] and written out by hand here, which is
    /// what the registry exists to stop. They are unregistered because this
    /// surface is a layer the table does not have yet: it is a window (and an
    /// overlay) beside the container rather than under it, and its `Ctrl+F`
    /// would have to be declared as sharing a chord with the document's find
    /// bar. Written up in `docs/contributing/techdebt/README.md`; they still go through the seam, so
    /// they turn quiet with every other hint in the app.
    pub(crate) fn tooltip_at(&self, x: f32, y: f32) -> Option<TooltipContent> {
        use koru_keys::{Hinted, Section, show_hint};
        let lang = koru_i18n::current();
        let hint = |text| show_hint(Hinted::Literal(text), Section::Tooltip);
        if self.scope_chip_rect().contains(x, y)
            && (matches!(self.scope, SearchScope::Workspace { .. }) || self.scope_home.is_some())
        {
            let label = if matches!(self.scope, SearchScope::Workspace { .. }) {
                t(lang, Word::LchSearchAll)
            } else {
                t(lang, Word::LchSearchThis)
            };
            return Some(
                TooltipContent::new(1, self.scope_chip_rect(), label)
                    .above()
                    .with_optional_shortcut(hint("Ctrl+Space")),
            );
        }
        if self.sort_rect().contains(x, y) {
            return Some(
                TooltipContent::new(
                    2,
                    self.sort_rect(),
                    fill(t(lang, Word::LchSort), &[sort_name(self.sort)]),
                )
                .with_optional_shortcut(hint("Ctrl+O")),
            );
        }
        None
    }
}
