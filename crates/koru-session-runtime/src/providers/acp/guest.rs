// SPDX-License-Identifier: MPL-2.0
//! No credentials or model requests. Probe a pinned read-only image and
//! retire its process group before reporting an ACP handshake.
use super::*;
use crate::providers::{
    codex::ProviderGroup,
    process::{ProcessTree, TransportWake},
};
use std::{path::Path, process::Command};

fn route(kind: &str) -> Option<AcpRoute> {
    Some(match kind {
        "claude" => AcpRoute::claude_code(),
        "opencode" => AcpRoute::opencode(),
        "kimi" => AcpRoute::kimi(),
        "grok" => AcpRoute::grok(),
        "antigravity" => AcpRoute::antigravity(),
        "devin" => AcpRoute::devin(),
        _ => return None,
    })
}

/// Exact versions packaged for the Linux qualification image. A desktop
/// registration alone never enables a launch in a guest.
pub fn guest_acp_version(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "claude" => koru_session_profiles::CLAUDE_ADAPTER_VERSION,
        "opencode" => "1.19.6",
        "kimi" => "2.6.0",
        "grok" => "2.0.21",
        "devin" => "3000.17.16",
        "antigravity" => "1.2.1",
        _ => return None,
    })
}

/// Only the offline image has the root-owned marker and matching binaries.
/// No authorization, tools, account overrides or desktop fallback.
pub fn probe_guest_acp(kind: &str, incarnation: [u8; 16]) -> Result<Option<u64>, ProviderFailure> {
    probe(kind, incarnation, false).map(|(peak, _)| peak)
}

/// Only closed classifications leave the provider boundary.
#[derive(Debug, PartialEq, Eq)]
pub enum GuestSession {
    Created,
    SignInRequired,
    Refused,
}

pub fn probe_guest_session(
    kind: &str,
    incarnation: [u8; 16],
) -> Result<(Option<u64>, GuestSession), ProviderFailure> {
    if !matches!(kind, "opencode" | "grok" | "antigravity")
        || !Path::new("/etc/koru-session-probe").is_file()
    {
        return Err(handshake_rejected());
    }
    let (peak, session) = probe(kind, incarnation, true)?;
    Ok((peak, session.ok_or_else(handshake_rejected)?))
}

fn probe(
    kind: &str,
    incarnation: [u8; 16],
    create: bool,
) -> Result<(Option<u64>, Option<GuestSession>), ProviderFailure> {
    let route = route(kind).ok_or_else(handshake_rejected)?;
    if incarnation == [0; 16] || !Path::new("/etc/koru-acp-probe").is_file() {
        return Err(handshake_rejected());
    }
    // The app preview carries the same OpenCode build as the desktop.
    // Keep the standalone qualification image on its original pin.
    let preview_opencode = kind == "opencode"
        && std::fs::read_to_string("/etc/koru-preview").as_deref().ok() == Some("opencode\n");
    let version = if preview_opencode {
        "2.4.5"
    } else {
        guest_acp_version(kind).ok_or_else(handshake_rejected)?
    };
    // Grok omits agentInfo. Antigravity has a different desktop binary.
    // Compare the immutable image bytes before launching either one.
    let digest = match kind {
        "opencode" if preview_opencode => Some((
            "/cli/opencode",
            "2447043d446e3de367d76f2b9b46983d317c53ec058e020178b13ec096c02181",
        )),
        "grok" => Some((
            "/cli/grok",
            "c2e1e0e9b2fdc73e22ca750b739661e937f235ae5813dd2c4549c350f55bc08a",
        )),
        "antigravity" => Some((
            "/cli/agy_acp_server.par",
            "adbf34295671d1fd68b347efe4e4e2587816023cf41b9eff92c451834eb3de95",
        )),
        "devin" => Some((
            "/cli/devin",
            "2882fbaedbfe743629d2d2ac1fe5cfd259bf01a3121a5c3edf06c24f122347bd",
        )),
        _ => None,
    };
    if let Some((path, expected)) = digest {
        let actual = std::fs::File::open(path)
            .and_then(|mut file| {
                use sha2::{Digest, Sha256};
                let mut hash = Sha256::new();
                std::io::copy(&mut file, &mut hash)?;
                Ok(format!("{:x}", hash.finalize()))
            })
            .map_err(|_| handshake_rejected())?;
        if actual != expected {
            return Err(handshake_rejected());
        }
    }
    let pin = ProviderVersion::from_str(version).map_err(|_| handshake_rejected())?;
    // The guest launches the digest-pinned 1.2.1 server directly.
    // Desktop version ranges apply to the new agy CLI, a different binary.
    if kind != "antigravity" && !route.supports(&pin) {
        return Err(handshake_rejected());
    }
    let mut command = Command::new("/usr/libexec/koru-codex-launch");
    command
        .env_clear()
        .current_dir("/")
        .args(["--probe-acp", kind]);
    let group = ProviderGroup::probe(
        incarnation,
        &mut command,
        Instant::now() + Duration::from_secs(15),
    )
    .map_err(|e| ProviderFailure::io(ProviderStage::Spawn, &e))?;
    let result = (|| {
        let mut rpc = StdioJsonRpc::spawn_prepared(
            command,
            ProcessTree {
                restricted: Some(group),
            },
            1024 * 1024,
            4096,
            TransportWake::provider_default(),
        )?;
        let result = initialize(&mut rpc, &route, version).and_then(|()| {
            if create {
                session(&mut rpc).map(Some)
            } else {
                Ok(None)
            }
        });
        rpc.terminate()?;
        result
    })();
    let peak = std::fs::read_to_string(format!(
        "/sys/fs/cgroup/fixture/providers-{:032x}/memory.peak",
        u128::from_be_bytes(incarnation)
    ))
    .ok()
    .and_then(|s| s.trim().parse().ok());
    RestrictedCodex::retire(incarnation)
        .map_err(|e| ProviderFailure::io(ProviderStage::Shutdown, &e))?;
    result.map(|session| (peak, session))
}

fn session(rpc: &mut dyn JsonRpcTransport) -> Result<GuestSession, ProviderFailure> {
    rpc.send(&json!({"jsonrpc":"2.0","id":2,"method":"session/new",
        "params":{"cwd":"/run/koru-cli/scratch","mcpServers":[]}}))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    for _ in 0..64 {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let TransportReceive::Frame(frame) = rpc.receive(left)? else {
            break;
        };
        // A provider may publish progress before the response. Do not
        // acknowledge a permission, terminal, file or other client request.
        if frame["jsonrpc"] == "2.0"
            && frame.get("id").is_none()
            && frame.get("result").is_none()
            && frame.get("error").is_none()
            && frame.get("method").is_some_and(Value::is_string)
        {
            continue;
        }
        return session_response(&frame);
    }
    Err(handshake_rejected())
}

fn session_response(frame: &Value) -> Result<GuestSession, ProviderFailure> {
    if frame["jsonrpc"] != "2.0"
        || frame["id"] != 2
        || frame.get("method").is_some()
        || frame.get("result").is_some() == frame.get("error").is_some()
    {
        return Err(handshake_rejected());
    }
    if let Some(error) = frame.get("error") {
        let code = error["code"].as_i64().ok_or_else(handshake_rejected)?;
        if !error["message"].is_string() {
            return Err(handshake_rejected());
        }
        return Ok(if code == -32000 {
            GuestSession::SignInRequired
        } else {
            GuestSession::Refused
        });
    }
    let result = &frame["result"];
    decode::<acp::NewSessionResponse>(result).map_err(|_| handshake_rejected())?;
    if result["sessionId"]
        .as_str()
        .is_none_or(|s| s.trim().is_empty())
    {
        return Err(handshake_rejected());
    }
    Ok(GuestSession::Created)
}

fn initialize(
    rpc: &mut dyn JsonRpcTransport,
    route: &AcpRoute,
    version: &str,
) -> Result<(), ProviderFailure> {
    rpc.send(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":ACP_PROTOCOL_VERSION,"clientInfo":{"name":"koru","version":env!("CARGO_PKG_VERSION")},
        "clientCapabilities":{}
    }}))?;
    let TransportReceive::Frame(frame) = rpc.receive(Duration::from_secs(12))? else {
        return Err(handshake_rejected());
    };
    check(&frame, route, version)
}

fn check(frame: &Value, route: &AcpRoute, version: &str) -> Result<(), ProviderFailure> {
    let result = &frame["result"];
    if frame["jsonrpc"] != "2.0"
        || frame["id"] != 1
        || frame.get("method").is_some()
        || frame.get("error").is_some()
        || result["protocolVersion"] != ACP_PROTOCOL_VERSION
        || (!(route.is_grok() && result.get("agentInfo").is_none())
            && result["agentInfo"]["version"] != version)
    {
        return Err(handshake_rejected());
    }
    decode::<acp::InitializeResponse>(result).map_err(|_| handshake_rejected())?;
    if route.dialect == routes::AcpDialect::Antigravity
        && result["agentInfo"]["name"] != "antigravity-acp"
    {
        return Err(handshake_rejected());
    }
    if route.is_claude() {
        claude::validate_handshake(result, &version.parse().map_err(|_| handshake_rejected())?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
