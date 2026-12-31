// SPDX-License-Identifier: MPL-2.0
//! Move-time MCP tool catalog discovery, Cloud MCP PKCE OAuth, SSRF-safe public
//! HTTPS MCP client, and local stdio MCP proxy. Port of `move_tools.py` and
//! `route.py`'s `Connection`/`SelectedTools`, with Cloud origins derived
//! dynamically from `koru-env` (zero hardcoded service domains).

use super::protocol::{
    RouteInfo, canonical_json_bytes, hex_encode, is_lower_hex, random_bytes, read_optional_bounded,
    sha256_hex,
};
use base64::Engine as _;
use koru_account_wire::app_connections::{
    AUTHORIZE_PATH, OAUTH_SCOPES, REGISTER_PATH, REVOKE_PATH, TOKEN_PATH,
};
use reqwest::blocking::Client;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use url::Url;
use uuid::Uuid;

const MAX_CONFIG_BYTES: usize = 4 * 1024 * 1024;
const MAX_RESPONSE_BUDGET: usize = 1024 * 1024;
const MAX_OAUTH_RESPONSE_BYTES: usize = 32 * 1024;
const MAX_STDIO_LINE_BYTES: usize = 1024 * 1024;
const MAX_TOOLS_CATALOG_BYTES: usize = 120_000;
const MAX_CALL_ARGS_BYTES: usize = 32_768;
const MAX_TOOL_CONTENT_BYTES: usize = 150_000;

pub struct KnownConnection {
    pub key: &'static str,
    pub title: &'static str,
    pub host: &'static str,
    pub path: &'static str,
    pub allowed: &'static [&'static str],
}

pub const KNOWN_CONNECTIONS: &[KnownConnection] = &[
    KnownConnection {
        key: "treg",
        title: "Treg",
        host: "treg.to",
        path: "/mcp/",
        allowed: &[
            "my_tools",
            "catalog_search",
            "catalog_get",
            "call",
            "call_result",
            "balance",
            "resources_list",
        ],
    },
    KnownConnection {
        key: "context7",
        title: "Context7",
        host: "mcp.context7.com",
        path: "/mcp",
        allowed: &["resolve-library-id", "query-docs"],
    },
    KnownConnection {
        key: "learn",
        title: "Microsoft Learn",
        host: "learn.microsoft.com",
        path: "/api/mcp",
        allowed: &[
            "microsoft_docs_search",
            "microsoft_docs_fetch",
            "microsoft_code_sample_search",
        ],
    },
];

fn find_known(key: &str) -> Option<&'static KnownConnection> {
    KNOWN_CONNECTIONS.iter().find(|k| k.key == key)
}

/// Cloud MCP resource and OAuth issuer derived dynamically from `koru-env`.
/// Absent whenever the build has no configured Koru Cloud origin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudMcpConfig {
    pub issuer_origin: String,
    pub issuer_host: String,
    pub mcp_host: String,
    pub mcp_path: String,
    pub resource: String,
}

impl CloudMcpConfig {
    /// Derive Cloud MCP endpoints from `koru-env` (`KORU_PUBLIC_API_ORIGIN`,
    /// `KORU_PUBLIC_API_ISSUER`, and optional `KORU_PUBLIC_API_CREDENTIAL_ROLLOUT`).
    pub fn from_env() -> Option<Self> {
        let origin = koru_env::cloud_origin();
        let issuer = koru_env::value(koru_env::name::KORU_PUBLIC_API_ISSUER);
        let rollout = koru_env::value(koru_env::name::KORU_PUBLIC_API_CREDENTIAL_ROLLOUT);
        Self::resolve(origin.as_deref(), issuer.as_deref(), rollout.as_deref())
    }

    pub fn resolve(
        cloud_origin: Option<&str>,
        issuer_env: Option<&str>,
        rollout_json: Option<&str>,
    ) -> Option<Self> {
        let origin = cloud_origin?.trim();
        let (origin_host, _) = parse_https_origin_host(origin)?;
        let mcp_host = derive_mcp_host(&origin_host)?;

        let rollout_issuer = rollout_json
            .and_then(|raw| koru_account_session::RegionalCredentialPolicy::parse(raw).ok())
            .map(|p| p.regional_issuer);
        let issuer_candidate = rollout_issuer
            .as_deref()
            .or(issuer_env.map(str::trim).filter(|s| !s.is_empty()))
            .unwrap_or(origin);
        let (issuer_host, issuer_origin) = parse_https_origin_host(issuer_candidate)?;

        let mcp_path = "/mcp".to_owned();
        let resource = format!("https://{mcp_host}{mcp_path}");
        Some(Self {
            issuer_origin,
            issuer_host,
            mcp_host,
            mcp_path,
            resource,
        })
    }
}

fn parse_https_origin_host(raw: &str) -> Option<(String, String)> {
    let url = Url::parse(raw).ok()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.port(), None | Some(443))
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    if !valid_dns_hostname(&host) {
        return None;
    }
    if let Ok(ip) = host.parse::<IpAddr>()
        && !is_public_ip(ip)
    {
        return None;
    }
    Some((host.clone(), format!("https://{host}")))
}

fn derive_mcp_host(api_host: &str) -> Option<String> {
    let domain = api_host
        .strip_prefix("api.")
        .or_else(|| api_host.split_once(".api.").map(|(_, rest)| rest))?;
    if !valid_dns_hostname(domain) {
        return None;
    }
    Some(format!("mcp.{domain}"))
}

fn valid_dns_hostname(host: &str) -> bool {
    !host.is_empty()
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
}

/// Strictly check whether `ip` is a globally routable public IP address,
/// matching Python's `ipaddress.is_global && !(multicast|reserved|loopback|link_local)`.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_ipv4(mapped);
            }
            is_public_ipv6(v6)
        }
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    if a == 0 // "this network" (RFC 1122)
        || ip.is_private() // 10/8, 172.16/12, 192.168/16
        || (a == 100 && (64..=127).contains(&b)) // RFC 6598 shared address space (CGNAT)
        || ip.is_loopback() // 127/8
        || ip.is_link_local() // 169.254/16
        || (a == 192 && b == 0 && c == 0) // RFC 6890 IETF protocol assignments
        || ip.is_documentation() // RFC 5737 documentation ranges
        || (a == 198 && (b == 18 || b == 19)) // RFC 2544 benchmarking range
        || ip.is_multicast() // 224/4
        || a >= 240 // 240/4 reserved & broadcast
        || ip.is_broadcast()
    {
        return false;
    }
    true
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return false;
    }
    let segs = ip.segments();
    // Only global unicast (2000::/3) is globally routable.
    if (segs[0] & 0xe000) != 0x2000 {
        return false;
    }
    // Exclude non-global subranges inside 2000::/3:
    // - 2001::/32 (Teredo)
    // - 2001:2::/48 (Benchmarking)
    // - 2001:10::/28, 2001:20::/28 (ORCHID / ORCHIDv2)
    // - 2001:db8::/32 (Documentation)
    // - 2002::/16 (6to4)
    if segs[0] == 0x2001 {
        if segs[1] == 0x0000
            || (segs[1] == 0x0002 && segs[2] == 0x0000)
            || (segs[1] & 0xfff0) == 0x0010
            || (segs[1] & 0xfff0) == 0x0020
            || segs[1] == 0x0db8
        {
            return false;
        }
    }
    if segs[0] == 0x2002 {
        return false;
    }
    true
}

fn build_public_https_client(host: &str, timeout: Duration) -> Result<Client, String> {
    let addrs: Vec<SocketAddr> = (host, 443)
        .to_socket_addrs()
        .map_err(|_| "DNS lookup failed".to_string())?
        .collect();
    if addrs.is_empty() || addrs.iter().any(|addr| !is_public_ip(addr.ip())) {
        return Err("Non-public address refused".into());
    }
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .resolve_to_addrs(host, &addrs)
        .connect_timeout(timeout)
        .timeout(timeout)
        .build()
        .map_err(|_| "HTTPS client build failed".into())
}

fn oauth_api(issuer_host: &str, action: &str, data: &Value) -> Result<Value, String> {
    let path = match action {
        "register" => REGISTER_PATH,
        "token" => TOKEN_PATH,
        "revoke" => REVOKE_PATH,
        _ => return Err("unknown oauth action".into()),
    };
    let client = build_public_https_client(issuer_host, Duration::from_secs(10))?;
    let url = format!("https://{issuer_host}{path}");
    let request = if action == "register" {
        let body = serde_json::to_vec(data).map_err(|_| "oauth json encode failed")?;
        client
            .post(&url)
            .header("Content-Type", "application/json")
            .body(body)
    } else {
        let obj = data.as_object().ok_or("oauth form data must be object")?;
        let mut form = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in obj {
            let s = v.as_str().ok_or("oauth form value must be string")?;
            form.append_pair(k, s);
        }
        client
            .post(&url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form.finish())
    };
    let mut response = request.send().map_err(|_| "oauth request failed")?;
    let status = response.status().as_u16();
    if !matches!(status, 200 | 201 | 204) {
        return Err("oauth request refused".into());
    }
    if action == "revoke" {
        return Ok(json!({}));
    }
    let mut bytes = Vec::new();
    response
        .by_ref()
        .take(MAX_OAUTH_RESPONSE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "oauth read failed")?;
    if bytes.len() > MAX_OAUTH_RESPONSE_BYTES {
        return Err("oauth response oversized".into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "oauth response invalid json".into())
}

/// Validate an OAuth loopback callback query string.
/// Returns `Ok(Some(code))` on grant, `Ok(Some(""))` on user cancel (`error=`),
/// or `Ok(None)` if malformed/mismatched state or issuer.
pub fn accept_code(query: &str, expected_state: &str, expected_issuer: &str) -> Option<String> {
    let mut states = Vec::new();
    let mut codes = Vec::new();
    let mut issuers = Vec::new();
    let mut has_error = false;
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        match k.as_ref() {
            "state" => states.push(v.into_owned()),
            "code" => codes.push(v.into_owned()),
            "iss" => issuers.push(v.into_owned()),
            "error" => has_error = true,
            _ => {}
        }
    }
    if states.len() != 1
        || !constant_time_eq(states[0].as_bytes(), expected_state.as_bytes())
        || issuers.len() != 1
        || issuers[0] != expected_issuer
    {
        return None;
    }
    if has_error {
        return Some(String::new());
    }
    if codes.len() == 1 && !codes[0].is_empty() && codes[0].len() <= 4096 {
        return Some(codes.remove(0));
    }
    None
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(all(windows, not(test)))]
fn open_browser_url(uri: &str) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide: Vec<u16> = std::ffi::OsStr::new(uri)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: documented COM init and null-terminated UTF-16 URI for ShellExecuteW.
    unsafe {
        let _ = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let result = ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
        if (result as isize) > 32 {
            Ok(())
        } else {
            Err(std::io::Error::other("browser launch failed"))
        }
    }
}

#[cfg(all(not(windows), not(test)))]
fn open_browser_url(uri: &str) -> std::io::Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(opener)
        .arg(uri)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
fn open_browser_url(_uri: &str) -> std::io::Result<()> {
    Err(std::io::Error::other("browser launch disabled in tests"))
}

/// Handle one HTTP GET request on the local OAuth callback listener.
/// Returns `Some(code)` (empty string means canceled) once a valid state/iss
/// callback is accepted, or `None` to keep waiting (e.g. stray `/favicon.ico`).
pub fn handle_oauth_callback_connection(
    stream: &mut TcpStream,
    authority: &str,
    expected_state: &str,
    expected_issuer: &str,
) -> Option<String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return None,
            Ok(n) => {
                if buf.len() + n > 8192 {
                    let _ =
                        stream.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                    return None;
                }
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return None,
        }
    }
    let header_end = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
    let header = std::str::from_utf8(&buf[..header_end]).ok()?;
    let mut lines = header.split("\r\n");
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?;
    let target = parts.next()?;
    let _version = parts.next()?;
    if method != "GET" {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return None;
    }
    let host_ok = lines.any(|line| {
        line.split_once(':')
            .is_some_and(|(k, v)| k.eq_ignore_ascii_case("host") && v.trim() == authority)
    });
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if !host_ok || path != "/callback" {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return None;
    }
    let Some(code) = accept_code(query, expected_state, expected_issuer) else {
        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return None;
    };
    let body = if code.is_empty() {
        "Connection canceled."
    } else {
        "Return to Koru to finish connecting."
    };
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(reply.as_bytes());
    let _ = stream.shutdown(std::net::Shutdown::Both);
    Some(code)
}

/// Dedicated browser OAuth 2.1 grant for Koru Cloud MCP (read-only).
pub struct CloudGrant {
    config: CloudMcpConfig,
    client_id: String,
    refresh_token: Option<String>,
    access_bearer: String,
    deadline: Instant,
}

impl CloudGrant {
    pub fn acquire(bot_hex: &str, config: CloudMcpConfig) -> Result<Self, String> {
        let state = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random_bytes::<32>());
        let verifier =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random_bytes::<48>());
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(verifier.as_bytes()));

        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| "oauth bind failed")?;
        listener
            .set_nonblocking(true)
            .map_err(|_| "oauth nonblocking failed")?;
        let port = listener
            .local_addr()
            .map_err(|_| "oauth addr failed")?
            .port();
        let authority = format!("127.0.0.1:{port}");
        let callback = format!("http://{authority}/callback");

        let bot_tag = &bot_hex[..bot_hex.len().min(8)];
        let registration = oauth_api(
            &config.issuer_host,
            "register",
            &json!({
                "client_name": format!("Koru cloud bot {bot_tag}"),
                "redirect_uris": [callback],
                "token_endpoint_auth_method": "none",
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
            }),
        )?;
        let client_id = registration
            .get("client_id")
            .and_then(|v| v.as_str())
            .ok_or("missing client_id")?
            .to_owned();
        let registered_uris = registration
            .get("redirect_uris")
            .and_then(|v| v.as_array())
            .ok_or("missing redirect_uris")?;
        if registered_uris.len() != 1 || registered_uris[0].as_str() != Some(callback.as_str()) {
            return Err("redirect_uri mismatch".into());
        }

        let scope = OAUTH_SCOPES[0]; // "documents:read"
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query
            .append_pair("client_id", &client_id)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", &callback)
            .append_pair("scope", scope)
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("resource", &config.resource);
        let auth_url = format!(
            "{}{AUTHORIZE_PATH}?{}",
            config.issuer_origin,
            query.finish()
        );
        open_browser_url(&auth_url).map_err(|_| "browser launch failed")?;

        let end = Instant::now() + Duration::from_secs(105);
        let code = loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    if let Some(code) = handle_oauth_callback_connection(
                        &mut stream,
                        &authority,
                        &state,
                        &config.issuer_origin,
                    ) {
                        break code;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= end {
                        return Err("oauth timed out".into());
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                Err(_) => return Err("oauth accept failed".into()),
            }
        };
        if code.is_empty() {
            return Err("oauth canceled".into());
        }

        let mut grant = Self {
            config,
            client_id,
            refresh_token: None,
            access_bearer: String::new(),
            deadline: Instant::now(),
        };
        grant.exchange(json!({
            "grant_type": "authorization_code",
            "code": code,
            "redirect_uri": callback,
            "code_verifier": verifier,
        }))?;
        Ok(grant)
    }

    fn exchange(&mut self, mut params: Value) -> Result<(), String> {
        let obj = params.as_object_mut().ok_or("bad exchange params")?;
        obj.insert("client_id".into(), Value::String(self.client_id.clone()));
        obj.insert(
            "resource".into(),
            Value::String(self.config.resource.clone()),
        );
        let result = oauth_api(&self.config.issuer_host, "token", &params)?;
        let scope = result.get("scope").and_then(|v| v.as_str()).unwrap_or("");
        let token_type = result
            .get("token_type")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let access = result
            .get("access_token")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let refresh = result
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let expires_in = result
            .get("expires_in")
            .and_then(|v| v.as_i64())
            .ok_or("missing expires_in")?;
        if scope != OAUTH_SCOPES[0]
            || !token_type.eq_ignore_ascii_case("bearer")
            || access.is_empty()
            || refresh.is_empty()
        {
            return Err("invalid oauth token response".into());
        }
        self.refresh_token = Some(refresh.to_owned());
        self.access_bearer = format!("Bearer {access}");
        let ttl = expires_in.saturating_sub(30).max(0) as u64;
        self.deadline = Instant::now() + Duration::from_secs(ttl);
        Ok(())
    }

    pub fn bearer(&mut self) -> Result<String, String> {
        if Instant::now() >= self.deadline {
            let token = self.refresh_token.take().ok_or("missing refresh token")?;
            self.exchange(json!({
                "grant_type": "refresh_token",
                "refresh_token": token,
            }))?;
        }
        Ok(self.access_bearer.clone())
    }

    pub fn close(&mut self) {
        if let Some(token) = self.refresh_token.take() {
            let _ = oauth_api(
                &self.config.issuer_host,
                "revoke",
                &json!({
                    "client_id": self.client_id,
                    "token": token,
                    "token_type_hint": "refresh_token",
                }),
            );
        }
    }
}

/// Read the Bot's live access policy directly from `<root>/bots/engine.db`.
pub fn read_policy(root: &Path, info: &RouteInfo, workspace: &str) -> Result<Value, String> {
    let db_path = root.join("bots").join("engine.db");
    let conn = super::routines::open_ro(&db_path)?;
    let bot_uuid = Uuid::parse_str(&info.bot)
        .map_err(|_| "invalid bot uuid")?
        .to_string();
    let owner_uuid = Uuid::parse_str(&info.owner)
        .map_err(|_| "invalid owner uuid")?
        .to_string();
    let access_raw: Vec<u8> = conn
        .query_row(
            "SELECT access FROM bots WHERE id = ?1 AND owner = ?2 AND paused = 0 \
             AND lifecycle = 'active' AND json_extract(CAST(settings AS TEXT), '$.provider') = ?3",
            [&bot_uuid, &owner_uuid, &info.provider],
            |r| r.get(0),
        )
        .map_err(|_| "bot policy unavailable")?;
    let grant: Value = serde_json::from_slice(&access_raw).map_err(|_| "bad policy json")?;
    let ws = grant.get("workspace").and_then(|v| v.as_str());
    let access = grant.get("access").and_then(|v| v.as_str());
    if ws != Some(workspace) || !matches!(access, Some("default" | "workspace")) {
        return Err("policy mismatch".into());
    }
    Ok(grant)
}

/// Enforce the Bot's Koru Cloud MCP argument ceiling (`move_tools.py:cloud_args`).
pub fn cloud_args(grant: &Value, method: &str, args: &Value) -> Result<Value, String> {
    let map = args.as_object().ok_or("args must be object")?;
    let workspace = grant
        .get("workspace")
        .and_then(|v| v.as_str())
        .ok_or("missing grant workspace")?;
    let access = grant
        .get("access")
        .and_then(|v| v.as_str())
        .ok_or("missing grant access")?;
    if matches!(method, "list_workspaces" | "get_documentation") {
        if !map.is_empty() {
            return Err("unexpected args".into());
        }
        return Ok(json!({}));
    }
    if let Some(ws) = map.get("workspace_id")
        && ws.as_str() != Some(workspace)
    {
        return Err("workspace_id mismatch".into());
    }
    if method == "read_document" {
        if map
            .keys()
            .any(|k| k != "workspace_id" && k != "document_id")
        {
            return Err("unexpected read_document arg".into());
        }
        let doc_raw = map
            .get("document_id")
            .and_then(|v| v.as_str())
            .ok_or("missing document_id")?;
        let page = Uuid::parse_str(doc_raw)
            .map_err(|_| "invalid document_id")?
            .to_string();
        if access != "workspace" {
            let allowed = grant
                .get("selected_pages")
                .and_then(|v| v.as_array())
                .is_some_and(|arr| arr.iter().any(|p| p.as_str() == Some(page.as_str())));
            if !allowed {
                return Err("document not granted".into());
            }
        }
        return Ok(json!({ "workspace_id": workspace, "document_id": page }));
    }
    if method == "list_documents"
        && access == "workspace"
        && map.keys().all(|k| k == "workspace_id")
    {
        return Ok(json!({ "workspace_id": workspace }));
    }
    Err("method not allowed".into())
}

/// Filter `list_workspaces` output to only the Bot's authorized workspace & profile.
pub fn cloud_scope(result: &Value, workspace: &str, profile_id: &str) -> Result<Value, String> {
    if result
        .get("isError")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return Err("cloud list_workspaces error".into());
    }
    let data = match result.get("structuredContent") {
        Some(sc) if sc.is_object() && sc.get("workspaces").is_some() => sc.clone(),
        _ => {
            let text = result
                .get("content")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
                .and_then(|c| c.get("text"))
                .and_then(|v| v.as_str())
                .ok_or("missing list_workspaces content")?;
            serde_json::from_str(text).map_err(|_| "invalid list_workspaces json")?
        }
    };
    let workspaces = data
        .get("workspaces")
        .and_then(|v| v.as_array())
        .ok_or("missing workspaces array")?;
    let found = workspaces.iter().any(|v| {
        v.get("id").and_then(|x| x.as_str()) == Some(workspace)
            && v.get("profile_id").and_then(|x| x.as_str()) == Some(profile_id)
    });
    if !found {
        return Err("workspace not authorized in cloud scope".into());
    }
    let filtered = serde_json::to_string(&json!({ "workspaces": [{ "id": workspace }] }))
        .map_err(|_| "serialize filtered workspaces failed")?;
    Ok(json!({ "content": [{ "type": "text", "text": filtered }] }))
}

fn read_json_config(path: &Path) -> Result<Value, String> {
    let bytes = read_optional_bounded(path, MAX_CONFIG_BYTES)
        .map_err(|_| "config read error")?
        .ok_or("config not found")?;
    serde_json::from_slice(&bytes).map_err(|_| "invalid json config".into())
}

fn read_toml_config(path: &Path) -> Result<Value, String> {
    let bytes = read_optional_bounded(path, MAX_CONFIG_BYTES)
        .map_err(|_| "config read error")?
        .ok_or("config not found")?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "non-utf8 toml")?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let parsed: toml::Value = toml::from_str(text).map_err(|_| "invalid toml config")?;
    serde_json::to_value(parsed).map_err(|_| "toml conversion failed".into())
}

pub fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

/// Read local MCP server definitions for `provider` from `home`.
pub fn profile_entries(provider: &str, home: &Path) -> Result<Map<String, Value>, String> {
    match provider {
        "claude" => {
            let doc = read_json_config(&home.join(".claude.json"))?;
            doc.get("mcpServers")
                .and_then(|v| v.as_object())
                .cloned()
                .ok_or_else(|| "missing mcpServers".into())
        }
        "codex" => {
            let doc = read_toml_config(&home.join(".codex").join("config.toml"))?;
            doc.get("mcp_servers")
                .and_then(|v| v.as_object())
                .cloned()
                .ok_or_else(|| "missing mcp_servers".into())
        }
        "grok" => {
            let mut merged = Map::new();
            let mut found = false;
            let cursor_path = home.join(".cursor").join("mcp.json");
            if cursor_path.is_file() {
                found = true;
                let doc = read_json_config(&cursor_path)?;
                if let Some(entries) = doc.get("mcpServers").and_then(|v| v.as_object()) {
                    for (k, v) in entries {
                        merged.insert(k.clone(), v.clone());
                    }
                }
            }
            let grok_path = home.join(".grok").join("config.toml");
            if grok_path.is_file() {
                found = true;
                let doc = read_toml_config(&grok_path)?;
                if let Some(entries) = doc.get("mcp_servers").and_then(|v| v.as_object()) {
                    for (k, v) in entries {
                        merged.insert(k.clone(), v.clone());
                    }
                }
                if let Some(disabled) = doc.get("disabled_mcp_servers").and_then(|v| v.as_array()) {
                    for name in disabled.iter().filter_map(|v| v.as_str()) {
                        merged.remove(name);
                    }
                }
            }
            if !found {
                return Err("no grok mcp config".into());
            }
            Ok(merged)
        }
        _ => Err("unsupported provider".into()),
    }
}

/// Validate a remote HTTPS MCP endpoint URL, rejecting private IPs, non-443
/// ports, credentials, query/fragment, and the Koru Cloud MCP host itself.
pub fn validate_remote_url(
    url_str: &str,
    cloud_mcp_host: Option<&str>,
) -> Result<(String, String), String> {
    let uri = Url::parse(url_str).map_err(|_| "invalid url")?;
    if uri.scheme() != "https"
        || !uri.username().is_empty()
        || uri.password().is_some()
        || !matches!(uri.port(), None | Some(443))
        || uri.query().is_some()
        || uri.fragment().is_some()
    {
        return Err("disallowed url components".into());
    }
    let host = uri.host_str().ok_or("missing host")?.to_ascii_lowercase();
    if !valid_dns_hostname(&host) {
        return Err("invalid host".into());
    }
    if cloud_mcp_host == Some(host.as_str()) {
        return Err("use koru cloud mcp".into());
    }
    if let Ok(ip) = host.parse::<IpAddr>()
        && !is_public_ip(ip)
    {
        return Err("non-public ip refused".into());
    }
    let path = uri.path();
    if !path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
    {
        return Err("invalid url path".into());
    }
    let path = if path.is_empty() { "/" } else { path };
    Ok((host, path.to_owned()))
}

fn valid_server_name(name: &str) -> bool {
    (1..=48).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn valid_bearer(secret: &str) -> bool {
    let Some(token) = secret.strip_prefix("Bearer ") else {
        return false;
    };
    (12..=4096).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._~+/=-".contains(&b))
}

fn valid_context7_key(secret: &str) -> bool {
    (8..=4096).contains(&secret.len())
        && secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn resolve_executable(item: &Map<String, Value>) -> Result<String, String> {
    let cmd = item
        .get("command")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or("missing command")?;
    let cmd_path = Path::new(cmd);
    let is_bare_name = cmd_path.file_name().and_then(|n| n.to_str()) == Some(cmd);
    if !cmd_path.is_absolute() && !is_bare_name {
        return Err("relative path command refused".into());
    }
    let resolved = if cmd_path.is_absolute() {
        cmd_path.to_path_buf()
    } else {
        let path_var = std::env::var_os("PATH").ok_or("missing PATH")?;
        let mut found = None;
        'outer: for dir in std::env::split_paths(&path_var) {
            if !dir.is_absolute() {
                continue;
            }
            let suffixes: &[&str] = if cfg!(windows) && cmd_path.extension().is_none() {
                &[".exe", ".cmd"]
            } else {
                &[""]
            };
            for suffix in suffixes {
                let candidate = dir.join(format!("{cmd}{suffix}"));
                if candidate.is_file() {
                    found = Some(candidate);
                    break 'outer;
                }
            }
        }
        found.ok_or("executable not found on PATH")?
    };
    if !resolved.is_file() {
        return Err("executable missing".into());
    }
    let canonical = resolved.canonicalize().unwrap_or(resolved);
    let args = match item.get("args") {
        None => Vec::new(),
        Some(v) => {
            let arr = v.as_array().ok_or("args must be array")?;
            let mut out = Vec::with_capacity(arr.len());
            for a in arr {
                let s = a.as_str().ok_or("arg must be string")?;
                if s.contains('\0') {
                    return Err("null in arg".into());
                }
                out.push(s.to_owned());
            }
            out
        }
    };
    if let Some(env_val) = item.get("env") {
        let env_obj = env_val.as_object().ok_or("env must be object")?;
        if env_obj.values().any(|v| !v.is_string()) {
            return Err("env value must be string".into());
        }
    }
    let stem = canonical
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    const BLOCKED_STEMS: &[&str] = &[
        "powershell",
        "pwsh",
        "cmd",
        "bash",
        "wsl",
        "koru-mcp",
        "node_repl",
        "cscript",
        "wscript",
        "mshta",
        "rundll32",
        "regsvr32",
    ];
    if BLOCKED_STEMS.contains(&stem.as_str()) {
        return Err("blocked executable".into());
    }
    #[cfg(windows)]
    {
        let ext = canonical
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "exe" | "cmd") {
            return Err("disallowed extension".into());
        }
        let s = canonical.to_string_lossy();
        if ext == "cmd" && (!args.is_empty() || s.bytes().any(|b| b"&|<>^%!\r\n".contains(&b))) {
            return Err("unsafe cmd wrapper".into());
        }
    }
    let _ = args;
    Ok(canonical.to_string_lossy().into_owned())
}

#[derive(Clone, Debug)]
pub struct CatalogEntry {
    pub id: String,
    pub label: String,
    pub name: String,
    pub kind: String,
    pub data: Map<String, Value>,
}

fn identify_entry(
    provider: &str,
    name: &str,
    item_val: &Value,
    cloud_cfg: Option<&CloudMcpConfig>,
) -> Result<(Option<CatalogEntry>, &'static str), String> {
    let item = item_val.as_object().ok_or("entry not object")?;
    if !valid_server_name(name) {
        return Err("invalid name".into());
    }
    if item.get("enabled").is_some_and(|v| v != &Value::Bool(true))
        || item
            .get("disabled")
            .is_some_and(|v| v != &Value::Bool(false))
    {
        return Ok((None, "Disabled"));
    }
    const IGNORED_KEYS: &[&str] = &[
        "enabled",
        "disabled",
        "type",
        "startup_timeout_sec",
        "tool_timeout_sec",
        "alwaysLoad",
    ];
    let extra_keys: HashSet<&str> = item
        .keys()
        .map(String::as_str)
        .filter(|k| !IGNORED_KEYS.contains(k))
        .collect();

    let mut data = item.clone();
    let kind: &'static str;
    if item.contains_key("command") {
        if extra_keys
            .iter()
            .any(|k| !matches!(*k, "command" | "args" | "env"))
            || item.get("type").and_then(|v| v.as_str()).unwrap_or("stdio") != "stdio"
        {
            return Ok((None, "Local settings"));
        }
        let cmd_str = item
            .get("command")
            .and_then(|v| v.as_str())
            .ok_or("bad command")?;
        let stem = Path::new(cmd_str)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if stem == "koru-mcp" {
            return Ok((None, "Use Koru Cloud"));
        }
        if matches!(stem.as_str(), "npx" | "npm" | "uvx" | "pipx" | "uv") {
            return Ok((None, "Needs installation"));
        }
        let resolved = resolve_executable(item)?;
        data.insert("command".into(), Value::String(resolved));
        kind = "Desktop";
    } else {
        let raw_url = item.get("url").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(cfg) = cloud_cfg
            && raw_url.trim_end_matches('/') == cfg.resource
        {
            return Ok((None, "Use Koru Cloud"));
        }
        let allowed_keys: &[&str] = match provider {
            "codex" => &["url", "http_headers"],
            "grok" => &["url", "headers", "http_headers"],
            _ => &["url", "headers"],
        };
        if extra_keys.iter().any(|k| !allowed_keys.contains(k)) {
            return Ok((None, "Local settings"));
        }
        if item.contains_key("headers") && item.contains_key("http_headers") {
            return Ok((None, "Local settings"));
        }
        if item.get("type").and_then(|v| v.as_str()).unwrap_or("http") != "http" {
            return Ok((None, "Unsupported transport"));
        }
        let (host, path) = validate_remote_url(raw_url, cloud_cfg.map(|c| c.mcp_host.as_str()))?;
        let headers_val = item.get("headers").or_else(|| item.get("http_headers"));
        if host == "api.anthropic.com"
            && headers_val
                .and_then(|v| v.as_object())
                .is_none_or(|m| m.is_empty())
        {
            return Ok((None, "Needs sign-in"));
        }
        let matched = KNOWN_CONNECTIONS
            .iter()
            .find(|k| k.host == host && k.path.trim_end_matches('/') == path.trim_end_matches('/'));
        if matched.is_none() && KNOWN_CONNECTIONS.iter().any(|k| k.host == host) {
            return Ok((None, "Unsupported endpoint"));
        }
        let headers_map = match headers_val {
            None => Map::new(),
            Some(v) => match v.as_object() {
                Some(m) => m.clone(),
                None => return Ok((None, "Custom headers")),
            },
        };
        if headers_map.len() > 1 {
            return Ok((None, "Custom headers"));
        }
        let known_key = matched.map(|k| k.key);
        if let Some((field, secret_val)) = headers_map.iter().next() {
            let Some(secret) = secret_val.as_str() else {
                return Ok((None, "Custom headers"));
            };
            let ok = (field.eq_ignore_ascii_case("authorization") && valid_bearer(secret))
                || (known_key == Some("context7")
                    && field == "CONTEXT7_API_KEY"
                    && valid_context7_key(secret));
            if !ok {
                return Ok((None, "Custom headers"));
            }
        }
        if (known_key == Some("treg") && headers_map.is_empty())
            || (known_key == Some("learn") && !headers_map.is_empty())
        {
            return Ok((None, "Check sign-in"));
        }
        kind = "Remote";
        data.insert(
            "known".into(),
            match known_key {
                Some(k) => Value::String(k.to_owned()),
                None => Value::Null,
            },
        );
    }

    let hash_input = canonical_json_bytes(&json!([provider, name, Value::Object(data.clone())]))?;
    let digest = sha256_hex(&hash_input);
    let id = format!("x{}", &digest[..32]);
    Ok((
        Some(CatalogEntry {
            id,
            label: String::new(),
            name: name.to_owned(),
            kind: kind.to_owned(),
            data,
        }),
        kind,
    ))
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

/// Discover available tools for `provider` under `home` and `cloud_cfg`.
pub fn inventory_in(
    provider: &str,
    home: &Path,
    cloud_cfg: Option<&CloudMcpConfig>,
) -> Vec<CatalogEntry> {
    let mut rows = Vec::new();
    if cloud_cfg.is_some() {
        rows.push(CatalogEntry {
            id: "koru".into(),
            label: "Koru Cloud  ·  Read access via browser".into(),
            name: "koru".into(),
            kind: "Cloud".into(),
            data: Map::new(),
        });
    }
    let Ok(entries) = profile_entries(provider, home) else {
        return rows;
    };
    let mut sorted: Vec<(&String, &Value)> = entries.iter().collect();
    sorted.sort_by(|(a, _), (b, _)| a.cmp(b));

    for (name, item) in sorted {
        let mut label = if valid_server_name(name) {
            name.clone()
        } else {
            "Unnamed tool".into()
        };
        let (entry_opt, kind) = match identify_entry(provider, name, item, cloud_cfg) {
            Ok(pair) => pair,
            Err(_) => (None, "Unavailable"),
        };
        if kind == "Use Koru Cloud" && name.eq_ignore_ascii_case("koru") {
            continue;
        }
        let mut entry = match entry_opt {
            Some(e) => {
                if let Some(known_key) = e.data.get("known").and_then(|v| v.as_str())
                    && let Some(known) = find_known(known_key)
                {
                    label = known.title.to_owned();
                }
                e
            }
            None => CatalogEntry {
                id: String::new(),
                label: String::new(),
                name: name.clone(),
                kind: kind.to_owned(),
                data: Map::new(),
            },
        };
        entry.label = format!("{}  ·  {kind}", truncate_chars(&label, 27));
        rows.push(entry);
    }
    rows.sort_by_key(|row| row.id.is_empty());
    rows
}

pub fn inventory(provider: &str) -> Vec<CatalogEntry> {
    let cloud_cfg = CloudMcpConfig::from_env();
    match user_home_dir() {
        Some(home) => inventory_in(provider, &home, cloud_cfg.as_ref()),
        None => {
            if cloud_cfg.is_some() {
                vec![CatalogEntry {
                    id: "koru".into(),
                    label: "Koru Cloud  ·  Read access via browser".into(),
                    name: "koru".into(),
                    kind: "Cloud".into(),
                    data: Map::new(),
                }]
            } else {
                Vec::new()
            }
        }
    }
}

pub fn inventory_json(provider: &str) -> String {
    let rows: Vec<Value> = inventory(provider)
        .into_iter()
        .map(|e| json!({ "id": e.id, "label": e.label }))
        .collect();
    serde_json::to_string(&rows).unwrap_or_else(|_| "[]".into())
}

pub fn find_entry(
    provider: &str,
    key: &str,
    home: &Path,
    cloud_cfg: Option<&CloudMcpConfig>,
) -> Option<CatalogEntry> {
    if key.is_empty() {
        return None;
    }
    inventory_in(provider, home, cloud_cfg)
        .into_iter()
        .find(|e| e.id == key)
}

fn connection_credential(provider: &str, key: &str, home: &Path) -> Result<String, String> {
    if !matches!(provider, "claude" | "codex") {
        return Err("unsupported provider for legacy known tool".into());
    }
    let known = find_known(key).ok_or("unknown connection key")?;
    let expected_url = format!("https://{}{}", known.host, known.path.trim_end_matches('/'));
    let expected_slash = format!("{expected_url}/");
    let entries = profile_entries(provider, home)?;
    let matches: Vec<&Map<String, Value>> = entries
        .values()
        .filter_map(|v| v.as_object())
        .filter(|item| {
            item.get("url")
                .and_then(|v| v.as_str())
                .is_some_and(|u| u == expected_url || u == expected_slash)
        })
        .collect();
    if matches.len() != 1 {
        return Err("ambiguous or missing connection".into());
    }
    let item = matches[0];
    let headers_val = if provider == "claude" {
        if item.get("type").and_then(|v| v.as_str()) != Some("http")
            || item
                .keys()
                .any(|k| !matches!(k.as_str(), "type" | "url" | "headers"))
        {
            return Err("invalid claude connection".into());
        }
        item.get("headers")
    } else {
        if item.get("enabled").is_some_and(|v| v != &Value::Bool(true))
            || item.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "enabled" | "url" | "http_headers" | "startup_timeout_sec" | "tool_timeout_sec"
                )
            })
        {
            return Err("invalid codex connection".into());
        }
        item.get("http_headers")
    };
    let headers = match headers_val {
        None => Map::new(),
        Some(v) => v.as_object().ok_or("bad headers")?.clone(),
    };
    if headers.is_empty() && key != "treg" {
        return Ok(String::new());
    }
    if key == "learn" || headers.len() != 1 {
        return Err("invalid headers".into());
    }
    let (field, val) = headers.iter().next().unwrap();
    let secret = val.as_str().ok_or("header value not string")?;
    let auth = if key == "context7" && field == "CONTEXT7_API_KEY" {
        format!("Bearer {secret}")
    } else if field.eq_ignore_ascii_case("authorization") {
        secret.to_owned()
    } else {
        return Err("unexpected header".into());
    };
    if !valid_bearer(&auth) {
        return Err("invalid bearer token".into());
    }
    Ok(auth)
}

/// Parse one bounded JSON-RPC reply from either `application/json` or
/// `text/event-stream`, matching `route.py:treg_response`.
pub fn parse_mcp_http_response(
    content_type: &str,
    mut reader: impl BufRead,
    request_id: &str,
    token_secret: &[u8],
    deadline: Instant,
) -> Result<Value, String> {
    let sse = content_type.starts_with("text/event-stream");
    let mut budget = MAX_RESPONSE_BUDGET as isize;
    let mut data_lines: Vec<Vec<u8>> = Vec::new();

    while Instant::now() < deadline {
        let mut raw = Vec::new();
        if sse {
            let max_take = (budget.max(0) as u64) + 1;
            let n = (&mut reader)
                .take(max_take)
                .read_until(b'\n', &mut raw)
                .map_err(|_| "http read failed")?;
            budget -= n as isize;
            if budget < 0
                || (!token_secret.is_empty()
                    && raw.windows(token_secret.len()).any(|w| w == token_secret))
            {
                return Err("response budget or secret check failed".into());
            }
            let trimmed = trim_ascii_bytes(&raw);
            if !trimmed.is_empty() {
                if let Some(rest) = raw.strip_prefix(b"data:") {
                    data_lines.push(trim_ascii_bytes(rest).to_vec());
                }
                continue;
            }
            if data_lines.is_empty() {
                if n == 0 {
                    break;
                }
                continue;
            }
            raw = data_lines.join(&b'\n');
            data_lines.clear();
        } else {
            let max_take = (budget.max(0) as u64) + 1;
            let n = (&mut reader)
                .take(max_take)
                .read_to_end(&mut raw)
                .map_err(|_| "http read failed")?;
            budget -= n as isize;
            if budget < 0
                || (!token_secret.is_empty()
                    && raw.windows(token_secret.len()).any(|w| w == token_secret))
            {
                return Err("response budget or secret check failed".into());
            }
        }

        let message: Value = serde_json::from_slice(&raw).map_err(|_| "invalid jsonrpc")?;
        if sse && message.get("id").and_then(|v| v.as_str()) != Some(request_id) {
            continue;
        }
        let serialized = serde_json::to_vec(&message).map_err(|_| "reserialize failed")?;
        if message.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0")
            || message.get("id").and_then(|v| v.as_str()) != Some(request_id)
            || message.get("error").is_some()
            || !message.get("result").is_some_and(|v| v.is_object())
            || Instant::now() >= deadline
            || (!token_secret.is_empty()
                && serialized
                    .windows(token_secret.len())
                    .any(|w| w == token_secret))
        {
            return Err("invalid jsonrpc result".into());
        }
        return Ok(message["result"].clone());
    }
    Err("response timed out or empty".into())
}

fn trim_ascii_bytes(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |i| i + 1);
    &bytes[start..end]
}

/// Returned when a desktop MCP tool (Pencil `execute`) confirms all operations
/// were rolled back and provides a correction `editId`.
#[derive(Debug, Clone)]
pub enum ToolCallError {
    RolledBack(String),
    Failed,
}

pub fn desktop_result(message: &Value, response: &Value) -> Result<Value, ToolCallError> {
    let obj = response.as_object().ok_or(ToolCallError::Failed)?;
    if obj.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0")
        || obj.get("id") != message.get("id")
    {
        return Err(ToolCallError::Failed);
    }
    if !obj.contains_key("error") {
        let res = obj
            .get("result")
            .filter(|v| v.is_object())
            .ok_or(ToolCallError::Failed)?;
        return Ok(res.clone());
    }
    let error = obj
        .get("error")
        .and_then(|v| v.as_object())
        .ok_or(ToolCallError::Failed)?;
    if obj.contains_key("result")
        || message.get("method").and_then(|v| v.as_str()) != Some("tools/call")
        || message
            .get("params")
            .and_then(|p| p.get("name"))
            .and_then(|v| v.as_str())
            != Some("execute")
        || error.get("code").and_then(|v| v.as_i64()) != Some(-32603)
    {
        return Err(ToolCallError::Failed);
    }
    let text = error
        .get("message")
        .and_then(|v| v.as_str())
        .ok_or(ToolCallError::Failed)?;
    let has_rollback_line = text.lines().any(|line| {
        line.trim_end_matches('\r') == "- All operations in this block have been rolled back."
    });
    let has_edit_id = has_trailing_edit_id(text);
    if !text.starts_with("### Failure during operation execution")
        || !has_rollback_line
        || !has_edit_id
    {
        return Err(ToolCallError::Failed);
    }
    let trimmed = if text.chars().count() > 8192 {
        let head: String = text.chars().take(7168).collect();
        let total = text.chars().count();
        let tail: String = text.chars().skip(total - 1024).collect();
        format!("{head}\n…\n{tail}")
    } else {
        text.to_owned()
    };
    Err(ToolCallError::RolledBack(trimmed))
}

fn has_trailing_edit_id(text: &str) -> bool {
    let trimmed = text.trim_end();
    let Some(rest) = trimmed.strip_suffix('"') else {
        return false;
    };
    let Some(idx) = rest.rfind("- `editId`: \"") else {
        return false;
    };
    let id = &rest[idx + "- `editId`: \"".len()..];
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Local stdio MCP child process, isolated with allowlisted environment vars.
pub struct DesktopServer {
    child: Child,
    stdin: Option<ChildStdin>,
    frames: mpsc::Receiver<Vec<u8>>,
}

impl DesktopServer {
    pub fn spawn(item: &Map<String, Value>) -> Result<Self, String> {
        let command = item
            .get("command")
            .and_then(|v| v.as_str())
            .ok_or("missing command")?;
        let args: Vec<&str> = item
            .get("args")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        const ENV_ALLOWLIST: &[&str] = &[
            "USERPROFILE",
            "HOME",
            "LOCALAPPDATA",
            "APPDATA",
            "PROGRAMFILES",
            "PATH",
            "PATHEXT",
            "SYSTEMROOT",
            "WINDIR",
            "TEMP",
            "TMP",
            "COMSPEC",
            "USERNAME",
            "PROGRAMDATA",
            "HOMEDRIVE",
            "HOMEPATH",
        ];
        let mut env_map: HashMap<String, String> = std::env::vars()
            .filter(|(k, _)| ENV_ALLOWLIST.contains(&k.to_ascii_uppercase().as_str()))
            .collect();
        if let Some(extra) = item.get("env").and_then(|v| v.as_object()) {
            for (k, v) in extra {
                if let Some(s) = v.as_str() {
                    env_map.insert(k.clone(), s.to_owned());
                }
            }
        }
        let mut cmd = Command::new(command);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env_clear()
            .envs(env_map);
        if let Some(home) = user_home_dir() {
            cmd.current_dir(home);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|_| "desktop server spawn failed")?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or("missing stdout")?;
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(16);
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                match (&mut reader)
                    .take(MAX_STDIO_LINE_BYTES as u64 + 1)
                    .read_until(b'\n', &mut line)
                {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let complete = line.ends_with(b"\n") && line.len() <= MAX_STDIO_LINE_BYTES;
                        if tx.try_send(line).is_err() || !complete {
                            break;
                        }
                    }
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            frames: rx,
        })
    }

    pub fn request(&mut self, message: &Value) -> Result<Option<Value>, ToolCallError> {
        let mut encoded = serde_json::to_vec(message).map_err(|_| ToolCallError::Failed)?;
        encoded.push(b'\n');
        let stdin = self.stdin.as_mut().ok_or(ToolCallError::Failed)?;
        stdin
            .write_all(&encoded)
            .and_then(|()| stdin.flush())
            .map_err(|_| ToolCallError::Failed)?;
        if message.get("id").is_none() {
            return Ok(None);
        }
        let deadline = Instant::now() + Duration::from_secs(16);
        for _ in 0..32 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ToolCallError::Failed);
            }
            let line = self
                .frames
                .recv_timeout(remaining)
                .map_err(|_| ToolCallError::Failed)?;
            if !line.ends_with(b"\n") || line.len() > MAX_STDIO_LINE_BYTES {
                return Err(ToolCallError::Failed);
            }
            let response: Value =
                serde_json::from_slice(&line).map_err(|_| ToolCallError::Failed)?;
            if response.get("id").is_none() {
                continue;
            }
            return desktop_result(message, &response).map(Some);
        }
        Err(ToolCallError::Failed)
    }

    pub fn close(&mut self) {
        drop(self.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
                _ => break,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for DesktopServer {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn tool_error(message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true,
    })
}

pub struct Connection {
    provider: String,
    key: String,
    root: PathBuf,
    home: PathBuf,
    cloud_cfg: Option<CloudMcpConfig>,
    info: RouteInfo,
    workspace: String,
    profile_id: String,
    title: String,
    host: String,
    path: String,
    prefix: String,
    allowed: Option<HashSet<String>>,
    credential: String,
    desktop: Option<DesktopServer>,
    oauth: Option<CloudGrant>,
    initial_policy: Option<Value>,
    entry_env_secrets: Vec<String>,
    is_dynamic_entry: bool,
    session_id: Option<String>,
    protocol_version: String,
    pub tools: HashMap<String, Value>,
}

impl Connection {
    pub fn open(
        root: PathBuf,
        home: PathBuf,
        cloud_cfg: Option<CloudMcpConfig>,
        provider: &str,
        key: &str,
        info: &RouteInfo,
        workspace: &str,
        profile_id: &str,
    ) -> Result<Self, String> {
        let mut conn = Self {
            provider: provider.to_owned(),
            key: key.to_owned(),
            root: root.clone(),
            home: home.clone(),
            cloud_cfg: cloud_cfg.clone(),
            info: info.clone(),
            workspace: workspace.to_owned(),
            profile_id: profile_id.to_owned(),
            title: String::new(),
            host: String::new(),
            path: String::new(),
            prefix: key.to_owned(),
            allowed: None,
            credential: String::new(),
            desktop: None,
            oauth: None,
            initial_policy: None,
            entry_env_secrets: Vec::new(),
            is_dynamic_entry: false,
            session_id: None,
            protocol_version: "2025-06-18".into(),
            tools: HashMap::new(),
        };

        if key == "koru" {
            let cfg = cloud_cfg.ok_or("Koru Cloud MCP is not configured")?;
            conn.title = "Koru Cloud".into();
            conn.host = cfg.mcp_host.clone();
            conn.path = cfg.mcp_path.clone();
            let policy = read_policy(&root, info, workspace)?;
            let mut allowed: HashSet<String> =
                ["get_documentation", "list_workspaces", "read_document"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect();
            if policy.get("access").and_then(|v| v.as_str()) == Some("workspace") {
                allowed.insert("list_documents".into());
            }
            conn.initial_policy = Some(policy);
            conn.allowed = Some(allowed);
            conn.oauth = Some(CloudGrant::acquire(&info.bot, cfg)?);
        } else if let Some(known) = find_known(key) {
            conn.title = known.title.to_owned();
            conn.host = known.host.to_owned();
            conn.path = known.path.to_owned();
            conn.allowed = Some(known.allowed.iter().map(|s| (*s).to_owned()).collect());
            conn.credential = connection_credential(provider, key, &home)?;
        } else {
            let entry = find_entry(provider, key, &home, cloud_cfg.as_ref())
                .ok_or("selected tool entry not found")?;
            conn.is_dynamic_entry = true;
            let known_key = entry.data.get("known").and_then(|v| v.as_str());
            let sanitized: String = entry
                .name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                        c
                    } else {
                        '_'
                    }
                })
                .take(18)
                .collect();
            let key_tag = key.get(1..7).unwrap_or("");
            conn.prefix = known_key
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{sanitized}_{key_tag}"));
            conn.title = format!("{}.{}", entry.kind, entry.name);
            if entry.kind == "Desktop" {
                if let Some(env_obj) = entry.data.get("env").and_then(|v| v.as_object()) {
                    for v in env_obj.values().filter_map(|v| v.as_str()) {
                        if v.len() >= 8 {
                            conn.entry_env_secrets.push(v.to_owned());
                        }
                    }
                }
                conn.desktop = Some(DesktopServer::spawn(&entry.data)?);
            } else {
                let raw_url = entry
                    .data
                    .get("url")
                    .and_then(|v| v.as_str())
                    .ok_or("missing remote url")?;
                let (host, path) =
                    validate_remote_url(raw_url, cloud_cfg.as_ref().map(|c| c.mcp_host.as_str()))?;
                conn.host = host;
                conn.path = path;
                if let Some(k) = known_key.and_then(find_known) {
                    conn.title = k.title.to_owned();
                    conn.host = k.host.to_owned();
                    conn.path = k.path.to_owned();
                    conn.allowed = Some(k.allowed.iter().map(|s| (*s).to_owned()).collect());
                }
                if let Some(headers) = entry
                    .data
                    .get("headers")
                    .or_else(|| entry.data.get("http_headers"))
                    .and_then(|v| v.as_object())
                    && let Some((name, val)) = headers.iter().next()
                    && let Some(token) = val.as_str()
                {
                    conn.credential = if name == "CONTEXT7_API_KEY" {
                        format!("Bearer {token}")
                    } else {
                        token.to_owned()
                    };
                }
            }
        }
        Ok(conn)
    }

    fn check_desktop_secrets(&self, text: &str) -> Result<(), ToolCallError> {
        if self
            .entry_env_secrets
            .iter()
            .any(|secret| text.contains(secret))
        {
            return Err(ToolCallError::Failed);
        }
        Ok(())
    }

    fn post(&mut self, method: &str, params: Value) -> Result<Option<Value>, ToolCallError> {
        if let Some(oauth) = self.oauth.as_mut() {
            self.credential = oauth.bearer().map_err(|_| ToolCallError::Failed)?;
        } else if self.is_dynamic_entry {
            if find_entry(
                &self.provider,
                &self.key,
                &self.home,
                self.cloud_cfg.as_ref(),
            )
            .is_none()
            {
                return Err(ToolCallError::Failed);
            }
        } else {
            let current = connection_credential(&self.provider, &self.key, &self.home)
                .map_err(|_| ToolCallError::Failed)?;
            if !constant_time_eq(self.credential.as_bytes(), current.as_bytes()) {
                return Err(ToolCallError::Failed);
            }
        }

        let mut request = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let request_id = if !method.starts_with("notifications/") {
            let id = hex_encode(Uuid::new_v4().as_bytes());
            request["id"] = Value::String(id.clone());
            Some(id)
        } else {
            None
        };

        if let Some(desktop) = self.desktop.as_mut() {
            let result = match desktop.request(&request) {
                Ok(res) => res,
                Err(ToolCallError::RolledBack(text)) => {
                    self.check_desktop_secrets(&text)?;
                    return Err(ToolCallError::RolledBack(text));
                }
                Err(e) => return Err(e),
            };
            if let Some(ref val) = result {
                let text = serde_json::to_string(val).map_err(|_| ToolCallError::Failed)?;
                self.check_desktop_secrets(&text)?;
            }
            return Ok(result);
        }

        let timeout = Duration::from_secs(if self.oauth.is_some() { 36 } else { 20 });
        let client =
            build_public_https_client(&self.host, timeout).map_err(|_| ToolCallError::Failed)?;
        let deadline = Instant::now() + timeout;
        let url = format!("https://{}{}", self.host, self.path);
        let body = serde_json::to_vec(&request).map_err(|_| ToolCallError::Failed)?;
        let mut req = client
            .post(&url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .body(body);
        if !self.credential.is_empty() {
            req = req.header("Authorization", &self.credential);
        }
        if method != "initialize" {
            req = req.header("MCP-Protocol-Version", &self.protocol_version);
        }
        if let Some(ref session) = self.session_id {
            req = req.header("Mcp-Session-Id", session);
        }
        let response = req.send().map_err(|_| ToolCallError::Failed)?;
        let status = response.status().as_u16();
        if !matches!(status, 200 | 202) {
            return Err(ToolCallError::Failed);
        }
        let Some(req_id) = request_id else {
            return Ok(None);
        };
        if method == "initialize"
            && let Some(sid) = response
                .headers()
                .get("Mcp-Session-Id")
                .and_then(|v| v.to_str().ok())
        {
            self.session_id = Some(sid.to_owned());
        }
        let content_type = response
            .headers()
            .get("Content-Type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let secret = self
            .credential
            .strip_prefix("Bearer ")
            .unwrap_or("")
            .as_bytes();
        let reader = BufReader::new(response);
        parse_mcp_http_response(&content_type, reader, &req_id, secret, deadline)
            .map(Some)
            .map_err(|_| ToolCallError::Failed)
    }

    pub fn discover(&mut self) -> Result<(), String> {
        let init = self
            .post(
                "initialize",
                json!({
                    "protocolVersion": self.protocol_version,
                    "capabilities": {},
                    "clientInfo": { "name": "koru", "version": "1" },
                }),
            )
            .map_err(|_| "initialize failed")?
            .ok_or("missing initialize result")?;
        let version = init
            .get("protocolVersion")
            .and_then(|v| v.as_str())
            .ok_or("missing protocolVersion")?;
        if !matches!(
            version,
            "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25"
        ) {
            return Err("unsupported mcp protocolVersion".into());
        }
        self.protocol_version = version.to_owned();
        let _ = self
            .post("notifications/initialized", json!({}))
            .map_err(|_| "initialized notification failed")?;
        let rows = self
            .post("tools/list", json!({}))
            .map_err(|_| "tools/list failed")?
            .ok_or("missing tools/list result")?;
        let list = rows
            .get("tools")
            .and_then(|v| v.as_array())
            .ok_or("missing tools array")?;
        for row in list {
            let Some(name) = row.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let valid_name = (1..=64).contains(&name.len())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
            let allowed = self.allowed.as_ref().is_none_or(|set| set.contains(name));
            if valid_name
                && self.prefix.len() + 2 + name.len() <= 64
                && allowed
                && row.get("inputSchema").is_some_and(|v| v.is_object())
            {
                let desc: String = row
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .chars()
                    .take(2500)
                    .collect();
                self.tools.insert(
                    name.to_owned(),
                    json!({
                        "name": name,
                        "description": desc,
                        "inputSchema": row["inputSchema"],
                    }),
                );
            }
        }
        if self.desktop.is_some()
            && self.tools.contains_key("execute")
            && self.tools.contains_key("read_skill")
            && let Some(execute) = self.tools.get_mut("execute")
            && let Some(props) = execute
                .get("inputSchema")
                .and_then(|s| s.get("properties"))
                .and_then(|p| p.as_object())
            && ["uri", "editId", "edits", "input"]
                .iter()
                .all(|k| props.contains_key(*k))
        {
            let current = execute["description"].as_str().unwrap_or("");
            execute["description"] = Value::String(format!(
                "{current} Read execute.md first. Use Print(Pages()) to list pages, not console.log. After rollback use editId and edits."
            ));
        }
        if self.tools.is_empty() || (self.prefix == "treg" && !self.tools.contains_key("my_tools"))
        {
            return Err("no usable tools discovered".into());
        }
        if self.oauth.is_some() {
            self.call("list_workspaces", &json!({}))
                .map_err(|_| "cloud workspace verification failed")?;
        }
        Ok(())
    }

    pub fn label(&self, name: &str, args: &Value) -> Result<String, String> {
        if !self.tools.contains_key(name) || !args.is_object() {
            return Err("unknown tool or bad args".into());
        }
        let encoded = serde_json::to_vec(args).map_err(|_| "args encode failed")?;
        if encoded.len() > MAX_CALL_ARGS_BYTES {
            return Err("args too large".into());
        }
        let mut label = format!("{}.{name}", self.title);
        if self.prefix == "treg" && matches!(name, "call" | "call_result") {
            let field = if name == "call" {
                "endpoint_id"
            } else {
                "call_id"
            };
            let target = args
                .get(field)
                .and_then(|v| v.as_str())
                .ok_or("missing treg target")?;
            if target.is_empty()
                || target.len() > 100
                || !target.as_bytes()[0].is_ascii_alphanumeric()
                || !target
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
                || target.contains("//")
                || target.contains("..")
            {
                return Err("invalid treg target".into());
            }
            if let Some(method_val) = args.get("method")
                && !method_val.is_null()
            {
                let method = method_val.as_str().ok_or("invalid method")?;
                let upper = method.to_ascii_uppercase();
                if !matches!(
                    upper.as_str(),
                    "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD"
                ) {
                    return Err("unsupported http method".into());
                }
                label.push(' ');
                label.push_str(&upper);
            }
            label.push(' ');
            label.push_str(target);
        }
        Ok(label)
    }

    pub fn call(&mut self, name: &str, args: &Value) -> Result<Value, ToolCallError> {
        self.label(name, args).map_err(|_| ToolCallError::Failed)?;
        let effective_args = if self.oauth.is_some() {
            let initial = self.initial_policy.as_ref().ok_or(ToolCallError::Failed)?;
            let checked = cloud_args(initial, name, args).map_err(|_| ToolCallError::Failed)?;
            let live = read_policy(&self.root, &self.info, &self.workspace)
                .map_err(|_| ToolCallError::Failed)?;
            cloud_args(&live, name, &checked).map_err(|_| ToolCallError::Failed)?;
            checked
        } else {
            args.clone()
        };

        let result = self
            .post(
                "tools/call",
                json!({ "name": name, "arguments": effective_args }),
            )?
            .ok_or(ToolCallError::Failed)?;

        if self.oauth.is_some() {
            let live = read_policy(&self.root, &self.info, &self.workspace)
                .map_err(|_| ToolCallError::Failed)?;
            cloud_args(&live, name, &effective_args).map_err(|_| ToolCallError::Failed)?;
            if name == "list_workspaces" {
                return cloud_scope(&result, &self.workspace, &self.profile_id)
                    .map_err(|_| ToolCallError::Failed);
            }
        }
        let content_arr = result
            .get("content")
            .and_then(|v| v.as_array())
            .ok_or(ToolCallError::Failed)?;
        let content: Vec<Value> = content_arr
            .iter()
            .filter_map(|c| {
                if c.get("type").and_then(|v| v.as_str()) == Some("text")
                    && let Some(text) = c.get("text").and_then(|v| v.as_str())
                {
                    Some(json!({ "type": "text", "text": text }))
                } else {
                    None
                }
            })
            .collect();
        let size = serde_json::to_vec(&content)
            .map(|v| v.len())
            .unwrap_or(MAX_TOOL_CONTENT_BYTES + 1);
        if content.is_empty() || size > MAX_TOOL_CONTENT_BYTES {
            return Ok(tool_error(
                "The tool result is empty or too large. Do not repeat a charged request.",
            ));
        }
        let is_error =
            result.get("isError") != Some(&Value::Bool(false)) && result.get("isError").is_some();
        Ok(json!({ "content": content, "isError": is_error }))
    }

    pub fn close(&mut self) {
        if let Some(ref mut d) = self.desktop {
            d.close();
        }
        if let Some(ref mut o) = self.oauth {
            o.close();
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.close();
    }
}

/// Frozen turn-time MCP tool catalog accepted for one Bot placement.
pub struct SelectedTools {
    pub tools: HashMap<String, Value>,
    targets: HashMap<String, (usize, String)>,
    clients: Vec<Connection>,
}

impl SelectedTools {
    pub fn open(
        root: &Path,
        provider: &str,
        keys: &[String],
        info: &RouteInfo,
        workspace: &str,
        profile_id: &str,
    ) -> Result<Self, String> {
        let home = user_home_dir().ok_or("missing home dir")?;
        let cloud_cfg = CloudMcpConfig::from_env();
        let mut tools = HashMap::new();
        let mut targets = HashMap::new();
        let mut clients = Vec::new();
        for key in keys {
            let mut client = Connection::open(
                root.to_path_buf(),
                home.clone(),
                cloud_cfg.clone(),
                provider,
                key,
                info,
                workspace,
                profile_id,
            )?;
            client.discover()?;
            let idx = clients.len();
            let prefix = client.prefix.clone();
            for (name, spec) in &client.tools {
                let exposed = format!("{prefix}__{name}");
                if tools.contains_key(&exposed) {
                    return Err("duplicate exposed tool name".into());
                }
                let mut exposed_spec = spec.clone();
                if let Some(obj) = exposed_spec.as_object_mut() {
                    obj.insert("name".into(), Value::String(exposed.clone()));
                }
                tools.insert(exposed.clone(), exposed_spec);
                targets.insert(exposed, (idx, name.clone()));
            }
            clients.push(client);
        }
        let encoded_len = serde_json::to_vec(&tools)
            .map(|v| v.len())
            .unwrap_or(MAX_TOOLS_CATALOG_BYTES + 1);
        if tools.is_empty() || encoded_len > MAX_TOOLS_CATALOG_BYTES {
            return Err("empty or oversized tool catalog".into());
        }
        Ok(Self {
            tools,
            targets,
            clients,
        })
    }

    pub fn tools_list(&self) -> Vec<Value> {
        let mut keys: Vec<&String> = self.tools.keys().collect();
        keys.sort();
        keys.into_iter().map(|k| self.tools[k].clone()).collect()
    }

    pub fn label(&self, exposed_name: &str, args: &Value) -> Result<String, String> {
        let (idx, method) = self.targets.get(exposed_name).ok_or("unknown tool")?;
        self.clients[*idx].label(method, args)
    }

    pub fn call(&mut self, exposed_name: &str, args: &Value) -> Result<Value, ToolCallError> {
        let (idx, method) = self
            .targets
            .get(exposed_name)
            .cloned()
            .ok_or(ToolCallError::Failed)?;
        self.clients[idx].call(&method, args)
    }

    pub fn close(&mut self) {
        for client in &mut self.clients {
            client.close();
        }
        self.clients.clear();
    }
}

/// Pure helper validating a `x<32hex>` tool key format (used by tests & parsers).
#[allow(dead_code)]
pub fn is_dynamic_tool_id(id: &str) -> bool {
    id.strip_prefix('x')
        .is_some_and(|rest| rest.len() == 32 && is_lower_hex(rest))
}
