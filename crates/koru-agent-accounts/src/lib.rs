// SPDX-License-Identifier: MPL-2.0

//! **Several logins for one coding agent** (docs/features/agent-accounts,
//! TECHNICAL.final).
//!
//! An account is a private home folder for the agent's own CLI: Claude Code
//! keeps its login in `CLAUDE_CONFIG_DIR`, Codex in `CODEX_HOME`. Starting
//! the agent with that variable pointing at the account's folder is the
//! whole of "running on that account" (D1). The person's own login (*System
//! default*) is the agent started with neither variable changed, and is
//! never touched.
//!
//! **One default account per agent, for the device** (Agreed 2026-11-27),
//! and **a chat or a Bot keeps the account it started on** (2026-11-30:
//! "If a session starts with account A and I switch settings to use B don't
//! switch them all. Let the user switch if they want to only."). The
//! registry, `<root>/agent/sessions/accounts.json`, holds both: the default
//! that new work starts on, and each chat's and Bot's own account (its
//! *pin*). Every launcher reads it at launch ([`Accounts::launch_env_for`]).
//!
//! What this crate does not do: it never reads or copies a token except to
//! ask Claude for usage ([`usage`], D8), never refreshes one, and never
//! moves a login between homes.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[cfg(windows)]
pub mod cloud_routes;
mod home;
pub mod live_usage;
#[cfg(feature = "usage")]
pub mod usage;

pub use home::{builtin_default_home, default_home};

/// Owner preference for account MCP calls in one placed provider's main chat.
/// The Windows preview trusts the user's private Koru root. Keep the grant
/// outside the guest workspace, agent homes, settings sync and model input.
#[cfg(windows)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudChatPermission(PathBuf);

#[cfg(windows)]
impl CloudChatPermission {
    pub fn new(
        root: &Path,
        owner: uuid::Uuid,
        bot: uuid::Uuid,
        main: uuid::Uuid,
        provider: &str,
    ) -> Option<Self> {
        if !matches!(provider, "grok" | "claude" | "codex") {
            return None;
        }
        if !root.is_absolute() || owner.is_nil() || bot.is_nil() || main.is_nil() {
            return None;
        }
        Some(Self(
            root.join("agent")
                .join("cloud-permissions")
                .join(format!("{provider}-{owner}-{bot}-{main}.full")),
        ))
    }

    /// Older previews recorded only Full access. Keep honoring valid markers
    /// and store an explicit Ask first override so the new default is reversible.
    pub fn full(&self) -> io::Result<bool> {
        for (path, full) in [
            (self.0.with_extension("ask"), false),
            (self.0.clone(), true),
        ] {
            match fs::symlink_metadata(path) {
                Ok(meta) if meta.is_file() && meta.len() == 0 => return Ok(full),
                Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }

    pub fn set_full(&self, full: bool) -> io::Result<()> {
        let ask = self.0.with_extension("ask");
        let (keep, remove) = if full {
            (&self.0, &ask)
        } else {
            (&ask, &self.0)
        };
        fs::create_dir_all(self.0.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        match fs::File::create_new(keep) {
            Ok(file) => drop(file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let marker = fs::symlink_metadata(keep)?;
        if !marker.is_file() || marker.len() != 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if let Err(e) = fs::remove_file(remove)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(e);
        }
        if self.full()? != full {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

/// The agents accounts are offered for (Agreed 2026-11-27: Claude and Codex
/// first). Each is the managed provider kind and built-in profile key.
pub const CLAUDE: &str = "claude";
pub const CODEX: &str = "codex";
pub const KINDS: [&str; 2] = [CLAUDE, CODEX];

/// The registry's file name, beside the session host's other files.
pub const REGISTRY_FILE: &str = "accounts.json";
/// Its format. A file of a newer format is read as empty and never written.
pub const FORMAT: u32 = 1;

/// Whether `kind` is an agent accounts are offered for.
pub fn supported(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// Whether `home`'s locally stored credentials for `kind` are definitively
/// cleared or expired with no valid refresh token — meaning the agent cannot
/// start without signing in again.
///
/// Conservative by design: if `.credentials.json` is absent (for example,
/// Claude CLI storing tokens in macOS Keychain rather than on disk), returns
/// `false` so valid accounts are never falsely locked out.
pub fn credentials_need_sign_in(kind: &str, home: &Path) -> bool {
    match kind {
        CLAUDE => claude_credentials_need_sign_in(home),
        _ => false,
    }
}

fn claude_credentials_need_sign_in(home: &Path) -> bool {
    let Ok(bytes) = fs::read(home.join(".credentials.json")) else {
        return false;
    };
    let Ok(credentials) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let Some(oauth) = credentials.get("claudeAiOauth") else {
        return false;
    };
    let now = now_ms();
    let access_ok = oauth
        .get("accessToken")
        .and_then(|v| v.as_str())
        .is_some_and(|token| !token.trim().is_empty())
        && oauth
            .get("expiresAt")
            .and_then(|v| v.as_i64())
            .is_none_or(|expires| expires > now);
    if access_ok {
        return false;
    }
    let refresh_ok = oauth
        .get("refreshToken")
        .and_then(|v| v.as_str())
        .is_some_and(|token| !token.trim().is_empty())
        && oauth
            .get("refreshTokenExpiresAt")
            .and_then(|v| v.as_i64())
            .is_none_or(|expires| expires > now);
    !refresh_ok
}

/// Where an account stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Created; its sign-in has not finished. Not launchable.
    SigningIn,
    /// Signed in, and launchable.
    Ready,
    /// Its login is gone or expired: *Sign in again*. Not launchable.
    NeedsSignIn,
    /// Being removed. Not launchable.
    Removing,
}

/// Who an account is signed in as, as the agent last reported it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// The plan as the agent names it: `max`, `pro`, `plus`, …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
}

impl Identity {
    /// What a person reads for it: the email, else the plan, else nothing.
    pub fn label(&self) -> Option<String> {
        self.email.clone().or_else(|| self.plan.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub kind: String,
    pub state: State,
    #[serde(default)]
    pub identity: Identity,
    pub created_at_ms: i64,
    /// The name the person gave it ("Work"). Absent: its email stands in
    /// (2026-11-30: "Let me name them").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its colour, by a workspace colour's name ([`COLOR_NAMES`]): picked at
    /// random when it is added, the person's to change (2026-11-30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// **The colours an account can wear**: the workspace colours' names, the
/// same swatches the profile and workspace pickers offer
/// (`koru_draw::theme::workspace_color_names`), held here as names so this
/// crate draws nothing.
pub const COLOR_NAMES: [&str; 10] = [
    "blue", "purple", "teal", "green", "olive", "orange", "red", "magenta", "slate", "stone",
];

impl Account {
    pub fn launchable(&self) -> bool {
        self.state == State::Ready
    }

    /// What a person reads for it: its name, else its email or plan, else
    /// nothing yet (a sign-in that has not finished).
    pub fn display_name(&self) -> Option<String> {
        self.name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .or_else(|| self.identity.label())
    }
}

/// **What keeps its own account**: a chat (by its id) or a Bot (by its id).
/// Work with no holder — a terminal tab, a delegated session — starts on
/// the agent's default every time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder<'a> {
    Chat(&'a str),
    Bot(&'a str),
}

impl Holder<'_> {
    /// Its key in [`Registry::pins`]: `<agent>:chat:<id>`.
    pub fn key(&self, kind: &str) -> String {
        match self {
            Self::Chat(id) => format!("{kind}:chat:{id}"),
            Self::Bot(id) => format!("{kind}:bot:{id}"),
        }
    }
}

/// `<root>/agent/sessions/accounts.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    pub format: u32,
    /// Grows with every change of an active account.
    pub generation: u64,
    /// The default account of each agent, by its id: what new work starts
    /// on. Absent: the person's own login (System default).
    #[serde(default)]
    pub active: BTreeMap<String, String>,
    #[serde(default)]
    pub accounts: Vec<Account>,
    /// **Each chat's and Bot's own account**, by [`Holder::key`]: the
    /// account id, or `null` for the person's own login. Written when the
    /// holder first starts, and when the person switches it; a default
    /// changed later does not move it. A pin whose account is removed is
    /// dropped with it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<String, Option<String>>,
    /// **Agents whose own login the person removed from Koru** (2026-11-30:
    /// "I start with default CLI but then add two accounts, I now want to
    /// remove that default CLI"): it is not offered and nothing runs on it.
    /// The CLI itself stays signed in; only Koru stops using it.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub hidden: std::collections::BTreeSet<String>,
    /// Custom display names for each agent's default CLI login, keyed by agent kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub default_names: BTreeMap<String, String>,
    /// Custom badge colors for each agent's default CLI login, keyed by agent kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub default_colors: BTreeMap<String, String>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            format: FORMAT,
            generation: 0,
            active: BTreeMap::new(),
            accounts: Vec::new(),
            pins: BTreeMap::new(),
            hidden: std::collections::BTreeSet::new(),
            default_names: BTreeMap::new(),
            default_colors: BTreeMap::new(),
        }
    }
}

/// Sentinel id prefix used by Settings when renaming or recoloring an agent's
/// default CLI login (`default:<kind>`).
pub const DEFAULT_ACCOUNT_ID_PREFIX: &str = "default:";

pub fn default_account_kind(id: &str) -> Option<&str> {
    id.strip_prefix(DEFAULT_ACCOUNT_ID_PREFIX)
        .filter(|kind| !kind.is_empty())
}

impl Registry {
    pub fn default_name(&self, kind: &str) -> Option<&str> {
        self.default_names.get(kind).map(String::as_str)
    }

    pub fn default_color(&self, kind: &str) -> Option<&str> {
        self.default_colors.get(kind).map(String::as_str)
    }

    pub fn account(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|account| account.id == id)
    }
    fn account_mut(&mut self, id: &str) -> Option<&mut Account> {
        self.accounts.iter_mut().find(|account| account.id == id)
    }
    /// The accounts of one agent, oldest first.
    pub fn of_kind<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a Account> + 'a {
        self.accounts
            .iter()
            .filter(move |account| account.kind == kind)
    }
    /// Whether `kind`'s own login is removed from Koru.
    pub fn own_hidden(&self, kind: &str) -> bool {
        self.hidden.contains(kind)
    }

    /// The active account of `kind`, `None` for System default.
    pub fn active(&self, kind: &str) -> Option<&Account> {
        self.account(self.active.get(kind)?)
    }
    /// **The account `holder` runs `kind` on**: its pin, else the default.
    /// `None` is the person's own login.
    pub fn chosen(&self, kind: &str, holder: Option<Holder<'_>>) -> Option<&str> {
        match holder.and_then(|holder| self.pins.get(&holder.key(kind))) {
            Some(pin) => pin.as_deref(),
            None => self.active.get(kind).map(String::as_str),
        }
    }

    /// Whether `holder` has its own account for `kind` yet.
    pub fn pinned(&self, kind: &str, holder: Holder<'_>) -> bool {
        self.pins.contains_key(&holder.key(kind))
    }

    /// The account a launch of `kind` uses now: the default's when it is
    /// ready, `None` (System default) when there is none. An account that
    /// is not ready refuses the launch rather than fall back (D12).
    pub fn launch_account(&self, kind: &str) -> Result<Option<&Account>, LaunchRefusal> {
        self.launch_account_for(kind, None)
    }

    /// [`Registry::launch_account`] for `holder`: on its own account.
    pub fn launch_account_for(
        &self,
        kind: &str,
        holder: Option<Holder<'_>>,
    ) -> Result<Option<&Account>, LaunchRefusal> {
        match self.chosen(kind, holder) {
            None => Ok(None),
            Some(id) => match self.account(id) {
                Some(account) if account.launchable() => Ok(Some(account)),
                Some(account) if account.state == State::NeedsSignIn => {
                    Err(LaunchRefusal::NeedsSignIn)
                }
                _ => Err(LaunchRefusal::Unavailable),
            },
        }
    }
}

/// Why a launch on the active account was refused. Never a fallback to
/// another login: the account shown is the account used, or the work stops
/// (D10, D12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchRefusal {
    NeedsSignIn,
    Unavailable,
}

impl std::fmt::Display for LaunchRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NeedsSignIn => "The selected account needs to sign in again.",
            Self::Unavailable => "The selected account is not available.",
        })
    }
}

/// What a launch on an account changes in the agent's environment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountEnv {
    /// The account it is, for the launcher to remember.
    pub account: String,
    pub set: Vec<(OsString, OsString)>,
    pub unset: Vec<OsString>,
}

/// How a raw CLI launch pinned to a specific home directory adjusts its
/// environment (rather than following the agent's active default account).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HomeLaunchEnv {
    /// Launch on a Koru-managed account (sets its home variable and removes
    /// outranking credential variables).
    Managed(AccountEnv),
    /// Launch on the CLI's built-in default home (`~/.claude`, `~/.codex`):
    /// explicitly removes the home variable so the CLI uses its own default
    /// state and credential store without inheriting any override (D1).
    SystemDefault { unset_home: OsString },
    /// Launch on an explicit non-default, non-managed directory (such as a
    /// custom `$CLAUDE_CONFIG_DIR` / `$CODEX_HOME` override).
    CustomHome { var: OsString, path: PathBuf },
}

/// Resolve a pinned home directory when no [`Accounts`] registry is configured.
pub fn unmanaged_home_launch_env(kind: &str, home: &Path) -> Option<HomeLaunchEnv> {
    resolve_unmanaged_home(kind, home, home::builtin_default_home(kind).as_deref())
}

fn resolve_unmanaged_home(
    kind: &str,
    home: &Path,
    builtin_default: Option<&Path>,
) -> Option<HomeLaunchEnv> {
    let var = home_variable(kind)?;
    if builtin_default.is_some_and(|default| home::same_path(home, default)) {
        Some(HomeLaunchEnv::SystemDefault {
            unset_home: OsString::from(var),
        })
    } else {
        Some(HomeLaunchEnv::CustomHome {
            var: OsString::from(var),
            path: home.to_path_buf(),
        })
    }
}

/// The variable that names an agent's home.
pub fn home_variable(kind: &str) -> Option<&'static str> {
    match kind {
        CLAUDE => Some("CLAUDE_CONFIG_DIR"),
        CODEX => Some("CODEX_HOME"),
        _ => None,
    }
}

/// **Credentials that would outrank the account's login** (D10), removed
/// from a launch on a managed account so the account shown is the account
/// used. A System default launch keeps them: that is the person's own setup.
pub fn outranking_variables(kind: &str) -> &'static [&'static str] {
    match kind {
        CLAUDE => &[
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
        ],
        CODEX => &["OPENAI_API_KEY", "CODEX_API_KEY"],
        _ => &[],
    }
}

/// The environment of a launch of `kind` on the home at `home`.
pub fn env_for(kind: &str, account: &str, home: &Path) -> AccountEnv {
    AccountEnv {
        account: account.to_owned(),
        set: home_variable(kind)
            .map(|name| vec![(OsString::from(name), home.as_os_str().to_owned())])
            .unwrap_or_default(),
        unset: outranking_variables(kind)
            .iter()
            .map(OsString::from)
            .collect(),
    }
}

/// The command that signs an agent in, run with the account's environment
/// (D9). Claude's names the subscription login, so it never stops to ask
/// which kind.
pub fn sign_in_argv(kind: &str) -> Option<Vec<OsString>> {
    match kind {
        CLAUDE => Some(vec![
            "claude".into(),
            "auth".into(),
            "login".into(),
            "--claudeai".into(),
        ]),
        CODEX => Some(vec!["codex".into(), "login".into()]),
        _ => None,
    }
}

/// The device's accounts: the registry and the account folders, under the
/// session host's directory, `<root>/agent/sessions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accounts {
    sessions: PathBuf,
    /// Where the person's own homes are, by agent, when not the CLIs'
    /// defaults: a test's folder, so no test reads or links a real one.
    person_homes: Option<PathBuf>,
}

impl Accounts {
    /// From the session host's own directory, `<root>/agent/sessions`.
    pub fn in_sessions_dir(sessions: impl Into<PathBuf>) -> Self {
        Self {
            sessions: sessions.into(),
            person_homes: None,
        }
    }

    /// The person's own homes under `dir/<kind>` instead of the CLIs'
    /// defaults. For tests.
    pub fn with_person_homes(mut self, dir: impl Into<PathBuf>) -> Self {
        self.person_homes = Some(dir.into());
        self
    }

    /// The person's own home for `kind` ([`default_home`]).
    pub fn person_home(&self, kind: &str) -> Option<PathBuf> {
        match &self.person_homes {
            Some(dir) => Some(dir.join(kind)),
            None => default_home(kind),
        }
    }

    /// The CLI's built-in default home for `kind` (or the test fixture's
    /// person home when overridden via [`Self::with_person_homes`]).
    fn builtin_home(&self, kind: &str) -> Option<PathBuf> {
        match &self.person_homes {
            Some(dir) => Some(dir.join(kind)),
            None => home::builtin_default_home(kind),
        }
    }

    /// From a channel root (`<root>`).
    pub fn in_root(root: &Path) -> Self {
        Self::in_sessions_dir(root.join("agent").join("sessions"))
    }

    pub fn registry_path(&self) -> PathBuf {
        self.sessions.join(REGISTRY_FILE)
    }

    /// The sessions directory holding `accounts.json` and `account-usage-cache.json`.
    pub fn sessions_dir(&self) -> &Path {
        &self.sessions
    }

    /// Path to the shared non-secret usage & rate-limit cooldown cache.
    pub fn usage_cache_path(&self) -> PathBuf {
        live_usage::cache_path(&self.sessions)
    }

    fn lock_path(&self) -> PathBuf {
        self.sessions.join("accounts.lock")
    }

    /// The folder every account folder lives under.
    pub fn accounts_dir(&self) -> PathBuf {
        self.sessions.join("accounts")
    }

    fn account_dir(&self, kind: &str, id: &str) -> PathBuf {
        self.accounts_dir().join(kind).join(id)
    }

    /// The agent's home for an account.
    pub fn home(&self, kind: &str, id: &str) -> PathBuf {
        self.account_dir(kind, id).join("home")
    }

    /// The registry as it is on disk. A missing or unreadable file, or one
    /// of a newer format, reads as no accounts: every launch is then on
    /// System default, which is what the device did before accounts.
    pub fn read(&self) -> Registry {
        match fs::read(self.registry_path()) {
            Ok(bytes) => match serde_json::from_slice::<Registry>(&bytes) {
                Ok(registry) if registry.format <= FORMAT => registry,
                Ok(_) => Registry::default(),
                Err(error) => {
                    tracing::warn!(target: "koru::accounts", %error, "account registry unreadable");
                    Registry::default()
                }
            },
            Err(_) => Registry::default(),
        }
    }

    /// Change the registry under its lock, written whole by rename.
    /// Returns what was written. A newer format is never overwritten.
    pub fn update<T>(&self, change: impl FnOnce(&mut Registry) -> T) -> io::Result<(Registry, T)> {
        fs::create_dir_all(&self.sessions)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.lock_path())?;
        fs2::FileExt::lock_exclusive(&lock)?;
        let mut registry = match fs::read(self.registry_path()) {
            Ok(bytes) => serde_json::from_slice::<Registry>(&bytes).unwrap_or_default(),
            Err(_) => Registry::default(),
        };
        if registry.format > FORMAT {
            let _ = fs2::FileExt::unlock(&lock);
            return Err(io::Error::other("the account registry is of a newer Koru"));
        }
        let active_before = registry.active.clone();
        let answer = change(&mut registry);
        if registry.active != active_before {
            registry.generation += 1;
        }
        let bytes = serde_json::to_vec_pretty(&registry).map_err(io::Error::other)?;
        let temp = self.sessions.join(format!("{REGISTRY_FILE}.tmp"));
        fs::write(&temp, &bytes)?;
        fs::rename(&temp, self.registry_path())?;
        let _ = fs2::FileExt::unlock(&lock);
        Ok((registry, answer))
    }

    /// **What a launch of `kind` with no holder runs on now**: the
    /// default ([`Accounts::launch_env_for`]).
    pub fn launch_env(&self, kind: &str) -> Result<Option<AccountEnv>, LaunchRefusal> {
        self.launch_env_for(kind, None)
    }

    /// **What a launch of `kind` for `holder` runs on now**: `Ok(None)` for
    /// the person's own login, the account's environment for a ready
    /// account, a refusal for one that cannot run. The holder's pin when it
    /// has one, else the default. The account's copies of the person's
    /// settings are brought up to date first (D2).
    pub fn launch_env_for(
        &self,
        kind: &str,
        holder: Option<Holder<'_>>,
    ) -> Result<Option<AccountEnv>, LaunchRefusal> {
        if !supported(kind) {
            return Ok(None);
        }
        let registry = self.read();
        let Some(account) = registry.launch_account_for(kind, holder)? else {
            return Ok(None);
        };
        self.prepare_managed_launch(kind, account).map(Some)
    }

    /// **What a raw CLI launch pinned to `home` runs on** (for resuming an
    /// external CLI session stored in a specific account or config directory):
    ///
    /// - If `home` matches a registered managed account of `kind`, validates
    ///   it, refreshes its copied settings (D2), and returns
    ///   [`HomeLaunchEnv::Managed`] (refusing with [`LaunchRefusal`] rather
    ///   than falling back if that account is unavailable or needs sign-in).
    /// - If `home` lies under Koru's managed accounts directory without a
    ///   matching account entry (for example, a removed account), refuses with
    ///   [`LaunchRefusal::Unavailable`].
    /// - If `home` matches the CLI's built-in default home (`~/.claude` /
    ///   `~/.codex`), returns [`HomeLaunchEnv::SystemDefault`] so the home
    ///   variable is unset rather than explicitly set to the default path (D1).
    /// - Otherwise returns [`HomeLaunchEnv::CustomHome`] for an explicit
    ///   non-default directory (such as a custom `CLAUDE_CONFIG_DIR`).
    /// - Returns `Ok(None)` for agents without managed account homes.
    pub fn launch_env_for_home(
        &self,
        kind: &str,
        home: &Path,
    ) -> Result<Option<HomeLaunchEnv>, LaunchRefusal> {
        if !supported(kind) {
            return Ok(None);
        }
        let registry = self.read();
        if let Some(account) = registry
            .of_kind(kind)
            .find(|account| home::same_path(&self.home(kind, &account.id), home))
        {
            return self
                .prepare_managed_launch(kind, account)
                .map(|env| Some(HomeLaunchEnv::Managed(env)));
        }
        if home::is_inside_dir(home, &self.accounts_dir()) {
            return Err(LaunchRefusal::Unavailable);
        }
        Ok(resolve_unmanaged_home(
            kind,
            home,
            self.builtin_home(kind).as_deref(),
        ))
    }

    fn prepare_managed_launch(
        &self,
        kind: &str,
        account: &Account,
    ) -> Result<AccountEnv, LaunchRefusal> {
        if !account.launchable() {
            return Err(match account.state {
                State::NeedsSignIn => LaunchRefusal::NeedsSignIn,
                _ => LaunchRefusal::Unavailable,
            });
        }
        let home = self.home(kind, &account.id);
        if !home.is_dir() {
            return Err(LaunchRefusal::Unavailable);
        }
        if credentials_need_sign_in(kind, &home) {
            let _ = self.mark_needs_sign_in(&account.id);
            return Err(LaunchRefusal::NeedsSignIn);
        }
        if let Err(error) = home::refresh_copies(kind, &home, self.person_home(kind).as_deref()) {
            tracing::warn!(target: "koru::accounts", %error, kind, "account copies not refreshed");
        }
        Ok(env_for(kind, &account.id, &home))
    }

    /// **Which environments a readiness or model-catalog probe of `kind`
    /// should try**, in order.
    ///
    /// Unlike [`Accounts::launch_env_for`] (which never falls back for a real
    /// session), a readiness/model probe answers whether the agent can run at
    /// all and what models it offers:
    /// - When the active default is a ready managed account, probe it first
    ///   (falling back to another ready managed account only if the active one
    ///   reports signed out).
    /// - When the active default is System default and it is hidden or its
    ///   home is missing/expired, probe a ready managed account directly.
    /// - When the active default is System default and present, try it first
    ///   and fall back to a ready managed account if System default reports
    ///   signed out (for example, a person who only signed into a managed
    ///   account).
    /// - When no managed account is ready, probe System default (`None`).
    pub fn probe_candidates(&self, kind: &str) -> Vec<Option<AccountEnv>> {
        if !supported(kind) {
            return vec![None];
        }
        let registry = self.read();
        let own_usable = !registry.own_hidden(kind)
            && self
                .person_home(kind)
                .as_deref()
                .is_some_and(|home| home.is_dir() && !credentials_need_sign_in(kind, home));
        match self.launch_env(kind) {
            Ok(Some(env)) => {
                let mut candidates = vec![Some(env)];
                let active_id = candidates[0]
                    .as_ref()
                    .map(|account| account.account.as_str());
                if let Some(alt) = self.ready_managed_env(kind, &registry, active_id) {
                    candidates.push(Some(alt));
                }
                candidates
            }
            Ok(None) => {
                let managed = self.ready_managed_env(kind, &registry, None);
                if own_usable {
                    let mut candidates = vec![None];
                    if let Some(env) = managed {
                        candidates.push(Some(env));
                    }
                    candidates
                } else {
                    match managed {
                        Some(env) => vec![Some(env)],
                        None => vec![None],
                    }
                }
            }
            Err(_) => {
                let mut candidates = Vec::new();
                if let Some(env) = self.ready_managed_env(kind, &registry, None) {
                    candidates.push(Some(env));
                }
                if own_usable {
                    candidates.push(None);
                }
                if candidates.is_empty() {
                    candidates.push(None);
                }
                candidates
            }
        }
    }

    fn ready_managed_env(
        &self,
        kind: &str,
        registry: &Registry,
        exclude_id: Option<&str>,
    ) -> Option<AccountEnv> {
        registry.of_kind(kind).find_map(|account| {
            if !account.launchable() || exclude_id == Some(account.id.as_str()) {
                return None;
            }
            let home = self.home(kind, &account.id);
            if !home.is_dir() || credentials_need_sign_in(kind, &home) {
                return None;
            }
            Some(env_for(kind, &account.id, &home))
        })
    }

    /// **Add an account**: its folder with `owner.json` first, its home
    /// set up from the person's own (D2), and a registry row `signing_in`.
    /// The sign-in itself runs in a terminal tab with
    /// [`env_for`] and [`sign_in_argv`]; [`Accounts::finish_sign_in`] then
    /// reads who it is.
    pub fn add(&self, kind: &str) -> io::Result<Account> {
        if !supported(kind) {
            return Err(io::Error::other("accounts are not offered for this agent"));
        }
        let id = uuid::Uuid::new_v4().simple().to_string()[..12].to_owned();
        let dir = self.account_dir(kind, &id);
        fs::create_dir_all(&dir)?;
        fs::write(
            dir.join("owner.json"),
            serde_json::to_vec(&serde_json::json!({ "id": id, "kind": kind }))
                .map_err(io::Error::other)?,
        )?;
        let home = self.home(kind, &id);
        fs::create_dir_all(&home)?;
        home::provision(kind, &home, self.person_home(kind).as_deref())?;
        let account = Account {
            id: id.clone(),
            kind: kind.to_owned(),
            state: State::SigningIn,
            identity: Identity::default(),
            created_at_ms: now_ms(),
            name: None,
            // A colour the agent's other accounts do not wear yet, when
            // there is one, else any.
            color: Some(self.fresh_color(kind, &id)),
        };
        let row = account.clone();
        self.update(move |registry| registry.accounts.push(row))?;
        Ok(account)
    }

    /// **Sign an account in again**: it is not launchable until the sign-in
    /// has finished and been checked (R2-Q1).
    pub fn begin_sign_in(&self, id: &str) -> io::Result<Option<Account>> {
        let (_, account) = self.update(|registry| {
            let account = registry.account_mut(id)?;
            account.state = State::SigningIn;
            Some(account.clone())
        })?;
        Ok(account)
    }

    /// **Record that a previously ready account needs sign-in again** (for
    /// example, its OAuth tokens were cleared or rejected by the provider).
    /// Returns whether the state changed.
    pub fn mark_needs_sign_in(&self, id: &str) -> io::Result<bool> {
        let (_, changed) = self.update(|registry| {
            let Some(account) = registry.account_mut(id) else {
                return false;
            };
            if account.state != State::Ready {
                return false;
            }
            account.state = State::NeedsSignIn;
            registry.generation += 1;
            true
        })?;
        Ok(changed)
    }

    /// **After a sign-in ends, however it ended**: ask the agent who the
    /// home is signed in as, and record what it says (R2-Q1). Signed in:
    /// `ready`, with its identity. Not: `needs_sign_in`. Blocks for the
    /// probe — call it off any thread that answers a person.
    pub fn finish_sign_in(&self, id: &str) -> io::Result<Option<Account>> {
        let Some(account) = self.read().account(id).cloned() else {
            return Ok(None);
        };
        let home = self.home(&account.kind, id);
        let probed = probe_identity(&account.kind, &home);
        let (_, account) = self.update(|registry| {
            let account = registry.account_mut(id)?;
            match probed {
                Ok(Some(identity)) => {
                    account.state = State::Ready;
                    account.identity = identity;
                }
                Ok(None) | Err(_) => account.state = State::NeedsSignIn,
            }
            Some(account.clone())
        })?;
        Ok(account)
    }

    /// **Make `id` the default account of `kind`**, or the person's own
    /// login with `None`: what new work starts on. A chat or Bot that
    /// already has its own account keeps it. Only a ready account can be
    /// made the default.
    pub fn set_active(&self, kind: &str, id: Option<&str>) -> io::Result<bool> {
        let (_, changed) = self.update(|registry| match id {
            None if registry.hidden.contains(kind) => false,
            None => registry.active.remove(kind).is_some(),
            Some(id) => {
                let ready = registry
                    .account(id)
                    .is_some_and(|account| account.kind == kind && account.launchable());
                if !ready || registry.active.get(kind).map(String::as_str) == Some(id) {
                    return false;
                }
                registry.active.insert(kind.to_owned(), id.to_owned());
                true
            }
        })?;
        Ok(changed)
    }

    /// **The account `holder` keeps for `kind`**, written as the default
    /// when it has none yet: called as the holder starts its first session,
    /// so a default changed later does not move it. Returns its account
    /// (`None`: the person's own login).
    pub fn hold(&self, kind: &str, holder: Holder<'_>) -> io::Result<Option<String>> {
        let registry = self.read();
        if !supported(kind) {
            return Ok(None);
        }
        if registry.pinned(kind, holder) {
            return Ok(registry.chosen(kind, Some(holder)).map(str::to_owned));
        }
        let (_, chosen) = self.update(|registry| {
            let key = holder.key(kind);
            if !registry.pins.contains_key(&key) {
                let default = registry.active.get(kind).cloned();
                registry.pins.insert(key, default);
            }
            registry.chosen(kind, Some(holder)).map(str::to_owned)
        })?;
        Ok(chosen)
    }

    /// **Switch `holder` to `id`** for `kind` (`None`: the person's own
    /// login), leaving the default and every other chat and Bot as they
    /// are. Only a ready account can be chosen. Returns whether it changed.
    pub fn pin(&self, kind: &str, holder: Holder<'_>, id: Option<&str>) -> io::Result<bool> {
        let (_, changed) = self.update(|registry| {
            if id.is_none() && registry.hidden.contains(kind) {
                return false;
            }
            if let Some(id) = id
                && !registry
                    .account(id)
                    .is_some_and(|account| account.kind == kind && account.launchable())
            {
                return false;
            }
            let key = holder.key(kind);
            let next = id.map(str::to_owned);
            if registry.pins.get(&key) == Some(&next) {
                return false;
            }
            registry.pins.insert(key, next);
            registry.generation += 1;
            true
        })?;
        Ok(changed)
    }

    /// A colour for a new account of `kind`: one its others do not wear,
    /// picked by the new id, so two accounts rarely share one.
    fn fresh_color(&self, kind: &str, id: &str) -> String {
        let registry = self.read();
        let worn: Vec<&str> = registry
            .of_kind(kind)
            .filter_map(|account| account.color.as_deref())
            .collect();
        let free: Vec<&str> = COLOR_NAMES
            .iter()
            .copied()
            .filter(|name| !worn.contains(name))
            .collect();
        let pool: &[&str] = if free.is_empty() { &COLOR_NAMES } else { &free };
        let seed = id.bytes().fold(0usize, |seed, byte| {
            seed.wrapping_mul(31).wrapping_add(usize::from(byte))
        });
        pool[seed % pool.len()].to_owned()
    }

    /// **An account's colour**, by a name in [`COLOR_NAMES`].
    pub fn set_color(&self, id: &str, color: &str) -> io::Result<bool> {
        if !COLOR_NAMES.contains(&color) {
            return Ok(false);
        }
        let (_, changed) = self.update(|registry| {
            if let Some(kind) = default_account_kind(id) {
                if registry.default_colors.get(kind).map(String::as_str) == Some(color) {
                    return false;
                }
                registry
                    .default_colors
                    .insert(kind.to_owned(), color.to_owned());
                return true;
            }
            let Some(account) = registry.account_mut(id) else {
                return false;
            };
            if account.color.as_deref() == Some(color) {
                return false;
            }
            account.color = Some(color.to_owned());
            true
        })?;
        Ok(changed)
    }

    /// **Remove the agent's own login from Koru**: only while another
    /// account is the default, so new work has somewhere to run. Every chat
    /// and Bot that kept the own login moves to the default. The CLI stays
    /// signed in. Returns whether it changed.
    pub fn hide_own(&self, kind: &str) -> io::Result<bool> {
        let (_, changed) = self.update(|registry| {
            let Some(active) = registry.active.get(kind).cloned() else {
                return false;
            };
            if registry.hidden.contains(kind)
                || !registry
                    .account(&active)
                    .is_some_and(|account| account.launchable())
            {
                return false;
            }
            registry.hidden.insert(kind.to_owned());
            let prefix = format!("{kind}:");
            for (key, pin) in registry.pins.iter_mut() {
                if key.starts_with(&prefix) && pin.is_none() {
                    *pin = Some(active.clone());
                }
            }
            registry.generation += 1;
            true
        })?;
        Ok(changed)
    }

    /// **Offer the agent's own login again.**
    pub fn show_own(&self, kind: &str) -> io::Result<bool> {
        let (_, changed) = self.update(|registry| {
            let changed = registry.hidden.remove(kind);
            if changed {
                registry.generation += 1;
            }
            changed
        })?;
        Ok(changed)
    }

    /// **Name an account** ("Work"). An empty name goes back to its email (or
    /// *Default* for the CLI's own login).
    pub fn rename(&self, id: &str, name: &str) -> io::Result<bool> {
        let name = name.trim();
        let (_, changed) = self.update(|registry| {
            let next = (!name.is_empty()).then(|| name.to_owned());
            if let Some(kind) = default_account_kind(id) {
                if registry.default_names.get(kind).cloned() == next {
                    return false;
                }
                match next {
                    Some(value) => {
                        registry.default_names.insert(kind.to_owned(), value);
                    }
                    None => {
                        registry.default_names.remove(kind);
                    }
                }
                return true;
            }
            let Some(account) = registry.account_mut(id) else {
                return false;
            };
            if account.name == next {
                return false;
            }
            account.name = next;
            true
        })?;
        Ok(changed)
    }

    /// **Sign an account in, in the browser** (2026-11-30: "Can we open the
    /// browser instead?"): the agent's own sign-in command, run hidden on
    /// the account's home. The CLI opens the person's browser itself; the
    /// address it prints is kept in case it did not. Mark the account
    /// [`Accounts::begin_sign_in`] first, and [`Accounts::finish_sign_in`]
    /// once [`SignIn::finished`] says so.
    pub fn start_sign_in(&self, id: &str) -> io::Result<SignIn> {
        let account = self
            .read()
            .account(id)
            .cloned()
            .ok_or_else(|| io::Error::other("no such account"))?;
        let argv = sign_in_argv(&account.kind)
            .ok_or_else(|| io::Error::other("accounts are not offered for this agent"))?;
        let home = self.home(&account.kind, id);
        let program = argv[0].to_string_lossy().into_owned();
        let program = koru_session_profiles::resolve_executable(&program)
            .map(PathBuf::into_os_string)
            .unwrap_or_else(|| argv[0].clone());
        let mut command = Command::new(program);
        koru_session_profiles::with_effective_path(&mut command);
        let env = env_for(&account.kind, id, &home);
        for name in &env.unset {
            command.env_remove(name);
        }
        command
            .envs(env.set.iter().map(|(name, value)| (name, value)))
            .args(&argv[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut command);
        SignIn::spawn(command)
    }

    /// **Remove an account**: its row first marked `removing` so nothing
    /// launches on it, then its folder deleted — only a folder that is
    /// provably this account's (`owner.json` names it, under the accounts
    /// folder) — then its row dropped. The active account falls back to
    /// System default. Signing out is the folder's deletion: its login lives
    /// nowhere else.
    pub fn remove(&self, id: &str) -> io::Result<()> {
        let (_, kind) = self.update(|registry| {
            let kind = registry.account(id).map(|account| account.kind.clone());
            if let Some(kind) = &kind {
                if registry.active.get(kind).map(String::as_str) == Some(id) {
                    registry.active.remove(kind);
                    // With the own login removed, the next ready account
                    // takes its place; with none, the own login is back.
                    if registry.hidden.contains(kind) {
                        let next = registry
                            .of_kind(kind)
                            .find(|account| account.id != id && account.launchable())
                            .map(|account| account.id.clone());
                        match next {
                            Some(next) => {
                                registry.active.insert(kind.clone(), next);
                            }
                            None => {
                                registry.hidden.remove(kind);
                            }
                        }
                    }
                }
                // A chat or Bot on it goes back to the default.
                registry.pins.retain(|_, pin| pin.as_deref() != Some(id));
                if let Some(account) = registry.account_mut(id) {
                    account.state = State::Removing;
                }
            }
            kind
        })?;
        let Some(kind) = kind else {
            return Ok(());
        };
        let dir = self.account_dir(&kind, id);
        if self.owns(&dir, id) {
            remove_dir_retrying(&dir)?;
        } else if dir.exists() {
            tracing::warn!(target: "koru::accounts", "an account folder that is not provably Koru's was left alone");
        }
        self.update(|registry| registry.accounts.retain(|account| account.id != id))?;
        Ok(())
    }

    /// Whether `dir` is this account's own folder: under the accounts
    /// folder, with no link among its parts, and its `owner.json` naming it.
    fn owns(&self, dir: &Path, id: &str) -> bool {
        let Ok(root) = fs::canonicalize(self.accounts_dir()) else {
            return false;
        };
        let Ok(resolved) = fs::canonicalize(dir) else {
            return false;
        };
        if !resolved.starts_with(&root) {
            return false;
        }
        let mut walk = dir.to_path_buf();
        while walk.starts_with(self.accounts_dir()) && walk != self.accounts_dir() {
            if fs::symlink_metadata(&walk).is_ok_and(|meta| meta.file_type().is_symlink()) {
                return false;
            }
            if !walk.pop() {
                break;
            }
        }
        fs::read(dir.join("owner.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|owner| {
                owner
                    .get("id")
                    .and_then(|id| id.as_str().map(str::to_owned))
            })
            .is_some_and(|owner| owner == id)
    }
}

/// **A sign-in running in the background**: the agent's own command, its
/// output read for the address it sends the person to.
pub struct SignIn {
    child: std::process::Child,
    /// Held open: a CLI that reads its input does not see it end.
    _input: Option<std::process::ChildStdin>,
    url: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    started: std::time::Instant,
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignIn").finish_non_exhaustive()
    }
}

/// How long a sign-in may wait for the person before it is ended.
pub const SIGN_IN_DEADLINE: Duration = Duration::from_secs(15 * 60);

impl SignIn {
    /// Start `command` (its output piped) and read its output for an
    /// address.
    pub fn spawn(mut command: Command) -> io::Result<Self> {
        let mut child = command.spawn()?;
        let url = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        for stream in [
            child
                .stdout
                .take()
                .map(|s| Box::new(s) as Box<dyn io::Read + Send>),
            child
                .stderr
                .take()
                .map(|s| Box::new(s) as Box<dyn io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let url = std::sync::Arc::clone(&url);
            std::thread::spawn(move || {
                let reader = io::BufReader::new(stream);
                for line in io::BufRead::lines(reader).map_while(Result::ok) {
                    if let Some(found) = sign_in_url(&line) {
                        let mut held = url.lock().unwrap_or_else(|held| held.into_inner());
                        if held.is_none() {
                            *held = Some(found);
                        }
                    }
                }
            });
        }
        let input = child.stdin.take();
        Ok(Self {
            child,
            _input: input,
            url,
            started: std::time::Instant::now(),
        })
    }

    /// The sign-in page's address, once the agent has printed it.
    pub fn url(&self) -> Option<String> {
        self.url
            .lock()
            .unwrap_or_else(|held| held.into_inner())
            .clone()
    }

    /// Whether the command has ended, and whether it exited cleanly (`Some(true)`
    /// on zero exit, `Some(false)` on non-zero exit, error, or timeout past
    /// [`SIGN_IN_DEADLINE`]). `None` while still running.
    pub fn try_finish(&mut self) -> Option<bool> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.success()),
            Err(_) => Some(false),
            Ok(None) if self.started.elapsed() > SIGN_IN_DEADLINE => {
                self.cancel();
                Some(false)
            }
            Ok(None) => None,
        }
    }

    /// Whether the command has ended (signed in or not: the probe after it
    /// says which). One past [`SIGN_IN_DEADLINE`] is ended here.
    pub fn finished(&mut self) -> bool {
        self.try_finish().is_some()
    }

    /// End it, and whatever it started.
    pub fn cancel(&mut self) {
        #[cfg(windows)]
        {
            let mut kill = Command::new("taskkill");
            kill.args(["/T", "/F", "/PID", &self.child.id().to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            hide_window(&mut kill);
            let _ = kill.status();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The first `https://` address on a line of a sign-in's output, stripped of
/// surrounding ANSI control characters or wrapping punctuation.
pub fn sign_in_url(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let raw: String = line[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && !c.is_control())
        .collect();
    let trimmed =
        raw.trim_end_matches(|c| matches!(c, ')' | ']' | '>' | '"' | '\'' | ',' | '.' | ';'));
    (trimmed.len() > "https://".len()).then(|| trimmed.to_owned())
}

/// Delete a folder, unlinking (never following) directory links first, and
/// retrying briefly while a just-exited process lets its files go.
fn remove_dir_retrying(dir: &Path) -> io::Result<()> {
    home::unlink_links(dir);
    let mut last = Ok(());
    for _ in 0..10 {
        match fs::remove_dir_all(dir) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => last = Err(error),
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    last
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// **Who `home` is signed in as**, asked of the agent itself: `None` when
/// it is not signed in to a subscription. Blocks for at most a few seconds.
pub fn probe_identity(kind: &str, home: &Path) -> io::Result<Option<Identity>> {
    match kind {
        CLAUDE => probe_claude(home),
        CODEX => Ok(read_codex_identity(home)),
        _ => Ok(None),
    }
}

/// `claude auth status --json` on the home (Claude Code 2.1).
fn probe_claude(home: &Path) -> io::Result<Option<Identity>> {
    let program = koru_session_profiles::resolve_executable("claude")
        .map(PathBuf::into_os_string)
        .unwrap_or_else(|| "claude".into());
    let mut command = Command::new(program);
    koru_session_profiles::with_effective_path(&mut command);
    let env = env_for(CLAUDE, "", home);
    for name in &env.unset {
        command.env_remove(name);
    }
    command
        .envs(env.set.iter().map(|(name, value)| (name, value)))
        .args(["auth", "status", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    hide_window(&mut command);
    let output = run_with_deadline(command, Duration::from_secs(20))?;
    let status: serde_json::Value = serde_json::from_slice(&output).map_err(io::Error::other)?;
    Ok(claude_identity(&status))
}

/// The identity in `claude auth status --json`, when it is a subscription
/// login (`authMethod` `claude.ai`); an API key is not an account (D10).
pub fn claude_identity(status: &serde_json::Value) -> Option<Identity> {
    let text = |key: &str| status.get(key).and_then(|v| v.as_str()).map(str::to_owned);
    if status.get("loggedIn").and_then(|v| v.as_bool()) != Some(true) {
        return None;
    }
    if text("authMethod")
        .as_deref()
        .is_some_and(|method| method != "claude.ai")
    {
        return None;
    }
    Some(Identity {
        email: text("email"),
        plan: text("subscriptionType").or_else(|| text("planTier")),
        organization: text("orgName"),
    })
}

/// Codex keeps its login in `<home>/auth.json` once its credential store is
/// the file (D11, set by provisioning). The ChatGPT login's id token says who.
fn read_codex_identity(home: &Path) -> Option<Identity> {
    let auth: serde_json::Value =
        serde_json::from_slice(&fs::read(home.join("auth.json")).ok()?).ok()?;
    codex_identity(&auth)
}

/// The identity in Codex's `auth.json`: a ChatGPT login's id token claims.
/// An API key login is not an account (D10).
pub fn codex_identity(auth: &serde_json::Value) -> Option<Identity> {
    use base64::Engine as _;
    let token = auth.pointer("/tokens/id_token")?.as_str()?;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let openai = claims.get("https://api.openai.com/auth");
    Some(Identity {
        email: claims
            .get("email")
            .and_then(|v| v.as_str())
            .map(str::to_owned),
        plan: openai
            .and_then(|auth| auth.get("chatgpt_plan_type"))
            .and_then(|v| v.as_str())
            .map(str::to_owned),
        organization: None,
    })
}

/// Run `command` to completion, its stdout collected, killed past
/// `deadline`.
pub(crate) fn run_with_deadline(mut command: Command, deadline: Duration) -> io::Result<Vec<u8>> {
    let mut child = command.spawn()?;
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(stdout) = stdout.as_mut() {
            let _ = io::Read::read_to_end(stdout, &mut out);
        }
        out
    });
    let started = std::time::Instant::now();
    loop {
        if child.try_wait()?.is_some() {
            break;
        }
        if started.elapsed() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the agent did not answer",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    reader
        .join()
        .map_err(|_| io::Error::other("the agent's output could not be read"))
}

/// No console window flashes up for a probe on Windows.
pub(crate) fn hide_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

#[cfg(test)]
mod tests;
