// SPDX-License-Identifier: MPL-2.0
//! One disposable carrier per cloud connection. Account operations run
//! only in the existing Agent for this installation. No credential I/O.
use koru_agent_wire::{
    AccountCommand, AccountOperationResult, AccountStage, AgentGreeting, BotSessionIntent,
    FRAME_VERSION, FromAgent, FromShell, PROTOCOL_VERSION, Push, Request, Response, ShellHello,
};
use koru_ipc::{Endpoint, frame};
use koru_network_iroh::bot_session::Dialer;
use std::{
    io::{self, Read, Write},
    path::Path,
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

enum Operation {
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

fn authorize(operation: Operation) -> io::Result<AccountOperationResult> {
    let root = koru_env::value(koru_env::name::KORU_ROOT).ok_or_else(denied)?;
    if !Path::new(&root).is_absolute() {
        return Err(denied());
    }
    let ep = Endpoint::for_service_root(koru_ipc::AGENT, koru_channel::segment(), Path::new(&root))
        .map_err(|_| denied())?;
    let stream = koru_ipc::connect(&ep).map_err(|_| denied())?;
    koru_ipc::set_timeouts(&stream, Some(Duration::from_secs(15)));
    exchange(&stream, &stream, operation)
}

async fn run() -> io::Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if let [action, scope, account] = args.as_slice()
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
    let (intent, mode, selector, pod_id) = match args.as_slice() {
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
fn main() -> std::process::ExitCode {
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    else {
        return std::process::ExitCode::FAILURE;
    };
    let result = runtime.block_on(run());
    // A console pipe read cannot be cancelled on every Windows build.
    runtime.shutdown_background();
    if result.is_ok() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
#[cfg(test)]
#[path = "bot_session/tests.rs"]
mod tests;
