// SPDX-License-Identifier: MPL-2.0

//! The Bots engine's workspace boundary. Shared native semantics and the
//! existing Store adapter remain the only document readers and writers.
use crate::GatewayState;
use koru_bots_engine::{
    Error,
    authority::{Call, Resolution, Secret},
    person::ProfileWorkspaces,
    reach::{Launch, Task},
    worker, workspace,
};
use koru_delegate_core::CapturedBotPolicy;
use koru_store_core::{UserScopeId, WorkspaceId, model::Scope};
use koru_store_server::StoreWorkerClient;
use serde_json::Value;
use uuid::Uuid;
mod creation;
mod recovery;
mod upload;
mod writes;

#[derive(Clone)]
pub struct Engine {
    pub endpoint: koru_ipc::Endpoint,
    /// Private Agent bootstrap authority, never included in worker requests.
    pub authority: Secret,
}
struct MemoryBinding {
    resolution: Resolution,
    target_home: Option<Uuid>,
    page: Option<Uuid>,
    lists: Vec<koru_bots_engine::seen::List>,
}
trait Resolver {
    fn catalog(&self, secret: &Secret) -> Result<(Value, bool), Error>;
    fn resolve(&self, secret: &Secret, binding: Uuid, call: &Call) -> Result<Resolution, Error>;
    fn resolve_bot_memory(
        &self,
        secret: &Secret,
        binding: Uuid,
        call: &Call,
        profile: Option<&ProfileWorkspaces>,
    ) -> Result<MemoryBinding, Error>;
}
impl Resolver for Engine {
    fn catalog(&self, secret: &Secret) -> Result<(Value, bool), Error> {
        match worker::request(
            &self.endpoint,
            self.authority.expose(),
            worker::Command::SessionCatalog {
                secret: secret.clone(),
            },
        )? {
            worker::Reply::Catalog(grant) => Ok((grant.0, false)),
            worker::Reply::GlobalCatalog(grant) => Ok((grant.0, true)),
            worker::Reply::Refused(error) => Err(error),
            _ => Err(Error::EngineUnavailable),
        }
    }
    fn resolve(&self, secret: &Secret, binding: Uuid, call: &Call) -> Result<Resolution, Error> {
        match worker::request(
            &self.endpoint,
            self.authority.expose(),
            worker::Command::ResolveCall {
                secret: secret.clone(),
                binding,
                descriptor: call.descriptor().clone(),
            },
        )? {
            worker::Reply::Resolved(resolution) => Ok(resolution),
            worker::Reply::Refused(error) => Err(error),
            _ => Err(Error::EngineUnavailable),
        }
    }
    fn resolve_bot_memory(
        &self,
        secret: &Secret,
        binding: Uuid,
        call: &Call,
        profile: Option<&ProfileWorkspaces>,
    ) -> Result<MemoryBinding, Error> {
        match worker::request(
            &self.endpoint,
            self.authority.expose(),
            worker::Command::ResolveBotMemory {
                selection: Some(worker::MemoryRead {
                    arguments: call.arguments().clone(),
                    profile: profile.cloned(),
                }),
                secret: secret.clone(),
                binding,
                descriptor: call.descriptor().clone(),
            },
        )? {
            worker::Reply::BotMemory {
                resolution,
                target_home,
                memory_page,
                seen_lists,
            } => Ok(MemoryBinding {
                resolution,
                target_home,
                page: memory_page,
                lists: seen_lists,
            }),
            worker::Reply::Refused(error) => Err(error),
            _ => Err(Error::EngineUnavailable),
        }
    }
}
trait ChatReader: Send + Sync {
    fn invoke_for_profile(
        &self,
        profile: koru_store_core::ProfileId,
        removed_profiles: &[koru_store_core::ProfileId],
        tool: &str,
        arguments: Value,
    ) -> Result<Value, koru_ai_core::AiError>;
}

impl ChatReader for koru_ai_server::ChatToolAdapter {
    fn invoke_for_profile(
        &self,
        profile: koru_store_core::ProfileId,
        removed_profiles: &[koru_store_core::ProfileId],
        tool: &str,
        arguments: Value,
    ) -> Result<Value, koru_ai_core::AiError> {
        koru_ai_server::ChatToolAdapter::invoke_for_profile(
            self,
            profile,
            removed_profiles,
            tool,
            arguments,
        )
    }
}

pub struct Boundary {
    uploads: koru_mcp_server::ImageUploads,
    upload_server: std::sync::Mutex<Option<upload::Listener>>,
    // Startup can precede AI readiness. Resolve settings and the live
    // client at use without extending the lifetime of the gateway.
    state: std::sync::Weak<GatewayState>,
    attachments: Option<std::sync::Arc<crate::bots_engine::Gateway>>,
    engine: Engine,
    store: StoreWorkerClient,
    chats: Option<std::sync::Arc<dyn ChatReader>>,
    /// The folders on disk this gateway holds, for the folder tools. `None`
    /// on a host with no disk, where those tools answer that plainly.
    folders: Option<std::sync::Arc<dyn koru_mcp_server::ExternalFolders>>,
    incarnation: Uuid,
}
impl GatewayState {
    pub fn bots_workspace(self: &std::sync::Arc<Self>, engine: Engine) -> Boundary {
        let chats = self.ai.as_ref().and_then(|ai| {
            ai.worker.lock().ok().and_then(|guard| {
                guard.as_ref().map(|handle| {
                    std::sync::Arc::new(koru_ai_server::ChatToolAdapter::new(
                        handle.root().to_path_buf(),
                    )) as std::sync::Arc<dyn ChatReader>
                })
            })
        });
        Boundary {
            uploads: koru_mcp_server::ImageUploads::new(),
            upload_server: Default::default(),
            state: std::sync::Arc::downgrade(self),
            attachments: self.bots_engine.get().cloned(),
            engine,
            store: self.store.client(),
            chats,
            folders: Some(std::sync::Arc::new(
                crate::directory_roots::InProcessFolders::bound(self),
            )),
            incarnation: Uuid::new_v4(),
        }
    }
}
impl Boundary {
    pub fn handle(&self, command: workspace::Command) -> workspace::Reply {
        match command {
            workspace::Command::Placement {
                authority,
                owner,
                home,
            } => {
                if !same_authority(&authority, &self.engine.authority) {
                    return workspace::Reply::Refused(Error::Unauthenticated);
                }
                match koru_ai_server::BotAuthorityAdapter::profile_snapshot(
                    &self.store,
                    UserScopeId::from_uuid(owner),
                    WorkspaceId::from_uuid(home),
                ) {
                    Ok((profile, mut homes)) => {
                        // A profile cursor tracks membership, never catalog display order.
                        homes.sort_unstable_by_key(|w| w.as_uuid());
                        workspace::Reply::Result(
                            serde_json::json!({"workspace":home,"profile":profile,"homes":homes}),
                        )
                    }
                    Err(koru_ai_core::bots::BotError::Forbidden) => {
                        workspace::Reply::Refused(Error::NotAllowed)
                    }
                    Err(_) => workspace::Reply::Refused(Error::StorageUnavailable),
                }
            }
            workspace::Command::Input {
                secret,
                turn,
                delivery,
            } => self
                .input(secret, turn, delivery)
                .map(workspace::Reply::Input)
                .unwrap_or_else(workspace::Reply::Refused),
            workspace::Command::Recover { authority, request } => {
                if !same_authority(&authority, &self.engine.authority) {
                    return workspace::Reply::Refused(Error::Unauthenticated);
                }
                self.recover(request)
                    .map(workspace::Reply::Recovery)
                    .unwrap_or_else(workspace::Reply::Refused)
            }
            workspace::Command::Call(request) => self.execute(request),
            workspace::Command::Catalog { secret } => catalog(&self.engine, &secret)
                .map(workspace::Reply::Result)
                .unwrap_or_else(workspace::Reply::Refused),
            workspace::Command::Context { authority, sources } => {
                if !same_authority(&authority, &self.engine.authority) {
                    return workspace::Reply::Refused(Error::Unauthenticated);
                }
                let limit = self.limit_reason(&sources);
                load_context(sources, |identity, page| {
                    let arguments = serde_json::json!({"workspace_id":identity.workspace.to_storage(),"document_id":page});
                    let call = Call::parse(Uuid::new_v4(), "read_document".into(), &serde_json::to_vec(&arguments).map_err(|_| Error::InvalidRequest)?)?;
                    self.read(identity, &call)
                }).and_then(|mut context|{context.limit=limit?; Ok(context)}).map(workspace::Reply::Context).unwrap_or_else(workspace::Reply::Refused)
            }
        }
    }
    fn limit_reason(&self, sources: &workspace::Sources) -> Result<Option<String>, Error> {
        let Some(Launch::Start {
            task: Some(task), ..
        }) = sources.launch
        else {
            return Ok(None);
        };
        if task.wide() {
            return Ok(None);
        }
        let home = serde_json::from_value::<CapturedBotPolicy>(sources.grant.clone())
            .map_err(|_| Error::NotAllowed)?
            .workspace;
        let workspace = WorkspaceId::from_uuid(task.workspace);
        let owner =
            UserScopeId::from_uuid(Uuid::parse_str(&sources.scope).map_err(|_| Error::NotAllowed)?);
        let name = self
            .store
            .with_store(move |store| {
                if store
                    .local_user_scope()
                    .map_err(|_| Error::StorageUnavailable)?
                    != owner
                {
                    return Err(Error::NotAllowed);
                }
                let profile = store
                    .current_placement_profile(home)
                    .map_err(|_| Error::StorageUnavailable)?
                    .ok_or(Error::NotAllowed)?;
                if store
                    .current_placement_profile(workspace)
                    .map_err(|_| Error::StorageUnavailable)?
                    != Some(profile)
                {
                    return Err(Error::NotAllowed);
                }
                Ok(store
                    .workspace(workspace)
                    .map_err(|_| Error::NotAllowed)?
                    .name)
            })
            .map_err(|_| Error::StorageUnavailable)??;
        Ok(Some(match &sources.limit {
            Some(sender) => format!("This came from {sender} and stays in {name}."),
            None => format!("This request stays in {name}."),
        }))
    }
    fn input(
        &self,
        secret: Secret,
        turn: koru_bots_engine::messages::Turn,
        delivery: Uuid,
    ) -> Result<workspace::input::Prepared, Error> {
        let grant = match worker::request(
            &self.engine.endpoint,
            self.engine.authority.expose(),
            worker::Command::ResolveInput {
                secret,
                turn,
                delivery,
            },
        )? {
            worker::Reply::Input(grant) => grant,
            worker::Reply::Refused(error) => return Err(error),
            _ => return Err(Error::EngineUnavailable),
        };
        let identity = read_authority(grant.resolution.clone())?;
        self.store_authority(identity)?;
        self.attachments
            .as_ref()
            .ok_or(Error::EngineUnavailable)?
            .input_files(&grant)
    }
    pub fn execute(&self, request: workspace::Request) -> workspace::Reply {
        self.execute_with(request, &self.engine, |request| {
            match request.tool.as_str() {
                "create_image_upload" => self.create_upload(request),
                "create_bot" => self.create_bot(request),
                _ => self.write(request),
            }
        })
    }

    /// Engine resolution and the private page-control channel have a
    /// transport boundary. Keep routing the same for embedded hosts.
    fn execute_with(
        &self,
        request: workspace::Request,
        resolver: &dyn Resolver,
        recorded: impl FnOnce(workspace::Request) -> Result<Value, Error>,
    ) -> workspace::Reply {
        if matches!(request.tool.as_str(), "create_image_upload" | "create_bot")
            || koru_mcp_server::native::requires_operation_id(&request.tool)
        {
            return recorded(request)
                .map(workspace::Reply::Result)
                .unwrap_or_else(workspace::Reply::Refused);
        }
        if request.tool == "publish_artifact" {
            return self
                .publish_artifact(request, resolver)
                .map(workspace::Reply::Result)
                .unwrap_or_else(workspace::Reply::Refused);
        }
        if koru_mcp_server::native::NATIVE_TASK_WRITE_TOOLS.contains(&request.tool.as_str()) {
            return self
                .task_write(request, resolver)
                .map(workspace::Reply::Result)
                .unwrap_or_else(workspace::Reply::Refused);
        }
        if koru_mcp_server::native::NATIVE_FOLDER_WRITE_TOOLS.contains(&request.tool.as_str()) {
            return self
                .folder_write(request, resolver)
                .map(workspace::Reply::Result)
                .unwrap_or_else(workspace::Reply::Refused);
        }
        if request.tool == "read_bot_memory" {
            let checked = request
                .call()
                .and_then(|call| resolver.resolve(&request.secret, request.binding, &call))
                .and_then(read_authority)
                .and_then(ReadAuthority::memory)
                .and_then(|id| {
                    self.store_authority(id)?;
                    if id.directed.is_none() {
                        return Ok(None);
                    }
                    let (profile, homes) = koru_ai_server::BotAuthorityAdapter::profile_snapshot(
                        &self.store,
                        id.owner,
                        id.workspace,
                    )
                    .map_err(|e| match e {
                        koru_ai_core::bots::BotError::Forbidden => Error::NotAllowed,
                        _ => Error::StorageUnavailable,
                    })?;
                    Ok(Some(ProfileWorkspaces {
                        workspace: id.workspace.as_uuid(),
                        profile: profile.as_uuid(),
                        homes: homes.into_iter().map(|id| id.as_uuid()).collect(),
                    }))
                });
            let profile = match checked {
                Ok(p) => p,
                Err(e) => return workspace::Reply::Refused(e),
            };
            return execute_read_bot_memory(
                resolver,
                request,
                profile.as_ref(),
                |identity, page| {
                    if let Some(profile) = &profile
                        && self.store_authority(identity)?.expected_profile.as_uuid()
                            != profile.profile
                    {
                        return Err(Error::NotAllowed);
                    }
                    let Some(page) = page else {
                        return Ok(Value::Null);
                    };
                    let arguments = serde_json::json!({
                        "workspace_id": identity.workspace.to_storage(),
                        "document_id": page.to_string(),
                    });
                    let read_call = Call::parse(
                        Uuid::new_v4(),
                        "read_document".into(),
                        &serde_json::to_vec(&arguments).map_err(|_| Error::InvalidRequest)?,
                    )?;
                    self.read(identity, &read_call)
                },
            )
            .map(workspace::Reply::Result)
            .unwrap_or_else(workspace::Reply::Refused);
        }
        execute(resolver, request, |identity, call| {
            self.read(identity, call)
        })
        .map(workspace::Reply::Result)
        .unwrap_or_else(workspace::Reply::Refused)
    }
    fn publish_artifact(
        &self,
        request: workspace::Request,
        resolver: &dyn Resolver,
    ) -> Result<Value, Error> {
        let call = request.call()?;
        let resolved = resolver.resolve(&request.secret, request.binding, &call)?;
        self.store_authority(read_authority(resolved.clone())?)?;
        self.attachments
            .as_ref()
            .ok_or(Error::EngineUnavailable)?
            .publish_artifact(request.secret, resolved, &call)
    }

    fn task_write(
        &self,
        request: workspace::Request,
        resolver: &dyn Resolver,
    ) -> Result<Value, Error> {
        let call = request.call()?;
        if !koru_mcp_server::native::NATIVE_TASK_WRITE_TOOLS.contains(&call.tool()) {
            return Err(Error::NotAllowed);
        }
        let resolved = resolver.resolve(&request.secret, request.binding, &call)?;
        let (identity, mut page_edits) = task_write_authority(resolved)?;
        let identity = identity.target(&call)?;
        let workspace = identity.workspace;
        if identity.directed.is_some_and(|(home, _)| workspace != home)
            && let koru_ai_server::NativePageEditScope::Selected(pages) = &mut page_edits
        {
            // Existing selected IDs are local to the home grant.
            pages.clear();
        }
        let backend = koru_ai_server::native_task_store_backend(
            self.store.clone(),
            self.store_authority(identity)?,
            page_edits,
        );
        let context = koru_mcp_server::RequestContext::selected(
            "local",
            "koru-bots-engine",
            [Scope::ReadDocuments, Scope::EditDocuments],
            [workspace],
        );
        koru_mcp_server::WorkspaceToolExecutor::new(backend)
            .invoke(&context, call.tool(), call.arguments().clone())
            .map_err(native_error)
    }
    /// **A change to a folder on disk, in the workspace a Bot works in.** The
    /// same resolution and workspace check a read takes, so a Bot names no
    /// workspace it could not read. What the folder takes is not decided
    /// here: its owner set it to read, or to read and write, and the gateway
    /// refuses a change to a folder that is read only (the user's decision
    /// of 2026-12-22: one setting, the same for a Bot as for an agent
    /// connected through MCP). A Bot's page access narrows pages, not this.
    fn folder_write(
        &self,
        request: workspace::Request,
        resolver: &dyn Resolver,
    ) -> Result<Value, Error> {
        let call = request.call()?;
        if !koru_mcp_server::native::NATIVE_FOLDER_WRITE_TOOLS.contains(&call.tool()) {
            return Err(Error::NotAllowed);
        }
        let resolved = resolver.resolve(&request.secret, request.binding, &call)?;
        let identity = read_authority(resolved)?.target(&call)?;
        let workspace = identity.workspace;
        let backend = self.backend(identity)?;
        let context = koru_mcp_server::RequestContext::selected(
            "local",
            "koru-bots-engine",
            [Scope::ReadDocuments, Scope::EditDocuments],
            [workspace],
        );
        match koru_mcp_server::WorkspaceToolExecutor::new(backend).invoke(
            &context,
            call.tool(),
            call.arguments().clone(),
        ) {
            // **A folder's "no" reaches the Bot with its reason.** The
            // engine's refusals are a closed list of codes with no words, and
            // "this folder is read only; its owner can set MCP access to Read
            // and write" is what a Bot needs to tell the person. Only a
            // definite refusal is answered this way: nothing changed on disk.
            Err(error) if folder_refusal(&error.code) => Ok(serde_json::json!({
                "status": "refused",
                "code": error.code,
                "message": error.message,
            })),
            other => other.map_err(native_error),
        }
    }
    fn read(&self, identity: ReadAuthority, call: &Call) -> Result<Value, Error> {
        if koru_mcp_server::native::NATIVE_CHAT_READ_TOOLS.contains(&call.tool()) {
            return self.read_chat(identity, call);
        }
        let workspace = identity.workspace;
        let backend = self.backend(identity)?;
        let context = koru_mcp_server::RequestContext::selected(
            "local",
            "koru-bots-engine",
            [Scope::ReadDocuments],
            [workspace],
        );
        koru_mcp_server::WorkspaceToolExecutor::new(backend)
            .invoke(&context, call.tool(), call.arguments().clone())
            .map_err(native_error)
    }
    fn read_chat(&self, identity: ReadAuthority, call: &Call) -> Result<Value, Error> {
        // A profile-wide chat index cannot safely answer a one-workspace query.
        if identity.directed.is_some_and(|(_, task)| !task.wide()) {
            return Err(Error::NotAllowed);
        }
        let pre = self.store_authority(identity)?;
        let chats = self.chats.as_ref().ok_or(Error::StorageUnavailable)?;
        let result = chats
            .invoke_for_profile(
                pre.expected_profile,
                &[],
                call.tool(),
                call.arguments().clone(),
            )
            .map_err(chat_error)?;
        // Recheck live owner, workspace placement and live Profile after the
        // read: if placement changed or the Profile was removed mid-call,
        // discard the result and refuse.
        let post = self.store_authority(identity)?;
        if post.expected_profile != pre.expected_profile {
            return Err(Error::NotAllowed);
        }
        Ok(result)
    }
    fn store_authority(
        &self,
        identity: ReadAuthority,
    ) -> Result<koru_ai_server::NativeStoreAuthority, Error> {
        let owner = identity.owner;
        let workspace = identity.workspace;
        let directed = identity
            .directed
            .map(|(home, t)| (home, WorkspaceId::from_uuid(t.workspace)));
        // Pin the current placement, then the native adapter checks it again
        // inside the Store operation. Neither a stale profile nor another local
        // user's scope is inferred from arguments.
        let profile = self
            .store
            .with_store(move |store| {
                if store
                    .local_user_scope()
                    .map_err(|_| Error::StorageUnavailable)?
                    != owner
                {
                    return Err(Error::NotAllowed);
                }
                let profile = store
                    .current_placement_profile(workspace)
                    .map_err(|_| Error::StorageUnavailable)?
                    .ok_or(Error::NotAllowed)?;
                if let Some((home, request)) = directed {
                    for source in [home, request] {
                        if store
                            .current_placement_profile(source)
                            .map_err(|_| Error::StorageUnavailable)?
                            != Some(profile)
                        {
                            return Err(Error::NotAllowed);
                        }
                        store.workspace(source).map_err(|_| Error::NotAllowed)?;
                    }
                }
                store.workspace(workspace).map_err(|_| Error::NotAllowed)?;
                store.profile(profile).map_err(|_| Error::NotAllowed)?;
                Ok(profile)
            })
            .map_err(|_| Error::StorageUnavailable)??;
        Ok(koru_ai_server::NativeStoreAuthority {
            owner_scope: owner,
            expected_profile: profile,
            workspace,
            directed,
        })
    }
    fn backend(
        &self,
        identity: ReadAuthority,
    ) -> Result<std::sync::Arc<koru_mcp_server::LocalBackend>, Error> {
        let authority = self.store_authority(identity)?;
        Ok(match &self.folders {
            Some(folders) => koru_ai_server::native_folder_store_backend(
                self.store.clone(),
                authority,
                folders.clone(),
            ),
            None => koru_ai_server::native_store_backend(self.store.clone(), authority),
        })
    }
}
/// The folder tools' definite refusals: the folder or the file said no and
/// nothing changed. An outcome that is not known — a create or a rename the
/// disk did not confirm — is not one of them and stays a failure.
fn folder_refusal(code: &str) -> bool {
    matches!(
        code,
        "folder_read_only"
            | "read_only"
            | "changed_on_disk"
            | "already_exists"
            | "not_found"
            | "unsupported_file"
            | "recycle_unavailable"
            | "directory_root_unavailable"
            | "capability_unavailable"
            | "external_folders_unavailable"
    )
}
fn native_error(error: koru_mcp_server::ToolError) -> Error {
    match error.code.as_str() {
        "permission_denied"
        | "forbidden"
        | "not_allowed"
        | "tool_not_available"
        | "native_operation_unsupported"
        // A folder its owner left read only, and a file read only on disk.
        | "folder_read_only"
        | "read_only" => Error::NotAllowed,
        "unauthorized" => Error::Unauthenticated,
        "not_found"
        | "document_not_found"
        | "workspace_not_found"
        | "blob_not_found"
        | "chat_not_found"
        | "node_not_found" => Error::NotFound,
        "in_trash" => Error::InTrash,
        "invalid_request" | "invalid_id" | "invalid_params" | "invalid_cursor"
        | "invalid_query" | "unknown_tool" | "unknown_section" => Error::InvalidRequest,
        "revision_conflict" => Error::RevisionConflict,
        "conflict" | "precondition_failed" | "stale_node" => Error::Conflict,
        // A folder on disk: the file changed since it was read, the name is
        // taken, or the folder left the workspace meanwhile.
        "changed_on_disk" | "already_exists" | "directory_root_unavailable" => Error::Conflict,
        "unsupported_file" | "recycle_unavailable" => Error::InvalidRequest,
        _ => Error::StorageUnavailable,
    }
}
fn chat_error(error: koru_ai_core::AiError) -> Error {
    if error.public_message == "Chat not found." {
        return Error::NotFound;
    }
    match error.class {
        koru_ai_core::AiErrorClass::Authentication => Error::NotAllowed,
        koru_ai_core::AiErrorClass::Configuration | koru_ai_core::AiErrorClass::Provider => {
            Error::InvalidRequest
        }
        _ => Error::StorageUnavailable,
    }
}
#[derive(Clone, Copy)]
struct ReadAuthority {
    owner: UserScopeId,
    workspace: WorkspaceId,
    directed: Option<(WorkspaceId, Task)>,
}
impl ReadAuthority {
    fn target(mut self, call: &Call) -> Result<Self, Error> {
        let target = call
            .arguments()
            .get("workspace_id")
            .map(|value| {
                serde_json::from_value::<WorkspaceId>(value.clone())
                    .map_err(|_| Error::InvalidRequest)
            })
            .transpose()?
            .unwrap_or(self.workspace);
        let home = self.directed.map_or(self.workspace, |(home, _)| home);
        Task::authorize(
            self.directed.map(|(_, t)| t),
            home.as_uuid(),
            target.as_uuid(),
        )?;
        self.workspace = target;
        Ok(self)
    }
    fn memory(mut self) -> Result<Self, Error> {
        if let Some((home, t)) = self.directed {
            Task::authorize(Some(t), home.as_uuid(), home.as_uuid())?;
            self.workspace = home;
        }
        Ok(self)
    }
}

fn same_authority(supplied: &Secret, expected: &Secret) -> bool {
    supplied.expose().len() == expected.expose().len()
        && supplied
            .expose()
            .bytes()
            .zip(expected.expose().bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}

fn load_context(
    sources: workspace::Sources,
    mut read: impl FnMut(ReadAuthority, Uuid) -> Result<Value, Error>,
) -> Result<workspace::Context, Error> {
    sources.validate()?;
    let grant: CapturedBotPolicy =
        serde_json::from_value(sources.grant).map_err(|_| Error::NotAllowed)?;
    if !grant.valid() {
        return Err(Error::NotAllowed);
    }
    let owner = Uuid::parse_str(&sources.scope)
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or(Error::NotAllowed)?;
    let identity = ReadAuthority {
        owner: UserScopeId::from_uuid(owner),
        workspace: grant.workspace,
        directed: match sources.launch {
            Some(Launch::Start { task: Some(t), .. }) => Some((grant.workspace, t)),
            _ => None,
        },
    };
    if sources.memory.is_some() {
        identity.memory()?;
    }
    let mut bytes = 0usize;
    let mut page = |id| {
        let text = read(identity, id)?.to_string();
        bytes = bytes.saturating_add(text.len());
        if bytes > 1024 * 1024 {
            return Err(Error::InputTooSmall);
        }
        Ok(workspace::Page { id, text })
    };
    let context = workspace::Context {
        launch: sources.launch,
        limit: None,
        role: sources.role.map(&mut page).transpose()?,
        knowledge: sources
            .knowledge
            .into_iter()
            .map(&mut page)
            .collect::<Result<_, _>>()?,
        memory: sources
            .memory
            .map(|id| {
                page(id).map_err(|error| match error {
                    Error::InTrash => Error::MemoryInTrash,
                    other => other,
                })
            })
            .transpose()?,
    };
    if serde_json::to_vec(&context)
        .map_err(|_| Error::InvalidRequest)?
        .len()
        > 1024 * 1024
    {
        return Err(Error::InputTooSmall);
    }
    Ok(context)
}
fn execute(
    resolver: &dyn Resolver,
    request: workspace::Request,
    read: impl FnOnce(ReadAuthority, &Call) -> Result<Value, Error>,
) -> Result<Value, Error> {
    let call = request.call()?;
    let resolved = resolver.resolve(&request.secret, request.binding, &call)?;
    let version = matches!(
        call.tool(),
        "list_document_versions" | "compare_document_versions"
    );
    if !(koru_mcp_server::native::NATIVE_READ_TOOLS.contains(&call.tool())
        || (version && resolved.task.is_some_and(Task::wide)))
    {
        return Err(Error::NotAllowed);
    }
    let identity = read_authority(resolved)?;
    read(identity.target(&call)?, &call)
}

/// Combine engine Memory binding and seen-list summaries
/// with the live Store `read_document` check, without giving the engine a Store
/// dependency.
fn execute_read_bot_memory(
    resolver: &dyn Resolver,
    request: workspace::Request,
    profile: Option<&ProfileWorkspaces>,
    read_page: impl FnOnce(ReadAuthority, Option<Uuid>) -> Result<Value, Error>,
) -> Result<Value, Error> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Arguments {
        #[serde(default)]
        bot_id: Option<Uuid>,
    }
    let call = request.call()?;
    if call.tool() != "read_bot_memory" {
        return Err(Error::NotAllowed);
    }
    let args: Arguments =
        serde_json::from_value(call.arguments().clone()).map_err(|_| Error::InvalidRequest)?;
    let MemoryBinding {
        resolution,
        target_home,
        page,
        lists,
    } = resolver.resolve_bot_memory(&request.secret, request.binding, &call, profile)?;
    let bot_id = args.bot_id.unwrap_or(resolution.bot);
    let named = bot_id != resolution.bot;
    let mut identity = read_authority(resolution)?.memory()?;
    if named {
        let home = target_home.ok_or(Error::NotAllowed)?;
        let (caller, task) = identity.directed.ok_or(Error::NotAllowed)?;
        let proof = profile.ok_or(Error::NotAllowed)?;
        if !task.wide()
            || caller.as_uuid() != proof.workspace
            || ![home, task.workspace, proof.workspace]
                .iter()
                .all(|id| proof.homes.contains(id))
        {
            return Err(Error::NotAllowed);
        }
        identity.workspace = WorkspaceId::from_uuid(home);
    }
    let page = if page.is_some() || identity.directed.is_some() {
        read_page(identity, page)?
    } else {
        Value::Null
    };
    let summaries: Vec<Value> = lists
        .into_iter()
        .map(|entry| {
            serde_json::json!({
                "list": entry.name,
                "count": entry.count,
                "updated_at_ms": entry.updated_at_ms,
            })
        })
        .collect();
    Ok(serde_json::json!({
        "bot_id": bot_id,
        "memory_page": page,
        "seen_lists": summaries,
    }))
}
fn task_write_authority(
    resolved: Resolution,
) -> Result<(ReadAuthority, koru_ai_server::NativePageEditScope), Error> {
    let captured: CapturedBotPolicy =
        serde_json::from_value(resolved.captured_grant).map_err(|_| Error::NotAllowed)?;
    let current: CapturedBotPolicy =
        serde_json::from_value(resolved.current_grant).map_err(|_| Error::NotAllowed)?;
    if !captured.valid() || !current.valid() || captured.workspace != current.workspace {
        return Err(Error::NotAllowed);
    }
    let owner = Uuid::parse_str(&resolved.scope)
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or(Error::NotAllowed)?;
    let page_edits = match (captured.access, current.access) {
        (koru_delegate_core::BotAccess::Workspace, koru_delegate_core::BotAccess::Workspace) => {
            koru_ai_server::NativePageEditScope::Workspace
        }
        (koru_delegate_core::BotAccess::Workspace, koru_delegate_core::BotAccess::Default) => {
            koru_ai_server::NativePageEditScope::Selected(
                current.selected_pages.into_iter().collect(),
            )
        }
        (koru_delegate_core::BotAccess::Default, koru_delegate_core::BotAccess::Workspace) => {
            koru_ai_server::NativePageEditScope::Selected(
                captured.selected_pages.into_iter().collect(),
            )
        }
        (koru_delegate_core::BotAccess::Default, koru_delegate_core::BotAccess::Default) => {
            let pages = captured
                .selected_pages
                .into_iter()
                .filter(|id| current.selected_pages.contains(id))
                .collect();
            koru_ai_server::NativePageEditScope::Selected(pages)
        }
    };
    Ok((
        ReadAuthority {
            owner: UserScopeId::from_uuid(owner),
            workspace: resolved
                .task
                .map_or(current.workspace, |t| WorkspaceId::from_uuid(t.workspace)),
            directed: resolved.task.map(|t| (current.workspace, t)),
        },
        page_edits,
    ))
}

fn read_authority(resolved: Resolution) -> Result<ReadAuthority, Error> {
    let captured: CapturedBotPolicy =
        serde_json::from_value(resolved.captured_grant).map_err(|_| Error::NotAllowed)?;
    let current: CapturedBotPolicy =
        serde_json::from_value(resolved.current_grant).map_err(|_| Error::NotAllowed)?;
    if !captured.valid() || !current.valid() || captured.workspace != current.workspace {
        return Err(Error::NotAllowed);
    }
    let owner = Uuid::parse_str(&resolved.scope)
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or(Error::NotAllowed)?;
    // Default access limits edits. A directed request starts in its own
    // workspace. The shared executor intersects any target with checked scope.
    Ok(ReadAuthority {
        owner: UserScopeId::from_uuid(owner),
        workspace: resolved
            .task
            .map_or(current.workspace, |t| WorkspaceId::from_uuid(t.workspace)),
        directed: resolved.task.map(|t| (current.workspace, t)),
    })
}

/// Discovery has no resource content. The worker filters this static catalog
/// with its captured grant, and every execution is freshly resolved above.
fn read_catalog(global: bool) -> Vec<Value> {
    let tools = if global {
        koru_mcp_server::native::global_bot_tool_catalog()
    } else {
        koru_mcp_server::native::native_tool_catalog()
    };
    tools.into_iter()
        .map(|mut tool| {
            if koru_mcp_server::native::requires_operation_id(&tool.name) {
                tool.input_schema["properties"]["operation_id"]=serde_json::json!({"type":"string","format":"uuid","description":"New UUID v4 for a new logical write. Reuse this exact ID only to query or retry the same intent; never change its arguments."});
                tool.input_schema["required"].as_array_mut().expect("native tool required fields").push(Value::String("operation_id".into()));
            }
            serde_json::json!({"name":tool.name,"description":tool.description,"inputSchema":tool.input_schema})
        })
        .collect()
}

fn catalog(resolver: &dyn Resolver, secret: &Secret) -> Result<Value, Error> {
    let (policy, global) = resolver.catalog(secret)?;
    let grant: CapturedBotPolicy = serde_json::from_value(policy).map_err(|_| Error::NotAllowed)?;
    if !grant.valid() {
        return Err(Error::NotAllowed);
    }
    Ok(Value::Array(read_catalog(global)))
}

#[cfg(test)]
mod tests;
