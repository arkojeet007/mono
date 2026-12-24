// SPDX-License-Identifier: MPL-2.0

//! Local to the UI thread, like the emoji picker history. The four custom
//! theme swatches outlive eviction from the shared row of recent colors.
use super::{ColorPopoverMode, format_hex_rgb, parse_hex_rgb};
use koru_draw::theme;
use std::cell::RefCell;

pub(super) const LIMIT: usize = 7;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColorHistory {
    pub(super) recent: Vec<u32>,
    last: [Option<u32>; 4],
}

thread_local! {
    static HISTORY: RefCell<ColorHistory> = RefCell::default();
}

impl ColorHistory {
    pub fn current() -> Self {
        HISTORY.with_borrow(Clone::clone)
    }

    pub fn restore(&self) {
        HISTORY.with_borrow_mut(|history| history.clone_from(self));
    }

    /// Preserve custom colors from profiles created before history was recorded.
    /// Loading preferences should never add an entry to the recent row.
    pub fn restore_with_theme(&self) {
        self.restore();
        for dark in [false, true] {
            for mode in [
                ColorPopoverMode::Base { dark },
                ColorPopoverMode::Accent { dark },
            ] {
                if let (Some(i), Some(rgb)) = (mode.slot(), mode.active_custom()) {
                    HISTORY.with_borrow_mut(|history| history.last[i] = Some(rgb));
                }
            }
        }
    }

    pub fn parse(text: &str) -> Self {
        let mut history = Self::default();
        let mut fields = text.split(',');
        for slot in &mut history.last {
            *slot = fields.next().and_then(parse_hex_rgb);
        }
        for rgb in fields.take(LIMIT).filter_map(parse_hex_rgb) {
            if !history.recent.contains(&rgb) {
                history.recent.push(rgb);
            }
        }
        history
    }

    pub fn encode(&self) -> String {
        self.last
            .iter()
            .copied()
            .chain(self.recent.iter().copied().map(Some))
            .map(|rgb| rgb.map(format_hex_rgb).unwrap_or_default())
            .collect::<Vec<_>>()
            .join(",")
    }

    pub(super) fn remove(rgb: u32) {
        HISTORY.with_borrow_mut(|history| {
            history.recent.retain(|&color| color != rgb);
            for slot in &mut history.last {
                if *slot == Some(rgb) {
                    *slot = None;
                }
            }
        });
    }
}

impl ColorPopoverMode {
    fn active_custom(self) -> Option<u32> {
        let (active, presets) = match self {
            Self::Base { dark } => (
                theme::base_color(dark),
                if dark {
                    theme::BASE_TINTS_DARK
                } else {
                    theme::BASE_TINTS_LIGHT
                },
            ),
            Self::Accent { dark } => (
                theme::accent_color(dark),
                if dark {
                    theme::ACCENT_CHOICES_DARK
                } else {
                    theme::ACCENT_CHOICES_LIGHT
                },
            ),
            Self::Tile { .. } => return None,
        };
        active.filter(|rgb| !presets.contains(rgb))
    }

    pub fn theme_swatch(self) -> Option<u32> {
        self.active_custom().or_else(|| self.last_custom())
    }

    fn slot(self) -> Option<usize> {
        match self {
            Self::Base { dark } => Some(usize::from(dark)),
            Self::Accent { dark } => Some(2 + usize::from(dark)),
            Self::Tile { .. } => None,
        }
    }

    pub fn last_custom(self) -> Option<u32> {
        self.slot()
            .and_then(|i| HISTORY.with_borrow(|history| history.last[i]))
    }

    pub fn remember(self, rgb: u32) {
        HISTORY.with_borrow_mut(|history| {
            if let Some(i) = self.slot() {
                history.last[i] = Some(rgb);
            }
            history.recent.retain(|&color| color != rgb);
            history.recent.insert(0, rgb);
            history.recent.truncate(LIMIT);
        });
    }
}
