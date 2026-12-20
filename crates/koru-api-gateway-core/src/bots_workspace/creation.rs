// SPDX-License-Identifier: MPL-2.0
//! A Bot uses the ordinary gateway creation state machine. This caller
//! supplies only a request, never an owner, folder, access grant or scope.
use super::*;
use crate::bots_engine::mcp_creation::{
    CreationDefaults, LiveCreationDefaults, McpCreateBotParams,
};
use koru_bots_engine::operations::control::Caller;
use koru_mcp_server::bot_service_wire::ServiceReply;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Create {
    workspace_id: WorkspaceId,
    name: String,
    role: Option<String>,
    idempotency_key: Uuid,
}

fn key(owner: UserScopeId, bot: Uuid, thread: Uuid, id: Uuid) -> Uuid {
    let mut hash = blake3::Hasher::new_derive_key("Koru Bot create_bot key v1");
    hash.update(owner.as_uuid().as_bytes());
    hash.update(bot.as_bytes());
    hash.update(thread.as_bytes());
    hash.update(id.as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash.finalize().as_bytes()[..16]);
    bytes[6] = (bytes[6] & 15) | 0x40;
    bytes[8] = (bytes[8] & 63) | 0x80;
    Uuid::from_bytes(bytes)
}

impl Boundary {
    pub(super) fn create_bot(&self, request: workspace::Request) -> Result<Value, Error> {
        let state = self.state.upgrade().ok_or(Error::EngineUnavailable)?;
        let ai = state.ai_client();
        self.create_bot_with(
            request,
            &self.engine,
            &LiveCreationDefaults {
                settings: state.settings.get(),
                ai: ai.as_ref(),
                store: &self.store,
            },
        )
    }

    pub(super) fn create_bot_with(
        &self,
        request: workspace::Request,
        resolver: &dyn Resolver,
        defaults: &dyn CreationDefaults,
    ) -> Result<Value, Error> {
        let call = request.call()?;
        let gateway = self.attachments.as_ref().ok_or(Error::EngineUnavailable)?;
        let resolve = || {
            let resolved = resolver.resolve(&request.secret, request.binding, &call)?;
            if !resolved.task.is_some_and(Task::wide) {
                return Err(Error::NotAllowed);
            }
            let maker = (resolved.bot, resolved.thread);
            let identity = read_authority(resolved)?.target(&call)?;
            Ok((maker, self.store_authority(identity)?))
        };
        let ((bot, thread), grant) = resolve()?;
        let args: Create =
            serde_json::from_value(call.arguments().clone()).map_err(|_| Error::InvalidRequest)?;
        if args.idempotency_key.get_version_num() != 4
            || args.idempotency_key.get_variant() != uuid::Variant::RFC4122
            || args.workspace_id != grant.workspace
        {
            return Err(Error::InvalidRequest);
        }
        let result = gateway.mcp_create_bot_from(
            defaults,
            McpCreateBotParams {
                workspace: args.workspace_id,
                name: args.name,
                role: args.role,
                idempotency_key: key(grant.owner_scope, bot, thread, args.idempotency_key),
            },
            Some(&|owner, profile| {
                let (maker, current) = resolve()?;
                if maker != (bot, thread)
                    || owner.user_scope != grant.owner_scope
                    || profile != grant.expected_profile
                    || current.owner_scope != grant.owner_scope
                    || current.expected_profile != profile
                    || current.directed != grant.directed
                {
                    return Err(Error::NotAllowed);
                }
                Ok(Caller {
                    secret: request.secret.clone(),
                    binding: request.binding,
                    descriptor: call.descriptor().clone(),
                })
            }),
        );
        match result {
            ServiceReply::Ok { value } => Ok(value),
            ServiceReply::Err {
                code,
                message,
                details,
            } if code == "no_agent_configured" => Ok(
                serde_json::json!({"status":"refused","code":code,"message":message,"details":details}),
            ),
            ServiceReply::Err {
                code,
                message,
                details,
            } => Err(native_error(koru_mcp_server::ToolError {
                code,
                message,
                details,
            })),
            _ => Err(Error::EngineUnavailable),
        }
    }
}
