// SPDX-License-Identifier: MPL-2.0

//! **The window's side of agent accounts** (docs/features/agent-accounts):
//! the registry as the Settings page and the model picker show it, the
//! operations they start, and the plan usage they show.
//!
//! Everything slow — checking who an account signed in as, removing its
//! folder, asking a service how much of a plan is left — runs on a thread
//! of its own, never the window's. Its result lands here and moves
//! [`generation`], which the window's maintenance pass reads to hand the
//! page and the pickers what changed.
//!
//! **Signing in happens in the browser** (2026-11-30: "Can we open the
//! browser instead?"): the agent's own sign-in runs hidden on the account's
//! home and opens the person's browser itself; the address it prints is
//! kept for *Open sign-in page* in case it did not. When it ends, however
//! it ended, the account is checked ([`check_sign_in`]).
//!
//! **Usage is asked for when shown**: opening the picker or the page asks
//! for the readings it shows ([`want_usage`]), at most once every five
//! minutes per account unless the person asks again (D7, §7's waits), and
//! a failed reading is simply none (usage never decides whether an agent
//! can run).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(crate) use koru_agent_accounts::usage::{NoReading, Reading, WindowKind};
pub(crate) use koru_agent_accounts::{Account, Registry, State};

/// The floor between two readings of one account's usage (§7).
const USAGE_FLOOR: Duration = Duration::from_secs(5 * 60);
/// Minimum gap for an explicit user refresh when no `Retry-After` is active.
const EXPLICIT_REFRESH_FLOOR: Duration = Duration::from_secs(30);
/// Exponential failure backoff bounds (§7: 30 seconds doubling to 15 minutes).
const FAILURE_BACKOFF_BASE: Duration = Duration::from_secs(30);
const FAILURE_BACKOFF_MAX: Duration = Duration::from_secs(15 * 60);

fn failure_backoff(failures: u32) -> Duration {
    let shift = failures.saturating_sub(1).min(5);
    let secs = FAILURE_BACKOFF_BASE.as_secs().saturating_mul(1u64 << shift);
    Duration::from_secs(secs).min(FAILURE_BACKOFF_MAX)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// One account of one agent: its id, `None` for System default.
pub(crate) type Who = (String, Option<String>);

/// A usage reading as the window holds it.
#[derive(Clone, Debug)]
pub(crate) enum Usage {
    /// Being asked for, with the last reading when there was one.
    Reading(Option<Reading>),
    Read(Reading),
    /// No reading: not signed in, an expired token, or the service did not
    /// answer. Logged where it happened; the person reads *Usage
    /// unavailable*.
    Failed,
}

impl Usage {
    /// The reading to show, old or new.
    pub(crate) fn reading(&self) -> Option<&Reading> {
        match self {
            Self::Reading(last) => last.as_ref(),
            Self::Read(reading) => Some(reading),
            Self::Failed => None,
        }
    }
}

#[derive(Clone, Debug)]
struct UsageEntry {
    usage: Usage,
    recorded_at: Instant,
    credentials_stamp: Option<std::time::SystemTime>,
    failures: u32,
    retry_at: Option<Instant>,
    cooldown_until_ms: Option<i64>,
}

#[derive(Default)]
struct Shared {
    /// Cached usage reading, backoff state, and persisted `Retry-After`
    /// cooldown per account.
    usage: HashMap<Who, UsageEntry>,
    /// Last modification time observed on `account-usage-cache.json`.
    cache_stamp: Option<std::time::SystemTime>,
    /// Whether `account-usage-cache.json` has been loaded at least once.
    cache_loaded: bool,
    /// Accounts whose sign-in check is running.
    checking: HashSet<String>,
    /// Sign-ins running in the background, by account.
    signins: HashMap<String, Arc<Mutex<koru_agent_accounts::SignIn>>>,
    /// Accounts added from a signed-out *Sign in* flow that should become the
    /// active default once verified ready if no active managed account is set.
    activate_on_ready: HashSet<String>,
    /// The last operation that failed, for the page to say.
    failure: Option<String>,
    /// Agent kinds whose account set changed and should be re-probed by the
    /// session host so readiness and model lists reflect the active login.
    needs_provider_refresh: HashSet<String>,
}

struct Service {
    accounts: Option<koru_agent_accounts::Accounts>,
    shared: Mutex<Shared>,
    generation: AtomicU64,
}

fn service() -> &'static Service {
    static SERVICE: OnceLock<Service> = OnceLock::new();
    SERVICE.get_or_init(|| Service {
        accounts: koru_workspace_host::cli::root_from_args()
            .or_else(koru_channel::channel_root)
            .map(|root| koru_agent_accounts::Accounts::in_root(&root)),
        shared: Mutex::new(Shared::default()),
        generation: AtomicU64::new(0),
    })
}

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    service()
        .shared
        .lock()
        .unwrap_or_else(|held| held.into_inner())
}

fn bump() {
    service().generation.fetch_add(1, Ordering::AcqRel);
}

/// Moves whenever something here changed: a reading landed, a sign-in was
/// checked, an account was removed. The window compares it on each pass.
pub(crate) fn generation() -> u64 {
    service().generation.load(Ordering::Acquire)
}

/// When the registry file last changed, or `None` while there is none: a
/// change another window or process made moves it, and the window reads
/// again. One metadata read.
pub(crate) fn registry_stamp() -> Option<std::time::SystemTime> {
    let accounts = service().accounts.as_ref()?;
    std::fs::metadata(accounts.registry_path())
        .and_then(|meta| meta.modified())
        .ok()
}

/// When `account-usage-cache.json` last changed (live turn updates from
/// `koru-session-host` or `koru-bot`), or `None` while there is no file.
/// One metadata stat.
pub(crate) fn usage_cache_stamp() -> Option<std::time::SystemTime> {
    let accounts = service().accounts.as_ref()?;
    std::fs::metadata(accounts.usage_cache_path())
        .and_then(|meta| meta.modified())
        .ok()
}

/// Fold any newer live readings or persisted `Retry-After` cooldowns from
/// `account-usage-cache.json` into memory. Cheap when unchanged (one stat).
pub(crate) fn sync_cached_usage() -> bool {
    let Some(accounts) = service().accounts.as_ref() else {
        return false;
    };
    let stamp = usage_cache_stamp();
    {
        let guard = shared();
        if guard.cache_loaded && guard.cache_stamp == stamp {
            return false;
        }
    }
    let disk = koru_agent_accounts::live_usage::read_cache(accounts.sessions_dir());
    let now = Instant::now();
    let now_wall = now_ms();
    let mut guard = shared();
    guard.cache_loaded = true;
    guard.cache_stamp = stamp;
    let mut changed = false;
    for (key, cached) in disk {
        let Some((kind, id_part)) = key.split_once(':') else {
            continue;
        };
        let who = (
            kind.to_owned(),
            (id_part != "default").then(|| id_part.to_owned()),
        );
        let live_windows =
            koru_agent_accounts::live_usage::prune_expired(&cached.windows, now_wall);
        let active_cooldown = cached.cooldown_until_ms.filter(|until| *until > now_wall);
        if live_windows.is_empty() && active_cooldown.is_none() {
            continue;
        }
        match guard.usage.get_mut(&who) {
            Some(entry) => {
                if let Some(until) = active_cooldown
                    && entry.cooldown_until_ms.is_none_or(|cur| until > cur)
                {
                    entry.cooldown_until_ms = Some(until);
                }
                if !live_windows.is_empty() {
                    let existing_windows = entry
                        .usage
                        .reading()
                        .map(|r| r.windows.as_slice())
                        .unwrap_or(&[]);
                    let merged = koru_agent_accounts::live_usage::merge_windows(
                        existing_windows,
                        &live_windows,
                        now_wall,
                    );
                    let prev_at = entry.usage.reading().map_or(0, |r| r.read_at_ms);
                    if !merged.is_empty()
                        && (merged != existing_windows || cached.read_at_ms > prev_at)
                    {
                        let reading = Reading {
                            windows: merged,
                            read_at_ms: cached.read_at_ms.max(prev_at),
                        };
                        entry.usage = match &entry.usage {
                            Usage::Reading(_) => Usage::Reading(Some(reading)),
                            _ => Usage::Read(reading),
                        };
                        entry.recorded_at = now;
                        changed = true;
                    }
                }
            }
            None => {
                let usage = if !live_windows.is_empty() {
                    Usage::Read(Reading {
                        windows: live_windows,
                        read_at_ms: cached.read_at_ms,
                    })
                } else {
                    Usage::Failed
                };
                guard.usage.insert(
                    who,
                    UsageEntry {
                        usage,
                        recorded_at: now,
                        credentials_stamp: None,
                        failures: 0,
                        retry_at: None,
                        cooldown_until_ms: active_cooldown,
                    },
                );
                changed = true;
            }
        }
    }
    if changed {
        bump();
    }
    changed
}

/// **When the window should look again**: soon while a reading, a sign-in
/// or its check is on its way, so what lands is shown without waiting for
/// the next event; `None` otherwise — an idle window is never woken here.
pub(crate) fn deadline() -> Option<Instant> {
    let shared = shared();
    let pending = !shared.signins.is_empty()
        || !shared.checking.is_empty()
        || shared
            .usage
            .values()
            .any(|entry| matches!(entry.usage, Usage::Reading(_)));
    pending.then(|| Instant::now() + Duration::from_millis(250))
}

/// Whether this window can offer accounts at all (it knows its data root).
pub(crate) fn available() -> bool {
    service().accounts.is_some()
}

/// Cheap handle to the device's agent accounts directory for background
/// workers (such as worktree CLI session discovery).
#[cfg(not(test))]
pub(crate) fn accounts_handle() -> Option<koru_agent_accounts::Accounts> {
    service().accounts.clone()
}

/// The agents accounts are offered for.
pub(crate) fn supported(kind: &str) -> bool {
    koru_agent_accounts::supported(kind)
}

/// The registry as it is now: read again only when the file or this
/// service moved since the last read, so a popover rebuilt on every pointer
/// move costs one metadata call, not a file read.
pub(crate) fn registry() -> Registry {
    static CACHE: Mutex<Option<(u64, Option<std::time::SystemTime>, Registry)>> = Mutex::new(None);
    let Some(accounts) = service().accounts.as_ref() else {
        return Registry::default();
    };
    let key = (generation(), registry_stamp());
    let mut cache = CACHE.lock().unwrap_or_else(|held| held.into_inner());
    if let Some((generation, stamp, registry)) = cache.as_ref()
        && (*generation, *stamp) == key
    {
        return registry.clone();
    }
    let registry = accounts.read();
    *cache = Some((key.0, key.1, registry.clone()));
    registry
}

/// The home a reading of `who` is asked about.
fn home_of(who: &Who) -> Option<PathBuf> {
    let (kind, id) = who;
    match id {
        None => koru_agent_accounts::default_home(kind),
        Some(id) => Some(service().accounts.as_ref()?.home(kind, id)),
    }
}

/// Modification time of the account's local credentials file, when present.
/// Used to notice when the CLI refreshed an expired OAuth token during a live
/// turn so a previously failed usage lookup retries right away.
fn credentials_stamp(who: &Who) -> Option<std::time::SystemTime> {
    let home = home_of(who)?;
    let file = match who.0.as_str() {
        koru_agent_accounts::CLAUDE => home.join(".credentials.json"),
        koru_agent_accounts::CODEX => home.join("auth.json"),
        _ => return None,
    };
    std::fs::metadata(file)
        .and_then(|meta| meta.modified())
        .ok()
}

/// The usage of `who` as held now, if any was asked for or received live.
pub(crate) fn usage(who: &Who) -> Option<Usage> {
    sync_cached_usage();
    shared().usage.get(who).map(|entry| entry.usage.clone())
}

/// Ask for the usage of every active (non-hidden, ready) account of `kind`.
pub(crate) fn want_kind_usage(kind: &str, again: bool) {
    let reg = registry();
    if !reg.own_hidden(kind) {
        want_usage(&(kind.to_owned(), None), again);
    }
    for account in reg.of_kind(kind) {
        if account.state == State::Ready {
            want_usage(&(kind.to_owned(), Some(account.id.clone())), again);
        }
    }
}

/// Ask for usage of only the active (selected) account of `kind`.
pub(crate) fn want_active_usage(kind: &str, again: bool) {
    let reg = registry();
    let chosen = reg.active.get(kind).cloned();
    if chosen.is_none() && reg.own_hidden(kind) {
        return;
    }
    if let Some(id) = &chosen
        && !reg
            .account(id)
            .is_some_and(|account| account.state == State::Ready)
    {
        return;
    }
    want_usage(&(kind.to_owned(), chosen), again);
}

/// **Ask for `who`'s usage**, respecting §7 wait precedence:
/// 1. An active server `Retry-After` cooldown outranks everything (including
///    explicit refresh and restarts).
/// 2. Exponential failure backoff (`30 s` doubling to `15 min`), cleared
///    immediately if the account's credentials file changed on disk.
/// 3. Five-minute floor between polled/live readings for one account
///    (explicit refresh uses a `30 s` floor when no `Retry-After` is active).
pub(crate) fn want_usage(who: &Who, again: bool) {
    sync_cached_usage();
    let now = Instant::now();
    let now_wall = now_ms();
    let stamp = credentials_stamp(who);
    let (previous, prior_failures) = {
        let mut shared = shared();
        let last = shared.usage.get(who).cloned();
        let creds_refreshed = last
            .as_ref()
            .is_some_and(|entry| stamp.is_some() && stamp != entry.credentials_stamp);
        let skip = match &last {
            Some(entry) if matches!(entry.usage, Usage::Reading(_)) => true,
            Some(entry)
                if entry
                    .cooldown_until_ms
                    .is_some_and(|until| until > now_wall) =>
            {
                // Server `Retry-After` outranks everything (§7).
                true
            }
            Some(entry) if matches!(entry.usage, Usage::Read(_)) => {
                let reading = entry.usage.reading();
                let live_fresh = reading.is_some_and(|r| {
                    let non_empty =
                        !koru_agent_accounts::live_usage::prune_expired(&r.windows, now_wall)
                            .is_empty();
                    non_empty
                        && now_wall.saturating_sub(r.read_at_ms) < USAGE_FLOOR.as_millis() as i64
                });
                let retry_wait = !creds_refreshed && entry.retry_at.is_some_and(|at| now < at);
                if again {
                    now.duration_since(entry.recorded_at) < EXPLICIT_REFRESH_FLOOR
                } else {
                    live_fresh || retry_wait || now.duration_since(entry.recorded_at) < USAGE_FLOOR
                }
            }
            Some(entry) => {
                // `Usage::Failed`
                if again {
                    !creds_refreshed
                        && now.duration_since(entry.recorded_at) < EXPLICIT_REFRESH_FLOOR
                } else {
                    !creds_refreshed && entry.retry_at.is_some_and(|at| now < at)
                }
            }
            None => false,
        };
        if skip {
            return;
        }
        let failures = if creds_refreshed {
            0
        } else {
            last.as_ref().map_or(0, |entry| entry.failures)
        };
        let previous = last
            .and_then(|entry| entry.usage.reading().cloned())
            .map(|r| Reading {
                windows: koru_agent_accounts::live_usage::prune_expired(&r.windows, now_wall),
                read_at_ms: r.read_at_ms,
            })
            .filter(|r| !r.windows.is_empty());
        shared.usage.insert(
            who.clone(),
            UsageEntry {
                usage: Usage::Reading(previous.clone()),
                recorded_at: now,
                credentials_stamp: stamp,
                failures,
                retry_at: None,
                cooldown_until_ms: None,
            },
        );
        (previous, failures)
    };
    let who = who.clone();
    let _ = std::thread::Builder::new()
        .name("koru-account-usage".into())
        .spawn(move || {
            let home = home_of(&who);
            let result = match &home {
                Some(home) => koru_agent_accounts::usage::read(&who.0, home),
                None => Err(NoReading::NotSignedIn),
            };
            let finished = Instant::now();
            let finished_ms = now_ms();
            let sessions_dir = service()
                .accounts
                .as_ref()
                .map(|a| a.sessions_dir().to_path_buf());
            let (usage, failures, retry_at, cooldown_until_ms) = match result {
                Ok(mut reading) => {
                    if let Some(prev) = &previous {
                        reading.windows = koru_agent_accounts::live_usage::merge_windows(
                            &prev.windows,
                            &reading.windows,
                            finished_ms,
                        );
                    }
                    if let Some(dir) = &sessions_dir {
                        koru_agent_accounts::live_usage::record_polled(
                            dir,
                            &who.0,
                            who.1.as_deref(),
                            &reading,
                        );
                    }
                    (Usage::Read(reading), 0, None, None)
                }
                Err(why) => {
                    tracing::info!(
                        target: "koru::accounts",
                        kind = %who.0,
                        account = who.1.as_deref().unwrap_or("default"),
                        %why,
                        "no usage reading"
                    );
                    if matches!(why, NoReading::NotSignedIn)
                        && let (Some(id), Some(home), Some(accounts)) = (
                            who.1.as_deref(),
                            home.as_deref(),
                            service().accounts.as_ref(),
                        )
                        && koru_agent_accounts::credentials_need_sign_in(&who.0, home)
                    {
                        let _ = accounts.mark_needs_sign_in(id);
                    }
                    let next_failures = prior_failures.saturating_add(1);
                    let (retry_at, cooldown_until_ms) = match &why {
                        NoReading::RateLimited { retry_after, .. } => {
                            let wait =
                                retry_after.unwrap_or_else(|| failure_backoff(next_failures));
                            let until_ms = finished_ms.saturating_add(wait.as_millis() as i64);
                            if let Some(dir) = &sessions_dir {
                                koru_agent_accounts::live_usage::record_cooldown(
                                    dir,
                                    &who.0,
                                    who.1.as_deref(),
                                    until_ms,
                                );
                            }
                            (Some(finished + wait), Some(until_ms))
                        }
                        NoReading::Unavailable(_) | NoReading::NotSignedIn => {
                            let wait = failure_backoff(next_failures);
                            (Some(finished + wait), None)
                        }
                    };
                    // Keep a previous valid reading on transient failures (such
                    // as HTTP 429 rate limits) rather than flashing "Usage
                    // unavailable" while the user is actively chatting.
                    let usage = match (&why, previous) {
                        (
                            NoReading::RateLimited { .. } | NoReading::Unavailable(_),
                            Some(last_good),
                        ) => Usage::Read(last_good),
                        _ => Usage::Failed,
                    };
                    (usage, next_failures, retry_at, cooldown_until_ms)
                }
            };
            let after_stamp = credentials_stamp(&who).or(stamp);
            shared().usage.insert(
                who,
                UsageEntry {
                    usage,
                    recorded_at: finished,
                    credentials_stamp: after_stamp,
                    failures,
                    retry_at,
                    cooldown_until_ms,
                },
            );
            bump();
        });
}

/// **Add an account**: its folder and home, then its sign-in in the
/// browser. The account is not used until its sign-in is checked
/// ([`check_sign_in`]). Answers whether it was added.
pub(crate) fn add(kind: &str) -> bool {
    let Some(accounts) = service().accounts.as_ref() else {
        return false;
    };
    match accounts.add(kind) {
        Ok(account) => {
            start_sign_in(&account.id);
            true
        }
        Err(error) => {
            tracing::warn!(target: "koru::accounts", %error, kind, "account not added");
            shared().failure = Some(error.to_string());
            bump();
            false
        }
    }
}

/// **Add an account and make it the default once signed in** (used by inline
/// *Sign in* flows when the agent had no working login).
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn add_and_activate(kind: &str) -> bool {
    let Some(accounts) = service().accounts.as_ref() else {
        return false;
    };
    match accounts.add(kind) {
        Ok(account) => {
            shared().activate_on_ready.insert(account.id.clone());
            start_sign_in(&account.id);
            true
        }
        Err(error) => {
            tracing::warn!(target: "koru::accounts", %error, kind, "account not added");
            shared().failure = Some(error.to_string());
            bump();
            false
        }
    }
}

/// The active managed account for `kind` when it currently needs sign-in again.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn active_needs_sign_in_id(kind: &str) -> Option<String> {
    let reg = registry();
    let active = reg.active(kind)?;
    (active.state == State::NeedsSignIn).then(|| active.id.clone())
}

/// Active sign-in for `kind` (running or checking), returning `(account_id, url_ready)`.
pub(crate) fn active_sign_in_for(kind: &str) -> Option<(String, bool)> {
    let reg = registry();
    let guard = shared();
    for account in reg.of_kind(kind) {
        if let Some(signin) = guard.signins.get(&account.id) {
            let url_ready = signin
                .lock()
                .unwrap_or_else(|held| held.into_inner())
                .url()
                .is_some();
            return Some((account.id.clone(), url_ready));
        }
        if guard.checking.contains(&account.id) {
            return Some((account.id.clone(), false));
        }
    }
    None
}

/// **Sign an account in again**: shut out of launches until it is checked,
/// and its sign-in in the browser. One already running is left to finish.
pub(crate) fn sign_in_again(id: &str) -> bool {
    let Some(accounts) = service().accounts.as_ref() else {
        return false;
    };
    if shared().signins.contains_key(id) {
        return false;
    }
    if accounts.begin_sign_in(id).ok().flatten().is_none() {
        return false;
    }
    start_sign_in(id);
    true
}

/// Run the agent's sign-in for `id` in the background, and check the
/// account when it ends.
fn start_sign_in(id: &str) {
    let Some(accounts) = service().accounts.clone() else {
        return;
    };
    // Grant foreground activation rights before spawning the hidden CLI so the
    // browser window it launches comes to the foreground instead of opening
    // behind Koru.
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    }
    let signin = match accounts.start_sign_in(id) {
        Ok(signin) => Arc::new(Mutex::new(signin)),
        Err(error) => {
            tracing::warn!(target: "koru::accounts", %error, "sign-in did not start");
            shared().failure = Some(error.to_string());
            check_sign_in(id);
            return;
        }
    };
    tracing::info!(target: "koru::accounts", "account sign-in started in the browser");
    shared().signins.insert(id.to_owned(), Arc::clone(&signin));
    bump();
    let id = id.to_owned();
    let _ = std::thread::Builder::new()
        .name("koru-account-sign-in".into())
        .spawn(move || {
            let mut seen_url = false;
            loop {
                let (done, has_url) = {
                    let mut guard = signin.lock().unwrap_or_else(|held| held.into_inner());
                    (guard.finished(), guard.url().is_some())
                };
                if has_url && !seen_url {
                    seen_url = true;
                    bump();
                }
                if done {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            shared().signins.remove(&id);
            check_sign_in(&id);
        });
}

/// Whether `id`'s sign-in is running.
pub(crate) fn signing_in(id: &str) -> bool {
    shared().signins.contains_key(id)
}

/// The page `id`'s sign-in sends the person to, once the agent printed it.
pub(crate) fn sign_in_url(id: &str) -> Option<String> {
    let signin = shared().signins.get(id).cloned()?;
    let url = signin.lock().unwrap_or_else(|held| held.into_inner()).url();
    url
}

/// *Cancel* a running sign-in: it ends, and the check that follows marks
/// the account *Needs sign-in*.
pub(crate) fn cancel_sign_in(id: &str) {
    let signin = shared().signins.get(id).cloned();
    if let Some(signin) = signin {
        signin
            .lock()
            .unwrap_or_else(|held| held.into_inner())
            .cancel();
    }
}

/// **A sign-in has ended**, however it ended: ask the agent who the home is
/// signed in as, on a thread of its own, and record it (R2-Q1).
pub(crate) fn check_sign_in(id: &str) {
    let Some(accounts) = service().accounts.clone() else {
        return;
    };
    if !shared().checking.insert(id.to_owned()) {
        return;
    }
    let id = id.to_owned();
    let _ = std::thread::Builder::new()
        .name("koru-account-check".into())
        .spawn(move || {
            match accounts.finish_sign_in(&id) {
                Ok(Some(account)) => {
                    tracing::info!(target: "koru::accounts", kind = %account.kind, state = ?account.state, "account sign-in checked");
                    let should_activate = shared().activate_on_ready.remove(&account.id);
                    if should_activate
                        && account.state == State::Ready
                        && accounts.read().active.get(&account.kind).is_none()
                    {
                        let _ = accounts.set_active(&account.kind, Some(&account.id));
                    }
                    let who = (account.kind.clone(), Some(account.id.clone()));
                    koru_agent_accounts::live_usage::forget_account(
                        accounts.sessions_dir(),
                        &account.kind,
                        Some(&account.id),
                    );
                    let mut guard = shared();
                    guard.usage.remove(&who);
                    guard.needs_provider_refresh.insert(account.kind);
                }
                Ok(None) => {
                    shared().activate_on_ready.remove(&id);
                }
                Err(error) => {
                    shared().activate_on_ready.remove(&id);
                    tracing::warn!(target: "koru::accounts", %error, "account sign-in not checked");
                }
            }
            shared().checking.remove(&id);
            bump();
        });
}

/// Whether `id`'s sign-in is being checked.
pub(crate) fn checking(id: &str) -> bool {
    shared().checking.contains(id)
}

/// **Make an account the default** (`None`: the person's own login): what
/// new chats, new Bots and new terminal tabs start on. A chat or Bot that
/// already started keeps its own. Returns whether it changed.
pub(crate) fn use_account(kind: &str, id: Option<&str>) -> bool {
    let Some(accounts) = service().accounts.as_ref() else {
        return false;
    };
    match accounts.set_active(kind, id) {
        Ok(changed) => {
            if changed {
                tracing::info!(target: "koru::accounts", kind, system_default = id.is_none(), "account selected");
                shared().needs_provider_refresh.insert(kind.to_owned());
                bump();
            }
            changed
        }
        Err(error) => {
            tracing::warn!(target: "koru::accounts", %error, kind, "account not selected");
            shared().failure = Some(error.to_string());
            bump();
            false
        }
    }
}

/// **The account a chat or Bot runs `kind` on**: its own when it has one,
/// else the default. `None` is the person's own login.
pub(crate) fn chosen_for(kind: &str, holder: koru_agent_accounts::Holder<'_>) -> Option<String> {
    registry().chosen(kind, Some(holder)).map(str::to_owned)
}

/// **Switch one chat or Bot** to `id` (`None`: the person's own login),
/// leaving the default and every other alone. Returns whether it changed.
pub(crate) fn switch(
    kind: &str,
    holder: koru_agent_accounts::Holder<'_>,
    id: Option<&str>,
) -> bool {
    let Some(accounts) = service().accounts.as_ref() else {
        return false;
    };
    match accounts.pin(kind, holder, id) {
        Ok(changed) => {
            if changed {
                tracing::info!(target: "koru::accounts", kind, own_login = id.is_none(), "a chat's or Bot's account switched");
                bump();
            }
            changed
        }
        Err(error) => {
            tracing::warn!(target: "koru::accounts", %error, kind, "account not switched");
            shared().failure = Some(error.to_string());
            bump();
            false
        }
    }
}

/// **Remove an agent's own login from Koru** (`show`: offer it again). The
/// CLI stays signed in.
pub(crate) fn set_own_hidden(kind: &str, hide: bool) -> bool {
    let Some(accounts) = service().accounts.as_ref() else {
        return false;
    };
    let result = if hide {
        accounts.hide_own(kind)
    } else {
        accounts.show_own(kind)
    };
    match result {
        Ok(changed) => {
            if changed {
                tracing::info!(target: "koru::accounts", kind, hide, "the agent's own login");
                shared().needs_provider_refresh.insert(kind.to_owned());
                bump();
            }
            changed
        }
        Err(error) => {
            tracing::warn!(target: "koru::accounts", %error, kind, "own login not changed");
            shared().failure = Some(error.to_string());
            bump();
            false
        }
    }
}

/// **Name an account** ("Work"); an empty name goes back to its email.
pub(crate) fn rename(id: &str, name: &str) -> bool {
    let Some(accounts) = service().accounts.as_ref() else {
        return false;
    };
    match accounts.rename(id, name) {
        Ok(changed) => {
            if changed {
                bump();
            }
            changed
        }
        Err(error) => {
            tracing::warn!(target: "koru::accounts", %error, "account not renamed");
            shared().failure = Some(error.to_string());
            bump();
            false
        }
    }
}

/// **Remove an account**, on a thread of its own: its folder, and with it
/// its login, is deleted.
pub(crate) fn remove(id: &str) {
    let Some(accounts) = service().accounts.clone() else {
        return;
    };
    let kind = accounts
        .read()
        .account(id)
        .map(|account| account.kind.clone());
    let id = id.to_owned();
    let _ = std::thread::Builder::new()
        .name("koru-account-remove".into())
        .spawn(move || {
            match accounts.remove(&id) {
                Ok(_) => {
                    if let Some(kind) = kind {
                        koru_agent_accounts::live_usage::forget_account(
                            accounts.sessions_dir(),
                            &kind,
                            Some(&id),
                        );
                        let mut guard = shared();
                        guard.usage.remove(&(kind.clone(), Some(id.clone())));
                        guard.needs_provider_refresh.insert(kind);
                    }
                }
                Err(error) => {
                    tracing::warn!(target: "koru::accounts", %error, "account not removed");
                    shared().failure = Some(error.to_string());
                }
            }
            bump();
        });
}

/// Agent kinds whose accounts changed since the last drain and need a host
/// readiness/model re-probe.
pub(crate) fn take_provider_refreshes() -> Vec<String> {
    shared().needs_provider_refresh.drain().collect()
}

/// What a person reads for an account: the name they gave it, else its
/// email or plan, else that it is still signing in.
pub(crate) fn account_label(account: &Account) -> String {
    let lang = crate::format::lang();
    account
        .display_name()
        .unwrap_or_else(|| koru_i18n::t(lang, koru_i18n::Key::AgentAccountUnnamed).to_owned())
}

/// The letter on a tile: a label's first, upper-cased.
pub(crate) fn tile_letter(label: &str) -> String {
    label
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

/// **An account's initials** (2026-11-30: "show one or two initials"): a
/// name's first two words' first letters (*Day job* → *DJ*, *Work* → *W*);
/// for an account known only by its email, the first letters of the name
/// part and of the domain (*sam@example.com* → *SE*), so two addresses of one
/// person still differ.
pub(crate) fn initials(account: &Account) -> String {
    let first = |text: &str| -> String {
        text.chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_default()
    };
    if let Some(name) = account
        .name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
    {
        return name
            .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
            .filter(|word| word.chars().any(char::is_alphanumeric))
            .take(2)
            .map(first)
            .collect();
    }
    match account
        .identity
        .email
        .as_deref()
        .and_then(|email| email.split_once('@'))
    {
        Some((local, domain)) => format!("{}{}", first(local), first(domain)),
        None => first(&account_label(account)),
    }
}

/// **An account's colour's name**: the one it keeps, else — for one added
/// before accounts had colours — one picked steadily from its id, until the
/// person chooses.
pub(crate) fn color_name(account: &Account) -> String {
    account.color.clone().unwrap_or_else(|| {
        let names = koru_agent_accounts::COLOR_NAMES;
        let seed = account.id.bytes().fold(0usize, |seed, byte| {
            seed.wrapping_mul(31).wrapping_add(usize::from(byte))
        });
        names[seed % names.len()].to_owned()
    })
}

/// An account's colour, by its workspace colour's name.
pub(crate) fn account_color(account: &Account) -> Option<vello::peniko::Color> {
    koru_draw::theme::workspace_color(&color_name(account))
}

/// **An account's colour** (`name`: a workspace colour's).
pub(crate) fn set_color(id: &str, name: &str) -> bool {
    let Some(accounts) = service().accounts.as_ref() else {
        return false;
    };
    match accounts.set_color(id, name) {
        Ok(changed) => {
            if changed {
                bump();
            }
            changed
        }
        Err(error) => {
            tracing::warn!(target: "koru::accounts", %error, "account colour not kept");
            shared().failure = Some(error.to_string());
            bump();
            false
        }
    }
}

/// The plan, capitalised as a person writes it: *Max*, *Pro*, *Plus*.
pub(crate) fn plan_label(plan: &str) -> String {
    let mut chars = plan.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// **A reading in one line**: each window's share left, the short window
/// first — *66% left · week 88% left*.
pub(crate) fn usage_line(reading: &Reading) -> String {
    let lang = crate::format::lang();
    reading
        .windows
        .iter()
        .map(|window| {
            let left = format!("{:.0}", window.left_percent());
            let key = match &window.kind {
                WindowKind::Session => koru_i18n::Key::AgentAccountSessionLeft,
                WindowKind::Weekly => koru_i18n::Key::AgentAccountWeekLeft,
                WindowKind::WeeklyModel(_) => koru_i18n::Key::AgentAccountWeekModelLeft,
            };
            match &window.kind {
                WindowKind::WeeklyModel(model) => {
                    koru_i18n::fill(koru_i18n::t(lang, key), &[model, &left])
                }
                _ => koru_i18n::fill(koru_i18n::t(lang, key), &[&left]),
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// When a window resets, as a person reads it: *resets 4:10 PM*, or the
/// weekday for one more than a day away.
pub(crate) fn resets_text(at_ms: i64) -> String {
    let lang = crate::format::lang();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let when = koru_i18n::time::relative_narrow(lang, now, at_ms);
    koru_i18n::fill(
        koru_i18n::t(lang, koru_i18n::Key::AgentAccountResetsIn),
        &[&when],
    )
}

/// **One window's limit**, as the popover and Settings draw it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Limit {
    /// *5 hours*, *Week*, a model's name for its own week.
    pub(crate) label: String,
    /// The share left, 0 to 1.
    pub(crate) left: f32,
    /// *40% left · resets in 29 min*, *Limit reached · resets in …*.
    pub(crate) words: String,
    /// *40% left*, *Limit reached*: the first half of `words`.
    pub(crate) amount: String,
    /// *resets in 29 min*: the second, when the window says.
    pub(crate) resets: Option<String>,
    /// Under a fifth left: it warns.
    pub(crate) low: bool,
}

/// **`who`'s limits**, a window each, the short one first — or, with none,
/// what to say instead: *Reading usage…*, *Usage unavailable*. Nothing at
/// all before a reading was asked for.
pub(crate) fn limits(who: &Who) -> (Vec<Limit>, Option<String>) {
    let lang = crate::format::lang();
    let Some(usage) = usage(who) else {
        return (Vec::new(), None);
    };
    let now_wall = now_ms();
    match usage.reading() {
        Some(reading) => {
            let active_windows =
                koru_agent_accounts::live_usage::prune_expired(&reading.windows, now_wall);
            if active_windows.is_empty() {
                return if matches!(usage, Usage::Reading(_)) {
                    (
                        Vec::new(),
                        Some(
                            koru_i18n::t(lang, koru_i18n::Key::AgentAccountUsageReading).to_owned(),
                        ),
                    )
                } else {
                    (
                        Vec::new(),
                        Some(
                            koru_i18n::t(lang, koru_i18n::Key::AgentAccountUsageUnavailable)
                                .to_owned(),
                        ),
                    )
                };
            }
            let limits = active_windows
                .iter()
                .map(|window| {
                    let left = (window.left_percent() / 100.0).clamp(0.0, 1.0) as f32;
                    let label = match &window.kind {
                        WindowKind::Session => {
                            koru_i18n::t(lang, koru_i18n::Key::AgentAccountSessionShort).to_owned()
                        }
                        WindowKind::Weekly => {
                            koru_i18n::t(lang, koru_i18n::Key::AgentAccountWeekShort).to_owned()
                        }
                        WindowKind::WeeklyModel(model) => model.clone(),
                    };
                    let amount = if left <= 0.0 {
                        koru_i18n::t(lang, koru_i18n::Key::AgentAccountLimitReached).to_owned()
                    } else {
                        koru_i18n::fill(
                            koru_i18n::t(lang, koru_i18n::Key::AgentAccountSessionLeft),
                            &[&format!("{:.0}", window.left_percent())],
                        )
                    };
                    let resets = window.resets_at_ms.map(resets_text);
                    let words = match &resets {
                        Some(resets) => format!("{amount} \u{b7} {resets}"),
                        None => amount.clone(),
                    };
                    Limit {
                        label,
                        left,
                        words,
                        amount,
                        resets,
                        low: left < 0.2,
                    }
                })
                .collect();
            (limits, None)
        }
        _ if matches!(usage, Usage::Reading(_)) => (
            Vec::new(),
            Some(koru_i18n::t(lang, koru_i18n::Key::AgentAccountUsageReading).to_owned()),
        ),
        _ => (
            Vec::new(),
            Some(koru_i18n::t(lang, koru_i18n::Key::AgentAccountUsageUnavailable).to_owned()),
        ),
    }
}

/// **An agent's accounts for a model popover**: the person's own login,
/// then each account added (not one being removed), `chosen` marked in use
/// (`None`: the own login), each with its limits.
pub(crate) fn picker_choices(
    kind: &str,
    chosen: Option<&str>,
) -> Vec<koru_ai_ui::agent_catalog::config::picker::AccountChoice> {
    use koru_ai_ui::agent_catalog::config::picker::{AccountChoice, AccountLimit};
    let lang = crate::format::lang();
    let registry = registry();
    let limit = |limit: Limit| AccountLimit {
        label: limit.label,
        left: limit.left,
        amount: limit.amount,
        resets: limit.resets,
        low: limit.low,
    };
    let own = registry
        .default_name(kind)
        .map(str::to_owned)
        .unwrap_or_else(|| {
            koru_i18n::t(lang, koru_i18n::Key::AgentAccountSystemDefault).to_owned()
        });
    let own_color = registry
        .default_color(kind)
        .and_then(koru_draw::theme::workspace_color);
    let (own_limits, own_note) = limits(&(kind.to_owned(), None));
    let mut choices = Vec::new();
    // *Default*, unless the person removed it from Koru.
    if !registry.own_hidden(kind) {
        choices.push(AccountChoice {
            id: None,
            letter: tile_letter(&own),
            color: own_color,
            detail: None,
            label: own,
            active: chosen.is_none(),
            usable: true,
            limits: own_limits.into_iter().map(limit).collect(),
            note: own_note,
        });
    }
    for account in registry.of_kind(kind) {
        if account.state == State::Removing {
            continue;
        }
        let label = account_label(account);
        let (found, mut note) = limits(&(kind.to_owned(), Some(account.id.clone())));
        let creds_signed_out = account.state == State::Ready
            && home_of(&(kind.to_owned(), Some(account.id.clone())))
                .is_some_and(|home| koru_agent_accounts::credentials_need_sign_in(kind, &home));
        let effective_state = if creds_signed_out {
            State::NeedsSignIn
        } else {
            account.state
        };
        if effective_state != State::Ready {
            note = Some(
                koru_i18n::t(
                    lang,
                    match effective_state {
                        State::NeedsSignIn => koru_i18n::Key::AgentAccountNeedsSignIn,
                        _ => koru_i18n::Key::AgentAccountSigningIn,
                    },
                )
                .to_owned(),
            );
        }
        let mut detail = Vec::new();
        if account.name.is_some()
            && let Some(email) = account.identity.email.as_deref()
        {
            detail.push(email.to_owned());
        }
        if let Some(plan) = account.identity.plan.as_deref() {
            detail.push(plan_label(plan));
        }
        choices.push(AccountChoice {
            id: Some(account.id.clone()),
            letter: initials(account),
            color: account_color(account),
            detail: (!detail.is_empty()).then(|| detail.join(" \u{b7} ")),
            label,
            active: chosen == Some(account.id.as_str()),
            usable: effective_state == State::Ready,
            limits: found.into_iter().map(limit).collect(),
            note,
        });
    }
    choices
}

/// **Each agent's accounts for a Bot tab's conversation picker**: keyed by
/// the Bot's own holder (`Holder::Bot`), matching what the Bot worker runs
/// on and what the Bot's *Agent and model* card shows.
pub(crate) fn bot_chat_views(bot_id: &str) -> Vec<koru_ai_ui::AgentAccountsView> {
    if !available() {
        return Vec::new();
    }
    let holder = koru_agent_accounts::Holder::Bot(bot_id);
    koru_agent_accounts::KINDS
        .iter()
        .map(|kind| {
            let chosen = chosen_for(kind, holder);
            koru_ai_ui::AgentAccountsView {
                key: (*kind).to_owned(),
                choices: picker_choices(kind, chosen.as_deref()),
                chats: std::sync::Arc::new(HashMap::new()),
            }
        })
        .collect()
}

/// Open the page `id`'s running sign-in sends the person to, in the
/// browser, on a thread of its own.
pub(crate) fn open_sign_in_page(id: &str) {
    if let Some(url) = sign_in_url(id) {
        let _ = std::thread::Builder::new()
            .name("koru-open-sign-in".into())
            .spawn(move || {
                let _ = koru_window::open_uri(&url);
            });
    }
}

/// The last operation that failed, taken once.
pub(crate) fn take_failure() -> Option<String> {
    shared().failure.take()
}

/// **An account whose active plan window is at 0%**, ready for the Bots pane
/// and in-chat allowance banners to surface.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ExhaustedAccount {
    pub kind: String,
    pub provider_name: String,
    pub account_id: Option<String>,
    pub account_letter: String,
    pub account_label: String,
    pub resets_at_ms: Option<i64>,
    pub resets_short: Option<String>,
    pub choices: Vec<koru_ai_ui::agent_catalog::config::picker::AccountChoice>,
    pub has_ready_alternative: bool,
}

/// Map an `AiProviderId` (e.g. `agent-claude`) to its `koru_agent_accounts`
/// kind (`"claude"`) when accounts are supported for that provider.
pub(crate) fn provider_kind(provider: &koru_ai_core::AiProviderId) -> Option<&str> {
    let kind = provider.as_str().strip_prefix("agent-")?;
    supported(kind).then_some(kind)
}

/// Short human name for an agent account kind: `"Claude"`, `"Codex"`, etc.
pub(crate) fn provider_display_name(kind: &str) -> String {
    match kind {
        "claude" => "Claude".to_owned(),
        "codex" => "Codex".to_owned(),
        "gemini" => "Gemini".to_owned(),
        other => plan_label(other),
    }
}

/// Inspect `account_id` on `kind` and return its [`ExhaustedAccount`] summary
/// when any active usage window is at 0%.
pub(crate) fn exhausted_account_for(
    kind: &str,
    account_id: Option<&str>,
) -> Option<ExhaustedAccount> {
    if !available() || !supported(kind) {
        return None;
    }
    let usage = usage(&(kind.to_owned(), account_id.map(str::to_owned)))?;
    let reading = usage.reading()?;
    let now_wall = now_ms();
    let active = koru_agent_accounts::live_usage::prune_expired(&reading.windows, now_wall);
    let exhausted: Vec<_> = active
        .iter()
        .filter(|window| window.left_percent() <= 0.0)
        .collect();
    if exhausted.is_empty() {
        return None;
    }
    // When multiple windows are exhausted (e.g. 5h and week), the account is
    // blocked until the latest of those resets.
    let resets_at_ms = exhausted.iter().filter_map(|w| w.resets_at_ms).max();
    let lang = crate::format::lang();
    let resets_short = resets_at_ms.map(|at| koru_i18n::time::relative_narrow(lang, now_wall, at));
    let choices = picker_choices(kind, account_id);
    let (account_letter, account_label) = choices
        .iter()
        .find(|c| c.id.as_deref() == account_id)
        .map(|c| (c.letter.clone(), c.label.clone()))
        .unwrap_or_else(|| {
            let fallback = koru_i18n::t(lang, koru_i18n::Key::AgentAccountSystemDefault).to_owned();
            (tile_letter(&fallback), fallback)
        });
    let has_ready_alternative = choices.iter().any(|c| {
        c.id.as_deref() != account_id && c.usable && !c.limits.iter().any(|l| l.left <= 0.0)
    });
    Some(ExhaustedAccount {
        kind: kind.to_owned(),
        provider_name: provider_display_name(kind),
        account_id: account_id.map(str::to_owned),
        account_letter,
        account_label,
        resets_at_ms,
        resets_short,
        choices,
        has_ready_alternative,
    })
}

/// Short remaining-allowance string for a staged alternative account tile
/// (e.g. `"95% left"`), using its tightest active window.
pub(crate) fn choice_remaining_label(
    choice: &koru_ai_ui::agent_catalog::config::picker::AccountChoice,
) -> Option<String> {
    choice
        .limits
        .iter()
        .min_by(|a, b| a.left.total_cmp(&b.left))
        .map(|limit| limit.amount.clone())
}
