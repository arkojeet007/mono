// SPDX-License-Identifier: MPL-2.0
//! Short-lived browser challenges. The URL never enters the transcript,
//! VM launch arguments, a persisted dialog subject or a diagnostic message.
//! Only an explicit click hands it to the Windows browser launcher.
use super::{Check, MainView, Stage};
use crate::mainview::trash::ConfirmSubject;
use std::sync::mpsc;

pub(in crate::mainview) enum Progress {
    Stage(Stage),
    Challenge(SignIn),
}

pub(in crate::mainview) struct SignIn {
    provider: String,
    url: String,
    device: Option<String>,
    answers: mpsc::Sender<String>,
    opened: bool,
}

impl SignIn {
    pub(super) fn dialog(&self, name: &str) -> (koru_ui::Confirm, ConfirmSubject) {
        let (title, body, action) = if self.opened && self.provider == "claude" {
            ("Finish signing in to Claude", "If Claude shows a sign-in code, copy it in your browser, then paste it here using the button below. Otherwise wait for verification.".into(), "Paste code")
        } else if self.opened && self.device.is_none() {
            ("Waiting for sign-in", "Finish signing in using your browser. Koru will check the connection and continue the move.".into(), "Reopen browser")
        } else if let Some(code) = &self.device {
            (
                "Sign in to Codex",
                format!(
                    "Open ChatGPT in your browser and enter {code}. Keep this code private. Koru will continue the move when you finish."
                ),
                "Open browser",
            )
        } else {
            let title = if self.provider == "grok" {
                "Sign in to Grok"
            } else {
                "Sign in to Claude"
            };
            let via = if self.provider == "grok" {
                "Grok uses Cursor for sign-in. "
            } else {
                ""
            };
            (
                title,
                format!(
                    "{via}Connect this bot’s cloud computer using your browser. Koru will continue the move when you finish."
                ),
                "Sign in",
            )
        };
        let title = if name.is_empty() {
            title.to_owned()
        } else {
            format!("{title} · {name}")
        };
        (
            koru_ui::Confirm::asking(title, body, action, "Cancel"),
            ConfirmSubject::CloudSignIn,
        )
    }
}

impl MainView {
    pub(in crate::mainview) fn answer_cloud_signin(&mut self, yes: bool) -> bool {
        let (signin, name) = if let Some(id) = self.cloud_watch.prompt {
            let Some(job) = self.cloud_watch.moves.get_mut(&id) else {
                return true;
            };
            (&mut job.signin, job.approved.config.name.as_str())
        } else if let Some(Check::Startup { signin, .. }) = &mut self.cloud_check {
            (signin, "")
        } else {
            return true;
        };
        let Some(mut current) = signin.take() else {
            return true;
        };
        if !yes {
            self.cloud_watch.prompt = None;
            // Dropping the sender closes the guest's private input stream.
            self.cloud_stage(Stage::Cancelled);
            return true;
        }
        if current.opened && current.provider == "claude" {
            if let koru_clipboard::TextPayload::Text(text) = koru_clipboard::system().text()
                && valid_code(text.trim())
            {
                let _ = current.answers.send(text.trim().to_owned());
                self.cloud_watch.prompt = None;
                self.cloud_stage(Stage::SigningIn);
                return true;
            }
            self.toast = Some((
                koru_ui::Toast::new(
                    "Copy the Claude sign-in code first.".into(),
                    None,
                    std::time::Instant::now(),
                ),
                super::ToastPayload::None,
            ));
        } else if koru_editor::browser::open(&current.url).is_ok() {
            current.opened = true;
        } else {
            self.toast = Some((
                koru_ui::Toast::new(
                    "Couldn’t open your browser. Try again.".into(),
                    None,
                    std::time::Instant::now(),
                ),
                super::ToastPayload::None,
            ));
        }
        self.confirm = Some(current.dialog(name));
        *signin = Some(current);
        true
    }
}

fn valid_code(code: &str) -> bool {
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
pub(super) fn run(selector: &str, send: impl Fn(Progress)) -> std::io::Result<Stage> {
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
    let mut child = Command::new(env::current_exe()?.with_file_name("cloud_peer.exe"))
        .arg(command)
        .arg(request)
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
            return Ok(Stage::ChatUnavailable);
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
