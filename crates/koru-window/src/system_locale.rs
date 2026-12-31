// SPDX-License-Identifier: MPL-2.0

//! What language the machine is set to — **now in `koru-system-locale`**
//! (D33, [ADR-000-systemlocalecrate](../../../docs/decisions/ADR-000-systemlocalecrate.md)),
//! and re-exported here so `koru_window::system_locale::system_locale()` keeps
//! answering every caller that owns a window.
//!
//! It moved because a helper started on every web clip needs the language and
//! must not link the windowing library this crate does. The reader, its
//! reasons and its tests are all there; this module is only the old address.

pub use koru_system_locale::system_locale;
