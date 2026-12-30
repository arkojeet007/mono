// SPDX-License-Identifier: MPL-2.0
//! Pool-mode wire selectors, HMAC loopback authentication proofs, placement
//! tickets, sibling compatibility validation, and exclusive file locks.

use hmac::{Hmac, Mac};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::Path,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub const PAIR_PREFIX: &str = "b11a0001";
pub const REMOTE_PREFIX: &str = "a3700001";
pub const MAX_TICKET_BYTES: usize = 2048;
pub const MAX_TOOLS: usize = 64;
pub const KNOWN_TOOLS: &[&str] = &["treg", "context7", "learn"];
pub const PROVIDERS: &[&str] = &["grok", "claude", "codex", "antigravity", "opencode"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovePrefix {
    /// `s1.` shared / Pool destination.
    Shared,
    /// `a1.` legacy single-host destination.
    Host,
    /// `m1.` canonical move selector.
    Local,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlKind {
    /// `r1.<bot>`: return Bot to local device.
    Return,
    /// `c1.<bot>`: open native desktop viewer.
    View,
    /// `l1.<bot>`: switch to Light mode (unsupported in Pool mode).
    Light,
    /// `d1.<bot>`: switch to Desktop mode (unsupported in Pool mode).
    Desktop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteInfo {
    pub bot: String,
    pub thread: String,
    pub owner: String,
    pub model: String,
    pub provider: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveSelector {
    pub prefix: MovePrefix,
    /// Normalized canonical `m1.<thread>.<scope>.<provider>.<model_hex>.<digest>.<head>.0`.
    pub canonical: String,
    /// `v1.<scope[..128]>.<provider>.<model_hex>`.
    pub scope_v1: String,
    pub light: bool,
    pub selected_tools: Vec<String>,
    pub info: RouteInfo,
    pub workspace: Uuid,
    pub profile: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParsedRequest {
    Move(MoveSelector),
    Control { kind: ControlKind, bot: String },
}

pub fn is_lower_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn is_nonzero_uuid_hex(s: &str) -> bool {
    s.len() == 32 && is_lower_hex(s) && s.bytes().any(|b| b != b'0')
}

pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !is_lower_hex(s) {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for chunk in s.as_bytes().chunks_exact(2) {
        let pair = std::str::from_utf8(chunk).ok()?;
        out.push(u8::from_str_radix(pair, 16).ok()?);
    }
    Some(out)
}

pub fn valid_model(provider: &str, model: &str) -> bool {
    if model.len() > 230 {
        return false;
    }
    let base = if provider == "claude" {
        model.strip_suffix("[1m]").unwrap_or(model)
    } else {
        model
    };
    !base.is_empty()
        && base
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./:+@-".contains(&b))
}

pub fn valid_tool_token(token: &str) -> bool {
    if token == "koru" || KNOWN_TOOLS.contains(&token) {
        return true;
    }
    token
        .strip_prefix('x')
        .is_some_and(|rest| rest.len() == 32 && is_lower_hex(rest))
}

/// Parse a canonical `m1.<thread>.<scope>.<provider>.<model_hex>.<digest>.<head>.0`
/// selector, returning `(RouteInfo, scope_v1, workspace_uuid, profile_uuid)`.
pub fn parse_canonical_move(selector: &str) -> Result<(RouteInfo, String, Uuid, Uuid), String> {
    let fields: Vec<&str> = selector.split('.').collect();
    let ["m1", thread, scope, provider, encoded, digest, head, "0"] = fields.as_slice() else {
        return Err("invalid move selector structure".into());
    };
    if !is_nonzero_uuid_hex(thread)
        || scope.len() != 160
        || !is_lower_hex(scope)
        || !PROVIDERS.contains(provider)
        || encoded.is_empty()
        || encoded.len() > 460
        || !encoded.len().is_multiple_of(2)
        || !is_lower_hex(encoded)
        || digest.len() != 64
        || !is_lower_hex(digest)
        || head.is_empty()
        || head.len() > 20
        || !head.bytes().all(|b| b.is_ascii_digit())
        || head.parse::<u64>().is_err()
    {
        return Err("invalid move selector fields".into());
    }
    for i in (0..160).step_by(32) {
        if !is_nonzero_uuid_hex(&scope[i..i + 32]) {
            return Err("zero uuid component in selector".into());
        }
    }
    let decoded_bytes = hex_decode(encoded).ok_or_else(|| "invalid model hex".to_string())?;
    let model = String::from_utf8(decoded_bytes).map_err(|_| "non-utf8 model".to_string())?;
    if !model.is_ascii() || !valid_model(provider, &model) {
        return Err("invalid model name".into());
    }
    let owner = scope[0..32].to_owned();
    let workspace = Uuid::parse_str(&scope[64..96]).map_err(|_| "invalid workspace uuid")?;
    let bot = scope[96..128].to_owned();
    let profile = Uuid::parse_str(&scope[128..160]).map_err(|_| "invalid profile uuid")?;
    let scope_v1 = format!("v1.{}.{provider}.{encoded}", &scope[..128]);
    Ok((
        RouteInfo {
            bot,
            thread: (*thread).to_owned(),
            owner,
            model,
            provider: (*provider).to_owned(),
        },
        scope_v1,
        workspace,
        profile,
    ))
}

/// Parse any Pool/control request selector (`s1.`, `m1.`, `a1.`, `r1.`, `c1.`, `l1.`, `d1.`).
pub fn parse_request(input: &str) -> Result<ParsedRequest, String> {
    if let Some((prefix_str, rest)) = input.split_once('.') {
        let control = match prefix_str {
            "r1" => Some(ControlKind::Return),
            "c1" => Some(ControlKind::View),
            "l1" => Some(ControlKind::Light),
            "d1" => Some(ControlKind::Desktop),
            _ => None,
        };
        if let Some(kind) = control {
            if !is_nonzero_uuid_hex(rest) {
                return Err("invalid control bot id".into());
            }
            return Ok(ParsedRequest::Control {
                kind,
                bot: rest.to_owned(),
            });
        }
    }

    let (prefix, normalized_tail) = if let Some(rest) = input.strip_prefix("s1.") {
        (MovePrefix::Shared, rest)
    } else if let Some(rest) = input.strip_prefix("a1.") {
        (MovePrefix::Host, rest)
    } else if let Some(rest) = input.strip_prefix("m1.") {
        (MovePrefix::Local, rest)
    } else {
        return Err("unsupported selector prefix".into());
    };

    let (before_tools, selected_tools) = match normalized_tail.split_once(".tools-") {
        Some((base, names)) => {
            let tools: Vec<String> = names.split('-').map(str::to_owned).collect();
            if tools.is_empty() || tools.len() > MAX_TOOLS {
                return Err("invalid tool count".into());
            }
            let mut seen = HashSet::with_capacity(tools.len());
            for tool in &tools {
                if !valid_tool_token(tool) || !seen.insert(tool.as_str()) {
                    return Err("invalid or duplicate tool token".into());
                }
            }
            (base, tools)
        }
        None => (normalized_tail, Vec::new()),
    };

    let (core_tail, light) = match before_tools.strip_suffix(".light") {
        Some(base) => {
            if prefix != MovePrefix::Shared {
                return Err("Light mode requires a shared selector".into());
            }
            (base, true)
        }
        None => (before_tools, false),
    };

    let canonical = format!("m1.{core_tail}");
    let (info, scope_v1, workspace, profile) = parse_canonical_move(&canonical)?;

    Ok(ParsedRequest::Move(MoveSelector {
        prefix,
        canonical,
        scope_v1,
        light,
        selected_tools,
        info,
        workspace,
        profile,
    }))
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    OsRng.fill_bytes(&mut buf);
    buf
}

pub fn mint_remote_key() -> String {
    let raw = hex_encode(&random_bytes::<32>());
    format!("{REMOTE_PREFIX}{}", &raw[REMOTE_PREFIX.len()..])
}

/// Compute the HMAC-SHA256 loopback authentication proof matching
/// `route.py:proof_for` and `koru-bots-engine`'s `preview.rs:Ticket::proof`
/// byte-for-byte.
pub fn proof_for(
    key: &str,
    owner_hex: &str,
    bot_hex: &str,
    thread_hex: &str,
    side: &[u8],
    challenge: &[u8; 16],
    nonce: &[u8; 32],
) -> Result<[u8; 32], String> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).map_err(|_| "invalid hmac key")?;
    let paired = key.starts_with(PAIR_PREFIX);
    let remote = key.starts_with(REMOTE_PREFIX);
    if remote {
        mac.update(b"koru/resident-remote/v1\0");
    } else if paired {
        mac.update(b"koru/resident-pair/v1\0");
    }
    mac.update(side);
    mac.update(challenge);
    mac.update(nonce);
    if paired || remote {
        let owner = hex_decode(owner_hex)
            .filter(|b| b.len() == 16)
            .ok_or("invalid owner hex")?;
        let bot = hex_decode(bot_hex)
            .filter(|b| b.len() == 16)
            .ok_or("invalid bot hex")?;
        let thread = hex_decode(thread_hex)
            .filter(|b| b.len() == 16)
            .ok_or("invalid thread hex")?;
        mac.update(&owner);
        mac.update(&bot);
        mac.update(&thread);
    }
    let out: [u8; 32] = mac.finalize().into_bytes().into();
    Ok(out)
}

/// Constant-time HMAC proof verification.
pub fn verify_proof(
    key: &str,
    owner_hex: &str,
    bot_hex: &str,
    thread_hex: &str,
    side: &[u8],
    challenge: &[u8; 16],
    nonce: &[u8; 32],
    candidate: &[u8],
) -> bool {
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(key.as_bytes()) else {
        return false;
    };
    let paired = key.starts_with(PAIR_PREFIX);
    let remote = key.starts_with(REMOTE_PREFIX);
    if remote {
        mac.update(b"koru/resident-remote/v1\0");
    } else if paired {
        mac.update(b"koru/resident-pair/v1\0");
    }
    mac.update(side);
    mac.update(challenge);
    mac.update(nonce);
    if paired || remote {
        let Some(owner) = hex_decode(owner_hex).filter(|b| b.len() == 16) else {
            return false;
        };
        let Some(bot) = hex_decode(bot_hex).filter(|b| b.len() == 16) else {
            return false;
        };
        let Some(thread) = hex_decode(thread_hex).filter(|b| b.len() == 16) else {
            return false;
        };
        mac.update(&owner);
        mac.update(&bot);
        mac.update(&thread);
    }
    mac.verify_slice(candidate).is_ok()
}

/// Canonical compact JSON bytes with recursively sorted object keys, matching
/// Python `json.dumps(v, separators=(",", ":"), sort_keys=True).encode()`.
pub fn canonical_json_bytes(value: &serde_json::Value) -> Result<Vec<u8>, String> {
    let mut cloned = value.clone();
    cloned.sort_all_objects();
    serde_json::to_vec(&cloned).map_err(|_| "json serialization failed".into())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex_encode(&Sha256::digest(bytes))
}

pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub fn json_fingerprint(value: &serde_json::Value) -> Result<String, String> {
    Ok(sha256_hex(&canonical_json_bytes(value)?))
}

/// In-flight placement reservation written before the remote seat is ready.
/// Matches `koru_agent_accounts::cloud_routes::Route::starting`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartingTicket {
    pub state: String,
    pub remote: bool,
    pub bot: String,
    pub owner: String,
    pub thread: String,
}

impl StartingTicket {
    pub fn for_info(info: &RouteInfo) -> Self {
        Self {
            state: "starting".into(),
            remote: true,
            bot: info.bot.clone(),
            owner: info.owner.clone(),
            thread: info.thread.clone(),
        }
    }

    pub fn to_value(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("StartingTicket serializes")
    }
}

/// Settled placement ticket read by `koru-bots-engine` (`preview.rs`) and
/// `apps/koru` (`routes.rs`). Field set matches `preview.rs:Ticket`
/// (`#[serde(deny_unknown_fields)]`) exactly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveTicket {
    pub bot: String,
    pub owner: String,
    pub thread: String,
    pub model: String,
    pub provider: String,
    pub port: u16,
    pub key: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub remote: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub chat_models: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub chat_threads: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub light: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub treg: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl ActiveTicket {
    pub fn validate(&self, expected_bot: Option<&str>) -> Result<(), String> {
        if let Some(bot) = expected_bot
            && self.bot != bot
        {
            return Err("ticket bot mismatch".into());
        }
        if !is_nonzero_uuid_hex(&self.bot)
            || !is_nonzero_uuid_hex(&self.owner)
            || !is_nonzero_uuid_hex(&self.thread)
            || self.port == 0
            || self.key.len() != 64
            || !is_lower_hex(&self.key)
            || self.remote != self.key.starts_with(REMOTE_PREFIX)
            || ((self.light || self.chat_models) && !self.remote)
            || (self.chat_threads
                && (!self.chat_models || !matches!(self.provider.as_str(), "grok" | "antigravity")))
            || !PROVIDERS.contains(&self.provider.as_str())
            || !valid_model(&self.provider, &self.model)
        {
            return Err("invalid active ticket".into());
        }
        Ok(())
    }

    pub fn decode(bytes: &[u8], expected_bot: Option<&str>) -> Result<Self, String> {
        if bytes.len() > MAX_TICKET_BYTES {
            return Err("oversized ticket".into());
        }
        let ticket: Self = serde_json::from_slice(bytes).map_err(|_| "malformed ticket")?;
        ticket.validate(expected_bot)?;
        Ok(ticket)
    }

    pub fn to_value(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("ActiveTicket serializes")
    }
}

/// Validate sibling `vm-*.json` files in `state_dir` for Pool-mode admission.
/// Matches `route.py:validate_siblings` with `shared = true, pool = true`.
pub fn validate_siblings(
    incoming: Option<&RouteInfo>,
    incoming_remote: bool,
    siblings: &[(String, Vec<u8>)],
    shared: bool,
    pool: bool,
) -> Result<(), String> {
    let mut local_cap: isize = 1;
    let mut remote_cap: isize = if incoming.is_some() {
        if shared { 5 } else { 1 }
    } else {
        0
    };
    let mut bots = HashSet::new();
    let mut threads = HashSet::new();
    if let Some(info) = incoming {
        bots.insert(info.bot.clone());
        threads.insert(info.thread.clone());
        if incoming_remote {
            remote_cap -= 1;
        } else {
            local_cap -= 1;
        }
    }

    for (name, bytes) in siblings {
        if bytes.len() > MAX_TICKET_BYTES {
            return Err("Incompatible placements.".into());
        }
        let other: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|_| "Incompatible placements.")?;
        let Some(obj) = other.as_object() else {
            return Err("Incompatible placements.".into());
        };
        let field = |k: &str| {
            obj.get(k)
                .and_then(|v| v.as_str())
                .filter(|s| is_nonzero_uuid_hex(s))
        };
        let (Some(bot), Some(owner), Some(thread)) =
            (field("bot"), field("owner"), field("thread"))
        else {
            return Err("Incompatible placements.".into());
        };
        if *name != format!("vm-{bot}.json") {
            return Err("Incompatible placements.".into());
        }

        let pending = shared
            && obj.len() == 5
            && obj.get("state").and_then(|v| v.as_str()) == Some("starting")
            && obj.get("remote").and_then(|v| v.as_bool()) == Some(true);

        let remote_flag = match obj.get("remote") {
            None => false,
            Some(v) => v.as_bool().ok_or("Incompatible placements.")?,
        };

        if !pending {
            if obj.contains_key("state") {
                return Err("Incompatible placements.".into());
            }
            let Some(key) = obj.get("key").and_then(|v| v.as_str()) else {
                return Err("Incompatible placements.".into());
            };
            if key.len() != 64
                || !is_lower_hex(key)
                || key.starts_with(PAIR_PREFIX)
                || remote_flag != key.starts_with(REMOTE_PREFIX)
            {
                return Err("Incompatible placements.".into());
            }
        }

        if let Some(info) = incoming
            && owner != info.owner
        {
            return Err("Incompatible placements.".into());
        }
        if !bots.insert(bot.to_owned()) || !threads.insert(thread.to_owned()) {
            return Err("Incompatible placements.".into());
        }

        if remote_flag {
            remote_cap -= 1;
            if remote_cap < 0 && !(incoming.is_some() && shared && pool) {
                return Err("No available seat.".into());
            }
        } else {
            local_cap -= 1;
            if local_cap < 0 {
                return Err("No available seat.".into());
            }
        }
    }
    Ok(())
}

/// Exclusive advisory file lock using Rust std's native `File::try_lock`,
/// compatible with `preview.rs`'s `File::try_lock_shared` on Windows and Unix.
pub struct ExclusiveLock {
    file: File,
}

impl ExclusiveLock {
    pub fn acquire(path: &Path, wait: Duration) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let deadline = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { file }),
                Err(TryLockError::WouldBlock) => {
                    if Instant::now() >= deadline {
                        return Err(io::Error::new(io::ErrorKind::WouldBlock, "lock busy"));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(TryLockError::Error(err)) => return Err(err),
            }
        }
    }
}

impl Drop for ExclusiveLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// Read an optional file bounded to `limit` bytes. Returns `Ok(None)` when absent.
pub fn read_optional_bounded(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file exceeded size bound",
        ));
    }
    Ok(Some(bytes))
}

/// Durably write `bytes` via unique sibling temp file + `sync_all` + rename.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let suffix = hex_encode(&random_bytes::<12>());
    let scratch = path.with_extension(suffix);
    {
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&scratch)?;
        out.write_all(bytes)?;
        out.sync_all()?;
    }
    if let Err(err) = fs::rename(&scratch, path) {
        let _ = fs::remove_file(&scratch);
        return Err(err);
    }
    Ok(())
}
