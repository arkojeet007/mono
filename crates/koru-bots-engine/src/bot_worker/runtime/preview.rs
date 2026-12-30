// SPDX-License-Identifier: MPL-2.0
//! Windows test build only. A local operator assigns each Bot and its peer
//! conversations to a private listener. Keep the normal engine journal,
//! claims, observation stream, cancellation and Publish transaction.
use crate::messages::Delivery;
use hmac::{Hmac, Mac};
use koru_agent_accounts::cloud_routes::{Host, Route, compatible};
use koru_session_protocol::{
    AgentEvent, AgentTurnId, ApprovalChoiceId, ApprovalDecision, ApprovalId, CapabilitySet,
    ErrorCode,
};
use koru_session_runtime::providers::*;
use serde::Deserialize;
use serde_json::json;
use sha2::Sha256;
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddrV4, TcpStream},
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

// The offline example also compiles this module by path.
#[cfg(test)]
#[path = "preview/tests.rs"]
mod tests;

#[path = "preview/peers.rs"]
pub(crate) mod peers;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Conversation {
    Private(Uuid, Uuid),
    Room(Uuid, Uuid),
}

struct Router {
    root: Option<std::path::PathBuf>,
    local: Arc<dyn ManagedProviderFactory>,
    bot: Uuid,
    thread: Uuid,
    // Hold the shared lock across resume fallback, submit and shutdown.
    placement: Result<Placement, ()>,
    conversation: Option<Conversation>,
    call: Option<peers::Call>,
}
pub(crate) struct Placement {
    _guard: fs::File,
    pub(crate) ticket: Option<Ticket>,
}
#[derive(Clone, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ticket {
    #[serde(default)]
    pub(crate) chat_models: bool,
    #[serde(default)]
    chat_threads: bool,
    #[serde(default)]
    light: bool,
    #[serde(default)]
    remote: bool,
    #[serde(default)]
    treg: bool,
    #[serde(default = "legacy_provider")]
    pub(crate) provider: String,
    pub(crate) bot: Uuid,
    pub(crate) thread: Uuid,
    pub(crate) owner: Uuid,
    model: String,
    port: u16,
    key: String,
}

fn legacy_provider() -> String {
    "grok".into()
}

impl Ticket {
    // Native guests replay the supplied history on every turn. A persistent
    // Grok guest must explicitly support switching the active conversation.
    pub(crate) fn independent_chats(&self) -> bool {
        self.remote
            && self.chat_models
            && (matches!(self.provider.as_str(), "claude" | "codex") || self.chat_threads)
    }

    fn owner_chat(&self, bot: Uuid, thread: Uuid, conversation: Option<Conversation>) -> bool {
        self.bot == bot
            && !thread.is_nil()
            && (thread == self.thread
                || self.independent_chats()
                    && conversation == Some(Conversation::Private(self.owner, self.thread)))
    }

    fn room(&self, bot: Uuid, thread: Uuid, conversation: Option<Conversation>) -> bool {
        self.remote
            && self.bot == bot
            && !thread.is_nil()
            && thread != self.thread
            && conversation == Some(Conversation::Room(self.owner, self.thread))
    }

    fn decode(bot: Uuid, bytes: &[u8]) -> Result<Self, ()> {
        if bytes.len() > 2048 {
            return Err(());
        }
        let ticket: Self = serde_json::from_slice(bytes).map_err(|_| ())?;
        if bot.is_nil()
            || ticket.bot != bot
            || ticket.owner.is_nil()
            || ticket.thread.is_nil()
            || ticket.port == 0
            || ((ticket.light || ticket.chat_models) && !ticket.remote)
            || (ticket.chat_threads
                && (!ticket.chat_models
                    || !matches!(ticket.provider.as_str(), "grok" | "antigravity")))
            || ticket.remote != ticket.key.starts_with("a3700001")
            || ticket.key.len() != 64
            || !ticket
                .key
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || !matches!(
                ticket.provider.as_str(),
                "grok" | "claude" | "codex" | "antigravity" | "opencode"
            )
        {
            return Err(());
        }
        Ok(ticket)
    }

    pub(crate) fn paired(&self) -> bool {
        self.key.starts_with("b11a0001")
    }

    pub(crate) fn route(&self) -> Route {
        Route {
            bot: self.bot,
            owner: self.owner,
            thread: self.thread,
            port: self.port,
            remote: self.remote,
            paired: self.paired(),
            listener: *blake3::hash(self.key.as_bytes()).as_bytes(),
        }
    }

    // A paired or remote listener proves the precise Bot even if a sibling's
    // port and key were copied into its ticket. Never retry a legacy proof.
    fn proof(&self, side: &[u8], challenge: &Uuid, nonce: &[u8; 32]) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.key.as_bytes()).unwrap();
        if self.remote {
            mac.update(b"koru/resident-remote/v1\0");
        } else if self.paired() {
            mac.update(b"koru/resident-pair/v1\0");
        }
        mac.update(side);
        mac.update(challenge.as_bytes());
        mac.update(nonce);
        if self.paired() || self.remote {
            mac.update(self.owner.as_bytes());
            mac.update(self.bot.as_bytes());
            mac.update(self.thread.as_bytes());
        }
        mac
    }
}

pub(super) fn wrap(
    local: Arc<dyn ManagedProviderFactory>,
    root: Option<std::path::PathBuf>,
    bot: Uuid,
    thread: Uuid,
    placement: Result<Placement, ()>,
    conversation: Option<Conversation>,
    call: Option<peers::Call>,
) -> Arc<dyn ManagedProviderFactory> {
    Arc::new(Router {
        root,
        local,
        bot,
        thread,
        placement,
        conversation,
        call,
    })
}

fn failure() -> ProviderFailure {
    ProviderFailure::new(
        ErrorCode::ProviderFailed,
        ProviderStage::Read,
        ProviderDiagnostic::Io,
    )
}
pub(crate) fn placement_in_dir(dir: &std::path::Path, bot: Uuid) -> Result<Placement, ()> {
    fs::create_dir_all(dir).map_err(|_| ())?;
    let base = dir.join(format!("vm-{}", bot.simple()));
    let guard = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(base.with_extension("lock"))
        .map_err(|_| ())?;
    guard.try_lock_shared().map_err(|_| ())?;
    let ticket = read_ticket(bot, dir, &base)?;
    Ok(Placement {
        _guard: guard,
        ticket,
    })
}

#[allow(dead_code)] // Example `preview_chat` compiles this file by `#[path]`.
pub(crate) fn placement(root: &std::path::Path, bot: Uuid) -> Result<Placement, ()> {
    placement_in_dir(&koru_agent_accounts::cloud_routes::state_dir(root), bot)
}

fn read_ticket(
    bot: Uuid,
    dir: &std::path::Path,
    base: &std::path::Path,
) -> Result<Option<Ticket>, ()> {
    match fs::File::open(base.with_extension("json")) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Ok(f) => {
            let mut bytes = Vec::new();
            f.take(2049).read_to_end(&mut bytes).map_err(|_| ())?;
            let ticket = Ticket::decode(bot, &bytes)?;
            let host = Host::read_or_pool(dir).map_err(|_| ())?;
            if host == Host::Pool {
                if !ticket.remote {
                    return Err(());
                }
                return Ok(Some(ticket));
            }
            let selected = base.with_extension("pilot").try_exists().map_err(|_| ())?;
            if ticket.remote != selected
                && !(ticket.remote
                    && base
                        .with_file_name("agent37.host")
                        .try_exists()
                        .map_err(|_| ())?)
            {
                return Err(());
            }
            Ok(Some(ticket))
        }
        Err(_) => Err(()),
    }
}

impl ManagedProviderFactory for Router {
    fn create(&self, request: ManagedProviderRequest) -> Result<ManagedProvider, ProviderFailure> {
        let placement = self.placement.as_ref().map_err(|_| failure())?;
        let Some(ticket) = &placement.ticket else {
            return self.local.create(request);
        };
        let model = request
            .selection
            .as_ref()
            .and_then(|s| s.model.as_ref())
            .map_or("default", |m| m.as_str());
        if ticket.bot != self.bot
            || request.provider.as_str() != ticket.provider
            // Legacy tickets pin the main model and only allow peers elsewhere.
            || (ticket.thread == self.thread && !ticket.chat_models && ticket.model != model)
            || request
                .delegation
                .as_ref()
                .is_some_and(|d| d.resume.is_some())
        {
            return Err(failure());
        }
        // Never forward the launch request, account environment or delegation.
        // A new conversation does not inherit Full access from Main chat.
        let permission = self
            .root
            .as_deref()
            .filter(|_| self.thread == ticket.thread)
            .and_then(|root| {
                koru_agent_accounts::CloudChatPermission::new(
                    root,
                    ticket.owner,
                    ticket.bot,
                    ticket.thread,
                    &ticket.provider,
                )
            });
        Ok(ManagedProvider {
            control: Box::new(Guest {
                root: self.root.clone(),
                owner_chat: ticket.owner_chat(self.bot, self.thread, self.conversation),
                room: ticket.room(self.bot, self.thread, self.conversation),
                full_access: Box::new(move || {
                    permission
                        .as_ref()
                        .is_some_and(|p| p.full().unwrap_or(false))
                }),
                socket: None,
                ticket: ticket.clone(),
                chat_model: ticket.chat_models.then(|| model.to_owned()),
                call: self.call.clone(),
                outbound: None,
                announced: false,
                bot: self.bot,
                thread: self.thread,
                caps: None,
                turn: None,
                started: false,
                deadline: Instant::now(),
                partial: Vec::new(),
                reply: String::new(),
                approval: None,
                resolution: None,
                done: false,
            }),
            wake: Arc::new(Wake),
        })
    }
}
struct Wake;
impl ProviderWake for Wake {
    fn wake(&self) {}
}

// A legacy listener can coexist only with independently bound remote
// listeners for different Bots and threads belonging to the same owner.
fn unique_route(
    ticket: &Ticket,
    host: Host,
    names: impl Iterator<Item = std::io::Result<std::ffi::OsString>>,
    read: impl Fn(Uuid) -> Option<Route>,
) -> std::io::Result<()> {
    let mut found = false;
    let mut routes = vec![ticket.route()];
    let mut pilot = None;
    for name in names {
        let name = name?;
        let Some(name) = name.to_str() else { continue };
        if name.len() == 41
            && name.is_ascii()
            && name[..3].eq_ignore_ascii_case("vm-")
            && name[35..].eq_ignore_ascii_case(".pilot")
            && let Ok(bot) = Uuid::parse_str(&name[3..35])
        {
            if bot.is_nil() || pilot.replace(bot).is_some() {
                return Err(ErrorKind::PermissionDenied.into());
            }
            continue;
        }
        if name.len() != 40
            || !name.is_ascii()
            || !name[..3].eq_ignore_ascii_case("vm-")
            || !name[35..].eq_ignore_ascii_case(".json")
        {
            continue;
        }
        let Ok(bot) = Uuid::parse_str(&name[3..35]) else {
            continue;
        };
        if bot == ticket.bot && !found {
            found = true;
        } else if bot == ticket.bot
            || (host != Host::Pool && routes.len() >= koru_agent_accounts::cloud_routes::MAX_ROUTES)
        {
            return Err(ErrorKind::PermissionDenied.into());
        } else {
            let other = read(bot)
                .filter(|t| t.bot == bot)
                .ok_or(ErrorKind::PermissionDenied)?;
            routes.push(other);
        }
    }
    let remote_limit = if let Some(id) = pilot {
        if matches!(host, Host::Invalid | Host::Shared | Host::Pool)
            || routes.iter().any(|r| r.remote != (r.bot == id))
        {
            return Err(ErrorKind::PermissionDenied.into());
        }
        1
    } else {
        host.remote_limit()
    };
    (found && compatible(&routes, remote_limit))
        .then_some(())
        .ok_or_else(|| ErrorKind::PermissionDenied.into())
}

// Authenticate both ends before any text leaves the worker. Use independent
// challenges so a captured client proof cannot be used on a new connection.
pub(crate) fn authenticate_in_dir(
    dir: &std::path::Path,
    ticket: &Ticket,
    purpose: &[u8],
) -> std::io::Result<TcpStream> {
    // A pooled worker can outlive its connection. Recheck the local fence
    // before dialing. The operator checks expiry and revocation at admission.
    let base = dir.join(format!("vm-{}", ticket.bot.simple()));
    unique_route(
        ticket,
        Host::read_or_pool(dir)?,
        fs::read_dir(dir)?.map(|entry| entry.map(|e| e.file_name())),
        |bot| {
            let base = dir.join(format!("vm-{}", bot.simple()));
            match read_ticket(bot, dir, &base) {
                Ok(Some(t)) => Some(t.route()),
                Err(()) => {
                    let mut bytes = Vec::new();
                    fs::File::open(base.with_extension("json"))
                        .ok()?
                        .take(2049)
                        .read_to_end(&mut bytes)
                        .ok()?;
                    Route::starting(bot, &bytes)
                }
                Ok(None) => None,
            }
        },
    )?;
    if read_ticket(ticket.bot, dir, &base).ok().flatten().as_ref() != Some(ticket) {
        return Err(ErrorKind::PermissionDenied.into());
    }
    let mut socket = TcpStream::connect_timeout(
        &SocketAddrV4::new(Ipv4Addr::LOCALHOST, ticket.port).into(),
        Duration::from_secs(2),
    )?;
    socket.set_write_timeout(Some(Duration::from_secs(3)))?;
    socket.set_read_timeout(Some(Duration::from_secs(4)))?;
    handshake(&mut socket, ticket, purpose, Uuid::new_v4())?;
    Ok(socket)
}

pub(crate) fn authenticate(
    root: &std::path::Path,
    ticket: &Ticket,
    purpose: &[u8],
) -> std::io::Result<TcpStream> {
    authenticate_in_dir(
        &koru_agent_accounts::cloud_routes::state_dir(root),
        ticket,
        purpose,
    )
}

fn handshake(
    socket: &mut (impl Read + Write),
    ticket: &Ticket,
    purpose: &[u8],
    challenge: Uuid,
) -> std::io::Result<()> {
    socket.write_all(challenge.as_bytes())?;
    let mut nonce = [0; 32];
    let mut proof = [0; 32];
    socket.read_exact(&mut nonce)?;
    socket.read_exact(&mut proof)?;
    ticket
        .proof(b"operator", &challenge, &nonce)
        .verify_slice(&proof)
        .map_err(|_| ErrorKind::PermissionDenied)?;
    socket.write_all(
        &ticket
            .proof(purpose, &challenge, &nonce)
            .finalize()
            .into_bytes(),
    )?;
    let mut ready = [0];
    socket.read_exact(&mut ready)?;
    if ready != [1] {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(())
}

struct Guest {
    root: Option<std::path::PathBuf>,
    owner_chat: bool,
    room: bool,
    chat_model: Option<String>,
    full_access: Box<dyn Fn() -> bool + Send + Sync>,
    socket: Option<TcpStream>,
    ticket: Ticket,
    call: Option<peers::Call>,
    outbound: Option<peers::SendRequest>,
    announced: bool,
    bot: Uuid,
    thread: Uuid,
    caps: Option<AgentCapabilities>,
    turn: Option<AgentTurnId>,
    started: bool,
    deadline: Instant,
    partial: Vec<u8>,
    reply: String,
    approval: Option<PendingApproval>,
    resolution: Option<AgentEvent>,
    done: bool,
}

struct PendingApproval {
    id: ApprovalId,
    nonce: Uuid,
    choices: Vec<koru_session_protocol::ApprovalChoice>,
    expires: Instant,
}

impl PendingApproval {
    fn begin(
        turn_id: AgentTurnId,
        nonce: Uuid,
        tool: String,
    ) -> Result<(Self, AgentEvent), ProviderFailure> {
        if nonce.is_nil()
            || tool.is_empty()
            || tool.len() > 160
            || !tool
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-. :/".contains(&c))
        {
            return Err(failure());
        }
        let id = ApprovalId::mint();
        let choices = koru_session_protocol::one_time_approval_choices();
        let event = AgentEvent::ApprovalRequired {
            turn_id, approval_id: id, summary: tool,
            choices: choices.clone(),
            detail: Some("Allow one call from this Bot’s VM? This may use your connected account or credits.".into()),
        };
        Ok((
            Self {
                id,
                nonce,
                choices,
                expires: Instant::now() + Duration::from_secs(60),
            },
            event,
        ))
    }

    fn resolve(
        &self,
        id: ApprovalId,
        decision: ApprovalDecision,
        choice: Option<ApprovalChoiceId>,
    ) -> Result<bool, ProviderFailure> {
        if self.id != id || Instant::now() >= self.expires {
            return Err(failure());
        }
        let option =
            koru_session_protocol::resolve_approval_choice(&self.choices, decision, choice)
                .map_err(|_| failure())?;
        if option.intent.decision() != decision {
            return Err(failure());
        }
        Ok(option.intent.grants())
    }
}

const TURN_TIMEOUT: Duration = Duration::from_secs(320);

impl Guest {
    fn auth(&self, purpose: &[u8]) -> Result<TcpStream, ProviderFailure> {
        let result = match self.root.as_deref() {
            Some(root) => authenticate(root, &self.ticket, purpose),
            None => std::env::current_exe()
                .and_then(|exe| {
                    exe.parent()
                        .ok_or_else(|| std::io::Error::from(ErrorKind::NotFound))
                        .map(std::path::Path::to_path_buf)
                })
                .and_then(|dir| authenticate_in_dir(&dir, &self.ticket, purpose)),
        };
        result.map_err(|_| failure())
    }

    fn turn_failure(
        &self,
        turn: AgentTurnId,
        reason: &'static str,
        diagnostic: ProviderDiagnostic,
    ) -> ProviderFailure {
        tracing::warn!(target: "koru::bots", event = "cloud.turn_failed", bot = %self.bot,
            thread = %self.thread, %turn, provider = %self.ticket.provider, room = self.room,
            reason, elapsed_ms = self.deadline.checked_sub(TURN_TIMEOUT)
                .map_or(0, |start| start.elapsed().as_millis() as u64));
        let code = if diagnostic == ProviderDiagnostic::ModelUnavailable {
            ErrorCode::ProviderModelUnavailable
        } else {
            ErrorCode::ProviderFailed
        };
        ProviderFailure::new(code, ProviderStage::Read, diagnostic)
    }

    fn local_reply(&mut self, answer: &str) -> Result<(), ProviderFailure> {
        for frame in [json!({"delta":answer}), json!({"complete":answer})] {
            writeln!(self.partial, "{frame}").map_err(|_| failure())?;
        }
        Ok(())
    }

    fn send_decision(&mut self, allow: bool) -> Result<(), ProviderFailure> {
        let nonce = self.approval.as_ref().ok_or_else(failure)?.nonce;
        let turn = self.turn.ok_or_else(failure)?;
        let socket = self.socket.as_mut().ok_or_else(failure)?;
        writeln!(
            socket,
            "{}",
            json!({"turn":turn,"nonce":nonce,"allow":allow})
        )
        .map_err(|_| failure())?;
        self.approval = None;
        Ok(())
    }
}

fn affirms_routine(text: &str) -> bool {
    matches!(
        text.trim()
            .trim_end_matches(['.', '!'])
            .to_ascii_lowercase()
            .as_str(),
        "let's do this" | "let’s do this" | "let's do it" | "let’s do it" | "yes, schedule it"
    )
}

// A quote is separate from the message body. Only the owner's own
// instruction is eligible. An intervening cancellation or change of topic
// invalidates it. Repeated affirmations must point to that same message.
fn confirmed_routine<'a>(delivery: &'a Delivery, sender: &str) -> Option<&'a str> {
    let [reply] = delivery.work.as_slice() else {
        return None;
    };
    let quoted = reply.content.in_reply_to.filter(|id| !id.is_nil())?;
    if !affirms_routine(&reply.content.body) {
        return None;
    }
    let request = delivery.context.iter().rev().find(|m| {
        m.sender == sender
            && !(m.content.in_reply_to == Some(quoted) && affirms_routine(&m.content.body))
    })?;
    if request.id != quoted
        || request.sequence >= reply.sequence
        || !request.content.attachments.is_empty()
        || !request.content.references.is_empty()
    {
        return None;
    }
    let body = request.content.body.trim();
    let lower = body.to_ascii_lowercase();
    let command = ["can you ", "could you ", "would you "]
        .iter()
        .find_map(|prefix| lower.strip_prefix(prefix))
        .unwrap_or(&lower);
    let command = command.strip_prefix("please ").unwrap_or(command);
    let rest = ["create ", "schedule ", "set up ", "setup ", "add "]
        .iter()
        .find_map(|verb| command.strip_prefix(verb))?;
    let task = ["a routine ", "the routine ", "routine "]
        .iter()
        .find_map(|prefix| rest.strip_prefix(prefix))?;
    // Do not replay a cadence-only follow-up that would inherit a different task.
    let (before, after) = task.split_once("every ")?;
    let goal = before.trim();
    let has_goal = !matches!(
        goal,
        "" | "that runs"
            | "to run"
            | "runs"
            | "run"
            | "that repeats"
            | "repeats"
            | "to repeat"
            | "repeat"
    );
    (has_goal || after.contains(" to ")).then_some(body)
}

// Use only the two participants' plain text. The outer session input also
// carries page contents, instructions and file paths that must stay local.
pub(crate) fn project(
    delivery: &Delivery,
    bot: Uuid,
    owner: Uuid,
    thread: Uuid,
) -> Option<serde_json::Value> {
    let first = delivery.work.first()?;
    let sender = format!("person:{owner}");
    if delivery.work.iter().any(|m| m.sender != sender)
        || delivery.uncertain
        || !delivery.resume_accepted.is_empty()
    {
        return None;
    }
    let mut history = Vec::new();
    let assistant = bot.to_string();
    let mut cards = std::collections::HashSet::new();
    let mut retryable = false;
    let mut supersedes = None;
    let mut pending = Vec::new();
    for (index, message) in delivery.context.iter().chain(&delivery.work).enumerate() {
        let context = index < delivery.context.len();
        if context && peers::skip_context(message, bot, thread) {
            continue;
        }
        // Old provider questions and their answers stay in the local ledger.
        // Neither a past choice nor its private contents belong in a new turn.
        // Like tool receipts and setup failures it has no text to send.
        // Never drop a work item or serialize a notice or page reference.
        if context
            && message.content.body.is_empty()
            && message.content.attachments.is_empty()
            && message.routine_context.is_none()
            && !message.truncated
            && let [reference] = message.content.references.as_slice()
        {
            // New thread leaves an empty navigation link in Main chat.
            if message.sender == sender
                && message.content.in_reply_to.is_none()
                && message.content.deadline_ms.is_none()
                && let Some(side) = reference
                    .get("thread")
                    .and_then(|v| v.as_str())
                    .and_then(|id| Uuid::parse_str(id).ok())
                && !side.is_nil()
                && side != thread
                && *reference == json!({"thread": side})
            {
                continue;
            }
            if message.sender == assistant
                && matches!(
                    reference.get("notice").and_then(|v| v.as_str()),
                    Some(
                        "session_setup_failed"
                            | "operation_applied"
                            | "turn_stopped"
                            | "model_switched"
                            | "handoff_note"
                    )
                )
            {
                retryable |= message.sequence > first.sequence
                    && reference["notice"] == "session_setup_failed";
                // Automatic Stop is recorded after the correction commits.
                // Ordinary history (including a manual Stop) has no authority
                // to interrupt a later session.
                if message.sequence > first.sequence && reference["notice"] == "turn_stopped" {
                    supersedes = Some(Uuid::parse_str(reference["turn"].as_str()?).ok()?);
                }
                continue;
            }
            if let Some(id) = reference
                .get("question")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
            {
                if message.sender == assistant && reference["notice"] == "question" {
                    let kind = reference["prompt"]["kind"].as_str()?;
                    if kind == "approval"
                        || matches!(
                            serde_json::from_value(reference["prompt"].clone()),
                            Ok(crate::questions::Prompt::Questions { .. })
                        )
                    {
                        cards.insert((id, kind));
                        continue;
                    }
                }
                if message.sender == sender
                    && let Some(kind) = reference["answer"]["kind"].as_str()
                    && cards.remove(&(id, kind))
                    && (kind == "approval"
                        || matches!(
                            serde_json::from_value(reference["answer"].clone()),
                            Ok(crate::questions::Answer::Questions { .. })
                        ))
                {
                    continue;
                }
            }
        }
        // Keep the turn boundary for follow-ups, but never forward an old
        // attachment's local path, metadata or potentially dependent caption.
        if context
            && message.sender == sender
            && !message.content.attachments.is_empty()
            && message.content.references.is_empty()
            && message.routine_context.is_none()
            && !message.truncated
            && message
                .content
                .attachments
                .iter()
                .all(|a| serde_json::from_value::<koru_ai_core::ChatAttachment>(a.clone()).is_ok())
        {
            history.push(json!(["user", "[Earlier attachment kept on this device]"]));
            continue;
        }
        if !message.content.attachments.is_empty()
            || !(message.content.references.is_empty()
                || (message.sender == assistant
                    && message.content.references == [json!({"kind":"reply","thread":thread})]))
            || message.routine_context.is_some()
            || message.truncated
            || message.content.body.trim().is_empty()
        {
            return None;
        }
        let role = if message.sender == sender {
            "user"
        } else if message.sender == assistant {
            "assistant"
        } else {
            return None;
        };
        if context {
            history.push(json!([role, message.content.body]));
        } else {
            pending.push(message.content.body.as_str());
        }
    }
    // RetrySetup reopens a failed delivery using a new turn ID. Include
    // subsequent queued owner messages in that one turn. Never infer
    // permission to replay a delivery after an unexplained crash.
    if delivery.continuation && !retryable {
        return None;
    }
    // The scheduler still validates the task, cadence and existing Routines.
    let text = if !delivery.continuation
        && supersedes.is_none()
        && let Some(request) = confirmed_routine(delivery, &sender)
    {
        request.to_owned()
    } else {
        pending.join("\n\n")
    };
    if text.chars().count() > 16000 {
        return None;
    }
    if history.len() > 200 {
        history.drain(..history.len() - 200);
    }
    let mut payload = json!({"turn":delivery.turn.id,"history":history,"text":text});
    if let Some(previous) = supersedes {
        payload["supersedes"] = json!(previous);
    }
    // Keep the newest validated context that fits the 64 KiB frame cap
    // instead of failing the turn once a long-running chat grows past it.
    while payload.to_string().len() > 65536 {
        let entries = payload["history"].as_array_mut()?;
        if entries.is_empty() {
            return None;
        }
        entries.remove(0);
    }
    Some(payload)
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Frame {
    Error(GuestError),
    Delta(String),
    Complete(String),
    Approval {
        nonce: Uuid,
        tool: String,
    },
    /// Non-terminal queue update forwarded by `route.py` (`pos >= 1` while
    /// queued, `0` when promoted to active/working; bounded to `0..=1000`).
    Queued(u32),
}

const MAX_QUEUE_POSITION: u32 = 1000;

/// Optional unstripped queue position envelope (`{"n": ..., "turn": ..., "queued": pos}`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueueFrame {
    #[serde(default)]
    #[allow(dead_code)]
    n: Option<u64>,
    #[serde(default)]
    turn: Option<Uuid>,
    queued: u32,
}

enum WireFrame {
    Standard(Frame),
    Queued(QueueFrame),
}

fn parse_wire_frame(bytes: &[u8]) -> Result<WireFrame, ()> {
    if let Ok(frame) = serde_json::from_slice::<Frame>(bytes) {
        if let Frame::Queued(pos) = frame
            && pos > MAX_QUEUE_POSITION
        {
            return Err(());
        }
        return Ok(WireFrame::Standard(frame));
    }
    if let Ok(queued) = serde_json::from_slice::<QueueFrame>(bytes) {
        if queued.queued > MAX_QUEUE_POSITION {
            return Err(());
        }
        return Ok(WireFrame::Queued(queued));
    }
    Err(())
}

fn queue_notice(turn_id: AgentTurnId, pos: u32) -> AgentEvent {
    let text = if pos == 0 {
        String::new()
    } else if pos == 1 {
        "Queued (#1) — starts when a slot opens".to_owned()
    } else {
        format!("Queued (#{pos}) — waiting for a slot")
    };
    AgentEvent::Notice { turn_id, text }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum GuestError {
    Provider,
    Timeout,
    Signin,
    Interrupted,
    RateLimit,
    #[serde(alias = "quota_exceeded")]
    Billing,
    Overloaded,
    ModelUnavailable,
}

impl GuestError {
    fn classify(self) -> (&'static str, ProviderDiagnostic) {
        match self {
            Self::Provider => ("guest_provider", ProviderDiagnostic::Io),
            Self::Timeout => ("guest_timeout", ProviderDiagnostic::Timeout),
            Self::Signin => ("guest_signin", ProviderDiagnostic::AuthenticationRequired),
            Self::Interrupted => ("guest_interrupted", ProviderDiagnostic::Io),
            Self::RateLimit => ("guest_rate_limit", ProviderDiagnostic::RateLimited),
            Self::Billing => ("guest_billing", ProviderDiagnostic::QuotaExceeded),
            Self::Overloaded => ("guest_overloaded", ProviderDiagnostic::ProviderOverloaded),
            Self::ModelUnavailable => (
                "guest_model_unavailable",
                ProviderDiagnostic::ModelUnavailable,
            ),
        }
    }
}
#[cfg(test)]
fn decode(
    reply: &mut String,
    line: &[u8],
    turn_id: AgentTurnId,
) -> Result<AgentEvent, ProviderFailure> {
    decode_text(
        reply,
        serde_json::from_slice(line).map_err(|_| failure())?,
        turn_id,
    )
}
fn decode_text(
    reply: &mut String,
    frame: Frame,
    turn_id: AgentTurnId,
) -> Result<AgentEvent, ProviderFailure> {
    match frame {
        Frame::Delta(text) if !text.is_empty() && reply.len() + text.len() <= 65536 => {
            reply.push_str(&text);
            Ok(AgentEvent::MessageDelta { turn_id, text })
        }
        Frame::Complete(text) if !text.trim().is_empty() && text == *reply => {
            Ok(AgentEvent::TurnCompleted { turn_id })
        }
        _ => Err(failure()),
    }
}
impl AgentControl for Guest {
    fn start(&mut self, start: AgentStart) -> Result<AgentCapabilities, ProviderFailure> {
        if self.caps.is_some() || start.resume.is_some() {
            return Err(failure());
        }
        let caps = AgentCapabilities {
            provider: self.ticket.provider.parse().map_err(|_| failure())?,
            executable_version: "vm-preview".parse().map_err(|_| failure())?,
            protocol_version: "1".parse().map_err(|_| failure())?,
            capabilities: CapabilitySet::new(vec![]),
            delegation: DelegationFacts::undeclared(),
        };
        self.caps = Some(caps.clone());
        Ok(caps)
    }
    fn capabilities(&self) -> Option<&AgentCapabilities> {
        self.caps.as_ref()
    }
    fn submit(&mut self, input: AgentInput) -> Result<(), ProviderFailure> {
        if self.turn.is_some() || self.caps.is_none() || !input.skills.is_empty() {
            return Err(failure());
        }
        #[derive(Deserialize)]
        struct Input {
            delivery: Delivery,
        }
        let data: Input = serde_json::from_str(&input.text).map_err(|_| failure())?;
        if data.delivery.turn.id.to_string() != input.turn_id.to_string() {
            return Err(failure());
        }
        let d = &data.delivery;
        self.turn = Some(input.turn_id);
        self.deadline = Instant::now() + TURN_TIMEOUT;
        // A text-only guest must never act on the caption in isolation.
        // Complete locally so the next message isn't stuck behind a retry.
        if !input.attachments.is_empty() || d.work.iter().any(|m| !m.content.attachments.is_empty())
        {
            let owner = format!("person:{}", self.ticket.owner);
            if !self.owner_chat
                || d.work.is_empty()
                || d.work.iter().any(|m| m.sender != owner)
                || d.uncertain
                || !d.resume_accepted.is_empty()
            {
                return Err(failure());
            }
            return self.local_reply("Cloud chat can’t read attachments yet. Paste the text or link in a new message, or move this bot to your device to use the attachment.");
        }
        let value = if self.room {
            let packet = peers::room_packet(d, self.bot, self.ticket.owner, self.thread)
                .ok_or_else(failure)?;
            if self.call.is_some()
                && let Some(request) = peers::SendRequest::room(d, self.bot, self.ticket.owner)
            {
                // Require the same live placement proof as private sends.
                // The Room action itself stays inside the local turn boundary.
                drop(self.auth(b"worker")?);
                self.outbound = Some(request);
                return Ok(());
            }
            packet
        } else if let Some(packet) = peers::packet(d, self.bot, self.thread) {
            self.owner_chat = false;
            packet
        } else {
            if !self.owner_chat {
                return Err(failure());
            }
            let mut value =
                project(d, self.bot, self.ticket.owner, self.thread).ok_or_else(failure)?;
            if self.thread == self.ticket.thread
                && self.call.is_some()
                && let Some(request) = peers::SendRequest::parse(d)
            {
                // A stale ticket cannot authorize a send. Release the probe
                // before the local Door can wake another Bot.
                let mut probe = self.auth(b"worker")?;
                if let Some(old) = value.get("supersedes") {
                    // Local Door handles this command. Forward only the Stop
                    // and wait for the operator to register it.
                    writeln!(probe, "{}", json!({"interrupt":old})).map_err(|_| failure())?;
                    let mut ack = [0];
                    probe.read_exact(&mut ack).map_err(|_| failure())?;
                    if ack != [1] {
                        return Err(failure());
                    }
                }
                drop(probe);
                self.outbound = Some(request);
                return Ok(());
            }
            // The guest scheduler and peer sessions keep the launch model.
            // Send the owner selection on every direct turn, including resets.
            if self.ticket.chat_threads && self.thread != self.ticket.thread {
                value["chat_thread"] = json!(self.thread);
            }
            if let Some(model) = &self.chat_model {
                value["chat_model"] = json!(model);
                if value.to_string().len() > 65536 {
                    return Err(failure());
                }
            }
            value
        };
        let mut socket = self.auth(b"worker")?;
        writeln!(socket, "{value}").map_err(|_| failure())?;
        self.socket = Some(socket);
        Ok(())
    }
    fn next_event(&mut self, timeout: Duration) -> Result<Option<AgentEvent>, ProviderFailure> {
        let turn = self.turn.ok_or_else(failure)?;
        if self.done {
            return Err(failure());
        }
        if Instant::now() >= self.deadline {
            return Err(self.turn_failure(turn, "desktop_deadline", ProviderDiagnostic::Timeout));
        }
        // The chat projection needs this boundary before it can safely
        // append live text. A delta without it could follow a stream gap.
        if !self.started {
            self.started = true;
            return Ok(Some(AgentEvent::TurnStarted { turn_id: turn }));
        }
        if self.outbound.is_some() {
            let tool_call_id = turn.to_string().parse().map_err(|_| failure())?;
            if !self.announced {
                self.announced = true;
                return Ok(Some(AgentEvent::ToolStarted {
                    turn_id: turn,
                    tool_call_id,
                    label: if self.room {
                        "handoff_in_room"
                    } else {
                        "message_bot"
                    }
                    .into(),
                    input: None,
                    parent: None,
                }));
            }
            let request = self.outbound.take().ok_or_else(failure)?;
            let call = self.call.as_ref().ok_or_else(failure)?;
            let (succeeded, answer) = if self.room {
                request.handoff(call, self.bot, self.thread)
            } else {
                request.send(call, self.bot)
            };
            self.local_reply(answer)?;
            return Ok(Some(AgentEvent::ToolCompleted {
                turn_id: turn,
                tool_call_id,
                succeeded,
                tool: None,
                failure: None,
                detail: None,
                output: None,
            }));
        }
        if let Some(event) = self.resolution.take() {
            return Ok(Some(event));
        }
        if let Some(pending) = &self.approval {
            let left = pending.expires.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                std::thread::sleep(timeout.min(left).min(Duration::from_millis(100)));
                return Ok(None);
            }
            let approval_id = pending.id;
            self.send_decision(false)?;
            return Ok(Some(AgentEvent::ApprovalExpired {
                turn_id: turn,
                approval_id,
            }));
        }
        if !self.partial.contains(&b'\n') {
            let socket = self.socket.as_mut().ok_or_else(failure)?;
            socket
                .set_read_timeout(Some(timeout))
                .map_err(|_| failure())?;
            let mut buf = [0; 8192];
            match socket.read(&mut buf) {
                Ok(0) => return Err(self.turn_failure(turn, "relay_eof", ProviderDiagnostic::Io)),
                Ok(n) => self.partial.extend_from_slice(&buf[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    return Ok(None);
                }
                Err(_) => {
                    return Err(self.turn_failure(turn, "relay_read", ProviderDiagnostic::Io));
                }
            }
        }
        if self.partial.len() > 262144 {
            return Err(failure());
        }
        let Some(end) = self.partial.iter().position(|b| *b == b'\n') else {
            return Ok(None);
        };
        let frame = parse_wire_frame(&self.partial[..end]).map_err(|_| {
            self.turn_failure(turn, "malformed_frame", ProviderDiagnostic::MalformedFrame)
        })?;
        let event = match frame {
            WireFrame::Queued(qf) => {
                if let Some(frame_turn) = qf.turn
                    && frame_turn.to_string() != turn.to_string()
                {
                    return Err(self.turn_failure(
                        turn,
                        "malformed_frame",
                        ProviderDiagnostic::MalformedFrame,
                    ));
                }
                queue_notice(turn, qf.queued)
            }
            WireFrame::Standard(Frame::Queued(pos)) => queue_notice(turn, pos),
            WireFrame::Standard(Frame::Error(error)) => {
                let (reason, diagnostic) = error.classify();
                return Err(self.turn_failure(turn, reason, diagnostic));
            }
            WireFrame::Standard(Frame::Approval { nonce, tool }) => {
                if !self.owner_chat || self.partial.len() != end + 1 {
                    return Err(failure());
                }
                let connected = self.ticket.treg
                    && [
                        "Treg.",
                        "Context7.",
                        "Microsoft Learn.",
                        "Desktop.",
                        "Remote.",
                        "Koru Cloud.",
                    ]
                    .iter()
                    .any(|name| tool.starts_with(name));
                let native = tool.strip_prefix("Provider.").is_some_and(|name| {
                    !name.is_empty()
                        && name.len() <= 150
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                });
                let provider = match self.ticket.provider.as_str() {
                    "grok" => "Grok",
                    "claude" if connected || native => "Claude",
                    "codex" if connected || native => "Codex",
                    _ => return Err(failure()),
                };
                let (pending, mut event) = PendingApproval::begin(turn, nonce, tool)?;
                if let AgentEvent::ApprovalRequired { summary, .. } = &mut event {
                    *summary = format!("{provider} · {summary}");
                }
                self.approval = Some(pending);
                // Only the authenticated guest's direct-chat account-tool
                // request reaches this branch. Re-read on each call so Ask
                // first takes effect even during a long-running turn.
                if (self.full_access)() {
                    self.send_decision(true)?;
                    self.partial.drain(..=end);
                    return Ok(None);
                }
                event
            }
            WireFrame::Standard(text) => decode_text(&mut self.reply, text, turn)?,
        };
        self.partial.drain(..=end);
        self.done = matches!(event, AgentEvent::TurnCompleted { .. });
        Ok(Some(event))
    }
    fn cancel(&mut self, _: AgentTurnId) -> Result<(), ProviderFailure> {
        self.shutdown()
    }
    fn answer_approval(
        &mut self,
        approval_id: ApprovalId,
        decision: ApprovalDecision,
        choice: Option<ApprovalChoiceId>,
    ) -> Result<(), ProviderFailure> {
        let turn_id = self.turn.ok_or_else(failure)?;
        let allow =
            self.approval
                .as_ref()
                .ok_or_else(failure)?
                .resolve(approval_id, decision, choice)?;
        self.send_decision(allow)?;
        self.resolution = Some(AgentEvent::ApprovalResolved {
            turn_id,
            approval_id,
            decision,
            choice,
        });
        Ok(())
    }
    fn diagnostics(&self) -> ProviderDiagnostics {
        Default::default()
    }
    fn shutdown(&mut self) -> Result<(), ProviderFailure> {
        if let Some(socket) = self.socket.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        Ok(())
    }
}
