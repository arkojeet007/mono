// SPDX-License-Identifier: MPL-2.0

//! **Reusable local sign-in for coding-agent CLIs across every surface**
//! (New bot, *Settings → Agent providers*, model picker, Bot chat).
//!
//! Every surface asks this module how a local CLI signs in, starts or cancels
//! a sign-in, and reads its live status — rather than reimplementing provider
//! login commands per view:
//!
//! - **Managed accounts (`claude`, `codex`)**: delegates to
//!   [`crate::agent_accounts`], running browser OAuth in the background,
//!   re-signing an expired active account or adding and activating a new one.
//! - **Direct browser OAuth (`grok`, `antigravity`, and `claude`/`codex` when
//!   managed accounts are unavailable)**: spawns the CLI's loopback browser
//!   login hidden through [`koru_agent_accounts::SignIn`], captures any
//!   `https://` URL printed on stdout/stderr for *Open sign-in page*, supports
//!   *Cancel*, and signals a provider readiness refresh as soon as it finishes.
//! - **Interactive / device-code CLIs (`opencode`, `kimi`, `copilot`, `devin`,
//!   `muse`)**: reports [`StartResult::NeedsTerminal`] so the host opens its
//!   tracked sign-in terminal tab (`MainView::run_agent_sign_in`).
//!
//! Nothing here blocks the window thread. Under `#[cfg(test)]`, no real child
//! processes are spawned and no browser is opened.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use koru_session_profiles::MANAGED_PROVIDER_REGISTRATIONS;

/// How a local coding agent signs in on this device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Strategy {
    /// Koru-managed accounts (`claude`, `codex` when the accounts registry is
    /// available): background browser OAuth tracked in `agent_accounts`.
    ManagedAccount,
    /// Direct background browser OAuth (`grok login --oauth`, `agy login`, or
    /// `claude`/`codex` fallback when managed accounts are unavailable).
    BrowserOAuth(&'static [&'static str]),
    /// Interactive or device-code login that belongs in a tracked Koru
    /// terminal tab (`opencode auth login`, `kimi login`, etc.).
    Terminal(&'static str),
}

/// Live sign-in snapshot for one agent key, consumed by any UI surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct SignInView {
    /// This agent has a sign-in flow Koru can launch.
    pub(crate) can_sign_in: bool,
    /// Launching sign-in opens a Koru terminal tab instead of running in the
    /// background (so a modal host should step aside to reveal the tab).
    pub(crate) uses_terminal: bool,
    /// A background browser sign-in is currently running for this agent.
    pub(crate) signing_in: bool,
    /// The background CLI has printed a sign-in URL that *Open sign-in page*
    /// can open in the user's browser.
    pub(crate) url_ready: bool,
    /// The most recent background sign-in exited without succeeding.
    pub(crate) failed: bool,
    /// A terminal sign-in command exists for this agent (offered as a fallback
    /// if a background browser flow fails).
    pub(crate) terminal_fallback: bool,
}

/// What [`start`] did for the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StartResult {
    /// Browser sign-in is running in the background; the surface can stay open
    /// and watch [`view`] / [`generation`].
    StartedInBackground,
    /// The CLI is interactive; the host should run `run_agent_sign_in(key)`.
    NeedsTerminal,
    /// Koru knows no sign-in command for this agent.
    Unavailable,
}

#[cfg_attr(test, allow(dead_code))]
struct RunningSignIn {
    handle: Arc<Mutex<koru_agent_accounts::SignIn>>,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
struct Shared {
    /// Active background browser OAuth runs, keyed by agent key (`"grok"`, …).
    running: HashMap<String, RunningSignIn>,
    /// Agent keys whose most recent background browser sign-in exited non-zero
    /// without being cancelled by the user.
    failed: HashSet<String>,
    /// Agent keys whose sign-in ended and should be re-probed by the session host.
    needs_provider_refresh: HashSet<String>,
    /// Optional test override for [`view`] / actions so UI tests never touch
    /// real CLIs or global processes.
    #[cfg(test)]
    test_states: HashMap<String, TestState>,
}

#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub(crate) struct TestState {
    pub(crate) signing_in: bool,
    pub(crate) url: Option<String>,
    pub(crate) failed: bool,
    pub(crate) opened: usize,
    pub(crate) started: usize,
    pub(crate) cancelled: usize,
}

struct Service {
    shared: Mutex<Shared>,
    generation: AtomicU64,
}

fn service() -> &'static Service {
    static SERVICE: OnceLock<Service> = OnceLock::new();
    SERVICE.get_or_init(|| Service {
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

/// Moves whenever a background sign-in starts, receives a URL, fails, is
/// cancelled, or finishes.
pub(crate) fn generation() -> u64 {
    service().generation.load(Ordering::Acquire)
}

/// Next wake deadline while a background browser sign-in or pending provider
/// refresh is in flight; `None` while idle.
pub(crate) fn deadline() -> Option<std::time::Instant> {
    let guard = shared();
    if guard.running.is_empty() && guard.needs_provider_refresh.is_empty() {
        None
    } else {
        Some(std::time::Instant::now() + Duration::from_millis(250))
    }
}

/// The CLI sign-in command from [`MANAGED_PROVIDER_REGISTRATIONS`], if any.
pub(crate) fn sign_in_command(key: &str) -> Option<&'static str> {
    MANAGED_PROVIDER_REGISTRATIONS
        .iter()
        .find(|reg| reg.kind == key)
        .and_then(|reg| reg.sign_in_command)
}

/// Background browser OAuth argv for CLIs that launch a loopback browser flow
/// directly without needing an interactive terminal menu.
fn browser_oauth_argv(key: &str) -> Option<&'static [&'static str]> {
    match key {
        "grok" => Some(&["grok", "login", "--oauth"]),
        "antigravity" => Some(&["agy", "login"]),
        "claude" => Some(&["claude", "auth", "login", "--claudeai"]),
        "codex" => Some(&["codex", "login"]),
        _ => None,
    }
}

/// How `key` signs in locally on this device.
pub(crate) fn strategy(key: &str) -> Option<Strategy> {
    if crate::agent_accounts::available() && crate::agent_accounts::supported(key) {
        return Some(Strategy::ManagedAccount);
    }
    if let Some(argv) = browser_oauth_argv(key) {
        return Some(Strategy::BrowserOAuth(argv));
    }
    sign_in_command(key).map(Strategy::Terminal)
}

/// Live sign-in snapshot for `key`, merging managed-account sign-ins and
/// direct background CLI browser OAuth runs.
pub(crate) fn view(key: &str) -> SignInView {
    let Some(strat) = strategy(key) else {
        return SignInView::default();
    };
    let terminal_fallback = sign_in_command(key).is_some();
    #[cfg(test)]
    if let Some(state) = shared().test_states.get(key).cloned() {
        return SignInView {
            can_sign_in: true,
            uses_terminal: matches!(strat, Strategy::Terminal(_)),
            signing_in: state.signing_in,
            url_ready: state.signing_in && state.url.is_some(),
            failed: !state.signing_in && state.failed,
            terminal_fallback,
        };
    }
    match strat {
        Strategy::ManagedAccount => {
            let active = crate::agent_accounts::active_sign_in_for(key);
            SignInView {
                can_sign_in: true,
                uses_terminal: false,
                signing_in: active.is_some(),
                url_ready: active.is_some_and(|(_, url_ready)| url_ready),
                failed: false,
                terminal_fallback,
            }
        }
        Strategy::BrowserOAuth(_) => {
            let guard = shared();
            let (signing_in, url_ready) = match guard.running.get(key) {
                Some(run) => (
                    true,
                    run.handle
                        .lock()
                        .unwrap_or_else(|held| held.into_inner())
                        .url()
                        .is_some(),
                ),
                None => (false, false),
            };
            let failed = !signing_in && guard.failed.contains(key);
            SignInView {
                can_sign_in: true,
                uses_terminal: false,
                signing_in,
                url_ready,
                failed,
                terminal_fallback,
            }
        }
        Strategy::Terminal(_) => SignInView {
            can_sign_in: true,
            uses_terminal: true,
            signing_in: false,
            url_ready: false,
            failed: false,
            terminal_fallback: true,
        },
    }
}

/// Start signing in to `key` using the best local flow for that CLI.
pub(crate) fn start(key: &str) -> StartResult {
    let Some(strat) = strategy(key) else {
        return StartResult::Unavailable;
    };
    #[cfg(test)]
    {
        if matches!(strat, Strategy::Terminal(_)) {
            return StartResult::NeedsTerminal;
        }
        let mut guard = shared();
        let entry = guard.test_states.entry(key.to_owned()).or_default();
        entry.signing_in = true;
        entry.failed = false;
        entry.started += 1;
        drop(guard);
        bump();
        return StartResult::StartedInBackground;
    }
    #[cfg(not(test))]
    match strat {
        Strategy::ManagedAccount => {
            if crate::agent_accounts::active_sign_in_for(key).is_some() {
                return StartResult::StartedInBackground;
            }
            let started = match crate::agent_accounts::active_needs_sign_in_id(key) {
                Some(id) => crate::agent_accounts::sign_in_again(&id),
                None => crate::agent_accounts::add_and_activate(key),
            };
            if started {
                StartResult::StartedInBackground
            } else {
                StartResult::Unavailable
            }
        }
        Strategy::BrowserOAuth(argv) => {
            {
                let mut guard = shared();
                if guard.running.contains_key(key) {
                    return StartResult::StartedInBackground;
                }
                guard.failed.remove(key);
            }
            if spawn_browser_oauth(key, argv) {
                StartResult::StartedInBackground
            } else {
                let mut guard = shared();
                guard.failed.insert(key.to_owned());
                drop(guard);
                bump();
                if sign_in_command(key).is_some() {
                    StartResult::NeedsTerminal
                } else {
                    StartResult::Unavailable
                }
            }
        }
        Strategy::Terminal(_) => StartResult::NeedsTerminal,
    }
}

/// Open the captured sign-in URL for `key` in the user's browser.
pub(crate) fn open_page(key: &str) -> bool {
    #[cfg(test)]
    {
        let mut guard = shared();
        if let Some(state) = guard.test_states.get_mut(key)
            && state.signing_in
            && state.url.is_some()
        {
            state.opened += 1;
            return true;
        }
        return false;
    }
    #[cfg(not(test))]
    match strategy(key) {
        Some(Strategy::ManagedAccount) => {
            let Some((id, true)) = crate::agent_accounts::active_sign_in_for(key) else {
                return false;
            };
            crate::agent_accounts::open_sign_in_page(&id);
            true
        }
        Some(Strategy::BrowserOAuth(_)) => {
            let url = shared().running.get(key).and_then(|run| {
                run.handle
                    .lock()
                    .unwrap_or_else(|held| held.into_inner())
                    .url()
            });
            let Some(url) = url else {
                return false;
            };
            let _ = std::thread::Builder::new()
                .name("koru-open-agent-sign-in".into())
                .spawn(move || {
                    let _ = koru_window::open_uri(&url);
                });
            true
        }
        _ => false,
    }
}

/// Cancel an active background sign-in for `key`.
pub(crate) fn cancel(key: &str) -> bool {
    #[cfg(test)]
    {
        let mut guard = shared();
        if let Some(state) = guard.test_states.get_mut(key)
            && state.signing_in
        {
            state.signing_in = false;
            state.url = None;
            state.failed = false;
            state.cancelled += 1;
            drop(guard);
            bump();
            return true;
        }
        return false;
    }
    #[cfg(not(test))]
    match strategy(key) {
        Some(Strategy::ManagedAccount) => {
            let Some((id, _)) = crate::agent_accounts::active_sign_in_for(key) else {
                return false;
            };
            crate::agent_accounts::cancel_sign_in(&id);
            true
        }
        Some(Strategy::BrowserOAuth(_)) => {
            let run = shared()
                .running
                .get(key)
                .map(|run| (Arc::clone(&run.handle), Arc::clone(&run.cancelled)));
            let Some((handle, cancelled)) = run else {
                return false;
            };
            cancelled.store(true, Ordering::Release);
            handle
                .lock()
                .unwrap_or_else(|held| held.into_inner())
                .cancel();
            true
        }
        _ => false,
    }
}

/// Clear a remembered sign-in failure for `key` (for example once the provider
/// becomes ready or the user switches to the terminal fallback).
pub(crate) fn clear_failed(key: &str) {
    let mut guard = shared();
    #[cfg_attr(not(test), allow(unused_mut))]
    let mut changed = guard.failed.remove(key);
    #[cfg(test)]
    if let Some(state) = guard.test_states.get_mut(key)
        && state.failed
    {
        state.failed = false;
        changed = true;
    }
    drop(guard);
    if changed {
        bump();
    }
}

/// Agent keys whose background sign-in ended and need a readiness re-probe.
pub(crate) fn take_provider_refreshes() -> Vec<String> {
    shared().needs_provider_refresh.drain().collect()
}

#[cfg(not(test))]
fn spawn_browser_oauth(key: &str, argv: &'static [&'static str]) -> bool {
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    let Some((&program, args)) = argv.split_first() else {
        return false;
    };
    let resolved = koru_session_profiles::resolve_executable(program)
        .map(PathBuf::into_os_string)
        .unwrap_or_else(|| program.into());
    let mut command = Command::new(resolved);
    koru_session_profiles::with_effective_path(&mut command);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    }
    let handle = match koru_agent_accounts::SignIn::spawn(command) {
        Ok(signin) => Arc::new(Mutex::new(signin)),
        Err(error) => {
            tracing::warn!(target: "koru::agent_sign_in", %error, key, "background browser sign-in did not start");
            return false;
        }
    };
    let cancelled = Arc::new(AtomicBool::new(false));
    {
        let mut guard = shared();
        guard.running.insert(
            key.to_owned(),
            RunningSignIn {
                handle: Arc::clone(&handle),
                cancelled: Arc::clone(&cancelled),
            },
        );
    }
    tracing::info!(target: "koru::agent_sign_in", key, "local agent sign-in started in browser");
    bump();
    let key = key.to_owned();
    let _ = std::thread::Builder::new()
        .name(format!("koru-agent-sign-in-{key}"))
        .spawn(move || {
            let mut seen_url = false;
            let succeeded = loop {
                let (finished, has_url) = {
                    let mut guard = handle.lock().unwrap_or_else(|held| held.into_inner());
                    (guard.try_finish(), guard.url().is_some())
                };
                if has_url && !seen_url {
                    seen_url = true;
                    bump();
                }
                if let Some(ok) = finished {
                    break ok;
                }
                std::thread::sleep(Duration::from_millis(250));
            };
            let was_cancelled = cancelled.load(Ordering::Acquire);
            {
                let mut guard = shared();
                guard.running.remove(&key);
                if was_cancelled || succeeded {
                    guard.failed.remove(&key);
                } else {
                    guard.failed.insert(key.clone());
                }
                // Always re-probe once the sign-in process exits: even a CLI
                // that exited non-zero after saving credentials will clear.
                guard.needs_provider_refresh.insert(key.clone());
            }
            tracing::info!(
                target: "koru::agent_sign_in",
                key,
                succeeded,
                cancelled = was_cancelled,
                "local agent sign-in finished"
            );
            bump();
        });
    true
}

#[cfg(test)]
pub(crate) fn set_test_state(key: &str, state: Option<TestState>) {
    let mut guard = shared();
    match state {
        Some(state) => {
            guard.test_states.insert(key.to_owned(), state);
        }
        None => {
            guard.test_states.remove(key);
        }
    }
    drop(guard);
    bump();
}

#[cfg(test)]
pub(crate) fn test_state(key: &str) -> Option<TestState> {
    shared().test_states.get(key).cloned()
}

#[cfg(test)]
pub(crate) fn queue_test_refresh(key: &str) {
    shared().needs_provider_refresh.insert(key.to_owned());
    bump();
}

#[cfg(test)]
mod tests;
