// SPDX-License-Identifier: MPL-2.0

//! Windows operator preview. Preparing a runtime does not change Bot ownership.
pub(super) mod billing;
pub(super) mod grok;
mod pod_names;
mod signin;
mod timeline;
use super::{Instant, MainView, ToastPayload};
use crate::cloud_desktop::routes::Routes;
use koru_ai_core::bots::{Bot, BotLifecycle};
pub(super) use signin::Progress;
use signin::SignIn;

pub(super) fn can_move(provider: &str) -> bool {
    crate::bots::cloud_provider(provider)
}

pub(super) fn runtime(provider: &str) -> Option<&str> {
    match provider.strip_prefix("agent-")? {
        id @ ("codex" | "claude" | "opencode" | "grok" | "antigravity" | "kimi" | "devin") => {
            Some(id)
        }
        _ => None,
    }
}

/// A local setup selector only. Never include chat history, prompts, credentials,
/// working folders, file names or other free text in the terminal arguments.
pub(super) fn request(bot: &Bot) -> Result<String, &'static str> {
    // First use permanently fixes the working folder (folder_frozen_at_ms).
    // Setup neither reads nor moves it. Only an outstanding lock is pending.
    if bot.lifecycle != BotLifecycle::Active
        || bot.open_operation.is_some()
        || bot.pending_change.is_some()
        || bot.folder_lock_request.is_some()
        || bot.held_by.is_some()
    {
        return Err("Finish the pending Bot change before cloud setup.");
    }
    let model = &bot.config.model;
    let kind = runtime(model.provider.as_str())
        .ok_or("This Bot's runtime is unavailable in the preview.")?;
    let id = &model.requested_model;
    if !valid_model_id(kind, id) {
        return Err("Choose a supported model in Bot settings first.");
    }
    let ids = [
        bot.user_scope.as_uuid(),
        bot.owner_device.as_uuid(),
        bot.home_workspace.as_uuid(),
        bot.id.as_uuid(),
    ];
    if ids.iter().any(|id| id.is_nil()) {
        return Err("Bot identity unavailable.");
    }
    let scope = ids.map(|id| id.simple().to_string()).join("");
    let model: String = id.bytes().map(|b| format!("{b:02x}")).collect();
    Ok(format!("v1.{scope}.{kind}.{model}"))
}

fn valid_model_id(kind: &str, id: &str) -> bool {
    let base = if kind == "claude" {
        id.strip_suffix("[1m]").unwrap_or(id)
    } else {
        id
    };
    !base.is_empty()
        && id.len() <= 230
        && base
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:+@".contains(&b))
}

impl MainView {
    pub(super) fn open_cloud_setup(&mut self, request: Result<String, &'static str>) -> bool {
        let reason = request
            .err()
            .unwrap_or("Choose Move to cloud to connect this bot.");
        self.toast = Some((
            koru_ui::Toast::new(reason.into(), None, Instant::now()),
            ToastPayload::None,
        ));
        true
    }
}

/// Bind the selected model and the exact Bot revision to the move consent.
pub(super) fn check_request(
    bot: &Bot,
    profile: uuid::Uuid,
    workspace: uuid::Uuid,
) -> Result<String, &'static str> {
    if profile.is_nil() || workspace != bot.home_workspace.as_uuid() {
        return Err("Open the bot’s home workspace to move it.");
    }
    let selection = request(bot)?;
    let mut digest = blake3::Hasher::new_derive_key("Koru local destination selection v1");
    digest.update(&bot.revision.to_le_bytes());
    digest.update(&bot.policy_revision.to_le_bytes());
    digest.update(selection.as_bytes());
    let mut parts = selection.split('.');
    let scope = parts.nth(1).unwrap();
    let kind = parts.next().unwrap();
    Ok(format!(
        "p1.{scope}{}.{kind}.{}",
        profile.simple(),
        digest.finalize().to_hex()
    ))
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Stage {
    WaitingIdle,
    SwitchingMode,
    ModeChanged,
    ModeRestored,
    ModeFailed,
    Inspect,
    ChatStarting,
    ChatReady,
    ChatStopped,
    ChatFailed,
    ProviderStartFailed,
    ModelFailed,
    ModelTimeout,
    ChatHeld,
    ChatUnavailable,
    IntegrationUnavailable,
    ChatClosing,
    Opening,
    Opened,
    ViewerFailed,
    ChatWorking,
    SigningIn,
    Cancelled,
    Expired,
    SignedIn,
    Allocate,
    Busy,
    Failed,
}

impl Stage {
    fn failure_for_start(self) -> Self {
        match self {
            Self::Opening => Self::ViewerFailed,
            Self::WaitingIdle => Self::ModeFailed,
            Self::ChatClosing => Self::ChatWorking,
            _ => Self::ChatFailed,
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::WaitingIdle => "Waiting for chat and Routines to finish…",
            Self::SwitchingMode => "Restarting this bot on its cloud computer…",
            Self::ModeChanged => "Cloud mode changed.",
            Self::ModeRestored => {
                "The new mode was unavailable. Your bot is back in its previous mode."
            }
            Self::ModeFailed => {
                "Couldn’t confirm the switch. Check this bot’s cloud connection and try again when it’s idle."
            }
            Self::Opening => "Opening the Bot’s computer…",
            Self::Opened => "You have control. Closing the viewer keeps the VM running.",
            Self::ViewerFailed => {
                "Could not open the computer. Check for an existing viewer or an interrupted VM."
            }
            Self::ChatClosing => "Ending the VM session. Wait for Windows before sending…",
            Self::ChatWorking => "Could not move local yet. Finish any active reply and try again.",
            Self::SigningIn => "Checking sign-in on your bot’s cloud computer…",
            Self::Expired => "Sign-in expired. Try the move again.",
            Self::Cancelled => "Sign-in canceled. Your bot stayed on this computer.",
            Self::SignedIn => "Signed in. Checking the move…",
            Self::ChatStarting => "Starting your bot. Finish any tool sign-in in your browser.",
            Self::ChatReady => "Your bot is running in the cloud.",
            Self::ChatStopped => "Your bot is back on this computer.",
            Self::ChatFailed => {
                "Could not start cloud chat. Check the local cloud service and try again."
            }
            Self::ProviderStartFailed => {
                "Your bot stayed on this device. The cloud session couldn’t start. Try moving again."
            }
            Self::ModelFailed => {
                "Your bot stayed on this device. The selected model couldn’t start in the cloud. Choose another model in this chat, then try moving again."
            }
            Self::ModelTimeout => {
                "Your bot stayed on this device. The cloud agent timed out while checking the model. Try moving again."
            }
            Self::IntegrationUnavailable => {
                "Couldn’t connect all selected tools. Your bot stayed here. Check the connections or choose fewer tools."
            }
            Self::ChatUnavailable => {
                "Koru couldn’t open a cloud session for this workspace. Your bot stayed on this device."
            }
            Self::ChatHeld => {
                "VM session interrupted. Check the last reply before restoring local chat."
            }
            Self::Inspect => "Checking the conversation and Routines…",
            Self::Allocate => "Reserving your bot’s computer…",
            Self::Busy => "That computer is in use. Move its bot local before trying again.",
            Self::Failed => "Cloud test did not finish. Your Bot stays here.",
        }
    }

    fn running(self) -> bool {
        matches!(
            self,
            Self::ChatStarting
                | Self::Inspect
                | Self::Allocate
                | Self::SigningIn
                | Self::WaitingIdle
                | Self::SwitchingMode
        )
    }
}

// Only fixed progress events may reach the UI.
fn is_chat(request: &str) -> bool {
    matches!(
        request.split_once('.'),
        Some(("m1" | "a1" | "s1" | "r1" | "c1" | "d1" | "l1", _))
    )
}

fn selected_bot(selector: &str) -> Option<uuid::Uuid> {
    let id = if let Some(s) = selector
        .strip_prefix("m1.")
        .or_else(|| selector.strip_prefix("a1."))
        .or_else(|| selector.strip_prefix("s1."))
    {
        s.split('.').nth(1)?.get(96..128)?
    } else {
        selector
            .strip_prefix("r1.")
            .or_else(|| selector.strip_prefix("d1."))
            .or_else(|| selector.strip_prefix("l1."))
            .or_else(|| selector.strip_prefix("c1."))?
    };
    uuid::Uuid::parse_str(id).ok().filter(|id| !id.is_nil())
}

// Parse the approved selector again before both startup and sign-in. A
// refresh cannot change the destination or substitute a sibling's thread.
struct MoveSelection<'a> {
    target: &'a str,
    payload: &'a str,
    thread: uuid::Uuid,
    scope: &'a str,
    provider: &'a str,
    model: &'a str,
}

impl<'a> MoveSelection<'a> {
    fn parse(selector: &'a str) -> Option<Self> {
        let base = selector
            .split_once(".tools-")
            .map_or(selector, |(base, _)| base);
        let (target, payload) = base.split_once('.')?;
        let payload = if target == "s1" {
            payload.strip_suffix(".light").unwrap_or(payload)
        } else {
            payload
        };
        let fields = payload.split('.').collect::<Vec<_>>();
        let [thread, scope, provider, model, digest, head, "0"] = fields.as_slice() else {
            return None;
        };
        let hex = |s: &str| {
            s.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        };
        if !matches!(target, "m1" | "a1" | "s1")
            || !matches!(
                *provider,
                "codex" | "claude" | "grok" | "opencode" | "antigravity"
            )
            || (matches!(*provider, "opencode" | "antigravity") && target != "s1")
            || scope.len() != 160
            || !hex(scope)
            || thread.len() != 32
            || !hex(thread)
            || digest.len() != 64
            || !hex(digest)
            || head.parse::<u64>().is_err()
            || !(2..=460).contains(&model.len())
            || model.len() % 2 != 0
            || !hex(model)
        {
            return None;
        }
        Some(Self {
            target,
            payload,
            thread: uuid::Uuid::parse_str(thread).ok()?,
            scope,
            provider,
            model,
        })
    }

    // Use the approved chat selection, never a model name from the remote helper.
    fn model_name(&self) -> Option<String> {
        let bytes = (0..self.model.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(self.model.get(i..i + 2)?, 16).ok())
            .collect::<Option<Vec<_>>>()?;
        let id = String::from_utf8(bytes).ok()?;
        (id != "default" && valid_model_id(self.provider, &id)).then_some(id)
    }

    fn admitted(&self, routes: &Routes) -> bool {
        let Ok(bot) = uuid::Uuid::parse_str(&self.scope[96..128]) else {
            return false;
        };
        let Ok(owner) = uuid::Uuid::parse_str(&self.scope[..32]) else {
            return false;
        };
        (!matches!(self.provider, "opencode" | "antigravity") || routes.account_pod())
            && routes.allows_move(bot, self.target)
            && routes.accepts_identity(owner, self.thread)
    }

    fn signin(&self) -> (&'static str, String) {
        if self.target == "s1" {
            ("signin-shared", format!("m1.{}", self.payload))
        } else {
            (
                if self.target == "a1" {
                    "signin-host"
                } else {
                    "signin"
                },
                format!("v1.{}.{}.{}", &self.scope[..128], self.provider, self.model),
            )
        }
    }
}

fn chat_progress(
    reader: impl std::io::BufRead,
    returning: bool,
    send: &mut impl FnMut(Stage),
) -> std::io::Result<Stage> {
    let mut stage = Stage::Allocate;
    for line in reader.lines() {
        stage = match (stage, line?.as_str()) {
            (Stage::Allocate, "waiting") if !returning => Stage::WaitingIdle,
            (Stage::WaitingIdle, "switching") => Stage::SwitchingMode,
            (Stage::SwitchingMode, "switched") => Stage::ModeChanged,
            (Stage::SwitchingMode, "restored") => Stage::ModeRestored,
            (Stage::Allocate, "opened") if !returning => Stage::Opened,
            (Stage::Allocate, "starting") if !returning => Stage::ChatStarting,
            (Stage::ChatStarting, "ready") => Stage::ChatReady,
            (Stage::ChatReady, "local") => Stage::ChatStopped,
            (Stage::Allocate, "local") if returning => Stage::ChatStopped,
            (Stage::Allocate, "closing") if returning => Stage::ChatClosing,
            (Stage::ChatStarting, "unavailable") => Stage::ChatUnavailable,
            (Stage::ChatStarting, "provider-start") => Stage::ProviderStartFailed,
            (Stage::ChatStarting, "model-failed") => Stage::ModelFailed,
            (Stage::ChatStarting, "model-timeout") => Stage::ModelTimeout,
            (Stage::ChatStarting, "integration") => Stage::IntegrationUnavailable,
            (Stage::ChatStarting, "busy") => Stage::Busy,
            (Stage::Allocate | Stage::ChatStarting | Stage::ChatReady, "held") => Stage::ChatHeld,
            _ => Stage::Failed,
        };
        if stage.running() {
            send(stage)
        }
    }
    Ok(stage)
}

#[cfg(not(test))]
fn run_check(selector: String, mut send: impl FnMut(Stage)) -> std::io::Result<Stage> {
    use std::{
        env, io,
        os::windows::process::CommandExt,
        path::PathBuf,
        process::{Command, Stdio},
    };
    let returning = selector.starts_with("r1.");
    let viewing = selector.starts_with("c1.");
    let switching = selector.starts_with("l1.") || selector.starts_with("d1.");
    let light = selector.starts_with("l1.");
    if switching
        && !selected_bot(&selector)
            .is_some_and(|bot| Routes::read().is_ok_and(|routes| routes.can_switch(bot, light)))
    {
        return Ok(Stage::ModeFailed);
    }
    if !returning
        && !viewing
        && !switching
        && !MoveSelection::parse(&selector)
            .is_some_and(|m| Routes::read().is_ok_and(|routes| m.admitted(&routes)))
    {
        return Ok(Stage::Busy);
    }
    if returning
        && !selected_bot(&selector)
            .is_some_and(|bot| Routes::read().is_ok_and(|routes| routes.can_return(bot)))
    {
        return Ok(Stage::ChatWorking);
    }
    if viewing
        && !selected_bot(&selector)
            .is_some_and(|bot| Routes::read().is_ok_and(|routes| routes.can_view(bot)))
    {
        return Ok(Stage::ViewerFailed);
    }
    let helper = env::current_exe()?.with_file_name("koru-cloud-prepare.ps1");
    let system = env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    let mut child = Command::new(system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(helper)
        .arg("-Request")
        .arg(&selector)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn()?;
    // Bound both the pipe read and the wait for PowerShell. A timed-out
    // bridge cannot vouch for shutdown. The host keeps its own guest lock.
    let deadline = Instant::now()
        + std::time::Duration::from_secs(if switching {
            720
        } else if returning {
            // Includes a bounded Routine export before the shutdown receipt.
            190
        } else {
            340
        });
    let stdout = child.stdout.take().unwrap();
    let (events, incoming) = std::sync::mpsc::channel();
    let reader = std::thread::Builder::new()
        .name("cloud-progress".into())
        .spawn(move || {
            let mut publish = |stage| {
                let _ = events.send(Some(stage));
            };
            let reader = io::BufReader::new(stdout);
            let result = chat_progress(reader, returning, &mut publish);
            let _ = events.send(None);
            result
        });
    let Ok(reader) = reader else {
        let _ = child.kill();
        let _ = child.wait();
        return Ok(Stage::Failed);
    };
    loop {
        match incoming.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Some(stage)) => send(stage),
            Ok(None) => break,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(Stage::Failed);
            }
        }
    }
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(Stage::Failed);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let result = reader.join().unwrap_or(Ok(Stage::Failed))?;
    if switching {
        return Ok(match result {
            Stage::ModeChanged
                if status.success()
                    && selected_bot(&selector).is_some_and(|bot| {
                        Routes::read().is_ok_and(|routes| routes.switch_target(bot) == Some(!light))
                    }) =>
            {
                Stage::ModeChanged
            }
            Stage::ModeRestored if status.code() == Some(75) => Stage::ModeRestored,
            _ => Stage::ModeFailed,
        });
    }
    Ok(match result {
        Stage::ChatReady if status.success() && !viewing && !returning => Stage::ChatReady,
        Stage::Opened if status.success() && viewing => Stage::Opened,
        Stage::ChatStopped if status.success() && !viewing => Stage::ChatStopped,
        Stage::ChatClosing if status.success() && returning => Stage::ChatClosing,
        Stage::ChatUnavailable if status.code() == Some(3) => Stage::ChatUnavailable,
        Stage::ProviderStartFailed | Stage::ModelFailed | Stage::ModelTimeout
            if status.code() == Some(7) =>
        {
            result
        }
        Stage::IntegrationUnavailable if status.code() == Some(6) => Stage::IntegrationUnavailable,
        Stage::ChatHeld => Stage::ChatHeld,
        Stage::Busy if status.code() == Some(75) => Stage::Busy,
        _ => Stage::Failed,
    })
}

pub(super) enum Check {
    Billing(billing::Pending),
    Startup {
        receiver: std::sync::mpsc::Receiver<Progress>,
        signin: Option<SignIn>,
        resume: Option<(u64, String)>,
        bot: Option<uuid::Uuid>,
    },
    Grok(grok::Pending),
}

pub(super) struct Watch {
    // Targeted session display data only. Never place this in a route or ticket.
    sync_email: Option<((u64, String), String)>,
    billing: Option<billing::Sandbox>,
    attempts: std::collections::BTreeMap<uuid::Uuid, uuid::Uuid>,
    // Keep each outstanding confirmation tied to the account that opened it.
    move_accounts: std::collections::BTreeMap<uuid::Uuid, (u64, String)>,
    moves: std::collections::BTreeMap<uuid::Uuid, SharedMove>,
    timeline: timeline::Moves,
    changes: std::sync::mpsc::Receiver<Routes>,
    pub(super) routes: Routes,
    ready: bool,
    _live: std::sync::Arc<()>,
}

// Each shared move owns its response channel. Only the question currently
// on screen can consume a browser click or a pasted sign-in code.
struct SharedMove {
    receiver: std::sync::mpsc::Receiver<Progress>,
    signin: Option<SignIn>,
    stage: Stage,
    approved: Box<Bot>,
    tab: u64,
    selector: String,
}

// Writers can still hold a ticket exclusively after the final notification.
// Retry these short races off the event thread. Never poll a healthy folder.
fn rescan(
    mut read: impl FnMut() -> std::io::Result<Routes>,
    mut pause: impl FnMut(std::time::Duration),
) -> Option<Routes> {
    let mut last = read().ok();
    for ms in [50, 150, 500, 1000] {
        if last.as_ref().is_some_and(|r| !r.needs_retry()) {
            break;
        }
        pause(std::time::Duration::from_millis(ms));
        if let Ok(current) = read() {
            last = Some(current);
        }
    }
    last
}

// A second move of an unchanged conversation must not reuse a drained
// placement. Keep consent validation on the original, unsalted selection.
fn pool_selection(selector: &str, attempt: uuid::Uuid) -> Option<String> {
    let selection = MoveSelection::parse(selector)?;
    if selection.target != "s1" || attempt.is_nil() {
        return None;
    }
    let digest = selection.payload.split('.').nth(4)?;
    let mut hash = blake3::Hasher::new_derive_key("Koru confirmed cloud move v1");
    hash.update(attempt.as_bytes());
    hash.update(selector.as_bytes());
    let start = selector
        .split('.')
        .take(5)
        .map(|s| s.len() + 1)
        .sum::<usize>();
    let mut bound = selector.to_owned();
    bound.replace_range(
        start..start + digest.len(),
        hash.finalize().to_hex().as_str(),
    );
    Some(bound)
}

#[derive(Default)]
struct Rejoins(std::collections::BTreeMap<uuid::Uuid, (Instant, usize)>);

impl Rejoins {
    fn due(&mut self, bot: uuid::Uuid, now: Instant) -> bool {
        let (next, n) = self.0.entry(bot).or_insert((now, 0));
        if now < *next {
            return false;
        }
        // A Pod can take longer than the initial retry window to recover.
        // Stagger the long tail across Bots without resetting on rescans.
        let delay = match [5, 20, 60, 120].get(*n) {
            Some(&delay) => {
                *n += 1;
                delay
            }
            None => 240 + (bot.as_u128() % 61) as u64,
        };
        *next = now + std::time::Duration::from_secs(delay);
        true
    }
}

impl Watch {
    pub(super) fn start(agent: Option<&crate::agent::AgentLink>) -> Self {
        let (send, changes) = std::sync::mpsc::channel();
        let live = std::sync::Arc::new(());
        if let Some(agent) = agent.filter(|_| !cfg!(test)) {
            let open = std::sync::Arc::downgrade(&live);
            let agent = agent.clone();
            let _ = std::thread::Builder::new()
                .name("bot-placement".into())
                .spawn(move || {
                    use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
                    use windows::Win32::Storage::FileSystem::{
                        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
                        FindCloseChangeNotification, FindFirstChangeNotificationW,
                        FindNextChangeNotification,
                    };
                    use windows::Win32::System::Threading::WaitForSingleObject;
                    let Ok(exe) = std::env::current_exe() else {
                        return;
                    };
                    let Some(dir) = exe.parent() else { return };
                    let path = windows::core::HSTRING::from(dir.as_os_str());
                    // Register notifications before the first scan so a ticket
                    // replaced during startup is observed on the next pass.
                    // SAFETY: this worker owns the handle until the final close.
                    let subscribe = || unsafe {
                        FindFirstChangeNotificationW(
                            &path,
                            false,
                            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
                        )
                    };
                    let mut handle = subscribe();
                    let mut seen: Option<Routes> = None;
                    let mut retries = Rejoins::default();
                    let mut names = pod_names::PodNames::default();
                    let mut helpers =
                        std::collections::BTreeMap::<uuid::Uuid, std::process::Child>::new();
                    let mut check = true;
                    while open.strong_count() > 0 {
                        let next = if check {
                            let next = rescan(Routes::read, std::thread::sleep);
                            check = next.is_none();
                            next
                        } else {
                            seen.clone()
                        };
                        if let Some(mut routes) = next {
                            routes.refresh_listeners();
                            // A successful helper becomes the resident carrier. Never
                            // terminate it on a rescan or overlap a slow reconnect.
                            helpers.retain(|_, child| matches!(child.try_wait(), Ok(None)));
                            retries.0.retain(|id, _| routes.needs_rejoin(*id));
                            let account = agent.account_state();
                            if account.stage == koru_agent_wire::AccountStage::SignedIn {
                                for bot in routes.ids().filter(|id| routes.needs_rejoin(*id)) {
                                    if helpers.contains_key(&bot)
                                        || !retries.due(bot, Instant::now())
                                    {
                                        continue;
                                    }
                                    // The companion holds the exclusive Bot lock. It can
                                    // only attach using the original handoff and ticket.
                                    use std::{
                                        os::windows::process::CommandExt,
                                        process::{Command, Stdio},
                                    };
                                    if let Ok(child) = Command::new("python")
                                        .args(["-I", "-B", "-u"])
                                        .arg(dir.join("route.py"))
                                        .arg("--rejoin-pool")
                                        .arg(bot.simple().to_string())
                                        .creation_flags(0x08000000)
                                        .stdin(Stdio::null())
                                        .stdout(Stdio::null())
                                        .stderr(Stdio::null())
                                        .spawn()
                                    {
                                        helpers.insert(bot, child);
                                    }
                                }
                            } else {
                                retries.0.clear();
                            }
                            routes.set_rejoining(retries.0.keys().copied());
                            names.refresh(&mut routes, &account);
                            if seen.as_ref() != Some(&routes) {
                                if send.send(routes.clone()).is_err() {
                                    break;
                                }
                                agent.wake_loop();
                                seen = Some(routes);
                            }
                        }
                        if let Ok(active) = &handle {
                            match unsafe { WaitForSingleObject(*active, 5000) } {
                                WAIT_TIMEOUT => continue,
                                WAIT_OBJECT_0
                                    if unsafe { FindNextChangeNotification(*active) }.is_ok() =>
                                {
                                    check = true;
                                    continue;
                                }
                                _ => {
                                    let _ = unsafe { FindCloseChangeNotification(*active) };
                                }
                            }
                        }
                        // Losing the notification subscription must not freeze
                        // the placement snapshot for the rest of this session.
                        std::thread::sleep(std::time::Duration::from_secs(5));
                        handle = subscribe();
                        check = true;
                    }
                    if let Ok(handle) = handle {
                        let _ = unsafe { FindCloseChangeNotification(handle) };
                    }
                });
        }
        Self {
            changes,
            billing: billing::Sandbox::configured(),
            moves: Default::default(),
            move_accounts: Default::default(),
            sync_email: None,
            attempts: Default::default(),
            timeline: Default::default(),
            routes: Routes::default(),
            ready: cfg!(test) || agent.is_none(),
            _live: live,
        }
    }
}

impl MainView {
    pub(super) fn maintain_cloud_placement(&mut self) -> bool {
        let Some(next) = self.cloud_watch.changes.try_iter().last() else {
            return false;
        };
        self.cloud_watch.ready = true;
        let changed = self.cloud_watch.routes.changed(&next);
        let queues = next
            .ids()
            .filter_map(|id| {
                let pending = next.pod_queue(id, &self.account_state)?;
                Some((koru_ai_core::bots::BotId::from_uuid(id), pending))
            })
            .collect();
        self.explore.bots_mut().set_cloud_queues(queues);
        self.cloud_watch.routes = next;
        self.cloud_watch.reconcile_returns();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let super::TabView::Bot(view) = &mut tab.view
                    && let Some(bot) = view.bot()
                    && changed.contains(&bot.as_uuid())
                {
                    if let Some(chat) = view.conversation_mut() {
                        chat.bot_connection_changed(bot);
                    }
                    view.routines.bot_changed();
                }
            }
        }
        true
    }

    fn move_account(&self) -> Option<(u64, String)> {
        let account = &self.account_state;
        if account.stage != koru_agent_wire::AccountStage::SignedIn {
            return None;
        }
        let id = account
            .active_account_id
            .as_ref()
            .filter(|s| !s.is_empty())?;
        Some((account.active_scope, id.clone()))
    }

    pub(super) fn authorize_cloud_move(&mut self, bot: uuid::Uuid) -> bool {
        if let Some(account) = self.move_account() {
            if self.sync_email().is_none() {
                self.ask_pane(koru_workspace_host::PaneRequest::AccountOwned {
                    owner_scope: account.0,
                    command: koru_agent_wire::AccountCommand::InspectAccountSession,
                });
            }
            self.cloud_watch.move_accounts.insert(bot, account);
            return true;
        }
        self.cloud_watch.move_accounts.remove(&bot);
        self.cloud_choice_signed_in()
    }

    fn sync_email(&self) -> Option<&str> {
        let (owner, email) = self.cloud_watch.sync_email.as_ref()?;
        (self.move_account().as_ref() == Some(owner)).then_some(email)
    }

    pub(super) fn clear_move_identity(&mut self) {
        self.cloud_watch.sync_email = None;
        self.cloud_watch.move_accounts.clear();
        if matches!(self.confirm,Some((_, super::trash::ConfirmSubject::SendGrokTest{ref selection,..})) if !selection.starts_with("r1."))
        {
            self.confirm = None;
        }
    }

    pub(super) fn note_move_identity(&mut self, scope: u64, email: &str) -> bool {
        let Some(owner) = self.move_account().filter(|(s, _)| *s == scope) else {
            return false;
        };
        if email.trim().is_empty() || email.chars().any(char::is_control) {
            return false;
        }
        self.cloud_watch.sync_email = Some((owner.clone(), email.to_owned()));
        if let Some((dialog, super::trash::ConfirmSubject::SendGrokTest { bot, .. })) =
            &mut self.confirm
            && self.cloud_watch.move_accounts.get(&bot.as_uuid()) == Some(&owner)
        {
            dialog.update_detail(0, email.to_owned());
            return true;
        }
        false
    }

    pub(super) fn cloud_choice_signed_in(&mut self) -> bool {
        use crate::cloud_desktop::words::{self, word};
        if self.move_account().is_some() {
            return true;
        }
        if self.confirm.is_none() {
            use koru_agent_wire::AccountStage;
            let (title, body, action) = match self.account_state.stage {
                AccountStage::Restoring | AccountStage::Refreshing | AccountStage::Unavailable => (
                    "Check your Koru Cloud connection",
                    "Koru couldn’t verify your account yet. Your bot will stay on this computer.",
                    "Cloud settings",
                ),
                _ => (
                    word(&words::SETUP),
                    word(&words::SETUP_BODY),
                    word(&words::OPEN_SYNC),
                ),
            };
            self.confirm = Some((
                koru_ui::Confirm::asking(
                    title,
                    body,
                    action,
                    koru_i18n::t(crate::format::lang(), koru_i18n::Key::RunCancelAction),
                )
                .declaring_no_default(),
                super::trash::ConfirmSubject::SignInForCloudMove,
            ));
        }
        false
    }

    pub(super) fn chat_connected(&self, id: uuid::Uuid) -> bool {
        self.cloud_watch.routes.contains(id)
    }

    pub(super) fn chat_move_action(&self, id: uuid::Uuid) -> super::MenuAction {
        if self.chat_connected(id) {
            super::MenuAction::MoveLocal
        } else {
            super::MenuAction::RouteGrokChat
        }
    }

    pub(super) fn chat_move_enabled(&self, bot: uuid::Uuid, action: super::MenuAction) -> bool {
        self.cloud_check.is_none()
            && !self.cloud_watch.moves.contains_key(&bot)
            && !self
                .cloud_watch
                .timeline
                .bots
                .get(&bot)
                .is_some_and(|h| h.ui.progress.is_some())
            && match action {
                super::MenuAction::RouteLocalVm => {
                    let routes = &self.cloud_watch.routes;
                    self.cloud_watch.ready
                        && self.cloud_watch.moves.is_empty()
                        && routes.hosted_prefix().is_some()
                        && !routes.selected(bot)
                        && routes.allows_move(bot, "m1")
                }
                super::MenuAction::RouteGrokChat => {
                    self.cloud_watch.ready
                        && if self.cloud_watch.moves.is_empty() {
                            self.cloud_watch.routes.can_move(bot)
                        } else {
                            self.shared_slot_available(bot)
                        }
                }
                super::MenuAction::MoveLocal => self.cloud_watch.routes.can_return(bot),
                super::MenuAction::SwitchCloudMode { light } => {
                    self.cloud_watch.routes.can_switch(bot, light)
                }
                super::MenuAction::ControlCloud => self.cloud_watch.routes.can_view(bot),
                _ => false,
            }
    }

    fn shared_slot_available(&self, bot: uuid::Uuid) -> bool {
        let watch = &self.cloud_watch;
        let pending = watch
            .moves
            .keys()
            .filter(|id| !watch.routes.contains(**id))
            .count();
        watch.routes.allows_shared(bot, pending)
    }

    pub(super) fn cloud_menu_refusal(
        &self,
        bot: uuid::Uuid,
        provider: &str,
    ) -> Option<&'static str> {
        let placed = self.chat_connected(bot);
        if self.cloud_watch.routes.reconnecting(bot) {
            return Some(crate::cloud_desktop::words::word(
                &crate::cloud_desktop::words::RECONNECTING,
            ));
        }
        if self.cloud_watch.routes.disconnected(bot) && !self.cloud_watch.routes.return_ready(bot) {
            return Some(
                "The cloud connection was interrupted. This bot’s slot is still reserved.",
            );
        }
        if let Some(job) = self.cloud_watch.moves.get(&bot) {
            return Some(job.stage.text());
        }
        if !placed && !can_move(provider) {
            return Some("This provider does not yet support moving to a Pod.");
        }
        if self.cloud_check.is_some() {
            return Some("Wait for the current cloud operation to finish, then reopen this menu.");
        }
        if !self.cloud_watch.ready || self.cloud_watch.routes.needs_retry() {
            return Some("Koru is checking the connection. Reopen this menu in a moment.");
        }
        if !self.chat_move_enabled(bot, self.chat_move_action(bot)) {
            return Some(if placed {
                "Koru couldn’t verify the connection to this bot’s computer."
            } else {
                "No computer is available for this move."
            });
        }
        None
    }

    pub(super) fn ask_cloud_mode_switch(&mut self, bot: uuid::Uuid, light: bool) -> bool {
        if self.confirm.is_some()
            || !self.chat_move_enabled(bot, super::MenuAction::SwitchCloudMode { light })
        {
            return false;
        }
        let Some(row) = self
            .explore
            .bots()
            .bots()
            .iter()
            .find(|r| r.id.as_uuid() == bot)
        else {
            return false;
        };
        let (mode, effect) = if light {
            (
                "Light",
                "This closes desktop windows and turns off browser access and Take control. Save open work first.",
            )
        } else {
            (
                "Desktop",
                "Your bot will have a browser. Choose Take control to open its desktop.",
            )
        };
        self.confirm = Some((
            koru_ui::Confirm::asking(
                format!("Switch {} to {mode}?", row.name),
                format!(
                    "{effect}\n\nKoru will wait up to two minutes for this bot to finish its work, then restart it on the same cloud disk. Files and Routines stay there."
                ),
                format!("Switch to {mode}"),
                "Cancel",
            ),
            super::trash::ConfirmSubject::SwitchCloudMode { bot, light },
        ));
        true
    }

    pub(super) fn switch_cloud_mode(&mut self, bot: uuid::Uuid, light: bool) -> bool {
        if !self.chat_move_enabled(bot, super::MenuAction::SwitchCloudMode { light }) {
            return self.open_cloud_setup(Err(
                "The cloud connection or Desktop availability changed. Reopen the bot menu.",
            ));
        }
        let Some(row) = self
            .explore
            .bots()
            .bots()
            .iter()
            .find(|r| r.id.as_uuid() == bot)
            .cloned()
        else {
            return false;
        };
        self.open_bot_tab(row.clone());
        if let Some(view) = self.asking_bot_tab_mut(self.tabs().active_tab().id, row.id) {
            view.set_settings_open(false);
        }
        self.cloud_watch
            .timeline
            .bots
            .entry(bot)
            .or_default()
            .begin_switch(light, row.main_chat.as_uuid(), row.avatar, &row.name);
        let command = if light { "l1" } else { "d1" };
        self.begin_cloud_check(Ok(format!("{command}.{}", bot.simple())))
    }

    pub(super) fn move_chat_local(&mut self, bot: uuid::Uuid) -> bool {
        if !self.chat_move_enabled(bot, super::MenuAction::MoveLocal) {
            return false;
        }
        if let Some(row) = self
            .explore
            .bots()
            .bots()
            .iter()
            .find(|r| r.id.as_uuid() == bot)
            .cloned()
        {
            self.open_bot_tab(row.clone());
            if let Some(view) = self.asking_bot_tab_mut(self.tabs().active_tab().id, row.id) {
                view.set_settings_open(false);
            }
            self.cloud_watch
                .timeline
                .bots
                .entry(bot)
                .or_default()
                .begin(true, Some(row.main_chat.as_uuid()), row.avatar, &row.name);
        }
        self.begin_cloud_check(Ok(format!("r1.{}", bot.simple())))
    }

    fn cloud_stage(&mut self, stage: Stage) {
        let message = stage.text().to_owned();
        let mut toast = koru_ui::Toast::new(message, None, Instant::now());
        if stage.running() || matches!(stage, Stage::Opening | Stage::ChatClosing) {
            toast = toast.with_progress(koru_ui::ProgressMode::Indeterminate);
        }
        self.toast = Some((toast, ToastPayload::None));
    }

    pub(super) fn begin_cloud_check(&mut self, request: Result<String, &'static str>) -> bool {
        self.start_check(request, None, false, None)
    }

    fn start_check(
        &mut self,
        request: Result<String, &'static str>,
        approval: Option<(u64, Box<Bot>)>,
        resumed: bool,
        destination: Option<uuid::Uuid>,
    ) -> bool {
        if self.cloud_check.is_some() {
            return false;
        }
        let selector = match request {
            Ok(s) => s,
            Err(reason) => return self.open_cloud_setup(Err(reason)),
        };
        if self.testing_bot_plans()
            && ((selector.starts_with("s1.") && !self.cloud_watch.routes.account_pod())
                || ["a1.", "l1.", "d1."]
                    .iter()
                    .any(|prefix| selector.starts_with(prefix)))
        {
            return self.open_cloud_setup(Err(
                "No account Pod is available for this move. Your bot hasn’t moved.",
            ));
        }
        let start = if selector.starts_with("c1.") {
            Stage::Opening
        } else if selector.starts_with("l1.") || selector.starts_with("d1.") {
            Stage::WaitingIdle
        } else if selector.starts_with("r1.") {
            Stage::ChatClosing
        } else {
            Stage::Allocate
        };
        let bot = selected_bot(&selector);
        // Recheck after the dialog and again after provider sign-in. Returning
        // a Bot to this device must remain possible after signing out.
        if selector.starts_with("s1.") || selector.starts_with("a1.") {
            let authorized = bot.and_then(|id| self.cloud_watch.move_accounts.get(&id));
            if authorized.is_none() || authorized != self.move_account().as_ref() {
                if let Some(id) = bot {
                    self.cloud_watch.stage(id, Stage::Failed);
                    if !self.authorize_cloud_move(id) {
                        return true;
                    }
                }
                return self.open_cloud_setup(Err(
                    "Your Koru account changed. Choose Move to cloud again.",
                ));
            }
        }
        let tab = approval.as_ref().map(|(tab, _)| *tab);
        let shared = if selector.starts_with("s1.") {
            let (Some(id), Some((tab, saved))) = (bot, approval) else {
                return false;
            };
            // The watcher can still have a sibling's bare acknowledgement.
            // run_check reads fresh tickets before launching the companion.
            if self.cloud_watch.moves.contains_key(&id)
                || saved.id.as_uuid() != id
                || (!self.cloud_watch.routes.account_pod()
                    && self.cloud_watch.moves.len()
                        >= koru_agent_accounts::cloud_routes::SHARED_BOTS)
            {
                self.cloud_watch.stage(id, Stage::Failed);
                return self.open_cloud_setup(Err("No cloud slot is available for this move."));
            }
            Some((id, tab, saved))
        } else {
            None
        };
        let resume = tab
            .filter(|_| bot.is_some())
            .map(|tab| (tab, selector.clone()));
        let attempt = shared.as_ref().and_then(|(id, _, _)| {
            if resumed {
                self.cloud_watch.attempts.remove(id)
            } else {
                let attempt = uuid::Uuid::new_v4();
                self.cloud_watch.attempts.insert(*id, attempt);
                Some(attempt)
            }
        });
        let (sender, receiver) = std::sync::mpsc::channel();
        #[cfg(not(test))]
        {
            let wake = self.agent.wake_proxy();
            let send = move |event| {
                let _ = sender.send(event);
                if let Some(proxy) = &wake {
                    let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
                }
            };
            if std::thread::Builder::new()
                .name("cloud-check".into())
                .spawn(move || {
                    let pool = selector.starts_with("s1.")
                        && tab.is_some()
                        && std::env::current_exe()
                            .is_ok_and(|p| p.with_file_name("agent37.pool").is_file());
                    if !resumed && pool != destination.is_some() {
                        send(Progress::Stage(Stage::Failed));
                        return;
                    }
                    let selector = if pool {
                        let Some(bound) = attempt.and_then(|id| pool_selection(&selector, id))
                        else {
                            send(Progress::Stage(Stage::Failed));
                            return;
                        };
                        bound
                    } else {
                        selector
                    };
                    let end = if pool && !resumed {
                        Stage::ChatUnavailable
                    } else {
                        run_check(selector.clone(), |s| send(Progress::Stage(s)))
                            .unwrap_or(Stage::Failed)
                    };
                    send(Progress::Stage(match end {
                        Stage::ChatUnavailable if tab.is_some() && !resumed => {
                            send(Progress::Stage(Stage::SigningIn));
                            signin::run(&selector, destination, &send)
                                .unwrap_or(Stage::ChatUnavailable)
                        }
                        Stage::Failed => start.failure_for_start(),
                        other => other,
                    }));
                })
                .is_err()
            {
                if let Some(id) = bot {
                    self.record_stage(id, Stage::Failed)
                } else {
                    self.cloud_stage(Stage::Failed)
                }
                return true;
            }
        }
        #[cfg(test)]
        {
            let _ = (resumed, attempt, destination);
            let _ = sender.send(Progress::Stage(Stage::ChatFailed));
        }
        if let Some((id, tab, approved)) = shared {
            self.cloud_watch.stage(id, start);
            self.cloud_watch.moves.insert(
                id,
                SharedMove {
                    receiver,
                    signin: None,
                    stage: start,
                    approved,
                    tab,
                    selector: resume.unwrap().1,
                },
            );
            return true;
        }
        self.cloud_check = Some(Check::Startup {
            receiver,
            bot,
            signin: None,
            resume,
        });
        if let Some(id) = bot.filter(|_| start != Stage::Opening) {
            if start != Stage::ChatClosing {
                self.record_stage(id, start);
            }
        } else {
            self.cloud_stage(start);
        }
        true
    }

    pub(super) fn maintain_cloud_check(&mut self) -> bool {
        self.maintain_foreground_check() | self.maintain_shared_moves()
    }

    fn maintain_shared_moves(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let mut changed = false;
        let ids: Vec<_> = self.cloud_watch.moves.keys().copied().collect();
        for id in ids {
            let job = self.cloud_watch.moves.get_mut(&id).unwrap();
            let previous = job.stage;
            while job.stage.running() {
                match job.receiver.try_recv() {
                    Ok(Progress::Challenge(signin)) => {
                        self.cloud_watch
                            .timeline
                            .bots
                            .entry(id)
                            .or_default()
                            .challenge(&signin, None);
                        job.signin = Some(signin);
                        changed = true;
                    }
                    Ok(Progress::Stage(stage)) => job.stage = stage,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => job.stage = Stage::Failed,
                }
            }
            if job.stage.running() {
                if previous != job.stage && job.signin.is_none() {
                    let stage = job.stage;
                    self.cloud_watch.stage(id, stage);
                    changed = true;
                }
                continue;
            }
            // A different Bot may still own the inspection slot. Retire
            // the finished challenge immediately, including its private code.
            if job.stage == Stage::SignedIn && previous != Stage::SignedIn {
                job.signin = None;
                self.cloud_watch
                    .timeline
                    .bots
                    .entry(id)
                    .or_default()
                    .stage(Stage::SignedIn);
                changed = true;
            }
            // Revalidate against the original Bot, thread, profile and tool
            // selection once the foreground inspection slot is free.
            if job.stage == Stage::SignedIn
                && (self.cloud_check.is_some() || self.confirm.is_some())
            {
                continue;
            }
            let job = self.cloud_watch.moves.remove(&id).unwrap();
            if job.stage == Stage::SignedIn {
                if !self
                    .cloud_watch
                    .timeline
                    .bots
                    .get(&id)
                    .is_some_and(|h| h.cancelled)
                {
                    self.resume_move(job.tab, id, job.selector, Some(job.approved));
                }
            } else {
                self.cloud_watch
                    .move_stage(id, job.stage, Some(&job.selector));
                if matches!(job.stage, Stage::ChatReady | Stage::ChatHeld) {
                    self.cloud_watch.routes.mark(id, true);
                }
            }
            changed = true;
        }
        changed
    }

    fn resume_move(
        &mut self,
        tab: u64,
        id: uuid::Uuid,
        selection: String,
        approved: Option<Box<Bot>>,
    ) -> bool {
        let Some(profile) = selection
            .split('.')
            .nth(2)
            .and_then(|s| s.get(128..))
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
        else {
            self.cloud_watch.stage(id, Stage::Failed);
            return false;
        };
        if let Some(approved) = approved {
            return self.resume_shared(tab, *approved, profile, selection);
        }
        self.recheck_move(
            tab,
            koru_ai_core::bots::BotId::from_uuid(id),
            profile,
            selection,
            true,
            None,
        )
    }

    fn maintain_foreground_check(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        if matches!(self.cloud_check, Some(Check::Billing(_))) {
            return self.finish_plan_test();
        }
        if matches!(self.cloud_check, Some(Check::Grok(_))) {
            return self.finish_grok_move();
        }
        let Some(Check::Startup {
            receiver,
            bot,
            signin,
            resume,
        }) = &mut self.cloud_check
        else {
            return false;
        };
        let mut last = None;
        loop {
            match receiver.try_recv() {
                Ok(Progress::Challenge(challenge)) => {
                    if let Some(id) = *bot {
                        self.cloud_watch
                            .timeline
                            .bots
                            .entry(id)
                            .or_default()
                            .challenge(&challenge, None);
                        *signin = Some(challenge);
                    }
                    return true;
                }
                Ok(Progress::Stage(stage)) if stage.running() => last = Some(stage),
                Ok(Progress::Stage(stage)) => {
                    last = Some(stage);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    last = Some(Stage::Failed);
                    break;
                }
            }
        }
        let Some(stage) = last else { return false };
        let id = *bot;
        if let Some(id) = id {
            self.cloud_watch
                .move_stage(id, stage, resume.as_ref().map(|(_, s)| s.as_str()));
        }
        if stage == Stage::SignedIn
            && let Some((tab, selection)) = resume.take()
            && let Some(id) = *bot
        {
            self.cloud_check = None;
            if self
                .cloud_watch
                .timeline
                .bots
                .get(&id)
                .is_some_and(|h| h.cancelled)
            {
                return true;
            }
            return self.resume_move(tab, id, selection, None);
        }
        if let Some(id) = *bot {
            match stage {
                Stage::ChatReady | Stage::ChatHeld => self.cloud_watch.routes.mark(id, true),
                Stage::ChatStopped => self.cloud_watch.routes.mark(id, false),
                _ => {}
            }
        }
        if !stage.running() {
            self.cloud_check = None;
        }
        if !id.is_some_and(|id| self.cloud_watch.timeline.bots.contains_key(&id))
            || matches!(stage, Stage::Opened | Stage::ViewerFailed)
        {
            self.cloud_stage(stage);
        }
        if stage == Stage::ChatClosing {
            self.cloud_watch.reconcile_returns();
        }
        true
    }
}

#[cfg(test)]
mod tests;
