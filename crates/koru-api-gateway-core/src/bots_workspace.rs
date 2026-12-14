// SPDX-License-Identifier: MPL-2.0

//! The Bots engine's workspace boundary. Shared native semantics and the
//! existing Store adapter remain the only document readers and writers.
use crate::GatewayState;
use koru_bots_engine::{
    Error,
    authority::{Call, Resolution, Secret},
    worker, workspace,
};
use koru_delegate_core::CapturedBotPolicy;
use koru_store_core::{UserScopeId, WorkspaceId, model::Scope};
use koru_store_server::StoreWorkerClient;
use serde_json::Value;
use uuid::Uuid;
mod recovery;
mod writes;

#[derive(Clone)]
pub struct Engine {
    pub endpoint: koru_ipc::Endpoint,
    /// Private Agent bootstrap authority, never included in worker requests.
    pub authority: Secret,
}
trait Resolver {
    fn catalog(&self, secret: &Secret) -> Result<Value, Error>;
    fn resolve(&self, secret: &Secret, binding: Uuid, call: &Call) -> Result<Resolution, Error>;
    fn resolve_bot_memory(
        &self,
        secret: &Secret,
        binding: Uuid,
        call: &Call,
    ) -> Result<(Resolution, Option<Uuid>, Vec<koru_bots_engine::seen::List>), Error>;
}
impl Resolver for Engine {
    fn catalog(&self, secret: &Secret) -> Result<Value, Error> {
        match worker::request(
            &self.endpoint,
            self.authority.expose(),
            worker::Command::SessionCatalog {
                secret: secret.clone(),
            },
        )? {
            worker::Reply::Catalog(grant) => Ok(grant.0),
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
    ) -> Result<(Resolution, Option<Uuid>, Vec<koru_bots_engine::seen::List>), Error> {
        match worker::request(
            &self.endpoint,
            self.authority.expose(),
            worker::Command::ResolveBotMemory {
                secret: secret.clone(),
                binding,
                descriptor: call.descriptor().clone(),
            },
        )? {
            worker::Reply::BotMemory {
                resolution,
                memory_page,
                seen_lists,
            } => Ok((resolution, memory_page, seen_lists)),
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
    attachments: Option<std::sync::Arc<crate::bots_engine::Gateway>>,
    engine: Engine,
    store: StoreWorkerClient,
    chats: Option<std::sync::Arc<dyn ChatReader>>,
    incarnation: Uuid,
}
impl GatewayState {
    pub fn bots_workspace(&self, engine: Engine) -> Boundary {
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
            attachments: self.bots_engine.get().cloned(),
            engine,
            store: self.store.client(),
            chats,
            incarnation: Uuid::new_v4(),
        }
    }
}
impl Boundary {
    pub fn handle(&self, command: workspace::Command) -> workspace::Reply {
        match command {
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
                load_context(sources, |identity, page| {
                    let arguments = serde_json::json!({"workspace_id":identity.workspace.to_storage(),"document_id":page});
                    let call = Call::parse(Uuid::new_v4(), "read_document".into(), &serde_json::to_vec(&arguments).map_err(|_| Error::InvalidRequest)?)?;
                    self.read(identity, &call)
                }).map(workspace::Reply::Context).unwrap_or_else(workspace::Reply::Refused)
            }
        }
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
        if request.tool == "publish_artifact" {
            return self
                .publish_artifact(request)
                .map(workspace::Reply::Result)
                .unwrap_or_else(workspace::Reply::Refused);
        }
        if matches!(request.tool.as_str(), "create_document" | "edit_document") {
            return self
                .write(request)
                .map(workspace::Reply::Result)
                .unwrap_or_else(workspace::Reply::Refused);
        }
        if koru_mcp_server::native::NATIVE_TASK_WRITE_TOOLS.contains(&request.tool.as_str()) {
            return self
                .task_write(request)
                .map(workspace::Reply::Result)
                .unwrap_or_else(workspace::Reply::Refused);
        }
        if request.tool == "read_bot_memory" {
            return execute_read_bot_memory(&self.engine, request, |identity, page| {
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
            })
            .map(workspace::Reply::Result)
            .unwrap_or_else(workspace::Reply::Refused);
        }
        execute(&self.engine, request, |identity, call| {
            self.read(identity, call)
        })
        .map(workspace::Reply::Result)
        .unwrap_or_else(workspace::Reply::Refused)
    }
    fn publish_artifact(&self, request: workspace::Request) -> Result<Value, Error> {
        let call = request.call()?;
        let resolved = self
            .engine
            .resolve(&request.secret, request.binding, &call)?;
        self.store_authority(read_authority(resolved.clone())?)?;
        self.attachments
            .as_ref()
            .ok_or(Error::EngineUnavailable)?
            .publish_artifact(request.secret, resolved, &call)
    }

    fn task_write(&self, request: workspace::Request) -> Result<Value, Error> {
        let call = request.call()?;
        if !koru_mcp_server::native::NATIVE_TASK_WRITE_TOOLS.contains(&call.tool()) {
            return Err(Error::NotAllowed);
        }
        let resolved = self
            .engine
            .resolve(&request.secret, request.binding, &call)?;
        let (identity, page_edits) = task_write_authority(resolved)?;
        let workspace = identity.workspace;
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
                store.workspace(workspace).map_err(|_| Error::NotAllowed)?;
                store.profile(profile).map_err(|_| Error::NotAllowed)?;
                Ok(profile)
            })
            .map_err(|_| Error::StorageUnavailable)??;
        Ok(koru_ai_server::NativeStoreAuthority {
            owner_scope: owner,
            expected_profile: profile,
            workspace,
        })
    }
    fn backend(
        &self,
        identity: ReadAuthority,
    ) -> Result<std::sync::Arc<koru_mcp_server::LocalBackend>, Error> {
        Ok(koru_ai_server::native_store_backend(
            self.store.clone(),
            self.store_authority(identity)?,
        ))
    }
}
fn native_error(error: koru_mcp_server::ToolError) -> Error {
    match error.code.as_str() {
        "permission_denied"
        | "forbidden"
        | "not_allowed"
        | "tool_not_available"
        | "native_operation_unsupported" => Error::NotAllowed,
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
    };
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
    if !koru_mcp_server::native::NATIVE_READ_TOOLS.contains(&call.tool()) {
        // Native mutations are installed with the lease/fence composition;
        // unsupported writes, versions, views and mini apps are refused.
        return Err(Error::NotAllowed);
    }
    let identity = read_authority(resolved)?;
    read(identity, &call)
}

/// Composite Bot self-only `read_bot_memory` handler (TECHNICAL.final Part 2
/// closing review #1): combines engine Memory binding + seen-list summaries
/// with the live Store `read_document` check, without giving the engine a Store
/// dependency.
fn execute_read_bot_memory(
    resolver: &dyn Resolver,
    request: workspace::Request,
    read_page: impl FnOnce(ReadAuthority, Uuid) -> Result<Value, Error>,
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
    let (resolved, memory_page, seen_lists) =
        resolver.resolve_bot_memory(&request.secret, request.binding, &call)?;
    if args.bot_id.is_some_and(|id| id != resolved.bot) {
        return Err(Error::NotAllowed);
    }
    let bot_id = resolved.bot;
    let identity = read_authority(resolved)?;
    let page = match memory_page {
        None => Value::Null,
        Some(doc_id) => read_page(identity, doc_id)?,
    };
    let summaries: Vec<Value> = seen_lists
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
            workspace: current.workspace,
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
    // Default access limits edits. Reads/search use the home workspace, whose
    // scope the shared executor intersects with the requested resource.
    Ok(ReadAuthority {
        owner: UserScopeId::from_uuid(owner),
        workspace: current.workspace,
    })
}

/// Discovery has no resource content. The worker filters this static catalog
/// with its captured grant, and every execution is freshly resolved above.
fn read_catalog() -> Vec<Value> {
    koru_mcp_server::native::native_tool_catalog().into_iter()
        .map(|mut tool| {
            if matches!(tool.name.as_str(),"create_document"|"edit_document") {
                tool.input_schema["properties"]["operation_id"]=serde_json::json!({"type":"string","format":"uuid","description":"New UUID v4 for a new logical write. Reuse this exact ID only to query or retry the same intent; never change its arguments."});
                tool.input_schema["required"].as_array_mut().expect("native tool required fields").push(Value::String("operation_id".into()));
            }
            serde_json::json!({"name":tool.name,"description":tool.description,"inputSchema":tool.input_schema})
        })
        .collect()
}

fn catalog(resolver: &dyn Resolver, secret: &Secret) -> Result<Value, Error> {
    let grant: CapturedBotPolicy =
        serde_json::from_value(resolver.catalog(secret)?).map_err(|_| Error::NotAllowed)?;
    if !grant.valid() {
        return Err(Error::NotAllowed);
    }
    Ok(Value::Array(read_catalog()))
}

#[cfg(test)]
mod tests;
