// SPDX-License-Identifier: MPL-2.0

//! Windows operator preview. Preparing a runtime does not change Bot ownership.
mod grok;
use super::{Instant, MainView, ToastPayload};
use koru_ai_core::bots::{Bot, BotLifecycle};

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

#[cfg(not(test))]
fn open(request: &str) -> std::io::Result<()> {
    use std::{env, io, path::PathBuf, process::Command};
    let base = |key| {
        env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    };
    let terminal = base("LOCALAPPDATA")?.join(r"Microsoft\WindowsApps\wt.exe");
    let shell = base("SystemRoot")?.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let helper = env::current_exe()?.with_file_name("koru-cloud-setup.ps1");
    if !helper.is_file() || helper.to_string_lossy().contains(';') {
        return Err(io::ErrorKind::NotFound.into());
    }
    Command::new(terminal)
        .args(["-w", "new", "new-tab", "--title", "Koru Cloud setup"])
        .arg(shell)
        .args(["-NoProfile", "-File"])
        .arg(helper)
        .arg("-Request")
        .arg(request)
        .spawn()?;
    Ok(())
}

#[cfg(test)]
fn open(_: &str) -> std::io::Result<()> {
    Err(std::io::ErrorKind::NotFound.into())
}

impl MainView {
    pub(super) fn open_cloud_setup(&mut self, request: Result<String, &'static str>) -> bool {
        let message = match request {
            Err(reason) => reason,
            Ok(request) if open(&request).is_ok() => {
                "Continue cloud setup in Windows Terminal. Your Bot stays here."
            }
            _ => "Cloud setup needs Windows Terminal and the local setup helper.",
        };
        self.toast = Some((
            koru_ui::Toast::new(message.into(), None, Instant::now()),
            ToastPayload::None,
        ));
        true
    }
}

/// Send only the owner-read identities and a fingerprint. This is a local
/// diagnostic selector. It cannot attest a claim or authorize a transfer.
pub(super) fn check_request(
    bot: &Bot,
    profile: uuid::Uuid,
    workspace: uuid::Uuid,
) -> Result<String, &'static str> {
    if profile.is_nil() || workspace != bot.home_workspace.as_uuid() {
        return Err("Open the Bot’s home workspace to test the move.");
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
    ChatClosing,
    ChatWorking,
    ChatSetup,
    Allocate,
    Busy,
    Failed,
}

impl Stage {
    fn text(self) -> &'static str {
        match self {
            Self::ChatClosing => "Ending the VM session. Wait for Windows before sending…",
            Self::ChatWorking => {
                "Could not move local yet. Finish the reply, then try again or use End desktop."
            }
            Self::ChatSetup => {
                "Check Grok sign-in in Windows Terminal. After it passes, choose Move to cloud again."
            }
            Self::ChatStarting => "Starting Grok and the VM desktop. Wait before sending…",
            Self::ChatReady => {
                "VM connected. Use Take control in the desktop window. Chat here in Koru."
            }
            Self::ChatStopped => "Chat is back on Windows.",
            Self::ChatFailed => {
                "Could not start VM chat. Check the preview Agent and saved Grok sign-in."
            }
            Self::ChatUnavailable => {
                "Could not connect. Check the VM login and model. Chat is on Windows."
            }
            Self::ChatHeld => {
                "VM session interrupted. Check the last reply before restoring local chat."
            }
            Self::Inspect => "Reading Grok conversation settings and Routines…",
            Self::Allocate => "Reserving a local cloud VM…",
            Self::Busy => "Another VM test is running. Finish it and try again.",
            Self::Failed => "Cloud test did not finish. Your Bot stays here.",
        }
    }

    fn running(self) -> bool {
        matches!(
            self,
            Self::ChatStarting | Self::ChatReady | Self::Inspect | Self::Allocate
        )
    }
}

// Only fixed progress events may reach the UI.
fn is_chat(request: &str) -> bool {
    request.starts_with("m1.") || request.starts_with("r1.")
}

fn chat_progress(
    reader: impl std::io::BufRead,
    returning: bool,
    send: &mut impl FnMut(Stage),
) -> std::io::Result<Stage> {
    let mut stage = Stage::Allocate;
    for line in reader.lines() {
        stage = match (stage, line?.as_str()) {
            (Stage::Allocate, "starting") if !returning => Stage::ChatStarting,
            (Stage::ChatStarting, "ready") => Stage::ChatReady,
            (Stage::ChatReady, "local") => Stage::ChatStopped,
            (Stage::Allocate, "local") if returning => Stage::ChatStopped,
            (Stage::Allocate, "closing") if returning => Stage::ChatClosing,
            (Stage::ChatStarting, "unavailable") => Stage::ChatUnavailable,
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
        Instant::now() + std::time::Duration::from_secs(if returning { 20 } else { 825 });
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
        Stage::ChatStopped if status.success() => Stage::ChatStopped,
        Stage::ChatClosing if status.success() && returning => Stage::ChatClosing,
        Stage::ChatUnavailable if status.code() == Some(3) => Stage::ChatUnavailable,
        Stage::ChatHeld => Stage::ChatHeld,
        Stage::Busy if status.code() == Some(75) => Stage::Busy,
        _ => Stage::Failed,
    })
}

pub(super) enum Check {
    Startup {
        receiver: std::sync::mpsc::Receiver<Stage>,
        bot: Option<uuid::Uuid>,
        connected: bool,
        returning: Option<std::sync::mpsc::Receiver<bool>>,
    },
    Grok(grok::Pending),
}

impl MainView {
    pub(super) fn chat_connected(&self, id: uuid::Uuid) -> bool {
        matches!(self.cloud_check.as_ref(), Some(Check::Startup {bot: Some(bot), connected:true, ..}) if *bot == id)
    }

    pub(super) fn chat_move_action(&self, id: uuid::Uuid) -> super::MenuAction {
        if self.chat_connected(id) {
            super::MenuAction::MoveLocal
        } else {
            super::MenuAction::RouteGrokChat
        }
    }

    pub(super) fn chat_move_enabled(&self, bot: uuid::Uuid, action: super::MenuAction) -> bool {
        match action {
            super::MenuAction::RouteGrokChat => self.cloud_check.is_none(),
            super::MenuAction::MoveLocal => {
                self.chat_connected(bot)
                    && matches!(
                        self.cloud_check.as_ref(),
                        Some(Check::Startup {
                            returning: None,
                            ..
                        })
                    )
            }
            _ => false,
        }
    }

    // The live operator, not the return request, owns shutdown and the
    // final "local" receipt. Its original receiver stays attached.
    pub(super) fn move_chat_local(&mut self, bot: uuid::Uuid) -> bool {
        if !self.chat_connected(bot) || !self.chat_move_enabled(bot, super::MenuAction::MoveLocal) {
            return false;
        }
        let (send, response) = std::sync::mpsc::sync_channel(1);
        #[cfg(not(test))]
        {
            let wake = self.agent.wake_proxy();
            if std::thread::Builder::new()
                .name("return-local".into())
                .spawn(move || {
                    let ok = matches!(
                        run_check(format!("r1.{}", bot.simple()), |_| {}),
                        Ok(Stage::ChatClosing | Stage::ChatStopped)
                    );
                    let _ = send.send(ok);
                    if let Some(proxy) = wake {
                        let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
                    }
                })
                .is_err()
            {
                self.cloud_stage(Stage::ChatWorking);
                return true;
            }
        }
        #[cfg(test)]
        let _ = send.send(false);
        if let Some(Check::Startup { returning, .. }) = &mut self.cloud_check {
            *returning = Some(response);
        }
        self.cloud_stage(Stage::ChatClosing);
        true
    }

    fn cloud_stage(&mut self, stage: Stage) {
        let mut toast = koru_ui::Toast::new(stage.text().into(), None, Instant::now());
        if stage.running() && stage != Stage::ChatReady {
            toast = toast.with_progress(koru_ui::ProgressMode::Indeterminate);
        }
        self.toast = Some((toast, ToastPayload::None));
    }

    pub(super) fn begin_cloud_check(&mut self, request: Result<String, &'static str>) -> bool {
        if self.cloud_check.is_some() {
            return false;
        }
        let selector = match request {
            Ok(s) => s,
            Err(reason) => return self.open_cloud_setup(Err(reason)),
        };
        let bot = selector
            .strip_prefix("m1.")
            .and_then(|s| s.split('.').nth(1))
            .and_then(|scope| scope.get(96..128))
            .and_then(|id| uuid::Uuid::parse_str(id).ok());
        let (sender, receiver) = std::sync::mpsc::channel();
        #[cfg(not(test))]
        {
            let wake = self.agent.wake_proxy();
            let send = move |stage| {
                let _ = sender.send(stage);
                if let Some(proxy) = &wake {
                    let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
                }
            };
            if std::thread::Builder::new()
                .name("cloud-check".into())
                .spawn(move || {
                    let setup = selector
                        .strip_prefix("m1.")
                        .and_then(|s| s.split_once('.'))
                        .map(|(_, scope)| format!("g1.{scope}"));
                    let end = run_check(selector, &send).unwrap_or(Stage::Failed);
                    send(match end {
                        Stage::ChatUnavailable if setup.is_some_and(|s| open(&s).is_ok()) => {
                            Stage::ChatSetup
                        }
                        Stage::Failed => Stage::ChatFailed,
                        other => other,
                    });
                })
                .is_err()
            {
                self.cloud_stage(Stage::Failed);
                return true;
            }
        }
        #[cfg(test)]
        {
            sender.send(Stage::ChatFailed).unwrap();
        }
        self.cloud_check = Some(Check::Startup {
            receiver,
            bot,
            connected: false,
            returning: None,
        });
        self.cloud_stage(Stage::Allocate);
        true
    }

    pub(super) fn maintain_cloud_check(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        if matches!(self.cloud_check, Some(Check::Grok(_))) {
            return self.finish_grok_move();
        }
        let Some(Check::Startup {
            receiver,
            connected,
            returning,
            ..
        }) = &mut self.cloud_check
        else {
            return false;
        };
        let mut last = None;
        loop {
            match receiver.try_recv() {
                Ok(stage) if stage.running() => last = Some(stage),
                Ok(stage) => {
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
        let Some(stage) = last else {
            if let Some(response) = returning {
                match response.try_recv() {
                    Ok(false) | Err(TryRecvError::Disconnected) => {
                        *returning = None;
                        self.cloud_stage(Stage::ChatWorking);
                        return true;
                    }
                    Ok(true) => *returning = None,
                    Err(TryRecvError::Empty) => {}
                }
            }
            return false;
        };
        *connected = stage == Stage::ChatReady;
        if !stage.running() {
            self.cloud_check = None;
        }
        self.cloud_stage(stage);
        true
    }
}

#[cfg(test)]
mod tests;
