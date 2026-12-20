// SPDX-License-Identifier: MPL-2.0
//! Short-lived browser challenges. The URL never enters the transcript,
//! VM launch arguments, a persisted dialog subject or a diagnostic message.
//! Only an explicit click hands it to the Windows browser launcher.
use super::Stage;
use std::sync::mpsc;

pub(in crate::mainview) enum Progress {
    Stage(Stage),
    Challenge(SignIn),
}

pub(in crate::mainview) struct SignIn {
    pub(super) provider: String,
    pub(super) url: String,
    pub(super) device: Option<String>,
    pub(super) answers: mpsc::Sender<String>,
    pub(super) opened: bool,
    pub(super) deadline: std::time::Instant,
}
impl SignIn {
    pub(super) fn profile_key(&self) -> &'static str {
        match self.provider.as_str() {
            "grok" => "grok",
            "claude" => "claude",
            "codex" => "codex",
            _ => "",
        }
    }
    pub(super) fn provider_name(&self) -> &'static str {
        match self.provider.as_str() {
            "grok" => "Grok",
            "claude" => "Claude",
            "codex" => "Codex",
            _ => "provider",
        }
    }
}

pub(super) fn valid_code(code: &str) -> bool {
    (20..=512).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-#.".contains(&b))
}

fn allowed(kind: &str, text: &str) -> bool {
    if text.len() > 8192 || !text.bytes().all(|c| c.is_ascii_graphic() && c != b'\\') {
        return false;
    }
    let Ok(url) = url::Url::parse(text) else {
        return false;
    };
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    match (kind, url.host_str(), url.path()) {
        ("grok", Some("cursor.com"), "/api/auth/login")
        | (
            "claude",
            Some("claude.ai" | "claude.com" | "platform.claude.com" | "console.anthropic.com"),
            "/oauth/authorize" | "/cai/oauth/authorize",
        ) => url.query().is_some(),
        _ => false,
    }
}

fn device(value: &str) -> bool {
    matches!(value.len(), 9 | 10)
        && value.bytes().enumerate().all(|(i, c)| {
            if i == 4 {
                c == b'-'
            } else {
                c.is_ascii_uppercase() || c.is_ascii_digit()
            }
        })
}

#[cfg(not(test))]
pub(super) fn run(
    selector: &str,
    destination: Option<uuid::Uuid>,
    send: impl Fn(Progress),
) -> std::io::Result<Stage> {
    use std::{
        env,
        io::{self, BufRead, Read, Write},
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let Some(selection) = super::MoveSelection::parse(selector) else {
        return Ok(Stage::Failed);
    };
    if !selection.admitted(&super::Routes::read()?) {
        return Ok(Stage::Busy);
    }
    let kind = selection.provider;
    let (command, request) = selection.signin();
    // The matching companion resolves the same destination as the move.
    // Never try a second sign-in path after a missing or outdated helper.
    let exe = env::current_exe()?;
    let pool = selection.target == "s1" && exe.with_file_name("agent37.pool").is_file();
    if pool != destination.is_some() {
        return Ok(Stage::Failed);
    }
    let mut login = if pool {
        let light = selector
            .split(".tools-")
            .next()
            .is_some_and(|s| s.ends_with(".light"));
        let mut cmd = Command::new(exe.with_file_name("koru-bot-session.exe"));
        cmd.args(["login", if light { "light" } else { "resident" }]);
        cmd
    } else {
        let mut cmd = Command::new(exe.with_file_name("cloud_peer.exe"));
        cmd.arg(command);
        cmd
    };
    login.arg(request);
    if let Some(pod) = destination {
        login.arg(pod.to_string());
    }
    let mut child = login
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x08000000)
        .spawn()?;
    let out = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(1);
    let provider = kind.to_string();
    std::thread::spawn(move || {
        for line in io::BufReader::new(out.take(512 * 1024))
            .lines()
            .map_while(Result::ok)
        {
            let url = line.strip_prefix("KORU_LINK ").unwrap_or(&line);
            if provider == "codex" {
                if let Some(code) = line.strip_prefix("KORU_DEVICE ").filter(|v| device(v)) {
                    let _ = tx.try_send((
                        "https://auth.openai.com/codex/device".to_owned(),
                        Some(code.to_owned()),
                    ));
                }
            } else if allowed(&provider, url) {
                let _ = tx.try_send((url.to_owned(), None));
            }
        }
    });
    let mut answers = None;
    let mut offered = false;
    let mut cancelled = false;
    let deadline = Instant::now() + Duration::from_secs(365);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(if cancelled {
                Stage::Cancelled
            } else if status.success() && (offered || selection.target == "s1") {
                Stage::SignedIn
            } else if status.code() == Some(75) {
                Stage::Busy
            } else {
                Stage::ChatUnavailable
            });
        }
        if Instant::now() >= deadline {
            drop(child.stdin.take());
            let _ = child.kill();
            let _ = child.wait();
            return Ok(if cancelled {
                Stage::Cancelled
            } else if offered {
                Stage::Expired
            } else {
                Stage::ChatUnavailable
            });
        }
        if !offered && let Ok((url, device)) = rx.try_recv() {
            let (sender, receiver) = mpsc::channel::<String>();
            answers = Some(receiver);
            offered = true;
            send(Progress::Challenge(SignIn {
                provider: kind.to_string(),
                url,
                device,
                answers: sender,
                deadline,
                opened: false,
            }));
        }
        if let Some(input) = &answers {
            match input.try_recv() {
                Ok(code) => {
                    answers = None;
                    if kind == "claude"
                        && valid_code(&code)
                        && let Some(pipe) = child.stdin.as_mut()
                    {
                        let _ = writeln!(pipe, "{code}");
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    drop(child.stdin.take());
                    if pool {
                        let _ = child.kill();
                    }
                    cancelled = true;
                    answers = None;
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

#[cfg(test)]
mod tests;
