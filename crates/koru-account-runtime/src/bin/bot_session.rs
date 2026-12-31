// SPDX-License-Identifier: MPL-2.0
//! Native Pool-mode Cloud Bots carrier and resident operator. Account
//! operations run only in the existing Agent for this installation; no account
//! credentials leave Agent.

#[path = "bot_session/carrier.rs"]
mod carrier;
#[path = "bot_session/protocol.rs"]
mod protocol;
#[path = "bot_session/route.rs"]
mod route;
#[path = "bot_session/routines.rs"]
mod routines;
#[path = "bot_session/tools.rs"]
mod tools;

use koru_agent_wire::{
    AccountCommand, AccountOperationResult, AccountStage, AgentGreeting, BotSessionIntent,
    FRAME_VERSION, FromAgent, FromShell, PROTOCOL_VERSION, Push, Request, Response, ShellHello,
};
use koru_ipc::{Endpoint, frame};
use koru_network_iroh::bot_session::Dialer;
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

fn receive<T: serde::de::DeserializeOwned>(r: &mut impl Read) -> io::Result<T> {
    let (version, value) = frame::read_frame(r)?;
    if version != FRAME_VERSION {
        return Err(denied());
    }
    Ok(value)
}

pub(crate) enum Operation {
    List {
        expected: (u64, String),
        after: Option<String>,
    },
    Connect {
        intent: BotSessionIntent,
        desktop: bool,
        selector: String,
        client: String,
        pod_id: Option<String>,
    },
}

fn exchange(
    mut r: impl Read,
    mut w: impl Write,
    operation: Operation,
) -> io::Result<AccountOperationResult> {
    let send = |w: &mut dyn Write, command, expected_owner_scope, id| {
        frame::write_frame(
            &mut &mut *w,
            FRAME_VERSION,
            &FromShell::Request {
                id,
                body: Request::Account {
                    command,
                    expected_owner_scope,
                },
            },
        )?;
        w.flush()
    };
    frame::write_frame(
        &mut w,
        FRAME_VERSION,
        &ShellHello {
            product: "koru-bot-session".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            protocol_version: PROTOCOL_VERSION,
        },
    )?;
    w.flush()?;
    let AgentGreeting::Welcome(welcome) = receive(&mut r)? else {
        return Err(denied());
    };
    if welcome.protocol_version != PROTOCOL_VERSION {
        return Err(denied());
    }
    send(&mut w, AccountCommand::Status, None, 1)?;
    let mut current = None;
    let mut generation = None;
    let mut answer = None;
    for _ in 0..128 {
        match receive::<FromAgent>(&mut r)? {
            FromAgent::Response {
                id: 1,
                body: Response::Account { state },
            } if current.is_none() && state.stage == AccountStage::SignedIn => {
                let account = state.active_account_id.ok_or_else(denied)?;
                current = Some((state.active_scope, account.clone()));
                send(
                    &mut w,
                    match &operation {
                        Operation::List { expected, after }
                            if Some(expected) == current.as_ref() =>
                        {
                            AccountCommand::ListBotPods {
                                account,
                                after: after.clone(),
                            }
                        }
                        Operation::Connect {
                            intent,
                            desktop,
                            selector,
                            client,
                            pod_id,
                        } => AccountCommand::OpenBotSession {
                            account,
                            intent: *intent,
                            desktop: *desktop,
                            selector: selector.clone(),
                            client: client.clone(),
                            pod_id: pod_id.clone(),
                        },
                        _ => return Err(denied()),
                    },
                    Some(state.active_scope),
                    2,
                )?;
            }
            FromAgent::Response {
                id: 2,
                body:
                    Response::AccountQueued {
                        owner_scope,
                        generation: g,
                    },
            } if current.as_ref().map(|v| v.0) == Some(owner_scope) && generation.is_none() => {
                generation = Some(g);
            }
            FromAgent::Push {
                body:
                    Push::AccountResult {
                        owner_scope,
                        generation: g,
                        result,
                    },
            } if generation == Some(g)
                && current.as_ref().map(|v| v.0) == Some(owner_scope)
                && answer.is_none() =>
            {
                if !matches!(
                    (&operation, &result),
                    (
                        Operation::List { .. },
                        AccountOperationResult::BotPods { .. }
                    ) | (
                        Operation::Connect { .. },
                        AccountOperationResult::BotSession { .. }
                    )
                ) {
                    return Err(denied());
                }
                answer = Some(result);
                send(&mut w, AccountCommand::Status, None, 3)?;
            }
            FromAgent::Response {
                id: 3,
                body: Response::Account { state },
            } if state.stage == AccountStage::SignedIn
                && current
                    == Some((
                        state.active_scope,
                        state.active_account_id.clone().ok_or_else(denied)?,
                    )) =>
            {
                return answer.ok_or_else(denied);
            }
            FromAgent::Push {
                body: Push::AccountResult { .. },
            }
            | FromAgent::Response { .. } => return Err(denied()),
            _ => {}
        }
    }
    Err(denied())
}

fn resolve_root_from(
    env_root: Option<String>,
    channel_root: Option<PathBuf>,
) -> io::Result<PathBuf> {
    match env_root {
        Some(root) => {
            let path = PathBuf::from(root);
            if !path.is_absolute() {
                return Err(denied());
            }
            Ok(path)
        }
        None => channel_root.ok_or_else(denied),
    }
}

fn agent_endpoint_from(env_root: Option<String>, segment: &str) -> io::Result<Endpoint> {
    match env_root {
        Some(root) => {
            let path = Path::new(&root);
            if !path.is_absolute() {
                return Err(denied());
            }
            Endpoint::for_service_channel_root(koru_ipc::AGENT, segment, path).map_err(|_| denied())
        }
        None => Endpoint::for_service(koru_ipc::AGENT, segment).map_err(|_| denied()),
    }
}

fn resolve_root() -> io::Result<PathBuf> {
    resolve_root_from(
        koru_env::value(koru_env::name::KORU_ROOT),
        koru_channel::channel_root(),
    )
}

fn agent_endpoint() -> io::Result<Endpoint> {
    agent_endpoint_from(
        koru_env::value(koru_env::name::KORU_ROOT),
        koru_channel::segment(),
    )
}

pub(crate) fn authorize(operation: Operation) -> io::Result<AccountOperationResult> {
    let ep = agent_endpoint()?;
    let stream = koru_ipc::connect(&ep).map_err(|_| denied())?;
    koru_ipc::set_timeouts(&stream, Some(Duration::from_secs(15)));
    exchange(&stream, &stream, operation)
}

fn emit_status_line(event: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{event}");
    let _ = out.flush();
}

async fn run() -> u8 {
    let args = std::env::args().skip(1).collect::<Vec<_>>();

    if let [action, provider] = args.as_slice()
        && action == "move-tools"
    {
        let json = tools::inventory_json(provider);
        let mut out = io::stdout().lock();
        let _ = writeln!(out, "{json}");
        let _ = out.flush();
        return 0;
    }

    if let [action, selector] = args.as_slice()
        && action == "prepare"
    {
        let Ok(root) = resolve_root() else {
            return 2;
        };
        let state_dir = koru_agent_accounts::cloud_routes::state_dir(&root);
        let Ok(self_exe) = std::env::current_exe() else {
            return 2;
        };
        return route::run_prepare(&root, &state_dir, &self_exe, selector, emit_status_line);
    }

    if let [action, selector] = args.as_slice()
        && action == "host"
    {
        let Ok(protocol::ParsedRequest::Move(parsed)) = protocol::parse_request(selector) else {
            return 2;
        };
        let Ok(root) = resolve_root() else {
            return 2;
        };
        let state_dir = koru_agent_accounts::cloud_routes::state_dir(&root);
        let Ok(exe) = std::env::current_exe() else {
            return 2;
        };
        let Some(exe_dir) = exe.parent().map(Path::to_path_buf) else {
            return 2;
        };
        return route::run_host(root, state_dir, exe_dir, parsed, false, emit_status_line).await;
    }

    if let [action, bot_hex] = args.as_slice()
        && action == "rejoin-pool"
    {
        let Ok(root) = resolve_root() else {
            return 2;
        };
        let state_dir = koru_agent_accounts::cloud_routes::state_dir(&root);
        let Ok(exe) = std::env::current_exe() else {
            return 2;
        };
        let Some(exe_dir) = exe.parent().map(Path::to_path_buf) else {
            return 2;
        };
        return route::run_rejoin_pool(root, state_dir, exe_dir, bot_hex, emit_status_line).await;
    }

    match run_carrier_subcommand(&args).await {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

async fn run_carrier_subcommand(args: &[String]) -> io::Result<()> {
    if let [action, scope, account] = args
        && action == "pods"
    {
        let expected = (scope.parse().map_err(|_| denied())?, account.clone());
        let mut after = None;
        loop {
            let AccountOperationResult::BotPods { pods } = authorize(Operation::List {
                expected: expected.clone(),
                after: after.clone(),
            })?
            else {
                return Err(denied());
            };
            if pods.len() > 64 {
                return Err(denied());
            }
            for pod in &pods {
                if after.as_ref().is_some_and(|last| last >= &pod.id) {
                    return Err(denied());
                }
                after = Some(pod.id.clone());
                serde_json::to_writer(io::stdout(), pod)?;
                println!();
            }
            if pods.len() < 64 {
                return Ok(());
            }
        }
    }
    let (intent, mode, selector, pod_id) = match args {
        [intent, mode, selector] => (intent, mode, selector, None),
        [intent, mode, selector, pod]
            if intent == "login"
                && uuid::Uuid::parse_str(pod)
                    .is_ok_and(|id| !id.is_nil() && id.to_string() == *pod) =>
        {
            (intent, mode, selector, Some(pod.clone()))
        }
        _ => return Err(denied()),
    };
    let desktop = match mode.as_str() {
        "resident" => true,
        "light" => false,
        _ => return Err(denied()),
    };
    let intent = match intent.as_str() {
        "login" => BotSessionIntent::Login,
        "offer" => BotSessionIntent::Offer,
        "rejoin" => BotSessionIntent::Rejoin,
        _ => return Err(denied()),
    };
    let d = Dialer::new(koru_network_iroh::PRODUCTION_RELAY_URL).await?;
    let key = d.public_key();
    let input = selector.clone();
    let AccountOperationResult::BotSession { request, peer } = tokio::time::timeout(
        Duration::from_secs(30),
        tokio::task::spawn_blocking(move || {
            authorize(Operation::Connect {
                intent,
                desktop,
                selector: input,
                client: key,
                pod_id,
            })
        }),
    )
    .await
    .map_err(|_| denied())?
    .map_err(|_| denied())??
    else {
        return Err(denied());
    };
    let link = d.connect(&peer, &request, desktop, selector).await?;
    if intent == BotSessionIntent::Login {
        let (pipe, out) = tokio::io::duplex(16384);
        let forward = link.sign_in(
            pipe,
            matches!(
                selector.split('.').nth(3),
                Some("claude" | "antigravity" | "opencode")
            )
            .then(tokio::io::stdin),
        );
        let report = async {
            let mut input = tokio::io::BufReader::new(out.take(32769));
            let mut output = tokio::io::stdout();
            let mut line = String::new();
            let mut verified = false;
            while input.read_line(&mut line).await? > 0 {
                if verified || line.len() > 8192 || !line.ends_with('\n') {
                    return Err(denied());
                }
                if line == "KORU_SIGNED_IN\n" {
                    verified = true;
                } else if line.starts_with("KORU_LINK ")
                    || line.starts_with("KORU_DEVICE ")
                    || (line == "KORU_KEY_REQUIRED\n"
                        && selector.split('.').nth(3) == Some("opencode"))
                {
                    output.write_all(line.as_bytes()).await?;
                    output.flush().await?;
                } else {
                    return Err(denied());
                }
                line.clear();
            }
            if !verified {
                return Err(denied());
            }
            Ok(())
        };
        tokio::try_join!(forward, report)?;
        Ok(())
    } else {
        link.forward(tokio::io::stdin(), tokio::io::stdout()).await
    }
}

/// Prevent child processes spawned by `koru-bot-session` (detached `host`,
/// MCP tool servers, desktop viewer) from inheriting this process's piped
/// standard handles on Windows. Otherwise a long-lived child holds the write
/// end of `koru.exe`'s progress pipe open after `prepare` exits, stalling
/// `cloud_setup.rs` until its 340s timeout.
#[cfg(windows)]
pub(crate) fn clear_std_handle_inheritance() {
    use windows_sys::Win32::Foundation::{
        HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
    };
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    for std_id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: Querying and clearing inheritance on our own standard
        // handles only; null and invalid handles are skipped.
        unsafe {
            let handle = GetStdHandle(std_id);
            if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                let _ = SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn clear_std_handle_inheritance() {}

fn main() -> std::process::ExitCode {
    clear_std_handle_inheritance();
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    else {
        return std::process::ExitCode::from(2);
    };
    let code = runtime.block_on(run());
    // A console pipe read cannot be cancelled on every Windows build.
    runtime.shutdown_background();
    std::process::ExitCode::from(code)
}

#[cfg(test)]
#[path = "bot_session/tests.rs"]
mod tests;
