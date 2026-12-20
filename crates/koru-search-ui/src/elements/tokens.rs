// SPDX-License-Identifier: MPL-2.0

//! The Launcher's own sizes: what no shared step says.

use koru_draw::theme::Metric;

/// The search bar, and the footer.
pub(crate) const HEADER_HEIGHT: Metric = Metric::new("LAUNCHER_HEADER_H", 46.0);
pub(crate) const FOOTER_HEIGHT: Metric = Metric::new("LAUNCHER_FOOTER_H", 38.0);
pub(crate) const WARNING_HEIGHT: Metric = Metric::new("LAUNCHER_WARNING_H", 34.0);
/// Two lines of words and their air, whatever the offer says.
pub(crate) const OFFER_HEIGHT: Metric = Metric::new("LAUNCHER_OFFER_H", 68.0);
/// A button in the search bar, and one in the footer.
pub(super) const CONTROL_SIZE: Metric = Metric::new("LAUNCHER_CONTROL", 30.0);
pub(super) const FOOTER_CONTROL: Metric = Metric::new("LAUNCHER_FOOTER_CONTROL", 26.0);
/// The workspace's tile beside its name in the footer.
pub(super) const TILE_SIDE: Metric = Metric::new("LAUNCHER_TILE_SIDE", 18.0);
pub(super) const PIN_HEIGHT: Metric = Metric::new("LAUNCHER_PIN_H", 26.0);
pub(super) const LINK_HEIGHT: Metric = Metric::new("LAUNCHER_LINK_H", 28.0);
/// One New tile: a line in the panel, two in a tab.
pub(super) const TILE_HEIGHT: Metric = Metric::new("LAUNCHER_TILE_H", 38.0);
pub(super) const TALL_TILE_HEIGHT: Metric = Metric::new("LAUNCHER_TALL_TILE_H", 54.0);
/// Words no chat took: what they are, and why they are still here.
pub(crate) const NOT_SENT_HEIGHT: Metric = Metric::new("LAUNCHER_NOT_SENT_H", 46.0);
/// The search box of a tab, which has an edge of its own.
pub(super) const BOX_HEIGHT: Metric = Metric::new("LAUNCHER_BOX_H", 44.0);
/// The date read from the typed words.
pub(super) const DUE_HEIGHT: Metric = Metric::new("LAUNCHER_DUE_H", 22.0);
/// The line under a tab's start page, and what is in it.
pub(super) const START_HEIGHT: Metric = Metric::new("LAUNCHER_START_H", 44.0);
