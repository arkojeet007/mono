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
    GrokBoot(i64),
    Verified(i64),
    GrokShutdown(i64),
    Reply(i64),
    NoReply,
    NoSend,
    Allocate,
    Boot,
    Runtime,
    Shutdown,
    Passed,
    Busy,
    Failed,
}

impl Stage {
    fn text(self) -> &'static str {
        match self {
            Self::GrokBoot(_) => "Checking the saved Grok sign-in and testing one reply…",
            Self::Verified(_) | Self::GrokShutdown(_) => {
                "Grok replied. Waiting for the VM to stop…"
            }
            Self::Reply(_) => "Grok returned the expected timestamp.",
            Self::NoReply => {
                "Could not verify the Grok reply. A prompt may have been sent. No retry."
            }
            Self::NoSend => "No prompt sent. Check the saved sign-in with Prepare Grok move.",
            Self::ChatStarting => "Starting Grok and the VM desktop. Wait before sending…",
            Self::ChatReady => {
                "VM connected. Send plain text in this Bot’s main chat. End desktop to return."
            }
            Self::ChatStopped => "Chat is back on Windows.",
            Self::ChatFailed => {
                "VM chat could not start. Check Prepare Grok move and the preview Agent."
            }
            Self::ChatUnavailable => {
                "Could not connect. Check the VM login and model. Chat is on Windows."
            }
            Self::ChatHeld => {
                "VM session interrupted. Check the last turn and use Move chat to local VM to recover."
            }
            Self::Inspect => "Reading Grok conversation settings and Routines…",
            Self::Allocate => "Reserving a local cloud test VM…",
            Self::Boot => "Starting the test VM…",
            Self::Runtime => "Checking the Bot worker and runtime…",
            Self::Shutdown => "Stopping the test VM…",
            Self::Passed => "Offline VM and runtime startup passed. Your Bot stayed here.",
            Self::Busy => "Another VM test is running. Finish it and try again.",
            Self::Failed => "Cloud test did not finish. Your Bot stays here.",
        }
    }

    fn running(self) -> bool {
        matches!(
            self,
            Self::GrokBoot(_)
                | Self::Verified(_)
                | Self::GrokShutdown(_)
                | Self::ChatStarting
                | Self::ChatReady
                | Self::Inspect
                | Self::Allocate
                | Self::Boot
                | Self::Runtime
                | Self::Shutdown
        )
    }
}

/// No stderr, guest diagnostics or arbitrary child output reaches the UI.
/// A success marker requires the entire sequence and a clean helper exit.
fn progress(
    reader: impl std::io::BufRead,
    stamp: Option<i64>,
    send: &mut impl FnMut(Stage),
) -> std::io::Result<Stage> {
    let mut stage = Stage::Allocate;
    for line in reader.lines() {
        stage = match (stage, line?.as_str()) {
            (Stage::Allocate, "busy") => Stage::Busy,
            (Stage::Allocate, "boot") => stamp.map_or(Stage::Boot, Stage::GrokBoot),
            (Stage::GrokBoot(t), line) if line == format!("verified {t}") => Stage::Verified(t),
            (Stage::GrokBoot(_), "unsent") => Stage::NoSend,
            (Stage::Verified(t), "shutdown") => Stage::GrokShutdown(t),
            (Stage::GrokShutdown(t), "passed") => Stage::Reply(t),
            (Stage::Boot, "runtime") => Stage::Runtime,
            (Stage::Runtime, "shutdown") => Stage::Shutdown,
            (Stage::Shutdown, "passed") => Stage::Passed,
            _ => Stage::Failed,
        };
        if stage.running() {
            send(stage);
        }
    }
    Ok(stage)
}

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
    let chat = is_chat(&selector);
    let returning = selector.starts_with("r1.");
    let stamp = if selector.starts_with("t1.") {
        Some(
            selector
                .rsplit('.')
                .next()
                .and_then(|v| v.parse::<i64>().ok())
                .ok_or(io::ErrorKind::InvalidInput)?,
        )
    } else {
        None
    };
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
    let deadline = Instant::now()
        + std::time::Duration::from_secs(if chat {
            825
        } else if stamp.is_some() {
            190
        } else {
            120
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
            let result = if chat {
                chat_progress(reader, returning, &mut publish)
            } else {
                progress(reader, stamp, &mut publish)
            };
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
        Stage::ChatStopped if chat && status.success() => Stage::ChatStopped,
        Stage::ChatUnavailable if chat && status.code() == Some(3) => Stage::ChatUnavailable,
        Stage::ChatHeld if chat => Stage::ChatHeld,
        Stage::Passed if status.success() && stamp.is_none() => Stage::Passed,
        Stage::Reply(t) if status.success() && stamp == Some(t) => Stage::Reply(t),
        Stage::NoSend if status.code() == Some(3) && stamp.is_some() => Stage::NoSend,
        Stage::Busy if status.code() == Some(75) => Stage::Busy,
        _ => Stage::Failed,
    })
}

pub(super) enum Check {
    Startup(std::sync::mpsc::Receiver<Stage>, Option<uuid::Uuid>, bool),
    Grok(grok::Pending),
}

impl MainView {
    fn cloud_stage(&mut self, stage: Stage) {
        let message = match stage {
            Stage::Reply(stamp) => chrono::DateTime::from_timestamp(stamp, 0)
                .map(|time| {
                    format!(
                        "Grok VM replied “{} OK”. Your Bot stayed here.",
                        time.format("%Y-%m-%dT%H:%M:%SZ")
                    )
                })
                .unwrap_or_else(|| stage.text().into()),
            _ => stage.text().into(),
        };
        let mut toast = koru_ui::Toast::new(message, None, Instant::now());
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
                    let live = selector.starts_with("t1.");
                    let chat = is_chat(&selector);
                    let end = run_check(selector, &send).unwrap_or(Stage::Failed);
                    send(if chat && end == Stage::Failed {
                        Stage::ChatFailed
                    } else if live && end == Stage::Failed {
                        Stage::NoReply
                    } else {
                        end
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
            sender
                .send(if is_chat(&selector) {
                    Stage::ChatFailed
                } else if selector.starts_with("t1.") {
                    Stage::NoSend
                } else {
                    Stage::Passed
                })
                .unwrap();
        }
        self.cloud_check = Some(Check::Startup(receiver, bot, false));
        self.cloud_stage(Stage::Allocate);
        true
    }

    pub(super) fn maintain_cloud_check(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        if matches!(self.cloud_check, Some(Check::Grok(_))) {
            return self.finish_grok_move();
        }
        let Some(Check::Startup(receiver, _, connected)) = &mut self.cloud_check else {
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
