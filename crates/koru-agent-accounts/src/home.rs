// SPDX-License-Identifier: MPL-2.0

//! **An account's home, set up from the person's own** (D2, Q-E).
//!
//! The person's skills, plugins, agents and commands are *linked*, so an
//! account sees and changes the same ones their own CLI does (shared on
//! purpose, Agreed 2026-11-28). Their settings and instructions are
//! *copied*, at creation and at every launch, so a change to their own
//! reaches every account; the copy drops anything that would outrank the
//! account's login (D10). Their login is never copied: the account signs in
//! on its own.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::{CLAUDE, CODEX};

/// The CLI's own built-in default home for `kind` under the user's home
/// directory (`~/.claude`, `~/.codex`), ignoring `CLAUDE_CONFIG_DIR` /
/// `CODEX_HOME`.
pub fn builtin_default_home(kind: &str) -> Option<PathBuf> {
    let _ = crate::home_variable(kind)?;
    let user = user_home()?;
    Some(match kind {
        CLAUDE => user.join(".claude"),
        _ => user.join(".codex"),
    })
}

/// The person's own home for `kind`, where their own CLI keeps its login and
/// settings: the variable when Koru was started with it, else the CLI's
/// default under the user's home.
pub fn default_home(kind: &str) -> Option<PathBuf> {
    let variable = crate::home_variable(kind)?;
    if let Some(value) = std::env::var_os(variable).filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(value));
    }
    builtin_default_home(kind)
}

fn user_home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Folders linked from the person's home, by agent.
fn linked(kind: &str) -> &'static [&'static str] {
    match kind {
        CLAUDE => &["skills", "plugins", "agents", "commands"],
        CODEX => &["prompts", "skills"],
        _ => &[],
    }
}

/// Set up a new account's home: the links, then the copies.
pub(crate) fn provision(kind: &str, home: &Path, source: Option<&Path>) -> io::Result<()> {
    let Some(source) = source else {
        return Ok(());
    };
    if same_or_inside(home, &source) {
        return Err(io::Error::other(
            "an account's home cannot be the person's own",
        ));
    }
    for name in linked(kind) {
        let target = source.join(name);
        let link = home.join(name);
        if target.is_dir() && fs::symlink_metadata(&link).is_err() {
            if let Err(error) = link_dir(&link, &target) {
                tracing::warn!(target: "koru::accounts", %error, name, "folder not linked");
            }
        }
    }
    if kind == CLAUDE {
        // Claude Code asks a new home to pick a theme and log in before
        // anything else; the theme is the person's already, the login is
        // the sign-in tab's.
        let state = home.join(".claude.json");
        if !state.exists() {
            fs::write(
                &state,
                serde_json::to_vec_pretty(&serde_json::json!({ "hasCompletedOnboarding": true }))
                    .map_err(io::Error::other)?,
            )?;
        }
    }
    refresh_copies(kind, home, Some(source))
}

/// **Bring the copies up to date** (D2): at creation and before every
/// launch. A source that is gone removes nothing in the account; one that
/// cannot be read leaves the old copy.
pub(crate) fn refresh_copies(kind: &str, home: &Path, source: Option<&Path>) -> io::Result<()> {
    let Some(source) = source else {
        return Ok(());
    };
    match kind {
        CLAUDE => {
            copy_if_present(&source.join("CLAUDE.md"), &home.join("CLAUDE.md"))?;
            copy_if_present(
                &source.join("keybindings.json"),
                &home.join("keybindings.json"),
            )?;
            if let Ok(bytes) = fs::read(source.join("settings.json"))
                && let Ok(mut settings) = serde_json::from_slice::<serde_json::Value>(&bytes)
            {
                sanitize_claude_settings(&mut settings);
                write_if_changed(
                    &home.join("settings.json"),
                    &serde_json::to_vec_pretty(&settings).map_err(io::Error::other)?,
                )?;
            }
            // The person's own MCP servers are in their CLI's global state,
            // beside the login; only the servers are carried across.
            let state = claude_state_file(source);
            if let Some(servers) = state
                .as_deref()
                .and_then(|path| fs::read(path).ok())
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .and_then(|state| state.get("mcpServers").cloned())
            {
                let target = home.join(".claude.json");
                let mut mine = fs::read(&target)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                    .filter(serde_json::Value::is_object)
                    .unwrap_or_else(|| serde_json::json!({ "hasCompletedOnboarding": true }));
                if mine.get("mcpServers") != Some(&servers) {
                    mine["mcpServers"] = servers;
                    fs::write(
                        &target,
                        serde_json::to_vec_pretty(&mine).map_err(io::Error::other)?,
                    )?;
                }
            }
        }
        CODEX => {
            copy_if_present(&source.join("AGENTS.md"), &home.join("AGENTS.md"))?;
            let config = fs::read_to_string(source.join("config.toml")).unwrap_or_default();
            write_if_changed(
                &home.join("config.toml"),
                codex_config_with_file_store(&config).as_bytes(),
            )?;
        }
        _ => {}
    }
    Ok(())
}

/// Where Claude Code keeps its global state for the home `source`: inside
/// it when the home was named by `CLAUDE_CONFIG_DIR`, else `~/.claude.json`
/// beside the default `~/.claude`.
fn claude_state_file(source: &Path) -> Option<PathBuf> {
    let inside = source.join(".claude.json");
    if inside.is_file() {
        return Some(inside);
    }
    let beside = source.parent()?.join(".claude.json");
    beside.is_file().then_some(beside)
}

/// Claude's settings without what would outrank the account's login: an
/// API key helper, or a credential in its `env` (D10).
pub fn sanitize_claude_settings(settings: &mut serde_json::Value) {
    let Some(object) = settings.as_object_mut() else {
        return;
    };
    object.remove("apiKeyHelper");
    if let Some(env) = object.get_mut("env").and_then(|env| env.as_object_mut()) {
        for name in crate::outranking_variables(CLAUDE) {
            env.remove(*name);
        }
    }
}

/// **Codex keeps the account's login as a file** (D11): its credential store
/// is set to the file, so the login lives in the account's home and nowhere
/// shared, whatever the person's own config says. Top-level keys precede
/// every table in TOML, so the line goes first.
pub fn codex_config_with_file_store(config: &str) -> String {
    let mut out = String::from("cli_auth_credentials_store = \"file\"\n");
    for line in config.lines() {
        if line.trim_start().starts_with("cli_auth_credentials_store") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn copy_if_present(source: &Path, target: &Path) -> io::Result<()> {
    match fs::read(source) {
        Ok(bytes) => write_if_changed(target, &bytes),
        Err(_) => Ok(()),
    }
}

fn write_if_changed(target: &Path, bytes: &[u8]) -> io::Result<()> {
    if fs::read(target).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    fs::write(target, bytes)
}

fn normalized_path_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(&raw);
    let replaced = stripped.replace('\\', "/");
    let trimmed = replaced.trim_end_matches('/');
    if cfg!(any(windows, target_os = "macos")) {
        trimmed.to_ascii_lowercase()
    } else {
        trimmed.to_owned()
    }
}

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return ca == cb;
    }
    normalized_path_key(a) == normalized_path_key(b)
}

pub(crate) fn is_inside_dir(path: &Path, parent: &Path) -> bool {
    if let (Ok(cp), Ok(cparent)) = (fs::canonicalize(path), fs::canonicalize(parent)) {
        return cp.starts_with(&cparent);
    }
    let check = |p: &str, dir: &str| {
        p == dir
            || (p.len() > dir.len()
                && p.starts_with(dir)
                && p.as_bytes().get(dir.len()) == Some(&b'/'))
    };
    let p = normalized_path_key(path);
    let dir = normalized_path_key(parent);
    if check(&p, &dir) {
        return true;
    }
    if let Ok(cparent) = fs::canonicalize(parent) {
        let cdir = normalized_path_key(&cparent);
        if check(&p, &cdir) {
            return true;
        }
    }
    false
}

fn same_or_inside(path: &Path, other: &Path) -> bool {
    let (Ok(a), Ok(b)) = (fs::canonicalize(path), fs::canonicalize(other)) else {
        return false;
    };
    a.starts_with(&b) || b.starts_with(&a)
}

/// A directory link: a junction on Windows (no privilege needed), a
/// symbolic link elsewhere.
fn link_dir(link: &Path, target: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        let mut command = std::process::Command::new("cmd");
        command.raw_arg(format!(
            "/C mklink /J \"{}\" \"{}\"",
            link.display(),
            target.display()
        ));
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        crate::hide_window(&mut command);
        let status = command.status()?;
        if !status.success() || !link.exists() {
            return Err(io::Error::other("the folder link could not be made"));
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
}

/// Remove every directory link under `dir` without following it, so a
/// recursive delete can never reach into the person's own folders.
pub(crate) fn unlink_links(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            // A junction or a directory symlink is removed as a directory
            // entry; its target is untouched.
            if fs::remove_dir(&path).is_err() {
                let _ = fs::remove_file(&path);
            }
        } else if meta.is_dir() {
            unlink_links(&path);
        }
    }
}
