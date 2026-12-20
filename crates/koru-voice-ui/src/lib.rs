// SPDX-License-Identifier: MPL-2.0

//! The Koru Voice pill: what is drawn over another app while dictating into
//! it.
//!
//! Presentation only. The host owns the hotkey, the target, the worker and
//! consent; this crate receives content-free facts and returns typed
//! intentions. What Voice is set to is drawn elsewhere, on Settings' Voice
//! page (`koru-settings-ui`).

mod hud;
pub use hud::{HUD_HEIGHT, HUD_WIDTH, HudAction, HudState, VoiceHud};
