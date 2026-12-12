// SPDX-License-Identifier: MPL-2.0
//! Single interactive qualification session. Only the trusted worker opens
//! the control connection, before launching the unprivileged provider.
use koru_session_protocol::{AgentEvent, AgentTurnId, SessionId};
use koru_session_runtime::providers::{
    AgentControl, AgentInput, AgentStart, ManagedProviderFactory, ManagedProviderRequest,
    ProviderFailure, RestrictedCodex,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    time::{Duration, Instant},
};

type Outcome = Result<(), &'static str>;
fn send(socket: &mut TcpStream, message: Value) -> Outcome {
    writeln!(socket, "{message}").map_err(|_| "disconnected")
}

pub(super) fn run(factory: RestrictedCodex, mut request: ManagedProviderRequest) -> &'static str {
    let Ok(mut stream) =
        TcpStream::connect_timeout(&"192.0.2.1:9040".parse().unwrap(), Duration::from_secs(3))
    else {
        return "control_unavailable";
    };
    let deadline = Instant::now() + Duration::from_secs(115);
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    request.selection.as_mut().unwrap().model = Some("gpt-5.5".parse().unwrap());
    let result = match factory.create(request) {
        Err(_) => Err("probe_failed"),
        Ok(mut provider) => {
            let result = session(&mut stream, provider.control.as_mut(), deadline);
            match provider.control.shutdown() {
                Err(error) if !error.ended_by_force() => Err("cleanup_failed"),
                _ => result,
            }
        }
    };
    let outcome = result.err().unwrap_or("closed");
    let _ = send(&mut stream, json!({"end":outcome}));
    outcome
}

fn session(socket: &mut TcpStream, control: &mut dyn AgentControl, deadline: Instant) -> Outcome {
    control
        .start(AgentStart::fresh(SessionId::mint(), None))
        .map_err(|e| {
            let _ = send(
                socket,
                json!({"stage":format!("{:?}",e.stage),"reason":format!("{:?}",e.diagnostic),
                    "code":format!("{:?}",e.code)}),
            );
            "startup_failed"
        })?;
    let mut reader = BufReader::new(socket.try_clone().map_err(|_| "disconnected")?);
    while Instant::now() < deadline {
        send(socket, json!({"ready":true}))?;
        socket
            .set_read_timeout(Some(deadline.saturating_duration_since(Instant::now())))
            .map_err(|_| "timeout")?;
        let mut input = String::new();
        reader
            .by_ref()
            .take(49153)
            .read_line(&mut input)
            .map_err(|_| "timeout")?;
        if input.len() > 49152 || !input.ends_with('\n') {
            return Err("disconnected");
        }
        let request: Option<String> = serde_json::from_str(&input).map_err(|_| "invalid_prompt")?;
        let Some(text) = request else { return Ok(()) };
        if text.trim().is_empty() || text.len() > 8192 {
            return Err("invalid_prompt");
        }
        let turn_id = AgentTurnId::mint();
        control
            .submit(AgentInput {
                turn_id: turn_id.clone(),
                text,
                mode: Some("auto-review".parse().unwrap()),
                fast: None,
                reasoning: None,
                model: None,
                attachments: vec![],
                references: vec![],
                skills: vec![],
            })
            .map_err(|_| "submit_failed")?;
        let mut answer = String::new();
        loop {
            if Instant::now() >= deadline {
                return Err("timeout");
            }
            let event = control
                .next_event(Duration::from_millis(150))
                .map_err(|_: ProviderFailure| "provider_failed")?;
            match event {
                Some(AgentEvent::MessageDelta { turn_id: id, text }) if id == turn_id => {
                    if answer.len() + text.len() > 65536 {
                        return Err("answer_limit");
                    }
                    answer.push_str(&text);
                }
                Some(AgentEvent::TurnCompleted { turn_id: id }) if id == turn_id => {
                    if answer.trim().is_empty() {
                        return Err("empty_answer");
                    }
                    send(socket, json!({"answer":answer}))?;
                    break;
                }
                Some(
                    AgentEvent::TurnFailed { .. }
                    | AgentEvent::TurnCancelled { .. }
                    | AgentEvent::ApprovalRequired { .. }
                    | AgentEvent::QuestionsRequired { .. }
                    | AgentEvent::ChildSessionCreated { .. }
                    | AgentEvent::ModeChanged { .. },
                ) => return Err("turn_failed"),
                _ => {}
            }
        }
    }
    Err("timeout")
}
