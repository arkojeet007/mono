// SPDX-License-Identifier: MPL-2.0

//! **`koru-voice-ui`**: its one surface and that surface's support, a record,
//! written from the source they name. `registry/MANIFEST.md` lists the
//! files read, the modules excluded and why, and what building each
//! surface needs.

use super::*;

const OWNER: &str = "koru-voice-ui";

const HUD: &str = "crates/koru-voice-ui/src/hud.rs";

/// Every record of this crate, in the order the navigator lists them.
pub(super) const RECORDS: &[Entry] = &[
    // Construction: pure: new(lang, state); content-free by type (level and
    // lifecycle only)
    record(
        "C-VOICE-HUD",
        "VoiceHud",
        Key::UiLabVoiceHudName,
        Key::UiLabVoiceHudPurpose,
        Family::Compositions,
        Kind::DomainComposition,
        None,
        &[],
        source(OWNER, "koru_voice_ui", HUD),
        DESKTOP_NOT_ON_PHONES,
        &[
            painter("koru_voice_ui::VoiceHud"),
            painter_with(
                "koru_voice_ui::VoiceHud::new",
                &[values(
                    Key::UiLabControlState,
                    "koru_voice_ui::HudState",
                    HUD,
                    Declared::Enum,
                    &[
                        labelled("Recording", Key::UiLabOptionRecording),
                        labelled("Finalising", Key::UiLabOptionFinishing),
                        labelled("Refused", Key::UiLabOptionRefused),
                        labelled("Failed", Key::UiLabOptionFailed),
                    ],
                )],
            ),
            painter("koru_voice_ui::VoiceHud::draw"),
            support("koru_voice_ui::VoiceHud::action_at"),
            support("koru_voice_ui::HudState"),
            support("koru_voice_ui::HudAction"),
            support("koru_voice_ui::HUD_WIDTH"),
            support("koru_voice_ui::HUD_HEIGHT"),
        ],
    ),
];
