// SPDX-License-Identifier: MPL-2.0
//! The person's engine carrier. Authentication stays at the gateway; current
//! Store owner/page checks happen off the HTTP reactor and engine actor.
use crate::{GatewayPrincipal, GatewayState, bots_workspace::Engine};
use axum::{
    Json,
    extract::{Extension, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use koru_ai_core::bots::{BotAuthority, BotError, BotPage};
use koru_bots_engine::{
    Error,
    person::{self, Change, Command, Query},
    worker,
};
use serde_json::Value;
use std::sync::Arc;

type Call = Arc<dyn Fn(person::Request) -> Result<person::Reply, Error> + Send + Sync>;
type CreationCall = Arc<
    dyn Fn(koru_bots_engine::creation::Request) -> Result<koru_bots_engine::creation::Reply, Error>
        + Send
        + Sync,
>;
pub(crate) mod attachments;
mod capacity;
mod creation;
pub(crate) mod mcp_creation;
pub(crate) mod mcp_service;
mod probe;
pub(super) use probe::status;
mod window;
struct EngineStatus {
    boot: String,
    assignment: u64,
    capabilities: Vec<String>,
    metrics: Option<(u64, u64)>,
}
pub(crate) struct Gateway {
    engine_status: Arc<dyn Fn() -> Result<EngineStatus, Error> + Send + Sync>,
    attachments: attachments::Call,
    files: Arc<dyn attachments::files::Files>,
    capacity: Arc<capacity::Refresh>,
    authority: Arc<dyn BotAuthority>,
    call: Call,
    creation: CreationCall,
    permits: Arc<tokio::sync::Semaphore>,
    metrics_permits: Arc<tokio::sync::Semaphore>,
    root: std::path::PathBuf,
    folders: Arc<dyn koru_bots_engine::folders::Folders + Send + Sync>,
}
impl Gateway {
    /// All Metrics reads (including the revision probe) share four of the
    /// engine's sixteen accept slots. Keep the eight control permits free.
    async fn acquire(&self, metrics: bool) -> Result<tokio::sync::OwnedSemaphorePermit, Error> {
        if !metrics {
            return self
                .permits
                .clone()
                .try_acquire_owned()
                .map_err(|_| Error::EngineUnavailable);
        }
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            self.metrics_permits.clone().acquire_owned(),
        )
        .await
        .map_err(|_| Error::EngineUnavailable)?
        .map_err(|_| Error::EngineUnavailable)
    }
}
impl GatewayState {
    /// Only the supervised host installs this capability. It is separate from
    /// a public bearer and never passed to a Bot worker or coding provider.
    pub fn set_bots_engine(&self, engine: Engine, device: &str, root: std::path::PathBuf) -> bool {
        let Some(authority) =
            koru_ai_server::BotAuthorityAdapter::from_device(self.store.client(), device)
        else {
            return false;
        };
        let creation_engine = engine.clone();
        let attachment_engine = engine.clone();
        let capacity_engine = engine.clone();
        let status_engine = engine.clone();
        let diagnostic = Arc::new(probe::Compatibility::default());
        let status_diagnostic = diagnostic.clone();
        let diagnostic_root = root.clone();
        let status_root = root.clone();
        self.bots_engine
            .set(Arc::new(Gateway {
                engine_status: Arc::new(move || {
                    let response = worker::request(
                        &status_engine.endpoint,
                        status_engine.authority.expose(),
                        worker::Command::AssignmentStatus,
                    );
                    match status_diagnostic
                        .check(response, || koru_bots_engine::inspect(&status_root))?
                    {
                        worker::Reply::AssignmentStatus {
                            engine_boot,
                            assign_summary_rev,
                            capabilities,
                            metrics_rev,
                            metrics_live_rev,
                        } => Ok(EngineStatus {
                            boot: engine_boot.to_string(),
                            assignment: assign_summary_rev,
                            capabilities,
                            metrics: metrics_rev.zip(metrics_live_rev),
                        }),
                        worker::Reply::Refused(error) => Err(error),
                        _ => Err(Error::EngineUnavailable),
                    }
                }),
                files: Arc::new(attachments::files::Native),
                attachments: Arc::new(move |request| {
                    match worker::request(
                        &attachment_engine.endpoint,
                        attachment_engine.authority.expose(),
                        worker::Command::Attachment(request),
                    )? {
                        worker::Reply::Attachment(reply) => Ok(reply),
                        worker::Reply::Refused(error) => Err(error),
                        _ => Err(Error::EngineUnavailable),
                    }
                }),
                capacity: capacity::Refresh::new(Arc::new(move || {
                    match worker::request(
                        &capacity_engine.endpoint,
                        capacity_engine.authority.expose(),
                        worker::Command::RefreshCapacity,
                    )? {
                        worker::Reply::Capacity { .. } => Ok(()),
                        worker::Reply::Refused(error) => Err(error),
                        _ => Err(Error::EngineUnavailable),
                    }
                })),
                root,
                folders: Arc::new(koru_bots_engine::folders::Native),
                authority: Arc::new(authority),
                creation: Arc::new(move |request| {
                    match worker::request(
                        &creation_engine.endpoint,
                        creation_engine.authority.expose(),
                        worker::Command::Creation(request),
                    )? {
                        worker::Reply::Creation(reply) => Ok(reply),
                        worker::Reply::Refused(error) => Err(error),
                        _ => Err(Error::EngineUnavailable),
                    }
                }),
                call: Arc::new(move |request| {
                    let read = matches!(request.command, Command::Read { .. });
                    let response = worker::request(
                        &engine.endpoint,
                        engine.authority.expose(),
                        worker::Command::Person(request),
                    );
                    let response = if read {
                        diagnostic.check(response, || koru_bots_engine::inspect(&diagnostic_root))
                    } else {
                        response
                    };
                    match response? {
                        worker::Reply::Person(reply) => Ok(reply),
                        worker::Reply::Refused(error) => Err(error),
                        _ => Err(Error::EngineUnavailable),
                    }
                }),
                permits: Arc::new(tokio::sync::Semaphore::new(8)),
                metrics_permits: Arc::new(tokio::sync::Semaphore::new(4)),
            }))
            .is_ok()
    }
}
fn name_of(read: Result<Value, Error>) -> Result<Option<String>, Error> {
    let bot: person::Bot = match read {
        Ok(value) => serde_json::from_value(value).map_err(|_| Error::StorageUnavailable)?,
        Err(Error::NotFound | Error::InTrash) => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok((bot.lifecycle != person::Lifecycle::Trashed).then_some(bot.definition.name))
}
fn authority_error(error: BotError) -> Error {
    match error {
        BotError::Forbidden | BotError::NotFound => Error::NotAllowed,
        BotError::Invalid => Error::InvalidRequest,
        _ => Error::StorageUnavailable,
    }
}
pub(super) fn permitted(principal: &GatewayPrincipal) -> bool {
    // Management is granted only to an Agent-vouched first-party session.
    // The narrow external task facade has separate read/run projections.
    principal
        .scopes
        .iter()
        .any(|scope| scope == koru_ai_api::AiScope::ManageBots.as_str())
}
impl Gateway {
    fn configuration(
        &self,
        configuration: &koru_bots_engine::configuration::Configuration,
        avatar: Option<u8>,
    ) -> Result<(), Error> {
        koru_ai_core::bots::validate_avatar(avatar).map_err(authority_error)?;
        if let Some(path) = &configuration.working_folder {
            let path = std::path::Path::new(path);
            let bound = koru_bots_engine::folders::selected(
                self.folders.as_ref(),
                path,
                std::slice::from_ref(&self.root),
            )
            .map_err(|error| match error {
                koru_bots_engine::folders::Failure::Unavailable => Error::StorageUnavailable,
                koru_bots_engine::folders::Failure::Reserved => Error::NotAllowed,
                _ => Error::InvalidRequest,
            })?;
            // Store a binding, not an alias whose target can change later.
            // The form's folder preparation supplies this canonical spelling.
            if bound != path {
                return Err(Error::InvalidRequest);
            }
        }
        Ok(())
    }
    fn execute(&self, principal: &GatewayPrincipal, command: Command) -> Result<Value, Error> {
        if !permitted(principal) {
            return Err(Error::NotAllowed);
        }
        let owner = self.authority.owner().map_err(authority_error)?;
        self.execute_owner(owner, command)
    }
    /// Only called after first-party authentication and current owner lookup.
    /// What this person's Bot is called, or `None` when it is in the Trash or
    /// no longer exists. An error says nothing about the Bot.
    pub(crate) fn bot_name(&self, bot: uuid::Uuid) -> Result<Option<String>, Error> {
        let owner = self.authority.owner().map_err(authority_error)?;
        let read = self.execute_owner(
            owner,
            Command::Read {
                query: Query::Bot { bot },
            },
        );
        name_of(read)
    }
    fn execute_owner(
        &self,
        owner: koru_ai_core::bots::BotOwner,
        command: Command,
    ) -> Result<Value, Error> {
        if let Command::Read { query } = &command
            && query.global_workspace().is_some()
        {
            return self.person_read(owner, query.clone());
        }
        let scope = owner.user_scope.to_storage();
        let scoped = |command, profile| {
            (self.call)(person::Request {
                profile,
                owner: scope.clone(),
                sender: format!("person:{scope}"),
                command,
            })
            .map(|reply| reply.0)
        };
        let send = |command| scoped(command, None);
        let membership = |workspace| {
            self.window_scope(owner, workspace, true)
                .map(|(_, proof)| proof)
        };
        let mut profile = None;
        // A Room receipt includes its members. Profile scope also requires
        // current placement and the original profile. Recheck even
        // on replay, before returning that snapshot to the caller.
        if let Command::Change {
            action: Change::CreateRoom { workspace, .. } | Change::SetScope { workspace, .. },
            ..
        }
        | Command::Read {
            query:
                Query::ChangeReceipt {
                    action:
                        Change::CreateRoom { workspace, .. } | Change::SetScope { workspace, .. },
                    ..
                },
        } = &command
        {
            let proof = membership(koru_ai_core::WorkspaceId::from_uuid(*workspace))?;
            return scoped(command, proof);
        }
        if let Command::Change { id, action } = &command {
            let receipt = send(Command::Read {
                query: Query::ChangeReceipt {
                    id: *id,
                    action: action.clone(),
                },
            })?;
            if !receipt.is_null() {
                return Ok(receipt);
            }
        }
        let read_bot = |bot| -> Result<person::Bot, Error> {
            serde_json::from_value(send(Command::Read {
                query: Query::Bot { bot },
            })?)
            .map_err(|_| Error::EngineUnavailable)
        };
        if let Command::Read {
            query: Query::RoutineReceipt { action, .. },
        } = &command
        {
            self.window_workspace(owner, read_bot(action.bot())?.definition.access.workspace)?;
            return send(command);
        }
        if let Command::Routine { id, action } = &command {
            let receipt = send(Command::Read {
                query: Query::RoutineReceipt {
                    id: *id,
                    action: action.clone(),
                },
            })?;
            if !receipt.is_null() {
                self.window_workspace(owner, read_bot(action.bot())?.definition.access.workspace)?;
                return Ok(receipt);
            }
        }
        let mut workspaces = vec![];
        let mut pages = vec![];
        let mut accepted_send = None;
        match &command {
            Command::CancelPreparedAssignment { thread } => {
                // The worker removes only the caller's empty reservation.
                // Discard exactly the files it retired, after commit.
                let files: Vec<uuid::Uuid> = serde_json::from_value(send(command.clone())?)
                    .map_err(|_| Error::EngineUnavailable)?;
                for id in files {
                    self.discard_attachment_files(*thread, id);
                }
                return Ok(Value::Null);
            }
            Command::PrepareAssignment {
                assignees, entity, ..
            }
            | Command::Assign {
                request:
                    koru_bots_engine::messages::assignment::Assignment {
                        assignees, entity, ..
                    },
            } => {
                if !(1..=8).contains(&assignees.len()) {
                    return Err(Error::InvalidRequest);
                }
                let home = koru_ai_core::WorkspaceId::from_uuid(entity.workspace_id);
                profile = membership(home)?;
                workspaces.push(home);
                pages.push(BotPage {
                    workspace: home,
                    document: koru_ai_core::DocumentId::from_uuid(entity.document_id),
                });
                if let Command::Assign { request } = &command {
                    // Check before file validation. A committed retry already
                    // owns its files and must not try to stage them again.
                    let receipt = scoped(
                        Command::Read {
                            query: Query::AssignmentReceipt {
                                request: request.clone(),
                            },
                        },
                        profile.clone(),
                    )?;
                    if !receipt.is_null() {
                        return Ok(receipt);
                    }
                    for page in &request.supplied_context {
                        if page.workspace_id != home.as_uuid() {
                            return Err(Error::NotAllowed);
                        }
                        pages.push(BotPage {
                            workspace: home,
                            document: koru_ai_core::DocumentId::from_uuid(page.document_id),
                        });
                    }
                    if !request.attachments.is_empty() {
                        self.validate_staged_files(
                            &scope,
                            request.thread.ok_or(Error::InvalidRequest)?,
                            &request.attachments,
                            home,
                            &mut pages,
                        )?;
                    }
                }
            }
            Command::Read {
                query: Query::AssignmentOrigins { workspace_id, .. },
            } => {
                workspaces.push(koru_ai_core::WorkspaceId::from_uuid(*workspace_id));
            }
            Command::Routine { action, .. } => {
                let home = read_bot(action.bot())?.definition.access.workspace;
                workspaces.push(home);
                match action {
                    koru_bots_engine::routines::Change::Create { documents, .. } => {
                        pages.extend(documents.iter().map(|id| BotPage {
                            workspace: home,
                            document: koru_ai_core::DocumentId::from_uuid(*id),
                        }));
                    }
                    koru_bots_engine::routines::Change::Access { access, .. } => {
                        if access.workspace != home || access.destination != home {
                            return Err(Error::NotAllowed);
                        }
                        pages.extend(access.selected_pages.iter().map(|document| BotPage {
                            workspace: home,
                            document: *document,
                        }));
                    }
                    _ => {}
                }
            }
            Command::ClearRoutineReviews { bot, .. }
            | Command::SkipRoutineReview { bot, .. }
            | Command::Read {
                query:
                    Query::Routines { bot, .. }
                    | Query::RoutineReview {
                        bot,
                        from_card: true,
                        ..
                    }
                    | Query::Routine { bot, .. }
                    | Query::RoutineCreation { bot, .. },
            } => {
                workspaces.push(read_bot(*bot)?.definition.access.workspace);
            }
            Command::Change {
                action: Change::ConversationSettings { bot, .. },
                ..
            }
            | Command::Read {
                query: Query::ConversationSettings { bot, .. },
            } => {
                workspaces.push(read_bot(*bot)?.definition.access.workspace);
            }
            Command::Change {
                action: Change::Create { definition, .. },
                ..
            } => {
                self.configuration(&definition.configuration, definition.avatar)?;
                workspaces.push(definition.access.workspace);
                pages.extend(
                    definition
                        .role
                        .iter()
                        .chain(&definition.knowledge)
                        .chain(definition.memory.iter())
                        .map(|id| BotPage {
                            workspace: definition.access.workspace,
                            document: koru_ai_core::DocumentId::from_uuid(*id),
                        }),
                );
                pages.extend(
                    definition
                        .access
                        .selected_pages
                        .iter()
                        .map(|document| BotPage {
                            workspace: definition.access.workspace,
                            document: *document,
                        }),
                );
            }
            Command::Change {
                action:
                    Change::Configure {
                        bot,
                        configuration,
                        avatar,
                        role,
                        ..
                    },
                ..
            } => {
                let current = read_bot(*bot)?;
                koru_ai_core::bots::validate_avatar(*avatar).map_err(authority_error)?;
                // A missing existing folder must not prevent fixing a name or
                // model. Launch revalidates the binding before native work.
                if current.definition.configuration.working_folder != configuration.working_folder {
                    self.configuration(configuration, *avatar)?;
                }
                let home = current.definition.access.workspace;
                workspaces.push(home);
                pages.extend(role.iter().map(|id| BotPage {
                    workspace: home,
                    document: koru_ai_core::DocumentId::from_uuid(*id),
                }));
            }
            Command::Change {
                action: Change::Knowledge { bot, knowledge, .. },
                ..
            } => {
                let home = read_bot(*bot)?.definition.access.workspace;
                workspaces.push(home);
                pages.extend(knowledge.iter().map(|id| BotPage {
                    workspace: home,
                    document: koru_ai_core::DocumentId::from_uuid(*id),
                }));
            }
            Command::Change {
                action: Change::Memory { bot, memory, .. },
                ..
            } => {
                let home = read_bot(*bot)?.definition.access.workspace;
                workspaces.push(home);
                pages.extend(memory.iter().map(|id| BotPage {
                    workspace: home,
                    document: koru_ai_core::DocumentId::from_uuid(*id),
                }));
            }
            Command::Change {
                action:
                    Change::Library {
                        bot,
                        role,
                        knowledge,
                        memory,
                        ..
                    },
                ..
            } => {
                let home = read_bot(*bot)?.definition.access.workspace;
                workspaces.push(home);
                pages.extend(
                    role.iter()
                        .chain(knowledge)
                        .chain(memory.iter())
                        .map(|id| BotPage {
                            workspace: home,
                            document: koru_ai_core::DocumentId::from_uuid(*id),
                        }),
                );
            }
            Command::Change {
                action: Change::Access { bot, access, .. },
                ..
            } => {
                if read_bot(*bot)?.definition.access.workspace != access.workspace {
                    return Err(Error::NotAllowed);
                }
                workspaces.push(access.workspace);
                pages.extend(access.selected_pages.iter().map(|document| BotPage {
                    workspace: access.workspace,
                    document: *document,
                }));
            }
            Command::Change {
                action:
                    Change::Permissions {
                        bot,
                        selected_pages,
                        ..
                    },
                ..
            } => {
                let home = read_bot(*bot)?.definition.access.workspace;
                workspaces.push(home);
                pages.extend(selected_pages.iter().map(|id| BotPage {
                    workspace: home,
                    document: koru_ai_core::DocumentId::from_uuid(*id),
                }));
            }
            Command::Read {
                query:
                    Query::Bots { workspace, .. }
                    | Query::WorkspaceRooms { workspace, .. }
                    | Query::Activity { workspace, .. }
                    | Query::TrashedConversations { workspace, .. },
            } => workspaces.push(koru_ai_core::WorkspaceId::from_uuid(*workspace)),
            Command::Read {
                query: Query::Conversations { bot, .. },
            } => {
                workspaces.push(read_bot(*bot)?.definition.access.workspace);
            }
            Command::Read {
                query: Query::WorkspaceThreads(r),
            } => workspaces.push(r.workspace),
            Command::Read {
                query: Query::ThreadSummaries { workspace, .. },
            } => workspaces.push(*workspace),
            Command::Read {
                query: Query::RankedConversations { view, .. },
            } => workspaces.push(view.workspace),
            Command::Read {
                query: Query::Waiting(r),
            } => workspaces.push(r.workspace),
            Command::Read {
                query: Query::WaitingCards(r),
            } => workspaces.push(r.workspace),
            Command::Read {
                query: Query::Marks(r),
            } => workspaces.push(r.workspace),
            Command::Read {
                query: Query::Handled(r),
            } => workspaces.push(r.workspace),
            Command::Read {
                query: Query::HistoryDays(r),
            } => workspaces.push(r.workspace),
            Command::Read { query } => self.check_metrics(owner, query)?,
            Command::Send {
                envelope,
                from_card,
                workspace,
            } => {
                let bot_home = read_bot(envelope.to)?.definition.access.workspace;
                let home = workspace
                    .map(koru_ai_core::WorkspaceId::from_uuid)
                    .or_else(|| from_card.map(|s| s.workspace))
                    .unwrap_or(bot_home);
                if workspace.is_some() || home != bot_home || !envelope.mentions.is_empty() {
                    profile = membership(home)?;
                    if !profile
                        .as_ref()
                        .is_some_and(|p| p.homes.contains(&bot_home.as_uuid()))
                    {
                        return Err(Error::NotAllowed);
                    }
                }
                if !envelope.attachments.is_empty() {
                    accepted_send = self.send_attachments(
                        &scope, envelope, *from_card, *workspace, home, &mut pages,
                    )?;
                }
                workspaces.push(home);
            }
            Command::AddParticipant { bot, .. }
            | Command::SetRoomLead { bot, .. }
            | Command::RemoveRoomMember { bot, .. } => {
                let home = read_bot(*bot)?.definition.access.workspace;
                profile = membership(home)?;
                workspaces.push(home);
            }
            Command::ContinueRoom { thread, .. } | Command::StopRoom { thread, .. } => {
                let view: person::ThreadView = serde_json::from_value(send(Command::Read {
                    query: Query::Thread { thread: *thread },
                })?)
                .map_err(|_| Error::EngineUnavailable)?;
                let room = view.thread.room.ok_or(Error::NotAllowed)?;
                workspaces.push(koru_ai_core::WorkspaceId::from_uuid(room.workspace_id));
            }
            _ => {}
        }
        if !workspaces.is_empty() {
            if pages.len() > 1042 {
                return Err(Error::InvalidRequest);
            }
            let snapshot = self
                .authority
                .inspect(&workspaces, &pages)
                .map_err(authority_error)?;
            if snapshot.owner != owner {
                return Err(Error::NotAllowed);
            }
            for workspace in workspaces {
                snapshot
                    .workspaces
                    .get(&workspace)
                    .ok_or(Error::NotAllowed)?
                    .as_ref()
                    .map_err(|error| authority_error(*error))?;
            }
            for page in pages {
                snapshot
                    .pages
                    .get(&page)
                    .ok_or(Error::NotAllowed)?
                    .as_ref()
                    .map_err(|error| authority_error(*error))?;
            }
        }
        if let Some(receipt) = accepted_send {
            return Ok(receipt);
        }
        // An IPC failure can lose a committed reply. Use the exact subject,
        // request and confirmation once, on a read-only route. A missing
        // receipt cannot initiate deletion or authorize external cleanup.
        let purge = command.purge();
        match (scoped(command, profile), purge) {
            (Err(Error::EngineUnavailable), Some(purge)) => {
                let receipt = send(Command::Read {
                    query: Query::PurgeReceipt { purge },
                })?;
                if receipt.is_null() {
                    Err(Error::EngineUnavailable)
                } else {
                    Ok(receipt)
                }
            }
            (result, _) => result,
        }
    }
}
pub(crate) async fn routine_command(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    payload: Result<Json<koru_ai_wire::bot_routines::Command>, JsonRejection>,
) -> Response {
    if !permitted(&principal) {
        return failed(Error::NotAllowed);
    }
    let Ok(Json(command)) = payload else {
        return failed(Error::InvalidRequest);
    };
    let Some(gateway) = state.bots_engine.get().cloned() else {
        return failed(Error::EngineUnavailable);
    };
    let Ok(permit) = gateway.permits.clone().try_acquire_owned() else {
        return failed(Error::EngineUnavailable);
    };
    match tokio::task::spawn_blocking(move || {
        let _permit = permit;
        gateway.routine_command(&principal, command)
    })
    .await
    {
        Ok(Ok(reply)) => Json(reply).into_response(),
        Ok(Err(error)) => failed(error),
        Err(_) => failed(Error::EngineUnavailable),
    }
}
pub(crate) async fn thread_command(
    State(state): State<Arc<GatewayState>>,
    Extension(principal): Extension<GatewayPrincipal>,
    payload: Result<Json<koru_ai_wire::bot_threads::Command>, JsonRejection>,
) -> Response {
    if !permitted(&principal) {
        return failed(Error::NotAllowed);
    }
    let Ok(Json(command)) = payload else {
        return failed(Error::InvalidRequest);
    };
    let Some(gateway) = state.bots_engine.get().cloned() else {
        return failed(Error::EngineUnavailable);
    };
    let Ok(permit) = gateway.permits.clone().try_acquire_owned() else {
        return failed(Error::EngineUnavailable);
    };
    let client = state.ai_client();
    match tokio::task::spawn_blocking(move || {
        let _permit = permit;
        gateway.thread_command(&principal, command, |configuration| {
            window::readiness::validate(client.as_ref(), configuration)
        })
    })
    .await
    {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.response(false),
        Err(_) => failed(Error::EngineUnavailable),
    }
}
/// Only these two services enter the Bot read and management routes. In
/// particular, neither endpoint needs to open or own a Store connection.
#[derive(Clone)]
pub(crate) struct BotInput {
    gateway: Option<Arc<Gateway>>,
    client: Option<koru_ai_client::Client>,
}
impl axum::extract::FromRef<Arc<GatewayState>> for BotInput {
    fn from_ref(state: &Arc<GatewayState>) -> Self {
        Self {
            gateway: state.bots_engine.get().cloned(),
            client: state.ai_client(),
        }
    }
}

pub(crate) async fn command(
    State(input): State<BotInput>,
    Extension(principal): Extension<GatewayPrincipal>,
    payload: Result<Json<Command>, JsonRejection>,
) -> Response {
    if !permitted(&principal) {
        return failed(Error::NotAllowed);
    }
    let Ok(Json(command)) = payload else {
        return failed(Error::InvalidRequest);
    };
    let Some(gateway) = input.gateway else {
        return failed(Error::EngineUnavailable);
    };
    let metrics =
        matches!(&command, Command::Read { query } if query.metrics_workspace().is_some());
    let Ok(permit) = gateway.acquire(metrics).await else {
        return failed(Error::EngineUnavailable);
    };
    let client = input.client;
    match tokio::task::spawn_blocking(move || {
        let _permit = permit;
        gateway.validated_execute(&principal, command, |configuration| {
            window::readiness::validate(client.as_ref(), configuration)
        })
    })
    .await
    {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => error.response(false),
        Err(_) => failed(Error::EngineUnavailable),
    }
}
pub(crate) async fn window_command(
    input: BotInput,
    principal: GatewayPrincipal,
    command: koru_ai_core::bots::BotCommand,
) -> Response {
    if !permitted(&principal) {
        return window_failed(Error::NotAllowed);
    }
    let Some(gateway) = input.gateway else {
        return window_failed(Error::EngineUnavailable);
    };
    let Ok(permit) = gateway.acquire(command.metrics_workspace().is_some()).await else {
        return window_failed(Error::EngineUnavailable);
    };
    let client = input.client;
    match tokio::task::spawn_blocking(move || {
        let _permit = permit;
        gateway.validated_window_command(command, |configuration| {
            window::readiness::validate(client.as_ref(), configuration)
        })
    })
    .await
    {
        Ok(Ok(reply)) => Json(reply).into_response(),
        Ok(Err(error)) => error.response(true),
        Err(_) => window_failed(Error::EngineUnavailable),
    }
}
fn window_failed(error: Error) -> Response {
    let (status, code) = match error {
        Error::NotAllowed | Error::Unauthenticated => {
            (StatusCode::FORBIDDEN, BotError::Forbidden.code())
        }
        Error::InvalidRequest | Error::InputTooSmall => {
            (StatusCode::BAD_REQUEST, BotError::Invalid.code())
        }
        Error::Conflict => (StatusCode::CONFLICT, BotError::Conflict.code()),
        Error::RevisionConflict => (StatusCode::CONFLICT, BotError::RevisionConflict.code()),
        Error::TeamRevisionConflict => {
            (StatusCode::CONFLICT, BotError::TeamRevisionConflict.code())
        }
        Error::FolderFrozen => (StatusCode::CONFLICT, BotError::FolderLocked.code()),
        Error::CloudThreadsUnavailable => (StatusCode::CONFLICT, "cloud_threads_unavailable"),
        Error::TurnRunning => (StatusCode::CONFLICT, BotError::Working.code()),
        Error::StorageUnavailable => (StatusCode::INTERNAL_SERVER_ERROR, BotError::Storage.code()),
        Error::SchemaTooNew => (StatusCode::CONFLICT, "schema_too_new"),
        _ => (StatusCode::SERVICE_UNAVAILABLE, "bot_unavailable"),
    };
    crate::failure(status, code, "The Bot request could not be completed.")
}
fn failed(error: Error) -> Response {
    let status = match error {
        Error::NotAllowed | Error::Unauthenticated => StatusCode::FORBIDDEN,
        Error::InvalidRequest | Error::InputTooSmall => StatusCode::BAD_REQUEST,
        Error::EngineUnavailable | Error::StorageUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::CONFLICT,
    };
    crate::failure(
        status,
        &error.to_string(),
        "The Bot request could not be completed.",
    )
}
#[cfg(test)]
mod tests;
