// SPDX-License-Identifier: MPL-2.0

//! Exact CLI dialects and immutable process policy; no registration side effects.
use super::*;
use koru_session_profiles::{self as profiles, ManagedProviderRegistration};
use koru_session_protocol::{ProviderKind, VersionNeed};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AcpDialect {
    Generic,
    Claude,
    OpenCode,
    Kimi,
    Grok,
    Antigravity,
    Devin,
    Copilot,
    Qwen,
    Muse,
}

impl AcpDialect {
    pub(super) fn registration(self) -> Option<ManagedProviderRegistration> {
        Some(match self {
            Self::Generic => return None,
            Self::Claude => profiles::CLAUDE_REGISTRATION,
            Self::OpenCode => profiles::OPENCODE_REGISTRATION,
            Self::Kimi => profiles::KIMI_REGISTRATION,
            Self::Grok => profiles::GROK_REGISTRATION,
            Self::Antigravity => profiles::ANTIGRAVITY_REGISTRATION,
            Self::Devin => profiles::DEVIN_REGISTRATION,
            Self::Copilot => profiles::COPILOT_REGISTRATION,
            Self::Qwen => profiles::QWEN_REGISTRATION,
            Self::Muse => profiles::MUSE_REGISTRATION,
        })
    }

    /// Until the version is known, allow a background listing for OpenCode.
    /// Version 1 supplies variants and legacy status in its verbose listing.
    /// Version 2 supplies the resolved catalog at startup, skipping that job.
    pub(super) fn catalog_source(self, version: Option<&str>) -> crate::providers::CatalogSource {
        use crate::providers::CatalogSource;
        match self {
            Self::OpenCode if version.is_none_or(|v| v.starts_with("1.")) => CatalogSource::Listing,
            Self::Generic => CatalogSource::OnDemand,
            Self::Claude
            | Self::OpenCode
            | Self::Kimi
            | Self::Grok
            | Self::Antigravity
            | Self::Devin
            | Self::Copilot
            | Self::Qwen
            | Self::Muse => CatalogSource::Probe,
        }
    }

    /// The version number in a `--version` print that is not one of the
    /// pinned ones: the whole print for the CLIs that print a bare number,
    /// the word after `grok` for Grok, nothing for a generic route. The
    /// caller checks it against the pin.
    pub(super) fn printed_version(self, printed: &str) -> Option<&str> {
        fn bare(text: &str) -> Option<&str> {
            let text = text.strip_prefix('v').unwrap_or(text);
            (text.starts_with(|c: char| c.is_ascii_digit())
                && text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')))
            .then_some(text)
        }
        match self {
            Self::Generic => None,
            Self::Claude | Self::Kimi | Self::Antigravity | Self::Qwen => bare(printed),
            // `GitHub Copilot CLI <version>.` (optionally followed by a second
            // line naming `copilot update`).
            Self::Copilot => {
                let first = printed.lines().next().unwrap_or("").trim();
                match first.split_ascii_whitespace().collect::<Vec<_>>()[..] {
                    ["GitHub", "Copilot", "CLI", version] => bare(version.trim_end_matches('.')),
                    _ => None,
                }
            }
            // `Muse Code <version> (<build>)`, that shape and no other.
            Self::Muse => match printed.split_ascii_whitespace().collect::<Vec<_>>()[..] {
                ["Muse", "Code", version, build]
                    if build.starts_with('(') && build.ends_with(')') =>
                {
                    bare(version)
                }
                _ => None,
            },
            // OpenCode 1 printed the bare number; OpenCode 2 prints
            // `opencode v2.4.1` (seen 2026-11-23). Those two shapes only.
            Self::OpenCode => match printed.split_ascii_whitespace().collect::<Vec<_>>()[..] {
                [version] => bare(version),
                ["opencode", version] => bare(version),
                _ => None,
            },
            // `devin <version> (<commit>)`, that shape and no other.
            Self::Devin => match printed.split_ascii_whitespace().collect::<Vec<_>>()[..] {
                ["devin", version, build] if build.starts_with('(') && build.ends_with(')') => {
                    bare(version)
                }
                _ => None,
            },
            // `grok <version> (<build>) [<channel>]`, that shape and no
            // other: an adorned print is still refused.
            Self::Grok => {
                let words: Vec<&str> = printed.split_ascii_whitespace().collect();
                match words.as_slice() {
                    ["grok", version, build, channel]
                        if build.starts_with('(')
                            && build.ends_with(')')
                            && channel.starts_with('[')
                            && channel.ends_with(']') =>
                    {
                        bare(version)
                    }
                    _ => None,
                }
            }
        }
    }

    /// Whether a release newer than the pin is admitted: the CLIs that
    /// print a version number are; a route built by hand with its own list
    /// (the Generic dialect) is not.
    pub(super) fn admits_newer_releases(self) -> bool {
        matches!(
            self,
            Self::Claude
                | Self::OpenCode
                | Self::Kimi
                | Self::Grok
                | Self::Antigravity
                | Self::Devin
                | Self::Copilot
                | Self::Qwen
                | Self::Muse
        )
    }

    /// Whether the route picks among every installed copy of its program by
    /// version. Devin's standalone CLI updates itself, while the copy inside
    /// its desktop app moves with the app, so a machine can hold one below
    /// the pin and one at it; the first that qualifies is the one run.
    pub(super) fn chooses_by_version(self) -> bool {
        self == Self::Devin
    }

    /// Whether a session that starts with **no models** means signed out.
    /// Signed out, Devin 3000.10.48 answered `session/new` with a session
    /// and an empty `model` list rather than ACP's `-32000`, and a missing
    /// sign-in would surface only at the first prompt. For any other agent
    /// an empty list is just an empty list.
    pub(super) fn no_models_means_signed_out(self) -> bool {
        self == Self::Devin
    }

    /// The qualified pin: the first accepted version, which the probe logs
    /// as the expected one.
    pub(super) fn version(self) -> &'static str {
        self.versions().first().map_or("", |(_, version)| version)
    }

    /// Every accepted version, as the exact `--version` output the CLI
    /// prints and the version it names. The first is the qualified pin;
    /// the later ones were admitted on the maintainers' instruction (AGENTUX,
    /// 2026-09-25) after the no-prompt factory handshake passed on the
    /// installed CLI. Each provider note says what that does and does not
    /// prove.
    pub(super) fn versions(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Generic => &[],
            // Shared with *Agent providers*' *Install*, which installs it.
            Self::Claude => &[(
                profiles::CLAUDE_ADAPTER_VERSION,
                profiles::CLAUDE_ADAPTER_VERSION,
            )],
            Self::OpenCode => &[("1.18.27", "1.18.27")],
            // 2.3.3 and 2.4.0: the normally installed CLI on 2026-10-27 and 2026-10-28 (UPDATEAGENTS),
            // admitted on the same factory handshake as 2.0.0.
            Self::Kimi => &[
                ("0.42.0", "0.42.0"),
                ("2.0.0", "2.0.0"),
                ("2.3.3", "2.3.3"),
                ("2.4.0", "2.4.0"),
            ],
            Self::Grok => &[
                ("grok 1.0.25 (f7e67d6988e2) [stable]", "1.0.25"),
                ("grok 1.0.34 (3736acbc8658) [stable]", "1.0.34"),
                // The normally installed CLI on 2026-10-27 (UPDATEAGENTS),
                // admitted on the same no-prompt factory handshake as 1.0.34;
                // `docs/features/terminal/providers/grok.md` has the line.
                ("grok 1.0.60 (01a8e1c591c0) [stable]", "1.0.60"),
                ("grok 1.0.70 (f50904eaee6c) [stable]", "1.0.70"),
            ],
            // `agy acp --stdio` (built into the `agy` CLI, verified on 1.5.30).
            Self::Antigravity => &[("1.5.30", "1.5.30")],
            // 3000.11.1 is the floor because Devin's changelog says it is
            // the release where the MCP servers sent in `session/new` reach
            // the agent and model, thinking effort and speed come through
            // config options (maintainers' decision, 2026-11-02). Its
            // handshake is not recorded yet — the frames replayed are
            // 3000.10.48's (`devin-3000.10.48`) — so the print's commit is a
            // stand-in; the commit is never read (`printed_version`).
            Self::Devin => &[("devin 3000.11.1 (unrecorded)", "3000.11.1")],
            // `copilot --acp` (GitHub Copilot CLI, verified on 1.0.121).
            Self::Copilot => &[("GitHub Copilot CLI 1.0.121.", "1.0.121")],
            // `qwen --acp` (Qwen Code CLI, verified on 0.27.2).
            Self::Qwen => &[("0.27.2", "0.27.2")],
            // `muse acp` (Meta Muse Code CLI, verified on 1.4.28).
            Self::Muse => &[("Muse Code 1.4.28 (1.4.28-R10562.1)", "1.4.28")],
        }
    }
}

impl AcpRoute {
    fn named(dialect: AcpDialect) -> Self {
        let registration = dialect.registration().expect("named route");
        let mut route = Self::new(
            ProviderKind::from_str(registration.kind).expect("built-in provider kind"),
            dialect
                .versions()
                .iter()
                .map(|(_, version)| ProviderVersion::from_str(version).expect("pinned version"))
                .collect(),
            registration.arguments.iter().map(OsString::from).collect(),
            ChildSessionPolicy::Uncontrolled,
        );
        route.dialect = dialect;
        route.enforce_environment();
        route
    }

    /// Exact qualified wrapper; its raw profile remains independent.
    pub fn claude_code() -> Self {
        let mut route = Self::named(AcpDialect::Claude);
        route.child_sessions = ChildSessionPolicy::Disabled;
        route.session_new_meta = Some(json!({
            "claudeCode":{"options":{"disallowedTools":["Agent","Task"]}}
        }));
        route
    }
    pub fn opencode() -> Self {
        let mut route = Self::named(AcpDialect::OpenCode);
        route.child_sessions = ChildSessionPolicy::Experimental;
        route
    }
    pub fn kimi() -> Self {
        let mut route = Self::named(AcpDialect::Kimi);
        route.child_sessions = ChildSessionPolicy::Experimental;
        route
    }
    pub fn grok() -> Self {
        let mut route = Self::named(AcpDialect::Grok);
        route.child_sessions = ChildSessionPolicy::Disabled;
        route.cached_auth_method = Some("cached_token".to_owned());
        route.authenticate_meta = Some(json!({"headless":true}));
        route
    }
    /// Google's Antigravity CLI as an ACP server (`agy acp --stdio`). No
    /// `authenticate` call: its OAuth methods open a browser when no
    /// credential is cached, so `agy`'s own sign-in (`agy login`) applies,
    /// and a missing sign-in is `session/new`'s -32000. Child sessions stay
    /// uncontrolled — nothing proves how it spawns sub-agents — which keeps
    /// the route out of delegation; a chat does not delegate.
    pub fn antigravity() -> Self {
        Self::named(AcpDialect::Antigravity)
    }

    /// Cognition's Devin CLI as `devin acp`. No `authenticate` call: its one
    /// advertised method (`devin-browser`) opens a browser, and the server
    /// already falls back to `WINDSURF_API_KEY` or the sign-in `devin auth
    /// login` stored, which Koru never reads. Child sessions stay
    /// uncontrolled — Devin has subagents and Koru has no switch for them —
    /// which keeps the route out of delegation; a chat does not delegate.
    pub fn devin() -> Self {
        Self::named(AcpDialect::Devin)
    }

    /// GitHub Copilot CLI as `copilot --acp`. No `authenticate` call:
    /// Copilot uses its own OAuth login (`copilot login`). Child sessions
    /// stay uncontrolled, so the route serves chats only.
    pub fn copilot() -> Self {
        Self::named(AcpDialect::Copilot)
    }

    /// Qwen Code CLI as `qwen --acp`. No `authenticate` call: Qwen uses
    /// `/auth` or `OPENAI_API_KEY`, and a missing sign-in returns `-32000`.
    /// Child sessions stay uncontrolled, so the route serves chats only.
    pub fn qwen() -> Self {
        Self::named(AcpDialect::Qwen)
    }

    /// Meta's Muse Code CLI as `muse acp`. No `authenticate` call: Muse
    /// uses `muse login` or `META_API_KEY`. Child sessions stay uncontrolled,
    /// so the route serves chats only.
    pub fn muse() -> Self {
        Self::named(AcpDialect::Muse)
    }

    pub(super) fn is_grok(&self) -> bool {
        self.dialect == AcpDialect::Grok
    }

    pub(super) fn is_claude(&self) -> bool {
        self.dialect == AcpDialect::Claude
    }

    /// Muse scans skills under an inherited Codex home when opening an
    /// ACP session. An account-specific skills junction can fail that entire
    /// session. Let Muse use its normal discovery outside the parent account.
    pub(super) fn session_unset(&self) -> Vec<OsString> {
        match self.dialect {
            AcpDialect::Muse => vec!["CODEX_HOME".into()],
            _ => Vec::new(),
        }
    }

    pub(super) fn enforce_environment(&mut self) {
        let mandatory: &[(&str, &str)] = match self.dialect {
            AcpDialect::Grok => &[
                ("GROK_SUBAGENTS", "0"),
                ("GROK_DISABLE_AUTOUPDATER", "1"),
                ("GROK_MANAGED_MCPS_ENABLED", "1"),
            ],
            _ => &[],
        };
        for (key, value) in mandatory {
            self.environment
                .retain(|(name, _)| !name.to_string_lossy().eq_ignore_ascii_case(key));
            self.environment.push((key.into(), value.into()));
        }
    }

    /// **The Claude Code the person installed, for Claude's adapter**
    /// (2026-11-23). The adapter carries its own copy of Claude Code, pinned
    /// with it and older than the person's: a model their settings pick can
    /// need a newer one (Fable 5.2 refused 2.1.257 while their terminal ran
    /// 2.1.331). `claude-agent-acp` runs the program `CLAUDE_CODE_EXECUTABLE`
    /// names instead, so a Bot runs the same Claude Code as their terminal
    /// and follows `claude update`. `None` for any other route, when the
    /// route's environment already names one, or when the only copy found
    /// is a `.cmd`/`.bat` shim the adapter cannot start without a shell:
    /// then the adapter's own copy runs, as before.
    pub(super) fn installed_claude(
        &self,
        resolve: impl FnOnce(&str) -> Option<PathBuf>,
    ) -> Option<(OsString, OsString)> {
        const KEY: &str = "CLAUDE_CODE_EXECUTABLE";
        if !self.is_claude()
            || self
                .environment
                .iter()
                .any(|(name, _)| name.to_string_lossy().eq_ignore_ascii_case(KEY))
        {
            return None;
        }
        let program = resolve("claude")?;
        let shim = program
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
        (!shim).then(|| (KEY.into(), program.into_os_string()))
    }

    /// Only this closed route table may append tokens after a Windows batch
    /// launcher. Author-authored arguments still never cross a second parser.
    pub(super) fn launch(
        &self,
        executable: &OsStr,
        version: bool,
    ) -> Result<(OsString, Vec<OsString>), ProviderFailure> {
        let Some(registration) = self.dialect.registration() else {
            return Ok((
                executable.to_owned(),
                if version {
                    vec!["--version".into()]
                } else {
                    self.arguments.clone()
                },
            ));
        };
        let mut launch = profiles::platform_launch_argv(PathBuf::from(executable), &[])
            .ok_or_else(invalid_launch)?;
        let program = launch.remove(0);
        if !launch.is_empty() {
            let fixed: Vec<OsString> = registration.arguments.iter().map(OsString::from).collect();
            if self.arguments != fixed {
                return Err(invalid_launch());
            }
        }
        if version {
            launch.push("--version".into());
        } else {
            launch.extend(self.arguments.clone());
        }
        Ok((program, launch))
    }

    pub(super) fn parse_version(&self, output: &str) -> Result<ProviderVersion, ProviderFailure> {
        let unreadable = |error: ProviderFailure| error.refusing(None, self.need());
        if self.dialect == AcpDialect::Generic {
            let token = output
                .split_ascii_whitespace()
                .last()
                .ok_or_else(|| self.refused(None))?;
            return ProviderVersion::from_str(token.strip_prefix('v').unwrap_or(token))
                .map_err(unreadable);
        }
        let printed = output.trim();
        if let Some((_, version)) = self
            .dialect
            .versions()
            .iter()
            .find(|(expected, _)| *expected == printed)
        {
            return ProviderVersion::from_str(version);
        }
        // Not a pinned print: read the number the CLI printed and admit it
        // when it is at or above the qualified pin (the review's note). A
        // digest-identified route has no number to read.
        let token = self
            .dialect
            .printed_version(printed)
            .ok_or_else(|| self.refused(None))?;
        let version = ProviderVersion::from_str(token).map_err(unreadable)?;
        self.admit(version)
    }

    /// **A `--version` run's answer**: the version it printed, if this route
    /// accepts it. A run that failed or printed nothing is the program not
    /// starting (`version_print`), never a refused version; a print this
    /// route cannot read is refused with no version found.
    pub(super) fn read_print(
        &self,
        success: bool,
        stdout: &[u8],
    ) -> Result<ProviderVersion, ProviderFailure> {
        let version = match crate::providers::discovery::version_print(success, stdout)? {
            Some(text) => self.parse_version(text)?,
            None => return Err(self.refused(None)),
        };
        self.admit(version)
    }

    /// `version`, if this route accepts it; refused, naming it, if not.
    pub(super) fn admit(
        &self,
        version: ProviderVersion,
    ) -> Result<ProviderVersion, ProviderFailure> {
        if self.supports(&version) {
            Ok(version)
        } else {
            Err(self.refused(Some(version)))
        }
    }

    /// The version stage's refusal, carrying what was found and
    /// [`need`](Self::need), so readiness can say both.
    pub(super) fn refused(&self, found: Option<ProviderVersion>) -> ProviderFailure {
        failure(
            ErrorCode::ProviderIncompatible,
            ProviderStage::Version,
            ProviderDiagnostic::VersionRejected,
        )
        .refusing(found, self.need())
    }

    /// **What this route accepts, as a refusal says it**: the qualified pin
    /// as a floor where newer releases are admitted
    /// ([`AcpRoute::supports`]), else the newest of its list. `None` for a
    /// route with no list at all.
    pub(super) fn need(&self) -> Option<VersionNeed> {
        if self.dialect.admits_newer_releases() {
            return self
                .supported_versions
                .first()
                .map(|pin| VersionNeed::AtLeast(pin.as_str().to_owned()));
        }
        VersionNeed::reviewed(self.supported_versions.iter().map(ProviderVersion::as_str))
    }

    /// **A started session's sign-in, read from the models it listed.** A
    /// route whose signed-out answer is a session with no models
    /// ([`AcpDialect::no_models_means_signed_out`]) is refused as
    /// `AuthenticationRequired`, which readiness reads as *Signed out*;
    /// every other route, and a session that listed a model, passes.
    pub(super) fn signed_in_by_models(
        &self,
        models: &[koru_session_protocol::ProviderModel],
    ) -> Result<(), ProviderFailure> {
        if self.dialect.no_models_means_signed_out() && models.is_empty() {
            return Err(failure(
                ErrorCode::ProviderUnavailable,
                ProviderStage::Initialize,
                ProviderDiagnostic::AuthenticationRequired,
            ));
        }
        Ok(())
    }
}

fn invalid_launch() -> ProviderFailure {
    failure(
        ErrorCode::InvalidRequest,
        ProviderStage::Spawn,
        ProviderDiagnostic::InvalidInput,
    )
}
