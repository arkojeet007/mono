// SPDX-License-Identifier: MPL-2.0

use koru_session_protocol::{
    AgentEvent, AgentTurnId, ApprovalId, ErrorCode, SessionFailure, ToolCallId,
};
use serde_json::{Value, json};

use super::{
    ApprovalKind, CodexControl, PendingApproval, ProviderDiagnostic, ProviderFailure,
    ProviderStage, RpcId, approval_summary, failure, malformed_read, normalize, provider_kind,
    valid_native_id,
};

impl CodexControl {
    pub(super) fn queue(&mut self, event: AgentEvent) -> Result<(), ProviderFailure> {
        if self.events.len() >= self.config.event_capacity {
            return Err(failure(
                ErrorCode::Backpressure,
                ProviderStage::Read,
                ProviderDiagnostic::Backpressure,
            ));
        }
        self.events.push_back(event);
        self.diagnostics.maximum_queue_depth =
            self.diagnostics.maximum_queue_depth.max(self.events.len());
        Ok(())
    }

    pub(super) fn mark_unknown(&mut self) {
        self.diagnostics.unknown_events = self.diagnostics.unknown_events.saturating_add(1);
    }

    pub(super) fn handle_frame(&mut self, frame: Value) -> Result<(), ProviderFailure> {
        if frame.get("method").is_none() {
            self.mark_unknown();
            return Ok(());
        }
        if frame.get("id").is_some() {
            self.handle_server_request(&frame)
        } else {
            self.handle_notification(&frame)
        }
    }

    fn handle_server_request(&mut self, frame: &Value) -> Result<(), ProviderFailure> {
        let Some(method) = frame.get("method").and_then(Value::as_str) else {
            self.mark_unknown();
            return Ok(());
        };
        let Some(request_id) = frame.get("id").and_then(RpcId::parse) else {
            return Err(failure(
                ErrorCode::ProviderIncompatible,
                ProviderStage::Approval,
                ProviderDiagnostic::MalformedFrame,
            ));
        };
        let params = frame.get("params").unwrap_or(&Value::Null);
        if method == super::questions::METHOD {
            return self.handle_questions(request_id, params);
        }
        if method == "mcpServer/elicitation/request" {
            return self.handle_mcp_elicitation(request_id, params);
        }
        let kind = match method {
            "item/commandExecution/requestApproval" => ApprovalKind::Command,
            "item/fileChange/requestApproval" => ApprovalKind::FileChange,
            "item/permissions/requestApproval" => ApprovalKind::Permissions {
                requested: params
                    .get("permissions")
                    .cloned()
                    .unwrap_or_else(|| json!({})),
            },
            _ => {
                self.mark_unknown();
                return self.reply_error(request_id, -32601, "unsupported request");
            }
        };
        let Some(turn_id) = self.koru_turn(params.get("turnId")) else {
            self.mark_unknown();
            return self.reply_error(request_id, -32602, "unknown turn");
        };
        let approval_id = ApprovalId::mint();
        let choices = koru_session_protocol::one_time_approval_choices();
        self.approvals.insert(
            approval_id,
            PendingApproval {
                request_id,
                turn_id,
                kind,
                choices: choices.clone(),
            },
        );
        self.queue(AgentEvent::ApprovalRequired {
            turn_id,
            approval_id,
            summary: approval_summary(method).to_owned(),
            choices,
            detail: approval_detail(params),
        })?;
        self.queue(AgentEvent::ProviderState {
            provider: provider_kind(),
            state: koru_session_protocol::ManagedState::WaitingForApproval,
        })
    }

    pub(super) fn reply_error(
        &mut self,
        request_id: RpcId,
        code: i32,
        message: &'static str,
    ) -> Result<(), ProviderFailure> {
        self.transport()?.send(&json!({
            "id": request_id.value(),
            "error": { "code": code, "message": message },
        }))
    }

    fn handle_mcp_elicitation(
        &mut self,
        request_id: RpcId,
        params: &Value,
    ) -> Result<(), ProviderFailure> {
        if let Some(expected) = self.thread_id.as_deref()
            && params.get("threadId").and_then(Value::as_str) != Some(expected)
        {
            self.mark_unknown();
            return self.reply_error(request_id, -32602, "unknown thread");
        }
        let explicit_turn = params.get("turnId").filter(|value| !value.is_null());
        let turn_id = match explicit_turn {
            Some(value) => self.koru_turn(Some(value)),
            None => self.active_turn(),
        };
        if explicit_turn.is_some() && turn_id.is_none() {
            self.mark_unknown();
            return self.reply_error(request_id, -32602, "unknown turn");
        }
        match params.get("mode").and_then(Value::as_str) {
            Some("url") => {
                self.reply_result(request_id, json!({ "action": "decline" }))?;
                if let Some(turn_id) = turn_id
                    && let Some(text) = mcp_url_notice(params)
                {
                    self.queue(AgentEvent::Notice { turn_id, text })?;
                }
                Ok(())
            }
            Some("form" | "openai/form" | "openaiForm") => {
                let has_required_fields = params
                    .pointer("/requestedSchema/required")
                    .and_then(Value::as_array)
                    .is_some_and(|required| !required.is_empty());
                if has_required_fields {
                    return self.reply_result(request_id, json!({ "action": "decline" }));
                }
                let Some(turn_id) = turn_id else {
                    return self.reply_result(request_id, json!({ "action": "decline" }));
                };
                let approval_id = ApprovalId::mint();
                let choices = koru_session_protocol::one_time_approval_choices();
                self.approvals.insert(
                    approval_id,
                    PendingApproval {
                        request_id,
                        turn_id,
                        kind: ApprovalKind::McpElicitation,
                        choices: choices.clone(),
                    },
                );
                self.queue(AgentEvent::ApprovalRequired {
                    turn_id,
                    approval_id,
                    summary: approval_summary("mcpServer/elicitation/request").to_owned(),
                    choices,
                    detail: mcp_elicitation_detail(params),
                })?;
                self.queue(AgentEvent::ProviderState {
                    provider: provider_kind(),
                    state: koru_session_protocol::ManagedState::WaitingForApproval,
                })
            }
            _ => {
                self.mark_unknown();
                self.reply_result(request_id, json!({ "action": "decline" }))
            }
        }
    }

    fn active_turn(&self) -> Option<AgentTurnId> {
        let mut active = self
            .turns
            .iter()
            .filter(|(_, turn)| !turn.terminal)
            .map(|(id, _)| *id);
        match (active.next(), active.next()) {
            (Some(id), None) => Some(id),
            _ => None,
        }
    }

    fn handle_notification(&mut self, frame: &Value) -> Result<(), ProviderFailure> {
        let Some(method) = frame.get("method").and_then(Value::as_str) else {
            self.mark_unknown();
            return Ok(());
        };
        let params = frame.get("params").unwrap_or(&Value::Null);
        match method {
            // Additive notifications the adapter reads nothing from. Listed
            // so `unknown_events` counts what is actually unknown; each is
            // named in the version's `schema-evidence.json`.
            "turn/started"
            | "thread/started"
            | "thread/status/changed"
            | "mcpServer/startupStatus/updated"
            | "hook/started"
            | "hook/completed"
            | "remoteControl/status/changed" => Ok(()),
            "account/rateLimits/updated" => {
                if let Some(dir) = &self.config.accounts_sessions_dir
                    && let Some(limits) = params.get("rateLimits")
                {
                    let windows = koru_agent_accounts::live_usage::codex_windows(limits);
                    let account_id = self.config.account.as_ref().map(|a| a.account.as_str());
                    koru_agent_accounts::live_usage::record_live(
                        dir,
                        koru_agent_accounts::CODEX,
                        account_id,
                        &windows,
                    );
                }
                Ok(())
            }
            // The listing the session's skills were resolved from is out of
            // date (koru-ai D121): the next turn that names one lists again.
            super::skills::CHANGED_NOTIFICATION => {
                self.forget_skills();
                Ok(())
            }
            "model/rerouted" => self.handle_rerouted(params),
            "item/agentMessage/delta" => {
                let Some(turn_id) = self.koru_turn(params.get("turnId")) else {
                    self.mark_unknown();
                    return Ok(());
                };
                let text = params
                    .get("delta")
                    .and_then(Value::as_str)
                    .ok_or_else(malformed_read)?;
                // This message's words stream: its completion is not said
                // again.
                let item_id = params
                    .get("itemId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.streamed_messages.insert((turn_id, item_id.to_owned()));
                self.say(turn_id, item_id, text)
            }
            "item/started" => self.handle_item(params, false),
            "item/completed" => self.handle_item(params, true),
            "thread/tokenUsage/updated" => self.handle_usage(params),
            "turn/completed" => self.handle_turn_completed(params),
            "serverRequest/resolved" => self.handle_request_resolved(params),
            _ => {
                self.mark_unknown();
                Ok(())
            }
        }
    }

    fn handle_item(&mut self, params: &Value, completed: bool) -> Result<(), ProviderFailure> {
        let Some(turn_id) = self.koru_turn(params.get("turnId")) else {
            self.mark_unknown();
            return Ok(());
        };
        let item = params.get("item").ok_or_else(malformed_read)?;
        let kind = item
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(malformed_read)?;
        if kind == "imageView" {
            let attached = item
                .get("path")
                .and_then(Value::as_str)
                .map(|path| (turn_id, path.to_owned()))
                .filter(|key| self.attachment_paths.contains_key(key));
            // A picture the person attached, which the agent has now seen.
            if let Some(key) = attached {
                if completed && let Some(attachment_id) = self.attachment_paths.remove(&key) {
                    self.queue(AgentEvent::AttachmentAccepted {
                        turn_id,
                        attachment_id,
                    })?;
                }
                return Ok(());
            }
            return self.handle_image_view(turn_id, item, completed);
        }
        if kind == "agentMessage" && completed {
            return self.handle_agent_message(turn_id, item);
        }
        let Some(tool) = normalize::tool_kind(kind) else {
            if !matches!(kind, "agentMessage" | "userMessage" | "reasoning" | "plan") {
                self.mark_unknown();
            }
            return Ok(());
        };
        let label = tool.as_str();
        let native_id = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| valid_native_id(value))
            .ok_or_else(malformed_read)?;
        if completed {
            let Some(tool_call_id) = self.tools.remove(&(turn_id, native_id.to_owned())) else {
                self.mark_unknown();
                return Ok(());
            };
            // The classification, and nothing the provider wrote: the
            // item's `error` is read for whether it is there and never for
            // what it says.
            let failure = normalize::item_failure(item);
            let text = normalize::item_output(item);
            self.queue(AgentEvent::ToolCompleted {
                turn_id,
                tool_call_id,
                succeeded: failure.is_none(),
                tool: Some(tool),
                detail: failure.and_then(|_| normalize::item_failure_detail(item)),
                failure,
                output: text
                    .as_deref()
                    .and_then(crate::providers::tool_output::bound_tool_output),
            })?;
            self.events.mark_tool_size(text.map(|s| s.len() as u64));
            Ok(())
        } else {
            let tool_call_id = ToolCallId::mint();
            self.tools
                .insert((turn_id, native_id.to_owned()), tool_call_id);
            let text = normalize::item_input(item);
            self.queue(AgentEvent::ToolStarted {
                turn_id,
                tool_call_id,
                label: label.to_owned(),
                input: text
                    .as_deref()
                    .and_then(koru_session_protocol::bound_tool_content),
                parent: None,
            })?;
            self.events.mark_tool_size(text.map(|s| s.len() as u64));
            Ok(())
        }
    }

    /// **A completed message** (koru-ai D108). Its words reach the chat as
    /// `item/agentMessage/delta`s; this is where a message that sent none
    /// is caught. An async question set — Codex's `request_user_input_async`
    /// — becomes a set answered by the next message, and its plain `text`,
    /// which says the same, is not also the reply. Any other message that
    /// streamed nothing has its `text` said whole, so nothing Codex said
    /// vanishes; one that streamed is not said twice.
    fn handle_agent_message(
        &mut self,
        turn_id: AgentTurnId,
        item: &Value,
    ) -> Result<(), ProviderFailure> {
        let item_id = item.get("id").and_then(Value::as_str).unwrap_or_default();
        let streamed = self
            .streamed_messages
            .remove(&(turn_id, item_id.to_owned()))
            || self.streamed_messages.contains(&(turn_id, String::new()));
        if self.handle_async_questions(turn_id, item)? || streamed {
            return Ok(());
        }
        match item.get("text").and_then(Value::as_str) {
            Some(text) if !text.is_empty() => self.say(turn_id, item_id, text),
            _ => Ok(()),
        }
    }

    /// **Words of message `item_id`**, as the reply's. Codex says a turn in
    /// separate messages — *"I'll link the footer and check the page."*,
    /// then, after work it may report as no tool at all, *"The footer now
    /// links …"* — and the reply's stream has nothing between them, so the
    /// second ran on from the first's full stop (Steven, 2026-12-01: "No
    /// space after dot?"). A message that follows another starts a new
    /// paragraph; the worker's reply seam then adds no second one.
    fn say(
        &mut self,
        turn_id: AgentTurnId,
        item_id: &str,
        text: &str,
    ) -> Result<(), ProviderFailure> {
        if text.is_empty() {
            return self.queue(AgentEvent::MessageDelta {
                turn_id,
                text: String::new(),
            });
        }
        let follows = self
            .speaking
            .insert(turn_id, item_id.to_owned())
            .is_some_and(|last| last != item_id);
        let text = if follows && !text.starts_with('\n') {
            format!("\n\n{text}")
        } else {
            text.to_owned()
        };
        self.queue(AgentEvent::MessageDelta { turn_id, text })
    }

    /// **A picture the agent chose to look at** (koru-ai D38): a step,
    /// labelled with the tool's own name and with the file as its input, so
    /// the chat files it as a read and can draw the picture from the disk.
    /// The item carries no status — it is the record of a view that
    /// happened — so it completes as succeeded. A completion whose start
    /// was never seen still gets its step.
    fn handle_image_view(
        &mut self,
        turn_id: AgentTurnId,
        item: &Value,
        completed: bool,
    ) -> Result<(), ProviderFailure> {
        const LABEL: &str = "view_image";
        let native_id = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| valid_native_id(value))
            .ok_or_else(malformed_read)?;
        let key = (turn_id, native_id.to_owned());
        let started = if completed {
            self.tools.remove(&key)
        } else {
            None
        };
        let tool_call_id = match started {
            Some(tool_call_id) => tool_call_id,
            None => {
                let tool_call_id = ToolCallId::mint();
                let text = normalize::item_input(item);
                self.queue(AgentEvent::ToolStarted {
                    turn_id,
                    tool_call_id,
                    label: LABEL.to_owned(),
                    input: text
                        .as_deref()
                        .and_then(koru_session_protocol::bound_tool_content),
                    parent: None,
                })?;
                self.events.mark_tool_size(text.map(|s| s.len() as u64));
                if !completed {
                    self.tools.insert(key, tool_call_id);
                    return Ok(());
                }
                tool_call_id
            }
        };
        self.queue(AgentEvent::ToolCompleted {
            turn_id,
            tool_call_id,
            succeeded: true,
            tool: Some(koru_session_protocol::ToolKind::Other),
            detail: None,
            failure: None,
            output: None,
        })
    }

    /// `thread/tokenUsage/updated` carries the thread's cumulative total.
    /// The turn's report is that total minus the total when the turn was
    /// submitted — a replacement, so repeating it changes nothing, a later
    /// lower total is a correction, and one arriving after the turn ended
    /// still names the turn it belongs to (§17.2).
    fn handle_usage(&mut self, params: &Value) -> Result<(), ProviderFailure> {
        if params.get("threadId").and_then(Value::as_str) != self.thread_id.as_deref() {
            self.mark_unknown();
            return Ok(());
        }
        let Some(total) = normalize::usage_totals(params) else {
            return Err(malformed_read());
        };
        self.thread_usage = total;
        // `total` is cumulative spending. Codex's `last` and the reported
        // window size describe the latest active context (its own TUI uses
        // this pair); never divide the cumulative total by that window.
        let context = params
            .pointer("/tokenUsage/last/totalTokens")
            .and_then(Value::as_u64)
            .zip(
                params
                    .pointer("/tokenUsage/modelContextWindow")
                    .and_then(Value::as_u64),
            )
            .filter(|(_, size)| *size > 0);
        if let Some((used, size)) = context {
            self.context_usage = Some((used, size));
        }
        // A resumed thread can replay usage for a turn Koru did not start.
        // Retain its context and cumulative baseline for the next turn.
        let Some(turn_id) = self.koru_turn(params.get("turnId")) else {
            self.mark_unknown();
            return Ok(());
        };
        let baseline = self
            .usage_baselines
            .get(&turn_id)
            .copied()
            .unwrap_or(normalize::UsageTotals::ZERO);
        // The model the provider says served this turn: a reroute it named
        // for the turn, else the model the thread reported at start, else
        // nothing — never the one that was asked for.
        let model = self
            .rerouted_models
            .get(&turn_id)
            .or(self.thread_model.as_ref())
            .cloned();
        self.queue(AgentEvent::Usage {
            turn_id,
            usage: normalize::turn_usage(total, baseline, model),
        })?;
        if let Some((used, size)) = context {
            self.queue(AgentEvent::ContextUsage { used, size })?;
        }
        Ok(())
    }

    /// `model/rerouted` (0.153.4): the provider served the turn with a model
    /// other than the thread's. Remembered per turn and stamped on that
    /// turn's usage reports; the requested model on the session never moves.
    fn handle_rerouted(&mut self, params: &Value) -> Result<(), ProviderFailure> {
        let Some(turn_id) = self.koru_turn(params.get("turnId")) else {
            self.mark_unknown();
            return Ok(());
        };
        match normalize::model_name(params.get("toModel")) {
            Some(model) => {
                self.rerouted_models.insert(turn_id, model);
                Ok(())
            }
            None => Err(malformed_read()),
        }
    }

    fn handle_request_resolved(&mut self, params: &Value) -> Result<(), ProviderFailure> {
        let thread_matches =
            params.get("threadId").and_then(Value::as_str) == self.thread_id.as_deref();
        if !thread_matches {
            self.mark_unknown();
            return Ok(());
        }
        let request_id = params
            .get("requestId")
            .and_then(RpcId::parse)
            .ok_or_else(malformed_read)?;
        let Some(approval_id) = self.approvals.iter().find_map(|(approval_id, pending)| {
            (pending.request_id == request_id).then_some(*approval_id)
        }) else {
            // A question set Codex took back itself — a set it did not
            // wait on, closed when it moved on — expires.
            self.expire_resolved_questions(&request_id)?;
            return Ok(());
        };
        let pending = self
            .approvals
            .remove(&approval_id)
            .expect("approval was found immediately before removal");
        self.queue(AgentEvent::ApprovalExpired {
            turn_id: pending.turn_id,
            approval_id,
        })?;
        if self.approvals.is_empty() {
            self.queue(AgentEvent::ProviderState {
                provider: provider_kind(),
                state: koru_session_protocol::ManagedState::Running,
            })?;
        }
        Ok(())
    }

    fn handle_turn_completed(&mut self, params: &Value) -> Result<(), ProviderFailure> {
        let turn = params.get("turn").ok_or_else(malformed_read)?;
        let native_id = turn
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(malformed_read)?;
        let Some(turn_id) = self.native_turns.get(native_id).copied() else {
            self.mark_unknown();
            return Ok(());
        };
        if let Some(turn) = self.turns.get_mut(&turn_id) {
            turn.terminal = true;
        }
        let expired = self
            .approvals
            .iter()
            .filter_map(|(approval_id, pending)| {
                (pending.turn_id == turn_id).then_some(*approval_id)
            })
            .collect::<Vec<_>>();
        for approval_id in expired {
            self.approvals.remove(&approval_id);
            self.queue(AgentEvent::ApprovalExpired {
                turn_id,
                approval_id,
            })?;
        }
        self.expire_turn_questions(turn_id)?;
        self.tools
            .retain(|(tool_turn_id, _), _| *tool_turn_id != turn_id);
        self.attachment_paths
            .retain(|(attachment_turn_id, _), _| *attachment_turn_id != turn_id);
        self.streamed_messages
            .retain(|(message_turn_id, _)| *message_turn_id != turn_id);
        self.speaking.remove(&turn_id);
        let status = turn
            .get("status")
            .and_then(Value::as_str)
            .ok_or_else(malformed_read)?;
        let (event, state) = match status {
            "completed" => (
                AgentEvent::TurnCompleted { turn_id },
                koru_session_protocol::ManagedState::Completed,
            ),
            "interrupted" => (
                // The adapter knows an interruption happened, not why; the
                // session worker that accepted the cancel stamps the reason.
                AgentEvent::TurnCancelled {
                    turn_id,
                    reason: Default::default(),
                },
                koru_session_protocol::ManagedState::Cancelled,
            ),
            _ => {
                let error = match turn
                    .get("error")
                    .and_then(crate::providers::acp_failure::classify_turn_error)
                {
                    Some(diagnostic) => SessionFailure {
                        code: match diagnostic {
                            ProviderDiagnostic::ModelUnavailable => {
                                ErrorCode::ProviderModelUnavailable
                            }
                            ProviderDiagnostic::AuthenticationRequired
                            | ProviderDiagnostic::RateLimited
                            | ProviderDiagnostic::ProviderOverloaded
                            | ProviderDiagnostic::Timeout => ErrorCode::ProviderUnavailable,
                            _ => ErrorCode::ProviderFailed,
                        },
                        message: diagnostic.as_token().to_owned(),
                    },
                    None => SessionFailure {
                        code: ErrorCode::ProviderFailed,
                        message: ErrorCode::ProviderFailed.as_str().to_owned(),
                    },
                };
                (
                    AgentEvent::TurnFailed { turn_id, error },
                    koru_session_protocol::ManagedState::Failed,
                )
            }
        };
        self.queue(event)?;
        self.queue(AgentEvent::ProviderState {
            provider: provider_kind(),
            state,
        })
    }

    pub(super) fn koru_turn(&self, native: Option<&Value>) -> Option<AgentTurnId> {
        native
            .and_then(Value::as_str)
            .and_then(|value| self.native_turns.get(value))
            .copied()
    }
}

/// **What an approval asks for exactly** (2026-12-01: "Is not clear what
/// command the bot wants to run"): the command line a command asks to run
/// — a string, or its arguments — else the reason Codex gives.
fn approval_detail(params: &Value) -> Option<String> {
    let command = match &params["command"] {
        Value::String(line) => Some(line.clone()),
        Value::Array(parts) => Some(
            parts
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
        ),
        _ => None,
    };
    command
        .and_then(|line| koru_session_protocol::bound_tool_content(&line))
        .or_else(|| {
            params["reason"]
                .as_str()
                .and_then(koru_session_protocol::bound_tool_content)
        })
}

fn mcp_elicitation_detail(params: &Value) -> Option<String> {
    let server = params
        .get("serverName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let message = params
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let combined = match (server, message) {
        (Some(server), Some(message)) if !message.contains(server) => {
            format!("{server}: {message}")
        }
        (_, Some(message)) => message.to_owned(),
        (Some(server), None) => server.to_owned(),
        (None, None) => return None,
    };
    koru_session_protocol::bound_tool_content(&combined)
}

fn mcp_url_notice(params: &Value) -> Option<String> {
    let server = params
        .get("serverName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 80 && !s.chars().any(char::is_control));
    let text = match server {
        Some(server) => format!(
            "MCP server {server} requested browser sign-in, which cannot be completed inside this session."
        ),
        None => "An MCP server requested browser sign-in, which cannot be completed inside this session."
            .to_owned(),
    };
    koru_session_protocol::bound_agent_notice(&text)
}

#[cfg(test)]
mod approval_detail_tests {
    use serde_json::json;

    #[test]
    fn an_approval_names_its_command_or_its_reason() {
        assert_eq!(
            super::approval_detail(&json!({"command": "npm test", "reason": "network"})).as_deref(),
            Some("npm test")
        );
        assert_eq!(
            super::approval_detail(&json!({"command": ["git", "push"]})).as_deref(),
            Some("git push")
        );
        assert_eq!(
            super::approval_detail(&json!({"reason": "Write outside the folder"})).as_deref(),
            Some("Write outside the folder")
        );
        assert_eq!(super::approval_detail(&json!({})), None);
    }
}
