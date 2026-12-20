// SPDX-License-Identifier: MPL-2.0

//! Idempotent MCP Bot creation adapter routed through the existing creation owner
//! (`TECHNICAL.final` §8.1, Plan 3.4).
//!
//! Derives owner and workspace authority exclusively from `Gateway::authority`,
//! computes deterministic Bot identity and face from `(owner, idempotency_key)`
//! (never from mutable Bot `name`), fingerprints only the normalized public
//! intent so retries survive settings/locale changes and worker restarts, and
//! converges concurrent first attempts atomically onto the winning record.

use koru_ai_core::{
    AGENT_DEFAULT_MODEL, AiProviderId, ModelSelection, ProfileId, ReasoningChoice, WorkspaceId,
    bots::{
        AgentCandidate, AgentPreferences, BOT_AVATAR_COUNT, BOT_ROLE_MARKDOWN_LIMIT, BotCreation,
        BotCreationConfig, BotOwner, agent_key, select_preferred_agent, validate_role_text,
    },
};
use koru_bots_engine::{
    Error,
    creation::{self as c},
    person,
};
use koru_mcp_server::bot_service_wire::ServiceReply;
use koru_settings::SettingsAuthority;
use koru_store_server::StoreWorkerClient;
use serde::Serialize;
use uuid::Uuid;

use super::{Gateway, authority_error, mcp_service::map_engine_error, window::configured};

const MCP_CREATE_INTENT_DOMAIN: &[u8] = b"koru-mcp-create-bot-intent-v1\0";
const MCP_BOT_IDENTITY_DOMAIN: &[u8] = b"koru-mcp-create-bot-identity-v1\0";
const MCP_BOT_AVATAR_DOMAIN: &[u8] = b"koru-mcp-create-bot-avatar-v1\0";
const MCP_BOT_OPENING_MSG_DOMAIN: &[u8] = b"koru-mcp-create-bot-opening-msg-v1\0";

/// Public intent passed to [`Gateway::mcp_create_bot`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct McpCreateBotParams {
    pub workspace: WorkspaceId,
    pub name: String,
    pub role: Option<String>,
    pub idempotency_key: Uuid,
}

/// Environment-derived creation defaults consulted only when no existing
/// creation record matches `(idempotency_key, public_intent)`.
pub(crate) trait CreationDefaults {
    /// Resolve the person's preferred ready coding-agent provider, or fail with
    /// `no_agent_configured` before reserving any creation work.
    fn resolve_default_agent(&self) -> Result<AiProviderId, ServiceReply>;

    /// Resolve the localized non-empty Role page title for `profile`.
    fn role_page_title(&self, profile: ProfileId) -> String;
}

/// Production defaults backed by `SettingsAuthority`, `koru_ai_client::Client`,
/// and the Store profile locale (`koru-i18n`).
pub(crate) struct LiveCreationDefaults<'a> {
    pub settings: Option<&'a SettingsAuthority>,
    pub ai: Option<&'a koru_ai_client::Client>,
    pub store: &'a StoreWorkerClient,
}

pub(crate) fn no_agent_configured() -> ServiceReply {
    ServiceReply::err(
        "no_agent_configured",
        "No usable coding agent is configured. Configure and enable an agent in Koru's Agent Settings.",
    )
}

impl CreationDefaults for LiveCreationDefaults<'_> {
    fn resolve_default_agent(&self) -> Result<AiProviderId, ServiceReply> {
        let Some(client) = self.ai else {
            return Err(no_agent_configured());
        };
        let global = self
            .settings
            .map(SettingsAuthority::global)
            .unwrap_or_default();
        let context = || koru_ai_api::RequestContext {
            principal: koru_ai_api::AiPrincipal {
                label: "MCP Bot creation default selection".into(),
                scopes: vec![koru_ai_api::AiScope::ManageProviders],
            },
            trace_id: Uuid::new_v4().to_string(),
            deadline_millis: None,
        };
        let settings = client
            .provider_settings(context())
            .map_err(|_| no_agent_configured())?;
        let mut ready_candidates = Vec::new();
        for agent in settings.agents {
            if koru_ai_provider_agent::agent_kind_of(&agent.id).is_none() {
                continue;
            }
            let key = agent_key(&agent.id).map(str::to_owned);
            if key
                .as_deref()
                .is_some_and(|k| global.disabled_agents.iter().any(|off| off == k))
            {
                continue;
            }
            let ready = client
                .validate_provider(context(), agent.id.clone())
                .is_ok_and(|validation| {
                    validation.status == koru_ai_wire::ProviderValidationStatus::Ready
                });
            if ready {
                ready_candidates.push(AgentCandidate {
                    id: agent.id,
                    key,
                    ready: true,
                });
            }
        }
        select_preferred_agent(
            &ready_candidates,
            AgentPreferences {
                default_agent: global.default_agent.as_deref(),
                order: &global.agent_order,
                hidden: &global.disabled_agents,
            },
        )
        .ok_or_else(no_agent_configured)
    }

    fn role_page_title(&self, profile: ProfileId) -> String {
        let locale = self
            .store
            .with_store(move |store| {
                store
                    .profile(profile)
                    .ok()
                    .map(|p| p.locale.as_str().to_owned())
            })
            .ok()
            .flatten();
        let lang = koru_i18n::Lang::for_system(locale.as_deref());
        koru_i18n::t(lang, koru_i18n::Key::BotsRole).to_owned()
    }
}

/// Derive a deterministic Bot UUID from a fixed creation-domain namespace,
/// authenticated owner scope, and `idempotency_key` — never from mutable `name`.
pub(crate) fn deterministic_bot_id(owner: BotOwner, idempotency_key: Uuid) -> Uuid {
    let mut hasher = blake3::Hasher::new();
    hasher.update(MCP_BOT_IDENTITY_DOMAIN);
    hasher.update(owner.user_scope.to_storage().as_bytes());
    hasher.update(&[0]);
    hasher.update(idempotency_key.as_bytes());
    let hash = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash.as_bytes()[..16]);
    // Stamp RFC 4122 version 4 and variant 1 bits so the deterministic UUID
    // satisfies `BotId`'s strict v4 deserialization contract.
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// Derive a deterministic opening-message UUID from `(owner, idempotency_key)`
/// so replaying `create_bot` with the same key never sends a duplicate message.
pub(crate) fn deterministic_opening_message_id(owner: BotOwner, idempotency_key: Uuid) -> Uuid {
    let mut hasher = blake3::Hasher::new();
    hasher.update(MCP_BOT_OPENING_MSG_DOMAIN);
    hasher.update(owner.user_scope.to_storage().as_bytes());
    hasher.update(&[0]);
    hasher.update(idempotency_key.as_bytes());
    let hash = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash.as_bytes()[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// Derive a deterministic valid face index (`0..BOT_AVATAR_COUNT`) from a fixed
/// creation-domain namespace, authenticated owner scope, and `idempotency_key`
/// — never from mutable `name`.
pub(crate) fn deterministic_bot_avatar(owner: BotOwner, idempotency_key: Uuid) -> u8 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(MCP_BOT_AVATAR_DOMAIN);
    hasher.update(owner.user_scope.to_storage().as_bytes());
    hasher.update(&[0]);
    hasher.update(idempotency_key.as_bytes());
    let hash = hasher.finalize();
    let raw = u32::from_le_bytes([
        hash.as_bytes()[0],
        hash.as_bytes()[1],
        hash.as_bytes()[2],
        hash.as_bytes()[3],
    ]);
    (raw % u32::from(BOT_AVATAR_COUNT)) as u8
}

#[derive(Serialize)]
struct NormalizedPublicIntent<'a> {
    version: u8,
    owner: String,
    workspace_id: Uuid,
    name: &'a str,
    role: &'a str,
    idempotency_key: Uuid,
}

/// Versioned, domain-separated BLAKE3 fingerprint of the normalized public
/// intent (`owner`, `workspace`, trimmed `name`, normalized `role`,
/// `idempotency_key`), independent of resolved defaults or locale.
pub(crate) fn mcp_create_source_hash(
    owner: BotOwner,
    workspace: WorkspaceId,
    trimmed_name: &str,
    role_markdown: &str,
    idempotency_key: Uuid,
) -> Result<String, Error> {
    let payload = serde_json::to_vec(&NormalizedPublicIntent {
        version: 1,
        owner: owner.user_scope.to_storage(),
        workspace_id: workspace.as_uuid(),
        name: trimmed_name,
        role: role_markdown,
        idempotency_key,
    })
    .map_err(|_| Error::InvalidRequest)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(MCP_CREATE_INTENT_DOMAIN);
    hasher.update(&payload);
    Ok(hasher.finalize().to_hex().to_string())
}

impl Gateway {
    /// Execute an external MCP `create_bot` request through the existing
    /// creation state machine (`creation::Command::{Check, Begin, Advance}`).
    pub(crate) fn mcp_create_bot(
        &self,
        defaults: &dyn CreationDefaults,
        params: McpCreateBotParams,
    ) -> ServiceReply {
        self.mcp_create_bot_from(defaults, params, None)
    }

    /// The maker supplies live session and Store checks, never a caller
    /// label from tool arguments. Person creation keeps its original bytes.
    pub(crate) fn mcp_create_bot_from(
        &self,
        defaults: &dyn CreationDefaults,
        params: McpCreateBotParams,
        maker: Option<
            &dyn Fn(
                BotOwner,
                ProfileId,
            ) -> Result<koru_bots_engine::operations::control::Caller, Error>,
        >,
    ) -> ServiceReply {
        let trimmed_name = params.name.trim();
        if trimmed_name.is_empty() || trimmed_name.len() > 256 {
            return ServiceReply::err(
                "invalid_request",
                "name must be non-empty and at most 256 bytes",
            );
        }
        let role_markdown = params.role.as_deref().unwrap_or("");
        if role_markdown.len() > BOT_ROLE_MARKDOWN_LIMIT || role_markdown.contains('\0') {
            return ServiceReply::err("invalid_request", "role markdown is invalid or too large");
        }

        // Check owner and current workspace authority before any Check or Begin,
        // including on replays.
        let owner = match self.authority.owner().map_err(authority_error) {
            Ok(owner) => owner,
            Err(error) => return map_engine_error(error),
        };
        let profile = match self.window_profile(owner, params.workspace) {
            Ok(profile) => profile,
            Err(error) => return map_engine_error(error),
        };

        let authorize = || maker.map(|f| f(owner, profile)).transpose();
        if let Err(error) = authorize() {
            return map_engine_error(error);
        }
        let source_hash = match mcp_create_source_hash(
            owner,
            params.workspace,
            trimmed_name,
            role_markdown,
            params.idempotency_key,
        ) {
            Ok(hash) => hash,
            Err(error) => return map_engine_error(error),
        };

        // Check for an existing creation record BEFORE resolving defaults so
        // retries survive settings, agent-availability, and locale changes.
        let existing = match self.creation_call(
            owner,
            c::Command::Check {
                request: params.idempotency_key,
                source_hash: source_hash.clone(),
            },
        ) {
            Ok(c::Reply::Record(record)) => record,
            Ok(_) => return map_engine_error(Error::EngineUnavailable),
            Err(Error::Conflict) => {
                return ServiceReply::err(
                    "conflict",
                    "a different Bot creation already used this idempotency_key",
                );
            }
            Err(error) => return map_engine_error(error),
        };

        let record = if let Some(record) = existing {
            record
        } else {
            let provider = match defaults.resolve_default_agent() {
                Ok(provider) => provider,
                Err(reply) => return reply,
            };
            let role_title = defaults.role_page_title(profile);
            if validate_role_text(&role_title, role_markdown).is_err() {
                return ServiceReply::err("invalid_request", "role title or markdown is invalid");
            }
            let bot = deterministic_bot_id(owner, params.idempotency_key);
            let avatar = Some(deterministic_bot_avatar(owner, params.idempotency_key));
            let config = BotCreationConfig {
                name: trimmed_name.to_owned(),
                model: ModelSelection {
                    provider,
                    requested_model: AGENT_DEFAULT_MODEL.to_owned(),
                    default_reasoning: ReasoningChoice::Default,
                },
                mode: None,
                fast: None,
                avatar,
            };
            let configuration = match configured(&config, None) {
                Ok(configuration) => configuration,
                Err(error) => return map_engine_error(error),
            };
            if let Err(error) = self.configuration(&configuration, config.avatar) {
                return map_engine_error(error);
            }
            let seed = match koru_import_markdown::document_snapshot(
                koru_core::WorkspaceId::from_uuid(params.workspace.as_uuid()),
                &role_title,
                role_markdown,
            ) {
                Ok(seed) => seed,
                Err(_) => return map_engine_error(Error::InvalidRequest),
            };
            let authored = Some(c::AuthoredRole {
                title: role_title,
                source_hash: blake3::hash(role_markdown.as_bytes()).to_hex().to_string(),
            });
            let definition = person::Definition {
                name: config.name,
                avatar: config.avatar,
                configuration,
                role: None,
                knowledge: vec![],
                memory: None,
                access: koru_delegate_core::CapturedBotPolicy {
                    workspace: params.workspace,
                    destination: params.workspace,
                    access: koru_delegate_core::BotAccess::Default,
                    selected_pages: Default::default(),
                    connections: Default::default(),
                },
            };

            match self.creation_call(
                owner,
                c::Command::Begin {
                    maker: match authorize() {
                        Ok(value) => value,
                        Err(error) => return map_engine_error(error),
                    },
                    request: params.idempotency_key,
                    source_hash: source_hash.clone(),
                    bot,
                    definition,
                    authored,
                    seed: Some(seed),
                },
            ) {
                Ok(c::Reply::Record(Some(record))) => record,
                Ok(_) => return map_engine_error(Error::EngineUnavailable),
                Err(Error::Conflict) => {
                    // Concurrent first-attempt convergence: if another first
                    // attempt with the same public intent won Begin (possibly
                    // with different freshly-resolved defaults), Check matches
                    // on the public source_hash and returns its frozen record.
                    match self.creation_call(
                        owner,
                        c::Command::Check {
                            request: params.idempotency_key,
                            source_hash,
                        },
                    ) {
                        Ok(c::Reply::Record(Some(winning))) => winning,
                        Ok(c::Reply::Record(None)) | Err(Error::Conflict) => {
                            return ServiceReply::err(
                                "conflict",
                                "a different Bot creation already used this idempotency_key",
                            );
                        }
                        Ok(_) => return map_engine_error(Error::EngineUnavailable),
                        Err(error) => return map_engine_error(error),
                    }
                }
                Err(error) => return map_engine_error(error),
            }
        };

        if let Err(error) = authorize() {
            return map_engine_error(error);
        }
        let record = match self.creation_progress(owner, record) {
            Ok(record) => record,
            Err(error) => return map_engine_error(error),
        };
        if record.phase == c::Phase::Completed
            && let Some(bot) = &record.result
        {
            self.send_mcp_opening_role(
                owner,
                bot.id,
                bot.main_thread,
                params.idempotency_key,
                role_markdown,
            );
        }
        if maker.is_some() {
            if let Err(error) = authorize() {
                return map_engine_error(error);
            }
            // A terminal creation remains a fact even after deletion.
            // Return only the public identity, never a folder or Role seed.
            return ServiceReply::Ok {
                value: serde_json::json!({
                "bot_id":record.bot,"name":record.definition.name,
                "workspace_id":record.definition.access.workspace,"stage":record.phase,"failure":record.failure}),
            };
        }
        let projection: BotCreation = match self.creation_view(owner, record) {
            Ok(view) => view,
            Err(error) => return map_engine_error(error),
        };
        match serde_json::to_value(projection) {
            Ok(value) => ServiceReply::Ok { value },
            Err(_) => ServiceReply::err("storage_unavailable", "failed to encode creation result"),
        }
    }

    /// Seed the new Bot's main conversation with its Role markdown once
    /// creation completes, using a deterministic message id so idempotent
    /// replays never duplicate it. Opening the Bot then shows the chat itself
    /// instead of the empty default screen.
    fn send_mcp_opening_role(
        &self,
        owner: BotOwner,
        bot_id: Uuid,
        main_thread: Uuid,
        idempotency_key: Uuid,
        role_markdown: &str,
    ) {
        let body = role_markdown.trim();
        if body.is_empty() {
            return;
        }
        let scope = owner.user_scope.to_storage();
        let envelope = koru_bots_engine::messages::Envelope {
            mentions: Vec::new(),
            id: deterministic_opening_message_id(owner, idempotency_key),
            to: bot_id,
            thread: Some(main_thread),
            body: body.to_owned(),
            in_reply_to: None,
            attachments: vec![],
            references: vec![],
            deadline_ms: None,
            reply_to: koru_bots_engine::messages::ReplyTo::Thread,
        };
        if let Err(error) = (self.call)(person::Request {
            profile: None,
            owner: scope.clone(),
            sender: format!("person:{scope}"),
            command: person::Command::Send {
                envelope,
                workspace: None,
                from_card: None,
            },
        }) {
            tracing::warn!(
                target: "koru::bots",
                event = "mcp_create_bot.opening_role_send_failed",
                bot = %bot_id,
                thread = %main_thread,
                ?error,
            );
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
