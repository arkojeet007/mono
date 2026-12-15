// SPDX-License-Identifier: MPL-2.0

//! Windows operator preview. Preparing a runtime does not change Bot ownership.
pub(super) mod grok;
mod signin;
use super::{Instant, MainView, ToastPayload};
use koru_ai_core::bots::{Bot, BotLifecycle};
pub(super) use signin::Progress;
use signin::SignIn;

pub(super) fn can_move(provider: &str) -> bool {
    matches!(runtime(provider), Some("grok" | "claude" | "codex"))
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
    let base = if kind == "claude" {
        id.strip_suffix("[1m]").unwrap_or(id)
    } else {
        id
    };
    if base.is_empty()
        || id.len() > 230
        || !base
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:+@".contains(&b))
    {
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

impl MainView {
    fn open_cloud_setup(&mut self, request: Result<String, &'static str>) -> bool {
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
    Inspect,
    ChatStarting,
    ChatReady,
    ChatStopped,
    ChatFailed,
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
    SignedIn,
    Allocate,
    Busy,
    Failed,
}

impl Stage {
    fn text(self) -> &'static str {
        match self {
            Self::Opening => "Opening the Bot’s computer…",
            Self::Opened => "You have control. Closing the viewer keeps the VM running.",
            Self::ViewerFailed => {
                "Could not open the computer. Check for an existing viewer or an interrupted VM."
            }
            Self::ChatClosing => "Ending the VM session. Wait for Windows before sending…",
            Self::ChatWorking => "Could not move local yet. Finish any active reply and try again.",
            Self::SigningIn => "Checking sign-in on your bot’s cloud computer…",
            Self::Cancelled => "Sign-in canceled. Your bot stayed on this computer.",
            Self::SignedIn => "Signed in. Checking the move…",
            Self::ChatStarting => "Starting your bot. Finish any tool sign-in in your browser.",
            Self::ChatReady => {
                "Running in the cloud VM. Right-click the Bot and choose Take control to see its files."
            }
            Self::ChatStopped => "The VM is off. Chat is back on Windows.",
            Self::ChatFailed => {
                "Could not start cloud chat. Check the local cloud service and try again."
            }
            Self::IntegrationUnavailable => {
                "Couldn’t connect all selected tools. Your bot stayed here. Check the connections or choose fewer tools."
            }
            Self::ChatUnavailable => {
                "Could not connect. Check the VM login and model. Chat is on Windows."
            }
            Self::ChatHeld => {
                "VM session interrupted. Check the last reply before restoring local chat."
            }
            Self::Inspect => "Checking the conversation and Routines…",
            Self::Allocate => "Reserving a local cloud VM…",
            Self::Busy => "Another VM test is running. Finish it and try again.",
            Self::Failed => "Cloud test did not finish. Your Bot stays here.",
        }
    }

    fn running(self) -> bool {
        matches!(
            self,
            Self::ChatStarting | Self::Inspect | Self::Allocate | Self::SigningIn
        )
    }
}

// Only fixed progress events may reach the UI.
fn is_chat(request: &str) -> bool {
    request.starts_with("m1.") || request.starts_with("r1.") || request.starts_with("c1.")
}

fn chat_progress(
    reader: impl std::io::BufRead,
    returning: bool,
    send: &mut impl FnMut(Stage),
) -> std::io::Result<Stage> {
    let mut stage = Stage::Allocate;
    for line in reader.lines() {
        stage = match (stage, line?.as_str()) {
            (Stage::Allocate, "opened") if !returning => Stage::Opened,
            (Stage::Allocate, "starting") if !returning => Stage::ChatStarting,
            (Stage::ChatStarting, "ready") => Stage::ChatReady,
            (Stage::ChatReady, "local") => Stage::ChatStopped,
            (Stage::Allocate, "local") if returning => Stage::ChatStopped,
            (Stage::Allocate, "closing") if returning => Stage::ChatClosing,
            (Stage::ChatStarting, "unavailable") => Stage::ChatUnavailable,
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
    let helper = env::current_exe()?.with_file_name("koru-cloud-prepare.ps1");
    let system = env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    let mut child = Command::new(system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(helper)
        .arg("-Request")
        .arg(selector)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn()?;
    // Bound both the pipe read and the wait for PowerShell. A timed-out
    // bridge cannot vouch for shutdown. The host keeps its own guest lock.
    let deadline =
        Instant::now() + std::time::Duration::from_secs(if returning { 65 } else { 340 });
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
    Ok(match result {
        Stage::ChatReady if status.success() && !viewing && !returning => Stage::ChatReady,
        Stage::Opened if status.success() && viewing => Stage::Opened,
        Stage::ChatStopped if status.success() => Stage::ChatStopped,
        Stage::ChatClosing if status.success() && returning => Stage::ChatClosing,
        Stage::ChatUnavailable if status.code() == Some(3) => Stage::ChatUnavailable,
        Stage::IntegrationUnavailable if status.code() == Some(6) => Stage::IntegrationUnavailable,
        Stage::ChatHeld => Stage::ChatHeld,
        Stage::Busy if status.code() == Some(75) => Stage::Busy,
        _ => Stage::Failed,
    })
}

pub(super) enum Check {
    Startup {
        receiver: std::sync::mpsc::Receiver<Progress>,
        signin: Option<SignIn>,
        resume: Option<(u64, String)>,
        bot: Option<uuid::Uuid>,
    },
    Grok(grok::Pending),
}

// A replaced ticket is only an invalidation signal. Neither credentials nor
// the VM's port belong in the UI. Every read still authenticates the owner.
type TicketStamp = (uuid::Uuid, std::time::SystemTime, bool);
fn ticket_stamp() -> Option<TicketStamp> {
    #[cfg(not(test))]
    {
        let base = std::env::current_exe().ok()?;
        for entry in std::fs::read_dir(base.parent()?).ok()?.flatten() {
            let name = entry.file_name();
            if let Some(id) = name
                .to_str()
                .and_then(|n| n.strip_prefix("vm-"))
                .and_then(|n| n.strip_suffix(".json"))
                .filter(|id| id.len() == 32)
                .and_then(|id| uuid::Uuid::parse_str(id).ok())
            {
                // The operator fences local execution with a small starting
                // marker. Only a full ticket represents a connected computer.
                let metadata = entry.metadata().ok()?;
                if metadata.len() >= 128 {
                    #[derive(serde::Deserialize)]
                    struct Integration {
                        #[serde(default)]
                        treg: bool,
                    }
                    let treg = metadata.len() <= 4096
                        && std::fs::File::open(entry.path())
                            .ok()
                            .and_then(|file| {
                                serde_json::from_reader::<_, Integration>(std::io::Read::take(
                                    file, 4096,
                                ))
                                .ok()
                            })
                            .is_some_and(|i| i.treg);
                    return Some((id, metadata.modified().ok()?, treg));
                }
            }
        }
    }
    None
}

pub(super) struct Watch {
    changes: std::sync::mpsc::Receiver<(Option<uuid::Uuid>, bool)>,
    pub(super) treg_bot: Option<uuid::Uuid>,
    _live: std::sync::Arc<()>,
}

impl Watch {
    pub(super) fn start(agent: Option<&crate::agent::AgentLink>) -> (Self, Option<uuid::Uuid>) {
        let (send, changes) = std::sync::mpsc::channel();
        let live = std::sync::Arc::new(());
        let initial = agent.and_then(|_| ticket_stamp());
        if let Some(agent) = agent.filter(|_| !cfg!(test)) {
            let open = std::sync::Arc::downgrade(&live);
            // The shell may install its event-loop proxy after this view opens.
            let agent = agent.clone();
            let _ = std::thread::Builder::new()
                .name("bot-placement".into())
                .spawn(move || {
                    use windows::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
                    use windows::Win32::Storage::FileSystem::{
                        FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification,
                        FindFirstChangeNotificationW, FindNextChangeNotification,
                    };
                    use windows::Win32::System::Threading::WaitForSingleObject;
                    let Ok(exe) = std::env::current_exe() else {
                        return;
                    };
                    let Some(dir) = exe.parent() else { return };
                    let path = windows::core::HSTRING::from(dir.as_os_str());
                    // SAFETY: this worker owns the directory notification handle
                    // until the final close. No I/O runs on the window thread.
                    let Ok(handle) = (unsafe {
                        FindFirstChangeNotificationW(&path, false, FILE_NOTIFY_CHANGE_FILE_NAME)
                    }) else {
                        return;
                    };
                    let mut seen = initial;
                    let mut check = true;
                    while open.strong_count() > 0 {
                        if check {
                            let current = ticket_stamp();
                            if let Some(bot) = replacement(seen, current) {
                                if send.send((bot, current.is_some_and(|s| s.2))).is_err() {
                                    break;
                                }
                                agent.wake_loop();
                            }
                            seen = current;
                        }
                        check = match unsafe { WaitForSingleObject(handle, 5000) } {
                            WAIT_TIMEOUT => false,
                            WAIT_OBJECT_0
                                if unsafe { FindNextChangeNotification(handle) }.is_ok() =>
                            {
                                true
                            }
                            _ => break,
                        };
                    }
                    let _ = unsafe { FindCloseChangeNotification(handle) };
                });
        }
        (
            Self {
                changes,
                treg_bot: initial.filter(|s| s.2).map(|s| s.0),
                _live: live,
            },
            initial.map(|t| t.0),
        )
    }
}

fn replacement(
    previous: Option<TicketStamp>,
    current: Option<TicketStamp>,
) -> Option<Option<uuid::Uuid>> {
    (previous != current).then(|| current.map(|stamp| stamp.0))
}

impl MainView {
    pub(super) fn maintain_cloud_placement(&mut self) -> bool {
        let Some((next, treg)) = self.cloud_watch.changes.try_iter().last() else {
            return false;
        };
        self.cloud_watch.treg_bot = next.filter(|_| treg);
        let old = std::mem::replace(&mut self.cloud_bot, next);
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let super::TabView::Bot(view) = &mut tab.view
                    && let Some(bot) = view.bot()
                    && [old, next].contains(&Some(bot.as_uuid()))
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

    pub(super) fn chat_connected(&self, id: uuid::Uuid) -> bool {
        self.cloud_bot == Some(id)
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
            && match action {
                super::MenuAction::RouteGrokChat => self.cloud_bot.is_none(),
                super::MenuAction::MoveLocal | super::MenuAction::ControlCloud => {
                    self.chat_connected(bot)
                }
                _ => false,
            }
    }

    pub(super) fn move_chat_local(&mut self, bot: uuid::Uuid) -> bool {
        self.chat_move_enabled(bot, super::MenuAction::MoveLocal)
            && self.begin_cloud_check(Ok(format!("r1.{}", bot.simple())))
    }

    fn cloud_stage(&mut self, stage: Stage) {
        let mut toast = koru_ui::Toast::new(stage.text().into(), None, Instant::now());
        if stage.running() || matches!(stage, Stage::Opening | Stage::ChatClosing) {
            toast = toast.with_progress(koru_ui::ProgressMode::Indeterminate);
        }
        self.toast = Some((toast, ToastPayload::None));
    }

    pub(super) fn begin_cloud_check(&mut self, request: Result<String, &'static str>) -> bool {
        self.start_check(request, None)
    }

    fn start_check(&mut self, request: Result<String, &'static str>, tab: Option<u64>) -> bool {
        if self.cloud_check.is_some() {
            return false;
        }
        let selector = match request {
            Ok(s) => s,
            Err(reason) => return self.open_cloud_setup(Err(reason)),
        };
        let start = if selector.starts_with("c1.") {
            Stage::Opening
        } else if selector.starts_with("r1.") {
            Stage::ChatClosing
        } else {
            Stage::Allocate
        };
        let bot = selector
            .strip_prefix("m1.")
            .and_then(|s| s.split('.').nth(1))
            .and_then(|scope| scope.get(96..128))
            .and_then(|id| uuid::Uuid::parse_str(id).ok());
        let resume = tab
            .filter(|_| bot.is_some())
            .map(|tab| (tab, selector.clone()));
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
                    let end = run_check(selector.clone(), |s| send(Progress::Stage(s)))
                        .unwrap_or(Stage::Failed);
                    send(Progress::Stage(match end {
                        Stage::ChatUnavailable if tab.is_some() => {
                            send(Progress::Stage(Stage::SigningIn));
                            signin::run(&selector, &send).unwrap_or(Stage::ChatUnavailable)
                        }
                        Stage::Failed if start == Stage::Opening => Stage::ViewerFailed,
                        Stage::Failed if start == Stage::ChatClosing => Stage::ChatWorking,
                        Stage::Failed => Stage::ChatFailed,
                        other => other,
                    }));
                })
                .is_err()
            {
                self.cloud_stage(Stage::Failed);
                return true;
            }
        }
        #[cfg(test)]
        {
            let _ = sender.send(Progress::Stage(Stage::ChatFailed));
        }
        self.cloud_check = Some(Check::Startup {
            receiver,
            bot,
            signin: None,
            resume,
        });
        self.cloud_stage(start);
        true
    }

    pub(super) fn maintain_cloud_check(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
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
                    if self.confirm.is_none() {
                        self.confirm = Some(challenge.dialog());
                        self.toast = None;
                        *signin = Some(challenge);
                        return true;
                    }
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
        if !stage.running()
            && matches!(
                self.confirm,
                Some((_, super::trash::ConfirmSubject::CloudSignIn))
            )
        {
            self.confirm = None;
        }
        if stage == Stage::SignedIn
            && let Some((tab, selection)) = resume.take()
            && let Some(id) = *bot
            && let Some(profile) = selection
                .split('.')
                .nth(2)
                .and_then(|s| s.get(128..))
                .and_then(|s| uuid::Uuid::parse_str(s).ok())
        {
            self.cloud_check = None;
            return self.confirm_grok_reply(
                tab,
                koru_ai_core::bots::BotId::from_uuid(id),
                profile,
                selection,
            );
        }
        match stage {
            Stage::ChatReady | Stage::ChatHeld => self.cloud_bot = *bot,
            Stage::ChatStopped => self.cloud_bot = None,
            _ => {}
        }
        if !stage.running() {
            self.cloud_check = None;
        }
        self.cloud_stage(stage);
        true
    }
}

#[cfg(test)]
mod tests;
