// SPDX-License-Identifier: MPL-2.0

//! The closed registry: every setting this authority knows, and nothing else.
//!
//! **Closed is the point.** The alternative — a property bag, or a settings
//! table, or a CRDT — makes "what settings are there?" a question you answer by
//! reading whatever happens to be on disk, and makes adding one a thing that
//! can happen by accident at a call site. Here a setting exists because there
//! is a row for it, the row names its section, its storage class and the file
//! it lands in, and `registry/tests.rs` fails if a row and its patch field
//! disagree.
//!
//! The rows are frozen from the SP-6 plan, which is itself frozen from the
//! 2026-08-31 survey. The plan document is the checklist: a row here that is
//! not in the plan, or a plan entry with no row, is a bug in one of the two.

use crate::sections::{Section, StorageClass};

#[cfg(test)]
mod tests;

/// Which file a setting's bytes land in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Backing {
    /// The roaming `preferences.conf`.
    PreferencesConf,
    /// The roaming `terminal.conf`.
    TerminalConf,
    /// The device-local `desktop-v1.json`.
    DesktopJson,
    /// `ai.db` plus the OS vault, behind the AI worker. Not this crate's file.
    AiAuthority,
}

impl Backing {
    pub fn token(self) -> &'static str {
        match self {
            Self::PreferencesConf => "preferences.conf",
            Self::TerminalConf => "terminal.conf",
            Self::DesktopJson => "desktop-v1.json",
            Self::AiAuthority => "ai.db + OS vault",
        }
    }
}

/// The kind of value a setting holds, for documentation and for the API shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    /// A closed set of tokens.
    Token,
    /// True or false.
    Flag,
    /// A bounded number.
    Number,
    /// Free text the authority validates the shape of.
    Text,
    /// A font role: a family, or the explicit "follow the app" state.
    Font,
    /// A value that may be absent, and whose absence is meaningful.
    Nullable,
}

/// One setting.
#[derive(Clone, Copy, Debug)]
pub struct SettingSpec {
    /// The field name in the section type and in a patch body. **Not** the
    /// on-disk key: those are a migration concern and several differ.
    pub field: &'static str,
    pub section: Section,
    pub storage: StorageClass,
    pub backing: Backing,
    pub kind: ValueKind,
    /// What it means, and any behavior that is not obvious from the type.
    pub doc: &'static str,
}

/// The table.
///
/// Global's roaming half first, then Global's device-local half, then
/// Terminal, then the AI facade — which is the order the plan freezes them in.
pub const REGISTRY: &[SettingSpec] = &[
    SettingSpec {
        field: "heading_weight",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Number,
        doc: "Document heading and title weight: 500 or 600 (default). Changing it refreshes text layout.",
    },
    SettingSpec {
        field: "text_hinting",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Flag,
        doc: "Fit glyph outlines to the pixel grid. Default on.",
    },
    SettingSpec {
        field: "text_antialiasing",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "Whole-window sampling accepts area, msaa8 or msaa16. Light theme defaults to area.",
    },
    SettingSpec {
        field: "text_offset",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Number,
        doc: "Text translation on both axes in physical pixels, 0 to 1. Light theme; default 0.",
    },
    SettingSpec {
        field: "text_gamma",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Number,
        doc: "Glyph coverage exponent, 0 to 3. Light theme defaults to 1.25 on Windows DX12/Auto and Vulkan, and 1 elsewhere.",
    },
    SettingSpec {
        field: "text_cutoff",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Number,
        doc: "Discard glyph coverage below this fraction, 0 to 0.5. Light theme defaults to 0.",
    },
    SettingSpec {
        field: "text_hinting_dark",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Flag,
        doc: "Fit glyph outlines to the pixel grid. Dark theme; default on.",
    },
    SettingSpec {
        field: "text_antialiasing_dark",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "Native window sampling: area, msaa8 or msaa16. Defaults to area on DX12/Auto and non-Windows (msaa16 on Windows Vulkan). Sampling applies to the whole scene.",
    },
    SettingSpec {
        field: "text_offset_dark",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Number,
        doc: "Text translation on both axes in physical pixels, 0 to 1. Dark theme; default 0.",
    },
    SettingSpec {
        field: "text_gamma_dark",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Number,
        doc: "Glyph coverage exponent, 0 to 3. Dark theme; Windows DX12/Auto default 1, Vulkan default 0.75, otherwise neutral 1.",
    },
    SettingSpec {
        field: "text_cutoff_dark",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Number,
        doc: "Discard glyph coverage below this fraction, 0 to 0.5. Dark theme defaults to 0.15 on Windows Vulkan and 0 elsewhere.",
    },
    SettingSpec {
        field: "icon_pack",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "In-app icon artwork: Phosphor, Tabler, Lucide or Remix. Absent until the \
              person chooses one, which follows the build's default artwork. Applied \
              immediately.",
    },
    // ------------------------------------ Global, roaming: preferences.conf
    SettingSpec {
        field: "theme",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "Light, dark, or follow the system. A pre-theme build's `dark=` \
              is ignored on read and never written: it was on every save, so \
              it was a habit rather than a choice.",
    },
    SettingSpec {
        field: "caret_color",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "The light theme's text caret and selection color.",
    },
    SettingSpec {
        field: "caret_color_dark",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "The dark theme's text caret and selection color, independent of light.",
    },
    SettingSpec {
        field: "caret_width",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "The text caret's width. `x4`/`x8` are read for compatibility \
              and written as `4x`/`8x`.",
    },
    SettingSpec {
        field: "caret_height",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "The text caret's height, as a fraction of the line.",
    },
    SettingSpec {
        field: "ui_font",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Font,
        doc: "The interface typeface. `follow_default` is an explicit state \
              and persists as no key at all — never as today's default \
              spelled out, which is what froze the default for everyone who \
              had ever saved.",
    },
    SettingSpec {
        field: "body_font",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Font,
        doc: "The document body typeface. Follow-the-app as above.",
    },
    SettingSpec {
        field: "headings_font",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Font,
        doc: "The headings typeface. Follow-the-app as above.",
    },
    SettingSpec {
        field: "code_font",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Font,
        doc: "The code-block typeface. Follow-the-app as above, and \
              deliberately not the terminal's font.",
    },
    SettingSpec {
        field: "chat_font",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Font,
        doc: "The AI chat's typeface — its messages and the box a person types \
              in. `follow_default` follows the app font (`ui_font`), now and \
              later, rather than a default of its own, and persists as no key. \
              A code block or inline code in a message keeps the code font.",
    },
    SettingSpec {
        field: "density",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "How much space the interface leaves around things.",
    },
    SettingSpec {
        field: "scroll_speed",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "How many steps one mouse-wheel notch moves a pane: `1x`, `2x` \
              (the default), `3x`, `4x`, `8x` or `16x`. Pixel-precise trackpad scrolling \
              follows the finger and is not scaled.",
    },
    SettingSpec {
        field: "app_text_size",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "The app's own text size in px: 14, 15, 16, 17 or 18, written as \
              `app_text_size=`. Menus, the sidebar, controls and chats are set from it, \
              each at a whole pixel size; documents keep their own size. Absent until \
              chosen, which follows the build's default (14).",
    },
    SettingSpec {
        field: "document_text_size",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "The document body size in px: 14, 15, 16, 17, 18, 20 or 22, written as \
              `doc_text_size=`. Headings, code and block spacing scale with it; the app's \
              own text does not. Absent until chosen, which follows the build's default \
              (16).",
    },
    SettingSpec {
        field: "logo_color_light",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Nullable,
        doc: "The Koru logo tone in the light theme, written as `logo_color_light=#rrggbb`. \
              Any `#rrggbb`, not only the swatches offered. Absent, or `null` in a patch, \
              shows the colorful logo.",
    },
    SettingSpec {
        field: "logo_color_dark",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Nullable,
        doc: "The Koru logo tone in the dark theme, written as `logo_color_dark=#rrggbb`. \
              Kept apart from the light one. Absent, or `null` in a patch, shows the colorful \
              logo.",
    },
    SettingSpec {
        field: "base_color_light",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Nullable,
        doc: "The window's base color — the rail, header, side lanes and foot — in the \
              light theme, written as `base_color_light=#rrggbb`. Any `#rrggbb`, not only \
              the swatches offered. Absent, or `null` in a patch, follows the theme.",
    },
    SettingSpec {
        field: "base_color_dark",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Nullable,
        doc: "The window's base color in the dark theme, written as \
              `base_color_dark=#rrggbb`. Kept apart from the light one: a tint that sits \
              well on light is wrong on dark. Absent, or `null` in a patch, follows the \
              theme.",
    },
    SettingSpec {
        field: "accent_color_light",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Nullable,
        doc: "The accent — the colour a primary action, a link and a selected control \
              wear — in the light theme, written as `accent_color_light=#rrggbb`. Absent, \
              or `null` in a patch, follows the theme.",
    },
    SettingSpec {
        field: "accent_color_dark",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Nullable,
        doc: "The accent in the dark theme, written as `accent_color_dark=#rrggbb`. Kept \
              apart from the light one. Absent, or `null` in a patch, follows the theme.",
    },
    SettingSpec {
        field: "zoom",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Number,
        doc: "The interface scale, 0.5 to 2.0. Out of range is ignored rather \
              than clamped — the guarded-geometry stance.",
    },
    SettingSpec {
        field: "default_view_mode",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "The view mode a document opens in when it has no override of \
              its own. A document's own override is `docpref.*` and stays \
              with the host: it is per-document state, not a preference.",
    },
    SettingSpec {
        field: "default_canvas_background",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Nullable,
        doc: "The canvas background a document opens with. `auto` follows the \
              theme; a color is `#rrggbb` and always opaque.",
    },
    SettingSpec {
        field: "pinned_show_title",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Flag,
        doc: "Whether pinned tabs show their titles. Selecting an option updates open pins and sets the default for new pins.",
    },
    SettingSpec {
        field: "tabs_per_workspace",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Flag,
        doc: "Workspace tabs: whether each workspace keeps its own tabs, put aside when \
              you leave it and back when you return (`1`), or the open tabs stay as you \
              switch (`0`, the default). Pinned tabs stay in every workspace either way.",
    },
    SettingSpec {
        field: "popout_close",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "What closing a popped-out document does. `restore_tab` \
              persists as `restore`.",
    },
    SettingSpec {
        field: "emoji_skin_tone",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Text,
        doc: "The skin-tone modifier the emoji picker applies. The picker's \
              *recents* are derived state and are not a setting: they move to \
              the host's profile-slot file in SP-6b.",
    },
    SettingSpec {
        field: "dictation_gesture",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "Push-to-talk or toggle. Persists as `dictation_toggle=0|1`; \
              only `1` means toggle, matching all three current readers.",
    },
    SettingSpec {
        field: "dictation_language",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Nullable,
        doc: "The language dictation transcribes, or automatic. The authority \
              validates a tag's shape and never resolves it: the closed set \
              of languages is the consumer's.",
    },
    SettingSpec {
        field: "dictation_tier",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Token,
        doc: "Which speech model quality tier runs. Persists as \
              `dictation_quality=`.",
    },
    SettingSpec {
        field: "dictation_input",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Nullable,
        doc: "Which microphone dictation opens. The device name **roams** — \
              ADR-252's recorded reasoning, kept deliberately even though a \
              device belongs to a machine.",
    },
    SettingSpec {
        field: "spellcheck_enabled",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Flag,
        doc: "Whether misspelled words are underlined while typing. On by \
              default (spell-check plan D7); a language with no dictionary \
              degrades to quietly-off at the consumer, never here.",
    },
    SettingSpec {
        field: "spellcheck_language",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Nullable,
        doc: "The language spelling is checked in, or automatic — the \
              profile's locale. The authority validates a tag's shape and \
              never resolves it: the closed set of dictionaries is the \
              consumer's.",
    },
    SettingSpec {
        field: "favorite_models",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Nullable,
        doc: "The models starred in the chat's model picker, as `{agent, model}` pairs: \
              an agent key (`claude`, `codex`, …) and the model id it takes, in the \
              order they were starred. The picker lists them under *Favorites* at the \
              top of its agent rail. Written whole; an empty list clears them. Written \
              as `favorite_models=[\"agent:model\", …]`, and only while there is one; a \
              build without the key carries it through its writes. Roaming: a favorite \
              follows the person. An agent turned off on a machine keeps its favorites \
              and the picker hides them there.",
    },
    SettingSpec {
        field: "link_previews",
        section: Section::Global,
        storage: StorageClass::Roaming,
        backing: Backing::PreferencesConf,
        kind: ValueKind::Flag,
        doc: "Whether web links in Bot and AI replies show the linked page's title, \
              site icon and a hover preview card. Koru fetches each linked page from \
              this computer, so the site sees the person's IP address; off fetches \
              nothing and links read as written. On by default.",
    },
    // ------------------------------ Global, device-local: desktop-v1.json
    SettingSpec {
        field: "close_behavior",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Token,
        doc: "What closing the last window does: ask, go to the tray, or quit.",
    },
    SettingSpec {
        field: "global_shortcut",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Text,
        doc: "The chord that raises global search. Currently writerless — no \
              surface changes it — and the registry defines it anyway, \
              because a value the app reads and nothing can write is the hole \
              this authority exists to close.",
    },
    SettingSpec {
        field: "global_dictation_enabled",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Flag,
        doc: "Whether global dictation is enabled. It defaults off and moves \
              only through an acknowledged settings write after the Voice \
              notice has been accepted.",
    },
    SettingSpec {
        field: "global_dictation_shortcut",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Text,
        doc: "The requested global Dictation chord. Agent owns registration \
              and reports a fallback or conflict separately.",
    },
    SettingSpec {
        field: "start_on_login",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Flag,
        doc: "Whether Koru starts with the session. **The OS side effect must \
              succeed before the value commits**, exactly as today, so this \
              field is refused unless a host has installed a \
              `StartOnLoginPort`. A stored `true` that the registry never got \
              is a lie the person cannot see.",
    },
    SettingSpec {
        field: "bots_session_capacity",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Nullable,
        doc: "Maximum live Bot agent sessions, running or idle. A positive integer; null uses five, lowered to one per 2 GB of installed RAM, at least one. Applied at the next admission; reducing it does not kill running work.",
    },
    SettingSpec {
        field: "reminder_start_on_login_explained",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Flag,
        doc: "Whether this installation has recorded the one-time reminder \
              explanation for starting Koru with the session. It is local \
              shell state, not reminder data and does not roam.",
    },
    SettingSpec {
        field: "automatic_update_checks",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Flag,
        doc: "Whether the Agent checks for updates on its own schedule. \
              **Moved here from `koru-update`'s `state.json`**, which stays \
              that crate's runtime state; the value is seeded from it once. \
              Its default is `true` on both sides: a bool that defaulted the \
              other way would silently stop updating every existing install.",
    },
    SettingSpec {
        field: "delegate_temporary_root",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Nullable,
        doc: "Where Koru makes a folder for a delegated run that belongs to no \
              project. `null` — and an absent key — mean the platform's \
              temporary directory, which is the only place the default is \
              spelled (`paths::delegate_temporary_base`). Device-local \
              because it names a directory on *this* machine: a path that \
              roamed would send a run to a folder the other computer does not \
              have. Whether the folder can be written to is settled where it \
              is chosen, not here — see ADR-365.",
    },
    SettingSpec {
        field: "recording",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Nullable,
        doc: "The internal session recorder's last-used modal values \
              (SESSIONRECORD): preset token, custom width/height, frame rate, \
              cursor, and the folder the last clip went to. Written whole on \
              every Record; absent means first use, which is the modal's own \
              default set. Device-local because the folder names a directory \
              on this machine — the delegate_temporary_root rule.",
    },
    SettingSpec {
        field: "disabled_agents",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Nullable,
        doc: "The coding agents turned off on this machine (Settings → \
              Coding → Agent providers), by agent key — `claude`, `codex`, \
              …. An agent listed is hidden from the chat's agent picker, the \
              terminal's Agents menu and new-session choices; its chats and \
              sessions are kept. Absent — and an empty list — mean every \
              agent is on, so an agent a later Koru adds starts on. \
              Device-local because the agents installed differ per machine.",
    },
    SettingSpec {
        field: "default_permission",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Token,
        doc: "The permission a new chat with a supported agent — one with \
              an auto mode, Claude or Codex — starts in (Settings → Coding → \
              Agent providers): `manual`, `auto` or `yolo`, mapped onto the \
              agent's own modes by `koru-ai-ui`'s `approval_modes`. A change \
              inside a chat stays that chat's. Absent is `manual`. \
              Device-local beside `disabled_agents`.",
    },
    SettingSpec {
        field: "default_permission_other",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Token,
        doc: "The same for every other agent — one with no auto mode: \
              `manual` or `yolo`, never `auto` (refused on a patch, read as \
              `manual` from a file). Yolo falls back to the agent's asking \
              mode when the agent offers no full-access mode. Absent is \
              `manual`.",
    },
    SettingSpec {
        field: "default_agent",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Nullable,
        doc: "The agent a new chat starts with (Settings → Coding → Agent \
              providers), by agent key. `null` — and an absent key — is \
              Auto: the last agent used. An agent turned off or not \
              installed falls back to Auto where a chat is made, and the \
              page says so; the key is kept.",
    },
    SettingSpec {
        field: "agent_order",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Nullable,
        doc: "The order the coding agents are listed in (dragged on \
              Settings → Coding → Agent providers), by agent key: the chat's \
              agent rail, the Agents menu, the Default agent chips and the \
              delegate dialog follow it. Absent — and an empty list — is the \
              built-in order, Claude first; an agent it does not name \
              follows the named ones. Device-local beside disabled_agents.",
    },
    SettingSpec {
        field: "launcher_destination_workspace",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Nullable,
        doc: "The workspace the launcher puts new documents, tasks and chats \
              in, by workspace id. `null` — and an absent key — is the \
              workspace last used, and so is one that no longer exists.",
    },
    SettingSpec {
        field: "default_task_lists",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Nullable,
        doc: "The list a new task goes to, by workspace id. A workspace that \
              is not named, or whose list is gone, uses its Inbox. A patch \
              changes only the workspaces it names; `null` for one puts its \
              Inbox back.",
    },
    SettingSpec {
        field: "default_agent_terminal",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Nullable,
        doc: "The agent a new agent terminal starts, by agent key. `null` — \
              and an absent key — is the last one used. Separate from \
              default_agent, which is the chat's.",
    },
    SettingSpec {
        field: "text_rendering_backends",
        section: Section::Global,
        storage: StorageClass::DeviceLocal,
        backing: Backing::DesktopJson,
        kind: ValueKind::Nullable,
        doc: "Per-GPU-backend text rendering overrides (`dx12`, `vulkan`, `gl`, `metal`), \
              split into light and dark themes. Device-local because DX12 (Windows Auto) \
              and Vulkan rasterize edge coverage differently and keep separate defaults.",
    },
    // ------------------------------------- Terminal, roaming: terminal.conf
    SettingSpec {
        field: "theme",
        section: Section::Terminal,
        storage: StorageClass::Roaming,
        backing: Backing::TerminalConf,
        kind: ValueKind::Token,
        doc: "The terminal's theme.",
    },
    SettingSpec {
        field: "font",
        section: Section::Terminal,
        storage: StorageClass::Roaming,
        backing: Backing::TerminalConf,
        kind: ValueKind::Font,
        doc: "The terminal typeface — mono-restricted, and its own value \
              rather than Global's `code_font`. A proportional family is \
              refused rather than silently replaced.",
    },
    SettingSpec {
        field: "zoom",
        section: Section::Terminal,
        storage: StorageClass::Roaming,
        backing: Backing::TerminalConf,
        kind: ValueKind::Number,
        doc: "The terminal's scale, 0.5 to 2.0.",
    },
    SettingSpec {
        field: "cursor_color",
        section: Section::Terminal,
        storage: StorageClass::Roaming,
        backing: Backing::TerminalConf,
        kind: ValueKind::Token,
        doc: "The terminal cursor's color.",
    },
    SettingSpec {
        field: "cursor_width",
        section: Section::Terminal,
        storage: StorageClass::Roaming,
        backing: Backing::TerminalConf,
        kind: ValueKind::Token,
        doc: "The terminal cursor's width; `application` follows the app's \
              caret.",
    },
    SettingSpec {
        field: "cursor_height",
        section: Section::Terminal,
        storage: StorageClass::Roaming,
        backing: Backing::TerminalConf,
        kind: ValueKind::Token,
        doc: "The terminal cursor's height; `application` follows the app's \
              caret.",
    },
    SettingSpec {
        field: "cursor_blink",
        section: Section::Terminal,
        storage: StorageClass::Roaming,
        backing: Backing::TerminalConf,
        kind: ValueKind::Token,
        doc: "Whether the terminal cursor blinks; `application` follows the \
              app.",
    },
    SettingSpec {
        field: "composer_default",
        section: Section::Terminal,
        storage: StorageClass::Roaming,
        backing: Backing::TerminalConf,
        kind: ValueKind::Flag,
        doc: "Whether a **new** terminal window opens with its composer \
              showing. Whether an existing window's composer is open is that \
              window's furniture and stays its `input_area` row.",
    },
    SettingSpec {
        field: "default_shell",
        section: Section::Terminal,
        storage: StorageClass::Roaming,
        backing: Backing::TerminalConf,
        kind: ValueKind::Nullable,
        doc: "Built-in shell profile key to launch for new terminals \
              (`powershell`, `bash`, …). `null` uses the OS platform shell.",
    },
    // --------------------------------------------- AI, delegated: ai.db
    SettingSpec {
        field: "selected_provider",
        section: Section::Ai,
        storage: StorageClass::Delegated,
        backing: Backing::AiAuthority,
        kind: ValueKind::Nullable,
        doc: "Which provider answers. Absent until somebody has chosen one — \
              `ai.db` deliberately has no default row.",
    },
    SettingSpec {
        field: "openai_model",
        section: Section::Ai,
        storage: StorageClass::Delegated,
        backing: Backing::AiAuthority,
        kind: ValueKind::Nullable,
        doc: "The OpenAI model. `null` clears it.",
    },
    SettingSpec {
        field: "openai_reasoning",
        section: Section::Ai,
        storage: StorageClass::Delegated,
        backing: Backing::AiAuthority,
        kind: ValueKind::Token,
        doc: "How much reasoning OpenAI is asked for.",
    },
    SettingSpec {
        field: "openai_credential_configured",
        section: Section::Ai,
        storage: StorageClass::Delegated,
        backing: Backing::AiAuthority,
        kind: ValueKind::Flag,
        doc: "**Read-only.** Whether a key is in the OS vault. The key itself \
              is write-only and does not pass through this authority in \
              either direction; the vault stays `koru-ai-provider`'s.",
    },
    SettingSpec {
        field: "ollama_endpoint",
        section: Section::Ai,
        storage: StorageClass::Delegated,
        backing: Backing::AiAuthority,
        kind: ValueKind::Text,
        doc: "Where the local Ollama server is. Validated to an http/https \
              URL with a host and no userinfo, query or fragment — the same \
              shape `ai.db`'s repository enforces, checked here so the \
              authority refuses before the worker has to.",
    },
    SettingSpec {
        field: "ollama_model",
        section: Section::Ai,
        storage: StorageClass::Delegated,
        backing: Backing::AiAuthority,
        kind: ValueKind::Nullable,
        doc: "The Ollama model. `null` clears it.",
    },
    SettingSpec {
        field: "ollama_reasoning",
        section: Section::Ai,
        storage: StorageClass::Delegated,
        backing: Backing::AiAuthority,
        kind: ValueKind::Token,
        doc: "How much reasoning Ollama is asked for.",
    },
];

/// Every row in one section.
pub fn settings_in(section: Section) -> impl Iterator<Item = &'static SettingSpec> {
    REGISTRY.iter().filter(move |spec| spec.section == section)
}

/// What this authority deliberately does **not** own.
///
/// Written down rather than left implicit, because "why is this not a setting?"
/// is the question that turns a closed registry back into a property bag. Each
/// entry names the thing and the criterion that excludes it.
pub const EXEMPTIONS: &[(&str, &str)] = &[
    (
        "renderer.conf",
        "Machine-survival state, read before any service exists — if the \
         renderer choice needed the Gateway, a machine that cannot start the \
         renderer could never be told to use a different one. The Settings \
         surface writes it through a narrow authority passthrough rather than \
         through the registry.",
    ),
    (
        "the voice-consent record",
        "A revocable legal record, not a preference. It stays \
         `koru-voice-consent`'s; the Settings surface's revoke row acts \
         through that crate.",
    ),
    (
        "AI secrets",
        "The OS vault's, and write-only. The API returns configured-state and \
         never a value or a vault label.",
    ),
    (
        "window geometry, pinned-on-top, `input_area`, pane and tab state",
        "Per-window furniture and session state. The criterion is whether two \
         windows could reasonably disagree: if they can, it is not a setting.",
    ),
    (
        "`opened.*`, `docpref.*`, `hide_completed`, `show_archived`, `search.conf`",
        "Per-document and per-view state. `opened.*` is misfiled in the \
         preferences file today; that is recorded rather than inherited \
         silently.",
    ),
    (
        "`emoji_recents`, `last_export_dir`",
        "Derived state that happened to share a file with preferences. They \
         move to the host's profile-slot settings file in SP-6b, so the \
         roaming file can have one owner without admitting derived state to \
         the registry.",
    ),
    (
        "`global_search_height`",
        "Geometry, and only ever in the preferences file by adjacency. It \
         moves to a `windows.conf` row under the Agent's existing \
         `global-search` key in SP-6b.",
    ),
];
