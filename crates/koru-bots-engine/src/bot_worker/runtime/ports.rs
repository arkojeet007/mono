// SPDX-License-Identifier: MPL-2.0
use super::client::Client;
use crate::{
    Error,
    authority::{Binding, Call, Mint, Secret},
    bot_database::{BotDatabase, JournalEntry},
    capacity::Reservation,
    carrier::{Command, LaunchProvenance, Reply},
    door,
    messages::{Delivery, Resume, RunStats, Turn},
    sessions, workspace,
};
use koru_session_protocol::{AgentEvent, DelegationLaunch};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

#[cfg(test)]
mod tests;

pub(super) struct Port {
    instructions: koru_delegate_preamble::session::Configuration,
    assigned: bool,
    provenance: Option<LaunchProvenance>,
    root: Option<std::path::PathBuf>,
    paths: Arc<super::paths::Paths>,
    pub client: Client,
    pub reservation: Reservation,
    pub workspace: koru_ipc::Endpoint,
    pub endpoint: koru_session_protocol::McpEndpoint,
    pub registry: Arc<door::http::Registry>,
    pub database: Arc<Mutex<BotDatabase>>,
    state: Mutex<State>,
}
#[derive(Default)]
struct State {
    task: Option<crate::reach::Task>,
    limit: Option<String>,
    secret: Option<Secret>,
    turn: Option<Turn>,
    final_stats: Option<RunStats>,
}
impl Port {
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(super) fn peer_call(&self, raw: &[u8]) -> Option<Value> {
        // Drop the state lock before the normal Door binds and journals the call.
        let secret = self.state.lock().ok()?.secret.clone()?;
        self.registry.by_secret(&secret).ok()?.call(raw).ok()
    }

    pub(super) fn limited_workspace(&self) -> Result<Option<Uuid>, Error> {
        Ok(self
            .state
            .lock()
            .map_err(|_| Error::StorageUnavailable)?
            .task
            .filter(|task| !task.wide())
            .map(|task| task.workspace))
    }
    pub fn new(
        client: Client,
        reservation: Reservation,
        workspace: koru_ipc::Endpoint,
        endpoint: koru_session_protocol::McpEndpoint,
        registry: Arc<door::http::Registry>,
        database: Arc<Mutex<BotDatabase>>,
        paths: Arc<super::paths::Paths>,
    ) -> Self {
        Self {
            instructions: Default::default(),
            assigned: false,
            provenance: None,
            root: None,
            paths,
            client,
            reservation,
            workspace,
            endpoint,
            registry,
            database,
            state: Mutex::new(State::default()),
        }
    }
    pub fn with_root(mut self, root: std::path::PathBuf) -> Self {
        self.root = Some(root);
        self
    }
    pub fn with_instructions(
        mut self,
        configuration: koru_delegate_preamble::session::Configuration,
        assigned: bool,
    ) -> Self {
        self.instructions = configuration;
        self.assigned = assigned;
        self
    }
    pub fn with_provenance(mut self, provenance: LaunchProvenance) -> Self {
        self.provenance = Some(provenance);
        self
    }
    pub fn turn(&self) -> Option<Turn> {
        self.state.lock().ok().and_then(|s| s.turn)
    }
    pub fn final_stats(&self) -> Option<RunStats> {
        self.state.lock().ok().and_then(|s| s.final_stats.clone())
    }
    fn thread(&self, thread: Uuid) -> Result<(), Error> {
        if self.reservation.key.thread == thread {
            Ok(())
        } else {
            Err(Error::NotAllowed)
        }
    }
}
impl Drop for Port {
    fn drop(&mut self) {
        if let Ok(state) = self.state.get_mut() {
            if let Some(turn) = state.turn {
                self.paths.remove(turn.session);
            }
            if let Some(secret) = &state.secret {
                self.registry.remove(secret);
            }
        }
    }
}
impl sessions::Port for Port {
    fn instructions(&self) -> koru_delegate_preamble::Resolved {
        self.instructions.resolve()
    }
    fn assigned_instructions(&self) -> Option<koru_delegate_preamble::Resolved> {
        self.assigned.then(|| self.instructions.resolve_assigned())
    }
    fn input(&self, delivery: &Delivery) -> Result<workspace::input::Prepared, Error> {
        if delivery
            .context
            .iter()
            .chain(&delivery.work)
            .all(|m| m.content.attachments.is_empty())
        {
            return workspace::input::Prepared::empty(delivery);
        }
        let secret = {
            let state = self.state.lock().map_err(|_| Error::StorageUnavailable)?;
            if state.turn != Some(delivery.turn) {
                return Err(Error::StaleTurn);
            }
            state.secret.clone().ok_or(Error::Unauthenticated)?
        };
        let prepared =
            workspace::prepare_input(&self.workspace, secret, delivery.turn, delivery.id)?;
        self.paths.install(delivery, &prepared)?;
        Ok(prepared)
    }
    fn limited_directory(&self, workspace: Uuid) -> Result<std::path::PathBuf, Error> {
        Ok(crate::folders::limited_path(
            self.root.as_deref().ok_or(Error::NotAllowed)?,
            self.reservation.key.bot,
            workspace,
        ))
    }
    fn context(&self, thread: Uuid) -> Result<sessions::Context, Error> {
        self.thread(thread)?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match self.client.call(Command::Context {
                reservation: self.reservation,
            })? {
                Reply::Context(mut context) => {
                    let mut state = self.state.lock().map_err(|_| Error::StorageUnavailable)?;
                    state.limit = context.limit.take();
                    state.task = match context.launch {
                        Some(crate::reach::Launch::Start { task, .. }) => task,
                        _ => None,
                    };
                    return Ok(context);
                }
                Reply::ContextPending if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(100))
                }
                Reply::ContextPending => return Err(Error::EngineUnavailable),
                _ => return Err(Error::InvalidRequest),
            }
        }
    }
    fn credential(&self, thread: Uuid, command: Uuid) -> Result<sessions::SessionGrant, Error> {
        self.thread(thread)?;
        let mut command = command;
        for _ in 0..3 {
            let predecessor = match self.client.call(Command::Head {
                reservation: self.reservation,
            }) {
                Ok(Reply::Head(head)) => head,
                Err(Error::EngineUnavailable) => {
                    command = Uuid::new_v4();
                    continue;
                }
                Err(error) => return Err(error),
                _ => return Err(Error::InvalidRequest),
            };
            let issued = match self.client.call(Command::Mint {
                reservation: self.reservation,
                request: Mint {
                    command,
                    thread,
                    predecessor,
                },
            }) {
                Ok(Reply::Issued(issued)) => issued,
                Err(Error::EngineUnavailable | Error::SessionConflict) => {
                    command = Uuid::new_v4();
                    continue;
                }
                Err(error) => return Err(error),
                _ => return Err(Error::InvalidRequest),
            };
            let Some(secret) = issued.secret else {
                command = Uuid::new_v4();
                continue;
            };
            let port = Arc::new(ToolPort {
                limit: self
                    .state
                    .lock()
                    .map_err(|_| Error::StorageUnavailable)?
                    .limit
                    .clone(),
                client: self.client.clone(),
                reservation: self.reservation,
                session: issued.session,
                workspace: self.workspace.clone(),
                database: Arc::clone(&self.database),
            });
            let door = door::Door::open(secret.clone(), port)?;
            let tools = door
                .catalog()?
                .into_iter()
                .map(|t| {
                    t["name"]
                        .as_str()
                        .ok_or(Error::InvalidRequest)?
                        .parse()
                        .map_err(|_| Error::InvalidRequest)
                })
                .collect::<Result<Vec<koru_session_protocol::McpToolName>, Error>>()?;
            self.registry.install(door)?;
            let mut state = self.state.lock().map_err(|_| Error::StorageUnavailable)?;
            if let Some(previous) = state.secret.replace(secret.clone()) {
                self.registry.remove(&previous);
            }
            return Ok(sessions::SessionGrant {
                session: issued
                    .session
                    .to_string()
                    .parse()
                    .map_err(|_| Error::InvalidRequest)?,
                launch: DelegationLaunch {
                    // The model rides in the request's selection, as every
                    // provider reads it. Codex refuses a launch that names
                    // one (2026-12-01: a Bot on GPT-6.2-Astra "can't run as
                    // a Bot"); ACP reads either.
                    model: None,
                    mcp_endpoint: self.endpoint.clone(),
                    credential: Some(secret.expose().parse().map_err(|_| Error::InvalidRequest)?),
                    tools: tools.try_into().map_err(|_| Error::InvalidRequest)?,
                    resume: None,
                    // A Bot runs even when its agent's sub-agents cannot
                    // be switched off (2026-12-01).
                    children_allowed: true,
                },
            });
        }
        Err(Error::EngineUnavailable)
    }
    fn claim(
        &self,
        thread: Uuid,
        session: Uuid,
        resume: Resume,
        budget: usize,
    ) -> Result<Option<Delivery>, Error> {
        self.thread(thread)?;
        let task = self
            .state
            .lock()
            .map_err(|_| Error::StorageUnavailable)?
            .task;
        let Reply::Delivery(delivery) = self.client.call(Command::Claim {
            task,
            reservation: self.reservation,
            session,
            resume,
            budget,
            provenance: self.provenance.clone(),
        })?
        else {
            return Err(Error::InvalidRequest);
        };
        if let Some(delivery) = &delivery {
            self.state
                .lock()
                .map_err(|_| Error::StorageUnavailable)?
                .turn = Some(delivery.turn);
        }
        Ok(delivery)
    }
    fn accepted(&self, turn: Turn, delivery: Uuid) -> Result<(), Error> {
        self.client.done(Command::Accepted {
            reservation: self.reservation,
            turn,
            delivery,
        })
    }
    fn answers(&self, turn: Turn) -> Result<Vec<crate::questions::Delivery>, Error> {
        match self.client.call(Command::Answers {
            reservation: self.reservation,
            turn,
        })? {
            Reply::Answers(answers) => Ok(answers),
            _ => Err(Error::InvalidRequest),
        }
    }
    fn answer_sent(&self, turn: Turn, question: Uuid, command: Uuid) -> Result<(), Error> {
        self.client.done(Command::AnswerSent {
            reservation: self.reservation,
            turn,
            question,
            command,
        })
    }
    fn offer_steer(&self, turn: Turn, budget: usize) -> Result<Option<Delivery>, Error> {
        match self.client.call(Command::OfferSteer {
            reservation: self.reservation,
            turn,
            budget,
        })? {
            Reply::Delivery(delivery) => Ok(delivery),
            _ => Err(Error::InvalidRequest),
        }
    }
    fn reject_steer(&self, turn: Turn, delivery: Uuid) -> Result<(), Error> {
        self.client.done(Command::RejectSteer {
            reservation: self.reservation,
            turn,
            delivery,
        })
    }
    fn unknown(&self, turn: Turn, delivery: Uuid) -> Result<(), Error> {
        self.client.done(Command::Unknown {
            reservation: self.reservation,
            turn,
            delivery,
        })
    }
    fn event(&self, turn: Turn, event: &AgentEvent) -> Result<(), Error> {
        self.client.done(Command::Event {
            reservation: self.reservation,
            turn,
            event: event.clone(),
        })
    }
    fn publish(
        &self,
        turn: Turn,
        command: Uuid,
        body: String,
        stats: crate::messages::RunStats,
    ) -> Result<(), Error> {
        let request = crate::messages::Publish {
            command,
            turn,
            body,
            outputs: vec![],
            stats: Some(stats),
        };
        for _ in 0..3 {
            match self.client.call(Command::Publish {
                reservation: self.reservation,
                request: request.clone(),
            }) {
                Ok(Reply::Published(_)) => return Ok(()),
                Err(Error::EngineUnavailable) => continue,
                Err(error) => return Err(error),
                _ => return Err(Error::InvalidRequest),
            }
        }
        Err(Error::EngineUnavailable)
    }
    fn retired(&self, turn: Turn, final_stats: Option<RunStats>) -> Result<(), Error> {
        self.paths.remove(turn.session);
        // The worker manager releases the assignment only after Pool::finished
        // confirms this session thread itself has returned. It also handles
        // failed starts and lost Claim replies whose turn was never received.
        let mut state = self.state.lock().map_err(|_| Error::StorageUnavailable)?;
        state.turn = Some(turn);
        state.final_stats = final_stats;
        Ok(())
    }
}

struct ToolPort {
    limit: Option<String>,
    client: Client,
    reservation: Reservation,
    session: Uuid,
    workspace: koru_ipc::Endpoint,
    database: Arc<Mutex<BotDatabase>>,
}
impl door::Port for ToolPort {
    fn catalog(&self, secret: &Secret) -> Result<Vec<Value>, Error> {
        let Reply::CatalogGrant(_) = self.client.call(Command::Catalog {
            reservation: self.reservation,
            session: self.session,
            secret: secret.clone(),
        })?
        else {
            return Err(Error::InvalidRequest);
        };
        workspace::catalog(&self.workspace, secret.clone())
    }
    fn bind(&self, secret: &Secret, command: Uuid, call: &Call) -> Result<Binding, Error> {
        match self.client.call(Command::Bind {
            reservation: self.reservation,
            session: self.session,
            secret: secret.clone(),
            command,
            descriptor: call.descriptor().clone(),
        })? {
            Reply::Bound(binding) => Ok(binding),
            _ => Err(Error::InvalidRequest),
        }
    }
    fn journal(&self, binding: Binding, tool: &str) -> Result<(), Error> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(i64::MAX as u128) as i64;
        self.database
            .lock()
            .map_err(|_| Error::StorageUnavailable)?
            .journal(
                binding.turn.id,
                JournalEntry::ToolCall {
                    name: tool,
                    payload: b"{}",
                },
                now,
            )
    }
    fn execute(&self, secret: &Secret, binding: Binding, call: &Call) -> Result<Value, Error> {
        let outcome = (|| {
            if crate::own_tools::handles(call.tool()) {
                match self.client.call(Command::OwnTool {
                    reservation: self.reservation,
                    session: self.session,
                    secret: secret.clone(),
                    binding: binding.id,
                    door_call: call.door_call(),
                    tool: call.tool().into(),
                    arguments: serde_json::to_vec(call.arguments())
                        .map_err(|_| Error::InvalidRequest)?,
                })? {
                    Reply::Tool(value) => Ok(value),
                    _ => Err(Error::InvalidRequest),
                }
            } else {
                workspace::request(
                    &self.workspace,
                    &workspace::Request::new(secret.clone(), binding.id, call)?,
                )
            }
        })();
        limited_result(outcome, self.limit.as_deref())
    }
}

fn limited_result(outcome: Result<Value, Error>, limit: Option<&str>) -> Result<Value, Error> {
    match (outcome, limit) {
        (Err(Error::NotAllowed), Some(reason)) => Ok(
            serde_json::json!({"code":"not_allowed","status":"refused","workspace_limit":reason}),
        ),
        (outcome, _) => outcome,
    }
}
