// SPDX-License-Identifier: MPL-2.0

//! Windows operator preview. Preparing a runtime does not change Bot ownership.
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

#[cfg(test)]
mod tests;
