// SPDX-License-Identifier: MPL-2.0

//! Direct read-only access to `ai.db` for provider-requested chat tools.

use std::path::PathBuf;
use std::sync::Mutex;

use koru_ai_core::{
    AiError, AiErrorClass, AiPersistence, AiToolCall, AiToolDefinition, AiToolExecutionContext,
    AiToolExecutor, AiToolResult, AiToolSafety, Cancellation, ChatAccessLens, ChatReadScope,
    ListChatsToolRequest, ProfileId, ReadChatToolRequest, SearchChatsToolRequest, list_chats,
    list_chats_scoped, read_chat, read_chat_scoped, search_chats, search_chats_scoped,
};
use koru_ai_sqlite::Repository;
use koru_mcp_server::{CHAT_TOOL_NAMES, registry::koru_ai_tool_catalog_for};

use crate::StoreToolAdapter;

/// A read-only adapter with its own lazily-opened WAL connection.
///
/// Tool jobs execute while the main AI worker waits for their batch. Calling
/// back through `AiWorkerClient` would deadlock, so this type exposes no worker
/// client and no mutable repository operation.
pub struct ChatToolAdapter {
    root: PathBuf,
    repository: Mutex<Option<Repository>>,
}

impl ChatToolAdapter {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            repository: Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_repository(repository: Repository) -> Self {
        Self {
            root: PathBuf::new(),
            repository: Mutex::new(Some(repository)),
        }
    }

    fn with_open_repository<T>(
        &self,
        operation: impl FnOnce(&Repository) -> Result<T, AiError>,
    ) -> Result<T, AiError> {
        let mut repository = self.repository.lock().map_err(|_| {
            AiError::new(
                AiErrorClass::Storage,
                "The local chat database is unavailable.",
                true,
            )
        })?;
        if repository.is_none() {
            *repository = Some(
                Repository::open(&self.root.join(koru_ai_sqlite::DATABASE_FILE)).map_err(|_| {
                    AiError::new(
                        AiErrorClass::Storage,
                        "The local chat database is unavailable.",
                        true,
                    )
                })?,
            );
        }
        let repository = repository.as_ref().expect("repository opened above");
        operation(repository)
    }

    /// Execute a read-only chat tool (`list_chats`, `search_chats`, `read_chat`)
    /// strictly scoped to a trusted Profile, with no calling chat and without
    /// routing through `AiWorkerClient`.
    pub fn invoke_for_profile(
        &self,
        profile: ProfileId,
        removed_profiles: &[ProfileId],
        tool: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, AiError> {
        self.with_open_repository(|repository| {
            invoke_profile_chat_tool(repository, profile, removed_profiles, tool, arguments)
        })
    }

    fn invoke_read(
        &self,
        context: &AiToolExecutionContext,
        call: &AiToolCall,
    ) -> Result<serde_json::Value, AiError> {
        self.with_open_repository(|repository| {
            let lens = ChatAccessLens::ToolSurface {
                calling_chat: Some(context.chat_id),
            };
            // A calling chat sees only its own profile's chats, and a chat of a
            // removed profile sends no turn, so there is no removed profile to
            // leave out here; the worker hides them from every other surface.
            match call.name.as_str() {
                "list_chats" => encode(list_chats(
                    repository,
                    lens,
                    decode::<ListChatsToolRequest>(call.arguments.clone())?,
                    &[],
                )?),
                "search_chats" => encode(search_chats(
                    repository,
                    lens,
                    decode::<SearchChatsToolRequest>(call.arguments.clone())?,
                    &[],
                )?),
                "read_chat" => encode(read_chat(
                    repository,
                    lens,
                    decode::<ReadChatToolRequest>(call.arguments.clone())?,
                )?),
                _ => Err(AiError::new(
                    AiErrorClass::Provider,
                    "The provider requested an unknown chat tool.",
                    false,
                )),
            }
        })
    }
}

/// Dispatch one Profile-scoped read-only chat tool against any `AiPersistence`
/// implementation (real SQLite repository or in-memory test double).
pub fn invoke_profile_chat_tool(
    persistence: &dyn AiPersistence,
    profile: ProfileId,
    removed_profiles: &[ProfileId],
    tool: &str,
    arguments: serde_json::Value,
) -> Result<serde_json::Value, AiError> {
    let scope = ChatReadScope::Profile(profile);
    match tool {
        "list_chats" => encode(list_chats_scoped(
            persistence,
            scope,
            decode::<ListChatsToolRequest>(arguments)?,
            removed_profiles,
        )?),
        "search_chats" => encode(search_chats_scoped(
            persistence,
            scope,
            decode::<SearchChatsToolRequest>(arguments)?,
            removed_profiles,
        )?),
        "read_chat" => encode(read_chat_scoped(
            persistence,
            scope,
            decode::<ReadChatToolRequest>(arguments)?,
            removed_profiles,
        )?),
        _ => Err(AiError::new(
            AiErrorClass::Provider,
            "The caller requested an unknown chat tool.",
            false,
        )),
    }
}

impl AiToolExecutor for ChatToolAdapter {
    fn definitions(&self) -> Vec<AiToolDefinition> {
        catalog_definitions(false)
            .into_iter()
            .filter(|tool| CHAT_TOOL_NAMES.contains(&tool.name.as_str()))
            .collect()
    }

    fn invoke(
        &self,
        context: &AiToolExecutionContext,
        call: &AiToolCall,
        cancellation: &Cancellation,
    ) -> Result<AiToolResult, AiError> {
        if cancellation.is_cancelled() {
            return Err(AiError::new(
                AiErrorClass::Cancelled,
                "The AI request was cancelled.",
                false,
            ));
        }
        tracing::debug!(
            chat = %context.chat_id,
            attempt = %context.attempt_id,
            invocation = %context.invocation_id,
            tool = %call.name,
            group = "chat",
            caller = "person",
            "AI chat tool started"
        );
        let content = self.invoke_read(context, call)?;
        tracing::debug!(
            chat = %context.chat_id,
            attempt = %context.attempt_id,
            invocation = %context.invocation_id,
            tool = %call.name,
            group = "chat",
            caller = "person",
            outcome = "ok",
            "AI chat tool completed"
        );
        Ok(AiToolResult {
            call_id: call.call_id.clone(),
            name: call.name.clone(),
            content,
            is_error: false,
        })
    }
}

/// Routes one provider-neutral catalog to the Store and chat worlds.
pub struct AiToolDispatcher {
    store: Box<dyn AiToolExecutor>,
    chat: Box<dyn AiToolExecutor>,
    definitions: Vec<AiToolDefinition>,
    native: crate::mini_apps::MiniAppTools,
}

impl AiToolDispatcher {
    pub fn new(store: StoreToolAdapter, chat: ChatToolAdapter) -> Self {
        Self {
            native: crate::mini_apps::MiniAppTools::new(std::sync::Arc::new(store.clone())),
            definitions: catalog_definitions(store.has_external_folders()),
            store: Box::new(store),
            chat: Box::new(chat),
        }
    }
}

/// A no-I/O fixture through the real dispatcher, registry validation, native
/// provider tool loop and typed event projection, for a native host's tests.
#[cfg(feature = "test-support")]
pub fn scripted_native_creation(
    context: AiToolExecutionContext,
    declaration: serde_json::Value,
    lists: Vec<(uuid::Uuid, String)>,
    documents: Vec<koru_ai_core::DocumentId>,
) -> Result<Vec<koru_ai_wire::StreamEvent>, AiError> {
    scripted_native_result(
        context,
        koru_ai_core::mini_apps::CREATE_TOOL,
        "Create a task/document app",
        declaration,
        lists,
        documents,
        false,
    )
}

#[cfg(feature = "test-support")]
pub fn scripted_native_refinement(
    context: AiToolExecutionContext,
    update: serde_json::Value,
) -> Result<Vec<koru_ai_wire::StreamEvent>, AiError> {
    let (lists, documents) = scripted_refinement_metadata(&context)?;
    scripted_native_result(
        context,
        koru_ai_core::mini_apps::UPDATE_TOOL,
        "Put the document on the left and tasks on the right",
        update,
        lists,
        documents,
        false,
    )
}

#[cfg(feature = "test-support")]
fn scripted_refinement_metadata(
    context: &AiToolExecutionContext,
) -> Result<(Vec<(uuid::Uuid, String)>, Vec<koru_ai_core::DocumentId>), AiError> {
    let snapshot = context
        .mini_app
        .as_ref()
        .and_then(|authority| authority.refinement.as_ref())
        .ok_or_else(crate::mini_apps::unavailable)?;
    let declaration = snapshot
        .validate()
        .map_err(crate::mini_apps::validation_error)?;
    let lists = match declaration.task_selection() {
        Some(koru_ai_core::mini_apps::TaskSelection::List(id)) => {
            vec![(*id, "Fixture list".into())]
        }
        _ => vec![],
    };
    Ok((lists, declaration.document_references()))
}

#[cfg(feature = "test-support")]
fn scripted_native_result(
    context: AiToolExecutionContext,
    tool: &str,
    prompt: &str,
    declaration: serde_json::Value,
    lists: Vec<(uuid::Uuid, String)>,
    documents: Vec<koru_ai_core::DocumentId>,
    mcp: bool,
) -> Result<Vec<koru_ai_wire::StreamEvent>, AiError> {
    use koru_ai_core::{
        AiEvent, AiProvider, AiRequest, AiRequestOptions, AiToolLoop, AiToolLoopLimits,
        ReasoningChoice, Timestamp,
    };
    struct FakeRegistry {
        profile: Option<koru_ai_core::ProfileId>,
        workspace: koru_ai_core::WorkspaceId,
        lists: Vec<(uuid::Uuid, String)>,
        documents: Vec<koru_ai_core::DocumentId>,
    }
    impl crate::mini_apps::MiniAppRegistry for FakeRegistry {
        fn read(
            &self,
            c: &AiToolExecutionContext,
            _: bool,
            _: bool,
        ) -> Result<crate::mini_apps::Registry, AiError> {
            if c.profile_id != self.profile
                || c.mini_app
                    .as_ref()
                    .is_none_or(|a| a.host.workspace_id != self.workspace)
            {
                return Err(crate::mini_apps::unavailable());
            }
            Ok(crate::mini_apps::Registry {
                lists: self.lists.clone(),
                documents: self.documents.clone(),
            })
        }
    }
    struct Unused;
    impl AiToolExecutor for Unused {
        fn definitions(&self) -> Vec<AiToolDefinition> {
            Vec::new()
        }
        fn invoke(
            &self,
            _: &AiToolExecutionContext,
            _: &AiToolCall,
            _: &Cancellation,
        ) -> Result<AiToolResult, AiError> {
            panic!("fixture unexpectedly requested a non-native tool")
        }
    }
    let host = context
        .mini_app
        .as_ref()
        .ok_or_else(crate::mini_apps::unavailable)?
        .host;
    let dispatcher = AiToolDispatcher {
        store: Box::new(Unused),
        chat: Box::new(Unused),
        definitions: koru_ai_core::mini_apps::definitions(),
        native: crate::mini_apps::MiniAppTools::new(std::sync::Arc::new(FakeRegistry {
            profile: context.profile_id,
            workspace: host.workspace_id,
            lists,
            documents,
        })),
    };
    if mcp {
        return crate::worker::scripted_mcp_result(
            std::sync::Arc::new(dispatcher),
            context,
            tool,
            declaration,
        );
    }
    let provider = koru_ai_provider::DeterministicMockProvider::new(
        "The declaration was offered to the native host.",
    )
    .with_tool_call(tool, declaration);
    let request = AiRequest {
        attempt_id: context.attempt_id,
        provider: koru_ai_core::AiProviderId::parse("mock").unwrap(),
        model: "scripted".into(),
        reasoning: ReasoningChoice::Default,
        prompt_template_version: "fixture".into(),
        system: String::new(),
        messages: vec![koru_ai_core::AiRequestMessage {
            role: koru_ai_core::ChatRole::User,
            markdown: prompt.into(),
            attachments: vec![],
        }],
        context: Vec::new(),
        tools: dispatcher.definitions(),
        tool_history: Vec::new(),
        options: AiRequestOptions::default(),
    };
    let mut tool_loop = AiToolLoop::new(request, AiToolLoopLimits::default())?;
    let calls = provider
        .start(tool_loop.provider_request(), Cancellation::default())?
        .find_map(|event| {
            if let AiEvent::ToolCalls { calls, .. } = event {
                Some(calls)
            } else {
                None
            }
        })
        .ok_or_else(crate::mini_apps::unavailable)?;
    tool_loop.accept_calls(&calls)?;
    let results = calls
        .iter()
        .map(|call| dispatcher.invoke(&context, call, &Cancellation::default()))
        .collect::<Result<Vec<_>, _>>()?;
    let event = crate::mini_apps::creation_event(&context, &results[0])?;
    tool_loop.append_results(calls, results)?;
    // The validated envelope also returns to the same model conversation.
    assert!(
        provider
            .start(tool_loop.provider_request(), Cancellation::default())?
            .any(|event| matches!(event, AiEvent::Completed { .. }))
    );
    let (sender, receiver) = std::sync::mpsc::sync_channel(2);
    sender
        .try_send(koru_ai_wire::StreamEvent {
            version: koru_ai_wire::AI_STREAM_VERSION,
            sequence: 1,
            event,
        })
        .unwrap();
    sender
        .try_send(koru_ai_wire::StreamEvent {
            version: koru_ai_wire::AI_STREAM_VERSION,
            sequence: 2,
            event: koru_ai_wire::PublicAiEvent::Completed {
                attempt_id: context.attempt_id,
                stop_reason: Some("stop".into()),
                at: Timestamp::now(),
            },
        })
        .unwrap();
    drop(sender);
    Ok(receiver.into_iter().collect())
}

#[cfg(feature = "test-support")]
pub fn scripted_mcp_creation(
    context: AiToolExecutionContext,
    declaration: serde_json::Value,
    lists: Vec<(uuid::Uuid, String)>,
    documents: Vec<koru_ai_core::DocumentId>,
) -> Result<Vec<koru_ai_wire::StreamEvent>, AiError> {
    scripted_native_result(
        context,
        koru_ai_core::mini_apps::CREATE_TOOL,
        "Create a task/document app",
        declaration,
        lists,
        documents,
        true,
    )
}
#[cfg(feature = "test-support")]
pub fn scripted_mcp_refinement(
    context: AiToolExecutionContext,
    update: serde_json::Value,
) -> Result<Vec<koru_ai_wire::StreamEvent>, AiError> {
    let (lists, documents) = scripted_refinement_metadata(&context)?;
    scripted_native_result(
        context,
        koru_ai_core::mini_apps::UPDATE_TOOL,
        "Put the document on the left and tasks on the right",
        update,
        lists,
        documents,
        true,
    )
}

impl AiToolExecutor for AiToolDispatcher {
    fn definitions(&self) -> Vec<AiToolDefinition> {
        self.definitions.clone()
    }

    fn invoke(
        &self,
        context: &AiToolExecutionContext,
        call: &AiToolCall,
        cancellation: &Cancellation,
    ) -> Result<AiToolResult, AiError> {
        if [
            koru_ai_core::mini_apps::CREATE_TOOL,
            koru_ai_core::mini_apps::UPDATE_TOOL,
            koru_ai_core::mini_apps::LIST_TOOL,
        ]
        .contains(&call.name.as_str())
        {
            self.native.invoke(context, call, cancellation)
        } else if CHAT_TOOL_NAMES.contains(&call.name.as_str()) {
            self.chat.invoke(context, call, cancellation)
        } else {
            self.store.invoke(context, call, cancellation)
        }
    }
}

/// The whole catalog a chat sees. The folder tools are in it only on a host
/// that holds folders on disk.
fn catalog_definitions(disk_folders: bool) -> Vec<AiToolDefinition> {
    koru_ai_tool_catalog_for(disk_folders)
        .into_iter()
        .map(|tool| AiToolDefinition {
            name: tool.name,
            title: tool.title,
            description: tool.description,
            input_schema: tool.input_schema,
            output_schema: tool.output_schema,
            safety: AiToolSafety {
                read_only: tool.safety.read_only,
                destructive: tool.safety.destructive,
                idempotent: tool.safety.idempotent,
                open_world: tool.safety.open_world,
            },
        })
        .collect()
}

fn decode<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> Result<T, AiError> {
    serde_json::from_value(value).map_err(|_| {
        AiError::new(
            AiErrorClass::Provider,
            "The provider supplied invalid chat-tool arguments.",
            false,
        )
    })
}

fn encode<T: serde::Serialize>(value: T) -> Result<serde_json::Value, AiError> {
    serde_json::to_value(value).map_err(|_| {
        AiError::new(
            AiErrorClass::Storage,
            "The chat-tool result could not be encoded.",
            false,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatcher_catalog_is_the_mcp_catalog_byte_for_byte() {
        let store_root = tempfile::tempdir().unwrap();
        let chat_root = tempfile::tempdir().unwrap();
        let worker =
            koru_store_server::StoreWorker::new(koru_store_server::WorkerConfig::embedded(
                store_root.path().to_owned(),
                "internal-debug",
            ))
            .spawn()
            .unwrap();
        let dispatcher = AiToolDispatcher::new(
            StoreToolAdapter::new(worker.client()),
            ChatToolAdapter::new(chat_root.path().to_owned()),
        );

        assert_eq!(dispatcher.definitions(), catalog_definitions(false));
        let store_names: std::collections::BTreeSet<String> = dispatcher
            .store
            .definitions()
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        let chat_names: std::collections::BTreeSet<String> = dispatcher
            .chat
            .definitions()
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        let mini_app_names: std::collections::BTreeSet<&str> = [
            koru_ai_core::mini_apps::CREATE_TOOL,
            koru_ai_core::mini_apps::LIST_TOOL,
            koru_ai_core::mini_apps::UPDATE_TOOL,
        ]
        .into_iter()
        .collect();
        let mut seen = std::collections::BTreeSet::new();
        for tool in dispatcher.definitions() {
            assert!(
                seen.insert(tool.name.clone()),
                "duplicate tool definition in AiToolDispatcher: {}",
                tool.name
            );
            let routed = mini_app_names.contains(tool.name.as_str())
                || chat_names.contains(&tool.name)
                || store_names.contains(&tool.name);
            assert!(routed, "Koru AI advertised unroutable tool: {}", tool.name);
        }
        for name in mini_app_names {
            assert_eq!(
                dispatcher
                    .definitions()
                    .iter()
                    .filter(|tool| tool.name == name)
                    .count(),
                1,
                "mini-app {name} must appear once in AiToolDispatcher"
            );
        }
        let chat_definitions = dispatcher
            .definitions()
            .into_iter()
            .filter(|tool| CHAT_TOOL_NAMES.contains(&tool.name.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(chat_definitions.len(), CHAT_TOOL_NAMES.len());
        assert!(chat_definitions.iter().all(|tool| {
            tool.safety.read_only
                && !tool.safety.destructive
                && tool.safety.idempotent
                && !tool.safety.open_world
        }));

        drop(dispatcher);
        assert_eq!(worker.join(), koru_store_server::WorkerExit::Clean);
    }

    #[test]
    fn chat_tool_adapter_profile_reads_isolate_profiles_privacy_and_removed_profiles() {
        use koru_ai_core::{
            AiEvent, AiIntent, AiProviderId, AiSurface, AiUsage, AttemptStatus, Chat, ChatId,
            ChatRole, InferenceAttempt, InferenceAttemptId, Message, MessageBlock, MessageBlockId,
            MessageBlockKind, MessageId, MessageState, ModelSelection, PendingTurn,
            ReasoningChoice, Timestamp,
        };
        use uuid::Uuid;

        let mut repository = Repository::in_memory().unwrap();
        let profile_a = ProfileId::new();
        let profile_b = ProfileId::new();
        let a_ok = ChatId::new();
        let a_private = ChatId::new();
        let b_other = ChatId::new();

        for (id, title, profile, private, offset) in [
            (a_ok, "A visible", Some(profile_a), false, 10i64),
            (a_private, "A private", Some(profile_a), true, 20),
            (b_other, "B visible", Some(profile_b), false, 30),
        ] {
            let at = Timestamp::from_millis(1_000 + offset);
            repository
                .create_chat(&Chat {
                    id,
                    title: title.into(),
                    private: false,
                    current_model: ModelSelection {
                        provider: AiProviderId::parse("mock").unwrap(),
                        requested_model: "deterministic-v1".into(),
                        default_reasoning: ReasoningChoice::Default,
                    },
                    branched_from: None,
                    agent_working_folder: None,
                    agent_mode: None,
                    agent_fast: None,
                    pinned_at: None,
                    profile_id: profile,
                    bot: None,
                    created_at: at,
                    updated_at: at,
                })
                .unwrap();
            let user_id = MessageId::new();
            let assistant_id = MessageId::new();
            let attempt_id = InferenceAttemptId::new();
            let pending = PendingTurn {
                user_message: Message {
                    id: user_id,
                    chat_id: id,
                    ordinal: 0,
                    role: ChatRole::User,
                    state: MessageState::Complete,
                    markdown: format!("Question for {title}"),
                    origin_message_id: None,
                    provider: None,
                    requested_model: None,
                    resolved_model: None,
                    error_class: None,
                    created_at: at,
                    completed_at: Some(at),
                },
                assistant_message: Message {
                    id: assistant_id,
                    chat_id: id,
                    ordinal: 1,
                    role: ChatRole::Assistant,
                    state: MessageState::Pending,
                    markdown: String::new(),
                    origin_message_id: None,
                    provider: Some(AiProviderId::parse("mock").unwrap()),
                    requested_model: Some("deterministic-v1".into()),
                    resolved_model: None,
                    error_class: None,
                    created_at: at,
                    completed_at: None,
                },
                attempt: InferenceAttempt {
                    id: attempt_id,
                    operation_id: Uuid::new_v4(),
                    chat_id: Some(id),
                    assistant_message_id: Some(assistant_id),
                    surface: AiSurface::Standalone,
                    intent: AiIntent::Chat,
                    provider: AiProviderId::parse("mock").unwrap(),
                    requested_model: "deterministic-v1".into(),
                    resolved_model: None,
                    requested_reasoning: ReasoningChoice::Default,
                    effective_reasoning: None,
                    prompt_template_version: "mock-v1".into(),
                    status: AttemptStatus::Pending,
                    queued_at: at,
                    context_started_at: None,
                    context_completed_at: None,
                    provider_started_at: None,
                    first_token_at: None,
                    completed_at: None,
                    request_payload_bytes: None,
                    web_search_requested: false,
                    web_search_calls: 0,
                    context_payload_bytes: 0,
                    message_count: 1,
                    context_document_count: 0,
                    context_message_block_count: 0,
                    usage: AiUsage::default(),
                    context_used_tokens: None,
                    context_limit_tokens: None,
                    stop_reason: None,
                    error_class: None,
                    provider_response_id: None,
                },
                attachment_ids: Vec::new(),
            };
            repository.begin_turn(&pending).unwrap();
            let reply_text = format!("dailybriefkeyword from {title}");
            repository
                .apply_event(
                    &AiEvent::TextDelta {
                        attempt_id,
                        text: reply_text.clone(),
                        at: Timestamp::from_millis(1_001 + offset),
                    },
                    &[],
                )
                .unwrap();
            repository
                .apply_event(
                    &AiEvent::Completed {
                        attempt_id,
                        stop_reason: None,
                        at: Timestamp::from_millis(1_002 + offset),
                    },
                    &[MessageBlock {
                        id: MessageBlockId::new(),
                        message_id: assistant_id,
                        ordinal: 0,
                        kind: MessageBlockKind::Paragraph,
                        markdown: reply_text.clone(),
                        plain_text: reply_text,
                    }],
                )
                .unwrap();
            if private {
                repository.set_chat_private(id, true).unwrap();
            }
        }

        let adapter = ChatToolAdapter::with_repository(repository);
        let listed = adapter
            .invoke_for_profile(profile_a, &[], "list_chats", serde_json::json!({}))
            .unwrap();
        let chats = listed["chats"].as_array().unwrap();
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0]["chat_id"], a_ok.to_storage());

        let searched = adapter
            .invoke_for_profile(
                profile_a,
                &[],
                "search_chats",
                serde_json::json!({ "query": "dailybriefkeyword" }),
            )
            .unwrap();
        let hits = searched["hits"].as_array().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["chat_id"], a_ok.to_storage());

        let read_ok = adapter
            .invoke_for_profile(
                profile_a,
                &[],
                "read_chat",
                serde_json::json!({ "chat_id": a_ok.to_storage() }),
            )
            .unwrap();
        assert_eq!(read_ok["chat_id"], a_ok.to_storage());

        for denied in [a_private, b_other] {
            let err = adapter
                .invoke_for_profile(
                    profile_a,
                    &[],
                    "read_chat",
                    serde_json::json!({ "chat_id": denied.to_storage() }),
                )
                .unwrap_err();
            assert_eq!(err.public_message, "Chat not found.");
        }

        let removed = [profile_a];
        let empty = adapter
            .invoke_for_profile(profile_a, &removed, "list_chats", serde_json::json!({}))
            .unwrap();
        assert!(empty["chats"].as_array().unwrap().is_empty());
    }
}
