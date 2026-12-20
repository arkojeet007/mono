// SPDX-License-Identifier: MPL-2.0

//! Restricted private Person-Bot service adapters (`MCP_BOTS`) for the
//! supervised local MCP worker (ADR-502, TECHNICAL.final §6.2, §7.2, §8.2, §8.3).
//!
//! Derives owner and workspace authority exclusively from the gateway's live
//! `BotAuthority` and `StoreWorkerClient` — never from client arguments.
//! Handles only the closed [`BotServiceOperation`] enum.

use koru_bots_engine::{
    Error,
    messages::{Envelope, ReplyTo},
    person::{self, Command, ConversationCursor, Lifecycle, Query},
};
use koru_mcp_server::{
    RequestContext, WorkspaceToolExecutor,
    bot_service_wire::{BotServiceOperation, PersonConversationCursor, ServiceReply},
};
use koru_store_core::{WorkspaceId, model::Scope};
use koru_store_server::StoreWorkerClient;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Gateway, authority_error};
use crate::GatewayState;

const CONVERSATION_PAGE_LIMIT: u16 = 32;

/// Narrow seam over the gateway's engine + live Store read capability so every
/// adapter branch is unit-tested against real in-memory SQLite + MemoryStore
/// without spawning processes.
pub(crate) trait McpBotPort {
    fn execute_person(&self, command: Command) -> Result<Value, Error>;
    fn read_live_page(&self, workspace: WorkspaceId, document: Uuid)
    -> Result<Value, ServiceReply>;
    fn create_bot(
        &self,
        workspace: WorkspaceId,
        name: String,
        role: Option<String>,
        idempotency_key: Uuid,
    ) -> ServiceReply;
}

struct LivePort<'a> {
    gateway: &'a Gateway,
    state: &'a GatewayState,
    store: &'a StoreWorkerClient,
}

impl McpBotPort for LivePort<'_> {
    fn execute_person(&self, command: Command) -> Result<Value, Error> {
        let owner = self.gateway.authority.owner().map_err(authority_error)?;
        self.gateway.execute_owner(owner, command)
    }

    fn read_live_page(
        &self,
        workspace: WorkspaceId,
        document: Uuid,
    ) -> Result<Value, ServiceReply> {
        let owner = self
            .gateway
            .authority
            .owner()
            .map_err(|error| map_engine_error(authority_error(error)))?;
        let expected_profile = self
            .store
            .with_store(move |store| {
                if store
                    .local_user_scope()
                    .map_err(|_| Error::StorageUnavailable)?
                    != owner.user_scope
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
            .map_err(|_| ServiceReply::err("storage_unavailable", "Store unavailable"))?
            .map_err(map_engine_error)?;

        let backend = koru_ai_server::native_store_backend(
            self.store.clone(),
            koru_ai_server::NativeStoreAuthority {
                directed: None,
                owner_scope: owner.user_scope,
                expected_profile,
                workspace,
            },
        );
        let context = RequestContext::selected(
            "local",
            "koru-mcp-bots",
            [Scope::ReadDocuments],
            [workspace],
        );
        WorkspaceToolExecutor::new(backend)
            .invoke(
                &context,
                "read_document",
                json!({
                    "workspace_id": workspace.to_storage(),
                    "document_id": document.to_string(),
                }),
            )
            .map_err(|error| ServiceReply::Err {
                code: error.code,
                message: error.message,
                details: error.details,
            })
    }

    fn create_bot(
        &self,
        workspace: WorkspaceId,
        name: String,
        role: Option<String>,
        idempotency_key: Uuid,
    ) -> ServiceReply {
        let ai = self.state.ai_client();
        let defaults = super::mcp_creation::LiveCreationDefaults {
            settings: self.state.settings.get(),
            ai: ai.as_ref(),
            store: self.store,
        };
        self.gateway.mcp_create_bot(
            &defaults,
            super::mcp_creation::McpCreateBotParams {
                workspace,
                name,
                role,
                idempotency_key,
            },
        )
    }
}

impl GatewayState {
    /// Handle one authenticated [`BotServiceOperation`] arriving over the
    /// private `MCP_BOTS` IPC boundary.
    pub fn handle_mcp_bot_operation(&self, operation: BotServiceOperation) -> ServiceReply {
        let Some(gateway) = self.bots_engine.get() else {
            return match operation {
                BotServiceOperation::Health => ServiceReply::Health {
                    protocol_version: koru_mcp_server::bot_service_wire::PROTOCOL_VERSION,
                    bots_available: false,
                    detail: Some("bots_engine_not_configured".into()),
                },
                _ => ServiceReply::err("bots_unavailable", "the local Bots engine is unavailable"),
            };
        };
        let port = LivePort {
            gateway: gateway.as_ref(),
            state: self,
            store: &self.store.client(),
        };
        handle_operation(&port, operation)
    }
}

pub(crate) fn handle_operation(
    port: &dyn McpBotPort,
    operation: BotServiceOperation,
) -> ServiceReply {
    match operation {
        BotServiceOperation::Health => {
            match port.execute_person(Command::Read { query: Query::Team }) {
                Ok(_) => ServiceReply::Health {
                    protocol_version: koru_mcp_server::bot_service_wire::PROTOCOL_VERSION,
                    bots_available: true,
                    detail: None,
                },
                Err(error) => ServiceReply::Health {
                    protocol_version: koru_mcp_server::bot_service_wire::PROTOCOL_VERSION,
                    bots_available: false,
                    detail: Some(error.to_string()),
                },
            }
        }
        BotServiceOperation::ListBots {
            workspace_id,
            after,
        } => handle_list_bots(port, workspace_id, after),
        BotServiceOperation::ReadBotMemory { bot_id } => handle_read_bot_memory(port, bot_id),
        BotServiceOperation::ListRoutines { bot_id, after } => {
            handle_list_routines(port, bot_id, after)
        }
        BotServiceOperation::ListSeen {
            bot_id,
            list,
            prefix,
            after,
        } => handle_list_seen(port, bot_id, list, prefix, after),
        BotServiceOperation::ListConversations { bot_id, before } => {
            handle_list_conversations(port, bot_id, before)
        }
        BotServiceOperation::ReadConversation {
            bot_id,
            conversation,
            after,
        } => handle_read_conversation(port, bot_id, conversation, after),
        BotServiceOperation::MessageBot {
            id,
            to,
            body,
            thread,
            deadline_ms,
            external_sender,
        } => handle_message_bot(port, id, to, body, thread, deadline_ms, external_sender),
        BotServiceOperation::CreateBot {
            workspace_id,
            name,
            role,
            idempotency_key,
        } => port.create_bot(
            WorkspaceId::from_uuid(workspace_id),
            name,
            role,
            idempotency_key,
        ),
    }
}

fn handle_list_bots(
    port: &dyn McpBotPort,
    workspace_id: Uuid,
    after: Option<Uuid>,
) -> ServiceReply {
    let raw = match port.execute_person(Command::Read {
        query: Query::Bots {
            workspace: workspace_id,
            after,
            lifecycle: Lifecycle::Active,
        },
    }) {
        Ok(value) => value,
        Err(error) => return map_engine_error(error),
    };
    let team_paused = match port.execute_person(Command::Read { query: Query::Team }) {
        Ok(team) => team["paused"].as_bool().unwrap_or(false),
        Err(error) => return map_engine_error(error),
    };
    let items: Vec<Value> = raw["items"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            json!({
                "id": entry["id"],
                "name": entry["definition"]["name"],
                "paused": entry["paused"],
                "lifecycle": entry["lifecycle"],
                "main_thread": entry["main_thread"],
            })
        })
        .collect();
    ServiceReply::Ok {
        value: json!({
            "team_paused": team_paused,
            "items": items,
            "next": raw["next"],
        }),
    }
}

fn read_owned_bot(port: &dyn McpBotPort, bot_id: Uuid) -> Result<person::Bot, ServiceReply> {
    let raw = port
        .execute_person(Command::Read {
            query: Query::Bot { bot: bot_id },
        })
        .map_err(map_engine_error)?;
    serde_json::from_value(raw)
        .map_err(|_| ServiceReply::err("storage_unavailable", "invalid Bot metadata"))
}

fn handle_read_bot_memory(port: &dyn McpBotPort, bot_id: Uuid) -> ServiceReply {
    let bot = match read_owned_bot(port, bot_id) {
        Ok(bot) => bot,
        Err(reply) => return reply,
    };
    let seen_raw = match port.execute_person(Command::Read {
        query: Query::SeenLists { bot: bot_id },
    }) {
        Ok(value) => value,
        Err(error) => return map_engine_error(error),
    };
    let seen_lists: Vec<koru_bots_engine::seen::List> = match serde_json::from_value(seen_raw) {
        Ok(lists) => lists,
        Err(_) => {
            return ServiceReply::err("storage_unavailable", "invalid seen-list metadata");
        }
    };
    let summaries: Vec<Value> = seen_lists
        .into_iter()
        .map(|entry| {
            json!({
                "list": entry.name,
                "count": entry.count,
                "updated_at_ms": entry.updated_at_ms,
            })
        })
        .collect();

    let memory_page = match bot.definition.memory {
        None => Value::Null,
        Some(doc_id) => match port.read_live_page(bot.definition.access.workspace, doc_id) {
            Ok(page) => page,
            Err(ServiceReply::Err { code, .. }) if code == "in_trash" => {
                return ServiceReply::err("in_trash", "the Bot's Memory page is in the Trash");
            }
            Err(ServiceReply::Err { code, .. }) if code == "not_found" => {
                return ServiceReply::err("not_found", "the Bot's Memory page could not be found");
            }
            Err(refusal) => return refusal,
        },
    };

    ServiceReply::Ok {
        value: json!({
            "bot_id": bot_id,
            "memory_page": memory_page,
            "seen_lists": summaries,
        }),
    }
}

fn handle_list_routines(port: &dyn McpBotPort, bot_id: Uuid, after: Option<Uuid>) -> ServiceReply {
    let bot = match read_owned_bot(port, bot_id) {
        Ok(bot) => bot,
        Err(reply) => return reply,
    };
    let raw = match port.execute_person(Command::Read {
        query: Query::Routines {
            bot: bot_id,
            after,
            limit: koru_bots_engine::routines::PAGE_LIMIT,
        },
    }) {
        Ok(value) => value,
        Err(error) => return map_engine_error(error),
    };
    ServiceReply::Ok {
        value: json!({
            "bot_revision": bot.revision,
            "items": raw["items"],
            "next": raw["next"],
        }),
    }
}

fn handle_list_seen(
    port: &dyn McpBotPort,
    bot_id: Uuid,
    list: Option<String>,
    prefix: Option<String>,
    after: Option<String>,
) -> ServiceReply {
    let Some(list) = list else {
        let raw = match port.execute_person(Command::Read {
            query: Query::SeenLists { bot: bot_id },
        }) {
            Ok(value) => value,
            Err(error) => return map_engine_error(error),
        };
        let lists: Vec<koru_bots_engine::seen::List> = match serde_json::from_value(raw) {
            Ok(lists) => lists,
            Err(_) => return ServiceReply::err("storage_unavailable", "invalid seen lists"),
        };
        let summaries: Vec<Value> = lists
            .into_iter()
            .map(|entry| {
                json!({
                    "list": entry.name,
                    "count": entry.count,
                    "updated_at_ms": entry.updated_at_ms,
                })
            })
            .collect();
        return ServiceReply::Ok {
            value: json!({ "lists": summaries }),
        };
    };

    match port.execute_person(Command::Read {
        query: Query::SeenPage {
            bot: bot_id,
            list,
            prefix: prefix.unwrap_or_default(),
            after,
        },
    }) {
        Ok(value) => ServiceReply::Ok { value },
        Err(error) => map_engine_error(error),
    }
}

fn handle_list_conversations(
    port: &dyn McpBotPort,
    bot_id: Uuid,
    before: Option<PersonConversationCursor>,
) -> ServiceReply {
    let after = before.map(|cursor| ConversationCursor {
        main: cursor.main,
        updated_at_ms: cursor.updated_at_ms,
        thread: cursor.thread,
    });
    match port.execute_person(Command::Read {
        query: Query::Conversations {
            bot: bot_id,
            after,
            limit: CONVERSATION_PAGE_LIMIT,
        },
    }) {
        Ok(value) => ServiceReply::Ok { value },
        Err(error) => map_engine_error(error),
    }
}

fn handle_read_conversation(
    port: &dyn McpBotPort,
    bot_id: Uuid,
    conversation: Uuid,
    after: u64,
) -> ServiceReply {
    // 1. Prove caller owns bot_id.
    if let Err(reply) = read_owned_bot(port, bot_id) {
        return reply;
    }
    // 2. Prove caller may read `conversation` AND `bot_id` participates in it.
    let thread_raw = match port.execute_person(Command::Read {
        query: Query::Thread {
            thread: conversation,
        },
    }) {
        Ok(value) => value,
        Err(error) => return map_engine_error(error),
    };
    let view: person::ThreadView = match serde_json::from_value(thread_raw) {
        Ok(view) => view,
        Err(_) => return ServiceReply::err("storage_unavailable", "invalid conversation view"),
    };
    let participates = view.thread.bot == Some(bot_id)
        || view
            .participants
            .iter()
            .any(|participant| participant.bot == bot_id);
    if !participates {
        return ServiceReply::err(
            "not_allowed",
            "the requested Bot does not participate in that conversation",
        );
    }
    // 3. Read messages in sequence order.
    let messages_raw = match port.execute_person(Command::Read {
        query: Query::History {
            thread: conversation,
            after,
        },
    }) {
        Ok(value) => value,
        Err(error) => return map_engine_error(error),
    };
    let next = messages_raw
        .as_array()
        .and_then(|arr| arr.last())
        .and_then(|msg| msg.get("sequence"))
        .cloned();
    ServiceReply::Ok {
        value: json!({
            "conversation": conversation,
            "messages": messages_raw,
            "next": next,
        }),
    }
}

fn handle_message_bot(
    port: &dyn McpBotPort,
    id: Uuid,
    to: Uuid,
    body: String,
    thread: Option<Uuid>,
    deadline_ms: Option<i64>,
    external_sender: Option<String>,
) -> ServiceReply {
    if id.is_nil() || body.trim().is_empty() {
        return ServiceReply::err(
            "invalid_request",
            "message_bot requires a non-nil id and non-empty body",
        );
    }
    // 1. Prove ownership FIRST — foreign/purged Bots refuse without lifecycle disclosure.
    let bot = match read_owned_bot(port, to) {
        Ok(bot) => bot,
        Err(reply) => return reply,
    };
    // 2. Enforce lifecycle send rules (TECHNICAL.final §8.3).
    match bot.lifecycle {
        Lifecycle::Archived => {
            return ServiceReply::err("bot_archived", "cannot send a message to an archived Bot");
        }
        Lifecycle::Trashed => {
            return ServiceReply::err("bot_trashed", "cannot send a message to a trashed Bot");
        }
        Lifecycle::Active => {}
    }
    // 3. Resolve omitted thread to stored main_thread BEFORE Command::Send.
    //    Validate explicit thread belongs to recipient and is active (not retired).
    let (resolved_thread, mentions) = match thread {
        None => (bot.main_thread, Vec::new()),
        Some(explicit) => {
            let thread_raw = match port.execute_person(Command::Read {
                query: Query::Thread { thread: explicit },
            }) {
                Ok(value) => value,
                Err(error) => return map_engine_error(error),
            };
            let view: person::ThreadView = match serde_json::from_value(thread_raw) {
                Ok(view) => view,
                Err(_) => {
                    return ServiceReply::err("storage_unavailable", "invalid conversation view");
                }
            };
            // This Person tool always names a recipient. Never let the Room's
            // last speaker override the explicit destination.
            let mentions = if view.thread.room.is_some()
                && view.participants.iter().any(|member| member.bot == to)
            {
                vec![to]
            } else {
                Vec::new()
            };
            if (view.thread.bot != Some(to) && mentions.is_empty())
                || view.thread.lifecycle != Lifecycle::Active
            {
                return ServiceReply::err(
                    "not_allowed",
                    "thread does not belong to the recipient Bot or is not active",
                );
            }
            (explicit, mentions)
        }
    };
    // 4. Dispatch durable send (accepts & queues cleanly even if Bot or team is paused).
    let mut references = Vec::new();
    if let Some(label) = external_sender
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let bounded: String = label
            .chars()
            .take(koru_mcp_server::MAX_EXTERNAL_SENDER_CHARS)
            .collect();
        references.push(json!({
            "kind": "external_sender",
            "label": bounded,
        }));
    }
    let envelope = Envelope {
        mentions,
        id,
        to,
        thread: Some(resolved_thread),
        in_reply_to: None,
        body,
        attachments: Vec::new(),
        references,
        deadline_ms,
        reply_to: ReplyTo::Thread,
    };
    match port.execute_person(Command::Send {
        envelope,
        workspace: None,
        from_card: None,
    }) {
        Ok(value) => ServiceReply::Ok { value },
        Err(error) => map_engine_error(error),
    }
}

pub(crate) fn map_engine_error(error: Error) -> ServiceReply {
    let (code, message) = match error {
        Error::EngineUnavailable => ("bots_unavailable", "the local Bots engine is unavailable"),
        Error::NotAllowed | Error::CredentialRevoked => (
            "not_allowed",
            "not authorized for the requested Bot or resource",
        ),
        Error::Unauthenticated => ("unauthorized", "caller is not authenticated"),
        Error::NotFound => ("not_found", "requested Bot or resource was not found"),
        Error::InTrash => ("in_trash", "requested resource is in the Trash"),
        Error::MemoryInTrash => ("in_trash", "the Bot's Memory page is in the Trash"),
        Error::InvalidRequest | Error::InvalidSchedule | Error::InvalidCard => {
            ("invalid_request", "invalid request arguments")
        }
        Error::Conflict
        | Error::RevisionConflict
        | Error::TeamRevisionConflict
        | Error::OutcomeConflict
        | Error::OperationConflict => ("conflict", "request conflicted with existing state"),
        Error::StorageUnavailable | Error::SchemaTooNew => {
            ("storage_unavailable", "local storage is unavailable")
        }
        other => (
            "internal_error",
            match other {
                _ => "the Bots service rejected the operation",
            },
        ),
    };
    ServiceReply::err(code, message)
}

#[cfg(test)]
mod tests;
