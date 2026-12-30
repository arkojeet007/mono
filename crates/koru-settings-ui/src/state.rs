// SPDX-License-Identifier: MPL-2.0

//! **What the surface is told, and what it can tell about itself.**
//!
//! Three kinds of thing live here. [`Availability`] is the packet's owed state:
//! whether the authority is answering at all. [`VoiceFacts`], [`RendererRow`]
//! and [`AiSlot`] are readings a host takes of the world — a model cache, a
//! `renderer.conf`, an AI provider — none of which this crate may open. And
//! [`Notice`] is what a control says when what it asked for is not what came
//! back.

use std::time::{Duration, Instant};

use koru_settings::{DictationInput, DictationLanguage, DictationTier};

/// Whether the settings authority is answering.
///
/// **The SP-6b deviation this packet owes.** After a window has loaded
/// Settings, Gateway loss leaves the last authoritative values visible and
/// read-only rather than blank, wrong, or quietly accepting edits it cannot
/// keep. See [`crate::SettingsSurface::poll`] for how it is inferred and what
/// the client would have to grow for the inference to become an observation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Availability {
    /// The authority has answered, or has not yet been given a reason not to.
    #[default]
    Live,
    /// The authority is not answering. Rows draw dimmed with their last
    /// authoritative values and refuse edits, and the section says why.
    Down,
}

impl Availability {
    pub fn is_down(self) -> bool {
        self == Self::Down
    }
}

/// How long a patch may be outstanding before the surface calls the authority
/// down.
///
/// **Longer than a round trip and shorter than a person's patience.** The link
/// re-reads the section after a refused write, so a live authority publishes
/// *something* — the value it kept — well inside this. Nothing publishing at
/// all is the signal, and it is the only one the client offers today.
pub(crate) const PATCH_DEADLINE: Duration = Duration::from_secs(3);

/// How long the surface waits for its first authoritative section before it
/// concludes there is nobody to talk to.
///
/// Twice the authority's own startup budget, so a window that opened while the
/// Agent was still starting the Gateway is not called down for being early.
pub(crate) const FIRST_SECTION_DEADLINE: Duration =
    Duration::from_millis(koru_settings::STARTUP_WAIT_MILLIS * 2);

/// **What a control says when what it asked for is not what came back.**
///
/// Quiet, and beside the row rather than over it: a settings page that throws
/// a dialog because a preference did not persist is a settings page nobody
/// leaves open. The control has already been put back to the authoritative
/// value by the time this is drawn, which is the substance — the sentence only
/// explains a change the person can already see.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub(crate) text: String,
    pub(crate) at: Instant,
}

impl Notice {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// When the reconciliation happened. A host that wants the sentence to
    /// fade has what it needs; the surface itself does not fade it, because a
    /// notice that disappeared on a timer is a notice somebody can miss.
    pub fn at(&self) -> Instant {
        self.at
    }
}

/// **A reading of what this machine offers dictation**, taken by the host.
///
/// Every field is a sentence or a list the host resolved: the kill switch, the
/// verified model cache, the microphone the worker last saw, the size out of a
/// signed descriptor. None of it is derivable here, and a surface that tried
/// would have to link `koru-voice-models`, `koru-dictation` and the worker's
/// device enumeration — which is exactly the coupling that kept these rows
/// inside `apps/koru` until now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoiceFacts {
    /// Why there is nothing to configure, if there is nothing to configure.
    /// `Some` replaces every control with this one sentence.
    pub blocked: Option<String>,
    /// The languages the picker offers, *Detect automatically* first, each
    /// named in itself.
    pub languages: Vec<(DictationLanguage, String)>,
    /// The microphones, *System default* first, then what the worker saw, then
    /// a remembered device that is missing — kept precisely because it is
    /// missing.
    pub inputs: Vec<(DictationInput, String)>,
    /// *That microphone is not connected*, when there is one to say.
    pub input_note: Option<String>,
    /// The two tiers' labels, and the sentence each one earns.
    pub tiers: Vec<(DictationTier, String)>,
    pub tier_notes: Vec<(DictationTier, String)>,
    /// The Model row: what is installed, and the button beside it.
    pub model_line: String,
    pub model_action: String,
    /// Whether that button removes rather than installs. **Derived by the host
    /// from the verified cache**, never stored: a `bool` remembered across a
    /// change eventually answers *installed* for a directory another channel
    /// pruned (ADR-251).
    pub model_removes: bool,
    /// Whether a consent record exists to revoke. `false` draws no row —
    /// revoking a promise nobody made is a control with nothing to control.
    pub consent_granted: bool,
    /// What the revoke row says, and the word on its button.
    pub consent_line: String,
    pub consent_action: String,
    /// The dictation chord, printed by the host through `koru_keys::show_hint`
    /// so it goes quiet with every other guide hint.
    pub chord: Option<String>,
}

impl VoiceFacts {
    /// Whether the host has said anything at all about dictation. A host that
    /// has not — Koru AI, the Terminal — draws no section rather than an empty
    /// one.
    pub(crate) fn is_absent(&self) -> bool {
        self.blocked.is_none() && self.languages.is_empty() && self.model_line.is_empty()
    }

    /// The sentence the selected tier earns, or nothing if the host gave none.
    pub(crate) fn tier_note(&self, tier: DictationTier) -> &str {
        self.tier_notes
            .iter()
            .find(|(candidate, _)| *candidate == tier)
            .map_or("", |(_, note)| note.as_str())
    }
}

/// **Dictation into other apps, as the Koru Agent holds it.**
///
/// The switch and the wanted chord are settings, and the surface reads and
/// patches those itself. What only the Agent knows is here, read by the host:
/// a host whose Agent takes no machine-wide input gives none, and the card is
/// not drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OtherApps {
    /// Whether switching it on for the first time also starts the Agent at
    /// sign-in, which is what keeps the chord answering after a restart.
    pub start_on_login: bool,
    /// The chord the system gave the Agent. Not the wanted one when another
    /// program holds that, and `None` when it gave none.
    pub shortcut: Option<String>,
}

/// **The renderer passthrough, in the host's own vocabulary.**
///
/// `renderer.conf` is exempt from the settings authority (ADR-266): it is
/// machine-survival state read before any service exists. The surface draws the
/// row and never learns what a `RendererBackend` is — the tokens are opaque
/// strings the host minted and the host reads back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RendererRow {
    pub label: String,
    /// *Applies the next time Koru starts.*
    pub note: String,
    /// `(token, label)`, in the order the row offers them.
    pub options: Vec<(String, String)>,
    pub current: String,
}

impl RendererRow {
    /// A host that offers no choice — macOS has one backend, so the row would
    /// be a control with nothing to control.
    pub fn none() -> Self {
        Self::default()
    }

    pub(crate) fn is_offered(&self) -> bool {
        !self.options.is_empty()
    }
}

/// **The AI section's body, filled by the host.**
///
/// The provider rows live in `koru-ai-ui`, where they are private methods on
/// `ChatSurface` drawn at fixed offsets into that surface's own viewport, with
/// their effects going down a private channel — there is no public seam to
/// compose and no way to give them a rect. Rather than reimplement them here
/// (which would move where an AI provider is configured, and this packet
/// changes no behavior beyond the re-homing), the section is a slot: the host
/// supplies the sentence and the way in.
///
/// **Not drawn for now.** The Koru AI card is off the System page; a host may
/// still fill the slot, and the surface keeps it for when the card returns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AiSlot {
    /// What the host wants to say about the configured provider.
    pub note: String,
    /// The way in. `None` draws the note alone.
    pub action: Option<String>,
}

impl AiSlot {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_empty(&self) -> bool {
        self.note.is_empty() && self.action.is_none()
    }
}

/// **The spelling dictionary the check would use is not on this device.**
///
/// The host reads the disk and the download's progress; the surface draws the
/// sentence and, when there is something to press, the button — which raises
/// [`Request::DownloadDictionary`](crate::Request::DownloadDictionary).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DictionaryRow {
    /// What is missing, or how far the download has got, or why it stopped.
    pub line: String,
    /// *Download* or *Try again*; `None` while a download runs.
    pub action: Option<String>,
}

/// **One coding agent on *Agent runtimes***, as the host read it: which
/// agent, whether its CLI is ready, where its setup guide is, and whether it
/// is on. The host owns every part of it — the agent list, the probe, the
/// stored switch — and this crate only draws it and says what was pressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentProviderRow {
    /// The agent's key — `claude`, `codex`, … — which names its brand mark
    /// and what its switch turns off.
    pub key: String,
    /// Its brand name, the same in every language.
    pub name: String,
    pub status: AgentProviderStatus,
    /// Its install or setup page, opened by *Setup guide ↗*.
    pub guide: Option<&'static str>,
    pub on: bool,
    /// Whether the row offers *Install*: the host knows the vendor's install
    /// command for what `status` says is missing, and runs it in a terminal
    /// tab when pressed ([`Request::InstallAgent`](crate::Request::InstallAgent)).
    pub install: bool,
    /// A newer release of the agent's CLI, when its channel offers one: the
    /// row says *Update available* and carries *Update*
    /// ([`Request::UpdateAgent`](crate::Request::UpdateAgent)). This row is
    /// where the offer lives; nothing announces it on its own.
    pub update: Option<AgentUpdate>,
    /// Local sign-in action and live background browser sign-in status for this
    /// agent, shared across New bot, Settings, and chat surfaces.
    pub sign_in: Option<AgentSignIn>,
}

/// **Local sign-in state for one coding agent**, fed by the host from the
/// shared local sign-in engine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AgentSignIn {
    /// A background browser sign-in is currently running for this agent.
    pub signing_in: bool,
    /// The running sign-in printed a browser URL for *Open sign-in page*.
    pub sign_in_page: bool,
    /// The most recent background browser sign-in ended without succeeding.
    pub failed: bool,
}

/// **One agent's accounts** on *Agent runtimes* (docs/features/agent-accounts;
/// the user's design *5 · Settings, Agent runtimes*, 2026-11-30): inside the
/// agent's own row, behind *N accounts*. The person's own login and each
/// account added in Koru, the one in use tagged. The host reads them; the
/// page only draws them.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentAccounts {
    /// The agent's key — `claude`, `codex`.
    pub key: String,
    /// Its brand name.
    pub name: String,
    pub rows: Vec<AgentAccountRow>,
    /// What the agent's row adds to its status: *Work in use, 40% left*.
    pub status: Option<String>,
    /// The agent's own login (*Default*) is removed from Koru: it is not
    /// among `rows`, and the panel offers to show it again.
    pub default_hidden: bool,
}

/// One account in [`AgentAccounts`].
#[derive(Clone, Debug, PartialEq)]
pub struct AgentAccountRow {
    /// The account's id; `None` is the person's own login.
    pub id: Option<String>,
    /// Its name: the one the person gave it, else its email.
    pub label: String,
    /// One or two initials, on its tile.
    pub letter: String,
    /// Its colour, by a workspace colour's name; `None` is the neutral chip.
    pub color: Option<String>,
    /// Its email and plan, and — for one not in use — how much is left.
    pub detail: String,
    /// The account new work starts on: tagged *In use*, with its limits.
    pub active: bool,
    /// Signed in, so it can be used.
    pub usable: bool,
    /// Its login is gone or never finished: *Sign in again*.
    pub needs_sign_in: bool,
    /// Its sign-in is running in the browser: *Cancel*, and *Open sign-in
    /// page* once `sign_in_page` says the agent printed one.
    pub signing_in: bool,
    pub sign_in_page: bool,
    /// The in-use account's limits, a bar a window.
    pub limits: Vec<AgentAccountLimit>,
}

/// One window's limit of an account.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentAccountLimit {
    /// *5 hours*, *Week*.
    pub label: String,
    /// The share left, 0 to 1.
    pub left: f32,
    /// *40% left · resets in 29 min*.
    pub words: String,
    /// Little left: it warns.
    pub low: bool,
}

/// **A newer release of one agent's CLI**, as the host's last check read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentUpdate {
    /// The version on this computer.
    pub installed: String,
    /// The version its channel offers.
    pub latest: String,
    /// Its updater is running now: the row says so and offers nothing to
    /// press, because a running updater cannot be run again.
    pub running: bool,
}

/// **Where a new chat starts**, as the host's settings hold it: the
/// *Default permission for new chats* card. The host owns the stored values;
/// a press here moves the control at once and asks the host to store it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentDefaults {
    /// What a new chat with a supported agent (one with an auto mode)
    /// starts in.
    pub permission: koru_settings::AgentPermission,
    /// What a new chat with any other agent starts in: *Manual* or *Yolo*.
    pub permission_other: koru_settings::AgentPermission,
    /// The agent a new chat starts with, by key; `None` is *Auto*.
    pub agent: Option<String>,
    /// Why the chosen agent is not what a new chat gets — it is turned off,
    /// or not installed — in the host's words; `None` while it is.
    pub agent_note: Option<String>,
}

/// Whether an agent's CLI is ready, in the words the row says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentProviderStatus {
    /// Not read yet, or being read again.
    Checking,
    Ready,
    /// Its program is not on `PATH`; the row names it.
    NotInstalled {
        program: String,
    },
    /// Installed, and something Koru already knows stands in the way.
    NeedsAttention(AgentAttention),
}

/// Why an installed agent needs attention — only what Koru's existing
/// checks already know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentAttention {
    /// A version Koru's managed route does not accept yet. `found` is the
    /// version the agent printed and `needed` what the route accepts, when
    /// the session host said (one that predates them says neither, and the
    /// row keeps its old sentence). `update` is the command that updates
    /// it, named on the row when the agent has one, and `desktop_app` the
    /// agent's desktop app, whose own copy updates with the app — said
    /// after the command.
    UnsupportedVersion {
        found: Option<String>,
        needed: Option<NeededVersion>,
        update: Option<String>,
        desktop_app: Option<String>,
    },
    /// Signed out; `sign_in` is the command that signs it in, when known.
    SignedOut { sign_in: Option<String> },
    /// The check itself failed.
    CheckFailed,
    /// The agent's program did not start: `program --version` exited with
    /// an error or printed nothing — Kimi's CLI under a Node.js too old for
    /// it. Not a version Koru refused, so the row says to run the command
    /// and see why, and not to update.
    WontStart { program: String },
    /// The agent is installed but the program a chat runs it through is
    /// not — Claude's `claude-agent-acp`.
    AdapterMissing { program: String },
}

/// **What a managed route accepts of an agent's version**, as the row says
/// it. The host decides which applies; the page only words it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NeededVersion {
    /// This release or a newer one: updating fixes it.
    AtLeast(String),
    /// Only reviewed releases, of which this is the newest.
    Reviewed(String),
    /// Only reviewed releases, and the version found is newer than every
    /// one of them: this is as far as Koru has checked, and updating
    /// cannot help.
    CheckedUpTo(String),
}

impl AgentProviderStatus {
    /// The row's sentence: the status, and for one that is not ready, why.
    pub fn words(&self, lang: koru_i18n::Lang) -> String {
        use koru_i18n::{Key, fill, t};
        let detail = |status: Key, why: String| {
            fill(
                t(lang, Key::SettingsAgentStatusDetail),
                &[t(lang, status), &why],
            )
        };
        let not_on_path = |program: &str| fill(t(lang, Key::SettingsAgentNotOnPath), &[program]);
        match self {
            Self::Checking => t(lang, Key::TerminalChecking).to_owned(),
            Self::Ready => t(lang, Key::SettingsAgentReady).to_owned(),
            Self::NotInstalled { program } => {
                detail(Key::TerminalNotInstalled, not_on_path(program))
            }
            Self::NeedsAttention(why) => detail(
                Key::SettingsAgentNeedsAttention,
                match why {
                    AgentAttention::UnsupportedVersion {
                        found,
                        needed: Some(needed),
                        update,
                        desktop_app,
                    } => version_words(lang, found.as_deref(), needed, update, desktop_app),
                    AgentAttention::UnsupportedVersion { update: None, .. } => {
                        t(lang, Key::SettingsAgentUnsupportedVersion).to_owned()
                    }
                    AgentAttention::UnsupportedVersion {
                        update: Some(command),
                        desktop_app: None,
                        ..
                    } => fill(
                        t(lang, Key::SettingsAgentUnsupportedVersionUpdate),
                        &[command],
                    ),
                    AgentAttention::UnsupportedVersion {
                        update: Some(command),
                        desktop_app: Some(app),
                        ..
                    } => fill(
                        t(lang, Key::SettingsAgentUnsupportedVersionUpdateDesktopApp),
                        &[command, app],
                    ),
                    AgentAttention::SignedOut { sign_in: None } => {
                        t(lang, Key::SettingsAgentSignedOut).to_owned()
                    }
                    AgentAttention::SignedOut {
                        sign_in: Some(command),
                    } => fill(t(lang, Key::SettingsAgentSignedOutRun), &[command]),
                    AgentAttention::CheckFailed => {
                        t(lang, Key::SettingsAgentCheckFailed).to_owned()
                    }
                    AgentAttention::WontStart { program } => {
                        fill(t(lang, Key::SettingsAgentWontStart), &[program])
                    }
                    AgentAttention::AdapterMissing { program } => not_on_path(program),
                },
            ),
        }
    }
}

/// **A refused version, said plainly**: what was found and what Koru needs,
/// then — where updating is the fix — the update command and the desktop
/// app's note. A version newer than everything Koru has checked gets no
/// update command: updating cannot reach a release that is not out yet.
fn version_words(
    lang: koru_i18n::Lang,
    found: Option<&str>,
    needed: &NeededVersion,
    update: &Option<String>,
    desktop_app: &Option<String>,
) -> String {
    use koru_i18n::{Key, fill, t};
    let mut words = match (needed, found) {
        (NeededVersion::AtLeast(needed), Some(found)) => fill(
            t(lang, Key::SettingsAgentVersionFoundNeedsAtLeast),
            &[found, needed],
        ),
        (NeededVersion::AtLeast(needed), None) => {
            fill(t(lang, Key::SettingsAgentVersionNeedsAtLeast), &[needed])
        }
        (NeededVersion::CheckedUpTo(newest), Some(found)) => {
            return fill(
                t(lang, Key::SettingsAgentVersionFoundNewerThanChecked),
                &[found, newest],
            );
        }
        (NeededVersion::Reviewed(newest), Some(found)) => fill(
            t(lang, Key::SettingsAgentVersionFoundUnchecked),
            &[found, newest],
        ),
        (NeededVersion::Reviewed(newest) | NeededVersion::CheckedUpTo(newest), None) => {
            fill(t(lang, Key::SettingsAgentVersionNewestSupported), &[newest])
        }
    };
    let mut then = |sentence: String| {
        words = fill(t(lang, Key::SettingsAgentSentences), &[&words, &sentence]);
    };
    if let Some(command) = update {
        then(fill(t(lang, Key::SettingsAgentRunToUpdate), &[command]));
        if let Some(app) = desktop_app {
            then(fill(t(lang, Key::SettingsAgentDesktopAppUpdates), &[app]));
        }
    }
    words
}

#[cfg(test)]
mod tests;
